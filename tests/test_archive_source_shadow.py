"""Optional socket-free comparison with the archive's pinned legacy client."""

from __future__ import annotations

import gzip
import hashlib
import json
import os
import subprocess
import zipfile
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "conformance/archive/source-capture-fixture-v1.json"
LEGACY_PYTHON = os.environ.get("FYI_LEGACY_CAPTURE_PYTHON")
LEGACY_ROOT = os.environ.get("FYI_LEGACY_CAPTURE_ROOT")
RUST_FIXTURE = os.environ.get("FYI_RESOURCE_FIXTURE_BINARY")
RUST_VERIFIER = os.environ.get("FYI_SOURCE_VERIFY_BINARY")
pytestmark = pytest.mark.skipif(
    not all((LEGACY_PYTHON, LEGACY_ROOT, RUST_FIXTURE, RUST_VERIFIER)),
    reason="requires the pinned legacy client and explicit Rust fixture executables",
)

LEGACY = r"""
import gzip, hashlib, importlib.metadata, importlib.util, json, sys
from pathlib import Path
import httpx
from warcio.archiveiterator import ArchiveIterator
from fyi_system.archive_capture import capture_request

fixture = json.loads(Path(sys.argv[1]).read_text())
root = Path(sys.argv[2])
distribution = importlib.metadata.distribution('fyi-cli')
pin = json.loads(distribution.read_text('direct_url.json'))['vcs_info']['commit_id']
assert pin == 'bc789a845e8b4e8b53d007c658be8070cb17e70e'
calls = []
def respond(request):
    row = next(item for item in fixture['responses'] if item['path'] == request.url.path)
    body = row['body'].encode('utf-8')
    calls.append({'url': str(request.url), 'status': 200, 'bytes': len(body),
                  'sha256': hashlib.sha256(body).hexdigest()})
    return httpx.Response(
        200, headers={'content-type': row['content_type']}, content=body, request=request,
    )
summary = capture_request(
    request_ref=fixture['request_ref'], base_url=fixture['source'],
    data_dir=root/'data', dist_dir=root/'dist', transport=httpx.MockTransport(respond),
)
with gzip.open(summary['warc_path'], 'rb') as stream:
    bodies = [record.content_stream().read() for record in ArchiveIterator(stream)]
assert bodies == [item['body'].encode('utf-8') for item in fixture['responses']]
resources = [{key: item[key] for key in ('kind', 'url', 'content_type', 'size', 'sha256')}
             for item in summary['resources']]
has_receipts = importlib.util.find_spec('fyi_system.acquisition_receipts') is not None
print(json.dumps({
    'pin': pin, 'calls': calls, 'resources': resources,
    'receipt_module_present': has_receipts,
}, sort_keys=True))
"""


def _warc_body(path: Path) -> tuple[bytes, str]:
    with zipfile.ZipFile(path) as bundle:
        record = gzip.decompress(bundle.read("archive/data.warc.gz"))
    _, response = record.split(b"\r\n\r\n", 1)
    headers, payload = response.split(b"\r\n\r\n", 1)
    fields = {
        key.decode().lower(): value.decode().strip()
        for line in headers.split(b"\r\n")[1:]
        if b":" in line
        for key, value in [line.split(b":", 1)]
    }
    assert payload.endswith(b"\r\n\r\n")
    body = payload[:-4]
    assert int(fields["content-length"]) == len(body)
    return body, fields["content-type"]


def _run_legacy(root: Path) -> dict:
    assert LEGACY_PYTHON is not None
    assert LEGACY_ROOT is not None
    root.mkdir()
    legacy_env = {key: value for key, value in os.environ.items() if key != "PYTHONPATH"}
    legacy_run = subprocess.run(  # noqa: S603 - explicit pinned interpreter and local fixture
        [LEGACY_PYTHON, "-c", LEGACY, str(FIXTURE), str(root)],
        cwd=LEGACY_ROOT,
        env=legacy_env,
        capture_output=True,
        text=True,
        check=True,
        timeout=60,
    )
    return json.loads(legacy_run.stdout)


