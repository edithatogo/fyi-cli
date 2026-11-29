# Requester session for stock Alaveteli

`fyi-cli requester-session` is a separate requester-side web client. Its
forms are qualified against Alaveteli commit
`3966415f0b2a9f445fa3bb25c06eaeb75ded6609` in an isolated Rack environment.
The sign-in extension uses the authenticator form at `e42c7ed`. See the
[API contract inventory](api-contract-inventory.md) for coverage of deployed
sites and the separate authority-import API.

Start a long-lived process with a trusted private pipe to its standard input:

```text
fyi-cli requester-session --base-url https://your-qualified-source.example --enable-writes --write-journal data/private/requester-attempts
```

Send one JSON object per line and read one JSON response per line. Pass
credentials, confirmation URLs and authenticator codes through the private pipe
only. The process keeps its cookie jar and pending draft in memory and discards
them on exit. A session has a one-hour, 256-request and
64 MiB cumulative response budget. Output from `read` includes the requested
correspondence, so handle that output as potentially sensitive.

The supported actions are:

| Action | Input fields besides `action` | Result |
| --- | --- | --- |
| `register` | `name`, `email`, `password`, `authorize: true` | Requests a confirmation email. A uniform source response does not establish whether an account already existed. |
| `confirm` | `confirmation_url`, `authorize: true` | Consumes a same-origin `/c/…` link and verifies a signed-in session. |
| `login` | `email`, `password` | Returns `authenticated` or `authenticator_required`. A new attempt clears the previous local session. |
| `finish_login` | `code` | Submits one six-digit code from the operator through the pending session and checks that sign-in succeeded. A rejected or incomplete exchange requires a fresh `login`. |
| `logout` | none | Ends the session and clears local cookies. While an authenticator code is pending, it cancels the local sign-in. |
| `preview_request` | `authority`, `title`, `body` | Checks the source preview matches the submitted draft and retains it in memory. |
| `preview_followup` | `request_slug`, `incoming_id`, `body` | Checks and retains a follow-up bound to the source request and response. |
| `commit` | `authorize: true` | Sends the pending draft once and consumes it. A request returns its source slug. The result distinguishes `source_reported_sent` from `delivery_unconfirmed`. |
| `read` | `request_slug` | Returns correspondence and attachment indices with their incoming-message IDs. |
| `download` | `index`, `output` | Saves a listed attachment without clobbering an existing file and returns its SHA-256 and byte count. |

Writes require `--enable-writes` and a private `--write-journal` directory.
Use the same trusted directory across the operator's sessions so a restarted
process sees the earlier attempt. The parent directory must already exist.
Registration,
confirmation and each send also require `authorize: true`; preview uses a form
POST but does not send an authority message. The command does not automatically
retry writes. The client atomically creates and flushes a content-free
reservation before dispatch. Identical actions on the same origin are rejected
when a process shares that journal. The journal retains a reservation after an
incomplete exchange so another process cannot retry it automatically.

The source can redirect after saving a message whose email failed. The client
checks the pinned source's subsequent success notice rather than treating the
redirect as proof of delivery. `delivery_unconfirmed` means the source may have
saved the message: reconcile it before attempting another send. Even a
`source_reported_sent` result is the source's report, not independent proof that
an external recipient received the email.

The pinned source accepted the same confirmation link in a fresh session after
logout. The shared journal blocks replay through participating clients. Treat
the link as a secret until the provider qualifies server-side single-use and
expiry. CAPTCHA and other unsupported challenge forms stop the flow. Attachment downloads are limited
to 16 MiB and require a same-origin source link; delayed or redirected downloads
are rejected and are not retried automatically. Use a trusted output directory.
The pinned requester forms do not offer an outgoing attachment field; the
verified attachment handling here is for an authority response.

The isolated journey and its limits are recorded in the
[Conductor evidence](../.conductor/tracks/alaveteli-mcp-coverage-20261122/requester-journey-evidence-20261122.md).
No live account or submission is authorized by this documentation.
