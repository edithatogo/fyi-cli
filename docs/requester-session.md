# Requester session for stock Alaveteli

`fyi-cli requester-session` is a separate requester-side web client. Its
forms are qualified against Alaveteli commit
`3966415f0b2a9f445fa3bb25c06eaeb75ded6609` in an isolated Rack environment.
It is not the experimental authority-import API and it is not yet qualified
against a deployed site, its TLS/routing, a fork, or its optional challenges.

Start a long-lived process with a trusted private pipe to its standard input:

```text
fyi-cli requester-session --base-url https://your-qualified-source.example --enable-writes
```

Send one JSON object per line and read one JSON response per line. Supply
credentials and confirmation URLs only through the private pipe; do not put
them in command arguments, shell history, logs or committed files. The
process keeps its cookie jar, pending draft and duplicate-attempt fingerprints
in memory and discards them on exit. A session has a one-hour, 256-request and
64 MiB cumulative response budget. Output from `read` includes the requested
correspondence, so handle that output as potentially sensitive.

The supported actions are:

| Action | Input fields besides `action` | Result |
| --- | --- | --- |
| `register` | `name`, `email`, `password`, `authorize: true` | Requests a confirmation email. A uniform source response does not establish whether an account already existed. |
| `confirm` | `confirmation_url`, `authorize: true` | Consumes a same-origin `/c/…` link and verifies a signed-in session. |
| `login` | `email`, `password` | Starts an in-memory session; failed login clears the previous local session. |
| `logout` | none | Requests source logout and clears local cookies even if the exchange fails. |
| `preview_request` | `authority`, `title`, `body` | Checks the source preview matches the submitted draft and retains it in memory. |
| `preview_followup` | `request_slug`, `incoming_id`, `body` | Checks and retains a follow-up bound to the source request and response. |
| `commit` | `authorize: true` | Sends the pending draft once and consumes it. A request returns its source slug. The result distinguishes `source_reported_sent` from `delivery_unconfirmed`. |
| `read` | `request_slug` | Returns correspondence and attachment indices with their incoming-message IDs. |
| `download` | `index`, `output` | Saves a listed attachment without clobbering an existing file and returns its SHA-256 and byte count. |

Writes are disabled unless `--enable-writes` is supplied. Registration,
confirmation and each send also require `authorize: true`; preview uses a form
POST but does not send an authority message. The command does not automatically
retry writes. It reserves an attempt before sending, so an incomplete exchange
must be reconciled with the source before another session attempts it. Local
fingerprints prevent repeated attempts only within the running process; the
pinned source rejected an exact duplicate request and the client rejected an
exact duplicate follow-up in the isolated test. This is not a durable,
cross-process idempotency guarantee.

The source can redirect after saving a message whose email failed. The client
checks the pinned source's subsequent success notice rather than treating the
redirect as proof of delivery. `delivery_unconfirmed` means the source may have
saved the message: reconcile it before attempting another send. Even a
`source_reported_sent` result is the source's report, not independent proof that
an external recipient received the email.

The pinned source accepted the same confirmation link in a fresh session after
logout. The client rejects repeating that link in one process but cannot revoke
it at the source. Treat confirmation links as secrets and do not rely on
single-use or expiry until the selected provider has fixed and qualified that
behavior. Unsupported CAPTCHA, MFA or altered forms stop the flow; this client
does not bypass or complete such challenges. Attachment downloads are limited
to 16 MiB and require a same-origin source link; delayed or redirected downloads
are rejected and are not retried automatically. Use a trusted output directory.
The pinned requester forms do not offer an outgoing attachment field; the
verified attachment handling here is for an authority response.

The isolated journey and its limits are recorded in the
[Conductor evidence](../.conductor/tracks/alaveteli-mcp-coverage-20261122/requester-journey-evidence-20261122.md).
No live account or submission is authorized by this documentation.
