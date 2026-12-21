# MariaDB mariadb-test 在 rusql 上的首个失败点 — 2026-12-21

**English:** [mariadb-test-fixes-2026-12-21.md](../../en/reports/mariadb-test-fixes-2026-12-21.md)

这次重跑的是 rc5 测量用过的同一批 30 个 `main` 文件。判定标准是 MySQL 8.0.46。MariaDB 的 `.result` 对不上，本身不等于 rusql 的缺陷。`bool` 和 `bulk_replace` 的记录一致。

被测服务是调试版 `rusql-server`，地址 `127.0.0.1:3326`，`--wal-sync none`。每个文件之前执行 `DROP DATABASE IF EXISTS test; CREATE DATABASE test;`。客户端来自 Ubuntu `mariadb-test` `1:10.11.14`。

## 如何复测

```sql
SELECT '' AS empty_string, '' IS NULL;
SELECT 1 << 2, ~5;
SELECT 1 FROM dual;
SELECT NULL AND 1, 0 AND NULL;
INSERT INTO t_date VALUES ('2012-00-00');
SET sql_mode='HIGH_NOT_PRECEDENCE';
SET @a=0, @b=0;
SELECT @a, @b;
```

`SELECT ''` 返回空白且非 NULL 的单元格。`'' IS NULL` 为 `0`。`1 << 2` 为 `4`。`~5` 为 `18446744073709551610`。`SELECT 1 FROM dual` 返回一行。`NULL AND 1` 为 NULL，`0 AND NULL` 为 `0`。`DATE` 值 `2012-00-00` 返回 errno 1292。在 `HIGH_NOT_PRECEDENCE` 下，对 `(0), (1), (NULL)` 执行 `NOT a BETWEEN 2 AND 3` 不返回行。`SET @a=0, @b=0` 会设置两个变量，下一条语句仍返回结果集。未设置的 `information_schema` 注释是空白字符串，`CHAR_LENGTH` 为 `0`。

## 修复之后的首个失败点

| 文件 | 首个失败点 | 原因 |
|------|------------|------|
| alias | `GROUP BY kundentyp` 且选择列表含 `kategorie`，errno 1055 | MySQL 8.0 的 `ONLY_FULL_GROUP_BY`。MariaDB 结果文件期望成功。 |
| select、join | `include/default_optimizer_switch.inc` | MariaDB 优化器标志。MySQL 8.0 以 errno 1231 拒绝该 `SET`。 |
| comments | `/*M!0000 +1 */` 执行成功 | MySQL 8.0 把这段文字当作注释。MariaDB 期望 errno 1064。 |
| 1st | `show databases` 的结果不同 | MariaDB 的 `mtr` 和 `mysql.*` 目录。 |
| adddate_454 | 插入 `2012-00-00`，errno 1292 | MySQL 8.0 默认 `sql_mode` 拒绝零日期。MariaDB 结果文件期望插入成功。 |
| almost_full、delete、order_by | `mtr.add_suppression` | MariaDB 测试框架。 |
| alter_table_lock | `max_session_mem_used` | MariaDB 变量。 |
| analyze_stmt | `join_cache_level` | MariaDB 变量。 |
| ansi | `GROUP BY id2`，errno 1055 | MySQL 8.0 的 `ONLY_FULL_GROUP_BY`。 |
| bigint | `SET STATEMENT ... FOR` | MariaDB 语法。MySQL 8.0 返回 errno 1064。 |
| binary | `GROUP BY binary b LIKE ''`，errno 1055 | MySQL 8.0 的 `ONLY_FULL_GROUP_BY`。 |
| bool | 通过 | |
| bulk_replace | 通过 | |
| case、cast、compare、union、having | `EXPLAIN EXTENDED` | MySQL 8.0 已移除。MySQL 8.0 返回 errno 1064。 |
| comment_column、comment_index、comment_table | `information_schema.global_variables` | MariaDB 目录名。MySQL 8.0 没有这张表。该语句之前的注释查询与 MariaDB 结果文件一致，包括空白注释和 `CHAR_LENGTH` 0。 |
| check_constraint | errno 3819 | MySQL 8.0 的检查约束 errno。MariaDB 期望 4025。 |
| insert | 向 `NOT NULL` 插入 NULL，errno 1048 | MySQL 8.0 严格模式。MariaDB 结果文件期望警告和 `0`。 |
| update | `information_schema.system_variables` | MariaDB 目录名。 |
| limit | `EXECUTE` 的 `LIMIT 'qwe'`，errno 1210 | MySQL 8.0 拒绝该参数。MariaDB 接受。 |
| view | 跳过，退出码 62 | 未加载分区。 |
| group_by | 插入 `0000-00-00`，errno 1292 | 同样是 MySQL 8.0 拒绝零日期。 |

## 这次修到的 rusql 行为

空字符串与 SQL NULL 分开存储。`ORDER BY 1` 按第一列输出排序。显式 NULL 不会被列默认值替换。从表中选择字面量可以执行。`DUAL` 返回一行。`<<`、`>>` 和 `~` 可以执行。`IS FALSE`、`IS TRUE`、`IS UNKNOWN` 可以执行。`MIN` 和 `MAX` 接受表达式。`ZEROFILL` 可以解析，并按宽度补零。`CONV`、`ELT`、`FIELD` 可以执行。十六进制字面量按整数值插入。`SET @a=1, @b=2` 会设置两个用户变量，并只返回一个 OK 包。`EXECUTE ... USING` 会绑定用户变量。`CREATE TABLE ... KEY (...)` 会创建索引。`AND`、`OR`、`NOT` 遵循 SQL 三值逻辑，`WHERE` 只保留 TRUE。`NOT (a BETWEEN ...)` 会丢掉 NULL 行。`HIGH_NOT_PRECEDENCE` 把 `NOT a BETWEEN` 解析成 `(NOT a) BETWEEN`。`SET sql_mode=default` 恢复文档中的默认模式。非数字的预处理 `LIMIT` 返回 errno 1210。未设置的 `COLUMN_COMMENT`、`COMMENT`、`INDEX_COMMENT`、`TABLE_COMMENT` 是空白字符串。
