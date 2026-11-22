use fyi_core::acquisition_receipts::{
    build_single_get_receipt, canonical_json_bytes, SingleGetReceiptInput,
};
use fyi_core::archive_format::{verify_wacz, HttpResource};
use fyi_core::source_archive::{verify_source_archive, write_source_archive, SourceArchivePaths};
use reqwest::{Url, Version};
use std::fs;
use std::io::Read;
use time::macros::datetime;

#[test]
fn source_archive_links_the_observed_response_to_its_receipt() {
    let dir = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let url = Url::parse("https://source.example.test/api/v2/request/42.json").unwrap();
    let body = b"synthetic response\x00\xff";
    let receipt = build_single_get_receipt(SingleGetReceiptInput {
        source_url: &url,
        response_url: &url,
        http_status: 200,
        raw_response: body,
        result_projection: b"{}",
        request_id: 42,
        started_at: "2026-11-22T00:00:00Z",
        completed_at: "2026-11-22T00:00:01Z",
    })
    .unwrap();
    let headers = vec![
        (
            "content-type".to_string(),
            b"application/octet-stream".to_vec(),
        ),
        ("set-cookie".to_string(), b"fictional-secret".to_vec()),
    ];
    let resource = HttpResource {
        kind: "source-response",
        url: &url,
        status: 200,
        headers: &headers,
        payload: body,
        captured_at: datetime!(2026-11-22 00:00:00 UTC),
        http_version: Version::HTTP_2,
    };
    let wacz = dir.path().join("capture.wacz");
    let link = dir.path().join("link.json");
    let paths = SourceArchivePaths {
        wacz: &wacz,
        link: &link,
    };
    write_source_archive(&receipt, &resource, &paths).unwrap();
    verify_source_archive(&receipt, &wacz, &link).unwrap();
    assert_eq!(verify_wacz(&wacz).unwrap().record_count, 1);
    let mut zip = zip::ZipArchive::new(fs::File::open(&wacz).unwrap()).unwrap();
    let mut decoded = Vec::new();
    flate2::read::GzDecoder::new(zip.by_name("archive/data.warc.gz").unwrap())
        .read_to_end(&mut decoded)
        .unwrap();
    assert!(decoded.windows(body.len()).any(|window| window == body));
    assert!(decoded
        .windows(b"HTTP/2".len())
        .any(|window| window == b"HTTP/2"));
    assert!(!decoded
        .windows(b"fictional-secret".len())
        .any(|window| window == b"fictional-secret"));
    assert!(write_source_archive(&receipt, &resource, &paths).is_err());

    let mut forged: serde_json::Value = serde_json::from_slice(&fs::read(&link).unwrap()).unwrap();
    forged["record_id"] = serde_json::json!("<urn:uuid:00000000-0000-0000-0000-000000000000>");
    forged.as_object_mut().unwrap().remove("link_sha256");
    forged["link_sha256"] = serde_json::json!(fyi_core::provenance::sha256_hex(
        &canonical_json_bytes(&forged).unwrap()
    ));
    fs::write(&link, canonical_json_bytes(&forged).unwrap()).unwrap();
    assert!(verify_source_archive(&receipt, &wacz, &link).is_err());
}

#[test]
fn source_archive_rejects_a_response_that_the_receipt_does_not_cover() {
    let dir = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let url = Url::parse("https://source.example.test/request/42").unwrap();
    let receipt = build_single_get_receipt(SingleGetReceiptInput {
        source_url: &url,
        response_url: &url,
        http_status: 200,
        raw_response: b"good",
        result_projection: b"{}",
        request_id: 42,
        started_at: "2026-11-22T00:00:00Z",
        completed_at: "2026-11-22T00:00:01Z",
    })
    .unwrap();
    let wacz = dir.path().join("capture.wacz");
    let link = dir.path().join("link.json");
    let resource = HttpResource {
        kind: "source-response",
        url: &url,
        status: 200,
        headers: &[],
        payload: b"evil",
        captured_at: datetime!(2026-11-22 00:00:00 UTC),
        http_version: Version::HTTP_11,
    };
    assert!(write_source_archive(
        &receipt,
        &resource,
        &SourceArchivePaths {
            wacz: &wacz,
            link: &link
        }
    )
    .is_err());
    assert!(!wacz.exists() && !link.exists());
}

#[cfg(unix)]
#[test]
fn preflight_rejects_a_symlink_even_before_parent_traversal() {
    let dir = tempfile::tempdir_in(fs::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    let target = dir.path().join("target");
    fs::create_dir(&target).unwrap();
    std::os::unix::fs::symlink(&target, dir.path().join("alias")).unwrap();
    let wacz = dir.path().join("alias/../capture.wacz");
    let link = dir.path().join("link.json");
    assert!(fyi_core::source_archive::preflight_source_archive(
        &SourceArchivePaths {
            wacz: &wacz,
            link: &link
        },
        &[],
    )
    .is_err());
    assert!(!dir.path().join("capture.wacz").exists());
}
