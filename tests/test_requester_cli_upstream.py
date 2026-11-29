"""Exercise the real requester CLI against pinned Alaveteli over private pipes."""

from __future__ import annotations

import hashlib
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
ATTACHMENT = b"Synthetic attachment bytes"
AUTHENTICATOR_REVISIONS = (
    "e42c7ede9eec30db51db11a2017557d2dc564212",
    "33a5d4c91c9549294f2c6a653d83b00ea5689668",
)
AUTHENTICATOR_FIXTURE = "FYI_REQUESTER_AUTHENTICATOR_FIXTURE"


@pytest.fixture(scope="session")
def requester_cli_binary() -> Path:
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
            "fyi-cli",
            "--example",
            "requester-session-upstream",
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
    paths = [
        item["executable"]
        for item in map(json.loads, result.stdout.splitlines())
        if item.get("executable")
        and item.get("target", {}).get("name") == "requester-session-upstream"
    ]
    assert paths
    return Path(paths[-1]).resolve()


@pytest.mark.skipif(
    not os.environ.get("FYI_MCP_STOCK_UPSTREAM_ROOT")
    or os.environ.get(AUTHENTICATOR_FIXTURE) == "1",
    reason="requires the pinned isolated Alaveteli application and test mailer",
)
def test_requester_cli_journey_against_pinned_upstream(
    requester_cli_binary: Path, tmp_path: Path,
) -> None:
    run_fixture(requester_cli_binary, tmp_path)
    assert (tmp_path / "attachment.bin").read_bytes() == ATTACHMENT


@pytest.mark.skipif(
    os.environ.get(AUTHENTICATOR_FIXTURE) != "1",
    reason="requires the newer isolated Alaveteli pin with an authenticator challenge",
)
def test_requester_cli_authenticator_against_pinned_upstream(
    requester_cli_binary: Path, tmp_path: Path,
) -> None:
    run_fixture(requester_cli_binary, tmp_path, authenticator=True)


