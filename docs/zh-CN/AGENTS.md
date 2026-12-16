# AGENTS.md — 项目契约

> AI 编程 Agent 的入口契约。英文 canonical 版本见 [AGENTS.md](../../AGENTS.md)。

## 项目目的

**rusql** 是使用 Rust 实现的 MySQL 8.0 兼容数据库，采用 Harness Engineering（Agent = Model + Harness）开发。长期目标：完整 MySQL 8.0 兼容；首期从线协议与基础 SQL 起步。

## 仓库地图

完整地图：[.agents/context-index.md](../../.agents/context-index.md)

| 路径 | 用途 |
|------|------|
| `crates/` | Rust workspace 各 crate |
| `profiles/rust/` | Rust 栈 guides 与 sensors |
| `.agents/` | 可移植 agent 层 |
| `docs/en/` | 英文文档（canonical） |
| `docs/zh-CN/` | 简体中文镜像 |

## 常用命令

| 命令 | 说明 |
|------|------|
| `cargo fmt --all` | 格式化 |
| `cargo clippy --all-targets --all-features -- -D warnings` | Lint |
| `cargo test` | 测试 |
| `node scripts/harness-validate.mjs` | 验证 harness 结构 |

## 会话协议

1. **开始**：读取 HANDOFF.md；轮询 `agent-ready` GitHub Issues
2. **用户反馈**：缺陷报告或功能请求按 [docs/en/workflows/user-feedback.md](../en/workflows/user-feedback.md)（[中文](workflows/user-feedback.md)）。非英文反馈先译成英文；原始记录同时保留原文和英文译文。缺陷记入 `docs/user_feedback/bugs.md` 与 `docs/sbfp_logs.md`。功能记入 `docs/user_feedback/feats.md` 与 `docs/sip_logs.md`，然后更新产品规格和相关 ADR。
3. **规划**：复杂任务使用 Plan 模式
4. **实现**：不要把功能或缺陷修复提交到 `main`。使用独立分支，打开拉取请求，CI 通过后合并进 `main`。每次准备推送的提交之前，在本地跑通 CI 的 rust 作业。任一失败就先在本地修好，再 `git commit` 或 `git push`：`cargo fmt --all -- --check`、`cargo clippy --all-targets --all-features -- -D warnings`、`cargo test`、`cargo build --release`。过滤后的 `cargo test -p` 不能代替 `cargo test`。
5. **结束**：更新 HANDOFF.md

## 核心原则

1. Spec-first（规格优先）
2. 本地门禁 = CI 门禁
3. Hashimoto 闭环
4. 国际化：默认 en-US，同时支持 zh-CN
