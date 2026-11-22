//! Pipe-only source transport for the actual CLI command dispatcher.
#![allow(dead_code)]

#[path = "../src/main.rs"]
mod cli;
pub use cli::{Commands, OutputFormat};

use fyi_core::sync::RequestEvidenceClient;
use serde_json::{json, Value};
use std::io::Write;

fn configure(client: RequestEvidenceClient) -> RequestEvidenceClient {
    client.with_sdk_fixture_transport(|request| async move {
        let url = request.url().clone();
        let query: Vec<_> = url.query_pairs().collect();
        anyhow::ensure!(
            request.method() == http::Method::GET
                && url.host_str() == Some("source.invalid")
                && query.len() == 1
                && query[0].0 == "k"
                && query[0].1 == "<injected-at-runtime>",
            "fixture only accepts the synthetic source and key"
        );
        let path = match url.query() {
            Some(query) => format!("{}?{query}", url.path()),
            None => url.path().to_owned(),
        };
        let encoding = request
            .headers()
            .get("accept-encoding")
            .map(|value| value.to_str())
            .transpose()?;
        {
            let stdout = std::io::stdout();
            let mut output = stdout.lock();
            serde_json::to_writer(
                &mut output,
                &json!({"method": request.method().as_str(), "path": path, "accept_encoding": encoding}),
            )?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
        let mut line = String::new();
        anyhow::ensure!(std::io::stdin().read_line(&mut line)? > 0, "fixture source closed");
        anyhow::ensure!(line.len() <= 4 * 1024 * 1024, "fixture response too large");
        let reply: Value = serde_json::from_str(&line)?;
        let status = reply["status"]
            .as_u64()
            .ok_or_else(|| anyhow::anyhow!("fixture status missing"))?;
        let body: Vec<u8> = serde_json::from_value(reply["body"].clone())?;
        let mut response = http::Response::builder().status(u16::try_from(status)?);
        for (name, value) in reply["headers"]
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("fixture headers missing"))?
        {
            anyhow::ensure!(
                matches!(name.as_str(), "content-type" | "content-length" | "content-encoding" | "etag"),
                "fixture header not allowed"
            );
            response = response.header(
                name,
                value.as_str().ok_or_else(|| anyhow::anyhow!("fixture header invalid"))?,
            );
        }
        let response = response.body(body)?;
        Ok((response.into(), url))
    })
}

fn main() {
    cli::run_stock_fixture(configure);
}
