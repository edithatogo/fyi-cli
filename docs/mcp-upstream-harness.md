# Actual MCP-to-source offline contracts

The earlier provider harness uses a synthetic server whose write paths and
response shapes differ from stock Alaveteli. The stock profile has a separate
SDK fixture and an isolated, pinned upstream application test described below.
See the [coverage contract](api-contract-inventory.md) for their scope.

## Stock SDK and pinned application

`tests/test_mcp_stock_sdk.py` drives the real MCP handlers through the official
Python SDK and the five stock fixture cases. The separately invoked
`tests/test_mcp_stock_upstream.py` uses the same handlers and stock source
client, but replaces the fixture responses with the pinned Alaveteli Rails
application's actual Rack entrypoint over process pipes. It checks a fictional
authority import, read, response, follow-up, multipart attachment, changed-file
rejection, stock state-change denial and confirmation replay denial. The Rails
database is independently checked for the request, events, response bodies and
attachment digest. The API import produces no outgoing mail; a separate
fictional ActionMailer probe verifies that delivery is intercepted in memory.

The test creates a macOS sandbox that denies TCP and UDP, including loopback,
while permitting only the explicitly named private PostgreSQL and Redis Unix
sockets. It checks the upstream and commonlib revisions and unchanged tracked
source, socket restrictions, PostgreSQL `listen_addresses`, Redis port and
Rails test mail delivery. It has no hosted services or live accounts. The
transport replaces HTTP with IPC, so the test is not evidence for DNS, TLS,
real network deployment, authentication sessions or requester-side forms.
The stock source cannot enforce atomic compare-and-set; explicit state changes
are disabled before source I/O.

The opt-in test requires a separately provisioned disposable test database and
the pinned source and Ruby bundle. Set `FYI_MCP_STOCK_UPSTREAM_ROOT`,
`FYI_MCP_STOCK_BUNDLE`, `BUNDLE_PATH`, `FYI_MCP_STOCK_SDK_BINARY`,
`FYI_MCP_STOCK_PG_SOCKET`, `FYI_MCP_STOCK_PG_PORT`,
`FYI_MCP_STOCK_DATABASE`, `FYI_MCP_STOCK_REDIS_SOCKET`,
`FYI_MCP_STOCK_PSQL` and `FYI_MCP_STOCK_REDIS_CLI`; set `RAILS_ENV=test`,
`ALAVETELI_DOMAIN=source.invalid`, `BUNDLE_FROZEN=true`,
`BUNDLE_WITHOUT=development` and `REDIS_URL` to that private Unix socket.
The database configuration must point to the specified Unix socket and the
disposable database. Without the upstream configuration the integration case
is skipped; explicit setup errors fail. Run with the repo-local Python 3.15
environment containing the project's locked MCP SDK:

```sh
cargo build --locked --offline -p fyi-mcp --example stock-sdk-fixture --features sdk-regression-fixture
.venv/bin/python -m pytest -q tests/test_mcp_stock_sdk.py
.venv/bin/python -m pytest -q tests/test_mcp_stock_upstream.py
```

The exact executed environment, native-build accommodation and results are in
the [earlier Conductor evidence](../.conductor/tracks/alaveteli-mcp-coverage-20261122/mcp-stock-sdk-upstream-evidence-20261122.md)
and the [current write-safety evidence](../.conductor/tracks/alaveteli-mcp-coverage-20261122/write-safety-evidence-20261123.md).

## CLI authority read and receipt — 2026-11-22

`tests/test_cli_stock_upstream_receipt.py` reuses the isolated application and
reads an existing fictional request through the actual `fetch-request-page`
command dispatcher. A separately built example injects only a pipe transport;
the normal CLI entrypoint never selects it. The test requires the fictional
source and fixture key, forwards the application's response bytes and relevant
headers, and compares the saved raw file byte for byte with that response.
The ordinary CLI `verify-acquisition-receipt` command verifies the saved raw,
canonical result and receipt. Independent digest checks and tampering of each
of the three files provide additional checks. The test also rejects a
non-fixture key before producing output or evidence.

Use the same isolated setup variables as the stock SDK test above. Set
`FYI_CLI_STOCK_REQUEST_ID` to an existing fictional request belonging to the
fixture authority. Optionally set `FYI_CLI_STOCK_EVIDENCE_ROOT` to a new path
under a private existing directory to retain the output; the runner creates it
with mode `0700` and does not overwrite an existing directory. Without that
variable, pytest uses its temporary directory. The runner builds both the
example and ordinary verifier offline under a network-denying sandbox:

```sh
.venv/bin/python -m pytest -q tests/test_cli_stock_upstream_receipt.py
```

This proves a CLI acquisition receipt for one isolated authority read. The
separate MCP stock SDK fixture verifies the optional receipt returned by
`remote_get_request`. Deployed HTTP and TLS behavior remain unqualified.

## Stock authority handler fixture — 2026-11-22

