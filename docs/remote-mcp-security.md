# Remote MCP security and operations

Remote Alaveteli capabilities are disabled by default; local tools remain available. The MCP
server accepts an explicit, credential-free HTTPS allowlist through
`FYI_MCP_REMOTE_INSTANCES`:

```text
FYI_MCP_REMOTE_INSTANCES=nz=https://foi-repository.example
FYI_MCP_REMOTE_READ=nz
# Leave unset unless governed writes are explicitly approved.
FYI_MCP_REMOTE_WRITE=
```

The configuration is fail-closed. Malformed instance IDs, wildcard hosts,
credentials, non-HTTPS URLs, duplicate IDs, and zero budgets stop startup.
Read and write capabilities are independent; enabling read never enables
write. Remote budgets are bounded per instance for request count, response
bytes, and wall-clock duration.

Each instance ID selects its protected bot-token environment variable by ASCII
uppercasing the ID and replacing `-` with `_`. For example, `north-foi` uses
`FYI_MCP_REMOTE_BOT_TOKEN_NORTH_FOI`. These existing names are preserved, but
they must be unique across the complete allowlist: `north-foi` and `north_foi`,
or `NZ` and `nz`, cannot coexist. The check also applies to read-only or disabled
entries so a later capability change cannot introduce an ambiguous mapping.
Credential lookup and startup validation use the same name derivation.

An ambiguous configuration fails before database creation or protocol output;
its diagnostic does not echo IDs, endpoints, paths or token values. To migrate
such a configuration, choose distinct instance IDs, update the corresponding
allowlist/read/write settings and protected credential names, then restart.
MCP callers must use those exact configured IDs; ID matching is still case
sensitive. No token value is accepted as an MCP argument.

### Opt-in stock authority profile

The existing provider profile remains the default. To select the pinned stock
Alaveteli **authority import** wire profile for specific allowlisted instances,
set `FYI_MCP_REMOTE_STOCK_ALAVETELI` to their comma-separated IDs. Configure
each instance's authority key separately as
`FYI_MCP_REMOTE_AUTHORITY_KEY_<INSTANCE_ID>`, using the same uppercase and
hyphen-to-underscore transformation as the bot-token name. This is protected
operator configuration, not an MCP argument; the bot token is not used as an
authority key. Unknown profile IDs and missing or invalid keys fail closed.
Selecting the profile grants no read or write capability by itself.

This profile uses the pinned authority API's `k`, routes and form fields for
`remote_get_request`, `remote_create_request` and `remote_add_correspondence`.
Stock `remote_update_state` is disabled. Other remote read tools keep their existing
provider behavior and need separate qualification. Stock create rejects
nonempty tags, request-direction correspondence rejects attachments, and all
stock correspondence rejects an explicit `state`. Returned import URLs
must identify the configured host and carry no credentials, query or fragment.
The pinned controller can return HTTP URLs as data even for an HTTPS API; the
adapter never follows them. A deployment with a different public host requires
separate compatibility work. The legacy profile's state allowlist remains
`waiting_response`, `rejected`, `successful` and `partially_successful`.

The normal allowlist, capability checks, prepare/commit confirmation, durable
idempotency journal and attachment limits still apply. The pinned stock endpoint
does not implement atomic compare-and-set, so both standalone state updates and
the correspondence `state` field are rejected before source I/O. Stock
correspondence without that field remains available and may cause the source's
normal automatic status calculation. Re-enable explicit stock state changes
only after a server-enforced conditional update is implemented and qualified.
The authority key
identifies a public body, not an authenticated requester account. Stock source
operations use the built-in no-redirect, no-retry transport; opaque custom HTTP
clients without that transport cannot perform stock writes.

The MCP request counter measures admitted tool operations, including failures
and local feed-route discovery. One operation may be active per instance. Each
read-enabled instance now retains one source client, so its cache, pacing and
raw request/byte allowances survive between calls and cloned policies. The read
client disables automatic redirects/retries and receives the configured request
and byte maxima. Per-operation timeouts cover pacing and source work; the source
also retains a one-hour lifetime ceiling from configuration.

