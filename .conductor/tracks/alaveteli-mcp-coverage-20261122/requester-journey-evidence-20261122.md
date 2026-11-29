# Requester journey evidence — 2026-11-22

## Scope and result

Code checkpoint: `5dde40f`. The Rust requester client and CLI session
dispatcher completed a fictional journey through the actual pinned Alaveteli
Rack application: registration,
intercepted confirmation, login, request preview and send, inbound authority
mail with an attachment, read and attachment download, follow-up preview and
send, and logout. The actual source recorded one primary request, one received
response, two sent outgoing messages and two intercepted authority emails.
The returned attachment bytes and source-stored attachment both had SHA-256
`1d55659a3bf20b4501ab3d1ec245bd36b93cbd54221c22e273dca6512598a9a5`.
The [sanitized report](requester-journey-report-20261122.json) contains no
account, cookie, confirmation link or message content. Its SHA-256 is
`9b2532b8a81f4da8550522a84e7df72d1920cfc0993399b5d5be6fa0f77d14ad`.

The focused core scenario also verified disabled and unauthorized sends,
wrong and unconfirmed passwords, invalid confirmation, an invalidated source
session, logout, wrong-owner follow-up, changed CSRF, a source duplicate-request
warning through a second account, and in-process duplicate follow-up rejection.
The source rejected the forged CSRF token and no extra authority email was sent.
The second fictional account and a distinct request title avoid bypassing the
source's rate limit while testing its duplicate check.

A fictional mail transport error was injected separately for a new request and
for a follow-up. The pinned source saved both as `failed` and still redirected;
the client checked the subsequent source notice and returned
`delivery_unconfirmed`, not `source_reported_sent`. The primary request's
outgoing status sequence was `sent`, `sent`, `failed`; the separately created
failed initial request was `failed`. The CLI scenario independently checks the
follow-up failure result. These are source and test-mail observations, not proof
of delivery to an external recipient. An uncertain send requires reconciliation
before another attempt.

## Isolation and commands

The tests asserted Alaveteli commit
`3966415f0b2a9f445fa3bb25c06eaeb75ded6609` and `commonlib` commit
`20aef7e0d18bec2b16709b5040f561d7acbc74b6`, with tracked upstream files
unchanged. They used Ruby 3.4.13, Bundler 2.7.2, PostgreSQL 14.25, Redis
8.10.3, repo-local Python 3.15.2 and the locked Rust dependencies. Rack and
Rust communicated over private pipes. A network-denying macOS sandbox allowed
only the two private PostgreSQL and Redis Unix sockets; its IPv4/IPv6 TCP and
UDP bind probes were denied, PostgreSQL exposed no TCP listener and Redis used
port 0. Mail used Rails `:test` delivery, except for the deliberate failing test
transport; no live authority, mailbox, account or network service was contacted.
GeoIP was replaced with a fictional same-country result so it did not call an
external service. CSRF protection was explicitly enabled for the journey.

