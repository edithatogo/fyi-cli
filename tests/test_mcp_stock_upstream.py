"""Opt-in stock application proof: SDK and Rails communicate only over pipes."""

from __future__ import annotations

import hashlib
import json
import os
import socket
import stat
import subprocess
import sys
from datetime import timedelta
from pathlib import Path

import anyio
import pytest
from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client

UPSTREAM_REV = "3966415f0b2a9f445fa3bb25c06eaeb75ded6609"
COMMONLIB_REV = "20aef7e0d18bec2b16709b5040f561d7acbc74b6"
ATTACHMENT = b"Fictional attachment contents\n"


def isolated_upstream(
    tmp_path: Path,
    *,
    revisions: tuple[str, str] = (UPSTREAM_REV, COMMONLIB_REV),
    database: str = "alaveteli_stock_fixture",
) -> tuple[Path, dict[str, str]]:
    """Check the pinned private setup and build the restricted child environment."""
    assert sys.platform == "darwin", "this runner requires macOS sandbox-exec"
    app = Path(os.environ["FYI_MCP_STOCK_UPSTREAM_ROOT"]).resolve(strict=True)
    for repository, expected in zip((app, app / "commonlib"), revisions, strict=True):
        revision = subprocess.run(
            ["/usr/bin/git", "rev-parse", "HEAD"],
            cwd=repository,
            capture_output=True,
            text=True,
            check=True,
        ).stdout.strip()
        assert revision == expected
        changed = subprocess.run(
            [
                "/usr/bin/git",
                "-c",
                "core.fsmonitor=false",
                "status",
                "--porcelain",
                "--untracked-files=no",
            ],
            cwd=repository,
            capture_output=True,
            text=True,
            check=True,
        ).stdout
        assert not changed, "tracked upstream source differs from the pinned revision"

    socket_dir = Path(os.environ["FYI_MCP_STOCK_PG_SOCKET"]).resolve(strict=True)
    port = int(os.environ["FYI_MCP_STOCK_PG_PORT"])
    pg_socket = socket_dir / f".s.PGSQL.{port}"
    redis_socket = Path(os.environ["FYI_MCP_STOCK_REDIS_SOCKET"]).resolve(strict=True)
    assert pg_socket.exists()
    assert redis_socket.exists()
    assert redis_socket.parent == socket_dir
    assert socket_dir.stat().st_uid == os.getuid()
    assert stat.S_IMODE(socket_dir.stat().st_mode) == 0o700
    assert os.environ["FYI_MCP_STOCK_DATABASE"] == database
    assert os.environ["REDIS_URL"] == f"unix://{redis_socket}"
    profile = tmp_path / "offline.sb"
    rules = ["(version 1)", "(allow default)", "(deny network*)"]
    for path in (pg_socket, redis_socket):
        for operation, side in [("bind", "local"), ("outbound", "remote"), ("inbound", "local")]:
            quoted_path = json.dumps(str(path))
            rule = f"(allow network-{operation} ({side} unix-socket "
            rules.append(f"{rule}(path-literal {quoted_path})))")
    profile.write_text("\n".join(rules) + "\n", encoding="utf-8")

    names = [
        "HOME",
        "PATH",
        "TMPDIR",
        "BUNDLE_PATH",
        "BUNDLE_USER_HOME",
        "BUNDLE_FROZEN",
        "BUNDLE_WITHOUT",
        "RAILS_ENV",
        "ALAVETELI_DOMAIN",
        "REDIS_URL",
        "FYI_MCP_STOCK_BUNDLE",
        "FYI_MCP_STOCK_UPSTREAM_ROOT",
        "FYI_MCP_STOCK_PG_SOCKET",
        "FYI_MCP_STOCK_PG_PORT",
        "FYI_MCP_STOCK_DATABASE",
        "FYI_MCP_STOCK_REDIS_SOCKET",
        "FYI_MCP_STOCK_PSQL",
        "FYI_MCP_STOCK_REDIS_CLI",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_NOSYSTEM",
    ]
    env = {name: os.environ[name] for name in names if name in os.environ}
    return profile, env


@pytest.mark.skipif(
    not os.environ.get("FYI_MCP_STOCK_UPSTREAM_ROOT"),
    reason="requires a separately provisioned pinned Alaveteli test database and runtime",
)
def test_stock_application_through_official_sdk(tmp_path: Path) -> None:
    """The sandbox is established by this test, before the app or SDK starts."""
    stock_sdk_binary = Path(os.environ["FYI_MCP_STOCK_SDK_BINARY"]).resolve(strict=True)
    profile, env = isolated_upstream(tmp_path)
    env.update(
        FYI_MCP_STOCK_SDK_BINARY=str(stock_sdk_binary),
        FYI_MCP_STOCK_TEST_ROOT=str(tmp_path),
    )
    result = subprocess.run(  # noqa: S603 - exact sandbox and current interpreter, no shell
        ["/usr/bin/sandbox-exec", "-f", str(profile), sys.executable, __file__, "--upstream-child"],
        env=env,
        capture_output=True,
        text=True,
        timeout=300,
        check=False,
    )
    assert result.returncode == 0, (result.stdout + result.stderr)[-12000:]


