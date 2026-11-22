//! Socket-free source attachment through the actual CLI dispatcher.
#![allow(dead_code)]

#[path = "../src/main.rs"]
mod cli;
pub use cli::{Commands, OutputFormat};

use fyi_core::sync::SourceResourceEvidenceClient;

const PATH: &str = "/request/fictional/response/5/attach/1/document.pdf";
const BODY: &[u8] = b"%PDF-1.7\nfictional attachment\0\xff\n";
const CAPTURE_FIXTURE: &str =
    include_str!("../../../conformance/archive/source-capture-fixture-v1.json");

fn configure(client: SourceResourceEvidenceClient) -> SourceResourceEvidenceClient {
    client.with_sdk_fixture_transport(|request| async move {
        anyhow::ensure!(
            request.method() == reqwest::Method::GET
                && request.url().host_str() == Some("source.invalid")
                && request.url().query().is_none(),
            "unexpected fixture request"
        );
        let (content_type, body) = if request.url().path() == PATH {
            ("application/pdf".to_string(), BODY.to_vec())
        } else {
            let fixture: serde_json::Value = serde_json::from_str(CAPTURE_FIXTURE)?;
            let item = fixture["responses"]
                .as_array()
                .and_then(|items| {
                    items
                        .iter()
                        .find(|item| item["path"] == request.url().path())
                })
                .ok_or_else(|| anyhow::anyhow!("unknown fixture path"))?;
            let content_type = item["content_type"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("fixture content type missing"))?
                .to_string();
            let body = item["body"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("fixture body missing"))?
                .as_bytes()
                .to_vec();
            (content_type, body)
        };
        let url = request.url().clone();
        let response = http::Response::builder()
            .status(200)
            .version(http::Version::HTTP_2)
            .header("content-type", content_type)
            .body(reqwest::Body::from(body))?;
        Ok((response.into(), url))
    })
}

fn main() {
    cli::run_resource_fixture(configure);
}