Using the separately provisioned environment described in the
[upstream harness guide](../../../docs/mcp-upstream-harness.md#stock-sdk-and-pinned-application--2026-11-22):

- `pytest -q tests/test_requester_upstream.py`: **1 passed**. The feature-gated
  core example routes the real requester client to Rack through pipes and checks
  source database and intercepted-mail state.
- `pytest -q tests/test_requester_cli_upstream.py`: **1 passed**. A separate
  feature-gated fixture entrypoint runs the actual CLI dispatcher and requester
  session over pipes. The normal CLI entrypoint cannot select this transport.
- `cargo test --locked --offline -p fyi-core --lib sync::requester::tests`:
  **3 passed**; the source form parser, origin checks and follow-up query are
  exercised with all network denied.
- `cargo test --locked --offline -p fyi-cli --test requester_session_tests`:
  **2 passed**, checking the normal binary's default write gate, private input
  and invalid-origin handling without network access.
- `cargo clippy --locked --offline -p fyi-core -p fyi-cli --all-targets
  --features sdk-regression-fixture -- -D warnings` and `cargo fmt --all --
  --check`: passed with Cargo network access denied.
- The stock MCP SDK-to-upstream and CLI authority-read receipt tests each
  passed again with the current fixture; the receipt test checked saved bytes,
  result and receipt digests and rejected tampering. Its first rerun returned
  404 because the historic fixture ID was absent from this disposable database;
  a fresh stock fixture was created and selected explicitly for the passing run.
- The pinned upstream session and confirmation controller specs ran offline:
  **57 examples, 0 failures, 3 pending**. The broader controller baselines and
  formal phase checkpoint remain open.

## Limitations of the 22 November run

The pinned source accepted the same confirmation link again in a fresh session
after logout. The in-memory client rejects the same link twice in one process,
but cannot revoke it at the source. Expiry and global replay prevention are not
established. Local fingerprints also do not give durable cross-process or
atomic duplicate prevention. MFA/CAPTCHA and altered provider forms stop the
client; their user-mediated completion is not implemented. Disabled accounts,
all expiry cases, delivery recovery, classification and provider variants need
additional coverage. The stock requester forms exercised here do not accept an
outgoing attachment; the verified attachment is the inbound authority response.

The tests replace network HTTP/TLS with pipe transport and do not qualify a
hosted deployment. Requester operations are exposed through Rust and the CLI,
not MCP. The MCP authority read returns provenance rather than an acquisition
receipt. Archive shadow parity, release pinning and other cutover gates remain
open; `archive_cutover_allowed` remains `false`.

## 29 November rerun

The requester client now reserves writes in a private journal before dispatch
(`61d4c89`). The core and CLI journeys each passed against Alaveteli
`3966415f0b2a9f445fa3bb25c06eaeb75ded6609` and commonlib
`20aef7e0d18bec2b16709b5040f561d7acbc74b6`. Registration, confirmation, login,
logout, request creation, an incoming authority response, attachment download
and a requester follow-up all passed with fictional data and intercepted test
mail. The core test reopened the journal and confirmed that a new client could
not replay the same confirmation. An injected failure left delivery unconfirmed
and the private bridge verified state and mail counts. The CLI test passed after
repairing the journal path in its sandboxed child (`64b7def`).
At `3adcbba`, a second CLI process using the same journal rejected confirmation
replay before the fixture transport ran.

The pinned application also passed the official MCP SDK 1.30.0 stock scenario
and the separate CLI authority-read test. The latter checked the raw response,
canonical result, receipt and linked WACZ and rejected tampering. The five
disconnected stock SDK fixture cases passed on the same source branch, including
the opt-in MCP receipt. Engine and fixture versions were Rust 1.100.1, Python
3.15.2, Ruby 3.4.13, Bundler 2.7.2, PostgreSQL 14.25 and Redis 8.12.0. The
locked native dependencies were built privately using the previously qualified
build adjustments. Rails used only the two private Unix sockets and pipe
transport. The tracked application files and lockfile matched the pinned revisions.

The six pinned controller spec files for user, sessions, confirmation, requests,
follow-ups and uploaded responses ran in a separate disposable database under
the same socket policy. The suite reported **375 examples, zero failures and
three pending**. The pending examples are retained from upstream.

Two additional controller examples checked source confirmation age on the
same pinned application. A three-month-old fictional confirmation still worked
while its record was present. After the scheduled cleanup method removed the
record, the source rejected it and kept the fictional user unconfirmed. Both
examples passed in the isolated test database. The source currently relies on
cleanup for the tested flow. Request-time expiry and single use remain open.

The new [upstream confirmation flow](https://github.com/mysociety/alaveteli/blob/e42c7ede9eec30db51db11a2017557d2dc564212/app/controllers/users/confirmations_controller.rb)
rotates the token after use and asks new users to set a password at confirmation.
The same development revision adds a [TOTP sign-in challenge](https://github.com/mysociety/alaveteli/blob/e42c7ede9eec30db51db11a2017557d2dc564212/app/controllers/users/sessions_controller.rb).
The [token model](https://github.com/mysociety/alaveteli/blob/e42c7ede9eec30db51db11a2017557d2dc564212/app/models/post_redirect.rb)
still relies on periodic cleanup for the ordinary link's age. The full
requester journey uses `3966415`. The newer signup and confirmation still
need a CLI acceptance run before changing that pin.

## Isolated authenticator sign-in

On 29 November, the actual CLI dispatcher at `4708fbb` completed the password
and authenticator steps against Alaveteli
`e42c7ede9eec30db51db11a2017557d2dc564212` and commonlib
`33a5d4c91c9549294f2c6a653d83b00ea5689668`. The sandbox denied IP network
access and exposed only the fixture PostgreSQL and Redis Unix sockets. The app
used the test mailer and recorded zero deliveries.

The run checked the pending status, requester access denial, rejection of a
wrong code, and failure of another attempt in the same local session. A fresh
password sign-in accepted the code generated for the fictional account. The
source persisted its OTP-use timestamp, observed exactly two challenge posts,
and signed the requester out. Closing the fictional account then prevented
another sign-in or code submission. The form included an empty authenticity
token during pending sign-in. The client preserved the field as rendered.

Use the isolated upstream setup with those exact revisions and the disposable
`alaveteli_next_auth_fixture` database. Point the existing
`FYI_MCP_STOCK_*` settings at its private sockets. Run the fixture with
CPython 3.15.2 and Rust 1.100.0 already installed.

```sh
FYI_REQUESTER_AUTHENTICATOR_FIXTURE=1 .venv/bin/python -m pytest -q \
  tests/test_requester_cli_upstream.py::test_requester_cli_authenticator_against_pinned_upstream
```

The pinned session, confirmation, two-factor controller and two-factor
integration specs reported **112 examples, zero failures and three upstream
pending examples**. The newer suite verified confirmation token rotation,
rejection of a consumed confirmation token, and an expired pending sign-in.
Two additional isolated examples checked ordinary confirmation-link age.
A retained fictional link worked past the cleanup threshold. After scheduled
cleanup removed the record, the source rejected the link.
The original fictional requester journey also passed after the client change.
The CLI's newer confirmation form, request-time expiry for confirmation links,
recovery variants, delivery reconciliation, classification and deployed
requester behavior remain open.
