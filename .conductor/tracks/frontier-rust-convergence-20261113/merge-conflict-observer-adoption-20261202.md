# Source-only merge-conflict observer proposal

## Scope and task state

- [~] FR-MC01: prepare the additive read-only caller and local evidence.
- [ ] Complete final native checks, existing integration coordination and receiving-run verification before task or phase closure.

This proposal uses source `9dd711c5ee3f14d9b98ff665583c9aad5785d969`, tree
`811fb434b702ca6325b17451b6c9f9b341e16624`, on `master`. It adds only
`.github/workflows/merge-conflict-reconcile.yml` and this record.
The other-open-PR cohort is the retained census classification, not a fresh
claim that every pull request is conflict-free.

This is an additive CI task proposal under the active frontier engineering track, handed to the existing sole integration coordinator for its normal plan/issue reconciliation and merge window. No shared plan/index/metadata is changed, no archived quality track is reopened, and no source-adapter or legal/provider requirement is closed. PR #533 retains dependency/pre-commit ownership; draft PR #534 retains the solo-maintainer security plan and Qodana workflow. The observer does not send information requests, contact FOI authorities, run the Rust/Python client, or introduce a downstream source-capture transport.

## Fixed execution boundary

Both the reusable workflow reference and `standards_revision` input select
`edithatogo/repository-standards@815472862ddc38564816363f1d7d98a9a83306dd`. The exact reusable workflow is
`.github/workflows/reusable-merge-conflict-reconcile.yml`, Git blob
`8f05c4e0f48445c1c45da0027a9f3541a2dd49f2`, SHA-256
`6d88a693cd681cbe03b426679deb68c1b780948c87e8467931eca636a46c90a4`.

The caller grants `contents: read` and `pull-requests: read`, has no local steps
or checkout, and inherits no secrets. The shared job checks out only the pinned
central source without persisted credentials. It can acquire bounded public
Git objects and construct up to two isolated proposals per invocation; it has
an actual 12-minute timeout. It does not execute this repository's application
or scientific/runtime code. Remote branch/PR writes, merges, model execution,
automatic acceptance and computer-wide installation are not authorized.

PR events, default-branch pushes, eligible workflow events, a daily check and
manual invocation wake reconciliation. The self-loop guard excludes the three
central reconciliation names; serial GitHub concurrency may coalesce pending
events. No per-event delivery guarantee is inferred.

## Local qualification and ownership

Complete current file lists were checked for #533 (`e140ef6068c6`), #534 (`0e5aa910b07c`).
None contains either proposed path. The explicit broader owner described above
still controls integration; this file does not claim that role or change it.

The caller passes actionlint 1.7.12 and Zizmor 1.31.1 in offline pedantic mode,
exact canonical source/boundary comparison, and whitespace validation. The same
phase2 source qualification retained 16 negative controls covering mutable or
unknown pins, mismatched source input, write permissions, inherited secrets,
local execution, timeout, concurrency, self-loop/branch guards, duplicate YAML
keys and the shared checkout. The source's 12-minute bound was verified directly.

The existing workflow-hardening suite passed 151 cases on the base and 157 with this caller, including its six parametrized policy checks. Frontier contract validation and the offline solo-maintainer file checks also passed. No policy implementation or exception was changed.

Focused tests used CPython 3.15.2 and pytest 9.1.1/PyYAML 6.0.3 tooling.
This is scoped workflow qualification, not a full installed application or
cross-platform acceptance result. Existing test code and thresholds are unchanged.

## Remaining acceptance and rollback

The current AGENTS.md requires the normal branch-to-PR integration with 12 stable automated checks and zero mandatory approving reviews. Its settings expectation is preserved, not newly changed: the connector could read that master is protected but returned HTTP403 for the detailed branch-protection request. The offline solo-maintainer command deliberately skipped collaborator, protection, ruleset and CodeQL provider reads; those are not live verification passes. Full Rust formatting/Clippy/workspace/MSRV, Python application, coverage, security, packaging and all current required checks remain unexecuted locally and mandatory at the final published head. Cargo/rustc are unavailable here. Attach the prepared task summary as a local Git note to the actual published task commit; the current Conductor workflow does not specify remote Git-note publication. Leave task/phase completion open until their actual gates and coordinator integration are satisfied.

- [ ] Recheck the final published head, current base and exact path ownership.
- [ ] Complete the applicable native and protected checks through normal PR integration.
- [ ] Observe the receiving-default-branch workflow before declaring deployment complete.

Rollback removes only the new caller. No application data, source-adapter
cutover, native filesystem profile, archive state or external service setting
is changed by this proposal.

## Applicable context

- [AGENTS.md](https://github.com/edithatogo/fyi-cli/blob/9dd711c5ee3f14d9b98ff665583c9aad5785d969/AGENTS.md)
- [CONTRIBUTING.md](https://github.com/edithatogo/fyi-cli/blob/9dd711c5ee3f14d9b98ff665583c9aad5785d969/CONTRIBUTING.md)
- [.github/SECURITY.md](https://github.com/edithatogo/fyi-cli/blob/9dd711c5ee3f14d9b98ff665583c9aad5785d969/.github/SECURITY.md)
- [.github/CODEOWNERS](https://github.com/edithatogo/fyi-cli/blob/9dd711c5ee3f14d9b98ff665583c9aad5785d969/.github/CODEOWNERS)
- [.conductor/workflow.md](https://github.com/edithatogo/fyi-cli/blob/9dd711c5ee3f14d9b98ff665583c9aad5785d969/.conductor/workflow.md)
- [.conductor/tracks.md](https://github.com/edithatogo/fyi-cli/blob/9dd711c5ee3f14d9b98ff665583c9aad5785d969/.conductor/tracks.md)
- [.conductor/tracks/frontier-rust-convergence-20261113/spec.md](https://github.com/edithatogo/fyi-cli/blob/9dd711c5ee3f14d9b98ff665583c9aad5785d969/.conductor/tracks/frontier-rust-convergence-20261113/spec.md)
- [.conductor/tracks/frontier-rust-convergence-20261113/plan.md](https://github.com/edithatogo/fyi-cli/blob/9dd711c5ee3f14d9b98ff665583c9aad5785d969/.conductor/tracks/frontier-rust-convergence-20261113/plan.md)
