"""Fictional requester journeys against pinned Alaveteli without IP sockets."""

from __future__ import annotations

import json
import os
import secrets
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

from tests.test_mcp_stock_upstream import isolated_upstream, verify_isolation

ROOT = Path(__file__).resolve().parents[1]


@pytest.fixture(scope="session")
def requester_binary() -> Path:
    cargo = shutil.which("cargo")
    assert cargo is not None
    result = subprocess.run(  # noqa: S603 - fixed offline Cargo invocation
        [
            "/usr/bin/sandbox-exec",
            "-p",
            "(version 1) (allow default) (deny network*)",
            cargo,
            "build",
            "--locked",
            "--offline",
            "-p",
            "fyi-core",
            "--example",
            "requester-upstream",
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
    assert result.returncode == 0, result.stderr[-5000:]
    artifacts = [json.loads(line) for line in result.stdout.splitlines()]
    paths = [
        item["executable"]
        for item in artifacts
        if item.get("executable") and item.get("target", {}).get("name") == "requester-upstream"
    ]
    assert paths
    return Path(paths[-1]).resolve()


@pytest.mark.skipif(
    not os.environ.get("FYI_MCP_STOCK_UPSTREAM_ROOT"),
    reason="requires the pinned isolated Alaveteli application and test mailer",
)
def test_requester_journey_against_pinned_upstream(requester_binary: Path, tmp_path: Path) -> None:
    profile, env = isolated_upstream(tmp_path)
    unique = secrets.token_hex(8)
    env.update(
        FYI_REQUESTER_FIXTURE_BINARY=str(requester_binary),
        FYI_REQUESTER_FIXTURE_EMAIL=f"fictional-{unique}@example.invalid",
        FYI_REQUESTER_FIXTURE_OTHER_EMAIL=f"other-{unique}@example.invalid",
        FYI_REQUESTER_FIXTURE_PASSWORD=secrets.token_urlsafe(24),
        FYI_REQUESTER_FIXTURE_TITLE=f"Fictional records {unique}",
        FYI_REQUESTER_FIXTURE_IP=f"192.0.2.{secrets.randbelow(250) + 1}",
        FYI_REQUESTER_FIXTURE_LOG=str(tmp_path / "requester-bridge.log"),
        FYI_REQUESTER_FIXTURE_SUMMARY=str(tmp_path / "requester-summary.json"),
    )
    result = subprocess.run(  # noqa: S603 - fixed sandbox and current interpreter
        [
            "/usr/bin/sandbox-exec",
            "-f",
            str(profile),
            sys.executable,
            "-m",
            "tests.test_requester_upstream",
            "--child",
        ],
        cwd=ROOT,
        env=env,
        capture_output=True,
        text=True,
        timeout=360,
        check=False,
    )
    for secret in (
        env["FYI_REQUESTER_FIXTURE_EMAIL"],
        env["FYI_REQUESTER_FIXTURE_OTHER_EMAIL"],
        env["FYI_REQUESTER_FIXTURE_PASSWORD"],
    ):
        assert secret not in result.stdout
        assert secret not in result.stderr
    assert result.returncode == 0, (result.stdout + result.stderr)[-3000:]
    summary = json.loads((tmp_path / "requester-summary.json").read_text())
    assert summary["registration"] is True
    assert summary["confirmation"] is True
    assert summary["login"] is True
    assert summary["logout"] is True
    assert summary["request"] is True
    assert summary["authority_response"] is True
    assert summary["followup"] is True
    assert summary["duplicate_prevention"] is True
    assert summary["invalid_sessions"] is True
    assert summary["wrong_owner_rejected"] is True
    assert summary["authority_mail_count"] == 2
    assert summary["csrf_enabled"] is True
    assert summary["csrf_tamper_rejected"] is True
    assert summary["delivery_failures_unconfirmed"] is True
    assert summary["upstream_confirmation_replay"] == "not revoked by pinned upstream"


def exercise() -> None:
    verify_isolation()
    run = subprocess.run(  # noqa: S603 - explicitly built local fixture binary
        [os.environ["FYI_REQUESTER_FIXTURE_BINARY"]],
        cwd=ROOT,
        capture_output=True,
        text=True,
        timeout=300,
        check=False,
    )
    bridge_log = Path(os.environ["FYI_REQUESTER_FIXTURE_LOG"])
    diagnostics = bridge_log.read_text() if bridge_log.exists() else ""
    assert run.returncode == 0, (run.stderr + diagnostics)[-3000:]
    summary = json.loads(run.stdout)
    Path(os.environ["FYI_REQUESTER_FIXTURE_SUMMARY"]).write_text(
        json.dumps(summary, indent=2) + "\n",
    )


if __name__ == "__main__":
    assert sys.argv[1:] == ["--child"]
    exercise()
