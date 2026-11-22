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

## Phase 3 — Requester account and session

- [~] Task: Prepare a pinned, isolated upstream test environment using the
  project's existing upstream setup where possible; seed only fictional users,
  authority and request content, and intercept outbound mail.
  - [x] Provision a disposable checkout at `3966415f0b2a9f445fa3bb25c06eaeb75ded6609`;
    confirm its exact SHA and record runtime versions. `9d23760`.
  - [x] Run the pinned Rails application through pipe-based Rack IPC, a private
    test database and ActionMailer test delivery, with TCP/UDP denied and no
    real mailboxes. The native-build accommodation and scope are recorded in
    the [evidence](mcp-stock-sdk-upstream-evidence-20261122.md). `9d23760`.
  - [~] Extend the repository-local runner that verifies those isolation
    conditions, seeds fictional records, invokes the focused upstream specs
    and requester bridge, captures mail in memory and resets only its own data.
    The authority-import scenario, fictional records and mail probe pass;
    requester users, specs and bridge remain untested. `9d23760`.
- [ ] Task: Cover signup and confirmation.
  - [ ] Capture the pinned signup form, CSRF/session and confirmation-token
    behavior; write failing valid, duplicate, invalid, expired and replay cases.
  - [ ] Implement the minimum supported requester client flow and assert the
    fictional account is unusable until the intercepted confirmation succeeds.
- [ ] Task: Cover sign-in, challenge and sign-out.
  - [ ] Test valid and invalid passwords, unconfirmed/disabled accounts,
    expiry, session isolation, CSRF, optional MFA and logout invalidation.
  - [ ] Implement user-mediated challenges and safe session storage/redaction;
    stop on unsupported provider challenge rather than bypassing it.
- [ ] Task: Phase verification and checkpoint using focused offline contracts
  plus `bundle exec rspec spec/controllers/user_controller_spec.rb
  spec/controllers/users/confirmations_controller_spec.rb
  spec/controllers/users/sessions_controller_spec.rb` in the isolated upstream
  environment; record what actually ran.

## Phase 4 — Request and follow-up journey

- [ ] Task: Cover an authenticated new request.
  - [ ] Test authority selection, form/CSRF, review, explicit send authorization,
    validation failure and duplicate/retry prevention with fictional data.
  - [ ] Assert exactly one intercepted outgoing message and the created request
    and event state; an accepted HTTP response alone is insufficient.
- [ ] Task: Cover response, follow-up and classification.
  - [ ] Inject a synthetic authority reply, including an attachment, via the
    isolated mail path; assert request association and readable response bytes.
  - [ ] Test and implement preview and explicitly authorized follow-up; assert
    one intercepted message, correct thread, state and retained attachment.
  - [ ] Cover rejected sessions, changed CSRF, denied/unsupported actions,
    private errors, failed delivery and retry/recovery without duplicate sends.
- [ ] Task: Execute the complete fictional journey from registration through
  logout and subsequent access denial, with independent state and mail oracles.
- [ ] Task: Run the pinned upstream request/follow-up baselines with
  `bundle exec rspec spec/controllers/request_controller_spec.rb
  spec/controllers/followups_controller_spec.rb
  spec/controllers/upload_response_controller_spec.rb`, then run the new
  socket-free client-to-upstream journey runner and compare state and mail.
- [ ] Task: Phase verification and checkpoint; update the coverage matrix and
  retain limits for each source version and any unexecuted provider variants.

## Phase 5 — Archive integration and cutover

- [ ] Task: Complete source-adapter #310 receipt coverage, #311 CDX discovery,
  #312 replay and WARC/WACZ evidence including response and attachment bytes.
- [ ] Task: Pin a qualified release in `fyi-archive`, replace remaining direct
  source transports, and run the existing static and behavioral boundary checks.
- [ ] Task: Compare old/new offline outputs and NZ shadow queues, captures,
  events, attachments, revisions, receipts and checkpoints; prove rollback.
- [ ] Task: Obtain session authorization for each exact hosted read-only smoke;
  run the bounded Alaveteli and Internet Archive checks and retain their evidence.
- [ ] Task: Re-read the source-adapter gates and downstream results. Once every
  prerequisite passes, record the exact commits/runs and change
  `archive_cutover_allowed` to `true` in its existing metadata. If any gate
  remains incomplete, retain `false` and identify the failing gate.
- [ ] Task: Phase verification and checkpoint; reconcile the registry and keep
  source, MCP, requester and downstream evidence linked.
