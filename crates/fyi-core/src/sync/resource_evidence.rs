//! Bounded public resource acquisitions with receipt-linked archives.

use super::{
    preflight_sync_pull_evidence, DbPool, SourceHttpError, SyncClient, SyncPullEvidencePaths,
};
use crate::acquisition_receipts::{
    canonical_json_bytes, verify_receipt, verify_receipt_raw_bytes, verify_receipt_result_bytes,
    write_evidence_bytes_atomic, write_receipt_atomic,
};
use crate::archive_format::HttpResource;
use crate::provenance::sha256_hex;
use crate::source_archive::{preflight_source_archive, write_source_archive, SourceArchivePaths};
use anyhow::{anyhow, ensure, Context, Result};
use reqwest::{header, StatusCode, Url};
use serde_json::json;
use std::future::Future;
use std::num::NonZeroU64;
use std::time::Duration;

/// The supported public source-resource routes.
#[derive(Clone, Copy, Debug)]
pub enum SourceResourceKind {
    RequestJson,
    RequestPage,
    Attachment,
    AuthorityFeed,
}

impl SourceResourceKind {
    fn name(self) -> &'static str {
        match self {
            Self::RequestJson => "request-json",
            Self::RequestPage => "request-page",
            Self::Attachment => "attachment",
            Self::AuthorityFeed => "authority-feed",
        }
    }

    fn max_bytes(self) -> u64 {
        match self {
            Self::RequestJson | Self::RequestPage | Self::AuthorityFeed => 16 * 1024 * 1024,
            Self::Attachment => 50 * 1024 * 1024,
        }
    }
}

fn resource_url(base: &Url, path: &str, kind: SourceResourceKind) -> Result<Url> {
    ensure!(
        path.starts_with('/') && !path.starts_with("//"),
        "resource path must be root-relative"
    );
    let mut bytes = path.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let high = bytes
                .next()
                .and_then(|value| char::from(value).to_digit(16));
            let low = bytes
                .next()
                .and_then(|value| char::from(value).to_digit(16));
            let value = high.zip(low).map(|(high, low)| (high << 4) | low);
            ensure!(
                value.is_some_and(|value| value >= 0x20
                    && value != 0x7f
                    && value != u32::from(b'%')),
                "invalid or unsafe resource path encoding"
            );
        }
    }
    let url =
        super::requester::local_url(base, path).map_err(|_| anyhow!("invalid resource path"))?;
    match kind {
        SourceResourceKind::RequestJson => {
            let slug = url
                .path()
                .strip_prefix("/request/")
                .and_then(|value| value.strip_suffix(".json"))
                .unwrap_or("");
            ensure!(
                super::requester::valid_slug(slug) && url.query().is_none(),
                "invalid request-JSON path"
            );
        }
        SourceResourceKind::RequestPage => {
            let slug = url.path().strip_prefix("/request/").unwrap_or("");
            ensure!(
                super::requester::valid_slug(slug) && url.query().is_none(),
                "invalid request-page path"
            );
        }
        SourceResourceKind::Attachment => {
            ensure!(
                (url.path().starts_with("/request/")
                    && url.path().contains("/attach/")
                    && !url.path().contains("/attach/html/"))
                    || url.path().starts_with("/attachments/"),
                "invalid attachment path"
            );
            ensure!(
                matches!(url.query(), None | Some("cookie_passthrough=1")),
                "invalid attachment query"
            );
        }
        SourceResourceKind::AuthorityFeed => {
            let slug = url.path().strip_prefix("/feed/body/").unwrap_or("");
            ensure!(
                super::read_contract::is_source_slug(slug) && url.query().is_none(),
                "invalid authority-feed path"
            );
        }
    }
    Ok(url)
}

/// A guarded, redirect-free client for an explicitly selected public resource.
pub struct SourceResourceEvidenceClient {
    client: SyncClient,
    max_response_bytes: Option<NonZeroU64>,
}

