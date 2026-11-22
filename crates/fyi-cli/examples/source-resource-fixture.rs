//! Socket-free source attachment through the actual CLI dispatcher.
#![allow(dead_code)]

#[path = "../src/main.rs"]
mod cli;
pub use cli::{Commands, OutputFormat};

use fyi_core::sync::SourceResourceEvidenceClient;

const PATH: &str = "/request/fictional/response/5/attach/1/document.pdf";
const BODY: &[u8] = b"%PDF-1.7\nfictional attachment\0\xff\n";

fn configure(client: SourceResourceEvidenceClient) -> SourceResourceEvidenceClient {
    client.with_sdk_fixture_transport(|request| async move {
        anyhow::ensure!(
            request.method() == reqwest::Method::GET
                && request.url().host_str() == Some("source.invalid")
                && request.url().path() == PATH
                && request.url().query().is_none(),
            "unexpected fixture request"
        );
        let url = request.url().clone();
        let response = http::Response::builder()
            .status(200)
            .version(http::Version::HTTP_2)
            .header("content-type", "application/pdf")
            .body(reqwest::Body::from(BODY.to_vec()))?;
        Ok((response.into(), url))
    })
}

fn main() {
    cli::run_resource_fixture(configure);
}
