# User Guide — Testing rusql

This guide describes **what works today** on `main` and how to verify it.

## Compatibility vs MySQL 8.0

**Verdict (2026-11-09):** rusql is a **developer preview**, **not** a production drop-in for MySQL 8.0. Phase Q–Y and Phase Z M196–M201 are on `main`; M202–M210 remain. A public GA drop-in claim requires M209 + M210 evidence ([public release roadmap](specs/public-release-roadmap.md)). The official `mysql` CLI can introspect session state without `unsupported function`. Live `mysql-diff` vs Docker MySQL 8.0 stays green on `main` (see the comparison report for the current step count).

Full matrix (what works, what is a stub, what is missing, and when you might use rusql): [rusql vs MySQL test report](reports/rusql-vs-mysql.md).

Test prerelease **0.1.0-rc5** (not a drop-in): `rusql-server --version` prints `0.1.0-rc5`, and `SELECT VERSION()` stays `8.0.33-rusql` (the handshake and binlog identity; the checklist accepts that string). The fundamental protocol checklist on this tag is [fundamental-protocol-suite-2026-12-17-rc5.md](reports/fundamental-protocol-suite-2026-12-17-rc5.md) (97 match, 1 difference, 0 gap). The difference is `SHOW INDEX` cardinality. Summary: [v0.1.0-rc5-test-report.md](reports/v0.1.0-rc5-test-report.md). Issues #362 and #363 stay open. Earlier records stay at [fundamental-protocol-suite-2026-12-16-rc4.md](reports/fundamental-protocol-suite-2026-12-16-rc4.md), [fundamental-protocol-suite-2026-12-16-rc3.md](reports/fundamental-protocol-suite-2026-12-16-rc3.md), [fundamental-protocol-suite-2026-12-15-rc2.md](reports/fundamental-protocol-suite-2026-12-15-rc2.md), and [fundamental-protocol-suite-2026-12-15-rc2-followup.md](reports/fundamental-protocol-suite-2026-12-15-rc2-followup.md). `DATABASE()` is NULL until `USE` or a handshake database. `USER()` and `SESSION_USER()` are `user@client-address` (the TCP peer). `CURRENT_USER()` is the account that logged in (`root@%` for the default account). `CONNECTION_ID()` is this server's id. A statement that is not SQL returns errno 1064 and SQLSTATE `42000`, with MySQL's `near '...' at line N` wording. `BEGIN` keeps the current schema. `NOT NULL`, `UNIQUE`, `CREATE TABLE IF NOT EXISTS`, `DROP VIEW`, and `DROP DATABASE` follow the MySQL errno for those cases. `SUM` / `MIN` / `MAX` and `COUNT(*)` on an empty table return a row. `ORDER BY` can name a source column that is not in the select list. `NOW()` can differ by one second. A query that is only `;` returns errno 1065, `Query was empty`. `SELECT 1, 2` returns both values. `SHOW TABLES IN mysql` lists tables in `mysql`, including `user`. `SHOW DATABASES` lists `information_schema`, `mysql`, `performance_schema`, and `sys`, plus databases you create. It does not list the internal default catalog `rusql`. `USE rusql` still succeeds. Those three names are empty schemas. They are not the MySQL system catalogs. `SHOW INDEX` uses MySQL 8.0's 15 columns. `RANGE` frames follow the order-key peer group. String results use collation 255 (`utf8mb4_0900_ai_ci`). `SELECT ''` is blank and is not SQL NULL. `SELECT 1 FROM dual` returns one row. `SELECT 1 << 2` returns `4`. A `DATE` of `2012-00-00` returns errno 1292. `WHERE` keeps a row only when the predicate is TRUE, so `WHERE NOT (a AND 1)` drops a NULL row. `SET @a=0, @b=0` assigns both variables. An unset `information_schema` comment is blank, and `CHAR_LENGTH` of that comment is `0`. The MariaDB `mariadb-test` rerun, judged against MySQL 8.0, is [mariadb-test-fixes-2026-12-21.md](reports/mariadb-test-fixes-2026-12-21.md). `bool` and `bulk_replace` match those result files. A unique index accepts more than one NULL. `SELECT 'hakan%' LIKE 'hakan\\%'` returns `1`. `LIMIT 2, -1` returns errno 1064. `CREATE TABLE t (a INT KEY, b INT)` makes `a` the primary key.

## Download a release binary

