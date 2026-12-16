# Structured improvement proposals (SIP)

Canonical path: `docs/sip_logs.md`. One proposal per user-requested feature. Append-only. Newest entry last.

Id heading: `## SIP-YYYYMMDD-NNN`. `NNN` starts at `001` for each calendar day in Asia/Shanghai.

Write the proposal from the English text. Update the product specification and related ADRs named below before implementing. Fields: [docs/en/workflows/user-feedback.md](en/workflows/user-feedback.md). Raw requests: [docs/user_feedback/feats.md](user_feedback/feats.md).

## SIP-20261216-001

| Field | Content |
|-------|---------|
| Recorded | 2026-12-16T17:31:00+08:00 |
| Raw | [docs/user_feedback/feats.md](user_feedback/feats.md) `2026-12-16T17:31:00+08:00` |
| Summary | Agents keep `main` clean, log every user bug and feature request, and ship each one through its own pull request. |
| User goal | Incoming feedback from any language is preserved, classified, turned into a structured proposal, and implemented without committing the change straight onto `main`. |
| Proposed behavior | Four always-apply rules. A bug is appended to `docs/user_feedback/bugs.md`, analyzed into `docs/sbfp_logs.md`, then fixed on an independent pull request. A feature is appended to `docs/user_feedback/feats.md`, analyzed into `docs/sip_logs.md`, then the product specification and related ADRs are updated, then the feature lands on an independent pull request. Feedback that is not entirely in English is stored as the original message plus an `English:` translation, and every later step uses that English text. |
| Analysis | The canonical procedure lives in `docs/en/workflows/user-feedback.md` (zh-CN mirror beside it) so Cursor rules stay short and non-Cursor agents can follow the same page. `docs/sip_logs.md` sits next to `docs/sbfp_logs.md`. Timestamps use Asia/Shanghai (`+08:00`). Entries are append-only so later pull requests conflict less often. The raw log, the proposal, spec or ADR edits, and the code share one branch per report; `main` only receives them by merge. Roadmap issues that are not user feedback still use spec-to-ship, and they also use an independent branch. A MySQL behavior change updates `docs/en/specs/mysql-full-parity-roadmap.md` and its zh-CN mirror. A release-sequence change updates `docs/en/specs/public-release-roadmap.md` and its zh-CN mirror. An agent-workflow change updates `AGENTS.md`, its zh-CN mirror, and this workflow. An architectural decision updates or adds an ADR under `docs/en/architecture/`. |
| Product specification | Agent workflow: added [docs/en/workflows/user-feedback.md](en/workflows/user-feedback.md), [docs/zh-CN/workflows/user-feedback.md](zh-CN/workflows/user-feedback.md), and pointers in `AGENTS.md`, `docs/zh-CN/AGENTS.md`, and [docs/en/workflows/spec-to-ship.md](en/workflows/spec-to-ship.md). **No product-spec delta** for `mysql-full-parity-roadmap.md` or `public-release-roadmap.md`: this request does not change MySQL-compatible behavior or release sequencing. |
| ADRs | **No ADR**. This is a process rule. It does not choose a storage, protocol, or security design. |
| Acceptance criteria | The four rule files are `alwaysApply: true` and name this workflow. `docs/user_feedback/bugs.md`, `docs/user_feedback/feats.md`, `docs/sbfp_logs.md`, and `docs/sip_logs.md` exist. `node scripts/harness-validate.mjs` fails if any of those files or the en/zh-CN workflow pages are missing. This change itself is not committed on `main`. |
| File boundaries | `.cursor/rules/clean-main.mdc`, `.cursor/rules/feedback-language.mdc`, `.cursor/rules/user-bug.mdc`, `.cursor/rules/user-feat.mdc`, `.cursor/rules/issue-loop.mdc`, `docs/en/workflows/user-feedback.md`, `docs/zh-CN/workflows/user-feedback.md`, `docs/en/workflows/spec-to-ship.md`, `docs/user_feedback/bugs.md`, `docs/user_feedback/feats.md`, `docs/sbfp_logs.md`, `docs/sip_logs.md`, `.agents/workflows/user-feedback.md`, `.agents/context-index.md`, `AGENTS.md`, `docs/zh-CN/AGENTS.md`, `anr.yaml`, `scripts/harness-validate.mjs`, `profiles/rust/guides.md`, `docs/book/en/src/part1/harness-stack.md`, `docs/book/zh-CN/src/part1/harness-stack.md`, `CHANGELOG.md`, `docs/en/release-notes.md`, `docs/zh-CN/release-notes.md`, `HANDOFF.md`, `HARNESS_CHANGELOG.md` |
| Negative constraints | No edits under `crates/`. No edit to `CONSTITUTION.md`. No edit to the MySQL parity or public-release roadmaps. No direct commit on `main`. |
| Risks | Two open feedback pull requests can both append the same log and conflict; rebase the later one. A parity gap reported in chat must still link the open milestone issue when one exists, so this intake path does not replace the roadmap. |
| Branch | `cursor/user-feedback-rules-081e` |
| Pull request | https://github.com/tanbamboo/rusql/pull/560 |