The separate `upstream-stock-v1.json` fixture follows the pinned controller at
`3966415f0b2a9f445fa3bb25c06eaeb75ded6609`. The opt-in stock profile is
exercised through the actual Rust MCP JSON-RPC handler and guarded source
client using an in-process transport with networking denied. The five cases
cover request read, create, correspondence with and without an attachment, and
a rejected state update. Permitted writes exercise prepare, commit, consumed-token
rejection and cached replay; the fixture checks routes, keys, forms, attachment
bytes and result shapes. Additional tests cover missing keys, changed files,
symlinks, source errors and redirects. Explicit state in correspondence is rejected.

That earlier run was a handler-level contract against synthetic responses. It
did not run the pinned upstream application or the official SDK against the new
profile, and did not establish requester-account behavior or deployed compatibility.
The [operator guide](remote-mcp-security.md) describes current selection,
credentials and retained safeguards; the earlier run predated the fail-closed
stock state restriction.

```sh
cargo test --locked --offline -p fyi-mcp --features sdk-regression-fixture stock_contract_tests
```

## Current read coverage — 2026-11-17

The #170 increment uses `upstream-v2.json` and the current tools-v2/v3 schema
fixtures. Actual production-binary SDK scenarios now assert typed read errors,
retrieval/cache/correlation metadata, conditional 304 revalidation, malformed
feeds, one-GET RSS/Atom planning, zero-I/O route discovery, private failures,
Content-Length/chunk bounds, and unchanged empty application data. Redirects
are refused with an exact single-request assertion on the bounded read client.
Historical fixture bytes and the earlier execution receipts below are retained.

The [read contract](remote-mcp-read-contract.md) explains the new shared source
client and propagated raw request/byte/time limits. Earlier observations below
about reconstructed read clients or missing typed errors refer to the older
implementation; they no longer describe current read code. Broader #169/#171/#173
requirements such as filesystem-cache corruption, whole-process peak RSS and
exhaustive source/platform qualification still require
their own evidence. Current executed checks are recorded in the existing #170
Conductor track; added tests alone are not proof of a passing run.


Issue #169 / #173 originally required successful remote-tool calls and source
faults through the actual executable. Schema snapshots and synthetic MCP results
alone do not establish that integration. `tests/test_mcp_upstream_contract.py`
drives the ordinary Rust binary with the official Python MCP SDK and unchanged
production `SyncClient`.

## Fixture boundary

`tests/fixtures/remote_mcp/upstream-v1.json` is a versioned synthetic wire corpus.
It identifies exact methods, paths, query encoding, JSON/multipart request fields,
response shapes and expected structured MCP results. Source and MCP tests can
consume this common corpus without duplicating transport/parsing code. It is
**not** a recording, legal approval or certification of a live platform. Current
tools and schemas are unchanged.

The fixture accepts only `CONNECT mcp-fixture.invalid:443` on a loopback listener,
terminates TLS itself and has no forwarding code. An independent test verifies
rejection of another target with no HTTP request observed. The actual executable
receives an explicit local proxy and an ephemeral CA through its own environment.
No production URL validation or TLS verification is disabled; system trust is
unchanged. Private keys are generated per temporary fixture, stored with private
permissions and never committed. The child's environment excludes inherited
credentials and supplies only an explicitly synthetic protected-header value.

The `SSL_CERT_FILE`/empty `SSL_CERT_DIR` trust path is qualified on Linux. Runtime
cases explicitly skip elsewhere; fixture-inventory checks still run. Those skips
are unexecuted Windows/macOS acceptance, not passes. The source HTTP
implementation, platform TLS roots and operating-system trust remain unchanged.

## Earlier legacy-provider matrix

| Surface | Assertions |
| --- | --- |
| Health | Real request-list GET and separate network/API reachability fields |
| Version | String/object representations, same-origin redirect, chunked JSON split within UTF-8 sequences |
| Request | Complete/minimal representations and exact request-ID endpoint |
| Search | Array, `results` and `requests` wrappers; encoded Unicode/punctuation query; cap when the server over-returns |
| Authorities | Array and `authorities` wrapper; Unicode case-insensitive filtering and bounded result |
| Create | Prepare and invalid confirmation send nothing; exact JSON POST; structured result; cached/consumed replay sends nothing |
| Shared journal | Two MCP processes prepare the same write, then race their confirmations; exactly one POST, one private durable rejection, responsive clients, and replay denial after a third process starts |
| Correspondence | Exact JSON POST and synthetic multipart upload; fields, attachment name, MIME and bytes checked |
| State | Matching state produces GET then PUT; stale state produces GET only. This is client preflight, not atomic server compare-and-set. |
| Failures | 401/403/404/429/500/503; malformed JSON, missing version, uncached 304; disconnect, truncated body, malformed headers/chunks; foreign/loopback redirect rejection |
| Stalls | Headers and body each stall until the unchanged production 60-second timeout; private failure, exactly one request, peer connection closure and a responsive subsequent ping |

