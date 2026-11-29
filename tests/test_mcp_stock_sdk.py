"""Official SDK over stdio to the stock MCP profile, with no network."""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
from datetime import timedelta
from pathlib import Path

import anyio
import pytest
from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/remote_mcp/upstream-stock-v1.json"


@pytest.fixture(scope="session")
def stock_sdk_binary() -> Path:
    selected = os.environ.get("FYI_MCP_STOCK_SDK_BINARY")
    if selected:
        binary = Path(selected).resolve()
        assert binary.is_file()
        return binary
    cargo = shutil.which("cargo")
    assert cargo is not None
    result = subprocess.run(  # noqa: S603 - fixed Cargo arguments and no shell
        [
            cargo,
            "build",
            "--locked",
            "--offline",
            "--package",
            "fyi-mcp",
            "--example",
            "stock-sdk-fixture",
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
    assert result.returncode == 0, result.stderr[-8000:]
    artifacts = [json.loads(line) for line in result.stdout.splitlines()]
    paths = [
        item["executable"]
        for item in artifacts
        if item.get("target", {}).get("name") == "stock-sdk-fixture" and item.get("executable")
    ]
    assert paths
    return Path(paths[-1]).resolve()


def fixture_case(case_id: str) -> dict:
    fixture = json.loads(FIXTURE.read_text(encoding="utf-8"))
    return next(case for case in fixture["cases"] if case["id"] == case_id)


@pytest.mark.parametrize(
    "case_id",
    [
        "request_complete",
        "create",
        "correspondence_json",
        "correspondence_multipart",
        "state_preflight",
    ],
)
def test_stock_fixture_through_official_sdk(
    stock_sdk_binary: Path,
    tmp_path: Path,
    case_id: str,
) -> None:
    case = fixture_case(case_id)
    (tmp_path / "report.txt").write_text("Synthetic attachment", encoding="utf-8")

    async def scenario() -> None:
        server = StdioServerParameters(
            command=str(stock_sdk_binary),
            cwd=tmp_path,
            env={
                "FYI_MCP_STOCK_FIXTURE_CASE": case_id,
                "FYI_MCP_STOCK_FIXTURE_ROOT": str(tmp_path),
            },
        )
        with anyio.fail_after(30), (tmp_path / "mcp-stderr.txt").open("w", encoding="utf-8") as log:
            async with (
                stdio_client(server, errlog=log) as streams,
                ClientSession(*streams, read_timeout_seconds=timedelta(seconds=10)) as session,
            ):
                await session.initialize()
                tools = await session.list_tools()
                assert {
                    "remote_get_request",
                    "remote_create_request",
                    "remote_add_correspondence",
                    "remote_update_state",
                } <= {item.name for item in tools.tools}
                if case_id == "request_complete":
                    result = await session.call_tool(
                        "remote_get_request",
                        {"instance_id": "synthetic", "request_id": 7001, "include_receipt": True},
                    )
                    assert not result.isError
                    request = result.structuredContent["request"]
                    receipt = result.structuredContent["acquisition_receipt"]
                    assert request["body"] == "Synthetic request"
                    assert receipt["totals"]["requests"] == 1
                    canonical_request = json.dumps(
                        request, sort_keys=True, separators=(",", ":"), ensure_ascii=False,
                    ) + "\n"
                    digest = hashlib.sha256(canonical_request.encode()).hexdigest()
                    assert receipt["result"]["sha256"] == digest
                    return
                if case_id == "create":
                    tool = "remote_create_request"
                    args = json.loads(case["exchanges"][0]["request_parts"]["request_json"])
                    result_field = "request"
                elif case_id.startswith("correspondence"):
                    tool = "remote_add_correspondence"
                    args = json.loads(case["exchanges"][0]["request_parts"]["correspondence_json"])
                    args.update(request_id=7001)
                    if case_id == "correspondence_multipart":
                        args["attachments"] = ["report.txt"]
                    result_field = "correspondence"
                else:
                    tool = "remote_update_state"
                    args = {
                        "request_id": 7001,
                        "expected_current_state": "waiting_response",
                        "state": "successful",
                    }
                    result_field = "state"
                args.update(instance_id="synthetic", phase="prepare", idempotency_key="sdk-fixture")
                prepared = await session.call_tool(tool, args)
                if case_id == "state_preflight":
                    assert prepared.isError
                    return
                assert not prepared.isError
                if case_id == "correspondence_multipart":
                    content = b"Synthetic attachment"
                    assert prepared.structuredContent["attachment_digests"] == [
                        {"bytes": len(content), "sha256": hashlib.sha256(content).hexdigest()},
                    ]
                    (tmp_path / "report.txt").write_bytes(b"Changed attachment!")
                    denied = await session.call_tool(tool, {
                        "instance_id": "synthetic", "phase": "commit",
                        "idempotency_key": "sdk-fixture",
                        "confirmation_token": prepared.structuredContent["confirmation_token"],
                    })
                    assert denied.isError
                    (tmp_path / "report.txt").write_bytes(content)
                    args["idempotency_key"] = "sdk-fixture-unchanged"
                    prepared = await session.call_tool(tool, args)
                    assert not prepared.isError
                token = prepared.structuredContent["confirmation_token"]
                commit = {
                    "instance_id": "synthetic",
                    "phase": "commit",
                    "idempotency_key": args["idempotency_key"],
                    "confirmation_token": token,
                }
                result = await session.call_tool(tool, commit)
                assert not result.isError
                expected = {
                    "request": {"id": 7001, "url": "https://source.invalid/request/example"},
                    "correspondence": {"success": True},
                    "state": {"updated": True},
                }
                assert result.structuredContent[result_field] == expected[result_field]
                assert "<injected-at-runtime>" not in result.model_dump_json()
                replay = await session.call_tool(tool, commit)
                assert replay.isError
                cached = await session.call_tool(tool, args)
                assert cached.structuredContent["status"] == "already_committed"

    anyio.run(scenario)
