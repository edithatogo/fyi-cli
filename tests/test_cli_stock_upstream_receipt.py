"""CLI receipt qualification against pinned Alaveteli over isolated process pipes."""

from __future__ import annotations

import gzip
import hashlib
import json
import os
import shutil
import stat
import subprocess
import sys
import zipfile
from pathlib import Path
from urllib.parse import parse_qs, quote, quote_plus, urlsplit

import pytest

from tests.test_mcp_stock_upstream import isolated_upstream, verify_isolation

ROOT = Path(__file__).resolve().parents[1]
REFERENCE = (
    ROOT
    / ".conductor/tracks/alaveteli-mcp-coverage-20261122/mcp-stock-upstream-report-20261122.json"
)
BRIDGE = ROOT / "tests/fixtures/remote_mcp/alaveteli_rack_bridge.rb"
KEY = "<injected-at-runtime>"


@pytest.fixture(scope="session")
def stock_cli_binaries() -> tuple[Path, Path]:
    cargo = shutil.which("cargo")
    assert cargo is not None
    built = subprocess.run(  # noqa: S603 - fixed Cargo arguments and no shell
        [
            "/usr/bin/sandbox-exec",
            "-p",
            "(version 1) (allow default) (deny network*)",
            cargo,
            "build",
            "--locked",
            "--offline",
            "-p",
            "fyi-cli",
            "--bin",
            "fyi-cli",
            "--example",
            "stock-cli-upstream",
            "--features",
            "sdk-regression-fixture",
            "--message-format=json",
        ],
        cwd=ROOT,
        capture_output=True,
        text=True,
        timeout=900,
        check=False,
    )
    assert built.returncode == 0, built.stderr[-4000:]
    artifacts = [json.loads(line) for line in built.stdout.splitlines()]
    executables = {
        item["target"]["name"]: Path(item["executable"]).resolve()
        for item in artifacts
        if item.get("executable")
        and item.get("target", {}).get("name") in {"fyi-cli", "stock-cli-upstream"}
    }
    return executables["stock-cli-upstream"], executables["fyi-cli"]


@pytest.mark.skipif(
    not os.environ.get("FYI_MCP_STOCK_UPSTREAM_ROOT"),
    reason="requires the pinned isolated Alaveteli application and a fictional seeded request",
)
def test_cli_stock_read_and_saved_receipt(
    stock_cli_binaries: tuple[Path, Path],
    tmp_path: Path,
) -> None:
    profile, env = isolated_upstream(tmp_path)
    example, verifier = stock_cli_binaries
    evidence_root = Path(os.environ.get("FYI_CLI_STOCK_EVIDENCE_ROOT", tmp_path / "evidence"))
    evidence_root.mkdir(mode=0o700, parents=False, exist_ok=False)
    assert evidence_root.stat().st_uid == os.getuid()
    assert stat.S_IMODE(evidence_root.stat().st_mode) == 0o700
    env.update(
        FYI_CLI_STOCK_BINARY=str(example),
        FYI_CLI_VERIFY_BINARY=str(verifier),
        FYI_CLI_STOCK_EVIDENCE_ROOT=str(evidence_root.resolve()),
        FYI_CLI_STOCK_REQUEST_ID=os.environ.get(
            "FYI_CLI_STOCK_REQUEST_ID",
            str(json.loads(REFERENCE.read_text())["request_id"]),
        ),
    )
    result = subprocess.run(  # noqa: S603 - fixed sandbox and current Python interpreter
        [
            "/usr/bin/sandbox-exec",
            "-f",
            str(profile),
            sys.executable,
            "-m",
            "tests.test_cli_stock_upstream_receipt",
            "--child",
        ],
        cwd=ROOT,
        env=env,
        capture_output=True,
        text=True,
        timeout=300,
        check=False,
    )
    assert result.returncode == 0, (result.stdout + result.stderr)[-8000:]


def _sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _verify(
    verifier: str,
    receipt: Path,
    raw: Path,
    result: Path,
    wacz: Path | None = None,
    link: Path | None = None,
) -> subprocess.CompletedProcess:
    archive_args = [] if wacz is None else ["--wacz", str(wacz), "--archive-link", str(link)]
    return subprocess.run(  # noqa: S603 - selected CLI binary and fixed verification arguments
        [
            verifier,
            "verify-acquisition-receipt",
            str(receipt),
            "--raw-file",
            str(raw),
            "--result-file",
            str(result),
            *archive_args,
        ],
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )


