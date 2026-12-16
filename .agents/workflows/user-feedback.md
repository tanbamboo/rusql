# User feedback

Canonical procedure: [docs/en/workflows/user-feedback.md](../../docs/en/workflows/user-feedback.md).

简体中文: [docs/zh-CN/workflows/user-feedback.md](../../docs/zh-CN/workflows/user-feedback.md).

1. If the message is not entirely in English, translate it. The raw record keeps the original and the `English:` translation.
2. Classify bug or feature from the English text.
3. Bug: append `docs/user_feedback/bugs.md`, then `docs/sbfp_logs.md`, then implement.
4. Feature: append `docs/user_feedback/feats.md`, then `docs/sip_logs.md`, then update the product specification and related ADRs, then implement.
5. Each feature and each bugfix uses its own branch and its own pull request into `main`.