def verify_isolation() -> None:
    """Check the sandbox and that the two backing servers expose no TCP ports."""
    for family, address in [(socket.AF_INET, ("127.0.0.1", 0)), (socket.AF_INET6, ("::1", 0))]:
        for kind in (socket.SOCK_STREAM, socket.SOCK_DGRAM):
            try:
                with socket.socket(family, kind) as sock:
                    sock.bind(address)
            except PermissionError:
                pass
            else:
                message = "sandbox permitted an IP socket bind"
                raise AssertionError(message)
    psql = subprocess.run(  # noqa: S603 - explicit binary and fixed query
        [
            os.environ["FYI_MCP_STOCK_PSQL"],
            "-h",
            os.environ["FYI_MCP_STOCK_PG_SOCKET"],
            "-p",
            os.environ["FYI_MCP_STOCK_PG_PORT"],
            "-U",
            "fixture",
            "-d",
            os.environ["FYI_MCP_STOCK_DATABASE"],
            "-Atc",
            "show listen_addresses",
        ],
        capture_output=True,
        text=True,
        check=True,
    )
    assert not psql.stdout.strip()
    redis = subprocess.run(  # noqa: S603 - explicit binary and fixed query
        [
            os.environ["FYI_MCP_STOCK_REDIS_CLI"],
            "-s",
            os.environ["FYI_MCP_STOCK_REDIS_SOCKET"],
            "CONFIG",
            "GET",
            "port",
        ],
        capture_output=True,
        text=True,
        check=True,
    )
    assert redis.stdout.splitlines() == ["port", "0"]