impl SourceResourceEvidenceClient {
    pub fn new(base_url: &str) -> Result<Self> {
        let identity = crate::agent_runtime::ClientIdentity::default_identity(None)?;
        let http = super::request_evidence::capture_http(&identity)?;
        Ok(Self {
            client: SyncClient::with_http_client_and_identity(base_url, http, identity)?,
            max_response_bytes: None,
        })
    }

    /// Lower the per-resource cap to the budget available to the caller.
    pub fn with_max_response_bytes(mut self, limit: NonZeroU64) -> Self {
        self.max_response_bytes = Some(limit);
        self
    }

    /// Install the explicitly selected in-process transport for offline fixtures.
    #[cfg(feature = "sdk-regression-fixture")]
    #[doc(hidden)]
    pub fn with_sdk_fixture_transport<F, Fut>(mut self, transport: F) -> Self
    where
        F: Fn(reqwest::Request) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(reqwest::Response, Url)>> + Send + 'static,
    {
        self.client = self.client.with_sdk_fixture_transport(transport);
        self
    }

    pub fn with_shared_pacing(
        mut self,
        db: DbPool,
        name: impl Into<String>,
        interval: Duration,
    ) -> Self {
        self.client = self.client.with_shared_pacing(db, name, interval);
        self
    }

    /// Validate a public route before opening a pacing database or source.
    pub fn validate_path(&self, path: &str, kind: SourceResourceKind) -> Result<()> {
        resource_url(&self.client.base_url, path, kind).map(|_| ())
    }

    /// Acquire one public resource; all output paths must be fresh.
    pub async fn fetch(
        &self,
        path: &str,
        kind: SourceResourceKind,
        paths: &SyncPullEvidencePaths<'_>,
        archive: &SourceArchivePaths<'_>,
    ) -> Result<()> {
        self.fetch_using(path, kind, paths, archive, |request| {
            self.client.execute_guarded_request(request)
        })
        .await
    }

