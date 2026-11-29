//! Offline, fail-closed verifier for Python-compatible acquisition receipts v1.
//!
//! This is a boundary contract, not an HTTP client. It verifies canonical
//! content digests and structural invariants without contacting source sites.
//! The v1 fixture originates in the existing Python receipt schema/serializer.
mod canonical;

use crate::provenance::sha256_hex;
use crate::time_util::parse_strict_rfc3339;
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use time::OffsetDateTime;

fn parse_rfc3339_timestamp(value: &str, field: &str) -> Result<OffsetDateTime> {
    parse_strict_rfc3339(value).map_err(|error| anyhow::anyhow!("invalid {field}: {error}"))
}

/// Canonical UTF-8 JSON with stable key ordering and exactly one newline.
///
/// This matches Python's `json.dumps(sort_keys=True, separators=(",", ":"),
/// ensure_ascii=False, allow_nan=False) + "\n"` for the receipt-v1 subset.
pub fn canonical_json_bytes(value: &Value) -> Result<Vec<u8>> {
    let mut data = canonical::to_vec(value).context("receipt cannot be serialized")?;
    data.push(b'\n');
    Ok(data)
}

fn restrict_fields(value: &Value, permitted: &[&str], location: &str) -> Result<()> {
    let map = value
        .as_object()
        .with_context(|| format!("{location} must be an object"))?;
    for field in map.keys() {
        ensure!(
            permitted.contains(&field.as_str()),
            "unexpected field in {location}: {field}"
        );
    }
    Ok(())
}

fn string<'a>(value: &'a Value, name: &str) -> Result<&'a str> {
    value
        .get(name)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .with_context(|| format!("receipt missing nonempty {name}"))
}

fn object_field<'a>(value: &'a Value, name: &str) -> Result<&'a Value> {
    value
        .get(name)
        .filter(|v| v.is_object())
        .with_context(|| format!("receipt missing object {name}"))
}

pub(crate) fn integer(value: &Value, name: &str) -> Result<u64> {
    value
        .get(name)
        .and_then(|number| {
            // JSON Schema integers include 1.0 and -0.0. Preserve native u64
            // precision first; never rewrite the signed receipt representation.
            number.as_u64().or_else(|| {
                let number = number.as_f64()?;
                // u64::MAX rounds UP to 2^64 as f64. An inclusive upper bound
                // would allow a saturating cast to silently change the value.
                if number.is_finite()
                    && (0.0..18_446_744_073_709_551_616.0).contains(&number)
                    && number.fract() == 0.0
                {
                    Some(number as u64)
                } else {
                    None
                }
            })
        })
        .with_context(|| format!("receipt missing nonnegative integer {name}"))
}

fn hash(value: &Value, name: &str) -> Result<()> {
    let s = string(value, name)?;
    ensure!(
        s.len() == 64
            && s.bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "receipt {name} is not a lowercase SHA-256 digest"
    );
    Ok(())
}

fn safe_url(value: &Value, name: &str) -> Result<()> {
    let raw = string(value, name)?;
    ensure!(
        raw.strip_prefix("https://")
            .or_else(|| raw.strip_prefix("http://"))
            .and_then(|rest| rest.split(['/', '?', '#']).next())
            .is_some_and(|authority| !authority.is_empty()),
        "receipt URL missing an explicit HTTP(S) authority"
    );
    ensure!(
        !raw.chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\'),
        "receipt URL contains invalid unescaped characters"
    );
    let url = reqwest::Url::parse(raw).context("invalid receipt URL")?;
    ensure!(
        url.scheme() == "http" || url.scheme() == "https",
        "receipt URL must use HTTP(S)"
    );
    ensure!(url.host_str().is_some(), "receipt URL missing host");
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "receipt URL contains credentials"
    );
    ensure!(url.fragment().is_none(), "receipt URL contains a fragment");
    ensure!(
        url.query().is_none_or(|q| q == "REDACTED"),
        "receipt URL contains an unredacted query"
    );
    Ok(())
}

fn optional_hash(value: &Value, name: &str) -> Result<()> {
    if !value.get(name).is_some_and(Value::is_null) {
        hash(value, name)?;
    }
    Ok(())
}

