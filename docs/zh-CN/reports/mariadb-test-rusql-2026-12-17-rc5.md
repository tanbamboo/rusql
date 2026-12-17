# MariaDB mariadb-test 对照 rusql 0.1.0-rc5 — 2026-12-17

**读者：** 把这个标签和 [2026-12-16 切片](mariadb-test-rusql-2026-12-16.md) 放在一起看的人。

**English:** [mariadb-test-rusql-2026-12-17-rc5.md](../../en/reports/mariadb-test-rusql-2026-12-17-rc5.md)

**环境：** 2026-12-17 15:03（亚洲/上海）。rusql `rusql-server 0.1.0-rc5`（`6d19324`，即标签 `v0.1.0-rc5`）监听 `127.0.0.1:3326`，debug 构建，`--wal-sync none`，数据目录 `/tmp/rusql-mtr-rc5-data`，用户 `root`，无密码。`SELECT VERSION()` 是 `8.0.33-rusql`。客户端和套件来自 Ubuntu 包 `mariadb-test` 与 `mariadb-test-data` `1:10.11.14-0ubuntu0.24.04.1`。`mariadb-test` 自报 `Ver 3.5 Distrib 10.11.14-MariaDB`。套件目录 `/usr/share/mysql/mysql-test`。本机安装的 `mariadbd` 不是被测服务器。

这次切片使用和 12 月 16 日相同的 30 个 `main` 文件：有 `.result`，没有 `.opt` 重启文件。每条用例之前都删除并重建数据库 `test`。每条用例限时 40 秒。MariaDB 的 `.result` 仍是 MariaDB 自己的输出。它们不取代 `mysql-diff`，也不表示 MySQL 8.0 已经完成。

## 和 12 月 16 日相比变了什么

rc3 上有 11 条用例死在这里：`mariadb-test` 不置 `CLIENT_DEPRECATE_EOF`，而当时的 rusql 不发送元数据 EOF。rc5 会发送这个 EOF（`crates/rusql-protocol/src/response.rs` 里的 `push_metadata_eof`）。这次切片之前，`mariadb` 命令行客户端执行了 `SELECT 1` 和 `SHOW DATABASES`，并打印出了行。

客户端现在能读结果集。这个 0 不再表示“比较开始前客户端就停了”。它表示“第一条被拒绝的语句、一份完整记录差异，以及一条让连接关闭的空语句”。

## 切片怎么跑

```bash
mariadb --no-defaults -h127.0.0.1 -P3326 -uroot --skip-ssl \
  -e "DROP DATABASE IF EXISTS test; CREATE DATABASE test"

mariadb-test --no-defaults --host=127.0.0.1 --port=3326 --user=root --skip-ssl \
  --database=test \
  --test-file=main/<name>.test \
  --result-file=main/<name>.result \
  --logdir=/tmp/mtr-rusql-rc5/logs
```

测量用的不是 `mariadb-test-run --extern`。那个驱动仍然需要 `mtr` 库，并且可以重启服务器。这 30 个名字是 `alias`、`select`、`comments`、`1st`、`adddate_454`、`almost_full`、`alter_table_lock`、`analyze_stmt`、`ansi`、`bigint`、`binary`、`bool`、`bulk_replace`、`case`、`cast`、`comment_column`、`comment_index`、`comment_table`、`compare`、`check_constraint`、`join`、`insert`、`update`、`delete`、`limit`、`union`、`view`、`order_by`、`group_by`、`having`。

## 汇总

| 结果 | 条数 | 含义 |
|------|-----:|------|
| 通过 | 0 | 记录与 MariaDB 的 `.result` 一致 |
| 结果差异 | 1 | 用例跑完，记录不一致（`main.1st`） |
| 挂起 | 1 | `main.comments` 在 40 秒时仍在运行 |
| SQL | 28 | 记录被比较之前，rusql 返回了 SQL 错误 |
| 协议，客户端读不了结果 | 0 | 12 月 16 日的元数据 EOF 失败没有再出现 |

## 逐条结果

