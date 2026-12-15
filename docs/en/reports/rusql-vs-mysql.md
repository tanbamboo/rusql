# rusql vs MySQL 8.0 — Compatibility Test Report

**As of:** 2026-12-14 (`main` through M201; Phases S–Y and Phase Z M196–M201 are on `main`; M202–M210 remain; not a drop-in)  
**Audience:** anyone asking “can I run my app on rusql instead of MySQL?”  
**简体中文:** [rusql-vs-mysql.md](../../zh-CN/reports/rusql-vs-mysql.md)

This report is the current user-facing comparison. Historical snapshots: [June 2026](database-compat-report-2026-06-30.md), [July 2026](functional-test-report-2026-07-03.md), [August 2026 performance](performance-benchmark-2026-08-11.md), [December 2026 protocol run](end-user-protocol-test-2026-12-15.md), [December 2026 fundamental checklist](fundamental-protocol-suite-2026-12-15.md).

---

## 1. Verdict: can you use rusql in production?

**No — not as a drop-in replacement for MySQL 8.0.**

rusql speaks the MySQL wire protocol and matches Docker MySQL 8.0 on every portable statement in the current differential suite. That is real progress. It is still a **growing subset**, not a complete engine: many everyday statements error, several `SHOW` catalogs are stubs, `SELECT … FOR UPDATE` on a single-column primary key takes an exclusive row lock (conflicting DML waits or errno 1205; `FOR SHARE` / `NOWAIT` / `SKIP LOCKED` stay syntax-only), and replication can apply a one-shot dump after `CHANGE MASTER` / `START SLAVE` plus a manual promote (`SET GLOBAL read_only=OFF`), not automatic failover.

| Question | Answer |
|----------|--------|
| Can the official `mysql` CLI connect and run CRUD? | **Yes**, on the supported subset |
| Do JDBC / common connectors handshake? | **Usually yes** (session `@@` stubs exist for probes) |
| Can a typical production schema + ORM migrate unchanged? | **No** — gaps such as full JSONPath / `JSON_TABLE` |
| Can you fail over with GTID / treat rusql as an InnoDB replica? | **Manual subset only.** `CHANGE MASTER TO` / `START SLAVE` connects, dumps, and applies row events onto tables that already exist (M179). Fence the old primary with `SET GLOBAL super_read_only=ON`, then `SET GLOBAL read_only=OFF` on the replica data directory. rusql does not fence the other node, does not auto-promote, and is not InnoDB Cluster or GTID auto-position (M176). |
| Should you store production data you cannot lose, under MySQL semantics? | **No** |

### Production-readiness scorecard

| Area | vs MySQL 8.0 | Use in production? |
|------|----------------|--------------------|
| Wire handshake + `COM_QUERY` | Official client works | Yes for experiments |
| Core DML (`INSERT`/`SELECT`/`UPDATE`/`DELETE`) | Matches on tested steps | Yes for simple apps |
| Transactions + WAL restart | `BEGIN`/`COMMIT`/`ROLLBACK`; `SAVEPOINT` (M126); snapshot isolation | Durable for the subset; **not** InnoDB locking |
| Schema (`CREATE`/`ALTER`/`INDEX`/`FK`) | Common patterns work; `TRUNCATE TABLE` (M110); `REPLACE INTO` (M111); `INSERT IGNORE` (M112) | Dev / subset only |
| Query SQL (JOIN, `GROUP BY`, subquery, `UNION`, CTE) | Core forms match `mysql-diff` | Yes if you stay on those forms |
| Client `SHOW` / `@@` / `information_schema` | Many catalogs are **stubs** | Connectors work; ops dashboards will lie |
| Privileges | `GRANT`/`REVOKE` + `CREATE USER` MVP | Not a hardened security model |
| Replication | `CHANGE MASTER` / `START SLAVE` one-shot apply (M179); row event v2 partial images `binlog_row_image` FULL/MINIMAL/NOBLOB (M180); manual `read_only` promote (M177) | **Not HA** |
| SQL functions | Growing builtin set | `GET_LOCK`/`RELEASE_LOCK` (M118, timeout 0 non-blocking); `UUID()` is RFC 4122 v4 (not MySQL v1); `JSON_EXTRACT` (`$.key`, M115) plus `JSON_UNQUOTE` / `->` / `->>` (M133) and `JSON_OBJECT` / `JSON_ARRAY` / `JSON_SET` (M134); `SUBSTRING`/`ROUND`/`DATE_ADD` work (M113); `TABLE_CONSTRAINTS` (M119); `PROCESSLIST` (M120); `PARAMETERS` (M121) |
| Official `mysql-test` (thousands of `.test` files) | **100** portable cases only | Not a completeness claim |

**Reasonable uses today:** local prototypes, teaching, connector smoke tests, contributing to rusql.  
**Not reasonable today:** replacing MySQL in production, restoring arbitrary dumps, running WordPress/Rails/Django without rewriting SQL.

Roadmap estimate of *client-visible* surface (qualitative, not a version number): about **45–70%**. See [mysql-full-parity-roadmap.md](../specs/mysql-full-parity-roadmap.md).

---

## 2. How rusql is tested against MySQL

There is no claim that rusql passes Oracle’s full `mysql-test` suite. These are the actual corpora.

| Suite | What it compares | Size (2026-09-20) | Gate |
|-------|------------------|-------------------|------|
| **`mysql-diff`** | Same SQL on rusql **and** Docker MySQL 8.0 via official `mysql` CLI | **417 steps**, 79 suites + 2 protocol-smoke queries | **CI** — last run **417/417** |
| **`mysql-gap-probe`** | Curated “still missing?” statements vs rusql (optional MySQL) | **29 probes** + 15 setup SQL | Inventory only (always exit 0) |
| **`mysql-test-subset`** | Portable slice of Oracle mysql-test, rusql wire client | **100 cases**, 158 SQL steps | **CI** — 100/100 |
| **`basic.json` fixtures** | rusql wire CREATE/INSERT/SELECT/INDEX/WHERE | **18 suites**, 101 steps | `cargo test -p rusql-server compat` |
| **`cargo test`** | Unit + integration (rusql only) | Workspace tests | **CI** |
| **`sysbench-rusql.mjs`** | QPS vs MySQL (`oltp_point_select`) | Few statement shapes, many iterations | Manual / `workflow_dispatch` |
| **`bench-rusql-vs-mysql.mjs`** | Latency/QPS on 7 micro-workloads | Not SQL coverage | Manual |