The 16 successful scenarios and 15 failure variants execute over real loopback
TLS. Each failure requires exactly one observed request, a fixed private MCP
error and a responsive subsequent ping. These operations do not retry ordinary
HTTP failures; this is not evidence about other sync retry APIs. A legitimate
same-origin redirect intentionally has two observed requests.

Two additional stall cases measure production cancellation, with an elapsed
bound of 50–70 seconds and independent observation that the source connection
closed. Their fixture and SDK deadlines are deliberately longer than the
production timeout. A fast fixture/SDK timeout cannot satisfy those assertions.
Together with inventory, proxy rejection, stale/read-only denial, generated
query coverage and the shared-journal process test, the module contains **38 tests**.

The shared-journal test connects the durable reservation increment in #457 to
the real SDK/source path. Two live server processes use one private state
directory and each obtains a separate confirmation before concurrent commits.
The fixture accepts exactly one create exchange; a second dispatch fails even
if its MCP response is an error. Both clients must still answer a ping. After
both stop, a third process must reject the same idempotency scope without I/O.
The entire scenario has a 20-second deadline and retains the ordinary five-second
call bounds. Result envelopes, diagnostics and persisted journal files must omit
the synthetic write body, idempotency key, credentials and confirmation tokens.
This establishes reservation across processes and restart behavior, not atomic
upstream writes or power-loss guarantees. Final combined-head execution is
recorded in PR #459; the original 37-case evidence predates this additional case.

Generated testing adds 12 deterministic query/limit examples through the actual
SDK and source encoder, checking whitespace normalization, Unicode, URI
punctuation, observed query strings and returned caps. Bounded synthetic wire
captures stay in memory. Diagnostics must omit synthetic private error content,
credentials and write/attachment body markers.

## Run and review

```sh
cargo build --locked -p fyi-mcp
python -m pytest -q tests/test_mcp_upstream_contract.py
python -m ruff check tests/mcp_upstream_fixture.py tests/test_mcp_upstream_contract.py
```

The existing MCP fixture builds the executable, or accepts an explicit
`FYI_MCP_TEST_BINARY` path. Explicit binary failures are never converted to skips.
Keep its source head with the evidence. SDK result-schema validation stays
enabled. Every expected exchange must execute; extra/mismatched requests fail.
Incoming capture is bounded at 2 MiB. Ordinary fixture connection I/O and SDK
calls are bounded at five seconds; SDK sessions are bounded at 20 seconds. Only
the two production-stall cases use 75-second fixture I/O, 70-second SDK calls and
90-second sessions. Listeners/child processes are cleaned up.

An executed inventory assertion on baseline `76de6a2` first failed because the
versioned actual upstream corpus was missing. This does not claim the existing
endpoint implementations failed. Exact local/hosted and targeted mutation
evidence is recorded in the existing Conductor track and focused PR.

## Remaining source and platform requirements

The original tracks remain active:

- **Read-only feeds:** RSS/Atom and authority-feed tools are absent from the
  current MCP catalogue. Source `pull_authority_feed`/`pull_feed` also write to
  the application database. The source owner needs to provide bounded typed
  read-only discovery, including malformed-feed behavior, before MCP exposes it.
- **Raw budgets:** source `GuardrailConfig` defaults to 500 MiB per response and
  one hour per client; MCP bounds serialized results at 4 MiB and each operation
  at 120 seconds. MCP allowances are not passed into a source limits constructor.
  A source-owned interface must accept remaining request/byte/time allowances and
  establish early multi-chunk cancellation and peak-memory behavior.
- **Cache and errors:** MCP reconstructs a source client per call. Uncached 304
  denial is tested; reused-cache integrity/corruption and provenance need source
  evidence. Private MCP errors currently erase source status/kind/retryability.
  A typed safe source-error interface is needed; string parsing is insufficient.
- **Raw streams:** header/body stall cancellation is now measured on Linux.
  Early cancellation of an oversized multi-chunk stream, raw-byte/request budget
  propagation, peak memory and reused-cache corruption still need source-owned
  evidence; timeout closure does not establish those separate bounds.
- **Writes:** preparation now binds attachment digests and commit submits only
  matching bytes. Explicit stock state changes are blocked until atomic source
  support exists. The legacy profile's preflight does not establish atomicity;
  durable replay/audit remains the separate #457 increment.
- **Compatibility:** Windows/macOS runtime/ACL, complete compiler/client coverage,
  broader source mutations and genuine profile-withdrawal/migration evidence
  remain open. No protocol profile is invented or declared deprecated here.

The sole integration coordinator owns final combined-head verification, merge
and pruning. This increment depends on #458's offline scheduler fixture repair;
the prior unguarded full run was rejected and is excluded from passing evidence.
No `sync.rs`, source adapter, `db.rs`, CLI dispatch, workflow, packaging or
runtime lock changes are included. Existing Conductor entries for these two MCP
tracks are reconciled with their open issues; the stale completed write-track
label is removed without changing any other workstream's status.