    async fn fetch_using<F, Fut>(
        &self,
        path: &str,
        kind: SourceResourceKind,
        paths: &SyncPullEvidencePaths<'_>,
        archive: &SourceArchivePaths<'_>,
        execute: F,
    ) -> Result<()>
    where
        F: FnOnce(reqwest::Request) -> Fut,
        Fut: Future<Output = Result<(reqwest::Response, Url)>>,
    {
        let url = resource_url(&self.client.base_url, path, kind)?;
        preflight_sync_pull_evidence(paths, None)?;
        preflight_source_archive(archive, &[paths.raw, paths.result, paths.receipt])?;
        let started = crate::time_util::now_rfc3339_millis_z();
        let max_response_bytes = self
            .max_response_bytes
            .map_or(kind.max_bytes(), |limit| kind.max_bytes().min(limit.get()));
        let response = self
            .client
            .send_guarded_with_limits_using(
                self.client
                    .http
                    .get(url.clone())
                    .header(header::ACCEPT_ENCODING, "identity"),
                Some(max_response_bytes),
                false,
                "source_resource_evidence",
                execute,
            )
            .await
            .map_err(|_| {
                anyhow!("source resource exchange incomplete; no receipt was published")
            })?;
        ensure!(
            response.final_url == url,
            "source resource response URL differs from its request"
        );
        let status = response.source_status;
        let success = status == StatusCode::OK;
        let mut safe_url = url;
        if safe_url.query().is_some() {
            safe_url.set_query(Some("REDACTED"));
        }
        safe_url.set_fragment(None);
        let headers = response
            .headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.as_bytes().to_vec()))
            .collect::<Vec<_>>();
        let captured_at = crate::time_util::parse_strict_rfc3339_utc(&response.retrieved_at)
            .map_err(|error| anyhow!("invalid observed capture time: {error}"))?;
        let raw = response.body;
        let result = canonical_json_bytes(&json!({
            "schema": "urn:fyi-cli:source-resource-result:1",
            "kind": kind.name(), "status": if success { "succeeded" } else { "failed" },
            "bytes": raw.len(), "sha256": sha256_hex(&raw),
        }))?;
        let limiter = self.client.shared_pacing.as_ref();
        let mut receipt = json!({
            "schema": "urn:fyi-cli:acquisition-receipt", "schema_version": "1.0.0",
            "command": "fetch-source-resource", "adapter": {"id": "alaveteli-source-resource", "version": env!("CARGO_PKG_VERSION")},
            "source": {"url": safe_url.as_str()},
            "request_bounds": {"kind": kind.name(), "max_response_bytes": max_response_bytes, "redirects": 0, "retries": 0},
            "started_at": started, "completed_at": crate::time_util::now_rfc3339_millis_z(),
            "status": if success { "succeeded" } else { "failed" },
            "responses": [{"url": safe_url.as_str(), "status": status.as_u16(), "bytes": raw.len(), "sha256": sha256_hex(&raw), "attempts": 1, "retry_delays_seconds": []}],
            "totals": {"requests": 1, "bytes": raw.len(), "retries": 0},
            "rate_limit": {"name": limiter.map(|shared| &shared.name), "minimum_interval_seconds": limiter.map(|shared| shared.minimum_interval.as_secs_f64())},
            "checkpoint": {"before_sha256": null, "after_sha256": null},
            "result": {"representation": "canonical_result_projection", "media_type": "application/json", "bytes": result.len(), "sha256": sha256_hex(&result)},
        });
        if !success {
            receipt["failure"] = json!({"type": "SourceResourceFetchFailed"});
        }
        receipt["receipt_sha256"] = json!(sha256_hex(&canonical_json_bytes(&receipt)?));
        verify_receipt(&receipt)?;
        verify_receipt_raw_bytes(&receipt, &raw)?;
        verify_receipt_result_bytes(&receipt, &result)?;
        preflight_sync_pull_evidence(paths, None)
            .context("resource evidence changed during acquisition")?;
        preflight_source_archive(archive, &[paths.raw, paths.result, paths.receipt])?;
        write_evidence_bytes_atomic(paths.raw, &raw)?;
        write_evidence_bytes_atomic(paths.result, &result)?;
        write_receipt_atomic(paths.receipt, &receipt)?;
        write_source_archive(
            &receipt,
            &HttpResource {
                kind: "source-response",
                url: &safe_url,
                status: status.as_u16(),
                headers: &headers,
                payload: &raw,
                captured_at,
                http_version: response.version,
            },
            archive,
        )?;
        if !success {
            return Err(SourceHttpError::new(status.as_u16()).into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn public_resources_preserve_observed_bytes() {
        for (kind, path, body) in [
            (
                SourceResourceKind::RequestJson,
                "/request/123.json",
                b"{\"id\":123}".as_slice(),
            ),
            (
                SourceResourceKind::RequestPage,
                "/request/fictional",
                b"<p>fictional</p>".as_slice(),
            ),
            (
                SourceResourceKind::Attachment,
                "/request/fictional/response/5/attach/1/a.pdf",
                b"%PDF\x00\xff".as_slice(),
            ),
            (
                SourceResourceKind::AuthorityFeed,
                "/feed/body/fictional-agency",
                b"<rss version=\"2.0\"><channel><title>Fictional agency</title><item><link>https://source.example.test/request/123</link></item></channel></rss>\n".as_slice(),
            ),
        ] {
            let root =
                tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
            let raw = root.path().join("response.raw");
            let result = root.path().join("result.json");
            let receipt = root.path().join("receipt.json");
            let wacz = root.path().join("capture.wacz");
            let link = root.path().join("link.json");
            let paths = SyncPullEvidencePaths {
                raw: &raw,
                result: &result,
                receipt: &receipt,
            };
            let archive = crate::source_archive::SourceArchivePaths {
                wacz: &wacz,
                link: &link,
            };
            let client = SourceResourceEvidenceClient::new("https://source.example.test").unwrap();
            client.client.middleware.lock().await.pacing.current_delay = std::time::Duration::ZERO;
            client
                .fetch_using(path, kind, &paths, &archive, |request| async move {
                    assert_eq!(request.method(), reqwest::Method::GET);
                    assert_eq!(request.url().path(), path);
                    let url = request.url().clone();
                    let response = http::Response::builder()
                        .status(200)
                        .version(http::Version::HTTP_2)
                        .header("content-type", "application/octet-stream")
                        .body(reqwest::Body::from(body.to_vec()))?;
                    Ok((response.into(), url))
                })
                .await
                .unwrap();
            assert_eq!(fs::read(&raw).unwrap(), body);
            let receipt =
                crate::receipt_wire::parse_receipt_bytes(&fs::read(&receipt).unwrap()).unwrap();
            crate::acquisition_receipts::verify_receipt_raw_bytes(&receipt, body).unwrap();
            crate::acquisition_receipts::verify_receipt_result_bytes(
                &receipt,
                &fs::read(result).unwrap(),
            )
            .unwrap();
            crate::source_archive::verify_source_archive(&receipt, &wacz, &link).unwrap();
        }
    }

    #[tokio::test]
    async fn public_response_limit_applies_before_any_evidence_is_published() {
        let root = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let paths = SyncPullEvidencePaths {
            raw: &root.path().join("raw"),
            result: &root.path().join("result"),
            receipt: &root.path().join("receipt"),
        };
        let archive = SourceArchivePaths {
            wacz: &root.path().join("capture.wacz"),
            link: &root.path().join("link"),
        };
        let client = SourceResourceEvidenceClient::new("https://source.example.test")
            .unwrap()
            .with_max_response_bytes(std::num::NonZeroU64::new(3).unwrap());
        let attempt = |body: &'static str| {
            client.fetch_using(
                "/request/fictional",
                SourceResourceKind::RequestPage,
                &paths,
                &archive,
                move |request| async move {
                    let response = http::Response::builder().body(reqwest::Body::from(body))?;
                    Ok((response.into(), request.url().clone()))
                },
            )
        };
        assert!(attempt("four").await.is_err());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
        attempt("fit").await.unwrap();
        let receipt =
            crate::receipt_wire::parse_receipt_bytes(&fs::read(paths.receipt).unwrap()).unwrap();
        assert_eq!(receipt["request_bounds"]["max_response_bytes"], 3);
        assert_eq!(fs::read(paths.raw).unwrap(), b"fit");
    }

    #[tokio::test]
    async fn unsafe_paths_fail_before_source_or_file_io() {
        let root = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let paths = SyncPullEvidencePaths {
            raw: &root.path().join("raw"),
            result: &root.path().join("result"),
            receipt: &root.path().join("receipt"),
        };
        let archive = crate::source_archive::SourceArchivePaths {
            wacz: &root.path().join("x.wacz"),
            link: &root.path().join("link"),
        };
        let client = SourceResourceEvidenceClient::new("https://source.example.test").unwrap();
        assert!(client
            .validate_path(
                "/attachments/report%20one.pdf?cookie_passthrough=1",
                SourceResourceKind::Attachment
            )
            .is_ok());
        let calls = AtomicUsize::new(0);
        for path in [
            "https://other.example.test/attachments/x",
            "/attachments/../secret",
            "/attachments/%2fsecret",
            "/attachments/%252e%252e/secret",
            "/attachments/%00secret",
            "/attachments/%zz",
            "/attachments/a?token=secret",
            "/request/fictional",
            "/admin/attach/secret",
            "/request/fictional/response/5/attach/html/1/a.pdf",
        ] {
            assert!(client
                .fetch_using(
                    path,
                    SourceResourceKind::Attachment,
                    &paths,
                    &archive,
                    |request| {
                        calls.fetch_add(1, Ordering::SeqCst);
                        async move {
                            Ok((
                                http::Response::builder()
                                    .body(reqwest::Body::from("unused"))?
                                    .into(),
                                request.url().clone(),
                            ))
                        }
                    }
                )
                .await
                .is_err());
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert!(fs::read_dir(root.path()).unwrap().next().is_none());
    }

    #[test]
    fn request_json_requires_an_unambiguous_public_route() {
        let client = SourceResourceEvidenceClient::new("https://source.example.test").unwrap();
        for path in ["/request/123.json", "/request/fictional_request.json"] {
            assert!(client
                .validate_path(path, SourceResourceKind::RequestJson)
                .is_ok());
        }
        for path in [
            "/request/.json",
            "/request/123",
            "/request/123.json?key=secret",
            "/request/123.json#fragment",
            "/request/123/other.json",
            "/request/%2e%2e.json",
            "//other.example.test/request/123.json",
        ] {
            assert!(
                client
                    .validate_path(path, SourceResourceKind::RequestJson)
                    .is_err(),
                "accepted {path}"
            );
        }
    }

    #[test]
    fn authority_feed_requires_one_canonical_slug() {
        let client = SourceResourceEvidenceClient::new("https://source.example.test").unwrap();
        let kind = SourceResourceKind::AuthorityFeed;
        assert!(client
            .validate_path("/feed/body/fictional-agency", kind)
            .is_ok());
        for path in [
            "/feed/body/",
            "/feed/body/fictional-agency/extra",
            "/feed/body/fictional-agency?token=secret",
            "/feed/body/fictional-agency#fragment",
            "/feed/body/%66ictional-agency",
            "//elsewhere.example.test/feed/body/fictional-agency",
        ] {
            assert!(client.validate_path(path, kind).is_err(), "accepted {path}");
        }
    }

    #[tokio::test]
    async fn redirect_is_recorded_but_not_followed() {
        let root = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let paths = SyncPullEvidencePaths {
            raw: &root.path().join("raw"),
            result: &root.path().join("result"),
            receipt: &root.path().join("receipt"),
        };
        let archive = SourceArchivePaths {
            wacz: &root.path().join("capture.wacz"),
            link: &root.path().join("link"),
        };
        let calls = AtomicUsize::new(0);
        let client = SourceResourceEvidenceClient::new("https://source.example.test").unwrap();
        let outcome = client
            .fetch_using(
                "/attachments/a.pdf",
                SourceResourceKind::Attachment,
                &paths,
                &archive,
                |request| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    async move {
                        let url = request.url().clone();
                        let response = http::Response::builder()
                            .status(302)
                            .header("location", "https://other.example.test/secret")
                            .body(reqwest::Body::from("redirect"))?;
                        Ok((response.into(), url))
                    }
                },
            )
            .await;
        assert!(outcome.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let receipt =
            crate::receipt_wire::parse_receipt_bytes(&fs::read(paths.receipt).unwrap()).unwrap();
        assert_eq!(receipt["status"], "failed");
        assert_eq!(receipt["responses"][0]["status"], 302);
        crate::source_archive::verify_source_archive(&receipt, archive.wacz, archive.link).unwrap();
    }

    #[tokio::test]
    async fn unsolicited_partial_response_never_claims_a_complete_attachment() {
        let root = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let paths = SyncPullEvidencePaths {
            raw: &root.path().join("raw"),
            result: &root.path().join("result"),
            receipt: &root.path().join("receipt"),
        };
        let archive = SourceArchivePaths {
            wacz: &root.path().join("capture.wacz"),
            link: &root.path().join("link"),
        };
        let client = SourceResourceEvidenceClient::new("https://source.example.test").unwrap();
        let outcome = client
            .fetch_using(
                "/attachments/a.pdf",
                SourceResourceKind::Attachment,
                &paths,
                &archive,
                |request| async move {
                    let url = request.url().clone();
                    let response = http::Response::builder()
                        .status(206)
                        .header("content-range", "bytes 0-2/20")
                        .body(reqwest::Body::from("part"))?;
                    Ok((response.into(), url))
                },
            )
            .await;
        assert!(outcome.is_err());
        let receipt =
            crate::receipt_wire::parse_receipt_bytes(&fs::read(paths.receipt).unwrap()).unwrap();
        assert_eq!(receipt["status"], "failed");
        assert_eq!(receipt["responses"][0]["status"], 206);
        crate::source_archive::verify_source_archive(&receipt, archive.wacz, archive.link).unwrap();
    }
}
