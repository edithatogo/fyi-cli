# Stock MCP SDK and isolated upstream evidence — 2026-11-22

## What ran

- Official Python MCP SDK `1.30.0` over stdio to the separately built Rust
  `stock-sdk-fixture` example, using the actual MCP dispatch, stock profile,
  write gate, durable journal and bounded source client.
- Five stock fixture cases: request read, create, JSON correspondence,
  multipart correspondence and state preflight/update. Each write used
  prepare/commit and checked consumed-token rejection and cached replay.
- A second SDK scenario routed the same client through JSON-lines pipes into
  the actual Rails Rack application at Alaveteli commit
  `3966415f0b2a9f445fa3bb25c06eaeb75ded6609`, with `commonlib` at
  `20aef7e0d18bec2b16709b5040f561d7acbc74b6`. Both tracked checkouts were
  unchanged. PostgreSQL and Redis were private test processes on Unix sockets.

The Rack scenario created one fictional external authority-import request,
read it, imported a response and follow-up, imported another response with an
attachment, rejected a stale state comparison, and updated the actual state
from `waiting_classification` to `successful`. Replaying the create
confirmation was rejected. The application recorded one create POST and one
state-update POST, four request reads, and the expected sent, response,
follow-up and status-update events. It stored the exact fictional attachment;
its SHA-256 was
`5a2853511205ae236d5a5b9d3b16e3e980ef825c82bc20dba0f16d97fb20daba`.
The independent [application report](mcp-stock-upstream-report-20261122.json)
contains only fictional data and has SHA-256
`45e943e277eac30240e23c02b3039955933223269225c3bb6c3703b57e7d5280`.

The import itself delivered **zero** emails. A separate fictional
`ActionMailer` probe was retained by the test delivery adapter in memory. This
confirms mail interception, not an authenticated requester submission or mail
delivery from that workflow.

## Isolation and runtime

The test's `sandbox-exec` profile denied all network operations except the
two specified Unix socket paths. Within it, IPv4/IPv6 TCP and UDP bind probes
were denied; PostgreSQL reported empty `listen_addresses` and Redis reported
port `0`. Rails reported the `test` environment and ActionMailer `test`
delivery. No live source, real account or real mailbox was used. The setup
downloads occurred before this network-denied test, not during it.

Runtime: macOS arm64, Rust/Cargo `1.100.0`, repo-local Python `3.15.2`, Ruby
`3.4.13`, Bundler `2.7.2`, PostgreSQL `14.25` and Redis `8.10.3`. The pinned
`Gemfile.lock` was retained. The private Ruby build was static, so the locked
Xapian native extension was relinked against the running Ruby's dynamically
resolved symbols; its original static link embedded a second Ruby and could not
load. The same locked Xapian source and upstream application source were used.
The resulting binding was loaded successfully before the passing run. This is
one local runtime qualification, not proof for every Ruby/OS combination.

## Executed checks

- `pytest -q tests/test_mcp_stock_sdk.py`: **5 passed** under a sandbox denying
  all network operations.
- `pytest -q tests/test_mcp_stock_upstream.py`: **1 passed** with the runner's
  two-socket-only sandbox and explicitly configured disposable application.
- `cargo test --locked --offline -p fyi-mcp --bin fyi-mcp --features
  sdk-regression-fixture stock_contract_tests`: **7 passed** with all network
  denied.
- `cargo test --locked --offline -p fyi-core
  stock_comparison_accepts_calculated_states_without_expanding_write_targets`:
  **1 passed** with all network denied.
- `cargo clippy --locked --offline -p fyi-mcp --all-targets --features
  sdk-regression-fixture -- -D warnings`, `cargo fmt --all -- --check`, Ruff
  on the two SDK tests, and `scripts/verify_frontier_conductor.py`: passed.
- The regenerated API inventory and Conductor contract tests passed: **19
  passed**. A first run exposed a local chat identifier in the tracked
  handoff; it was removed from the public file and retained in the ignored
  private coordination record before the passing rerun.

The reusable setup inputs and commands are in the
[harness guide](../../../docs/mcp-upstream-harness.md#stock-sdk-and-pinned-application--2026-11-22).
An earlier real-app run exposed that a normal calculated current status,
`waiting_classification`, was rejected by the preflight validator. The source
now accepts pinned stock calculated statuses for comparison while retaining the
existing four-state write allowlist; the failing real-app case passes.

These are focused results, not a whole-phase coverage report or formal manual
acceptance. The phase checkpoint remains open.

## Remaining scope

This is an authority-key import API, not the requester account/session API.
Signup, confirmation, login, logout, authenticated requester submissions and
follow-ups, and their mail behavior remain to be implemented and verified.
An actual CLI-to-upstream acquisition/receipt handoff, archive shadow parity
and the other cutover gates remain open. The test uses IPC in place of network
HTTP, so it does not establish deployed TLS or routing behavior. Stock state
preflight is not an atomic compare-and-set, and attachment bytes can change
between prepare and commit. Archive cutover remains disabled.
