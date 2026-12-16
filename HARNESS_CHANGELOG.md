# HARNESS_CHANGELOG — Failure → Fix Log

Record repeated agent failures and the harness changes that prevent recurrence.

Format:

```markdown
## YYYY-MM-DD — Short title

**Failure pattern**: What the agent kept doing wrong
**Fix**: Guide / sensor / rule added
**Files**: paths changed
```

---

## 2026-12-16 — user feedback lost, work committed on main

**Failure pattern**: A feature or bugfix could be committed on `main`. A user report had no raw record, no structured proposal, and no stored English translation when the report was not in English.
**Fix**: Always-apply rules. Features and bugfixes use an independent branch and merge into `main` through a pull request. Bugs are appended to `docs/user_feedback/bugs.md` and `docs/sbfp_logs.md`. Features are appended to `docs/user_feedback/feats.md` and `docs/sip_logs.md`, then the product specification and related ADRs are updated. Non-English feedback stores the original and the English translation; later steps use the English text. `node scripts/harness-validate.mjs` requires those files.
**Files**: `.cursor/rules/clean-main.mdc`, `.cursor/rules/feedback-language.mdc`, `.cursor/rules/user-bug.mdc`, `.cursor/rules/user-feat.mdc`, `docs/en/workflows/user-feedback.md`, `docs/zh-CN/workflows/user-feedback.md`, `docs/user_feedback/`, `docs/sbfp_logs.md`, `docs/sip_logs.md`, `AGENTS.md`

## 2026-12-15 — commit before the local rust job is green

**Failure pattern**: `ec37852` was pushed after crate-filtered tests. GitHub `cargo test` then failed `info_schema_schemata_and_statistics` because `SCHEMATA` lists `mysql` before `rusql`.
**Fix**: Before `git commit` or `git push`, run the CI rust job locally: `cargo fmt --all -- --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test`, `cargo build --release`. A filtered `cargo test -p` does not replace `cargo test`. Fix the failure locally and rerun it before committing.
**Files**: `.cursor/rules/core.mdc`, `.cursor/rules/issue-loop.mdc`, `AGENTS.md`, `docs/zh-CN/AGENTS.md`, `profiles/rust/guides.md`

## 2026-10-28 — mysql-diff CI client package missing on ubuntu-latest

**Failure pattern**: `ubuntu-latest` moved to Ubuntu 26.04 (resolute). `apt-get install mysql-client-core-8.0` exits 100 (`no installation candidate`) before mysql-diff or protocol smoke runs, so a green feature still cannot merge.
**Fix**: Pin the `mysql-diff` and `mysql-protocol-smoke` jobs to `ubuntu-24.04`, which still ships `mysql-client-core-8.0`.
**Files**: `.github/workflows/ci.yml`

## 2026-09-20 — HANDOFF lagged M107; SHOW EVENTS last-executed myth

**Failure pattern**: Feature landed on a branch with CHANGELOG/user-guide updated, but HANDOFF still said "implement M107"; leftover CI issue drafts from a red `main` were never deleted; docs claimed last-executed belongs on `SHOW EVENTS` (MySQL 8.0 has 15 columns; last-executed is `information_schema.EVENTS`).
**Fix**: Session protocol: after a feature commit, refresh HANDOFF before opening the PR. Gap probe `scripts/mysql-gap-probe.mjs` records empirical failures. Do not file a 16th `SHOW EVENTS` column.
**Files**: HANDOFF.md, scripts/mysql-gap-probe.mjs, crates/rusql-server/compat/mysql-gap-probe.json, docs/en/specs/mysql-full-parity-roadmap.md

**Failure pattern**: N/A (initial harness)
**Fix**: Bootstrapped rusql harness from ai-native-harness-template (Rust-only, issue-driven loop)
**Files**: AGENTS.md, anr.yaml, profiles/rust/, .cursor/rules/, crates/
