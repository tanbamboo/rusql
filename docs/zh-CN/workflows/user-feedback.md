# 用户反馈 → 提案 → 拉取请求

用户在对话或 Issue 里报告缺陷，或提出新功能。先记下原话，再写结构化提案，然后在独立分支上实现。必需的 CI 检查通过之后，才把拉取请求合并进 `main`。不要把功能或缺陷修复直接提交到 `main`。

强制执行本页的 Cursor 规则：`.cursor/rules/feedback-language.mdc`、`.cursor/rules/user-bug.mdc`、`.cursor/rules/user-feat.mdc`、`.cursor/rules/clean-main.mdc`。

**English**: [user-feedback.md](../../en/workflows/user-feedback.md)

## 1. 语言

如果消息并不完全是英文，先把它翻译成英文，再做后面的步骤。翻译要忠实，不要加入用户没有说过的要求。

原始记录是一块：

1. 原始消息。
2. 一个空行。
3. 一行 `English:`，后面是译文。

写入文件之前，把密码、令牌和其他密钥换成 `<redacted>`。其余措辞保持不变。

已经完全是英文的消息只存原文。不要加 `English:` 行。英文和其他语言混在一起的消息，按非英文处理。

分类、提案、产品规格修改、ADR 修改和实现都使用英文文本。原始措辞只留在原始记录里。

## 2. 类型

阅读英文文本；如果原文已经是英文，就阅读原文。

- **缺陷**：失败、结果错误、崩溃或回退。
- **功能**：要求 rusql 尚未声明的行为，而不是已声明行为里的缺陷。

一条消息里两者都有时，拆开。每一部分有自己的原始记录、自己的提案和自己的拉取请求。两份原始记录都包含完整的合并原文块。

如果报告对得上一个未关闭的 GitHub Issue，在提案里链上它。Issue 的文件边界比提案更紧时，停在 Issue 边界内。

## 3. 缺陷路径

1. 往 [docs/user_feedback/bugs.md](../../user_feedback/bugs.md) 追加一条。标题是 Asia/Shanghai 时间戳：`## YYYY-MM-DDTHH:MM:SS+08:00`。
2. 分析英文报告。往 [docs/sbfp_logs.md](../../sbfp_logs.md) 追加结构化缺陷修复提案。编号是 `SBFP-YYYYMMDD-NNN`。`NNN` 在 Asia/Shanghai 的每个日历日从 `001` 起。
3. 从 `main` 拉出新分支实现该提案。代码改动之前，先把原始记录和提案提交到这条分支。
4. 打开指向 `main` 的拉取请求。必需的 CI 检查通过后合并。

实现按 [spec-to-ship.md](../../en/workflows/spec-to-ship.md) 继续。

### SBFP 字段

| 字段 | 内容 |
|------|------|
| Recorded | 同样的时间戳，Asia/Shanghai |
| Raw | 指向 `docs/user_feedback/bugs.md` 里该标题的链接 |
| Summary | 一句话 |
| Expected | 应该发生什么 |
| Actual | 实际发生什么 |
| Reproduction | 步骤，或 `not yet reproduced` |
| Suspected cause | 分析，不是补丁 |
| Acceptance criteria | 可测试的检查 |
| File boundaries | 这次修复可以改的路径 |
| Negative constraints | 修复不得改动的内容 |
| Risks | 含兼容性与数据 |
| Branch | 独立分支名 |
| Pull request | 拉取请求一经打开就写上 URL |

## 4. 功能路径

1. 用同样的时间戳标题和原始块，往 [docs/user_feedback/feats.md](../../user_feedback/feats.md) 追加一条。
2. 分析英文请求。往 [docs/sip_logs.md](../../sip_logs.md) 追加结构化改进提案。编号是 `SIP-YYYYMMDD-NNN`，编号方式和 SBFP 相同。
3. 按提案点名的产品规格和相关 ADR 去更新。
4. 从 `main` 拉出新分支实现该功能。代码改动之前，原始记录、提案和这些文档修改都要先提交到这条分支。
5. 打开一个指向 `main` 的拉取请求。必需的 CI 检查通过后合并。

### 产品规格

提案改变了哪份文档的职责，就更新哪一份：

| 变化 | 文档 |
|------|------|
| MySQL 兼容行为或对等范围 | [mysql-full-parity-roadmap.md](../../en/specs/mysql-full-parity-roadmap.md) 与 [中文镜像](../specs/mysql-full-parity-roadmap.md) |
| 发布顺序 | [public-release-roadmap.md](../../en/specs/public-release-roadmap.md) 与 [中文镜像](../specs/public-release-roadmap.md) |
| Agent 工作流 | [AGENTS.md](../../../AGENTS.md)、[docs/zh-CN/AGENTS.md](../AGENTS.md) 和本工作流 |

如果这些都不变，SIP 写 **No product-spec delta** 和原因。不要为不属于路线图的改动去改路线图。

### ADR

功能做出架构决策时，更新已有 ADR，或在 `docs/en/architecture/` 下新增一份。该 ADR 已有中文镜像时，一并更新。`docs/en/specs/adr-*.md` 留在原地；提案点了哪一份就更新哪一份。

功能没有架构决策时，SIP 写 **No ADR** 和原因。纯流程改动不要新增 ADR。

### SIP 字段

| 字段 | 内容 |
|------|------|
| Recorded | Asia/Shanghai 时间戳 |
| Raw | 指向 `docs/user_feedback/feats.md` 里该标题的链接 |
| Summary | 一句话 |
| User goal | 用户想达成什么 |
| Proposed behavior | 改完之后什么为真 |
| Analysis | 有哪些做法，以及为什么选这一种 |
| Product specification | 修改了什么，或 **No product-spec delta** 加原因 |
| ADRs | 修改了什么，或 **No ADR** 加原因 |
| Acceptance criteria | 可测试的检查 |
| File boundaries | 这次功能可以改的路径 |
| Negative constraints | 功能不得改动的内容 |
| Risks | |
| Branch | 独立分支名 |
| Pull request | 拉取请求一经打开就写上 URL |

## 5. 保持 main 干净

每一个功能和每一个缺陷修复都使用自己的分支，以及自己的、指向 `main` 的拉取请求。没有从用户反馈进来的路线图 Issue 也一样。不要把这类工作直接提交到 `main`。

一个拉取请求只含一个功能或一个缺陷修复。

## 日志形状

新条目追加到每个文件的末尾。不要改写更早的原始块。

```markdown
## 2026-12-16T17:31:00+08:00

**Source**: chat

**Raw**:

the original message

English:
the translation
```

原始消息已经完全是英文时，省去 `English:` 一节。
