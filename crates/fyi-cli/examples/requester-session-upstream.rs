//! Separately invoked requester CLI fixture; the normal entrypoint has no IPC hook.
#![allow(dead_code)]
#[path = "../src/main.rs"]
mod cli;
pub use cli::{Commands, OutputFormat};

use anyhow::{anyhow, ensure, Result};
use fyi_core::sync::RequesterClient;
use serde_json::{json, Value};
use std::io::Write;

fn configure(client: RequesterClient) -> RequesterClient {
    client.with_sdk_fixture_transport(|request| async move {
        let url = request.url().clone();
        ensure!(
            url.host_str() == Some("source.invalid"),
            "fixture origin mismatch"
        );
        let path = match url.query() {
            Some(query) => format!("{}?{query}", url.path()),
            None => url.path().to_owned(),
        };
        let body = request
            .body()
            .and_then(reqwest::Body::as_bytes)
            .unwrap_or_default();
        if request.method() == http::Method::POST {
            let mut encoded = url.clone();
            encoded.set_query(Some(std::str::from_utf8(body)?));
            for (name, value) in encoded.query_pairs() {
                if matches!(name.as_ref(), "user_signup[email]" | "user_signin[email]") {
                    ensure!(
                        value.ends_with("@example.invalid"),
                        "fixture email required"
                    );
                }
                if matches!(
                    name.as_ref(),
                    "user_signup[password]"
                        | "user_signup[password_confirmation]"
                        | "user_signin[password]"
                ) {
                    let expected = std::env::var("FYI_REQUESTER_FIXTURE_PASSWORD")?;
                    ensure!(
                        value == expected || value == "wrong-fictional-password",
                        "fixture password required"
                    );
                }
            }
        }
        let get_header = |name: &str| -> Result<Option<String>> {
            request
                .headers()
                .get(name)
                .map(|value| Ok(value.to_str()?.to_owned()))
                .transpose()
        };
        {
            let stdout = std::io::stdout();
            let mut out = stdout.lock();
            serde_json::to_writer(
                &mut out,
                &json!({"fixture_transport":true,
                "method": request.method().as_str(), "path":path, "body":body,
                "cookie":get_header("cookie")?, "content_type":get_header("content-type")?,
                "origin":get_header("origin")?}),
            )?;
            out.write_all(b"\n")?;
            out.flush()?;
        }
        let mut line = String::new();
        ensure!(
            std::io::stdin().read_line(&mut line)? > 0,
            "fixture source closed"
        );
        ensure!(line.len() < 8 * 1024 * 1024, "fixture response too large");
        let reply: Value = serde_json::from_str(&line)?;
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
    })
}

fn main() {
    cli::run_requester_fixture(configure);
}
