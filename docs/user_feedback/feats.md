# User-requested features

Append-only. Add new entries at the end. Do not edit an earlier raw block.

Heading: `## YYYY-MM-DDTHH:MM:SS+08:00` (Asia/Shanghai).

**Source**: `chat` or an issue URL.

**Raw**: the user's words. When the message is not entirely in English, the same block continues after a blank line with `English:` and the translation. Passwords and tokens are `<redacted>`.

Workflow: [docs/en/workflows/user-feedback.md](../en/workflows/user-feedback.md). Proposals: [docs/sip_logs.md](../sip_logs.md).

## 2026-12-16T17:31:00+08:00

**Source**: chat

**Raw**:

add a new rule: always keep the main branch clean, implement feat and bugfix in independent branch then create PR and merge PR into the main branch.

add a new rule: when user report a bug, record the raw information into docs/user_feedback/bugs.md with timestamp, then analysis it and generate a strucutured bugfix proposal, record it in the docs/sbfp_logs.md, then implement this bugfix in an independent PR

add a new rule: when user request a new feature, record the raw information into docs/user_feedback/feats.md with timestamp, then analysis it and generate a strucutured improvement proposal, record it in the sip_logs.md, then update product specification document and related ADRs, then implement this feat in an independent PR

add a new rule: when user feedback anything in non-English language(we have users from all around the world), translate it into English. the raw feedback message should conbine non-translated and translated part. then determin the type of feedback(bug or feat) and follow according workflow with the translated feedback message
