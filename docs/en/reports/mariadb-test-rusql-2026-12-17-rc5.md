# MariaDB mariadb-test against rusql 0.1.0-rc5 — 2026-12-17

**Audience:** someone comparing this tag with the [2026-12-16 slice](mariadb-test-rusql-2026-12-16.md).

**简体中文:** [mariadb-test-rusql-2026-12-17-rc5.md](../../zh-CN/reports/mariadb-test-rusql-2026-12-17-rc5.md)

**Environment:** 2026-12-17 15:03 Asia/Shanghai. rusql `rusql-server 0.1.0-rc5` (`6d19324`, the `v0.1.0-rc5` tag) on `127.0.0.1:3326`, debug build, `--wal-sync none`, data dir `/tmp/rusql-mtr-rc5-data`, user `root` with no password. `SELECT VERSION()` is `8.0.33-rusql`. Client and suite from Ubuntu packages `mariadb-test` and `mariadb-test-data` `1:10.11.14-0ubuntu0.24.04.1`. `mariadb-test` reports `Ver 3.5 Distrib 10.11.14-MariaDB`. Suite directory `/usr/share/mysql/mysql-test`. The installed `mariadbd` was not the server under test.

This slice uses the same 30 `main` files as the December 16 run: a `.result` file and no `.opt` restart file. The database `test` was dropped and created before each case. Each case had a 40 second limit. MariaDB `.result` files are still MariaDB's own output. They do not replace `mysql-diff` and they do not complete MySQL 8.0.

## What changed since December 16

On rc3, 11 of these cases died because `mariadb-test` leaves `CLIENT_DEPRECATE_EOF` unset and rusql omitted the metadata EOF. rc5 sends that EOF (`push_metadata_eof` in `crates/rusql-protocol/src/response.rs`). Before this slice, the `mariadb` command-line client ran `SELECT 1` and `SHOW DATABASES` and printed the rows.

The client can now read result sets. The score is no longer "the client stopped before any comparison." It is "the first rejected statement, one full transcript diff, and one empty statement that closed the connection."

## How the slice was run

```bash
mariadb --no-defaults -h127.0.0.1 -P3326 -uroot --skip-ssl \
  -e "DROP DATABASE IF EXISTS test; CREATE DATABASE test"

mariadb-test --no-defaults --host=127.0.0.1 --port=3326 --user=root --skip-ssl \
  --database=test \
  --test-file=main/<name>.test \
  --result-file=main/<name>.result \
  --logdir=/tmp/mtr-rusql-rc5/logs
```

`mariadb-test-run --extern` was not the measurement. It still wants the `mtr` schema and can restart the server. The names are `alias`, `select`, `comments`, `1st`, `adddate_454`, `almost_full`, `alter_table_lock`, `analyze_stmt`, `ansi`, `bigint`, `binary`, `bool`, `bulk_replace`, `case`, `cast`, `comment_column`, `comment_index`, `comment_table`, `compare`, `check_constraint`, `join`, `insert`, `update`, `delete`, `limit`, `union`, `view`, `order_by`, `group_by`, `having`.

## Summary

| Result | Cases | Meaning |
|--------|------:|---------|
| Pass | 0 | Transcript matched the MariaDB `.result` file |
| Result diff | 1 | The case finished and the transcript differed (`main.1st`) |
| Hang | 1 | `main.comments` was still running at 40 seconds |
| SQL | 28 | rusql returned a SQL error before the transcript was compared |
| Protocol, client could not read a result | 0 | The December 16 metadata-EOF failure did not recur |

## Per-test results

