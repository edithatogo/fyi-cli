//! IPC transport for the separately invoked, isolated stock application test.

use super::*;
use std::path::Path;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex as AsyncMutex;

pub(super) type BridgeHandle = Arc<AsyncMutex<Bridge>>;

pub(super) struct Bridge {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Bridge {
    async fn exchange(&mut self, message: Value) -> anyhow::Result<Value> {
        let mut line = serde_json::to_vec(&message)?;
        line.push(b'\n');
        self.input.write_all(&line).await?;
        self.input.flush().await?;
        let mut reply = String::new();
        anyhow::ensure!(
            self.output.read_line(&mut reply).await? > 0,
            "upstream bridge closed"
        );
        anyhow::ensure!(
            reply.len() <= 4 * 1024 * 1024,
            "upstream bridge reply too large"
        );
        Ok(serde_json::from_str(&reply)?)
    }
}

pub(super) async fn client(
    client: SyncClient,
    root: &Path,
) -> anyhow::Result<(SyncClient, BridgeHandle)> {
    let app = std::fs::canonicalize(
        std::env::var_os("FYI_MCP_STOCK_UPSTREAM_ROOT")
            .ok_or_else(|| anyhow::anyhow!("upstream root missing"))?,
    )?;
    let bundle = std::fs::canonicalize(
        std::env::var_os("FYI_MCP_STOCK_BUNDLE")
            .ok_or_else(|| anyhow::anyhow!("bundle path missing"))?,
    )?;
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/remote_mcp/alaveteli_rack_bridge.rb");
    let stderr = std::fs::File::create(root.join("upstream-stderr.log"))?;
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
        .ok_or_else(|| anyhow::anyhow!("bridge stdin missing"))?;
    let output = BufReader::new(
        child
            .stdout
            .take()
            .ok_or_else(|| anyhow::anyhow!("bridge stdout missing"))?,
    );
    let handle = Arc::new(AsyncMutex::new(Bridge {
        child,
        input,
        output,
    }));
    let transport = handle.clone();
    let client = client.with_sdk_fixture_transport(move |mut request| {
        let transport = transport.clone();
        async move {
            let url = request.url().clone();
            let path = match url.query() {
                Some(query) => format!("{}?{query}", url.path()),
                None => url.path().to_owned(),
            };
            let content_type = request
                .headers()
                .get("content-type")
                .map(|value| value.to_str().map(str::to_owned))
                .transpose()?;
            let if_match = request
                .headers()
                .get("if-match")
                .map(|value| value.to_str().map(str::to_owned))
                .transpose()?;
            let body = match request.body_mut().take() {
                Some(body) => axum::body::to_bytes(axum::body::Body::new(body), 1024 * 1024)
                    .await?
                    .to_vec(),
                None => Vec::new(),
            };
            let reply = transport
                .lock()
                .await
                .exchange(json!({
                    "method": request.method().as_str(), "path": path,
                    "content_type": content_type, "if_match": if_match, "body": body,
                }))
                .await?;
            let status = reply["status"]
                .as_u64()
                .ok_or_else(|| anyhow::anyhow!("bridge status missing"))?;
            let bytes: Vec<u8> = serde_json::from_value(reply["body"].clone())?;
            let mut response = axum::http::Response::builder().status(u16::try_from(status)?);
            if let Some(etag) = reply["etag"].as_str() {
                response = response.header("etag", etag);
            }
            Ok((response.body(bytes)?.into(), url))
        }
    });
    Ok((client, handle))
}

pub(super) async fn finish(handle: BridgeHandle, root: &Path) -> anyhow::Result<()> {
    let mut bridge = handle.lock().await;
    let report = bridge.exchange(json!({"command": "report"})).await?;
    anyhow::ensure!(
        bridge.child.wait().await?.success(),
        "upstream bridge failed"
    );
    std::fs::write(
        root.join("upstream-report.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    Ok(())
}
