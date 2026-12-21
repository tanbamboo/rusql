# MariaDB mariadb-test first stops against rusql — 2026-12-21

**简体中文:** [mariadb-test-fixes-2026-12-21.md](../../zh-CN/reports/mariadb-test-fixes-2026-12-21.md)

This rerun classifies the same 30 `main` files used for the rc5 measurement. MySQL 8.0.46 is the oracle. A MariaDB `.result` mismatch is not, by itself, a rusql bug. `bool` and `bulk_replace` are the files whose transcripts matched.

The server under test was a debug `rusql-server` on `127.0.0.1:3326`, `--wal-sync none`. Each file got `DROP DATABASE IF EXISTS test; CREATE DATABASE test;`. The client was Ubuntu `mariadb-test` `1:10.11.14`. After the fixes below, each remaining first stop is the same statement MySQL 8.0.46 stops on, or the MariaDB result file differs for a catalog MySQL does not have.

## How to retest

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

`SELECT ''` returns a blank non-NULL cell. `'' IS NULL` is `0`. `1 << 2` is `4`. `~5` is `18446744073709551610`. `SELECT 1 FROM dual` returns one row. `NULL AND 1` is NULL and `0 AND NULL` is `0`. `SELECT 1--1` returns `2`. `/*!32301 +1 */` runs, and `/*M!0000 +1 */` stays a comment. `'a'='A'` and `'å'='ä'` are `1`. A `DATE` value `2012-00-00` returns errno 1292. With `HIGH_NOT_PRECEDENCE`, `NOT a BETWEEN 2 AND 3` keeps no row from `(0), (1), (NULL)`. `SET sql_mode='MySQL40'` returns errno 1231. `SET @a=0, @b=0` assigns both variables and the next statement still returns a result set. An `information_schema` comment that was never set is a blank string, and `CHAR_LENGTH` of that comment is `0`.

## First stop after the fixes

| File | First stop | Cause |
|------|------------|-------|
| alias | `CREATE TABLE` with `DEFAULT '0000-00-00'`, errno 1067 | MySQL 8.0 rejects that default. |
| select, join | `SET @save_join_cache_level=@@join_cache_level`, errno 1193 | MariaDB variable. MySQL 8.0 does not have `join_cache_level`. |
| comments | `/*M!0000 +1 */` succeeds | MySQL 8.0 treats that text as a comment. MariaDB expects errno 1064. The statements before that line match MySQL 8.0, including `1--1` and version comments. |
| 1st | result differs at `show databases` | MariaDB `mtr` and `mysql.*` catalog. |
| adddate_454 | `INSERT` of `2012-00-00`, errno 1292 | MySQL 8.0 default `sql_mode` rejects the zero date. The MariaDB file expects the insert to succeed. |
| almost_full, delete, order_by | `mtr.add_suppression`, errno 1305 | MariaDB test harness. MySQL 8.0 returns the same errno. |
| alter_table_lock | `SET @max_session_mem_used_save=@@max_session_mem_used`, errno 1193 | MariaDB variable. |
| analyze_stmt | `join_cache_level` | MariaDB variable. |
| ansi | `SET sql_mode="MySQL40"`, errno 1231 | MySQL 8.0 rejects that mode name. |
| bigint | signed `BIGINT` insert of `18446744073709551615`, errno 1264 at row 4 | MySQL 8.0 rejects the overflow. |
| binary | `INSERT` of `'ä'` after `'å'`, errno 1062 | MySQL 8.0 `utf8mb4_0900_ai_ci` treats those primary-key values as equal. |
| bool | passed | |
| bulk_replace | passed | |
| case, cast, compare, union, having | `EXPLAIN EXTENDED` | Removed in MySQL 8.0. MySQL 8.0 returns errno 1064. |
| comment_column, comment_index, comment_table | `information_schema.global_variables`, errno 1109 | MariaDB catalog name. MySQL 8.0 returns errno 1109. |
| check_constraint | `@@check_constraint_checks`, errno 1193 | MariaDB variable. |
| insert | timestamp value `0`, errno 1292 at row 3 | MySQL 8.0 rejects that timestamp. |
| update | `information_schema.system_variables`, errno 1109 | MariaDB catalog name. |
| limit | `EXECUTE` of `LIMIT 'qwe'`, errno 1210 | MySQL 8.0 rejects the argument. MariaDB accepts it. |
| view | skipped, exit 62 | partitioning is not loaded. |
| group_by | `INSERT` of `0000-00-00`, errno 1292 | Same MySQL 8.0 zero-date rejection. |

## rusql fixes in this pass