Each GitHub Release whose tag starts with `v` includes `rusql-server` and `rusql-cli`. The current preview tag is [v0.1.0-rc5](https://github.com/tanbamboo/rusql/releases/tag/v0.1.0-rc5). The first release with these files is [v0.1.0-rc4](https://github.com/tanbamboo/rusql/releases/tag/v0.1.0-rc4). Later tags get the same set from `.github/workflows/release.yml`.

| Machine | File |
|---------|------|
| Linux x86_64 | `rusql-<version>-x86_64-unknown-linux-musl.tar.gz` |
| Linux aarch64 | `rusql-<version>-aarch64-unknown-linux-musl.tar.gz` |
| macOS Apple silicon | `rusql-<version>-aarch64-apple-darwin.tar.gz` |
| macOS Intel | `rusql-<version>-x86_64-apple-darwin.tar.gz` |
| Windows x64 | `rusql-<version>-x86_64-pc-windows-msvc.zip` |
| Windows ARM64 | `rusql-<version>-aarch64-pc-windows-msvc.zip` |

Linux archives are statically linked. Windows archives use the static CRT. Check the file against `SHA256SUMS` on the release, unpack it, then:

```bash
./rusql-server --version
./rusql-server --port 3307 --data-dir ./rusql-data
mysql -h 127.0.0.1 -P 3307 -u root --protocol=TCP
```

On Windows the program is `rusql-server.exe`. `SELECT VERSION()` stays `8.0.33-rusql`. Set `RUSQL_LOCALE=zh-CN` for Chinese messages.

## Prerequisites

- Rust 1.75+ ([rustup](https://rustup.rs)) — only if you build from source
- Optional: MySQL client (`mysql` CLI) for manual testing

## Build

```bash
cargo build --release
```

## Run the server

```bash
cargo run -p rusql-server -- --port 3307 --data-dir ./rusql-data
```

- `--data-dir` — directory for the WAL file (`rusql.wal`). Default: `rusql-data`
- Data **survives restarts**: stop the server, start again, tables and rows are replayed from WAL. With the default `--wal-sync always`, a `COMMIT` that has returned is still there after the process is killed (M198). That is not an `.ibd` tablespace.

Default locale is `en-US`. For Chinese messages:

```bash
RUSQL_LOCALE=zh-CN cargo run -p rusql-server -- --port 3307
```

### Optional password verification

By default, any client password is accepted (dev mode). To enable verification (`caching_sha2_password` + `mysql_native_password`):

```bash
cargo run -p rusql-server -- --port 3307 --auth-password your_secret
```

Handshake advertises `caching_sha2_password` (MySQL 8 default). Legacy clients may still use `mysql_native_password`. A successful login is one OK packet. rusql does not send `AuthMoreData` (`0x01 0x03`) before that OK, so mysql2 clients such as VS Code SQLTools and the DataGrip MySQL driver can connect with SSL disabled. Expanding that connection lists databases: `information_schema.SCHEMATA` includes `CATALOG_NAME` (`def` for every schema). Tables and views under a database use `UPPER(TABLE_TYPE)` and `TABLE_CATALOG` (`def`). Functions and procedures list routines in that database. Columns under a table use `CAST(... AS CHAR CHARACTER SET utf8)`, `CAST(... AS UNSIGNED)`, and `CONVERT(expr, CHAR)`. A `VARCHAR` column shows its length. Primary keys and foreign keys are marked. Show Table Records runs `SELECT *` with `LIMIT`/`OFFSET` and `SELECT count(1) AS total`. Indexes under a table order by the double-quoted alias `"name"`. See [adr-m7-caching-sha2.md](specs/adr-m7-caching-sha2.md).

### TLS (M181)

Default listeners stay plaintext (`CLIENT_SSL` is not advertised). `mysql --ssl-mode=REQUIRED` then fails in the client. To present a certificate, pass a PEM chain and key together (do not commit the key):

```bash
cargo run -p rusql-server -- --port 3307 --data-dir ./rusql-data \
  --ssl-cert ./server.crt --ssl-key ./server.key
mysql --protocol=TCP -h 127.0.0.1 -P 3307 -u root --ssl-mode=REQUIRED -e "SELECT 1"
```

`--ssl-mode=DISABLED` still connects. `--require-secure-transport` rejects that plaintext login with errno **3159**. A self-signed certificate is enough for `REQUIRED` (no CA check). ADR: [adr-m181-tls.md](architecture/adr-m181-tls.md).

### Account `REQUIRE SSL` (M184)

```sql
CREATE USER 'app'@'%' IDENTIFIED BY 'secret' REQUIRE SSL;
SHOW CREATE USER 'app'@'%';
ALTER USER 'app'@'%' REQUIRE NONE;
```

With `--ssl-cert` / `--ssl-key`, `mysql --ssl-mode=REQUIRED -u app` connects. The same account with `--ssl-mode=DISABLED` is errno **1045**. Accounts without the clause still use plaintext. `REQUIRE NONE` clears the flag. `REQUIRE X509`, `REQUIRE ISSUER`, `REQUIRE SUBJECT`, and `REQUIRE CIPHER` are errno **1064** (not implemented). Errno **3159** stays the server-wide `--require-secure-transport` flag. ADR: [adr-m184-require-ssl.md](architecture/adr-m184-require-ssl.md).

```bash
cargo test -p rusql-server require_ssl
```

### Audit log (M185)

```bash
cargo run -p rusql-server -- --port 3307 --data-dir ./rusql-data --audit-log ./audit.jsonl
```

Each line is one JSON object: `timestamp`, `user`, `command`, `status`. A successful login writes `Connect`. Each finished `COM_QUERY` writes the statement and status `0`, or the MySQL errno when the server returns an error. Disconnect writes `Quit`. Without `--audit-log`, rusql does not create a file. Password literals in the statement are stored as `'<redacted>'`. Result rows are not written. **This is not the Oracle MySQL Enterprise Audit plugin** (no `audit_log.so`, no XML, no rotation). ADR: [adr-m185-audit-log.md](architecture/adr-m185-audit-log.md).

```bash
cargo test -p rusql-server audit_log
```

### Slow query log (M191)

```bash
cargo run -p rusql-server -- --port 3307 --data-dir ./rusql-data --slow-query-log --long-query-time 0
```

The slow query log is off unless `--slow-query-log` is set or a client runs `SET GLOBAL slow_query_log = ON`. Off means rusql does not create the file. The path is `--slow-query-log-file` or `slow_query_log_file` (default `{data-dir}/rusql-slow.log`). `long_query_time` defaults to `10.000000` seconds. `SET SESSION long_query_time` (also `SET @@` / `SET @@session`) stores a threshold for this connection. `0` appends every finished `COM_QUERY`. Until the session sets a value, `@@long_query_time` follows the global value.

```sql
SET GLOBAL slow_query_log = ON;
SET SESSION long_query_time = 0;
SELECT 1;
```

Each entry is four lines: `# Time` (UTC, milliseconds), `# User@Host`, `# Query_time` (seconds, six decimals), and the statement on one line. There is no `Lock_time`, `Rows_sent`, or `Rows_examined`. A multi-statement packet is one entry. `COM_STMT_EXECUTE` and `COM_CHANGE_USER` are not entries, so a change-user password is not in the file. Password literals in the statement (`IDENTIFIED BY`, `SET PASSWORD`, `PASSWORD(`) are stored as `'<redacted>'`.

`slow_query_log` and `slow_query_log_file` are global only. `SET SESSION` is errno **1229**. `SELECT @@session.slow_query_log` is errno **1238**. `@@slow_query_log` is `0` or `1`. A numeric `long_query_time` outside `[0, 31536000]` is stored clamped to that range. A non-numeric value is errno **1231**. `SHOW STATUS` still reports `Slow_queries` as `0`. This is not the general log (M192). ADR: [adr-m191-slow-query-log.md](architecture/adr-m191-slow-query-log.md).

```bash
cargo test -p rusql-server slow_query_log
```

### General query log (M192)

```bash
cargo run -p rusql-server -- --port 3307 --data-dir ./rusql-data --general-log
```

The general log is off unless `--general-log` is set or a client runs `SET GLOBAL general_log = ON`. Off means rusql does not create the file. `--general-log-file` or `general_log_file` sets the path (default `{data-dir}/rusql-general.log`) and does not by itself turn the log on.

```sql
SET GLOBAL general_log = ON;
SELECT 1;
```

While the log is on, a successful login writes a `Connect` line, each finished `COM_QUERY` writes a `Query` line (the statement text, including a statement that fails), and `COM_QUIT` writes `Quit`. Fields are tab-separated. There is no startup banner and no result rows. A multi-statement packet is one line. `COM_STMT_EXECUTE` and `COM_CHANGE_USER` are not lines, so a change-user password is not in the file. Password literals in the statement are stored as `'<redacted>'`.

`general_log` and `general_log_file` are global only. `SET SESSION` is errno **1229**. `SELECT @@session.general_log` is errno **1238**. `@@general_log` is `0` or `1`. An empty path is errno **1231**. This is not the slow query log and not the JSON audit file. ADR: [adr-m192-general-log.md](architecture/adr-m192-general-log.md).

```bash
cargo test -p rusql-server general_log
```

### Error log (M195)

```bash
cargo run -p rusql-server -- --port 3307 --data-dir ./rusql-data --log-error ./rusql-data/rusql.err
```

`--log-error=PATH` and `--log_error=PATH` are the same flag. Without it, rusql does not create a file and stderr tracing is unchanged. `@@log_error` is `stderr`.

With the flag, a successful bind appends one startup line. A failed login appends errno **1045**. Each SQL error packet appends that errno and its message. A successful statement is not a line. Password literals in an error message are `'<redacted>'`. The password from the login packet is not written.

`log_error` is global and read-only. `SET GLOBAL` is errno **1238**. `SET` and `SET SESSION` are errno **1229**. `SELECT @@session.log_error` is errno **1238**. The path is the startup value and cannot be changed with `SET`. This is not the general log, not the slow query log, and not the JSON audit file. There is no log rotation and no `log_error_verbosity` matrix. ADR: [adr-m195-error-log.md](architecture/adr-m195-error-log.md).

```sql
SELECT @@log_error;
SELECT * FROM no_such_table;
```

```bash
cargo test -p rusql-server log_error
```

### GIS / spatial (M196)

```sql
CREATE TABLE gis_t (id INT PRIMARY KEY, p POINT, g GEOMETRY);
INSERT INTO gis_t VALUES (1, ST_GeomFromText('POINT(1 2)'), ST_GeomFromText('LINESTRING(0 0,1 1)'));
SELECT ST_AsText(p), ST_SRID(p) FROM gis_t;
```

`POINT`, `LINESTRING`, `POLYGON`, `MULTIPOINT`, `MULTILINESTRING`, `MULTIPOLYGON`, `GEOMETRY`, and `GEOMETRYCOLLECTION` are real column types. `ST_GeomFromText` stores the geometry. `SELECT ST_AsText(p)` returns `POINT(1 2)`. `ST_GeomFromText(wkt, srid)` accepts SRID **0**, **4326**, and **3857**. Any other SRID is errno **3548**. A bad WKT is errno **3037**. Putting a linestring into a `POINT` column is errno **1416**. `POINT SRID 4326` rejects a different SRID with errno **3643**.

SRID 4326 checks latitude and longitude (errno **3617** / **3616**). `ST_SRID(geom, 4326)` swaps axes when the previous SRID is not geographic. SRID 3857 is stored as that number and is not projected. `ST_Contains`, `ST_Distance`, and spatial indexes are not in this slice. This does not complete MySQL 8.0 compatibility. ADR: [adr-m196-gis.md](architecture/adr-m196-gis.md).

```bash
cargo test -p rusql-executor st_astext
cargo test -p rusql-server st_astext
```

### FULLTEXT (M197)

```sql
CREATE TABLE ft_t (id INT PRIMARY KEY, body VARCHAR(64));
INSERT INTO ft_t VALUES (1, 'foo bar'), (2, 'baz qux');
CREATE FULLTEXT INDEX ft_body ON ft_t (body);
SELECT id FROM ft_t WHERE MATCH(body) AGAINST ('+foo' IN BOOLEAN MODE);
```

`CREATE FULLTEXT INDEX`, `CREATE TABLE … FULLTEXT (col)`, and `ALTER TABLE … ADD FULLTEXT` build an inverted index on `CHAR`, `VARCHAR`, or `TEXT`. `+foo` keeps rows that contain the whole word `foo` (ASCII letters and digits, at least 3 characters, case-insensitive). `-word` excludes a token. A bare word counts only when the query has no `+word`.

No FULLTEXT index on that column list is errno **1191**, not a scan. A non-text column is errno **1283**. A missing column is errno **1072**. Natural language mode and `WITH QUERY EXPANSION` are errno **1235**. Phrase quotes, `*`, and parentheses are errno **1235**. There is no stopword list and no ngram parser. A match is inclusion only, not an InnoDB relevance score. This does not complete MySQL 8.0 compatibility. ADR: [adr-m197-fulltext.md](architecture/adr-m197-fulltext.md).

```bash
cargo test -p rusql-storage fulltext
cargo test -p rusql-executor match_against
cargo test -p rusql-server match_against
```

### Crash recovery (M198)

```sql
CREATE TABLE t (id INT PRIMARY KEY);
INSERT INTO t VALUES (1);
-- Stop the process after this returns, then start again with the same --data-dir.
SELECT id FROM t;
```

Default `--wal-sync always` `fsync`s the WAL before `COMMIT` and before an autocommit statement returns. Killing the process after that return drops the memory heap. The next open replays `{data-dir}/rusql.wal`, and the committed row is present. A row that was not committed is absent. A torn partial line at the end of the WAL is discarded and the file is truncated to the last complete line. A complete line that does not decode fails open and is not truncated.

This is not InnoDB. There is no `.ibd` file, no doublewrite buffer, and no redo-log file format. `SELECT @@innodb_file_per_table` is errno **1193**. `--wal-sync batch` and `--wal-sync none` are not this guarantee. A kill during the append, before `fsync` returns, can replay only a prefix of that `COMMIT`. `information_schema` tablespace names stay errno **1146**. M210 cannot close unless this ADR is accepted; accepting it does not finish MySQL 8.0. ADR: [adr-m198-innodb-tablespaces.md](architecture/adr-m198-innodb-tablespaces.md).

```bash
cargo test -p rusql-storage crash_recovery
```

### `mysql.user` (M186)

`SELECT Host, User, plugin, ssl_type FROM mysql.user` reads login accounts from the privilege catalog. It is a virtual table, not a dump of `mysql.user.json`. Columns and MySQL 8.0 types:

| Column | Type | Value |
|--------|------|-------|
| `Host` | `char(255)` | account host |
| `User` | `char(32)` | account name |
| `plugin` | `char(64)` | `caching_sha2_password` or `mysql_native_password` |
| `ssl_type` | `enum('','ANY','X509','SPECIFIED')` | `ANY` when the account has `REQUIRE SSL`. Otherwise the executor cell is empty; the text protocol sends that empty string as SQL NULL |

An empty catalog returns zero rows, not errno **1146**. Roles are not rows. `authentication_string` and the rest of the MySQL 8.0 column list are not present: selecting one is errno **1054**. Password hashes are not in the result. `root` may `SELECT`. Other accounts need `SELECT` on `mysql.user` or the statement is errno **1142**. `mysql.db` and other missing `mysql.*` tables stay errno **1146**. `INSERT` / `UPDATE` / `DELETE` on `mysql.user` are not a grant-table write (errno **1146**). Reloading the file is [`FLUSH PRIVILEGES`](#flush-privileges-m187). ADR: [adr-m186-mysql-user.md](architecture/adr-m186-mysql-user.md).

```sql
SELECT Host, User, plugin, ssl_type FROM mysql.user WHERE User = 'app';
```

```bash
cargo test -p rusql-executor mysql_user_table
```

```bash
cargo test -p rusql-server tls_listen
```

### `FLUSH PRIVILEGES` (M187)

`FLUSH PRIVILEGES` reloads `{data_dir}/mysql.user.json` into the live privilege catalog and returns OK. The next connection sees the accounts and grants from that file. `CREATE USER` / `GRANT` / `REVOKE` already update memory and the file; `FLUSH PRIVILEGES` still returns OK and reads the file again, so a file replaced after those statements wins. `FLUSH LOCAL PRIVILEGES` and `FLUSH NO_WRITE_TO_BINLOG PRIVILEGES` do the same reload.

`root` may run any recognized `FLUSH`. Another account is errno **1227** (the `RELOAD` privilege). A file that cannot be parsed is errno **1105** and the previous catalog stays. A missing file reloads an empty catalog.

`FLUSH TABLES`, including `FLUSH TABLES WITH READ LOCK` and a table list, is errno **1235**. It does not close tables or take a read lock. `FLUSH STATUS` succeeds and returns an OK packet. `FLUSH HOSTS`, `FLUSH LOGS`, `FLUSH BINARY LOGS`, `FLUSH RELAY LOGS`, and the other recognized options are errno **1235**. A list that mixes `PRIVILEGES` with another option does not reload. Unrecognized `FLUSH` syntax is errno **1064**. This does not reload TLS certificates. ADR: [adr-m187-flush-privileges.md](architecture/adr-m187-flush-privileges.md).

```sql
FLUSH PRIVILEGES;
```

```bash
cargo test -p rusql-executor flush_privileges
cargo test -p rusql-server flush_privileges
```

### Enterprise plugins (M188)

Oracle Enterprise server plugins are **out of scope**. rusql does not load `audit_log`, `mysql_firewall`, `data_masking`, `component_masking`, or the `thread_pool` plugin, and it does not report them as loaded. `--audit-log` (M185) is a JSON file, not Enterprise Audit. Community features that later phases still require — full `performance_schema` instruments beyond the M189 stub (M199 adds `replication_group_members` only), `validate_password`, semisync, full Group Replication beyond the M199 membership stub, and remote Oracle `clone` beyond the M200 local data-dir snapshot — are not part of this skip. The slow query log is the M191 file subset, the general log is the M192 file subset, and the error log is the M195 file subset. None of those is this skip. The full list is in the [compatibility report](reports/rusql-vs-mysql.md) and [SKIPS.md](../../tests/mysql-test/SKIPS.md). ADR: [adr-m188-enterprise-plugins.md](architecture/adr-m188-enterprise-plugins.md). This does not complete MySQL 8.0 compatibility.

```bash
node scripts/doc-parity.mjs
```

### UDF `.so` (M201)

Native UDF shared libraries are **out of scope** (security). `CREATE FUNCTION … SONAME` and `CREATE AGGREGATE FUNCTION … SONAME` are a documented parser reject (errno **1064**). rusql does not `dlopen` user `.so` / `.dll` libraries. SQL stored functions (`CREATE FUNCTION … BEGIN … END`, M63) stay available. This is not the plugin loader (M202). Details: [compatibility report](reports/rusql-vs-mysql.md), [SKIPS.md](../../tests/mysql-test/SKIPS.md), ADR [adr-m201-udf-so.md](architecture/adr-m201-udf-so.md). This does not complete MySQL 8.0 compatibility.

```bash
cargo test -p rusql-sql udf_soname_rejected
```

### Plugin loader (M202)

`INSTALL PLUGIN` and `UNINSTALL PLUGIN` are a documented parser reject (errno **1064**). rusql does not `dlopen` the named library and does not create `mysql.plugin`. `SELECT * FROM mysql.plugin` stays errno **1146**. ADR: [adr-m202-plugin-loader.md](architecture/adr-m202-plugin-loader.md). This does not complete MySQL 8.0 compatibility.

```bash
cargo test -p rusql-executor install_plugin
```

```sql
INSTALL PLUGIN auth_test SONAME 'auth_test.so';
```

### `performance_schema` (M189)

These virtual tables answer `SELECT` (including `SELECT *`) with zero or more rows. They are not errno **1146**. Instruments stay off, and nothing is written to the WAL. `SHOW DATABASES` lists `performance_schema`, and `USE performance_schema` succeeds. The schema is empty: these names are virtual tables, not stored tables.

| Table | Rows |
|-------|------|
| `session_variables` | Documented `SHOW SESSION VARIABLES` names. Columns: `VARIABLE_NAME`, `VARIABLE_VALUE`. A session `SET` changes this table only. |
| `global_variables` | The same names, without the session overlay. |
| `accounts` | Zero rows. Counter columns `CURRENT_CONNECTIONS` and `TOTAL_CONNECTIONS` are not incremented. |
| `events_statements_summary_by_digest` | Zero rows. This is the statement-digest probe (`COUNT_STAR` and the other documented counter columns). Digests are not stored. |
| `threads` | Zero rows. Columns include `THREAD_ID` and `PROCESSLIST_ID`. Not a live thread list. |

Any other `performance_schema` name is errno **1146**, including `events_waits_current`, `setup_instruments`, `session_status`, and `global_status`. A column that is not in the stub is errno **1054**. `root` may `SELECT`. Other accounts need `SELECT` on that table (errno **1142**). `INSERT` / `UPDATE` / `DELETE` are errno **1146**. This is not full Performance Schema parity and does not complete MySQL 8.0 compatibility. ADR: [adr-m189-performance-schema.md](architecture/adr-m189-performance-schema.md).

```sql
SELECT VARIABLE_NAME, VARIABLE_VALUE
  FROM performance_schema.session_variables
  WHERE VARIABLE_NAME = 'autocommit';
SELECT * FROM performance_schema.threads;
```

```bash
cargo test -p rusql-executor performance_schema
cargo test -p rusql-server performance_schema
```

### Roles (M182)

Roles are named privilege bundles. They are not login accounts. A role's privileges apply only after `SET ROLE` on that connection.

```sql
CREATE ROLE r;
GRANT SELECT ON rusql.* TO r;
CREATE USER 'app'@'%' IDENTIFIED BY 'secret';
GRANT r TO 'app'@'%';
-- as app, before SET ROLE, SELECT is errno 1142
SET ROLE r;
SELECT CURRENT_ROLE();
SHOW GRANTS FOR 'app'@'%';
REVOKE r FROM 'app'@'%';
```

`SHOW GRANTS` adds a line `` GRANT `r`@`%` TO 'app'@'%' ``. `CURRENT_ROLE()` is `NONE` until `SET ROLE`, then `` `r`@`%` ``. `SET ROLE ALL` activates every role granted directly to the account. `SET ROLE DEFAULT` activates nothing in this slice (no default-role catalog). Nested `GRANT role TO role` is allowed. A cycle is stored and detected; privilege checks stop when a node repeats, so the walk cannot loop. Errnos: **1396** (create/drop of a missing or existing role), **3523** (unknown role or grantee), **3530** (role is not granted), **3876** (anonymous grantee), **1227** (`CREATE ROLE` / `DROP ROLE` without the superuser gate). Not mandatory roles, `SET DEFAULT ROLE`, or `WITH ADMIN OPTION`. ADR: [adr-m182-roles.md](architecture/adr-m182-roles.md).

```bash
cargo test -p rusql-sql create_role
cargo test -p rusql-executor roles
cargo test -p rusql-server roles_grant_set_role_allows_select
```

### Password policy (M183)

`ALTER USER 'app'@'%' PASSWORD EXPIRE` marks that account expired. The account can still log in with `caching_sha2_password`. The next `COM_QUERY` is errno **1820** until the account sets a new password:

```sql
ALTER USER USER() IDENTIFIED BY 'secret2';
-- or: SET PASSWORD = 'secret2';
```

`PASSWORD EXPIRE NEVER` does not expire by time. `PASSWORD EXPIRE INTERVAL n DAY` and global `default_password_lifetime` (default 0, off) expire when the age of the password reaches that many days. `PASSWORD HISTORY n` and `PASSWORD REUSE INTERVAL n DAY` reject a reused password with errno **3638**. Previous passwords stay on the account row in `mysql.user.json` (no separate history table). A missing account is errno **1396**.

Built-in `validate_password` is off until `SET GLOBAL validate_password.policy = LOW`, `MEDIUM`, or `STRONG`. `LOW` checks `validate_password.length` (default 8). `MEDIUM` also requires mixed case, a digit, and a special character. `STRONG` also rejects a password that contains the account name. Failure is errno **1819**. This is not a plugin `.so`. Unexpired `caching_sha2_password` login is unchanged. ADR: [adr-m183-password-policy.md](architecture/adr-m183-password-policy.md).

```bash
cargo test -p rusql-protocol password_expire
cargo test -p rusql-server password_expire
```

## Automated tests (recommended)

Runs handshake + SQL over the wire without external tools:

```bash
cargo test -p rusql-server com_query
cargo test -p rusql-server compat
cargo test -p rusql-protocol
cargo test
```

### Compatibility fixture suite (M5)

JSON fixtures under `crates/rusql-server/compat/` drive end-to-end wire tests (CREATE/INSERT/SELECT/INDEX/WHERE). Add new cases by editing `basic.json` and running:

```bash
cargo test -p rusql-server run_basic_compat_fixtures
```

Compare the same portable SQL on rusql and Docker MySQL 8.0 (CI gate):

```bash
node scripts/mysql-diff.mjs
node scripts/mysql-test-subset.mjs
```

Results and the production verdict: [rusql vs MySQL test report](reports/rusql-vs-mysql.md).

## Manual test with MySQL client

After starting the server on port 3307:

```bash
mysql -h 127.0.0.1 -P 3307 -u root --protocol=TCP
```

If your client defaults to `caching_sha2_password`, force native password (see [adr-auth-mvp.md](specs/adr-auth-mvp.md)):

```bash
mysql -h 127.0.0.1 -P 3307 -u root --protocol=TCP
```

MySQL 8 clients use `caching_sha2_password` by default. If needed:

```bash
mysql -h 127.0.0.1 -P 3307 -u root --default-auth=mysql_native_password --protocol=TCP
```

Example session:

```sql
CREATE TABLE users (id INT, name VARCHAR(64));
CREATE INDEX idx_users_id ON users (id);
INSERT INTO users VALUES (1, 'alice');
SELECT * FROM users WHERE id = 1;
quit
```

Restart the server and run `SELECT * FROM users WHERE id = 1;` again — rows are still present.

### Transactions (M9)

```sql
BEGIN;
INSERT INTO users VALUES (2, 'bob');
SELECT * FROM users;
COMMIT;
```

Uncommitted changes are not visible to other connections. `ROLLBACK` discards the current transaction.

### Savepoints (M126)

```sql
BEGIN;
INSERT INTO users VALUES (2, 'bob');
SAVEPOINT gap_sp1;
INSERT INTO users VALUES (3, 'carol');
ROLLBACK TO SAVEPOINT gap_sp1;
SELECT * FROM users;
RELEASE SAVEPOINT gap_sp1;
```

`SAVEPOINT` names a point in the current transaction. `ROLLBACK TO SAVEPOINT` undoes DML after that point, keeps the transaction open, and leaves the savepoint in place. `RELEASE SAVEPOINT` drops the name; a following `ROLLBACK TO SAVEPOINT` is errno 1305. `SAVEPOINT` without `BEGIN` starts a transaction (MySQL autocommit implicit start). Savepoints do not survive `COMMIT` or a full `ROLLBACK`. XA branches are separate (M162).

### XA transactions (M162)

Single-branch two-phase commit with a quoted xid (`XA START 'myxid'` … `XA END 'myxid'` … `XA PREPARE 'myxid'`). DML runs only between `START` and `END`. After `PREPARE`, rows are not visible until `XA COMMIT 'myxid'` (from any connection); `XA ROLLBACK 'myxid'` drops a prepared branch. Prepared branches survive server restart and appear in `XA RECOVER`. Invalid transitions (for example `XA PREPARE` while still active, or DML after `END`) errno **1399** (i18n). Not `XA JOIN`/`RESUME`/`COMMIT ONE PHASE`.

```sql
XA START 'tx1';
INSERT INTO t VALUES (1);
XA END 'tx1';
XA PREPARE 'tx1';
XA RECOVER;
XA COMMIT 'tx1';
```

```bash
cargo test -p rusql-sql xa
cargo test -p rusql-storage xa
cargo test -p rusql-server xa
```

### Table locks (M163)

`LOCK TABLES t READ` or `LOCK TABLES t WRITE` puts the connection into MySQL-style table-lock mode until `UNLOCK TABLES`. While a session holds **`WRITE`**, other connections block on access to `t` until `UNLOCK TABLES` or `innodb_lock_wait_timeout` (errno **1205**, i18n). **`READ`** allows concurrent `SELECT` on `t` but blocks other writers. Only tables listed in the current `LOCK TABLES` list may be accessed (errno **1100** if not listed). Updating a table locked with **`READ`** is errno **1099** (i18n). Unknown tables errno **1146**. `LOCK TABLES` implicitly commits an open transaction. Not `READ LOCAL`, global `FLUSH TABLES WITH READ LOCK`, or locking views/temporary tables.

```sql
LOCK TABLES dump_t WRITE;
SELECT * FROM dump_t;
UNLOCK TABLES;
```

```bash
cargo test -p rusql-executor table_lock
cargo test -p rusql-server lock_tables
```

```bash
cargo test -p rusql-sql savepoint
cargo test -p rusql-storage savepoint
cargo test -p rusql-executor savepoint
cargo test -p rusql-server savepoint
```

### Query SQL (M22–M46)

```sql
-- JOINs including OUTER (M41) and FULL OUTER JOIN (M137)
SELECT a.name, b.label FROM a LEFT JOIN b ON a.id = b.a_id;
SELECT a.id, a.name, b.label FROM a FULL OUTER JOIN b ON a.id = b.a_id;
SELECT a.id, a.name, b.label FROM a FULL JOIN b ON a.id = b.a_id;

-- GROUP BY / HAVING (M43)
SELECT dept, COUNT(*) AS cnt FROM emp GROUP BY dept HAVING cnt > 1;

-- Subqueries (M42)
SELECT id FROM t WHERE id IN (SELECT ref_id FROM refs);
SELECT id FROM t WHERE EXISTS (SELECT 1 FROM refs r WHERE r.t_id = t.id);
SELECT id, val FROM (SELECT id, val FROM t) AS d;

-- Expressions (M46 / M65 / M66 / M67 / M77 / M113 / M115 / M133 / M134)
SELECT id + 1, CONCAT(name, '!'), COALESCE(note, 'n/a'), LOWER(name) FROM t;
SELECT SUBSTRING(name, 1, 2), ROUND(1.5), DATE_ADD('2026-01-01', INTERVAL 1 DAY);
SELECT JSON_EXTRACT('{"a":1}', '$.a');
SELECT JSON_UNQUOTE(JSON_EXTRACT('{"a":"x"}', '$.a'));
SELECT col->'$.a', col->>'$.a' FROM t;
SELECT JSON_OBJECT('a', 1, 'b', 'x');
SELECT JSON_ARRAY(1, 'x');
SELECT JSON_SET('{"a":1}', '$.b', 2);
SELECT DATABASE(), USER(), VERSION();
SELECT LAST_INSERT_ID();
SELECT LAST_INSERT_ID(5);
SELECT GET_LOCK('gap_lock', 0);
SELECT RELEASE_LOCK('gap_lock');
SELECT CONNECTION_ID(), ROW_COUNT();
SELECT @@version, @@autocommit, @@character_set_client, @@collation_connection, @@sql_mode;
SELECT FOUND_ROWS();
SELECT CASE WHEN id = 1 THEN 'one' ELSE 'other' END, IF(id > 0, 'y', 'n') FROM t;
SELECT DISTINCT tag FROM t ORDER BY tag;
SELECT DISTINCT tag FROM t ORDER BY tag LIMIT 1;

-- INSERT … SELECT / ON DUPLICATE KEY UPDATE (M68)
INSERT INTO dst (id, name) SELECT id, name FROM src WHERE id > 1;
INSERT INTO dst VALUES (1, 'z') ON DUPLICATE KEY UPDATE name = VALUES(name);

-- REPLACE INTO (M111)
REPLACE INTO t VALUES (1, 10);
REPLACE INTO t VALUES (1, 20);

-- INSERT IGNORE (M112)
INSERT IGNORE INTO t VALUES (1, 99), (2, 20);

-- INSERT … SET (M143)
INSERT INTO t SET id=1, n=2;

-- TRUNCATE TABLE (M110)
TRUNCATE TABLE t;
TRUNCATE t;

-- CREATE OR REPLACE VIEW (M124)
CREATE OR REPLACE VIEW v_ids AS SELECT id FROM t;
SELECT * FROM v_ids;
CREATE OR REPLACE VIEW v_ids AS SELECT name FROM t;

-- WITH CTE (M69)
WITH c AS (SELECT id, name FROM t WHERE id > 1) SELECT id, name FROM c;

-- WITH RECURSIVE (M127)
WITH RECURSIVE cte AS (SELECT 1 AS n UNION ALL SELECT n + 1 FROM cte WHERE n < 3) SELECT n FROM cte;

-- Window ranking (M70) + ROWS BETWEEN (M129) + LAG/LEAD/SUM (M135)
SELECT id, ROW_NUMBER() OVER (ORDER BY id) AS n FROM t;
SELECT grp, RANK() OVER (PARTITION BY grp ORDER BY score) AS r FROM t;
SELECT grp, DENSE_RANK() OVER (PARTITION BY grp ORDER BY score) AS d FROM t;
SELECT id, ROW_NUMBER() OVER (ORDER BY id ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS n FROM t;
SELECT id, ROW_NUMBER() OVER (ORDER BY id ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS n FROM t;
SELECT id, LAG(n, 1) OVER (ORDER BY id) AS prev, LEAD(n) OVER (ORDER BY id) AS nxt FROM t;
SELECT g, id, SUM(n) OVER (PARTITION BY g ORDER BY id) AS s FROM t;

-- UNION (M44)
SELECT id FROM a UNION SELECT id FROM b;
SELECT id FROM a UNION ALL SELECT id FROM b;

-- INTERSECT (M128)
SELECT 1 AS n INTERSECT SELECT 1 AS n;
SELECT 1 AS n INTERSECT SELECT 2 AS n;

-- EXCEPT / EXCEPT ALL (M136)
SELECT 1 EXCEPT SELECT 1;
SELECT 1 EXCEPT SELECT 2;
SELECT 1 AS n UNION ALL SELECT 1 AS n EXCEPT ALL SELECT 1 AS n;

-- FOREIGN KEY (M39)
CREATE TABLE parent (id INT PRIMARY KEY);
CREATE TABLE child (
  id INT PRIMARY KEY,
  parent_id INT,
  CONSTRAINT fk_child_parent FOREIGN KEY (parent_id) REFERENCES parent (id)
);
SELECT * FROM information_schema.KEY_COLUMN_USAGE WHERE TABLE_NAME = 'child';
SELECT CONSTRAINT_NAME, TABLE_NAME, CONSTRAINT_TYPE
  FROM information_schema.TABLE_CONSTRAINTS WHERE TABLE_NAME = 'child';

-- GRANT / REVOKE (M54)
GRANT SELECT, INSERT ON rusql.* TO app;
SHOW GRANTS FOR app;
REVOKE INSERT ON rusql.* FROM app;

-- Composite indexes (M50)
CREATE INDEX idx_ab ON t (a, b);
SELECT * FROM t WHERE a = 1 AND b = 2;
SHOW INDEX FROM t;

-- Multi-user auth (M55-auth)
CREATE USER 'app'@'%' IDENTIFIED BY 'secret';
CREATE USER 'legacy'@'%' IDENTIFIED WITH mysql_native_password BY 'secret';
DROP USER 'legacy'@'%';
```

Extended types (M40): `DECIMAL(p,s)`, `DATETIME`, `TEXT`, `BLOB`, `JSON` in `CREATE TABLE` and `DESCRIBE`.

Run the mysql-test wire subset (M60):

```bash
node scripts/mysql-test-subset.mjs
cargo test -p rusql-server mysql_test_subset
```

### Schema discovery (M10–M12)

```sql
SHOW TABLES;
SHOW TABLE STATUS;
SHOW TABLE STATUS LIKE 'users%';
SHOW ENGINES;
SHOW CHARACTER SET;
SHOW WARNINGS;
SHOW ERRORS;
SHOW DATABASES;
SHOW CREATE DATABASE rusql;
SHOW TRIGGERS;
SHOW TRIGGERS LIKE 'tr%';
SHOW CREATE TRIGGER tr_src;
SHOW CREATE PROCEDURE p;
SHOW CREATE FUNCTION f;
SHOW PROCEDURE STATUS;
SHOW PROCEDURE STATUS LIKE 'p%';
SHOW FUNCTION STATUS;
SHOW FUNCTION STATUS LIKE 'f%';
SHOW CREATE USER 'app'@'%';
CREATE EVENT e ON SCHEDULE AT '2038-01-01 00:00:00' DO SELECT 1;
ALTER EVENT e ON SCHEDULE EVERY 1 DAY;
CREATE EVENT e_dos ON SCHEDULE EVERY 1 HOUR DISABLE ON SLAVE DO SELECT 1;
SHOW CREATE EVENT e;
SHOW EVENTS;
SHOW EVENTS LIKE 'e%';
DROP EVENT e;
USE rusql;
DESCRIBE users;
SHOW COLUMNS FROM users;
SELECT * FROM information_schema.tables;
SELECT * FROM information_schema.columns WHERE table_name = 'users';
SELECT CONSTRAINT_NAME, TABLE_NAME, CONSTRAINT_TYPE FROM information_schema.TABLE_CONSTRAINTS WHERE TABLE_NAME = 'users';
SELECT ID, USER, DB, COMMAND FROM information_schema.PROCESSLIST;
SELECT SPECIFIC_NAME FROM information_schema.PARAMETERS LIMIT 1;
SELECT EVENT_NAME, EVENT_COMMENT, LAST_EXECUTED FROM information_schema.EVENTS;
SHOW CREATE TABLE users;
```

### Prepared statements (M11)

Use MySQL client or driver with prepared statements; rusql supports `COM_STMT_*` with `?` binding and binary resultset rows on execute. Text-protocol `PREPARE` / `EXECUTE` / `DEALLOCATE PREPARE` is M125.

```bash
cargo test -p rusql-server stmt_prepare_execute
```

## Release history

See [release-notes.md](release-notes.md) and [CHANGELOG.md](../../CHANGELOG.md) at the repo root (updated on every merged PR).

## Persistence test (automated)

```bash
cargo test -p rusql-server persistence_across_connections
```

## Implemented features (M1–M6)

| Feature | Status | Notes |
|---------|--------|-------|
| MySQL wire protocol v10 handshake | Done | Default `caching_sha2_password`; native fallback |
| COM_QUERY | Done | Single-statement queries |
| COM_QUIT | Done | |
| CREATE TABLE | Done | Column types stored as metadata |
| INSERT … VALUES | Done | |
| SELECT * FROM table | Done | |
| SELECT column list | Done | M14 `SELECT id, name FROM …` |
| ORDER BY | Done | M17 `ORDER BY col [ASC|DESC]` |
| Column aliases | Done | M18 `SELECT col AS alias` |
| LIMIT | Done | M16 `LIMIT n` |
| OFFSET | Done | M19 `LIMIT n OFFSET m` |
| SELECT literal | Done | e.g. `SELECT 1` |
| Persistence (WAL) | Done | `--data-dir`, file `rusql.wal`; M198 committed rows survive a kill; not `.ibd` |
| Prepared statements | Done | `COM_STMT_PREPARE` / `EXECUTE` / `CLOSE`; binary resultset on execute (M25); text `PREPARE` / `EXECUTE` / `DEALLOCATE PREPARE` (M125) |
| COM_CHANGE_USER / COM_RESET_CONNECTION | Done | M51 re-auth; reset clears prepared state |
| COM_FIELD_LIST / stmt long data | Done | M52 legacy field list; `COM_STMT_SEND_LONG_DATA` + `COM_STMT_RESET` |
| SHOW PROCESSLIST / COM_PROCESS_INFO | Done | M53 active connection registry; M120 `information_schema.PROCESSLIST` |
| Transactions | Done | `BEGIN` / `COMMIT` / `ROLLBACK`; see [m9-transactions.md](specs/m9-transactions.md); savepoints (M126) |
| SHOW TABLES / DATABASES | Done | M10 schema discovery |
| SHOW TABLE STATUS | Done | M87 documented stubs; `LIKE` / optional `FROM` db |
| SHOW ENGINES | Done | M88 documented stubs (`InnoDB` DEFAULT) |
| SHOW ENGINE INNODB STATUS | Done | M193 live transactions and row/gap locks (`Type`/`Name`/`Status`); unknown engine errno 1286; not buffer pool or mutex counters |
| SHOW BINARY LOGS | Done | M122 lists known `binlog.NNNNNN` files (`Log_name`, `File_size`); empty if the directory is missing |
| SHOW BINLOG EVENTS | Done | M123 lists real events from those files (`Log_name`, `Pos`, `Event_type`, `Server_id`, `End_log_pos`, `Info`); empty if the directory is missing |
| SHOW CHARACTER SET | Done | M89 documented stubs (`utf8mb4`) |
| SHOW WARNINGS / ERRORS | Done | M90 documented empty list |
| SHOW CREATE DATABASE | Done | M91/M114 live per-schema charset (`utf8mb4` / catalog collations) |
| SHOW CREATE VIEW | Done | M92 catalog SELECT reconstruction; M124 `CREATE OR REPLACE VIEW` updates the stored SELECT |
| SHOW TRIGGERS | Done | M93 catalog rows; stub Definer/sql_mode/charset |
| SHOW CREATE TRIGGER | Done | M94 catalog DDL reconstruction; stub sql_mode/charset |
| SHOW CREATE PROCEDURE | Done | M95 catalog DDL reconstruction; M132 `IN`; M165 `OUT`/`INOUT`; stub charset |
| SHOW CREATE FUNCTION | Done | M96 catalog DDL reconstruction; empty params; stub charset |
| SHOW PROCEDURE STATUS | Done | M97 catalog rows; stub Definer/timestamps/charset |
| SHOW FUNCTION STATUS | Done | M98 catalog rows; stub Definer/timestamps/charset |
| SHOW CREATE USER | Done | M99 catalog DDL reconstruction; plugin name, no hash |
| SHOW CREATE EVENT | Done | M102 catalog DDL reconstruction; unknown errno 1539 |
| SHOW EVENTS | Done | M102 catalog rows; unmatched `LIKE` is zero rows |
| CREATE EVENT / DROP EVENT | Done | M102 catalog persistence; M104–M108 scheduler / DEFINER / ON COMPLETION / COMMENT; M130 `DISABLE ON SLAVE` |
| ALTER EVENT | Done | M103 catalog schedule/status/rename/DO; M106 `STARTS`/`ENDS`; M107 DEFINER / ON COMPLETION; M108 COMMENT; M130 `DISABLE ON SLAVE` |
| Event scheduler (due AT) | Done | M104 executes ENABLED `ONE TIME` `AT` when due; `@@event_scheduler` is `ON` |
| Event scheduler (`EVERY`) | Done | M105 first fire on next COM_QUERY, then `last_executed + interval` |
| Event scheduler (`STARTS`/`ENDS`) | Done | M106 gates `EVERY`; `SHOW EVENTS` Starts/Ends from catalog |
| Event DEFINER / ON COMPLETION | Done | M107 catalog + PRESERVE keeps AT events DISABLED after run |
| Event COMMENT | Done | M108 catalog; `SHOW CREATE EVENT` reconstructs `COMMENT '…'`; omitted when empty |
| Event DISABLE ON SLAVE | Done | M130 persist flag; scheduler skips; `SHOW CREATE EVENT` reconstructs; `SHOW EVENTS` Status `SLAVESIDE_DISABLED` |
| information_schema.EVENTS | Done | M109 catalog rows; `LAST_EXECUTED` / `EVENT_COMMENT` empty when unset |
| DESCRIBE / information_schema | Done | M12; [m12-describe-info-schema.md](specs/m12-describe-info-schema.md) |
| SHOW CREATE TABLE | Done | M13 schema export DDL |
| ALTER TABLE ADD COLUMN | Done | M24 schema evolution |
| Indexes | Done | `CREATE INDEX`, point lookup via `WHERE col = literal` |
| Compat fixture suite | Done | `cargo test -p rusql-server compat` |
| DROP TABLE | Done | |
| DELETE | Done | `WHERE col = literal` or all rows |
| UPDATE | Done | `SET col = literal` with optional `WHERE` |
| TRUNCATE TABLE | Done | M110 heap delete-all + `AUTO_INCREMENT` reset; `affected_rows` 0; no DELETE triggers |
| REPLACE INTO | Done | M111 PK conflict delete-then-insert; `affected_rows` 1 (insert) or 2 (replace) |
| INSERT IGNORE | Done | M112 PK conflict skip; `affected_rows` = rows actually inserted; existing row unchanged |
| SUBSTRING / ROUND / DATE_ADD | Done | M113 1-based `SUBSTRING`/`SUBSTR`; `ROUND` half-away-from-zero; `DATE_ADD` INTERVAL (MONTH/YEAR 30/365-day) |
| DATE_SUB / DATEDIFF / DATE_FORMAT | Done | M140 subtract INTERVAL; date-only `DATEDIFF`; `DATE_FORMAT` `%Y`/`%m`/`%d`/`%H`/`%i`/`%s`/`%%` subset |
| JSON_EXTRACT | Done | M115 `$.key` / `$.a.b`; missing path is NULL; invalid JSON errno 3141 |
| JSON_UNQUOTE / `->` / `->>` | Done | M133 unquote JSON strings; `col->'$.a'` is extract; `col->>'$.a'` is unquote(extract) |
| JSON_OBJECT / JSON_ARRAY / JSON_SET | Done | M134 construct/update JSON; missing last-component keys added; odd `JSON_OBJECT` args errno 1582 |
| CREATE DATABASE CHARACTER SET | Done | M114 persist charset/collation; `SHOW CREATE DATABASE` / SCHEMATA use catalog |
| information_schema.TABLE_CONSTRAINTS | Done | M119 catalog PK / UNIQUE / FK rows (`CONSTRAINT_NAME`, `TABLE_NAME`, `CONSTRAINT_TYPE`); not CHECK (M147) |
| information_schema.PROCESSLIST | Done | M120 live session rows (`ID` matches `CONNECTION_ID()`); SHOW PROCESSLIST columns unchanged |
| information_schema.PARAMETERS | Done | M121 catalog view (`SPECIFIC_NAME`, `PARAMETER_MODE`, `PARAMETER_NAME`, `DATA_TYPE`); empty until M132 `IN` params |
| CREATE OR REPLACE VIEW | Done | M124 creates or replaces the stored SELECT; same-name base table is errno 1347 |
| Text PREPARE / EXECUTE | Done | M125 session-scoped `PREPARE name FROM 'sql'` / `EXECUTE` / `DEALLOCATE PREPARE`; unknown name errno 1243 |
| SAVEPOINT / ROLLBACK TO / RELEASE | Done | M126 named savepoints; `ROLLBACK TO` restores overlay; `RELEASE` then `ROLLBACK TO` is errno 1305 |
| WITH RECURSIVE | Done | M127 counting `UNION ALL`; generation order; cap 1000 is errno 3636; not SEARCH/CYCLE |
| INTERSECT | Done | M128 distinct set intersection; column mismatch errno 1222; not INTERSECT ALL / EXCEPT |
| EXCEPT / EXCEPT ALL | Done | M136 distinct set difference; `EXCEPT ALL` keeps leftover left duplicates; column mismatch errno 1222; not MINUS |
| FULL OUTER JOIN | Done | M137 two-table `FULL OUTER JOIN` / `FULL JOIN` NULL-pads unmatched rows on both sides; `ON` required; not USING / natural |
| VALUES row constructor | Done | M138 `VALUES ROW(...)` top-level or in `FROM`; default columns `column_0`, …; row width mismatch errno 1136; `INSERT VALUES` unchanged |
| CAST / CONVERT charset | Done | M139 `CONVERT(… USING utf8mb4)` and `CONVERT(…, CHAR CHARACTER SET utf8mb4)`; unknown charset errno 1115; numeric/`CAST AS CHAR` unchanged |
| DATE_SUB / DATEDIFF / DATE_FORMAT | Done | M140 subtract INTERVAL; date-only day diff; format `%Y`/`%m`/`%d`/`%H`/`%i`/`%s`/`%%` only |
| Window ROWS BETWEEN | Done | M129 ranking windows honor `UNBOUNDED PRECEDING` / `CURRENT ROW` / `n PRECEDING` / `FOLLOWING`. M203 adds named `WINDOW` and a numeric `RANGE` offset. `GROUPS`, `EXCLUDE`, and string `RANGE` still error |
| LAG / LEAD / SUM() OVER | Done | M135 offset windows (default 1; first LAG / last LEAD NULL); running `SUM` per partition; not NTH_VALUE / RANGE |

## Troubleshooting

| Problem | Solution |
|---------|----------|
| Connection refused | Check server is running and port matches |
| Auth plugin error | Try without `--default-auth`; or use `mysql_native_password` |
| SQL syntax error | See [adr-sql-parser.md](specs/adr-sql-parser.md); we use `sqlparser` MySQL dialect |

## Stored programs and replication (P3 MVP)

- **Procedures / triggers / functions / events**: `CREATE PROCEDURE … (IN x INT, OUT y INT, INOUT z INT) BEGIN … END` (M132 `IN`, M165 `OUT`/`INOUT`), `DECLARE v INT DEFAULT 0` locals (M167) with `SET v = …` / `SELECT … INTO v`, `IF`/`WHILE`/`LOOP`/`LEAVE` (M168), `DECLARE cur CURSOR FOR SELECT …` / `OPEN` / `FETCH INTO` / `CLOSE` (M169), `CALL proc(literal)` for `IN`, `CALL proc(@var)` for `OUT`/`INOUT` (literal OUT/INOUT args errno 1414), `SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = '…', MYSQL_ERRNO = …` (M166) inside procedure bodies, `CREATE FUNCTION … RETURNS … BEGIN RETURN … END` (scalar in `SELECT`), `CREATE TRIGGER` for all six row timings (M171): `BEFORE INSERT`/`UPDATE` with `SET NEW.col`; `BEFORE DELETE` with `SIGNAL` to abort DML; `AFTER INSERT`/`UPDATE`/`DELETE` with `OLD.col`/`NEW.col` in side-effect DML), `CREATE EVENT … ON SCHEDULE … DO …` / `ALTER EVENT` (catalog; due one-time `AT` and `EVERY` events run `DO` on COM_QUERY, gated by `STARTS`/`ENDS`; `DEFINER` / `ON COMPLETION`; `DISABLE ON SLAVE` skips execute), `DROP PROCEDURE` / `DROP FUNCTION` / `DROP TRIGGER` / `DROP EVENT`. Metadata persists in `{data_dir}/programs.json`. Not statement-level triggers, `INSTEAD OF`, or `FOLLOWS` ordering.
- **Catalog views**: `SELECT * FROM information_schema.ROUTINES`, `information_schema.TRIGGERS`, `information_schema.EVENTS`, `information_schema.TABLE_CONSTRAINTS`, `information_schema.PROCESSLIST`, and `information_schema.PARAMETERS`.
- **Binlog on COMMIT**: Transaction commits append events to `{data_dir}/binlog/binlog.NNNNNN`. Each commit starts with `GTID_LOG_EVENT` (type 33, assigned GTID from `{data_dir}/gtid.json`) then DML events. `INSERT` writes `TABLE_MAP` then `WRITE_ROWS` v2 (type 30, full row, UTF-8 cells) for every `binlog_row_image`. `UPDATE`/`DELETE` write `TABLE_MAP` then `UPDATE_ROWS`/`DELETE_ROWS` v2 (types 31/32) with a MySQL extra-data length. `SET binlog_row_image = FULL|MINIMAL|NOBLOB` (default **FULL**, also `SET GLOBAL`) is stored in `{data_dir}/binlog-row-image.json`. `MINIMAL` logs identifying columns before the change and only changed columns after it, so other columns stay as they are on apply. `NOBLOB` omits unchanged BLOB/TEXT columns. Invalid values are errno 1231. Read with `SELECT @@binlog_row_image`. v1 events (types 23–25) still apply. Large or unsupported rows still use `QUERY_EVENT` (GTID is only in type 33). Not `binlog_row_value_options`.
- **Replication**: `COM_BINLOG_DUMP` with flags `0` sends one packet per event (`0x00` + event) from the requested position and stays open so later COMMITs are streamed; while idle it also sends synthetic `HEARTBEAT_LOG_EVENT` (type 27) on a timer (default 30s, overridable via `RUSQL_MASTER_HEARTBEAT_PERIOD_SECS` or replica period in extended dump packets). Heartbeats are not written to disk and are ignored by the applier. `BINLOG_DUMP_NON_BLOCK` (`0x01`) dumps the current file then OK (no heartbeats). `COM_REGISTER_SLAVE` returns OK. `SHOW BINARY LOGS` / `SHOW MASTER LOGS` list known files (`Log_name`, `File_size`). `SHOW BINLOG EVENTS` lists real events from the first (or `IN`) file (including `Gtid` rows). `SHOW MASTER STATUS` / `SHOW BINARY LOG STATUS` return live `File` and `Position` from the open binlog (position advances after `COMMIT` DML); filter columns stay empty; `Executed_Gtid_Set` matches persisted `@@gtid_executed` (M176). **Replica SQL (M179)**: `CHANGE MASTER TO` / `CHANGE REPLICATION SOURCE TO` persists host/port/user/(optional password, log file/pos) in `{data_dir}/replica.json` (restrict directory permissions; passwords are not logged). `START SLAVE` / `START REPLICA` connects, dumps, and applies row events (IO and SQL flags are separate). `STOP SLAVE` / `STOP REPLICA` stops both. `SHOW SLAVE STATUS` / `SHOW REPLICA STATUS` subset: `Master_Host`, `Master_User`, `Master_Port`, `Slave_IO_Running`, `Slave_SQL_Running`, `Last_IO_Error`, `Last_SQL_Error`. `Executed_Gtid_Set` matches `@@gtid_executed`; `Retrieved_Gtid_Set` stays empty. Errnos: 1200 not configured, 1198 change while running, 1231 port 0, 2003 unreachable source. SSL replica options are ignored; `MASTER_DELAY` / auto-position rejected. Manual promote (M177): fence with `SET GLOBAL super_read_only=ON`, then `SET GLOBAL read_only=OFF` on that data directory. rusql does not auto-promote and does not change any other directory. Semi-sync (M178): `SET @rpl_semi_sync_slave=1` before `COM_BINLOG_DUMP`, or a semi-sync ACK (`0xef`) on a dump connection, returns errno **1524** immediately. Durability stays async WAL. `apply_binlog_file` reconstructs DML SQL from row events and ignores `GTID_LOG_EVENT`. Replica tables must already exist. Applied GTIDs are recorded in `@@gtid_executed` (M176). **Group Replication membership (M199)**: `START GROUP_REPLICATION` / `STOP GROUP_REPLICATION` persist `{data_dir}/group_replication.json` and drive a three-member single-primary stub. After start, `SELECT` from `performance_schema.replication_group_members` returns three `ONLINE` rows (`MEMBER_ID`, `MEMBER_HOST`, `MEMBER_PORT`, `MEMBER_STATE`, `MEMBER_ROLE`, `MEMBER_VERSION`); stop clears them. Already running is errno **3093**. No XCom, not Oracle GR wire protocol, not InnoDB Cluster. ADR: [adr-m199-group-replication.md](architecture/adr-m199-group-replication.md). **Clone / data-dir snapshot (M200)**: `CLONE LOCAL DATA DIRECTORY = '/path'` (alias `CLONE INSTANCE DATA DIRECTORY`) copies the current `--data-dir` into an empty destination after WAL fsync. Start another rusql with that path as `--data-dir` to seed a replica. Not a loaded `clone` plugin and not a `mysql.plugin` row. Remote `CLONE INSTANCE FROM` is errno **1064**. Non-empty destination is errno **3869**. Clone does not take a global lock — quiesce writers for a consistent seed. ADR: [adr-m200-clone.md](architecture/adr-m200-clone.md).

See [adr-replication.md](specs/adr-replication.md).

## Development sensors

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
node scripts/harness-validate.mjs
node scripts/doc-parity.mjs
node scripts/check-changelog.mjs
node scripts/metrics.mjs
node scripts/mysql-gap-probe.mjs
```

## Performance benchmark (PERF-B1)

Persistent-connection micro-benchmark (same 7 workloads as [performance-benchmark-2026-08-11.md](reports/performance-benchmark-2026-08-11.md), without per-query CLI spawn):

```bash
cargo build --release -p rusql-server
cargo run -p rusql-server -- --port 3307 --data-dir ./.test-data-bench

node scripts/bench-rusql-vs-mysql.mjs --host 127.0.0.1 --port 3307 --label rusql \
  --output target/bench-rusql.json

node scripts/bench-rusql-vs-mysql.mjs --compare --rusql-port 3307 --mysql-port 3308
```

JSON output includes QPS and p50/p95 latency per workload plus host/platform metadata. Local artifacts: `target/bench-*.json` (gitignored).

### Collation (M59 / M62)

String `ORDER BY` and `WHERE =` respect per-column collation (`COLLATE` on `CREATE TABLE`). Default catalog collation is `utf8mb4_unicode_ci`; MySQL 8.0's `utf8mb4_0900_ai_ci` is also supported (no ß→ss expansion). Verify:

```bash
cargo test -p rusql-core collation
cargo test -p rusql-executor collation
```

```sql
SHOW COLLATION;
CREATE TABLE t (name VARCHAR(64) COLLATE utf8mb4_0900_ai_ci);
SELECT * FROM information_schema.columns WHERE table_name = 't';
```

Supported collations: `utf8mb4_unicode_ci` (rusql default), `utf8mb4_0900_ai_ci`.

### LAST_INSERT_ID (M75 / M117)

```sql
CREATE TABLE t (id INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(16));
INSERT INTO t (name) VALUES ('alice');
SELECT LAST_INSERT_ID();
SELECT LAST_INSERT_ID(5);
SELECT LAST_INSERT_ID();
```

Session-scoped: no-arg `LAST_INSERT_ID()` returns the first generated `AUTO_INCREMENT` value of the last successful `INSERT` on that connection (`0` if none). `LAST_INSERT_ID(expr)` returns the coerced value and sets that session value, so a following no-arg call returns it. Coercion: nearest integer, half away from zero (`5.9` → `6`); non-numeric → `0`; negatives wrap as `BIGINT UNSIGNED`. Empty/NULL cells coerce to `0` (returned as `0`, not SQL NULL). Explicit inserted ids do not update it. Generated `AUTO_INCREMENT` INSERT ids still overwrite the setter. AUTO_INCREMENT allocation is unchanged. The setter writes `session.last_insert_id`, so later DML OK packets report that value until a generated INSERT overwrites it. Extra arguments error (i18n). Other connections are unchanged; `COM_RESET_CONNECTION` / `COM_CHANGE_USER` clear the value.

```bash
cargo test -p rusql-executor last_insert
cargo test -p rusql-server last_insert
```

### TRUNCATE TABLE (M110)

```sql
CREATE TABLE t (id INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(16));
INSERT INTO t (name) VALUES ('alice');
TRUNCATE TABLE t;
TRUNCATE t;
INSERT INTO t (name) VALUES ('bob');
SELECT id FROM t;
```

`TRUNCATE TABLE t` and `TRUNCATE t` remove all rows from base table `t` via heap `delete_rows` with no filter (not InnoDB tablespace reuse). If the table has `AUTO_INCREMENT`, the next generated id is 1 (`StorageEngine::set_auto_increment` and session catalog `TableMeta.auto_increment_next`). The OK packet reports `affected_rows = 0` (MySQL-shaped; not the deleted count). `AFTER DELETE` triggers do not fire. Unknown tables are errno 1146. `information_schema` and SHOW virtual tables (`__rusql_*`) are rejected. `TRUNCATE … PARTITION` / `CASCADE` are not implemented. `DELETE` / `DROP TABLE` are unchanged.

```bash
cargo test -p rusql-executor truncate
cargo test -p rusql-server truncate
```

### REPLACE INTO (M111)

```sql
CREATE TABLE t (id INT PRIMARY KEY, v INT);
REPLACE INTO t VALUES (1, 10);
REPLACE INTO t VALUES (1, 20);
SELECT id, v FROM t;
```

`REPLACE INTO t VALUES (…)` inserts when the PRIMARY KEY is new (`affected_rows` 1). On a single-column PK conflict it deletes the old row then inserts the new values (`affected_rows` 2; old row gone). Composite PRIMARY KEY is rejected (same single-column limit as M68). Plain `INSERT` of a duplicate PK stays errno 1062. `INSERT … ON DUPLICATE KEY UPDATE` is unchanged. Multi-table REPLACE and UNIQUE-not-PK conflicts are not implemented.

```bash
cargo test -p rusql-executor replace
cargo test -p rusql-server replace
```

### INSERT IGNORE (M112)

```sql
CREATE TABLE t (id INT PRIMARY KEY, v INT);
INSERT INTO t VALUES (1, 10);
INSERT IGNORE INTO t VALUES (1, 99), (2, 20);
SELECT id, v FROM t ORDER BY id;
```

`INSERT IGNORE INTO t VALUES (…)` skips a PRIMARY KEY conflict (`affected_rows` is the number of rows actually inserted; the existing row is unchanged). A new PK inserts as usual. Multi-row `INSERT IGNORE` inserts non-conflicting rows and skips duplicates. Plain `INSERT` of a duplicate PK stays errno 1062. M68 `ON DUPLICATE KEY UPDATE` and M111 `REPLACE INTO` are unchanged. UNIQUE-not-PK IGNORE, sql_mode truncation IGNORE, and `SHOW WARNINGS` notes are not implemented.

```bash
cargo test -p rusql-executor insert_ignore
cargo test -p rusql-server insert_ignore
```

### Multi-table UPDATE / DELETE (M144)

```sql
CREATE TABLE a (id INT PRIMARY KEY, n INT);
CREATE TABLE b (id INT PRIMARY KEY, n INT);
INSERT INTO a VALUES (1, 0), (2, 0);
INSERT INTO b VALUES (1, 10);
UPDATE a INNER JOIN b ON a.id = b.id SET a.n = b.n;
DELETE a FROM a INNER JOIN b ON a.id = b.id;
```

Two-table `INNER JOIN` DML updates or deletes rows in the named target table only (`SET` may read columns from the joined table). Unknown alias/column errors; plain single-table `UPDATE`/`DELETE` are unchanged. Target tables need a single-column primary key. Not `DELETE t1, t2 FROM`, `UPDATE … FROM`, or outer-join DML. mysql-diff suite `multi_table_dml`.

```bash
cargo test -p rusql-executor multi_update
cargo test -p rusql-executor multi_delete
cargo test -p rusql-server multi_table_dml
```

### CHECK constraints (M147)

```sql
CREATE TABLE chk (id INT PRIMARY KEY, n INT CHECK (n > 0));
INSERT INTO chk (id, n) VALUES (1, 3);
-- INSERT with n = 0 or UPDATE setting n = 0 → errno 3819 (i18n)
SHOW CREATE TABLE chk;
```

Column-level `CHECK (expr)` and table-level `CONSTRAINT name CHECK (expr)` persist in catalog/WAL. Checks run on `INSERT` and `UPDATE` only (not on `SELECT`). `SHOW CREATE TABLE` includes `CHECK` clauses. `information_schema.TABLE_CONSTRAINTS` does not yet list CHECK rows. Not `CHECK NOT ENFORCED` or `ALTER TABLE … ADD CHECK`. mysql-diff suite `check_constraint`.

```bash
cargo test -p rusql-executor check_constraint
cargo test -p rusql-sql check_constraint
cargo test -p rusql-server check_constraint
```

### ENUM / SET types (M148)

```sql
CREATE TABLE es (id INT PRIMARY KEY, e ENUM('a','b'), s SET('a','b','c'));
INSERT INTO es (id, e, s) VALUES (1, 'a', 'b,a');
SELECT e, s FROM es;
-- INSERT e = 'c' with default @@sql_mode (STRICT_TRANS_TABLES) → errno 1265 (i18n)
SHOW CREATE TABLE es;
```

`ENUM` and `SET` store canonical member strings (not numeric index storage). `SET` lists are sorted in declaration order (`'b,a'` → `'a,b'`). With strict `sql_mode`, invalid members error; without `STRICT_TRANS_TABLES` / `STRICT_ALL_TABLES`, invalid `ENUM` becomes `''` and unknown `SET` members are dropped. Not numeric ENUM literals, `FIND_IN_SET`, or full `sql_mode` coercion matrix. mysql-diff suite `enum_set_types`.

```bash
cargo test -p rusql-executor enum_type
cargo test -p rusql-executor set_type
cargo test -p rusql-server enum_set_types
```

### DEFAULT expressions (M149)

```sql
CREATE TABLE def_t (id INT PRIMARY KEY, n INT DEFAULT (1+2), ts DATETIME DEFAULT CURRENT_TIMESTAMP);
INSERT INTO def_t (id) VALUES (1);
SELECT id, n FROM def_t;
UPDATE def_t SET n = DEFAULT WHERE id = 1;
SHOW CREATE TABLE def_t;
```

Column defaults persist in catalog/WAL. Omitting a column on `INSERT` (or supplying `DEFAULT` in the value list) evaluates literal or parenthesized expression defaults. `UPDATE … SET col = DEFAULT` applies the catalog default for that column. Invalid default expressions fail at `CREATE TABLE`. `SHOW CREATE TABLE` and `DESCRIBE` include default clauses. Not `ALTER TABLE … SET DEFAULT` or defaults on VIRTUAL generated columns. mysql-diff suite `default_expr`.

```bash
cargo test -p rusql-executor default_expr
cargo test -p rusql-sql default_expr
cargo test -p rusql-server default_expr
```

### Invisible columns / indexes (M150)

```sql
CREATE TABLE inv (id INT PRIMARY KEY, n INT INVISIBLE);
INSERT INTO inv (id, n) VALUES (1, 7);
SELECT * FROM inv;
SELECT n FROM inv;
SHOW CREATE TABLE inv;
CREATE INDEX idx_n ON inv (n) INVISIBLE;
```

`INVISIBLE` on columns persists in catalog/WAL (`serde(default)`). `SELECT *` omits invisible columns; explicit `SELECT col` still returns values. `INSERT` must supply invisible columns without a `DEFAULT` (errno 1364, i18n); omitted columns with a default use the default. `SHOW CREATE TABLE` includes `INVISIBLE`. `information_schema.COLUMNS` still lists invisible columns (MySQL behavior). `CREATE INDEX … INVISIBLE` stores `IndexMeta.invisible`; EXPLAIN and index scans skip invisible indexes. Not `ALTER TABLE … ALTER COLUMN … SET INVISIBLE`. mysql-diff suite `invisible_column`.

```bash
cargo test -p rusql-executor invisible_column
cargo test -p rusql-server invisible_column
```

### RANGE table partitioning (M152)

```sql
CREATE TABLE pt (id INT PRIMARY KEY)
  PARTITION BY RANGE (id) (
    PARTITION p0 VALUES LESS THAN (10),
    PARTITION p1 VALUES LESS THAN MAXVALUE
  );
INSERT INTO pt (id) VALUES (5), (15);
SELECT id FROM pt WHERE id = 5;
EXPLAIN SELECT * FROM pt WHERE id = 5;
```

`PARTITION BY RANGE` is stripped and validated in `rusql-sql` before AST parse (MySQL `(PARTITION … VALUES LESS THAN …)` is not in sqlparser). Rows live in per-partition heap buckets; `INSERT` picks the partition from the key; equality on the partition key scans one partition. EXPLAIN includes an `Extra` column with `partitions: p0` when pruning applies. HASH/LIST/KEY, subpartitions, and exchange are not supported. ADR: [adr-m152-range-partitioning.md](architecture/adr-m152-range-partitioning.md). mysql-diff suite `partition_range`.

```bash
cargo test -p rusql-storage partition_range
cargo test -p rusql-executor partition_range
cargo test -p rusql-server partition_range
```

### information_schema.COLUMNS extras (M156)

ORM migrators read `COLUMN_KEY`, `EXTRA`, and `COLUMN_DEFAULT` from `information_schema.COLUMNS`. rusql appends these three columns after the M12 subset (`TABLE_SCHEMA` … `COLUMN_COLLATION`):

```sql
SELECT COLUMN_NAME, COLUMN_KEY, EXTRA, COLUMN_DEFAULT
FROM information_schema.COLUMNS
WHERE TABLE_NAME = 'users';
```

`COLUMN_KEY` is `PRI`, `UNI`, or `MUL` when the column participates in a primary key, unique index, non-unique index, or foreign key. `EXTRA` includes `auto_increment` and `VIRTUAL GENERATED` when catalog metadata exists. Unset defaults are SQL NULL. Unknown `information_schema` **tables** return errno 1109; filtering `COLUMNS` to a schema with no tables returns empty rows. Not the full MySQL 8.0 `COLUMNS` column list. mysql-diff suite `information_schema_columns_extra`.

```bash
cargo test -p rusql-executor information_schema_columns
cargo test -p rusql-server columns_extra
```

### RENAME TABLE multi-pair (M155)

MySQL-style table renames in one statement (including the atomic swap idiom):

```sql
RENAME TABLE t1 TO t1_old, t2 TO t1;
ALTER TABLE t1 RENAME TO t1_new;
```

Multiple `old TO new` pairs apply atomically: validation runs before any rename, so an error leaves all names unchanged. A target name may already exist only when that name is also renamed away in the same statement (swap). Unknown source table: errno 1146. Target already exists (and not part of the rename set): errno 1050. `information_schema` objects cannot be renamed. Not view rename or cross-database rename beyond existing `db.table` resolution. mysql-diff suite `rename_table_multi`.

```bash
cargo test -p rusql-storage rename_table
cargo test -p rusql-executor rename_table
cargo test -p rusql-server rename_table_multi_pair
```

### CREATE TABLE LIKE / AS SELECT (M154)

ETL and dump-style table creation:

```sql
CREATE TABLE t2 LIKE t1;
CREATE TABLE t3 AS SELECT id, n FROM t1;
CREATE TABLE IF NOT EXISTS t2 LIKE t1;
```

`LIKE` copies column metadata (PRIMARY KEY, defaults, CHECK, VIRTUAL generated columns) into an empty table. FOREIGN KEY, RANGE partitioning, and secondary indexes are not copied. `AS SELECT` creates columns from the query projection (types inferred from result values) and inserts the selected rows. Unknown `LIKE` source returns errno 1146. `IF NOT EXISTS` skips creation when the target name already exists (no error). `LIKE` on views errors (not a BASE TABLE). Not tablespace clauses or `CREATE TABLE … AS SELECT *`. mysql-diff suite `create_table_like_ctas`.

```bash
cargo test -p rusql-executor create_table_like
cargo test -p rusql-executor create_table_as_select
cargo test -p rusql-server create_table_like_ctas
```

### ALTER TABLE index DDL (M153)

mysqldump-style index changes on existing tables:

```sql
ALTER TABLE t ADD INDEX idx_n (n);
ALTER TABLE t DROP INDEX idx_n;
DROP INDEX idx_n ON t;
ALTER TABLE t ADD UNIQUE (n);
```

`ADD INDEX` / `ADD UNIQUE` use the same catalog indexes as `CREATE INDEX` / `CREATE UNIQUE INDEX`. `ADD UNIQUE` enforces uniqueness on later `INSERT` / `UPDATE` (errno 1062, i18n). `DROP INDEX` removes secondary indexes; `DROP PRIMARY KEY` clears the catalog PK flag and drops the `PRIMARY` index. Dump forms `DROP INDEX … ON tbl` and `ALTER TABLE … DROP INDEX` are rewritten in `rusql-sql` to `ALTER TABLE … DROP CONSTRAINT` (sqlparser 0.53). WAL adds `drop_index` (backward compatible). Not `ALGORITHM`/`LOCK`, fulltext, or functional indexes in `ALTER ADD INDEX`. mysql-diff suite `alter_table_index`.

```bash
cargo test -p rusql-executor alter_index
cargo test -p rusql-sql alter_index
```

### Functional indexes (M151)

Functional indexes use `INDEX ((expr))` on `CREATE TABLE` or `CREATE INDEX idx ON t ((expr))`. MVP supports one expression per index: column names, integer literals, parentheses, and `+` `-` `*` `/`. Unknown functions error at DDL (i18n). `INSERT` maintains keys; `SELECT … WHERE expr = const` uses the index (`EXPLAIN` shows `type=ref` with the index name). Inline table indexes are stripped during parse and created immediately after the table in the same request. Not descending functional indexes, expression prefix/range scans, or multi-expression indexes. mysql-diff suite `functional_index`.

```bash
cargo test -p rusql-storage functional_index
cargo test -p rusql-planner functional_index
cargo test -p rusql-server functional_index
```

### VIRTUAL generated columns (M146)

```sql
CREATE TABLE gc (id INT PRIMARY KEY, n INT, g INT AS (n + 1) VIRTUAL);
INSERT INTO gc (id, n) VALUES (1, 4), (2, 10);
SELECT id, n, g FROM gc ORDER BY id;
SHOW CREATE TABLE gc;
```

VIRTUAL generated columns persist `AS (expr)` in catalog/WAL; values are computed on `SELECT`, not stored in heap rows. `SHOW CREATE TABLE` reconstructs `AS (expr) VIRTUAL`. Explicit `INSERT`/`UPDATE` of a generated column is errno 3105 (i18n). `INSERT` may omit generated columns. `STORED` / `PERSISTENT` generated columns error (i18n). Not full MySQL generation-expression builtins. mysql-diff suite `generated_column_virtual`.

```bash
cargo test -p rusql-executor generated_column
cargo test -p rusql-storage generated_column
cargo test -p rusql-server generated_column_virtual
```

### EXPLAIN FORMAT=JSON stub (M145)

```sql
CREATE TABLE t (id INT PRIMARY KEY, k INT);
CREATE INDEX idx_k ON t (k);
EXPLAIN FORMAT=JSON SELECT * FROM t WHERE id = 1;
EXPLAIN SELECT * FROM t WHERE id = 1;
```

`EXPLAIN FORMAT=JSON` returns one column named `EXPLAIN` with a JSON document. Documented stub shape (not full MySQL 8.0 optimizer output):

- Top-level `query_block` (required)
- `query_block.select_id`, `query_block.select_type`
- `query_block.table.table_name`, `query_block.table.access_type` (same values as M49 text `type` column)
- Optional `query_block.table.key`, `query_block.table.rows_examined_per_scan`

Plain text `EXPLAIN` is unchanged. `EXPLAIN ANALYZE` / `VERBOSE` / `QUERY PLAN` error. Not `cost_info`, nested joins in JSON, or `EXPLAIN FOR CONNECTION`. mysql-diff suite `explain_json` uses `compare_output: false`.

### ANALYZE TABLE histogram (M204)

`ANALYZE TABLE t` scans the table and stores a row count plus a small numeric histogram (at most eight buckets on up to four integer columns) on the catalog row. It returns `Table`, `Op`, `Msg_type`, `Msg_text` with `Msg_text = OK`.

```sql
ANALYZE TABLE t;
EXPLAIN SELECT * FROM t WHERE n BETWEEN 1 AND 50;
```

`EXPLAIN` of `column BETWEEN low AND high` uses that histogram when the column is indexed. If the overlapping buckets cover more than half the rows, the plan is `type=ALL` (a scan). A range outside the histogram stays `type=range` on the index. These buckets are a rusql subset. They are not MySQL's histogram encoding, and rusql does not write InnoDB `rec_per_key`.

```bash
cargo test -p rusql-planner histogram
cargo test -p rusql-executor analyze_table
```

### Hash join (M205)

A two-table `INNER JOIN` uses a hash join when `left_rows * right_rows` is worse than building a hash table and probing it (`left_rows + right_rows`, plus a small margin). `EXPLAIN` puts `Using hash join` in `Extra`. The result rows stay in nested-loop order: left-row order, and matching right rows in scan order. Smaller joins stay nested loop. `LEFT` / `RIGHT` / `FULL` joins stay nested loop. There is no grace-hash spill and no isolation change.

```bash
cargo test -p rusql-planner hash_join
cargo test -p rusql-executor hash_join
```

### Temporary tables (M206)

`CREATE TEMPORARY TABLE mem (id INT) ENGINE=MEMORY` is visible only on the connection that created it. `INSERT` and `SELECT` use that private table. A second connection does not see `mem`. After the client disconnects, the table is gone. `ENGINE=InnoDB` (or no `ENGINE` clause) is the usual default and `SHOW CREATE TABLE` prints `ENGINE=InnoDB`. `ENGINE=foo` is errno **1286**. `SHOW TABLE STATUS` puts the same engine name in the Engine column. rusql does not implement MyISAM and does not write an `.ibd` file. A temporary table created inside an open transaction is not part of this slice; use autocommit.

```bash
cargo test -p rusql-executor temp_engine
cargo test -p rusql-server temp_engine
```

```bash
cargo test -p rusql-executor explain_json
cargo test -p rusql-server explain_json
```

### Multi-table UPDATE / DELETE (M144)

```sql
CREATE TABLE a (id INT PRIMARY KEY, n INT);
CREATE TABLE b (id INT PRIMARY KEY, n INT);
INSERT INTO a VALUES (1, 0), (2, 0);
INSERT INTO b VALUES (1, 10);
UPDATE a INNER JOIN b ON a.id = b.id SET a.n = b.n;
DELETE a FROM a INNER JOIN b ON a.id = b.id;
```

Two-table `INNER JOIN` DML updates or deletes rows in the named target table only (`SET` may read columns from the joined table). Unknown alias/column errors; plain single-table `UPDATE`/`DELETE` are unchanged. Target tables need a single-column primary key. Not `DELETE t1, t2 FROM`, `UPDATE … FROM`, or outer-join DML. mysql-diff suite `multi_table_dml`.

```bash
cargo test -p rusql-executor multi_update
cargo test -p rusql-executor multi_delete
cargo test -p rusql-server multi_table_dml
```

### INSERT … SET (M143)

```sql
CREATE TABLE t (id INT PRIMARY KEY, n INT);
INSERT INTO t SET id=1, n=2;
SELECT id, n FROM t;
```

`INSERT INTO t SET col=expr, …` is equivalent to `INSERT INTO t (col, …) VALUES (expr, …)` for one row. Unknown column errors match column-list `INSERT` (message contains `Unknown column`; duplicate PRIMARY KEY is errno 1062). `INSERT IGNORE … SET` skips PK conflicts like `INSERT IGNORE … VALUES`. M68 `INSERT … SELECT`, `ON DUPLICATE KEY UPDATE`, and M111 `REPLACE INTO` are unchanged. Not multi-table INSERT. mysql-diff suite `insert_set`.

```bash
cargo test -p rusql-sql insert_set
cargo test -p rusql-executor insert_set
cargo test -p rusql-server insert_set
```

### SUBSTRING / ROUND / DATE_ADD (M113)

```sql
SELECT SUBSTRING('abc', 1, 2);
SELECT SUBSTR('abc', 1, 2);
SELECT ROUND(1.4);
SELECT ROUND(1.5);
SELECT DATE_ADD('2026-01-01', INTERVAL 1 DAY);
```

`SUBSTRING`/`SUBSTR` is MySQL 1-based (`SUBSTRING('abc', 1, 2)` → `ab`). `SUBSTRING(s, pos)` runs to the end of the string; a negative `pos` counts from the end. `ROUND(x)` and `ROUND(x, d)` use **half away from zero** (so `ROUND(1.5)` is `2`, not banker's `2`/`0` even-rule); values are parsed as `f64`. `DATE_ADD`/`ADDDATE` accept `INTERVAL n {SECOND|MINUTE|HOUR|DAY|WEEK|MONTH|YEAR}`. Date-only input plus `DAY`/`WEEK`/`MONTH`/`YEAR` returns `YYYY-MM-DD` (so `DATE_ADD('2026-01-01', INTERVAL 1 DAY)` is `2026-01-02`); otherwise the result is `YYYY-MM-DD HH:MM:SS`. `MONTH`/`YEAR` reuse the M105 30/365-day approximation, not calendar months. `TRIM` / `REPLACE` / `SUBSTRING_INDEX` are M141. `JSON_EXTRACT` is M115. `JSON_UNQUOTE` / `->` / `->>` are M133. `JSON_OBJECT` / `JSON_ARRAY` / `JSON_SET` are M134. `UUID()` is M116. `LAST_INSERT_ID(expr)` is M117. `GET_LOCK` is M118.

```bash
cargo test -p rusql-executor substring
cargo test -p rusql-executor round
cargo test -p rusql-executor date_add
cargo test -p rusql-server substring
```

### DATE_SUB / DATEDIFF / DATE_FORMAT (M140)

```sql
SELECT DATE_SUB('2026-01-02', INTERVAL 1 DAY);
SELECT SUBDATE('2026-01-02', INTERVAL 1 DAY);
SELECT DATEDIFF('2026-01-02', '2026-01-01');
SELECT DATE_FORMAT('2026-01-02', '%Y-%m-%d');
SELECT DATE_FORMAT('2026-01-02 03:04:05', '%Y-%m-%d %H:%i:%s');
```

`DATE_SUB`/`SUBDATE` mirror M113 `DATE_ADD`/`ADDDATE` (same INTERVAL units, date-only vs datetime output, and MONTH/YEAR 30/365-day approximation). `DATEDIFF(expr1, expr2)` returns `expr1 − expr2` in whole days using the date portion only (time is ignored). `DATE_FORMAT` supports **`%Y`**, **`%m`**, **`%d`**, **`%H`**, **`%i`**, **`%s`**, and **`%%`**; any other `%` specifier is an error. `STR_TO_DATE('2007-10-09','%Y-%m-%d')` returns `2007-10-09`. `FORMAT(11.67,1,'sk_SK')` returns `11,7`. `SELECT NO_SUCH_FUNC(1)` returns errno 1305. Not `TIMESTAMPDIFF` or the full MySQL format vocabulary.

```bash
cargo test -p rusql-executor date_sub
cargo test -p rusql-executor datediff
cargo test -p rusql-executor date_format
cargo test -p rusql-server date_pack
node scripts/mysql-diff.mjs --suite date_pack   # Docker MySQL 8.0
```

### TRIM / REPLACE / SUBSTRING_INDEX (M141)

```sql
SELECT TRIM('  a  ');
SELECT TRIM(LEADING 'x' FROM 'xxa');
SELECT LTRIM('  a');
SELECT RTRIM('a  ');
SELECT REPLACE('abc', 'b', 'x');
SELECT SUBSTRING_INDEX('a.b.c', '.', 2);
SELECT SUBSTRING_INDEX('a.b.c', '.', -2);
```

`TRIM` with one argument removes leading and trailing whitespace (Unicode whitespace in rusql's portable subset). `TRIM([BOTH | LEADING | TRAILING] remstr FROM str)` removes any character present in `remstr` from the requested side(s). `LTRIM` / `RTRIM` trim whitespace only (optional second argument trims a custom character set like MySQL). `REPLACE(str, from, to)` replaces every occurrence of `from`; an empty `from` returns `str` unchanged. `SUBSTRING_INDEX(str, delim, count)` joins the first `count` segments split by `delim` (or the last `|count|` segments when `count` is negative). `count` 0 or an empty delimiter returns an empty string. Not `REGEXP` / `RLIKE` or the SQL `INSERT(str, pos, len, new)` function.

```bash
cargo test -p rusql-executor trim
cargo test -p rusql-executor replace_fn
cargo test -p rusql-executor substring_index
cargo test -p rusql-server string_pack
node scripts/mysql-diff.mjs --suite string_pack   # Docker MySQL 8.0
```

### GREATEST / LEAST (M142)

```sql
SELECT GREATEST(1, 3, 2);
SELECT LEAST(1, 3, 2);
SELECT GREATEST(1, NULL);
SELECT GREATEST('10', 2);
```

`GREATEST` and `LEAST` take two or more expressions and return the largest or smallest value. If any argument is SQL NULL, the result is NULL (default `sql_mode`; not `HIGH_NOT_PRECEDENCE` / `IGNORE` NULL variants). Fewer than two arguments is errno 1582. When all arguments are numeric literals, comparison is numeric. When a quoted string literal is mixed with a numeric literal, arguments are compared as strings (MySQL 8.0). Pure string-literal lists also compare as strings. Not window functions or aggregate `MIN`/`MAX`.

```bash
cargo test -p rusql-executor greatest_least
cargo test -p rusql-server greatest_least
node scripts/mysql-diff.mjs --suite greatest_least   # Docker MySQL 8.0
```

### CREATE DATABASE CHARACTER SET (M114)

```sql
CREATE DATABASE gap_cs CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
CREATE DATABASE gap_cs2 CHARSET utf8mb4 COLLATE utf8mb4_0900_ai_ci;
CREATE DATABASE gap_def DEFAULT CHARACTER SET utf8mb4;
SHOW CREATE DATABASE gap_cs;
SELECT SCHEMA_NAME, DEFAULT_CHARACTER_SET_NAME, DEFAULT_COLLATION_NAME
  FROM information_schema.SCHEMATA;
```

`CREATE DATABASE … CHARACTER SET … COLLATE …` persists per-schema charset/collation. `CHARSET` is a synonym; `DEFAULT` before either clause is optional. Omitting the clauses keeps rusql defaults (`utf8mb4` / `utf8mb4_unicode_ci`). Supported collations are `utf8mb4_unicode_ci` and `utf8mb4_0900_ai_ci`. Unknown charset is errno 1115; unknown collation is errno 1273. `SHOW CREATE DATABASE` / `SHOW CREATE SCHEMA` use the catalog (M91 columns unchanged). `information_schema.SCHEMATA` also has `CATALOG_NAME`, which is `def` for every schema. `SQL_PATH` and `DEFAULT_ENCRYPTION` are still unknown columns. This is not `ALTER DATABASE … CHARACTER SET` and not every MySQL charset.

```bash
cargo test -p rusql-sql create_database
cargo test -p rusql-storage create_database
cargo test -p rusql-executor create_database
cargo test -p rusql-server create_database
```

### JSON_EXTRACT (M115)

```sql
SELECT JSON_EXTRACT('{"a":1}', '$.a');
SELECT JSON_EXTRACT('{"a":1}', '$.nope');
SELECT JSON_EXTRACT('{"a":{"b":2}}', '$.a.b');
```

`JSON_EXTRACT(json, path)` supports `$.key` and nested `$.a.b`. `SELECT JSON_EXTRACT('{"a":1}', '$.a')` returns MySQL 8.0's unquoted `1` (JSON number, not a quoted string). A missing path is SQL NULL (empty cell), not an error. Invalid JSON is errno 3141 (`ER_INVALID_JSON_TEXT`) with an i18n message. JSON/TEXT cells in a row can be extracted the same way. `->` / `->>` and `JSON_UNQUOTE` are M133. Constructors and `JSON_SET` are M134. This is not `JSON_TABLE` or full JSONPath. M113 builtins are unchanged.

```bash
cargo test -p rusql-executor json_extract
cargo test -p rusql-server json_extract
```

### JSON_UNQUOTE / -> / ->> (M133)

```sql
SELECT JSON_UNQUOTE(JSON_EXTRACT('{"a":"x"}', '$.a'));
SELECT col->'$.a', col->>'$.a' FROM t;
```

`JSON_UNQUOTE(json)` unquotes a JSON string: `SELECT JSON_UNQUOTE(JSON_EXTRACT('{"a":"x"}', '$.a'))` returns `x`. Non-quoted text is returned as-is. `col->'$.a'` is `JSON_EXTRACT(col, '$.a')` (JSON strings stay quoted). `col->>'$.a'` is `JSON_UNQUOTE(JSON_EXTRACT(col, '$.a'))`. Paths are the M115 `$.key` / `$.a.b` subset. Missing path is SQL NULL. Invalid JSON is errno 3141 (i18n). M115 `JSON_EXTRACT` is unchanged. Constructors and `JSON_SET` are M134. Not `JSON_TABLE` or full JSONPath.

```bash
cargo test -p rusql-sql json_unquote
cargo test -p rusql-executor json_unquote
cargo test -p rusql-server json_unquote
```

### JSON_OBJECT / JSON_ARRAY / JSON_SET (M134)

```sql
SELECT JSON_OBJECT('a', 1, 'b', 'x');
SELECT JSON_ARRAY(1, 'x');
SELECT JSON_SET('{"a":1}', '$.b', 2);
SELECT JSON_SET('{"a":1}', '$.a', 2);
SELECT JSON_SET('{}', '$.a', 1);
```

`JSON_OBJECT` / `JSON_ARRAY` construct JSON documents. `SELECT JSON_OBJECT('a', 1, 'b', 'x')` returns MySQL-shaped `{"a": 1, "b": "x"}`. `SELECT JSON_ARRAY(1, 'x')` returns `[1, "x"]`. `JSON_SET(doc, path, val)` adds a missing last-component key when the parent object exists (`JSON_SET('{}', '$.a', 1)` → `{"a": 1}`) or replaces an existing one. Nested paths whose parent is missing are a no-op like MySQL 8.0 (`JSON_SET('{}', '$.a.b', 1)` → `{}`). Paths are the M115 `$.key` / `$.a.b` subset. Odd-length `JSON_OBJECT` args and incomplete `JSON_SET` pairs are errno 1582. NULL object keys are errno 3158. Invalid JSON documents are errno 3141 (i18n). Not `JSON_REPLACE` / `JSON_REMOVE` / `JSON_TABLE` or full JSONPath.

```bash
cargo test -p rusql-executor json_object
cargo test -p rusql-server json_set
```

### UUID (M116)

```sql
SELECT UUID();
```

`SELECT UUID()` returns one 36-character hyphenated hex cell (`8-4-4-4-12`). Two calls on the same connection are not equal. Extra arguments error (i18n). rusql generates RFC 4122 **version 4** (random) identifiers; MySQL 8.0 `UUID()` is time-based version 1, so the hex text will not match Docker MySQL (`mysql-diff` suite `uuid` uses `compare_output: false`). `UUID_TO_BIN`, `BIN_TO_UUID`, `UUID_SHORT`, and `SYS_GUID` are not implemented. M115 `JSON_EXTRACT` and M113 builtins are unchanged.

```bash
cargo test -p rusql-executor uuid
cargo test -p rusql-server uuid
```

### GET_LOCK / RELEASE_LOCK (M118)

```sql
SELECT GET_LOCK('gap_lock', 0);
SELECT GET_LOCK('gap_lock', 0);
SELECT RELEASE_LOCK('gap_lock');
```

`GET_LOCK(name, timeout)` is a process-wide advisory lock named by `name`. Timeout `0` is non-blocking: `1` if this connection acquired (or already holds) the name, `0` if another connection holds it. `timeout > 0` waits up to that many whole seconds (negative timeout waits until the name is free), then returns `1` if acquired or `0` on timeout. `RELEASE_LOCK(name)` returns `1` on the holder and frees the name (unblocking waiters), `0` if someone else holds it, and SQL NULL if the name is not locked. `IS_FREE_LOCK(name)` returns `1` when the name is free and `0` when held. `IS_USED_LOCK(name)` returns the holder's connection id or SQL NULL when free. Re-`GET_LOCK` of a name this session already holds returns `1`. Disconnect, `COM_RESET_CONNECTION`, and `COM_CHANGE_USER` release that session's locks. A NULL or empty name is errno 3057. Names longer than 64 bytes are errno 1470. This is not InnoDB row locks / `FOR UPDATE` wait (M157). M117 `LAST_INSERT_ID(expr)`, M116 `UUID()`, and M115 `JSON_EXTRACT` are unchanged.

```bash
cargo test -p rusql-executor get_lock
cargo test -p rusql-server get_lock
```

### CONNECTION_ID / ROW_COUNT (M76)

```sql
SELECT CONNECTION_ID();
INSERT INTO t (id, name) VALUES (1, 'alice');
SELECT ROW_COUNT();
SELECT id FROM t;
SELECT ROW_COUNT();
```

`CONNECTION_ID()` is the handshake thread id for this session (same as `SHOW PROCESSLIST` `Id`). `ROW_COUNT()` is the affected-row count of the last `INSERT`/`UPDATE`/`DELETE` on this connection; after a `SELECT` (or any result-set statement) it is `-1`. Values are not shared across connections; `COM_RESET_CONNECTION` / `COM_CHANGE_USER` reset `ROW_COUNT()` to `-1`. `FOUND_ROWS()` / `SQL_CALC_FOUND_ROWS` are M78.

```bash
cargo test -p rusql-executor connection_id
cargo test -p rusql-executor row_count
cargo test -p rusql-server connection_id
cargo test -p rusql-server row_count
```

### Session variables (M77 / M79 / M80 / M81 / M82 / M83 / M84)

```sql
SELECT @@version, @@version_comment;
SELECT @@autocommit, @@session.autocommit;
SELECT @@character_set_client, @@character_set_connection, @@character_set_results, @@character_set_server;
SELECT @@collation_connection, @@sql_mode;
SELECT @@auto_increment_increment, @@session.auto_increment_increment;
SELECT @@time_zone, @@system_time_zone;
SELECT @@transaction_isolation, @@tx_isolation;
SELECT @@max_allowed_packet, @@license;
SHOW VARIABLES;
SHOW SESSION VARIABLES;
SHOW GLOBAL VARIABLES;
SHOW VARIABLES LIKE 'auto_increment%';
SET @@autocommit = 0;
SELECT @@autocommit, @@session.autocommit;
SET SESSION autocommit = 1;
SET @@session.autocommit = 1;
SET NAMES utf8mb4;
SET NAMES utf8mb4 COLLATE utf8mb4_unicode_ci;
SET CHARACTER SET utf8mb4;
SET CHARSET utf8mb4;
SET @foo = 1;
SELECT @foo;
SELECT @foo := 1;
SELECT @foo;
SET TRANSACTION ISOLATION LEVEL READ COMMITTED;
SELECT @@transaction_isolation, @@tx_isolation;
SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ;
SELECT @@transaction_isolation;
```

Documented stub set for client/ORM probes. `@@version` matches `VERSION()` (`8.0.33-rusql`). Default `@@autocommit` is `1`. Charset variables return `utf8mb4`. `@@collation_connection` is `utf8mb4_0900_ai_ci`. `@@sql_mode` is a MySQL 8.0-like mode string. `ONLY_FULL_GROUP_BY` returns errno 1055 when a select column is not grouped. `NO_ZERO_DATE` returns errno 1292 for a zero `DATE`. `HIGH_NOT_PRECEDENCE` parses `NOT a BETWEEN` as `(NOT a) BETWEEN`. `SET sql_mode=default` restores that default string. Connector handshake stubs: `@@auto_increment_increment` is `1`; `@@time_zone` is `SYSTEM`; `@@system_time_zone` is `UTC` (not the host TZ); `@@transaction_isolation` / `@@tx_isolation` is `REPEATABLE-READ`; `@@max_allowed_packet` is `67108864`; `@@license` is `GPL`; `@@event_scheduler` is `ON` (read-only). `@@gtid_executed` (M176) is the persisted executed GTID set from `{data_dir}/gtid.json` (MySQL-shaped `uuid:interval` text; empty string on a fresh server; GLOBAL-only / read-only — `@@session.gtid_executed` is errno 1238). `@@session.var` equals `@@var` for other stubs in this set (`@@global.gtid_executed` matches bare `@@gtid_executed`). Unknown names return errno 1193. `SHOW VARIABLES` / `SHOW SESSION VARIABLES` list the stub catalog (`Variable_name`, `Value`) including per-connection `SET` overlays; `SHOW GLOBAL VARIABLES` stays at documented defaults (except `gtid_executed`, which is engine-backed). `LIKE` filters that set; a non-matching pattern returns zero rows. This is not the full MySQL 8.0 catalog.

`SET @@var`, `SET @@session.var`, `SET SESSION var`, and `SET var` persist in memory on that connection (not WAL). Setting `transaction_isolation` also updates `tx_isolation` (and vice versa). `COM_RESET_CONNECTION` and `COM_CHANGE_USER` restore documented defaults. `SET GLOBAL` is rejected (errno 1229). Read-only stubs `version`, `version_comment`, `license`, `system_time_zone`, `event_scheduler`, and `gtid_executed` reject SET (errno 1238). Autocommit DML engine behavior is unchanged (still autocommit-on).

`SET NAMES charset [COLLATE collation]` overlays `@@character_set_client` / `connection` / `results` (packet encoding is unchanged). `utf8mb4` without `COLLATE` sets `@@collation_connection` to `utf8mb4_0900_ai_ci`. `SET NAMES DEFAULT` restores those stubs. `SET CHARACTER SET charset` and `SET CHARSET charset` are aliases of `SET NAMES` for this overlay. `SET @foo = expr` then `SELECT @foo` returns the value on that connection; `SELECT @foo := expr` assigns and returns the value. Unset user variables are an empty cell (NULL).

`SET TRANSACTION ISOLATION LEVEL …` and `SET SESSION TRANSACTION ISOLATION LEVEL …` overlay `@@transaction_isolation` / `@@tx_isolation` with hyphenated names (`READ-COMMITTED`, `REPEATABLE-READ`, `SERIALIZABLE`, `READ-UNCOMMITTED`). rusql treats both forms as the same in-memory session overlay (not MySQL next-transaction-only scope). Explicit transactions (`BEGIN` … `COMMIT`) use **REPEATABLE READ** snapshot isolation by default; with **READ COMMITTED**, each statement sees rows committed by other connections since the previous statement in the same transaction. `READ UNCOMMITTED` still maps to snapshot semantics (no dirty reads). **SERIALIZABLE** (M159) keeps the RR snapshot and treats plain `SELECT` on base tables as **`FOR UPDATE`** on returned rows (row locks on returned rows; PK **range** scans also take gap locks — M161). `SET GLOBAL TRANSACTION` is rejected (errno 1229). `SET TRANSACTION READ ONLY` / `READ WRITE` is a no-op.

```bash
cargo test -p rusql-storage read_committed
cargo test -p rusql-server read_committed
```

```bash
cargo test -p rusql-executor session_var
cargo test -p rusql-executor set_session_var
cargo test -p rusql-executor set_names
cargo test -p rusql-executor set_charset
cargo test -p rusql-executor user_var
cargo test -p rusql-executor show_variables
cargo test -p rusql-executor set_transaction
cargo test -p rusql-server session_var
cargo test -p rusql-server set_session_var
cargo test -p rusql-server set_names
cargo test -p rusql-server set_charset
cargo test -p rusql-server user_var
cargo test -p rusql-server show_variables
cargo test -p rusql-server set_transaction
```

### SELECT … FOR UPDATE (M85 / M157)

```sql
BEGIN;
SELECT id FROM t WHERE id = 1 FOR UPDATE;
-- another connection: UPDATE t SET name = 'x' WHERE id = 1;  -- waits until COMMIT or timeout
COMMIT;
```

M85 syntax is accepted (`FOR SHARE`, `LOCK IN SHARE MODE`, `FOR UPDATE NOWAIT`, `FOR UPDATE SKIP LOCKED`). On tables with a **single-column PRIMARY KEY**, `SELECT … FOR UPDATE` takes exclusive row locks on returned rows until `COMMIT`/`ROLLBACK` (or end of statement in autocommit). Under **REPEATABLE READ** or **SERIALIZABLE**, a **PK range** predicate (`WHERE id BETWEEN …`, or `id >= … AND id <= …`) also takes a **gap lock** on that interval (M161): another connection’s `INSERT` with a primary key in the range blocks until the holder finishes or `innodb_lock_wait_timeout` (default 50; `SET SESSION innodb_lock_wait_timeout = N`) returns errno **1205** (i18n). **READ COMMITTED** does not take gap locks. A second connection’s `UPDATE` (or another `FOR UPDATE`) on the same row blocks like M157. When two transactions wait on each other (including gap waits), rusql detects a deadlock (M160): the younger connection (higher connection id in the cycle) gets errno **1213** (i18n) and its transaction is rolled back; the other proceeds. Under **SERIALIZABLE** (M159), plain `SELECT` on such tables acquires row locks on scanned rows (implicit `FOR UPDATE`); PK range scans get gap locks too. `FOR SHARE` does not row-lock yet; `NOWAIT` / `SKIP LOCKED` do not skip or fail-fast (M157 scope). Engine isolation: M158 — default RR snapshot; `READ COMMITTED` per statement; M159 — SERIALIZABLE implicit read locks. Advisory `GET_LOCK` is M118.

```bash
cargo test -p rusql-storage gap_lock
cargo test -p rusql-server gap_lock
```

```bash
cargo test -p rusql-storage deadlock
cargo test -p rusql-server deadlock
```

```bash
cargo test -p rusql-storage serializable
cargo test -p rusql-server serializable
```

```bash
cargo test -p rusql-executor for_update
cargo test -p rusql-storage for_update_wait
cargo test -p rusql-server for_update_wait
```

### SHOW TABLE STATUS (M87)

```sql
SHOW TABLE STATUS;
SHOW TABLE STATUS LIKE 't%';
SHOW TABLE STATUS LIKE 'no_such%';
SHOW TABLE STATUS FROM rusql;
```

One row per table in the current database (same `Name` set as `SHOW TABLES`) with MySQL-shaped columns: `Name`, `Engine`, `Version`, `Row_format`, `Rows`, `Avg_row_length`, `Data_length`, `Max_data_length`, `Index_length`, `Data_free`, `Auto_increment`, `Create_time`, `Update_time`, `Check_time`, `Collation`, `Checksum`, `Create_options`, `Comment`. `Engine` is the documented stub `InnoDB`; `Version` is `10`; `Row_format` is `Dynamic`; `Rows` is the heap row count; `Auto_increment` follows the table counter when present; `Collation` is `utf8mb4_unicode_ci`. Other numeric/time/comment cells are `0` or empty (not InnoDB tablespace stats). `LIKE` filters on `Name`; a non-matching pattern returns zero rows. Optional `FROM`/`IN` lists another existing database. `SHOW STATUS` from M86 is unchanged. `WHERE` filtering is not implemented. `SHOW ENGINE INNODB STATUS` is the M193 transaction/lock snapshot.

```bash
cargo test -p rusql-sql table_status
cargo test -p rusql-executor table_status
cargo test -p rusql-server table_status
```

### SHOW ENGINES (M88)

```sql
SHOW ENGINES;
SHOW STORAGE ENGINES;
```

Documented stub catalog for client/GUI probes (`Engine`, `Support`, `Comment`, `Transactions`, `XA`, `Savepoints`): `InnoDB` (`DEFAULT`, matching M87 `SHOW TABLE STATUS`), `MEMORY`, `MyISAM`, and `PERFORMANCE_SCHEMA` (`YES`). Comments and YES/NO flags are constants; rusql does not switch engines. This is not the full MySQL 8.0 plugin list. `SHOW TABLE STATUS` from M87 and `SHOW STATUS` from M86 are unchanged. `ENGINE=` switching is not implemented. `SHOW ENGINE INNODB STATUS` is the M193 transaction/lock snapshot (not buffer-pool or mutex stats).

```bash
cargo test -p rusql-sql show_engines
cargo test -p rusql-executor show_engines
cargo test -p rusql-server show_engines
```

### SHOW ENGINE INNODB STATUS (M193)

```sql
BEGIN;
SELECT id FROM t WHERE id = 1 FOR UPDATE;
SHOW ENGINE INNODB STATUS;
COMMIT;
```

One row with MySQL-shaped columns `Type`, `Name`, and `Status`. `Type` is `InnoDB` (a compatibility name, not Oracle InnoDB). `Name` is empty. `Status` starts with `INNODB MONITOR OUTPUT`, then a `TRANSACTIONS` section and a `LOCKS` section. An open `BEGIN` (or a `SAVEPOINT` that opens a transaction) adds `---TRANSACTION {id}, ACTIVE` and `MySQL thread id {connection_id}`. A row lock held by that transaction is `RECORD LOCK`; a gap lock is `GAP LOCK`. `COMMIT`, `ROLLBACK`, reset, and disconnect remove that connection. With no explicit transaction the two sections are empty under the header. There is no buffer-pool section and no mutex counters. Unknown engine names (including `SHOW ENGINE MUSQL STATUS`) are errno 1286 (`ER_UNKNOWN_STORAGE_ENGINE`). `SHOW ENGINE … MUTEX` and `SHOW ENGINE PERFORMANCE_SCHEMA STATUS` are not implemented. `SHOW ENGINES` from M88 is unchanged. `information_schema.INNODB_TRX` and `INNODB_LOCKS` are the next section. ADR: [adr-m193-innodb-status.md](architecture/adr-m193-innodb-status.md).

```bash
cargo test -p rusql-sql engine_innodb
cargo test -p rusql-executor innodb_status_live
cargo test -p rusql-server show_engine_innodb_status
```

### `information_schema.INNODB_*` (M194)

```sql
BEGIN;
SELECT id FROM t WHERE id = 1 FOR UPDATE;
SELECT TRX_ID, TRX_STATE, TRX_MYSQL_THREAD_ID FROM information_schema.INNODB_TRX;
SELECT LOCK_ID, LOCK_MODE, LOCK_DATA FROM information_schema.INNODB_LOCKS;
COMMIT;
```

Two virtual tables. `SELECT` and `SELECT *` return zero or more rows. They are not errno **1146**. Nothing is written to the catalog or the WAL. Letter case does not matter (`information_schema.innodb_trx` is the same table).

| Table | Rows | Columns (`SELECT *` order) |
|-------|------|------------------------------|
| `INNODB_TRX` | One row per explicit transaction (`BEGIN`, or a `SAVEPOINT` that opens one). `COMMIT`, `ROLLBACK`, reset, and disconnect remove it. Autocommit statements are not left in the list. | `TRX_ID`, `TRX_STATE`, `TRX_STARTED`, `TRX_REQUESTED_LOCK_ID`, `TRX_WAIT_STARTED`, `TRX_MYSQL_THREAD_ID`, `TRX_QUERY`, `TRX_ROWS_LOCKED`, `TRX_ROWS_MODIFIED`, `TRX_ISOLATION_LEVEL` |
| `INNODB_LOCKS` | One row per row or gap lock those transactions hold. | `LOCK_ID`, `LOCK_TRX_ID`, `LOCK_MODE`, `LOCK_TYPE`, `LOCK_TABLE`, `LOCK_INDEX`, `LOCK_SPACE`, `LOCK_PAGE`, `LOCK_REC`, `LOCK_DATA` |

`TRX_ID` is the same decimal as `---TRANSACTION {id}` in `SHOW ENGINE INNODB STATUS`. `TRX_STATE` is `RUNNING`. `TRX_MYSQL_THREAD_ID` is the connection id. `TRX_ROWS_LOCKED` counts record locks. `TRX_ROWS_MODIFIED` is `0`. `TRX_STARTED`, `TRX_REQUESTED_LOCK_ID`, `TRX_WAIT_STARTED`, `TRX_QUERY`, and `TRX_ISOLATION_LEVEL` are SQL NULL. `LOCK_ID` is `rusql:{trx_id}:{ordinal}` (not an InnoDB `trx:space:page:heap` id). `LOCK_MODE` is `X` or `X,GAP`. `LOCK_TYPE` is `RECORD`. `LOCK_DATA` is the primary key, or `{low}/{high}` for a gap (`-` when a bound is open). `LOCK_INDEX`, `LOCK_SPACE`, `LOCK_PAGE`, and `LOCK_REC` are SQL NULL.

Any other `INNODB_*` name is errno **1146**, including `INNODB_LOCK_WAITS`, `INNODB_SYS_TABLES`, `INNODB_SYS_*`, `INNODB_METRICS`, `INNODB_BUFFER_PAGE`, and `INNODB_TABLES`. A column outside the list, including `TRX_WEIGHT`, is errno **1054**. `root` may `SELECT`. Other accounts need `SELECT` on that table (errno **1142**). `INSERT` / `UPDATE` / `DELETE` are errno **1146**. MySQL 8.0 removed `INNODB_LOCKS`; rusql still answers it. This is not InnoDB tablespaces and does not complete MySQL 8.0 compatibility. ADR: [adr-m194-innodb-schema.md](architecture/adr-m194-innodb-schema.md).

```bash
cargo test -p rusql-executor innodb_trx
cargo test -p rusql-server innodb_trx
```

### SHOW BINARY LOGS (M122)

```sql
SHOW BINARY LOGS;
SHOW MASTER LOGS;
```

Lists known `{data_dir}/binlog/binlog.NNNNNN` files with MySQL-shaped columns `Log_name` and `File_size`. When the server has opened binlog (M56–M74) the current file is present (`binlog.000001` after open); `File_size` is the on-disk length. A missing binlog directory (in-memory / no files) is a documented empty list, not an unsupported-statement error and not MySQL errno 1381. `SHOW MASTER LOGS` is the MySQL synonym. This is not mysqlbinlog tool compatibility. `SHOW ENGINES` is unchanged.

```bash
cargo test -p rusql-sql binary_log
cargo test -p rusql-executor binary_log
cargo test -p rusql-server binary_log
```

### SHOW MASTER STATUS (M175) / @@gtid_executed (M176)

```sql
SHOW MASTER STATUS;
SHOW BINARY LOG STATUS;  -- MySQL 8.4+ synonym
SELECT @@gtid_executed;
SELECT @@global.gtid_executed;
SHOW GLOBAL VARIABLES LIKE 'gtid_executed';
```

Returns one row with MySQL column names `File`, `Position`, `Binlog_Do_DB`, `Binlog_Ignore_DB`, and `Executed_Gtid_Set`. `File` is the active `binlog.NNNNNN` name; `Position` is the end offset in that file (same as the in-memory binlog writer after the last complete event). Run `SHOW MASTER STATUS`, commit an `INSERT`, then run again — `Position` increases. `Executed_Gtid_Set` matches `@@gtid_executed` after commits that assign GTIDs (persisted in `{data_dir}/gtid.json` across restart). Filter columns `Binlog_Do_DB` / `Binlog_Ignore_DB` remain empty. A fresh server returns an empty `@@gtid_executed` string (not unsupported). `@@session.gtid_executed` is errno 1238 (GLOBAL-only, MySQL parity). No binlog directory yields an empty `SHOW MASTER STATUS` result set (documented), not errno 1381.

```bash
cargo test -p rusql-storage master_binlog_status
cargo test -p rusql-storage gtid_executed
cargo test -p rusql-executor show_master_status
cargo test -p rusql-executor gtid_executed
cargo test -p rusql-server show_master_status
cargo test -p rusql-server gtid_executed
```

### Promote a replica (M177)

Not Group Replication and not an automatic failover. Persisted in `{data_dir}/replica-role.json`. ADR: [adr-m177-replica-failover.md](architecture/adr-m177-replica-failover.md).

```sql
-- On the old primary first, so it stops accepting writes:
SET GLOBAL super_read_only = ON;

-- On the replica process (no SQL thread in this milestone):
SET GLOBAL read_only = OFF;
```

`SET GLOBAL read_only=OFF` clears both `read_only` and `super_read_only`. While `super_read_only` is ON, every account (including `root`) gets errno **1290**. While only `read_only` is ON, non-SUPER accounts get errno **1290** and `root` may still write. `SET read_only=…` without `GLOBAL` is errno **1229**. Restart does not promote or demote. Promoting this process does not change another data directory — fence the old primary yourself or you have two writable nodes. `STOP SLAVE` / `CHANGE MASTER` are M179. `@@gtid_executed` persistence is M176.

```bash
cargo test -p rusql-storage replica_promote
cargo test -p rusql-executor global_read_only_assignment
cargo test -p rusql-server replica_promote
```

### Semi-sync (M178)

rusql does not load `rpl_semi_sync_master` (plugin loader is M202) and does not wait for replica ACKs. A dump is semi-sync when the same session has `SET @rpl_semi_sync_slave = 1` (also `ON` / `true` / `yes`). That `COM_BINLOG_DUMP` returns errno **1524** (`ER_PLUGIN_IS_NOT_LOADED`) at once — follow and `BINLOG_DUMP_NON_BLOCK` alike — and does not stream events. A semi-sync ACK packet (magic `0xef`, 8-byte position, filename) on an ordinary dump is the same errno, not a silent consume. `SET @rpl_semi_sync_slave = 0`, or `COM_RESET_CONNECTION` after `1`, keeps the async `0x00` + event dump. `COMMIT` does not block on an ACK. Durability is still the async WAL. `SET GLOBAL rpl_semi_sync_master_enabled` stays an unknown system variable (errno 1193). No `mysql.plugin` row is invented.

```bash
cargo test -p rusql-protocol semisync
cargo test -p rusql-server semisync
```

### SHOW BINLOG EVENTS (M123)

```sql
SHOW BINLOG EVENTS;
SHOW BINLOG EVENTS LIMIT 1;
SHOW BINLOG EVENTS IN 'binlog.000001' FROM 4 LIMIT 1;
```

Lists real events from a known `{data_dir}/binlog/binlog.NNNNNN` file with MySQL-shaped columns `Log_name`, `Pos`, `Event_type`, `Server_id`, `End_log_pos`, and `Info`. Without `IN`, the first listed file is used (MySQL default). `LIMIT` / `LIMIT offset, count` cap the rows. With binlog enabled the first event is `Format_desc` from the file (not a fabricated row). Unknown event types use `Event_type` `Unknown` and an empty Info cell. A missing binlog directory is a documented empty list. An `IN` name that is not a known `binlog.NNNNNN` file is errno 1220. `SHOW BINARY LOGS` is unchanged. This is not mysqlbinlog tool compatibility.

```bash
cargo test -p rusql-sql binlog_events
cargo test -p rusql-storage binlog_events
cargo test -p rusql-executor binlog_events
cargo test -p rusql-server binlog_events
```

```bash
cargo test -p rusql-sql binary_log
cargo test -p rusql-executor binary_log
cargo test -p rusql-server binary_log
```

### SHOW CHARACTER SET (M89)

```sql
SHOW CHARACTER SET;
SHOW CHARSET;
SHOW CHARACTER SET LIKE 'utf8%';
SHOW CHARACTER SET LIKE 'no_such_charset%';
```

Documented stub catalog for client/GUI probes (`Charset`, `Description`, `Default collation`, `Maxlen`): `utf8mb4` (`Maxlen` `4`, `Default collation` `utf8mb4_unicode_ci`, matching M87 `SHOW TABLE STATUS` `Collation`). `LIKE` filters on `Charset`; a non-matching pattern returns zero rows. This is not the full MySQL 8.0 charset catalog and not wire encoding conversion. `SHOW COLLATION` from M59, `SHOW ENGINES` from M88, and `SET CHARACTER SET` from M83 are unchanged.

```bash
cargo test -p rusql-sql character_set
cargo test -p rusql-executor character_set
cargo test -p rusql-server character_set
```

### SHOW WARNINGS (M90)

```sql
SELECT 1;
SHOW WARNINGS;
SHOW ERRORS;
```

Documented empty diagnostic list for client/driver probes (`Level`, `Code`, `Message`). After a successful statement with no diagnostics the result is zero rows, not an unsupported-statement error. `SHOW ERRORS` is equivalent for this slice. This is not live truncation / sql_mode / note generation. `SHOW COUNT(*) WARNINGS`, `LIMIT`, and `WHERE` are not implemented. `SHOW CHARACTER SET` from M89 and `SHOW ENGINES` from M88 are unchanged.

```bash
cargo test -p rusql-sql warnings
cargo test -p rusql-executor warnings
cargo test -p rusql-server warnings
```

### SHOW CREATE DATABASE (M91)

```sql
SHOW CREATE DATABASE rusql;
SHOW CREATE SCHEMA rusql;
```

Documented DDL for client/GUI probes (`Database`, `Create Database`). The `Create Database` cell includes the schema's stored charset and collation (M114). Databases created without clauses, and `rusql`, use `utf8mb4` / `utf8mb4_unicode_ci`. `SHOW CREATE SCHEMA` is equivalent for this slice. Unknown databases return errno 1049. This is not `ALTER DATABASE … CHARACTER SET` and not a full mysqld dump. `SHOW CREATE TABLE` from M13 and `SHOW WARNINGS` from M90 are unchanged.

```bash
cargo test -p rusql-sql show_create_database
cargo test -p rusql-executor show_create_database
cargo test -p rusql-server show_create_database
```

### SHOW CREATE VIEW (M92)

```sql
CREATE VIEW v_ids AS SELECT id FROM users;
SHOW CREATE VIEW v_ids;
```

Reconstructed catalog DDL for client/GUI probes (`View`, `Create View`, `character_set_client`, `collation_connection`). The `Create View` cell is `CREATE VIEW … AS` plus the stored SELECT from M33; charset/collation cells are documented stubs (`utf8mb4` / `utf8mb4_unicode_ci`). Unknown views return errno 1146. This is not ALGORITHM / DEFINER / SQL SECURITY. `SHOW CREATE TABLE` from M13, `SHOW CREATE DATABASE` from M91, and `SHOW WARNINGS` from M90 are unchanged. `CREATE OR REPLACE VIEW` (M124) updates the stored SELECT that this reconstruction uses.

```bash
cargo test -p rusql-sql show_create_view
cargo test -p rusql-executor show_create_view
cargo test -p rusql-server show_create_view
```

### CREATE OR REPLACE VIEW (M124)

```sql
CREATE TABLE gap_v (id INT PRIMARY KEY, name VARCHAR(8));
CREATE OR REPLACE VIEW gap_vw AS SELECT id FROM gap_v;
CREATE OR REPLACE VIEW gap_vw AS SELECT name FROM gap_v;
SHOW CREATE VIEW gap_vw;
SELECT name FROM gap_vw;
```

Creates the view if it is missing and replaces the stored SELECT when it already exists. Querying the view and `SHOW CREATE VIEW` use the new SQL. Replacing a base table of the same name is errno 1347. Plain `CREATE VIEW` still errors on duplicate (M33). `ALTER VIEW v1 AS SELECT 2 AS y` replaces the stored SELECT. A blank view column name returns errno 1166. Not ALGORITHM / DEFINER / SQL SECURITY, or materialized views.

```bash
cargo test -p rusql-executor or_replace_view
cargo test -p rusql-server or_replace_view
```

### Text PREPARE / EXECUTE (M125)

```sql
PREPARE gap_stmt FROM 'SELECT 1';
EXECUTE gap_stmt;
DEALLOCATE PREPARE gap_stmt;
```

Session-scoped named statements for clients that send `COM_QUERY` instead of `COM_STMT_*`. `EXECUTE gap_stmt` returns the same result as running the stored SQL. `DEALLOCATE PREPARE` / `DROP PREPARE` then `EXECUTE` is errno 1243. Invalid SQL fails at `PREPARE` (errno 1064). SQL that parses but rusql cannot execute (for example window `RANGE` frames) fails at `EXECUTE`. `COM_RESET_CONNECTION` / `COM_CHANGE_USER` clear the map. Binary `COM_STMT_*` ids are unchanged. Not `EXECUTE … USING` / `PREPARE … FROM @var`. `?` placeholders in the stored text are not bound in this slice.

```bash
cargo test -p rusql-sql prepare
cargo test -p rusql-executor prepare
cargo test -p rusql-server prepare
```

### SAVEPOINT / ROLLBACK TO / RELEASE (M126)

```sql
BEGIN;
INSERT INTO gap_sp VALUES (1);
SAVEPOINT gap_sp1;
INSERT INTO gap_sp VALUES (2);
ROLLBACK TO SAVEPOINT gap_sp1;
SELECT id FROM gap_sp;
RELEASE SAVEPOINT gap_sp1;
```

Named savepoints inside a transaction. `ROLLBACK TO SAVEPOINT` undoes DML after that point, keeps the transaction open, and leaves the savepoint. `RELEASE SAVEPOINT` then `ROLLBACK TO SAVEPOINT` is errno 1305. `SAVEPOINT` without `BEGIN` starts a transaction. Savepoints do not survive `COMMIT` / full `ROLLBACK`. Not XA.

```bash
cargo test -p rusql-sql savepoint
cargo test -p rusql-storage savepoint
cargo test -p rusql-executor savepoint
cargo test -p rusql-server savepoint
```

### WITH RECURSIVE (M127)

```sql
WITH RECURSIVE cte AS (
  SELECT 1 AS n
  UNION ALL
  SELECT n + 1 FROM cte WHERE n < 3
)
SELECT n FROM cte;
```

Recursive CTEs of the counting `UNION ALL` form iterate the recursive member against the previous working rows. The result order is generation order (anchor first, then each recursive step: `1,2,3` here). Recursion that does not stop within the documented `cte_max_recursion_depth` cap of 1000 is errno 3636 (not a hang). Non-recursive `WITH` (M69) is unchanged. Not `SEARCH` / `CYCLE`, cycle detection beyond the cap, or recursive DML.

```bash
cargo test -p rusql-executor recursive
cargo test -p rusql-server recursive
```

### INTERSECT (M128)

```sql
SELECT 1 AS n INTERSECT SELECT 1 AS n;
SELECT 1 AS n INTERSECT SELECT 2 AS n;
```

Distinct set intersection of SELECT results. Matching rows return once (`1`); disjoint sides return zero rows. Column count mismatch is errno 1222. `UNION` / `UNION ALL` are unchanged. Not `INTERSECT ALL` or `EXCEPT`.

```bash
cargo test -p rusql-sql intersect
cargo test -p rusql-executor intersect
cargo test -p rusql-server intersect
```

### EXCEPT / EXCEPT ALL (M136)

```sql
SELECT 1 EXCEPT SELECT 1;
SELECT 1 EXCEPT SELECT 2;
SELECT 1 AS n UNION ALL SELECT 1 AS n EXCEPT ALL SELECT 1 AS n;
```

Set difference of SELECT results. `EXCEPT` is distinct: `SELECT 1 EXCEPT SELECT 1` returns zero rows; `SELECT 1 EXCEPT SELECT 2` returns `1`. `EXCEPT ALL` is a multiset difference and keeps leftover left duplicates (two left rows of `1` minus one right row of `1` returns one row `1`). Column count mismatch is errno 1222. `UNION` / `UNION ALL` / `INTERSECT` are unchanged. Not `INTERSECT ALL` or `MINUS`.

```bash
cargo test -p rusql-sql except
cargo test -p rusql-executor except
cargo test -p rusql-server except
```

### VALUES row constructor (M138)

```sql
VALUES ROW(1), ROW(2);
SELECT column_0 FROM (VALUES ROW(1), ROW(2)) AS t ORDER BY column_0;
```

MySQL 8.0.19+ table-value constructor. Default column names are `column_0`, `column_1`, … A mismatch in expression count across `ROW()` lists is errno 1136. `INSERT … VALUES (…)` row lists are unchanged. Not `TABLE t` syntactic sugar.

```bash
cargo test -p rusql-sql values_row
cargo test -p rusql-executor values_row
cargo test -p rusql-server values_row_constructor
```

### CAST / CONVERT charset (M139)

```sql
SELECT CONVERT('abc' USING utf8mb4);
SELECT CONVERT('abc', CHAR CHARACTER SET utf8mb4);
```

Only `utf8mb4` is accepted for charset conversion in this slice (identity when the value is already utf8mb4). Unknown charset is errno 1115 (i18n). `CAST(x AS CHAR)` and numeric `CAST` are unchanged. Not `CONVERT(expr, type)` without `USING` / `CHARACTER SET` or latin1 transcoding.

```bash
cargo test -p rusql-executor convert_charset
cargo test -p rusql-server convert_charset
```

### FULL OUTER JOIN (M137)

```sql
SELECT a.id, a.name, b.label FROM a FULL OUTER JOIN b ON a.id = b.a_id;
SELECT a.id, a.name, b.label FROM a FULL JOIN b ON a.id = b.a_id;
```

Two-table `FULL OUTER JOIN` (synonym `FULL JOIN`) on an equality `ON` key returns matched rows plus NULL-padded unmatched rows from both sides — LEFT JOIN plus unmatched RIGHT rows. `INNER` / `LEFT` / `RIGHT` joins are unchanged. `ON` is required. `USING` and natural join stay unsupported. Docker MySQL 8.0 rejects `FULL OUTER JOIN` syntax; rusql implements the specified equivalent row set.

```bash
cargo test -p rusql-sql full_outer_join
cargo test -p rusql-executor full_outer_join
cargo test -p rusql-server full_outer_join
```

### Window ROWS BETWEEN (M129)

```sql
SELECT id, ROW_NUMBER() OVER (ORDER BY id ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS n FROM t;
SELECT id, ROW_NUMBER() OVER (ORDER BY id ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS n FROM t;
SELECT id, ROW_NUMBER() OVER (ORDER BY id ROWS BETWEEN CURRENT ROW AND 1 FOLLOWING) AS n FROM t;
```

`ROW_NUMBER` / `RANK` / `DENSE_RANK` accept `ROWS BETWEEN` with `UNBOUNDED PRECEDING`, `CURRENT ROW`, `n PRECEDING`, and `n FOLLOWING`. Ranking functions ignore the peer set like MySQL 8.0, so framed ranks match unframed ranks. Illegal start/end pairs are errno 3585. Aggregate `SUM() OVER` is M135. Named `WINDOW w AS (...)` can be reused as `OVER w` (M203). A numeric `RANGE BETWEEN n PRECEDING AND CURRENT ROW` follows the order key. `GROUPS`, `EXCLUDE`, and `RANGE` on strings still error.

```bash
cargo test -p rusql-sql window_frame
cargo test -p rusql-executor window_frame
cargo test -p rusql-server window_frame
```

### LAG / LEAD / SUM() OVER (M135)

```sql
SELECT id, LAG(n, 1) OVER (ORDER BY id) AS prev FROM t;
SELECT id, LEAD(n) OVER (ORDER BY id) AS nxt FROM t;
SELECT g, id, SUM(n) OVER (PARTITION BY g ORDER BY id) AS s FROM t;
```

`LAG(col)` / `LAG(col, 1)` and `LEAD(col)` look one row back/forward in the ordered partition (offset defaults to 1). The first `LAG` and last `LEAD` are SQL NULL; an optional third argument is the out-of-range default. `SUM(n) OVER (PARTITION BY g ORDER BY id)` is a running sum per partition without requiring a `ROWS` clause. With `ORDER BY` and no frame the default is `UNBOUNDED PRECEDING` … `CURRENT ROW`; without `ORDER BY` the sum is the whole partition. M129 `ROWS BETWEEN` frames apply to `SUM`. Wrong arity is errno 1582. Ranking windows are unchanged. Not `NTH_VALUE` / `CUME_DIST`. `GROUPS` and string `RANGE` stay unsupported.

```bash
cargo test -p rusql-executor lag_lead
cargo test -p rusql-executor sum_over
cargo test -p rusql-server lag_lead
```

### SHOW TRIGGERS (M93)

```sql
CREATE TRIGGER tr_src BEFORE INSERT ON src FOR EACH ROW SET NEW.id = NEW.id;
SHOW TRIGGERS;
SHOW TRIGGERS LIKE 'tr_s%';
SHOW TRIGGERS FROM rusql;
```

Catalog trigger list for client/GUI probes (`Trigger`, `Event`, `Table`, `Statement`, `Timing`, plus documented stubs `Created`, `sql_mode`, `Definer`, `character_set_client`, `collation_connection`, `Database Collation`). `Trigger` / `Event` / `Table` / `Timing` / `Statement` come from M48 `TriggerMeta`; Definer is the stub `root@%`, charset/collation are `utf8mb4` / `utf8mb4_unicode_ci`, and `Created` / `sql_mode` are empty. `LIKE` filters on trigger name; unmatched patterns return zero rows. Unknown `FROM`/`IN` databases return errno 1049. This is not `SHOW CREATE TRIGGER` and not live DEFINER / sql_mode persistence. `SHOW CREATE VIEW` from M92, `SHOW CREATE TABLE` from M13, and `SHOW CREATE DATABASE` from M91 are unchanged.

```bash
cargo test -p rusql-sql show_triggers
cargo test -p rusql-executor show_triggers
cargo test -p rusql-server show_triggers
```

### SHOW CREATE TRIGGER (M94)

```sql
CREATE TRIGGER tr_src BEFORE INSERT ON src FOR EACH ROW SET NEW.id = NEW.id;
SHOW CREATE TRIGGER tr_src;
```

Reconstructed catalog DDL for client/GUI probes (`Trigger`, `sql_mode`, `SQL Original Statement`, `character_set_client`, `collation_connection`, `Database Collation`, `Created`). The `SQL Original Statement` cell is `CREATE TRIGGER … {BEFORE|AFTER} {INSERT|UPDATE|DELETE} ON … FOR EACH ROW …` from stored M48 `TriggerMeta`; charset/collation cells are documented stubs (`utf8mb4` / `utf8mb4_unicode_ci`) and `sql_mode` / `Created` are empty. Unknown triggers return errno 1360. This is not DEFINER / sql_mode dump. `SHOW TRIGGERS` from M93, `SHOW CREATE VIEW` from M92, and `SHOW CREATE TABLE` from M13 are unchanged.

```bash
cargo test -p rusql-sql show_create_trigger
cargo test -p rusql-executor show_create_trigger
cargo test -p rusql-server show_create_trigger
```

### SHOW CREATE PROCEDURE (M95)

```sql
CREATE PROCEDURE p() BEGIN INSERT INTO src VALUES (42); END;
SHOW CREATE PROCEDURE p;
```

Reconstructed catalog DDL for client/GUI probes (`Procedure`, `sql_mode`, `Create Procedure`, `character_set_client`, `collation_connection`, `Database Collation`). The `Create Procedure` cell is `CREATE PROCEDURE …([IN x INT, OUT y INT, INOUT z INT, …]) BEGIN … END` from stored `ProcedureMeta` (M132 `IN`, M165 `OUT`/`INOUT`; zero-arg procedures still show `()`). Charset/collation cells are documented stubs (`utf8mb4` / `utf8mb4_unicode_ci`) and `sql_mode` is empty. Unknown procedures return errno 1305. This is not DEFINER / sql_mode dump. `SHOW CREATE TRIGGER` from M94, `SHOW TRIGGERS` from M93, and `SHOW CREATE VIEW` from M92 are unchanged.

```bash
cargo test -p rusql-sql show_create_procedure
cargo test -p rusql-executor show_create_procedure
cargo test -p rusql-server show_create_procedure
```

### Procedure OUT / INOUT parameters (M165)

`CREATE PROCEDURE gap_out(OUT x INT) BEGIN SET x = 3; END` then `CALL gap_out(@a)`; `SELECT @a` returns `3`. `INOUT` parameters read the caller’s user variable and write back (for example `SET x = x + 1`). `CALL` with a literal for `OUT`/`INOUT` returns errno **1414** (i18n). `IN`-only procedures from M132 are unchanged.

```sql
CREATE PROCEDURE gap_io(INOUT x INT) BEGIN SET x = x + 1; END;
SET @b = 5;
CALL gap_io(@b);
SELECT @b;  -- 6
```

Verify: `cargo test -p rusql-executor procedure_out`, `cargo test -p rusql-server procedure_out_inout`.

### SIGNAL / RESIGNAL (M166)

`SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'nope', MYSQL_ERRNO = 1644` inside a `CREATE PROCEDURE … BEGIN … END` body raises an ERR packet on `CALL` with errno **1644**, SQLSTATE **45000**, and message **nope** (user `MESSAGE_TEXT` is not localized). `SIGNAL SQLSTATE '45000'` without `MYSQL_ERRNO` uses default errno **1644** with the i18n default message. `RESIGNAL` outside an active condition handler is errno **1645**; inside an M170 handler it re-raises the caught condition. Not `GET DIAGNOSTICS`.

Verify: `cargo test -p rusql-executor signal`, `cargo test -p rusql-server procedure_signal`.

### DECLARE variables (M167)

```sql
CREATE PROCEDURE gap_decl() BEGIN
  DECLARE n INT DEFAULT 1;
  SET n = n + 1;
  SELECT n;
END;
CALL gap_decl();  -- returns 2
```

Leading `DECLARE name type [DEFAULT expr]` statements initialize procedure-local variables for the `CALL`. Bare `n` in the body refers to the local; `@n` is still a user variable (M82). `DECLARE` after other statements fails at `CREATE PROCEDURE` with errno **1337** (i18n). Duplicate `DECLARE` names use errno **1338**. Condition handlers are M170 (below).

Verify: `cargo test -p rusql-sql declare_var`, `cargo test -p rusql-executor declare_var`, `cargo test -p rusql-server procedure_declare_var`.

### IF / WHILE / LOOP / LEAVE (M168)

```sql
CREATE PROCEDURE gap_if() BEGIN
  DECLARE n INT DEFAULT 1;
  IF n > 0 THEN SELECT 1; ELSE SELECT 0; END IF;
END;
CALL gap_if();

CREATE PROCEDURE gap_wh() BEGIN
  DECLARE n INT DEFAULT 2;
  WHILE n > 0 DO SET n = n - 1; END WHILE;
  SELECT n;
END;

CREATE PROCEDURE gap_lp() BEGIN
  DECLARE n INT DEFAULT 0;
  outer_l: LOOP
    SET n = n + 1;
    IF n >= 2 THEN LEAVE outer_l; END IF;
  END LOOP;
  SELECT n;
END;
```

`CALL` executes branches and loops (not parse-only). `LEAVE` exits the matching labeled `LOOP` or `WHILE`. Undefined labels errno **1308**. Each `CALL` allows at most **1_000_000** `WHILE`/`LOOP` iterations combined (documented guard against infinite loops). Not `REPEAT`, `CASE` statement, or `GOTO`.

Verify: `cargo test -p rusql-executor proc_if`, `cargo test -p rusql-executor proc_while`, `cargo test -p rusql-server procedure_control_flow`.

### Cursors (M169)

```sql
CREATE TABLE t (id INT PRIMARY KEY);
INSERT INTO t VALUES (1), (2), (3);

CREATE PROCEDURE gap_cur() BEGIN
  DECLARE v INT;
  DECLARE cur CURSOR FOR SELECT id FROM t ORDER BY id;
  OPEN cur;
  FETCH cur INTO v;
  CLOSE cur;
  SELECT v;
END;
CALL gap_cur();  -- returns 1
```

`OPEN` runs the cursor `SELECT` and buffers rows for the `CALL`. `FETCH cur INTO` assigns the next row into procedure locals (in order). Only **one** cursor may be open per `CALL` (errno **1326** if `OPEN` twice). `FETCH`/`CLOSE` without an open cursor errno **1325**; undeclared cursor errno **1328**. After the last row, `FETCH` raises errno **1329** unless a M170 `NOT FOUND` handler catches it. Not nested cursors, updatable cursors, or `INSENSITIVE`/`SENSITIVE`.

Verify: `cargo test -p rusql-sql cursor_decl`, `cargo test -p rusql-executor cursor_fetch`, `cargo test -p rusql-server procedure_cursors`.

### Condition handlers (M170)

```sql
CREATE PROCEDURE gap_hdl() BEGIN
  DECLARE v INT;
  DECLARE done INT DEFAULT 0;
  DECLARE CONTINUE HANDLER FOR NOT FOUND SET done = 1;
  DECLARE cur CURSOR FOR SELECT id FROM t ORDER BY id;
  OPEN cur;
  lp: LOOP
    FETCH cur INTO v;
    IF done THEN LEAVE lp; END IF;
  END LOOP;
  CLOSE cur;
  SELECT done;
END;

CREATE PROCEDURE gap_exit(OUT o INT) BEGIN
  DECLARE EXIT HANDLER FOR SQLEXCEPTION SET o = 42;
  SIGNAL SQLSTATE '45000';
  SET o = 0;
END;
CALL gap_exit(@x);  -- @x = 42, CALL succeeds
```

Leading `DECLARE CONTINUE|EXIT HANDLER FOR` statements catch `NOT FOUND` (cursor end-of-data **1329**), `SQLEXCEPTION` (including `SIGNAL`), or a specific MySQL errno. `CONTINUE` runs the handler body and resumes; `EXIT` runs the handler and leaves the enclosing block without failing the whole `CALL`. Unhandled `SIGNAL` still returns ERR to the client. `RESIGNAL` inside an active handler re-raises the caught condition (M166). Not `UNDO` handlers, `GET DIAGNOSTICS`, or schema-level handlers.

Verify: `cargo test -p rusql-sql handler_decl`, `cargo test -p rusql-executor handler_`, `cargo test -p rusql-server procedure_handlers`.

### Procedure IN parameters (M132)

```sql
CREATE PROCEDURE gap_p(IN x INT) BEGIN SELECT x; END;
CALL gap_p(3);
SHOW CREATE PROCEDURE gap_p;
```

`CREATE PROCEDURE name (IN x INT) …` stores the `IN` parameter on `ProcedureMeta` (`serde(default)` empty for old catalog rows). `CALL name(literal)` binds matching arguments into the body so `CALL gap_p(3)` returns `3`. `SHOW CREATE PROCEDURE` includes `IN x INT`. Zero-arg `CREATE PROCEDURE p() …` / `CALL p()` still work. Wrong `CALL` arity is errno 1318. `information_schema.PARAMETERS` lists the persisted `IN` row (M121). A single `COM_QUERY` with the full `BEGIN … END` text is enough without `DELIMITER`. Not `OUT`/`INOUT` (M165) or `SIGNAL` (M166).

### Client DELIMITER in COM_QUERY (M172)

```sql
DELIMITER //
CREATE PROCEDURE sp_demo() BEGIN SELECT 1; END//
DELIMITER ;
CALL sp_demo();
```

When a script sends `DELIMITER` over COM_QUERY (some tools do; the official mysql client usually strips it locally), rusql treats each `DELIMITER newdel` as a session delimiter change (OK, no error) and splits the following text on `newdel` until the next `DELIMITER` line. Semicolons inside string literals are not treated as delimiters. Delimiter resets to `;` on `COM_RESET_CONNECTION` / `COM_CHANGE_USER`. Not a substitute for the mysql client’s interactive delimiter mode on real MySQL 8.0 (wire `DELIMITER` there still errors).

```bash
cargo test -p rusql-sql delimiter_stub
cargo test -p rusql-server delimiter_stub
```

```bash
cargo test -p rusql-sql procedure_in
cargo test -p rusql-executor procedure_in
cargo test -p rusql-server procedure_in
```

### SHOW CREATE FUNCTION (M96)

```sql
CREATE FUNCTION f() RETURNS INT BEGIN RETURN 42; END;
SHOW CREATE FUNCTION f;
```

Reconstructed catalog DDL for client/GUI probes (`Function`, `sql_mode`, `Create Function`, `character_set_client`, `collation_connection`, `Database Collation`). The `Create Function` cell is `CREATE FUNCTION …() RETURNS … BEGIN RETURN … END` from stored M63 `FunctionMeta` with an empty parameter list; charset/collation cells are documented stubs (`utf8mb4` / `utf8mb4_unicode_ci`) and `sql_mode` is empty. Unknown functions return errno 1305. This is not DEFINER / sql_mode dump and not invented IN/OUT params. `SHOW CREATE PROCEDURE` from M95, `SHOW CREATE TRIGGER` from M94, and `SHOW CREATE VIEW` from M92 are unchanged.

```bash
cargo test -p rusql-sql show_create_function
cargo test -p rusql-executor show_create_function
cargo test -p rusql-server show_create_function
```

### SHOW PROCEDURE STATUS (M97)

```sql
CREATE PROCEDURE p() BEGIN INSERT INTO src VALUES (42); END;
SHOW PROCEDURE STATUS;
SHOW PROCEDURE STATUS LIKE 'p%';
```

Catalog procedure list for client/GUI probes (`Db`, `Name`, `Type`, `Definer`, `Modified`, `Created`, `Security_type`, `Comment`, `character_set_client`, `collation_connection`, `Database Collation`). `Db` / `Name` come from stored P3 `ProcedureMeta`; `Type` is `PROCEDURE`. Definer / timestamps / charset cells are documented stubs (`root@%`, empty `Modified`/`Created`/`Comment`, `DEFINER`, `utf8mb4` / `utf8mb4_unicode_ci`). Unmatched `LIKE` returns zero rows. This is not live DEFINER persistence and not `SHOW FUNCTION STATUS`. `SHOW CREATE FUNCTION` from M96, `SHOW CREATE PROCEDURE` from M95, and `SHOW CREATE TRIGGER` from M94 are unchanged.

```bash
cargo test -p rusql-sql show_procedure_status
cargo test -p rusql-executor show_procedure_status
cargo test -p rusql-server show_procedure_status
```

### SHOW FUNCTION STATUS (M98)

```sql
CREATE FUNCTION f() RETURNS INT BEGIN RETURN 42; END;
SHOW FUNCTION STATUS;
SHOW FUNCTION STATUS LIKE 'f%';
```

Catalog function list for client/GUI probes (`Db`, `Name`, `Type`, `Definer`, `Modified`, `Created`, `Security_type`, `Comment`, `character_set_client`, `collation_connection`, `Database Collation`). `Db` / `Name` come from stored M63 `FunctionMeta`; `Type` is `FUNCTION`. Definer / timestamps / charset cells are documented stubs (`root@%`, empty `Modified`/`Created`/`Comment`, `DEFINER`, `utf8mb4` / `utf8mb4_unicode_ci`). Unmatched `LIKE` returns zero rows. This is not live DEFINER persistence. `SHOW PROCEDURE STATUS` from M97, `SHOW CREATE FUNCTION` from M96, and `SHOW CREATE PROCEDURE` from M95 are unchanged.

```bash
cargo test -p rusql-sql show_function_status
cargo test -p rusql-executor show_function_status
cargo test -p rusql-server show_function_status
```

### SHOW CREATE USER (M99)

```sql
CREATE USER 'app'@'%' IDENTIFIED WITH mysql_native_password BY 'secret';
SHOW CREATE USER 'app'@'%';
SHOW CREATE USER CURRENT_USER();
```

Reconstructed catalog DDL for client/GUI probes (`CREATE USER for {user}@{host}`). The cell is `CREATE USER \`u\`@\`h\` IDENTIFIED WITH '{plugin}'` from the M55 account catalog; password hashes, `BY`, and `AS` stay out of the cell. Named `'u'@'h'` / `user@host` and session `CURRENT_USER` forms are accepted. Unknown accounts return errno 3162. This is not TLS / resource-limit / DEFAULT ROLE dump. `SHOW FUNCTION STATUS` from M98, `SHOW PROCEDURE STATUS` from M97, and `SHOW CREATE FUNCTION` from M96 are unchanged.

```bash
cargo test -p rusql-sql show_create_user
cargo test -p rusql-executor show_create_user
cargo test -p rusql-server show_create_user
```

### SHOW CREATE EVENT (M100 / M102)

```sql
CREATE EVENT e ON SCHEDULE AT '2038-01-01 00:00:00' DO SELECT 1;
SHOW CREATE EVENT e;
```

Reconstructed catalog DDL for client/GUI probes (`Event`, `sql_mode`, `time_zone`, `Create Event`, `character_set_client`, `collation_connection`, `Database Collation`). The `Create Event` cell is `CREATE DEFINER=\`u\`@\`h\` EVENT \`name\` ON SCHEDULE AT '…' ON COMPLETION NOT PRESERVE DO …` or `EVERY n UNIT [STARTS '…'] [ENDS '…']` from stored `EventMeta`. `sql_mode` / charset cells are documented stubs (empty `sql_mode`, `SYSTEM` time zone, `utf8mb4` / `utf8mb4_unicode_ci`). Unknown names return errno 1539. This is not COMMENT dump and not a timer thread. `SHOW CREATE USER` from M99 and `SHOW FUNCTION STATUS` from M98 are unchanged.

```bash
cargo test -p rusql-sql show_create_event
cargo test -p rusql-executor show_create_event
cargo test -p rusql-server show_create_event
```

### SHOW EVENTS (M101 / M102)

```sql
SHOW EVENTS;
SHOW EVENTS LIKE 'e%';
SHOW EVENTS FROM rusql;
```

Catalog event list for client/GUI probes (`Db`, `Name`, `Definer`, `Time zone`, `Type`, `Execute at`, `Interval value`, `Interval field`, `Starts`, `Ends`, `Status`, `Originator`, `character_set_client`, `collation_connection`, `Database Collation`). `Db` / `Name` / `Type` / schedule / `Starts` / `Ends` / `Definer` cells come from `EventMeta`; timezone / charset / Originator are documented stubs (`SYSTEM`, `1`, `utf8mb4` / `utf8mb4_unicode_ci`). Unmatched `LIKE` returns zero rows. Unknown `FROM` databases return errno 1049. This is not live last-executed timestamps. `SHOW CREATE USER` from M99 and `SHOW FUNCTION STATUS` from M98 are unchanged.

```bash
cargo test -p rusql-sql show_events
cargo test -p rusql-executor show_events
cargo test -p rusql-server show_events
```

### CREATE EVENT catalog (M102)

```sql
CREATE EVENT e ON SCHEDULE AT '2038-01-01 00:00:00' DO SELECT 1;
CREATE EVENT r ON SCHEDULE EVERY 1 HOUR DO SELECT 1;
DROP EVENT e;
```

Persist `EventMeta` in `{data_dir}/programs.json` (and the session catalog) for client/GUI probes. Duplicate names return errno 1537. `IF NOT EXISTS` / `DROP EVENT IF EXISTS` are accepted. Due ENABLED one-time `AT` events run `DO` on the next COM_QUERY (M104). Recurring `EVERY` runs on the next COM_QUERY and then after the interval (M105), gated by `STARTS`/`ENDS` (M106). `ALTER EVENT` from M103 can change schedule / status / name / body / window. `SHOW CREATE USER` from M99 and `SHOW FUNCTION STATUS` from M98 are unchanged.

```bash
cargo test -p rusql-sql create_event
cargo test -p rusql-executor create_event
cargo test -p rusql-server create_event
```

### ALTER EVENT catalog (M103)

```sql
ALTER EVENT e ON SCHEDULE EVERY 1 DAY;
ALTER EVENT e DISABLE;
ALTER EVENT e RENAME TO e2 DO SELECT 2;
```

Update stored `EventMeta` for client/GUI probes. Unknown names return errno 1539. `SHOW EVENTS` and `SHOW CREATE EVENT` reflect the change. Due one-time `AT` events run `DO` on the next COM_QUERY (M104). Recurring `EVERY` runs on the next COM_QUERY and then after the interval (M105), gated by `STARTS`/`ENDS` (M106). DEFINER / ON COMPLETION persist (M107). Event COMMENT persists (M108). `SHOW CREATE USER` from M99 and `SHOW FUNCTION STATUS` from M98 are unchanged.

```bash
cargo test -p rusql-sql alter_event
cargo test -p rusql-executor alter_event
cargo test -p rusql-server alter_event
```

### Event scheduler due AT (M104)

```sql
CREATE TABLE t (id INT PRIMARY KEY);
CREATE EVENT e ON SCHEDULE AT '2000-01-01 00:00:00' DO INSERT INTO t VALUES (1);
SELECT id FROM t;
SELECT @@event_scheduler;
SHOW VARIABLES LIKE 'event_scheduler';
```

ENABLED one-time `AT` events whose `execute_at` is due (UTC `YYYY-MM-DD HH:MM:SS`) run `DO` on the next COM_QUERY of that server, then the catalog row is dropped (MySQL default `ON COMPLETION NOT PRESERVE`). `@@event_scheduler` is a read-only `ON` stub (SET errno 1238; `SET GLOBAL` stays 1229). DISABLED events and future `AT` timestamps are not executed. Recurring `EVERY` is M105. A `DO` error does not fail the client statement. This is not a background timer thread, last-executed timestamps on `SHOW EVENTS`, or DEFINER. `ALTER EVENT` from M103 and `SHOW CREATE USER` from M99 are unchanged.

```bash
cargo test -p rusql-executor event_scheduler
cargo test -p rusql-executor session_var
cargo test -p rusql-server event_scheduler
```

### Event scheduler EVERY (M105)

```sql
CREATE TABLE t (id INT);
CREATE EVENT e ON SCHEDULE EVERY 1 HOUR DO INSERT INTO t VALUES (1);
SELECT id FROM t;
SHOW EVENTS LIKE 'e';
```

ENABLED `RECURRING` `EVERY n UNIT` events run `DO` on the next COM_QUERY, then again after `last_executed + interval` (internal watermark; not a `SHOW EVENTS` column). The catalog row stays. `MONTH`/`YEAR` use 30/365-day approximations. DISABLED `EVERY` is skipped. `STARTS`/`ENDS` gates are M106. M104 one-time `AT` (run then drop) and `SHOW CREATE USER` from M99 are unchanged.

```bash
cargo test -p rusql-core programs
cargo test -p rusql-executor event_scheduler
cargo test -p rusql-server event_scheduler
```

### Event scheduler STARTS / ENDS (M106)

```sql
CREATE TABLE t (id INT);
CREATE EVENT e ON SCHEDULE EVERY 1 HOUR STARTS '2000-01-01 00:00:00' ENDS '2038-01-01 00:00:00' DO INSERT INTO t VALUES (1);
SELECT id FROM t;
SHOW EVENTS LIKE 'e';
ALTER EVENT e ON SCHEDULE EVERY 1 HOUR STARTS '2001-01-01 00:00:00';
ALTER EVENT e STARTS '2001-01-01 00:00:00';
```

ENABLED `EVERY` events are not due when `now < starts` or `now > ends` (inclusive window). First fire still happens on the next COM_QUERY once `starts` is due (injected `now` in unit tests; no sleep). `SHOW EVENTS` `Starts` / `Ends` come from the catalog (empty when unset). `SHOW CREATE EVENT` reconstructs `STARTS` / `ENDS`. Column count stays 15. MySQL requires `ON SCHEDULE EVERY n UNIT` before `STARTS`/`ENDS`; rusql also accepts standalone `ALTER EVENT name STARTS` / `ENDS` as a catalog-window shorthand. This is not a timer thread. M105 interval watermark, M104 one-time `AT` drop-after-run, and `SHOW CREATE USER` from M99 are unchanged.

```bash
cargo test -p rusql-sql create_event
cargo test -p rusql-sql alter_event
cargo test -p rusql-core programs
cargo test -p rusql-executor event_scheduler
cargo test -p rusql-server event_scheduler
```

### Event DEFINER / ON COMPLETION (M107)

```sql
CREATE DEFINER=`app`@`%` EVENT e ON SCHEDULE AT '2000-01-01 00:00:00' ON COMPLETION PRESERVE DO INSERT INTO t VALUES (1);
SELECT id FROM t;
SHOW EVENTS LIKE 'e';
SHOW CREATE EVENT e;
ALTER EVENT e ON COMPLETION NOT PRESERVE;
```

`DEFINER` (`user@host`; omitted → session user/host) and `ON COMPLETION` (`PRESERVE` / `NOT PRESERVE`; omitted → `NOT PRESERVE`) persist in `{data_dir}/programs.json`. `SHOW EVENTS` `Definer` comes from the catalog. `SHOW CREATE EVENT` reconstructs both clauses. Due ENABLED `AT` with `NOT PRESERVE` still drops after a successful `DO` (M104). `PRESERVE` keeps the row and sets `DISABLED`. Event COMMENT is [M108](#event-comment-m108). `DISABLE ON SLAVE` is [M130](#event-disable-on-slave-m130). M106 `STARTS`/`ENDS`, M105 watermark, and `SHOW CREATE USER` from M99 are unchanged.

```bash
cargo test -p rusql-sql create_event
cargo test -p rusql-sql alter_event
cargo test -p rusql-core programs
cargo test -p rusql-executor event_scheduler
cargo test -p rusql-executor show_create_event
cargo test -p rusql-server event_scheduler
```

### Event COMMENT (M108)

```sql
CREATE EVENT e ON SCHEDULE EVERY 1 HOUR COMMENT 'hi' DO SELECT 1;
SHOW CREATE EVENT e;
ALTER EVENT e COMMENT 'bye';
SHOW CREATE EVENT e;
SHOW EVENTS LIKE 'e';
```

`COMMENT` text persists in `{data_dir}/programs.json` (`EventMeta.comment`, `serde(default)`). `SHOW CREATE EVENT` reconstructs `COMMENT '…'` when set and omits the clause when empty or unset (MySQL default). `SHOW EVENTS` stays 15 columns (no Comment / last-executed column). Read `EVENT_COMMENT` / `LAST_EXECUTED` from [`information_schema.EVENTS`](#information_schemaevents-m109). This is not COMMENT on procedures / functions / triggers / views. `DISABLE ON SLAVE` is [M130](#event-disable-on-slave-m130). M107 DEFINER / ON COMPLETION, M106 `STARTS`/`ENDS`, and `SHOW CREATE USER` from M99 are unchanged.

```bash
cargo test -p rusql-sql create_event
cargo test -p rusql-sql alter_event
cargo test -p rusql-core programs
cargo test -p rusql-executor show_create_event
cargo test -p rusql-server create_event
```

### Event DISABLE ON SLAVE (M130)

```sql
CREATE EVENT e_dos ON SCHEDULE EVERY 1 HOUR DISABLE ON SLAVE DO SELECT 1;
SHOW CREATE EVENT e_dos;
SHOW EVENTS LIKE 'e_dos';
ALTER EVENT e_dos ENABLE;
ALTER EVENT e_dos DISABLE;
DROP EVENT e_dos;
```

`DISABLE ON SLAVE` persists on `EventMeta.disable_on_slave` (`serde(default)`). `SHOW CREATE EVENT` reconstructs `DISABLE ON SLAVE` when the flag is set. rusql has no replica role yet, so the scheduler treats the flag as DISABLED (does not run `DO`) while `SHOW EVENTS` still lists the row with `Status` `SLAVESIDE_DISABLED`. Column count stays 15. `ALTER EVENT … ENABLE` / `ENABLE ON SLAVE` clears the flag; `ALTER EVENT … DISABLE` (no `ON SLAVE`) sets ordinary `DISABLED` and does not reconstruct `DISABLE ON SLAVE`. This is not replica `server_id` gating or GTID apply. M108 COMMENT, M107 DEFINER / ON COMPLETION, and `SHOW CREATE USER` from M99 are unchanged.

```bash
cargo test -p rusql-sql disable_on_slave
cargo test -p rusql-core disable_on_slave
cargo test -p rusql-executor disable_on_slave
cargo test -p rusql-server disable_on_slave
```

### information_schema.EVENTS (M109)

```sql
CREATE EVENT e ON SCHEDULE EVERY 1 HOUR COMMENT 'hi' DO SELECT 1;
SELECT EVENT_NAME, EVENT_COMMENT, LAST_EXECUTED FROM information_schema.EVENTS;
SELECT EVENT_NAME FROM information_schema.events;
SHOW EVENTS LIKE 'e';
DROP EVENT e;
```

Catalog events appear as rows in `information_schema.EVENTS` (also `information_schema.events`; sqlparser preserves identifier case). Documented columns: `EVENT_SCHEMA`, `EVENT_NAME`, `DEFINER` (empty catalog definer → stub `root@%`, same as `SHOW EVENTS`), `EVENT_TYPE` (`ONE TIME` / `RECURRING`), `EXECUTE_AT`, `INTERVAL_VALUE`, `INTERVAL_FIELD`, `STARTS`, `ENDS`, `STATUS`, `ON_COMPLETION` (unset → `NOT PRESERVE`), `LAST_EXECUTED` (from `EventMeta.last_executed`; empty when never run), `EVENT_COMMENT` (from `EventMeta.comment`; empty when unset). rusql does not invent timestamps. `SHOW EVENTS` stays 15 columns. M107 DEFINER / ON COMPLETION reconstruction on `SHOW CREATE EVENT` is unchanged. This is not `information_schema.PARAMETERS`. Constraint rows are [`information_schema.TABLE_CONSTRAINTS`](#information_schematable_constraints-m119). Session rows are [`information_schema.PROCESSLIST`](#information_schemaprocesslist-m120).

```bash
cargo test -p rusql-executor information_schema
cargo test -p rusql-executor events
cargo test -p rusql-server information_schema
```

### information_schema.TABLE_CONSTRAINTS (M119)

```sql
CREATE TABLE gap_tc (id INT PRIMARY KEY);
SELECT CONSTRAINT_NAME FROM information_schema.TABLE_CONSTRAINTS WHERE TABLE_NAME = 'gap_tc';
CREATE TABLE t (id INT PRIMARY KEY, name VARCHAR(8) UNIQUE);
CREATE TABLE parent (id INT PRIMARY KEY);
CREATE TABLE child (
  id INT PRIMARY KEY,
  parent_id INT,
  CONSTRAINT fk_child FOREIGN KEY (parent_id) REFERENCES parent (id)
);
SELECT CONSTRAINT_NAME, TABLE_NAME, CONSTRAINT_TYPE
  FROM information_schema.TABLE_CONSTRAINTS WHERE TABLE_NAME = 'child';
```

`information_schema.TABLE_CONSTRAINTS` (also `information_schema.table_constraints`) lists catalog constraints instead of errno 1146. Portable columns: `CONSTRAINT_SCHEMA`, `CONSTRAINT_NAME`, `TABLE_SCHEMA`, `TABLE_NAME`, `CONSTRAINT_TYPE`. A PRIMARY KEY is named `PRIMARY` with type `PRIMARY KEY`. UNIQUE column/table constraints and `CREATE UNIQUE INDEX` appear as `UNIQUE`. FOREIGN KEY rows use the catalog constraint name (`CONSTRAINT …` or MySQL-style `{table}_ibfk_N`). CHECK is not emitted (M147). Unknown `information_schema` tables return errno 1109. `KEY_COLUMN_USAGE` and `EVENTS` are unchanged.

```bash
cargo test -p rusql-executor table_constraints
cargo test -p rusql-server table_constraints
```

### information_schema.PROCESSLIST (M120)

```sql
SELECT CONNECTION_ID();
SELECT ID FROM information_schema.PROCESSLIST;
SELECT ID, USER, DB, COMMAND FROM information_schema.processlist;
SHOW PROCESSLIST;
```

`information_schema.PROCESSLIST` (also `information_schema.processlist`) lists live sessions from the M53 connection registry instead of errno 1146. At least the current connection id is present and matches `CONNECTION_ID()`. I_S column names are `ID`, `USER`, `HOST`, `DB`, `COMMAND`, `TIME`, `STATE`, `INFO`. `SHOW PROCESSLIST` / `COM_PROCESS_INFO` keep M53 mixed-case names and order (`Id`, `User`, `Host`, `db`, `Command`, `Time`, `State`, `Info`). This is not `performance_schema`. Stored-program parameters are [`information_schema.PARAMETERS`](#information_schemaparameters-m121).

```bash
cargo test -p rusql-executor processlist
cargo test -p rusql-server processlist
```

### information_schema.PARAMETERS (M121)

```sql
SELECT SPECIFIC_NAME FROM information_schema.PARAMETERS LIMIT 1;
SELECT SPECIFIC_NAME, PARAMETER_MODE, PARAMETER_NAME, DATA_TYPE
  FROM information_schema.parameters LIMIT 1;
```

`information_schema.PARAMETERS` (also `information_schema.parameters`) is a catalog view instead of errno 1146. Portable columns: `SPECIFIC_SCHEMA`, `SPECIFIC_NAME`, `ORDINAL_POSITION`, `PARAMETER_MODE`, `PARAMETER_NAME`, `DATA_TYPE`, `ROUTINE_TYPE`. Rows come from catalogued procedure/function parameters. `CREATE PROCEDURE … (IN x INT, OUT y INT, INOUT z INT)` persists modes (M132 / M165); zero-arg procedures and `CREATE FUNCTION` still have empty lists. rusql does not invent parameters. Unknown `information_schema` tables return errno 1109.

```bash
cargo test -p rusql-executor parameters
cargo test -p rusql-server parameters
```

### SHOW STATUS (M190)

```sql
SHOW STATUS;
SHOW SESSION STATUS;
SHOW GLOBAL STATUS;
SHOW STATUS LIKE 'Questions';
SHOW GLOBAL STATUS LIKE 'Uptime';
SHOW STATUS LIKE 'Threads%';
SHOW STATUS LIKE 'not_a_real_status%';
```

`SHOW STATUS`, `SHOW SESSION STATUS`, and `SHOW GLOBAL STATUS` return `Variable_name` / `Value`. On the server, `Questions` counts `COM_QUERY` packets since process start and includes the statement itself, so a second `SHOW STATUS LIKE 'Questions'` is at least one higher. `Uptime` is whole seconds since process start. `Threads_connected` is the current connection count. Session and global return that same process-wide list. The other names stay constants: `Threads_running` (`1`), `Slow_queries` (`0`), `Open_tables` (`0`), `Connections` (`1`), `Aborted_connects` (`0`), `Bytes_received` (`0`), `Bytes_sent` (`0`). `LIKE` filters that set; a non-matching pattern, including `Com%`, returns zero rows. This is not the full MySQL 8.0 catalog, not per-session `Questions`, and not live InnoDB or `performance_schema` counters (`performance_schema.session_status` is errno 1146). `FLUSH STATUS` succeeds and does not reset these counters. `SHOW ENGINE INNODB STATUS` is the M193 snapshot, not this status list. ADR: [adr-m190-show-status.md](architecture/adr-m190-show-status.md).

```bash
cargo test -p rusql-executor show_status_live
cargo test -p rusql-server show_status_live
```

### FOUND_ROWS / SQL_CALC_FOUND_ROWS (M78)

```sql
SELECT id FROM t LIMIT 1;
SELECT FOUND_ROWS();
SELECT SQL_CALC_FOUND_ROWS id FROM t LIMIT 1;
SELECT FOUND_ROWS();
```

After a plain `SELECT`, `FOUND_ROWS()` is the number of rows in that result (after `LIMIT`). `SELECT SQL_CALC_FOUND_ROWS … LIMIT n` then `FOUND_ROWS()` returns the match count **without** `LIMIT` (MySQL 8.0.17-deprecated pagination helper; prefer `COUNT(*)`). After `INSERT`/`UPDATE`/`DELETE` it matches `ROW_COUNT()`. Values are session-scoped; `COM_RESET_CONNECTION` / `COM_CHANGE_USER` reset to `0`.

```bash
cargo test -p rusql-executor found_rows
cargo test -p rusql-server found_rows
```

### Sysbench comparison (M61 / PERF-B6)

Industry-standard `oltp_point_select` against rusql and Docker MySQL 8.0:

```bash
sudo apt-get install -y sysbench   # or choco install sysbench on Windows
docker run -d --name rusql-mysql80-bench -e MYSQL_ALLOW_EMPTY_PASSWORD=yes -p 3308:3306 mysql:8.0
cargo run -p rusql-server -- --port 3307 --data-dir ./.test-data-sysbench
node scripts/sysbench-rusql.mjs --rusql-port 3307 --mysql-port 3308 --threshold 0.7
```

Soft-fails when Sysbench or Docker are missing. CI: `.github/workflows/sysbench.yml` (`workflow_dispatch`).

## Performance optimizations (PERF-B2 / PERF-B3)

- **`SELECT … ORDER BY indexed_col LIMIT n`** (no `WHERE`): secondary-index ordered scan with early stop.
- **`UPDATE … WHERE pk = ?`**: PK index lookup + incremental index maintenance.

```bash
cargo test -p rusql-storage scan_index_ordered_with_limit pk_update_without_index_rebuild
cargo test -p rusql-executor select_order_by_indexed_limit update_pk_by_index
```

### Multi-threaded benchmark (PERF-B4)

```bash
node scripts/bench-rusql-vs-mysql.mjs --threads 8 --duration 30 --workloads read-heavy \
  --host 127.0.0.1 --port 3307 --label rusql
node scripts/bench-rusql-vs-mysql.mjs --thread-matrix --compare \
  --rusql-port 3307 --mysql-port 3308 --duration 10
```

### WAL sync policy (PERF-B5)

```bash
cargo run -p rusql-server -- --port 3307 --data-dir ./.test-data-bench
cargo run -p rusql-server -- --wal-sync batch --port 3307 --data-dir ./.test-data-bench
cargo run -p rusql-server -- --wal-sync none --port 3307 --data-dir ./.test-data-bench
```

**Warning**: `batch` and `none` trade durability for speed. They are not the M198 kill-after-commit guarantee. Default `always` is.
