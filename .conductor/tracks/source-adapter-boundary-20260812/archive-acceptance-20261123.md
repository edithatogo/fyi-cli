# Offline source archive acceptance increment — 23 November 2026

Status: local candidate evidence only. `archive_cutover_allowed=false`.

## Source response and downstream handoff

Local `fyi-cli` checkpoint `f519f83ac04b7b7aebb62b23f057970904b9e03c`
adds optional receipt-linked WACZ output for a single Alaveteli request read
and incremental API pull. It preserves the observed entity bytes and the
writer's allowlisted response headers; HTTP framing is reconstructed. A 3xx
response can be recorded as a failed acquisition, but its `Location` header
is neither retained nor followed. Authority-key echoes in response headers
block archival before any evidence is published. Output preflight rejects
existing files, aliases, symlinked ancestors and SQLite sidecar collisions.
Receipt, WACZ and link publication are not one transaction.

Local `fyi-archive` checkpoint `3aa848ba2872064f604122e59e3de8beda047057`
adds optional verbatim evidence files to the immutable package inventory.
Package verification establishes file fixity; the Rust verifier independently
checks the receipt-to-WACZ and WARC-record relationship. Neither repository
checkpoint is a released or merged downstream client pin.

The source CLI ran against pinned Alaveteli `3966415f0b2a9f445fa3bb25c06eaeb75ded6609`
through pipe-based Rack IPC with fictional data and private Unix-socket test
services. Network access was denied. The original 373-byte response was saved,
normalized, receipted, written to WACZ, and read independently from the WARC
with exactly the same bytes. The archive package retained the WACZ, receipt,
link, raw response and result as five checksummed files. The packaged artifacts
passed both package/store verification and the Rust receipt verifier. Modified
response, result, receipt and record linkage were rejected. The fixture's HTTP
version describes its synthetic IPC transport, not a live server exchange.

| Evidence | SHA-256 or ID |
| --- | --- |
| Raw response | `88084ad707006f5278b08bf0f98732527779a95b99af8e0e561d6547ec56ddc3` |
| Result | `6815b8b8cb76b8b2c22d459ca9958e2005a1c5eb7eb791313ead6110e7363274` |
| Receipt identity | `295336715c5135470e08f1857493828c112210983c71ba77a6e5e28dcd9c77a2` |
| WACZ | `9c79eb02d3d9d64540e5b808270b29fdd4c4bcf6e0053c4debc44923893d2412` |
| Rust verifier executable | `56fc9f2b910ba092eb3bd749436baa4e3ca4c5b8af3e50a5018e1dfa9f73229b` |
| Archive package ID | `dcc8e6645c20eebf868c7fd4088dd2ed2840bedb09f006780a6f67e894186fc3` |
| Package manifest | `06ee1c4b3daa4716da9818f813f3b5b37e6be4d9aeb9268e8666ff4cf2df99a3` |
| Local package qualification JSON | `92f1369f5addec88166f47719a6e31c5b75965099d0d0d3af96e3e3331d81dfa` |

The package and its hash-bound qualification record are retained in the owned,
ignored local `outputs/alaveteli-archive-package-final-01a20140` directory.
Their contents are fictional; the package's repository identity is a synthetic
placeholder, not a claim of publication. The private PostgreSQL and Redis test
processes were stopped after the test.

## Individual page and attachment follow-up

Local source checkpoint `ff7a93b81ac05c54e9337e7c8cec1b32c3109dc7` adds
`fetch-source-resource` for a single unauthenticated request page or attachment.
It rejects cross-origin paths, traversal, unsafe encodings and redirects;
complete non-200 responses are retained as failures. The existing request and
sync evidence paths also now reject HTTP 206 rather than reporting a partial
response as a complete successful acquisition. New regressions failed before
that correction and passed afterwards.

The actual CLI dispatcher ran with a socket-free fictional transport and a
32-byte binary attachment. Its receipt, raw body, result, WACZ and link were
retained in an `fyi-archive` package at local checkpoint
`a0d4fc00c78a44cdec94131e6bd0a29dc062de14`. Package verification, the Rust
receipt verifier and independent WARC readback all passed. A same-length
tamper to a copied package was rejected while the original package remained
verified. This fixture is not an upstream application capture or a composite
request capture.

| Attachment evidence | SHA-256 or ID |
| --- | --- |
| Raw attachment | `c3d8add07205152985f269c131918ded5bdfa852c09ff3436aa5d3141314bd94` |
| Receipt identity | `1bbb18e60289e8311d3ea01e0d98866a7c5ee69cd6ed33e3c89df9cdd07151ae` |
| WACZ | `6e96aca8e8dc706c3023ee986a3d8f97bb3a9c6e576ccfc019c6a9f338aef0d7` |
| Archive package ID | `84b624fc39e68b9de7214aa1f72ef2537155c3520cd1daa626f332438c6a0b67` |
| Package manifest | `668d70ef1c014c3ac7e7d62911bfddce1ed5ada1d2eaf15c6fce9860e53b129a` |
| Rust verifier executable | `de1fd7ea7361a55aef3854bf59cbf04a1865494ae9f411b5cfaa4cc86588dd40` |

The positive package and its deliberately tampered copy are retained separately
under ignored local `outputs/alaveteli-attachment-package-ff7a93b`. The pinned
Alaveteli authority-read fixture also passed again at source checkpoint
`ff7a93b`, and its packaged receipt and WARC entity were independently
verified. Its 373-byte raw digest is unchanged from the earlier run. The
individual-resource tests, CLI preflight tests, focused strict Clippy,
Rustfmt, Conductor and CLI name-parity checks passed offline.