def exercise() -> None:
    verify_isolation()
    evidence = Path(os.environ["FYI_CLI_STOCK_EVIDENCE_ROOT"])
    request_id = int(os.environ["FYI_CLI_STOCK_REQUEST_ID"])
    assert request_id > 0
    raw, result, receipt = (
        evidence / name for name in ("response.raw", "result.json", "receipt.json")
    )
    wacz, link = evidence / "capture.wacz", evidence / "archive-link.json"
    cli_env = dict(os.environ, FYI_ALAVETELI_AUTHORITY_KEY=KEY)
    app = Path(os.environ["FYI_MCP_STOCK_UPSTREAM_ROOT"])
    bundle = os.environ["FYI_MCP_STOCK_BUNDLE"]
    with (evidence / "upstream-stderr.log").open("w", encoding="utf-8") as upstream_log:
        bridge = subprocess.Popen(  # noqa: S603 - selected local bundle and fixed bridge
            [bundle, "_2.7.2_", "exec", "ruby", str(BRIDGE)],
            cwd=app,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=upstream_log,
            text=True,
        )
        cli = subprocess.Popen(  # noqa: S603 - selected CLI fixture and fixed arguments
            [
                os.environ["FYI_CLI_STOCK_BINARY"],
                "fetch-request-page",
                str(request_id),
                "--base-url",
                "https://source.invalid",
                "--authority-api",
                "--raw-file",
                str(raw),
                "--result-file",
                str(result),
                "--receipt",
                str(receipt),
                "--wacz",
                str(wacz),
                "--archive-link",
                str(link),
            ],
            cwd=ROOT,
            env=cli_env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        try:
            assert cli.stdout is not None
            assert cli.stdin is not None
            assert bridge.stdout is not None
            assert bridge.stdin is not None
            request = json.loads(cli.stdout.readline())
            assert request["method"] == "GET"
            parsed = urlsplit(request["path"])
            assert parsed.path == f"/api/v2/request/{request_id}.json"
            assert parse_qs(parsed.query) == {"k": [KEY]}
            assert request["accept_encoding"] == "identity"
            bridge.stdin.write(
                json.dumps({"method": "GET", "path": request["path"], "body": []}) + "\n",
            )
            bridge.stdin.flush()
            response = json.loads(bridge.stdout.readline())
            assert response["status"] == 200
            source_bytes = bytes(response["body"])
            cli.stdin.write(json.dumps(response) + "\n")
            cli.stdin.flush()
            cli_output, cli_errors = cli.communicate(timeout=120)
            assert cli.returncode == 0, cli_errors[-3000:]
            assert KEY not in cli_output
            assert KEY not in cli_errors
            bridge.stdin.write('{"command":"report"}\n')
            bridge.stdin.flush()
            application_report = json.loads(bridge.stdout.readline())
            bridge.wait(timeout=30)
            assert bridge.returncode == 0
            assert application_report["requests"] == [{"method": "GET", "path": parsed.path}]
            assert application_report["request_count"] == 0
        finally:
            for process in (cli, bridge):
                if process.poll() is None:
                    process.kill()
                    process.wait(timeout=10)

    raw_bytes, result_bytes, receipt_bytes = (
        raw.read_bytes(),
        result.read_bytes(),
        receipt.read_bytes(),
    )
    assert raw_bytes == source_bytes
    payload = json.loads(raw_bytes)
    projection = json.loads(result_bytes)
    recorded = json.loads(receipt_bytes)
    assert json.loads(cli_output) == projection
    assert payload["id"] == request_id == projection["id"]
    assert (
        payload["request_text"]
        == projection["body"]
        == "Please provide the fictional records for 2025."
    )
    assert recorded["status"] == "succeeded"
    assert recorded["adapter"]["id"] == "alaveteli-authority-request-json"
    assert (
        recorded["source"]["url"]
        == f"https://source.invalid/api/v2/request/{request_id}.json?REDACTED"
    )
    assert recorded["responses"][0]["sha256"] == _sha(raw_bytes)
    assert recorded["responses"][0]["bytes"] == len(raw_bytes)
    assert recorded["result"]["sha256"] == _sha(result_bytes)
    assert recorded["result"]["bytes"] == len(result_bytes)
    unsigned = dict(recorded)
    receipt_digest = unsigned.pop("receipt_sha256")
    canonical = (
        json.dumps(
            unsigned,
            sort_keys=True,
            separators=(",", ":"),
            ensure_ascii=False,
            allow_nan=False,
        )
        + "\n"
    ).encode()
    assert receipt_digest == _sha(canonical)
    for path in (raw, result, receipt, wacz, link):
        assert stat.S_IMODE(path.stat().st_mode) == 0o600
        contents = path.read_bytes().lower()
        for secret in (KEY, quote(KEY, safe=""), quote_plus(KEY)):
            assert secret.encode().lower() not in contents
    verifier = os.environ["FYI_CLI_VERIFY_BINARY"]
    verified = _verify(verifier, receipt, raw, result, wacz, link)
    assert verified.returncode == 0
    assert "Acquisition receipt verified" in verified.stdout
    with zipfile.ZipFile(wacz) as archive:
        warc = gzip.decompress(archive.read("archive/data.warc.gz"))
    _, http_response = warc.split(b"\r\n\r\n", 1)
    _, body_and_terminator = http_response.split(b"\r\n\r\n", 1)
    assert body_and_terminator == raw_bytes + b"\r\n\r\n"
    assert KEY.encode() not in warc
    assert json.loads(link.read_bytes())["receipt_sha256"] == receipt_digest
    bad_raw = evidence / "tampered.raw"
    bad_result = evidence / "tampered-result.json"
    bad_receipt = evidence / "tampered-receipt.json"
    for path, data in ((bad_raw, raw_bytes + b"x"), (bad_result, result_bytes + b"x")):
        path.write_bytes(data)
        path.chmod(0o600)
    changed = dict(recorded, receipt_sha256="0" * 64)
    bad_receipt.write_text(json.dumps(changed), encoding="utf-8")
    bad_receipt.chmod(0o600)
    assert _verify(verifier, receipt, bad_raw, result).returncode != 0
    assert _verify(verifier, receipt, raw, bad_result).returncode != 0
    assert _verify(verifier, bad_receipt, raw, result).returncode != 0
    bad_link = evidence / "tampered-link.json"
    tampered_link = json.loads(link.read_bytes())
    tampered_link["record_id"] = "<urn:uuid:00000000-0000-0000-0000-000000000000>"
    bad_link.write_text(json.dumps(tampered_link), encoding="utf-8")
    bad_link.chmod(0o600)
    assert _verify(verifier, receipt, raw, result, wacz, bad_link).returncode != 0
    rejected_dir = evidence / "rejected-key"
    rejected_dir.mkdir(mode=0o700)
    other_key = "fictional-nonfixture-key"
    rejected = subprocess.run(  # noqa: S603 - selected CLI fixture and fixed arguments
        [
            os.environ["FYI_CLI_STOCK_BINARY"],
            "fetch-request-page",
            str(request_id),
            "--base-url",
            "https://source.invalid",
            "--authority-api",
            "--raw-file",
            str(rejected_dir / "raw"),
            "--result-file",
            str(rejected_dir / "result"),
            "--receipt",
            str(rejected_dir / "receipt"),
        ],
        cwd=ROOT,
        env=dict(os.environ, FYI_ALAVETELI_AUTHORITY_KEY=other_key),
        input="",
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )
    assert rejected.returncode != 0
    assert not rejected.stdout
    assert other_key not in rejected.stderr
    assert not list(rejected_dir.iterdir())
    summary = {
        "request_id": request_id,
        "upstream_revision": "3966415f0b2a9f445fa3bb25c06eaeb75ded6609",
        "cli_fixture_binary_sha256": _sha(Path(os.environ["FYI_CLI_STOCK_BINARY"]).read_bytes()),
        "cli_verifier_binary_sha256": _sha(Path(verifier).read_bytes()),
        "raw_sha256": _sha(raw_bytes),
        "raw_bytes": len(raw_bytes),
        "result_sha256": _sha(result_bytes),
        "result_bytes": len(result_bytes),
        "receipt_sha256": receipt_digest,
        "receipt_file_sha256": _sha(receipt_bytes),
        "source_exact_bytes": True,
        "cli_verifier": "passed",
        "wacz_sha256": _sha(wacz.read_bytes()),
        "archive_link_sha256": _sha(link.read_bytes()),
        "warc_entity_matches_raw_response": True,
        "tamper_rejections": 4,
        "nonfixture_key_rejected_without_output": True,
        "network": "denied except private PostgreSQL and Redis Unix sockets",
    }
    (evidence / "qualification.json").write_text(
        json.dumps(summary, indent=2) + "\n",
        encoding="utf-8",
    )
    (evidence / "qualification.json").chmod(0o600)


if __name__ == "__main__":
    assert sys.argv[1:] == ["--child"]
    exercise()
