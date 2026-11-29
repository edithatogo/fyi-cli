use std::process::Command;
use std::{fs, path::Path};

#[test]
fn test_help_message() {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_fyi-cli"));
    cmd.args(["--help"]);
    let output = cmd.output().expect("failed to execute process");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("fyi-cli"));
    assert!(stdout.contains("init-db"));
    assert!(stdout.contains("register-request"));
    assert!(stdout.contains("serve"));
    assert!(stdout.contains("mcp-server"));
    assert!(stdout.contains("tui"));
}

#[test]
fn test_init_db_defaults() {
    let work_dir =
        std::env::temp_dir().join(format!("fyi-cli-default-init-{}", std::process::id()));
    std::fs::create_dir(&work_dir).expect("create isolated test directory");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_fyi-cli"));
    cmd.current_dir(&work_dir).args(["init-db"]);
    let output = cmd.output().expect("failed to execute process");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success());
    assert!(stdout.contains("Initialized"));
    assert!(work_dir.join("fyi_system.db").exists());
    std::fs::remove_dir_all(work_dir).expect("remove isolated test directory");
}

#[test]
fn migrate_case_701_without_replacing_legacy_events() {
    check_legacy_checkpoint_migration(None);
}

#[test]
fn migrate_nz_backfill_checkpoint_preserves_source_order() {
    check_legacy_checkpoint_migration(Some("fyi-cli-real-backfill-17"));
}