The result budget separately measures serialized MCP payload bytes, including
provenance, before publication. A bounded source response must fit the remaining
read allowance; cached bodies are checked before reuse. These are separate raw
and serialized byte limits, not a whole-process peak-memory measurement. Existing
write transport behavior remains separately governed. See the
[read contract](remote-mcp-read-contract.md) for feed non-mutation, typed failure
fields, cache semantics, and the current versioned fixtures.

## Operator controls

The policy boundary exposes a kill switch, degraded read-only mode, and a
three-failure circuit breaker with deterministic recovery.

Set `FYI_MCP_REMOTE_DEGRADED=true` (or `1`) when starting the MCP subprocess
to suppress remote writes while keeping configured remote reads and local tools
available. Degraded discovery omits the three remote write tools; direct calls
still pass through the policy and confirmation gates. The setting grants no
additional read or write capabilities.

The accepted values are exactly `true`, `1`, `false`, and `0`. An absent setting
defaults to normal mode. Empty, misspelled, whitespace-padded or non-Unicode
values fail startup before database creation or protocol output. The error names
the setting and accepted values without repeating its contents; startup telemetry
records only the resulting boolean alongside the existing remote-enabled flag.

Recovery is **restart-based**: stop the subprocess, set the value to `false` or
`0` (or remove it), and launch a new process. Environment changes do not alter
an already-running process, and there is no caller-accessible mode-toggle tool.
The configured per-instance capabilities still apply after recovery. Prepare a
fresh confirmation after restarting. Existing attempted idempotency scopes stay
blocked by the durable journal; a restart does not authorize their redispatch.
The SDK acceptance tests exercise this startup/restart path, not a live in-process
operator-control channel or a successful upstream write.

Operators should
disable the process or clear `FYI_MCP_REMOTE_INSTANCES` before rotating
credentials or investigating an upstream incident. Restarting the local MCP
process resets transient circuit and budget state; durable request data stays
in the local SQLite database.

## Privacy and retention

Admitted read and write dispatches emit versioned events with server-generated,
process-scoped correlation IDs, a fixed operation name and coarse outcome.
The [dispatch observability contract](mcp-dispatch-observability.md) defines these
events, bounded process-local metrics and the local `fyi://remote/status` resource.
Dispatch events exclude configured instance IDs. The reusable policy audit-event
serializer is separate; its token normalization is not a substitute for excluding
private values.
Neither logs nor audit structures may receive credentials, authorization
headers, URLs with query strings, request bodies, attachments, PII, or upstream
response content. Production writes also emit durable fixed-label events described
below. General diagnostic retention follows the operator's incident-response
policy; write reservations have a separate safety requirement and must not be
expired or removed while their scopes could be retried.

## Threat model

The boundary assumes an untrusted MCP caller, hostile or malformed upstream
responses, accidental operator misconfiguration, and a compromised local
workspace. The allowlist and existing `SyncClient` SSRF checks constrain
destinations; resource-aware pacing and budgets constrain load; redacted
structured events constrain disclosure; kill switch and circuit breaker
constrain blast radius. Remote writes require the separate confirmation,
idempotency, and replay-protection flow. They also require a protected
per-instance bot token (`FYI_MCP_REMOTE_BOT_TOKEN_<INSTANCE_ID>`) when the
upstream instance needs one; token values are never included in responses or
telemetry.

Attachment writes additionally require `FYI_MCP_ATTACHMENT_ROOT`. Paths are
relative to that operator-controlled directory; handle-relative opens reject
symlinks and traversal. Unsupported MIME types, more than eight files, files
over 50 MiB, and aggregate payloads over 100 MiB are rejected before dispatch.
Preparation reports each file's byte count and SHA-256 in input order. At commit
the server reopens and reads each file under the root, compares its bytes with
the prepared digest, and builds the multipart request from those same in-memory
bytes. A changed or unavailable file fails before any source request. The
confirmation and digests remain process-local; no attachment data is journaled.

