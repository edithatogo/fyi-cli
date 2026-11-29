use crate::api::{
    AddCorrespondencePayload, AlaveteliRequest, Authority, CorrespondenceResponse,
    CreateRequestPayload, CreateRequestResponse, UpdateRequestStatePayload,
    UpdateRequestStateResponse,
};
use crate::db::{DbPool, FieldChange, SyncStatus};
use crate::time_util::now_rfc3339_millis_z;
use anyhow::{anyhow, Context, Result};
use reqwest::{header, Client, RequestBuilder, StatusCode, Url};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use time::OffsetDateTime;
use tokio::sync::{oneshot, Mutex, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;

pub mod documentation;
mod pull_evidence;
pub use pull_evidence::{
    preflight_sync_pull_evidence, SyncPullEvidenceClient, SyncPullEvidencePaths,
};
mod alaveteli_stock;
mod requester;
pub use requester::{
    PreparedRequesterFollowup, PreparedRequesterRequest, RequesterAttachment, RequesterClient,
    RequesterDelivery, RequesterError, RequesterRequest, RequesterThread,
};
mod read_contract;
pub use read_contract::{
    AuthorityFeedPlan, AuthorityFeedReference, AuthorityFeedReferenceKind, CacheStatus, ReadLimits,
    ReadProvenance, SourceRead, SourceReadError,
};
mod request_evidence;
pub use request_evidence::RequestEvidenceClient;
mod resource_evidence;
pub use resource_evidence::{SourceResourceEvidenceClient, SourceResourceKind};

/// In-memory attachment bytes to be used directly by a multipart write.
pub struct UploadAttachment {
    pub filename: String,
    pub bytes: Vec<u8>,
}

/// Maximum files in one correspondence upload.
pub const MAX_ATTACHMENT_COUNT: usize = 8;
/// Maximum bytes in one attachment.
pub const MAX_ATTACHMENT_BYTES: u64 = 50 * 1024 * 1024;
/// Maximum combined attachment bytes in one upload.
pub const MAX_TOTAL_ATTACHMENT_BYTES: u64 = 100 * 1024 * 1024;

/// An HTTP status observed by the guarded source client.
///
/// The typed value contains no response body, URL, credential or header. A
/// separate error context may carry the existing operator-facing description.
#[derive(Debug, thiserror::Error)]
#[error("source returned HTTP {status}")]
pub struct SourceHttpError {
    status: u16,
}

impl SourceHttpError {
    /// Construct a typed status for an observed HTTP response.
    pub fn new(status: u16) -> Self {
        Self { status }
    }

    /// Return the actual response status, without interpreting error text.
    pub fn status(&self) -> u16 {
        self.status
    }
}

/// Source failure metadata that can be shared without exposing private text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceFailureKind {
    /// A response with an observed HTTP status.
    HttpStatus(u16),
    /// The HTTP transport reported a timeout.
    Timeout,
    /// Invalid caller input or source configuration, rejected before I/O.
    Validation,
    /// A successful response did not satisfy the expected source schema.
    MalformedPayload,
    /// A source request, byte, concurrency or duration guard rejected work.
    Guardrail,
    /// A non-timeout transport failure, without a disclosed URL or body.
    Transport,
    /// A conditional response could not be tied to a valid cached body.
    Cache,
}

