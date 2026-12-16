# MariaDB mariadb-test against rusql — 2026-12-16

**Audience:** someone who wants to know what happened when MariaDB's own test client was pointed at rusql, and how that suite records MariaDB behavior that differs from MySQL.

**简体中文:** [mariadb-test-rusql-2026-12-16.md](../../zh-CN/reports/mariadb-test-rusql-2026-12-16.md)

This run does **not** advance the MySQL 8.0 goal. It does **not** replace `mysql-diff`. MariaDB's `.result` files are a different oracle: they already describe MariaDB 10.11, not MySQL 8.0. A server that matched MySQL 8.0 would still fail many of those files.

**Environment:** 2026-12-16 10:42 Asia/Shanghai. rusql `rusql-server 0.1.0-rc3` (`4fa6579`) on `127.0.0.1:3326`, `--wal-sync none`, data dir `/tmp/rusql-mtr-data`, user `root` with no password. Client and suite from Ubuntu packages `mariadb-test` and `mariadb-test-data` `1:10.11.14-0ubuntu0.24.04.1`. `mariadb-test` reports `Ver 3.5 Distrib 10.11.14-MariaDB`. Suite directory `/usr/share/mysql/mysql-test`. The installed `mariadbd` was not the server under test.

## What the two programs are

`mariadb-test` (historically `mysqltest`) reads one `.test` file, sends SQL and runner commands to one server, and diffs the transcript against a `.result` file. A mismatch is a failure. The driver `mariadb-test-run.pl` (`mtr`, `mysql-test-run.pl`) is a different program: it starts `mariadbd`, applies `suite.opt`, `*.opt`, `*.cnf`, and combinations, and can restart the server between tests.

Suites live in `mysql-test/main` and `mysql-test/suite/<name>`. This package's main suite has 1274 `.test` files. Includes are `*.inc`. Overlays are extra directories that replace files for one engine. Combinations rerun one test under several `my.cnf` sections (for example `binlog-format=row|statement|mixed`).

`--extern` tells the driver to use an already running server. MariaDB's `mysql-test/README` says the default suite must not be run that way: many tests restart the server, load plugins, or open extra connections. This report runs a named slice, not the default suite.

rusql's own extractor in [tests/mysql-test/SKIPS.md](../../../tests/mysql-test/SKIPS.md) still skips the official runner. That row stays accurate: the runner was tried here, and it did not become a gate.

## How the slice was run

rusql listened on port 3326. Before each case the database `test` was dropped and created again, so one case could not leave tables for the next.

Direct client, from `/usr/share/mysql/mysql-test`:

```bash
mariadb-test --no-defaults --host=127.0.0.1 --port=3326 --user=root --skip-ssl \
  --database=test \
  --test-file=main/<name>.test \
  --result-file=main/<name>.result \
  --logdir=/tmp/mtr-rusql/logs
```

Driver probe:

```bash
./mariadb-test-run --vardir=/tmp/mtr-vardir --tmpdir=/tmp/mtr-tmp \
  --extern host=127.0.0.1 --extern port=3326 --extern user=root \
  --skip-ssl --force --max-test-fail=0 main.alias
```

The 30 names are `main` tests that have a `.result` and no `.opt` restart file: `alias`, `select`, `comments`, `1st`, `adddate_454`, `almost_full`, `alter_table_lock`, `analyze_stmt`, `ansi`, `bigint`, `binary`, `bool`, `bulk_replace`, `case`, `cast`, `comment_column`, `comment_index`, `comment_table`, `compare`, `check_constraint`, `join`, `insert`, `update`, `delete`, `limit`, `union`, `view`, `order_by`, `group_by`, `having`.

## Summary

| Result | Cases | Meaning |
|--------|------:|---------|
| Pass | 0 | Transcript matched the MariaDB `.result` file |
| Protocol | 11 | The client never finished a result set, or the query bytes were not UTF-8 |
| SQL | 19 | rusql returned a SQL error before any `.result` line was compared |
| MariaDB-versus-MySQL divergence | 0 | No case reached a result comparison |

The driver did not run `main.alias`. During "Checking supported features" it executes `/usr/bin/mariadb --silent -e "use mysql; SHOW VARIABLES"`. That command is a result set. The MariaDB client reported error 2000 and the driver stopped:

```text
mysql-test-run: *** ERROR: Could not connect to extern server using command:
'/usr/bin/mariadb --no-defaults --user=root --user=root --port=3326 --host=127.0.0.1 --silent -e "use mysql; SHOW VARIABLES"'
```

That failure is the harness. The 30-case table below is `mariadb-test` itself, which gets past login and then stops on the first result set or on an earlier SQL error.

