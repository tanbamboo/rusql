# User feedback → proposal → pull request

A person reports a bug or requests a feature in chat or on an issue. Record that message, write a structured proposal, then implement on an independent branch. Merge the pull request into `main` only after the required CI checks pass. Do not commit the feature or the bugfix directly on `main`.

Cursor rules that enforce this page: `.cursor/rules/feedback-language.mdc`, `.cursor/rules/user-bug.mdc`, `.cursor/rules/user-feat.mdc`, `.cursor/rules/clean-main.mdc`.

**中文**: [user-feedback.md](../../zh-CN/workflows/user-feedback.md)

## 1. Language

If the message is not entirely in English, translate it into English before any later step. The translation is faithful. It does not add requirements the person did not state.

The raw record is one block:

1. The original message.
2. A blank line.
3. A line `English:` followed by the translation.

Replace passwords, tokens, and other secrets with `<redacted>` before writing the file. Leave the rest of the wording unchanged.

A message that is already entirely in English is stored alone. Do not add an `English:` line. A message that mixes English with another language is treated as non-English.

Classification, the proposal, product-specification edits, ADR edits, and the implementation use the English text. The original wording stays in the raw record.

## 2. Type

Read the English text, or the original when it is already English.

- **Bug**: something fails, returns the wrong result, crashes, or regresses.
- **Feature**: a request for behavior that is not a defect in behavior rusql already claims.

A message that contains both is split. Each part gets its own raw entry, its own proposal, and its own pull request. Both raw entries include the full combined raw block.

When the report matches an open GitHub issue, link that issue from the proposal. If the issue's file boundaries are tighter than the proposal, stay inside the issue.

## 3. Bug path

1. Append an entry to [docs/user_feedback/bugs.md](../../user_feedback/bugs.md). The heading is the timestamp in Asia/Shanghai: `## YYYY-MM-DDTHH:MM:SS+08:00`.
2. Analyze the English report. Append a structured bugfix proposal to [docs/sbfp_logs.md](../../sbfp_logs.md). The id is `SBFP-YYYYMMDD-NNN`. `NNN` starts at `001` for each calendar day in Asia/Shanghai.
3. Implement that proposal on a new branch from `main`. Commit the raw entry and the proposal on that branch before the code change.
4. Open a pull request into `main`. Merge it after the required CI checks pass.

Then follow [spec-to-ship.md](spec-to-ship.md) for the implementation.

### SBFP fields

| Field | Content |
|-------|---------|
| Recorded | Same timestamp style, Asia/Shanghai |
| Raw | Link to the heading in `docs/user_feedback/bugs.md` |
| Summary | One sentence |
| Expected | What should happen |
| Actual | What happens |
| Reproduction | Steps, or `not yet reproduced` |
| Suspected cause | Analysis, not a patch |
| Acceptance criteria | Testable checks |
| File boundaries | Paths this fix may change |
| Negative constraints | What the fix must not change |
| Risks | Including compatibility and data |
| Branch | Independent branch name |
| Pull request | URL once the pull request exists |

## 4. Feature path

1. Append an entry to [docs/user_feedback/feats.md](../../user_feedback/feats.md) with the same timestamp heading and raw block.
2. Analyze the English request. Append a structured improvement proposal to [docs/sip_logs.md](../../sip_logs.md). The id is `SIP-YYYYMMDD-NNN`, numbered the same way as SBFP ids.
3. Update the product specification and the related ADRs named in the proposal.
4. Implement the feature on a new branch from `main`. The raw entry, the proposal, and those document edits are commits on that branch before the code change.
5. Open one pull request into `main`. Merge it after the required CI checks pass.

### Product specification

Update a document when the proposal changes what it owns:

| Change | Document |
|--------|----------|
| MySQL-compatible behavior or parity scope | [mysql-full-parity-roadmap.md](../specs/mysql-full-parity-roadmap.md) and the [zh-CN mirror](../../zh-CN/specs/mysql-full-parity-roadmap.md) |
| Release sequencing | [public-release-roadmap.md](../specs/public-release-roadmap.md) and the [zh-CN mirror](../../zh-CN/specs/public-release-roadmap.md) |
| Agent workflow | [AGENTS.md](../../../AGENTS.md), [docs/zh-CN/AGENTS.md](../../zh-CN/AGENTS.md), and this workflow |

If none of those change, the SIP says **No product-spec delta** and the reason. Do not edit the roadmaps for a change that does not belong there.

### ADRs

Update an existing ADR, or add one under `docs/en/architecture/`, when the feature makes an architectural decision. Update the zh-CN mirror when that ADR already has one. ADRs under `docs/en/specs/adr-*.md` stay where they are; update the one the proposal names.

If the feature makes no architectural decision, the SIP says **No ADR** and the reason. Do not add an ADR for a process-only change.

### SIP fields

| Field | Content |
|-------|---------|
| Recorded | Timestamp in Asia/Shanghai |
| Raw | Link to the heading in `docs/user_feedback/feats.md` |
| Summary | One sentence |
| User goal | What the person is trying to achieve |
| Proposed behavior | What will be true after the change |
| Analysis | Options and why this one |
| Product specification | Edits, or **No product-spec delta** plus why |
| ADRs | Edits, or **No ADR** plus why |
| Acceptance criteria | Testable checks |
| File boundaries | Paths this feature may change |
| Negative constraints | What the feature must not change |
| Risks | |
| Branch | Independent branch name |
| Pull request | URL once the pull request exists |

## 5. Clean main

Every feature and every bugfix uses its own branch and its own pull request into `main`. That includes roadmap issues that did not arrive as user feedback. Do not commit that work directly on `main`.

One feature or one bugfix per pull request.

## Log shape

Append new entries at the end of each file. Do not rewrite an earlier raw block.

```markdown
## 2026-12-16T17:31:00+08:00

**Source**: chat

**Raw**:

the original message

English:
the translation
```

Omit the `English:` section when the original message is entirely in English.
