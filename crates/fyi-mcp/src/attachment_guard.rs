//! Bind prepared attachment content to the exact bytes sent by a commit.

use crate::policy::RemoteMcpPolicy;
use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt};
use fyi_core::sync::{
    SyncClient, UploadAttachment, MAX_ATTACHMENT_BYTES, MAX_ATTACHMENT_COUNT,
    MAX_TOTAL_ATTACHMENT_BYTES,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

// ponytail: two concurrent filesystem scans; raise only with a measured need.
static SCAN_LIMIT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct AttachmentDigest {
    pub filename: String,
    pub bytes: u64,
    pub sha256: String,
}

fn parse_paths(values: &[Value]) -> Result<Vec<String>, String> {
    if values.len() > MAX_ATTACHMENT_COUNT {
        return Err("attachments exceed the 8 file limit".into());
    }
    if values.is_empty() {
        return Ok(Vec::new());
    }
    let mut paths = Vec::with_capacity(values.len());
    for value in values {
        let path = value.as_str().ok_or("attachment paths must be strings")?;
        if path.is_empty()
            || path.len() > 1024
            || path.contains(['\0', ':'])
            || path.chars().any(char::is_control)
            || path
                .split(['/', '\\'])
                .any(|part| part.is_empty() || matches!(part, "." | ".."))
        {
            return Err("attachment path is invalid".into());
        }
        paths.push(path.to_owned());
    }
    Ok(paths)
}

fn inputs(
    _policy: &RemoteMcpPolicy,
    _instance: &str,
    arguments: &Value,
) -> Result<(PathBuf, Vec<String>), String> {
    let values = match arguments.get("attachments") {
        None => return Ok((PathBuf::new(), Vec::new())),
        Some(value) => value.as_array().ok_or("attachments must be an array")?,
    };
    let paths = parse_paths(values)?;
    if paths.is_empty() {
        return Ok((PathBuf::new(), paths));
    }
    #[cfg(feature = "sdk-regression-fixture")]
    let fixture_root = _policy.stock_fixture_root(_instance);
    #[cfg(not(feature = "sdk-regression-fixture"))]
    let fixture_root: Option<&Path> = None;
    let root = fixture_root
        .map(Path::to_path_buf)
        .or_else(|| std::env::var_os("FYI_MCP_ATTACHMENT_ROOT").map(PathBuf::from))
        .ok_or("FYI_MCP_ATTACHMENT_ROOT is required for attachment writes")?;
    Ok((root, paths))
}

#[cfg(test)]
pub(crate) fn inspect_for_test(
    root: &Path,
    values: &[Value],
) -> Result<Vec<AttachmentDigest>, String> {
    scan(root, &parse_paths(values)?, None).map(|result| result.0)
}

fn scan(
    root: &Path,
    paths: &[String],
    expected: Option<&[AttachmentDigest]>,
) -> Result<(Vec<AttachmentDigest>, Vec<UploadAttachment>), String> {
    if paths.is_empty() {
        if expected.is_some_and(|items| !items.is_empty()) {
            return Err("attachment preparation does not match".into());
        }
        return Ok((Vec::new(), Vec::new()));
    }
    if expected.is_some_and(|items| items.len() != paths.len()) {
        return Err("attachment preparation does not match".into());
    }
    let root = std::fs::canonicalize(root).map_err(|_| "attachment root is unavailable")?;
    let root = cap_primitives::fs::open_ambient_dir(&root, cap_primitives::ambient_authority())
        .map_err(|_| "attachment root is unavailable")?;
    let mut digests = Vec::with_capacity(paths.len());
    let mut uploads = Vec::with_capacity(paths.len());
    let mut total = 0_u64;
    for (index, relative) in paths.iter().enumerate() {
        let parts: Vec<_> = relative.split(['/', '\\']).collect();
        let filename = parts.last().ok_or("attachment path is invalid")?;
        if SyncClient::attachment_mime(Path::new(filename)).is_none() {
            return Err("attachment has an unsupported MIME type".into());
        }
        let mut directory = root
            .try_clone()
            .map_err(|_| "attachment root is unavailable")?;
        for part in &parts[..parts.len() - 1] {
            directory = cap_primitives::fs::open_dir_nofollow(&directory, Path::new(part))
                .map_err(|_| "attachment path is unavailable or contains a symlink")?;
        }
        let mut options = cap_primitives::fs::OpenOptions::new();
        options.read(true).follow(FollowSymlinks::No);
        #[cfg(unix)]
        {
            use cap_primitives::fs::OpenOptionsExt;
            options.custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
        }
        let mut file = cap_primitives::fs::open(&directory, Path::new(filename), &options)
            .map_err(|_| "attachment path is unavailable or contains a symlink")?;
        let metadata = file.metadata().map_err(|_| "attachment is unavailable")?;
        if !metadata.is_file() || metadata.len() > MAX_ATTACHMENT_BYTES {
            return Err("attachment is not a regular file or exceeds the 50 MiB limit".into());
        }
        let mut data = Vec::new();
        let mut hash = Sha256::new();
        let mut size = 0_u64;
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let read = file
                .read(&mut buffer)
                .map_err(|_| "attachment could not be read")?;
            if read == 0 {
                break;
            }
            size = size
                .checked_add(read as u64)
                .ok_or("attachment byte total overflow")?;
            total = total
                .checked_add(read as u64)
                .ok_or("attachment byte total overflow")?;
            if size > MAX_ATTACHMENT_BYTES || total > MAX_TOTAL_ATTACHMENT_BYTES {
                return Err("attachment byte limit exceeded".into());
            }
            hash.update(&buffer[..read]);
            if expected.is_some() {
                data.extend_from_slice(&buffer[..read]);
            }
        }
        let digest = AttachmentDigest {
            filename: (*filename).to_string(),
            bytes: size,
            sha256: format!("{:x}", hash.finalize()),
        };
        if let Some(items) = expected {
            if items[index] != digest {
                return Err("attachment changed after preparation".into());
            }
            uploads.push(UploadAttachment {
                filename: digest.filename.clone(),
                bytes: data,
            });
        }
        digests.push(digest);
    }
    Ok((digests, uploads))
}

pub(crate) async fn prepare(
    policy: &RemoteMcpPolicy,
    instance: &str,
    arguments: &Value,
) -> Result<Vec<AttachmentDigest>, String> {
    let (root, paths) = inputs(policy, instance, arguments)?;
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let permit = SCAN_LIMIT
        .acquire()
        .await
        .map_err(|_| "attachment inspection unavailable")?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        scan(&root, &paths, None).map(|result| result.0)
    })
    .await
    .map_err(|_| "attachment inspection failed".to_string())?
}

pub(crate) async fn load(
    policy: &RemoteMcpPolicy,
    instance: &str,
    arguments: &Value,
    expected: &[AttachmentDigest],
) -> Result<Vec<UploadAttachment>, String> {
    let (root, paths) = inputs(policy, instance, arguments)?;
    let expected = expected.to_vec();
    if paths.is_empty() && expected.is_empty() {
        return Ok(Vec::new());
    }
    let permit = SCAN_LIMIT
        .acquire()
        .await
        .map_err(|_| "attachment inspection unavailable")?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        scan(&root, &paths, Some(&expected)).map(|result| result.1)
    })
    .await
    .map_err(|_| "attachment inspection failed".to_string())?
}