/// Validate a v1 receipt, including its Python-compatible self digest, response
/// counts, URLs, source metadata and failure semantics. No external I/O.
pub fn verify_receipt(receipt: &Value) -> Result<()> {
    let source = receipt
        .as_object()
        .context("receipt must be a JSON object")?;
    restrict_fields(
        receipt,
        &[
            "schema",
            "schema_version",
            "receipt_sha256",
            "command",
            "adapter",
            "source",
            "request_bounds",
            "started_at",
            "completed_at",
            "status",
            "responses",
            "totals",
            "rate_limit",
            "checkpoint",
            "result",
            "failure",
        ],
        "receipt",
    )?;
    ensure!(
        source.get("schema").and_then(Value::as_str) == Some("urn:fyi-cli:acquisition-receipt"),
        "unrecognised receipt schema"
    );
    ensure!(
        source.get("schema_version").and_then(Value::as_str) == Some("1.0.0"),
        "unsupported receipt schema version"
    );
    hash(receipt, "receipt_sha256")?;
    let command = string(receipt, "command")?;
    let adapter = object_field(receipt, "adapter")?;
    restrict_fields(adapter, &["id", "version"], "adapter")?;
    let adapter_id = string(adapter, "id")?;
    ensure!(
        adapter_id
            .bytes()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && adapter_id
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"._-".contains(&c)),
        "invalid adapter identifier"
    );
    string(adapter, "version")?;
    let origin = object_field(receipt, "source")?;
    restrict_fields(origin, &["url"], "source")?;
    safe_url(origin, "url")?;
    object_field(receipt, "request_bounds")?;
    let start = parse_rfc3339_timestamp(string(receipt, "started_at")?, "started_at")?;
    let end = parse_rfc3339_timestamp(string(receipt, "completed_at")?, "completed_at")?;
    ensure!(end >= start, "receipt completion precedes start");
    let status = string(receipt, "status")?;
    ensure!(
        status == "succeeded" || status == "failed",
        "invalid receipt status"
    );
    if status == "failed" {
        let failure = object_field(receipt, "failure")?;
        restrict_fields(failure, &["type"], "failure")?;
        string(failure, "type")?;
    } else {
        ensure!(
            receipt.get("failure").is_none(),
            "successful receipt cannot have failure"
        );
    }
    let rate_limit = object_field(receipt, "rate_limit")?;
    restrict_fields(
        rate_limit,
        &["name", "minimum_interval_seconds"],
        "rate_limit",
    )?;
    ensure!(
        rate_limit
            .get("name")
            .is_some_and(|value| value.is_null() || value.is_string()),
        "rate limit name must be a string or null"
    );
    ensure!(
        rate_limit.get("minimum_interval_seconds").is_some_and(|v| {
            v.is_null() || v.as_f64().is_some_and(|f| f.is_finite() && f >= 0.0)
        }),
        "invalid minimum interval"
    );
    let checkpoint = object_field(receipt, "checkpoint")?;
    restrict_fields(checkpoint, &["before_sha256", "after_sha256"], "checkpoint")?;
    optional_hash(checkpoint, "before_sha256")?;
    optional_hash(checkpoint, "after_sha256")?;
    let projection = object_field(receipt, "result")?;
    restrict_fields(
        projection,
        &["representation", "media_type", "bytes", "sha256"],
        "result",
    )?;
    ensure!(
        projection.get("representation").and_then(Value::as_str)
            == Some("canonical_result_projection"),
        "unsupported result representation"
    );
    string(projection, "media_type")?;
    integer(projection, "bytes")?;
    hash(projection, "sha256")?;
    let responses = receipt
        .get("responses")
        .and_then(Value::as_array)
        .context("missing response array")?;
    // PR #477 emitted empty response lists even when sync used the network.
    // Such receipts cannot distinguish a no-response failure from omitted
    // observations. Reject the ambiguous sync-specific shape until a new
    // transport-backed contract can express those cases honestly.
    if adapter_id == "alaveteli-sync" && matches!(command, "sync-pull" | "sync-push") {
        ensure!(
            !responses.is_empty(),
            "sync receipt transport evidence is unavailable"
        );
    }
    let mut bytes = 0_u64;
    let mut retries = 0_u64;
    for response in responses {
        restrict_fields(
            response,
            &[
                "url",
                "status",
                "bytes",
                "sha256",
                "attempts",
                "retry_delays_seconds",
            ],
            "response",
        )?;
        safe_url(response, "url")?;
        let code = integer(response, "status")?;
        ensure!((100..=599).contains(&code), "invalid HTTP status");
        hash(response, "sha256")?;
        bytes = bytes
            .checked_add(integer(response, "bytes")?)
            .context("response byte count overflow")?;
        let attempts = integer(response, "attempts")?;
        ensure!(attempts >= 1, "response attempts cannot be zero");
        retries = retries
            .checked_add(attempts - 1)
            .context("retry count overflow")?;
        let delays = response
            .get("retry_delays_seconds")
            .and_then(Value::as_array)
            .context("missing retry delay array")?;
        for delay in delays {
            ensure!(
                delay.as_f64().is_some_and(|f| f.is_finite() && f >= 0.0),
                "invalid retry delay"
            );
        }
    }
    let totals = object_field(receipt, "totals")?;
    restrict_fields(totals, &["requests", "bytes", "retries"], "totals")?;
    ensure!(
        integer(totals, "requests")? == responses.len() as u64,
        "request total mismatch"
    );
    ensure!(
        integer(totals, "bytes")? == bytes,
        "response byte total mismatch"
    );
    ensure!(
        integer(totals, "retries")? == retries,
        "retry total mismatch"
    );
    let mut unsigned = source.clone();
    unsigned.remove("receipt_sha256");
    let canonical = canonical_json_bytes(&Value::Object(unsigned))?;
    if sha256_hex(&canonical) != string(receipt, "receipt_sha256")? {
        bail!("receipt_sha256 mismatch");
    }
    Ok(())
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Commit one schema-valid acquisition receipt without replacing prior evidence.
///
/// Creates a private same-directory temporary file, flushes it, then publishes
/// it with an atomic no-clobber hard-link operation. A second identical writer
/// is idempotent; different or corrupted existing evidence is rejected.
/// The original receipt's canonical bytes and self-digest are preserved.
///
/// This operation requires a filesystem supporting same-directory hard links.
/// It intentionally fails closed on unsupported filesystems, rather than using
/// a rename that may overwrite prior evidence.
pub fn write_receipt_atomic(path: &Path, receipt: &Value) -> Result<()> {
    verify_receipt(receipt)?;
    let canonical = canonical_json_bytes(receipt)?;
    // Publication must not create evidence that the bounded reader cannot reopen.
    crate::receipt_wire::parse_receipt_bytes(&canonical)?;
    write_bytes_no_clobber(path, &canonical, true)
}

