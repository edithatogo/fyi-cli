//! Fresh sync pulls with immutable response evidence and optional WACZ output.

use super::*;
use crate::acquisition_receipts::{
    canonical_json_bytes, sanitize_for_receipt, verify_receipt,
    verify_receipt_concatenated_raw_bytes, verify_receipt_raw_bytes, verify_receipt_result_bytes,
    write_evidence_bytes_atomic, write_receipt_atomic, CONCATENATED_RESPONSE_ENCODING,
};
use crate::archive_format::HttpResource;
use crate::provenance::sha256_hex;
use crate::source_archive::{preflight_source_archive, SourceArchiveDraft, SourceArchivePaths};
use anyhow::{bail, ensure, Context, Result};
use serde_json::json;
use std::fs;
use std::future::Future;
use std::path::{Component, Path, PathBuf};

const MAX_RESPONSE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_FEED_REQUESTS: usize = 100;

/// Separate immutable files for observed source responses and their result.
pub struct SyncPullEvidencePaths<'a> {
    pub raw: &'a Path,
    pub result: &'a Path,
    pub receipt: &'a Path,
}

fn absolute_path(path: &Path) -> Result<PathBuf> {
    let path = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            component => normalized.push(component.as_os_str()),
        }
    }
    Ok(normalized)
}

