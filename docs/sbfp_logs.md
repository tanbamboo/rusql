# Structured bugfix proposals (SBFP)

One proposal per user-reported bug. Append-only. Newest entry last.

Id heading: `## SBFP-YYYYMMDD-NNN`. `NNN` starts at `001` for each calendar day in Asia/Shanghai.

Write the proposal from the English text. Fields and the following implementation steps: [docs/en/workflows/user-feedback.md](en/workflows/user-feedback.md). Raw reports: [docs/user_feedback/bugs.md](user_feedback/bugs.md).

| Field | Content |
|-------|---------|
| Recorded | `YYYY-MM-DDTHH:MM:SS+08:00` |
| Raw | Link to the heading in `docs/user_feedback/bugs.md` |
| Summary | One sentence |
| Expected | |
| Actual | |
| Reproduction | |
| Suspected cause | Analysis, not a patch |
| Acceptance criteria | Testable |
| File boundaries | |
| Negative constraints | |
| Risks | |
| Branch | |
| Pull request | URL once opened |

## SBFP-20261217-001

| Field | Content |
|-------|---------|
| Recorded | 2026-12-17T09:16:12+08:00 |
| Raw | [2026-12-17T09:16:12+08:00](user_feedback/bugs.md#2026-12-17t0916120800) |
| Summary | VS Code SQLTools / DataGrip MySQL (mysql2) cannot log in: `AuthPluginMoreData received but no auth plugin instance found`. |
| Expected | The saved connection opens, and a following query such as `SELECT 1` runs. |
| Actual | Connect and Test Connection fail during the handshake. mysql2 warns that `authProtocol` and `enableSsl` are not connection options, then throws because it received AuthMoreData with no auth plugin instance. |
| Reproduction | VS Code extension `bshashikiran.vscode-datagrip-driver-mysql`, driver MySQL, `mysqlOptions.authProtocol` `default`, `enableSsl` `Disabled`, connection name `rusql`. The server answers the handshake before any SQL. |
| Suspected cause | A successful `caching_sha2_password` fast auth, including every non-empty login while password checks are off, is `AuthMoreData` (`0x01 0x03`) and then OK. mysql2 installs an auth plugin instance only for a multi-step exchange. The DataGrip driver passes `authProtocol`, which mysql2 ignores, and often completes the first scramble inside the handshake response (or falls back to `mysql_native_password`) without that instance. The next payload byte `0x01` is AuthMoreData, and mysql2 aborts. The `authProtocol` / `enableSsl` lines are warnings, not the failure. Full authentication (`0x01 0x04`) is a separate path and is not what this log shows. |
| Acceptance criteria | A non-empty dev-mode login receives one OK packet and no `0x01` packet. A password that matches the fast-auth scramble receives one OK packet and no `0x01 0x03`. RSA full auth still begins with `0x01 0x04`. `mysql_native_password` success stays one OK packet. A client that does not set `CLIENT_DEPRECATE_EOF` receives an EOF packet between column definitions and rows. mysql2 with `authProtocol` left unset can run `SELECT 1`. |
| File boundaries | `crates/rusql-protocol/src/handshake.rs`, `crates/rusql-protocol/src/response.rs`, `crates/rusql-protocol/src/client_decode.rs`, `crates/rusql-server/src/test_support.rs`, `docs/user_feedback/bugs.md`, `docs/sbfp_logs.md`, `docs/en/user-guide.md`, `docs/zh-CN/user-guide.md`, `docs/book/en/src/part2/m26-caching-sha2-rsa.md`, `docs/book/zh-CN/src/part2/m26-caching-sha2-rsa.md`, `CHANGELOG.md`, `docs/en/release-notes.md`, `docs/zh-CN/release-notes.md`, `HANDOFF.md` |
| Negative constraints | Do not change who may log in, password hashing, the RSA full-auth exchange, or `mysql_native_password`. Do not require TLS for this connection. |
| Risks | A client that insists on `0x01 0x03` before OK. libmysqlclient, Connector/J, go-sql-driver, and mysql2 treat a `0x00` OK packet as login success. The rusql replica client already accepts a leading OK and still accepts `0x01 0x03` from a MySQL primary. |
| Branch | `cursor/sqltools-caching-sha2-ok-c762` |
| Pull request | https://github.com/tanbamboo/rusql/pull/561 |

## SBFP-20261217-002

| Field | Content |
|-------|---------|
| Recorded | 2026-12-17T10:42:00+08:00 |
| Raw | [2026-12-17T10:42:00+08:00](user_feedback/bugs.md#2026-12-17t1042000800) |
| Summary | Expanding a VS Code SQLTools / DataGrip MySQL connection fails with `unknown column 'catalog_name'`. |
| Expected | Clicking the open connection lists its databases in the tree. |
| Actual | `connection/GetChildrenForTreeItemRequest` fails with `unknown column 'catalog_name'`. Login already succeeds. |
| Reproduction | Same driver as SBFP-20261217-001 (`bshashikiran.vscode-datagrip-driver-mysql`, mysql2). Connect, then click the connection node. The driver runs its database list against `information_schema.schemata`, selecting `catalog_name`. |
| Suspected cause | SQLTools `fetchDatabases` selects `schema_name` and `catalog_name` from `information_schema.schemata`, plus two string literals, and orders by `schema_name <> '<database>'`. rusql's `SCHEMATA` view has `SCHEMA_NAME`, `DEFAULT_CHARACTER_SET_NAME`, and `DEFAULT_COLLATION_NAME` only. Projection stops on `catalog_name` before the literals are evaluated. MySQL's catalog name for every schema is `def`. |
| Acceptance criteria | `SELECT catalog_name FROM information_schema.schemata` returns `def` for each schema. The SQLTools database-list statement (string literals, `NOT IN` / `OR`, and `ORDER BY schema_name <> '…', schema_name`) returns one row per visible schema with catalog `def`, the named database first. `SELECT SCHEMA_NAME, DEFAULT_CHARACTER_SET_NAME, DEFAULT_COLLATION_NAME` is unchanged. `SQL_PATH` stays an unknown column. |
| File boundaries | `crates/rusql-executor/src/info_schema.rs`, `crates/rusql-executor/src/lib.rs`, `crates/rusql-server/compat/basic.json`, `docs/user_feedback/bugs.md`, `docs/sbfp_logs.md`, `docs/en/user-guide.md`, `docs/zh-CN/user-guide.md`, `CHANGELOG.md`, `docs/en/release-notes.md`, `docs/zh-CN/release-notes.md`, `HANDOFF.md` |
| Negative constraints | Do not change charset or collation values. Do not add `SQL_PATH` or `DEFAULT_ENCRYPTION`. Do not change who may log in. |
| Risks | `SELECT * FROM information_schema.SCHEMATA` gains a leading `CATALOG_NAME` column. Clients that read that star list by position and expect the schema name in column 0 must use `SCHEMA_NAME`. Named selects are unchanged. |
| Branch | `cursor/sqltools-schemata-catalog-c762` |
| Pull request | https://github.com/tanbamboo/rusql/pull/562 |

## SBFP-20261217-003

| Field | Content |
|-------|---------|
| Recorded | 2026-12-17T11:21:00+08:00 |
| Raw | [2026-12-17T11:21:00+08:00](user_feedback/bugs.md#2026-12-17t1121000800) |
| Summary | Expanding Tables, Views, Functions, or Procedures under a SQLTools database fails with `Unknown function 'UPPER' in functional index`. |
| Expected | Clicking those folders lists the objects in database `rusql`. |
| Actual | `connection/GetChildrenForTreeItemRequest` fails with `Unknown function 'UPPER' in functional index`. The database node itself already lists the four folders. |
| Reproduction | Same driver as SBFP-20261217-001. Connect, expand the connection, open database `rusql`, then click Tables, Views, Functions, or Procedures. |
| Suspected cause | SQLTools filters tables and views with `UPPER(TABLE_TYPE) = 'BASE TABLE'` or `'VIEW'`, and filters routines with `LOCATE(LOWER(ROUTINE_TYPE), …)`. A WHERE left-hand side that is not a bare column is validated as a functional index. `UPPER` is rejected there. The table list also selects `TABLE_CATALOG`, which `information_schema.TABLES` does not have. The functions and procedures statements left-join a derived parameter list, which the join executor refuses before it can list routines. |
| Acceptance criteria | The SQLTools table query returns base tables and not views, with catalog `def`. The view query returns views only. The functions query returns functions in `rusql` and not procedures. The procedures query returns procedures and not functions. `CREATE INDEX … ((UPPER(n)))` still fails as an unknown functional-index function. `WHERE n + 1 = const` still uses a functional index. |
| File boundaries | `crates/rusql-executor/src/where_filter.rs`, `crates/rusql-executor/src/expr.rs`, `crates/rusql-executor/src/info_schema.rs`, `crates/rusql-executor/src/lib.rs`, `crates/rusql-server/src/connection.rs`, `crates/rusql-server/compat/basic.json`, `docs/user_feedback/bugs.md`, `docs/sbfp_logs.md`, `docs/en/user-guide.md`, `docs/zh-CN/user-guide.md`, `CHANGELOG.md`, `docs/en/release-notes.md`, `docs/zh-CN/release-notes.md`, `HANDOFF.md` |
| Negative constraints | Do not accept functions inside `CREATE INDEX ((expr))`. Do not change functional-index equality lookup for arithmetic expressions. |
| Risks | `SELECT * FROM information_schema.TABLES` gains a leading `TABLE_CATALOG` column. A WHERE comparison whose left side is a scalar function is evaluated on the row instead of rejected as a functional index. |
| Branch | `cursor/sqltools-upper-tree-c762` |
| Pull request | https://github.com/tanbamboo/rusql/pull/563 |

## SBFP-20261217-004

| Field | Content |
|-------|---------|
| Recorded | 2026-12-17T11:53:00+08:00 |
| Raw | [2026-12-17T11:53:00+08:00](user_feedback/bugs.md#2026-12-17t1153000800) |
| Summary | Expanding Columns under a SQLTools table fails with a syntax error at `CHARACTER SET utf8`. |
| Expected | Clicking Columns under `appdb.users` lists that table's columns. |
| Actual | `connection/GetChildrenForTreeItemRequest` fails. The server reports a syntax error near `CHARACTER SET utf8) AS "detail", C.TABLE_CATALOG AS "catalog", C.TABLE_SCHEMA`. The table node itself is already visible. |
| Reproduction | Same driver as SBFP-20261217-001. Create database `appdb` and table `users` in it, expand the table, and click Columns. |
| Suspected cause | SQLTools `fetchColumns` selects `CAST(UPPER(CONCAT(...)) AS CHAR CHARACTER SET utf8)` and `CAST(CHARACTER_MAXIMUM_LENGTH AS UNSIGNED)`, and it stringifies lengths with `CONVERT(expr, CHAR)`. The parser accepts `CONVERT(expr, CHAR CHARACTER SET utf8mb4)` and rejects `CAST(... AS CHAR CHARACTER SET ...)`, so the statement never runs. The same statement joins `INFORMATION_SCHEMA.COLUMNS` to `KEY_COLUMN_USAGE` and `TABLES`, and it reads `TABLE_CATALOG`, `CHARACTER_MAXIMUM_LENGTH`, `DATETIME_PRECISION`, `NUMERIC_PRECISION`, and `NUMERIC_SCALE`. `utf8` is the driver's charset name. rusql's charset conversion accepts `utf8mb4` only. |
| Acceptance criteria | The SQLTools columns statement parses and returns one row per column of `appdb.users`, including when the session schema is not `appdb`. A `VARCHAR(64)` column's detail is `VARCHAR(64), NULL` or `VARCHAR(64), NOT NULL` matching nullability, and its size is `64`. A primary key column has `isPk` `1`. A foreign-key column has `isFk` `1`. `CAST(x AS CHAR CHARACTER SET latin1)` stays errno 1115. `SELECT * FROM information_schema.COLUMNS` keeps its current column list. `CAST(x AS CHAR)` without a charset stays a cast. |
| File boundaries | `crates/rusql-sql/src/lib.rs`, `crates/rusql-core/src/collation.rs`, `crates/rusql-executor/src/expr.rs`, `crates/rusql-executor/src/info_schema.rs`, `crates/rusql-executor/src/lib.rs`, `docs/user_feedback/bugs.md`, `docs/sbfp_logs.md`, `docs/en/user-guide.md`, `docs/zh-CN/user-guide.md`, `CHANGELOG.md`, `docs/en/release-notes.md`, `docs/zh-CN/release-notes.md`, `HANDOFF.md` |
| Negative constraints | Do not change the `SELECT *` column list of `information_schema.COLUMNS`. Do not transcode `latin1` or truncate `utf8mb4` to `utf8mb3`. Do not accept a new functional-index function. |
| Risks | `CAST(expr AS CHAR CHARACTER SET utf8)` and `utf8mb3` are an identity conversion, the same as `utf8mb4`, including characters that MySQL `utf8mb3` would reject. A columns statement that joins only `information_schema` tables is answered from the column catalog plus foreign-key metadata, not from a general multi-table join. |
| Branch | `cursor/sqltools-column-charset-c762` |
| Pull request | https://github.com/tanbamboo/rusql/pull/564 |

## SBFP-20261217-005

| Field | Content |
|-------|---------|
| Recorded | 2026-12-17T13:12:00+08:00 |
| Raw | [2026-12-17T13:12:00+08:00](user_feedback/bugs.md#2026-12-17t1312000800) |
| Summary | Show Table Records on `users` hangs, and the tree request fails on a double-quoted `"name"`. |
| Expected | Show Table Records returns the rows of `users` and a row count. Opening Indexes under that table lists its indexes. |
| Actual | `connection/GetChildrenForTreeItemRequest` fails with `unsupported SELECT expression: Value(DoubleQuotedString("name"))`. The records command then fails in the client with `Cannot read properties of undefined (reading 'total')`. |
| Reproduction | Same driver as SBFP-20261217-001. Create database `appdb` and table `users` in it, then click Show Table Records on `users`. |
| Suspected cause | Show Table Records runs `SELECT * FROM schema.table LIMIT n OFFSET m` and `SELECT count(1) AS total FROM schema.table` together. The client reads `results[0].total`. `COUNT(1)` is not treated as an aggregate, so that statement returns no row and `results[0]` is missing. The tree error is the indexes query: `information_schema.STATISTICS` is returned without the select list, then `ORDER BY "name"` is parsed as a double-quoted string. That string is not accepted as the output alias `name`. The same statement filters with `WHERE 1=1` and uses `NOT` on `NON_UNIQUE`. |
| Acceptance criteria | `SELECT count(1) AS total` on `appdb.users` returns one row whose column is `total`, including when the table is empty and when the session schema is not `appdb`. `SELECT *` with `LIMIT` and `OFFSET` returns that table's rows. The SQLTools indexes statement returns one row per distinct index of `appdb.users`, with column `name` equal to the index name, ordered by that name. `COUNT(name)` still skips empty cells. `SELECT * FROM information_schema.STATISTICS` keeps its current column list. A single-quoted string in the select list is still not an identifier. |
| File boundaries | `crates/rusql-executor/src/aggregate.rs`, `crates/rusql-executor/src/lib.rs`, `crates/rusql-executor/src/expr.rs`, `crates/rusql-executor/src/where_filter.rs`, `crates/rusql-executor/src/info_schema.rs`, `docs/user_feedback/bugs.md`, `docs/sbfp_logs.md`, `docs/en/user-guide.md`, `docs/zh-CN/user-guide.md`, `CHANGELOG.md`, `docs/en/release-notes.md`, `docs/zh-CN/release-notes.md`, `HANDOFF.md` |
| Negative constraints | Do not change the `SELECT *` column list of `information_schema.STATISTICS`. Do not treat a single-quoted string as a column name. Do not count NULL column cells in `COUNT(column)`. |
| Risks | `COUNT(1)` and any other non-null literal argument count every row, including rows whose columns are NULL. `ORDER BY "alias"` follows a double-quoted output name. `WHERE 1 = 1` is a constant comparison. `information_schema.STATISTICS.TABLE_SCHEMA` is the table's schema. |
| Branch | `cursor/sqltools-show-records-c762` |
| Pull request | https://github.com/tanbamboo/rusql/pull/565 |
