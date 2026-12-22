# 用户指南 — 测试 rusql

说明 **main 分支当前可用功能** 及验证方法。

英文 canonical：[user-guide.md](../en/user-guide.md)

## 相对 MySQL 8.0 的兼容性

**结论（2026-11-09）：** rusql 是 **开发者预览**，**不能**作为 MySQL 8.0 的生产即插即用替代。Phase Q–Y 与 Phase Z 的 M196–M201 已在 `main`；M202–M210 仍未关闭。公开 GA 即插即用宣称需要 M209 + M210 证据（[公开发布路线图](specs/public-release-roadmap.md)）。官方 `mysql` CLI 会话自省不再返回 `unsupported function`。相对 Docker MySQL 8.0 的 `mysql-diff` 在 `main` 保持绿灯（当前步数见对比报告）。

完整矩阵（可用、桩实现、缺失，以及何时可以尝试 rusql）：[rusql 与 MySQL 测试报告](reports/rusql-vs-mysql.md)。

测试预发布 **0.1.0-rc5**（不是即插即用）：`rusql-server --version` 打印 `0.1.0-rc5`，`SELECT VERSION()` 仍是 `8.0.33-rusql`（握手和 binlog 的标识；清单接受这个字符串）。本标签的基础协议清单见 [fundamental-protocol-suite-2026-12-17-rc5.md](reports/fundamental-protocol-suite-2026-12-17-rc5.md)（97 一致、1 差异、0 缺口）。差异是 `SHOW INDEX` 的基数。摘要：[v0.1.0-rc5-test-report.md](reports/v0.1.0-rc5-test-report.md)。议题 #362 和 #363 仍开放。先前记录仍在 [fundamental-protocol-suite-2026-12-16-rc4.md](reports/fundamental-protocol-suite-2026-12-16-rc4.md)、[fundamental-protocol-suite-2026-12-16-rc3.md](reports/fundamental-protocol-suite-2026-12-16-rc3.md)、[fundamental-protocol-suite-2026-12-15-rc2.md](reports/fundamental-protocol-suite-2026-12-15-rc2.md) 和 [fundamental-protocol-suite-2026-12-15-rc2-followup.md](reports/fundamental-protocol-suite-2026-12-15-rc2-followup.md)。`USE` 或握手选定数据库之前，`DATABASE()` 为 NULL。`USER()` 和 `SESSION_USER()` 是 `user@客户端地址`（TCP 对端）。`CURRENT_USER()` 是登录账号（默认账号为 `root@%`）。`CONNECTION_ID()` 是本服务器的连接号。不是 SQL 的语句返回 errno 1064 和 SQLSTATE `42000`，文本采用 MySQL 的 “near … at line” 句式（中文界面为对应译文）。`BEGIN` 保持当前库。`NOT NULL`、`UNIQUE`、`CREATE TABLE IF NOT EXISTS`、`DROP VIEW` 和 `DROP DATABASE` 在这些用例上返回与 MySQL 相同的 errno。`SUM` / `MIN` / `MAX`，以及空表上的 `COUNT(*)`，会返回一行。`ORDER BY` 可以使用不在选择列表中的源列。`NOW()` 可能相差一秒。只有 `;` 的查询返回 errno 1065 和 `Query was empty`。`SELECT 1, 2` 返回两个值。`SHOW TABLES IN mysql` 列出 `mysql` 中的表，包括 `user`。`SHOW DATABASES` 列出 `information_schema`、`mysql`、`performance_schema` 和 `sys`，以及你创建的库。它不列出内部默认目录 `rusql`。`USE rusql` 仍然成功。这三个名字是空库，它们不是 MySQL 的系统目录。`SHOW INDEX` 使用 MySQL 8.0 的 15 列。`RANGE` 帧按排序键的同行组计算。字符串结果使用排序规则 255（`utf8mb4_0900_ai_ci`）。`SELECT ''` 是空白，并且不是 SQL NULL。`SELECT 1 FROM dual` 返回一行。`SELECT 1 << 2` 返回 `4`。`DATE` 值 `2012-00-00` 返回 errno 1292。`WHERE` 只保留谓词为 TRUE 的行，因此 `WHERE NOT (a AND 1)` 会丢掉 NULL 行。`SET @a=0, @b=0` 会设置两个变量。未设置的 `information_schema` 注释是空白，`CHAR_LENGTH` 为 `0`。以 MySQL 8.0 为准的 MariaDB `mariadb-test` 重跑见 [mariadb-test-fixes-2026-12-21.md](reports/mariadb-test-fixes-2026-12-21.md)。`bool` 和 `bulk_replace` 与这些结果文件一致。唯一索引允许多个 NULL。`SELECT 'hakan%' LIKE 'hakan\\%'` 返回 `1`。`LIMIT 2, -1` 返回 errno 1064。`CREATE TABLE t (a INT KEY, b INT)` 把 `a` 设为主键。

## 下载发布二进制