/// Inspect typed source failures without inferring facts from their messages.
pub fn source_failure_kind(error: &anyhow::Error) -> Option<SourceFailureKind> {
    if let Some(error) = error.downcast_ref::<SourceReadError>() {
        return Some(error.kind());
    }
    if let Some(status) = error.downcast_ref::<SourceHttpError>() {
        return Some(SourceFailureKind::HttpStatus(status.status()));
    }
    for cause in error.chain() {
        if let Some(error) = cause.downcast_ref::<reqwest::Error>() {
            return Some(if error.is_timeout() {
                SourceFailureKind::Timeout
            } else {
                SourceFailureKind::Transport
            });
        }
        if cause.is::<serde_json::Error>() {
            return Some(SourceFailureKind::MalformedPayload);
        }
        if let Some(error) = cause.downcast_ref::<crate::agent_runtime::AgentRuntimeError>() {
            use crate::agent_runtime::AgentRuntimeError;
            return Some(match error {
                AgentRuntimeError::Guardrail(_) | AgentRuntimeError::PlanRejected(_) => {
                    SourceFailureKind::Guardrail
                }
                AgentRuntimeError::InvalidIdentity(_) => SourceFailureKind::Validation,
                AgentRuntimeError::Cache(_) => SourceFailureKind::Cache,
                AgentRuntimeError::RateLimited(_) => SourceFailureKind::Guardrail,
                AgentRuntimeError::Trace(_) => SourceFailureKind::Transport,
            });
        }
    }
    None
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PullReport {
    pub fetched: usize,
    pub applied: usize,
    pub source: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PushReport {
    pub queued: usize,
    pub submitted: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct SyncHealth {
    pub network_reachable: bool,
    pub api_reachable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncRunReport {
    pub health: SyncHealth,
    pub pull: Option<PullReport>,
    pub push: Option<PushReport>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeOutcome {
    pub request: AlaveteliRequest,
    pub conflicting_fields: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncConfig {
    pub pull_interval: Duration,
    pub push_max_retries: u32,
    pub push_initial_backoff: Duration,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            pull_interval: Duration::from_secs(300),
            push_max_retries: 3,
            push_initial_backoff: Duration::from_secs(1),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchOptions {
    pub query: Option<String>,
    pub page: Option<u32>,
    pub per_page: Option<u32>,
    pub sort: Option<String>,
    pub filter: Option<String>,
}

/// A single read-only Alaveteli GET and its independently verifiable evidence.
///
/// The network entity bytes and canonical parsed projection are distinct.
/// Nothing is stored automatically: callers select their own retention and
/// privacy policy before persisting these fields.
#[derive(Debug, Clone)]
pub struct FetchedRequestEvidence {
    pub request: AlaveteliRequest,
    pub raw_body: Vec<u8>,
    pub result_projection: Vec<u8>,
    pub receipt: Value,
}

#[derive(Clone)]
pub struct SyncClient {
    base_url: Url,
    http: Client,
    // Only built-in constructors can supply a matching evidence transport.
    // Opaque caller-supplied clients may carry proxy/TLS policies we cannot copy.
    evidence_http: Option<Client>,
    middleware: Arc<Mutex<crate::agent_runtime::AgentNetworkMiddleware>>,
    concurrency: Arc<Semaphore>,
    validator_cache: Arc<Mutex<HashMap<String, ValidatorCacheEntry>>>,
    bot_token: Option<String>,
    shared_pacing: Option<SharedPacing>,
    #[cfg(feature = "sdk-regression-fixture")]
    sdk_fixture_transport: Option<FixtureTransport>,
}

#[cfg(feature = "sdk-regression-fixture")]
type FixtureTransport = Arc<
    dyn Fn(
            reqwest::Request,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<(reqwest::Response, Url)>> + Send>,
        > + Send
        + Sync,
>;

/// Redirect-free, bounded source transport for approved Wayback replay.
///
/// Replay selection and target validation remain the replay engine's job.
/// This transport only connects to the fixed archive origin, never follows a
/// redirect, and retains encoded response bytes for the caller's evidence.
pub(crate) struct WaybackTransport {
    client: SyncClient,
}

impl WaybackTransport {
    /// Construct a transport pinned to the public Wayback origin.
    pub(crate) fn new() -> Result<Self> {
        let identity = crate::agent_runtime::ClientIdentity::default_identity(None)?;
        let http = build_wayback_http_client(&identity)?;
        Ok(Self {
            client: SyncClient::with_http_client_and_identity(
                crate::internet_archive_replay::REPLAY_ORIGIN,
                http,
                identity,
            )?,
        })
    }

    /// Fetch one archive response without redirects, cache reuse or retries.
    pub(crate) async fn fetch(
        &self,
        raw_url: &str,
        timeout: Duration,
        max_bytes: usize,
    ) -> Result<crate::internet_archive_replay::ReplayResponse> {
        let url = Url::parse(raw_url).context("invalid Wayback URL")?;
        anyhow::ensure!(
            url.as_str() == raw_url
                && url.scheme() == "https"
                && url.host_str() == Some("web.archive.org")
                && url.port_or_known_default() == Some(443)
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none()
                && url.path().starts_with("/web/"),
            "Wayback URL escaped the archive origin"
        );
        self.fetch_bound_origin(&url, timeout, max_bytes).await
    }

    async fn fetch_bound_origin(
        &self,
        url: &Url,
        timeout: Duration,
        max_bytes: usize,
    ) -> Result<crate::internet_archive_replay::ReplayResponse> {
        self.fetch_bound_origin_using(url, timeout, max_bytes, |request| {
            self.client.execute_guarded_request(request)
        })
        .await
    }

    async fn fetch_bound_origin_using<F, Fut>(
        &self,
        url: &Url,
        timeout: Duration,
        max_bytes: usize,
        execute: F,
    ) -> Result<crate::internet_archive_replay::ReplayResponse>
    where
        F: FnOnce(reqwest::Request) -> Fut,
        Fut: std::future::Future<Output = Result<(reqwest::Response, Url)>>,
    {
        anyhow::ensure!(
            url.origin() == self.client.base_url.origin(),
            "Wayback origin mismatch"
        );
        anyhow::ensure!(
            (1..=crate::internet_archive_replay::MAX_PAYLOAD_BYTES).contains(&max_bytes),
            "Wayback response byte limit is invalid"
        );
        anyhow::ensure!(!timeout.is_zero(), "Wayback timeout must be positive");
        let request = self
            .client
            .http
            .get(url.clone())
            .header(header::ACCEPT_ENCODING, "identity")
            .timeout(timeout);
        let response = tokio::time::timeout(
            timeout,
            self.client.send_guarded_with_limits_using(
                request,
                Some(max_bytes as u64),
                false,
                "wayback_replay",
                execute,
            ),
        )
        .await
        .context("Wayback exchange timed out")??;
        Ok(crate::internet_archive_replay::ReplayResponse {
            url: response.final_url,
            status: response.source_status,
            version: response.version,
            headers: response.headers,
            body: response.body,
            captured_at: OffsetDateTime::now_utc(),
        })
    }
}

fn build_wayback_http_client(identity: &crate::agent_runtime::ClientIdentity) -> Result<Client> {
    wayback_http_client_builder(identity)?
        .build()
        .context("failed to build Wayback HTTP client")
}

fn wayback_http_client_builder(
    identity: &crate::agent_runtime::ClientIdentity,
) -> Result<reqwest::ClientBuilder> {
    identity.validate()?;
    Ok(Client::builder()
        .user_agent(identity.user_agent())
        .timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
        // Protocol-NACK retries would bypass the one-attempt receipt observer.
        .retry(reqwest::retry::never())
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd())
}

#[derive(Clone)]
struct SharedPacing {
    db: DbPool,
    name: String,
    minimum_interval: Duration,
}

#[derive(Debug, Clone)]
struct ValidatorCacheEntry {
    etag: Option<String>,
    last_modified: Option<String>,
    body: Vec<u8>,
    retrieved_at: String,
}

/// Limits for the opt-in `/api/v1/bulk_export` route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BulkExportLimits {
    pub max_items: usize,
    pub max_bytes: u64,
    pub max_duration: Duration,
}

impl Default for BulkExportLimits {
    fn default() -> Self {
        Self {
            max_items: 1_000,
            max_bytes: 50 * 1024 * 1024,
            max_duration: Duration::from_secs(300),
        }
    }
}

struct GuardedResponse {
    status: StatusCode,
    /// Actual upstream status (unmodified, including 304), unlike status
    /// which retains legacy effective-cache behavior.
    source_status: StatusCode,
    version: reqwest::Version,
    final_url: Url,
    headers: reqwest::header::HeaderMap,
    body: Vec<u8>,
    retrieved_at: String,
    response_bytes: u64,
    _permit: OwnedSemaphorePermit,
}

impl GuardedResponse {
    async fn json<T: serde::de::DeserializeOwned>(self) -> Result<T> {
        serde_json::from_slice(&self.body).context("failed to parse response JSON")
    }

    async fn text(self) -> Result<String> {
        String::from_utf8(self.body).context("response body was not valid UTF-8")
    }
}

impl SyncClient {
    pub fn new(base_url: &str) -> Result<Self> {
        let identity = crate::agent_runtime::ClientIdentity::default_identity(None)
            .map_err(|e| anyhow!("invalid client identity: {e}"))?;
        let http = crate::agent_runtime::build_http_client(&identity)
            .map_err(|e| anyhow!("failed to build HTTP client: {e}"))?;
        let evidence_http = request_evidence::capture_http(&identity)?;
        let mut client = Self::with_http_client_and_identity(base_url, http, identity)?;
        client.evidence_http = Some(evidence_http);
        Ok(client)
    }

    /// Construct with an explicit agent identity (version fingerprint + opt-in contact).
    pub fn with_identity(
        base_url: &str,
        identity: &crate::agent_runtime::ClientIdentity,
    ) -> Result<Self> {
        let http = crate::agent_runtime::build_http_client(identity)
            .map_err(|e| anyhow!("failed to build HTTP client: {e}"))?;
        let evidence_http = request_evidence::capture_http(identity)?;
        let mut client = Self::with_http_client_and_identity(base_url, http, identity.clone())?;
        client.evidence_http = Some(evidence_http);
        Ok(client)
    }

    pub fn with_http_client(base_url: &str, http: Client) -> Result<Self> {
        let identity = crate::agent_runtime::ClientIdentity::default_identity(None)
            .map_err(|e| anyhow!("invalid client identity: {e}"))?;
        Self::with_http_client_and_identity(base_url, http, identity)
    }

    fn with_http_client_and_identity(
        base_url: &str,
        http: Client,
        identity: crate::agent_runtime::ClientIdentity,
    ) -> Result<Self> {
        let guardrails = crate::agent_runtime::GuardrailConfig::default();
        Self::with_http_client_identity_and_guardrails(base_url, http, identity, guardrails)
    }

    fn with_http_client_identity_and_guardrails(
        base_url: &str,
        http: Client,
        identity: crate::agent_runtime::ClientIdentity,
        guardrails: crate::agent_runtime::GuardrailConfig,
    ) -> Result<Self> {
        let concurrency = Arc::new(Semaphore::new(guardrails.max_concurrency as usize));
        let middleware = crate::agent_runtime::AgentNetworkMiddleware::new(
            identity,
            guardrails,
            crate::agent_runtime::PacingPolicy::default(),
            Box::new(crate::agent_runtime::NullTraceSink),
            format!("sync-{}", OffsetDateTime::now_utc().unix_timestamp_nanos()),
        );
        let base_url = Url::parse(base_url).context("invalid FYI base URL")?;
        validate_instance_url(&base_url, false)?;
        Ok(Self {
            base_url,
            http,
            evidence_http: None,
            middleware: Arc::new(Mutex::new(middleware)),
            concurrency,
            validator_cache: Arc::new(Mutex::new(HashMap::new())),
            bot_token: None,
            shared_pacing: None,
            #[cfg(feature = "sdk-regression-fixture")]
            sdk_fixture_transport: None,
        })
    }

    /// Configure the opt-in fork-local bot token without placing it in errors
    /// or traces. Empty values disable the header.
    pub fn with_bot_token(mut self, token: Option<String>) -> Self {
        self.bot_token = token.filter(|value| !value.trim().is_empty());
        self
    }

    /// Coordinate request slots and Retry-After backoff through the existing
    /// Python-compatible SQLite pacing tables. Storage failures block HTTP.
    pub fn with_shared_pacing(
        mut self,
        db: DbPool,
        name: impl Into<String>,
        minimum_interval: Duration,
    ) -> Self {
        self.shared_pacing = Some(SharedPacing {
            db,
            name: name.into(),
            minimum_interval,
        });
        self
    }

    async fn reserve_shared_slot(
        &self,
        status_code: Option<u16>,
        interval: Duration,
    ) -> Result<Duration> {
        let Some(shared) = &self.shared_pacing else {
            return Ok(Duration::ZERO);
        };
        let mut random = [0_u8; 8];
        getrandom::fill(&mut random)
            .map_err(|_| anyhow!("shared pacing randomness unavailable"))?;
        let owner = format!("pid:{}", std::process::id());
        let slot = crate::shared_pacing::reserve_slot(
            shared.db.pool(),
            &crate::shared_pacing::ReservationInput {
                name: &shared.name,
                owner_id: &owner,
                now: (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as f64
                    / 1_000.0,
                interval_seconds: interval.as_secs_f64(),
                jitter_seconds: 0.25,
                jitter_fraction: u64::from_le_bytes(random) as f64 / u64::MAX as f64,
                status_code,
            },
        )
        .await
        .context("shared pacing reservation failed")?;
        Duration::try_from_secs_f64(slot.sleep_seconds)
            .context("shared pacing delay is outside the supported range")
    }

    #[cfg(test)]
    fn with_http_client_and_validation(
        base_url: &str,
        http: Client,
        allow_loopback: bool,
    ) -> Result<Self> {
        let base_url = Url::parse(base_url).context("invalid FYI base URL")?;
        validate_instance_url(&base_url, allow_loopback)?;
        let identity = crate::agent_runtime::ClientIdentity::default_identity(None)
            .map_err(|e| anyhow!("invalid client identity: {e}"))?;
        let guardrails = crate::agent_runtime::GuardrailConfig::default();
        Ok(Self {
            base_url,
            http,
            evidence_http: None,
            middleware: Arc::new(Mutex::new(
                crate::agent_runtime::AgentNetworkMiddleware::new(
                    identity,
                    guardrails.clone(),
                    crate::agent_runtime::PacingPolicy::default(),
                    Box::new(crate::agent_runtime::NullTraceSink),
                    "sync-test",
                ),
            )),
            concurrency: Arc::new(Semaphore::new(guardrails.max_concurrency as usize)),
            validator_cache: Arc::new(Mutex::new(HashMap::new())),
            bot_token: None,
            shared_pacing: None,
            #[cfg(feature = "sdk-regression-fixture")]
            sdk_fixture_transport: None,
        })
    }

    #[cfg(test)]
    fn new_for_testing(base_url: &str) -> Result<Self> {
        let identity = crate::agent_runtime::ClientIdentity::default_identity(None)
            .map_err(|e| anyhow!("invalid client identity: {e}"))?;
        let http = crate::agent_runtime::build_http_client(&identity)
            .map_err(|e| anyhow!("failed to build HTTP client: {e}"))?;
        let evidence_http = request_evidence::capture_http(&identity)?;
        let mut client = Self::with_http_client_and_validation(base_url, http, true)?;
        client.evidence_http = Some(evidence_http);
        Ok(client)
    }

    pub async fn pull_incremental(&self, db: &DbPool) -> Result<PullReport> {
        let since = db.get_latest_sync_timestamp().await?;
        let requests = self.fetch_updates_since(since.as_deref()).await?;
        let applied = apply_remote_requests(db, &requests).await?;

        Ok(PullReport {
            fetched: requests.len(),
            applied,
            source: "api".to_string(),
        })
    }

    async fn send_guarded(&self, request: RequestBuilder) -> Result<GuardedResponse> {
        self.send_guarded_with_limits(request, None, true, "alaveteli_api")
            .await
    }

    async fn send_guarded_with_limits(
        &self,
        request: RequestBuilder,
        response_byte_limit: Option<u64>,
        allow_cache: bool,
        route_class: &'static str,
    ) -> Result<GuardedResponse> {
        self.send_guarded_with_limits_using(
            request,
            response_byte_limit,
            allow_cache,
            route_class,
            |request| self.execute_guarded_request(request),
        )
        .await
    }

    // All actual source sends pass through the guarded caller above or the
    // replay/version variants which use the same guarded execution seam.
    async fn execute_guarded_request(
        &self,
        request: reqwest::Request,
    ) -> Result<(reqwest::Response, Url)> {
        #[cfg(feature = "sdk-regression-fixture")]
        if let Some(transport) = &self.sdk_fixture_transport {
            return transport(request).await;
        }
        let response = self
            .http
            .execute(request)
            .await
            .context("outbound request failed")?;
        let url = response.url().clone();
        Ok((response, url))
    }

    /// Install an in-process transport for the explicitly enabled regression fixture.
    #[cfg(feature = "sdk-regression-fixture")]
    #[doc(hidden)]
    pub fn with_sdk_fixture_transport<F, Fut>(mut self, transport: F) -> Self
    where
        F: Fn(reqwest::Request) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<(reqwest::Response, Url)>> + Send + 'static,
    {
        self.sdk_fixture_transport = Some(Arc::new(move |request| Box::pin(transport(request))));
        self
    }

    async fn send_guarded_with_limits_using<F, Fut>(
        &self,
        request: RequestBuilder,
        response_byte_limit: Option<u64>,
        allow_cache: bool,
        route_class: &'static str,
        execute: F,
    ) -> Result<GuardedResponse>
    where
        F: FnOnce(reqwest::Request) -> Fut,
        Fut: std::future::Future<Output = Result<(reqwest::Response, Url)>>,
    {
        let mut request = request
            .build()
            .context("failed to build outbound request")?;
        if request.url().origin() != self.base_url.origin() {
            return Err(
                anyhow::Error::new(SourceReadError::new(SourceFailureKind::Validation))
                    .context("outbound request violates configured source origin policy"),
            );
        }
        let cache_key = request.url().to_string();
        let cacheable_get = allow_cache
            && request.method() == reqwest::Method::GET
            && !is_bulk_export_url(request.url());
        if let Some(token) = &self.bot_token {
            let value = header::HeaderValue::from_str(token)
                .map_err(|_| anyhow!("configured bot token is not a valid header value"))?;
            request
                .headers_mut()
                .insert(header::HeaderName::from_static("x-fyi-bot-token"), value);
        }
        // Keep the representation that supplied these validators. A concurrent
        // refresh must not substitute a different body for this request's 304.
        let cached_response = if cacheable_get {
            self.validator_cache.lock().await.get(&cache_key).cloned()
        } else {
            None
        };
        if let Some(cached) = &cached_response {
            if let Some(etag) = &cached.etag {
                request.headers_mut().insert(
                    header::IF_NONE_MATCH,
                    header::HeaderValue::from_str(etag)
                        .context("cached ETag was not a valid header value")?,
                );
            }
            if let Some(last_modified) = &cached.last_modified {
                request.headers_mut().insert(
                    header::IF_MODIFIED_SINCE,
                    header::HeaderValue::from_str(last_modified)
                        .context("cached Last-Modified was not a valid header value")?,
                );
            }
        }
        let meta = crate::agent_runtime::OutboundRequestMeta {
            instance_id: self.base_url.host_str().unwrap_or("unknown").to_string(),
            route_class: route_class.to_string(),
            method: request.method().to_string(),
            url: request.url().to_string(),
        };
        let wait = {
            let mut middleware = self.middleware.lock().await;
            middleware
                .before_request(&meta)
                .context("outbound request blocked")?
        };
        if !wait.wait.is_zero() {
            tokio::time::sleep(wait.wait).await;
        }
        let permit = self
            .concurrency
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| anyhow!("outbound request concurrency guard unavailable"))?;
        if let Some(shared) = &self.shared_pacing {
            let shared_wait = self
                .reserve_shared_slot(None, shared.minimum_interval)
                .await?;
            let budget = self.middleware.lock().await.guardrails.snapshot();
            let remaining =
                Duration::from_millis(budget.max_runtime_ms.saturating_sub(budget.elapsed_ms));
            if shared_wait >= remaining {
                return Err(anyhow!(
                    "shared pacing wait exceeds the remaining runtime budget"
                ));
            }
            if !shared_wait.is_zero() {
                tokio::time::sleep(shared_wait).await;
            }
        }

        let started = Instant::now();
        let (mut response, final_url) = execute(request).await?;
        let status = response.status();
        let version = response.version();
        let headers = response.headers().clone();
        let header_values = headers
            .iter()
            .filter_map(|(name, value)| value.to_str().ok().map(|value| (name.as_str(), value)))
            .collect::<Vec<_>>();
        if status == StatusCode::TOO_MANY_REQUESTS || status == StatusCode::SERVICE_UNAVAILABLE {
            let signals = crate::agent_runtime::RateLimitSnapshot::from_headers(
                header_values.iter().copied(),
            );
            if let Some(seconds) = signals.retry_after_seconds {
                self.reserve_shared_slot(Some(status.as_u16()), Duration::from_secs(seconds))
                    .await?;
            }
        }
        let max_response_bytes = self
            .middleware
            .lock()
            .await
            .guardrails
            .config
            .max_response_bytes
            .min(response_byte_limit.unwrap_or(u64::MAX));
        if response_byte_limit.is_some() {
            if let Some(length) = response.content_length() {
                if length > max_response_bytes {
                    return Err(anyhow::Error::new(SourceReadError::new(
                        SourceFailureKind::Guardrail,
                    ))
                    .context("outbound response exceeds the byte limit"));
                }
            }
        }
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .context("failed to read outbound response")?
        {
            let next_size = body.len() as u64 + chunk.len() as u64;
            if next_size > max_response_bytes {
                let _ = self
                    .middleware
                    .lock()
                    .await
                    .record_response_chunk(chunk.len() as u64);
                let error = anyhow::Error::new(SourceReadError::new(SourceFailureKind::Guardrail))
                    .context(format!("outbound response blocked: maximum response bytes exceeded ({next_size} > {max_response_bytes})"));
                return Err(error);
            }
            self.middleware
                .lock()
                .await
                .record_response_chunk(chunk.len() as u64)
                .context("outbound response blocked")?;
            body.extend_from_slice(&chunk);
        }
        let response_bytes = body.len() as u64;
        let mut retrieved_at = now_rfc3339_millis_z();
        if status == StatusCode::NOT_MODIFIED && allow_cache {
            let Some(cached) = cached_response else {
                return Err(
                    anyhow::Error::new(SourceReadError::new(SourceFailureKind::Cache)).context(
                        "validator response returned HTTP 304 without a cached representation",
                    ),
                );
            };
            if cached.body.len() as u64 > max_response_bytes {
                return Err(SourceReadError::new(SourceFailureKind::Guardrail).into());
            }
            if let (Some(sent), Some(returned)) = (
                cached.etag.as_deref(),
                headers
                    .get(header::ETAG)
                    .and_then(|value| value.to_str().ok()),
            ) {
                if sent.trim_start_matches("W/") != returned.trim_start_matches("W/") {
                    return Err(SourceReadError::new(SourceFailureKind::Cache).into());
                }
            }
            retrieved_at = cached.retrieved_at;
            body = cached.body;
        }

        if status == StatusCode::OK && cacheable_get {
            let etag = headers
                .get(header::ETAG)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned);
            let last_modified = headers
                .get(header::LAST_MODIFIED)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned);
            if etag.is_some() || last_modified.is_some() {
                self.validator_cache.lock().await.insert(
                    cache_key.clone(),
                    ValidatorCacheEntry {
                        etag,
                        last_modified,
                        body: body.clone(),
                        retrieved_at: retrieved_at.clone(),
                    },
                );
            }
        }

        let feedback = self.middleware.lock().await.after_response(
            &meta,
            status.as_u16(),
            &header_values,
            started.elapsed(),
            None,
        );
        if let Err(error) = feedback {
            if !(status == StatusCode::TOO_MANY_REQUESTS
                && matches!(
                    error,
                    crate::agent_runtime::AgentRuntimeError::RateLimited(_)
                ))
            {
                return Err(anyhow::Error::new(error).context("outbound response blocked"));
            }
        }

        Ok(GuardedResponse {
            status: if status == StatusCode::NOT_MODIFIED && allow_cache {
                StatusCode::OK
            } else {
                status
            },
            source_status: status,
            version,
            final_url,
            headers,
            body,
            retrieved_at,
            response_bytes,
            _permit: permit,
        })
    }

    /// Fetch bounded NDJSON from the explicitly-authorized bulk-export route.
    /// This method has no fallback to ordinary recursive retrieval.
    pub async fn bulk_export(&self, limits: BulkExportLimits) -> Result<Vec<Value>> {
        if limits.max_items == 0 || limits.max_bytes == 0 || limits.max_duration.is_zero() {
            return Err(anyhow!("bulk export limits must all be positive"));
        }
        let url = self
            .base_url
            .join("api/v1/bulk_export")
            .context("failed to build bulk export URL")?;
        let started = Instant::now();
        let response = self
            .send_guarded(self.http.get(url))
            .await
            .context("failed to fetch bounded bulk export")?;
        let response = ensure_success(response, "bulk export endpoint").await?;
        if started.elapsed() > limits.max_duration {
            return Err(anyhow!("bulk export exceeded the configured runtime limit"));
        }
        let body = response.body;
        if body.len() as u64 > limits.max_bytes {
            return Err(anyhow!(
                "bulk export exceeded the configured response-byte limit"
            ));
        }
        let mut items = Vec::new();
        for line in body.split(|byte| *byte == b'\n') {
            if line.is_empty() {
                continue;
            }
            if items.len() >= limits.max_items {
                return Err(anyhow!("bulk export exceeded the configured item limit"));
            }
            let item =
                serde_json::from_slice(line).context("bulk export contained invalid JSON")?;
            items.push(item);
        }
        Ok(items)
    }

    pub async fn pull_feed(&self, db: &DbPool, feed_url: &str) -> Result<PullReport> {
        let response = self
            .send_guarded(self.http.get(feed_url))
            .await
            .context("failed to fetch watched request feed")?;
        let feed = ensure_success(response, "watched request feed")
            .await?
            .text()
            .await
            .context("failed to read watched request feed")?;

        let request_ids = request_ids_from_feed(&feed);
        let mut requests = Vec::with_capacity(request_ids.len());
        for request_id in request_ids {
            requests.push(self.fetch_request(request_id).await?);
        }
        let applied = apply_remote_requests(db, &requests).await?;

        Ok(PullReport {
            fetched: requests.len(),
            applied,
            source: "feed".to_string(),
        })
    }

    /// Pull an authority-scoped feed using Alaveteli's `/feed` convention.
    ///
    /// `authority_path` is a path such as `body/ministry-of-health`; query
    /// strings and fragments are rejected so the feed remains deterministic.
    pub async fn pull_authority_feed(
        &self,
        db: &DbPool,
        authority_path: &str,
    ) -> Result<PullReport> {
        let authority_path = authority_path.trim().trim_start_matches('/');
        if authority_path.is_empty() {
            return Err(anyhow!("authority feed path must not be empty"));
        }

        let mut feed_url = self
            .base_url
            .join(authority_path)
            .context("failed to build authority URL")?;
        if feed_url.query().is_some() || feed_url.fragment().is_some() {
            return Err(anyhow!(
                "authority feed path must not include a query or fragment"
            ));
        }
        let feed_path = format!("{}/feed", feed_url.path().trim_end_matches('/'));
        feed_url.set_path(&feed_path);
        self.pull_feed(db, feed_url.as_str()).await
    }

    pub async fn fetch_updates_since(&self, since: Option<&str>) -> Result<Vec<AlaveteliRequest>> {
        let mut url = self
            .base_url
            .join("api/v2/request.json")
            .context("failed to build request list URL")?;
        if let Some(since) = since.filter(|value| !value.trim().is_empty()) {
            url.query_pairs_mut().append_pair("updated_since", since);
        }

        let response = self
            .send_guarded(self.http.get(url))
            .await
            .context("failed to fetch updated requests")?;
        let value = ensure_success(response, "updated requests endpoint")
            .await?
            .json::<Value>()
            .await
            .context("failed to parse updated requests JSON")?;

        parse_request_list(value)
    }

    pub async fn fetch_request(&self, request_id: i64) -> Result<AlaveteliRequest> {
        let url = self
            .base_url
            .join(&format!("api/v2/request/{request_id}.json"))
            .context("failed to build request URL")?;

        let response = self
            .send_guarded(self.http.get(url))
            .await
            .context("failed to fetch request")?;

        ensure_success(response, "request endpoint")
            .await?
            .json::<AlaveteliRequest>()
            .await
            .context("failed to parse request JSON")
    }

    /// Fetch one Alaveteli public request with a dedicated no-redirect,
    /// no-decoding transport and v1 provenance for its body and parsed result.
    /// The existing identity, guardrails and shared pacing remain in force.
    /// This compatibility API returns successful evidence without publishing
    /// files; use [`RequestEvidenceClient::fetch`] to retain complete failures.
    /// Opaque custom HTTP clients are refused: their proxy/TLS policy cannot be
    /// safely copied into the dedicated transport. They can keep using the
    /// ordinary request API or explicitly construct a `RequestEvidenceClient`.
    ///
    /// An already cached request is refused; representing cached bytes as newly
    /// acquired evidence would be misleading. Use a fresh evidence client for a
    /// new acquisition. The regular `fetch_request` API keeps its cache semantics.
    pub async fn fetch_request_evidence(&self, request_id: i64) -> Result<FetchedRequestEvidence> {
        if request_id <= 0 {
            return Err(anyhow!("request ID must be positive"));
        }
        let url = self
            .base_url
            .join(&format!("api/v2/request/{request_id}.json"))
            .context("failed to build request URL")?;
        if self.validator_cache.lock().await.contains_key(url.as_str()) {
            return Err(anyhow!(
                "cached request is not fresh HTTP evidence; use a new client for a new acquisition"
            ));
        }
        RequestEvidenceClient::from_sync_client(self)?
            .fetch_evidence(request_id)
            .await
    }

    pub async fn search_requests(&self, query: &str) -> Result<Vec<AlaveteliRequest>> {
        self.search_requests_with_options(&SearchOptions {
            query: Some(query.to_string()),
            ..Default::default()
        })
        .await
    }

    /// Fetch request IDs from Alaveteli's RSS search feed.
    ///
    /// The feed is intentionally an ID-discovery surface; callers should use
    /// `fetch_request` for authoritative request representations.
    pub async fn search_request_ids_from_feed(&self, query: &str) -> Result<Vec<i64>> {
        let mut url = self
            .base_url
            .join("search.rss")
            .context("failed to build search feed URL")?;
        if !query.trim().is_empty() {
            url.query_pairs_mut().append_pair("q", query);
        }
        let response = self
            .send_guarded(self.http.get(url))
            .await
            .context("failed to fetch search feed")?;
        let feed = ensure_success(response, "search feed")
            .await?
            .text()
            .await
            .context("failed to read search feed")?;
        Ok(request_ids_from_feed(&feed))
    }

    pub async fn search_requests_with_options(
        &self,
        options: &SearchOptions,
    ) -> Result<Vec<AlaveteliRequest>> {
        let url = self.search_url(options)?;

        let response = self
            .send_guarded(self.http.get(url))
            .await
            .context("failed to search requests")?;
        let value = ensure_success(response, "search endpoint")
            .await?
            .json::<Value>()
            .await
            .context("failed to parse search results")?;

        parse_search_response(value)
    }

    fn search_url(&self, options: &SearchOptions) -> Result<Url> {
        let mut url = self
            .base_url
            .join("search.json")
            .context("failed to build search URL")?;
        if let Some(query) = options
            .query
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        {
            url.query_pairs_mut().append_pair("q", query);
        }
        if let Some(page) = options.page {
            url.query_pairs_mut().append_pair("page", &page.to_string());
        }
        if let Some(per_page) = options.per_page {
            url.query_pairs_mut()
                .append_pair("per_page", &per_page.to_string());
        }
        if let Some(sort) = options
            .sort
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        {
            url.query_pairs_mut().append_pair("sort", sort);
        }
        if let Some(filter) = options
            .filter
            .as_deref()
            .filter(|value| !value.trim().is_empty())
        {
            url.query_pairs_mut().append_pair("filter", filter);
        }

        Ok(url)
    }

    pub async fn create_request(
        &self,
        payload: &CreateRequestPayload,
    ) -> Result<CreateRequestResponse> {
        let url = self
            .base_url
            .join("api/v2/request")
            .context("failed to build request submission URL")?;

        let response = self
            .send_guarded(self.http.post(url).json(payload))
            .await
            .context("failed to submit request")?;

        ensure_success(response, "request submission endpoint")
            .await?
            .json::<CreateRequestResponse>()
            .await
            .context("failed to parse request submission response")
    }

    pub async fn add_correspondence(
        &self,
        request_id: i64,
        payload: &AddCorrespondencePayload,
    ) -> Result<CorrespondenceResponse> {
        let url = self
            .base_url
            .join(&format!("api/v2/request/{request_id}/correspondence.json"))
            .context("failed to build correspondence URL")?;

        let response = self
            .send_guarded(self.http.post(url).json(payload))
            .await
            .context("failed to add correspondence")?;

        ensure_success(response, "correspondence endpoint")
            .await?
            .json::<CorrespondenceResponse>()
            .await
            .context("failed to parse correspondence response")
    }

    /// Add correspondence with optional file attachments using multipart form data.
    ///
    /// The JSON method remains available for requests without attachments. Files are
    /// uploaded as `attachment_<index>` parts with an allowlisted MIME type.
    pub async fn add_correspondence_with_attachments<P: AsRef<Path>>(
        &self,
        request_id: i64,
        payload: &AddCorrespondencePayload,
        attachments: &[P],
    ) -> Result<CorrespondenceResponse> {
        let url = self
            .base_url
            .join(&format!("api/v2/request/{request_id}/correspondence.json"))
            .context("failed to build correspondence URL")?;

        let mut form = Self::correspondence_upload_form(payload)?;
        form = Self::add_attachment_parts(form, attachments, false).await?;

        let response = self
            .send_guarded(self.http.post(url).multipart(form))
            .await
            .context("failed to add correspondence with attachments")?;

        ensure_success(response, "correspondence endpoint")
            .await?
            .json::<CorrespondenceResponse>()
            .await
            .context("failed to parse correspondence response")
    }

    /// Add correspondence using caller-supplied bytes without reopening paths.
    pub async fn add_correspondence_with_attachment_bytes(
        &self,
        request_id: i64,
        payload: &AddCorrespondencePayload,
        attachments: Vec<UploadAttachment>,
    ) -> Result<CorrespondenceResponse> {
        let url = self
            .base_url
            .join(&format!("api/v2/request/{request_id}/correspondence.json"))?;
        let form = Self::correspondence_upload_form(payload)?;
        let form = Self::add_attachment_bytes_parts(form, attachments, false)?;
        let response = self
            .send_guarded(self.http.post(url).multipart(form))
            .await?;
        ensure_success(response, "correspondence endpoint")
            .await?
            .json::<CorrespondenceResponse>()
            .await
            .context("failed to parse correspondence response")
    }

    fn correspondence_upload_form(
        payload: &AddCorrespondencePayload,
    ) -> Result<reqwest::multipart::Form> {
        let direction = serde_json::to_string(&payload.direction)
            .context("failed to serialize correspondence direction")?
            .trim_matches('"')
            .to_owned();
        let mut form = reqwest::multipart::Form::new()
            .text("direction", direction)
            .text("body", payload.body.clone())
            .text("sent_at", payload.sent_at.clone());
        if let Some(state) = &payload.state {
            form = form.text("state", state.clone());
        }
        Ok(form)
    }

    fn add_attachment_bytes_parts(
        mut form: reqwest::multipart::Form,
        attachments: Vec<UploadAttachment>,
        stock: bool,
    ) -> Result<reqwest::multipart::Form> {
        if attachments.len() > MAX_ATTACHMENT_COUNT {
            return Err(anyhow!("attachment count exceeds the 8 file limit"));
        }
        let mut total = 0_u64;
        for (index, attachment) in attachments.into_iter().enumerate() {
            if attachment.filename.is_empty()
                || attachment.filename.len() > 1024
                || attachment.filename.chars().any(char::is_control)
                || attachment.filename.contains(['/', '\\', ':'])
                || attachment.bytes.len() as u64 > MAX_ATTACHMENT_BYTES
            {
                return Err(anyhow!("attachment is invalid or exceeds the 50 MiB limit"));
            }
            total = total
                .checked_add(attachment.bytes.len() as u64)
                .ok_or_else(|| anyhow!("attachment byte total overflow"))?;
            if total > MAX_TOTAL_ATTACHMENT_BYTES {
                return Err(anyhow!(
                    "attachments exceed the 100 MiB aggregate upload limit"
                ));
            }
            let mime = Self::attachment_mime(Path::new(&attachment.filename))
                .ok_or_else(|| anyhow!("attachment has an unsupported MIME type"))?;
            let part = reqwest::multipart::Part::bytes(attachment.bytes)
                .file_name(attachment.filename)
                .mime_str(mime)?;
            let name = if stock {
                "attachments[]".to_owned()
            } else {
                format!("attachment_{index}")
            };
            form = form.part(name, part);
        }
        Ok(form)
    }

    async fn add_attachment_parts<P: AsRef<Path>>(
        mut form: reqwest::multipart::Form,
        attachments: &[P],
        stock: bool,
    ) -> Result<reqwest::multipart::Form> {
        if attachments.len() > MAX_ATTACHMENT_COUNT {
            return Err(anyhow!(
                "attachment count exceeds the {MAX_ATTACHMENT_COUNT} file limit"
            ));
        }

        let mut attachment_metadata = Vec::with_capacity(attachments.len());
        let mut total_bytes = 0_u64;
        for attachment in attachments {
            let path = attachment.as_ref();
            let link_metadata = tokio::fs::symlink_metadata(path)
                .await
                .with_context(|| format!("failed to inspect attachment {}", path.display()))?;
            if link_metadata.file_type().is_symlink() {
                return Err(anyhow!(
                    "attachment {} must not be a symlink",
                    path.display()
                ));
            }
            if !link_metadata.is_file() {
                return Err(anyhow!(
                    "attachment {} is not a regular file",
                    path.display()
                ));
            }
            if link_metadata.len() > MAX_ATTACHMENT_BYTES {
                return Err(anyhow!(
                    "attachment {} exceeds the 50 MiB upload limit",
                    path.display()
                ));
            }
            total_bytes = total_bytes
                .checked_add(link_metadata.len())
                .ok_or_else(|| anyhow!("attachment byte total overflow"))?;
            if total_bytes > MAX_TOTAL_ATTACHMENT_BYTES {
                return Err(anyhow!(
                    "attachments exceed the 100 MiB aggregate upload limit"
                ));
            }
            let mime = Self::attachment_mime(path).ok_or_else(|| {
                anyhow!("attachment {} has an unsupported MIME type", path.display())
            })?;
            attachment_metadata.push((path.to_owned(), mime));
        }

        for (index, (path, mime)) in attachment_metadata.into_iter().enumerate() {
            let bytes = tokio::fs::read(&path)
                .await
                .with_context(|| format!("failed to read attachment {}", path.display()))?;
            let filename = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("attachment")
                .to_owned();
            let part = reqwest::multipart::Part::bytes(bytes)
                .file_name(filename)
                .mime_str(mime)
                .context("failed to build attachment part")?;
            let name = if stock {
                "attachments[]".to_string()
            } else {
                format!("attachment_{index}")
            };
            form = form.part(name, part);
        }
        Ok(form)
    }

    pub async fn update_request_state(
        &self,
        request_id: i64,
        payload: &UpdateRequestStatePayload,
    ) -> Result<UpdateRequestStateResponse> {
        validate_request_state(&payload.state)?;
        let url = self
            .base_url
            .join(&format!("api/v2/request/{request_id}/state.json"))
            .context("failed to build request state URL")?;

        let response = self
            .send_guarded(self.http.put(url).json(payload))
            .await
            .context("failed to update request state")?;

        ensure_success(response, "request state endpoint")
            .await?
            .json::<UpdateRequestStateResponse>()
            .await
            .context("failed to parse request state response")
    }

    /// Return the allowlisted upload MIME type for a filename.
    pub fn attachment_mime(path: &Path) -> Option<&'static str> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "csv" => Some("text/csv"),
            "doc" => Some("application/msword"),
            "docx" => {
                Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document")
            }
            "html" | "htm" => Some("text/html"),
            "jpg" | "jpeg" => Some("image/jpeg"),
            "json" => Some("application/json"),
            "odt" => Some("application/vnd.oasis.opendocument.text"),
            "pdf" => Some("application/pdf"),
            "png" => Some("image/png"),
            "txt" => Some("text/plain"),
            "xml" => Some("application/xml"),
            "zip" => Some("application/zip"),
            _ => None,
        }
    }

    /// Preflight the expected state before a legacy-provider update.
    /// This is not atomic unless the server enforces the forwarded condition.
    pub async fn update_request_state_if_current(
        &self,
        request_id: i64,
        expected_current_state: &str,
        payload: &UpdateRequestStatePayload,
    ) -> Result<UpdateRequestStateResponse> {
        validate_request_state(expected_current_state)?;
        validate_request_state(&payload.state)?;
        let get_url = self
            .base_url
            .join(&format!("api/v2/request/{request_id}.json"))
            .context("failed to build request URL")?;
        let get_response = ensure_success(
            self.send_guarded(self.http.get(get_url))
                .await
                .context("failed to fetch request")?,
            "request endpoint",
        )
        .await?;
        let etag = get_response
            .headers
            .get(reqwest::header::ETAG)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let current = get_response
            .json::<AlaveteliRequest>()
            .await
            .context("failed to parse request JSON")?;
        let actual = current
            .status
            .as_deref()
            .ok_or_else(|| anyhow!("request {request_id} has no remote state"))?;
        if actual != expected_current_state {
            return Err(anyhow!(
                "request {request_id} state changed: expected `{expected_current_state}`, found `{actual}`"
            ));
        }

        let put_url = self
            .base_url
            .join(&format!("api/v2/request/{request_id}/state.json"))
            .context("failed to build request state URL")?;
        let mut request = self.http.put(put_url).json(payload);
        if let Some(etag) = etag {
            request = request.header(reqwest::header::IF_MATCH, etag);
        }
        let response = self
            .send_guarded(request)
            .await
            .context("failed to update request state")?;

        ensure_success(response, "request state endpoint")
            .await?
            .json::<UpdateRequestStateResponse>()
            .await
            .context("failed to parse request state response")
    }

    pub async fn list_authorities(&self) -> Result<Vec<Authority>> {
        let url = self
            .base_url
            .join("api/v2/authority.json")
            .context("failed to build authorities URL")?;

        let response = self
            .send_guarded(self.http.get(url))
            .await
            .context("failed to list authorities")?;
        let value = ensure_success(response, "authorities endpoint")
            .await?
            .json::<Value>()
            .await
            .context("failed to parse authorities response")?;

        parse_authorities(value)
    }

    /// List authorities whose identifying fields contain `filter`, ignoring case.
    /// An empty filter returns the complete remote authority list.
    pub async fn list_authorities_matching(&self, filter: &str) -> Result<Vec<Authority>> {
        let authorities = self.list_authorities().await?;
        let filter = filter.trim().to_lowercase();
        if filter.is_empty() {
            return Ok(authorities);
        }

        Ok(authorities
            .into_iter()
            .filter(|authority| {
                [
                    authority.id.as_deref(),
                    authority.slug.as_deref(),
                    authority.name.as_deref(),
                    authority.url.as_deref(),
                ]
                .into_iter()
                .flatten()
                .any(|value| value.to_lowercase().contains(&filter))
            })
            .collect())
    }

    pub async fn get_api_version(&self) -> Result<String> {
        self.get_api_version_using(|request| self.execute_guarded_request(request))
            .await
    }

    async fn get_api_version_using<F, Fut>(&self, execute: F) -> Result<String>
    where
        F: FnOnce(reqwest::Request) -> Fut,
        Fut: std::future::Future<Output = Result<(reqwest::Response, Url)>>,
    {
        let url = self
            .base_url
            .join("api/v2/version.json")
            .context("failed to build API version URL")?;

        let response = self
            .send_guarded_with_limits_using(
                self.http.get(url),
                None,
                true,
                "alaveteli_api",
                execute,
            )
            .await
            .context("failed to get API version")?;
        let value = ensure_success(response, "version endpoint")
            .await?
            .json::<Value>()
            .await
            .context("failed to parse API version response")?;

        parse_api_version(value)
    }

    /// Exercise the real version-response path with an in-process synthetic HTTP
    /// response. This explicit feature is used only by the standalone SDK test
    /// executable; normal clients never select this transport.
    #[cfg(feature = "sdk-regression-fixture")]
    #[doc(hidden)]
    pub async fn get_api_version_for_sdk_fixture(&self) -> Result<String> {
        self.get_api_version_using(|request| async move {
            anyhow::ensure!(
                request.method() == reqwest::Method::GET
                    && request.url().as_str() == "https://mcp-fixture.invalid/api/v2/version.json",
                "SDK fixture received an unexpected source request"
            );
            let url = request.url().clone();
            let response = http::Response::builder()
                .status(503)
                .header(header::RETRY_AFTER, "401")
                .body(reqwest::Body::from("synthetic-upstream-private-error"))?;
            Ok((response.into(), url))
        })
        .await
    }

    pub async fn build_prefilled_url(
        &self,
        authority_slug: &str,
        title: &str,
        body: &str,
        tags: Option<&str>,
    ) -> Result<Url> {
        let mut url = self
            .base_url
            .join(&format!("new/{authority_slug}"))
            .context("failed to build prefilled URL")?;
        url.query_pairs_mut().append_pair("title", title);
        url.query_pairs_mut().append_pair("body", body);
        if let Some(tags) = tags.filter(|value| !value.trim().is_empty()) {
            url.query_pairs_mut().append_pair("tags", tags);
        }
        Ok(url)
    }

    pub async fn health_check(&self) -> SyncHealth {
        let url = match self.base_url.join("api/v2/request.json") {
            Ok(url) => url,
            Err(_) => {
                return SyncHealth {
                    network_reachable: false,
                    api_reachable: false,
                }
            }
        };

        match self.send_guarded(self.http.get(url)).await {
            Ok(response) => SyncHealth {
                network_reachable: true,
                api_reachable: response.status.is_success(),
            },
            Err(_) => SyncHealth {
                network_reachable: false,
                api_reachable: false,
            },
        }
    }

    pub async fn push_dirty(&self, db: &DbPool) -> Result<PushReport> {
        self.push_dirty_with_config(db, &SyncConfig::default())
            .await
    }

    pub async fn push_dirty_with_config(
        &self,
        db: &DbPool,
        config: &SyncConfig,
    ) -> Result<PushReport> {
        let dirty_requests = db.list_dirty_requests(500).await?;
        let mut submitted = 0;
        let mut failed = 0;

        for request in &dirty_requests {
            let queue_id = db.enqueue_request_submission(request).await?;
            match self.submit_request_with_retries(request, config).await {
                Ok(response) => {
                    db.mark_submission_confirmed(
                        queue_id,
                        request.id,
                        response.id,
                        request.updated_at.as_deref(),
                    )
                    .await?;
                    submitted += 1;
                }
                Err(error) => {
                    let attempts = i64::from(config.push_max_retries.max(1));
                    db.mark_submission_failed(queue_id, request.id, attempts, &error.to_string())
                        .await?;
                    failed += 1;
                }
            }
        }

        Ok(PushReport {
            queued: dirty_requests.len(),
            submitted,
            failed,
        })
    }

    async fn submit_request(&self, request: &AlaveteliRequest) -> Result<CreateRequestResponse> {
        let url = self
            .base_url
            .join("api/v2/request")
            .context("failed to build request submission URL")?;

        let response = self
            .send_guarded(self.http.post(url).json(request))
            .await
            .context("failed to submit request")?;

        ensure_success(response, "request submission endpoint")
            .await?
            .json::<CreateRequestResponse>()
            .await
            .context("failed to parse request submission response")
    }

    async fn submit_request_with_retries(
        &self,
        request: &AlaveteliRequest,
        config: &SyncConfig,
    ) -> Result<CreateRequestResponse> {
        let max_attempts = config.push_max_retries.max(1);
        let mut last_error = None;

        for attempt in 1..=max_attempts {
            match self.submit_request(request).await {
                Ok(response) => return Ok(response),
                Err(error) => {
                    last_error = Some(error);
                    if attempt < max_attempts {
                        let delay = config
                            .push_initial_backoff
                            .saturating_mul(1 << (attempt - 1));
                        tokio::time::sleep(delay).await;
                    }
                }
            }
        }

        Err(last_error.unwrap_or_else(|| anyhow!("request submission failed")))
    }
}

pub fn spawn_pull_scheduler(
    db: DbPool,
    client: SyncClient,
    config: SyncConfig,
    mut shutdown: oneshot::Receiver<()>,
) -> JoinHandle<Result<Vec<PullReport>>> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(config.pull_interval);
        let mut reports = Vec::new();

        loop {
            tokio::select! {
                _ = interval.tick() => {
                    reports.push(client.pull_incremental(&db).await?);
                }
                _ = &mut shutdown => {
                    return Ok(reports);
                }
            }
        }
    })
}