No `.result` diff hunk exists for this run. The "first stop" column is the statement that aborted the test.

## Why result sets do not come back

`mariadb-test` 10.11 completed the handshake with capability word `0x80bfa28d`. `CLIENT_DEPRECATE_EOF` (`0x01000000`) is clear. The `mariadb` command-line client used `0x00bfa285`, and that bit is clear there too. Both clients still expect the classic text protocol: column count, column definitions, an EOF packet, rows, and a second EOF.

rusql's text result encoder in `crates/rusql-protocol/src/response.rs` (`text_resultset_typed`) writes the column count, the column definitions, the rows, and one end packet. It does not insert the metadata EOF when the client left `CLIENT_DEPRECATE_EOF` unset. The official MySQL 8.0 client sets that flag, which is why `mysql-diff` can read result sets. This MariaDB client does not.

A packet trace of `SHOW DATABASES` from `main.1st` shows column count, the `Database` column definition, then the row `information_schema` where the metadata EOF should be. The client reports `<Unknown> (2000): Unknown or undefined error code`. An empty result is worse: `main.alter_table_lock` reaches `SELECT * FROM t1` on an empty table and the client waits, because it treats the final EOF as the metadata EOF and then waits for rows. That case was killed after 8 seconds.

`main.alias` stops earlier, on a different protocol limit. The `.test` file is latin1. The byte of `ü` in `geprüft` is `0xFC`, which is not UTF-8. rusql rejects the COM_QUERY with errno 1064 `protocol parse error: Invalid MySQL packet`. ASCII statements before that INSERT, including `CREATE TABLE`, returned OK.

## Per-test results

| Test | Class | First stop |
|------|-------|------------|
| `main.alias` | protocol | Line 56, `INSERT` containing latin1 `0xFC`. Errno 1064, invalid packet |
| `main.select` | sql | Include `default_optimizer_switch.inc` line 11, `SET optimizer_switch=...`. Errno 1193 |
| `main.comments` | protocol | Line 5, `select 1+2/*hello*/+3`. Client error 2000 |
| `main.1st` | protocol | Line 4, `show databases`. Client error 2000 |
| `main.adddate_454` | protocol | Line 6, `select * from t1`. Client error 2000 |
| `main.almost_full` | sql | Line 5, `call mtr.add_suppression(...)`. Errno 1105, procedure does not exist |
| `main.alter_table_lock` | protocol | Log reached line 9, `SELECT * FROM t1` (empty). Client still running after 8s |
| `main.analyze_stmt` | sql | Line 6, `set join_cache_level=2`. Errno 1193 |
| `main.ansi` | protocol | Line 10, `select @@sql_mode`. Client error 2000 |
| `main.bigint` | sql | Line 11, `select ... -2147483648 ...`. Errno 1105, unary minus not supported |
| `main.binary` | sql | Line 9, `char(20) binary`. Errno 1064, parser stops at `binary` |
| `main.bool` | protocol | Line 9, `SELECT IF(NULL AND 1, ...)`. Client error 2000 |
| `main.bulk_replace` | sql | Line 9, `replace into t1 values (1,1,1),(2,2,2),(3,1,3)`. Errno 1062 on key `t1.b` |
| `main.case` | sql | Line 5, `CASE "b" when "a"`. Errno 1105, double-quoted string |
| `main.cast` | sql | Line 6, `SET timestamp=...`. Errno 1193 |
| `main.comment_column` | sql | Line 4, `CREATE TABLE ... COMMENT`. Errno 1064 at `COMMENT` |
| `main.comment_index` | sql | Line 4, `CREATE TABLE ... COMMENT`. Errno 1064 at `COMMENT` |
| `main.comment_table` | sql | Line 2, `CREATE TABLE ... COMMENT`. Errno 1064 at `COMMENT` |
| `main.compare` | protocol | Line 11, `explain select * from t1 ...`. Client error code 0 |
| `main.check_constraint` | protocol | Line 7, `show create table t1`. Client error code 0. The `CREATE TABLE ... CHECK` before it returned OK |
| `main.join` | sql | Same `optimizer_switch` include as `main.select`. Errno 1193 |
| `main.insert` | sql | Line 11, `insert into t1 values (a+2)`. Errno 1105, `a+2` in the value list |
| `main.update` | sql | Line 6, mysqltest `if (`select version() like ...`)`. Errno 1105 |
| `main.delete` | sql | Line 5, `call mtr.add_suppression(...)`. Errno 1105 |
| `main.limit` | sql | Line 10, `insert into t1 () values ()`. Errno 1105, column count 2 vs 0 |
| `main.union` | protocol | Line 10, `select ... union distinct select ...`. Client error 2000. The inserts above it returned OK |
| `main.view` | sql | Line 1, `SELECT COUNT(*) ... FROM INFORMATION_SCHEMA.PLUGINS`. Errno 1146 |
| `main.order_by` | sql | Line 6, `call mtr.add_suppression(...)`. Errno 1105 |
| `main.group_by` | sql | Line 10, `GROUP BY SUM(1)`. rusql errno 1105; the test expected errno 1111 |
| `main.having` | protocol | Line 5, `select count(a) ... having b > 0`. Client error 2000 |