每个以 `v` 开头的 GitHub Release 都包含 `rusql-server` 和 `rusql-cli`。当前预览标签是 [v0.1.0-rc5](https://github.com/tanbamboo/rusql/releases/tag/v0.1.0-rc5)。第一份带这些文件的发布是 [v0.1.0-rc4](https://github.com/tanbamboo/rusql/releases/tag/v0.1.0-rc4)。之后的标签由 `.github/workflows/release.yml` 生成同一组文件。

| 机器 | 文件 |
|------|------|
| Linux x86_64 | `rusql-<version>-x86_64-unknown-linux-musl.tar.gz` |
| Linux aarch64 | `rusql-<version>-aarch64-unknown-linux-musl.tar.gz` |
| macOS Apple 芯片 | `rusql-<version>-aarch64-apple-darwin.tar.gz` |
| macOS Intel | `rusql-<version>-x86_64-apple-darwin.tar.gz` |
| Windows x64 | `rusql-<version>-x86_64-pc-windows-msvc.zip` |
| Windows ARM64 | `rusql-<version>-aarch64-pc-windows-msvc.zip` |

Linux 压缩包是静态链接。Windows 压缩包使用静态 CRT。用发布页上的 `SHA256SUMS` 核对文件，解压后：

```bash
./rusql-server --version
./rusql-server --port 3307 --data-dir ./rusql-data
mysql -h 127.0.0.1 -P 3307 -u root --protocol=TCP
```

Windows 上的程序名是 `rusql-server.exe`。`SELECT VERSION()` 仍是 `8.0.33-rusql`。中文界面在启动前设置 `RUSQL_LOCALE=zh-CN`。

## 前置条件

- Rust 1.75+（[rustup](https://rustup.rs)）— 仅从源码构建时需要
- 可选：MySQL 客户端（`mysql` CLI）用于手动测试

## 构建与运行

```bash
cargo build --release
cargo run -p rusql-server -- --port 3307 --data-dir ./rusql-data
```

- `--data-dir` — WAL 文件目录（`rusql.wal`），默认 `rusql-data`
- **重启后数据仍在**：停止服务再启动，表和行会从 WAL 重放。默认 `--wal-sync always` 时，已经返回的 `COMMIT` 在进程被杀掉之后仍然在（M198）。这不是 `.ibd` 表空间。

### 可选密码验证

默认握手插件为 `caching_sha2_password`（MySQL 8）。登录成功时服务器只回一个 OK 包，不会先发 `AuthMoreData`（`0x01 0x03`）。因此 VS Code SQLTools 和 DataGrip 的 MySQL 驱动（mysql2）可以在关闭 SSL 时连上。展开该连接会列出数据库：`information_schema.SCHEMATA` 含 `CATALOG_NAME`（每个库都是 `def`）。库下面的表和视图使用 `UPPER(TABLE_TYPE)` 和 `TABLE_CATALOG`（`def`）。函数和存储过程会列出该库里的例程。表下面的列使用 `CAST(... AS CHAR CHARACTER SET utf8)`、`CAST(... AS UNSIGNED)` 和 `CONVERT(expr, CHAR)`。`VARCHAR` 列会显示长度。主键和外键会标出来。显示表记录会执行带 `LIMIT`/`OFFSET` 的 `SELECT *`，以及 `SELECT count(1) AS total`。表下面的索引按双引号别名 `"name"` 排序。`--auth-password` 启用密码校验。

```bash
cargo run -p rusql-server -- --port 3307 --auth-password 你的密码
```

用户默认为 `root`，可用 `--auth-user` 修改。详见 [adr-m6-auth-and-dml.md](../en/specs/adr-m6-auth-and-dml.md)。

### TLS（M181）

默认监听保持明文（不通告 `CLIENT_SSL`）。此时 `mysql --ssl-mode=REQUIRED` 会在客户端失败。要向客户端出示证书，必须同时传入 PEM 证书链和私钥（不要把私钥提交进仓库）：

```bash
cargo run -p rusql-server -- --port 3307 --data-dir ./rusql-data \
  --ssl-cert ./server.crt --ssl-key ./server.key
mysql --protocol=TCP -h 127.0.0.1 -P 3307 -u root --ssl-mode=REQUIRED -e "SELECT 1"
```

`--ssl-mode=DISABLED` 仍然可以连接。`--require-secure-transport` 会用 errno **3159** 拒绝这次明文登录。自签名证书足以通过 `REQUIRED`（不校验 CA）。ADR：[adr-m181-tls.md](architecture/adr-m181-tls.md)。

### 账号级 `REQUIRE SSL`（M184）

```sql
CREATE USER 'app'@'%' IDENTIFIED BY 'secret' REQUIRE SSL;
SHOW CREATE USER 'app'@'%';
ALTER USER 'app'@'%' REQUIRE NONE;
```

在配置了 `--ssl-cert` / `--ssl-key` 时，`mysql --ssl-mode=REQUIRED -u app` 可以连接。同一账号使用 `--ssl-mode=DISABLED` 是 errno **1045**。没有这条子句的账号仍然可以用明文。`REQUIRE NONE` 清除该标志。`REQUIRE X509`、`REQUIRE ISSUER`、`REQUIRE SUBJECT`、`REQUIRE CIPHER` 是 errno **1064**（未实现）。errno **3159** 仍然只属于进程级 `--require-secure-transport`。ADR：[adr-m184-require-ssl.md](architecture/adr-m184-require-ssl.md)。

```bash
cargo test -p rusql-server require_ssl
```

### 审计日志（M185）

```bash
cargo run -p rusql-server -- --port 3307 --data-dir ./rusql-data --audit-log ./audit.jsonl
```

每一行是一个 JSON 对象：`timestamp`、`user`、`command`、`status`。登录成功写 `Connect`。每条完成的 `COM_QUERY` 写下语句，成功时 `status` 为 `0`，服务器返回错误时为对应的 MySQL errno。断开写 `Quit`。不传 `--audit-log` 时不会创建文件。语句里的密码字面量保存为 `'<redacted>'`。不写结果行。**这不是 Oracle MySQL 企业版审计插件**（没有 `audit_log.so`，没有 XML，没有轮转）。ADR：[adr-m185-audit-log.md](architecture/adr-m185-audit-log.md)。

```bash
cargo test -p rusql-server audit_log
```

### 慢查询日志（M191）

```bash
cargo run -p rusql-server -- --port 3307 --data-dir ./rusql-data --slow-query-log --long-query-time 0
```

慢查询日志默认关闭，除非设置 `--slow-query-log`，或客户端执行 `SET GLOBAL slow_query_log = ON`。关闭时不会创建文件。路径是 `--slow-query-log-file` 或 `slow_query_log_file`（默认 `{data-dir}/rusql-slow.log`）。`long_query_time` 默认 `10.000000` 秒。`SET SESSION long_query_time`（以及 `SET @@` / `SET @@session`）保存本连接的阈值。`0` 会追加每一条完成的 `COM_QUERY`。会话尚未设置时，`@@long_query_time` 跟随全局值。

```sql
SET GLOBAL slow_query_log = ON;
SET SESSION long_query_time = 0;
SELECT 1;
```

每条记录四行：`# Time`（UTC，毫秒）、`# User@Host`、`# Query_time`（秒，六位小数），以及压成一行的语句。没有 `Lock_time`、`Rows_sent` 或 `Rows_examined`。一个多语句包只写一条。`COM_STMT_EXECUTE` 和 `COM_CHANGE_USER` 不是记录，因此换用户的密码不会进入文件。语句里的密码字面量（`IDENTIFIED BY`、`SET PASSWORD`、`PASSWORD(`）保存为 `'<redacted>'`。

`slow_query_log` 和 `slow_query_log_file` 仅全局。`SET SESSION` 是 errno **1229**。`SELECT @@session.slow_query_log` 是 errno **1238**。`@@slow_query_log` 为 `0` 或 `1`。超出 `[0, 31536000]` 的数值型 `long_query_time` 会夹到该区间后保存。非数值是 errno **1231**。`SHOW STATUS` 里的 `Slow_queries` 仍为 `0`。这不是通用查询日志（M192）。ADR：[adr-m191-slow-query-log.md](architecture/adr-m191-slow-query-log.md)。

```bash
cargo test -p rusql-server slow_query_log
```

### 通用查询日志（M192）

```bash
cargo run -p rusql-server -- --port 3307 --data-dir ./rusql-data --general-log
```

通用查询日志默认关闭，除非设置 `--general-log`，或客户端执行 `SET GLOBAL general_log = ON`。关闭时不会创建文件。`--general-log-file` 或 `general_log_file` 设置路径（默认 `{data-dir}/rusql-general.log`），单独设置路径不会打开日志。

```sql
SET GLOBAL general_log = ON;
SELECT 1;
```

日志打开时，登录成功写一行 `Connect`，每条完成的 `COM_QUERY` 写一行 `Query`（语句文本，失败的语句也写），`COM_QUIT` 写一行 `Quit`。字段用制表符分隔。没有启动横幅，也不写结果行。一个多语句包只写一行。`COM_STMT_EXECUTE` 和 `COM_CHANGE_USER` 不是记录，因此换用户的密码不会进入文件。语句里的密码字面量保存为 `'<redacted>'`。

`general_log` 和 `general_log_file` 仅全局。`SET SESSION` 是 errno **1229**。`SELECT @@session.general_log` 是 errno **1238**。`@@general_log` 为 `0` 或 `1`。空路径是 errno **1231**。这不是慢查询日志，也不是 JSON 审计文件。ADR：[adr-m192-general-log.md](architecture/adr-m192-general-log.md)。

```bash
cargo test -p rusql-server general_log
```

### 错误日志（M195）

```bash
cargo run -p rusql-server -- --port 3307 --data-dir ./rusql-data --log-error ./rusql-data/rusql.err
```

`--log-error=PATH` 与 `--log_error=PATH` 是同一个开关。不传该开关时，rusql 不创建文件，stderr 上的 tracing 也不变。`@@log_error` 为 `stderr`。

带上该开关后，绑定成功会追加一行启动记录。登录失败追加 errno **1045**。每个 SQL 错误包追加该 errno 和消息。成功的语句不是一行。错误消息里的密码字面量是 `'<redacted>'`。登录包里的密码不会写入。

`log_error` 仅全局且只读。`SET GLOBAL` 是 errno **1238**。`SET` 和 `SET SESSION` 是 errno **1229**。`SELECT @@session.log_error` 是 errno **1238**。路径是启动时的值，不能用 `SET` 修改。这不是通用查询日志，不是慢查询日志，也不是 JSON 审计文件。没有日志轮转，也没有 `log_error_verbosity` 矩阵。ADR：[adr-m195-error-log.md](architecture/adr-m195-error-log.md)。

```sql
SELECT @@log_error;
SELECT * FROM no_such_table;
```

```bash
cargo test -p rusql-server log_error
```

### GIS / 空间（M196）

```sql
CREATE TABLE gis_t (id INT PRIMARY KEY, p POINT, g GEOMETRY);
INSERT INTO gis_t VALUES (1, ST_GeomFromText('POINT(1 2)'), ST_GeomFromText('LINESTRING(0 0,1 1)'));
SELECT ST_AsText(p), ST_SRID(p) FROM gis_t;
```

`POINT`、`LINESTRING`、`POLYGON`、`MULTIPOINT`、`MULTILINESTRING`、`MULTIPOLYGON`、`GEOMETRY` 和 `GEOMETRYCOLLECTION` 是真正的列类型。`ST_GeomFromText` 把几何存进行。`SELECT ST_AsText(p)` 返回 `POINT(1 2)`。`ST_GeomFromText(wkt, srid)` 接受 SRID **0**、**4326** 和 **3857**。其他 SRID 是 errno **3548**。非法 WKT 是 errno **3037**。把线插入 `POINT` 列是 errno **1416**。`POINT SRID 4326` 遇到不同的 SRID 时是 errno **3643**。

SRID 4326 检查纬度和经度（errno **3617** / **3616**）。`ST_SRID(geom, 4326)` 在原先不是地理 SRID 时交换坐标轴。SRID 3857 只保存这个编号，不做投影。`ST_Contains`、`ST_Distance` 和空间索引不在这一片。这不表示 MySQL 8.0 兼容已经完成。ADR：[adr-m196-gis.md](architecture/adr-m196-gis.md)。

```bash
cargo test -p rusql-executor st_astext
cargo test -p rusql-server st_astext
```

### FULLTEXT（M197）

```sql
CREATE TABLE ft_t (id INT PRIMARY KEY, body VARCHAR(64));
INSERT INTO ft_t VALUES (1, 'foo bar'), (2, 'baz qux');
CREATE FULLTEXT INDEX ft_body ON ft_t (body);
SELECT id FROM ft_t WHERE MATCH(body) AGAINST ('+foo' IN BOOLEAN MODE);
```

`CREATE FULLTEXT INDEX`、`CREATE TABLE … FULLTEXT (col)` 和 `ALTER TABLE … ADD FULLTEXT` 会在 `CHAR`、`VARCHAR` 或 `TEXT` 上建立倒排索引。`+foo` 保留包含完整单词 `foo` 的行（ASCII 字母和数字，至少 3 个字符，不区分大小写）。`-word` 排除该词。只有查询里没有 `+word` 时，裸词才会参与匹配。

列列表上没有 FULLTEXT 索引是 errno **1191**，不是全表扫描。非文本列是 errno **1283**。列不存在是 errno **1072**。自然语言模式和 `WITH QUERY EXPANSION` 是 errno **1235**。短语引号、`*` 和括号是 errno **1235**。没有停用词表，也没有 ngram 解析器。命中只表示包含，不是 InnoDB 相关度分数。这不表示 MySQL 8.0 兼容已经完成。ADR：[adr-m197-fulltext.md](architecture/adr-m197-fulltext.md)。

```bash
cargo test -p rusql-storage fulltext
cargo test -p rusql-executor match_against
cargo test -p rusql-server match_against
```

### 崩溃恢复（M198）

```sql
CREATE TABLE t (id INT PRIMARY KEY);
INSERT INTO t VALUES (1);
-- 这条语句返回后停掉进程，再用同一个 --data-dir 启动。
SELECT id FROM t;
```

默认 `--wal-sync always` 会在 `COMMIT` 以及自动提交语句返回之前 `fsync` WAL。在那次返回之后杀掉进程会丢掉内存堆。下次打开会重放 `{data-dir}/rusql.wal`，已提交的行还在。还没提交的行不在。WAL 末尾的撕裂半行会被丢掉，文件截断到最后一条完整的行。一条完整的行无法解码时，打开失败，并且不截断。

这不是 InnoDB。没有 `.ibd` 文件，没有双写缓冲，也没有重做日志文件格式。`SELECT @@innodb_file_per_table` 是 errno **1193**。`--wal-sync batch` 和 `--wal-sync none` 不是这条保证。在追加过程中、`fsync` 返回之前被杀掉，可能只重放那次 `COMMIT` 的前缀。`information_schema` 里的表空间名字仍是 errno **1146**。没有这份 ADR，M210 不能关闭；接受它也不表示 MySQL 8.0 已经完成。ADR：[adr-m198-innodb-tablespaces.md](architecture/adr-m198-innodb-tablespaces.md)。

```bash
cargo test -p rusql-storage crash_recovery
```

### `mysql.user`（M186）

`SELECT Host, User, plugin, ssl_type FROM mysql.user` 从权限目录读取登录账号。这是虚拟表，不是 `mysql.user.json` 的转储。列与 MySQL 8.0 类型：

| 列 | 类型 | 值 |
|----|------|----|
| `Host` | `char(255)` | 账号 host |
| `User` | `char(32)` | 账号名 |
| `plugin` | `char(64)` | `caching_sha2_password` 或 `mysql_native_password` |
| `ssl_type` | `enum('','ANY','X509','SPECIFIED')` | 账号有 `REQUIRE SSL` 时为 `ANY`。否则执行器单元格为空；文本协议把这个空字符串发成 SQL NULL |

空目录返回零行，不是 errno **1146**。角色不是行。`authentication_string` 以及 MySQL 8.0 的其余列不存在：查询它们是 errno **1054**。结果里没有密码哈希。`root` 可以 `SELECT`。其他账号需要 `mysql.user` 上的 `SELECT`，否则是 errno **1142**。`mysql.db` 和其他不存在的 `mysql.*` 表仍是 errno **1146**。对 `mysql.user` 的 `INSERT` / `UPDATE` / `DELETE` 不是授权表写入（errno **1146**）。重新加载文件见 [`FLUSH PRIVILEGES`](#flush-privilegesm187)。ADR：[adr-m186-mysql-user.md](architecture/adr-m186-mysql-user.md)。

```sql
SELECT Host, User, plugin, ssl_type FROM mysql.user WHERE User = 'app';
```

```bash
cargo test -p rusql-executor mysql_user_table
```

```bash
cargo test -p rusql-server tls_listen
```

### `FLUSH PRIVILEGES`（M187）

`FLUSH PRIVILEGES` 把 `{data_dir}/mysql.user.json` 重新加载到活动权限目录并返回 OK。下一次连接看到该文件中的账号和授权。`CREATE USER` / `GRANT` / `REVOKE` 已经更新内存和文件；`FLUSH PRIVILEGES` 仍然返回 OK 并再次读取文件，因此这些语句之后被替换的文件生效。`FLUSH LOCAL PRIVILEGES` 与 `FLUSH NO_WRITE_TO_BINLOG PRIVILEGES` 做同一次重新加载。

`root` 可以执行任何已识别的 `FLUSH`。其他账号是 errno **1227**（`RELOAD` 权限）。无法解析的文件是 errno **1105**，上一份目录保留。文件缺失则加载空目录。

`FLUSH TABLES`，包括 `FLUSH TABLES WITH READ LOCK` 和表清单，是 errno **1235**。它不关闭表，也不加读锁。`FLUSH STATUS` 成功并返回 OK 包。`FLUSH HOSTS`、`FLUSH LOGS`、`FLUSH BINARY LOGS`、`FLUSH RELAY LOGS` 以及其他已识别选项是 errno **1235**。`PRIVILEGES` 与其他选项混在同一列表中不会重新加载。无法识别的 `FLUSH` 语法是 errno **1064**。这里不重新加载 TLS 证书。ADR：[adr-m187-flush-privileges.md](architecture/adr-m187-flush-privileges.md)。

```sql
FLUSH PRIVILEGES;
```

```bash
cargo test -p rusql-executor flush_privileges
cargo test -p rusql-server flush_privileges
```

### 企业插件（M188）

Oracle 企业版服务器插件为 **out of scope**（范围外）。rusql 不加载 `audit_log`、`mysql_firewall`、`data_masking`、`component_masking` 或 `thread_pool` 插件，也不报告它们已加载。`--audit-log`（M185）是 JSON 文件，不是企业版审计。后续阶段仍需要的社区功能——超出 M189 存根的完整 `performance_schema` instrument（M199 仅增加 `replication_group_members`）、`validate_password`、半同步、超出 M199 成员桩的完整 Group Replication，以及超出 M200 本地数据目录快照的远程 Oracle `clone`——不属于这次跳过。慢查询日志是 M191 的文件子集，通用查询日志是 M192 的文件子集，错误日志是 M195 的文件子集。这三份文件都不属于这次跳过。完整清单见[兼容性报告](reports/rusql-vs-mysql.md)和 [SKIPS.md](../../tests/mysql-test/SKIPS.md)。ADR：[adr-m188-enterprise-plugins.md](architecture/adr-m188-enterprise-plugins.md)。这不表示 MySQL 8.0 兼容已经完成。

```bash
node scripts/doc-parity.mjs
```

### UDF `.so`（M201）

原生 UDF 共享库因**安全**原因列为 **out of scope**。`CREATE FUNCTION … SONAME` 与 `CREATE AGGREGATE FUNCTION … SONAME` 是文档化的解析拒绝（errno **1064**）。rusql 不会 `dlopen` 用户 `.so` / `.dll`。SQL 存储函数（`CREATE FUNCTION … BEGIN … END`，M63）仍可用。这不是插件加载器（M202）。详情见[兼容性报告](reports/rusql-vs-mysql.md)、[SKIPS.md](../../tests/mysql-test/SKIPS.md)、ADR [adr-m201-udf-so.md](architecture/adr-m201-udf-so.md)。这不表示 MySQL 8.0 兼容已经完成。

### 插件加载器（M202）

`INSTALL PLUGIN` 和 `UNINSTALL PLUGIN` 是文档化的解析拒绝（errno **1064**）。rusql 不会 `dlopen` 指定的库，也不会创建 `mysql.plugin`。`SELECT * FROM mysql.plugin` 仍是 errno **1146**。ADR：[adr-m202-plugin-loader.md](architecture/adr-m202-plugin-loader.md)。这不表示 MySQL 8.0 兼容已经完成。

```bash
cargo test -p rusql-executor install_plugin
```

```sql
INSTALL PLUGIN auth_test SONAME 'auth_test.so';
```

```bash
cargo test -p rusql-sql udf_soname_rejected
```

### `performance_schema`（M189）

下列虚拟表的 `SELECT`（含 `SELECT *`）返回零行或多行，不是 errno **1146**。instrument 保持关闭，也不写入 WAL。`SHOW DATABASES` 列出 `performance_schema`，`USE performance_schema` 可以成功。这个库是空的：这些名字是虚拟表，不是已存储的表。

| 表 | 行 |
|----|----|
| `session_variables` | 已文档化的 `SHOW SESSION VARIABLES` 名字。列：`VARIABLE_NAME`、`VARIABLE_VALUE`。会话 `SET` 只改变这张表。 |
| `global_variables` | 同样的名字，不含会话覆盖。 |
| `accounts` | 零行。计数器列 `CURRENT_CONNECTIONS` 和 `TOTAL_CONNECTIONS` 不递增。 |
| `events_statements_summary_by_digest` | 零行。这是语句摘要探测（`COUNT_STAR` 以及其他已文档化的计数器列）。摘要不落盘。 |
| `threads` | 零行。列包含 `THREAD_ID` 和 `PROCESSLIST_ID`。不是活动线程列表。 |

其他 `performance_schema` 名字是 errno **1146**，包括 `events_waits_current`、`setup_instruments`、`session_status` 和 `global_status`。不在存根中的列是 errno **1054**。`root` 可以 `SELECT`。其他账号需要该表上的 `SELECT`（errno **1142**）。`INSERT` / `UPDATE` / `DELETE` 是 errno **1146**。这不是完整的 Performance Schema 对齐，也不表示 MySQL 8.0 兼容已经完成。ADR：[adr-m189-performance-schema.md](architecture/adr-m189-performance-schema.md)。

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

### 角色（M182）

角色是一组命名权限，不能用来登录。角色上的权限只在该连接执行 `SET ROLE` 之后才会生效。

```sql
CREATE ROLE r;
GRANT SELECT ON rusql.* TO r;
CREATE USER 'app'@'%' IDENTIFIED BY 'secret';
GRANT r TO 'app'@'%';
-- 以 app 登录，SET ROLE 之前的 SELECT 是 errno 1142
SET ROLE r;
SELECT CURRENT_ROLE();
SHOW GRANTS FOR 'app'@'%';
REVOKE r FROM 'app'@'%';
```

`SHOW GRANTS` 会多一行 `` GRANT `r`@`%` TO 'app'@'%' ``。`CURRENT_ROLE()` 在 `SET ROLE` 之前是 `NONE`，之后是 `` `r`@`%` ``。`SET ROLE ALL` 激活直接授予该账号的全部角色。本切片没有默认角色目录，因此 `SET ROLE DEFAULT` 不激活任何角色。允许 `GRANT role TO role`。环会被保存并检测；权限检查遇到重复节点即停止，不会死循环。错误码：**1396**（创建已存在或删除不存在的角色）、**3523**（未知角色或被授予者）、**3530**（角色未授予）、**3876**（匿名被授予者）、**1227**（非超级用户执行 `CREATE ROLE` / `DROP ROLE`）。不含强制角色、`SET DEFAULT ROLE` 或 `WITH ADMIN OPTION`。ADR：[adr-m182-roles.md](architecture/adr-m182-roles.md)。

```bash
cargo test -p rusql-sql create_role
cargo test -p rusql-executor roles
cargo test -p rusql-server roles_grant_set_role_allows_select
```

### 密码策略（M183）

`ALTER USER 'app'@'%' PASSWORD EXPIRE` 把该账号标为过期。账号仍可用 `caching_sha2_password` 登录。在该账号设置新密码之前，下一条 `COM_QUERY` 是 errno **1820**：

```sql
ALTER USER USER() IDENTIFIED BY 'secret2';
-- 或：SET PASSWORD = 'secret2';
```

`PASSWORD EXPIRE NEVER` 不按时间过期。`PASSWORD EXPIRE INTERVAL n DAY` 与全局 `default_password_lifetime`（默认 0，关闭）在密码年龄达到相应天数时过期。`PASSWORD HISTORY n` 与 `PASSWORD REUSE INTERVAL n DAY` 用 errno **3638** 拒绝重用的密码。以前的密码留在 `mysql.user.json` 的账号行上（没有单独的历史表）。账号不存在是 errno **1396**。

内置 `validate_password` 在 `SET GLOBAL validate_password.policy = LOW`、`MEDIUM` 或 `STRONG` 之前是关闭的。`LOW` 检查 `validate_password.length`（默认 8）。`MEDIUM` 还要求大小写、数字和特殊字符。`STRONG` 还会拒绝包含账号名的密码。失败是 errno **1819**。这不是插件 `.so`。未过期的 `caching_sha2_password` 登录不变。ADR：[adr-m183-password-policy.md](architecture/adr-m183-password-policy.md)。

```bash
cargo test -p rusql-protocol password_expire
cargo test -p rusql-server password_expire
```

中文错误消息：

```bash
RUSQL_LOCALE=zh-CN cargo run -p rusql-server -- --port 3307
```

## 自动化测试

```bash
cargo test -p rusql-server compat
cargo test -p rusql-server com_query
cargo test
```

兼容性 JSON 用例位于 `crates/rusql-server/compat/`。同一批可移植 SQL 在 rusql 与 Docker MySQL 8.0 上对比（CI 门禁）：

```bash
node scripts/mysql-diff.mjs
node scripts/mysql-test-subset.mjs
```

结果与生产结论见 [rusql 与 MySQL 测试报告](reports/rusql-vs-mysql.md)。

## MySQL 客户端

```bash
mysql -h 127.0.0.1 -P 3307 -u root --protocol=TCP
```

```sql
CREATE TABLE users (id INT, name VARCHAR(64));
INSERT INTO users VALUES (1, 'alice');
BEGIN;
INSERT INTO users VALUES (2, 'bob');
SAVEPOINT gap_sp1;
INSERT INTO users VALUES (3, 'carol');
ROLLBACK TO SAVEPOINT gap_sp1;
COMMIT;
DELETE FROM users WHERE id = 1;
TRUNCATE TABLE users;
DROP TABLE users;

-- GRANT / REVOKE（M54）
GRANT SELECT, INSERT ON rusql.* TO app;
SHOW GRANTS FOR app;

-- 复合索引（M50）
CREATE INDEX idx_ab ON t (a, b);
SELECT * FROM t WHERE a = 1 AND b = 2;

-- 多用户认证（M55-auth）
CREATE USER 'app'@'%' IDENTIFIED BY 'secret';
CREATE USER 'legacy'@'%' IDENTIFIED WITH mysql_native_password BY 'secret';
DROP USER 'legacy'@'%';
```

## 已实现功能（M1–M9）

| 功能 | 状态 | 说明 |
|------|------|------|
| 握手 + 可选密码验证 | 完成 | `--auth-password` |
| COM_QUERY / COM_QUIT | 完成 | |
| CREATE / INSERT / SELECT | 完成 | |
| SELECT 列列表 | 完成 | M14 |
| ORDER BY | 完成 | M17 |
| 列别名 | 完成 | M18 `SELECT col AS alias` |
| LIMIT | 完成 | M16 |
| OFFSET | 完成 | M19 `LIMIT n OFFSET m` |
| DROP / DELETE / UPDATE | 完成 | |
| TRUNCATE TABLE | 完成 | M110 堆删除全部行并重置 `AUTO_INCREMENT`；`affected_rows` 为 0；不触发 DELETE 触发器 |
| REPLACE INTO | 完成 | M111 主键冲突先删后插；`affected_rows` 为 1（插入）或 2（替换） |
| INSERT IGNORE | 完成 | M112 主键冲突跳过；`affected_rows` 为实际插入行数；已有行不变 |
| SUBSTRING / ROUND / DATE_ADD | 完成 | M113 MySQL 1-based `SUBSTRING`/`SUBSTR`；`ROUND` 远离零四舍五入；`DATE_ADD` INTERVAL（MONTH/YEAR 为 30/365 天近似） |
| DATE_SUB / DATEDIFF / DATE_FORMAT | 完成 | M140 减 INTERVAL；仅日期的 `DATEDIFF`；`DATE_FORMAT` 子集 `%Y`/`%m`/`%d`/`%H`/`%i`/`%s`/`%%` |
| JSON_EXTRACT | 完成 | M115 `$.key` / `$.a.b`；缺失路径为 NULL；非法 JSON 为 errno 3141 |
| JSON_UNQUOTE / `->` / `->>` | 完成 | M133 去掉 JSON 字符串引号；`col->'$.a'` 为提取；`col->>'$.a'` 为提取后再去引号 |
| JSON_OBJECT / JSON_ARRAY / JSON_SET | 完成 | M134 构造/更新 JSON；缺失的最后一级键会添加；奇数个 `JSON_OBJECT` 参数为 errno 1582 |
| CREATE DATABASE CHARACTER SET | 完成 | M114 持久化字符集/排序规则；`SHOW CREATE DATABASE` / SCHEMATA 使用目录 |
| information_schema.TABLE_CONSTRAINTS | 完成 | M119 目录 PK / UNIQUE / FK 行（`CONSTRAINT_NAME`、`TABLE_NAME`、`CONSTRAINT_TYPE`）；不含 CHECK（M147） |
| information_schema.PROCESSLIST | 完成 | M120 实时会话行（`ID` 与 `CONNECTION_ID()` 相同）；SHOW PROCESSLIST 列不变 |
| information_schema.PARAMETERS | 完成 | M121 目录视图（`SPECIFIC_NAME`、`PARAMETER_MODE`、`PARAMETER_NAME`、`DATA_TYPE`）；M132 `IN` 参数落地前为空 |
| CREATE OR REPLACE VIEW | 完成 | M124 创建或替换存储的 SELECT；同名基表为 errno 1347 |
| 文本 PREPARE / EXECUTE | 完成 | M125 会话级 `PREPARE name FROM 'sql'` / `EXECUTE` / `DEALLOCATE PREPARE`；未知名 errno 1243 |
| SAVEPOINT / ROLLBACK TO / RELEASE | 完成 | M126 命名保存点；`ROLLBACK TO` 恢复 overlay；`RELEASE` 后再 `ROLLBACK TO` 为 errno 1305 |
| WITH RECURSIVE | 完成 | M127 计数 `UNION ALL`；生成顺序；上限 1000 为 errno 3636；不是 SEARCH/CYCLE |
| INTERSECT | 完成 | M128 去重集合交集；列数不匹配为 errno 1222；不是 INTERSECT ALL / EXCEPT |
| EXCEPT / EXCEPT ALL | 完成 | M136 去重集合差；`EXCEPT ALL` 保留左侧多出来的重复行；列数不匹配为 errno 1222；不是 MINUS |
| FULL OUTER JOIN | 完成 | M137 两表 `FULL OUTER JOIN` / `FULL JOIN` 对两侧未匹配行填 NULL；必须写 `ON`；不是 USING / 自然连接 |
| VALUES 行构造器 | 完成 | M138 `VALUES ROW(...)` 顶层或 `FROM`；默认列 `column_0` 等；行宽不一致 errno 1136；`INSERT VALUES` 不变 |
| CAST / CONVERT 字符集 | 完成 | M139 `CONVERT(… USING utf8mb4)` 与 `CONVERT(…, CHAR CHARACTER SET utf8mb4)`；未知字符集 errno 1115；数值/`CAST AS CHAR` 不变 |
| 窗口 ROWS BETWEEN | 完成 | M129 排名窗口支持 `UNBOUNDED PRECEDING` / `CURRENT ROW` / `n PRECEDING` / `FOLLOWING`。M203 增加命名 `WINDOW` 和数值 `RANGE` 偏移。`GROUPS`、`EXCLUDE` 和字符串 `RANGE` 仍报错 |
| LAG / LEAD / SUM() OVER | 完成 | M135 偏移窗口（默认 1；第一个 LAG / 最后一个 LEAD 为 NULL）；按分区累计 `SUM`；不是 NTH_VALUE / RANGE |
| 事件 DISABLE ON SLAVE | 完成 | M130 持久化标志；调度器跳过；`SHOW CREATE EVENT` 重建 |
| 事务 | 完成 | `BEGIN` / `COMMIT` / `ROLLBACK`；保存点见 M126 |
| SHOW TABLES / DATABASES | 完成 | M10 元数据发现 |
| SHOW TABLE STATUS | 完成 | M87 文档化 stub；`LIKE` / 可选 `FROM` db |
| SHOW ENGINES | 完成 | M88 文档化 stub（`InnoDB` DEFAULT） |
| SHOW ENGINE INNODB STATUS | 完成 | M193 实时事务与行锁/间隙锁（`Type`/`Name`/`Status`）；未知引擎 errno 1286；不是缓冲池或互斥量计数 |
| SHOW BINARY LOGS | 完成 | M122 列出已知 `binlog.NNNNNN` 文件（`Log_name`、`File_size`）；目录缺失时为空 |
| SHOW BINLOG EVENTS | 完成 | M123 从这些文件列出真实事件（`Log_name`、`Pos`、`Event_type`、`Server_id`、`End_log_pos`、`Info`）；目录缺失时为空 |
| SHOW CHARACTER SET | 完成 | M89 文档化 stub（`utf8mb4`） |
| SHOW WARNINGS / ERRORS | 完成 | M90 文档化空列表 |
| SHOW CREATE DATABASE | 完成 | M91/M114 按库真实字符集（`utf8mb4` / 目录排序规则） |
| SHOW CREATE VIEW | 完成 | M92 由目录 SELECT 重建；M124 `CREATE OR REPLACE VIEW` 更新存储的 SELECT |
| SHOW TRIGGERS | 完成 | M93 目录行；Definer/sql_mode/字符集为 stub |
| SHOW CREATE TRIGGER | 完成 | M94 由目录重建 DDL；sql_mode/字符集为 stub |
| SHOW CREATE PROCEDURE | 完成 | M95 由目录重建 DDL；M132 `IN`；M165 `OUT`/`INOUT`；字符集为 stub |
| SHOW CREATE FUNCTION | 完成 | M96 由目录重建 DDL；空参数列表；字符集为 stub |
| SHOW PROCEDURE STATUS | 完成 | M97 目录行；Definer/时间戳/字符集为 stub |
| SHOW FUNCTION STATUS | 完成 | M98 目录行；Definer/时间戳/字符集为 stub |
| SHOW CREATE USER | 完成 | M99 由目录重建 DDL；插件名，无哈希 |
| SHOW CREATE EVENT | 完成 | M102 由目录重建 DDL；未知 errno 1539 |
| SHOW EVENTS | 完成 | M102 目录行；不匹配的 `LIKE` 为零行 |
| CREATE EVENT / DROP EVENT | 完成 | M102 目录持久化；M104–M108 调度 / DEFINER / ON COMPLETION / COMMENT；M130 `DISABLE ON SLAVE` |
| ALTER EVENT | 完成 | M103 目录调度/状态/重命名/`DO`；M106 `STARTS`/`ENDS`；M107 DEFINER / ON COMPLETION；M108 COMMENT；M130 `DISABLE ON SLAVE` |
| 事件调度器（到期 AT） | 完成 | M104 执行到期的 ENABLED `ONE TIME` `AT`；`@@event_scheduler` 为 `ON` |
| 事件调度器（`EVERY`） | 完成 | M105 下一条 COM_QUERY 首次执行，之后按 `last_executed + interval` |
| 事件调度器（`STARTS`/`ENDS`） | 完成 | M106 约束 `EVERY`；`SHOW EVENTS` Starts/Ends 来自目录 |
| 事件 DEFINER / ON COMPLETION | 完成 | M107 目录；`PRESERVE` 使 AT 执行后保留为 DISABLED |
| 事件 COMMENT | 完成 | M108 目录；`SHOW CREATE EVENT` 重建 `COMMENT '…'`；空则省略 |
| 事件 DISABLE ON SLAVE | 完成 | M130 持久化标志；调度器跳过；`SHOW CREATE EVENT` 重建；`SHOW EVENTS` Status 为 `SLAVESIDE_DISABLED` |
| information_schema.EVENTS | 完成 | M109 目录行；`LAST_EXECUTED` / `EVENT_COMMENT` 未设置时为空 |
| DESCRIBE / information_schema | 完成 | M12 表结构发现 |
| SHOW CREATE TABLE | 完成 | M13 DDL 导出 |
| 预编译语句 | 完成 | M11 `COM_STMT_*`；M125 文本 `PREPARE` / `EXECUTE` / `DEALLOCATE PREPARE` |
| COM_CHANGE_USER / COM_RESET_CONNECTION | 完成 | M51 重新认证；重置清除预编译状态 |
| COM_FIELD_LIST / 长参数 | 完成 | M52 字段列表；`COM_STMT_SEND_LONG_DATA` + `COM_STMT_RESET` |
| SHOW PROCESSLIST / COM_PROCESS_INFO | 完成 | M53 连接注册表；M120 `information_schema.PROCESSLIST` |
| 持久化、索引、兼容性测试套件 | 完成 | `cargo test -p rusql-server compat` |

## 持久化测试

```bash
cargo test -p rusql-server persistence_across_connections
```

## 故障排查

| 问题 | 处理 |
|------|------|
| 连接被拒绝 | 确认服务已启动且端口一致 |
| 认证插件错误 | 尝试 `--default-auth=mysql_native_password` |

## 存储程序与复制（P3 MVP）

- **存储过程 / 触发器 / 函数 / 事件**：`CREATE PROCEDURE … (IN x INT, OUT y INT, INOUT z INT) BEGIN … END`（M132 `IN`、M165 `OUT`/`INOUT`）、过程体局部变量 `DECLARE v INT DEFAULT 0`（M167）及 `SET v = …` / `SELECT … INTO v`、`IF`/`WHILE`/`LOOP`/`LEAVE`（M168）、游标 `DECLARE cur CURSOR FOR SELECT …` / `OPEN` / `FETCH INTO` / `CLOSE`（M169）、`IN` 用 `CALL proc(literal)`、`OUT`/`INOUT` 用 `CALL proc(@var)`（字面量 OUT/INOUT 实参 errno 1414）、过程体内的 `SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = '…', MYSQL_ERRNO = …`（M166）、`CREATE FUNCTION … RETURNS …`（`SELECT` 标量调用）、`CREATE TRIGGER` 六种行级时机（M171）：`BEFORE INSERT`/`UPDATE` 的 `SET NEW.col`；`BEFORE DELETE` 可用 `SIGNAL` 中止 DML；`AFTER INSERT`/`UPDATE`/`DELETE` 在副作用 DML 中使用 `OLD.col`/`NEW.col`）、`CREATE EVENT … ON SCHEDULE … DO …` / `ALTER EVENT`（目录；到期的一次性 `AT` 与 `EVERY` 事件在 COM_QUERY 上执行 `DO`，受 `STARTS`/`ENDS` 约束；含 `DEFINER` / `ON COMPLETION`；`DISABLE ON SLAVE` 跳过执行）、`DROP PROCEDURE` / `DROP FUNCTION` / `DROP TRIGGER` / `DROP EVENT`；元数据保存在 `{data_dir}/programs.json`。非语句级触发器、`INSTEAD OF` 或 `FOLLOWS` 排序。
- **信息模式**：`information_schema.ROUTINES`、`information_schema.TRIGGERS`、`information_schema.EVENTS`、`information_schema.TABLE_CONSTRAINTS`、`information_schema.PROCESSLIST`、`information_schema.PARAMETERS`。
- **COMMIT 写 binlog**：事务提交时将事件追加到 `{data_dir}/binlog/`。每次提交先写 `GTID_LOG_EVENT`（类型 33，来自 `{data_dir}/gtid.json`），再写 DML 事件。`INSERT` 写入 `TABLE_MAP` 再写入 `WRITE_ROWS` v2（类型 30，整行，UTF-8 单元格），与 `binlog_row_image` 取值无关。`UPDATE`/`DELETE` 写入 `TABLE_MAP` 再写入 `UPDATE_ROWS`/`DELETE_ROWS` v2（类型 31/32），带 MySQL extra-data 长度。`SET binlog_row_image = FULL|MINIMAL|NOBLOB`（默认 **FULL**，也可用 `SET GLOBAL`）保存在 `{data_dir}/binlog-row-image.json`。`MINIMAL` 的更新前镜像只含定位列，更新后镜像只含变化列，应用时其他列保持不变。`NOBLOB` 省略未变化的 BLOB/TEXT 列。非法取值 errno 1231。用 `SELECT @@binlog_row_image` 读取。v1 事件（类型 23–25）仍可应用。过大或不支持的行仍用 `QUERY_EVENT`（GTID 仅在类型 33 中）。不含 `binlog_row_value_options`。
- **复制**：`COM_BINLOG_DUMP` 在 flags `0` 时从请求位置起按事件分包（`0x00` + 事件）并保持连接，后续 COMMIT 会继续推送；空闲时按定时器发送合成 `HEARTBEAT_LOG_EVENT`（类型 27，默认 30 秒，可用 `RUSQL_MASTER_HEARTBEAT_PERIOD_SECS` 或扩展 dump 包中的 replica 周期覆盖）。heartbeat 不落盘，applier 忽略。`BINLOG_DUMP_NON_BLOCK`（`0x01`）导出当前文件后 OK（无 heartbeat）。`COM_REGISTER_SLAVE` 返回 OK；`SHOW BINARY LOGS` / `SHOW MASTER LOGS` 列出已知文件（`Log_name`、`File_size`）。`SHOW BINLOG EVENTS` 列出首个（或 `IN`）文件中的真实事件（含 `Gtid`）。`SHOW MASTER STATUS` / `SHOW BINARY LOG STATUS` 返回当前 binlog 的实时 `File` 与 `Position`（`COMMIT` DML 后 `Position` 前进）；过滤列仍为空；`Executed_Gtid_Set` 与已持久化的 `@@gtid_executed` 一致（M176）。**副本 SQL（M179）**：`CHANGE MASTER TO` / `CHANGE REPLICATION SOURCE TO` 将 host/port/user/（可选 password、log file/pos）持久化到 `{data_dir}/replica.json`（注意目录权限；密码不写日志）。`START SLAVE` / `START REPLICA` 连接源端、dump 并应用行事件（IO 与 SQL 标志分开）。`STOP SLAVE` / `STOP REPLICA` 同时停止。`SHOW SLAVE STATUS` / `SHOW REPLICA STATUS` 子集列：`Master_Host`、`Master_User`、`Master_Port`、`Slave_IO_Running`、`Slave_SQL_Running`、`Last_IO_Error`、`Last_SQL_Error`。`Executed_Gtid_Set` 与 `@@gtid_executed` 一致；`Retrieved_Gtid_Set` 仍为空。错误号：未配置 1200，运行中修改 1198，端口 0 为 1231，连不上源为 2003。SSL 副本选项忽略；`MASTER_DELAY` / auto-position 拒绝。手动提升（M177）：先 `SET GLOBAL super_read_only=ON`，再在该数据目录上 `SET GLOBAL read_only=OFF`。rusql 不会自动提升，也不会修改其他目录。半同步（M178）：在 `COM_BINLOG_DUMP` 之前 `SET @rpl_semi_sync_slave=1`，或在 dump 连接上发送半同步 ACK（`0xef`），会立刻返回 errno **1524**。持久性仍是异步 WAL。`apply_binlog_file` 从行事件还原 DML。副本上表必须已存在。已应用的 GTID 记入 `@@gtid_executed`（M176）。**Group Replication 成员（M199）**：`START GROUP_REPLICATION` / `STOP GROUP_REPLICATION` 持久化 `{data_dir}/group_replication.json`，并驱动三成员单主桩。启动后，从 `performance_schema.replication_group_members` 的 `SELECT` 返回三行 `ONLINE`（`MEMBER_ID`、`MEMBER_HOST`、`MEMBER_PORT`、`MEMBER_STATE`、`MEMBER_ROLE`、`MEMBER_VERSION`）；停止后清空。已在运行是 errno **3093**。无 XCom，不是 Oracle GR 线协议，不是 InnoDB Cluster，不是 Clone 插件行。ADR：[adr-m199-group-replication.md](architecture/adr-m199-group-replication.md)。 **Clone / 数据目录快照（M200）**：CLONE LOCAL DATA DIRECTORY = '/path'（别名 CLONE INSTANCE DATA DIRECTORY）在 WAL fsync 后把当前 --data-dir 复制到空目标目录。用该路径作为另一个 --data-dir 启动 rusql 即可为副本播种。不是已加载的 clone 插件，也不是 mysql.plugin 中的一行。远程 CLONE INSTANCE FROM 为 errno **1064**。非空目标为 errno **3869**。Clone 不加全局锁——需要一致种子时请先静默写入方。ADR：[adr-m200-clone.md](architecture/adr-m200-clone.md)。

## 开发传感器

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

## 性能基准（PERF-B1）

持久连接微基准（与 [performance-benchmark-2026-08-11.md](../en/reports/performance-benchmark-2026-08-11.md) 相同的 7 项 workload）：

```bash
cargo run -p rusql-server -- --port 3307 --data-dir ./.test-data-bench
node scripts/bench-rusql-vs-mysql.mjs --host 127.0.0.1 --port 3307 --label rusql --output target/bench-rusql.json
```

### 排序规则（M59 / M62）

`ORDER BY` 与 `WHERE =` 支持列级 `COLLATE`（`CREATE TABLE` 时指定）。默认 `utf8mb4_unicode_ci`；另支持 MySQL 8.0 默认 `utf8mb4_0900_ai_ci`。

### 会话信息函数（M65）

```sql
SELECT DATABASE(), SCHEMA(), USER(), CURRENT_USER(), VERSION();
SELECT LAST_INSERT_ID();
SELECT LAST_INSERT_ID(5);
SELECT GET_LOCK('gap_lock', 0);
SELECT RELEASE_LOCK('gap_lock');
SELECT CONNECTION_ID(), ROW_COUNT();
SELECT @@version, @@autocommit, @@character_set_client, @@collation_connection, @@sql_mode;
SELECT FOUND_ROWS();
```

`VERSION()` 返回 MySQL 8.0 兼容字符串（如 `8.0.33-rusql`）。

### LAST_INSERT_ID（M75 / M117）

```sql
CREATE TABLE t (id INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(16));
INSERT INTO t (name) VALUES ('alice');
SELECT LAST_INSERT_ID();
SELECT LAST_INSERT_ID(5);
SELECT LAST_INSERT_ID();
```

会话级：无参 `LAST_INSERT_ID()` 返回该连接上最近一次成功 `INSERT` 生成的第一个 `AUTO_INCREMENT` 值（尚无插入时为 `0`）。`LAST_INSERT_ID(expr)` 返回强制转换后的值并写入该会话，因此随后的无参调用返回同一数字。转换：四舍五入、远离零（`5.9` → `6`）；非数字 → `0`；负数按 `BIGINT UNSIGNED` 回绕。空/NULL 单元格转为 `0`（返回 `0`，不是 SQL NULL）。显式写入的 id 不更新该值。生成的 `AUTO_INCREMENT` INSERT 仍会覆盖赋值。AUTO_INCREMENT 分配不变。赋值写入 `session.last_insert_id`，因此后续 DML 的 OK 包会报告该值，直到下一次生成型 INSERT 覆盖。多余参数报错（走 i18n）。其他连接看不到该值；`COM_RESET_CONNECTION` / `COM_CHANGE_USER` 会清零。

```bash
cargo test -p rusql-executor last_insert
cargo test -p rusql-server last_insert
```

### TRUNCATE TABLE（M110）

```sql
CREATE TABLE t (id INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(16));
INSERT INTO t (name) VALUES ('alice');
TRUNCATE TABLE t;
TRUNCATE t;
INSERT INTO t (name) VALUES ('bob');
SELECT id FROM t;
```

`TRUNCATE TABLE t` 与 `TRUNCATE t` 通过堆引擎无过滤的 `delete_rows` 清空基表全部行（不是 InnoDB 表空间复用）。若表有 `AUTO_INCREMENT`，下一个生成 id 为 1（`StorageEngine::set_auto_increment` 与会话目录 `TableMeta.auto_increment_next`）。OK 包的 `affected_rows` 为 **0**（对齐 MySQL 客户端，不是删除行数）。不触发 `AFTER DELETE` 触发器。未知表 errno 1146。`information_schema` 与 SHOW 虚表（`__rusql_*`）会被拒绝。不实现 `TRUNCATE … PARTITION` / `CASCADE`。`DELETE` / `DROP TABLE` 行为不变。

```bash
cargo test -p rusql-executor truncate
cargo test -p rusql-server truncate
```

### REPLACE INTO（M111）

```sql
CREATE TABLE t (id INT PRIMARY KEY, v INT);
REPLACE INTO t VALUES (1, 10);
REPLACE INTO t VALUES (1, 20);
SELECT id, v FROM t;
```

`REPLACE INTO t VALUES (…)` 在主键为新值时插入（`affected_rows` 为 1）。单列主键冲突时先删除旧行再插入新值（`affected_rows` 为 2，旧行消失）。复合主键会被拒绝（与 M68 相同的单列限制）。普通 `INSERT` 重复主键仍为 errno 1062。`INSERT … ON DUPLICATE KEY UPDATE` 行为不变。不实现多表 REPLACE，也不处理非主键 UNIQUE 冲突。

```bash
cargo test -p rusql-executor replace
cargo test -p rusql-server replace
```

### INSERT IGNORE（M112）

```sql
CREATE TABLE t (id INT PRIMARY KEY, v INT);
INSERT INTO t VALUES (1, 10);
INSERT IGNORE INTO t VALUES (1, 99), (2, 20);
SELECT id, v FROM t ORDER BY id;
```

`INSERT IGNORE INTO t VALUES (…)` 在主键冲突时跳过该行（`affected_rows` 为实际插入行数，已有行不变）。新主键按普通插入处理。多行 `INSERT IGNORE` 插入不冲突的行并跳过重复主键。普通 `INSERT` 重复主键仍为 errno 1062。M68 `ON DUPLICATE KEY UPDATE` 与 M111 `REPLACE INTO` 行为不变。不实现非主键 UNIQUE IGNORE、sql_mode 截断 IGNORE，也不生成 `SHOW WARNINGS` 备注。

```bash
cargo test -p rusql-executor insert_ignore
cargo test -p rusql-server insert_ignore
```

### 多表 UPDATE / DELETE（M144）

```sql
CREATE TABLE a (id INT PRIMARY KEY, n INT);
CREATE TABLE b (id INT PRIMARY KEY, n INT);
INSERT INTO a VALUES (1, 0), (2, 0);
INSERT INTO b VALUES (1, 10);
UPDATE a INNER JOIN b ON a.id = b.id SET a.n = b.n;
DELETE a FROM a INNER JOIN b ON a.id = b.id;
```

两表 `INNER JOIN` 形式的 DML 只更新或删除指定目标表中的匹配行（`SET` 可从关联表读列）。未知别名/列会报错；单表 `UPDATE`/`DELETE` 不变。目标表需单列主键。不实现 `DELETE t1, t2 FROM`、`UPDATE … FROM` 或外连接 DML。mysql-diff 套件 `multi_table_dml`。

```bash
cargo test -p rusql-executor multi_update
cargo test -p rusql-executor multi_delete
cargo test -p rusql-server multi_table_dml
```

### CHECK 约束（M147）

```sql
CREATE TABLE chk (id INT PRIMARY KEY, n INT CHECK (n > 0));
INSERT INTO chk (id, n) VALUES (1, 3);
-- n = 0 的 INSERT 或 UPDATE → errno 3819（i18n）
SHOW CREATE TABLE chk;
```

列级 `CHECK (expr)` 与表级 `CONSTRAINT name CHECK (expr)` 写入 catalog/WAL。仅在 `INSERT`/`UPDATE` 时求值（不在 `SELECT`）。`SHOW CREATE TABLE` 包含 `CHECK`。`information_schema.TABLE_CONSTRAINTS` 尚未列出 CHECK。不支持 `CHECK NOT ENFORCED` 或 `ALTER TABLE … ADD CHECK`。mysql-diff 套件 `check_constraint`。

```bash
cargo test -p rusql-executor check_constraint
cargo test -p rusql-sql check_constraint
cargo test -p rusql-server check_constraint
```

### ENUM / SET 类型（M148）

```sql
CREATE TABLE es (id INT PRIMARY KEY, e ENUM('a','b'), s SET('a','b','c'));
INSERT INTO es (id, e, s) VALUES (1, 'a', 'b,a');
SELECT e, s FROM es;
-- 默认 @@sql_mode（STRICT_TRANS_TABLES）下 e = 'c' 的 INSERT → errno 1265（i18n）
SHOW CREATE TABLE es;
```

`ENUM` 与 `SET` 在堆行中保存规范成员字符串（非数字下标）。`SET` 按声明顺序排序（`'b,a'` → `'a,b'`）。严格 `sql_mode` 下非法成员报错；无 `STRICT_TRANS_TABLES` / `STRICT_ALL_TABLES` 时非法 `ENUM` 变为 `''`，未知 `SET` 成员被丢弃。不支持数字 ENUM 字面量、`FIND_IN_SET` 或完整 `sql_mode` 强制矩阵。mysql-diff 套件 `enum_set_types`。

```bash
cargo test -p rusql-executor enum_type
cargo test -p rusql-executor set_type
cargo test -p rusql-server enum_set_types
```

### DEFAULT 表达式（M149）

```sql
CREATE TABLE def_t (id INT PRIMARY KEY, n INT DEFAULT (1+2), ts DATETIME DEFAULT CURRENT_TIMESTAMP);
INSERT INTO def_t (id) VALUES (1);
SELECT id, n FROM def_t;
UPDATE def_t SET n = DEFAULT WHERE id = 1;
SHOW CREATE TABLE def_t;
```

列默认值保存在 catalog/WAL 中。`INSERT` 省略列（或值列表写 `DEFAULT`）时对字面量或括号表达式默认值求值。`UPDATE … SET col = DEFAULT` 应用 catalog 中的默认值。`CREATE TABLE` 时非法默认表达式会失败。`SHOW CREATE TABLE` 与 `DESCRIBE` 显示默认值。不支持 `ALTER TABLE … SET DEFAULT` 或 VIRTUAL 生成列上的 DEFAULT。mysql-diff 套件 `default_expr`。

```bash
cargo test -p rusql-executor default_expr
cargo test -p rusql-sql default_expr
cargo test -p rusql-server default_expr
```

### 不可见列 / 索引（M150）

```sql
CREATE TABLE inv (id INT PRIMARY KEY, n INT INVISIBLE);
INSERT INTO inv (id, n) VALUES (1, 7);
SELECT * FROM inv;
SELECT n FROM inv;
SHOW CREATE TABLE inv;
CREATE INDEX idx_n ON inv (n) INVISIBLE;
```

列上的 `INVISIBLE` 保存在 catalog/WAL（`serde(default)`）。`SELECT *` 省略不可见列；显式 `SELECT col` 仍可读取。无 `DEFAULT` 的不可见列在 `INSERT` 中必须提供值（errno 1364，i18n）；有默认值时可省略并由默认值填充。`SHOW CREATE TABLE` 包含 `INVISIBLE`。`information_schema.COLUMNS` 仍列出不可见列（与 MySQL 一致）。`CREATE INDEX … INVISIBLE` 设置 `IndexMeta.invisible`；EXPLAIN 与索引扫描跳过不可见索引。不支持 `ALTER TABLE … SET INVISIBLE`。mysql-diff 套件 `invisible_column`。

```bash
cargo test -p rusql-executor invisible_column
cargo test -p rusql-server invisible_column
```

### RANGE 表分区（M152）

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

`PARTITION BY RANGE` 在 AST 解析前由 `rusql-sql` 剥离并校验。行数据按分区堆桶存储；`INSERT` 按分区键路由；分区键等值 `SELECT` 只读一个分区；EXPLAIN 的 `Extra` 列在裁剪时显示 `partitions: p0`。不支持 HASH/LIST/KEY、子分区与 exchange。ADR：[adr-m152-range-partitioning.md](../architecture/adr-m152-range-partitioning.md)。mysql-diff 套件 `partition_range`。

```bash
cargo test -p rusql-storage partition_range
cargo test -p rusql-executor partition_range
cargo test -p rusql-server partition_range
```

### information_schema.COLUMNS 扩展（M156）

ORM 迁移工具从 `information_schema.COLUMNS` 读取 `COLUMN_KEY`、`EXTRA`、`COLUMN_DEFAULT`。rusql 在 M12 列集（`TABLE_SCHEMA` … `COLUMN_COLLATION`）之后追加这三列：

```sql
SELECT COLUMN_NAME, COLUMN_KEY, EXTRA, COLUMN_DEFAULT
FROM information_schema.COLUMNS
WHERE TABLE_NAME = 'users';
```

`COLUMN_KEY` 为主键/唯一索引/非唯一索引/外键列时分别为 `PRI`、`UNI`、`MUL`。`EXTRA` 在 catalog 有元数据时包含 `auto_increment` 与 `VIRTUAL GENERATED`。无默认值时为 SQL NULL。查询不存在的 `information_schema` **表**返回 errno 1109；按 schema 过滤且无表时返回空结果集。非完整 MySQL 8.0 `COLUMNS` 列集。mysql-diff 套件 `information_schema_columns_extra`。

```bash
cargo test -p rusql-executor information_schema_columns
cargo test -p rusql-server columns_extra
```

### RENAME TABLE 多对（M155）

MySQL 风格的多表重命名（含原子交换）：

```sql
RENAME TABLE t1 TO t1_old, t2 TO t1;
ALTER TABLE t1 RENAME TO t1_new;
```

多对 `old TO new` 原子生效：先校验再重命名，出错时所有表名不变。目标名已存在时，仅当该名也在同语句中作为源被重命名走时才允许（交换）。未知源表：errno 1146。目标冲突：errno 1050。不可重命名 `information_schema` 对象。不支持视图重命名或超出现有 `db.table` 解析的跨库重命名。mysql-diff 套件 `rename_table_multi`。

```bash
cargo test -p rusql-storage rename_table
cargo test -p rusql-executor rename_table
cargo test -p rusql-server rename_table_multi_pair
```

### CREATE TABLE LIKE / AS SELECT（M154）

ETL 与 dump 常用建表：

```sql
CREATE TABLE t2 LIKE t1;
CREATE TABLE t3 AS SELECT id, n FROM t1;
CREATE TABLE IF NOT EXISTS t2 LIKE t1;
```

`LIKE` 将列元数据（PRIMARY KEY、默认值、CHECK、VIRTUAL 生成列）复制到新空表；不复制 FOREIGN KEY、RANGE 分区或二级索引。`AS SELECT` 按查询投影创建列（类型由结果值推断）并插入所选行。未知 `LIKE` 源表为 errno 1146。目标表已存在时 `IF NOT EXISTS` 静默跳过。对视图 `LIKE` 报错（非 BASE TABLE）。不支持表空间子句或 `CREATE TABLE … AS SELECT *`。mysql-diff 套件 `create_table_like_ctas`。

```bash
cargo test -p rusql-executor create_table_like
cargo test -p rusql-executor create_table_as_select
cargo test -p rusql-server create_table_like_ctas
```

### ALTER TABLE 索引 DDL（M153）

mysqldump 常用的已有表索引变更：

```sql
ALTER TABLE t ADD INDEX idx_n (n);
ALTER TABLE t DROP INDEX idx_n;
DROP INDEX idx_n ON t;
ALTER TABLE t ADD UNIQUE (n);
```

`ADD INDEX` / `ADD UNIQUE` 与 `CREATE INDEX` / `CREATE UNIQUE INDEX` 共用目录索引。`ADD UNIQUE` 在后续 `INSERT`/`UPDATE` 上强制唯一（errno 1062，i18n）。`DROP INDEX` 删除二级索引；`DROP PRIMARY KEY` 清除目录主键标记并删除 `PRIMARY` 索引。`DROP INDEX … ON tbl` 与 `ALTER TABLE … DROP INDEX` 在 `rusql-sql` 中重写为 `ALTER TABLE … DROP CONSTRAINT`（sqlparser 0.53）。WAL 新增 `drop_index`（向后兼容）。不支持 `ALGORITHM`/`LOCK`、全文索引或 `ALTER ADD` 函数索引。mysql-diff 套件 `alter_table_index`。

```bash
cargo test -p rusql-executor alter_index
cargo test -p rusql-sql alter_index
```

### 函数索引（M151）

`CREATE TABLE … INDEX ((expr))` 或 `CREATE INDEX idx ON t ((expr))`。MVP 每条索引一个表达式：列名、整数字面量、括号及 `+` `-` `*` `/`。未知函数在 DDL 时报错（i18n）。`INSERT` 维护索引键；`WHERE expr = 常量` 使用索引（EXPLAIN `type=ref`）。表内联索引在解析时剥离，并在同一请求中于建表后立即创建。不支持降序函数索引、表达式前缀/范围扫描或多表达式索引。mysql-diff 套件 `functional_index`。

```bash
cargo test -p rusql-storage functional_index
cargo test -p rusql-planner functional_index
cargo test -p rusql-server functional_index
```

### VIRTUAL 生成列（M146）

```sql
CREATE TABLE gc (id INT PRIMARY KEY, n INT, g INT AS (n + 1) VIRTUAL);
INSERT INTO gc (id, n) VALUES (1, 4), (2, 10);
SELECT id, n, g FROM gc ORDER BY id;
SHOW CREATE TABLE gc;
```

VIRTUAL 生成列在 catalog/WAL 中保存 `AS (expr)`；`SELECT` 时计算，堆行不存生成值。`SHOW CREATE TABLE` 重建 `AS (expr) VIRTUAL`。对生成列显式 `INSERT`/`UPDATE` 为 errno 3105（i18n）。`INSERT` 可省略生成列。`STORED` / `PERSISTENT` 生成列报错（i18n）。不实现完整 MySQL 生成表达式内置函数。mysql-diff 套件 `generated_column_virtual`。

```bash
cargo test -p rusql-executor generated_column
cargo test -p rusql-storage generated_column
cargo test -p rusql-server generated_column_virtual
```

### EXPLAIN FORMAT=JSON 桩（M145）

```sql
CREATE TABLE t (id INT PRIMARY KEY, k INT);
CREATE INDEX idx_k ON t (k);
EXPLAIN FORMAT=JSON SELECT * FROM t WHERE id = 1;
EXPLAIN SELECT * FROM t WHERE id = 1;
```

`EXPLAIN FORMAT=JSON` 返回单列 `EXPLAIN`，单元格为 JSON（文档化桩，非完整 MySQL 8.0 优化器树）：

- 顶层必须有 `query_block`
- `query_block.select_id`、`query_block.select_type`
- `query_block.table.table_name`、`query_block.table.access_type`（与 M49 文本 `EXPLAIN` 的 `type` 列一致）
- 可选 `query_block.table.key`、`query_block.table.rows_examined_per_scan`

普通文本 `EXPLAIN` 不变。`EXPLAIN ANALYZE` / `VERBOSE` / `QUERY PLAN` 仍报错。不实现 `cost_info`、JSON 中的复杂连接树或 `EXPLAIN FOR CONNECTION`。mysql-diff 套件 `explain_json` 使用 `compare_output: false`。

```bash
cargo test -p rusql-executor explain_json
cargo test -p rusql-server explain_json
```

### ANALYZE TABLE 直方图（M204）

`ANALYZE TABLE t` 扫描表，在目录行上保存行数和一小段数值直方图（最多四个整数列，每列最多八个桶）。返回列是 `Table`、`Op`、`Msg_type`、`Msg_text`，其中 `Msg_text` 为 `OK`。

```sql
ANALYZE TABLE t;
EXPLAIN SELECT * FROM t WHERE n BETWEEN 1 AND 50;
```

索引列上的 `column BETWEEN low AND high`，`EXPLAIN` 会使用这份直方图。重叠桶覆盖的行数超过一半时，计划是 `type=ALL`（全表扫描）。落在直方图之外的范围仍是索引上的 `type=range`。这些桶是 rusql 的子集，不是 MySQL 的直方图编码，也不会写 InnoDB 的 `rec_per_key`。

```bash
cargo test -p rusql-planner histogram
cargo test -p rusql-executor analyze_table
```

### 哈希连接（M205）

两表 `INNER JOIN` 在 `左行数 * 右行数` 比建哈希表再探测（`左行数 + 右行数`，再加一点余量）更差时使用哈希连接。`EXPLAIN` 的 `Extra` 列写 `Using hash join`。结果行顺序与嵌套循环相同：先按左表行序，匹配的右表行按扫描顺序。较小的连接仍走嵌套循环。`LEFT` / `RIGHT` / `FULL` 仍走嵌套循环。没有 grace-hash 落盘，也不改变隔离级别。

```bash
cargo test -p rusql-planner hash_join
cargo test -p rusql-executor hash_join
```

### 临时表（M206）

`CREATE TEMPORARY TABLE mem (id INT) ENGINE=MEMORY` 只对创建它的那条连接可见。`INSERT` 和 `SELECT` 用的是这张私有表。另一条连接看不到 `mem`。客户端断开后，这张表消失。`ENGINE=InnoDB`（或不写 `ENGINE`）仍是默认，`SHOW CREATE TABLE` 打印 `ENGINE=InnoDB`。`ENGINE=foo` 是 errno **1286**。`SHOW TABLE STATUS` 的 Engine 列是同一个名字。rusql 不实现 MyISAM，也不写 `.ibd` 文件。在已经打开的事务里创建临时表不在这一片里；请用自动提交。

```bash
cargo test -p rusql-executor temp_engine
cargo test -p rusql-server temp_engine
```

### INSERT … SET（M143）

```sql
CREATE TABLE t (id INT PRIMARY KEY, n INT);
INSERT INTO t SET id=1, n=2;
SELECT id, n FROM t;
```

`INSERT INTO t SET col=expr, …` 等价于单行 `INSERT INTO t (col, …) VALUES (expr, …)`。未知列错误与列清单 `INSERT` 相同（消息含 `Unknown column`）；重复主键为 errno 1062。`INSERT IGNORE … SET` 与 `INSERT IGNORE … VALUES` 一样跳过主键冲突。M68 `INSERT … SELECT`、`ON DUPLICATE KEY UPDATE` 与 M111 `REPLACE INTO` 不变。不是多表 INSERT。mysql-diff 套件 `insert_set`。

```bash
cargo test -p rusql-sql insert_set
cargo test -p rusql-executor insert_set
cargo test -p rusql-server insert_set
```

### SUBSTRING / ROUND / DATE_ADD（M113）

```sql
SELECT SUBSTRING('abc', 1, 2);
SELECT SUBSTR('abc', 1, 2);
SELECT ROUND(1.4);
SELECT ROUND(1.5);
SELECT DATE_ADD('2026-01-01', INTERVAL 1 DAY);
```

`SUBSTRING`/`SUBSTR` 为 MySQL 1-based（`SUBSTRING('abc', 1, 2)` → `ab`）。`SUBSTRING(s, pos)` 取到字符串末尾；负的 `pos` 从末尾计数。`ROUND(x)` 与 `ROUND(x, d)` 采用**远离零的四舍五入**（因此 `ROUND(1.5)` 为 `2`，不是银行家舍入）；数值按 `f64` 解析。`DATE_ADD`/`ADDDATE` 接受 `INTERVAL n {SECOND|MINUTE|HOUR|DAY|WEEK|MONTH|YEAR}`。仅日期输入加上 `DAY`/`WEEK`/`MONTH`/`YEAR` 返回 `YYYY-MM-DD`（因此 `DATE_ADD('2026-01-01', INTERVAL 1 DAY)` 为 `2026-01-02`）；否则返回 `YYYY-MM-DD HH:MM:SS`。`MONTH`/`YEAR` 沿用 M105 的 30/365 天近似，不是日历月。`TRIM` / `REPLACE` / `SUBSTRING_INDEX` 见 M141。`JSON_EXTRACT` 见 M115。`JSON_UNQUOTE` / `->` / `->>` 见 M133。`JSON_OBJECT` / `JSON_ARRAY` / `JSON_SET` 见 M134。`UUID()` 见 M116。`LAST_INSERT_ID(expr)` 见 M117。`GET_LOCK` 见 M118。

### DATE_SUB / DATEDIFF / DATE_FORMAT（M140）

```sql
SELECT DATE_SUB('2026-01-02', INTERVAL 1 DAY);
SELECT DATEDIFF('2026-01-02', '2026-01-01');
SELECT DATE_FORMAT('2026-01-02', '%Y-%m-%d');
```

`DATE_SUB`/`SUBDATE` 与 M113 `DATE_ADD` 规则一致（INTERVAL 单位、仅日期 vs 日期时间输出、`MONTH`/`YEAR` 30/365 天近似）。`DATEDIFF(expr1, expr2)` 按**日期部分**返回整天差（忽略时间）。`DATE_FORMAT` 仅支持 **`%Y`**、**`%m`**、**`%d`**、**`%H`**、**`%i`**、**`%s`** 与 **`%%`**；其他 `%` 说明符报错。`STR_TO_DATE('2007-10-09','%Y-%m-%d')` 返回 `2007-10-09`。`FORMAT(11.67,1,'sk_SK')` 返回 `11,7`。`SELECT NO_SUCH_FUNC(1)` 返回 errno 1305。不含 `TIMESTAMPDIFF` 或完整 MySQL 格式词表。

```bash
cargo test -p rusql-executor date_sub
cargo test -p rusql-server date_pack
```

### TRIM / REPLACE / SUBSTRING_INDEX（M141）

```sql
SELECT TRIM('  a  ');
SELECT TRIM(LEADING 'x' FROM 'xxa');
SELECT LTRIM('  a');
SELECT RTRIM('a  ');
SELECT REPLACE('abc', 'b', 'x');
SELECT SUBSTRING_INDEX('a.b.c', '.', 2);
SELECT SUBSTRING_INDEX('a.b.c', '.', -2);
```

单参数 `TRIM` 去掉首尾空白（rusql 可移植子集使用 Unicode 空白）。`TRIM([BOTH | LEADING | TRAILING] remstr FROM str)` 从指定侧去掉 `remstr` 中出现的任意字符。`LTRIM` / `RTRIM` 默认去空白；可选第二参数指定要去掉的字符集（同 MySQL）。`REPLACE(str, from, to)` 替换所有 `from`；空 `from` 返回原字符串。`SUBSTRING_INDEX(str, delim, count)` 取按 `delim` 分割的前 `count` 段（`count` 为负时从右侧取 `|count|` 段）。`count` 为 0 或空分隔符返回空字符串。不是 `REGEXP` / `RLIKE`，也不是 SQL `INSERT(str, pos, len, new)` 函数。

```bash
cargo test -p rusql-executor trim
cargo test -p rusql-executor replace_fn
cargo test -p rusql-executor substring_index
cargo test -p rusql-server string_pack
node scripts/mysql-diff.mjs --suite string_pack   # Docker MySQL 8.0
```

### GREATEST / LEAST（M142）

```sql
SELECT GREATEST(1, 3, 2);
SELECT LEAST(1, 3, 2);
SELECT GREATEST(1, NULL);
SELECT GREATEST('10', 2);
```

`GREATEST` / `LEAST` 需要两个或更多表达式，返回最大或最小值。任一参数为 SQL NULL 则结果为 NULL（默认 `sql_mode`；未实现 `HIGH_NOT_PRECEDENCE` / `IGNORE` 等 NULL 模式）。少于两个参数为 errno 1582。全为数字字面量时按数值比较；带引号的字符串字面量与数字字面量混用时按字符串比较（MySQL 8.0）；纯字符串字面量列表也按字符串比较。不是窗口函数或聚合 `MIN`/`MAX`。

```bash
cargo test -p rusql-executor greatest_least
cargo test -p rusql-server greatest_least
node scripts/mysql-diff.mjs --suite greatest_least   # Docker MySQL 8.0
```

```bash
cargo test -p rusql-executor substring
cargo test -p rusql-executor round
cargo test -p rusql-executor date_add
cargo test -p rusql-server substring
```

### CREATE DATABASE CHARACTER SET（M114）

```sql
CREATE DATABASE gap_cs CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
CREATE DATABASE gap_cs2 CHARSET utf8mb4 COLLATE utf8mb4_0900_ai_ci;
CREATE DATABASE gap_def DEFAULT CHARACTER SET utf8mb4;
SHOW CREATE DATABASE gap_cs;
SELECT SCHEMA_NAME, DEFAULT_CHARACTER_SET_NAME, DEFAULT_COLLATION_NAME
  FROM information_schema.SCHEMATA;
```

`CREATE DATABASE … CHARACTER SET … COLLATE …` 会持久化每个库的字符集/排序规则。`CHARSET` 为同义词；任一子句前的 `DEFAULT` 可选。省略子句时保持 rusql 默认值（`utf8mb4` / `utf8mb4_unicode_ci`）。支持的排序规则为 `utf8mb4_unicode_ci` 与 `utf8mb4_0900_ai_ci`。未知字符集为 errno 1115；未知排序规则为 errno 1273。`SHOW CREATE DATABASE` / `SHOW CREATE SCHEMA` 使用目录（M91 列名不变）。`information_schema.SCHEMATA` 还包含 `CATALOG_NAME`，每个库的值都是 `def`。`SQL_PATH` 和 `DEFAULT_ENCRYPTION` 仍然是未知列。这不是 `ALTER DATABASE … CHARACTER SET`，也不覆盖全部 MySQL 字符集。

```bash
cargo test -p rusql-sql create_database
cargo test -p rusql-storage create_database
cargo test -p rusql-executor create_database
cargo test -p rusql-server create_database
```

### JSON_EXTRACT（M115）

```sql
SELECT JSON_EXTRACT('{"a":1}', '$.a');
SELECT JSON_EXTRACT('{"a":1}', '$.nope');
SELECT JSON_EXTRACT('{"a":{"b":2}}', '$.a.b');
```

`JSON_EXTRACT(json, path)` 支持 `$.key` 与嵌套 `$.a.b`。`SELECT JSON_EXTRACT('{"a":1}', '$.a')` 返回 MySQL 8.0 的不带引号 `1`（JSON 数字，不是带引号字符串）。缺失路径为 SQL NULL（空单元格），不是错误。非法 JSON 为 errno 3141（`ER_INVALID_JSON_TEXT`），消息走 i18n。行内 JSON/TEXT 单元格可用同样方式提取。`->` / `->>` 与 `JSON_UNQUOTE` 见 M133。构造函数与 `JSON_SET` 见 M134。这不是 `JSON_TABLE` 或完整 JSONPath。M113 内置函数不变。

```bash
cargo test -p rusql-executor json_extract
cargo test -p rusql-server json_extract
```

### JSON_UNQUOTE / -> / ->>（M133）

```sql
SELECT JSON_UNQUOTE(JSON_EXTRACT('{"a":"x"}', '$.a'));
SELECT col->'$.a', col->>'$.a' FROM t;
```

`JSON_UNQUOTE(json)` 去掉 JSON 字符串的引号：`SELECT JSON_UNQUOTE(JSON_EXTRACT('{"a":"x"}', '$.a'))` 返回 `x`。非引号文本原样返回。`col->'$.a'` 等同 `JSON_EXTRACT(col, '$.a')`（JSON 字符串保持带引号）。`col->>'$.a'` 等同 `JSON_UNQUOTE(JSON_EXTRACT(col, '$.a'))`。路径为 M115 的 `$.key` / `$.a.b` 子集。缺失路径为 SQL NULL。非法 JSON 为 errno 3141（消息走 i18n）。M115 的 `JSON_EXTRACT` 不变。构造函数与 `JSON_SET` 见 M134。不是 `JSON_TABLE` 或完整 JSONPath。

```bash
cargo test -p rusql-sql json_unquote
cargo test -p rusql-executor json_unquote
cargo test -p rusql-server json_unquote
```

### JSON_OBJECT / JSON_ARRAY / JSON_SET（M134）

```sql
SELECT JSON_OBJECT('a', 1, 'b', 'x');
SELECT JSON_ARRAY(1, 'x');
SELECT JSON_SET('{"a":1}', '$.b', 2);
SELECT JSON_SET('{"a":1}', '$.a', 2);
SELECT JSON_SET('{}', '$.a', 1);
```

`JSON_OBJECT` / `JSON_ARRAY` 构造 JSON 文档。`SELECT JSON_OBJECT('a', 1, 'b', 'x')` 返回 MySQL 形态的 `{"a": 1, "b": "x"}`。`SELECT JSON_ARRAY(1, 'x')` 返回 `[1, "x"]`。`JSON_SET(doc, path, val)` 在父对象存在时添加缺失的最后一级键（`JSON_SET('{}', '$.a', 1)` → `{"a": 1}`），或替换已有键。父路径缺失的嵌套路径与 MySQL 8.0 一样是空操作（`JSON_SET('{}', '$.a.b', 1)` → `{}`）。路径为 M115 的 `$.key` / `$.a.b` 子集。奇数个 `JSON_OBJECT` 参数以及不完整的 `JSON_SET` 成对参数为 errno 1582。对象键为 NULL 时为 errno 3158。非法 JSON 文档为 errno 3141（消息走 i18n）。不是 `JSON_REPLACE` / `JSON_REMOVE` / `JSON_TABLE` 或完整 JSONPath。

```bash
cargo test -p rusql-executor json_object
cargo test -p rusql-server json_set
```

### UUID（M116）

```sql
SELECT UUID();
```

`SELECT UUID()` 返回一个 36 字符、带连字符的十六进制单元格（`8-4-4-4-12`）。同一连接上两次调用不相等。多余参数报错（走 i18n）。rusql 生成 RFC 4122 **第 4 版**（随机）标识；MySQL 8.0 的 `UUID()` 是基于时间的第 1 版，因此十六进制文本不会与 Docker MySQL 对齐（`mysql-diff` 套件 `uuid` 使用 `compare_output: false`）。不实现 `UUID_TO_BIN`、`BIN_TO_UUID`、`UUID_SHORT`、`SYS_GUID`。M115 的 `JSON_EXTRACT` 与 M113 内置函数不变。

```bash
cargo test -p rusql-executor uuid
cargo test -p rusql-server uuid
```

### GET_LOCK / RELEASE_LOCK（M118）

```sql
SELECT GET_LOCK('gap_lock', 0);
SELECT GET_LOCK('gap_lock', 0);
SELECT RELEASE_LOCK('gap_lock');
```

`GET_LOCK(name, timeout)` 是按名称的进程级劝告锁。超时 `0` 为非阻塞：本连接获得（或已持有）该名称时为 `1`，另一连接持有时为 `0`。`timeout > 0` 最多等待该秒数（负超时则一直等到空闲），获得为 `1`、超时为 `0`。`RELEASE_LOCK(name)` 在持有者上返回 `1` 并释放该名称（并唤醒等待者）；若由其他会话持有则返回 `0`；若该名称未被锁定则返回 SQL NULL。`IS_FREE_LOCK(name)` 空闲为 `1`、已占用为 `0`。`IS_USED_LOCK(name)` 返回持有者连接 id，空闲时为 SQL NULL。同一会话对已持有名称再次 `GET_LOCK` 仍返回 `1`。断开连接、`COM_RESET_CONNECTION` 与 `COM_CHANGE_USER` 会释放该会话持有的锁。名称为 NULL 或空字符串时为 errno 3057。名称超过 64 字节为 errno 1470。这不是 InnoDB 行锁 / `FOR UPDATE` 等待（M157）。M117 `LAST_INSERT_ID(expr)`、M116 `UUID()`、M115 `JSON_EXTRACT` 不变。

```bash
cargo test -p rusql-executor get_lock
cargo test -p rusql-server get_lock
```

### CONNECTION_ID / ROW_COUNT（M76）

```sql
SELECT CONNECTION_ID();
INSERT INTO t (id, name) VALUES (1, 'alice');
SELECT ROW_COUNT();
SELECT id FROM t;
SELECT ROW_COUNT();
```

`CONNECTION_ID()` 是本会话握手时的线程 id（与 `SHOW PROCESSLIST` 的 `Id` 相同）。`ROW_COUNT()` 是该连接上最近一次 `INSERT`/`UPDATE`/`DELETE` 的受影响行数；在 `SELECT`（或任何结果集语句）之后为 `-1`。连接之间互不可见；`COM_RESET_CONNECTION` / `COM_CHANGE_USER` 会将 `ROW_COUNT()` 重置为 `-1`。`FOUND_ROWS()` / `SQL_CALC_FOUND_ROWS` 见 M78。

```bash
cargo test -p rusql-executor connection_id
cargo test -p rusql-executor row_count
cargo test -p rusql-server connection_id
cargo test -p rusql-server row_count
```

### 会话变量（M77 / M79 / M80 / M81 / M82 / M83 / M84）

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

面向客户端/ORM 探测的文档化 stub 集合。`@@version` 与 `VERSION()` 相同（`8.0.33-rusql`）。默认 `@@autocommit` 为 `1`。字符集变量返回 `utf8mb4`。`@@collation_connection` 为 `utf8mb4_0900_ai_ci`。`@@sql_mode` 为类 MySQL 8.0 的模式字符串。`ONLY_FULL_GROUP_BY` 在选择列未分组时返回 errno 1055。`NO_ZERO_DATE` 对零 `DATE` 返回 errno 1292。`HIGH_NOT_PRECEDENCE` 把 `NOT a BETWEEN` 解析成 `(NOT a) BETWEEN`。`SET sql_mode=default` 恢复该默认字符串。连接器握手 stub：`@@auto_increment_increment` 为 `1`；`@@time_zone` 为 `SYSTEM`；`@@system_time_zone` 为 `UTC`（非主机时区）；`@@transaction_isolation` / `@@tx_isolation` 为 `REPEATABLE-READ`；`@@max_allowed_packet` 为 `67108864`；`@@license` 为 `GPL`；`@@event_scheduler` 为 `ON`（只读）。`@@gtid_executed`（M176）为 `{data_dir}/gtid.json` 中已执行 GTID 集（MySQL 形 `uuid:interval` 文本；全新服务器为空字符串；仅 GLOBAL / 只读 — `@@session.gtid_executed` 为 errno 1238）。对本集合中其他 stub，`@@session.var` 与 `@@var` 等价（`@@global.gtid_executed` 与裸 `@@gtid_executed` 相同）。未知名称返回 errno 1193。`SHOW VARIABLES` / `SHOW SESSION VARIABLES` 列出 stub 目录（`Variable_name`、`Value`），含该连接上的 `SET` 覆盖；`SHOW GLOBAL VARIABLES` 保持文档化默认值（`gtid_executed` 除外，由引擎提供）。`LIKE` 过滤该集合；不匹配的模式返回空结果。这不是完整的 MySQL 8.0 目录。

`SET @@var`、`SET @@session.var`、`SET SESSION var` 与 `SET var` 在该连接内存中持久化（不写 WAL）。设置 `transaction_isolation` 同时更新 `tx_isolation`（反之亦然）。`COM_RESET_CONNECTION` 与 `COM_CHANGE_USER` 恢复文档化默认值。`SET GLOBAL` 被拒绝（errno 1229）。只读 stub `version`、`version_comment`、`license`、`system_time_zone`、`event_scheduler`、`gtid_executed` 拒绝 SET（errno 1238）。autocommit 的 DML 引擎行为不变（仍为自动提交）。

`SET NAMES charset [COLLATE collation]` 覆盖 `@@character_set_client` / `connection` / `results`（不改变数据包编码）。`utf8mb4` 且无 `COLLATE` 时将 `@@collation_connection` 设为 `utf8mb4_0900_ai_ci`。`SET NAMES DEFAULT` 恢复这些 stub。`SET CHARACTER SET charset` 与 `SET CHARSET charset` 在本覆盖语义上是 `SET NAMES` 的别名。`SET @foo = expr` 后在该连接上 `SELECT @foo` 返回该值；`SELECT @foo := expr` 赋值并返回该值。未赋值用户变量为空单元格（NULL）。

`SET TRANSACTION ISOLATION LEVEL …` 与 `SET SESSION TRANSACTION ISOLATION LEVEL …` 以连字符名称覆盖 `@@transaction_isolation` / `@@tx_isolation`（`READ-COMMITTED`、`REPEATABLE-READ`、`SERIALIZABLE`、`READ-UNCOMMITTED`）。rusql 将两种形式视为同一内存会话覆盖（不做 MySQL 的“仅下一事务”作用域）。显式事务（`BEGIN` … `COMMIT`）默认 **REPEATABLE READ** 快照；**READ COMMITTED** 下同一事务内每条语句会看到其他连接自上一语句以来已提交的行。`READ UNCOMMITTED` 仍映射为快照语义（无脏读）。**SERIALIZABLE**（M159）保留 RR 快照，并对基表 plain `SELECT` 在返回行上隐式 **`FOR UPDATE`**（返回行上的行锁；PK **范围**扫描另加间隙锁 — M161）。`SET GLOBAL TRANSACTION` 被拒绝（errno 1229）。`SET TRANSACTION READ ONLY` / `READ WRITE` 为空操作。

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

### SELECT … FOR UPDATE（M85 / M157）

```sql
BEGIN;
SELECT id FROM t WHERE id = 1 FOR UPDATE;
-- 另一连接：UPDATE t SET name = 'x' WHERE id = 1;  -- 等待 COMMIT 或超时
COMMIT;
```

M85 语法仍接受（`FOR SHARE`、`LOCK IN SHARE MODE`、`FOR UPDATE NOWAIT`、`FOR UPDATE SKIP LOCKED`）。对**单列 PRIMARY KEY** 表，`SELECT … FOR UPDATE` 在返回行上持有排他行锁，直至 `COMMIT`/`ROLLBACK`（或 autocommit 语句结束）。在 **REPEATABLE READ** 或 **SERIALIZABLE** 下，**PK 范围**谓词（`WHERE id BETWEEN …`，或 `id >= … AND id <= …`）另加该区间**间隙锁**（M161）：其他连接向区间内 **INSERT** 主键会阻塞，直至持有者结束或 `innodb_lock_wait_timeout`（默认 50；`SET SESSION innodb_lock_wait_timeout = N`）返回 errno **1205**（i18n）。**READ COMMITTED** 不加间隙锁。第二连接对同一行的 `UPDATE`（或 `FOR UPDATE`）与 M157 相同阻塞。相互等待（含间隙等待）时 rusql 检测死锁（M160）：较新连接（环内较高 connection id）得到 errno **1213**（i18n）且事务回滚。**SERIALIZABLE**（M159）下 plain `SELECT` 对扫描行隐式 `FOR UPDATE`；PK 范围扫描同样加间隙锁。`FOR SHARE` 尚不锁行；`NOWAIT`/`SKIP LOCKED` 尚不改变等待行为（M157 范围）。劝告锁 `GET_LOCK` 见 M118。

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

### SHOW TABLE STATUS（M87）

```sql
SHOW TABLE STATUS;
SHOW TABLE STATUS LIKE 't%';
SHOW TABLE STATUS LIKE 'no_such%';
SHOW TABLE STATUS FROM rusql;
```

当前库每张表一行（`Name` 集合与 `SHOW TABLES` 相同），列形与 MySQL 接近：`Name`、`Engine`、`Version`、`Row_format`、`Rows`、`Avg_row_length`、`Data_length`、`Max_data_length`、`Index_length`、`Data_free`、`Auto_increment`、`Create_time`、`Update_time`、`Check_time`、`Collation`、`Checksum`、`Create_options`、`Comment`。`Engine` 为文档化 stub `InnoDB`；`Version` 为 `10`；`Row_format` 为 `Dynamic`；`Rows` 为堆行数；有自增列时 `Auto_increment` 跟随表计数器；`Collation` 为 `utf8mb4_unicode_ci`。其余数值/时间/注释单元格为 `0` 或空（不是 InnoDB 表空间统计）。`LIKE` 按 `Name` 过滤；不匹配的模式返回空结果。可选 `FROM`/`IN` 列出另一个已存在的数据库。M86 的 `SHOW STATUS` 行为不变。未实现 `WHERE` 过滤。`SHOW ENGINE INNODB STATUS` 为 M193 事务/锁快照。

```bash
cargo test -p rusql-sql table_status
cargo test -p rusql-executor table_status
cargo test -p rusql-server table_status
```

### SHOW ENGINES（M88）

```sql
SHOW ENGINES;
SHOW STORAGE ENGINES;
```

面向客户端/GUI 探测的文档化 stub 目录（`Engine`、`Support`、`Comment`、`Transactions`、`XA`、`Savepoints`）：`InnoDB`（`DEFAULT`，与 M87 `SHOW TABLE STATUS` 一致）、`MEMORY`、`MyISAM`、`PERFORMANCE_SCHEMA`（`YES`）。注释与 YES/NO 标志为常量；rusql 不切换存储引擎。这不是完整的 MySQL 8.0 插件列表。M87 的 `SHOW TABLE STATUS` 与 M86 的 `SHOW STATUS` 行为不变。未实现 `ENGINE=` 切换。`SHOW ENGINE INNODB STATUS` 为 M193 事务/锁快照（不是缓冲池或互斥量统计）。

```bash
cargo test -p rusql-sql show_engines
cargo test -p rusql-executor show_engines
cargo test -p rusql-server show_engines
```

### SHOW ENGINE INNODB STATUS（M193）

```sql
BEGIN;
SELECT id FROM t WHERE id = 1 FOR UPDATE;
SHOW ENGINE INNODB STATUS;
COMMIT;
```

返回一行，列形与 MySQL 接近：`Type`、`Name`、`Status`。`Type` 为 `InnoDB`（兼容名，不是 Oracle InnoDB）。`Name` 为空。`Status` 以 `INNODB MONITOR OUTPUT` 开头，然后是 `TRANSACTIONS` 与 `LOCKS` 两节。打开的 `BEGIN`（或因此打开事务的 `SAVEPOINT`）会增加 `---TRANSACTION {id}, ACTIVE` 和 `MySQL thread id {connection_id}`。该事务持有的行锁写作 `RECORD LOCK`，间隙锁写作 `GAP LOCK`。`COMMIT`、`ROLLBACK`、重置连接和断开连接会去掉该连接。没有显式事务时，这两节在头部下为空。没有缓冲池小节，也没有互斥量计数。未知引擎名（包括 `SHOW ENGINE MUSQL STATUS`）为 errno 1286（`ER_UNKNOWN_STORAGE_ENGINE`）。未实现 `SHOW ENGINE … MUTEX` 与 `SHOW ENGINE PERFORMANCE_SCHEMA STATUS`。M88 的 `SHOW ENGINES` 行为不变。`information_schema.INNODB_TRX` 与 `INNODB_LOCKS` 见下一节。ADR：[adr-m193-innodb-status.md](architecture/adr-m193-innodb-status.md)。

```bash
cargo test -p rusql-sql engine_innodb
cargo test -p rusql-executor innodb_status_live
cargo test -p rusql-server show_engine_innodb_status
```

### `information_schema.INNODB_*`（M194）

```sql
BEGIN;
SELECT id FROM t WHERE id = 1 FOR UPDATE;
SELECT TRX_ID, TRX_STATE, TRX_MYSQL_THREAD_ID FROM information_schema.INNODB_TRX;
SELECT LOCK_ID, LOCK_MODE, LOCK_DATA FROM information_schema.INNODB_LOCKS;
COMMIT;
```

两张虚拟表。`SELECT` 与 `SELECT *` 返回零行或多行。不是 errno **1146**。不写入目录，也不写入 WAL。字母大小写无关（`information_schema.innodb_trx` 是同一张表）。

| 表 | 行 | 列（`SELECT *` 顺序） |
|----|----|------------------------|
| `INNODB_TRX` | 每个显式事务一行（`BEGIN`，或因此打开事务的 `SAVEPOINT`）。`COMMIT`、`ROLLBACK`、重置连接和断开连接会去掉它。自动提交语句不会留在列表里。 | `TRX_ID`、`TRX_STATE`、`TRX_STARTED`、`TRX_REQUESTED_LOCK_ID`、`TRX_WAIT_STARTED`、`TRX_MYSQL_THREAD_ID`、`TRX_QUERY`、`TRX_ROWS_LOCKED`、`TRX_ROWS_MODIFIED`、`TRX_ISOLATION_LEVEL` |
| `INNODB_LOCKS` | 这些事务持有的每个行锁或间隙锁一行。 | `LOCK_ID`、`LOCK_TRX_ID`、`LOCK_MODE`、`LOCK_TYPE`、`LOCK_TABLE`、`LOCK_INDEX`、`LOCK_SPACE`、`LOCK_PAGE`、`LOCK_REC`、`LOCK_DATA` |

`TRX_ID` 与 `SHOW ENGINE INNODB STATUS` 中的 `---TRANSACTION {id}` 是同一个十进制数。`TRX_STATE` 为 `RUNNING`。`TRX_MYSQL_THREAD_ID` 是连接 id。`TRX_ROWS_LOCKED` 统计行锁。`TRX_ROWS_MODIFIED` 为 `0`。`TRX_STARTED`、`TRX_REQUESTED_LOCK_ID`、`TRX_WAIT_STARTED`、`TRX_QUERY`、`TRX_ISOLATION_LEVEL` 为 SQL NULL。`LOCK_ID` 为 `rusql:{trx_id}:{ordinal}`（不是 InnoDB 的 `trx:space:page:heap`）。`LOCK_MODE` 为 `X` 或 `X,GAP`。`LOCK_TYPE` 为 `RECORD`。`LOCK_DATA` 是主键，间隙锁则为 `{low}/{high}`（开区间边界为 `-`）。`LOCK_INDEX`、`LOCK_SPACE`、`LOCK_PAGE`、`LOCK_REC` 为 SQL NULL。

其余 `INNODB_*` 名字都是 errno **1146**，包括 `INNODB_LOCK_WAITS`、`INNODB_SYS_TABLES`、`INNODB_SYS_*`、`INNODB_METRICS`、`INNODB_BUFFER_PAGE` 和 `INNODB_TABLES`。不在列清单中的名字，包括 `TRX_WEIGHT`，是 errno **1054**。`root` 可以 `SELECT`。其他账户需要该表上的 `SELECT`（errno **1142**）。`INSERT` / `UPDATE` / `DELETE` 是 errno **1146**。MySQL 8.0 已移除 `INNODB_LOCKS`；rusql 仍然应答。这不是 InnoDB 表空间，也不完成 MySQL 8.0 兼容。ADR：[adr-m194-innodb-schema.md](architecture/adr-m194-innodb-schema.md)。

```bash
cargo test -p rusql-executor innodb_trx
cargo test -p rusql-server innodb_trx
```

### SHOW BINARY LOGS（M122）

```sql
SHOW BINARY LOGS;
SHOW MASTER LOGS;
```

列出已知 `{data_dir}/binlog/binlog.NNNNNN` 文件，列形为 MySQL 的 `Log_name`、`File_size`。服务端已打开 binlog（M56–M74）时包含当前文件（打开后为 `binlog.000001`）；`File_size` 为磁盘文件长度。缺少 binlog 目录（内存引擎 / 无文件）时为文档化空列表，不是不支持的语句错误，也不是 MySQL errno 1381。`SHOW MASTER LOGS` 为 MySQL 同义语句。不宣称 mysqlbinlog 工具兼容。`SHOW ENGINES` 行为不变。

```bash
cargo test -p rusql-sql binary_log
cargo test -p rusql-executor binary_log
cargo test -p rusql-server binary_log
```

### SHOW MASTER STATUS（M175）/ @@gtid_executed（M176）

```sql
SHOW MASTER STATUS;
SHOW BINARY LOG STATUS;  -- MySQL 8.4+ 同义语句
SELECT @@gtid_executed;
SELECT @@global.gtid_executed;
SHOW GLOBAL VARIABLES LIKE 'gtid_executed';
```

返回一行，列名为 MySQL 的 `File`、`Position`、`Binlog_Do_DB`、`Binlog_Ignore_DB`、`Executed_Gtid_Set`。`File` 为当前 `binlog.NNNNNN`；`Position` 为该文件末尾偏移（与内存 binlog writer 在最后一个完整事件之后一致）。执行 `SHOW MASTER STATUS` → `INSERT` 并 `COMMIT` → 再次查询，`Position` 应增大。`Executed_Gtid_Set` 在分配 GTID 的提交后与 `@@gtid_executed` 一致（持久化于 `{data_dir}/gtid.json`，重启保留）。过滤列 `Binlog_Do_DB` / `Binlog_Ignore_DB` 仍为空。全新服务器的 `@@gtid_executed` 为空字符串（不是“不支持”）。`@@session.gtid_executed` 为 errno 1238（仅 GLOBAL，与 MySQL 一致）。无 binlog 目录时 `SHOW MASTER STATUS` 返回空结果集（文档化），不是 errno 1381。

```bash
cargo test -p rusql-storage master_binlog_status
cargo test -p rusql-storage gtid_executed
cargo test -p rusql-executor show_master_status
cargo test -p rusql-executor gtid_executed
cargo test -p rusql-server show_master_status
cargo test -p rusql-server gtid_executed
```

### 提升副本（M177）

不是 Group Replication，也不是自动故障转移。状态在 `{data_dir}/replica-role.json`。ADR：[adr-m177-replica-failover.md](architecture/adr-m177-replica-failover.md)。

```sql
-- 先在旧主库上停止写入：
SET GLOBAL super_read_only = ON;

-- 在副本进程上（本里程碑没有 SQL 线程）：
SET GLOBAL read_only = OFF;
```

`SET GLOBAL read_only=OFF` 会同时关闭 `read_only` 和 `super_read_only`。`super_read_only` 打开时，包括 `root` 在内的所有账号得到 errno **1290**。仅 `read_only` 打开时，非 SUPER 账号得到 errno **1290**，`root` 仍可写。不带 `GLOBAL` 的 `SET read_only=…` 为 errno **1229**。重启不会自动提升或降级。提升本进程不会改其他数据目录——请先隔离旧主库，否则会出现两个可写节点。`STOP SLAVE` / `CHANGE MASTER` 属于 M179。`@@gtid_executed` 持久化属于 M176。

```bash
cargo test -p rusql-storage replica_promote
cargo test -p rusql-executor global_read_only_assignment
cargo test -p rusql-server replica_promote
```

### 半同步（M178）

rusql 不加载 `rpl_semi_sync_master`（插件加载器是 M202），也不会等待副本 ACK。同一会话执行 `SET @rpl_semi_sync_slave = 1`（以及 `ON` / `true` / `yes`）后再发 `COM_BINLOG_DUMP`，即视为半同步请求。该 dump（follow 与 `BINLOG_DUMP_NON_BLOCK`）立刻返回 errno **1524**（`ER_PLUGIN_IS_NOT_LOADED`），不推送事件。普通 dump 上收到半同步 ACK（魔数 `0xef`、8 字节位置、文件名）同样是这个 errno，不是静默丢弃。`SET @rpl_semi_sync_slave = 0`，或把 `1` 之后执行 `COM_RESET_CONNECTION`，仍走异步的 `0x00` + 事件导出。`COMMIT` 不会因 ACK 阻塞。持久性仍是异步 WAL。`SET GLOBAL rpl_semi_sync_master_enabled` 仍是未知系统变量（errno 1193）。不会伪造 `mysql.plugin` 行。

```bash
cargo test -p rusql-protocol semisync
cargo test -p rusql-server semisync
```

### SHOW BINLOG EVENTS（M123）

```sql
SHOW BINLOG EVENTS;
SHOW BINLOG EVENTS LIMIT 1;
SHOW BINLOG EVENTS IN 'binlog.000001' FROM 4 LIMIT 1;
```

从已知 `{data_dir}/binlog/binlog.NNNNNN` 文件列出真实事件，列形为 MySQL 的 `Log_name`、`Pos`、`Event_type`、`Server_id`、`End_log_pos`、`Info`。省略 `IN` 时使用第一个已列出文件（与 MySQL 默认一致）。`LIMIT` / `LIMIT offset, count` 限制行数。binlog 启用时首个事件是文件中的 `Format_desc`（不是虚构行）。未知事件类型的 `Event_type` 为 `Unknown`，Info 为空。缺少 binlog 目录时为文档化空列表。`IN` 名称不是已知 `binlog.NNNNNN` 文件时为 errno 1220。`SHOW BINARY LOGS` 行为不变。不宣称 mysqlbinlog 工具兼容。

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

### SHOW CHARACTER SET（M89）

```sql
SHOW CHARACTER SET;
SHOW CHARSET;
SHOW CHARACTER SET LIKE 'utf8%';
SHOW CHARACTER SET LIKE 'no_such_charset%';
```

面向客户端/GUI 探测的文档化 stub 目录（`Charset`、`Description`、`Default collation`、`Maxlen`）：`utf8mb4`（`Maxlen` 为 `4`，`Default collation` 为 `utf8mb4_unicode_ci`，与 M87 `SHOW TABLE STATUS` 的 `Collation` 一致）。`LIKE` 按 `Charset` 过滤；不匹配的模式返回空结果。这不是完整的 MySQL 8.0 字符集目录，也不是线协议编码转换。M59 的 `SHOW COLLATION`、M88 的 `SHOW ENGINES` 与 M83 的 `SET CHARACTER SET` 行为不变。

```bash
cargo test -p rusql-sql character_set
cargo test -p rusql-executor character_set
cargo test -p rusql-server character_set
```

### SHOW WARNINGS（M90）

```sql
SELECT 1;
SHOW WARNINGS;
SHOW ERRORS;
```

面向客户端/驱动探测的文档化空诊断列表（`Level`、`Code`、`Message`）。成功且无诊断的语句之后结果为零行，而不是不支持的语句错误。对本切片 `SHOW ERRORS` 等价。这不是实时截断 / sql_mode / note 生成。未实现 `SHOW COUNT(*) WARNINGS`、`LIMIT` 与 `WHERE`。M89 的 `SHOW CHARACTER SET` 与 M88 的 `SHOW ENGINES` 行为不变。

```bash
cargo test -p rusql-sql warnings
cargo test -p rusql-executor warnings
cargo test -p rusql-server warnings
```

### SHOW CREATE DATABASE（M91）

```sql
SHOW CREATE DATABASE rusql;
SHOW CREATE SCHEMA rusql;
```

面向客户端/GUI 探测的 DDL（`Database`、`Create Database`）。`Create Database` 单元格含该库已存储的字符集与排序规则（M114）。未带子句创建的库以及 `rusql` 使用 `utf8mb4` / `utf8mb4_unicode_ci`。对本切片 `SHOW CREATE SCHEMA` 等价。未知数据库返回 errno 1049。这不是 `ALTER DATABASE … CHARACTER SET`，也不是完整 mysqld dump。M13 的 `SHOW CREATE TABLE` 与 M90 的 `SHOW WARNINGS` 行为不变。

```bash
cargo test -p rusql-sql show_create_database
cargo test -p rusql-executor show_create_database
cargo test -p rusql-server show_create_database
```

### SHOW CREATE VIEW（M92）

```sql
CREATE VIEW v_ids AS SELECT id FROM users;
SHOW CREATE VIEW v_ids;
```

面向客户端/GUI 探测、由目录重建的 DDL（`View`、`Create View`、`character_set_client`、`collation_connection`）。`Create View` 单元格为 `CREATE VIEW … AS` 加上 M33 保存的 SELECT；字符集/排序规则单元格为文档化 stub（`utf8mb4` / `utf8mb4_unicode_ci`）。未知视图返回 errno 1146。这不是 ALGORITHM / DEFINER / SQL SECURITY。M13 的 `SHOW CREATE TABLE`、M91 的 `SHOW CREATE DATABASE` 与 M90 的 `SHOW WARNINGS` 行为不变。M124 的 `CREATE OR REPLACE VIEW` 会更新此处重建所用的存储 SELECT。

```bash
cargo test -p rusql-sql show_create_view
cargo test -p rusql-executor show_create_view
cargo test -p rusql-server show_create_view
```

### CREATE OR REPLACE VIEW（M124）

```sql
CREATE TABLE gap_v (id INT PRIMARY KEY, name VARCHAR(8));
CREATE OR REPLACE VIEW gap_vw AS SELECT id FROM gap_v;
CREATE OR REPLACE VIEW gap_vw AS SELECT name FROM gap_v;
SHOW CREATE VIEW gap_vw;
SELECT name FROM gap_vw;
```

视图不存在时创建，已存在时就地替换存储的 SELECT。查询该视图与 `SHOW CREATE VIEW` 使用新 SQL。用同名基表替换为视图返回 errno 1347。不带 `OR REPLACE` 的 `CREATE VIEW` 在重名时仍报错（M33）。`ALTER VIEW v1 AS SELECT 2 AS y` 会替换存储的 SELECT。空白的视图列名返回 errno 1166。这不是 ALGORITHM / DEFINER / SQL SECURITY，也不是物化视图。

```bash
cargo test -p rusql-executor or_replace_view
cargo test -p rusql-server or_replace_view
```

### 文本 PREPARE / EXECUTE（M125）

```sql
PREPARE gap_stmt FROM 'SELECT 1';
EXECUTE gap_stmt;
DEALLOCATE PREPARE gap_stmt;
```

面向发送 `COM_QUERY` 而非 `COM_STMT_*` 的客户端的会话级命名语句。`EXECUTE gap_stmt` 的结果与直接执行存储的 SQL 相同。`DEALLOCATE PREPARE` / `DROP PREPARE` 后再 `EXECUTE` 为 errno 1243。非法 SQL 在 `PREPARE` 失败（errno 1064）。能解析但 rusql 无法执行的 SQL（例如窗口 `RANGE` 框架）在 `EXECUTE` 失败。`COM_RESET_CONNECTION` / `COM_CHANGE_USER` 会清空该映射。二进制 `COM_STMT_*` 语句 id 不变。这不是 `EXECUTE … USING` / `PREPARE … FROM @var`。本切片不绑定存储文本中的 `?` 占位符。

```bash
cargo test -p rusql-sql prepare
cargo test -p rusql-executor prepare
cargo test -p rusql-server prepare
```

### SAVEPOINT / ROLLBACK TO / RELEASE（M126）

```sql
BEGIN;
INSERT INTO gap_sp VALUES (1);
SAVEPOINT gap_sp1;
INSERT INTO gap_sp VALUES (2);
ROLLBACK TO SAVEPOINT gap_sp1;
SELECT id FROM gap_sp;
RELEASE SAVEPOINT gap_sp1;
```

事务内的命名保存点。`ROLLBACK TO SAVEPOINT` 撤销该点之后的 DML、保持事务打开，并保留该保存点。`RELEASE SAVEPOINT` 后再 `ROLLBACK TO SAVEPOINT` 为 errno 1305。未 `BEGIN` 时的 `SAVEPOINT` 会隐式开启事务。保存点不会在 `COMMIT` / 完整 `ROLLBACK` 后保留。XA 分支单独处理（M162）。

### XA 事务（M162）

单分支两阶段提交：引号 xid（`XA START 'myxid'` … `XA END` … `XA PREPARE`）。DML 仅在 `START` 与 `END` 之间执行。`PREPARE` 后数据在 `XA COMMIT 'myxid'` 前不可见（任意连接可提交）；`XA ROLLBACK 'myxid'` 丢弃已准备分支。已准备分支在重启后仍可通过 `XA RECOVER` 列出。非法状态转换 errno **1399**（i18n）。不支持 `XA JOIN`/`RESUME`/`COMMIT ONE PHASE`。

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

### 表锁 LOCK TABLES（M163）

`LOCK TABLES t READ` 或 `LOCK TABLES t WRITE` 将连接置于 MySQL 风格的表锁模式，直到 `UNLOCK TABLES`。会话持有 **`WRITE`** 时，其他连接访问 `t` 会阻塞，直至 `UNLOCK TABLES` 或 `innodb_lock_wait_timeout`（errno **1205**，i18n）。**`READ`** 允许并发 `SELECT`，但阻塞其他写者。锁模式下只能访问当前 `LOCK TABLES` 列表中的表（未列出则 errno **1100**）。对 **`READ`** 锁定的表执行写操作 errno **1099**（i18n）。未知表 errno **1146**。`LOCK TABLES` 会隐式提交已打开的事务。不支持 `READ LOCAL`、全局 `FLUSH TABLES WITH READ LOCK`，以及锁定视图/临时表。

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

### WITH RECURSIVE（M127）

```sql
WITH RECURSIVE cte AS (
  SELECT 1 AS n
  UNION ALL
  SELECT n + 1 FROM cte WHERE n < 3
)
SELECT n FROM cte;
```

计数形式的递归 CTE 用上一轮工作表执行递归成员。结果顺序为生成顺序（先锚点，再每一步递归：这里是 `1,2,3`）。超过文档化的 `cte_max_recursion_depth` 上限 1000 时为 errno 3636（不会挂起）。非递归 `WITH`（M69）不变。不是 `SEARCH` / `CYCLE`、上限之外的环检测，也不是递归 DML。

```bash
cargo test -p rusql-executor recursive
cargo test -p rusql-server recursive
```

### INTERSECT（M128）

```sql
SELECT 1 AS n INTERSECT SELECT 1 AS n;
SELECT 1 AS n INTERSECT SELECT 2 AS n;
```

SELECT 结果的去重集合交集。匹配行只返回一次（`1`）；不相交时返回零行。列数不匹配为 errno 1222。`UNION` / `UNION ALL` 不变。不是 `INTERSECT ALL` 或 `EXCEPT`。

```bash
cargo test -p rusql-sql intersect
cargo test -p rusql-executor intersect
cargo test -p rusql-server intersect
```

### EXCEPT / EXCEPT ALL（M136）

```sql
SELECT 1 EXCEPT SELECT 1;
SELECT 1 EXCEPT SELECT 2;
SELECT 1 AS n UNION ALL SELECT 1 AS n EXCEPT ALL SELECT 1 AS n;
```

SELECT 结果的集合差。`EXCEPT` 为去重：`SELECT 1 EXCEPT SELECT 1` 返回零行；`SELECT 1 EXCEPT SELECT 2` 返回 `1`。`EXCEPT ALL` 是多重集合差，保留左侧多出来的重复行（左侧两行 `1` 减去右侧一行 `1` 得到一行 `1`）。列数不匹配为 errno 1222。`UNION` / `UNION ALL` / `INTERSECT` 不变。不是 `INTERSECT ALL` 或 `MINUS`。

```bash
cargo test -p rusql-sql except
cargo test -p rusql-executor except
cargo test -p rusql-server except
```

### VALUES 行构造器（M138）

```sql
VALUES ROW(1), ROW(2);
SELECT column_0 FROM (VALUES ROW(1), ROW(2)) AS t ORDER BY column_0;
```

MySQL 8.0.19+ 表值构造器。默认列名为 `column_0`、`column_1`、… 各 `ROW()` 表达式个数不一致为 errno 1136。`INSERT … VALUES (…)` 行列表不变。不是 `TABLE t` 语法糖。

```bash
cargo test -p rusql-sql values_row
cargo test -p rusql-executor values_row
cargo test -p rusql-server values_row_constructor
```

### CAST / CONVERT 字符集（M139）

```sql
SELECT CONVERT('abc' USING utf8mb4);
SELECT CONVERT('abc', CHAR CHARACTER SET utf8mb4);
```

本切片仅接受 `utf8mb4` 字符集转换（值已是 utf8mb4 时为恒等）。未知字符集为 errno 1115（i18n）。`CAST(x AS CHAR)` 与数值 `CAST` 不变。不含无 `USING`/`CHARACTER SET` 的 `CONVERT(expr, type)` 或 latin1 转码。

```bash
cargo test -p rusql-executor convert_charset
cargo test -p rusql-server convert_charset
```

### FULL OUTER JOIN（M137）

```sql
SELECT a.id, a.name, b.label FROM a FULL OUTER JOIN b ON a.id = b.a_id;
SELECT a.id, a.name, b.label FROM a FULL JOIN b ON a.id = b.a_id;
```

两表 `FULL OUTER JOIN`（同义词 `FULL JOIN`）在等值 `ON` 上返回匹配行，并对两侧未匹配行用 NULL 填充——即 LEFT JOIN 再加上未匹配的 RIGHT 行。`INNER` / `LEFT` / `RIGHT` 连接不变。必须写 `ON`。`USING` 与自然连接仍不支持。Docker MySQL 8.0 拒绝 `FULL OUTER JOIN` 语法；rusql 实现规格中的等价行集。

```bash
cargo test -p rusql-sql full_outer_join
cargo test -p rusql-executor full_outer_join
cargo test -p rusql-server full_outer_join
```

### 窗口 ROWS BETWEEN（M129）

```sql
SELECT id, ROW_NUMBER() OVER (ORDER BY id ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS n FROM t;
SELECT id, ROW_NUMBER() OVER (ORDER BY id ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS n FROM t;
SELECT id, ROW_NUMBER() OVER (ORDER BY id ROWS BETWEEN CURRENT ROW AND 1 FOLLOWING) AS n FROM t;
```

`ROW_NUMBER` / `RANK` / `DENSE_RANK` 接受 `ROWS BETWEEN`，边界为 `UNBOUNDED PRECEDING`、`CURRENT ROW`、`n PRECEDING`、`n FOLLOWING`。排名函数与 MySQL 8.0 一样忽略窗口帧，因此带帧与不带帧的排名相同。非法起止对为 errno 3585。聚合 `SUM() OVER` 见 M135。命名 `WINDOW w AS (...)` 可以在 `OVER w` 中复用（M203）。数值 `RANGE BETWEEN n PRECEDING AND CURRENT ROW` 按排序键计算。`GROUPS`、`EXCLUDE` 和字符串上的 `RANGE` 仍报错。

```bash
cargo test -p rusql-sql window_frame
cargo test -p rusql-executor window_frame
cargo test -p rusql-server window_frame
```

### LAG / LEAD / SUM() OVER（M135）

```sql
SELECT id, LAG(n, 1) OVER (ORDER BY id) AS prev FROM t;
SELECT id, LEAD(n) OVER (ORDER BY id) AS nxt FROM t;
SELECT g, id, SUM(n) OVER (PARTITION BY g ORDER BY id) AS s FROM t;
```

`LAG(col)` / `LAG(col, 1)` 与 `LEAD(col)` 在有序分区中向前/向后看一行（偏移默认 1）。第一个 `LAG` 与最后一个 `LEAD` 为 SQL NULL；可选第三参数为越界默认值。`SUM(n) OVER (PARTITION BY g ORDER BY id)` 是按分区的累计和，不要求写 `ROWS`。有 `ORDER BY` 且无帧时默认为 `UNBOUNDED PRECEDING` … `CURRENT ROW`；无 `ORDER BY` 时为整个分区之和。M129 的 `ROWS BETWEEN` 帧对 `SUM` 生效。参数个数错误为 errno 1582。排名窗口不变。不是 `NTH_VALUE` / `CUME_DIST`。`GROUPS` 和字符串 `RANGE` 仍不支持。

```bash
cargo test -p rusql-executor lag_lead
cargo test -p rusql-executor sum_over
cargo test -p rusql-server lag_lead
```

### SHOW TRIGGERS（M93）

```sql
CREATE TRIGGER tr_src BEFORE INSERT ON src FOR EACH ROW SET NEW.id = NEW.id;
SHOW TRIGGERS;
SHOW TRIGGERS LIKE 'tr_s%';
SHOW TRIGGERS FROM rusql;
```

面向客户端/GUI 探测的目录触发器列表（`Trigger`、`Event`、`Table`、`Statement`、`Timing`，以及文档化 stub `Created`、`sql_mode`、`Definer`、`character_set_client`、`collation_connection`、`Database Collation`）。`Trigger` / `Event` / `Table` / `Timing` / `Statement` 来自 M48 `TriggerMeta`；Definer 为 stub `root@%`，字符集/排序规则为 `utf8mb4` / `utf8mb4_unicode_ci`，`Created` / `sql_mode` 为空。`LIKE` 按触发器名过滤；不匹配的模式返回零行。未知 `FROM`/`IN` 数据库返回 errno 1049。这不是 `SHOW CREATE TRIGGER`，也不是实时 DEFINER / sql_mode 持久化。M92 的 `SHOW CREATE VIEW`、M13 的 `SHOW CREATE TABLE` 与 M91 的 `SHOW CREATE DATABASE` 行为不变。

```bash
cargo test -p rusql-sql show_triggers
cargo test -p rusql-executor show_triggers
cargo test -p rusql-server show_triggers
```

### SHOW CREATE TRIGGER（M94）

```sql
CREATE TRIGGER tr_src BEFORE INSERT ON src FOR EACH ROW SET NEW.id = NEW.id;
SHOW CREATE TRIGGER tr_src;
```

面向客户端/GUI 探测、由目录重建的 DDL（`Trigger`、`sql_mode`、`SQL Original Statement`、`character_set_client`、`collation_connection`、`Database Collation`、`Created`）。`SQL Original Statement` 单元格为 `CREATE TRIGGER … {BEFORE|AFTER} {INSERT|UPDATE|DELETE} ON … FOR EACH ROW …`，来自 M48 `TriggerMeta`；字符集/排序规则为文档化 stub（`utf8mb4` / `utf8mb4_unicode_ci`），`sql_mode` / `Created` 为空。未知触发器返回 errno 1360。这不是 DEFINER / sql_mode dump。M93 的 `SHOW TRIGGERS`、M92 的 `SHOW CREATE VIEW` 与 M13 的 `SHOW CREATE TABLE` 行为不变。

```bash
cargo test -p rusql-sql show_create_trigger
cargo test -p rusql-executor show_create_trigger
cargo test -p rusql-server show_create_trigger
```

### SHOW CREATE PROCEDURE（M95）

```sql
CREATE PROCEDURE p() BEGIN INSERT INTO src VALUES (42); END;
SHOW CREATE PROCEDURE p;
```

面向客户端/GUI 探测、由目录重建的 DDL（`Procedure`、`sql_mode`、`Create Procedure`、`character_set_client`、`collation_connection`、`Database Collation`）。`Create Procedure` 单元格为 `CREATE PROCEDURE …([IN x INT, OUT y INT, INOUT z INT, …]) BEGIN … END`，来自 `ProcedureMeta`（M132 `IN`、M165 `OUT`/`INOUT`；无参过程仍显示 `()`）。字符集/排序规则为文档化 stub（`utf8mb4` / `utf8mb4_unicode_ci`），`sql_mode` 为空。未知存储过程返回 errno 1305。这不是 DEFINER / sql_mode dump。M94 的 `SHOW CREATE TRIGGER`、M93 的 `SHOW TRIGGERS` 与 M92 的 `SHOW CREATE VIEW` 行为不变。

```bash
cargo test -p rusql-sql show_create_procedure
cargo test -p rusql-executor show_create_procedure
cargo test -p rusql-server show_create_procedure
```

### 存储过程 OUT / INOUT 参数（M165）

`CREATE PROCEDURE gap_out(OUT x INT) BEGIN SET x = 3; END` 后 `CALL gap_out(@a)`；`SELECT @a` 返回 `3`。`INOUT` 读取调用方用户变量并写回（例如 `SET x = x + 1`）。`OUT`/`INOUT` 实参为字面量时 errno **1414**（i18n）。M132 仅 `IN` 的过程不变。

```sql
CREATE PROCEDURE gap_io(INOUT x INT) BEGIN SET x = x + 1; END;
SET @b = 5;
CALL gap_io(@b);
SELECT @b;  -- 6
```

验证：`cargo test -p rusql-executor procedure_out`、`cargo test -p rusql-server procedure_out_inout`。

### DECLARE 变量（M167）

```sql
CREATE PROCEDURE gap_decl() BEGIN
  DECLARE n INT DEFAULT 1;
  SET n = n + 1;
  SELECT n;
END;
CALL gap_decl();  -- 返回 2
```

`BEGIN … END` 体开头连续的 `DECLARE name type [DEFAULT expr]` 在每次 `CALL` 时初始化局部变量。裸 `n` 指局部变量；`@n` 仍为用户变量（M82）。在其他语句之后 `DECLARE` 会在 `CREATE PROCEDURE` 时失败，errno **1337**（i18n）。重复声明 errno **1338**。条件 handler 见 M170（下文）。

验证：`cargo test -p rusql-sql declare_var`、`cargo test -p rusql-executor declare_var`、`cargo test -p rusql-server procedure_declare_var`。

### IF / WHILE / LOOP / LEAVE（M168）

```sql
CREATE PROCEDURE gap_if() BEGIN
  DECLARE n INT DEFAULT 1;
  IF n > 0 THEN SELECT 1; ELSE SELECT 0; END IF;
END;
CALL gap_if();
```

`CALL` 会执行分支与循环（非仅解析）。`LEAVE` 退出匹配标签的 `LOOP`/`WHILE`；未定义标签 errno **1308**。每次 `CALL` 最多 **1_000_000** 次 `WHILE`/`LOOP` 迭代（文档化防死循环）。非 `REPEAT`、`CASE` 语句或 `GOTO`。

验证：`cargo test -p rusql-executor proc_if`、`cargo test -p rusql-executor proc_while`、`cargo test -p rusql-server procedure_control_flow`。

### 游标（M169）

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
CALL gap_cur();  -- 返回 1
```

`OPEN` 执行游标 `SELECT` 并在本次 `CALL` 内缓冲行。`FETCH cur INTO` 按顺序把下一行写入局部变量。每次 `CALL` 仅允许 **一个** 打开的游标（重复 `OPEN` errno **1326**）。未打开游标时 `FETCH`/`CLOSE` errno **1325**；未声明游标 errno **1328**；读完最后一行后 `FETCH` 产生 errno **1329**，除非 M170 `NOT FOUND` handler 捕获。非嵌套游标、可更新游标或 `INSENSITIVE`/`SENSITIVE`。

### 条件 handler（M170）

`DECLARE CONTINUE HANDLER FOR NOT FOUND` 可捕获游标无数据（**1329**）；`DECLARE EXIT HANDLER FOR SQLEXCEPTION` 在 `SIGNAL` 时执行 handler 并离开块且不必使整个 `CALL` 失败。未处理的 `SIGNAL` 仍会向客户端返回 ERR；handler 内的 `RESIGNAL` 重新抛出被捕获的条件（M166）。非 `UNDO` handler、`GET DIAGNOSTICS` 或 schema 级 handler。

验证：`cargo test -p rusql-sql handler_decl`、`cargo test -p rusql-executor handler_`、`cargo test -p rusql-server procedure_handlers`。

验证：`cargo test -p rusql-sql cursor_decl`、`cargo test -p rusql-executor cursor_fetch`、`cargo test -p rusql-server procedure_cursors`。

### SIGNAL / RESIGNAL（M166）

过程体中的 `SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'nope', MYSQL_ERRNO = 1644` 在 `CALL` 时返回 ERR：errno **1644**、SQLSTATE **45000**、消息 **nope**（用户 `MESSAGE_TEXT` 不做本地化）。未写 `MYSQL_ERRNO` 的 `SIGNAL SQLSTATE '45000'` 默认 errno **1644**（i18n 默认消息）。无 handler 时的 `RESIGNAL` 为 errno **1645**（M170 前）。非 `GET DIAGNOSTICS`。

验证：`cargo test -p rusql-executor signal`、`cargo test -p rusql-server procedure_signal`。

### 存储过程 IN 参数（M132）

```sql
CREATE PROCEDURE gap_p(IN x INT) BEGIN SELECT x; END;
CALL gap_p(3);
SHOW CREATE PROCEDURE gap_p;
```

`CREATE PROCEDURE name (IN x INT) …` 把 `IN` 参数存到 `ProcedureMeta`（旧目录行 `serde(default)` 为空）。`CALL name(literal)` 把匹配的实参绑定进过程体，因此 `CALL gap_p(3)` 返回 `3`。`SHOW CREATE PROCEDURE` 包含 `IN x INT`。无参 `CREATE PROCEDURE p() …` / `CALL p()` 仍然可用。`CALL` 参数个数不对为 errno 1318。`information_schema.PARAMETERS` 列出已持久化的 `IN` 行（M121）。一条包含完整 `BEGIN … END` 文本的 `COM_QUERY` 即可，无需 `DELIMITER`。不是 `OUT`/`INOUT`（M165）或 `SIGNAL`（M166）。

### COM_QUERY 中的客户端 DELIMITER（M172）

```sql
DELIMITER //
CREATE PROCEDURE sp_demo() BEGIN SELECT 1; END//
DELIMITER ;
CALL sp_demo();
```

当脚本经 COM_QUERY 发送 `DELIMITER`（部分工具会这样做；官方 mysql 客户端通常在本地处理）时，rusql 将每条 `DELIMITER newdel` 视为会话分隔符变更（OK，不报错），并在下一条 `DELIMITER` 之前按 `newdel` 拆分文本。字符串字面量内的分号不会当作分隔符。`COM_RESET_CONNECTION` / `COM_CHANGE_USER` 时分隔符恢复为 `;`。不能替代真实 MySQL 8.0 上 mysql 客户端的交互式分隔符（向 MySQL 发送 wire `DELIMITER` 仍会语法错误）。

```bash
cargo test -p rusql-sql delimiter_stub
cargo test -p rusql-server delimiter_stub
```

```bash
cargo test -p rusql-sql procedure_in
cargo test -p rusql-executor procedure_in
cargo test -p rusql-server procedure_in
```

### SHOW CREATE FUNCTION（M96）

```sql
CREATE FUNCTION f() RETURNS INT BEGIN RETURN 42; END;
SHOW CREATE FUNCTION f;
```

面向客户端/GUI 探测、由目录重建的 DDL（`Function`、`sql_mode`、`Create Function`、`character_set_client`、`collation_connection`、`Database Collation`）。`Create Function` 单元格为 `CREATE FUNCTION …() RETURNS … BEGIN RETURN … END`，来自 M63 `FunctionMeta`（空参数列表）；字符集/排序规则为文档化 stub（`utf8mb4` / `utf8mb4_unicode_ci`），`sql_mode` 为空。未知函数返回 errno 1305。这不是 DEFINER / sql_mode dump，也不是发明的 IN/OUT 参数。M95 的 `SHOW CREATE PROCEDURE`、M94 的 `SHOW CREATE TRIGGER` 与 M92 的 `SHOW CREATE VIEW` 行为不变。

```bash
cargo test -p rusql-sql show_create_function
cargo test -p rusql-executor show_create_function
cargo test -p rusql-server show_create_function
```

### SHOW PROCEDURE STATUS（M97）

```sql
CREATE PROCEDURE p() BEGIN INSERT INTO src VALUES (42); END;
SHOW PROCEDURE STATUS;
SHOW PROCEDURE STATUS LIKE 'p%';
```

面向客户端/GUI 探测的目录存储过程列表（`Db`、`Name`、`Type`、`Definer`、`Modified`、`Created`、`Security_type`、`Comment`、`character_set_client`、`collation_connection`、`Database Collation`）。`Db` / `Name` 来自 P3 `ProcedureMeta`；`Type` 为 `PROCEDURE`。Definer / 时间戳 / 字符集为文档化 stub（`root@%`、空的 `Modified`/`Created`/`Comment`、`DEFINER`、`utf8mb4` / `utf8mb4_unicode_ci`）。不匹配的 `LIKE` 返回零行。这不是实时 DEFINER 持久化，也不是 `SHOW FUNCTION STATUS`。M96 的 `SHOW CREATE FUNCTION`、M95 的 `SHOW CREATE PROCEDURE` 与 M94 的 `SHOW CREATE TRIGGER` 行为不变。

```bash
cargo test -p rusql-sql show_procedure_status
cargo test -p rusql-executor show_procedure_status
cargo test -p rusql-server show_procedure_status
```

### SHOW FUNCTION STATUS（M98）

```sql
CREATE FUNCTION f() RETURNS INT BEGIN RETURN 42; END;
SHOW FUNCTION STATUS;
SHOW FUNCTION STATUS LIKE 'f%';
```

面向客户端/GUI 探测的目录函数列表（`Db`、`Name`、`Type`、`Definer`、`Modified`、`Created`、`Security_type`、`Comment`、`character_set_client`、`collation_connection`、`Database Collation`）。`Db` / `Name` 来自 M63 `FunctionMeta`；`Type` 为 `FUNCTION`。Definer / 时间戳 / 字符集为文档化 stub（`root@%`、空的 `Modified`/`Created`/`Comment`、`DEFINER`、`utf8mb4` / `utf8mb4_unicode_ci`）。不匹配的 `LIKE` 返回零行。这不是实时 DEFINER 持久化。M97 的 `SHOW PROCEDURE STATUS`、M96 的 `SHOW CREATE FUNCTION` 与 M95 的 `SHOW CREATE PROCEDURE` 行为不变。

```bash
cargo test -p rusql-sql show_function_status
cargo test -p rusql-executor show_function_status
cargo test -p rusql-server show_function_status
```

### SHOW CREATE USER（M99）

```sql
CREATE USER 'app'@'%' IDENTIFIED WITH mysql_native_password BY 'secret';
SHOW CREATE USER 'app'@'%';
SHOW CREATE USER CURRENT_USER();
```

面向客户端/GUI 探测、由目录重建的 DDL（`CREATE USER for {user}@{host}`）。单元格为 `CREATE USER \`u\`@\`h\` IDENTIFIED WITH '{plugin}'`，来自 M55 账户目录；不含密码哈希、`BY` 或 `AS`。支持 `'u'@'h'` / `user@host` 与会话 `CURRENT_USER`。未知账户返回 errno 3162。这不是 TLS / 资源限制 / DEFAULT ROLE dump。M98 的 `SHOW FUNCTION STATUS`、M97 的 `SHOW PROCEDURE STATUS` 与 M96 的 `SHOW CREATE FUNCTION` 行为不变。

```bash
cargo test -p rusql-sql show_create_user
cargo test -p rusql-executor show_create_user
cargo test -p rusql-server show_create_user
```

### SHOW CREATE EVENT（M100 / M102）

```sql
CREATE EVENT e ON SCHEDULE AT '2038-01-01 00:00:00' DO SELECT 1;
SHOW CREATE EVENT e;
```

面向客户端/GUI 探测、由目录重建的 DDL（`Event`、`sql_mode`、`time_zone`、`Create Event`、`character_set_client`、`collation_connection`、`Database Collation`）。`Create Event` 单元格为 `CREATE DEFINER=\`u\`@\`h\` EVENT \`name\` ON SCHEDULE AT '…' ON COMPLETION NOT PRESERVE DO …` 或 `EVERY n UNIT [STARTS '…'] [ENDS '…']`，来自 `EventMeta`。`sql_mode` / 字符集为文档化 stub（空的 `sql_mode`、`SYSTEM` 时区、`utf8mb4` / `utf8mb4_unicode_ci`）。未知名称返回 errno 1539。这不是 COMMENT dump，也不是定时线程。M99 的 `SHOW CREATE USER` 与 M98 的 `SHOW FUNCTION STATUS` 行为不变。

```bash
cargo test -p rusql-sql show_create_event
cargo test -p rusql-executor show_create_event
cargo test -p rusql-server show_create_event
```

### SHOW EVENTS（M101 / M102）

```sql
SHOW EVENTS;
SHOW EVENTS LIKE 'e%';
SHOW EVENTS FROM rusql;
```

面向客户端/GUI 探测的目录事件列表（`Db`、`Name`、`Definer`、`Time zone`、`Type`、`Execute at`、`Interval value`、`Interval field`、`Starts`、`Ends`、`Status`、`Originator`、`character_set_client`、`collation_connection`、`Database Collation`）。`Db` / `Name` / `Type` / 调度 / `Starts` / `Ends` / `Definer` 单元格来自 `EventMeta`；时区 / 字符集 / Originator 为文档化 stub（`SYSTEM`、`1`、`utf8mb4` / `utf8mb4_unicode_ci`）。不匹配的 `LIKE` 返回零行。未知 `FROM` 数据库返回 errno 1049。这不是实时 last-executed 时间戳。M99 的 `SHOW CREATE USER` 与 M98 的 `SHOW FUNCTION STATUS` 行为不变。

```bash
cargo test -p rusql-sql show_events
cargo test -p rusql-executor show_events
cargo test -p rusql-server show_events
```

### CREATE EVENT 目录（M102）

```sql
CREATE EVENT e ON SCHEDULE AT '2038-01-01 00:00:00' DO SELECT 1;
CREATE EVENT r ON SCHEDULE EVERY 1 HOUR DO SELECT 1;
DROP EVENT e;
```

将 `EventMeta` 持久化到 `{data_dir}/programs.json`（以及会话目录），供客户端/GUI 探测。重复名称返回 errno 1537。接受 `IF NOT EXISTS` / `DROP EVENT IF EXISTS`。到期的 ENABLED 一次性 `AT` 事件在下一条 COM_QUERY 执行 `DO`（M104）。周期 `EVERY` 在下一条 COM_QUERY 执行，之后按间隔再次执行（M105），受 `STARTS`/`ENDS` 约束（M106）。M103 的 `ALTER EVENT` 可改调度 / 状态 / 名称 / 体 / 窗口。M99 的 `SHOW CREATE USER` 与 M98 的 `SHOW FUNCTION STATUS` 行为不变。

```bash
cargo test -p rusql-sql create_event
cargo test -p rusql-executor create_event
cargo test -p rusql-server create_event
```

### ALTER EVENT 目录（M103）

```sql
ALTER EVENT e ON SCHEDULE EVERY 1 DAY;
ALTER EVENT e DISABLE;
ALTER EVENT e RENAME TO e2 DO SELECT 2;
```

更新已存储的 `EventMeta`，供客户端/GUI 探测。未知名称返回 errno 1539。`SHOW EVENTS` 与 `SHOW CREATE EVENT` 反映变更。到期的一次性 `AT` 事件在下一条 COM_QUERY 执行 `DO`（M104）。周期 `EVERY` 在下一条 COM_QUERY 执行，之后按间隔再次执行（M105），受 `STARTS`/`ENDS` 约束（M106）。DEFINER / ON COMPLETION 会持久化（M107）。事件 COMMENT 会持久化（M108）。`DISABLE ON SLAVE` 见 [M130](#事件-disable-on-slavem130)。M99 的 `SHOW CREATE USER` 与 M98 的 `SHOW FUNCTION STATUS` 行为不变。

```bash
cargo test -p rusql-sql alter_event
cargo test -p rusql-executor alter_event
cargo test -p rusql-server alter_event
```

### 事件调度器到期 AT（M104）

```sql
CREATE TABLE t (id INT PRIMARY KEY);
CREATE EVENT e ON SCHEDULE AT '2000-01-01 00:00:00' DO INSERT INTO t VALUES (1);
SELECT id FROM t;
SELECT @@event_scheduler;
SHOW VARIABLES LIKE 'event_scheduler';
```

到期（UTC `YYYY-MM-DD HH:MM:SS`）的 ENABLED 一次性 `AT` 事件在该服务器下一条 COM_QUERY 执行 `DO`，然后删除目录行（MySQL 默认 `ON COMPLETION NOT PRESERVE`）。`@@event_scheduler` 为只读 `ON` stub（SET 为 errno 1238；`SET GLOBAL` 仍为 1229）。DISABLED 与未来 `AT` 不执行。周期 `EVERY` 见 M105。`DO` 出错不导致客户端语句失败。这不是后台定时线程、`SHOW EVENTS` last-executed 列或 DEFINER。M103 的 `ALTER EVENT` 与 M99 的 `SHOW CREATE USER` 行为不变。

```bash
cargo test -p rusql-executor event_scheduler
cargo test -p rusql-executor session_var
cargo test -p rusql-server event_scheduler
```

### 事件调度器 EVERY（M105）

```sql
CREATE TABLE t (id INT);
CREATE EVENT e ON SCHEDULE EVERY 1 HOUR DO INSERT INTO t VALUES (1);
SELECT id FROM t;
SHOW EVENTS LIKE 'e';
```

ENABLED 的 `RECURRING` `EVERY n UNIT` 事件在下一条 COM_QUERY 执行 `DO`，之后按 `last_executed + interval` 再次执行（内部水位；不是 `SHOW EVENTS` 列）。目录行保留。`MONTH`/`YEAR` 按 30/365 天近似。DISABLED 的 `EVERY` 不执行。`STARTS`/`ENDS` 约束见 M106。M104 一次性 `AT`（执行后删除）与 M99 的 `SHOW CREATE USER` 行为不变。

```bash
cargo test -p rusql-core programs
cargo test -p rusql-executor event_scheduler
cargo test -p rusql-server event_scheduler
```

### 事件调度器 STARTS / ENDS（M106）

```sql
CREATE TABLE t (id INT);
CREATE EVENT e ON SCHEDULE EVERY 1 HOUR STARTS '2000-01-01 00:00:00' ENDS '2038-01-01 00:00:00' DO INSERT INTO t VALUES (1);
SELECT id FROM t;
SHOW EVENTS LIKE 'e';
ALTER EVENT e ON SCHEDULE EVERY 1 HOUR STARTS '2001-01-01 00:00:00';
ALTER EVENT e STARTS '2001-01-01 00:00:00';
```

ENABLED 的 `EVERY` 事件在 `now < starts` 或 `now > ends` 时不执行（窗口含端点）。一旦 `starts` 到期，仍在下一条 COM_QUERY 首次执行（单元测试注入 `now`；无 sleep）。`SHOW EVENTS` 的 `Starts` / `Ends` 来自目录（未设置时为空）。`SHOW CREATE EVENT` 重建 `STARTS` / `ENDS`。列数仍为 15。MySQL 要求 `STARTS`/`ENDS` 写在 `ON SCHEDULE EVERY n UNIT` 之后；rusql 也接受独立的 `ALTER EVENT name STARTS` / `ENDS` 作为目录窗口简写。这不是定时线程。M105 间隔水位、M104 一次性 `AT`（执行后删除）与 M99 的 `SHOW CREATE USER` 行为不变。

```bash
cargo test -p rusql-sql create_event
cargo test -p rusql-sql alter_event
cargo test -p rusql-core programs
cargo test -p rusql-executor event_scheduler
cargo test -p rusql-server event_scheduler
```

### 事件 DEFINER / ON COMPLETION（M107）

```sql
CREATE DEFINER=`app`@`%` EVENT e ON SCHEDULE AT '2000-01-01 00:00:00' ON COMPLETION PRESERVE DO INSERT INTO t VALUES (1);
SELECT id FROM t;
SHOW EVENTS LIKE 'e';
SHOW CREATE EVENT e;
ALTER EVENT e ON COMPLETION NOT PRESERVE;
```

`DEFINER`（`user@host`；省略则为会话用户/主机）与 `ON COMPLETION`（`PRESERVE` / `NOT PRESERVE`；省略则为 `NOT PRESERVE`）持久化到 `{data_dir}/programs.json`。`SHOW EVENTS` 的 `Definer` 来自目录。`SHOW CREATE EVENT` 重建这两个子句。到期 ENABLED `AT` 在 `NOT PRESERVE` 时执行后仍删除（M104）。`PRESERVE` 保留目录行并设为 `DISABLED`。事件 COMMENT 见 [M108](#事件-commentm108)。`DISABLE ON SLAVE` 见 [M130](#事件-disable-on-slavem130)。M106 `STARTS`/`ENDS`、M105 水位与 M99 的 `SHOW CREATE USER` 行为不变。

```bash
cargo test -p rusql-sql create_event
cargo test -p rusql-sql alter_event
cargo test -p rusql-core programs
cargo test -p rusql-executor event_scheduler
cargo test -p rusql-executor show_create_event
cargo test -p rusql-server event_scheduler
```

### 事件 COMMENT（M108）

```sql
CREATE EVENT e ON SCHEDULE EVERY 1 HOUR COMMENT 'hi' DO SELECT 1;
SHOW CREATE EVENT e;
ALTER EVENT e COMMENT 'bye';
SHOW CREATE EVENT e;
SHOW EVENTS LIKE 'e';
```

`COMMENT` 文本持久化到 `{data_dir}/programs.json`（`EventMeta.comment`，`serde(default)`）。`SHOW CREATE EVENT` 在有值时重建 `COMMENT '…'`，空或未设置时省略该子句（MySQL 默认）。`SHOW EVENTS` 仍为 15 列（无 Comment / last-executed 列）。`EVENT_COMMENT` / `LAST_EXECUTED` 见 [`information_schema.EVENTS`](#information_schemaevents-m109)。这不是过程 / 函数 / 触发器 / 视图上的 COMMENT。`DISABLE ON SLAVE` 见 [M130](#事件-disable-on-slavem130)。M107 DEFINER / ON COMPLETION、M106 `STARTS`/`ENDS` 与 M99 的 `SHOW CREATE USER` 行为不变。

```bash
cargo test -p rusql-sql create_event
cargo test -p rusql-sql alter_event
cargo test -p rusql-core programs
cargo test -p rusql-executor show_create_event
cargo test -p rusql-server create_event
```

### 事件 DISABLE ON SLAVE（M130）

```sql
CREATE EVENT e_dos ON SCHEDULE EVERY 1 HOUR DISABLE ON SLAVE DO SELECT 1;
SHOW CREATE EVENT e_dos;
SHOW EVENTS LIKE 'e_dos';
ALTER EVENT e_dos ENABLE;
ALTER EVENT e_dos DISABLE;
DROP EVENT e_dos;
```

`DISABLE ON SLAVE` 持久化到 `EventMeta.disable_on_slave`（`serde(default)`）。标志置位时 `SHOW CREATE EVENT` 重建 `DISABLE ON SLAVE`。rusql 尚无副本角色，因此调度器将该标志视为 DISABLED（不执行 `DO`），而 `SHOW EVENTS` 仍列出该行，`Status` 为 `SLAVESIDE_DISABLED`。列数仍为 15。`ALTER EVENT … ENABLE` / `ENABLE ON SLAVE` 清除该标志；不带 `ON SLAVE` 的 `ALTER EVENT … DISABLE` 设为普通 `DISABLED`，不重建 `DISABLE ON SLAVE`。这不是副本 `server_id` 门控或 GTID 应用。M108 COMMENT、M107 DEFINER / ON COMPLETION 与 M99 的 `SHOW CREATE USER` 不变。

```bash
cargo test -p rusql-sql disable_on_slave
cargo test -p rusql-core disable_on_slave
cargo test -p rusql-executor disable_on_slave
cargo test -p rusql-server disable_on_slave
```

### information_schema.EVENTS（M109）

```sql
CREATE EVENT e ON SCHEDULE EVERY 1 HOUR COMMENT 'hi' DO SELECT 1;
SELECT EVENT_NAME, EVENT_COMMENT, LAST_EXECUTED FROM information_schema.EVENTS;
SELECT EVENT_NAME FROM information_schema.events;
SHOW EVENTS LIKE 'e';
DROP EVENT e;
```

目录中的事件作为 `information_schema.EVENTS` 的行返回（也支持 `information_schema.events`；sqlparser 保留标识符大小写）。文档化列：`EVENT_SCHEMA`、`EVENT_NAME`、`DEFINER`（目录 definer 为空时桩 `root@%`，与 `SHOW EVENTS` 相同）、`EVENT_TYPE`（`ONE TIME` / `RECURRING`）、`EXECUTE_AT`、`INTERVAL_VALUE`、`INTERVAL_FIELD`、`STARTS`、`ENDS`、`STATUS`、`ON_COMPLETION`（未设置则为 `NOT PRESERVE`）、`LAST_EXECUTED`（来自 `EventMeta.last_executed`；从未执行时为空）、`EVENT_COMMENT`（来自 `EventMeta.comment`；未设置时为空）。rusql 不编造时间戳。`SHOW EVENTS` 仍为 15 列。M107 的 `SHOW CREATE EVENT` DEFINER / ON COMPLETION 重建不变。这不是 `information_schema.PARAMETERS`。约束行见 [`information_schema.TABLE_CONSTRAINTS`](#information_schematable_constraints-m119)。会话行见 [`information_schema.PROCESSLIST`](#information_schemaprocesslist-m120)。

```bash
cargo test -p rusql-executor information_schema
cargo test -p rusql-executor events
cargo test -p rusql-server information_schema
```

### information_schema.TABLE_CONSTRAINTS（M119）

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

`information_schema.TABLE_CONSTRAINTS`（亦支持 `information_schema.table_constraints`）按目录返回约束行，不再是 errno 1146。可移植列：`CONSTRAINT_SCHEMA`、`CONSTRAINT_NAME`、`TABLE_SCHEMA`、`TABLE_NAME`、`CONSTRAINT_TYPE`。主键名为 `PRIMARY`，类型为 `PRIMARY KEY`。UNIQUE 列/表约束与 `CREATE UNIQUE INDEX` 的类型为 `UNIQUE`。FOREIGN KEY 使用目录约束名（`CONSTRAINT …` 或 MySQL 风格 `{table}_ibfk_N`）。不输出 CHECK（M147）。未知 `information_schema` 表返回 errno 1109。`KEY_COLUMN_USAGE` 与 `EVENTS` 不变。

```bash
cargo test -p rusql-executor table_constraints
cargo test -p rusql-server table_constraints
```

### information_schema.PROCESSLIST（M120）

```sql
SELECT CONNECTION_ID();
SELECT ID FROM information_schema.PROCESSLIST;
SELECT ID, USER, DB, COMMAND FROM information_schema.processlist;
SHOW PROCESSLIST;
```

`information_schema.PROCESSLIST`（亦支持 `information_schema.processlist`）按 M53 连接注册表返回实时会话行，不再是 errno 1146。至少包含当前连接 id，且与 `CONNECTION_ID()` 相同。I_S 列名为 `ID`、`USER`、`HOST`、`DB`、`COMMAND`、`TIME`、`STATE`、`INFO`。`SHOW PROCESSLIST` / `COM_PROCESS_INFO` 仍使用 M53 的大小写混写列名与列序（`Id`、`User`、`Host`、`db`、`Command`、`Time`、`State`、`Info`）。这不是 `performance_schema`。存储程序参数见 [`information_schema.PARAMETERS`](#information_schemaparameters-m121)。

```bash
cargo test -p rusql-executor processlist
cargo test -p rusql-server processlist
```

### information_schema.PARAMETERS（M121）

```sql
SELECT SPECIFIC_NAME FROM information_schema.PARAMETERS LIMIT 1;
SELECT SPECIFIC_NAME, PARAMETER_MODE, PARAMETER_NAME, DATA_TYPE
  FROM information_schema.parameters LIMIT 1;
```

`information_schema.PARAMETERS`（亦支持 `information_schema.parameters`）是目录视图，不再是 errno 1146。可移植列：`SPECIFIC_SCHEMA`、`SPECIFIC_NAME`、`ORDINAL_POSITION`、`PARAMETER_MODE`、`PARAMETER_NAME`、`DATA_TYPE`、`ROUTINE_TYPE`。行来自目录中的过程/函数参数。`CREATE PROCEDURE … (IN x INT, OUT y INT, INOUT z INT)` 会持久化对应模式（M132 / M165）；无参过程与 `CREATE FUNCTION` 仍为空列表。rusql 不编造参数。未知 `information_schema` 表返回 errno 1109。

```bash
cargo test -p rusql-executor parameters
cargo test -p rusql-server parameters
```

### SHOW STATUS（M190）

```sql
SHOW STATUS;
SHOW SESSION STATUS;
SHOW GLOBAL STATUS;
SHOW STATUS LIKE 'Questions';
SHOW GLOBAL STATUS LIKE 'Uptime';
SHOW STATUS LIKE 'Threads%';
SHOW STATUS LIKE 'not_a_real_status%';
```

`SHOW STATUS`、`SHOW SESSION STATUS` 与 `SHOW GLOBAL STATUS` 返回 `Variable_name` / `Value`。在服务器上，`Questions` 统计进程启动以来的 `COM_QUERY` 包，并且包含当前语句，因此第二次 `SHOW STATUS LIKE 'Questions'` 至少多 1。`Uptime` 是进程启动以来的整秒数。`Threads_connected` 是当前连接数。Session 与 global 使用同一份进程级列表。其余名字仍是常量：`Threads_running`（`1`）、`Slow_queries`（`0`）、`Open_tables`（`0`）、`Connections`（`1`）、`Aborted_connects`（`0`）、`Bytes_received`（`0`）、`Bytes_sent`（`0`）。`LIKE` 过滤该集合；不匹配的模式（包括 `Com%`）返回零行。这不是完整的 MySQL 8.0 目录，不是按会话分开的 `Questions`，也不是实时 InnoDB 或 `performance_schema` 计数器（`performance_schema.session_status` 是 errno 1146）。`FLUSH STATUS` 成功，但不会清零这些计数。`SHOW ENGINE INNODB STATUS` 是 M193 快照，不是这份状态列表。ADR：[adr-m190-show-status.md](architecture/adr-m190-show-status.md)。

```bash
cargo test -p rusql-executor show_status_live
cargo test -p rusql-server show_status_live
```

### FOUND_ROWS / SQL_CALC_FOUND_ROWS（M78）

```sql
SELECT id FROM t LIMIT 1;
SELECT FOUND_ROWS();
SELECT SQL_CALC_FOUND_ROWS id FROM t LIMIT 1;
SELECT FOUND_ROWS();
```

普通 `SELECT` 之后，`FOUND_ROWS()` 为该结果集行数（含 `LIMIT` 之后）。`SELECT SQL_CALC_FOUND_ROWS … LIMIT n` 再执行 `FOUND_ROWS()` 返回**未应用** `LIMIT` 的匹配行数（MySQL 8.0.17 起已弃用的分页辅助；推荐 `COUNT(*)`）。`INSERT`/`UPDATE`/`DELETE` 之后与 `ROW_COUNT()` 相同。会话级；`COM_RESET_CONNECTION` / `COM_CHANGE_USER` 重置为 `0`。

```bash
cargo test -p rusql-executor found_rows
cargo test -p rusql-server found_rows
```

### CASE / IF（M66）

```sql
SELECT CASE WHEN id = 1 THEN 'one' ELSE 'other' END FROM t;
SELECT CASE name WHEN 'a' THEN 1 ELSE 0 END FROM t;
SELECT IF(id > 0, 'yes', 'no') FROM t;
```

### SELECT DISTINCT（M67）

```sql
SELECT DISTINCT tag FROM t ORDER BY tag;
SELECT DISTINCT tag FROM t ORDER BY tag LIMIT 1;
```

### INSERT … SELECT / ON DUPLICATE KEY UPDATE（M68）

```sql
INSERT INTO dst (id, name) SELECT id, name FROM src WHERE id > 1;
INSERT INTO dst VALUES (1, 'z') ON DUPLICATE KEY UPDATE name = VALUES(name);
```

### WITH CTE（M69）

```sql
WITH c AS (SELECT id, name FROM t WHERE id > 1) SELECT id, name FROM c;
```

```bash
cargo test -p rusql-executor with_cte
cargo test -p rusql-server with_cte
```

递归计数形式见上文 **WITH RECURSIVE（M127）**。

### 窗口排名函数（M70）

```sql
SELECT id, ROW_NUMBER() OVER (ORDER BY id) AS n FROM t;
SELECT grp, RANK() OVER (PARTITION BY grp ORDER BY score) AS r FROM t;
SELECT grp, DENSE_RANK() OVER (PARTITION BY grp ORDER BY score) AS d FROM t;
SELECT id, ROW_NUMBER() OVER (ORDER BY id ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS n FROM t;
```

`ROWS BETWEEN` 帧见上文 **窗口 ROWS BETWEEN（M129）**。

```bash
cargo test -p rusql-executor window
cargo test -p rusql-server window
```

```bash
cargo test -p rusql-core collation
cargo test -p rusql-executor collation
```

```sql
SHOW COLLATION;
CREATE TABLE t (name VARCHAR(64) COLLATE utf8mb4_0900_ai_ci);
```

### Sysbench 对比（M61 / PERF-B6）

```bash
cargo run -p rusql-server -- --port 3307 --data-dir ./.test-data-sysbench
node scripts/sysbench-rusql.mjs --rusql-port 3307 --mysql-port 3308 --threshold 0.7
```

## 性能优化（PERF-B2 / PERF-B3）

```bash
cargo test -p rusql-storage scan_index_ordered_with_limit pk_update_without_index_rebuild
cargo test -p rusql-executor select_order_by_indexed_limit update_pk_by_index
```

### 多线程基准（PERF-B4）

```bash
node scripts/bench-rusql-vs-mysql.mjs --thread-matrix --compare --rusql-port 3307 --mysql-port 3308
```

### WAL 同步策略（PERF-B5）

```bash
cargo run -p rusql-server -- --wal-sync batch --port 3307 --data-dir ./.test-data-bench
```

**注意**：`batch` 和 `none` 用持久性换速度。它们不是 M198“提交之后被杀掉仍然在”的保证。默认 `always` 才是。