async def exercise_upstream() -> None:
    verify_isolation()
    root = Path(os.environ["FYI_MCP_STOCK_TEST_ROOT"])
    (root / "report.txt").write_bytes(ATTACHMENT)
    server = StdioServerParameters(
        command=os.environ["FYI_MCP_STOCK_SDK_BINARY"],
        cwd=root,
        env={**os.environ, "FYI_MCP_STOCK_FIXTURE_ROOT": str(root)},
    )
    request_id = 0
    with anyio.fail_after(240), (root / "mcp-stderr.log").open("w", encoding="utf-8") as log:
        async with (
            stdio_client(server, errlog=log) as streams,
            ClientSession(*streams, read_timeout_seconds=timedelta(seconds=120)) as session,
        ):
            await session.initialize()
            names = {tool.name for tool in (await session.list_tools()).tools}
            assert {
                "remote_get_request",
                "remote_create_request",
                "remote_add_correspondence",
                "remote_update_state",
            } <= names

            async def write(tool: str, payload: dict, key: str, *, replay: bool = False) -> dict:
                prepared = await session.call_tool(
                    tool,
                    {
                        **payload,
                        "instance_id": "synthetic",
                        "phase": "prepare",
                        "idempotency_key": key,
                    },
                )
                assert not prepared.isError, prepared.model_dump_json()
                committed = await session.call_tool(
                    tool,
                    {
                        "instance_id": "synthetic",
                        "phase": "commit",
                        "idempotency_key": key,
                        "confirmation_token": prepared.structuredContent["confirmation_token"],
                    },
                )
                assert not committed.isError, committed.model_dump_json()
                if replay:
                    repeated = await session.call_tool(
                        tool,
                        {
                            "instance_id": "synthetic",
                            "phase": "commit",
                            "idempotency_key": key,
                            "confirmation_token": prepared.structuredContent["confirmation_token"],
                        },
                    )
                    assert repeated.isError
                return committed.structuredContent

            created = await write(
                "remote_create_request",
                {
                    "title": "Fictional records",
                    "body": "Please provide the fictional records for 2025.",
                    "external_user_name": "Fictional requester",
                    "external_url": "https://source.invalid/external",
                },
                "create",
                replay=True,
            )
            request_id = created["request"]["id"]
            assert request_id > 0
            read = await session.call_tool(
                "remote_get_request",
                {"instance_id": "synthetic", "request_id": request_id},
            )
            assert not read.isError, read.model_dump_json()
            assert (
                read.structuredContent["request"]["body"]
                == "Please provide the fictional records for 2025."
            )
            base = {"request_id": request_id, "sent_at": "2026-01-01T12:00:00Z"}
            await write(
                "remote_add_correspondence",
                {**base, "direction": "response", "body": "Fictional first response."},
                "response",
            )
            await write(
                "remote_add_correspondence",
                {**base, "direction": "request", "body": "Fictional follow-up."},
                "followup",
            )
            attachment_payload = {
                **base,
                "direction": "response",
                "body": "Fictional response with attachment.",
                "attachments": ["report.txt"],
            }
            prepared_attachment = await session.call_tool(
                "remote_add_correspondence",
                {**attachment_payload, "instance_id": "synthetic", "phase": "prepare",
                 "idempotency_key": "changed-attachment"},
            )
            assert not prepared_attachment.isError
            assert prepared_attachment.structuredContent["attachment_digests"] == [
                {"bytes": len(ATTACHMENT), "sha256": hashlib.sha256(ATTACHMENT).hexdigest()},
            ]
            (root / "report.txt").write_bytes(b"Changed fictional attachment")
            denied_attachment = await session.call_tool(
                "remote_add_correspondence",
                {"instance_id": "synthetic", "phase": "commit",
                 "idempotency_key": "changed-attachment",
                 "confirmation_token": prepared_attachment.structuredContent["confirmation_token"]},
            )
            assert denied_attachment.isError
            (root / "report.txt").write_bytes(ATTACHMENT)
            await write(
                "remote_add_correspondence",
                attachment_payload,
                "attachment",
            )
            read = await session.call_tool(
                "remote_get_request",
                {"instance_id": "synthetic", "request_id": request_id},
            )
            assert not read.isError, read.model_dump_json()
            state = read.structuredContent["request"]["status"]
            assert state == "waiting_classification"
            stale = await session.call_tool(
                "remote_update_state",
                {
                    "instance_id": "synthetic",
                    "phase": "prepare",
                    "idempotency_key": "stale",
                    "request_id": request_id,
                    "expected_current_state": "waiting_response",
                    "state": "successful",
                },
            )
            assert stale.isError
            rejected = await session.call_tool(
                "remote_add_correspondence",
                {
                    **base, "instance_id": "synthetic", "phase": "prepare",
                    "idempotency_key": "state-in-response", "direction": "response",
                    "body": "Fictional response", "state": "successful",
                },
            )
            assert rejected.isError
            read_after = await session.call_tool(
                "remote_get_request", {"instance_id": "synthetic", "request_id": request_id},
            )
            assert not read_after.isError
            assert read_after.structuredContent["request"]["status"] == state

    report = json.loads((root / "upstream-report.json").read_text(encoding="utf-8"))
    assert report["rails_environment"] == "test"
    assert report["mail_delivery_method"] == "test"
    assert report["mail_probe_intercepted"] is True
    assert report["mail_deliveries_during_import"] == 0
    assert report["request_count"] == 1
    assert report["request_id"] == request_id
    assert report["title"] == "Fictional records"
    assert report["status"] == "waiting_classification"
    assert report["requests"].count({"method": "POST", "path": "/api/v2/request.json"}) == 1
    assert report["requests"].count(
        {"method": "POST", "path": f"/api/v2/request/{request_id}.json"},
    ) == 3
    assert (
        report["requests"].count(
            {"method": "POST", "path": f"/api/v2/request/{request_id}/update.json"},
        )
        == 0
    )
    assert (
        report["requests"].count(
            {"method": "GET", "path": f"/api/v2/request/{request_id}.json"},
        )
        == 3
    )
    assert report["outgoing_bodies"] == [
        "Please provide the fictional records for 2025.",
        "Fictional follow-up.",
    ]
    assert len(report["incoming_bodies"]) == 2
    assert "Fictional first response." in report["incoming_bodies"][0]
    assert "Fictional response with attachment." in report["incoming_bodies"][1]
    assert {"sent", "followup_sent", "response"} <= set(report["events"])
    assert "status_update" not in report["events"]
    assert report["attachments"] == [
        {"filename": "report.txt", "sha256": hashlib.sha256(ATTACHMENT).hexdigest()},
    ]
    (root / "write-safety-summary.json").write_text(json.dumps({
        "upstream_revision": UPSTREAM_REV,
        "changed_attachment_rejected": True,
        "source_correspondence_posts": 3,
        "source_explicit_state_posts": 0,
        "state_update_and_correspondence_state_rejected": True,
        "source_state_after_rejection": report["status"],
        "stored_attachment_sha256": report["attachments"][0]["sha256"],
        "mail_deliveries_during_import": report["mail_deliveries_during_import"],
    }, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    assert sys.argv[1:] == ["--upstream-child"]
    anyio.run(exercise_upstream)
