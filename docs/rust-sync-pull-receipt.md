# Receipt evidence for sync pulls

The Rust CLI supports an acquisition receipt for one incremental API list
request using `fyi-cli sync pull --receipt <receipt> --raw-file <response>
--result-file <result>`. All three files are required and must be new, distinct
from one another and from the SQLite database and its sidecars. The database
must be specified as a filesystem path for this mode. The command rejects
symlinked paths, nested evidence paths and collisions before opening the
database or contacting the source.

Receipt mode opens the database as the same literal filesystem path that was
checked. Percent signs, query-like text and Unix backslashes in a filename are
not interpreted as SQLite URL syntax. `sqlite:` URLs are rejected in this mode.

The dedicated client makes one read-only GET, does not follow redirects, retry
(including reqwest's protocol-level retries),
reuse a cache or decompress the HTTP body, and bounds that body to 16 MiB. It
requests identity encoding and rejects an encoded response it cannot parse. A
complete response is saved before database updates. Its actual status, redacted
URL, length and SHA-256 are recorded separately from the canonical result
projection; the stored incremental boundary is represented by a digest. Use
`fyi-cli verify-acquisition-receipt <receipt> --raw-file <response>
--result-file <result>` to check both files offline.

For this single API response, add `--wacz <capture.wacz> --archive-link <link>`
to the pull and to the offline verifier. The WACZ preserves the observed entity
bytes and permitted response headers; the link binds its indexed record to the
receipt. Fresh output paths must not overlap the database, its sidecars or the
other evidence paths. Receipt, WACZ and link publication are not a transaction;
inspect retained files and database state after an error. The WARC reconstructs
HTTP framing and does not retain `Location`, so it is not a redirect-chain proof.

A complete response other than HTTP 200, or a parse/application failure, produces a failed
receipt when the evidence can be published. An incomplete exchange cannot be
represented honestly by receipt v1 and produces no receipt. A filesystem error
or interruption can also leave partial evidence. Applying a list currently
updates database records individually, so an application or publication error
can leave partial database changes; the error result does not claim a count of
completed changes. Inspect the database and preserved evidence before resuming.

## Incremental boundary lineage

The saved result contains `checkpoint.before` and `checkpoint.after` snapshots:

```json
{
  "schema": "urn:fyi-cli:sync-boundary:1",
  "updated_since_sha256": null
}
```

The value is null when no stored boundary exists; otherwise it is the SHA-256
of the exact UTF-8 stored boundary, without exposing that text. Each receipt
checkpoint digest hashes the corresponding snapshot using the existing
`canonical_json_bytes` contract, including its trailing LF. The result file's
own digest binds both snapshots, so an offline consumer can recompute the two
checkpoint hashes from the saved result and compare them to the receipt.

The final boundary is read even when applying the response fails partway.
Consequently a failed receipt can truthfully show an advanced cursor, without
claiming that all database changes succeeded. If the final boundary cannot be
read or bounded, the raw response is retained and no result or receipt is
published. These snapshots describe observed database state; they do not create
a transaction or establish exclusive causation when other writers are active.

## Rate-limit observations and filesystem boundary

The result's `rate_limit_observation` contains only the parsed numeric `limit`,
`remaining`, `reset_seconds` and `retry_after_seconds` fields from the received
response. Missing or unparseable signals are null. HTTP-date values are interpreted
when the complete response arrives, before database processing. No raw headers,
cookies or free-text advisory values are retained in this projection. These are
server signals, not measurements of sleep durations or additional retry attempts.

Paths are rechecked after the source exchange, before raw publication or database
application. A file appearing or a parent becoming a symlink during that wait
causes rejection. Use an operator-owned directory tree; the path checks are not
a general defense against every concurrent hostile directory replacement.

## Watched feed pulls

Add `--feed-url <url>` to receipt mode to capture the incremental API list, one
same-origin watched feed and the detail responses for up to 100 numeric request
IDs selected by the existing feed parser. The client bounds the combined bodies
to 16 MiB, verifies each detail response's request ID and saves all observed
bytes before applying any records. An incomplete exchange leaves the database
records untouched. A complete HTTP or parsing failure produces a failed receipt
when the evidence is publishable.

The raw file concatenates the exact response bodies in receipt order. The same
`verify-acquisition-receipt` command uses their individual lengths and digests to
detect truncation, unexpected trailing bytes or a changed body. Feed receipts
also bind the observed database boundary and the canonical result.

Add `--wacz <capture.wacz> --archive-link <link>` to the pull and verifier to
retain and check the ordered response records. The batch link names each
response index, WARC record ID and compressed byte range. Verification checks
the receipt and WACZ digests, record count and order, then compares every
record's redacted URL, HTTP status, size and payload digest against its receipt
entry. The same path preflight and response-header allowlist apply to both forms.

Sync push receipts remain open under #310, along with composite archive capture
and downstream shadow parity.