Archive checkpoint `1d9ff627c19603915605c6d07f8fbb07d9f0b42a` adds a static
ratchet for known direct HTTP importers. It lists legacy source transports
separately from existing archive, catalogue and publication clients, and
detects ordinary and literal dynamic imports of the covered libraries. Four
focused boundary tests passed with network access denied. The ratchet does not
detect every possible transport or new calls inside an already listed file;
it is not proof that legacy source access has been removed.

## Fictional legacy and Rust source-resource comparison

Local source checkpoint `8b7b659d435b22e62ed706eeaddc4cda50deb71b` adds
bounded public request-JSON capture. With network access denied, a shared
fictional fixture ran through the archive's exact installed legacy client at
`bc789a845e8b4e8b53d007c658be8070cb17e70e` and through the Rust CLI dispatcher.
The two observed identical request URLs, HTTP statuses, entity lengths and
SHA-256 digests for one JSON response, one request page and one attachment.
Each Rust receipt, saved response and result verified against its own WACZ;
the WARC entity bytes were independently read back. Running the legacy client
again after the Rust reads gave the same observations and left its initial
files byte-identical. Its pinned distribution has no acquisition-receipt
module.

Archive test checkpoint `1bf620393f296be022631627eb276623b23cc3d3` retained
all 15 Rust artifacts in one checksummed package using named evidence-file
inputs. Every packaged set passed the Rust verifier and independent WARC
readback; replacing a receipt with a different resource's receipt was rejected.
Fifteen focused archive tests passed with network denied. The package contains
empty case, event and attachment inventories: it does not prove dataset or
consumer parity. The two clients use different WACZ layouts, and the Rust path
does not yet discover or assemble a composite capture. Repeating the old client
is an offline fallback exercise, not an actual source-switch rollback.

| Evidence | SHA-256 or ID |
| --- | --- |
| Shared fixture | `22e9d752cf36ebf9bba50c036908a2f15ca0a44e44f1ad1a6a64d649d81949e1` |
| Comparison summary | `936a8c9307597fcd6abdab3311cf8f5c9cd6bc5c9c0bbd5d5545c4e4efafe858` |
| Rust fixture executable | `d7a88bb3562a95602de6c97197059732620f0e38f604c75350162a2844334c46` |
| Rust verifier executable | `cbca99aa9b5c84ed0d32065d61fad8fbce7f52d4098fda7342dd6ec2e557daa7` |
| Archive package ID | `3a683cdbbe64483827a1408962f212d098e4f1aefca21748aa98da9abd07e464` |
| Package manifest | `9e6ed5c15a981185c142b922d1ade6703983e654865bc33f9ed32851dfa8b496` |

The comparison and package artifacts are retained in the owned ignored
`outputs/alaveteli-capture-source-parity-8b7b659` and
`outputs/alaveteli-multi-evidence-package-8b7b659` directories. The source
test, five focused Rust resource tests, nine CLI preflight tests, strict
focused Clippy and formatting checks passed locally. No hosted checks or live
requests were made.

## Package compatibility and focused verification

With the same fictional cases, events, attachment metadata and inputs, the
old archive builder at `0691a9aabddc5b83b2f656321cb9ae2a879fc1cf` and the
candidate produced byte-identical package and index files. The old reader then
verified a store containing a new evidence-bearing second revision, and the
original revision stayed byte-identical. This is a package-level compatibility
and readback exercise; it does not switch the actual seed client, restore a
production checkpoint or prove NZ shadow parity.

On Python 3.15.2, 76 focused archive tests passed with network access denied,
including the two cross-checkout proofs. Rust focused tests passed for source
archive creation and tampering, request evidence, sync-pull lineage, Wayback
replay, and CLI preflight and receipt gates. Strict focused Clippy, Rustfmt,
Conductor contract and CLI command-name checks passed. The isolated source
application handoff passed on the exact local source checkpoint. These are not
hosted CI, cross-platform release or full-workspace acceptance.

An independent Python 3.15.2 dependency experiment at archive baseline
`0691a9a` upgraded the locked Arrow, DuckDB, pandas, libcst, mutmut, NumPy,
SciPy and lxml versions without bypassing PyO3 checks. Its locked development
environment installed, `pip check` passed and 163 focused baseline tests passed
offline. The candidate lock and project constraints remain in a separate
unmerged worktree; active workflows and release qualification are not yet
reconciled. The current archive uses a shared privacy scanner action pinned to
Python 3.12; the separately maintained signed 3.15.2 action needs qualified
consumer adoption. No runtime migration is claimed complete.

## Remaining cutover gates

- Complete receipts for feed, push, MCP and other retained source paths; wire
  real composite capture JSON, rendered HTML, redirect chains and attachment
  bytes through its receipt and downstream consumer. The
  existing `fyi-archive` seed still invokes the legacy Python `capture` path.
- Qualify and pin a deployable Rust client release, replace remaining direct
  source transports and enforce the downstream boundary. The current local
  candidates have not passed their required hosted CI or release checks.
- Run independent old/new source-adapter and NZ shadow comparisons for queues,
  captures, events, attachments, revisions, receipts and checkpoints, followed
  by an actual source-switch rollback rehearsal.
- Obtain exact-action session authorization for the bounded hosted Alaveteli
  and Internet Archive read-only smoke checks; none was performed here.
- Reconcile Python 3.15 and Apache-2.0 project-code licensing across the active
  repository configurations and packages while preserving inherited terms.

Only after all required evidence is present may the cutover flag be revisited.