def run_fixture(binary: Path, tmp_path: Path, *, authenticator: bool = False) -> None:
    if authenticator:
        profile, env = isolated_upstream(
            tmp_path, revisions=AUTHENTICATOR_REVISIONS, database="alaveteli_next_auth_fixture",
        )
        env[AUTHENTICATOR_FIXTURE] = "1"
    else:
        profile, env = isolated_upstream(tmp_path)
    unique = secrets.token_hex(8)
    env.update(
        FYI_REQUESTER_FIXTURE_BINARY=str(binary),
        FYI_REQUESTER_FIXTURE_EMAIL=f"fictional-{unique}@example.invalid",
        FYI_REQUESTER_FIXTURE_OTHER_EMAIL=f"other-{unique}@example.invalid",
        FYI_REQUESTER_FIXTURE_PASSWORD=secrets.token_urlsafe(24),
        FYI_REQUESTER_FIXTURE_TITLE=f"Fictional records {unique}",
        FYI_REQUESTER_FIXTURE_IP=f"192.0.2.{secrets.randbelow(250) + 1}",
        FYI_REQUESTER_FIXTURE_LOG=str(tmp_path / "requester-cli-bridge.log"),
        FYI_REQUESTER_FIXTURE_OUTPUT=str(tmp_path / "attachment.bin"),
    )
    result = subprocess.run(  # noqa: S603 - fixed sandbox and current interpreter
        [
            "/usr/bin/sandbox-exec",
            "-f",
            str(profile),
            sys.executable,
            "-m",
            "tests.test_requester_cli_upstream",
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


def exercise() -> None:
    verify_isolation()
    bridge_log = Path(os.environ["FYI_REQUESTER_FIXTURE_LOG"])
    cli_log = bridge_log.with_name("requester-cli-stderr.log")
    script = ROOT / "tests/fixtures/requester/alaveteli_requester_bridge.rb"
    cli_args = [
        os.environ["FYI_REQUESTER_FIXTURE_BINARY"],
        "requester-session",
        "--base-url",
        "https://source.invalid",
        "--enable-writes",
        "--write-journal",
        str(bridge_log.with_name("requester-journal")),
    ]
    with bridge_log.open("w", encoding="utf-8") as bridge_errors, cli_log.open(
        "w", encoding="utf-8",
    ) as cli_errors:
        bridge = subprocess.Popen(  # noqa: S603 - pinned isolated fixture, no shell
            [os.environ["FYI_MCP_STOCK_BUNDLE"], "_2.7.2_", "exec", "ruby", str(script)],
            cwd=os.environ["FYI_MCP_STOCK_UPSTREAM_ROOT"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=bridge_errors,
            text=True,
            bufsize=1,
        )
        cli = subprocess.Popen(  # noqa: S603 - explicitly built fixture entrypoint
            cli_args,
            cwd=ROOT,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=cli_errors,
            text=True,
            bufsize=1,
        )
        assert bridge.stdin
        assert bridge.stdout
        assert cli.stdin
        assert cli.stdout

        def bridge_send(message: dict) -> dict:
            bridge.stdin.write(json.dumps(message) + "\n")
            bridge.stdin.flush()
            line = bridge.stdout.readline()
            assert line, "source fixture closed"
            return json.loads(line)

        def command(message: dict, *, succeeds: bool = True) -> dict:
            cli.stdin.write(json.dumps(message) + "\n")
            cli.stdin.flush()
            while True:
                line = cli.stdout.readline()
                assert line, "requester CLI closed"
                reply = json.loads(line)
                if reply.get("fixture_transport") is True:
                    source_reply = bridge_send(reply)
                    cli.stdin.write(json.dumps(source_reply) + "\n")
                    cli.stdin.flush()
                    continue
                assert reply.get("ok") is succeeds, (
                    f"unexpected requester CLI result for {message['action']}: {reply.get('error')}"
                )
                return reply.get("result", {})

        try:
            email = os.environ["FYI_REQUESTER_FIXTURE_EMAIL"]
            password = os.environ["FYI_REQUESTER_FIXTURE_PASSWORD"]
            if os.environ.get(AUTHENTICATOR_FIXTURE) == "1":
                login = {"action": "login", "email": email, "password": password}
                assert command(login) == {"status": "authenticator_required"}
                command({"action": "read", "request_slug": "fictional"}, succeeds=False)
                code = bridge_send({"control": "authenticator_code"})["code"]
                wrong = "000001" if code == "000000" else "000000"
                command({"action": "finish_login", "code": wrong}, succeeds=False)
                command({"action": "finish_login", "code": code}, succeeds=False)
                assert command(login) == {"status": "authenticator_required"}
                code = bridge_send({"control": "authenticator_code"})["code"]
                assert command({"action": "finish_login", "code": code}) == {
                    "status": "authenticated",
                }
                assert command({"action": "logout"}) == {"status": "signed_out"}
                command({"action": "read", "request_slug": "fictional"}, succeeds=False)
                assert bridge_send({"control": "close_authenticator_account"})["closed"]
                command(login, succeeds=False)
                command({"action": "finish_login", "code": code}, succeeds=False)
                assert bridge_send({"control": "authenticator_report"}) == {
                    "code_used": True,
                    "challenge_posts": 2,
                    "test_mail": True,
                    "mail_count": 0,
                }
                cli.stdin.close()
                assert cli.wait(timeout=10) == 0
                bridge.stdin.close()
                assert bridge.wait(timeout=10) == 0
                return

            authority = bridge_send({"control": "authority"})["slug"]
            title = os.environ["FYI_REQUESTER_FIXTURE_TITLE"]
            registration = {
                "action": "register", "name": "Fictional Requester",
                "email": email, "password": password,
            }
            command({**registration, "authorize": False}, succeeds=False)
            assert command({**registration, "authorize": True})["status"] == "confirmation_required"
            command({"action": "login", "email": email, "password": password}, succeeds=False)
            confirmation = bridge_send({"control": "confirmation"})
            assert confirmation["intercepted"]
            assert command({
                "action": "confirm", "confirmation_url": confirmation["path"], "authorize": True,
            })["status"] == "authenticated"
            assert command({"action": "logout"})["status"] == "signed_out"
            command(
                {"action": "login", "email": email, "password": "wrong-fictional-password"},
                succeeds=False,
            )
            assert command({"action": "login", "email": email, "password": password})[
                "status"
            ] == "authenticated"
            request = {
                "action": "preview_request", "authority": authority, "title": title,
                "body": "Dear Records Office,\n\nPlease provide the fictional records for 2025."
                "\n\nYours faithfully,\nFictional Requester",
            }
            assert command(request)["status"] == "preview_ready"
            command({"action": "commit", "authorize": False}, succeeds=False)
            sent = command({"action": "commit", "authorize": True})
            assert sent["status"] == "source_reported_sent"
            slug = sent["request_slug"]
            command(request, succeeds=False)
            incoming_id = bridge_send({"control": "inject_response"})["incoming_id"]
            read = command({"action": "read", "request_slug": slug})
            assert "Fictional authority response" in str(read["correspondence"])
            assert len(read["attachments"]) == 1
            assert read["attachments"][0]["incoming_id"] == incoming_id
            saved = command({
                "action": "download", "index": 0,
                "output": os.environ["FYI_REQUESTER_FIXTURE_OUTPUT"],
            })
            assert saved["bytes"] == len(ATTACHMENT)
            assert saved["sha256"] == hashlib.sha256(ATTACHMENT).hexdigest()
            followup = {
                "action": "preview_followup", "request_slug": slug, "incoming_id": incoming_id,
                "body": "Thank you for the fictional response. "
                "Please clarify the remaining records.",
            }
            assert command(followup)["status"] == "preview_ready"
            assert command({"action": "commit", "authorize": True})[
                "status"
            ] == "source_reported_sent"
            assert command(followup)["status"] == "preview_ready"
            command({"action": "commit", "authorize": True}, succeeds=False)
            failed_followup = {
                **followup, "body": "Please clarify the fictional delivery failure.",
            }
            assert command(failed_followup)["status"] == "preview_ready"
            bridge_send({"control": "fail_next_delivery"})
            assert command({"action": "commit", "authorize": True})[
                "status"
            ] == "delivery_unconfirmed"
            assert command({"action": "logout"})["status"] == "signed_out"
            command({"action": "read", "request_slug": slug}, succeeds=False)
            report = bridge_send({"control": "report"})
            assert report["confirmed"]
            assert report["test_mail"]
            assert report["csrf_enabled"]
            assert report["request_count"] == 1
            assert report["outgoing_count"] == 3
            assert report["outgoing_statuses"] == ["sent", "sent", "failed"]
            assert report["incoming_count"] == 1
            assert report["authority_mail_count"] == 2
            assert report["attachment_sha256"] == [hashlib.sha256(ATTACHMENT).hexdigest()]
            cli.stdin.close()
            assert cli.wait(timeout=10) == 0
            bridge.stdin.close()
            assert bridge.wait(timeout=10) == 0
            replay = subprocess.run(  # noqa: S603 - same fixture binary and private journal
                cli_args,
                cwd=ROOT,
                input=json.dumps({
                    "action": "confirm",
                    "confirmation_url": confirmation["path"],
                    "authorize": True,
                }) + "\n",
                capture_output=True,
                text=True,
                timeout=10,
                check=False,
            )
            assert replay.returncode == 0
            lines = replay.stdout.splitlines()
            assert len(lines) == 1, "confirmation replay reached the upstream transport"
            assert json.loads(lines[0]) == {
                "ok": False, "error": "this action was already attempted in the requester journal",
            }
        finally:
            for process in (cli, bridge):
                if process.poll() is None:
                    process.terminate()
                    process.wait(timeout=10)


if __name__ == "__main__":
    assert sys.argv[1:] == ["--child"]
    exercise()