The confirmation cache is bounded and process-local: unused tokens expire in
300 seconds; accepted tokens bind the exact preparation; invalid tokens do not
consume dispatch allowance. Completed/uncertain writes are retained until
process exit, with 128 total entries and 64 KiB serialized preparation/result
limits. Completed replay does not spend another request allowance. A separate
durable reservation prevents the same scope from dispatching after restart.

Two attachment scans may run concurrently. This bounds scans, not total process
memory: admitted uploads hold their verified bytes while constructing the source
request. The configured root and its parent remain trusted operator resources.
The capability-based directory-relative open prevents traversal and symlink
replacement below that root; it does not defend against a compromised service
account or a maliciously replaced root itself.

## Durable write state and recovery

Write-enabled configurations must set `FYI_MCP_REMOTE_WRITE_STATE_DIR` to an
absolute directory on reliable local storage. This also applies when starting
temporarily in degraded mode. Read-only configurations need no journal. A missing
setting or unusable journal stops startup before the application database is
created. The setting is protected operator configuration, never an MCP argument.

Use one stable directory for every process serving the same configured instance
IDs. Its existing parent must be trusted and must already exist; the server does
not create arbitrary parent paths. On Unix, the server creates the directory
with mode `0700` and files with `0600`, rejects symlinks at the directory/file
boundary and rejects group/other permissions. Other platforms inherit the
operator's directory ACL; Windows/macOS runtime and ACL qualification remain
open. These checks do not defend against an attacker controlling the service
account, its trusted parent directory or its backups.

The v1 directory contains `remote-write-v1.sqlite3` and
`remote-write-v1.marker`. Keep both together. An incomplete pair, changed marker
or key, unknown format, failed SQLite integrity check or oversized database is
rejected, never silently recreated. Back up while all writers are stopped using
a protected consistent copy; do not copy an active database file by itself.

Before source I/O, one SQLite transaction reserves the exact instance,
operation and caller idempotency key and appends a `commit` event. Separate
connections serialize reservation admission. Success changes the reservation to
`succeeded`; failure changes it to `uncertain`. Cancellation or process exit can
leave it `reserved`. All three states continue to deny another dispatch.
Preparation alone does not reserve a dispatch, and confirmations remain
short-lived process-local capabilities.

The journal stores only a keyed, length-delimited HMAC-SHA256 scope tag, fixed
operation/event/outcome labels, sequence numbers and UTC millisecond timestamps.
Its random per-journal key is private local metadata. It does not store raw
instance IDs, idempotency keys, confirmation or bot tokens, paths, request bodies,
attachments, results or upstream errors. Events cover `prepare`, `commit`,
`reject`, `replay`, `success` and `failure`; rejected arguments are never recorded.
Sequence order is authoritative within a journal; timestamps can move with the
system clock. The log is not a tamper-evident audit service.

The journal admits at most 10,000 attempted scopes and 100,000 events, with a
64 MiB SQLite main-database page limit and one connection per gate. SQLite uses
full synchronization and a rollback journal. These storage bounds do not claim a
whole-process heap limit or include every filesystem temporary/backup file.
Capacity or storage failure blocks preparation/dispatch/result publication.
The code never evicts attempted keys, rotates the journal, or retries a write
because journal persistence failed. No power-loss or filesystem fault tolerance
beyond the tested SQLite transaction/restart behavior is claimed.

After a lost result, timeout, restart or journal failure:

1. Disable remote writes and stop all processes using the journal.
2. Preserve the protected database/marker pair and available client receipts.
3. Reconcile the upstream request using an authorized read-only path. A local
   `reserved`/`uncertain` state cannot establish whether the server applied it.
4. Restore writes only after deciding the outcome. Never change an instance ID,
   choose another state directory, delete both files, or issue a fresh key merely
   to bypass a replay denial. These operator actions reset the local namespace.

There is deliberately no automated tombstone deletion or uncertain-write retry.
After restart a recorded success is also denied, since private results are not
stored for replay. Rollback to a process-local-only binary would remove the
durability guarantee: keep writes disabled during such a rollback and retain the
journal. This local contract does not establish remote idempotency or a server
compare-and-set. Stock state updates remain disabled until that server capability
is qualified.

Issue: https://github.com/edithatogo/fyi-cli/issues/172
