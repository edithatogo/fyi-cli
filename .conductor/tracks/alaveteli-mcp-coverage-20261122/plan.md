# Plan: Alaveteli MCP coverage and requester journeys

Keep this track open until all phases and the existing archive gates have
evidence. Execute each code task test-first; use the named existing tracks for
source, MCP harness and governed-write ownership. Never replace a failing
profile with a fixture that merely mirrors its implementation.

## Phase 1 — Source-backed MCP fixture

- [x] Task: Pin the stock controller/routes and retain the existing synthetic
  `tests/fixtures/remote_mcp/upstream-v2.json` as its own provider profile.
  Checkpoint: `c32e6cf`.
  - [x] Add a stock fixture with five explicit request/read/correspondence/
    attachment/state cases and synthetic, non-secret input placeholders.
  - [x] Add negative controls for route, `k`, form JSON names, status and result
    fields; fail if a case disappears or the pinned reference drifts.
- [x] Task: Add an explicit source-profile choice to the existing MCP policy.
  - [x] Compare the old fixture against the five pinned cases, then implement
    the opt-in matching source operations and execute those five cases through
    the actual MCP handlers with an injected source. Checkpoint: `841ec7a`.
  - [x] Preserve the old profile, guarded confirmation, idempotency journal,
    authorization, size bounds and failure privacy; five legacy handler cases
    and the focused guard suites pass offline. Checkpoint: `841ec7a`.
  - [x] Run the official SDK through all five stock cases and the actual pinned
    upstream Rack application, retaining the existing provider SDK evidence.
    The tests use pipes and network-denying sandboxes. Checkpoint: `9d23760`.
- [~] Task: Phase verification and checkpoint; record exact focused commands,
  fixture revision, executed binary/transport and untested deployment scope.
  See [SDK and upstream evidence](mcp-stock-sdk-upstream-evidence-20261122.md)
  and the earlier [handler evidence](mcp-stock-evidence-20261122.md).
  Focused local verification: `9d23760`. The formal phase checkpoint remains
  open; no whole-phase coverage or manual acceptance is claimed.
- [x] Task: Bind prepared MCP attachment digests to the exact bytes sent,
  rejecting modified files and symlink replacement before source I/O. Verify
  both provider profiles, the SDK and the pinned application offline.
  Checkpoint `b9d3637`; [write-safety evidence](write-safety-evidence-20261123.md).
- [x] Task: Prevent unsafe explicit stock state changes through the state
  endpoint and correspondence field until the server enforces an atomic
  condition. Verify denial before source I/O and unchanged upstream state.
  Checkpoint `b9d3637`.
- [ ] Task: Restore stock state updates only after an upstream server-side
  conditional update has been implemented and independently qualified against
  concurrent changes. The legacy provider's preflight remains non-atomic.

## Phase 2 — Authority read, consumer and receipt

- [x] Task: Integrate the existing pinned authority-read behavior into the
  existing `fetch-request-page` consumer and request-evidence path.
  - [x] Write socket-free failing cases for the shared read profile, explicit
    credential selection, raw/result/receipt digest linkage and key redaction.
    `c32e6cf`.
  - [x] Reuse the existing bounded transport, request parser, private immutable
    evidence writer, limiter and v1 receipt verifier; do not issue live reads.
    `c32e6cf`.
  - [x] Test 200, 403, redirects, malformed/mismatched responses, incomplete
    exchange, unsafe paths, key exposure, tampering and no-clobber behavior.
    The existing path/transport cases and new authority cases passed offline.
  - [x] Update the inventory and operator guide with the command, sensitive
    evidence boundary, tested scope and selected source profile. `c32e6cf`.
  - [x] Run the actual CLI command dispatcher against the isolated pinned
    upstream over pipes, and verify the saved response, result and receipt with
    the ordinary CLI and independent digests. `910e9c3`; see [evidence](cli-authority-read-evidence-20261122.md).
- [~] Task: Phase verification and checkpoint; focused Rust, CLI, formatting,
  Clippy and Conductor checks passed at `910e9c3`. Whole-phase coverage and
  formal manual acceptance remain open.
- [x] Return an optional verified acquisition receipt from `remote_get_request`
  after one fresh bounded exchange. At `4ca1616`, the socket-free stock fixture
  answered with a receipt matching the exact fixture body and canonical result.
  The official SDK 1.30.0 checked the returned result digest. The MCP catalogue
  and both provider fixture suites passed. [Read contract](../../../docs/remote-mcp-read-contract.md)

## Phase 3 — Requester account and session

Requester code checkpoint: `5dde40f`; the limitations in the linked evidence
keep the phase open.

- [~] Task: Prepare a pinned, isolated upstream test environment using the
  project's existing upstream setup where possible; seed only fictional users,
  authority and request content, and intercept outbound mail.
  - [x] Provision a disposable checkout at `3966415f0b2a9f445fa3bb25c06eaeb75ded6609`;
    confirm its exact SHA and record runtime versions. `9d23760`.
  - [x] Run the pinned Rails application through pipe-based Rack IPC, a private
    test database and ActionMailer test delivery, with TCP/UDP denied and no
    real mailboxes. The native-build accommodation and scope are recorded in
    the [evidence](mcp-stock-sdk-upstream-evidence-20261122.md). `9d23760`.
  - [x] Extend the socket-free runner with fictional requester users, an
    isolated Rack bridge and intercepted mail. The owned disposable database
    retains its test data; no shared data was reset. See
    [requester journey evidence](requester-journey-evidence-20261122.md).
- [~] Task: Cover signup and confirmation.
  - [~] Capture the pinned signup and confirmation forms and session behavior;
    valid, invalid, age and replay cases ran. The source accepted an older
    retained confirmation and accepted a replay in a fresh session. The server
    needs request-time expiry and single use for this gate to pass.
  - [x] Implement the requester client flow and verify the fictional account
    cannot log in until the intercepted confirmation succeeds.
