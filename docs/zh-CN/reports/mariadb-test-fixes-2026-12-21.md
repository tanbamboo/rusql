# MariaDB mariadb-test 在 rusql 上的首个失败点 — 2026-12-21

**English:** [mariadb-test-fixes-2026-12-21.md](../../en/reports/mariadb-test-fixes-2026-12-21.md)

这次重跑的是 rc5 测量用过的同一批 30 个 `main` 文件。判定标准是 MySQL 8.0.46。MariaDB 的 `.result` 对不上，本身不等于 rusql 的缺陷。`bool` 和 `bulk_replace` 的记录一致。

被测服务是调试版 `rusql-server`，地址 `127.0.0.1:3326`，`--wal-sync none`。每个文件之前执行 `DROP DATABASE IF EXISTS test; CREATE DATABASE test;`。客户端来自 Ubuntu `mariadb-test` `1:10.11.14`。下面这些修复之后，其余首个失败点与 MySQL 8.0.46 停住的语句相同，或者是 MySQL 没有的 MariaDB 目录导致结果文件不同。

## 如何复测

```sql
SELECT '' AS empty_string, '' IS NULL;
SELECT 1 << 2, ~5;
SELECT 1 FROM dual;
SELECT NULL AND 1, 0 AND NULL;
SELECT 1--1;
SELECT 1 /*!32301 +1 */;
SELECT 'a'='A', 'å'='ä';
INSERT INTO t_date VALUES ('2012-00-00');
SET sql_mode='HIGH_NOT_PRECEDENCE';
SET sql_mode='MySQL40';
SET @a=0, @b=0;
SELECT @a, @b;
```

`SELECT ''` 返回空白且非 NULL 的单元格。`'' IS NULL` 为 `0`。`1 << 2` 为 `4`。`~5` 为 `18446744073709551610`。`SELECT 1 FROM dual` 返回一行。`NULL AND 1` 为 NULL，`0 AND NULL` 为 `0`。`SELECT 1--1` 返回 `2`。`/*!32301 +1 */` 会执行，`/*M!0000 +1 */` 仍是注释。`'a'='A'` 和 `'å'='ä'` 为 `1`。`DATE` 值 `2012-00-00` 返回 errno 1292。在 `HIGH_NOT_PRECEDENCE` 下，对 `(0), (1), (NULL)` 执行 `NOT a BETWEEN 2 AND 3` 不返回行。`SET sql_mode='MySQL40'` 返回 errno 1231。`SET @a=0, @b=0` 会设置两个变量，下一条语句仍返回结果集。未设置的 `information_schema` 注释是空白字符串，`CHAR_LENGTH` 为 `0`。

## 修复之后的首个失败点

| 文件 | 首个失败点 | 原因 |
|------|------------|------|
| alias | `CREATE TABLE` 带 `DEFAULT '0000-00-00'`，errno 1067 | MySQL 8.0 拒绝该默认值。 |
| select、join | `SET @save_join_cache_level=@@join_cache_level`，errno 1193 | MariaDB 变量。MySQL 8.0 没有 `join_cache_level`。 |
| comments | `/*M!0000 +1 */` 执行成功 | MySQL 8.0 把这段文字当作注释。MariaDB 期望 errno 1064。该行之前的语句与 MySQL 8.0 一致，包括 `1--1` 和版本注释。 |
| 1st | `show databases` 的结果不同 | MariaDB 的 `mtr` 和 `mysql.*` 目录。 |
| adddate_454 | 插入 `2012-00-00`，errno 1292 | MySQL 8.0 默认 `sql_mode` 拒绝零日期。MariaDB 结果文件期望插入成功。 |
| almost_full、delete、order_by | `mtr.add_suppression`，errno 1305 | MariaDB 测试框架。MySQL 8.0 返回相同 errno。 |
| alter_table_lock | `SET @max_session_mem_used_save=@@max_session_mem_used`，errno 1193 | MariaDB 变量。 |
| analyze_stmt | `join_cache_level` | MariaDB 变量。 |
| ansi | `SET sql_mode="MySQL40"`，errno 1231 | MySQL 8.0 拒绝该模式名。 |
| bigint | 有符号 `BIGINT` 插入 `18446744073709551615`，第 4 行 errno 1264 | MySQL 8.0 拒绝溢出。 |
| binary | 在 `'å'` 之后插入 `'ä'`，errno 1062 | MySQL 8.0 的 `utf8mb4_0900_ai_ci` 把这两个主键值视为相等。 |
| bool | 通过 | |
| bulk_replace | 通过 | |
| case、cast、compare、union、having | `EXPLAIN EXTENDED` | MySQL 8.0 已移除。MySQL 8.0 返回 errno 1064。 |
| comment_column、comment_index、comment_table | `information_schema.global_variables`，errno 1109 | MariaDB 目录名。MySQL 8.0 返回 errno 1109。 |
| check_constraint | `@@check_constraint_checks`，errno 1193 | MariaDB 变量。 |
| insert | 时间戳值 `0`，第 3 行 errno 1292 | MySQL 8.0 拒绝该时间戳。 |
| update | `information_schema.system_variables`，errno 1109 | MariaDB 目录名。 |
| limit | `EXECUTE` 的 `LIMIT 'qwe'`，errno 1210 | MySQL 8.0 拒绝该参数。MariaDB 接受。 |
| view | 跳过，退出码 62 | 未加载分区。 |
| group_by | 插入 `0000-00-00`，errno 1292 | 同样是 MySQL 8.0 拒绝零日期。 |

## 这次修到的 rusql 行为