/// Persist original HTTP bytes or a normalized projection as a private,
/// immutable file without overwriting any pre-existing evidence.
///
/// This uses the same atomic publication primitive as the v1 receipt writer.
/// The caller must separately verify the recorded SHA-256 against the receipt.
pub fn write_evidence_bytes_atomic(path: &Path, data: &[u8]) -> Result<()> {
    write_bytes_no_clobber(path, data, false)
}

fn write_bytes_no_clobber(path: &Path, data: &[u8], receipt_mode: bool) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).context("unable to create evidence directory")?;

    if path.exists() {
        return check_existing(path, data, receipt_mode);
    }

    let name = path
        .file_name()
        .context("evidence path is missing a filename")?;
    let mut created = None;
    for _ in 0..32 {
        let serial = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_name = format!(
            ".{}.{}.{}.tmp",
            name.to_string_lossy(),
            std::process::id(),
            serial
        );
        let candidate = parent.join(tmp_name);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&candidate) {
            Ok(file) => {
                created = Some((candidate, file));
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(error).context("unable to create private evidence tempfile");
            }
        }
    }
    let (temp, mut file) = created.context("unable to allocate unique evidence tempfile")?;
    let result = (|| -> Result<()> {
        file.write_all(data)
            .context("unable to write evidence tempfile")?;
        file.sync_all()
            .context("unable to flush evidence tempfile")?;
        drop(file);
        match fs::hard_link(&temp, path) {
            Ok(()) => {
                #[cfg(unix)]
                fs::File::open(parent)
                    .and_then(|directory| directory.sync_all())
                    .context("unable to persist evidence directory")?;
                Ok(())
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                check_existing(path, data, receipt_mode)
            }
            Err(error) => Err(error).context("atomic evidence publication failed"),
        }
    })();
    let cleanup = fs::remove_file(&temp);
    if result.is_ok() {
        cleanup.context("unable to clean evidence tempfile")?;
    }
    result
}

