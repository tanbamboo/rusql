# End-user MySQL protocol test — 2026-12-15

**Audience:** someone deciding whether to point the official `mysql` client, or an app that speaks the MySQL protocol, at rusql instead of MySQL 8.0.

**简体中文:** [end-user-protocol-test-2026-12-15.md](../../zh-CN/reports/end-user-protocol-test-2026-12-15.md)

**Verdict: no. rusql is still a developer preview, not a MySQL 8.0 drop-in.**

A fresh run of the project's protocol differential matched Docker MySQL 8.0 on every step it compares. A same-session pass with the official client, the way a person actually types SQL, still hits wrong results and errors that a typical application will not tolerate. The MySQL 8.0 goal is not complete. Open work remains M202–M210.

---

## 1. What this run is

Oracle's `mysql-test-run.pl` is the upstream suite (thousands of `.test` files). It is the wrong instrument for an end-user check: most files are runner commands, plugins, and multi-connection scripts, not statements a `mysql` prompt sends. [tests/mysql-test/SKIPS.md](../../../tests/mysql-test/SKIPS.md) records that skip.

This report uses the suite rusql already runs over the MySQL protocol, plus one everyday client session:

| Run | Client | Oracle | Result |
|-----|--------|--------|--------|
| `node scripts/mysql-diff.mjs` | official `mysql` 8.0.46 | Docker `mysql:8.0` (server **8.0.46**) | **782/782 steps, 133 suites, 0 mismatches, 0 skips.** 3 min 6 s (09:10–09:13 CST) |
| `node scripts/mysql-gap-probe.mjs` | same client | same server | **29 probes, 2 shape mismatches** (`information_schema.EVENTS`, `SHOW BINARY LOGS`). Not a pass/fail gate |
| `node scripts/mysql-test-subset.mjs` | rusql wire client, not the official CLI | recorded expectations | **101/101** portable Oracle mysql-test cases |
| Everyday `mysql` session | official `mysql` 8.0.46, one server process, default durability | same statements on MySQL 8.0.46 where noted | Autocommit CRUD matches. Several same-session statements do not. Details in section 4 |

`mysql-diff` prints `SKIP` and exits 0 when Docker or the build is missing. This run did not skip.

---

## 2. Environment