fn check_legacy_checkpoint_migration(backfill_source: Option<&str>) {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../conformance/archive/legacy-process-checkpoint-701.json"
    ))
    .unwrap();
    let root = std::env::temp_dir().join(format!(
        "fyi-migration-701-{}-{}",
        std::process::id(),
        backfill_source.unwrap_or("default")
    ));
    fs::create_dir(&root).unwrap();
    let store = root.join("store");
    fs::create_dir(&store).unwrap();
    let request = store.join("request.json");
    let write_request = |value: &serde_json::Value| {
        fs::write(&request, serde_json::to_vec(value).unwrap()).unwrap();
    };
    let mut captured_request = fixture["request"].clone();
    let mut attachments = captured_request
        .as_object_mut()
        .unwrap()
        .remove("attachments")
        .unwrap();
    let source_url = attachments[0]
        .as_object_mut()
        .unwrap()
        .remove("url")
        .unwrap();
    let sidecar = store.join("attachments.json");
    fs::write(&sidecar, serde_json::to_vec(&attachments).unwrap()).unwrap();
    write_request(&captured_request);
    let mut source_events = fixture["events"].as_array().unwrap().clone();
    let mut legacy_state = fixture["checkpoint"].clone();
    if let Some(source) = backfill_source {
        for row in &mut source_events {
            row["source_order"]["source"] = serde_json::json!(source);
            let mut legacy_row = row.clone();
            legacy_row.as_object_mut().unwrap().remove("revision");
            legacy_row.as_object_mut().unwrap().remove("operation");
            let mut bytes =
                fyi_core::acquisition_receipts::canonical_json_bytes(&legacy_row).unwrap();
            assert_eq!(bytes.pop(), Some(b'\n'));
            let id = row["event_id"].as_str().unwrap();
            legacy_state["event_digests"][id]["digest"] =
                serde_json::json!(fyi_core::provenance::sha256_hex(&bytes));
        }
    }
    let legacy = root.join("legacy.json");
    let legacy_bytes = serde_json::to_vec(&legacy_state).unwrap();
    fs::write(&legacy, &legacy_bytes).unwrap();
    let history = root.join("legacy.ndjson");
    let historical_events = source_events
        .iter()
        .map(|row| format!("{row}\n"))
        .collect::<String>();
    fs::write(&history, &historical_events).unwrap();

    let export = |at: &str, extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_fyi-cli"))
            .current_dir(&root)
            .args([
                "export-process-events",
                "--derived-dir",
                "store",
                "--output",
                "events.ndjson",
                "--attachments-output",
                "attachments.ndjson",
                "--checkpoint",
                "continuation.json",
                "--captured-at",
                at,
            ])
            .args(extra)
            .output()
            .unwrap()
    };
    let migration_args = [
        "--legacy-checkpoint",
        "legacy.json",
        "--legacy-events",
        "legacy.ndjson",
    ];
    let at = "2026-01-05T00:00:00Z";
    assert!(export(at, &[]).status.success());
    let attachment_path = root.join("attachments.ndjson");
    let native_attachment = fs::read(&attachment_path).unwrap();
    attachments[0]["source_url"] = source_url;
    fs::write(&sidecar, serde_json::to_vec(&attachments).unwrap()).unwrap();
    assert!(export(at, &[]).status.success());
    assert_eq!(fs::read(&attachment_path).unwrap(), native_attachment);
    for name in ["continuation.json", "events.ndjson", "attachments.ndjson"] {
        fs::remove_file(root.join(name)).unwrap();
    }
    fs::copy(&legacy, root.join("continuation.json")).unwrap();
    let direct = export(at, &[]);
    assert!(!direct.status.success());
    assert!(String::from_utf8_lossy(&direct.stderr).contains("--legacy-checkpoint"));
    assert!(!root.join("events.ndjson").exists());
    fs::remove_file(root.join("continuation.json")).unwrap();

    fs::write(&history, historical_events.replace("\"sent\"", "\"lost\"")).unwrap();
    assert!(!export(at, &migration_args).status.success());
    assert!(!root.join("continuation.json").exists());
    assert!(!root.join("events.ndjson").exists());
    fs::write(&history, &historical_events).unwrap();

    let mut changed = captured_request.clone();
    changed["info_request_events"][0]["event_type"] = serde_json::json!("changed");
    write_request(&changed);
    let rejected = export(at, &migration_args);
    assert!(!rejected.status.success());
    assert!(!root.join("continuation.json").exists());
    assert!(!root.join("events.ndjson").exists());
    write_request(&captured_request);
    let migrated = export(at, &migration_args);
    assert!(
        migrated.status.success(),
        "{}",
        String::from_utf8_lossy(&migrated.stderr)
    );
    assert_eq!(fs::read(root.join("events.ndjson")).unwrap(), b"");
    assert_eq!(fs::read(&legacy).unwrap(), legacy_bytes);
    assert_eq!(fs::read_to_string(&history).unwrap(), historical_events);
    let read_json = |path: &Path| {
        serde_json::from_slice::<serde_json::Value>(&fs::read(path).unwrap()).unwrap()
    };
    let state = read_json(&root.join("continuation.json"));
    let digests = state["event_digests"].as_object().unwrap();
    assert_eq!(digests.len(), 3);
    for row in &source_events {
        assert_eq!(digests[row["event_id"].as_str().unwrap()]["revision"], 1);
    }
    let attachment = read_json(&root.join("attachments.ndjson"));
    assert_eq!(
        attachment["attachment_id"],
        fixture["attachment"]["attachment_id"]
    );
    assert!(export("2026-01-06T00:00:00Z", &[]).status.success());
    assert_eq!(fs::read(root.join("events.ndjson")).unwrap(), b"");
    assert_eq!(
        read_json(&root.join("continuation.json"))["event_digests"],
        state["event_digests"]
    );
    let mut removed = captured_request.clone();
    removed["info_request_events"].as_array_mut().unwrap().pop();
    write_request(&removed);
    assert!(export(at, &[]).status.success());
    let deletion = read_json(&root.join("events.ndjson"));
    assert_eq!(deletion["event_id"], source_events[2]["event_id"]);
    assert_eq!(
        deletion["source_order"]["source"],
        source_events[2]["source_order"]["source"]
    );
    assert_eq!(deletion["operation"], "delete");
    assert_eq!(deletion["revision"], 2);
    assert!(export(at, &[]).status.success());
    assert_eq!(fs::read(root.join("events.ndjson")).unwrap(), b"");
    write_request(&captured_request);
    assert!(export(at, &[]).status.success());
    let restored = read_json(&root.join("events.ndjson"));
    assert_eq!(restored["event_id"], deletion["event_id"]);
    assert_eq!(
        restored["source_order"]["source"],
        source_events[2]["source_order"]["source"]
    );
    assert_eq!(restored["revision"], 3);
    fs::remove_dir_all(root).unwrap();
}
