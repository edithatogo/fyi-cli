//! Test-only SDK entrypoint. The production server never selects this transport.

use super::*;
use fyi_core::agent_runtime::{ClientIdentity, GuardrailConfig};
use policy::{RemoteBudget, RemoteInstancePolicy};
use std::collections::{BTreeSet, VecDeque};
use std::sync::Mutex;

mod upstream;

const CASES: &str = include_str!("../../../tests/fixtures/remote_mcp/upstream-stock-v1.json");

pub(crate) async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::fs::canonicalize(
        std::env::var_os("FYI_MCP_STOCK_FIXTURE_ROOT").ok_or("fixture root is required")?,
    )?;
    let base_client = SyncClient::with_guardrails(
        "https://source.invalid",
        &ClientIdentity::default_identity(None)?,
        GuardrailConfig::default(),
    )?;
    let (client, queue, bridge) = if std::env::var_os("FYI_MCP_STOCK_UPSTREAM_ROOT").is_some() {
        let (client, bridge) = upstream::client(base_client, &root).await?;
        (client, None, Some(bridge))
    } else {
        let case_id = std::env::var("FYI_MCP_STOCK_FIXTURE_CASE")?;
        let fixture: Value = serde_json::from_str(CASES)?;
        let case = fixture["cases"]
            .as_array()
            .ok_or("fixture cases missing")?
            .iter()
            .find(|item| item["id"] == case_id)
            .ok_or("fixture case missing")?;
        let mut exchanges = case["exchanges"]
            .as_array()
            .ok_or("fixture exchanges missing")?
            .clone();
        if case_id == "state_preflight" {
            exchanges.clear();
        } else if case_id.starts_with("correspondence") {
            exchanges[0]["request_parts"]
                .as_object_mut()
                .ok_or("fixture parts missing")?
                .remove("state");
        }
        let queue = Arc::new(Mutex::new(VecDeque::from(exchanges)));
        let transport_queue = queue.clone();
        let client = base_client.with_sdk_fixture_transport(move |mut request| {
            let exchange = transport_queue.lock().expect("fixture lock").pop_front();
            async move {
                let expected =
                    exchange.ok_or_else(|| anyhow::anyhow!("unexpected fixture exchange"))?;
                anyhow::ensure!(
                    request.method().as_str() == expected["method"],
                    "fixture method mismatch"
                );
                anyhow::ensure!(
                    !request.headers().contains_key("x-fyi-bot-token"),
                    "unexpected bot token"
                );
                let url = request.url().clone();
                let path = match url.query() {
                    Some(query) => format!("{}?{query}", url.path()),
                    None => url.path().to_owned(),
                };
                anyhow::ensure!(
                    Some(path.as_str()) == expected["path"].as_str(),
                    "fixture path mismatch"
                );
                if let Some(parts) = expected.get("request_parts") {
                    let parts = parts
                        .as_object()
                        .ok_or_else(|| anyhow::anyhow!("fixture parts invalid"))?;
                    let content_type = request
                        .headers()
                        .get("content-type")
                        .ok_or_else(|| anyhow::anyhow!("missing content type"))?
                        .to_str()?
                        .to_owned();
                    let body = request
                        .body_mut()
                        .take()
                        .ok_or_else(|| anyhow::anyhow!("missing request body"))?;
                    let bytes =
                        axum::body::to_bytes(axum::body::Body::new(body), 1024 * 1024).await?;
                    let text = std::str::from_utf8(&bytes)?;
                    if content_type.starts_with("multipart/form-data;") {
                        let boundary = content_type
                            .split("boundary=")
                            .nth(1)
                            .ok_or_else(|| anyhow::anyhow!("missing boundary"))?;
                        let segments: Vec<_> = text
                            .split(&format!("--{boundary}"))
                            .filter(|segment| {
                                segment
                                    .to_ascii_lowercase()
                                    .contains("content-disposition:")
                            })
                            .collect();
                        anyhow::ensure!(
                            segments.len() == parts.len(),
                            "fixture multipart count mismatch"
                        );
                        for (name, value) in parts {
                            let segment = segments
                                .iter()
                                .find(|segment| segment.contains(&format!("name=\"{name}\"")))
                                .ok_or_else(|| anyhow::anyhow!("fixture part missing"))?;
                            let actual = segment
                                .split_once("\r\n\r\n")
                                .ok_or_else(|| anyhow::anyhow!("fixture part invalid"))?
                                .1
                                .trim_end_matches("\r\n");
                            if name.ends_with("_json") {
                                anyhow::ensure!(
                                    serde_json::from_str::<Value>(actual)?
                                        == serde_json::from_str::<Value>(
                                            value.as_str().ok_or_else(|| anyhow::anyhow!(
                                                "fixture json invalid"
                                            ))?
                                        )?,
                                    "fixture JSON mismatch"
                                );
                            } else if let Some(expected) = value.as_str() {
                                anyhow::ensure!(actual == expected, "fixture field mismatch");
                            } else {
                                anyhow::ensure!(
                                    actual == "Synthetic attachment",
                                    "fixture attachment mismatch"
                                );
                            }
                        }
                    } else {
                        anyhow::ensure!(
                            content_type.starts_with("application/x-www-form-urlencoded"),
                            "fixture content type mismatch"
                        );
                        let mut query = url.clone();
                        query.set_query(Some(text));
                        let actual: std::collections::BTreeMap<_, _> =
                            query.query_pairs().into_owned().collect();
                        anyhow::ensure!(
                            actual.len() == parts.len(),
                            "fixture field count mismatch"
                        );
                        for (name, value) in parts {
                            let sent = actual
                                .get(name)
                                .ok_or_else(|| anyhow::anyhow!("fixture field missing"))?;
                            let expected = value
                                .as_str()
                                .ok_or_else(|| anyhow::anyhow!("fixture field invalid"))?;
                            if name.ends_with("_json") {
                                anyhow::ensure!(
                                    serde_json::from_str::<Value>(sent)?
                                        == serde_json::from_str::<Value>(expected)?,
                                    "fixture JSON mismatch"
                                );
                            } else {
                                anyhow::ensure!(sent == expected, "fixture field mismatch");
                            }
                        }
                    }
                }
                let status = u16::try_from(
                    expected["status"]
                        .as_u64()
                        .ok_or_else(|| anyhow::anyhow!("fixture status missing"))?,
                )?;
                let response = axum::http::Response::builder()
                    .status(status)
                    .body(expected["json"].to_string())?;
                Ok((response.into(), url))
            }
        });
        (client, Some(queue), None)
    };
    let mut policy = RemoteMcpPolicy::new(vec![RemoteInstancePolicy {
        instance_id: "synthetic".into(),
        base_url: "https://source.invalid".into(),
        read_enabled: true,
        write_enabled: true,
        budget: RemoteBudget::default(),
    }])?
    .with_stock_alaveteli(BTreeSet::from(["synthetic".to_owned()]))?;
    policy.use_sdk_stock_fixture("synthetic", client, root.clone());
    let journal = write_journal::WriteJournal::open(&root.join("journal")).await?;
    let gate = RemoteWriteGate::with_journal(journal.clone());
    let db = DbPool::new_in_memory().await?;
    db.run_migrations().await?;
    ensure_authorities_table(db.pool()).await?;
    run_stdio(&db, &policy, &gate).await?;
    journal.close().await;
    if let Some(queue) = queue {
        if !queue.lock().map_err(|_| "fixture lock failed")?.is_empty() {
            return Err("fixture exchanges were not all used".into());
        }
    }
    if let Some(bridge) = bridge {
        upstream::finish(bridge, &root).await?;
    }
    Ok(())
}
