//! Archive one observed Alaveteli response and bind it to its acquisition receipt.

use crate::acquisition_receipts::{
    canonical_json_bytes, integer, verify_receipt, verify_receipt_raw_bytes,
    write_evidence_bytes_atomic,
};
use crate::archive_format::{
    verify_wacz_records, write_wacz, ArchivedRecord, HttpResource, WarcWriter,
};
use crate::provenance::sha256_hex;
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

const LINK_SCHEMA: &str = "urn:fyi-cli:source-wacz-link:1";
const MAX_LINK_BYTES: u64 = 1024 * 1024;

/// Fresh paths for the WACZ and its receipt linkage.
pub struct SourceArchivePaths<'a> {
    pub wacz: &'a Path,
    pub link: &'a Path,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceLink {
    schema: String,
    receipt_sha256: String,
    wacz_sha256: String,
    wacz_bytes: u64,
    record_id: String,
    offset: u64,
    length: u64,
    link_sha256: String,
}

fn link_digest(link: &SourceLink) -> Result<String> {
    let mut value = serde_json::to_value(link)?;
    value
        .as_object_mut()
        .context("invalid archive link")?
        .remove("link_sha256");
    Ok(sha256_hex(&canonical_json_bytes(&value)?))
}

fn normalized(path: &Path) -> Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut output = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                output.pop();
            }
            component => output.push(component.as_os_str()),
        }
    }
    Ok(output)
}

fn reject_symlinks(path: &Path) -> Result<()> {
    let absolute = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()?.join(path)
    };
    // Inspect before lexical normalization: alias/../file still traverses alias.
    for ancestor in absolute.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) => ensure!(
                !metadata.file_type().is_symlink(),
                "archive paths must not contain symlinks"
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Reject existing, overlapping or symlinked paths before contacting the source.
pub fn preflight_source_archive(paths: &SourceArchivePaths<'_>, protected: &[&Path]) -> Result<()> {
    ensure!(
        paths.wacz.extension().is_some_and(|value| value == "wacz"),
        "archive output must end in .wacz"
    );
    let outputs = [paths.wacz, paths.link];
    for (index, path) in outputs.iter().enumerate() {
        ensure!(
            path.file_name().is_some(),
            "archive output must name a file"
        );
        reject_symlinks(path)?;
        let output = normalized(path)?;
        for other in outputs
            .iter()
            .skip(index + 1)
            .copied()
            .chain(protected.iter().copied())
        {
            let other = normalized(other)?;
            ensure!(
                !output.starts_with(&other) && !other.starts_with(&output),
                "archive paths overlap evidence or database paths"
            );
        }
        match fs::symlink_metadata(path) {
            Ok(_) => bail!("archive output already exists"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn check_record(receipt: &Value, record: &ArchivedRecord) -> Result<()> {
    verify_receipt(receipt)?;
    let command = receipt["command"].as_str().unwrap_or("");
    let adapter = receipt["adapter"]["id"].as_str().unwrap_or("");
    ensure!(
        (command == "fetch-request"
            && ["alaveteli-request-json", "alaveteli-authority-request-json"].contains(&adapter))
            || (command == "sync-pull" && adapter == "alaveteli-sync")
            || (command == "fetch-source-resource" && adapter == "alaveteli-source-resource"),
        "receipt is not an eligible source response"
    );
    let responses = receipt["responses"]
        .as_array()
        .context("receipt has no responses")?;
    ensure!(
        responses.len() == 1,
        "source archive requires exactly one response"
    );
    let response = &responses[0];
    ensure!(
        record.kind == "source-response"
            && response["url"].as_str() == Some(record.url.as_str())
            && integer(response, "status")? == u64::from(record.status)
            && integer(response, "bytes")? == record.size
            && response["sha256"].as_str() == Some(record.sha256.as_str()),
        "archive response differs from receipt"
    );
    Ok(())
}

/// Write the response observed by the source transport, preserving its entity bytes.
/// A publication failure can leave an orphan WACZ, never a valid link to it.
pub fn write_source_archive(
    receipt: &Value,
    resource: &HttpResource<'_>,
    paths: &SourceArchivePaths<'_>,
) -> Result<()> {
    preflight_source_archive(paths, &[])?;
    verify_receipt_raw_bytes(receipt, resource.payload)?;
    let parent = paths
        .wacz
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    reject_symlinks(paths.wacz)?;
    let temp = tempfile::Builder::new()
        .prefix(".fyi-source-")
        .tempdir_in(parent)?;
    let warc = temp.path().join("capture.warc.gz");
    let mut writer = WarcWriter::new(File::create(&warc)?);
    let record = writer.append(resource)?;
    check_record(receipt, &record)?;
    writer.finish()?.sync_all()?;
    let staged_wacz = temp.path().join("capture.wacz");
    let summary = write_wacz(&staged_wacz, &warc, std::slice::from_ref(&record), &[])?;
    let (checked, records) = verify_wacz_records(&staged_wacz)?;
    ensure!(
        summary == checked && records == [record.clone()],
        "source archive readback mismatch"
    );
    let mut link = SourceLink {
        schema: LINK_SCHEMA.to_string(),
        receipt_sha256: receipt["receipt_sha256"]
            .as_str()
            .context("receipt digest missing")?
            .to_string(),
        wacz_sha256: summary.sha256,
        wacz_bytes: summary.bytes,
        record_id: record.warc_record_id,
        offset: record.offset,
        length: record.length,
        link_sha256: String::new(),
    };
    link.link_sha256 = link_digest(&link)?;
    let link_bytes = canonical_json_bytes(&serde_json::to_value(&link)?)?;
    preflight_source_archive(paths, &[])?;
    write_evidence_bytes_atomic(paths.wacz, &fs::read(staged_wacz)?)?;
    write_evidence_bytes_atomic(paths.link, &link_bytes)?;
    Ok(())
}

/// Verify the archive bytes, indexed WARC record and receipt as one offline unit.
pub fn verify_source_archive(receipt: &Value, wacz: &Path, link_path: &Path) -> Result<()> {
    verify_receipt(receipt)?;
    reject_symlinks(wacz)?;
    reject_symlinks(link_path)?;
    ensure!(
        fs::symlink_metadata(wacz)?.file_type().is_file(),
        "WACZ must be a regular file"
    );
    ensure!(
        fs::symlink_metadata(link_path)?.file_type().is_file(),
        "archive link must be a regular file"
    );
    let file = File::open(link_path)?;
    let mut bytes = Vec::new();
    file.take(MAX_LINK_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_LINK_BYTES,
        "archive link exceeds byte limit"
    );
    let link: SourceLink = serde_json::from_slice(&bytes).context("invalid source archive link")?;
    ensure!(
        link.schema == LINK_SCHEMA && link.link_sha256 == link_digest(&link)?,
        "source archive link invalid"
    );
    ensure!(
        receipt["receipt_sha256"].as_str() == Some(link.receipt_sha256.as_str()),
        "archive receipt mismatch"
    );
    let (summary, records) = verify_wacz_records(wacz)?;
    ensure!(
        summary.bytes == link.wacz_bytes
            && summary.sha256 == link.wacz_sha256
            && records.len() == 1,
        "source WACZ mismatch"
    );
    let record = &records[0];
    check_record(receipt, record)?;
    ensure!(
        record.warc_record_id == link.record_id
            && record.offset == link.offset
            && record.length == link.length,
        "source archive record mismatch"
    );
    Ok(())
}
