# Tracks Registry

This file tracks all major tracks for the project. Each track has its own detailed plan in its respective folder.

---

## Active frontier convergence tracks

- [~] **Track: security-advisory-remediation-20261114**
  *Link: [./tracks/security-advisory-remediation-20261114/](./tracks/security-advisory-remediation-20261114/)*
  *Issue: [#325](https://github.com/edithatogo/fyi-cli/issues/325).*
  *PR #455 removed 13 obsolete RustSec exceptions on the guard branch. PR #451 brought the retirement and required guard to `master` (`30d836a`). Eight time-bounded exceptions are active at `951e008`, including the `humantime` exception added in #497. Owner-verified alert inventory, remaining remediation and unsuppressed audit acceptance are open. [Retirement evidence](./tracks/security-advisory-remediation-20261114/plan.md#retirement-of-13-stale-exceptions)*
  *Integration: FYI-CLI — Issue fixes and PR merges is sole merge coordinator.*

- [~] **Track: rust-mcp-tui-implementation**
  *Link: [./tracks/rust-mcp-tui-implementation/](./tracks/rust-mcp-tui-implementation/)*
  *Scope: existing combined CLI/MCP/TUI track; no replacement track.*
  *The read-only local adapter, CLI launch and terminal lifecycle merged in PR #448 (`c12a023`). Hosted tests include real Linux PTY execution. [TUI evidence](./tracks/rust-mcp-tui-implementation/tui-acceptance-evidence.md#final-pr-verification-and-merge)*
  *Manual terminal and assistive-technology checks, >30 FPS and <20 MB RAM measurements, and verification with actual timeline data remain open. [Runtime acceptance procedure](../docs/tui-runtime-acceptance.md)*

- [~] **Track: frontier-rust-convergence-20261113**
  *Link: [./tracks/frontier-rust-convergence-20261113/](./tracks/frontier-rust-convergence-20261113/)*
  *Status: specification and plan committed; implementation not yet verified.*
  *Scope: evidence provenance, statutory rules, provider contracts, grounded agents, reproducible transformation, legacy Python to Rust migration, Python >=3.15 and Rust MSRV 1.99 compatibility gates, maximal risk-based single-developer CI, and Conductor repair.*
  *Dependency: existing source-adapter-boundary-20260812 track (#309, #310–#314), not a replacement for it. Reconcile PR #402 before altering completed-track status.*

- [x] **Track: test-acceleration-20261113**
  *Link: [./tracks/test-acceleration-20261113/](./tracks/test-acceleration-20261113/)*
  *Issue: [#322](https://github.com/edithatogo/fyi-cli/issues/322).*
  *Description: Bounded local test-acceleration profiles (slow marker, pytest-xdist, pytest-testmon, bounded mutation triage, VCR evaluation, immutable/in-memory fixtures, sysmon measurement, Freezegun decision); full CI suite remains authoritative.*

- [x] **Track: solo-maintainer-security-20261113**
  *Link: [./tracks/solo-maintainer-security-20261113/](./tracks/solo-maintainer-security-20261113/)*
  *Issue: [#281](https://github.com/edithatogo/fyi-cli/issues/281).*
  *Parent: [#282](https://github.com/edithatogo/fyi-cli/issues/282) (quality frontier umbrella).*
  *Description: Solo-maintainer security — additive ruleset blocking force-push/deletion (`solo-maintainer-default-branch`, id 27191113), canonical AGENTS.md context, one-command validation with committed drift receipt, Renovate preset inheritance, Codecov OIDC verification.*

---

## Active cross-repository tracks

- [~] **Track: source-adapter-boundary-20260812**
  *Link: [./tracks/source-adapter-boundary-20260812/](./tracks/source-adapter-boundary-20260812/)*
  *Issue: [#309](https://github.com/edithatogo/fyi-cli/issues/309), upstream of [fyi-archive #370](https://github.com/edithatogo/fyi-archive/issues/370).*
  *Child issues: [#310](https://github.com/edithatogo/fyi-cli/issues/310) receipt contract, [#311](https://github.com/edithatogo/fyi-cli/issues/311) CDX discovery (closed), [#312](https://github.com/edithatogo/fyi-cli/issues/312) Wayback replay, [#313](https://github.com/edithatogo/fyi-cli/issues/313) source health/pacing, [#314](https://github.com/edithatogo/fyi-cli/issues/314) historical index.*
  *Description: Make fyi-cli the exclusive receipt-producing network boundary for Alaveteli, Internet Archive, Wayback replay, source health, and approved external indexes.*
  *Current receipt increment: [PR #488](https://github.com/edithatogo/fyi-cli/pull/488) (`e59b6ff`) merged with complete request-failure evidence and incremental sync checkpoint lineage; full network-entrypoint coverage and downstream cutover remain open.*
  *Offline replay qualification merged in PR #489 (`428ad00`) with bounded checkpoint publication, one attempt per exchange and successful Linux, macOS and Windows checks. [Replay evidence](./tracks/source-adapter-boundary-20260812/replay-qualification-20261117.md#verification-and-review)*
  *One synthetic Wayback handoff preserved the receipt and exact encoded response through the local archive package and its indexed WARC/WACZ readback. Production coverage, release pinning, authorized smoke and downstream parity remain open. [Offline handoff evidence](./tracks/source-adapter-boundary-20260812/replay-qualification-20261117.md#offline-wayback-archive-handoff) · [Cutover gates](./tracks/source-adapter-boundary-20260812/plan.md#integration)*
  *PR #509 (`6495285`) added receipt-linked WARC/WACZ capture to Rust Wayback replay. The [upstream API coverage reconciliation](../docs/api-contract-inventory.md) remains open; cutover is disabled.*
  *The offline Alaveteli seed handoff merged in FYI CLI #519 (`12be1689`) and FYI Archive #448 (`12de4fe`). Archive `main` CI passed with the pinned Rust commands. The one-case shadow passed local rollback and exposed attachment and checkpoint mismatches. [Evidence](./tracks/source-adapter-boundary-20260812/offline-archive-seed-20261127.md)*

---

## Completed Tracks

- [x] **Track: quality-frontier-testing-cicd-20261113** (COMPLETED 2026-11-14; archived)
  *Link: [./archive/quality-frontier-testing-cicd-20261113/](./archive/quality-frontier-testing-cicd-20261113/)*
  *Issue: [#280](https://github.com/edithatogo/fyi-cli/issues/280) (already closed; initial quality implementation #414; verified close-out #433/#437).*
  *Parent: [#282](https://github.com/edithatogo/fyi-cli/issues/282) (quality frontier umbrella).*
  *Warranted gaps: DST, MT, Contract.*
  *CI gaps: pinned_actions, dependency_review, workflow_lint.*
  *Description: Close warranted testing and CI/CD gaps — deterministic simulation testing, mutation testing, contract testing, pinned actions, dependency review, and workflow linting.*
  *Evidence: [acceptance record](./archive/quality-frontier-testing-cicd-20261113/acceptance-evidence.md); PR #437 merged as `78e62066cc823659593034cc9f23f69ab9a5f6d9`; exact final-head checks and branch pruning verified.*

- [x] **Track: integrate-fyi-cli-history** (COMPLETED 2026-03-08)
  *Link: [./tracks/integrate-fyi-request-system-history/](./tracks/integrate-fyi-request-system-history/)*
  *Description: Migrate and integrate accumulated FYI request system work from versioned zip archives (v1-v14) into this repository, preserving provenance and using v14 as canonical source.*
  *Test Results: 30/30 passed*
  *Commit: 578ee4e*

- [x] **Track: improve-test-coverage** (COMPLETED 2026-03-08)
  *Link: [./archive/improve-test-coverage/](./archive/improve-test-coverage/)*
  *Description: Improve test coverage from 62% to 80%, fix all linting and type checking errors.*
  *Results: 80% coverage achieved, 135 linting errors fixed, 3 type errors fixed, 131 tests passing*
  *Status: TARGET ACHIEVED ✅*

- [x] **Track: testing-infrastructure** (COMPLETED 2026-03-09)
  *Link: [./archive/testing-infrastructure_20260309/](./archive/testing-infrastructure_20260309/)*
  *Description: Comprehensive testing improvements: E2E CLI tests, API contract tests, mutation testing, and integration test fixes.*
  *Target: 280+ tests, >80% mutation score, 90+ maturity score*
  *Results: 280 tests achieved, 36 API contract tests added, 22 E2E tests added, mutation testing infrastructure ready*
  *Status: TARGET ACHIEVED*

- [x] **Track: security-hardening** (COMPLETED 2026-03-09)
  *Link: [./archive/security-hardening/](./archive/security-hardening/)*
  *Description: Comprehensive security hardening: encryption, credentials, sessions, audit logging, data retention, input validation, security headers.*
  *Target: 8 security phases, 200+ tests, security documentation*
  *Results: 8/8 phases complete, 243 tests passing, 6/6 security verifications passing*
  *Status: TARGET ACHIEVED*

- [x] **Track: webapp-coverage-95** (COMPLETED 2026-06-15)
  *Link: [./tracks/webapp-coverage-95/](./tracks/webapp-coverage-95/)*
  *Description: Achieve test coverage of >=95% on the webapp.py module.*
  *Results: 96% coverage achieved, all phases complete, documentation updated*
  *Status: TARGET ACHIEVED*

- [x] **Track: rust-core-migration** (COMPLETED 2026-06-15)
  *Link: [./tracks/rust-core-migration/](./tracks/rust-core-migration/)*
  *Description: Rust Rewrite Phase 1 - Core API contracts, secure database, encryption, and Tor networking layer.*
  *Results: Handshake API contracts, SQLite async connection pool and migrations, AES-256-GCM plus keyring and zeroize, SOCKS5 Tor proxy.*
  *Status: TARGET ACHIEVED*

- [x] **Track: rust-quality-hardening** (COMPLETED 2026-06-15)
  *Link: [./tracks/rust-quality-hardening/](./tracks/rust-quality-hardening/)*
  *Description: Rust Rewrite Phase 3 - Quality verification using proptest, cargo-mutants, profiling, and coverage auditing.*
  *Results: proptest generative tests, wiremock integration CLI tests, cargo-mutants configuration, dhat heap profiling integration.*
  *Status: TARGET ACHIEVED*

- [x] **Track: rust-cicd-publishing** (COMPLETED 2026-06-15)
  *Link: [./tracks/rust-cicd-publishing/](./tracks/rust-cicd-publishing/)*
  *Description: Rust Rewrite Phase 4 - CI/CD pipeline setup, cross-compilation packaging (cargo-dist), and Crates.io/registry publishing.*
  *Results: clippy/fmt/audit/coverage GitHub Actions, cross-platform release workflow, Homebrew and Chocolatey manifest templates.*
  *Status: TARGET ACHIEVED*

- [x] **Track: research-grade-quality** (COMPLETED 2026-06-15)
  *Link: [./archive/research-grade-quality/](./archive/research-grade-quality/)*
  *Description: Achieve research-grade quality standards: >95% test coverage, mutation testing, load testing, hypothesis testing, and TypeScript migration preparation.*
  *Results: >95% test coverage (96%), >90% mutation score (91%), load-testing scenarios fully implemented, performance baseline established.*
  *Status: TARGET ACHIEVED*

- [x] **Track: nextjs-web-dashboard** (COMPLETED 2026-06-30)
  *Link: [./archive/nextjs-web-dashboard/](./archive/nextjs-web-dashboard/)*
  *Description: Built a modern Next.js web interface with interactive charting, TailwindCSS, MCP-backed request management, search/filtering, bulk actions, responsive layouts, and accessibility improvements.*
  *Status: TARGET ACHIEVED*

- [x] **Track: mfa-authentication-layer** (COMPLETED 2026-06-30)
  *Link: [./archive/mfa-authentication-layer/](./archive/mfa-authentication-layer/)*
  *Description: Implemented Multi-Factor Authentication (MFA) via TOTP tokens inside the security engine to guard credential access, CLI management commands, TUI visibility, and MCP tool exposure.*
  *Status: TARGET ACHIEVED*

- [x] **Track: bulk-site-enumeration** (COMPLETED — fyi-archive capability)
  *Link: [./archive/bulk-site-enumeration/](./archive/bulk-site-enumeration/)*
  *Description: Full-corpus discovery of fyi.org.nz via advanced-search Atom/JSON feeds (date-windowed, paginated) + optional sequential-ID gap backfill. Enables the fyi-archive historical seed.*
  *Consumer: fyi-archive `historical_seed_orchestration_20260627`.*

- [x] **Track: faithful-archive-capture** (COMPLETED — fyi-archive capability)
  *Link: [./archive/faithful-archive-capture/](./archive/faithful-archive-capture/)*
  *Description: Faithful per-request capture (JSON + rendered HTML + attachment binaries) written as WARC 1.1 records packaged into WACZ, with content-addressed attachment dedup. The archival source of truth.*
  *Consumer: fyi-archive `historical_seed_orchestration_20260627`.*

- [x] **Track: archival-content-diff** (COMPLETED — fyi-archive capability)
  *Link: [./archive/archival-content-diff/](./archive/archival-content-diff/)*
  *Description: Content-addressed change detection (added/updated/removed by SHA-256 of the captured JSON) → latest_changes.json. Powers the fyi-archive prospective daily sync. Read-only; distinct from the tracker-focused offline-sync-engine.*
  *Consumer: fyi-archive `prospective_sync_orchestration_20260627`.*

- [x] **Track: archive-health-doctor** (COMPLETED — fyi-archive capability)
  *Link: [./archive/archive-health-doctor/](./archive/archive-health-doctor/)*
  *Description: Archive health reporting (freshness, coverage gaps, raw record counts) consumed by fyi-archive's doctor/parity CI.*
  *Consumer: fyi-archive `observability_quality_20260627`.*

- [x] **Track: offline-sync-engine** (COMPLETED 2026-06-30)
  *Link: [./archive/offline-sync-engine/](./archive/offline-sync-engine/)*
  *Description: Design a SQLite sync service to handle periodic database caching, OIA request tracking, and conflict reconciliation with the upstream FYI API.*
  *Status: TARGET ACHIEVED*

- [x] **Track: release-readiness-audit-20260630** (COMPLETED 2026-06-30)
  *Link: [./archive/release-readiness-audit-20260630/](./archive/release-readiness-audit-20260630/)*
  *Description: Reconcile release readiness, packaging, documentation, and CI state for the current Rust-first FYI CLI.*
  *Status: TARGET ACHIEVED*

- [x] **Track: api-contract-hardening-20260630** (COMPLETED 2026-06-30)
  *Link: [./archive/api-contract-hardening-20260630/](./archive/api-contract-hardening-20260630/)*
  *Description: Hardened FYI/Alaveteli API contracts, error handling, and live-safe integration boundaries.*
  *Status: TARGET ACHIEVED*

- [x] **Track: load-testing-baseline** (COMPLETED)
  *Link: [./tracks/load-testing-baseline/](./tracks/load-testing-baseline/)*
  *Description: Establish performance baselines and load testing infrastructure for the FYI request system.*
  *Status: TARGET ACHIEVED*

- [x] **Track: mutation-testing-execution** (COMPLETED)
  *Link: [./tracks/mutation-testing-execution/](./tracks/mutation-testing-execution/)*
  *Description: Execute mutation testing on the codebase to verify test effectiveness and achieve greater than 90% mutation score.*
  *Status: TARGET ACHIEVED*

- [x] **Track: jurisdiction-abstraction-core** (COMPLETED 2026-07-08, PR #126)
  *Issue: #38 (closed)*
  *Link: [./tracks/jurisdiction-abstraction-core/](./tracks/jurisdiction-abstraction-core/)*
  *Description: Instance registry, FoiProvider trait, capabilities model, DB instance_id migration, config + --instance CLI/MCP surface.*
  *Status: TARGET ACHIEVED*

- [~] **Track: i18n-localization-framework** (IN PROGRESS 2026-11-14; Fluent PR #436, typed-letter PR #447 and terminology PR #450 merged; original acceptance incomplete)
  *Issue: [#39](https://github.com/edithatogo/fyi-cli/issues/39) (open)*
  *Link: [./tracks/i18n-localization-framework/](./tracks/i18n-localization-framework/)*
  *Description: fluent-rs i18n, locale-aware templates, terminology map, working-day/deadline engine + holiday calendars.*
  *Status: Automated message/template/terminology contracts delivered; PR #491 adds 37 source-checked 2026 NZ/AU/UK calendars and strict contribution evidence. Statutory rules, broader calendar/human legal review, external overrides and measured performance remain open. See the existing track's acceptance-evidence.md; archive_allowed=false.*

- [x] **Track: jurisdiction-au-righttoknow** (COMPLETED 2026-07-08, PR #126)
  *Issue: #40 (closed)*
  *Link: [./tracks/jurisdiction-au-righttoknow/](./tracks/jurisdiction-au-righttoknow/)*
  *Description: Onboard righttoknow.org.au: instance entry, FOI Act metadata, authority taxonomy, AU templates, discovery/archive parity, live-safe tests.*
  *Status: TARGET ACHIEVED*

- [x] **Track: jurisdiction-uk-whatdotheyknow** (COMPLETED 2026-07-08, PR #126)
  *Issue: #41 (closed)*
  *Link: [./tracks/jurisdiction-uk-whatdotheyknow/](./tracks/jurisdiction-uk-whatdotheyknow/)*
  *Description: Onboard whatdotheyknow.com (FOIA 2000); proves the pattern a second time; scale/rate-limit hardening for a large corpus.*
  *Status: TARGET ACHIEVED*

- [x] **Track: jurisdiction-english-alaveteli-fleet** (COMPLETED 2026-07-08, PR #126)
  *Issue: #42 (closed)*
  *Link: [./tracks/jurisdiction-english-alaveteli-fleet/](./tracks/jurisdiction-english-alaveteli-fleet/)*
  *Description: Remaining English Alaveteli instances (e.g. Ireland, other en deployments), community-tier onboarding + catalog automation.*
  *Status: TARGET ACHIEVED*

- [x] **Track: jurisdiction-global-i18n-rollout** (COMPLETED 2026-07-08, PR #126)
  *Issue: #43 (closed)*
  *Link: [./tracks/jurisdiction-global-i18n-rollout/](./tracks/jurisdiction-global-i18n-rollout/)*
  *Description: Non-English instances (Germany/FragDenStaat, France, Spain, etc.), full i18n, GDPR/PII handling per locale.*
  *Status: TARGET ACHIEVED*

- [x] **Track: multi-jurisdiction-security-hardening** (COMPLETED 2026-07-08, PR #126)
  *Issue: #44 (closed)*
  *Link: [./tracks/multi-jurisdiction-security-hardening/](./tracks/multi-jurisdiction-security-hardening/)*
  *Description: SSRF prevention, credential isolation, GDPR/PII, supply chain (cargo-deny/audit, SBOM, sigstore/cosign), Tor isolation, fuzzing, threat model.*
  *Status: TARGET ACHIEVED*

---

## Active Tracks

- [~] **Track: Alaveteli MCP coverage and requester journeys**
  *Link: [./tracks/alaveteli-mcp-coverage-20261122/](./tracks/alaveteli-mcp-coverage-20261122/index.md)*
  *Description: Source-backed MCP fixtures, requester lifecycle, authority-read receipt integration and existing archive cutover gates.*
  *Status: Stock MCP and CLI authority-read receipt paths have isolated pinned-upstream evidence. The fictional Rust/CLI requester journey covers account, request, response, attachment and follow-up. MCP attachments are bound to prepared digests; explicit stock state changes are blocked pending server-enforced atomicity. Source confirmation replay and remaining phase/cutover gaps keep the track open. [Executable plan](./tracks/alaveteli-mcp-coverage-20261122/plan.md) · [Requester evidence](./tracks/alaveteli-mcp-coverage-20261122/requester-journey-evidence-20261122.md) · [Workflow map](./tracks/alaveteli-mcp-coverage-20261122/workflow-map.md).*

- [~] **Track: fyi-api-coverage-audit** (REOPENED IN CONDUCTOR 2026-11-22; historical PR #126)
  *Issue: #37 (historically closed; GitHub state unchanged)*
  *Link: [./tracks/fyi-api-coverage-audit/](./tracks/fyi-api-coverage-audit/)*
  *Description: Reconcile Alaveteli account and API coverage against pinned upstream, Rust, Python and MCP evidence.*
  *Status: Contract and redaction reconciled (`20360fc`); one bounded upstream authority read has socket-free Rust tests (`d9a13dd`). CLI/MCP integration, upstream writes and requester journeys remain open. [Coverage contract](../docs/api-contract-inventory.md)*

- [x] **Track: registry-blocker-monitor** (COMPLETED 2026-07-11, PR #190)
  *GitHub issue: [#32](https://github.com/edithatogo/fyi-cli/issues/32)*
  *Link: [./tracks/registry-blocker-monitor-20260711/](./tracks/registry-blocker-monitor-20260711/)*
  *Description: Read-only scheduled monitor for external registry onboarding state with fingerprinted issue evidence.*
  *Priority: high*
  *Results: Weekly/manual monitor polls Smithery, official MCP Registry, and GitHub curated onboarding; comments on #32 only when evidence changes.*

- [x] **Track: au-rtk-live-smoke** (COMPLETED 2026-07-11, PR #187)
  *GitHub issue: [#136](https://github.com/edithatogo/fyi-cli/issues/136)*
  *Link: [./tracks/au-rtk-live-smoke-20260711/](./tracks/au-rtk-live-smoke-20260711/)*
  *Description: Opt-in bounded RightToKnow discovery and read-only capture smoke sensor.*
  *Priority: high*
  *Results: Default-off one-page discovery and at-most-five capture sensor with byte/runtime caps; live verification recorded external HTTP 403 before capture.*

- [x] **Track: au-rtk-body-discovery** (COMPLETED 2026-07-11, PR #186)
  *GitHub issue: [#135](https://github.com/edithatogo/fyi-cli/issues/135)*
  *Link: [./tracks/au-rtk-body-discovery-20260711/](./tracks/au-rtk-body-discovery-20260711/)*
  *Description: Emit stable JSONL AU RightToKnow body records with normalized tags and named shared rate limiting.*
  *Priority: high*
  *Results: Stable JSONL body records with normalized tags, malformed-input recovery, named shared limiter, and provenance-preserving JSON mode.*

- [~] **Track: remote-mcp-observability-security** (IN PROGRESS; bounded MCP dispatch increment #460, source/platform acceptance open)
  *GitHub parent: [#169](https://github.com/edithatogo/fyi-cli/issues/169)*
  *GitHub issue: [#172](https://github.com/edithatogo/fyi-cli/issues/172)*
  *Link: [./tracks/remote-mcp-observability-security-20260711/](./tracks/remote-mcp-observability-security-20260711/)*
  *Description: Default-deny capability policy, kill switch, circuit breaker, redacted audit/trace/metrics, and operator controls for remote MCP operations.*
  *Priority: critical*

- [~] **Track: remote-mcp-read-surface** (IN PROGRESS 2026-11-17; read contract implemented in PR #494 at `0f80180`; all required/platform checks passed; manual review checkpoint and merge pending)
  *GitHub parent: [#169](https://github.com/edithatogo/fyi-cli/issues/169)*
  *GitHub issue: [#170](https://github.com/edithatogo/fyi-cli/issues/170)*
  *Link: [./tracks/remote-mcp-read-surface-20260711/](./tracks/remote-mcp-read-surface-20260711/)*
  *Description: Opt-in read-only remote health, version, search, request, authority, and feed MCP tools backed by SyncClient.*
  *Dependencies: remote-mcp-observability-security*
  *Priority: high*

- [~] **Track: remote-mcp-contract-harness** (IN PROGRESS 2026-11-17; reproducible fixture, mutation and platform harness verified in PR #493; original source acceptance remains open)
  *GitHub parent: [#169](https://github.com/edithatogo/fyi-cli/issues/169)*
  *GitHub issue: [#173](https://github.com/edithatogo/fyi-cli/issues/173)*
  *Link: [./tracks/remote-mcp-contract-harness-20260711/](./tracks/remote-mcp-contract-harness-20260711/)*
  *Description: Executable MCP catalogue/exchange fixtures, official SDK stdio/HTTP and synthetic upstream contracts, private errors, bounded confirmations and measured local budgets. PR #493 verifies the shared v1 corpus, generated state/pagination/path/privacy contracts, all 15 targeted security mutations and six platform/compiler stdio cells at an exact implementation checkpoint. Production malformed-feed/cache/raw-transfer guarantees, immutable attachment/state behavior and broader platform qualification remain open; see acceptance-evidence.md in the existing track.*
  *Dependencies: remote-mcp-observability-security, remote-mcp-read-surface*
  *Priority: high*

- [~] **Track: remote-mcp-write-governance** (IN PROGRESS 2026-11-15; durable journal #457; original attachment/state/platform acceptance incomplete)
  *GitHub parent: [#169](https://github.com/edithatogo/fyi-cli/issues/169)*
  *GitHub issue: [#171](https://github.com/edithatogo/fyi-cli/issues/171)*
  *Link: [./tracks/remote-mcp-write-governance-20260711/](./tracks/remote-mcp-write-governance-20260711/)*
  *Description: Explicitly enabled prepare/commit remote writes with protected credentials, bounded durable replay/audit, attachment bounds and client state preflight. Immutable attachment bytes, atomic upstream state changes and full platform/runtime acceptance remain open; the track is not archived.*
  *Dependencies: remote-mcp-observability-security, remote-mcp-read-surface, remote-mcp-contract-harness*
  *Priority: high*

- [x] **Track: resource-aware-autonomous-agent** (COMPLETED 2026-07-10)
  *Link: [./tracks/resource-aware-autonomous-agent/](./tracks/resource-aware-autonomous-agent/)*
  *Description: Refactor fyi-cli from a passive scraper into a production-grade, resource-aware autonomous agent: RateLimit-* / Retry-After header interception, adaptive bandwidth scaling, local load memory, plan-and-solve reflection, framework-ready core loop, and mandatory contactable User-Agent hygiene for sustainable use of volunteer Alaveteli instances (FYI.org.nz and peers).*
  *Priority: high*
  *Dependencies: upstream-alaveteli-engagement, jurisdiction-abstraction-core, api-contract-hardening-20260630, multi-jurisdiction-security-hardening*
  *Results: Rust GNU suite 152 passed; Python suite 604 passed with 1 opt-in smoke skipped; focused Python coverage 90%; identity, guardrails, RateLimit/Retry-After, adaptive pacing, load memory, plan reflection, cache, trace, and documentation close-out verified.*

- [x] **Track: alaveteli-bot-contract** (COMPLETED 2026-07-10 — fork-local + focused paired contract)
  *GitHub parent: [#140](https://github.com/edithatogo/fyi-cli/issues/140)*
  *Paired Alaveteli parent: [#23](https://github.com/edithatogo/alaveteli/issues/23)*
  *Link: [./tracks/alaveteli_bot_contract_20260710/](./tracks/alaveteli_bot_contract_20260710/)*
  *Description: Deliver the fyi-cli side of traceable identity, back-pressure handling, conditional caching, and bounded bulk-export interoperability with the fork-local Alaveteli sustainability contract.*
  *Dependencies: resource-aware-autonomous-agent, api-contract-hardening-20260630*
  *Results: fyi-cli identity, guardrails, back-pressure, caching, bounded bulk, offline harness, and 100% endorsed-route coverage complete; paired focused contract workflow 29075190333 passed 13/13 examples. Full Alaveteli baseline maintenance and upstream work remain deferred.*

- [x] **Track: endorsed-client-route** (COMPLETED 2026-07-10 — fork-local evidence package; upstream submission disabled)
  *GitHub issue: [#148](https://github.com/edithatogo/fyi-cli/issues/148)*
  *Link: [./tracks/endorsed-client-route-20260710/](./tracks/endorsed-client-route-20260710/)*
  *Description: Prepare an evidence-backed, opt-in, sysadmin-controlled CLI/MCP route intended to reduce accidental Alaveteli overload before any upstream issue or PR is opened.*
  *Dependencies: alaveteli-bot-contract, resource-aware-autonomous-agent*
  *Results: Rust/Python/MCP fail-closed route, threat model, fixtures, runbook, operator status, 100% route coverage, and focused paired contract evidence complete; no upstream issue or PR opened by policy.*

- [~] **Track: ai-plugin-registry-submissions_20260712**
  *Link: [./tracks/ai-plugin-registry-submissions_20260712/](./tracks/ai-plugin-registry-submissions_20260712/)*
  *GitHub issue: [#193](https://github.com/edithatogo/fyi-cli/issues/193); children [#197](https://github.com/edithatogo/fyi-cli/issues/197), [#198](https://github.com/edithatogo/fyi-cli/issues/198)*
  *Description: Prepare, submit, verify, and monitor fyi-mcp across Codex, Anthropic/Claude, MCP directories, and community catalogs.*

- [~] **Track: package-registry-submissions_20260712**
  *Link: [./tracks/package-registry-submissions_20260712/](./tracks/package-registry-submissions_20260712/)*
  *GitHub issue: [#194](https://github.com/edithatogo/fyi-cli/issues/194); child [#202](https://github.com/edithatogo/fyi-cli/issues/202)*
  *Description: Local packaging contracts and review packets complete; native qualification, release ownership and external submissions remain blocked under #194.*

- [~] **Track: foi-platform-landscape_20260712**
  *Link: [./tracks/foi-platform-landscape_20260712/](./tracks/foi-platform-landscape_20260712/)*
  *GitHub issue: [#195](https://github.com/edithatogo/fyi-cli/issues/195); child [#199](https://github.com/edithatogo/fyi-cli/issues/199)*
  *Description: Map non-Alaveteli FOI request platforms and rank safe integration opportunities.*
  *Reconciliation: PR #492 adds six raw research fingerprints, a guarded Rust documentation observer and offline receipt-bound drift checks. Live observer qualification remains open because direct DNS is unavailable in the execution environment; research captures explicitly record their managed-proxy provenance. #199 is complete.*

- [x] **Track: foi-adapter-pilots_20260712** (COMPLETED 2026-07-28)
  *Link: [./tracks/foi-adapter-pilots_20260712/](./tracks/foi-adapter-pilots_20260712/)*
  *GitHub issue: [#196](https://github.com/edithatogo/fyi-cli/issues/196); children [#200](https://github.com/edithatogo/fyi-cli/issues/200), [#201](https://github.com/edithatogo/fyi-cli/issues/201), [#203](https://github.com/edithatogo/fyi-cli/issues/203)*
  *Description: Implement safe read-only MuckRock and FragDenStaat pilots, then evaluate FOIA.gov and USCIS.*

## Additional tracks

- [x] **Track: python-security-quality-fuzzing-20260813** (COMPLETED 2026-11-13, PR #390)
  *Link: [./tracks/python-security-quality-fuzzing-20260813/](./tracks/python-security-quality-fuzzing-20260813/)*
  *Description: Explicit Hypothesis PR gating plus bounded Atheris coverage-guided fuzzing and Python security/quality checks.*
  *Status: Hosted PR checks passed, including Python Security and Quality, Atheris, Workspace Tests and Security Audit. Python minimum raised to 3.11 with a zero-vulnerability pip-audit baseline. `offline-ai-security` remains infrastructure-blocked because its self-hosted runner is unavailable; it is not a required check.*

- [x] **Track: bleeding-edge-features** (COMPLETED 2026-07-09 — repo-side foundations)
  *Issue: #46*
  *Link: [./archive/bleeding-edge-features/](./archive/bleeding-edge-features/)*
  *Description: Prioritized R&D backlog: AI request drafting, semantic search, deadline engine, federation, adapter SDK, signed provenance, MCP resources, offline PWA.*
  *Results: Core modules + CLI/MCP experimental wiring + feature flags/notifications + bleeding-edge docs. Production LLM/OCR/sigstore/full PWA deferred.*
  *Status: TARGET ACHIEVED (repo-side foundations)*

- [x] **Track: registry-distribution-expansion** (COMPLETED 2026-07-09 — repo-side)
  *Issue: #45*
  *Link: [./archive/registry-distribution-expansion/](./archive/registry-distribution-expansion/)*
  *Description: Registry matrix expansion (MCP catalogs, package managers, container registries) + submission automation.*
  *Results: Packaging drafts for major managers; MCP catalog packages; GHCR multi-arch workflow; matrix + INSTALL + release multi-registry docs; packaging asset CI gate. External live publishes + #26/#32 deferred.*
  *Status: TARGET ACHIEVED (repo-side)*

- [x] **Track: upstream-alaveteli-engagement** (COMPLETED 2026-07-09)
  *Link: [./tracks/upstream-alaveteli-engagement/](./tracks/upstream-alaveteli-engagement/)*
  *Description: Document etiquette norms, capability findings, and ready-to-post Alaveteli outreach drafts.*
  *Deliverables: `docs/upstream-relations.md`, `docs/outreach/alaveteli-project-intro.md`, CONTRIBUTING link.*

---

## Imported Tracks (from v14)

The following tracks were imported from fyi-cli-v14 and represent completed phases of the original Python implementation:

- [x] **Track: fyi-phase-1** - Initial project scaffolding
- [x] **Track: fyi-phase-2** - Core data models
- [x] **Track: fyi-phase-3** - FYI API integration
- [x] **Track: fyi-phase-4** - Request drafting
- [x] **Track: fyi-phase-5** - Response tracking
- [x] **Track: fyi-phase-6** - Timeline management
- [x] **Track: fyi-phase-7** - Basic reporting
- [x] **Track: fyi-phase-8** - Scheduler integration
- [x] **Track: fyi-phase-9** - Dashboard UI
- [x] **Track: fyi-phase-10** - Follow-up generation
- [x] **Track: fyi-phase-11** - Bundle export
- [x] **Track: fyi-phase-12** - Correspondence pack
- [x] **Track: fyi-phase-13** - Privacy hardening
- [x] **Track: fyi-phase-14** - Next action operator

*Note: These phases represent the completed Python implementation. Future tracks may focus on Rust reimplementation or new features.*

---

## Future Tracks (Proposed)

Potential tracks for future development:

- [x] **Track: rust-cli-scaffold** (COMPLETED) - Create Rust CLI skeleton with Clap
- [x] **Track: fyi-client-crate** (COMPLETED) - Extract/create FYI.org.nz API client library
- [x] **Track: mcp-server** (COMPLETED) - Implement Model Context Protocol server
- [x] **Track: tor-integration** (COMPLETED) - Add TOR/proxy support with arti or Stem
- [x] **Track: python-rust-migration** (COMPLETED) - Systematic migration from Python to Rust

---

## Open Issues Without an Active Track (reconciled 2026-11-13)

These open issues are not yet covered by a Conductor track. They are listed here so the registry and GitHub do not drift silently.

- [#325](https://github.com/edithatogo/fyi-cli/issues/325) — Renovate Dependency Dashboard; operational, not a delivery track.
- [#32](https://github.com/edithatogo/fyi-cli/issues/32) — Deliberately open external-registry monitor follow-up referenced by completed registry tracks.

Reconciled closures: [#280](https://github.com/edithatogo/fyi-cli/issues/280) (testing/CI-CD gaps, PR #414), [#281](https://github.com/edithatogo/fyi-cli/issues/281) (solo-maintainer security, PR #415), [#282](https://github.com/edithatogo/fyi-cli/issues/282) (quality frontier umbrella — closed after both subissues completed), [#283](https://github.com/edithatogo/fyi-cli/issues/283) (seven AU capability records now in `artifacts/foio/australian-capabilities/`) and [#284](https://github.com/edithatogo/fyi-cli/issues/284) (RIOPA mapping profile in `conformance/riopa/`).

---

## Track Status Legend

- `[ ]` - Not started
- `[~]` - In progress
- `[x]` - Completed

---

- [x] **Track: Versioned public-safe process-event export** (COMPLETED 2026-07-28, PR #240)
  *Link: [./tracks/process-event-export_20260721/](./tracks/process-event-export_20260721/)*
  *GitHub: [#231](https://github.com/edithatogo/fyi-cli/issues/231) (closed), registered as a subissue of [foi-process #36](https://github.com/edithatogo/foi-process/issues/36).*
  *Downstream: `fyi-archive:full_corpus_process_projection_20260721`, `foi-process:T10-full-corpus-process-mining`.*

- [~] **Track: Incremental jurisdiction capture completion**
  *Link: [./tracks/jurisdiction-capture-completion-20260721/](./tracks/jurisdiction-capture-completion-20260721/)*
  *GitHub: [#234](https://github.com/edithatogo/fyi-cli/issues/234); programme parent [foi-o #81](https://github.com/edithatogo/foi-o/issues/81).*
  *Child issue: [#283](https://github.com/edithatogo/fyi-cli/issues/283) seven remaining Australian capability records (completed 2026-11-13).*
  *Current increment: France bounded capability audited (`fr_capability_audited_live_source_blocked`).*

## Dependency-ordered execution sequence (2026-11-14)

Execution roadmap: [docs/implementation-execution-order-20261114.md](../docs/implementation-execution-order-20261114.md).

Next existing track: `source-adapter-boundary-20260812`, after resolving PR #430; retain #309/#310/#312 and related source adapter issues as canonical owners. Rust functional request management, archive shadow cutover, CLI/MCP parity, Python retirement, CI/release hardening, providers, and registries follow in dependency order. All quality/security gates apply continuously. Planning only; no completed status is implied.