- [~] Task: Cover sign-in, challenge and sign-out.
  - [~] Test valid and invalid passwords, unconfirmed accounts, a source-
    invalidated session, CSRF, wrong-owner access and logout. The newer isolated
    pin also rejected a closed account. Account expiry remains open.
  - [x] Complete one operator-supplied authenticator code in the same in-memory
    session. Verify wrong-code rejection, pre-authentication access denial,
    the upstream code-use record and logout. Checkpoint `4708fbb`.
    [Authenticator evidence](requester-journey-evidence-20261122.md#isolated-authenticator-sign-in)
  - [~] Verify the remaining user-mediated challenges and recovery variants.
- [~] Task: Phase verification and checkpoint using focused offline contracts
  plus `bundle exec rspec spec/controllers/user_controller_spec.rb
  spec/controllers/users/confirmations_controller_spec.rb
  spec/controllers/users/sessions_controller_spec.rb` in the isolated upstream
  environment. All three baselines ran on 29 November in the six-controller
  run with 375 examples, zero failures and three pending. The phase checkpoint
  remains open for account expiry, replay and challenge behavior.

## Phase 4 — Request and follow-up journey

- [~] Task: Cover an authenticated new request.
  - [~] Test authority selection, form/CSRF, exact preview, explicit send
    authorization and source duplicate rejection. Durable retries remain open.
  - [x] Assert the created primary request, one intercepted request email and
    source delivery status; a redirect alone is insufficient.
- [~] Task: Cover response, follow-up and classification.
  - [x] Inject a fictional authority reply and attachment via the isolated mail
    path; assert request association, downloaded bytes and matching digest.
  - [x] Preview and explicitly send one follow-up; assert its thread, source
    status, intercepted mail and local duplicate rejection.
  - [~] Cover rejected sessions, changed CSRF, wrong-owner access and injected
    delivery failure. Classification and durable retry/recovery remain open.
- [x] Task: Execute the fictional journey from registration through logout and
  subsequent access denial, with independent state and mail oracles, via core
  and the CLI dispatcher. [Evidence](requester-journey-evidence-20261122.md).
- [x] Task: Run the pinned upstream request/follow-up baselines with
  `bundle exec rspec spec/controllers/request_controller_spec.rb
  spec/controllers/followups_controller_spec.rb
  spec/controllers/upload_response_controller_spec.rb`, then run the new
  socket-free client-to-upstream journey runner and compare state and mail.
  [29 November results](requester-journey-evidence-20261122.md#29-november-rerun)
- [ ] Task: Phase verification and checkpoint; update the coverage matrix and
  retain limits for each source version and any unexecuted provider variants.

## Phase 5 — Archive integration and cutover

- [~] Task: Complete source-adapter #310 receipt coverage, #311 CDX discovery,
  #312 replay and WARC/WACZ evidence including response and attachment bytes.
  A fictional authority response, single API pull and separately selected
  public attachment now have receipt-to-WACZ coverage. One public authority
  feed has the same coverage at `deaec30`. Composite capture, requester-session
  attachment integration and push remain open. Bulk watched-feed sync binds
  each response body to its receipt and indexes all observed responses in one
  linked WACZ at `e794a49`.
  [Source and archive evidence](../source-adapter-boundary-20260812/archive-acceptance-20261123.md)
- [ ] Task: Pin a qualified release in `fyi-archive`, replace remaining direct
  source transports, and run the existing static and behavioral boundary checks.
- [ ] Task: Compare old/new offline outputs and NZ shadow queues, captures,
  events, attachments, revisions, receipts and checkpoints; prove rollback.
- [ ] Task: Obtain session authorization for each exact hosted read-only smoke;
  run the bounded Alaveteli and Internet Archive checks and retain their evidence.
  - [x] One authorized anonymous FYI.org.nz request JSON read verified the raw
    response, result, receipt and WACZ. [Hosted read evidence](../source-adapter-boundary-20260812/offline-archive-seed-20261127.md#authorized-nz-public-read)
- [ ] Task: Re-read the source-adapter gates and downstream results. Once every
  prerequisite passes, record the exact commits/runs and change
  `archive_cutover_allowed` to `true` in its existing metadata. If any gate
  remains incomplete, retain `false` and identify the failing gate.
- [ ] Task: Phase verification and checkpoint; reconcile the registry and keep
  source, MCP, requester and downstream evidence linked.

## Requester write journal — 29 November 2026

- [x] Carry the isolated SDK, CLI receipt and fictional requester journey
  candidate onto the `70c8b63` base. The carried requester implementation is
  `e791585`. Five official SDK fixture tests, the requester guard tests and
  the Conductor and API inventory contracts passed with networking denied.
- [x] Require a private shared write journal before enabling requester writes.
  Checkpoint `61d4c89`. Three CLI tests and four core tests passed, including
  journal reopening, origin scoping, credential redaction and default-denied
  writes. Strict Clippy passed with the fixture features enabled.
- [x] Rerun both core and CLI requester journeys against the pinned Alaveteli
  application with the new journal and intercepted test mail. The reopened
  journal rejected confirmation replay. A new CLI process also rejected the
  replay before dispatch at `3adcbba`. The SDK authority test and CLI receipt
  and WACZ verification passed. See the [29 November rerun](requester-journey-evidence-20261122.md#29-november-rerun).
- [ ] Qualify upstream confirmation expiry and single use, the newer
  signup and confirmation forms, additional challenges, delivery reconciliation
  and requester classification.
  The local journal blocks identical attempts by participating clients. Provider
  acceptance and archive cutover remain open.