pub fn spawn_sync_scheduler(
    db: DbPool,
    client: SyncClient,
    config: SyncConfig,
    mut shutdown: oneshot::Receiver<()>,
) -> JoinHandle<Result<Vec<SyncRunReport>>> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(config.pull_interval);
        let mut reports = Vec::new();

        loop {
            tokio::select! {
                _ = interval.tick() => {
                    let health = client.health_check().await;
                    if health.api_reachable {
                        let pull = client.pull_incremental(&db).await?;
                        let push = client.push_dirty_with_config(&db, &config).await?;
                        reports.push(SyncRunReport {
                            health,
                            pull: Some(pull),
                            push: Some(push),
                        });
                    } else {
                        reports.push(SyncRunReport {
                            health,
                            pull: None,
                            push: None,
                        });
                    }
                }
                _ = &mut shutdown => {
                    return Ok(reports);
                }
            }
        }
    })
}

async fn apply_remote_requests(db: &DbPool, requests: &[AlaveteliRequest]) -> Result<usize> {
    for request in requests {
        apply_remote_request(db, request).await?;
    }
    Ok(requests.len())
}

async fn apply_remote_request(db: &DbPool, remote: &AlaveteliRequest) -> Result<()> {
    let Some(metadata) = db.get_request_sync_metadata(remote.id).await? else {
        db.upsert_synced_request(remote, remote.updated_at.as_deref())
            .await?;
        return Ok(());
    };

    if metadata.sync_status != SyncStatus::Dirty && metadata.sync_status != SyncStatus::Pending {
        db.upsert_synced_request(remote, remote.updated_at.as_deref())
            .await?;
        return Ok(());
    }

    let Some(local) = db.get_request(remote.id).await? else {
        db.upsert_synced_request(remote, remote.updated_at.as_deref())
            .await?;
        return Ok(());
    };
    let changes = db.list_unsynced_field_changes(remote.id).await?;
    let base = reconstruct_base_request(&local, &changes);
    let outcome = three_way_merge_request(&base, &local, remote);

    if outcome.conflicting_fields.is_empty() {
        db.apply_remote_merge(&outcome.request, remote.updated_at.as_deref())
            .await?;
    } else {
        db.mark_request_conflict(remote.id).await?;
    }

    Ok(())
}

pub fn last_write_wins<'a>(
    local: &'a AlaveteliRequest,
    remote: &'a AlaveteliRequest,
) -> &'a AlaveteliRequest {
    let local_updated = local
        .updated_at
        .as_deref()
        .or(local.created_at.as_deref())
        .unwrap_or_default();
    let remote_updated = remote
        .updated_at
        .as_deref()
        .or(remote.created_at.as_deref())
        .unwrap_or_default();

    if remote_updated > local_updated {
        remote
    } else {
        local
    }
}

pub fn three_way_merge_request(
    base: &AlaveteliRequest,
    local: &AlaveteliRequest,
    remote: &AlaveteliRequest,
) -> MergeOutcome {
    let mut merged = local.clone();
    let mut conflicts = Vec::new();

    merge_field(
        "title",
        &base.title,
        &local.title,
        &remote.title,
        &mut merged.title,
        &mut conflicts,
    );
    merge_field(
        "body",
        &base.body,
        &local.body,
        &remote.body,
        &mut merged.body,
        &mut conflicts,
    );
    merge_option_field(
        "user_name",
        &base.user_name,
        &local.user_name,
        &remote.user_name,
        &mut merged.user_name,
        &mut conflicts,
    );
    merge_option_field(
        "status",
        &base.status,
        &local.status,
        &remote.status,
        &mut merged.status,
        &mut conflicts,
    );
    merge_timestamp_field(
        "updated_at",
        &base.updated_at,
        &local.updated_at,
        &remote.updated_at,
        &mut merged.updated_at,
        &mut conflicts,
    );
    merge_option_field(
        "url",
        &base.url,
        &local.url,
        &remote.url,
        &mut merged.url,
        &mut conflicts,
    );
    merge_option_field(
        "tags",
        &base.tags,
        &local.tags,
        &remote.tags,
        &mut merged.tags,
        &mut conflicts,
    );

    MergeOutcome {
        request: merged,
        conflicting_fields: conflicts,
    }
}

fn merge_field<T: Clone + Eq>(
    name: &str,
    base: &T,
    local: &T,
    remote: &T,
    merged: &mut T,
    conflicts: &mut Vec<String>,
) {
    if local == remote || remote == base {
        *merged = local.clone();
    } else if local == base {
        *merged = remote.clone();
    } else {
        conflicts.push(name.to_string());
    }
}

fn merge_option_field<T: Clone + Eq>(
    name: &str,
    base: &Option<T>,
    local: &Option<T>,
    remote: &Option<T>,
    merged: &mut Option<T>,
    conflicts: &mut Vec<String>,
) {
    merge_field(name, base, local, remote, merged, conflicts);
}

fn merge_timestamp_field(
    name: &str,
    base: &Option<String>,
    local: &Option<String>,
    remote: &Option<String>,
    merged: &mut Option<String>,
    conflicts: &mut Vec<String>,
) {
    if local == remote || remote == base {
        *merged = local.clone();
    } else if local == base {
        *merged = remote.clone();
    } else if local > remote {
        *merged = local.clone();
    } else if remote > local {
        *merged = remote.clone();
    } else {
        conflicts.push(name.to_string());
    }
}

fn reconstruct_base_request(local: &AlaveteliRequest, changes: &[FieldChange]) -> AlaveteliRequest {
    let mut base = local.clone();
    for change in changes {
        apply_old_field_value(&mut base, change);
    }
    base
}

fn apply_old_field_value(base: &mut AlaveteliRequest, change: &FieldChange) {
    match change.field_name.as_str() {
        "title" => {
            if let Some(value) = parse_json_value::<String>(&change.old_value) {
                base.title = value;
            }
        }
        "body" => {
            if let Some(value) = parse_json_value::<String>(&change.old_value) {
                base.body = value;
            }
        }
        "user_name" => base.user_name = parse_json_value(&change.old_value),
        "status" => base.status = parse_json_value(&change.old_value),
        "created_at" => base.created_at = parse_json_value(&change.old_value),
        "updated_at" => base.updated_at = parse_json_value(&change.old_value),
        "url" => base.url = parse_json_value(&change.old_value),
        "tags" => base.tags = parse_json_value(&change.old_value),
        _ => {}
    }
}

fn parse_json_value<T: serde::de::DeserializeOwned>(value: &Option<String>) -> Option<T> {
    value
        .as_deref()
        .and_then(|value| serde_json::from_str(value).ok())
}

fn validate_instance_url(url: &Url, allow_loopback: bool) -> Result<()> {
    let Some(host) = url.host_str() else {
        return Err(anyhow!("instance URL must include a host"));
    };
    // `Url::host_str` retains IPv6 brackets and DNS names may have a final
    // root-label dot. Normalize both before applying the existing SSRF rules.
    let host = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.');

    if url.username().is_empty() && url.password().is_none() {
    } else {
        return Err(anyhow!("instance URL must not include credentials"));
    }

    if url.query().is_some_and(|query| !query.is_empty()) || url.fragment().is_some() {
        return Err(anyhow!(
            "instance URL must not contain query strings or fragments"
        ));
    }

    if url.scheme() != "https" && !is_loopback_host(host) {
        return Err(anyhow!("instance URLs must use https for public hosts"));
    }

    if host.eq_ignore_ascii_case("localhost") || host.ends_with(".local") {
        return Err(anyhow!(
            "instance URL must not target localhost or .local hosts"
        ));
    }

    if let Ok(ip) = host.parse::<IpAddr>() {
        if !is_public_ip(ip) {
            if allow_loopback && ip.is_loopback() {
                return Ok(());
            }
            return Err(anyhow!(
                "instance URL must not target private or loopback addresses"
            ));
        }
    }

    Ok(())
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.eq_ignore_ascii_case("::1")
        || host == "127.0.0.1"
        || host.starts_with("127.")
}

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_ipv4(ip),
        IpAddr::V6(ip) => is_public_ipv6(ip),
    }
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _d] = ip.octets();

    if a == 0 || a == 10 || a == 127 || a == 169 && b == 254 {
        return false;
    }

    if a == 100 && (64..=127).contains(&b) {
        return false;
    }

    if a == 172 && (16..=31).contains(&b) {
        return false;
    }

    if a == 192 && b == 168 {
        return false;
    }

    if a == 198 && (18..=19).contains(&b) {
        return false;
    }

    if a == 198 && b == 51 && c == 100 {
        return false;
    }

    if a == 203 && b == 0 && c == 113 {
        return false;
    }

    if a == 224 || a >= 240 {
        return false;
    }

    true
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return is_public_ipv4(mapped);
    }
    let octets = ip.octets();
    let [a, b, ..] = octets;

    if octets == [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1] {
        return false;
    }

    if octets.iter().all(|octet| *octet == 0) {
        return false;
    }

    if a == 0xff {
        return false;
    }

    if a == 0xfe && (b & 0xC0) == 0x80 {
        return false;
    }

    if a == 0xfc || a == 0xfd {
        return false;
    }

    true
}

fn parse_request_list(value: Value) -> Result<Vec<AlaveteliRequest>> {
    if value.is_array() {
        return serde_json::from_value(value).context("invalid request array");
    }

    if let Some(requests) = value.get("requests").cloned() {
        return serde_json::from_value(requests).context("invalid requests field");
    }

    Err(anyhow!(
        "updated requests response must be an array or requests object"
    ))
}

fn parse_search_response(value: Value) -> Result<Vec<AlaveteliRequest>> {
    if value.is_array() {
        return serde_json::from_value(value).context("invalid search results array");
    }

    if let Some(requests) = value.get("results").cloned() {
        return serde_json::from_value(requests).context("invalid results field");
    }

    if let Some(requests) = value.get("requests").cloned() {
        return serde_json::from_value(requests).context("invalid requests field");
    }

    Err(anyhow!(
        "search response must be an array or object with results/requests"
    ))
}

fn parse_authorities(value: Value) -> Result<Vec<Authority>> {
    if value.is_array() {
        return serde_json::from_value(value).context("invalid authority array");
    }

    if let Some(authorities) = value.get("authorities").cloned() {
        return serde_json::from_value(authorities).context("invalid authorities field");
    }

    Err(anyhow!(
        "authority response must be an array or object with an authorities field"
    ))
}

fn parse_api_version(value: Value) -> Result<String> {
    match value {
        Value::String(version) => Ok(version),
        Value::Object(map) => map
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| anyhow!("version endpoint did not include a version string")),
        _ => Err(anyhow!("version endpoint returned an unsupported payload")),
    }
}

fn validate_request_state(state: &str) -> Result<()> {
    match state {
        "waiting_response" | "rejected" | "successful" | "partially_successful" => Ok(()),
        _ => Err(anyhow!(
            "unsupported request state `{state}`; expected waiting_response, rejected, successful, or partially_successful"
        )),
    }
}

async fn ensure_success(response: GuardedResponse, endpoint: &str) -> Result<GuardedResponse> {
    if response.status.is_success() {
        return Ok(response);
    }

    let status = response.status;
    let retry_after = response
        .headers
        .get(header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);

    Err(
        anyhow::Error::new(SourceHttpError::new(status.as_u16())).context(api_status_error(
            endpoint,
            status,
            retry_after.as_deref(),
        )),
    )
}

fn is_bulk_export_url(url: &Url) -> bool {
    url.path().trim_end_matches('/') == "/api/v1/bulk_export"
}

fn api_status_error(endpoint: &str, status: StatusCode, retry_after: Option<&str>) -> String {
    let reason = match status {
        StatusCode::UNAUTHORIZED => "authentication failed; check the FYI API key",
        StatusCode::FORBIDDEN => "permission denied by the FYI API",
        StatusCode::NOT_FOUND => "the requested FYI API resource was not found",
        StatusCode::TOO_MANY_REQUESTS => "rate limited by the FYI API",
        status if status.is_server_error() => "the FYI API returned a server error",
        status if status.is_client_error() => "the FYI API rejected the request",
        _ => "the FYI API returned an unexpected status",
    };

    let retry_hint = retry_after
        .and_then(|value| {
            crate::agent_runtime::RateLimitSnapshot::from_headers([("retry-after", value)])
                .retry_after_seconds
        })
        .map(|value| format!("; retry after {value} seconds"))
        .unwrap_or_default();

    format!("{endpoint} returned HTTP {status}: {reason}{retry_hint}")
}

