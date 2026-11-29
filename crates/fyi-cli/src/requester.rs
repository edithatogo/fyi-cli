//! In-memory requester session, with secrets accepted only over standard input.

use fyi_core::acquisition_receipts::write_evidence_bytes_atomic;
use fyi_core::provenance::sha256_hex;
use fyi_core::sync::{
    PreparedRequesterFollowup, PreparedRequesterRequest, RequesterAttachment, RequesterClient,
    RequesterDelivery, RequesterError,
};
use serde_json::{json, Value};
use std::io::{BufRead, IsTerminal, Read, Write};
use std::path::Path;
use tokio::runtime::Runtime;
use zeroize::Zeroize;

const MAX_COMMAND_BYTES: u64 = 1024 * 1024;

enum Pending {
    Request(PreparedRequesterRequest),
    Followup(PreparedRequesterFollowup),
}

struct Session {
    client: RequesterClient,
    pending: Option<Pending>,
    attachments: Vec<RequesterAttachment>,
}

fn text<'a>(message: &'a Value, key: &str) -> Result<&'a str, String> {
    message
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| "required field missing".into())
}

fn authorized(message: &Value) -> bool {
    message.get("authorize").and_then(Value::as_bool) == Some(true)
}

fn delivery_status(delivery: RequesterDelivery) -> &'static str {
    match delivery {
        RequesterDelivery::SourceReportedSent => "source_reported_sent",
        RequesterDelivery::Unconfirmed => "delivery_unconfirmed",
    }
}

impl Session {
    async fn act(&mut self, message: &Value) -> Result<Value, String> {
        let action = text(message, "action")?;
        match action {
            "register" => {
                self.client
                    .register(
                        text(message, "name")?,
                        text(message, "email")?,
                        text(message, "password")?,
                        authorized(message),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(json!({"status":"confirmation_required"}))
            }
            "confirm" => {
                self.pending = None;
                self.attachments.clear();
                self.client
                    .confirm(text(message, "confirmation_url")?, authorized(message))
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(json!({"status":"authenticated"}))
            }
            "login" => {
                self.pending = None;
                self.attachments.clear();
                match self
                    .client
                    .login(text(message, "email")?, text(message, "password")?)
                    .await
                {
                    Ok(()) => Ok(json!({"status":"authenticated"})),
                    Err(RequesterError::AuthenticatorRequired) => {
                        Ok(json!({"status":"authenticator_required"}))
                    }
                    Err(error) => Err(error.to_string()),
                }
            }
            "finish_login" => {
                self.client
                    .finish_login(text(message, "code")?)
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(json!({"status":"authenticated"}))
            }
            "logout" => {
                self.pending = None;
                self.attachments.clear();
                self.client.logout().await.map_err(|e| e.to_string())?;
                Ok(json!({"status":"signed_out"}))
            }
            "preview_request" => {
                self.pending = None;
                let draft = self
                    .client
                    .preview_request(
                        text(message, "authority")?,
                        text(message, "title")?,
                        text(message, "body")?,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                self.pending = Some(Pending::Request(draft));
                Ok(json!({"status":"preview_ready"}))
            }
            "preview_followup" => {
                self.pending = None;
                let incoming_id = message
                    .get("incoming_id")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| "required field missing".to_string())?;
                let draft = self
                    .client
                    .preview_followup(
                        text(message, "request_slug")?,
                        incoming_id,
                        text(message, "body")?,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                self.pending = Some(Pending::Followup(draft));
                Ok(json!({"status":"preview_ready"}))
            }
            "commit" => {
                if !authorized(message) {
                    return Err("explicit authorization is required".into());
                }
                match self
                    .pending
                    .take()
                    .ok_or_else(|| "no reviewed draft".to_string())?
                {
                    Pending::Request(draft) => {
                        let request = self
                            .client
                            .submit_request(draft, true)
                            .await
                            .map_err(|e| e.to_string())?;
                        Ok(
                            json!({"status":delivery_status(request.delivery), "request_slug": request.slug}),
                        )
                    }
                    Pending::Followup(draft) => {
                        let delivery = self
                            .client
                            .submit_followup(draft, true)
                            .await
                            .map_err(|e| e.to_string())?;
                        Ok(json!({"status":delivery_status(delivery)}))
                    }
                }
            }
            "read" => {
                let thread = self
                    .client
                    .read_thread(text(message, "request_slug")?)
                    .await
                    .map_err(|e| e.to_string())?;
                let listed: Vec<Value> = thread.attachments.iter().enumerate()
                    .map(|(index, attachment)| json!({"index":index,"incoming_id":attachment.incoming_id})).collect();
                self.attachments = thread.attachments;
                Ok(
                    json!({"status":"read", "correspondence":thread.correspondence, "attachments":listed}),
                )
            }
            "download" => {
                let index = message
                    .get("index")
                    .and_then(Value::as_u64)
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| "attachment index invalid".to_string())?;
                let attachment = self
                    .attachments
                    .get(index)
                    .ok_or_else(|| "attachment index invalid".to_string())?;
                let bytes = self
                    .client
                    .download_attachment(attachment)
                    .await
                    .map_err(|e| e.to_string())?;
                let path = Path::new(text(message, "output")?);
                write_evidence_bytes_atomic(path, &bytes)
                    .map_err(|_| "attachment could not be saved".to_string())?;
                Ok(json!({"status":"saved", "bytes":bytes.len(), "sha256":sha256_hex(&bytes)}))
            }
            _ => Err("unsupported requester action".into()),
        }
    }
}

fn wipe(value: &mut Value) {
    match value {
        Value::String(text) => text.zeroize(),
        Value::Array(items) => items.iter_mut().for_each(wipe),
        Value::Object(items) => items.values_mut().for_each(wipe),
        _ => {}
    }
}

pub(crate) fn run(
    base_url: &str,
    write_journal: Option<&Path>,
    configure: fn(RequesterClient) -> RequesterClient,
) -> Result<(), Box<dyn std::error::Error>> {
    if std::io::stdin().is_terminal() {
        return Err("requester session requires a private input pipe".into());
    }
    let mut client = configure(RequesterClient::new(base_url)?);
    if let Some(journal) = write_journal {
        client.enable_writes(journal)?;
    }
    let mut session = Session {
        client,
        pending: None,
        attachments: Vec::new(),
    };
    let runtime = Runtime::new()?;
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    loop {
        let mut line = Vec::new();
        let read = stdin
            .lock()
            .by_ref()
            .take(MAX_COMMAND_BYTES + 1)
            .read_until(b'\n', &mut line)?;
        if read == 0 {
            break;
        }
        if read as u64 > MAX_COMMAND_BYTES {
            line.zeroize();
            return Err("requester command exceeds the size limit".into());
        }
        let parsed = serde_json::from_slice::<Value>(&line);
        line.zeroize();
        let response = match parsed {
            Ok(mut message) => {
                let result = runtime.block_on(session.act(&message));
                wipe(&mut message);
                match result {
                    Ok(value) => json!({"ok":true, "result":value}),
                    Err(error) => json!({"ok":false, "error":error}),
                }
            }
            Err(_) => json!({"ok":false, "error":"invalid requester command"}),
        };
        let mut output = stdout.lock();
        serde_json::to_writer(&mut output, &response)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    Ok(())
}
