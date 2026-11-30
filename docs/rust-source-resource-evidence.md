# Public source-resource evidence

`fetch-source-resource` acquires one explicitly selected, unauthenticated
Alaveteli request JSON, page, attachment or authority feed. It writes a raw
entity, canonical result, acquisition receipt, WACZ and receipt-to-WARC link
to fresh files. The command acquires one source response.

```sh
fyi-cli fetch-source-resource /request/example/response/5/attach/1/document.pdf \
  --kind attachment --base-url https://example.org \
  --raw-file evidence/attachment.raw --result-file evidence/attachment-result.json \
  --receipt evidence/attachment-receipt.json --wacz evidence/attachment.wacz \
  --archive-link evidence/attachment-link.json \
  --shared-rate-limit-db source-pacing.db

fyi-cli verify-acquisition-receipt evidence/attachment-receipt.json \
  --raw-file evidence/attachment.raw --result-file evidence/attachment-result.json \
  --wacz evidence/attachment.wacz --archive-link evidence/attachment-link.json
```

Request JSON paths have the form `/request/<url-title>.json`, and request-page
paths have the form `/request/<url-title>`. In stock Alaveteli a numeric URL
title identifies the request by its public URL. Attachment paths must be
under `/request/…/attach/…` or `/attachments/`; HTML attachment conversions
are excluded. Only the attachment query `cookie_passthrough=1` is accepted,
and query values are redacted in the receipt and WARC target URL. Use
`--kind authority-feed /feed/body/<slug>` for a public authority feed. The slug
accepts 1–128 ASCII letters, digits, hyphens or underscores. Feed capture
retains the response as bytes without parsing XML or following entries. Paths
must be root-relative and same-origin, without credentials, fragments, encoded path
separators or traversal. The client requests identity encoding, does not decode
response bodies, follow redirects, reuse cached responses or retry. JSON,
page and feed bodies are limited to 16 MiB. Attachment bodies are limited to
50 MiB. The filesystem SQLite limiter provides shared pacing.
Pass `--max-response-bytes` with a positive integer to apply a lower cap for
a single response. The receipt records the effective limit. An oversized body
produces no evidence files.

A complete response other than HTTP 200, including a redirect or unsolicited
partial response, is retained as a failed receipt
and WACZ and the command returns an error. Incomplete exchanges produce no
receipt. The WARC writer reconstructs HTTP framing and retains only permitted
response headers; it does not preserve `Location`, follow redirect chains or
establish that the body is safe to publish. Captured pages and attachments can
contain private information. Use private operator-owned directories; output
preflight is not a directory-handle guarantee against every filesystem race.
The five output files are not published as a single transaction.

This is an individual-resource primitive. Automatic discovery, composite
capture, event and attachment projection, downstream parity and cutover remain
separate gates.