## Why 0 of 30 passed

`mariadb-test` passes a case only when the whole transcript matches the `.result` file. Every case stopped at the first problem, so no transcript was compared. MySQL, MariaDB, and rusql can still agree on ordinary SQL. This run did not check that.

### Eleven cases never returned a result the client could read

These are the protocol rows above. `mariadb-test` 10.11 leaves `CLIENT_DEPRECATE_EOF` unset and still expects a metadata EOF between column definitions and rows. `text_resultset_typed` in `crates/rusql-protocol/src/response.rs` does not send that EOF. The official MySQL 8.0 client sets the flag, which is why the fundamental checklist on this build can read result sets (94 match, 4 difference, 0 gap against MySQL 8.0.46). This MariaDB client cannot.

A non-empty result becomes client error 2000. An empty result waits: `main.alter_table_lock` was still running after 8 seconds on `SELECT * FROM t1`. Statements before that result already succeeded:

- `CREATE TABLE` and the inserts in `main.union` returned OK. The failure is the following `UNION` select.
- `CREATE TABLE ... CHECK` in `main.check_constraint` returned OK. The failure is `SHOW CREATE TABLE`.
- `main.comments` dies on `select 1+2/*hello*/+3`, before any `/*!50700*/` or `/*M!*/` line.
- `main.1st`, `adddate_454`, `ansi`, `bool`, `compare`, and `having` die on the first `SHOW`, `SELECT`, or `EXPLAIN`.

`main.alias` is the same class for a different reason. The file is latin1. The `ü` in `geprüft` is byte `0xFC`. rusql rejects that COM_QUERY as errno 1064 `Invalid MySQL packet` because it requires UTF-8. MySQL and MariaDB accept the connection character set. The `CREATE TABLE` above that INSERT returned OK.

These 11 cases do not show that `SELECT`, `SHOW`, or `UNION` produced the wrong rows. They show that this client could not read the rows.

### Nineteen cases died on the first rejected statement

Several of those statements are MariaDB's test harness, not a statement a person types against MySQL or MariaDB:

- `call mtr.add_suppression(...)` in `almost_full`, `delete`, and `order_by`. Errno 1105. That procedure exists only inside `mtr`.
- `SET optimizer_switch=...` from `include/default_optimizer_switch.inc` in `select` and `join`. Errno 1193. The real `SELECT` and `JOIN` bodies never ran.
- `SET join_cache_level=2` in `analyze_stmt`. Errno 1193. That variable is MariaDB's, not a MySQL 8.0 fundamental.
- `INFORMATION_SCHEMA.PLUGINS` in `view`, line 1. Errno 1146. This is the test's plugin guard.
- `if (select version() like ...)` in `update`. That is a mysqltest conditional. rusql treated the condition as SQL and rejected `LIKE` with errno 1105.

The remaining stops are real rusql gaps, and they are narrower than "fundamental features do not work":

- `char(20) binary` and `COMMENT` on a column are parser rejects (errno 1064) in `binary` and the three `comment_*` tests.
- `select ... -2147483648` fails on unary minus (errno 1105) in `bigint`.
- `CASE "b"` fails because the executor does not accept a double-quoted string (errno 1105) in `case`.
- `REPLACE` hits a duplicate key (errno 1062) in `bulk_replace` instead of replacing the row.
- `INSERT ... VALUES (a+2)` and `INSERT () VALUES ()` fail in `insert` and `limit` (errno 1105).
- `SET timestamp=...` is an unknown variable (errno 1193) in `cast`.
- `GROUP BY SUM(1)` is illegal on MySQL and MariaDB too. rusql also rejects it, but with errno 1105 instead of 1111 (`group_by`). Both sides fail. The test still counts as failed because the errno text does not match.

### What the 0 means

- It means this client and this runner could not finish a case.
- It does not mean `CREATE`, `INSERT`, `SELECT 1`, or a simple filter were compared and found different. Several of those statements already returned OK inside the failing cases.
- It does not contradict the MySQL 8.0 checklist. That checklist uses the official MySQL client, which sets `CLIENT_DEPRECATE_EOF`.
- A later run can measure fundamental agreement only after rusql sends the classic metadata EOF to a client that did not set `CLIENT_DEPRECATE_EOF`, and after the slice skips `mtr.*` helpers and MariaDB-only setup variables.

