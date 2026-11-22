//! Test-only requester journey through the pinned Rails application over pipes.
use anyhow::{anyhow, ensure, Context, Result};
use fyi_core::provenance::sha256_hex;
use fyi_core::sync::{RequesterClient, RequesterDelivery, RequesterError};
use serde_json::{json, Value};
use std::io::Write;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

struct Bridge {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Bridge {
    async fn send(&mut self, message: Value) -> Result<Value> {
        let mut line = serde_json::to_vec(&message)?;
        line.push(b'\n');
        self.input.write_all(&line).await?;
        self.input.flush().await?;
        let mut reply = String::new();
        ensure!(
            self.output.read_line(&mut reply).await? > 0,
            "fixture closed"
        );
        ensure!(reply.len() < 8 * 1024 * 1024, "fixture response too large");
        Ok(serde_json::from_str(&reply)?)
    }
}

type Handle = Arc<Mutex<Bridge>>;

fn client(bridge: Handle) -> Result<RequesterClient> {
    Ok(
        RequesterClient::new("https://source.invalid")?.with_sdk_fixture_transport(
            move |request| {
                let bridge = bridge.clone();
                async move {
                    let url = request.url().clone();
                    ensure!(
                        url.host_str() == Some("source.invalid"),
                        "fixture origin mismatch"
                    );
                    let path = match url.query() {
                        Some(query) => format!("{}?{query}", url.path()),
                        None => url.path().to_owned(),
                    };
                    let header_value = |name: &str| -> Result<Option<String>> {
                        request
                            .headers()
                            .get(name)
                            .map(|value| Ok(value.to_str()?.to_owned()))
                            .transpose()
                    };
                    let body = request
                        .body()
                        .and_then(reqwest::Body::as_bytes)
                        .unwrap_or_default();
                    let reply = bridge.lock().await.send(json!({
                "method": request.method().as_str(), "path": path, "body": body,
                "cookie": header_value("cookie")?, "content_type": header_value("content-type")?,
                "origin": header_value("origin")?,
            })).await?;
                    let status = reply["status"]
                        .as_u64()
                        .ok_or_else(|| anyhow!("fixture status missing"))?;
                    let mut response = http::Response::builder().status(u16::try_from(status)?);
                    for (name, values) in reply["headers"]
                        .as_object()
                        .ok_or_else(|| anyhow!("fixture headers missing"))?
                    {
                        ensure!(
                            matches!(
                                name.as_str(),
                                "set-cookie"
                                    | "location"
                                    | "content-type"
                                    | "content-encoding"
                                    | "content-length"
                            ),
                            "unexpected header"
                        );
                        for value in values
                            .as_array()
                            .ok_or_else(|| anyhow!("fixture header invalid"))?
                        {
                            response = response.header(
                                name,
                                value
                                    .as_str()
                                    .ok_or_else(|| anyhow!("fixture header invalid"))?,
                            );
                        }
                    }
                    let body: Vec<u8> = serde_json::from_value(reply["body"].clone())?;
                    Ok((response.body(body)?.into(), url))
                }
            },
        ),
    )
}

#[tokio::main]
async fn main() -> Result<()> {
    let app = std::env::var("FYI_MCP_STOCK_UPSTREAM_ROOT")?;
    let bundle = std::env::var("FYI_MCP_STOCK_BUNDLE")?;
    let log = std::env::var("FYI_REQUESTER_FIXTURE_LOG")?;
    let email = std::env::var("FYI_REQUESTER_FIXTURE_EMAIL")?;
    let other_email = std::env::var("FYI_REQUESTER_FIXTURE_OTHER_EMAIL")?;
    let password = std::env::var("FYI_REQUESTER_FIXTURE_PASSWORD")?;
    let title = std::env::var("FYI_REQUESTER_FIXTURE_TITLE")?;
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/requester/alaveteli_requester_bridge.rb");
    let stderr = std::fs::File::create(log)?;
    let mut child = Command::new(bundle)
        .arg("_2.7.2_")
        .args(["exec", "ruby"])
        .arg(script)
        .current_dir(app)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::from(stderr))
        .kill_on_drop(true)
        .spawn()?;
    let input = child
        .stdin
        .take()
        .ok_or_else(|| anyhow!("fixture stdin missing"))?;
    let output = BufReader::new(
        child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("fixture stdout missing"))?,
    );
    let bridge = Arc::new(Mutex::new(Bridge {
        child,
        input,
        output,
    }));
    let authority = bridge
        .lock()
        .await
        .send(json!({"control":"authority"}))
        .await?;
    let slug = authority["slug"]
        .as_str()
        .ok_or_else(|| anyhow!("authority missing"))?;
    let mut requester = client(bridge.clone())?;
    ensure!(
        matches!(
            requester
                .register("Fictional Requester", &email, &password, true)
                .await,
            Err(RequesterError::Disabled)
        ),
        "default write guard failed"
    );
    requester.enable_writes();
    ensure!(
        matches!(
            requester
                .register("Fictional Requester", &email, &password, false)
                .await,
            Err(RequesterError::AuthorizationRequired)
        ),
        "registration consent guard failed"
    );
    requester
        .register("Fictional Requester", &email, &password, true)
        .await
        .context("register requester")?;
    ensure!(
        matches!(
            requester.login(&email, "wrong-fictional-password").await,
            Err(RequesterError::Rejected)
        ),
        "wrong login accepted"
    );
    ensure!(
        matches!(
            requester.login(&email, &password).await,
            Err(RequesterError::Rejected)
        ),
        "unconfirmed login accepted"
    );
    let confirmation = bridge
        .lock()
        .await
        .send(json!({"control":"confirmation"}))
        .await?;
    ensure!(
        confirmation["intercepted"] == true,
        "confirmation not intercepted"
    );
    let link = confirmation["path"]
        .as_str()
        .ok_or_else(|| anyhow!("confirmation missing"))?;
    requester
        .confirm(link, true)
        .await
        .context("confirm requester")?;
    ensure!(
        matches!(
            requester.confirm(link, true).await,
            Err(RequesterError::DuplicateAttempt)
        ),
        "confirmation replay allowed by client"
    );
    requester
        .login(&email, &password)
        .await
        .context("login after replay rejection")?;
    ensure!(
        requester
            .confirm("/c/invalid-fictional-token", true)
            .await
            .is_err(),
        "invalid confirmation accepted in an existing session"
    );
    requester
        .login(&email, &password)
        .await
        .context("login after invalid confirmation")?;
    requester
        .logout()
        .await
        .context("logout after confirmation")?;
    // The pinned source itself accepts the same confirmation in a fresh
    // session; retain that finding instead of presenting the local guard as
    // server-side revocation.
    let mut replay = client(bridge.clone())?;
    replay.enable_writes();
    replay
        .confirm(link, true)
        .await
        .context("probe upstream replay")?;
    replay.logout().await.context("logout replay session")?;
    ensure!(
        matches!(
            requester.login(&email, "wrong-fictional-password").await,
            Err(RequesterError::Rejected)
        ),
        "invalid password accepted"
    );
    requester
        .login(&email, &password)
        .await
        .context("login requester")?;
    let request_body = "Dear Records Office,\n\nPlease provide the fictional records for 2025.\n\nYours faithfully,\nFictional Requester";
    let stale = requester
        .preview_request(slug, &format!("{title} csrf"), request_body)
        .await
        .context("preview csrf test")?;
    bridge
        .lock()
        .await
        .send(json!({"control":"tamper_next_write"}))
        .await?;
    ensure!(
        matches!(
            requester.submit_request(stale, true).await,
            Err(RequesterError::Rejected)
        ),
        "changed csrf accepted"
    );
    let draft = requester
        .preview_request(slug, &title, request_body)
        .await
        .context("preview request")?;
    ensure!(
        matches!(
            requester.submit_request(draft, false).await,
            Err(RequesterError::AuthorizationRequired)
        ),
        "request consent guard failed"
    );
    let draft = requester
        .preview_request(slug, &title, request_body)
        .await
        .context("preview request again")?;
    let request = requester
        .submit_request(draft, true)
        .await
        .context("submit request")?;
    ensure!(
        request.delivery == RequesterDelivery::SourceReportedSent,
        "request notice missing"
    );
    ensure!(
        requester
            .preview_request(slug, &title, request_body)
            .await
            .is_err(),
        "duplicate request accepted"
    );
    let incoming = bridge
        .lock()
        .await
        .send(json!({"control":"inject_response"}))
        .await?;
    let incoming_id = incoming["incoming_id"]
        .as_i64()
        .ok_or_else(|| anyhow!("response missing"))?;
    let thread = requester
        .read_thread(&request.slug)
        .await
        .context("read response")?;
    ensure!(
        thread
            .correspondence
            .iter()
            .any(|text| text.contains("Fictional authority response")),
        "response not readable"
    );
    let attachment = thread
        .attachments
        .iter()
        .find(|a| a.incoming_id == incoming_id)
        .ok_or_else(|| anyhow!("attachment missing"))?;
    ensure!(
        requester
            .download_attachment(attachment)
            .await
            .context("download attachment")?
            == b"Synthetic attachment bytes",
        "attachment bytes differ"
    );
    let mut other = client(bridge.clone())?;
    other
        .login(&other_email, &password)
        .await
        .context("login other requester")?;
    other.enable_writes();
    ensure!(
        other
            .preview_request(slug, &title, request_body)
            .await
            .is_err(),
        "source accepted another user's duplicate request"
    );
    let failed = other
        .preview_request(slug, &format!("{title} failure"), request_body)
        .await
        .context("preview failed-delivery request")?;
    bridge
        .lock()
        .await
        .send(json!({"control":"fail_next_delivery"}))
        .await?;
    let failed = other
        .submit_request(failed, true)
        .await
        .context("submit failed-delivery request")?;
    ensure!(
        failed.delivery == RequesterDelivery::Unconfirmed,
        "failed request reported sent"
    );
    ensure!(
        other
            .preview_followup(
                &request.slug,
                incoming_id,
                "Fictional unauthorized follow-up"
            )
            .await
            .is_err(),
        "other requester was permitted"
    );
    let followup_body = "Please clarify the fictional response.";
    let followup = requester
        .preview_followup(&request.slug, incoming_id, followup_body)
        .await
        .context("preview followup")?;
    let delivery = requester
        .submit_followup(followup, true)
        .await
        .context("submit followup")?;
    ensure!(
        delivery == RequesterDelivery::SourceReportedSent,
        "followup notice missing"
    );
    let repeated = requester
        .preview_followup(&request.slug, incoming_id, followup_body)
        .await?;
    ensure!(
        matches!(
            requester.submit_followup(repeated, true).await,
            Err(RequesterError::DuplicateAttempt)
        ),
        "duplicate follow-up accepted"
    );
    let failed = requester
        .preview_followup(
            &request.slug,
            incoming_id,
            "Please clarify the fictional delivery failure.",
        )
        .await?;
    bridge
        .lock()
        .await
        .send(json!({"control":"fail_next_delivery"}))
        .await?;
    let delivery = requester.submit_followup(failed, true).await?;
    ensure!(
        delivery == RequesterDelivery::Unconfirmed,
        "failed followup reported sent"
    );
    bridge
        .lock()
        .await
        .send(json!({"control":"invalidate_session"}))
        .await?;
    ensure!(
        matches!(
            requester.read_thread(&request.slug).await,
            Err(RequesterError::SessionRequired)
        ),
        "invalidated session accepted"
    );
    requester
        .login(&email, &password)
        .await
        .context("login after revocation")?;
    requester.logout().await.context("final logout")?;
    ensure!(
        matches!(
            requester.read_thread(&request.slug).await,
            Err(RequesterError::SessionRequired)
        ),
        "logged-out session accepted"
    );
    let report = bridge
        .lock()
        .await
        .send(json!({"control":"report"}))
        .await?;
    ensure!(
        report["confirmed"] == true && report["request_count"] == 1,
        "user/request state mismatch"
    );
    ensure!(
        report["outgoing_count"] == 3 && report["incoming_count"] == 1,
        "message counts mismatch"
    );
    ensure!(
        report["outgoing_statuses"] == json!(["sent", "sent", "failed"]),
        "followup statuses mismatch"
    );
    ensure!(
        report["failed_request_statuses"] == json!(["failed"]),
        "request failure not recorded"
    );
    ensure!(
        report["duplicate_request_rejections"]
            .as_u64()
            .is_some_and(|count| count >= 1),
        "source duplicate notice missing"
    );
    ensure!(
        report["authority_mail_count"] == 2
            && report["test_mail"] == true
            && report["csrf_enabled"] == true
            && report["csrf_rejections"] == 1,
        "mail or csrf mismatch"
    );
    ensure!(
        report["attachment_sha256"][0] == sha256_hex(b"Synthetic attachment bytes"),
        "stored attachment mismatch"
    );
    let mut bridge = bridge.lock().await;
    ensure!(bridge.child.wait().await?.success(), "fixture failed");
    let summary = json!({"registration":true,"confirmation":true,"login":true,"logout":true,
        "request":true,"authority_response":true,"followup":true,"duplicate_prevention":true,
        "invalid_sessions":true,"wrong_owner_rejected":true,"attachment_sha256":sha256_hex(b"Synthetic attachment bytes"),
        "authority_mail_count":2,"csrf_enabled":true,"csrf_tamper_rejected":true,"delivery_failures_unconfirmed":true,
        "upstream_confirmation_replay":"not revoked by pinned upstream"});
    writeln!(std::io::stdout(), "{}", summary)?;
    Ok(())
}
