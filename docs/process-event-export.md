# Process-event export

`fyi export-process-events` creates a deterministic, public-safe NDJSON projection for `fyi-archive` and `foi-process`.

The contract is versioned as `1.0.0` in `schemas/process-event.schema.json` and `schemas/attachment-metadata.schema.json`. Source order is retained in `source_order`; timestamps are used for analysis but never for reordering. Request titles, message bodies, requester identity, OCR text, attachment names, and attachment bytes are excluded. Attachment rows contain only metadata and an optional public locator/WARC record reference. When a captured request directory contains a sibling `attachments.json` sidecar, the exporter loads that sidecar so archive-captured attachment digests, sizes, and WARC references are not silently dropped.

Use `--checkpoint` for resumable continuation. A changed source activity with the same source reference retains its `event_id` and increments `revision`. Removed events produce one `operation=delete` tombstone. Re-running with the same input and capture time emits no events and preserves the Rust checkpoint. The Rust exporter keeps WARC record IDs from the attachment sidecar and withholds its locators.

Offline benchmark:

python scripts/benchmark_process_events.py

The default fixture contains 1,000 requests and 8,000 events. It uses no network, archive credentials, or publication target.

Example:

```text
fyi export-process-events --derived-dir data/raw/requests --output outputs/process-events.ndjson --attachments-output outputs/attachment-metadata.ndjson --checkpoint data/_state/process-events.json --captured-at 2026-01-01T00:00:00Z
```

## Continue a legacy Python export

Use the derived snapshot that matches the saved legacy checkpoint and event
log. Supply `--legacy-checkpoint` and `--legacy-events` with the normal
`export-process-events` arguments. Choose fresh paths for `--checkpoint`,
`--output` and any attachment output.

Rust verifies every active checkpoint entry against a saved upsert and the
current event before publication. A successful import emits an empty delta and
preserves the legacy event IDs and revisions. The new checkpoint records the
identity scheme for subsequent runs. Resume with the new `--checkpoint`
alone. Keep the original legacy snapshot, event log and checkpoint for rollback.

The migrator preserves verified NZ backfill event source labels of the form
`fyi-cli-real-backfill-<offset>`. It reads each label from the saved upsert
after checking the legacy digest, then retains it in the Rust checkpoint for
resumed, removed and restored events.

In this mode a verified attachment sidecar needs its original `source_url` to
derive the legacy attachment ID. The exporter keeps existing sidecar identities
for ordinary Rust exports. The migrated attachment retains its verified WARC
record ID and has a null public locator.