空字符串与 SQL NULL 分开存储。`ORDER BY 1` 按第一列输出排序。显式 NULL 不会被列默认值替换。从表中选择字面量可以执行。`DUAL` 返回一行。`<<`、`>>` 和 `~` 可以执行。`IS FALSE`、`IS TRUE`、`IS UNKNOWN` 可以执行。`MIN` 和 `MAX` 接受表达式。`ZEROFILL` 可以解析，并按宽度补零。`CONV`、`ELT`、`FIELD` 可以执行。十六进制字面量按整数值插入。`SET @a=1, @b=2` 会设置两个用户变量，并只返回一个 OK 包。`EXECUTE ... USING` 会绑定用户变量。`CREATE TABLE ... KEY (...)` 会创建索引。`AND`、`OR`、`NOT` 遵循 SQL 三值逻辑，`WHERE` 只保留 TRUE。`NOT (a BETWEEN ...)` 会丢掉 NULL 行。`HIGH_NOT_PRECEDENCE` 把 `NOT a BETWEEN` 解析成 `(NOT a) BETWEEN`。`SET sql_mode=default` 恢复文档中的默认模式。非数字的预处理 `LIMIT` 返回 errno 1210。未设置的 `COLUMN_COMMENT`、`COMMENT`、`INDEX_COMMENT`、`TABLE_COMMENT` 是空白字符串。

解析前按 MySQL 注释规则处理。`/*!##### ... */` 在版本为 0 或不大于 80033 时执行。`/*M! ... */` 仍是注释。`--` 只有在下一个字符是空白或语句结束时才开始注释，因此 `1--1` 为 `2`。`#` 开始注释。被去掉的注释变成一个空格。

`SELECT` 的字符串比较使用 `utf8mb4_0900_ai_ci`，因此 `'a'='A'` 和 `'å'='ä'` 为真。`CHAR` 主键把这些值视为重复。日期列的 `DEFAULT '0000-00-00'` 返回 errno 1067。时间戳值 `0` 返回 errno 1292。大于 `9223372036854775807` 的有符号 `BIGINT` 返回 errno 1264，消息里带行号。未知的 `sql_mode` 记号返回 errno 1231。`SET @x=@@unknown` 返回 errno 1193。`@@optimizer_switch` 返回 MySQL 8.0.46 的默认字符串，MariaDB 独有的标志返回 errno 1231。调用不存在的存储过程返回 errno 1305，并写出 `schema.procedure`。未知的 `information_schema` 表返回 errno 1109。

## 出错后继续执行的重跑

对 `main/select.test` 使用 `mariadb-test --continue-on-error` 时，退出码仍是 1。最近一次重跑记录了 72 处查询失败。`join_cache_level`、`tmp_memory_table_size` 这类 MariaDB 测试变量仍返回 errno 1193。`EXPLAIN EXTENDED` 仍返回 errno 1064，这与 MySQL 8.0 相同。这些停点不是 rusql 的缺陷。

这一轮还修了这些与 MySQL 不一致的地方：`GROUP BY 1`、`INSERT IGNORE` 写入 `0000-00-00`、没有 `GROUP BY` 的 `SELECT a, COUNT(*)` 返回 errno 1140、`STR_TO_DATE`、`FORMAT`、`GROUP_CONCAT`、`FIND_IN_SET`、`@@sort_buffer_size`、`@@sql_buffer_result`、`@@big_tables`、`PASSWORD()` 返回 errno 1064、`FLUSH STATUS`、缺失函数的 `DROP FUNCTION` 返回 errno 1305、在当前数据库中创建的存储函数、无参数的确定性函数每个语句只计算一次、`CROSS JOIN`、括号中的逗号连接、非法 `DATE` 比较返回 errno 1525、没有 `GROUP BY` 的 `HAVING`、相关标量子查询、`ROW(...)` 比较，以及多行标量子查询返回 errno 1242。`SELECT * FROM mysql.time_zone` 返回 MySQL 的两列，没有数据行。

之后的重跑在这些地方也与 MySQL 8.0 一致：空白列名的 `ALTER VIEW` 返回 errno 1166、嵌套 `JOIN ... ON ... ON`、括号多表连接的 `EXPLAIN`、`STR_TO_DATE(...) BETWEEN` 日期时间字符串，以及缺失函数返回 errno 1305。`SELECT 1 EXCEPT SELECT 2` 的结果列名是 `1`。`CALL` 保留过程结果的列名。

`GEOMFROMTEXT` 是 MariaDB 的名字；MySQL 8.0.46 对它返回 errno 1305。非法日期比较、零日期插入、`PASSWORD()`、`EXPLAIN EXTENDED`，以及若干 `GROUP BY` 的 errno 1055 与 MySQL 8.0 一致，但仍与 MariaDB 结果文件不同。

同一次重跑不再停在这些与 MySQL 不一致的地方：唯一索引允许多个 NULL；`NO_UNSIGNED_SUBTRACTION` 把无符号整数上的 `-1` 存成 `0`；`USING` 连接在 `id` 不明确时返回 errno 1052；`LIKE` 保留 `\%`，并遵守 `NO_BACKSLASH_ESCAPES`；`LIMIT 2, -1` 返回 errno 1064；`CREATE TABLE (a INT KEY, b INT)` 会建立主键；视图列名为空白时返回 errno 1166。`INSERT IGNORE INTO t1 VALUES ()` 会写入整数的隐式默认值 `0`。

`ORDER BY a COLLATE latin1_german2_ci` 现在返回 errno 1253，与 MySQL 8.0 对 `utf8mb4` 列的结果相同。MariaDB 的结果文件期望这条查询成功，因此 MariaDB 记录仍然不同。