fn check_existing(path: &Path, expected: &[u8], receipt_mode: bool) -> Result<()> {
    let metadata = fs::symlink_metadata(path).context("unable to stat existing evidence")?;
    ensure!(
        metadata.file_type().is_file(),
        "existing evidence must be a regular file, not a symlink or directory"
    );
    let stored = fs::read(path).context("unable to read existing evidence")?;
    if receipt_mode {
        let value: Value =
            serde_json::from_slice(&stored).context("existing receipt is not valid JSON")?;
        verify_receipt(&value).context("existing receipt is not valid evidence")?;
    }
    ensure!(
        stored == expected,
        "different evidence already exists; refusing to overwrite"
    );
    Ok(())
}

/// Verify the actual saved canonical result bytes against a valid receipt.
///
/// The ordinary v1 receipt self-hash authenticates *metadata*, but it does not
/// prove that separately stored result bytes are present or intact. Use this
/// function when consuming saved result projections; it is offline and does not
/// trust external filenames or attempt network retrieval.
pub fn verify_receipt_result_bytes(receipt: &Value, result_bytes: &[u8]) -> Result<()> {
    verify_receipt(receipt)?;
    let result = object_field(receipt, "result")?;
    let expected_size = integer(result, "bytes")?;
    ensure!(
        expected_size == result_bytes.len() as u64,
        "result projection byte length mismatch"
    );
    ensure!(
        sha256_hex(result_bytes) == string(result, "sha256")?,
        "result projection SHA-256 mismatch"
    );
    Ok(())
}

/// Build a Python v1-compatible receipt from one successful guarded GET.
///
/// Source content is represented twice, deliberately: the network response
/// digest covers the *original response bytes*, whereas the result digest
/// covers the normalized canonical JSON output. No network I/O occurs here.
/// Explicit inputs for one guarded GET receipt. Grouping these fields makes
/// the source/response boundary reviewable without positional arguments.
pub struct SingleGetReceiptInput<'a> {
    pub source_url: &'a reqwest::Url,
    pub response_url: &'a reqwest::Url,
    pub http_status: u16,
    pub raw_response: &'a [u8],
    pub result_projection: &'a [u8],
    pub request_id: i64,
    pub started_at: &'a str,
    pub completed_at: &'a str,
}

pub fn build_single_get_receipt(input: SingleGetReceiptInput<'_>) -> Result<Value> {
    build_single_get_receipt_with_rate_limit(input, None)
}

/// Include the configured shared limiter in the self-digested receipt payload.
pub fn build_single_get_receipt_with_rate_limit(
    input: SingleGetReceiptInput<'_>,
    rate_limit: Option<(&str, f64)>,
) -> Result<Value> {
    if let Some((name, interval)) = rate_limit {
        ensure!(!name.trim().is_empty(), "rate limit name must not be blank");
        ensure!(
            interval.is_finite() && interval >= 0.0,
            "rate limit interval must be finite and nonnegative"
        );
    }
    let SingleGetReceiptInput {
        source_url,
        response_url,
        http_status,
        raw_response,
        result_projection,
        request_id,
        started_at,
        completed_at,
    } = input;
    ensure!(request_id > 0, "request ID must be positive");
    ensure!(
        (200..300).contains(&http_status),
        "acquisition receipt requires successful HTTP response"
    );
    let sanitized_source = sanitize_for_receipt(source_url)?;
    let sanitized_response = sanitize_for_receipt(response_url)?;
    let mut receipt = serde_json::json!({
        "schema": "urn:fyi-cli:acquisition-receipt",
        "schema_version": "1.0.0",
        "command": "fetch-request",
        "adapter": {
            "id": "alaveteli-request-json",
            "version": env!("CARGO_PKG_VERSION"),
        },
        "source": {"url": sanitized_source},
        "request_bounds": {"request_id": request_id},
        "started_at": started_at,
        "completed_at": completed_at,
        "status": "succeeded",
        "responses": [{
            "url": sanitized_response,
            "status": http_status,
            "bytes": raw_response.len(),
            "sha256": sha256_hex(raw_response),
            "attempts": 1,
            "retry_delays_seconds": [],
        }],
        "totals": {
            "requests": 1,
            "bytes": raw_response.len(),
            "retries": 0,
        },
        "rate_limit": {
            "name": rate_limit.map(|(name, _)| name),
            "minimum_interval_seconds": rate_limit.map(|(_, interval)| interval),
        },
        "checkpoint": {
            "before_sha256": null,
            "after_sha256": null,
        },
        "result": {
            "representation": "canonical_result_projection",
            "media_type": "application/json",
            "bytes": result_projection.len(),
            "sha256": sha256_hex(result_projection),
        },
    });
    let canonical = canonical_json_bytes(&receipt)?;
    receipt["receipt_sha256"] = Value::String(sha256_hex(&canonical));
    verify_receipt(&receipt)?;
    verify_receipt_raw_bytes(&receipt, raw_response)?;
    verify_receipt_result_bytes(&receipt, result_projection)?;
    Ok(receipt)
}