def _file_hashes(root: Path) -> dict[str, str]:
    return {
        str(path.relative_to(root)): hashlib.sha256(path.read_bytes()).hexdigest()
        for path in sorted(root.rglob("*"))
        if path.is_file()
    }


def test_legacy_and_rust_capture_resources_match_on_one_fictional_case(tmp_path: Path) -> None:
    assert LEGACY_PYTHON is not None
    assert LEGACY_ROOT is not None
    assert RUST_FIXTURE is not None
    assert RUST_VERIFIER is not None
    fixture = json.loads(FIXTURE.read_text(encoding="utf-8"))
    legacy_root = tmp_path / "legacy"
    legacy = _run_legacy(legacy_root)
    original_hashes = _file_hashes(legacy_root)
    assert original_hashes
    assert legacy["receipt_module_present"] is False
    kind_names = {"request-json": "json", "request-page": "html", "attachment": "attachment"}
    rust_calls = []
    rust_resources = []
    for index, item in enumerate(fixture["responses"]):
        output = tmp_path / f"rust-{index}"
        output.mkdir()
        paths = {
            name: output / name
            for name in (
                "response.raw",
                "result.json",
                "receipt.json",
                "capture.wacz",
                "archive-link.json",
            )
        }
        command = [
            RUST_FIXTURE,
            "fetch-source-resource",
            item["path"],
            "--kind",
            item["kind"],
            "--base-url",
            fixture["source"],
            "--raw-file",
            str(paths["response.raw"]),
            "--result-file",
            str(paths["result.json"]),
            "--receipt",
            str(paths["receipt.json"]),
            "--wacz",
            str(paths["capture.wacz"]),
            "--archive-link",
            str(paths["archive-link.json"]),
        ]
        subprocess.run(command, capture_output=True, text=True, check=True, timeout=30)  # noqa: S603
        subprocess.run(  # noqa: S603 - explicit Rust verifier and local evidence
            [
                RUST_VERIFIER,
                "verify-acquisition-receipt",
                str(paths["receipt.json"]),
                "--raw-file",
                str(paths["response.raw"]),
                "--result-file",
                str(paths["result.json"]),
                "--wacz",
                str(paths["capture.wacz"]),
                "--archive-link",
                str(paths["archive-link.json"]),
            ],
            capture_output=True,
            text=True,
            check=True,
            timeout=30,
        )
        raw = paths["response.raw"].read_bytes()
        body, content_type = _warc_body(paths["capture.wacz"])
        assert body == raw == item["body"].encode("utf-8")
        receipt = json.loads(paths["receipt.json"].read_bytes())
        response = receipt["responses"][0]
        rust_calls.append({key: response[key] for key in ("url", "status", "bytes", "sha256")})
        rust_resources.append(
            {
                "kind": kind_names[item["kind"]],
                "url": response["url"],
                "content_type": content_type,
                "size": len(raw),
                "sha256": hashlib.sha256(raw).hexdigest(),
            },
        )
    assert rust_calls == legacy["calls"]
    assert rust_resources == legacy["resources"]
    # This demonstrates offline fallback only, not a production switch rollback.
    assert _run_legacy(tmp_path / "legacy-fallback") == legacy
    assert _file_hashes(legacy_root) == original_hashes
    summary = {
        "legacy_pin": legacy["pin"],
        "resource_count": len(rust_resources),
        "source_response_parity": True,
        "legacy_receipt_module_present": False,
        "rust_receipts_verified": len(rust_calls),
        "legacy_offline_fallback_repeated": True,
        "original_legacy_files_unchanged": True,
        "resources": rust_resources,
    }
    (tmp_path / "parity-summary.json").write_text(
        json.dumps(summary, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )
