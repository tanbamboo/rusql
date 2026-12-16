# ADR：M202 插件加载器 — 文档化拒绝

**状态**：已接受（M202 / [#355](https://github.com/tanbamboo/rusql/issues/355)）  
**日期**：2026-12-16

## 背景

MySQL 8.0 用 `INSTALL PLUGIN name SONAME 'library.so'` 安装服务器插件，用 `UNINSTALL PLUGIN name` 卸载。该路径会把共享库加载进服务器进程。`clone`、`group_replication` 这类社区插件在成为真正的插件之前，需要一个加载器方案。

rusql 已经拒绝原生 UDF `.so`（M201），也不会把企业版插件报告为已加载（M188）。静默忽略 `INSTALL PLUGIN`，或用 OK 包假装库已加载，都会把这个缺口藏起来。本 ADR 选择文档化拒绝。它不修改 `CONSTITUTION.md`。

## 决定

1. **没有插件加载器，也不 `dlopen`。** rusql 不加载 Oracle 或社区插件库。没有进程内插件注册表。

2. **`INSTALL PLUGIN` 和 `UNINSTALL PLUGIN` 必须报错。** 这是文档化的解析拒绝（errno **1064**），i18n 消息写明 rusql 不会加载插件。不是静默忽略，也不是 OK 包。

3. **不创建 `mysql.plugin`。** `SELECT * FROM mysql.plugin` 仍是缺表。服务器把该存储错误报告为 errno **1146**。不会为 `clone`、`group_replication` 或半同步编造一行。

4. **不是替换。** 记录这次拒绝只完成 M202。M209 和 M210 仍开放。本 ADR 不表示 MySQL 8.0 兼容已经完成。

## 后果

- 安装插件的客户端得到 errno 1064，而不是虚假的成功。
- 以后若要真正的加载器，必须替换本 ADR。默认不得 `dlopen` 不可信路径。
- M201 的存储函数和 M200 的本地 clone 快照保持不变。

## 本 ADR 的范围外

- 加载 Oracle 闭源插件
- `.so` 插件或组件加载器
- 创建 `mysql.plugin`
- 宣称 MySQL 8.0 兼容已经完成

## 如何验证

```bash
cargo test -p rusql-executor install_plugin
cargo test -p rusql-sql install_plugin_rejected
```

```sql
INSTALL PLUGIN auth_test SONAME 'auth_test.so';
-- 期望 errno 1064。不会加载该库。
SELECT * FROM mysql.plugin;
-- 期望 errno 1146。
```