## How MariaDB records differences from MySQL

MariaDB keeps its own expected transcript in `.result` files. A second file that says "this is what MySQL prints" is not part of the suite. The 10.11.14 tree records MariaDB-versus-MySQL behavior in four places. This rusql run did not reach a result comparison, so none of the 30 failures are that kind of difference. The mechanisms below are what the suite files do.

### 1. Executable comments

`main/comments.test` and `main/comments.result` are the portable-SQL mechanism. One script stays valid on both servers because the server, not a second result file, decides which comment body runs.

From the installed `comments.result` for MariaDB 10.11.14:

- `SELECT 1 /*!50699 +1*/` prints `2`. The comment runs.
- `SELECT 1 /*!50700 +1*/`, `/*!50999*/`, `/*!99999*/`, and `/*!110000*/` print `1`. MariaDB ignores MySQL-style comments whose version is in `50700..999999` territory that 10.x does not implement (MDEV-5009). The result file's own heading is "MySQL versions >= 5.7.x and < 10.0.0 are ignored".
- `SELECT 1 /*M!50700 +1*/` prints `2`. The `/*M!###### */` form runs on MariaDB even when the same number is ignored in `/*!###### */`.
- `SELECT 1 /*M!110000 +1*/` prints `1`. 10.11's version id is below `110000`, so that comment stays hidden.

`main.comments` on rusql stopped at line 5, `select 1+2/*hello*/+3`, with client error 2000. The `/*!50700*/` and `/*M!*/` lines were never sent, so rusql's handling of those comments was not measured.

MariaDB development after this package added reversed comments `/*!!version */` and `/*M!!version */` (MDEV-7381): the body runs only when the server is older than that version. `comments.test` in 10.11.14 does not contain those statements. They are not part of this run.

### 2. Modes

`SQL_MODE` is how MariaDB emulates other SQL dialects. `main/sql_mode.test` assigns `""`, `ansi_quotes`, `mysql323`, `mysql40`, and `postgresql,oracle,mssql,db2,maxdb`, then checks `SHOW CREATE TABLE`. `OLD_MODE` is a different variable, used to restore older MariaDB or MySQL behavior during an upgrade. A spider test in this tree sets `@@global.old_mode`. Neither variable selects the MySQL 8.0 test corpus or a MySQL `.result` file.

`main.ansi` died on `select @@sql_mode` with client error 2000. That is the result-set bug above, not a measured `sql_mode` value difference.

### 3. `.rdiff` is for MariaDB variants

This package contains 315 `.rdiff` files. `lib/mtr_cases.pm` picks the expected file by walking a preference list: more combination tags first, the overlay directory before the base suite, and a `.result` before an `.rdiff` at the same specificity. If the winner is an `.rdiff`, `mariadb-test-run.pl` runs `patch` against the next `.result` and compares the client transcript to the generated `.result~`.

`main/innodb_ext_key,off.rdiff` is a typical file. It changes `key_len` and `Handler_read_next` for the `off` combination of one MariaDB test. It does not encode "MySQL printed something else."

The `--extern` probe aborted while checking server features, before any test, so this run applied no `.rdiff`.

### 4. Skip files and masked output

`main/disabled.def` lists cases the driver should not run, with a comment after `:`. Examples in this package: `tablespace` ("disabled in MariaDB"), `events_time_zone` (timing), `max_statement_time` (timing). `include/have_*.inc` skips a test that needs an engine or a debug build. Nondeterministic cells are rewritten inside the `.test` with `--replace_column` and `--replace_regex`.

The driver never loaded `disabled.def` for this slice, because it aborted first. Several direct cases still hit test-helper SQL that only exists under `mtr`: `call mtr.add_suppression` (errno 1105 in `almost_full`, `delete`, and `order_by`) and `INFORMATION_SCHEMA.PLUGINS` (errno 1146 in `view`). Those are rusql SQL gaps against MariaDB's test schema, recorded in the table above.

## What this does not show

- It does not show that rusql fails or passes MariaDB's golden output for ordinary `SELECT` text. The client could not read a result set, so the diff never ran.
- It does not show MySQL 8.0 compatibility. The oracle, where it could have been used, is MariaDB 10.11.
- It does not replace [mysql-diff](../../../scripts/mysql-diff.mjs) or the fundamental checklist in [fundamental-protocol-suite-2026-12-16-rc3.md](fundamental-protocol-suite-2026-12-16-rc3.md).
