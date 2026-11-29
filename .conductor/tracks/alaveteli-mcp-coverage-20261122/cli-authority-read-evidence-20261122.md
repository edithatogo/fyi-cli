# Isolated CLI authority read and receipt — 2026-11-22

Implementation checkpoint: `910e9c3`. The prior stock integration created
fictional request `9` in the disposable application at Alaveteli revision
`3966415f0b2a9f445fa3bb25c06eaeb75ded6609`; its `commonlib` revision was
`20aef7e0d18bec2b16709b5040f561d7acbc74b6`. Both tracked source trees were
verified unchanged. The exchange made one GET and no source write requests.

The separately built `stock-cli-upstream` example runs the actual
`fetch-request-page --authority-api` parser and dispatcher and the existing
`RequestEvidenceClient`, replacing only the source transport with a pipe to
the pinned Rails Rack application. The fixture accepts only the synthetic
source and placeholder key. It forwards the actual application's response
headers and body; the saved raw response was byte-for-byte equal to that body.
The ordinary `fyi-cli verify-acquisition-receipt` executable verified the
saved raw file, canonical result and receipt together. The test independently
recomputed all digests and checked the CLI's displayed result against the
saved projection.

| Saved evidence | Bytes | SHA-256 |
| --- | ---: | --- |
| Original response | 371 | `d51cf76314a10ea3d521681104deced938b233de46022f3fc8b54a8b613bce97` |
| Canonical result | 253 | `5e9023ea0c6728c58165d7b2e73f55ddfa20af17ec2aaddd52a4b8cc24c66660` |
| Saved receipt file | 1,075 | `8c462edb14f52b555b0c6c586ab938224cfd4c06f90c1d17b6eecbccbfd74df2` |

The receipt's own `receipt_sha256`, calculated over its canonical content
without that field, is
`c955f963ae0f0964d1269110a14bacf4cb2d151675176bf1cbadb71f6f69eb58`.
This is distinct from the hash of the saved receipt file. The
[sanitized qualification report](cli-authority-read-report-20261122.json)
includes the exact test and verifier binary hashes; its own SHA-256 is
`104565fb80282526280dbd047726c6af1ece22e3cb261283eb5e61d23f834c11`.
The three original evidence files remain in the ignored, private local
`outputs/alaveteli-cli-read-receipt-final-01a20140/` directory; they are not
committed. Its directory mode is `0700` and the evidence files are `0600`.

Independently modified response, result and receipt copies each failed the
ordinary CLI verifier. The test checked that the response, result and receipt
contained neither the placeholder authority key nor its encoded form, and
that the receipt source query was redacted. A non-fixture key was rejected
before output or evidence publication.

## Isolation and checks

The application, CLI and verifier ran under the existing macOS sandbox that
denies TCP/UDP, including loopback, and permits only the private PostgreSQL
and Redis Unix sockets. The runner checked the socket restrictions, database
identity, PostgreSQL's empty `listen_addresses`, Redis port `0`, Rails test
mode and test mail delivery. Setup downloads preceded the test. The runtime
was repo-local Python `3.15.2`, Rust/Cargo `1.100.0`, Ruby `3.4.13`,
PostgreSQL `14.25` and Redis `8.10.3`.

- `pytest -q tests/test_cli_stock_upstream_receipt.py`: **1 passed**, including
  the exact-byte, independent-digest, ordinary CLI verification and three
  tamper-rejection checks.
- `pytest -q tests/test_mcp_stock_upstream.py`: **1 passed** after the shared
  isolation and Rack bridge changes.
- `cargo test --locked --offline -p fyi-core --lib
  sync::request_evidence::tests`: **15 passed**.
- `cargo test --locked --offline -p fyi-cli --test
  fetch_receipt_preflight_tests --test receipt_wire_tests`: **15 passed**.
- `cargo clippy --locked --offline -p fyi-cli --all-targets --features
  sdk-regression-fixture -- -D warnings`, Rust formatting, Ruff and the
  API-inventory/Conductor tests (**19 passed**) passed.

These are focused local results. This IPC acquisition does not qualify the
ordinary binary's network HTTP/TLS transport, a deployed instance or the
requester account/session journey. The MCP read still returns provenance and
does not publish an acquisition receipt. Archive cutover remains disabled;
the formal phase checkpoint and other source/archive acceptance gates stay open.