fn request_ids_from_feed(feed: &str) -> Vec<i64> {
    let mut ids = BTreeSet::new();
    for marker in ["/request/", "/requests/"] {
        let mut remaining = feed;
        while let Some(index) = remaining.find(marker) {
            let after_marker = &remaining[index + marker.len()..];
            let digits = after_marker
                .chars()
                .take_while(|ch| ch.is_ascii_digit())
                .collect::<String>();
            if let Ok(id) = digits.parse::<i64>() {
                ids.insert(id);
            }
            remaining = after_marker;
        }
    }
    ids.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{body_json, body_string_contains, header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn request(id: i64, title: &str, updated_at: &str) -> AlaveteliRequest {
        AlaveteliRequest {
            id,
            title: title.to_string(),
            body: "Body".to_string(),
            user_name: Some("FYI user".to_string()),
            status: Some("waiting_response".to_string()),
            created_at: Some("2026-06-30T00:00:00Z".to_string()),
            updated_at: Some(updated_at.to_string()),
            url: Some(format!("https://fyi.org.nz/request/{id}")),
            tags: None,
        }
    }

    #[test]
    fn validate_instance_url_rejects_private_targets_and_credentials() {
        assert!(SyncClient::new("https://www.fyi.org.nz").is_ok());
        assert!(SyncClient::new("https://127.0.0.1").is_err());
        assert!(SyncClient::new("https://example.local").is_err());
        assert!(SyncClient::new("https://example.com").is_ok());
        assert!(SyncClient::new("https://user:pass@example.com").is_err());
        assert!(SyncClient::new("https://example.com?x=1").is_err());
        assert!(SyncClient::new("http://127.0.0.1").is_err());
        assert!(SyncClient::new_for_testing("http://127.0.0.1").is_ok());
    }

    async fn replay_fixture_transport() -> WaybackTransport {
        let transport = WaybackTransport::new().unwrap();
        transport
            .client
            .middleware
            .lock()
            .await
            .pacing
            .current_delay = Duration::ZERO;
        transport
    }

    fn replay_fixture_url() -> Url {
        Url::parse("https://web.archive.org/web/20250101000000id_/https://example.test/item")
            .unwrap()
    }

    fn fixture_response(
        request: reqwest::Request,
        response: http::Response<reqwest::Body>,
    ) -> Result<(reqwest::Response, Url)> {
        let url = request.url().clone();
        Ok((response.into(), url))
    }

    #[tokio::test]
    async fn replay_http_client_never_retries_protocol_nacks() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::task::{Context, Poll};

        // Produce an actual remote REFUSED_STREAM over memory, not sockets.
        // A bare h2::Reason converted into an error is not remotely initiated
        // and would never exercise reqwest's default retry classifier.
        let (client_io, server_io) = tokio::io::duplex(4096);
        let nack = tokio::time::timeout(Duration::from_secs(2), async {
            let client = async {
                let (mut sender, connection) = h2::client::handshake(client_io).await.unwrap();
                let request = http::Request::builder()
                    .uri("https://example.test/")
                    .body(())
                    .unwrap();
                let (response, _) = sender.send_request(request, true).unwrap();
                tokio::select! {
                    response = response => response.unwrap_err(),
                    result = connection => panic!("connection ended before refusal: {result:?}"),
                }
            };
            let server = async {
                let mut connection = h2::server::handshake(server_io).await.unwrap();
                let (_, mut respond) = connection.accept().await.unwrap().unwrap();
                respond.send_reset(h2::Reason::REFUSED_STREAM);
                // Drive the queued reset until the client receives it and closes.
                let _ = connection.accept().await;
            };
            tokio::join!(client, server).0
        })
        .await
        .expect("in-memory HTTP/2 refusal must complete");
        assert!(nack.is_remote() && nack.is_reset());
        assert_eq!(nack.reason(), Some(h2::Reason::REFUSED_STREAM));

        type BoxError = Box<dyn std::error::Error + Send + Sync>;
        #[derive(Debug)]
        struct RefusedStream(Arc<h2::Error>);
        impl std::fmt::Display for RefusedStream {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("synthetic remote stream refusal")
            }
        }
        impl std::error::Error for RefusedStream {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                Some(self.0.as_ref())
            }
        }
        #[derive(Clone)]
        struct NackLayer {
            nack: Arc<h2::Error>,
            calls: Arc<AtomicUsize>,
        }
        #[derive(Clone)]
        struct NackService<S> {
            _inner: S,
            layer: NackLayer,
        }
        impl<S> tower::Layer<S> for NackLayer {
            type Service = NackService<S>;
            fn layer(&self, inner: S) -> Self::Service {
                NackService {
                    _inner: inner,
                    layer: self.clone(),
                }
            }
        }
        impl<S, Request> tower::Service<Request> for NackService<S>
        where
            S: tower::Service<Request>,
            S::Response: Send + 'static,
        {
            type Response = S::Response;
            type Error = BoxError;
            type Future = std::future::Ready<Result<Self::Response, Self::Error>>;
            fn poll_ready(&mut self, _context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
                Poll::Ready(Ok(()))
            }
            fn call(&mut self, _request: Request) -> Self::Future {
                // Never invoke the inner connector, DNS resolution or sockets.
                self.layer.calls.fetch_add(1, Ordering::SeqCst);
                std::future::ready(Err(Box::new(RefusedStream(self.layer.nack.clone()))))
            }
        }
        let nack = Arc::new(nack);
        let identity = crate::agent_runtime::ClientIdentity::default_identity(None).unwrap();
        for (builder, expect_retries) in [
            (Client::builder(), true),
            (wayback_http_client_builder(&identity).unwrap(), false),
        ] {
            let calls = Arc::new(AtomicUsize::new(0));
            let http = builder
                .no_proxy()
                .connector_layer(NackLayer {
                    nack: nack.clone(),
                    calls: calls.clone(),
                })
                .timeout(Duration::from_secs(2))
                .build()
                .unwrap();
            http.get(replay_fixture_url()).send().await.unwrap_err();
            let count = calls.load(Ordering::SeqCst);
            if expect_retries {
                assert!(count > 1, "control must exercise the default retry policy");
            } else {
                assert_eq!(count, 1, "Wayback must issue exactly one transport attempt");
            }
        }
    }

    #[tokio::test]
    async fn replay_transport_exposes_redirect_before_following_it() {
        let transport = replay_fixture_transport().await;
        let url = replay_fixture_url();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let response = transport
            .fetch_bound_origin_using(&url, Duration::from_secs(2), 1024, |request| {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                async move {
                    fixture_response(
                        request,
                        http::Response::builder()
                            .status(302)
                            .header(header::LOCATION, "https://example.invalid/unapproved")
                            .body(reqwest::Body::from(""))
                            .unwrap(),
                    )
                }
            })
            .await
            .unwrap();
        assert_eq!(response.status, StatusCode::FOUND);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn replay_transport_enforces_raw_limits_and_preserves_encoded_bytes() {
        use std::io::Write;
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(b"synthetic replay payload").unwrap();
        let encoded = encoder.finish().unwrap();
        let transport = replay_fixture_transport().await;
        let url = replay_fixture_url();
        let body = encoded.clone();
        let response = transport
            .fetch_bound_origin_using(&url, Duration::from_secs(2), 1024, |request| async move {
                assert_eq!(request.headers()[header::ACCEPT_ENCODING], "identity");
                fixture_response(
                    request,
                    http::Response::builder()
                        .status(200)
                        .header(header::CONTENT_ENCODING, "gzip")
                        .body(reqwest::Body::from(body))
                        .unwrap(),
                )
            })
            .await
            .unwrap();
        assert_eq!(response.body, encoded);
        assert_eq!(response.headers[header::CONTENT_ENCODING], "gzip");
        let body = encoded.clone();
        let error = transport
            .fetch_bound_origin_using(&url, Duration::from_secs(2), 2, |request| async move {
                fixture_response(
                    request,
                    http::Response::builder()
                        .status(200)
                        .body(reqwest::Body::from(body))
                        .unwrap(),
                )
            })
            .await
            .unwrap_err();
        assert!(format!("{error:#}").contains("byte limit"));
    }

    #[tokio::test]
    async fn replay_transport_rejects_foreign_origins_and_invalid_limits_before_io() {
        let transport = replay_fixture_transport().await;
        let local = replay_fixture_url();
        let foreign =
            Url::parse("https://example.invalid/web/20260101000000id_/https://example.invalid/")
                .unwrap();
        for (url, timeout, limit) in [
            (&foreign, Duration::from_secs(2), 1024),
            (&local, Duration::ZERO, 1024),
            (&local, Duration::from_secs(2), 0),
        ] {
            assert!(transport
                .fetch_bound_origin_using(url, timeout, limit, |_request| async {
                    panic!("invalid request must not reach transport")
                })
                .await
                .is_err());
        }
        assert!(transport
            .fetch(
                "https://example.invalid/web/20260101000000id_/https://example.invalid/",
                Duration::from_secs(2),
                1024
            )
            .await
            .is_err());
    }

    #[tokio::test]
    async fn replay_transport_rejects_oversized_chunked_bodies() {
        let transport = replay_fixture_transport().await;
        let url = replay_fixture_url();
        let error = transport
            .fetch_bound_origin_using(&url, Duration::from_secs(2), 5, |request| async move {
                let chunks = futures_util::stream::iter(vec![
                    Ok::<_, std::io::Error>(b"abc".to_vec()),
                    Ok::<_, std::io::Error>(b"def".to_vec()),
                ]);
                fixture_response(
                    request,
                    http::Response::builder()
                        .status(200)
                        .header(header::TRANSFER_ENCODING, "chunked")
                        .body(reqwest::Body::wrap_stream(chunks))
                        .unwrap(),
                )
            })
            .await
            .unwrap_err();
        assert!(format!("{error:#}").contains("maximum response bytes exceeded"));
    }

    #[tokio::test]
    async fn replay_transport_never_reuses_a_cached_response() {
        let transport = replay_fixture_transport().await;
        let url = replay_fixture_url();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        for _ in 0..2 {
            let response = transport
                .fetch_bound_origin_using(&url, Duration::from_secs(2), 1024, |request| {
                    calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    async move {
                        assert!(!request.headers().contains_key(header::IF_NONE_MATCH));
                        fixture_response(
                            request,
                            http::Response::builder()
                                .status(200)
                                .header(header::ETAG, "\"prior\"")
                                .body(reqwest::Body::from("fresh"))
                                .unwrap(),
                        )
                    }
                })
                .await
                .unwrap();
            assert_eq!(response.body, b"fresh");
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn replay_transport_preserves_a_304_as_an_observed_response() {
        let transport = replay_fixture_transport().await;
        let url = replay_fixture_url();
        let response = transport
            .fetch_bound_origin_using(&url, Duration::from_secs(2), 1024, |request| async move {
                fixture_response(
                    request,
                    http::Response::builder()
                        .status(304)
                        .body(reqwest::Body::from(""))
                        .unwrap(),
                )
            })
            .await
            .unwrap();
        assert_eq!(response.status, StatusCode::NOT_MODIFIED);
        assert!(response.body.is_empty());
    }

    #[tokio::test]
    async fn replay_transport_enforces_the_per_exchange_timeout() {
        let transport = replay_fixture_transport().await;
        let url = replay_fixture_url();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let error = transport
            .fetch_bound_origin_using(&url, Duration::from_millis(50), 1024, |_request| {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                std::future::pending::<Result<(reqwest::Response, Url)>>()
            })
            .await
            .unwrap_err();
        assert!(format!("{error:#}").contains("timed out"));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn pull_incremental_fetches_and_applies_remote_updates() {
        let server = MockServer::start().await;
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();
        let existing = request(1, "Existing request", "2026-06-30T00:00:00Z");
        db.upsert_synced_request(&existing, existing.updated_at.as_deref())
            .await
            .unwrap();
        Mock::given(method("GET"))
            .and(path("/api/v2/request.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "requests": [request(2, "Remote update", "2026-06-30T01:00:00Z")]
            })))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let report = client.pull_incremental(&db).await.unwrap();
        let saved = db.get_request(2).await.unwrap().unwrap();
        let metadata = db.get_request_sync_metadata(2).await.unwrap().unwrap();

        assert_eq!(report.fetched, 1);
        assert_eq!(report.applied, 1);
        assert_eq!(saved.title, "Remote update");
        assert_eq!(metadata.sync_status.as_str(), "clean");
    }

    #[tokio::test]
    async fn pull_receipt_binds_observed_response_and_applied_result() {
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();
        let existing = request(1, "Existing", "2026-06-30T00:00:00Z");
        db.upsert_synced_request(&existing, existing.updated_at.as_deref())
            .await
            .unwrap();
        let boundary = db.get_latest_sync_timestamp().await.unwrap().unwrap();
        let raw = serde_json::to_vec(&serde_json::json!({
            "requests": [request(2, "Synthetic update", "2026-06-30T01:00:00Z")]
        }))
        .unwrap();
        let client = SyncPullEvidenceClient::new("https://example.test").unwrap();
        let dir =
            tempfile::tempdir_in(std::fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let raw_path = dir.path().join("response.raw");
        let result_path = dir.path().join("result.json");
        let receipt_path = dir.path().join("receipt.json");
        let paths = SyncPullEvidencePaths {
            raw: &raw_path,
            result: &result_path,
            receipt: &receipt_path,
        };
        let supplied = raw.clone();
        let report = client
            .pull_using(&db, &paths, |url| async move {
                assert_eq!(url.path(), "/api/v2/request.json");
                assert!(url.query().is_some());
                Ok(pull_evidence::SyncPullResponse {
                    version: reqwest::Version::HTTP_11,
                    captured_at: time::OffsetDateTime::now_utc(),
                    status: StatusCode::OK,
                    url,
                    headers: header::HeaderMap::new(),
                    body: supplied,
                })
            })
            .await
            .unwrap();
        assert_eq!(report.fetched, 1);
        assert_eq!(
            db.get_request(2).await.unwrap().unwrap().title,
            "Synthetic update"
        );
        assert_eq!(std::fs::read(raw_path).unwrap(), raw);
        let receipt: Value = serde_json::from_slice(&std::fs::read(receipt_path).unwrap()).unwrap();
        crate::acquisition_receipts::verify_receipt_raw_bytes(&receipt, &raw).unwrap();
        crate::acquisition_receipts::verify_receipt_result_bytes(
            &receipt,
            &std::fs::read(result_path).unwrap(),
        )
        .unwrap();
        assert_eq!(receipt["command"], "sync-pull");
        assert_eq!(receipt["totals"]["requests"], 1);
        assert_eq!(receipt["status"], "succeeded");
        assert!(receipt["responses"][0]["url"]
            .as_str()
            .unwrap()
            .ends_with("?REDACTED"));
        assert_eq!(
            receipt["request_bounds"]["updated_since_sha256"],
            crate::provenance::sha256_hex(boundary.as_bytes())
        );
        assert!(!receipt["request_bounds"].to_string().contains(&boundary));
    }

    #[tokio::test]
    async fn pull_receipt_records_http_failure_without_applying_updates() {
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();
        let client = SyncPullEvidenceClient::new("https://example.test").unwrap();
        let dir =
            tempfile::tempdir_in(std::fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let raw_path = dir.path().join("response.raw");
        let result_path = dir.path().join("result.json");
        let receipt_path = dir.path().join("receipt.json");
        let paths = SyncPullEvidencePaths {
            raw: &raw_path,
            result: &result_path,
            receipt: &receipt_path,
        };
        assert!(client
            .pull_using(&db, &paths, |url| async move {
                Ok(pull_evidence::SyncPullResponse {
                    version: reqwest::Version::HTTP_11,
                    captured_at: time::OffsetDateTime::now_utc(),
                    status: StatusCode::SERVICE_UNAVAILABLE,
                    url,
                    headers: header::HeaderMap::new(),
                    body: b"synthetic failure".to_vec(),
                })
            })
            .await
            .is_err());
        let receipt: Value = serde_json::from_slice(&std::fs::read(receipt_path).unwrap()).unwrap();
        crate::acquisition_receipts::verify_receipt(&receipt).unwrap();
        assert_eq!(receipt["status"], "failed");
        assert_eq!(receipt["responses"][0]["status"], 503);
        assert_eq!(std::fs::read(raw_path).unwrap(), b"synthetic failure");
        assert!(db.get_request(2).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn pull_receipt_never_follows_a_redirect_or_replaces_evidence() {
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();
        let client = SyncPullEvidenceClient::new("https://example.test").unwrap();
        let dir =
            tempfile::tempdir_in(std::fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let raw_path = dir.path().join("response.raw");
        let result_path = dir.path().join("result.json");
        let receipt_path = dir.path().join("receipt.json");
        let paths = SyncPullEvidencePaths {
            raw: &raw_path,
            result: &result_path,
            receipt: &receipt_path,
        };
        std::fs::write(&receipt_path, b"preserve").unwrap();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        assert!(client
            .pull_using(&db, &paths, |_url| {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                async { Err(anyhow!("must not execute")) }
            })
            .await
            .is_err());
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(std::fs::read(&receipt_path).unwrap(), b"preserve");
        std::fs::remove_file(&receipt_path).unwrap();
        assert!(client
            .pull_using(&db, &paths, |url| {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                async move {
                    let mut headers = header::HeaderMap::new();
                    headers.insert(header::LOCATION, "/unapproved".parse().unwrap());
                    Ok(pull_evidence::SyncPullResponse {
                        version: reqwest::Version::HTTP_11,
                        captured_at: time::OffsetDateTime::now_utc(),
                        status: StatusCode::FOUND,
                        url,
                        headers,
                        body: Vec::new(),
                    })
                }
            })
            .await
            .is_err());
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        let receipt: Value = serde_json::from_slice(&std::fs::read(receipt_path).unwrap()).unwrap();
        assert_eq!(receipt["status"], "failed");
        assert_eq!(receipt["responses"][0]["status"], 302);
    }

    #[tokio::test]
    async fn pull_receipt_does_not_claim_an_incomplete_response() {
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();
        let client = SyncPullEvidenceClient::new("https://example.test").unwrap();
        let dir =
            tempfile::tempdir_in(std::fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let raw = dir.path().join("response.raw");
        let result = dir.path().join("result.json");
        let receipt = dir.path().join("receipt.json");
        let paths = SyncPullEvidencePaths {
            raw: &raw,
            result: &result,
            receipt: &receipt,
        };
        let error = client
            .pull_using(&db, &paths, |_url| async {
                Err(anyhow!("synthetic incomplete response"))
            })
            .await
            .unwrap_err();
        assert!(error.to_string().contains("no receipt was published"));
        assert!(!raw.exists() && !result.exists() && !receipt.exists());
        assert!(db.get_request(2).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn pull_receipt_rejects_unexpected_url_and_oversized_body_without_evidence() {
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();
        let client = SyncPullEvidenceClient::new("https://example.test").unwrap();
        let dir =
            tempfile::tempdir_in(std::fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let raw = dir.path().join("response.raw");
        let result = dir.path().join("result.json");
        let receipt = dir.path().join("receipt.json");
        let paths = SyncPullEvidencePaths {
            raw: &raw,
            result: &result,
            receipt: &receipt,
        };
        let wrong_url = client
            .pull_using(&db, &paths, |_| async {
                Ok(pull_evidence::SyncPullResponse {
                    version: reqwest::Version::HTTP_11,
                    captured_at: time::OffsetDateTime::now_utc(),
                    status: StatusCode::OK,
                    url: Url::parse("https://other.example.test/api/v2/request.json").unwrap(),
                    headers: header::HeaderMap::new(),
                    body: b"{}".to_vec(),
                })
            })
            .await;
        assert!(wrong_url.is_err());
        let oversized = client
            .pull_using(&db, &paths, |url| async move {
                Ok(pull_evidence::SyncPullResponse {
                    version: reqwest::Version::HTTP_11,
                    captured_at: time::OffsetDateTime::now_utc(),
                    status: StatusCode::OK,
                    url,
                    headers: header::HeaderMap::new(),
                    body: vec![0; 16 * 1024 * 1024 + 1],
                })
            })
            .await;
        assert!(oversized.is_err());
        assert!(!raw.exists() && !result.exists() && !receipt.exists());
    }

    #[cfg(unix)]
    #[test]
    fn pull_evidence_preflight_rejects_symlinked_parent_traversal() {
        let dir =
            tempfile::tempdir_in(std::fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let nested = dir.path().join("nested");
        std::fs::create_dir(&nested).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&nested, &link).unwrap();
        let raw = link.join("../response.raw");
        let result = dir.path().join("result.json");
        let receipt = dir.path().join("receipt.json");
        let paths = SyncPullEvidencePaths {
            raw: &raw,
            result: &result,
            receipt: &receipt,
        };
        assert!(preflight_sync_pull_evidence(&paths, None).is_err());
        assert!(!dir.path().join("response.raw").exists());
    }

    #[test]
    fn pull_evidence_preflight_rejects_nested_paths_and_sqlite_sidecars() {
        let dir =
            tempfile::tempdir_in(std::fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
        let database = dir.path().join("sync.db");
        let raw = dir.path().join("nested");
        let nested_result = raw.join("result.json");
        let receipt = dir.path().join("receipt.json");
        let nested = SyncPullEvidencePaths {
            raw: &raw,
            result: &nested_result,
            receipt: &receipt,
        };
        assert!(preflight_sync_pull_evidence(&nested, Some(&database)).is_err());
        assert!(!raw.exists());
        let sidecar = dir.path().join("sync.db-wal");
        let result = dir.path().join("result.json");
        let colliding = SyncPullEvidencePaths {
            raw: &sidecar,
            result: &result,
            receipt: &receipt,
        };
        assert!(preflight_sync_pull_evidence(&colliding, Some(&database)).is_err());
        assert!(!database.exists());
    }

    #[tokio::test]
    async fn search_requests_parses_results_payload() {
        let server = MockServer::start().await;

        Mock::given(method("GET"))
            .and(path("/search.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "results": [{
                    "id": 77,
                    "title": "Search result",
                    "body": "Body"
                }]
            })))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let requests = client.search_requests("transparency").await.unwrap();

        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].id, 77);
        assert_eq!(requests[0].title, "Search result");
    }

    #[tokio::test]
    async fn search_request_ids_from_feed_propagates_query_and_deduplicates_ids() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/search.rss"))
            .and(query_param("q", "open data"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                r#"<rss><item><link>https://fyi.org.nz/request/77/a</link></item><item><link>https://fyi.org.nz/requests/77/b</link></item><item><link>https://fyi.org.nz/request/88/c</link></item></rss>"#,
            ))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        assert_eq!(
            client
                .search_request_ids_from_feed("open data")
                .await
                .unwrap(),
            vec![77, 88]
        );
    }

    #[tokio::test]
    async fn search_request_ids_from_feed_propagates_http_errors_without_body() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/search.rss"))
            .respond_with(ResponseTemplate::new(503).set_body_string("secret-token"))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let error = client
            .search_request_ids_from_feed("open data")
            .await
            .expect_err("feed HTTP failures must be surfaced");
        let message = error.to_string();

        assert!(message.contains("HTTP 503"));
        assert!(message.contains("server error"));
        assert!(!message.contains("secret-token"));
    }

    #[tokio::test]
    async fn response_byte_guardrail_blocks_the_next_remote_call() {
        let server = MockServer::start().await;
        let mock = Mock::given(method("GET"))
            .and(path("/api/v2/version.json"))
            .respond_with(ResponseTemplate::new(200).set_body_string("12345"));
        let mock_guard = mock.expect(1).mount_as_scoped(&server).await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        client
            .middleware
            .lock()
            .await
            .guardrails
            .config
            .max_response_bytes = 3;

        let first = client.get_api_version().await;
        assert!(first.is_err());
        let second = client.get_api_version().await;
        let error = second.expect_err("tripped response guardrail must halt the next call");
        let error_text = format!("{error:#}");
        assert!(error_text.contains("outbound request blocked"));
        assert!(error_text.contains("maximum response bytes reached"));
        assert_eq!(mock_guard.received_requests().await.len(), 1);
    }

    #[tokio::test]
    async fn conditional_get_reuses_cached_body_after_not_modified() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v2/version.json"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("ETag", "\"version-1\"")
                    .set_body_string("\"1.0\""),
            )
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v2/version.json"))
            .and(header("If-None-Match", "\"version-1\""))
            .respond_with(ResponseTemplate::new(304))
            .expect(1)
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        assert_eq!(client.get_api_version().await.unwrap(), "1.0");
        assert_eq!(client.get_api_version().await.unwrap(), "1.0");
    }

    #[tokio::test]
    async fn validator_cache_is_not_replaced_by_error_response() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v2/version.json"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("ETag", "\"stable\"")
                    .set_body_string("\"1.0\""),
            )
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v2/version.json"))
            .and(header("If-None-Match", "\"stable\""))
            .respond_with(ResponseTemplate::new(500).set_body_string("temporary"))
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v2/version.json"))
            .and(header("If-None-Match", "\"stable\""))
            .respond_with(ResponseTemplate::new(304))
            .expect(1)
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        assert_eq!(client.get_api_version().await.unwrap(), "1.0");
        assert!(client.get_api_version().await.is_err());
        assert_eq!(client.get_api_version().await.unwrap(), "1.0");
    }

    #[tokio::test]
    async fn bot_token_is_opt_in_and_bulk_export_is_bounded() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/bulk_export"))
            .and(header("X-FYI-Bot-Token", "bot-secret"))
            .respond_with(ResponseTemplate::new(200).set_body_string("{\"id\":1}\n{\"id\":2}\n"))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri())
            .unwrap()
            .with_bot_token(Some("bot-secret".to_string()));
        let items = client
            .bulk_export(BulkExportLimits {
                max_items: 2,
                max_bytes: 64,
                max_duration: Duration::from_secs(5),
            })
            .await
            .unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["id"], 1);
    }

    #[tokio::test]
    async fn unauthorized_bulk_export_does_not_fallback_to_unbounded_api() {
        let server = MockServer::start().await;
        let bulk = Mock::given(method("GET"))
            .and(path("/api/v1/bulk_export"))
            .respond_with(ResponseTemplate::new(403))
            .expect(1)
            .mount_as_scoped(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v2/request.json"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let error = client
            .bulk_export(BulkExportLimits::default())
            .await
            .expect_err("unauthorized export must fail closed");
        assert!(error.to_string().contains("HTTP 403"));
        assert_eq!(bulk.received_requests().await.len(), 1);
    }

    #[tokio::test]
    async fn request_count_guardrail_blocks_the_next_remote_call() {
        let server = MockServer::start().await;
        let mock = Mock::given(method("GET"))
            .and(path("/api/v2/version.json"))
            .respond_with(ResponseTemplate::new(200).set_body_string("\"1.0\""));
        let mock_guard = mock.expect(1).mount_as_scoped(&server).await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        client
            .middleware
            .lock()
            .await
            .guardrails
            .config
            .max_requests = 1;

        assert_eq!(client.get_api_version().await.unwrap(), "1.0");
        let error = client
            .get_api_version()
            .await
            .expect_err("request count guardrail must halt the next call");
        let error_text = format!("{error:#}");
        assert!(error_text.contains("outbound request blocked"));
        assert!(error_text.contains("maximum request count reached"));
        assert_eq!(mock_guard.received_requests().await.len(), 1);
    }

    #[tokio::test]
    async fn search_requests_with_options_applies_pagination_sort_and_filter() {
        let server = MockServer::start().await;

        Mock::given(method("GET"))
            .and(path("/search.json"))
            .and(query_param("q", "transparency"))
            .and(query_param("page", "2"))
            .and(query_param("per_page", "25"))
            .and(query_param("sort", "updated"))
            .and(query_param("filter", "awaiting_response"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "results": [{
                    "id": 88,
                    "title": "Filtered search result",
                    "body": "Body"
                }]
            })))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let requests = client
            .search_requests_with_options(&SearchOptions {
                query: Some("transparency".to_string()),
                page: Some(2),
                per_page: Some(25),
                sort: Some("updated".to_string()),
                filter: Some("awaiting_response".to_string()),
            })
            .await
            .unwrap();

        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].id, 88);
        assert_eq!(requests[0].title, "Filtered search result");
    }

    #[tokio::test]
    async fn add_correspondence_posts_payload_and_parses_response() {
        let server = MockServer::start().await;
        let payload = AddCorrespondencePayload {
            direction: crate::api::CorrespondenceDirection::Response,
            body: "The request has been received.".to_string(),
            sent_at: "2026-07-11T00:00:00Z".to_string(),
            state: Some("waiting_response".to_string()),
        };

        Mock::given(method("POST"))
            .and(path("/api/v2/request/42/correspondence.json"))
            .and(body_json(&payload))
            .respond_with(
                ResponseTemplate::new(201).set_body_json(CorrespondenceResponse { success: true }),
            )
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let response = client.add_correspondence(42, &payload).await.unwrap();

        assert!(response.success);
    }

    #[tokio::test]
    async fn add_correspondence_with_attachments_posts_multipart_parts() {
        let server = MockServer::start().await;
        let attachment = std::env::temp_dir().join(format!(
            "fyi-cli-sync-attachment-{}.txt",
            std::process::id()
        ));
        std::fs::write(&attachment, "attachment-data").unwrap();

        Mock::given(method("POST"))
            .and(path("/api/v2/request/42/correspondence.json"))
            .and(body_string_contains("name=\"direction\""))
            .and(body_string_contains("name=\"body\""))
            .and(body_string_contains("name=\"attachment_0\""))
            .and(body_string_contains("attachment-data"))
            .respond_with(
                ResponseTemplate::new(201).set_body_json(CorrespondenceResponse { success: true }),
            )
            .mount(&server)
            .await;

        let payload = AddCorrespondencePayload {
            direction: crate::api::CorrespondenceDirection::Response,
            body: "See the attached file.".to_string(),
            sent_at: "2026-07-11T00:00:00Z".to_string(),
            state: Some("successful".to_string()),
        };
        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let response = client
            .add_correspondence_with_attachments(42, &payload, std::slice::from_ref(&attachment))
            .await
            .unwrap();

        std::fs::remove_file(&attachment).unwrap();
        assert!(response.success);
    }

    #[tokio::test]
    async fn add_correspondence_with_attachments_rejects_oversized_files() {
        let server = MockServer::start().await;
        let attachment = std::env::temp_dir().join(format!(
            "fyi-cli-sync-oversized-attachment-{}.bin",
            std::process::id()
        ));
        let file = tokio::fs::File::create(&attachment).await.unwrap();
        file.set_len(50 * 1024 * 1024 + 1).await.unwrap();
        drop(file);

        let payload = AddCorrespondencePayload {
            direction: crate::api::CorrespondenceDirection::Response,
            body: "Too large".to_string(),
            sent_at: "2026-07-11T00:00:00Z".to_string(),
            state: None,
        };
        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let error = client
            .add_correspondence_with_attachments(42, &payload, std::slice::from_ref(&attachment))
            .await
            .expect_err("oversized attachments must be rejected before upload");

        std::fs::remove_file(&attachment).unwrap();
        assert!(error.to_string().contains("50 MiB upload limit"));
    }

    #[tokio::test]
    async fn add_correspondence_with_attachments_reports_missing_files() {
        let server = MockServer::start().await;
        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let missing = std::env::temp_dir().join(format!(
            "fyi-cli-sync-missing-attachment-{}.bin",
            std::process::id()
        ));
        let payload = AddCorrespondencePayload {
            direction: crate::api::CorrespondenceDirection::Response,
            body: "Missing attachment".to_string(),
            sent_at: "2026-07-11T00:00:00Z".to_string(),
            state: None,
        };

        let error = client
            .add_correspondence_with_attachments(42, &payload, std::slice::from_ref(&missing))
            .await
            .expect_err("missing attachments must fail before upload");

        assert!(error.to_string().contains("failed to inspect attachment"));
    }

    #[tokio::test]
    async fn add_correspondence_with_attachments_rejects_count_and_mime_bounds() {
        let server = MockServer::start().await;
        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let payload = AddCorrespondencePayload {
            direction: crate::api::CorrespondenceDirection::Response,
            body: "bounded attachments".to_string(),
            sent_at: "2026-07-11T00:00:00Z".to_string(),
            state: None,
        };
        let mut files = Vec::new();
        for index in 0..9 {
            let path = std::env::temp_dir().join(format!(
                "fyi-cli-sync-count-{index}-{}.txt",
                std::process::id()
            ));
            std::fs::write(&path, b"x").unwrap();
            files.push(path);
        }
        let error = client
            .add_correspondence_with_attachments(42, &payload, &files)
            .await
            .expect_err("attachment count must be bounded");
        assert!(error.to_string().contains("8 file limit"));
        for path in &files {
            std::fs::remove_file(path).unwrap();
        }

        let unsupported =
            std::env::temp_dir().join(format!("fyi-cli-sync-mime-{}.exe", std::process::id()));
        std::fs::write(&unsupported, b"not an executable").unwrap();
        let error = client
            .add_correspondence_with_attachments(42, &payload, std::slice::from_ref(&unsupported))
            .await
            .expect_err("unsupported MIME types must be rejected");
        assert!(error.to_string().contains("unsupported MIME type"));
        std::fs::remove_file(unsupported).unwrap();
    }

    #[tokio::test]
    async fn add_correspondence_with_attachments_rejects_aggregate_bytes() {
        let server = MockServer::start().await;
        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let payload = AddCorrespondencePayload {
            direction: crate::api::CorrespondenceDirection::Response,
            body: "aggregate bound".to_string(),
            sent_at: "2026-07-11T00:00:00Z".to_string(),
            state: None,
        };
        let mut files = Vec::new();
        for index in 0..3 {
            let path = std::env::temp_dir().join(format!(
                "fyi-cli-sync-total-{index}-{}.txt",
                std::process::id()
            ));
            let file = tokio::fs::File::create(&path).await.unwrap();
            file.set_len(40 * 1024 * 1024).await.unwrap();
            drop(file);
            files.push(path);
        }
        let error = client
            .add_correspondence_with_attachments(42, &payload, &files)
            .await
            .expect_err("aggregate attachment bytes must be bounded");
        assert!(error.to_string().contains("100 MiB aggregate"));
        for path in &files {
            std::fs::remove_file(path).unwrap();
        }
    }

    #[tokio::test]
    async fn update_request_state_puts_payload_and_parses_response() {
        let server = MockServer::start().await;
        let payload = UpdateRequestStatePayload {
            state: "successful".to_string(),
        };

        Mock::given(method("PUT"))
            .and(path("/api/v2/request/42/state.json"))
            .and(body_json(&payload))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(UpdateRequestStateResponse { updated: true }),
            )
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let response = client.update_request_state(42, &payload).await.unwrap();

        assert!(response.updated);
    }

    #[test]
    fn validate_request_state_accepts_documented_states() {
        for state in [
            "waiting_response",
            "rejected",
            "successful",
            "partially_successful",
        ] {
            assert!(
                validate_request_state(state).is_ok(),
                "state {state} should be valid"
            );
        }
    }

    #[tokio::test]
    async fn update_request_state_rejects_unknown_state_before_network_call() {
        let server = MockServer::start().await;
        let mock = Mock::given(method("PUT"))
            .and(path("/api/v2/request/42/state.json"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(UpdateRequestStateResponse { updated: true }),
            )
            .expect(0)
            .mount_as_scoped(&server)
            .await;
        let client = SyncClient::new_for_testing(&server.uri()).unwrap();

        let error = client
            .update_request_state(
                42,
                &UpdateRequestStatePayload {
                    state: "unknown_state".to_string(),
                },
            )
            .await
            .expect_err("unknown states must fail closed");

        assert!(error.to_string().contains("unsupported request state"));
        assert_eq!(mock.received_requests().await.len(), 0);
    }

    #[tokio::test]
    async fn update_request_state_if_current_puts_only_after_matching_fetch() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v2/request/42.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(request(
                42,
                "Current request",
                "2026-07-11T00:00:00Z",
            )))
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/api/v2/request/42/state.json"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(UpdateRequestStateResponse { updated: true }),
            )
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let response = client
            .update_request_state_if_current(
                42,
                "waiting_response",
                &UpdateRequestStatePayload {
                    state: "successful".to_string(),
                },
            )
            .await
            .unwrap();

        assert!(response.updated);
    }

    #[tokio::test]
    async fn update_request_state_if_current_forwards_etag_as_if_match() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v2/request/42.json"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("ETag", "\"req-42-v1\"")
                    .set_body_json(request(42, "Current request", "2026-07-11T00:00:00Z")),
            )
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/api/v2/request/42/state.json"))
            .and(wiremock::matchers::header("If-Match", "\"req-42-v1\""))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "request_id": 42,
                "state": "successful",
                "updated": true
            })))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let response = client
            .update_request_state_if_current(
                42,
                "waiting_response",
                &UpdateRequestStatePayload {
                    state: "successful".to_string(),
                },
            )
            .await
            .unwrap();

        assert!(response.updated);
    }

    #[tokio::test]
    async fn update_request_state_if_current_rejects_stale_state_before_put() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v2/request/42.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(request(
                42,
                "Current request",
                "2026-07-11T00:00:00Z",
            )))
            .mount(&server)
            .await;
        let put = Mock::given(method("PUT"))
            .and(path("/api/v2/request/42/state.json"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount_as_scoped(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let error = client
            .update_request_state_if_current(
                42,
                "rejected",
                &UpdateRequestStatePayload {
                    state: "successful".to_string(),
                },
            )
            .await
            .expect_err("stale state must fail before PUT");

        assert!(error.to_string().contains("state changed"));
        assert_eq!(put.received_requests().await.len(), 0);
    }

    #[tokio::test]
    async fn list_authorities_parses_wrapped_authority_payload() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v2/authority.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "authorities": [{
                    "id": "42",
                    "slug": "example-ministry",
                    "name": "Example Ministry",
                    "url": "https://example.com/body/example-ministry"
                }]
            })))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let authorities = client.list_authorities().await.unwrap();

        assert_eq!(authorities.len(), 1);
        assert_eq!(authorities[0].slug.as_deref(), Some("example-ministry"));
        assert_eq!(authorities[0].name.as_deref(), Some("Example Ministry"));
    }

    #[tokio::test]
    async fn list_authorities_propagates_http_errors_without_body() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v2/authority.json"))
            .respond_with(ResponseTemplate::new(502).set_body_string("secret-token"))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let error = client
            .list_authorities()
            .await
            .expect_err("authority HTTP failures must be surfaced");
        let message = error.to_string();

        assert!(message.contains("HTTP 502"));
        assert!(message.contains("server error"));
        assert!(!message.contains("secret-token"));
    }

    #[tokio::test]
    async fn list_authorities_matching_filters_case_insensitively() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v2/authority.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "authorities": [
                    {"id": "1", "slug": "health-ministry", "name": "Health Ministry"},
                    {"id": "2", "slug": "transport-agency", "name": "Transport Agency"}
                ]
            })))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let authorities = client.list_authorities_matching("  HEALTH ").await.unwrap();

        assert_eq!(authorities.len(), 1);
        assert_eq!(authorities[0].id.as_deref(), Some("1"));
    }

    #[tokio::test]
    async fn get_api_version_parses_object_payload() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v2/version.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "version": "2.4.1"
            })))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();

        assert_eq!(client.get_api_version().await.unwrap(), "2.4.1");
    }

    #[tokio::test]
    async fn health_check_reports_reachable_successful_api() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v2/request.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "requests": []
            })))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let health = client.health_check().await;

        assert_eq!(
            health,
            SyncHealth {
                network_reachable: true,
                api_reachable: true,
            }
        );
    }

    #[tokio::test]
    async fn build_prefilled_url_includes_title_and_body() {
        let server = MockServer::start().await;
        let client = SyncClient::new_for_testing(&server.uri()).unwrap();

        let url = client
            .build_prefilled_url("ministry", "My title", "My body", Some("foo"))
            .await
            .unwrap();

        assert!(url.to_string().contains("/new/ministry"));
        assert!(url.to_string().contains("title=My+title"));
        assert!(url.to_string().contains("body=My+body"));
        assert!(url.to_string().contains("tags=foo"));
    }

    #[tokio::test]
    async fn build_prefilled_url_supports_common_authority_slug_variants() {
        let server = MockServer::start().await;
        let client = SyncClient::new_for_testing(&server.uri()).unwrap();

        for slug in ["ministry-of-health", "city-council", "public-university"] {
            let url = client
                .build_prefilled_url(slug, "Title", "Body", None)
                .await
                .unwrap();

            assert_eq!(url.path(), format!("/new/{slug}"));
            assert_eq!(
                url.query_pairs().collect::<Vec<_>>(),
                vec![
                    ("title".into(), "Title".into()),
                    ("body".into(), "Body".into())
                ]
            );
        }
    }

    #[tokio::test]
    async fn build_prefilled_url_encodes_unicode_and_reserved_query_values() {
        let server = MockServer::start().await;
        let client = SyncClient::new_for_testing(&server.uri()).unwrap();

        let url = client
            .build_prefilled_url(
                "records-office",
                "Budget & records",
                "Café / fiscal year?",
                Some("finance & retention"),
            )
            .await
            .unwrap();
        let query: std::collections::BTreeMap<_, _> = url.query_pairs().into_owned().collect();

        assert_eq!(query["title"], "Budget & records");
        assert_eq!(query["body"], "Café / fiscal year?");
        assert_eq!(query["tags"], "finance & retention");
        assert!(url.as_str().contains("%26"));
        assert!(url.as_str().contains("%C3%A9"));
    }

    #[tokio::test]
    async fn build_prefilled_url_omits_blank_tags() {
        let server = MockServer::start().await;
        let client = SyncClient::new_for_testing(&server.uri()).unwrap();

        let url = client
            .build_prefilled_url("agency", "Title", "Body", Some("  "))
            .await
            .unwrap();

        assert!(!url.query_pairs().any(|(key, _)| key == "tags"));
    }

    #[test]
    fn rejects_non_https_or_private_targets() {
        assert!(SyncClient::new("http://example.com").is_err());
        assert!(SyncClient::new("https://localhost").is_err());
        assert!(SyncClient::new("https://127.0.0.1").is_err());
    }

    #[test]
    fn contract_fixtures_match_sync_parser_expectations() {
        let success =
            include_str!("../../../tests/fixtures/api_contracts/request-list-success.json");
        let missing_required = include_str!(
            "../../../tests/fixtures/api_contracts/request-list-missing-required.json"
        );
        let create_success =
            include_str!("../../../tests/fixtures/api_contracts/create-request-success.json");

        let requests =
            parse_request_list(serde_json::from_str(success).expect("valid success fixture"))
                .expect("success fixture parses");
        let create_response: CreateRequestResponse =
            serde_json::from_str(create_success).expect("valid create response fixture");
        let missing_error = parse_request_list(
            serde_json::from_str(missing_required).expect("valid error fixture"),
        )
        .unwrap_err()
        .to_string();

        assert_eq!(requests[0].id, 1001);
        assert_eq!(create_response.id, 2001);
        assert!(missing_error.contains("invalid requests field"));
    }

    #[tokio::test]
    async fn feed_and_error_fixtures_match_sync_expectations() {
        let rss = include_str!("../../../tests/fixtures/api_contracts/feed-rss-v1.xml");
        let atom = include_str!("../../../tests/fixtures/api_contracts/feed-atom-v1.xml");
        assert_eq!(request_ids_from_feed(rss), vec![1001, 1002]);
        assert_eq!(request_ids_from_feed(atom), vec![2001, 2002]);

        let error_fixtures = [
            (
                401_u16,
                include_str!("../../../tests/fixtures/api_contracts/error-401-unauthorized.json"),
                "Authentication credentials were missing or invalid.",
            ),
            (
                403_u16,
                include_str!("../../../tests/fixtures/api_contracts/error-403-forbidden.json"),
                "The authenticated client is not permitted to perform this action.",
            ),
            (
                404_u16,
                include_str!("../../../tests/fixtures/api_contracts/error-404-not-found.json"),
                "The requested FOIA record was not found.",
            ),
            (
                503_u16,
                include_str!("../../../tests/fixtures/api_contracts/error-503-unavailable.json"),
                "Upstream service is temporarily unavailable.",
            ),
        ];

        for (status, body, secret_message) in error_fixtures {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/api/v2/request/999.json"))
                .respond_with(ResponseTemplate::new(status).set_body_string(body))
                .mount(&server)
                .await;

            let client = SyncClient::new_for_testing(&server.uri()).unwrap();
            let err = client.fetch_request(999).await.unwrap_err().to_string();
            assert!(
                !err.contains(secret_message),
                "status {status} leaked body: {err}"
            );
        }
    }

    #[tokio::test]
    async fn pull_incremental_accepts_unexpected_optional_fields() {
        let server = MockServer::start().await;
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();

        Mock::given(method("GET"))
            .and(path("/api/v2/request.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "requests": [{
                    "id": 71,
                    "title": "Forward compatible request",
                    "body": "Body",
                    "updated_at": "2026-06-30T08:00:00Z",
                    "future_optional_field": {
                        "ignored": true
                    }
                }]
            })))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let report = client.pull_incremental(&db).await.unwrap();
        let saved = db.get_request(71).await.unwrap().unwrap();

        assert_eq!(report.fetched, 1);
        assert_eq!(saved.title, "Forward compatible request");
    }

    #[tokio::test]
    async fn pull_incremental_rejects_malformed_json_without_local_changes() {
        let server = MockServer::start().await;
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();
        let local = request(72, "Local preserved", "2026-06-30T08:00:00Z");
        db.insert_request(&local).await.unwrap();

        Mock::given(method("GET"))
            .and(path("/api/v2/request.json"))
            .respond_with(ResponseTemplate::new(200).set_body_string("{not valid json"))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let error = client.pull_incremental(&db).await.unwrap_err().to_string();
        let saved = db.get_request(72).await.unwrap().unwrap();

        assert!(error.contains("failed to parse updated requests JSON"));
        assert_eq!(saved.title, "Local preserved");
    }

    #[tokio::test]
    async fn pull_incremental_rejects_missing_required_fields_without_local_changes() {
        let server = MockServer::start().await;
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();
        let local = request(73, "Local required fields", "2026-06-30T08:00:00Z");
        db.insert_request(&local).await.unwrap();

        Mock::given(method("GET"))
            .and(path("/api/v2/request.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "requests": [{
                    "id": 73,
                    "body": "Missing title"
                }]
            })))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let error = client.pull_incremental(&db).await.unwrap_err().to_string();
        let saved = db.get_request(73).await.unwrap().unwrap();

        assert!(error.contains("invalid requests field"));
        assert_eq!(saved.title, "Local required fields");
    }

    #[tokio::test]
    async fn pull_incremental_returns_non_secret_rate_limit_context() {
        let server = MockServer::start().await;
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();

        Mock::given(method("GET"))
            .and(path("/api/v2/request.json"))
            .respond_with(
                ResponseTemplate::new(429)
                    .insert_header("Retry-After", "60")
                    .set_body_string("api_key=secret-token"),
            )
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let error = client.pull_incremental(&db).await.unwrap_err().to_string();

        assert!(error.contains("updated requests endpoint returned HTTP 429"));
        assert!(error.contains("rate limited"));
        assert!(error.contains("retry after 60 seconds"));
        assert!(!error.contains("secret-token"));
    }

    #[tokio::test]
    async fn rate_limit_feedback_enters_instance_scoped_backoff() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v2/version.json"))
            .respond_with(
                ResponseTemplate::new(429)
                    .insert_header("Retry-After", "0")
                    .insert_header("RateLimit-Remaining", "0")
                    .set_body_string("token=do-not-expose"),
            )
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let error = client.get_api_version().await.unwrap_err().to_string();
        assert!(error.contains("rate limited"));
        assert!(!error.contains("do-not-expose"));
        let middleware = client.middleware.lock().await;
        assert_eq!(
            middleware.pacing.state,
            crate::agent_runtime::PacingState::BackingOff
        );
        assert!(middleware
            .memory
            .get(
                Url::parse(&server.uri()).unwrap().host_str().unwrap(),
                "alaveteli_api"
            )
            .is_some());
    }

    #[tokio::test]
    async fn fetch_request_returns_auth_and_not_found_context() {
        for (status, expected) in [
            (StatusCode::UNAUTHORIZED, "authentication failed"),
            (StatusCode::FORBIDDEN, "permission denied"),
            (StatusCode::NOT_FOUND, "not found"),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/api/v2/request/74.json"))
                .respond_with(ResponseTemplate::new(status.as_u16()))
                .mount(&server)
                .await;

            let client = SyncClient::new_for_testing(&server.uri()).unwrap();
            let error = client.fetch_request(74).await.unwrap_err().to_string();

            assert!(error.contains(&format!("HTTP {status}")));
            assert!(error.contains(expected));
        }
    }

    #[tokio::test]
    async fn pull_feed_fetches_watched_request_records() {
        let server = MockServer::start().await;
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();

        Mock::given(method("GET"))
            .and(path("/feed.atom"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                r#"<feed><entry><link href="https://fyi.org.nz/request/33/example"/></entry></feed>"#,
            ))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v2/request/33.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(request(
                33,
                "Feed request",
                "2026-06-30T02:00:00Z",
            )))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let report = client
            .pull_feed(&db, &format!("{}/feed.atom", server.uri()))
            .await
            .unwrap();
        let saved = db.get_request(33).await.unwrap().unwrap();

        assert_eq!(report.source, "feed");
        assert_eq!(report.fetched, 1);
        assert_eq!(saved.title, "Feed request");
    }

    #[tokio::test]
    async fn pull_authority_feed_builds_feed_route_and_applies_requests() {
        let server = MockServer::start().await;
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();

        Mock::given(method("GET"))
            .and(path("/body/ministry-of-health/feed"))
            .respond_with(ResponseTemplate::new(200).set_body_string(
                r#"<feed><entry><link href="https://fyi.org.nz/request/34/example"/></entry></feed>"#,
            ))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v2/request/34.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(request(
                34,
                "Authority feed request",
                "2026-06-30T02:30:00Z",
            )))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let report = client
            .pull_authority_feed(&db, "body/ministry-of-health")
            .await
            .unwrap();

        assert_eq!(report.fetched, 1);
        assert_eq!(
            db.get_request(34).await.unwrap().unwrap().title,
            "Authority feed request"
        );
    }

    #[tokio::test]
    async fn pull_authority_feed_rejects_query_and_fragment_paths() {
        let server = MockServer::start().await;
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();
        let client = SyncClient::new_for_testing(&server.uri()).unwrap();

        for path in ["body/ministry?status=open", "body/ministry#recent", "  "] {
            assert!(client.pull_authority_feed(&db, path).await.is_err());
        }
    }

    #[tokio::test]
    async fn pull_authority_feed_propagates_http_errors_without_body() {
        let server = MockServer::start().await;
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();
        Mock::given(method("GET"))
            .and(path("/body/ministry/feed"))
            .respond_with(ResponseTemplate::new(429).set_body_string("secret-token"))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let error = client
            .pull_authority_feed(&db, "body/ministry")
            .await
            .expect_err("authority feed HTTP failures must be surfaced");
        let message = error.to_string();

        assert!(message.contains("HTTP 429"));
        assert!(message.contains("rate limited"));
        assert!(!message.contains("secret-token"));
    }

    #[test]
    fn extracts_request_ids_from_rss_and_atom_links() {
        let ids = request_ids_from_feed(
            r#"
            <rss><channel><item><link>https://fyi.org.nz/request/4/foo</link></item></channel></rss>
            <feed><entry><id>https://fyi.org.nz/requests/9</id></entry></feed>
            <a href="/request/4/foo">duplicate</a>
            "#,
        );

        assert_eq!(ids, vec![4, 9]);
    }

    #[tokio::test]
    async fn pull_scheduler_runs_until_shutdown() {
        let server = MockServer::start().await;
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();

        Mock::given(method("GET"))
            .and(path("/api/v2/request.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "requests": [request(51, "Scheduled request", "2026-06-30T03:00:00Z")]
            })))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let handle = spawn_pull_scheduler(
            db.clone(),
            client,
            SyncConfig {
                pull_interval: Duration::from_millis(10),
                ..SyncConfig::default()
            },
            shutdown_rx,
        );

        tokio::time::sleep(Duration::from_millis(25)).await;
        let _ = shutdown_tx.send(());
        let reports = handle.await.unwrap().unwrap();
        let saved = db.get_request(51).await.unwrap().unwrap();

        assert!(!reports.is_empty());
        assert_eq!(saved.title, "Scheduled request");
    }

    #[tokio::test]
    async fn sync_scheduler_runs_health_pull_push_and_shutdown() {
        let server = MockServer::start().await;
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();
        let dirty = request(-10, "Scheduler push", "2026-06-30T06:00:00Z");
        db.insert_request(&dirty).await.unwrap();

        Mock::given(method("GET"))
            .and(path("/api/v2/request.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "requests": [request(61, "Scheduler pull", "2026-06-30T07:00:00Z")]
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v2/request"))
            .respond_with(
                ResponseTemplate::new(201).set_body_json(CreateRequestResponse {
                    id: 5100,
                    url: "https://fyi.org.nz/request/5100".to_string(),
                }),
            )
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let handle = spawn_sync_scheduler(
            db.clone(),
            client,
            SyncConfig {
                pull_interval: Duration::from_millis(10),
                push_initial_backoff: Duration::from_millis(1),
                ..SyncConfig::default()
            },
            shutdown_rx,
        );

        tokio::time::sleep(Duration::from_millis(25)).await;
        let _ = shutdown_tx.send(());
        let reports = handle.await.unwrap().unwrap();
        let pulled = db.get_request(61).await.unwrap().unwrap();
        let pushed_metadata = db.get_request_sync_metadata(-10).await.unwrap().unwrap();

        assert!(reports.iter().any(|report| report.health.api_reachable));
        assert_eq!(pulled.title, "Scheduler pull");
        assert_eq!(pushed_metadata.remote_request_id, Some(5100));
    }

    #[tokio::test]
    async fn health_check_reports_unreachable_api() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v2/request.json"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let health = client.health_check().await;

        assert!(health.network_reachable);
        assert!(!health.api_reachable);
    }

    #[tokio::test]
    async fn push_dirty_enqueues_submits_and_records_remote_id() {
        let server = MockServer::start().await;
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();
        let local = request(-1, "Local draft", "2026-06-30T04:00:00Z");
        db.insert_request(&local).await.unwrap();

        Mock::given(method("POST"))
            .and(path("/api/v2/request"))
            .respond_with(
                ResponseTemplate::new(201).set_body_json(CreateRequestResponse {
                    id: 4100,
                    url: "https://fyi.org.nz/request/4100".to_string(),
                }),
            )
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let report = client.push_dirty(&db).await.unwrap();
        let metadata = db.get_request_sync_metadata(-1).await.unwrap().unwrap();
        let pending = db.list_pending_outgoing_queue(10).await.unwrap();

        assert_eq!(report.queued, 1);
        assert_eq!(report.submitted, 1);
        assert_eq!(report.failed, 0);
        assert_eq!(metadata.remote_request_id, Some(4100));
        assert_eq!(metadata.sync_status.as_str(), "clean");
        assert!(pending.is_empty());
    }

    #[tokio::test]
    async fn push_dirty_retries_and_marks_failed_after_exhaustion() {
        let server = MockServer::start().await;
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();
        let local = request(-2, "Retry draft", "2026-06-30T05:00:00Z");
        db.insert_request(&local).await.unwrap();

        Mock::given(method("POST"))
            .and(path("/api/v2/request"))
            .respond_with(ResponseTemplate::new(503).set_body_string("try later"))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let report = client
            .push_dirty_with_config(
                &db,
                &SyncConfig {
                    push_max_retries: 2,
                    push_initial_backoff: Duration::from_millis(1),
                    ..SyncConfig::default()
                },
            )
            .await
            .unwrap();
        let depth = db.get_outgoing_queue_depth().await.unwrap();
        let metadata = db.get_request_sync_metadata(-2).await.unwrap().unwrap();

        assert_eq!(report.queued, 1);
        assert_eq!(report.submitted, 0);
        assert_eq!(report.failed, 1);
        assert_eq!(depth.failed, 1);
        assert_eq!(metadata.sync_status.as_str(), "dirty");
    }

    #[tokio::test]
    async fn push_dirty_records_nonretryable_auth_failure_without_secret_body() {
        let server = MockServer::start().await;
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();
        let local = request(-3, "Auth failure draft", "2026-06-30T08:00:00Z");
        db.insert_request(&local).await.unwrap();

        Mock::given(method("POST"))
            .and(path("/api/v2/request"))
            .respond_with(ResponseTemplate::new(401).set_body_string("token=very-secret"))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let report = client
            .push_dirty_with_config(
                &db,
                &SyncConfig {
                    push_max_retries: 1,
                    push_initial_backoff: Duration::from_millis(1),
                    ..SyncConfig::default()
                },
            )
            .await
            .unwrap();
        let metadata = db.get_request_sync_metadata(-3).await.unwrap().unwrap();
        let depth = db.get_outgoing_queue_depth().await.unwrap();

        assert_eq!(report.failed, 1);
        assert_eq!(metadata.sync_status.as_str(), "dirty");
        assert_eq!(depth.failed, 1);
    }

    #[tokio::test]
    async fn push_dirty_keeps_dirty_request_when_server_error_retries_exhaust() {
        let server = MockServer::start().await;
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();
        let local = request(-4, "Server failure draft", "2026-06-30T08:00:00Z");
        db.insert_request(&local).await.unwrap();

        Mock::given(method("POST"))
            .and(path("/api/v2/request"))
            .respond_with(ResponseTemplate::new(500).set_body_string("temporary"))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let report = client
            .push_dirty_with_config(
                &db,
                &SyncConfig {
                    push_max_retries: 2,
                    push_initial_backoff: Duration::from_millis(1),
                    ..SyncConfig::default()
                },
            )
            .await
            .unwrap();
        let saved = db.get_request(-4).await.unwrap().unwrap();
        let metadata = db.get_request_sync_metadata(-4).await.unwrap().unwrap();

        assert_eq!(report.failed, 1);
        assert_eq!(saved.title, "Server failure draft");
        assert_eq!(metadata.sync_status.as_str(), "dirty");
    }

    #[test]
    fn api_status_error_classifies_contract_failures_without_body_content() {
        let cases = [
            (StatusCode::UNAUTHORIZED, "authentication failed"),
            (StatusCode::FORBIDDEN, "permission denied"),
            (StatusCode::NOT_FOUND, "not found"),
            (StatusCode::TOO_MANY_REQUESTS, "rate limited"),
            (StatusCode::INTERNAL_SERVER_ERROR, "server error"),
        ];

        for (status, expected) in cases {
            let message = api_status_error("request endpoint", status, Some("30"));

            assert!(message.contains(&format!("HTTP {status}")));
            assert!(message.contains(expected));
            assert!(message.contains("retry after 30 seconds"));
            assert!(!message.contains("api_key"));
            assert!(!message.contains("token"));
        }
    }

    #[tokio::test]
    async fn source_failure_kind_retains_actual_http_status_without_body() {
        for status in [401, 403, 404, 429, 500, 502, 503, 418] {
            let transport = replay_fixture_transport().await;
            let client = &transport.client;
            let url = client.base_url.join("api/v2/version.json").unwrap();
            let response = client
                .send_guarded_with_limits_using(
                    client.http.get(url),
                    Some(1024),
                    false,
                    "alaveteli_api",
                    |request| async move {
                        fixture_response(
                            request,
                            http::Response::builder()
                                .status(status)
                                .header(header::RETRY_AFTER, "401")
                                .body(reqwest::Body::from("synthetic-private-response"))
                                .unwrap(),
                        )
                    },
                )
                .await
                .unwrap();
            let error = ensure_success(response, "version endpoint")
                .await
                .err()
                .expect("source status must be rejected");
            assert_eq!(
                source_failure_kind(&error),
                Some(SourceFailureKind::HttpStatus(status))
            );
            assert!(!format!("{error:#}").contains("synthetic-private-response"));
        }
        assert_eq!(
            source_failure_kind(&anyhow!("HTTP 503, retry after 401")),
            None
        );
    }

    #[tokio::test]
    async fn source_failure_kind_detects_a_typed_transport_timeout() {
        use std::pin::Pin;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::task::{Context, Poll};

        #[derive(Clone)]
        struct StallLayer(Arc<AtomicUsize>);
        #[derive(Clone)]
        struct StallService<S> {
            _inner: S,
            calls: Arc<AtomicUsize>,
        }
        impl<S> tower::Layer<S> for StallLayer {
            type Service = StallService<S>;
            fn layer(&self, inner: S) -> Self::Service {
                StallService {
                    _inner: inner,
                    calls: self.0.clone(),
                }
            }
        }
        impl<S, Request> tower::Service<Request> for StallService<S>
        where
            S: tower::Service<Request>,
            S::Response: Send + 'static,
            S::Error: Send + 'static,
        {
            type Response = S::Response;
            type Error = S::Error;
            type Future = Pin<
                Box<dyn std::future::Future<Output = Result<Self::Response, Self::Error>> + Send>,
            >;
            fn poll_ready(&mut self, _context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
                Poll::Ready(Ok(()))
            }
            fn call(&mut self, _request: Request) -> Self::Future {
                self.calls.fetch_add(1, Ordering::SeqCst);
                Box::pin(std::future::pending())
            }
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let http = Client::builder()
            .no_proxy()
            .connector_layer(StallLayer(calls.clone()))
            .timeout(Duration::from_millis(50))
            .build()
            .unwrap();
        let error = http
            .get("https://example.test/api/v2/version.json")
            .send()
            .await
            .unwrap_err();
        assert!(error.is_timeout());
        let error = anyhow::Error::new(error).context("synthetic source timeout");
        assert_eq!(
            source_failure_kind(&error),
            Some(SourceFailureKind::Timeout)
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn last_write_wins_chooses_newer_updated_at() {
        let local = request(5, "Local", "2026-06-30T01:00:00Z");
        let remote = request(5, "Remote", "2026-06-30T02:00:00Z");

        assert_eq!(last_write_wins(&local, &remote).title, "Remote");
    }

    #[test]
    fn three_way_merge_applies_non_conflicting_remote_fields() {
        let base = request(6, "Base title", "2026-06-30T01:00:00Z");
        let mut local = base.clone();
        local.body = "Local body".to_string();
        let mut remote = base.clone();
        remote.title = "Remote title".to_string();

        let outcome = three_way_merge_request(&base, &local, &remote);

        assert!(outcome.conflicting_fields.is_empty());
        assert_eq!(outcome.request.title, "Remote title");
        assert_eq!(outcome.request.body, "Local body");
    }

    #[tokio::test]
    async fn pull_marks_request_conflicted_when_local_and_remote_change_same_field() {
        let server = MockServer::start().await;
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();
        let base = request(7, "Base title", "2026-06-30T01:00:00Z");
        db.upsert_synced_request(&base, base.updated_at.as_deref())
            .await
            .unwrap();
        let mut local = base.clone();
        local.title = "Local title".to_string();
        local.updated_at = Some("2026-06-30T02:00:00Z".to_string());
        db.update_request(&local).await.unwrap();

        Mock::given(method("GET"))
            .and(path("/api/v2/request.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "requests": [request(7, "Remote title", "2026-06-30T03:00:00Z")]
            })))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let report = client.pull_incremental(&db).await.unwrap();
        let metadata = db.get_request_sync_metadata(7).await.unwrap().unwrap();

        assert_eq!(report.applied, 1);
        assert_eq!(metadata.sync_status.as_str(), "conflict");
        assert_eq!(metadata.conflict_version, 1);
    }

    #[tokio::test]
    async fn pull_merge_does_not_record_remote_fields_as_local_changes() {
        let server = MockServer::start().await;
        let db = DbPool::new_in_memory().await.unwrap();
        db.run_migrations().await.unwrap();
        let base = request(8, "Base title", "2026-06-30T01:00:00Z");
        db.upsert_synced_request(&base, base.updated_at.as_deref())
            .await
            .unwrap();

        let mut local = base.clone();
        local.body = "Local body".to_string();
        local.updated_at = Some("2026-06-30T02:00:00Z".to_string());
        db.update_request(&local).await.unwrap();

        let mut remote = base.clone();
        remote.title = "Remote title".to_string();
        remote.updated_at = Some("2026-06-30T03:00:00Z".to_string());
        Mock::given(method("GET"))
            .and(path("/api/v2/request.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "requests": [remote]
            })))
            .mount(&server)
            .await;

        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        client.pull_incremental(&db).await.unwrap();

        let saved = db.get_request(8).await.unwrap().unwrap();
        let metadata = db.get_request_sync_metadata(8).await.unwrap().unwrap();
        let changes = db.list_unsynced_field_changes(8).await.unwrap();
        let fields = changes
            .iter()
            .map(|change| change.field_name.as_str())
            .collect::<Vec<_>>();

        assert_eq!(saved.title, "Remote title");
        assert_eq!(saved.body, "Local body");
        assert_eq!(metadata.sync_status.as_str(), "dirty");
        assert!(fields.contains(&"body"));
        assert!(fields.contains(&"updated_at"));
        assert!(!fields.contains(&"title"));
    }

    #[tokio::test]
    async fn acquired_request_has_verified_raw_and_normalized_receipt_evidence() {
        use crate::acquisition_receipts::{
            verify_receipt, verify_receipt_raw_bytes, verify_receipt_result_bytes,
        };
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v2/request/42.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id": 42,
                "title": "Water inspections",
                "body": "Provide the reports"
            })))
            .mount(&server)
            .await;
        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let evidence = client.fetch_request_evidence(42).await.unwrap();
        assert_eq!(evidence.request.id, 42);
        assert_eq!(evidence.request.title, "Water inspections");
        verify_receipt(&evidence.receipt).unwrap();
        verify_receipt_raw_bytes(&evidence.receipt, &evidence.raw_body).unwrap();
        verify_receipt_result_bytes(&evidence.receipt, &evidence.result_projection).unwrap();
        assert_eq!(evidence.receipt["totals"]["requests"], 1);
        assert_eq!(evidence.receipt["totals"]["retries"], 0);
        assert_eq!(evidence.receipt["responses"][0]["status"], 200);
        assert_eq!(evidence.receipt["request_bounds"]["request_id"], 42);
        assert_eq!(evidence.receipt["command"], "fetch-request");
        assert_eq!(
            evidence.receipt["source"]["url"],
            format!("{}/api/v2/request/42.json", server.uri())
        );
    }

    #[tokio::test]
    async fn acquisition_refuses_denied_response_without_leaking_body() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v2/request/51.json"))
            .respond_with(ResponseTemplate::new(403).set_body_string("SECRET_BEARER_TOKEN"))
            .mount(&server)
            .await;
        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        let message = format!("{:#}", client.fetch_request_evidence(51).await.unwrap_err());
        assert!(message.contains("403"));
        assert!(!message.contains("SECRET_BEARER_TOKEN"));
        assert!(client.fetch_request_evidence(0).await.is_err());
    }

    #[tokio::test]
    async fn acquisition_refuses_cached_304_as_new_network_evidence() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v2/request/42.json"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("ETag", "\"first\"")
                    .set_body_json(serde_json::json!({
                        "id": 42, "title": "Water", "body": "Records"
                    })),
            )
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v2/request/42.json"))
            .and(header("If-None-Match", "\"first\""))
            .respond_with(ResponseTemplate::new(304))
            .mount(&server)
            .await;
        let client = SyncClient::new_for_testing(&server.uri()).unwrap();
        assert_eq!(client.fetch_request(42).await.unwrap().id, 42);
        let message = format!("{:#}", client.fetch_request_evidence(42).await.unwrap_err());
        assert!(message.contains("cached"));
    }

    #[tokio::test]
    async fn shared_pacing_storage_failure_blocks_the_http_request() {
        let server = MockServer::start().await;
        let db = DbPool::new_in_memory().await.unwrap();
        sqlx::query("CREATE TABLE shared_rate_limit_events (invalid_column TEXT)")
            .execute(db.pool())
            .await
            .unwrap();
        let client = SyncClient::new_for_testing(&server.uri())
            .unwrap()
            .with_shared_pacing(db, "archive-discovery", Duration::ZERO);
        let message = format!("{:#}", client.fetch_request(42).await.unwrap_err());
        assert!(message.contains("shared pacing reservation failed"));
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn shared_pacing_records_a_successful_guarded_request() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v2/request/42.json"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id": 42, "title": "Example", "body": "Records"
            })))
            .mount(&server)
            .await;
        let db = DbPool::new_in_memory().await.unwrap();
        let client = SyncClient::new_for_testing(&server.uri())
            .unwrap()
            .with_shared_pacing(db.clone(), "archive-discovery", Duration::ZERO);
        let evidence = client.fetch_request_evidence(42).await.unwrap();
        assert_eq!(evidence.request.id, 42);
        assert_eq!(evidence.receipt["rate_limit"]["name"], "archive-discovery");
        assert_eq!(
            evidence.receipt["rate_limit"]["minimum_interval_seconds"],
            0.0
        );
        crate::acquisition_receipts::verify_receipt(&evidence.receipt).unwrap();
        let status = crate::shared_pacing::read_status(db.pool(), "archive-discovery")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(status.recent_events.len(), 1);
        assert_eq!(status.recent_events[0].kind, "acquired");
        assert!(status.last_owner_id.starts_with("pid:"));
    }

    #[tokio::test]
    async fn shared_pacing_propagates_retry_after_to_other_clients() {
        for status_code in [429, 503] {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/api/v2/request/42.json"))
                .respond_with(ResponseTemplate::new(status_code).insert_header("Retry-After", "2"))
                .mount(&server)
                .await;
            let db = DbPool::new_in_memory().await.unwrap();
            let client = SyncClient::new_for_testing(&server.uri())
                .unwrap()
                .with_shared_pacing(db.clone(), "archive-discovery", Duration::ZERO);
            assert!(client.fetch_request(42).await.is_err());
            let status = crate::shared_pacing::read_status(db.pool(), "archive-discovery")
                .await
                .unwrap()
                .unwrap();
            assert_eq!(status.recent_events.len(), 2);
            assert_eq!(status.recent_events[0].kind, "backoff");
            assert_eq!(
                status.recent_events[0].status_code,
                Some(i64::from(status_code))
            );
            assert_eq!(status.recent_events[0].delay_seconds, 2.0);
            assert!(status.next_allowed_at >= status.recent_events[1].next_allowed_at + 2.0);
        }
    }

    #[tokio::test]
    async fn shared_pacing_blocks_a_wait_beyond_the_runtime_budget() {
        let server = MockServer::start().await;
        let db = DbPool::new_in_memory().await.unwrap();
        crate::shared_pacing::reserve_slot(
            db.pool(),
            &crate::shared_pacing::ReservationInput {
                name: "archive-discovery",
                owner_id: "other-worker",
                now: (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as f64
                    / 1_000.0,
                interval_seconds: 7_200.0,
                jitter_seconds: 0.0,
                jitter_fraction: 0.0,
                status_code: None,
            },
        )
        .await
        .unwrap();
        let client = SyncClient::new_for_testing(&server.uri())
            .unwrap()
            .with_shared_pacing(db, "archive-discovery", Duration::ZERO);
        let message = format!("{:#}", client.fetch_request(42).await.unwrap_err());
        assert!(message.contains("remaining runtime budget"));
        assert!(server.received_requests().await.unwrap().is_empty());
    }
}

#[cfg(test)]
#[path = "sync_source_origin_regression.rs"]
mod source_origin_regression;