**Unique SQL texts** across the four JSON corpora: see `mysql-diff.json` (M112 + M113 + M115 + M116 + M117 + M118 + M119 + M120 + M121 + M122 + M123 + M124 + M125 + M126 + M127 + M128 + M129 + M130 + M131 + M132 suites). That is statement inventory, not “N MySQL features.”

Oracle **mysql-test** remains **thousands** of `.test` files; almost all are skipped ([SKIPS.md](../../../tests/mysql-test/SKIPS.md)).

Of the 415 suite `mysql-diff` steps, **101** run on both servers but skip row-text equality (`compare_output: false`) — typically `SHOW` / version / metadata / `UUID()` / processlist ids.

### How to re-run

```bash
cargo test -- --skip release_binary
node scripts/mysql-test-subset.mjs
node scripts/mysql-diff.mjs          # Docker MySQL 8.0 required
node scripts/mysql-gap-probe.mjs     # inventory; not a pass/fail gate
```

---

## 3. Progress (rusql vs MySQL over time)

| Date | `mysql-diff` vs Docker MySQL 8.0 | What it meant for users |
|------|----------------------------------|-------------------------|
| 2026-06-30 | **7/13** steps matched (54%) | Official CLI: UPDATE/DELETE errors, rows not visible across connections |
| 2026-07-03 | Same 7/13; protocol gaps (#73, #77) | Internal wire tests passed; **external MySQL client did not** |
| 2026-08-11 | **15/15**; CLI smoke 11/11 | Official client usable on a **small** subset; surface ~15–20% |
| **2026-09-20** | **297/297** compared | Official client matches MySQL on the **expanded** portable suite; 26 remaining rusql-only gaps in the probe |
| **2026-09-20 (M110)** | **313/313** compared | `TRUNCATE TABLE` added to the portable suite (heap delete-all + `AUTO_INCREMENT` reset) |
| **2026-09-20 (M111)** | **322/322** compared | `REPLACE INTO` added to the portable suite (PK delete-then-insert; SELECT compares `1,20`) |
| **2026-09-20 (M112)** | **327/327** compared | `INSERT IGNORE` added to the portable suite (skip PK conflict; SELECT compares `1,10` and `2,20`) |
| **2026-09-20 (M113)** | portable suite + functions | `SUBSTRING`/`SUBSTR`, `ROUND`, `DATE_ADD` added |
| **2026-09-20 (Phase Q exit)** | gap probe **19/29** remaining | M62–M113 complete; official MySQL CLI session introspection has no `unsupported function` |
| **2026-09-20 (M114)** | portable suite + charset DDL | `CREATE DATABASE … CHARACTER SET` / `COLLATE` added |
| **2026-09-20 (M115)** | **340/340** compared | `JSON_EXTRACT('{"a":1}', '$.a')` returns unquoted `1`; mysql-diff suite `json_extract` |
| **2026-09-20 (M116)** | **341/341** compared | `SELECT UUID()` accepted (RFC 4122 v4 hex form; `compare_output: false` vs MySQL v1) |
| **2026-09-21 (M117)** | `last_insert_id` suite | `LAST_INSERT_ID(expr)` setter compared (`LAST_INSERT_ID(5)` then `LAST_INSERT_ID()`) |
| **2026-09-21 (M118)** | **354/354** compared | `GET_LOCK`/`RELEASE_LOCK`; mysql-diff suite `get_lock` (GET then RELEASE; NULL/empty name errno 3057) |
| **2026-09-29 (M119)** | **365/365** compared | `information_schema.TABLE_CONSTRAINTS` PK/UNIQUE/FK catalog rows; mysql-diff suite `table_constraints` |
| **2026-09-29 (M120)** | **368/368** compared | `information_schema.PROCESSLIST` live session rows; mysql-diff suite `information_schema_processlist` (`compare_output: false`) |
| **2026-09-30 (M121)** | **374/374** compared | `information_schema.PARAMETERS` catalog view (empty until M132); mysql-diff suite `information_schema_parameters` (`compare_output: false`) |
| **2026-09-30 (M122)** | **376/376** compared | `SHOW BINARY LOGS` / `SHOW MASTER LOGS`; mysql-diff suite `show_binary_logs` (`compare_output: false`) |
| **2026-09-30 (M123)** | **377/377** compared | `SHOW BINLOG EVENTS LIMIT 1`; mysql-diff suite `show_binlog_events` (`compare_output: false`) |
| **2026-10-08 (M124)** | **382/382** compared | `CREATE OR REPLACE VIEW` create/replace + SELECT; mysql-diff suite `create_or_replace_view` (`SHOW CREATE VIEW` `compare_output: false`) |
| **2026-10-08 (M125)** | **384/384** compared | Text `PREPARE` / `EXECUTE` / `DEALLOCATE PREPARE`; mysql-diff suite `prepare_execute_text` (batched on one CLI connection) |
| **2026-10-09 (M126)** | **387/387** compared | `SAVEPOINT` / `ROLLBACK TO` / `RELEASE SAVEPOINT`; mysql-diff suite `savepoint` (batched on one CLI connection) |
| **2026-10-09 (M127)** | **388/388** compared | `WITH RECURSIVE` counting `UNION ALL`; mysql-diff suite `with_recursive` |
| **2026-10-09 (M128)** | **391/391** compared | `INTERSECT` distinct; mysql-diff suite `intersect` |
| **2026-10-10 (M129)** | **403/403** compared | Window `ROWS BETWEEN` on ranking functions; mysql-diff suite `window_frame_rows` |
| **2026-10-10 (M130)** | **410/410** compared | `CREATE EVENT … DISABLE ON SLAVE`; mysql-diff suite `event_disable_on_slave` |
| **2026-10-10 (M131)** | **412/412** compared | `SHOW ENGINE INNODB STATUS` stub; mysql-diff suite `show_engine_innodb_status` (`compare_output: false`) |
| **2026-10-10 (M132)** | **417/417** compared | Procedure `IN` parameters; mysql-diff suite `procedure_in_param` (CLI single-statement `CREATE` without `DELIMITER`) |
| **2026-10-11 (M133)** | **426/426** compared | `JSON_UNQUOTE` / `->` / `->>`; mysql-diff suite `json_unquote` |
| **2026-10-11 (M134)** | **432/432** compared | `JSON_OBJECT` / `JSON_ARRAY` / `JSON_SET`; mysql-diff suite `json_object` |
| **2026-10-12 (M135)** | **440/440** compared | `LAG` / `LEAD` / `SUM() OVER`; mysql-diff suite `lag_lead_sum_over` |
| **2026-10-12 (M136)** | **444/444** compared | `EXCEPT` / `EXCEPT ALL`; mysql-diff suite `except` |

The jump from 13 steps to 297 is **more tests on a larger subset**, plus real protocol/SQL work — not a claim that MySQL itself got smaller.

---

## 4. What works (matches MySQL on the tested subset)

Status **Works** means: accepted by rusql, and `mysql-diff` (or an equivalent wire test) expects MySQL-like results for the portable cases.

### Protocol and clients

| Capability | rusql | MySQL 8.0 | Evidence |
|------------|-------|-----------|----------|
| TCP handshake, `SELECT 1` | Works | Works | `mysql-diff` protocol smoke |
| Official `mysql` CLI | Works | Works | `mysql-diff` uses the same CLI on both |
| `caching_sha2_password` / `mysql_native_password` | Works (MVP) | Full plugin set | wire + auth tests |
| `COM_QUERY`, `USE` / `COM_INIT_DB` | Works | Works | CI |
| Binary prepared statements (`COM_STMT_*`) | Works (MVP) | Full | rusql wire tests |
| Text `PREPARE` / `EXECUTE` / `DEALLOCATE PREPARE` | Works (M125) | Full (`USING` / `FROM @var`) | mysql-diff suite `prepare_execute_text`; unknown name errno 1243 |
| `COM_CHANGE_USER` / `COM_RESET_CONNECTION` | Works | Works | M51 |
| `SHOW PROCESSLIST` | Works (registry) | Full processlist | M53; `information_schema.PROCESSLIST` is M120 |

### Data definition and DML

| Capability | rusql | MySQL 8.0 |
|------------|-------|-----------|
| `CREATE`/`DROP DATABASE`, `USE` | Works | Works |
| `CREATE`/`DROP TABLE`, `CREATE INDEX` | Works | Works |
| `PRIMARY KEY`, `NOT NULL`, `UNIQUE` | Works | Works |
| `AUTO_INCREMENT` + `LAST_INSERT_ID()` (no-arg) | Works | Works |
| `ALTER TABLE` ADD/DROP/MODIFY/RENAME COLUMN, `RENAME TABLE` | Works | Broader ALTER |
| `FOREIGN KEY` + RESTRICT on DML | Works | Full referential actions |
| `INSERT` / `SELECT` / `UPDATE` / `DELETE` | Works | Works |
| `TRUNCATE TABLE` | Works (heap delete-all + AI reset; no DELETE triggers) | DDL truncate / tablespace reuse |
| `REPLACE INTO` | Works (single-column PK delete-then-insert; `affected_rows` 1 or 2) | Also UNIQUE-not-PK / multi-table REPLACE |
| `INSERT IGNORE` | Works (PK conflict skip; `affected_rows` = rows inserted) | Also UNIQUE-not-PK / sql_mode truncation IGNORE |
| `INSERT … SELECT`, `ON DUPLICATE KEY UPDATE` | Works (PK upsert) | Works |
| `CREATE TEMPORARY TABLE` | Works | Works |
| Types: `INT`, `VARCHAR`, `DECIMAL`, `DATETIME`, `TEXT`, `BLOB`, `JSON` (store) | Works | Full type system |

### Query SQL

| Capability | rusql | MySQL 8.0 |
|------------|-------|-----------|
| Projection, alias, `DISTINCT`, `ORDER BY`, `LIMIT`/`OFFSET` | Works | Works |
| `WHERE`: comparisons, `AND`/`OR`/`NOT`, `LIKE`, `BETWEEN`, `IN`, `IS NULL` | Works | Works |
| `INNER JOIN`, `LEFT`/`RIGHT OUTER JOIN` | Works | Works |
| `GROUP BY` / `HAVING` + `COUNT`/`SUM`/`MIN`/`MAX`/`AVG` | Works | Works |
| Subquery: `IN (SELECT)`, `EXISTS`, scalar, derived tables | Works | Broader |
| `UNION` / `UNION ALL` / `INTERSECT` / `EXCEPT` / `EXCEPT ALL` | Works | Also `INTERSECT ALL` / `MINUS` |
| `WITH` CTE (including recursive counting `UNION ALL`) | Works | Also `SEARCH` / `CYCLE` |
| Window: `ROW_NUMBER`/`RANK`/`DENSE_RANK` + `PARTITION BY`/`ORDER BY` + `ROWS BETWEEN` + `LAG`/`LEAD`/`SUM() OVER` | Works | `RANGE` / named windows / `NTH_VALUE` / `CUME_DIST` |
| `CASE` / `IF(cond, then, else)` | Works | Works |
| Views (`CREATE VIEW` / `CREATE OR REPLACE VIEW` + `SELECT`) | Works | Also ALGORITHM / DEFINER / SQL SECURITY |

### Session, expressions, catalog (behavior that matched `mysql-diff`)

| Capability | Notes |
|------------|--------|
| `DATABASE()`/`SCHEMA()`, `USER()`/`CURRENT_USER()`, `VERSION()` | Session info |
| `CONNECTION_ID()`, `ROW_COUNT()`, `FOUND_ROWS()` / `SQL_CALC_FOUND_ROWS` | Match tested cases |
| Arithmetic, `CONCAT`, `COALESCE`/`IFNULL`/`NULLIF`, `CAST`, `NOW`/`CURDATE`, `LENGTH`/`LOWER`/`UPPER`, `SUBSTRING`/`SUBSTR`, `ROUND`, `DATE_ADD`, `UUID()` | Builtin pack (`UUID()` is RFC 4122 v4, not MySQL v1) |
| `utf8mb4_unicode_ci` / `utf8mb4_0900_ai_ci` compare/sort (sample corpus) | Not every collation |
| `EXPLAIN` + cost planner index/range paths | Shape, not InnoDB EXPLAIN |
| Transactions `BEGIN`/`COMMIT`/`ROLLBACK`; WAL survives restart | Snapshot isolation (MVCC) |
| `CREATE PROCEDURE`/`FUNCTION`/`TRIGGER`/`EVENT` (MVP) + `CALL` | Procedures persist `IN` params (M132); see Partial for `OUT`/`INOUT` |
| Event scheduler `AT` / `EVERY` / `STARTS`/`ENDS` / `DEFINER` / `ON COMPLETION` | Runs on next `COM_QUERY`, not a timer thread |

`mysql-diff` suites covering the above include `portable_dml`, `extended_where`, `outer_join`, `group_by_aggregate`, `subquery_*`, `union_queries`, `with_cte`, `with_recursive`, `window_functions`, `window_frame_rows`, `lag_lead_sum_over`, `insert_select`, `on_duplicate_key_update`, `replace_into`, `insert_ignore`, `substring_round_date_add`, `json_extract`, `json_unquote`, `uuid`, `foreign_key_restrict`, `alter_table_extended`, `auto_increment`, `last_insert_id`, `session_info`, `case_if`, event scheduler suites, `event_disable_on_slave`, `table_constraints`, `procedure_in_param`, and others listed in `crates/rusql-server/compat/mysql-diff.json`.

---

## 5. Partial: accepted, but not MySQL-equivalent

These often **succeed** so clients and ORMs can connect. Do not treat them as InnoDB.

| Feature | What rusql does | What MySQL 8.0 does |
|---------|-----------------|---------------------|
| `SHOW VARIABLES` / `@@` stubs | Small documented catalog; `SET SESSION` is in-memory | Hundreds of live variables |
| `SET GLOBAL` | Rejected (errno 1229) | Server-wide |
| `SET TRANSACTION ISOLATION LEVEL` | Overlays `@@transaction_isolation` only | Changes engine isolation |
| Engine isolation | Snapshot (MVCC) | InnoDB REPEATABLE READ + next-key locks |
| `SELECT … FOR UPDATE` (single-column PK) | **Partial (M157)** — exclusive row lock; conflicting DML waits / errno 1205 | Full InnoDB locking |
| `FOR SHARE` / `SKIP LOCKED` / `NOWAIT` | Syntax only; no share/skip/wait parity | Row locks |
| `SHOW STATUS` / `SHOW TABLE STATUS` / `SHOW ENGINES` | M190: `Questions`, `Uptime`, `Threads_connected` live; other status names and engine cells stay stubs | Live engine stats |
| `SHOW ENGINE INNODB STATUS` | M193 rusql transaction and row/gap lock snapshot; header `INNODB MONITOR OUTPUT`; unknown engine errno 1286; no buffer pool | Live InnoDB monitor dump |
| `SHOW WARNINGS` / `SHOW ERRORS` | Empty list unless filled | Live diagnostics |
| `SHOW CREATE DATABASE` | Live per-schema charset (utf8mb4 collations) | Real charset per schema |
| `SHOW CREATE PROCEDURE`/`FUNCTION` | Reconstructs body; procedures persist `IN` lists (M132); functions still empty params | Real params plus DEFINER, sql_mode, `OUT`/`INOUT` |
| `SHOW TRIGGERS` Definer / timestamps | Stubs (`root@%`, empty dates) | Live |
| `SHOW CREATE USER` | Plugin name, **no password hash** | Full `CREATE USER` dump |
| `GRANT`/`REVOKE` | MVP privilege checks | Full privilege tables |
| Procedures / functions | `BEGIN…END` MVP; `IN` params (M132); no `OUT`/`INOUT`/`SIGNAL` | Full stored programs |
| Triggers | BEFORE INSERT; AFTER UPDATE/DELETE | All timings + more |
| Events | Catalog + COM_QUERY scheduler; COMMENT persisted; `information_schema.EVENTS` | Timer thread |
| `information_schema` | Virtual subset (`TABLES`, `COLUMNS`, `SCHEMATA`, `STATISTICS`, `ROUTINES`, `TRIGGERS`, `EVENTS`, `TABLE_CONSTRAINTS`, `PROCESSLIST`, `PARAMETERS`, …) | Full catalog |
| Binlog / replica | Row events v2 on COMMIT (`binlog_row_image` FULL/MINIMAL/NOBLOB, M180); `COM_BINLOG_DUMP` follow; `CHANGE MASTER` / `START SLAVE` one-shot apply (M179); manual promote (M177); semi-sync rejected with errno 1524, durability still async WAL (M178); GTID executed set still M176 | Production replication, semi-sync ACK wait, automatic GTID failover |
| `VERSION()` handshake | `8.0.33-rusql` | Oracle version string |
| JSON type | Stored; **`JSON_EXTRACT($.key)` (M115) plus `JSON_UNQUOTE` / `->` / `->>` (M133) and `JSON_OBJECT` / `JSON_ARRAY` / `JSON_SET` (M134)** | Full JSON functions |
| `MONTH`/`YEAR` event intervals | 30/365-day approximation | Calendar months/years |

---

## 6. What does not work (failed vs MySQL or unimplemented)

From the **2026-09-20 post-M113 gap probe**: 29 probes, **19 rusql gaps**, 9 ok (including M108–M113 plus `CREATE TEMPORARY TABLE` and `UNIQUE`), 1 both-fail (`CREATE PROCEDURE … IN` because of `DELIMITER` / dialect). Phase Q session-introspection exit is met (official `mysql:8.0` CLI: `DATABASE`/`USER`/`VERSION`/`CONNECTION_ID`/`@@`/`SHOW VARIABLES`/`SET NAMES` have no `unsupported function`). `information_schema.EVENTS` is queryable (not errno 1146) but an empty catalog can `shape_mismatch` vs MySQL batch headers.

### Filed Phase Q issues (complete)

| SQL / feature | rusql | MySQL 8.0 | Issue |
|---------------|-------|-----------|-------|
| `CREATE EVENT … COMMENT '…'` | Done (M108) | Persists comment | [M108 #250](https://github.com/tanbamboo/rusql/issues/250) |
| `information_schema.EVENTS` | Done (M109) | Catalog view | [M109 #251](https://github.com/tanbamboo/rusql/issues/251) |
| `TRUNCATE TABLE` | Done (M110) | Heap delete-all + `AUTO_INCREMENT` reset | [M110 #252](https://github.com/tanbamboo/rusql/issues/252) |
| `REPLACE INTO` | Done (M111) | Delete+insert on single-column PK | [M111 #253](https://github.com/tanbamboo/rusql/issues/253) |
| `INSERT IGNORE` | Done (M112) | Skip PK conflicts; insert the rest | [M112 #254](https://github.com/tanbamboo/rusql/issues/254) |
| `SUBSTRING` / `ROUND` / `DATE_ADD` | Done (M113) | Builtins | [M113 #255](https://github.com/tanbamboo/rusql/issues/255) |

### Phase R (in progress)

| SQL / feature | rusql | MySQL 8.0 | Issue |
|---------------|-------|-----------|-------|
| `CREATE DATABASE … CHARACTER SET … COLLATE …` | Done (M114) | Schema charset | [M114 #265](https://github.com/tanbamboo/rusql/issues/265) |
| `JSON_EXTRACT('{"a":1}', '$.a')` | Done (M115) | `$.key` / `$.a.b`; missing path NULL; invalid JSON errno 3141 | [M115 #266](https://github.com/tanbamboo/rusql/issues/266) |
| `UUID()` | Done (M116) | RFC 4122 v4 hex form (not MySQL time-based v1) | [M116 #267](https://github.com/tanbamboo/rusql/issues/267) |
| `LAST_INSERT_ID(expr)` | Done (M117) | Setter + no-arg read; nearest-integer / 0 for non-numeric | [M117 #268](https://github.com/tanbamboo/rusql/issues/268) |
| `GET_LOCK` / `RELEASE_LOCK` | Done (M118) | Timeout 0 non-blocking; NULL/empty name errno 3057; `timeout>0` does not wait (M164) | [M118 #269](https://github.com/tanbamboo/rusql/issues/269) |
| `information_schema.TABLE_CONSTRAINTS` | Done (M119) | PK named `PRIMARY`; UNIQUE / FOREIGN KEY from catalog; portable column subset | [M119 #270](https://github.com/tanbamboo/rusql/issues/270) |
| `information_schema.PROCESSLIST` | Done (M120) | Live registry rows; `ID` matches `CONNECTION_ID()`; SHOW PROCESSLIST columns unchanged | [M120 #271](https://github.com/tanbamboo/rusql/issues/271) |
| `information_schema.PARAMETERS` | Done (M121 / M132) | Catalog view; `IN` rows after `CREATE PROCEDURE (IN …)`; not errno 1146 | [M121 #272](https://github.com/tanbamboo/rusql/issues/272) / [M132 #283](https://github.com/tanbamboo/rusql/issues/283) |
| `SHOW BINARY LOGS` | Done (M122) | Lists known `binlog.NNNNNN` files (`Log_name`, `File_size`); empty if missing; not mysqlbinlog | [M122 #273](https://github.com/tanbamboo/rusql/issues/273) |
| `SHOW BINLOG EVENTS` | Done (M123) | Real events from known files (`Log_name`, `Pos`, `Event_type`, `Server_id`, `End_log_pos`, `Info`); empty if missing | [M123 #274](https://github.com/tanbamboo/rusql/issues/274) |
| `CREATE OR REPLACE VIEW` | Done (M124) | Creates or replaces the stored SELECT; same-name base table is errno 1347 | [M124 #275](https://github.com/tanbamboo/rusql/issues/275) |
| Text `PREPARE` / `EXECUTE` | Done (M125) | Session-scoped `PREPARE FROM` / `EXECUTE` / `DEALLOCATE PREPARE`; unknown name errno 1243; not `USING` / `FROM @var` | [M125 #276](https://github.com/tanbamboo/rusql/issues/276) |
| `SAVEPOINT` / `ROLLBACK TO` / `RELEASE` | Done (M126) | Named savepoints; `ROLLBACK TO` restores overlay and keeps the txn; `RELEASE` then `ROLLBACK TO` is errno 1305 | [M126 #277](https://github.com/tanbamboo/rusql/issues/277) |
| `WITH RECURSIVE` | Done (M127) | Counting `UNION ALL`; generation order; cap 1000 is errno 3636; not SEARCH/CYCLE | [M127 #278](https://github.com/tanbamboo/rusql/issues/278) |
| `INTERSECT` | Done (M128) | Distinct set intersection; column mismatch errno 1222; not INTERSECT ALL / EXCEPT | [M128 #279](https://github.com/tanbamboo/rusql/issues/279) |
| Window `ROWS BETWEEN` | Done (M129) | Ranking windows honor `UNBOUNDED PRECEDING` / `CURRENT ROW` / `n PRECEDING` / `FOLLOWING`; `RANGE` / named windows still error | [M129 #280](https://github.com/tanbamboo/rusql/issues/280) |
| `CREATE EVENT … DISABLE ON SLAVE` | Done (M130) | Persist flag; scheduler skips; `SHOW CREATE EVENT` reconstructs; `SHOW EVENTS` Status `SLAVESIDE_DISABLED` | [M130 #281](https://github.com/tanbamboo/rusql/issues/281) |
| `SHOW ENGINE INNODB STATUS` | Done (M193) | Live rusql txn/lock text (`Type`/`Name`/`Status`); unknown engine errno 1286; not buffer pool or mutex counters; not `information_schema.INNODB_*` | [M193 #345](https://github.com/tanbamboo/rusql/issues/345) |
| `information_schema.INNODB_TRX` / `INNODB_LOCKS` | Done (M194) | Selectable; other `INNODB_*` errno 1146; `LOCK_ID` is `rusql:`-prefixed; not tablespaces | [M194 #347](https://github.com/tanbamboo/rusql/issues/347) |
| Error log `--log-error` | Done (M195) | File for startup, failed login (1045), and SQL errors; omitted means stderr and no file; passwords redacted; not rotation | [M195 #348](https://github.com/tanbamboo/rusql/issues/348) |
| GIS / `ST_AsText` | Done (M196) | `POINT` and the other geometry types store WKT via `ST_GeomFromText`; SRID 0/4326/3857; 3857 is not projected; no spatial index | [M196 #349](https://github.com/tanbamboo/rusql/issues/349) |
| FULLTEXT `MATCH … AGAINST` | Done (M197) | Boolean `+word` / `-word` on a FULLTEXT index; no index is errno 1191; natural language and query expansion are errno 1235; not InnoDB ranking or ngram | [M197 #350](https://github.com/tanbamboo/rusql/issues/350) |
| Crash recovery / tablespaces | Done (M198) | Committed rows survive a process kill under default WAL sync; torn WAL tail discarded; not `.ibd`, doublewrite, or `innodb_file_per_table` (errno 1193) | [M198 #351](https://github.com/tanbamboo/rusql/issues/351) |
| Group Replication membership | Done (M199) | `START`/`STOP GROUP_REPLICATION`; three ONLINE members in `performance_schema.replication_group_members`; single-primary stub; no XCom; not InnoDB Cluster | [M199 #352](https://github.com/tanbamboo/rusql/issues/352) |
| `CREATE PROCEDURE … IN` | Done (M132) | Parse/store `IN` params; `CALL` with matching args; `SHOW CREATE PROCEDURE` lists `IN x INT`; not `OUT`/`INOUT` | [M132 #283](https://github.com/tanbamboo/rusql/issues/283) |

### Phase S (in progress)

| SQL / feature | rusql | MySQL 8.0 | Issue |
|---------------|-------|-----------|-------|
| `JSON_UNQUOTE` / `->` / `->>` | Done (M133) | Unquote JSON strings; `col->'$.a'` is extract; `col->>'$.a'` is unquote(extract); `$.key` / `$.a.b` | [M133 #285](https://github.com/tanbamboo/rusql/issues/285) |
| `JSON_OBJECT` / `JSON_ARRAY` / `JSON_SET` | Done (M134) | Construct/update JSON; missing last-component keys added; odd `JSON_OBJECT` args errno 1582 | [M134 #286](https://github.com/tanbamboo/rusql/issues/286) |
| `LAG` / `LEAD` / `SUM() OVER` | Done (M135) | Offset default 1; first LAG / last LEAD NULL; running SUM per partition; not NTH_VALUE / RANGE | [M135 #287](https://github.com/tanbamboo/rusql/issues/287) |
| `EXCEPT` / `EXCEPT ALL` | Done (M136) | Distinct set difference; `EXCEPT ALL` keeps leftover left duplicates; column mismatch errno 1222; not MINUS | [M136 #288](https://github.com/tanbamboo/rusql/issues/288) |
| `FULL OUTER JOIN` / `FULL JOIN` | Done (M137) | Two-table NULL-pad both unmatched sides; `ON` required; Docker MySQL 8.0 rejects the syntax; not USING / natural | [M137 #289](https://github.com/tanbamboo/rusql/issues/289) |

### Post-Q probe gaps (Phase R)

Phase R (M114–M132) is on `main`. Phase S started; M133–M137 are done. Remaining work is Phases S–Z (M138–M210), including M209/M210 evidence. Ultimate MySQL 8.0 goal is **not** complete.

### Filed later stages (not agent-ready)

Phases S–Z are GitHub issues with specs in `.github/issue-bodies/` (milestones 10–17). Phase X M181–M188 are on `main` (M188 is the enterprise-plugin skip below). M189 is a `performance_schema` stub (five tables, not full instruments). Phases Y–Z otherwise remain open. M189, M190, M191, M192, and M193 are on `main`. M191 writes the slow query log file. M192 writes the general query log file. M193 fills `SHOW ENGINE INNODB STATUS` from rusql transactions and locks (not a buffer pool). M194 serves `information_schema.INNODB_TRX` and `INNODB_LOCKS` (other `INNODB_*` names stay errno 1146). M195 writes the error log file (`--log-error`; stderr when omitted). Phase Y is complete through M195. M196 stores geometry and `ST_AsText` / `ST_GeomFromText` ([#349](https://github.com/tanbamboo/rusql/issues/349)). M197 builds a FULLTEXT index and filters `MATCH … AGAINST ('+word' IN BOOLEAN MODE)` ([#350](https://github.com/tanbamboo/rusql/issues/350)). M198 replays the WAL after a kill ([#351](https://github.com/tanbamboo/rusql/issues/351)). M199 is a Group Replication membership subset (`START`/`STOP GROUP_REPLICATION`, three members in `performance_schema.replication_group_members`; no XCom) ([#352](https://github.com/tanbamboo/rusql/issues/352)). M200 is a local data-directory clone snapshot (`CLONE LOCAL DATA DIRECTORY`; not a loaded `clone` plugin) ([#353](https://github.com/tanbamboo/rusql/issues/353)). M201 is the native UDF `.so` **out of scope** (security) skip (`CREATE FUNCTION … SONAME` errno **1064**; not `dlopen`) ([#354](https://github.com/tanbamboo/rusql/issues/354)). The next sequenced issue is M202 ([#355](https://github.com/tanbamboo/rusql/issues/355)). Do not mass-label Phase Z. The ultimate MySQL 8.0 goal is **not** complete.

| Phase | Range | Milestone | Issues |
|-------|-------|-----------|--------|
| S JSON/query pack | M133–M145 | [10](https://github.com/tanbamboo/rusql/milestone/10) | [#285](https://github.com/tanbamboo/rusql/issues/285)–[#297](https://github.com/tanbamboo/rusql/issues/297) |
| T Schema | M146–M156 | [11](https://github.com/tanbamboo/rusql/milestone/11) | [#298](https://github.com/tanbamboo/rusql/issues/298)–[#308](https://github.com/tanbamboo/rusql/issues/308) |
| U Locking | M157–M164 | [12](https://github.com/tanbamboo/rusql/milestone/12) | [#309](https://github.com/tanbamboo/rusql/issues/309)–[#316](https://github.com/tanbamboo/rusql/issues/316) |
| V Programs | M165–M172 | [13](https://github.com/tanbamboo/rusql/milestone/13) | [#317](https://github.com/tanbamboo/rusql/issues/317)–[#324](https://github.com/tanbamboo/rusql/issues/324) |
| W Replication | M173–M180 | [14](https://github.com/tanbamboo/rusql/milestone/14) | [#325](https://github.com/tanbamboo/rusql/issues/325)–[#332](https://github.com/tanbamboo/rusql/issues/332) |
| X Security/TLS | M181–M188 | [15](https://github.com/tanbamboo/rusql/milestone/15) | [#333](https://github.com/tanbamboo/rusql/issues/333)–[#340](https://github.com/tanbamboo/rusql/issues/340) (M188 enterprise plugins **out of scope**) |
| Y Observability | M189–M195 | [16](https://github.com/tanbamboo/rusql/milestone/16) | [#341](https://github.com/tanbamboo/rusql/issues/341)–[#345](https://github.com/tanbamboo/rusql/issues/345), [#347](https://github.com/tanbamboo/rusql/issues/347), [#348](https://github.com/tanbamboo/rusql/issues/348) |
| Z Remaining surface | M196–M210 | [17](https://github.com/tanbamboo/rusql/milestone/17) | [#349](https://github.com/tanbamboo/rusql/issues/349)–[#363](https://github.com/tanbamboo/rusql/issues/363) |

The **ultimate goal is not complete**. M209/M210 are the definition of done.

### Enterprise plugins (M188) — out of scope

Recorded 2026-10-27. Oracle MySQL Enterprise Edition ships closed-source server plugins that are not in MySQL 8.0 Community Server. rusql does **not** load them and does not report them as loaded. That is an explicit skip ([#340](https://github.com/tanbamboo/rusql/issues/340), [adr-m188-enterprise-plugins.md](../architecture/adr-m188-enterprise-plugins.md)), not silent success. The same names are in [SKIPS.md](../../../tests/mysql-test/SKIPS.md). Naming this list does **not** complete MySQL 8.0 compatibility (Phases Y–Z, including M209/M210, remain).

| Plugin / component | Product | rusql |
|--------------------|---------|-------|
| `audit_log` | MySQL Enterprise Audit | **Out of scope.** Not the M185 `--audit-log` JSON file |
| `mysql_firewall` | MySQL Enterprise Firewall | **Out of scope** |
| `data_masking` | MySQL Enterprise Data Masking and De-identification (data masking) | **Out of scope** |
| `component_masking` | Data masking component (8.0.33+), including `component_masking_functions` | **Out of scope** |
| `thread_pool` | MySQL Enterprise Thread Pool plugin | **Out of scope** |
| `authentication_pam` | Enterprise PAM authentication | **Out of scope** |
| `authentication_ldap_sasl` | Enterprise LDAP (SASL) | **Out of scope** |
| `authentication_ldap_simple` | Enterprise LDAP (simple bind) | **Out of scope** |
| `authentication_windows` | Enterprise Windows native authentication | **Out of scope** |
| `keyring_okv` | Oracle Key Vault keyring | **Out of scope** |
| `keyring_aws` | AWS keyring | **Out of scope** |
| `keyring_hashicorp` | HashiCorp Vault keyring | **Out of scope** |
| `keyring_oci` | OCI Vault keyring | **Out of scope** |
| `enterprise_encryption` | MySQL Enterprise Encryption | **Out of scope** |
| `version_tokens` | Enterprise version tokens | **Out of scope** |

Community server behavior that Phases W–Z still require is **not** in this skip: `performance_schema` instruments beyond the M189 stub (plus the M199 `replication_group_members` membership view), `validate_password` (M183), `caching_sha2_password`, `mysql_native_password`, `rpl_semi_sync_master` (M178), and `keyring_file`. The general log file is the M192 subset. The error log file is the M195 subset. `rewriter` and `connection_control` are community plugins. `group_replication` membership (M199) is on `main` as a stub; full GR / XCom stays in scope. Local `CLONE LOCAL DATA DIRECTORY` (M200) is on `main` as a data-dir snapshot (not a loaded plugin); remote Oracle clone stays out of that slice. Native UDF `.so` is the separate M201 security skip below. `INSTALL PLUGIN` (M202) is a separate issue; this list does not return OK for a load.

### UDF `.so` (M201) — out of scope (security)

Recorded 2026-11-09. Native user-defined functions installed with `CREATE FUNCTION … SONAME` / `CREATE AGGREGATE FUNCTION … SONAME` are **out of scope** for security ([#354](https://github.com/tanbamboo/rusql/issues/354), [adr-m201-udf-so.md](../architecture/adr-m201-udf-so.md)). rusql does **not** `dlopen` user shared libraries. Those statements are a documented parser reject (errno **1064**), not silent success and not an OK packet. SQL stored functions (`CREATE FUNCTION … BEGIN … END`, M63) stay in scope. This is not the plugin / component loader (M202). The same wording is in [SKIPS.md](../../../tests/mysql-test/SKIPS.md). Naming this skip does **not** complete MySQL 8.0 compatibility (M202–M210, including M209/M210, remain).

| Surface | rusql |
|---------|-------|
| `CREATE FUNCTION … SONAME 'lib.so'` | **Out of scope** (security). Errno **1064**. Not loaded |
| `CREATE AGGREGATE FUNCTION … SONAME` | **Out of scope** (security). Errno **1064**. Not loaded |
| SQL stored functions (M63) | In scope |
| `INSTALL PLUGIN` / component loader | M202 (not this skip) |

### Larger MySQL surfaces rusql does not claim

- Full InnoDB (`.ibd` tablespaces, doublewrite, redo identical to Oracle, XA beyond the current subset, gap locks beyond the current subset). M198 replays the rusql WAL after a kill and discards a torn tail. It does not open a MySQL `.ibd`
- Partitioning, generated columns, check constraints beyond current FK
- Full `performance_schema` instruments. M189 is a stub (`session_variables`, `global_variables`, empty `accounts`, `events_statements_summary_by_digest`, and `threads`). M199 adds `replication_group_members` (three ONLINE rows after `START GROUP_REPLICATION`). Other names in that schema are errno 1146. Native UDF `.so` is **out of scope** (M201, security). `INSTALL PLUGIN` is M202. Those are not the M188 enterprise skip
- Full GIS predicates, the EPSG catalog, and spatial indexes. M196 stores `POINT` and the other geometry types and implements `ST_AsText` / `ST_GeomFromText` plus a three-SRID subset. M197 is boolean FULLTEXT (`+word`); InnoDB ranking, natural language mode, and ngram remain out of that slice
- Oracle Enterprise plugins are **out of scope** (M188): audit (`audit_log`), firewall (`mysql_firewall`), data masking (`data_masking`), thread pool plugin (`thread_pool`), and the rest of the table above. Not loaded. Server TLS is `--ssl-cert` / `--ssl-key` (M181). Account `REQUIRE SSL` rejects plaintext with errno 1045 (M184). Not `REQUIRE X509`
- Native UDF shared libraries are **out of scope** (M201, security): `CREATE FUNCTION … SONAME` / `CREATE AGGREGATE FUNCTION … SONAME` errno **1064**. Not `dlopen`. SQL stored functions (M63) stay
- Full Group Replication / InnoDB Cluster (XCom, certification, multi-primary) and remote Oracle clone. M199 is a config-driven three-member membership stub only. M200 is a local data-dir snapshot (`CLONE LOCAL DATA DIRECTORY`), not a loaded `clone` plugin (not the enterprise skip)
- Cost-based optimizer feature-complete with MySQL
- Restoring a generic `mysqldump` of an existing production schema

---

## 7. SQL functions cheat sheet

| Function / expression | rusql | MySQL 8.0 |
|-----------------------|-------|-----------|
| `CONCAT`, `LENGTH`, `LOWER`, `UPPER` | Works | Works |
| `COALESCE`, `IFNULL`, `NULLIF`, `CAST` | Works | Works |
| `NOW`, `CURDATE` | Works | Broader date API |
| `CASE`, `IF(...)` | Works | Works |
| `COUNT`/`SUM`/`MIN`/`MAX`/`AVG` | Works | Works |
| `DATABASE`, `USER`, `VERSION`, `CONNECTION_ID`, `ROW_COUNT` | Works | Works |
| `LAST_INSERT_ID()` | Works | Works |
| `LAST_INSERT_ID(expr)` | Works (M117: setter; nearest-integer / 0 for non-numeric) | Works |
| `FOUND_ROWS` | Works | Deprecated in 8.0.17+ but present |
| `ROW_NUMBER`/`RANK`/`DENSE_RANK` | Works (`ROWS BETWEEN`; ranking ignores the peer set like MySQL) | `RANGE` + more windows |
| `LAG`/`LEAD`/`SUM() OVER` | Works (M135: offset default 1; first LAG / last LEAD NULL; running SUM per partition) | Also `NTH_VALUE` / `CUME_DIST` / `RANGE` |
| `SUBSTRING`, `ROUND`, `DATE_ADD` | Works (M113: 1-based substring; half-away-from-zero `ROUND`; `DATE_ADD` INTERVAL; `MONTH`/`YEAR` 30/365-day) | Works |
| `JSON_EXTRACT` | Works (M115: `$.key` / `$.a.b`; missing path NULL; invalid JSON errno 3141) | Works |
| `JSON_UNQUOTE` / `->` / `->>` | Works (M133: unquote JSON strings; `->` is extract; `->>` is unquote(extract)) | Works |
| `JSON_OBJECT` / `JSON_ARRAY` / `JSON_SET` | Works (M134: construct/update JSON; `$.key` / `$.a.b`; not `JSON_TABLE` / full JSONPath) | Works |
| `UUID()` | Works (M116: RFC 4122 v4 hex form; not MySQL time-based v1) | Works (v1) |
| `GET_LOCK` / `RELEASE_LOCK` | Works (M118: timeout 0 non-blocking; NULL/empty name errno 3057; `timeout>0` does not wait) | Works |
| `information_schema.TABLE_CONSTRAINTS` | Works (M119: PK `PRIMARY`; UNIQUE / FOREIGN KEY from catalog) | Works |
| `information_schema.PROCESSLIST` | Works (M120: live session rows; `ID` = `CONNECTION_ID()`) | Works |
| `information_schema.PARAMETERS` | Works (M121/M132: catalog view; `IN` rows after `CREATE PROCEDURE (IN …)`) | Works |

---

## 8. Performance (not a parity score)

Throughput numbers are **not** a substitute for SQL coverage. August 2026 single-connection CLI loop ([details](performance-benchmark-2026-08-11.md)):

| Workload | rusql / MySQL QPS (then) |
|----------|--------------------------|
| `SELECT 1` | 1.55× |
| PK point select | 0.92× |
| Index lookup | 0.91× |
| Scan + `ORDER BY` + `LIMIT` | 0.74× |
| Single `INSERT` | 1.96× |
| PK `UPDATE` | 0.62× |
| `BEGIN`+`INSERT`+`COMMIT` | 0.92× |

Those runs include CLI spawn overhead. Sysbench `oltp_point_select` is the industry-shaped read gate (`scripts/sysbench-rusql.mjs`, default rusql ≥ 0.7× MySQL when the tools exist). Neither benchmark expands the SQL surface.

---

## 9. Decision guide

| Your situation | Use rusql? |
|----------------|------------|
| Learning MySQL protocol / contributing to rusql | **Yes** |
| New app using only the **Works** tables above, accepting snapshot isolation | **Maybe** (dev / non-critical) |
| Existing MySQL app, unknown SQL, dumps, ORMs with migrations | **Not yet** |
| Need `JSON_TABLE` / full JSONPath / InnoDB locking | **Not yet** (backlog) |
| Need InnoDB locking, XA, GTID failover, live `SHOW ENGINE` mutex/lock dump | **No** |
| Production data, compliance, multi-AZ HA | **No** — use MySQL 8.0 or a production-grade fork |

When in doubt, run your own SQL against both:

```bash
# rusql
mysql -h 127.0.0.1 -P 3307 -u root --protocol=TCP

# compare the same statements via
node scripts/mysql-diff.mjs
node scripts/mysql-gap-probe.mjs
```

---

## 10. Related docs

| Doc | Role |
|-----|------|
| [User guide](../user-guide.md) | How to run and verify features |
| [Full parity roadmap](../specs/mysql-full-parity-roadmap.md) | Milestone backlog (M108+) |
| [Release notes](../release-notes.md) | What landed on `main` |
| [mysql-test SKIPS](../../../tests/mysql-test/SKIPS.md) | Why Oracle MTR is not the gate |

*Update this report when `mysql-diff` step counts, gap-probe results, or the production verdict change.*