| 用例 | 类别 | 第一处停止 |
|------|------|------------|
| `main.alias` | SQL | 第 6 行，`CREATE TABLE ... ENGINE=MyISAM`。Errno 1286 |
| `main.select` | SQL | 包含文件 `default_optimizer_switch.inc` 的 `SET optimizer_switch=...`。Errno 1193 |
| `main.comments` | 挂起 | `select 1+2/*hello*/+3` 返回 6，下一条注释 select 返回 1。随后单独的 `;` 应按 errno 1065 失败，连接却以 `Invalid MySQL packet` 关闭。40 秒时被终止 |
| `main.1st` | 差异 | 记录已比较。`SHOW DATABASES` 没有 `mtr`。`SHOW TABLES IN mysql` 的列名是 `Tables_in_test`，并且没有列出 MariaDB 的 `mysql.*` 表 |
| `main.adddate_454` | SQL | 第 7 行，`UPDATE IGNORE t1 ...`。Errno 1146，表 `test.ignore` |
| `main.almost_full` | SQL | 第 5 行，`call mtr.add_suppression(...)`。Errno 1105 |
| `main.alter_table_lock` | SQL | 第 14 行，`SET SESSION max_session_mem_used=8192`。Errno 1193。它前面的空表 `SELECT * FROM t1` 已返回 |
| `main.analyze_stmt` | SQL | 第 6 行，`SET join_cache_level=2`。Errno 1193 |
| `main.ansi` | SQL | 第 21 行，`SELECT id,NULL,1,... GROUP BY id`。Errno 1105，选择列表里的 NULL |
| `main.bigint` | SQL | 第 11 行，`select ... -2147483648 ...`。Errno 1105，一元减 |
| `main.binary` | SQL | 第 9 行，`char(20) binary`。Errno 1064 |
| `main.bool` | SQL | 第 14 行，`WHERE IF(a AND 1, 0, 1)`。Errno 1105 |
| `main.bulk_replace` | SQL | 第 9 行，重复键上的 `REPLACE`。Errno 1062 |
| `main.case` | SQL | 第 8 行，`CASE BINARY "b"`。Errno 1105。更早的 `CASE "b"` 已返回 |
| `main.cast` | SQL | 第 6 行，`SET timestamp=...`。Errno 1193 |
| `main.comment_column` | SQL | 第 4 行，`CREATE TABLE ... COMMENT`。Errno 1064 |
| `main.comment_index` | SQL | 第 4 行，`CREATE TABLE ... COMMENT`。Errno 1064 |
| `main.comment_table` | SQL | 第 2 行，`CREATE TABLE ... COMMENT`。Errno 1064 |
| `main.compare` | SQL | 第 31 行，`HEX(a)`。Errno 1105。文件更早处的 `EXPLAIN` 返回了执行计划 |
| `main.check_constraint` | SQL | 第 6 行，`CREATE TABLE ... ENGINE=myisam`。Errno 1286 |
| `main.join` | SQL | 与 `main.select` 相同的 `optimizer_switch` 包含文件。Errno 1193 |
| `main.insert` | SQL | 第 11 行，`INSERT ... VALUES (a+2)`。Errno 1105 |
| `main.update` | SQL | 第 6 行，mysqltest 的 `if (select version() like ...)`。Errno 1105 |
| `main.delete` | SQL | 第 5 行，`call mtr.add_suppression(...)`。Errno 1105 |
| `main.limit` | SQL | 第 10 行，`INSERT () VALUES ()`。Errno 1105 |
| `main.union` | SQL | 第 13 行，后面一条列数不同的 `UNION`。Errno 1105。更早的 `UNION DISTINCT` 已返回 |
| `main.view` | SQL | 第 1 行，针对 `INFORMATION_SCHEMA.PLUGINS` 的 mysqltest `if`。Errno 1146 |
| `main.order_by` | SQL | 第 6 行，`call mtr.add_suppression(...)`。Errno 1105 |
| `main.group_by` | SQL | 第 10 行，`GROUP BY SUM(1)`。rusql errno 1105；用例预期 errno 1111 |
| `main.having` | SQL | 第 9 行，`EXPLAIN EXTENDED ...`。Errno 1064 |

## 怎么读这个 0

28 条 SQL 停止里有 8 条仍是 MariaDB 的测试辅助，不是人会输入的语句：`mtr.add_suppression`（`almost_full`、`delete`、`order_by`），`SET optimizer_switch`（`select`、`join`），`SET join_cache_level`（`analyze_stmt`），以及 mysqltest 的 `if`（`update`、`view`）。

其余停止点是 rusql 的真实缺口。其中几条是因为结果集现在能回来才看得见：

- `ENGINE=MyISAM` / `ENGINE=myisam` 是 errno 1286（`alias`、`check_constraint`）。
- `UPDATE IGNORE` 被读成名为 `ignore` 的表（`adddate_454`）。
- `COMMENT`、`char(20) binary`、一元减、`INSERT ... VALUES (a+2)`、`INSERT () VALUES ()`、`SET timestamp`、`HEX`、选择列表里的 NULL、`WHERE` 里的 `IF`、`EXPLAIN EXTENDED`，以及重复键上的 `REPLACE`，仍然失败。
- `GROUP BY SUM(1)` 在 MariaDB 上同样非法。rusql 用 errno 1105 拒绝它，而不是 1111。
- `main.1st` 是整份记录被比较的唯一一条。rusql 没有 `mtr` 库，`SHOW TABLES IN mysql` 也不列出 MariaDB 的权限表和时区表。
- `main.comments` 现在会执行注释 select。随后它停在应按 errno 1065 失败的单独 `;` 上。那条连接的服务器日志是 `Invalid MySQL packet`。

以后的切片若要测量日常 `SELECT` 是否一致，需要跳过 `mtr.*`、只属于 MariaDB 的变量和 `ENGINE=MyISAM`，并且对空语句返回 errno 1065。
