# Security advisories, required CI and local pre-commit checks

## Current state (14 November 2026)

The security page `/security/dependabot` is owner-restricted. The linked GitHub
connector cannot read its alert API. A green audit job is **not** equivalent
to zero vulnerabilities: `cargo audit` currently suppresses five RustSec
findings and `deny.toml` records 20 historical exceptions.

The canonical programme is
`/.conductor/tracks/security-advisory-remediation-20261114/`.
Issue [#325](https://github.com/edithatogo/fyi-cli/issues/325)
tracks the blocked dependency fixes. Existing exceptions expire
**14 December 2026**, unless removed earlier. They are *not* security fixes.

## What is fail-closed now?

`scripts/verify_security_exceptions.py` uses only the Python standard library.
It rejects any newly suppressed RustSec identifier, any exception missing
owner/issue/reason/expiry, an expired record, or an audit-workflow exception
absent from `deny.toml`. The frozen identifiers are explicit in the checker:
changing the JSON policy alone cannot grant a new exception.

Run:

```bash
uv run --offline --no-sync --python 3.15.2 python scripts/verify_security_exceptions.py --require-python 3.15.2
```

The required **Security Audit** job executes the same guard on Python
3.15.2 before `cargo audit` and `cargo deny`. This protects the current
baseline from additional silent suppressions and causes the job to fail
when the temporary exceptions expire. It does not remove existing risks,
and maintainers with write access can intentionally propose changes to the
checker itself; code review and protected CI still matter.

## Local pre-commit

This repository previously had no `.pre-commit-config.yaml`. It now
includes an opt-in local guard. Configure your development machine with
a **verified Python 3.15.2** environment, then:

```bash
uv run --no-sync python --version
uv run --with pre-commit pre-commit install
uv run --with pre-commit pre-commit install --hook-type pre-push
uv run --with pre-commit pre-commit run security-exception-guard --all-files
cargo install cargo-deny --locked
uv run --with pre-commit pre-commit run cargo-deny-advisories --hook-stage pre-push --all-files
```

The fast pre-commit check enforces exception policy; the optional pre-push
`cargo deny check advisories` scans the actual Rust dependency graph against
its current advisory database (subject to existing, expiring `deny.toml`
exceptions). It does **not** independently prove the suppressed risks fixed.

Installing a configuration file into the repository does **not**
automatically enable the hook in an existing clone; check
`.git/hooks/pre-commit` locally. `git commit --no-verify` can bypass a
local hook, but never the protected CI job. Gitleaks and Presidio already
run in GitHub Actions; they are **not** evidence of a locally installed
pre-commit hook.

For fast staged checks, Ruff, Rustfmt, git whitespace, actionlint and
Gitleaks are candidates for future explicit local configuration. Avoid
running full CodeQL, mutation testing or the entire Rust graph before
every commit; keep those as required or scheduled CI. No additional local
hook is claimed installed.

## Actual vulnerability remediation

The current suppressions were reduced from 20 historical RustSec entries to seven after 13 were verified as not encountered in the master 9050a664 Cargo-deny audit, and now include one synchronized time-bounded Tor transitive exception (`RUSTSEC-2026-0542`, `humantime 2.4.0` via `arti-client 0.48.0`, tracked in [#495](https://github.com/edithatogo/fyi-cli/issues/495) and expiring `2026-12-14`) while direct and `sqlx` `chrono` usage (`RUSTSEC-2026-0543`) has been eliminated by migrating the workspace to `time`. This does **not** establish that any explicitly ignored active advisory has been fixed.

The existing audit uses CLI ignores for `RUSTSEC-2023-0071`, `RUSTSEC-2024-0436`, `RUSTSEC-2026-0387`,
`RUSTSEC-2026-0459`, `RUSTSEC-2026-0370/0371/0372`, and `RUSTSEC-2026-0542`. Resolve or
remove their affected transitive dependencies using
`cargo tree -i <crate>` and lockfile evidence. For SQLite, check
malicious database/WAL admission and compatible SQLx/rusqlite versions;
for cryptography, test the p256/elliptic-curve/crypto-bigint chain; for
zbus, qualify a supported keyring dependency; for `humantime`, track
upstream `arti-client` / `tor-*` releases removing `humantime 2.4.0` (#495). Re-check all other
historical entries and remove obsolete exceptions.

The remediation target is `cargo audit` and `cargo deny` with **no
security ignores** and no applicable open Dependabot alerts. Each
dependency change needs exact-head security, tests, licence,
90% coverage, MSRV and compatibility evidence.

Qualification of every active Python CI runtime includes the separately
maintained reusable workflows. The Security Audit job and the local guard use
the repository's Python 3.15.2 pin.

### Evidence: 13 retired nonmatching entries

On master `9050a6649ebbcf48e6e2919e5bc19bbed4b4f8c0`,
[Security Audit run 43578036426](https://github.com/edithatogo/fyi-cli/actions/runs/43578036426)
(job 132396499550) emitted `advisory-not-detected` for 14 RustSec
identifiers. Thirteen **not** in the five explicit `cargo audit` ignores
were removed in follow-up [PR #455](https://github.com/edithatogo/fyi-cli/pull/455):
`RUSTSEC-2022-0093`, `RUSTSEC-2024-0344`, `RUSTSEC-2024-0363`,
`RUSTSEC-2024-0384`, `RUSTSEC-2024-0388`, `RUSTSEC-2025-0009`,
`RUSTSEC-2025-0010`, `RUSTSEC-2025-0134`, `RUSTSEC-2026-0098`,
`RUSTSEC-2026-0099`, `RUSTSEC-2026-0104`, `RUSTSEC-2026-0174`,
and `RUSTSEC-2026-0190`. The fourteenth, `RUSTSEC-2026-0387`,
remains subject to an explicit audit ignore and has **not** been retired.

This only removes stale suppressions from the recorded dependency
graph; it does **not** establish security fixes for remaining
vulnerabilities. The now-eight remaining exceptions (seven legacy plus
`RUSTSEC-2026-0542` under #495) require independent assessment and removal.
Future advisory database changes remain fail-closed through the required CI job.

## Independent security review correction — implicit cargo-audit configuration

The first review of PR #451 uncovered a **P1 fail-closed bypass**:
`.cargo/audit.toml` contained 19 implicit `advisories.ignore` entries
which were never checked by the initial guard. Four (`RUSTSEC-2025-0141`,
`RUSTSEC-2026-0002`, `RUSTSEC-2026-0097`,
`RUSTSEC-2026-0186`) were not even in the grandfathered 20-ID policy.

The guard now parses `.cargo/audit.toml` with `tomllib` and rejects
**every implicit suppression**, including otherwise grandfathered IDs,
malformed configurations or a non-list ignore value. The configuration
retains its `[advisories]` section but sets `ignore = []`.
Tests demonstrate that adding a new or an existing ID there fails.
`cargo audit` still runs with its five explicit, documented transitional
CLI ignores. Removing this hidden bypass may expose additional real
advisories; the resulting audit must be allowed to fail until those risks
are resolved. Do not restore hidden exceptions to obtain a green check.

The independent review finding is evidence of the defect, not an
automatic approval of the fix. Latest-head required Actions, review
resolution and sole-integrator merge remain mandatory.
