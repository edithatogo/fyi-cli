//! Requester session guardrails run without any source transport.
use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn requester_session_defaults_to_read_only_and_never_echoes_input() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_fyi-cli"))
        .args(["requester-session", "--base-url", "https://source.invalid"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(input, "{{\"action\":\"register\",\"name\":\"Fictional\",\"email\":\"fixture@example.invalid\",\"password\":\"fictional-secret-value\",\"authorize\":true}}").unwrap();
    writeln!(input, "{{\"action\":\"confirm\",\"confirmation_url\":\"https://source.invalid/c/fictional-token-value\",\"authorize\":true}}").unwrap();
    writeln!(input, "{{\"action\":\"commit\",\"authorize\":false}}").unwrap();
    writeln!(input, "{{\"action\":\"finish_login\",\"code\":\"042618\"}}").unwrap();
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(stdout.lines().count(), 4);
    assert!(stdout
        .lines()
        .take(2)
        .all(|line| line.contains("requester writes are disabled")));
    assert!(stdout
        .lines()
        .nth(2)
        .unwrap()
        .contains("explicit authorization is required"));
    assert!(stdout
        .lines()
        .last()
        .unwrap()
        .contains("session is required"));
    for secret in [
        "fictional-secret-value",
        "fictional-token-value",
        "fixture@example.invalid",
        "042618",
    ] {
        assert!(!stdout.contains(secret));
        assert!(!stderr.contains(secret));
    }
}

#[test]
fn requester_session_rejects_private_origins_before_network() {
    let output = Command::new(env!("CARGO_BIN_EXE_fyi-cli"))
        .args(["requester-session", "--base-url", "http://127.0.0.1:8888"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
}

#[test]
fn requester_writes_require_a_durable_journal() {
    let output = Command::new(env!("CARGO_BIN_EXE_fyi-cli"))
        .args([
            "requester-session",
            "--base-url",
            "https://source.invalid",
            "--enable-writes",
        ])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--write-journal"));
}