/// Legacy sync receipt inputs; they do not include observed transport evidence.
pub struct SyncReceiptInput<'a> {
    pub command: &'a str,
    pub source_url: &'a str,
    pub request_bounds: Value,
    pub started_at: &'a str,
    pub completed_at: &'a str,
    pub result_projection: &'a [u8],
    pub failure_type: Option<&'a str>,
}

/// Refuse the legacy sync receipt input, which contains no transport evidence.
///
/// Retained for source compatibility. It always returns an error until a
/// transport-backed contract can account for observed responses and failures.
pub fn build_sync_command_receipt(_input: SyncReceiptInput<'_>) -> Result<Value> {
    bail!("sync receipt transport evidence is unavailable")
}

/// Preserve the host and path while redacting credential-bearing URL fields.
pub(crate) fn sanitize_for_receipt(input: &reqwest::Url) -> Result<String> {
    ensure!(
        input.scheme() == "http" || input.scheme() == "https",
        "acquisition receipt URL requires HTTP(S)"
    );
    ensure!(
        input.host_str().is_some(),
        "acquisition receipt URL missing host"
    );
    let mut safe = input.clone();
    safe.set_username("")
        .map_err(|_| anyhow::anyhow!("cannot clear receipt URL username"))?;
    safe.set_password(None)
        .map_err(|_| anyhow::anyhow!("cannot clear receipt URL password"))?;
    if input.query().is_some() {
        safe.set_query(Some("REDACTED"));
    }
    safe.set_fragment(None);
    Ok(safe.to_string())
}

/// Verify that a *single* recorded network response matches the original
/// HTTP entity body bytes. A result projection hash cannot substitute for it.
///
/// In a multi-response receipt, callers must use a separate ordered payload
/// contract; pairing the first payload with all responses would be misleading.
pub fn verify_receipt_raw_bytes(receipt: &Value, raw_body: &[u8]) -> Result<()> {
    verify_receipt(receipt)?;
    let responses = receipt["responses"]
        .as_array()
        .context("receipt responses must be an array")?;
    ensure!(
        responses.len() == 1,
        "raw response verification requires exactly one HTTP response"
    );
    let first = &responses[0];
    ensure!(
        integer(first, "bytes")? == raw_body.len() as u64,
        "raw HTTP response byte count mismatch"
    );
    ensure!(
        string(first, "sha256")? == sha256_hex(raw_body),
        "raw HTTP response SHA-256 mismatch"
    );
    Ok(())
}

pub const CONCATENATED_RESPONSE_ENCODING: &str = "concatenated-responses-v1";

/// Verify each HTTP body in an explicitly tagged ordered response file.
pub fn verify_receipt_concatenated_raw_bytes(receipt: &Value, mut raw: &[u8]) -> Result<()> {
    verify_receipt(receipt)?;
    ensure!(
        receipt["command"] == "sync-pull-feed"
            && receipt["request_bounds"]["raw_encoding"] == CONCATENATED_RESPONSE_ENCODING,
        "receipt does not specify an ordered sync feed response file"
    );
    let responses = receipt["responses"]
        .as_array()
        .context("missing responses")?;
    ensure!(
        !responses.is_empty(),
        "ordered response file requires a response"
    );
    for response in responses {
        let byte_count = usize::try_from(integer(response, "bytes")?)?;
        let (body, rest) = raw
            .split_at_checked(byte_count)
            .context("truncated response file")?;
        ensure!(
            string(response, "sha256")? == sha256_hex(body),
            "raw HTTP response SHA-256 mismatch"
        );
        raw = rest;
    }
    ensure!(raw.is_empty(), "response file contains trailing bytes");
    Ok(())
}
