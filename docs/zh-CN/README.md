# rusql

使用 Rust 编写的 MySQL 8.0 兼容数据库，采用 [Harness Engineering](https://martinfowler.com/articles/harness-engineering.html) 进行 AI 原生开发。

**English**: [README.md](../../README.md)

## 状态

面向 MySQL 8.0 兼容的 **开发者预览**。**不能作为 MySQL 8.0 的生产即插即用替代。** Phase Z（M199–M210）未关闭前可发布预览 tag；仅在 `main` 具备 M209 + M210 证据后才可宣称公开 GA 即插即用。路径：[公开发布路线图](specs/public-release-roadmap.md) · [English](../en/specs/public-release-roadmap.md)。用户向对比（可用 / 不可用、相对 MySQL 的测试规模）：[rusql 与 MySQL 测试报告](reports/rusql-vs-mysql.md)。测试预发布 `v0.1.0-rc5` 复测了基础协议清单：[2026-12-17 rc5](reports/fundamental-protocol-suite-2026-12-17-rc5.md) · [English](../en/reports/fundamental-protocol-suite-2026-12-17-rc5.md)（97 一致、1 差异、0 缺口）。摘要：[v0.1.0-rc5 测试报告](reports/v0.1.0-rc5-test-report.md) · [English](../en/reports/v0.1.0-rc5-test-report.md)。先前记录仍在 [2026-12-16 rc4](reports/fundamental-protocol-suite-2026-12-16-rc4.md)、[2026-12-16 rc3](reports/fundamental-protocol-suite-2026-12-16-rc3.md)、[2026-12-15 rc2](reports/fundamental-protocol-suite-2026-12-15-rc2.md) 和 [rc2 后续](reports/fundamental-protocol-suite-2026-12-15-rc2-followup.md)。`rusql-server --version` 打印 `0.1.0-rc5`。议题 #362 和 #363 仍开放。`VERSION()` 仍是 `8.0.33-rusql`。只有 `;` 的查询返回 errno 1065。`SELECT 1, 2` 返回两列。`SELECT ''` 是空白，并且不是 SQL NULL。`SELECT 1 FROM dual` 返回一行。MariaDB `mariadb-test` 重跑见 [mariadb-test-fixes-2026-12-21.md](reports/mariadb-test-fixes-2026-12-21.md)。可以用 `mariadb` 客户端连到本机 `rusql-server` 试这些语句。

**书籍**（设计叙事 + Harness Engineering）：[docs/book/README.md](../book/README.md)

## 架构

见 [docs/en/architecture/overview.md](../en/architecture/overview.md)。

## 快速开始

从 [v0.1.0-rc5 发布页](https://github.com/tanbamboo/rusql/releases/tag/v0.1.0-rc5) 下载对应系统的压缩包。之后每个 `v*` 标签都会附上同一组文件：Linux x86_64、Linux aarch64、macOS Apple 芯片、macOS Intel、Windows x64 和 Windows ARM64。Linux 包是静态链接。核对 `SHA256SUMS` 后解压，在 3307 端口运行 `rusql-server`（Windows 上是 `rusql-server.exe`）。见 [user-guide.md](user-guide.md)。`GROUP BY 1`、`STR_TO_DATE`、`GROUP_CONCAT`、`FLUSH STATUS`，以及 `INSERT IGNORE` 写入 `0000-00-00`，按该指南中的 MySQL 8.0 检查执行。

从源码构建：

```bash
cargo build
cargo test
cargo run -p rusql-server -- --port 3306
```

## 开发

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
node scripts/harness-validate.mjs
```

详见 [AGENTS.md](AGENTS.md) 与 [spec-to-ship.md](../en/workflows/spec-to-ship.md)。
