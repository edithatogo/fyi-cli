# MCP write-safety evidence — 2026-11-23

Code checkpoint: `b9d3637`.

## Attachment bytes

Both stock and legacy MCP correspondence writes bind the byte count and SHA-256
of each attachment during preparation. The confirmation response reports those
digests in input order. Before dispatch, the server opens each path relative to
the configured root without following symlinks, reads it once, and compares the
bytes against the prepared digest. Only those same in-memory bytes can enter the
multipart request. A changed, missing, oversized or symlinked file fails before
source I/O. Preparation retains digests in memory, not attachment contents; the
durable journal contains neither the paths, digests nor bytes.

The focused handler test covered both profiles, including a same-length file
change after preparation, a symlink replacement before commit, and a file change
after the request body was built. The changed and symlinked cases made zero
source requests; the unchanged case sent the exact prepared bytes once. It also
checked the journal for the synthetic filename, content and digest. The official
MCP SDK repeated the changed-file denial and successful unchanged upload.

## Stock state changes

The pinned Alaveteli authority controller does not enforce a condition on its
state update. A client preflight and an optional `If-Match` header cannot close
the interval in which another writer changes state. The stock profile now
rejects standalone state updates and the optional correspondence `state` field
before source I/O, both at preparation and in the Rust source client. Imports
without an explicit state remain available and can change calculated status
through the source's ordinary response handling.

The pinned application test created one fictional imported request, response,
follow-up and attachment. It rejected a changed attachment, a stock state
update and a correspondence carrying state. The application recorded exactly
three correspondence POSTs, zero explicit state-update POSTs and unchanged
`waiting_classification` state after the rejected operations. The stored
attachment SHA-256 was
`5a2853511205ae236d5a5b9d3b16e3e980ef825c82bc20dba0f16d97fb20daba`.
The [sanitized run report](write-safety-report-20261123.json) contains no
credentials or private material. Its SHA-256 is
`5bbf2174021bda358a684c12f7e02b53b5b7b9ea4f7496320fd75a88f249bc89`.

## Executed verification

- Network-denied Rust tests: stock and legacy handler contracts **9 passed**;
  write gate and durable journal **30 passed**; path/origin contracts **19
  passed**; schema contracts **13 passed**; and the normal executable's wire
  contract **7 passed**. Clippy passed with and without the fixture feature;
  formatting and the versioned MCP fixture/schema verifier passed. The Python
  inventory and Conductor checks reported **19 passed**.
- The official MCP SDK passed the five stock fixture scenarios (four source
  operations and one fail-closed state case) and the normal executable's write
  preparation scenario. The changed-file scenario required a fresh preparation
  before the unchanged attachment was submitted.
- The official SDK-to-pinned-app scenario passed against Alaveteli commit
  `3966415f0b2a9f445fa3bb25c06eaeb75ded6609` and commonlib commit
  `20aef7e0d18bec2b16709b5040f561d7acbc74b6`. It used fictional data, test
  mail, private PostgreSQL/Redis Unix sockets and IPC in a network-denying
  sandbox; it did not exercise deployed HTTP or TLS.
- Repo-local Python was 3.15.2. Cargo used `--locked --offline` during tests;
  dependency downloads were a separate setup step. The existing cargo-deny
  policy passed with its existing warnings and exceptions. A cached unfiltered
  RustSec comparison reported the same three vulnerability IDs before and
  after this change and no new IDs; the repository's existing CI audit ignores
  remain unchanged. The cached advisory database was dated 2026-11-22.

## Remaining limits

The application cannot provide an atomic stock state update without a change
on the server. Restore that capability only after server-enforced conditional
updates are implemented and verified under concurrent mutation. The separate
legacy provider still uses its historical non-atomic state preflight. These
checks cover macOS on the local runtime; Windows/Linux runtime, deployed
instances and whole-process peak memory remain unqualified. The configured
attachment root and its parent are trusted operator resources. The requester
confirmation-link replay finding, MCP acquisition-receipt gap and archive
cutover gates remain open; `archive_cutover_allowed` remains `false`.