| Test | Class | First stop |
|------|-------|------------|
| `main.alias` | sql | Line 6, `CREATE TABLE ... ENGINE=MyISAM`. Errno 1286 |
| `main.select` | sql | Include `default_optimizer_switch.inc`, `SET optimizer_switch=...`. Errno 1193 |
| `main.comments` | hang | `select 1+2/*hello*/+3` returned 6 and the next comment select returned 1. The following lone `;`, which the test expects as errno 1065, closed the connection with `Invalid MySQL packet`. Killed at 40 seconds |
| `main.1st` | diff | Transcript compared. `SHOW DATABASES` lacks `mtr`. `SHOW TABLES IN mysql` returns column `Tables_in_test` and none of the MariaDB `mysql.*` tables |
| `main.adddate_454` | sql | Line 7, `UPDATE IGNORE t1 ...`. Errno 1146, table `test.ignore` |
| `main.almost_full` | sql | Line 5, `call mtr.add_suppression(...)`. Errno 1105 |
| `main.alter_table_lock` | sql | Line 14, `SET SESSION max_session_mem_used=8192`. Errno 1193. The empty `SELECT * FROM t1` before it returned |
| `main.analyze_stmt` | sql | Line 6, `SET join_cache_level=2`. Errno 1193 |
| `main.ansi` | sql | Line 21, `SELECT id,NULL,1,... GROUP BY id`. Errno 1105, a NULL select item |
| `main.bigint` | sql | Line 11, `select ... -2147483648 ...`. Errno 1105, unary minus |
| `main.binary` | sql | Line 9, `char(20) binary`. Errno 1064 |
| `main.bool` | sql | Line 14, `WHERE IF(a AND 1, 0, 1)`. Errno 1105 |
| `main.bulk_replace` | sql | Line 9, `REPLACE` of a duplicate key. Errno 1062 |
| `main.case` | sql | Line 8, `CASE BINARY "b"`. Errno 1105. The earlier `CASE "b"` returned |
| `main.cast` | sql | Line 6, `SET timestamp=...`. Errno 1193 |
| `main.comment_column` | sql | Line 4, `CREATE TABLE ... COMMENT`. Errno 1064 |
| `main.comment_index` | sql | Line 4, `CREATE TABLE ... COMMENT`. Errno 1064 |
| `main.comment_table` | sql | Line 2, `CREATE TABLE ... COMMENT`. Errno 1064 |
| `main.compare` | sql | Line 31, `HEX(a)`. Errno 1105. The `EXPLAIN` earlier in the file returned a plan |
| `main.check_constraint` | sql | Line 6, `CREATE TABLE ... ENGINE=myisam`. Errno 1286 |
| `main.join` | sql | Same `optimizer_switch` include as `main.select`. Errno 1193 |
| `main.insert` | sql | Line 11, `INSERT ... VALUES (a+2)`. Errno 1105 |
| `main.update` | sql | Line 6, mysqltest `if (select version() like ...)`. Errno 1105 |
| `main.delete` | sql | Line 5, `call mtr.add_suppression(...)`. Errno 1105 |
| `main.limit` | sql | Line 10, `INSERT () VALUES ()`. Errno 1105 |
| `main.union` | sql | Line 13, a later `UNION` with a different column count. Errno 1105. The earlier `UNION DISTINCT` returned |
| `main.view` | sql | Line 1, mysqltest `if` over `INFORMATION_SCHEMA.PLUGINS`. Errno 1146 |
| `main.order_by` | sql | Line 6, `call mtr.add_suppression(...)`. Errno 1105 |
| `main.group_by` | sql | Line 10, `GROUP BY SUM(1)`. rusql errno 1105; the test expected errno 1111 |
| `main.having` | sql | Line 9, `EXPLAIN EXTENDED ...`. Errno 1064 |

## How to read the 0

Eight of the SQL stops are still the MariaDB harness, not a statement a person types: `mtr.add_suppression` (`almost_full`, `delete`, `order_by`), `SET optimizer_switch` (`select`, `join`), `SET join_cache_level` (`analyze_stmt`), and a mysqltest `if` (`update`, `view`).

The other stops are real rusql gaps, and several of them are only visible because result sets now come back:

- `ENGINE=MyISAM` / `ENGINE=myisam` is errno 1286 (`alias`, `check_constraint`).
- `UPDATE IGNORE` is read as a table named `ignore` (`adddate_454`).
- `COMMENT`, `char(20) binary`, unary minus, `INSERT ... VALUES (a+2)`, `INSERT () VALUES ()`, `SET timestamp`, `HEX`, a NULL select item, `IF` in `WHERE`, `EXPLAIN EXTENDED`, and `REPLACE` on a duplicate key still fail.
- `GROUP BY SUM(1)` is illegal on MariaDB too. rusql rejects it with errno 1105 instead of 1111.
- `main.1st` is the one case whose whole transcript was compared. rusql has no `mtr` database, and `SHOW TABLES IN mysql` does not list MariaDB's privilege and time-zone tables.
- `main.comments` now executes the comment selects. It then waits on a lone `;` that should be errno 1065. The server log for that connection is `Invalid MySQL packet`.

A later slice can measure ordinary `SELECT` agreement by skipping `mtr.*`, MariaDB-only variables, and `ENGINE=MyISAM`, and by answering the empty statement with errno 1065.
