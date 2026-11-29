# Offline archive seed evidence — 27 November 2026

## Merged handoff

FYI CLI #519 merged as `12be16891da810256908b5fbf2865dea8c3ff4fb` on
`master`. FYI Archive #448 merged as
`12de4fe51158ee43673d681aaafdc7bf813ffd75` on `main`. The archive
workflow builds both Rust commands from that exact CLI source revision.
[FYI CLI #519](https://github.com/edithatogo/fyi-cli/pull/519) ·
[FYI Archive #448](https://github.com/edithatogo/fyi-archive/pull/448)

The merged archive workflow passed all 21 tests on `main` with networking disabled.
Fictional case 701 on `source.invalid` covers request JSON, an HTML
page and a binary attachment. The test verifies the three receipts, WARC record
IDs and payload bytes, three timeline events, one linked attachment, archive
package fixity and checkpoint restoration after a follow-up deletion. The
dependency audit on the approved PR commit found zero known vulnerabilities.
[Fixture and replay instructions](https://github.com/edithatogo/fyi-archive/blob/12de4fe51158ee43673d681aaafdc7bf813ffd75/docs/offline-seed-handoff.md) ·
[Archive main CI](https://github.com/edithatogo/fyi-archive/actions/runs/45909710899/job/140214842238) ·
[Dependency audit](https://github.com/edithatogo/fyi-archive/actions/runs/45908495766/job/140210903997)

## Offline shadow comparison

Both paths used the merged archive orchestration, projection and packaging on
Python 3.15.2. The default seed ran the legacy Python `capture` command and
event exporter from the archive's lock at
`bc789a845e8b4e8b53d007c658be8070cb17e70e`. An HTTP mock supplied the unchanged
`offline-seed-v1` bodies and a fictional numeric-to-slug redirect for the
legacy lookup. The explicitly selected importer and event exporter used the Rust
CLI built from `12be1689`. Each path used its own ledger, checkpoint and package
store. A network-denied local rerun of the merged handoff suite passed all 21 tests.

| Check | Case 701 result |
| --- | --- |
| Queue and capture | Each seed completed the same case with zero failures. Both preserved the exact HTTP 200 bodies for request JSON (507 bytes) and HTML (65 bytes). The legacy seed counted the derived directory's reported size (192 bytes on this host). The Rust path counted 13,066 bytes of retained evidence and derived files. |
| Attachment | The inline item contains a URL and media type, and the HTML has no attachment link. The legacy capture requires a name for an inline item and skipped the fetch. Its exporter listed the attachment with a null size and WARC reference. Rust verified and packaged the 32-byte payload and its WARC record. The exported attachment IDs differ. |
| Events | Both projected the same case and three activities with identical order and timestamps. All three event IDs differ. The legacy event provenance uses the numeric lookup URI. |
| Receipts and packages | Rust verified the response, result, receipt and indexed WARC linkage for all three resources. The legacy WACZ contained two sequentially readable responses and an empty CDXJ index. Both revision 1 stores passed package and index verification. |
| Revisions and checkpoints | Both fresh exports started at revision 1. The checkpoint bytes differ. Feeding a copy of the legacy checkpoint to Rust emitted deletes for all three legacy IDs and three upserts under new IDs. |

## Local rollback

Removing the follow-up in the Rust working copy emitted one revision 2 delete
and reduced the active projection to two events. Restoring the legacy snapshot
returned all 37 files to their original SHA-256 digests, including the ledger,
projection, verified package store and event checkpoint. The legacy seed then
skipped the completed case with zero capture calls. The exporter emitted zero
events and preserved the attachment row. It advanced its internal checkpoint
revisions from 1 to 2 on that unchanged input.

The comparison report, before and after file inventories, checkpoints and replay
scripts are retained in the ignored local directory
`outputs/archive-shadow-parity-20261127`. The report in `run-04/comparison.json`
has SHA-256 `02da29b6e9e00572da913142f7345e76858aa68abe72cdad21de4fec38206f12`.

Exact parity remains open. The local restore covers one fictional queue item.
The wider NZ shadow, production rollback, release pinning and separately
authorised hosted reads remain open. `archive_cutover_allowed=false`.
[Integration gates](plan.md#integration) ·
[Archive shadow gate](https://github.com/edithatogo/fyi-archive/issues/378)

## Legacy checkpoint migration

On 29 November 2026, FYI CLI checkpoint `2689dd8` preserved the three case 701
legacy event IDs and revisions by verifying their saved event rows against both
the legacy checkpoint digests and the Rust projection. Migration and a second
export with a new capture time each emitted zero events. A later removal and
restoration used the same ID at revisions 2 and 3. A modified event log,
changed source snapshot and direct reuse of the recognised Python checkpoint
were rejected before output. The original checkpoint and event log stayed
byte-identical.

The merged archive importer verified all three captures and produced its normal
sidecar. That sidecar lacks the URL needed to derive the legacy attachment ID.
The exporter rejected attachment publication. Adding the already verified URL
in a scratch copy preserved the legacy ID, the 32-byte size and the WARC record
ID while withholding the public locator. The archive importer still needs to
retain that URL privately for migrated exports. Byte accounting and wider shadow
parity remain open. `archive_cutover_allowed=false`.

Three CLI tests, nine core exporter tests, all 21 archive handoff tests,
strict Clippy, Rustfmt and the CLI and Conductor contracts passed locally.
Test networking was denied. The case 701 migration report SHA-256 is
`90246bfcb947dd3dfa81b7ef2622c0f22d1dbb094a1a6624e986b6faa1a36c89`.

## Retained NZ live capture

FYI Archive previously ran a capped public read against `fyi.org.nz` on
29 June and verified one live case and its process projection in July.
[June seed run](https://github.com/edithatogo/fyi-archive/actions/runs/28378172250) ·
[July projection run](https://github.com/edithatogo/fyi-archive/actions/runs/29825714444)

On 29 November, an offline shadow used the retained artifact from the
11 September real NZ backfill. The raw inventory, batch evidence digests,
exact WARC inside the WACZ, JSON and HTML response digests, and the source host
all verified. The artifact has one case, two events and zero attachments.
Artifact `10261586578` ZIP SHA-256 is
`ddf9a825df99207ea880bc42f502b6becbd6ce0fc8d66cd283d1f9d71278550b`.
[September backfill run](https://github.com/edithatogo/fyi-archive/actions/runs/34594859899)

The exact historical Python capture tool pin `bc789a8` reproduced the two
retained events byte for byte and rebuilt the missing checkpoint. The baseline
Rust migrator rejected the recorded backfill source labels before creating any
outputs. Changing only those labels in diagnostic copies isolated the mismatch.
Rust checkpoint `9c99087` retained the verified labels, event IDs and revisions
and emitted zero events at migration and resume. The legacy exporter emitted
zero events when resumed from a rollback copy. The retained files and rebuilt
original checkpoint remained byte-identical. With the original archive revision
label, all five process projection tables matched the retained build. Tests used
network denial and kept the raw source data in private scratch storage.

## Authorized NZ public read

On 29 November, the Rust CLI built from `cc7eaff` made one operator-authorized
anonymous request for a public request JSON from `fyi.org.nz`. It returned
HTTP 200 and saved 2,386 response bytes. The offline Rust verifier checked the
raw response, result, receipt and WACZ linkage. An independent WARC reader
confirmed that the one response record held the exact saved bytes and used the
record ID bound to the receipt. The captured records and their local receipts
remain private.

Hosted discovery, Internet Archive CDX/replay, and wider NZ shadow coverage
including attachments and queue state remain open.
`archive_cutover_allowed=false`.

## Merged archive handoff

FYI Archive PR #449 landed on `main` as `ed5f40f`. The three required checks,
the complete offline Rust handoff, coverage, dependency audit, and the
property and Atheris smoke runs passed. The archive jobs used CPython 3.15.2.
The dedicated handoff verified case 701 with the Rust CLI pinned at
`0f8bd7f`. It preserved the private attachment locator and reported source
response bytes separately from storage bytes. [FYI Archive PR #449](https://github.com/edithatogo/fyi-archive/pull/449)

FYI Archive PR #450 advanced the offline pin to the checked FYI CLI source at
`435818a` and landed on `main` as `279b772`. All three required checks, the
complete Rust handoff and the dependency audit passed. The pinned exporter
also reran the retained NZ case offline, preserving both event IDs and
revisions and emitting zero events on resume and legacy rollback.
[FYI Archive PR #450](https://github.com/edithatogo/fyi-archive/pull/450)