| Item | Value |
|------|-------|
| Date | 2026-12-15, Asia/Shanghai (CST, UTC+8) |
| git | `5b6691a` (`main` at the time of the run; PR #462) |
| rusql | `target/release/rusql-server` **0.1.0**, built with rustc **1.100.1** |
| Client | `mysql` Ver **8.0.46**-0ubuntu0.24.04.6, `--ssl-mode=DISABLED`, user `root` |
| MySQL oracle | Docker image `mysql:8.0`, `SELECT VERSION()` = **8.0.46** |
| Host | Ubuntu 24.04 |
| Differential server flags | `--wal-sync none` (what `scripts/mysql-diff.mjs` starts) |
| Everyday session flags | default `--wal-sync always` (the flag was omitted) |

`VERSION()` on rusql returned `8.0.33-rusql`. `@@version_comment` returned the same string. MySQL 8.0.46 returned `8.0.46` and `MySQL Community Server - GPL`.

---

## 3. How to read the green differential

`OK: compared 782 steps across 133 suite(s)` means each statement, sent by itself on a **new** TCP connection, got the same success or failure as MySQL. When the fixture does not set `compare_output: false`, the tab-separated row text matched too.

That is real coverage: 132 named suites plus `protocol_smoke` (2 statements). It is not a session.

Limits that matter to a user:

- **129 statements** (128 suite steps plus `SELECT @@version_comment`) are allowed to differ in row text. They still have to succeed or fail together. Those steps are mostly `SHOW`, session variables, ids, `UUID()`, binlog listings, and `information_schema` queries whose exact cells are not stable. A green run does not mean `SHOW BINARY LOGS` or `information_schema.SCHEMATA` text equals MySQL.
- **`USE db` is not sent as SQL.** The runner turns a `USE` step into the client's `-D` flag on later connections. A script that says `USE appdb; BEGIN; INSERT …` in one invocation is outside this result.
- **Each step is its own connection.** `BEGIN` on one connection and `INSERT` on the next is not what the suite does; both statements of a multi-statement string are also not how the suite calls the client. The suite's `BEGIN` / `COMMIT` coverage is one statement per connection, or a single `-e` string only when the fixture wrote it that way on the default schema.
- **Durability is off** in the differential (`--wal-sync none`). The restart check in section 4 used the default.

The 101-case mysql-test subset is a second corpus. It passed inside rusql's own test client. It is not the official `mysql` program.

---

## 4. Everyday session

The client was the same `mysql` binary. rusql listened with default settings (no `--auth-password`, default WAL sync). Statements below were sent the way the CLI sends them.

### 4.1 What matched

On database `appdb`, created with `CREATE DATABASE` and selected with `-D` (one statement per connection):

| Statement | rusql | MySQL 8.0.46 |
|-----------|-------|----------------|
| `CREATE TABLE users (id INT PRIMARY KEY AUTO_INCREMENT, name VARCHAR(32) NOT NULL, note VARCHAR(64))` | OK | OK |
| `INSERT` two rows | OK | OK |
| `SELECT id, name, note … ORDER BY id` | `1 ada first` / `2 grace second` | same rows |
| `UPDATE … SET note = 'updated'` | OK | OK |
| `SHOW TABLES` | `Tables_in_appdb` / `users` | same |
| A second connection `SELECT` | saw `ada` / `updated` | (rusql only) |
| Kill the process and open the same data directory | those committed rows were still there | (rusql only; default `--wal-sync always`) |
| `SELECT * FROM no_such_table` | errno **1146**, `Table 'appdb.no_such_table' doesn't exist` | errno **1146**, same text. SQLSTATE **HY000** on rusql, **42S02** on MySQL |
| `BEGIN; INSERT …; ROLLBACK; SELECT` on the **default** schema | the uncommitted name was absent afterward | (measured on the default schema `rusql` in the first session) |

`DESCRIBE users` returned the same six column names and the same types. rusql prints the word `NULL` in `Key` and `Extra` where MySQL prints an empty cell (`name`'s `Key` and `Extra`). The `id` row still says `PRI` and `auto_increment`.

### 4.2 What a person notices immediately

A fresh connection with no database selected:

| Expression | rusql | MySQL 8.0.46 |
|------------|-------|----------------|
| `DATABASE()` | `rusql` | `NULL` |
| `USER()` | `root@%` | `root@127.0.0.1` |

Password check is off unless the server is started with `--auth-password`. This session passed `--password=wrong` and `SELECT 1` still succeeded. MySQL 8.0 does not accept that for a locked-down root account. Do not expose this default on a network.

### 4.3 Same-session failures the differential does not catch

These used the official client against the `appdb` that section 4.1 had just filled.

**`BEGIN` then a write, on a database other than the default `rusql`.**

```text
BEGIN
Query OK, 0 rows affected

INSERT INTO u VALUES (1)
ERROR 1146 (HY000): Unknown database 'appdb'
```

`BEGIN` itself succeeds. `SELECT` inside that transaction succeeds and returns the committed rows. `INSERT` and `UPDATE` return errno **1146** with `Unknown database 'appdb'`. The same `INSERT` **without** `BEGIN`, on a connection opened with `-D appdb`, succeeds. On the default schema, `BEGIN; INSERT …; ROLLBACK` removed the uncommitted row. An application that `USE`s its own database and then runs a transaction will lose writes. MySQL uses errno **1049** for an unknown database and does not raise it for this `INSERT`.

**`CREATE TABLE IF NOT EXISTS` when the table is already there.**

```text
CREATE TABLE t (id INT PRIMARY KEY);
Query OK

CREATE TABLE IF NOT EXISTS t (id INT PRIMARY KEY);
ERROR 1146 (HY000): table 't' already exists
```

MySQL warns and continues. Schema migrators that rely on `IF NOT EXISTS` will abort. Errno **1146** is also what rusql returns for a missing table, so the number alone does not say which case this is. MySQL's "table exists" errno is **1050**.

**`information_schema` does not honor the statement a tool actually sends.**

`SELECT SCHEMA_NAME FROM information_schema.SCHEMATA WHERE SCHEMA_NAME='appdb'` returned **both** `appdb` and `rusql`, and it returned `DEFAULT_CHARACTER_SET_NAME` and `DEFAULT_COLLATION_NAME` as well. The `WHERE` and the select list were not applied. The differential step that mentions this view sets `compare_output: false`, so the green run only required both servers to succeed.

`SELECT EVENT_NAME FROM information_schema.EVENTS WHERE EVENT_SCHEMA='appdb'` returned one event, so the filter kept the row, but the client received every `EVENTS` column (`EVENT_SCHEMA` through `EVENT_COMMENT`), not only `EVENT_NAME`. MySQL returned a single column, `EVENT_NAME`, and the value `e_ise`.

`SELECT TABLE_SCHEMA, TABLE_NAME FROM information_schema.TABLES` added a `TABLE_TYPE` column and listed `rusql.t` only. `appdb.users` was missing, even though `SHOW TABLES` on `appdb` listed `users` and `SELECT` from that table returned rows. `SELECT TABLE_NAME FROM information_schema.TABLES WHERE TABLE_SCHEMA='appdb' AND TABLE_NAME='users'` was an empty set. `SELECT COLUMN_NAME FROM information_schema.COLUMNS WHERE TABLE_NAME='users' AND COLUMN_NAME='id'` did return the single cell `id`.

ORMs and migrators that discover tables through `information_schema.TABLES` will not see a schema created with `CREATE DATABASE`.

**`JSON_TABLE` runs and returns the wrong header.**

```sql
SELECT * FROM JSON_TABLE('[{"a":1}]', '$[*]' COLUMNS (a INT PATH '$.a')) AS jt
```

| Server | Header | Value |
|--------|--------|-------|
| rusql | `1` | `1` |
| MySQL 8.0.46 | `a` | `1` |

Exit code 0 on both. A caller that reads column `a` does not get that column from rusql.

**`SHOW BINARY LOGS` is missing the column MySQL 8.0.46 added.**

| Server | Columns |
|--------|---------|
| rusql | `Log_name`, `File_size` |
| MySQL 8.0.46 | `Log_name`, `File_size`, `Encrypted` |

Both succeed. This is the gap probe's `shape_mismatch`. File names and sizes are not comparable (different servers). The missing `Encrypted` column is.

**Statements that error, with the text the client printed.**

| SQL | rusql |
|-----|-------|
| `INSTALL PLUGIN clone SONAME 'mysql_clone.so'` | errno **1064**: `Expected: an SQL statement, found: INSTALL` |
| `CREATE FUNCTION myudf RETURNS INTEGER SONAME 'libmyudf.so'` | errno **1064**: `CREATE FUNCTION … SONAME (native UDF shared libraries) is out of scope and is not loaded` |
| `SUM(id) OVER (ORDER BY id RANGE BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW)` | errno **1105**: `RANGE and GROUPS window frames are not supported` |
| `FLUSH TABLES` | errno **1235**: `This version of MySQL doesn't yet support 'FLUSH TABLES'` |
| `SET GLOBAL max_connections = 100` | errno **1229**: `Variable 'max_connections' is a SESSION variable and can't be used with SET GLOBAL` |

`INSTALL PLUGIN` is not a recognized statement (M202 is still open). The `SONAME` form is the documented M201 security skip, not a loader failure. `RANGE` frames are the open M203 work. `FLUSH TABLES` and this `SET GLOBAL` are existing documented rejects. MySQL 8.0 accepts `SET GLOBAL max_connections`.

`CREATE PROCEDURE gap_p(IN x INT) BEGIN SELECT x; END` failed on **both** servers when sent with `mysql -e`, because the client splits on the semicolon inside the body. The differential suite `procedure_in_param` matched MySQL when the statement was one query. Do not read the gap probe's `both_fail` on that id as "procedures do not work."

---

## 5. Gap probe, in the client's words

29 probes. The script's own summary: `probed 29; gaps 2`.

| Probe | Class | What the client got |
|-------|-------|---------------------|
| `information_schema_events` | `shape_mismatch` | rusql header is the full `EVENTS` column list; MySQL's header is `EVENT_NAME` |
| `show_binary_logs` | `shape_mismatch` | rusql has two columns; MySQL 8.0.46 has `Encrypted` as a third |
| `procedure_in_param` | `both_fail` | both clients rejected the split statement (section 4.3) |
| the other 26 | `ok` | rusql and MySQL both accepted the statement, and the first header line matched |

Those 26 include `TRUNCATE`, `REPLACE`, `INSERT IGNORE`, `CREATE TEMPORARY TABLE`, `JSON_EXTRACT`, `UUID()`, `GET_LOCK`, window `ROWS BETWEEN`, `WITH RECURSIVE`, `INTERSECT`, and `SAVEPOINT`. "Header matched" is not a full row-text diff. `UUID()` in particular cannot match MySQL's version-1 text; the differential marks that suite `compare_output: false`.

---

## 6. Can you point an app at it?

| You want to… | Today |
|--------------|-------|
| Connect with the official `mysql` client and run autocommit `INSERT` / `SELECT` / `UPDATE` / `DELETE` on the supported subset | Yes. The 782-step diff matched, and the `appdb` CRUD session matched row for row |
| Keep committed rows after the process is killed | Yes, with the default `--wal-sync always`. Measured on `appdb.users` |
| See another connection's committed rows | Yes |
| `BEGIN` / `ROLLBACK` on the default schema `rusql` | The uncommitted row was gone after `ROLLBACK` |
| `BEGIN` then `INSERT` or `UPDATE` on a database you created | **No.** errno 1146, `Unknown database` |
| Let a migrator run `CREATE TABLE IF NOT EXISTS` | **No**, once the table exists |
| Let an ORM read `information_schema.TABLES` / `SCHEMATA` | **No.** Filters and column lists are not reliable, and non-default schemas can be missing from `TABLES` |
| Load a plugin, a native UDF, or a `RANGE` window | **No** |
| Treat it as MySQL 8.0 for dumps, HA, or production data | **No** |

Reasonable today: a local prototype that stays on autocommit CRUD and the statements in the differential fixture, and that can tolerate `VERSION()` saying `8.0.33-rusql`.

Not reasonable today: pointing a framework at rusql and expecting its migrations, catalog queries, and transactions to behave like MySQL 8.0.46.

---

## 7. Project status at this SHA

`main` at `5b6691a` is CI-green through Phase Z **M201**. M201 is the native UDF `.so` security skip (errno 1064), not a loader. The open product queue is **M202–M210** only ([#355](https://github.com/tanbamboo/rusql/issues/355)–[#363](https://github.com/tanbamboo/rusql/issues/363)). A public claim of MySQL 8.0 drop-in compatibility waits on M209 and M210. This run does not close them.

The living comparison [rusql-vs-mysql.md](rusql-vs-mysql.md) still quotes an older corpus size (417 steps / 79 suites). The fixture that actually ran is [mysql-diff.json](../../../crates/rusql-server/compat/mysql-diff.json): 132 suites, 780 suite steps, plus 2 protocol-smoke statements.

---

## 8. Reproduce

```bash
cargo build --release -p rusql-server
node scripts/mysql-diff.mjs          # Docker mysql:8.0; exit 0 with SKIP is not a pass
node scripts/mysql-gap-probe.mjs
node scripts/mysql-test-subset.mjs
```

Everyday session (default WAL sync, official client):

```bash
rusql-server --port 3312 --data-dir /tmp/rusql-user-session
mysql -h 127.0.0.1 -P 3312 -u root --ssl-mode=DISABLED
```

Then `CREATE DATABASE appdb`, reconnect with `-D appdb`, and run the statements in section 4. Compare `BEGIN; INSERT` and the `information_schema` queries with a MySQL 8.0 server on another port.
