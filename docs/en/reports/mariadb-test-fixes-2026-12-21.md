# MariaDB mariadb-test first stops against rusql — 2026-12-21

**简体中文:** [mariadb-test-fixes-2026-12-21.md](../../zh-CN/reports/mariadb-test-fixes-2026-12-21.md)

This rerun classifies the same 30 `main` files used for the rc5 measurement. MySQL 8.0.46 is the oracle. A MariaDB `.result` mismatch is not, by itself, a rusql bug. `bool` and `bulk_replace` are the files whose transcripts matched.

The server under test was a debug `rusql-server` on `127.0.0.1:3326`, `--wal-sync none`. Each file got `DROP DATABASE IF EXISTS test; CREATE DATABASE test;`. The client was Ubuntu `mariadb-test` `1:10.11.14`.

## How to retest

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

`SELECT ''` returns a blank non-NULL cell. `'' IS NULL` is `0`. `1 << 2` is `4`. `~5` is `18446744073709551610`. `SELECT 1 FROM dual` returns one row. `NULL AND 1` is NULL and `0 AND NULL` is `0`. A `DATE` value `2012-00-00` returns errno 1292. With `HIGH_NOT_PRECEDENCE`, `NOT a BETWEEN 2 AND 3` keeps no row from `(0), (1), (NULL)`. `SET @a=0, @b=0` assigns both variables and the next statement still returns a result set. An `information_schema` comment that was never set is a blank string, and `CHAR_LENGTH` of that comment is `0`.

## First stop after the fixes

| File | First stop | Cause |
|------|------------|-------|
| alias | `GROUP BY kundentyp` with `kategorie` in the select list, errno 1055 | MySQL 8.0 `ONLY_FULL_GROUP_BY`. The MariaDB file expects success. |
| select, join | `include/default_optimizer_switch.inc` | MariaDB optimizer flags. MySQL 8.0 rejects that `SET` with errno 1231. |
| comments | `/*M!0000 +1 */` succeeds | MySQL 8.0 treats that text as a comment. MariaDB expects errno 1064. |
| 1st | result differs at `show databases` | MariaDB `mtr` and `mysql.*` catalog. |
| adddate_454 | `INSERT` of `2012-00-00`, errno 1292 | MySQL 8.0 default `sql_mode` rejects the zero date. The MariaDB file expects the insert to succeed. |
| almost_full, delete, order_by | `mtr.add_suppression` | MariaDB test harness. |
| alter_table_lock | `max_session_mem_used` | MariaDB variable. |
| analyze_stmt | `join_cache_level` | MariaDB variable. |
| ansi | `GROUP BY id2`, errno 1055 | MySQL 8.0 `ONLY_FULL_GROUP_BY`. |
| bigint | `SET STATEMENT ... FOR` | MariaDB syntax. MySQL 8.0 returns errno 1064. |
| binary | `GROUP BY binary b LIKE ''`, errno 1055 | MySQL 8.0 `ONLY_FULL_GROUP_BY`. |
| bool | passed | |
| bulk_replace | passed | |
| case, cast, compare, union, having | `EXPLAIN EXTENDED` | Removed in MySQL 8.0. MySQL 8.0 returns errno 1064. |
| comment_column, comment_index, comment_table | `information_schema.global_variables` | MariaDB catalog name. MySQL 8.0 has no such table. The comment queries before that statement match the MariaDB result file, including blank comments and `CHAR_LENGTH` 0. |
| check_constraint | errno 3819 | MySQL 8.0 check-constraint errno. MariaDB expects 4025. |
| insert | `INSERT` of NULL into `NOT NULL`, errno 1048 | MySQL 8.0 strict mode. The MariaDB file expects a warning and `0`. |
| update | `information_schema.system_variables` | MariaDB catalog name. |
| limit | `EXECUTE` of `LIMIT 'qwe'`, errno 1210 | MySQL 8.0 rejects the argument. MariaDB accepts it. |
| view | skipped, exit 62 | partitioning is not loaded. |
| group_by | `INSERT` of `0000-00-00`, errno 1292 | Same MySQL 8.0 zero-date rejection. |

## rusql fixes in this pass

Empty string is stored separately from SQL NULL. `ORDER BY 1` sorts by the first output column. `INSERT` of an explicit NULL is not replaced by the column default. `SELECT` of a literal from a table works. `DUAL` returns one row. `<<`, `>>`, and `~` run. `IS FALSE`, `IS TRUE`, and `IS UNKNOWN` run. `MIN` and `MAX` accept an expression. `ZEROFILL` parses and pads the stored integer. `CONV`, `ELT`, and `FIELD` run. A hex literal inserts as its integer value. `SET @a=1, @b=2` assigns both user variables and returns one OK packet. `EXECUTE ... USING` binds user variables. `CREATE TABLE ... KEY (...)` creates the index. `AND` / `OR` / `NOT` follow SQL three-valued logic, and `WHERE` keeps only TRUE. `NOT (a BETWEEN ...)` drops a NULL row. `HIGH_NOT_PRECEDENCE` parses `NOT a BETWEEN` as `(NOT a) BETWEEN`. `SET sql_mode=default` restores the documented default mode. A non-numeric prepared `LIMIT` returns errno 1210. An unset `COLUMN_COMMENT`, `COMMENT`, `INDEX_COMMENT`, or `TABLE_COMMENT` is a blank string.