fn reject_symlinks(path: &Path) -> Result<()> {
    let absolute = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()?.join(path)
    };
    for ancestor in absolute.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) => ensure!(
                !metadata.file_type().is_symlink(),
                "refusing symlink in sync evidence path"
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Reject collisions and existing evidence before a database or source is opened.
pub fn preflight_sync_pull_evidence(
    paths: &SyncPullEvidencePaths<'_>,
    database: Option<&Path>,
) -> Result<()> {
    let outputs = [paths.raw, paths.result, paths.receipt];
    let mut normalized = Vec::with_capacity(4);
    for path in outputs.into_iter().chain(database) {
        reject_symlinks(path)?;
        let value = absolute_path(path)?;
        ensure!(
            normalized
                .iter()
                .all(|other: &PathBuf| { !value.starts_with(other) && !other.starts_with(&value) }),
            "sync database and evidence paths must be distinct and non-overlapping"
        );
        normalized.push(value);
    }
    if database.is_some() {
        let database = normalized.last().context("database path is missing")?;
        for suffix in ["-wal", "-shm", "-journal"] {
            let mut sidecar = database.as_os_str().to_owned();
            sidecar.push(suffix);
            let sidecar = PathBuf::from(sidecar);
            ensure!(
                normalized[..3]
                    .iter()
                    .all(|path| { !path.starts_with(&sidecar) && !sidecar.starts_with(path) }),
                "sync evidence path overlaps a database sidecar"
            );
        }
    }
    for path in outputs {
        ensure!(
            path.file_name().is_some(),
            "sync evidence path must name a file"
        );
        match fs::symlink_metadata(path) {
            Ok(_) => bail!("sync evidence path already exists; choose fresh files"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        reject_symlinks(path)?;
    }
    Ok(())
}

/// A dedicated client whose transport does not follow redirects, decode bodies,
/// reuse a cached response or retry a request.
pub struct SyncPullEvidenceClient {
    client: SyncClient,
}

pub(super) struct SyncPullResponse {
    pub(super) status: StatusCode,
    pub(super) url: Url,
    pub(super) headers: header::HeaderMap,
    pub(super) body: Vec<u8>,
    pub(super) version: reqwest::Version,
    pub(super) captured_at: time::OffsetDateTime,
}

fn require_complete_response(status: StatusCode, headers: &header::HeaderMap) -> Result<()> {
    ensure!(
        status == StatusCode::OK,
        "sync source returned a status other than 200"
    );
    for value in headers.get_all(header::CONTENT_ENCODING) {
        let encoding = value.to_str().context("invalid source content encoding")?;
        ensure!(
            encoding
                .split(',')
                .all(|part| part.trim().eq_ignore_ascii_case("identity")),
            "unsupported sync content encoding"
        );
    }
    Ok(())
}

#[derive(Default)]
struct FeedResponses {
    raw: Vec<u8>,
    responses: Vec<Value>,
    archive: Option<SourceArchiveDraft>,
    incomplete: bool,
}

impl FeedResponses {
    async fn observe<F, Fut>(&mut self, url: Url, fetch: &mut F) -> Result<Vec<u8>>
    where
        F: FnMut(Url, u64) -> Fut,
        Fut: Future<Output = Result<SyncPullResponse>>,
    {
        let remaining = MAX_RESPONSE_BYTES - self.raw.len() as u64;
        ensure!(remaining > 0, "sync feed response byte budget exhausted");
        self.incomplete = true;
        let response = fetch(url.clone(), remaining)
            .await
            .map_err(|_| anyhow!("sync feed source exchange incomplete"))?;
        ensure!(
            response.url == url && response.body.len() as u64 <= remaining,
            "sync feed response differs from its approved request bounds"
        );
        let response_url = sanitize_for_receipt(&url)?;
        if let Some(archive) = &mut self.archive {
            let headers = response
                .headers
                .iter()
                .map(|(name, value)| (name.to_string(), value.as_bytes().to_vec()))
                .collect::<Vec<_>>();
            archive.append(&HttpResource {
                kind: "source-response",
                url: &Url::parse(&response_url)?,
                status: response.status.as_u16(),
                headers: &headers,
                payload: &response.body,
                captured_at: response.captured_at,
                http_version: response.version,
            })?;
        }
        self.responses.push(json!({
            "url": response_url, "status": response.status.as_u16(),
            "bytes": response.body.len(), "sha256": sha256_hex(&response.body),
            "attempts": 1, "retry_delays_seconds": [],
        }));
        self.raw.extend_from_slice(&response.body);
        self.incomplete = false;
        require_complete_response(response.status, &response.headers)?;
        Ok(response.body)
    }
}

fn capture_http(identity: &crate::agent_runtime::ClientIdentity) -> Result<Client> {
    identity.validate()?;
    Client::builder()
        .user_agent(identity.user_agent())
        .timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd()
        .build()
        .context("failed to build sync evidence client")
}

/// Represent the effective incremental cursor without retaining its source text.
/// The canonical snapshot, including an absent cursor, is the checkpoint preimage.
fn boundary_snapshot(boundary: Option<&str>) -> Result<Value> {
    ensure!(
        boundary.is_none_or(|value| value.len() <= 4096),
        "stored sync boundary exceeds the byte limit"
    );
    Ok(json!({
        "schema": "urn:fyi-cli:sync-boundary:1",
        "updated_since_sha256": boundary
            .filter(|value| !value.trim().is_empty())
            .map(|value| sha256_hex(value.as_bytes())),
    }))
}

impl SyncPullEvidenceClient {
    pub fn new(base_url: &str) -> Result<Self> {
        let identity = crate::agent_runtime::ClientIdentity::default_identity(None)?;
        let http = capture_http(&identity)?;
        Ok(Self {
            client: SyncClient::with_http_client_and_identity(base_url, http, identity)?,
        })
    }

    /// Capture one complete response, apply parsed updates, then publish a receipt.
    /// An incomplete response has no v1 representation and produces no receipt.
    ///
    /// The saved projection carries redacted before/after cursor snapshots whose
    /// canonical hashes populate the receipt checkpoint. They describe observed
    /// database state, including after partial application; they do not make the
    /// per-record updates atomic. A failed final cursor read leaves only the raw
    /// response, never a completed receipt. Parsed rate-limit signals are recorded
    /// separately from retries; this client does not retry or claim observed waits.
    pub async fn pull(&self, db: &DbPool, paths: &SyncPullEvidencePaths<'_>) -> Result<PullReport> {
        self.pull_using(db, paths, |url| self.fetch_response(url))
            .await
    }

    /// Pull once and archive its observed response alongside the receipt.
    pub async fn pull_with_archive(
        &self,
        db: &DbPool,
        paths: &SyncPullEvidencePaths<'_>,
        archive: &SourceArchivePaths<'_>,
    ) -> Result<PullReport> {
        self.pull_using_archive(db, paths, Some(archive), |url| self.fetch_response(url))
            .await
    }

    async fn fetch_response(&self, url: Url) -> Result<SyncPullResponse> {
        self.fetch_response_bounded(url, MAX_RESPONSE_BYTES).await
    }

    async fn fetch_response_bounded(&self, url: Url, max_bytes: u64) -> Result<SyncPullResponse> {
        let response = self
            .client
            .send_guarded_with_limits(
                self.client
                    .http
                    .get(url)
                    .header(header::ACCEPT_ENCODING, "identity"),
                Some(max_bytes),
                false,
                "sync_pull_evidence",
            )
            .await?;
        Ok(SyncPullResponse {
            version: response.version,
            captured_at: time::OffsetDateTime::now_utc(),
            status: response.source_status,
            url: response.final_url,
            headers: response.headers,
            body: response.body,
        })
    }

    /// Validate the watched feed before opening the application database.
    pub fn validate_feed_url(&self, feed_url: &str) -> Result<Url> {
        let url = Url::parse(feed_url).map_err(|_| anyhow!("invalid watched feed URL"))?;
        ensure!(
            url.origin() == self.client.base_url.origin()
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none(),
            "watched feed must be on the configured source origin without credentials or fragments"
        );
        Ok(url)
    }

    /// Capture the incremental list, watched feed and its selected request bodies.
    pub async fn pull_feed(
        &self,
        db: &DbPool,
        feed_url: &str,
        paths: &SyncPullEvidencePaths<'_>,
    ) -> Result<Vec<PullReport>> {
        self.pull_feed_using(db, feed_url, paths, None, |url, limit| {
            self.fetch_response_bounded(url, limit)
        })
        .await
    }

    /// Include the watched-feed responses in one receipt-linked WACZ.
    pub async fn pull_feed_with_archive(
        &self,
        db: &DbPool,
        feed_url: &str,
        paths: &SyncPullEvidencePaths<'_>,
        archive: &SourceArchivePaths<'_>,
    ) -> Result<Vec<PullReport>> {
        self.pull_feed_using(db, feed_url, paths, Some(archive), |url, limit| {
            self.fetch_response_bounded(url, limit)
        })
        .await
    }

    async fn pull_feed_using<F, Fut>(
        &self,
        db: &DbPool,
        feed_url: &str,
        paths: &SyncPullEvidencePaths<'_>,
        archive: Option<&SourceArchivePaths<'_>>,
        mut fetch: F,
    ) -> Result<Vec<PullReport>>
    where
        F: FnMut(Url, u64) -> Fut,
        Fut: Future<Output = Result<SyncPullResponse>>,
    {
        let feed_url = self.validate_feed_url(feed_url)?;
        preflight_sync_pull_evidence(paths, None)?;
        let protected = [paths.raw, paths.result, paths.receipt];
        if let Some(archive) = archive {
            preflight_source_archive(archive, &protected)?;
        }
        let mut captures = FeedResponses {
            archive: archive.map(SourceArchiveDraft::new).transpose()?,
            ..FeedResponses::default()
        };
        let since = db.get_latest_sync_timestamp().await?;
        let before = boundary_snapshot(since.as_deref())?;
        let mut list_url = self.client.base_url.join("api/v2/request.json")?;
        if let Some(since) = since.as_deref().filter(|value| !value.trim().is_empty()) {
            list_url
                .query_pairs_mut()
                .append_pair("updated_since", since);
        }
        let started = now_rfc3339_millis_z();
        let acquired: Result<_> = async {
            let list = captures.observe(list_url, &mut fetch).await?;
            let incremental = parse_request_list(serde_json::from_slice(&list)?)?;
            let feed = captures.observe(feed_url.clone(), &mut fetch).await?;
            let ids = request_ids_from_feed(std::str::from_utf8(&feed)?);
            ensure!(
                ids.len() <= MAX_FEED_REQUESTS,
                "watched feed exceeds the request limit"
            );
            let mut watched = Vec::with_capacity(ids.len());
            for id in ids {
                ensure!(id > 0, "watched feed contains an invalid request ID");
                let url = self
                    .client
                    .base_url
                    .join(&format!("api/v2/request/{id}.json"))?;
                let body = captures.observe(url, &mut fetch).await?;
                let request: AlaveteliRequest = serde_json::from_slice(&body)?;
                ensure!(
                    request.id == id,
                    "watched request response has a different ID"
                );
                watched.push(request);
            }
            Ok([("api", incremental), ("feed", watched)])
        }
        .await;
        ensure!(
            !captures.incomplete && !captures.responses.is_empty(),
            "sync feed exchange incomplete; no receipt was published"
        );
        preflight_sync_pull_evidence(paths, None)?;
        if let Some(archive) = archive {
            preflight_source_archive(archive, &protected)?;
        }
        write_evidence_bytes_atomic(paths.raw, &captures.raw)?;

        let outcome: Result<Vec<PullReport>> = async {
            let mut reports = Vec::with_capacity(2);
            for (source, requests) in acquired? {
                let applied = apply_remote_requests(db, &requests).await?;
                reports.push(PullReport {
                    fetched: requests.len(),
                    applied,
                    source: source.to_string(),
                });
            }
            Ok(reports)
        }
        .await;

        let after = boundary_snapshot(db.get_latest_sync_timestamp().await?.as_deref())?;
        let before_sha256 = sha256_hex(&canonical_json_bytes(&before)?);
        let after_sha256 = sha256_hex(&canonical_json_bytes(&after)?);
        let reports = outcome.as_ref().ok().map(|reports| {
            reports.iter().map(|report| {
            json!({"source": report.source, "fetched": report.fetched, "applied": report.applied})
        }).collect::<Vec<_>>()
        });
        let status = if outcome.is_ok() {
            "succeeded"
        } else {
            "failed"
        };
        let result = canonical_json_bytes(&json!({
            "schema": "urn:fyi-cli:sync-pull-feed-result:1", "status": status, "reports": reports,
            "checkpoint": {"before": before, "after": after},
        }))?;
        let mut receipt = json!({
            "schema": "urn:fyi-cli:acquisition-receipt", "schema_version": "1.0.0",
            "command": "sync-pull-feed", "adapter": {"id": "alaveteli-sync", "version": env!("CARGO_PKG_VERSION")},
            "source": {"url": sanitize_for_receipt(&feed_url)?},
            "request_bounds": {"raw_encoding": CONCATENATED_RESPONSE_ENCODING, "max_response_bytes": MAX_RESPONSE_BYTES, "max_feed_requests": MAX_FEED_REQUESTS, "redirects": 0, "retries": 0},
            "started_at": started, "completed_at": now_rfc3339_millis_z(), "status": status,
            "totals": {"requests": captures.responses.len(), "bytes": captures.raw.len(), "retries": 0},
            "responses": captures.responses,
            "rate_limit": {"name": null, "minimum_interval_seconds": null},
            "checkpoint": {"before_sha256": before_sha256, "after_sha256": after_sha256},
            "result": {"representation": "canonical_result_projection", "media_type": "application/json", "bytes": result.len(), "sha256": sha256_hex(&result)},
        });
        if outcome.is_err() {
            receipt["failure"] = json!({"type": "SyncFeedPullFailed"});
        }
        receipt["receipt_sha256"] = json!(sha256_hex(&canonical_json_bytes(&receipt)?));
        verify_receipt_concatenated_raw_bytes(&receipt, &captures.raw)?;
        verify_receipt_result_bytes(&receipt, &result)?;
        write_evidence_bytes_atomic(paths.result, &result)?;
        write_receipt_atomic(paths.receipt, &receipt)?;
        if let Some(archive) = archive {
            captures
                .archive
                .context("sync feed archive draft is missing")?
                .publish(&receipt, archive)?;
        }
        outcome
    }

    pub(super) async fn pull_using<F, Fut>(
        &self,
        db: &DbPool,
        paths: &SyncPullEvidencePaths<'_>,
        fetch: F,
    ) -> Result<PullReport>
    where
        F: FnOnce(Url) -> Fut,
        Fut: Future<Output = Result<SyncPullResponse>>,
    {
        self.pull_using_archive(db, paths, None, fetch).await
    }

    async fn pull_using_archive<F, Fut>(
        &self,
        db: &DbPool,
        paths: &SyncPullEvidencePaths<'_>,
        archive: Option<&SourceArchivePaths<'_>>,
        fetch: F,
    ) -> Result<PullReport>
    where
        F: FnOnce(Url) -> Fut,
        Fut: Future<Output = Result<SyncPullResponse>>,
    {
        preflight_sync_pull_evidence(paths, None)?;
        if let Some(archive) = archive {
            preflight_source_archive(archive, &[paths.raw, paths.result, paths.receipt])?;
        }
        let since = db.get_latest_sync_timestamp().await?;
        let before = boundary_snapshot(since.as_deref())?;
        let since_digest = before["updated_since_sha256"].clone();
        let mut url = self.client.base_url.join("api/v2/request.json")?;
        if let Some(since) = since.as_deref().filter(|value| !value.trim().is_empty()) {
            url.query_pairs_mut().append_pair("updated_since", since);
        }
        let started = now_rfc3339_millis_z();
        let response = fetch(url.clone())
            .await
            .map_err(|_| anyhow!("sync source exchange incomplete; no receipt was published"))?;
        ensure!(
            response.url == url,
            "sync response URL differs from its request; no receipt was published"
        );
        ensure!(
            response.body.len() as u64 <= MAX_RESPONSE_BYTES,
            "sync response exceeds its limit; no receipt was published"
        );
        // HTTP-date signals are relative to the observation time. Parse before
        // filesystem or database work can reduce their reported duration.
        let signals = crate::agent_runtime::RateLimitSnapshot::from_headers(
            response.headers.iter().filter_map(|(name, value)| {
                value.to_str().ok().map(|value| (name.as_str(), value))
            }),
        );
        // Do not serialize free-form advisory headers or any raw header values.
        let numeric_rate_observation = json!({
            "limit": signals.limit,
            "remaining": signals.remaining,
            "reset_seconds": signals.reset_seconds,
            "retry_after_seconds": signals.retry_after_seconds,
        });
        let status = response.status;
        let mut response_url = response.url.clone();
        if response_url.query().is_some() {
            response_url.set_query(Some("REDACTED"));
        }
        response_url.set_fragment(None);
        let mut source_url = self.client.base_url.clone();
        if source_url.query().is_some() {
            source_url.set_query(Some("REDACTED"));
        }
        source_url.set_fragment(None);
        let archive_headers = response
            .headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.as_bytes().to_vec()))
            .collect::<Vec<_>>();
        let raw = response.body;
        // A source wait can allow evidence locations to change. Recheck before
        // publishing any response bytes or applying any database updates.
        preflight_sync_pull_evidence(paths, None)?;
        write_evidence_bytes_atomic(paths.raw, &raw)
            .context("sync response could not be saved; no receipt was published")?;

        let outcome: Result<PullReport> = async {
            require_complete_response(status, &response.headers)?;
            let value: Value = serde_json::from_slice(&raw).context("invalid sync source JSON")?;
            let requests = parse_request_list(value)?;
            let applied = apply_remote_requests(db, &requests).await?;
            Ok(PullReport {
                fetched: requests.len(),
                applied,
                source: "api".to_string(),
            })
        }
        .await;

        // Read after failures too: an earlier record may already have applied.
        // An unavailable final state must not become a successful receipt.
        let final_boundary = db
            .get_latest_sync_timestamp()
            .await
            .context("final sync boundary unavailable; no receipt was published")?;
        let after = boundary_snapshot(final_boundary.as_deref())
            .context("final sync boundary invalid; no receipt was published")?;
        let before_sha256 = sha256_hex(&canonical_json_bytes(&before)?);
        let after_sha256 = sha256_hex(&canonical_json_bytes(&after)?);
        let mut projection = match &outcome {
            Ok(report) => {
                json!({"schema": "urn:fyi-cli:sync-pull-result:1", "fetched": report.fetched, "applied": report.applied, "source": report.source})
            }
            Err(_) => json!({"schema": "urn:fyi-cli:sync-pull-result:1", "status": "failed"}),
        };
        projection["checkpoint"] = json!({"before": before, "after": after});
        projection["rate_limit_observation"] = numeric_rate_observation;
        let result_bytes = canonical_json_bytes(&projection)?;
        let mut receipt = json!({
            "schema": "urn:fyi-cli:acquisition-receipt", "schema_version": "1.0.0",
            "command": "sync-pull", "adapter": {"id": "alaveteli-sync", "version": env!("CARGO_PKG_VERSION")},
            "source": {"url": source_url.as_str()},
            "request_bounds": {"updated_since_sha256": since_digest, "max_response_bytes": MAX_RESPONSE_BYTES, "redirects": 0, "retries": 0},
            "started_at": started, "completed_at": now_rfc3339_millis_z(),
            "status": if outcome.is_ok() { "succeeded" } else { "failed" },
            "responses": [{"url": response_url.as_str(), "status": status.as_u16(), "bytes": raw.len(), "sha256": sha256_hex(&raw), "attempts": 1, "retry_delays_seconds": []}],
            "totals": {"requests": 1, "bytes": raw.len(), "retries": 0},
            "rate_limit": {"name": null, "minimum_interval_seconds": null},
            "checkpoint": {"before_sha256": before_sha256, "after_sha256": after_sha256},
            "result": {"representation": "canonical_result_projection", "media_type": "application/json", "bytes": result_bytes.len(), "sha256": sha256_hex(&result_bytes)},
        });
        if outcome.is_err() {
            receipt["failure"] = json!({"type": "SyncPullFailed"});
        }
        receipt["receipt_sha256"] = json!(sha256_hex(&canonical_json_bytes(&receipt)?));
        verify_receipt(&receipt)?;
        verify_receipt_raw_bytes(&receipt, &raw)?;
        verify_receipt_result_bytes(&receipt, &result_bytes)?;
        write_evidence_bytes_atomic(paths.result, &result_bytes)?;
        write_receipt_atomic(paths.receipt, &receipt)?;
        if let Some(archive) = archive {
            crate::source_archive::write_source_archive(
                &receipt,
                &HttpResource {
                    kind: "source-response",
                    url: &response_url,
                    status: status.as_u16(),
                    headers: &archive_headers,
                    payload: &raw,
                    captured_at: response.captured_at,
                    http_version: response.version,
                },
                archive,
            )?;
        }
        outcome
    }
}

#[cfg(test)]
mod lineage_tests {
    use super::*;

    struct EvidenceFixture {
        _directory: tempfile::TempDir,
        raw: PathBuf,
        result: PathBuf,
        receipt: PathBuf,
    }

    impl EvidenceFixture {
        fn new() -> Self {
            let directory =
                tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
            Self {
                raw: directory.path().join("response.raw"),
                result: directory.path().join("result.json"),
                receipt: directory.path().join("receipt.json"),
                _directory: directory,
            }
        }

        fn paths(&self) -> SyncPullEvidencePaths<'_> {
            SyncPullEvidencePaths {
                raw: &self.raw,
                result: &self.result,
                receipt: &self.receipt,
            }
        }

        fn read(&self) -> (Value, Value) {
            let result = fs::read(&self.result).unwrap();
            let receipt: Value = serde_json::from_slice(&fs::read(&self.receipt).unwrap()).unwrap();
            verify_receipt(&receipt).unwrap();
            verify_receipt_raw_bytes(&receipt, &fs::read(&self.raw).unwrap()).unwrap();
            verify_receipt_result_bytes(&receipt, &result).unwrap();
            (receipt, serde_json::from_slice(&result).unwrap())
        }
    }

    async fn database() -> DbPool {
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();
        db
    }

    fn request_body(ids: &[i64]) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "requests": ids.iter().map(|id| json!({
                "id": id, "title": "Synthetic request", "body": "Synthetic body",
                "updated_at": "2026-01-01T00:00:00Z",
            })).collect::<Vec<_>>()
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn feed_pull_receipt_binds_every_response_in_order() {
        let client = SyncPullEvidenceClient::new("https://source.invalid").unwrap();
        let db = database().await;
        let evidence = EvidenceFixture::new();
        let wacz = evidence._directory.path().join("feed.wacz");
        let link = evidence._directory.path().join("feed-link.json");
        let archive = SourceArchivePaths {
            wacz: &wacz,
            link: &link,
        };
        let list = request_body(&[1]);
        let feed = b"<rss><channel><item><link>https://source.invalid/request/2</link></item></channel></rss>";
        let request = br#"{"id":2,"title":"Fictional request","body":"Fictional body","updated_at":"2026-01-02T00:00:00Z"}"#;
        let mut replies = [list.as_slice(), feed.as_slice(), request.as_slice()].into_iter();
        let report = client
            .pull_feed_using(
                &db,
                "https://source.invalid/feed",
                &evidence.paths(),
                Some(&archive),
                |url, _| {
                    let body = replies.next().expect("unexpected extra capture").to_vec();
                    async move {
                        Ok(SyncPullResponse {
                            status: StatusCode::OK,
                            url,
                            body,
                            headers: header::HeaderMap::new(),
                            version: reqwest::Version::HTTP_11,
                            captured_at: time::OffsetDateTime::now_utc(),
                        })
                    }
                },
            )
            .await
            .unwrap();
        assert_eq!(
            report.iter().map(|row| row.fetched).collect::<Vec<_>>(),
            [1, 1]
        );
        assert!(replies.next().is_none());
        assert!(db.get_request(1).await.unwrap().is_some());
        assert!(db.get_request(2).await.unwrap().is_some());
        let receipt: Value = serde_json::from_slice(&fs::read(&evidence.receipt).unwrap()).unwrap();
        assert_eq!(receipt["totals"]["requests"], 3);
        assert_eq!(
            receipt["responses"][2]["url"],
            "https://source.invalid/api/v2/request/2.json"
        );
        let raw = fs::read(&evidence.raw).unwrap();
        assert_eq!(
            raw,
            [list.as_slice(), feed.as_slice(), request.as_slice()].concat()
        );
        crate::acquisition_receipts::verify_receipt_concatenated_raw_bytes(&receipt, &raw).unwrap();
        verify_receipt_result_bytes(&receipt, &fs::read(&evidence.result).unwrap()).unwrap();
        crate::source_archive::verify_source_archive(&receipt, &wacz, &link).unwrap();
        let (_, records) = crate::archive_format::verify_wacz_records(&wacz).unwrap();
        assert_eq!(
            records
                .iter()
                .map(|record| record.sha256.clone())
                .collect::<Vec<_>>(),
            [list.as_slice(), feed.as_slice(), request.as_slice()].map(sha256_hex),
        );
        let mut bad_link: Value = serde_json::from_slice(&fs::read(&link).unwrap()).unwrap();
        bad_link["records"].as_array_mut().unwrap().swap(0, 1);
        bad_link.as_object_mut().unwrap().remove("link_sha256");
        bad_link["link_sha256"] = json!(sha256_hex(&canonical_json_bytes(&bad_link).unwrap()));
        fs::write(&link, canonical_json_bytes(&bad_link).unwrap()).unwrap();
        assert!(crate::source_archive::verify_source_archive(&receipt, &wacz, &link).is_err());
        let mut changed = raw;
        changed[list.len()] ^= 1;
        assert!(
            crate::acquisition_receipts::verify_receipt_concatenated_raw_bytes(&receipt, &changed)
                .is_err()
        );
    }

    #[tokio::test]
    async fn incomplete_feed_leaves_the_incremental_list_unapplied() {
        let client = SyncPullEvidenceClient::new("https://source.invalid").unwrap();
        let db = database().await;
        let evidence = EvidenceFixture::new();
        let wacz = evidence._directory.path().join("feed.wacz");
        let link = evidence._directory.path().join("feed-link.json");
        let archive = SourceArchivePaths {
            wacz: &wacz,
            link: &link,
        };
        let result = client
            .pull_feed_using(
                &db,
                "https://source.invalid/feed",
                &evidence.paths(),
                Some(&archive),
                |url, _| async {
                    ensure!(
                        url.path() == "/api/v2/request.json",
                        "synthetic connection lost"
                    );
                    Ok(SyncPullResponse {
                        status: StatusCode::OK,
                        url,
                        body: request_body(&[1]),
                        headers: header::HeaderMap::new(),
                        version: reqwest::Version::HTTP_11,
                        captured_at: time::OffsetDateTime::now_utc(),
                    })
                },
            )
            .await;
        assert!(result.is_err());
        assert!(db.get_request(1).await.unwrap().is_none());
        assert!(!evidence.raw.exists());
        assert!(!evidence.result.exists());
        assert!(!evidence.receipt.exists());
        assert!(!wacz.exists());
        assert!(!link.exists());
    }

    fn boundary(value: Option<&str>) -> Value {
        json!({
            "schema": "urn:fyi-cli:sync-boundary:1",
            "updated_since_sha256": value.map(|value| sha256_hex(value.as_bytes())),
        })
    }

    fn assert_lineage(receipt: &Value, result: &Value, before: Value, after: Value) {
        assert_eq!(result["checkpoint"]["before"], before);
        assert_eq!(result["checkpoint"]["after"], after);
        assert_eq!(
            receipt["checkpoint"]["before_sha256"],
            sha256_hex(&canonical_json_bytes(&before).unwrap())
        );
        assert_eq!(
            receipt["checkpoint"]["after_sha256"],
            sha256_hex(&canonical_json_bytes(&after).unwrap())
        );
    }

    #[tokio::test]
    async fn pull_archive_links_the_observed_response_and_checkpoint() {
        let db = database().await;
        let files = EvidenceFixture::new();
        let wacz = files._directory.path().join("capture.wacz");
        let link = files._directory.path().join("link.json");
        let archive = crate::source_archive::SourceArchivePaths {
            wacz: &wacz,
            link: &link,
        };
        let client = SyncPullEvidenceClient::new("https://example.test").unwrap();
        let report = client
            .pull_using_archive(&db, &files.paths(), Some(&archive), |url| async move {
                Ok(SyncPullResponse {
                    version: reqwest::Version::HTTP_11,
                    captured_at: time::OffsetDateTime::now_utc(),
                    status: StatusCode::OK,
                    url,
                    headers: header::HeaderMap::new(),
                    body: request_body(&[1]),
                })
            })
            .await
            .unwrap();
        assert_eq!(report.applied, 1);
        let (receipt, result) = files.read();
        assert_ne!(
            receipt["checkpoint"]["before_sha256"],
            receipt["checkpoint"]["after_sha256"]
        );
        assert_eq!(result["applied"], 1);
        crate::source_archive::verify_source_archive(&receipt, &wacz, &link).unwrap();
    }

    #[tokio::test]
    async fn partial_list_response_does_not_apply_or_advance_checkpoint() {
        let db = database().await;
        let files = EvidenceFixture::new();
        let client = SyncPullEvidenceClient::new("https://example.test").unwrap();
        assert!(client
            .pull_using(&db, &files.paths(), |url| async move {
                Ok(SyncPullResponse {
                    version: reqwest::Version::HTTP_11,
                    captured_at: time::OffsetDateTime::now_utc(),
                    status: StatusCode::PARTIAL_CONTENT,
                    url,
                    headers: header::HeaderMap::new(),
                    body: request_body(&[1]),
                })
            })
            .await
            .is_err());
        assert!(db.get_latest_sync_timestamp().await.unwrap().is_none());
        let (receipt, _) = files.read();
        assert_eq!(receipt["status"], "failed");
        assert_eq!(receipt["responses"][0]["status"], 206);
    }

    #[tokio::test]
    async fn successful_pull_binds_before_and_after_redacted_boundaries() {
        let db = database().await;
        let files = EvidenceFixture::new();
        let client = SyncPullEvidenceClient::new("https://example.test").unwrap();
        let report = client
            .pull_using(&db, &files.paths(), |url| async move {
                assert!(url.query().is_none());
                Ok(SyncPullResponse {
                    version: reqwest::Version::HTTP_11,
                    captured_at: time::OffsetDateTime::now_utc(),
                    status: StatusCode::OK,
                    url,
                    headers: header::HeaderMap::new(),
                    body: request_body(&[1]),
                })
            })
            .await
            .unwrap();
        assert_eq!(report.applied, 1);
        let after = db.get_latest_sync_timestamp().await.unwrap().unwrap();
        let (receipt, result) = files.read();
        assert_lineage(&receipt, &result, boundary(None), boundary(Some(&after)));
        assert!(!result.to_string().contains(&after));
        assert!(!receipt["request_bounds"].to_string().contains(&after));
        assert_eq!(receipt["status"], "succeeded");
    }

    #[tokio::test]
    async fn empty_pull_preserves_the_observed_checkpoint() {
        let db = database().await;
        let files = EvidenceFixture::new();
        let client = SyncPullEvidenceClient::new("https://example.test").unwrap();
        client
            .pull_using(&db, &files.paths(), |url| async move {
                Ok(SyncPullResponse {
                    version: reqwest::Version::HTTP_11,
                    captured_at: time::OffsetDateTime::now_utc(),
                    status: StatusCode::OK,
                    url,
                    headers: header::HeaderMap::new(),
                    body: request_body(&[]),
                })
            })
            .await
            .unwrap();
        let (receipt, result) = files.read();
        assert_lineage(&receipt, &result, boundary(None), boundary(None));
        assert_eq!(result["applied"], 0);
    }

    #[tokio::test]
    async fn failed_pull_records_rate_signals_without_header_text_or_changed_checkpoint() {
        for retry_after in ["17", "synthetic-private-header"] {
            let db = database().await;
            let existing: AlaveteliRequest = serde_json::from_value(json!({
                "id": 99, "title": "Synthetic local request", "body": "Synthetic body",
            }))
            .unwrap();
            db.upsert_synced_request(&existing, None).await.unwrap();
            sqlx::query("UPDATE sync_metadata SET last_synced_at = 'synthetic-private-boundary'")
                .execute(db.pool())
                .await
                .unwrap();
            let files = EvidenceFixture::new();
            let client = SyncPullEvidenceClient::new("https://example.test").unwrap();
            let mut headers = header::HeaderMap::new();
            headers.insert(header::RETRY_AFTER, retry_after.parse().unwrap());
            headers.insert("ratelimit-limit", "100".parse().unwrap());
            headers.insert("ratelimit-remaining", "0".parse().unwrap());
            headers.insert("ratelimit-reset", "29".parse().unwrap());
            headers.insert(
                "x-advisory-status",
                "synthetic-private-header".parse().unwrap(),
            );
            headers.insert(
                header::SET_COOKIE,
                "synthetic-private-header".parse().unwrap(),
            );
            let error = client
                .pull_using(&db, &files.paths(), |url| async move {
                    Ok(SyncPullResponse {
                        version: reqwest::Version::HTTP_11,
                        captured_at: time::OffsetDateTime::now_utc(),
                        status: StatusCode::TOO_MANY_REQUESTS,
                        url,
                        headers,
                        body: b"synthetic-private-body".to_vec(),
                    })
                })
                .await
                .unwrap_err();
            let (receipt, result) = files.read();
            assert_lineage(
                &receipt,
                &result,
                boundary(Some("synthetic-private-boundary")),
                boundary(Some("synthetic-private-boundary")),
            );
            assert_eq!(receipt["status"], "failed");
            assert_eq!(receipt["totals"]["retries"], 0);
            assert_eq!(receipt["responses"][0]["retry_delays_seconds"], json!([]));
            assert_eq!(
                result["rate_limit_observation"],
                json!({
                    "limit": 100, "remaining": 0, "reset_seconds": 29,
                    "retry_after_seconds": if retry_after == "17" { Some(17) } else { None },
                })
            );
            for text in [
                format!("{error:#}"),
                result.to_string(),
                receipt.to_string(),
            ] {
                assert!(!text.contains("synthetic-private-header"));
                assert!(!text.contains("synthetic-private-body"));
                assert!(!text.contains("synthetic-private-boundary"));
            }
        }
    }

    #[tokio::test]
    async fn partial_application_failure_records_the_observed_advanced_boundary() {
        let db = database().await;
        sqlx::query(
            "CREATE TRIGGER reject_second BEFORE INSERT ON requests WHEN NEW.id = 2
             BEGIN SELECT RAISE(ABORT, 'synthetic application failure'); END",
        )
        .execute(db.pool())
        .await
        .unwrap();
        let files = EvidenceFixture::new();
        let client = SyncPullEvidenceClient::new("https://example.test").unwrap();
        assert!(client
            .pull_using(&db, &files.paths(), |url| async move {
                Ok(SyncPullResponse {
                    version: reqwest::Version::HTTP_11,
                    captured_at: time::OffsetDateTime::now_utc(),
                    status: StatusCode::OK,
                    url,
                    headers: header::HeaderMap::new(),
                    body: request_body(&[1, 2]),
                })
            })
            .await
            .is_err());
        assert!(db.get_request(1).await.unwrap().is_some());
        assert!(db.get_request(2).await.unwrap().is_none());
        let after = db.get_latest_sync_timestamp().await.unwrap().unwrap();
        let (receipt, result) = files.read();
        assert_lineage(&receipt, &result, boundary(None), boundary(Some(&after)));
        assert_eq!(receipt["status"], "failed");
        assert_eq!(result["status"], "failed");
        assert!(result.get("applied").is_none());
    }

    #[tokio::test]
    async fn unavailable_final_boundary_never_publishes_a_completed_receipt() {
        let db = database().await;
        let files = EvidenceFixture::new();
        let client = SyncPullEvidenceClient::new("https://example.test").unwrap();
        let outcome = client
            .pull_using(&db, &files.paths(), |url| {
                let db = &db;
                async move {
                    sqlx::query("DROP TABLE sync_metadata")
                        .execute(db.pool())
                        .await
                        .unwrap();
                    Ok(SyncPullResponse {
                        version: reqwest::Version::HTTP_11,
                        captured_at: time::OffsetDateTime::now_utc(),
                        status: StatusCode::OK,
                        url,
                        headers: header::HeaderMap::new(),
                        body: request_body(&[]),
                    })
                }
            })
            .await;
        assert!(outcome.is_err());
        assert_eq!(fs::read(&files.raw).unwrap(), request_body(&[]));
        assert!(!files.result.exists());
        assert!(!files.receipt.exists());
    }

    #[tokio::test]
    async fn changed_output_after_fetch_is_rejected_before_raw_or_database_writes() {
        let db = database().await;
        let files = EvidenceFixture::new();
        let client = SyncPullEvidenceClient::new("https://example.test").unwrap();
        let outcome = client
            .pull_using(&db, &files.paths(), |url| {
                fs::write(&files.result, b"preserved concurrent evidence").unwrap();
                async move {
                    Ok(SyncPullResponse {
                        version: reqwest::Version::HTTP_11,
                        captured_at: time::OffsetDateTime::now_utc(),
                        status: StatusCode::OK,
                        url,
                        headers: header::HeaderMap::new(),
                        body: request_body(&[1]),
                    })
                }
            })
            .await;
        assert!(outcome.is_err());
        assert!(!files.raw.exists());
        assert_eq!(
            fs::read(&files.result).unwrap(),
            b"preserved concurrent evidence"
        );
        assert!(!files.receipt.exists());
        assert!(db.get_request(1).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn result_conflict_after_raw_publication_never_publishes_a_receipt() {
        let db = database().await;
        let files = EvidenceFixture::new();
        let client = SyncPullEvidenceClient::new("https://example.test").unwrap();
        let (writer_tx, writer_rx) = tokio::sync::oneshot::channel();
        let outcome = client
            .pull_using(&db, &files.paths(), |url| {
                let raw = files.raw.clone();
                let result = files.result.clone();
                let db = &db;
                async move {
                    // The in-memory pool has one connection. Hold it after the
                    // initial cursor read so database application cannot resume
                    // until a competing writer has published its result file.
                    let connection = db.pool().acquire().await.unwrap();
                    let writer = tokio::spawn(async move {
                        tokio::time::timeout(Duration::from_secs(2), async {
                            while !raw.exists() {
                                tokio::task::yield_now().await;
                            }
                        })
                        .await
                        .unwrap();
                        fs::write(result, b"preserved concurrent evidence").unwrap();
                        drop(connection);
                    });
                    writer_tx.send(writer).unwrap();
                    Ok(SyncPullResponse {
                        version: reqwest::Version::HTTP_11,
                        captured_at: time::OffsetDateTime::now_utc(),
                        status: StatusCode::OK,
                        url,
                        headers: header::HeaderMap::new(),
                        body: request_body(&[1]),
                    })
                }
            })
            .await;
        writer_rx.await.unwrap().await.unwrap();
        assert!(outcome.is_err());
        assert_eq!(fs::read(&files.raw).unwrap(), request_body(&[1]));
        assert_eq!(
            fs::read(&files.result).unwrap(),
            b"preserved concurrent evidence"
        );
        assert!(!files.receipt.exists());
        assert!(db.get_request(1).await.unwrap().is_some());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn swapped_evidence_parent_is_rejected_after_fetch_before_publication() {
        let db = database().await;
        let directory =
            tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let evidence = directory.path().join("evidence");
        let target = directory.path().join("unintended-target");
        let preserved = directory.path().join("preserved-original");
        fs::create_dir(&evidence).unwrap();
        fs::create_dir(&target).unwrap();
        let raw = evidence.join("response.raw");
        let result = evidence.join("result.json");
        let receipt = evidence.join("receipt.json");
        let paths = SyncPullEvidencePaths {
            raw: &raw,
            result: &result,
            receipt: &receipt,
        };
        let client = SyncPullEvidenceClient::new("https://example.test").unwrap();
        let error = client
            .pull_using(&db, &paths, |url| {
                fs::rename(&evidence, &preserved).unwrap();
                std::os::unix::fs::symlink(&target, &evidence).unwrap();
                async move {
                    Ok(SyncPullResponse {
                        version: reqwest::Version::HTTP_11,
                        captured_at: time::OffsetDateTime::now_utc(),
                        status: StatusCode::OK,
                        url,
                        headers: header::HeaderMap::new(),
                        body: request_body(&[1]),
                    })
                }
            })
            .await
            .unwrap_err();
        assert!(error.to_string().contains("symlink"));
        assert!(fs::read_dir(&target).unwrap().next().is_none());
        assert!(fs::read_dir(&preserved).unwrap().next().is_none());
        assert!(db.get_request(1).await.unwrap().is_none());
    }
}