Empty string is stored separately from SQL NULL. `ORDER BY 1` sorts by the first output column. `INSERT` of an explicit NULL is not replaced by the column default. `SELECT` of a literal from a table works. `DUAL` returns one row. `<<`, `>>`, and `~` run. `IS FALSE`, `IS TRUE`, and `IS UNKNOWN` run. `MIN` and `MAX` accept an expression. `ZEROFILL` parses and pads the stored integer. `CONV`, `ELT`, and `FIELD` run. A hex literal inserts as its integer value. `SET @a=1, @b=2` assigns both user variables and returns one OK packet. `EXECUTE ... USING` binds user variables. `CREATE TABLE ... KEY (...)` creates the index. `AND` / `OR` / `NOT` follow SQL three-valued logic, and `WHERE` keeps only TRUE. `NOT (a BETWEEN ...)` drops a NULL row. `HIGH_NOT_PRECEDENCE` parses `NOT a BETWEEN` as `(NOT a) BETWEEN`. `SET sql_mode=default` restores the documented default mode. A non-numeric prepared `LIMIT` returns errno 1210. An unset `COLUMN_COMMENT`, `COMMENT`, `INDEX_COMMENT`, or `TABLE_COMMENT` is a blank string.

MySQL comment rules now apply before parsing. `/*!##### ... */` runs when the version is 0 or at most 80033. `/*M! ... */` stays a comment. `--` starts a comment only when the next character is whitespace or the end of the statement, so `1--1` is `2`. `#` starts a comment. A removed comment becomes one space.

`SELECT` string comparison uses `utf8mb4_0900_ai_ci`, so `'a'='A'` and `'å'='ä'` are true. A `CHAR` primary key treats those values as duplicates. `CREATE TABLE` with `DEFAULT '0000-00-00'` on a date column returns errno 1067. A timestamp value `0` returns errno 1292. A signed `BIGINT` value above `9223372036854775807` returns errno 1264, and the message names the row. An unknown `sql_mode` token returns errno 1231. `SET @x=@@unknown` returns errno 1193. `@@optimizer_switch` returns the MySQL 8.0.46 default string, and a MariaDB-only flag returns errno 1231. `CALL` of a missing procedure returns errno 1305 and names `schema.procedure`. An unknown `information_schema` table returns errno 1109.

## Continue-on-error rerun

`mariadb-test --continue-on-error` on `main/select.test` still exits 1. The latest rerun recorded 72 query failures. MariaDB harness variables such as `join_cache_level` and `tmp_memory_table_size` stay errno 1193. `EXPLAIN EXTENDED` stays errno 1064, which is what MySQL 8.0 returns. Those stops are not rusql bugs.

Later MySQL mismatches fixed in this pass: `GROUP BY 1`, `INSERT IGNORE` of `0000-00-00`, errno 1140 for `SELECT a, COUNT(*)` without `GROUP BY`, `STR_TO_DATE`, `FORMAT`, `GROUP_CONCAT`, `FIND_IN_SET`, `@@sort_buffer_size`, `@@sql_buffer_result`, `@@big_tables`, `PASSWORD()` errno 1064, `FLUSH STATUS`, missing `DROP FUNCTION` errno 1305, a stored function created in the current database, a deterministic no-argument function evaluated once per statement, `CROSS JOIN`, parenthesized comma joins, invalid `DATE` comparisons errno 1525, `HAVING` without `GROUP BY`, correlated scalar subqueries, `ROW(...)` comparison, and a multi-row scalar subquery errno 1242. `SELECT * FROM mysql.time_zone` returns the two MySQL columns and no rows.

The later rerun also matches MySQL 8.0 for `ALTER VIEW` of a blank column name (errno 1166), nested `JOIN ... ON ... ON`, `EXPLAIN` of a parenthesized multi-table join, `STR_TO_DATE(...) BETWEEN` a datetime string, and a missing function (errno 1305). `SELECT 1 EXCEPT SELECT 2` names the result column `1`. `CALL` keeps the procedure result column name.

`GEOMFROMTEXT` is a MariaDB name; MySQL 8.0.46 returns errno 1305 for it. Invalid date comparisons, zero-date inserts, `PASSWORD()`, `EXPLAIN EXTENDED`, and several `GROUP BY` errno 1055 results match MySQL 8.0 and still differ from the MariaDB result file.

The same rerun no longer stops on these MySQL mismatches: a unique index now accepts more than one NULL, `NO_UNSIGNED_SUBTRACTION` stores `-1` in an unsigned integer as `0`, a `USING` join reports errno 1052 when `id` is ambiguous, `LIKE` keeps `\%` and honors `NO_BACKSLASH_ESCAPES`, `LIMIT 2, -1` returns errno 1064, `CREATE TABLE (a INT KEY, b INT)` creates a primary key, and a view column whose name is blank returns errno 1166. `INSERT IGNORE INTO t1 VALUES ()` stores the implicit integer default `0`.

`ORDER BY a COLLATE latin1_german2_ci` now returns errno 1253, the same errno MySQL 8.0 returns for a `utf8mb4` column. The MariaDB result file expects that query to succeed, so the MariaDB transcript still differs.
