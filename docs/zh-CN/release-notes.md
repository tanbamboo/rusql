# 版本说明

`main` 分支已合并功能的用户向摘要。日常使用见 [user-guide.md](user-guide.md)。

**English**: [release-notes.md](../en/release-notes.md)

---

## 未发布

**内容**：重跑 MariaDB `mariadb-test` 文件时修到的 SQL 和协议问题。这不表示那些 MariaDB 结果文件已经通过。rc5 的测量仍见 [mariadb-test-rusql-2026-12-17-rc5.md](reports/mariadb-test-rusql-2026-12-17-rc5.md)。

- 只有 `;` 的客户端查询返回 errno 1065 和 `Query was empty`。
- `SELECT 1, 2` 返回两列。`SHOW TABLES IN mysql` 使用 `mysql` 库。
- `REPLACE` 会替换唯一键冲突的行。`INSERT () VALUES ()` 写入默认值。
- `SET timestamp=...` 之后 `NOW()` 返回该时间。`HEX('a')` 返回 `61`。
- `SELECT ''` 是空白且非 NULL 的字符串。`SELECT 1 << 2` 返回 `4`。`SELECT 1 FROM dual` 返回一行。
- `WHERE NOT (a AND 1)` 会丢掉 NULL 行。`SET @a=0, @b=0` 会设置两个变量。未设置的列注释或索引注释是空白字符串。
- 以 MySQL 8.0 为准的 MariaDB `mariadb-test` 首个失败点见 [mariadb-test-fixes-2026-12-21.md](reports/mariadb-test-fixes-2026-12-21.md)。`bool` 和 `bulk_replace` 一致。
- 唯一索引接受两个 NULL。`LIKE 'hakan\\%'` 匹配字面量 `hakan%`。`LIMIT 2, -1` 返回 errno 1064。`CREATE TABLE t (a INT KEY, b INT)` 在 `a` 上建立主键。
- `SELECT f1 FROM t1 GROUP BY 1` 返回分组后的值。`INSERT IGNORE INTO t1 VALUES ('0000-00-00')` 写入该日期。`SELECT a, COUNT(*) FROM t1 WHERE 0` 返回 errno 1140。`STR_TO_DATE('2007-10-09','%Y-%m-%d')` 返回 `2007-10-09`。`PASSWORD('x')` 返回 errno 1064。`FLUSH STATUS` 成功。`SELECT * FROM t1 HAVING f1 = 'zz'` 返回 errno 1525。
- `CREATE VIEW v1 AS SELECT 1 AS x` 之后执行 `ALTER VIEW v1 AS SELECT 2 AS y`，`SELECT * FROM v1` 返回 `2`。`ALTER VIEW v1 AS SELECT 1 AS \` \`` 返回 errno 1166。`SELECT 1 n` 的列名是 `n`。`SELECT NO_SUCH_FUNC(1)` 返回 errno 1305。

```sql
SELECT 1, 2;
SHOW TABLES IN mysql;
SET timestamp=unix_timestamp('2001-02-03 10:20:30');
SELECT NOW();
```

## 最新：测试预发布 0.1.0-rc5（2026-12-17）

**内容**：开发者预览测试标签，不是即插即用。`rusql-server --version` 打印 `0.1.0-rc5`。`SELECT VERSION()` 仍是 `8.0.33-rusql`。rc4 是上一个标签。议题 [#362](https://github.com/tanbamboo/rusql/issues/362)（M209）和 [#363](https://github.com/tanbamboo/rusql/issues/363)（M210）仍开放，所以这不是 MySQL 8.0 即插即用。

VS Code SQLTools 和 DataGrip 的 MySQL 驱动可以登录、列出数据库、打开表、视图、函数、存储过程和列，并执行显示表记录。表下面的索引按双引号别名 `"name"` 排序。

本标签清单：97 一致、1 差异、0 缺口。差异是 `SHOW INDEX FROM products`：rusql 的主键基数是 `4`，和 rc4 那次的文本相同，而这台 MySQL 8.0.46 估计为 `3`。索引名、列和是否唯一是一致的。报告：[fundamental-protocol-suite-2026-12-17-rc5.md](reports/fundamental-protocol-suite-2026-12-17-rc5.md)。摘要：[v0.1.0-rc5-test-report.md](reports/v0.1.0-rc5-test-report.md)。

```bash
python3 scripts/fundamental-protocol-suite.py
```

用这个标签重新编译服务器，再用 SQLTools 或 DataGrip 连接。主机 `127.0.0.1`，用户 `root`，关闭 SSL。展开连接应列出数据库，显示表记录应返回行。

**另外**：在 SQLTools 或 DataGrip 里对一张表执行显示表记录，会返回这张表的行。驱动同时执行 `SELECT * … LIMIT n OFFSET m` 和 `SELECT count(1) AS total`，然后读取 `total`。空表也会返回一行计数。表下面的索引用 `information_schema.STATISTICS` 上的 `ORDER BY "name"`。`COUNT(column)` 仍然跳过 NULL。`SELECT * FROM information_schema.STATISTICS` 保持原来的列清单。

```bash
cargo test -p rusql-executor sqltools_show_records_and_indexes
```

重新编译服务器，然后对该表点击显示表记录。行应该出现，即使连接的当前库不是这张表所在的库。空表显示零条记录。

**另外**：点击 SQLTools 或 DataGrip 里某张表下的列，会列出这张表的列。驱动查询 `CAST(UPPER(CONCAT(...)) AS CHAR CHARACTER SET utf8)` 和 `CAST(CHARACTER_MAXIMUM_LENGTH AS UNSIGNED)`。这两种 CAST 可以解析。`utf8` 和 `utf8mb3` 与 `utf8mb4` 一样做恒等转换，不会截成三字节。`CONVERT(expr, CHAR)` 返回表达式文本。`CAST(expr AS CHAR CHARACTER SET latin1)` 仍是 errno 1115。`SELECT * FROM information_schema.COLUMNS` 保持原来的列清单。当前会话库不是这张表所在的库时，列表仍然有效。

```bash
cargo test -p rusql-executor sqltools_columns_under_table
```

重新编译服务器，然后点击该表下的列。每一列应带着类型出现。文件夹为空表示这张表没有列。

**另外**：点击 SQLTools 或 DataGrip 里某个数据库下的表、视图、函数或存储过程，会列出这些对象。驱动用 `UPPER(TABLE_TYPE)` 过滤表。这个调用是字符串函数，不是函数索引，因此不再报 `Unknown function 'UPPER' in functional index`。`information_schema.TABLES` 含 `TABLE_CATALOG`（`def`）。函数和存储过程来自 `information_schema.ROUTINES`。`CREATE INDEX ((UPPER(n)))` 仍然会被拒绝。

```bash
cargo test -p rusql-executor sqltools_tree_folders_list_objects
```

重新编译服务器，然后点击该数据库下的表、视图、函数或存储过程。你创建过的表和视图应出现。某个文件夹为空，表示这个库里没有这类对象。

**另外**：点击 VS Code SQLTools 或 DataGrip 的 MySQL 连接会列出数据库。驱动从 `information_schema.SCHEMATA` 读取 `catalog_name`。这一列对每个库都是 `def`，也就是 MySQL 的目录名。同一条语句里的字符串字面量和 `ORDER BY schema_name <> '<database>'` 可以执行。`SQL_PATH` 和 `DEFAULT_ENCRYPTION` 仍然是未知列。

```bash
cargo test -p rusql-executor sqltools_schemata_catalog_name_lists_databases
```

重新编译服务器，再次连接，然后点击该连接。树里应出现你的数据库。除非连接里指定了这些名字，`mysql`、`performance_schema`、`sys` 和 `information_schema` 仍会被驱动自己滤掉。

**另外**：VS Code SQLTools 和 DataGrip 的 MySQL 驱动（mysql2）可以登录并执行查询。`caching_sha2_password` 握手成功时只回一个 OK 包。rusql 不会在 OK 之前发送 `AuthMoreData`（`0x01 0x03`）。mysql2 把这个字节当成插件续传，在没有认证插件实例时会以 `AuthPluginMoreData received but no auth plugin instance found` 中断。这个驱动不设置 `CLIENT_DEPRECATE_EOF`，因此结果集现在会在列定义和行之间带上 EOF 包。驱动关于 `authProtocol` 和 `enableSsl` 的警告是未使用的选项。RSA 完整认证仍然以 `0x01 0x04` 开始。已经设置 `CLIENT_DEPRECATE_EOF` 的客户端看到的结果包与以前相同。

```bash
cargo run -p rusql-server -- --port 3307 --data-dir ./rusql-data
mysql --protocol=TCP -h 127.0.0.1 -P 3307 -u root --ssl-mode=DISABLED -e "SELECT 1"
```

在驱动里：主机 `127.0.0.1`，端口 `3307`，用户 `root`，关闭 SSL。如果用了 `--auth-password`，就填那个密码。密码错误仍然是 errno 1045。

**另外**：每个 `v*` GitHub Release 都会附上可下载的 `rusql-server` 和 `rusql-cli`，覆盖 Linux x86_64、Linux aarch64、macOS Apple 芯片、macOS Intel、Windows x64 和 Windows ARM64。Linux 压缩包是静态链接。Windows 压缩包不需要单独安装 Visual C++ 运行库。发布页上有 `SHA256SUMS`。`v0.1.0-rc4` 是第一份带这些文件的发布。这仍是开发者预览，不是 MySQL 8.0 即插即用。

```bash
# 解压本机对应的压缩包后（Linux 或 macOS）
./rusql-server --version
./rusql-server --port 3307 --data-dir ./rusql-data
```

**另外**：功能或缺陷修复只通过各自的拉取请求进入 `main`。用户缺陷记在 `docs/user_feedback/bugs.md`，结构化提案在 `docs/sbfp_logs.md`。功能请求记在 `docs/user_feedback/feats.md` 和 `docs/sip_logs.md`；写代码之前先更新产品规格和相关 ADR。非英文反馈同时保存原文和英文译文。工作流：[user-feedback.md](workflows/user-feedback.md)。

```bash
node scripts/harness-validate.mjs
```

## 0.1.0-rc4（2026-12-16）

**内容**：开发者预览测试标签，不是即插即用。`rusql-server --version` 打印 `0.1.0-rc4`。`SELECT VERSION()` 仍是 `8.0.33-rusql`。rc3 是上一个标签。议题 [#362](https://github.com/tanbamboo/rusql/issues/362)（M209）和 [#363](https://github.com/tanbamboo/rusql/issues/363)（M210）仍开放，所以这不是 MySQL 8.0 即插即用。

`USER()` 和 `SESSION_USER()` 返回 `user@客户端地址`。`CURRENT_USER()` 仍是 `user@账号主机`。`CONNECTION_ID()` 是本服务器的连接号。`SHOW DATABASES` 不列出内部库 `rusql`。解析失败使用 MySQL 的 errno 1064 句式（`near '...' at line N`）。`VERSION()` 故意保持 `8.0.33-rusql`：握手和 binlog 头使用同一个标识。

`INSTALL PLUGIN` 和 `UNINSTALL PLUGIN` 返回 errno **1064**。rusql 不加载那个库。`WINDOW w AS (...)` 可以被 `OVER w` 复用。`ANALYZE TABLE t` 保存行数和一个小的数值直方图。较大的两表 `INNER JOIN` 会使用哈希连接，`EXPLAIN` 写 `Using hash join`。`CREATE TEMPORARY TABLE … ENGINE=MEMORY` 只在这条连接上存在，断开后消失。`ENGINE=InnoDB` 仍是默认。`ENGINE=foo` 是 errno 1286。mysql-test 连线子集列出 500 个可移植用例。CI 下限是 500 个套件。MySQL 差距探测会在允许清单之外的仅 rusql 差距上失败。

本标签清单：98 一致、0 差异、0 缺口。报告：[fundamental-protocol-suite-2026-12-16-rc4.md](reports/fundamental-protocol-suite-2026-12-16-rc4.md)。摘要：[v0.1.0-rc4-test-report.md](reports/v0.1.0-rc4-test-report.md)。

对 rusql 跑 MariaDB 10.11 的 `mariadb-test` 切片仍然是 30 条里 0 条通过。没有任何一条比较了 `.result`：MariaDB 客户端不置 `CLIENT_DEPRECATE_EOF`，其余用例死在第一条被拒绝的语句上，多数是 `mtr` 辅助过程。这不是基础 SQL 的比较，不取代 `mysql-diff`，也不表示 MySQL 8.0 已经完成。报告：[mariadb-test-rusql-2026-12-16.md](reports/mariadb-test-rusql-2026-12-16.md)。

```bash
cargo test
python3 scripts/fundamental-protocol-suite.py
node scripts/mysql-diff.mjs
node scripts/mysql-gap-probe.mjs
```

## 先前：测试预发布 0.1.0-rc3（2026-12-16）

**内容**：开发者预览测试标签，不是即插即用。`rusql-server --version` 打印 `0.1.0-rc3`。`SELECT VERSION()` 仍是 `8.0.33-rusql`。这个标签包含原先没有新标签的后续修复：空库 `mysql`、`performance_schema` 和 `sys`，MySQL 8.0 的 15 列 `SHOW INDEX`，包含排序键同行的 `RANGE` 帧，以及排序规则 255，官方客户端打印 `苹果`。本标签清单：94 一致、4 差异、0 缺口。报告：[fundamental-protocol-suite-2026-12-16-rc3.md](reports/fundamental-protocol-suite-2026-12-16-rc3.md)。

仍有差异：`VERSION()` 是 `8.0.33-rusql`，`USER()` 主机和 `CONNECTION_ID()` 随连接变化，errno 1064 的解析器文本，以及 `SHOW DATABASES` 仍包含 `rusql`。这次运行里 `NOW()` 一致，它仍可能相差一秒。

```bash
cargo test -p rusql-server official_mysql_client_prints_utf8_apple
cargo test -p rusql-executor window_frame_range_sum_and_groups_error
python3 scripts/fundamental-protocol-suite.py
```

## 0.1.0-rc2 后续（2026-12-15，没有新标签）

**内容**：二进制版本仍是 `0.1.0-rc2`。`SHOW DATABASES` 列出空库 `mysql`、`performance_schema` 和 `sys`。`SHOW INDEX` 与 MySQL 8.0 的 15 列一致。`RANGE` 帧包含排序键的同行（对 id 1、2、4 的 `SUM(id)` 是 1、3、7）。字符串列使用排序规则 255，官方客户端打印 `苹果`。后续清单：94 一致、4 差异、0 缺口。报告：[fundamental-protocol-suite-2026-12-15-rc2-followup.md](reports/fundamental-protocol-suite-2026-12-15-rc2-followup.md)。

仍有差异：`VERSION()` 是 `8.0.33-rusql`，`USER()` 主机和 `CONNECTION_ID()` 随连接变化，errno 1064 的解析器文本，以及 `SHOW DATABASES` 仍包含 `rusql`。这次运行里 `NOW()` 一致，它仍可能相差一秒。

```bash
cargo test -p rusql-server official_mysql_client_prints_utf8_apple
cargo test -p rusql-executor window_frame_range_sum_and_groups_error
python3 scripts/fundamental-protocol-suite.py
```

## 测试预发布 0.1.0-rc2（2026-12-15）

**内容**：开发者预览测试标签，不是即插即用。`rusql-server --version` 打印 `0.1.0-rc2`。`SELECT VERSION()` 仍是 `8.0.33-rusql`。基础 MySQL 协议清单相对 MySQL 8.0.46 复测：89 一致、6 差异、3 缺口（原先 58 / 12 / 28）。报告：[fundamental-protocol-suite-2026-12-15-rc2.md](reports/fundamental-protocol-suite-2026-12-15-rc2.md)。

有意保留的差异：`VERSION()`、`USER()` 主机、`CONNECTION_ID()`、`SHOW DATABASES`（不编造 `mysql`、`performance_schema`、`sys`），以及大约差一秒的 `NOW()`。仍未关闭：`RANGE` 窗口帧、结果文本里 `苹果` 的 UTF-8 显示、`SHOW INDEX` 列布局，以及 errno 1064 的解析器文本（SQLSTATE 已是 `42000`）。

```bash
cargo test -p rusql-executor checklist_constraints
python3 scripts/fundamental-protocol-suite.py
```

## 上一版：M201 UDF `.so` 安全跳过（2026-11-09）

**内容**：原生 UDF 共享库因**安全**原因列为 **out of scope**。`CREATE FUNCTION … SONAME` / `CREATE AGGREGATE FUNCTION … SONAME` 返回 errno **1064**，不会加载库。SQL 存储函数（M63）仍可用。不是插件加载器（M202）。MySQL 8.0 兼容**尚未**完成。ADR：[adr-m201-udf-so.md](architecture/adr-m201-udf-so.md)。

```bash
cargo test -p rusql-sql udf_soname_rejected
```

```sql
CREATE FUNCTION myfunc RETURNS INTEGER SONAME 'udf_example.so';
-- 期望 errno 1064
```

## 前一项：M200 Clone / 数据目录快照（2026-11-09）

**内容**：`CLONE LOCAL DATA DIRECTORY = '/path'` 把服务器 `--data-dir` 复制到空目标目录（先 fsync WAL）。把该路径作为另一个 `--data-dir` 即可为副本播种。不是已加载的 `clone` 插件，也不是 `mysql.plugin` 中的一行。远程 `CLONE INSTANCE FROM` 会被拒绝。MySQL 8.0 兼容**尚未**完成。ADR：[adr-m200-clone.md](architecture/adr-m200-clone.md)。

```bash
cargo test -p rusql-storage clone_instance
cargo test -p rusql-executor clone
cargo test -p rusql-server clone_instance
```

```sql
CLONE LOCAL DATA DIRECTORY = '/path/to/empty/or/new/dir';
```

## 前一项：M199 Group Replication 成员子集（2026-11-09）

**内容**：`START GROUP_REPLICATION` / `STOP GROUP_REPLICATION` 驱动配置化的三成员成员桩。启动后，`performance_schema.replication_group_members` 在单主模式下返回三行 `ONLINE`。没有 XCom，不是 Oracle Group Replication 线协议，也不是 InnoDB Cluster。MySQL 8.0 兼容**尚未**完成。ADR：[adr-m199-group-replication.md](architecture/adr-m199-group-replication.md)。

```bash
cargo test -p rusql-storage group_replication
cargo test -p rusql-executor group_replication
cargo test -p rusql-server group_replication
```

```sql
START GROUP_REPLICATION;
SELECT MEMBER_ID, MEMBER_HOST, MEMBER_PORT, MEMBER_STATE, MEMBER_ROLE
  FROM performance_schema.replication_group_members;
STOP GROUP_REPLICATION;
```

## 前一项：开发者预览与公开发布路线图（2026-11-09）

**内容**：rusql 是 **开发者预览**，不是 MySQL 8.0 生产即插即用替代。[公开发布路线图](specs/public-release-roadmap.md) 编排 Stage 0 预览打包到 Stage 4 GA 发布。仅在 `main` 具备 M209 + M210 证据后才可宣称公开 GA 即插即用。M200 之后 Phase Z 仍余 M201–M210。MySQL 8.0 终极目标**尚未**完成。

```bash
node scripts/doc-parity.mjs
node scripts/check-changelog.mjs
```

## 前一项：M198 崩溃恢复（2026-10-29）

**内容**：`COMMIT` 返回之后杀掉服务器，再用同一个 `--data-dir` 启动，已提交的行仍然在。默认同步模式会在那次返回之前 `fsync` `{data-dir}/rusql.wal`。文件末尾的撕裂半行会被丢掉。这不是 InnoDB 的 `.ibd` 表空间，也不是双写缓冲。`SELECT @@innodb_file_per_table` 是 errno **1193**。MySQL 8.0 兼容**尚未**完成。ADR：[adr-m198-innodb-tablespaces.md](architecture/adr-m198-innodb-tablespaces.md)。

```bash
cargo test -p rusql-storage crash_recovery
```

```sql
CREATE TABLE t (id INT PRIMARY KEY);
INSERT INTO t VALUES (1);
-- 这条语句返回后停掉进程，再用同一个 --data-dir 启动。
SELECT id FROM t;
```

## 上一篇：M197 FULLTEXT 布尔模式（2026-10-29）

**内容**：`CREATE FULLTEXT INDEX ft ON t (body)` 之后，`WHERE MATCH(body) AGAINST ('+foo' IN BOOLEAN MODE)` 返回包含单词 `foo` 的行。该列列表上没有 FULLTEXT 索引是 errno **1191**。非文本列是 errno **1283**。自然语言模式和查询扩展是 errno **1235**。这不是 InnoDB 相关度分数。MySQL 8.0 兼容**尚未**完成。ADR：[adr-m197-fulltext.md](architecture/adr-m197-fulltext.md)。

```bash
cargo test -p rusql-storage fulltext
cargo test -p rusql-executor match_against
cargo test -p rusql-server match_against
```

```sql
CREATE TABLE ft_t (id INT PRIMARY KEY, body VARCHAR(64));
INSERT INTO ft_t VALUES (1, 'foo bar'), (2, 'baz qux');
CREATE FULLTEXT INDEX ft_body ON ft_t (body);
SELECT id FROM ft_t WHERE MATCH(body) AGAINST ('+foo' IN BOOLEAN MODE);
```

## 上一篇：M196 GIS / 空间（2026-10-28）

**内容**：`POINT`（以及其他几何类型）会存储值。`ST_AsText(ST_GeomFromText('POINT(1 2)'))` 返回 `POINT(1 2)`。接受 SRID **0**、**4326** 和 **3857**。其他 SRID 是 errno **3548**。把线插入 `POINT` 列是 errno **1416**。SRID 3857 不做投影。`ST_Contains` 和空间索引不在这一片。MySQL 8.0 兼容**尚未**完成。ADR：[adr-m196-gis.md](architecture/adr-m196-gis.md)。

```bash
cargo test -p rusql-executor st_astext
cargo test -p rusql-server st_astext
```

```sql
CREATE TABLE gis_t (id INT PRIMARY KEY, p POINT);
INSERT INTO gis_t VALUES (1, ST_GeomFromText('POINT(1 2)'));
SELECT ST_AsText(p) FROM gis_t;
```

## 上一篇：M195 错误日志 `--log-error`（2026-10-28）

**内容**：`--log-error=PATH`（也接受 `--log_error`）把启动、登录失败（errno **1045**）和 SQL 错误写进该文件。不传该开关时不创建文件，stderr 上的 tracing 保持原样（`@@log_error` 为 `stderr`）。不写密码。`SET GLOBAL log_error` 是 errno **1238**。`SET` 和 `SET SESSION` 是 errno **1229**。没有日志轮转，MySQL 8.0 兼容**尚未**完成。ADR：[adr-m195-error-log.md](architecture/adr-m195-error-log.md)。

```bash
cargo test -p rusql-executor log_error
cargo test -p rusql-server log_error
```

```bash
cargo run -p rusql-server -- --port 3307 --data-dir ./rusql-data --log-error ./rusql-data/rusql.err
```

## 此前：M194 `information_schema.INNODB_*`（2026-10-28）

**内容**：对 `information_schema.INNODB_TRX` 和 `information_schema.INNODB_LOCKS` 的 `SELECT` 返回行，而不是 errno **1146**。打开的 `BEGIN` 会显示 `TRX_STATE` 为 `RUNNING` 以及连接 id。行锁的 `LOCK_ID` 以 `rusql:` 开头。其余 `INNODB_*` 名字仍是 errno **1146**。`TRX_WEIGHT` 是 errno **1054**。MySQL 8.0 已移除 `INNODB_LOCKS`；rusql 仍然应答。不是 InnoDB 表空间，MySQL 8.0 兼容**尚未**完成。ADR：[adr-m194-innodb-schema.md](architecture/adr-m194-innodb-schema.md)。

```bash
cargo test -p rusql-executor innodb_trx
cargo test -p rusql-server innodb_trx
```

```sql
SELECT TRX_ID, TRX_MYSQL_THREAD_ID
  FROM information_schema.INNODB_TRX
  WHERE TRX_ID = '___none___';
```

## 此前：M193 实时 SHOW ENGINE INNODB STATUS（2026-10-28）

**内容**：`SHOW ENGINE INNODB STATUS` 仍返回一行（`Type`、`Name`、`Status`）。`Status` 现在在 `INNODB MONITOR OUTPUT` 头部下列出打开的 rusql 事务及其行锁/间隙锁。`InnoDB` 是兼容名。没有缓冲池小节，也没有互斥量计数。未知引擎仍是 errno **1286**。不是 `information_schema.INNODB_*`，MySQL 8.0 兼容**尚未**完成。ADR：[adr-m193-innodb-status.md](architecture/adr-m193-innodb-status.md)。

```bash
cargo test -p rusql-executor innodb_status_live
cargo test -p rusql-server show_engine_innodb_status
```

```sql
BEGIN;
SHOW ENGINE INNODB STATUS;
COMMIT;
```

## 上一版：M192 通用查询日志（2026-10-28）

**内容**：`general_log` 打开时，连接、每条完成的 `COM_QUERY` 和 `COM_QUIT` 会追加到通用查询日志。日志默认关闭，因此不会创建文件。密码字面量保存为 `'<redacted>'`。不写结果行。`general_log` 和 `general_log_file` 仅全局（会话 `SET` 是 errno **1229**）。不是慢查询日志，MySQL 8.0 兼容**尚未**完成。ADR：[adr-m192-general-log.md](architecture/adr-m192-general-log.md)。

```bash
cargo test -p rusql-executor general_log
cargo test -p rusql-server general_log
```

```sql
SET GLOBAL general_log = ON;
SELECT 1;
```

## 先前：M191 慢查询日志（2026-10-28）

**内容**：`slow_query_log` 打开时，慢于 `long_query_time` 的语句会追加到慢查询日志。日志默认关闭，因此不会创建文件。`SET SESSION long_query_time = 0` 会记下每一条完成的 `COM_QUERY`。`slow_query_log` 和 `slow_query_log_file` 仅全局（会话 `SET` 是 errno **1229**）。密码字面量保存为 `'<redacted>'`。不写 `COM_CHANGE_USER`。`Slow_queries` 仍为 `0`。不是通用查询日志，MySQL 8.0 兼容**尚未**完成。ADR：[adr-m191-slow-query-log.md](architecture/adr-m191-slow-query-log.md)。

```bash
cargo test -p rusql-executor slow_query_log
cargo test -p rusql-server slow_query_log
```

```sql
SET GLOBAL slow_query_log = ON;
SET SESSION long_query_time = 0;
SELECT 1;
```

## 先前：M190 实时 `SHOW STATUS`（2026-10-27）

**内容**：`SHOW STATUS`、`SHOW SESSION STATUS` 和 `SHOW GLOBAL STATUS` 仍返回文档化的 `Variable_name` / `Value` 目录。`Questions` 统计进程启动以来的 `COM_QUERY` 包（包含当前语句）。`Uptime` 是进程启动以来的整秒数。`Threads_connected` 是连接数。Session 与 global 共用这份进程级列表。其余名字仍是常量（`Slow_queries` 为 `0`）。`Com%` 匹配不到行。`FLUSH STATUS` 仍是 errno **1235**。不是完整的 MySQL 8.0 状态变量，兼容**尚未**完成。ADR：[adr-m190-show-status.md](architecture/adr-m190-show-status.md)。

```bash
cargo test -p rusql-executor show_status_live
cargo test -p rusql-server show_status_live
```

## 上一版：M189 `performance_schema` 存根（2026-10-27）

**内容**：对 `performance_schema.session_variables`、`global_variables`、`accounts`、`events_statements_summary_by_digest` 和 `threads` 的 `SELECT` 成功。变量表使用已文档化的 `SHOW VARIABLES` 清单。`accounts`、摘要表和 `threads` 为空。其他 `performance_schema` 名字是 errno **1146**（`threads` 不是其中之一）。不是完整 instrument，MySQL 8.0 兼容**尚未**完成。ADR：[adr-m189-performance-schema.md](architecture/adr-m189-performance-schema.md)。

```bash
cargo test -p rusql-executor performance_schema
cargo test -p rusql-server performance_schema
```

## 上一版：M188 企业插件范围外（2026-10-27）

**内容**：Oracle 企业版插件是显式跳过。rusql 不加载 `audit_log`、`mysql_firewall`、`data_masking` / `component_masking` 或 `thread_pool` 插件（以及 ADR 中的其他名字）。`--audit-log` 仍是 M185 的 JSON 文件。`performance_schema`、`validate_password`、半同步、`group_replication` 和 `clone` 不属于这次跳过。MySQL 8.0 兼容**尚未**完成。ADR：[adr-m188-enterprise-plugins.md](architecture/adr-m188-enterprise-plugins.md)。

```bash
node scripts/doc-parity.mjs
```

## 上一版：M187 `FLUSH PRIVILEGES`（2026-10-27）

**内容**：`FLUSH PRIVILEGES` 把 `mysql.user.json` 重新加载到活动授权目录（OK）。下一次登录看到被替换的文件。其他账号是 errno **1227**。损坏的文件是 errno **1105**。`FLUSH TABLES` / `FLUSH HOSTS` / `FLUSH STATUS` 是 errno **1235**，并且不执行。ADR：[adr-m187-flush-privileges.md](architecture/adr-m187-flush-privileges.md)。

```bash
cargo test -p rusql-executor flush_privileges
cargo test -p rusql-server flush_privileges
```

## 上一版：M186 `mysql.user` 表形状（2026-10-27）

**内容**：`SELECT Host, User, plugin, ssl_type FROM mysql.user` 返回登录账号（不是 errno 1146）。`REQUIRE SSL` 的 `ssl_type` 为 `ANY`，否则为空。`authentication_string` 不是列（errno **1054**），因此结果里没有密码哈希。无权限的 `SELECT` 是 errno **1142**。ADR：[adr-m186-mysql-user.md](architecture/adr-m186-mysql-user.md)。

```bash
cargo test -p rusql-executor mysql_user_table
```

## 上一版：M185 JSON 审计日志（2026-10-27）

**内容**：`--audit-log ./audit.jsonl` 为连接、每条完成的 `COM_QUERY` 和断开各追加一行 JSON。不传该标志则不创建文件。语句文本中的密码会脱敏。不保存结果行。**不是** Oracle MySQL 企业版审计插件。ADR：[adr-m185-audit-log.md](architecture/adr-m185-audit-log.md)。

```bash
cargo test -p rusql-server audit_log
```

## 上一版：M184 账号级 REQUIRE SSL（2026-10-27）

**内容**：`CREATE USER` / `ALTER USER … REQUIRE SSL` 用 errno **1045** 拒绝明文登录，并允许在 M181 监听器上通过 TLS 登录。其他账号仍可明文连接。`SHOW CREATE USER` 包含 `REQUIRE SSL`。`REQUIRE X509` 以及密码套件/颁发者/主题形式为 errno **1064**。ADR：[adr-m184-require-ssl.md](architecture/adr-m184-require-ssl.md)。

```bash
cargo test -p rusql-server require_ssl
```

## 上一版：M183 密码策略（2026-10-26）

**内容**：`PASSWORD EXPIRE` 把账号标为过期。登录仍然成功，`COM_QUERY` 返回 errno **1820**，直到该账号修改密码。密码重用是 errno **3638**。`validate_password` 在 `SET GLOBAL validate_password.policy` 之前保持关闭。不是插件 `.so`。ADR：[adr-m183-password-policy.md](architecture/adr-m183-password-policy.md)。

```bash
cargo test -p rusql-protocol password_expire
cargo test -p rusql-server password_expire
```

## 上一版：M182 角色（2026-10-26）

**内容**：`CREATE ROLE`、`DROP ROLE`、`GRANT role TO user`、`REVOKE role FROM user`、`SET ROLE` 与 `CURRENT_ROLE()`。授予角色的权限只在 `SET ROLE` 之后生效。`SHOW GRANTS` 会列出角色行。撤销角色后，下一条语句不再拥有该权限。不含强制角色。ADR：[adr-m182-roles.md](architecture/adr-m182-roles.md)。

```bash
cargo test -p rusql-sql create_role
cargo test -p rusql-executor roles
cargo test -p rusql-server roles_grant_set_role_allows_select
```

## 上一版：M181 TLS `--ssl-cert` / `--ssl-key`（2026-10-26）

**内容**：同时传入 `--ssl-cert` 与 `--ssl-key`（PEM）后，服务器向客户端出示该证书。`mysql --ssl-mode=REQUIRED` 可以连上。不传这两个参数时握手不通告 SSL，因此 `REQUIRED` 失败，明文客户端保持可用。`--require-secure-transport` 用 errno **3159** 拒绝明文登录。向没有证书的服务器发送 SSL 请求是 errno **1043**。不是账号级 `REQUIRE SSL` / X509。不要提交私钥。ADR：[adr-m181-tls.md](architecture/adr-m181-tls.md)。

```bash
cargo test -p rusql-server tls_listen
cargo test -p rusql-protocol ssl_request
```

## 上一版：M176 @@gtid_executed 持久化（2026-10-26）

**内容**：`SELECT @@gtid_executed` / `@@global.gtid_executed` 返回 `{data_dir}/gtid.json` 中的已执行 GTID 集（MySQL 形 `uuid:interval` 文本）。全新服务器返回空字符串。`COMMIT` 记录本机产生的 GTID。`START SLAVE` 记录已应用的 GTID。重启后仍是同一文本。`@@session.gtid_executed` 被拒绝（errno 1238，仅 GLOBAL）。同一文本填入 `SHOW MASTER STATUS` / `SHOW BINARY LOG STATUS` 与 `SHOW SLAVE STATUS` / `SHOW REPLICA STATUS` 的 `Executed_Gtid_Set`，以及 `SHOW GLOBAL VARIABLES LIKE 'gtid_executed'`。只读（SET errno 1238）。不含 `gtid_mode` 切换、Group Replication 集合、`Retrieved_Gtid_Set` 或 `mysql.gtid_executed` 表。

```bash
cargo test -p rusql-storage gtid_executed
cargo test -p rusql-executor gtid_executed
cargo test -p rusql-server gtid_executed
```

## 上一版：M180 行事件 v2 / 部分行镜像（2026-10-26）

**内容**：已提交的 `INSERT` / `UPDATE` / `DELETE` 写入 MySQL 行事件 v2（类型 30 / 31 / 32），带 2 字节 extra-data 长度。`SET binlog_row_image = FULL|MINIMAL|NOBLOB`（也可 `SET GLOBAL`）选择镜像。默认是 **FULL**。`MINIMAL` 的更新前镜像只含定位行的列，更新后镜像只含发生变化的列，因此只改一列不会改写其他列。`NOBLOB` 省略未变化的 BLOB/TEXT 列。`INSERT` 在任何模式下仍记录全部列。取值保存在 `{data_dir}/binlog-row-image.json`。非法取值 errno **1231**。损坏的 v2 头在应用时 errno **1610**。不含 `binlog_row_value_options`。用 `SELECT @@binlog_row_image` 读取。

```bash
cargo test -p rusql-storage row_event_v2
cargo test -p rusql-storage update_rows_partial
cargo test -p rusql-protocol row_event_v2
cargo test -p rusql-server row_event_v2_partial
```

## 上一版：M179 CHANGE MASTER TO / START SLAVE（2026-10-26）

**内容**：用 `CHANGE MASTER TO MASTER_HOST=…, MASTER_PORT=…, MASTER_USER=…`（可选 `MASTER_PASSWORD`、`MASTER_LOG_FILE`、`MASTER_LOG_POS`）或 MySQL 8.0.23+ 的 `CHANGE REPLICATION SOURCE TO SOURCE_*` 持久化副本连接配置。`START SLAVE` / `START REPLICA` 连接源端、做一次性 `COM_BINLOG_DUMP`，并把行事件应用到已存在的表。`STOP SLAVE` / `STOP REPLICA` 同时停止 IO 与 SQL。`SHOW SLAVE STATUS` / `SHOW REPLICA STATUS` 返回文档化子集（`Master_Host`/`User`/`Port`、`Slave_IO_Running`/`Slave_SQL_Running`、`Last_IO_Error`/`Last_SQL_Error`、GTID 桩）。错误号：未配置 **1200**，运行中修改源 **1198**，端口 0 为 **1231**，连不上源为 **2003**。目录文件：`{data_dir}/replica.json`（注意目录权限；密码不写日志）。不含 SSL 副本选项（忽略）、`MASTER_DELAY`、GTID auto-position。

```bash
cargo test -p rusql-sql replica_control
cargo test -p rusql-storage start_slave
cargo test -p rusql-executor change_master
cargo test -p rusql-server change_master_start_stop_slave_status
```

## 上一版：M178 拒绝半同步（2026-10-26）

**内容**：副本请求半同步时，不会得到虚假 ACK，也不会一直等待。`SET @rpl_semi_sync_slave=1` 之后的 `COM_BINLOG_DUMP` 立刻返回 errno **1524**（插件 `rpl_semi_sync_master` 未加载）。普通 dump 上的 ACK 包（魔数 `0xef`）同样报这个错误。未请求半同步的 dump 仍是 `0x00` + 事件。`COMMIT` 仍是异步 WAL——rusql 不等待副本，也不宣称 after_commit 持久性。不会把半同步插件记成已加载。

```bash
cargo test -p rusql-protocol semisync
cargo test -p rusql-server semisync
```

## 上一版：M177 手动提升副本（2026-10-26）

**内容**：用 `SET GLOBAL super_read_only=ON` 隔离某个数据目录的写入（所有账号 errno 1290），再用 `SET GLOBAL read_only=OFF` 提升（同时关闭 `super_read_only`）。角色保存在 `{data_dir}/replica-role.json`，重启后仍在。rusql 不会自动提升，也不会修改其他数据目录。不是 Group Replication，也不是 `@@gtid_executed`（M176）。

```bash
cargo test -p rusql-storage replica_promote
cargo test -p rusql-executor global_read_only_assignment
cargo test -p rusql-server replica_promote
```

## 上一版：M175 实时 SHOW MASTER STATUS（2026-10-17）

**内容**：`SHOW MASTER STATUS` 与 MySQL 8.4 的 `SHOW BINARY LOG STATUS` 返回当前 binlog 的实时 `File` 与 `Position`（事务 `COMMIT` 后 `Position` 前进）。`Binlog_Do_DB`、`Binlog_Ignore_DB` 仍为空桩；`Executed_Gtid_Set` 由 M176 填充。`SHOW BINARY LOGS` 不变。

```bash
cargo test -p rusql-storage master_binlog_status
cargo test -p rusql-executor show_master_status
cargo test -p rusql-server show_master_status
```

## 上一版：M174 binlog heartbeat 事件（2026-10-17）

**内容**：空闲的 `COM_BINLOG_DUMP` follow（flags `0`）按定时器发送合成 `HEARTBEAT_LOG_EVENT`（类型 27），避免副本 IO 线程超时断开。默认间隔 30 秒（`RUSQL_MASTER_HEARTBEAT_PERIOD_SECS`）；扩展 dump 包可在文件名后携带 replica `master_heartbeat_period`（纳秒，限制 1–3600 秒）。heartbeat 不写入 binlog 文件；`apply_binlog_file` / `apply_binlog_bytes` 忽略。`BINLOG_DUMP_NON_BLOCK` 不发送 heartbeat。不含 semi-sync（M178）或 `COM_BINLOG_DUMP_GTID`。

```bash
cargo test -p rusql-protocol heartbeat
cargo test -p rusql-storage heartbeat
cargo test -p rusql-server binlog_heartbeat
```

## 上一版：M173 GTID_LOG_EVENT 类型 33（2026-10-17）

**内容**：每次事务 `COMMIT` 在 row 或 `QUERY_EVENT` 之前写入 `GTID_LOG_EVENT`（类型 33）。GTID 来自 `{data_dir}/gtid.json`（M58 MVP UUID 格式）。`COM_BINLOG_DUMP` 包含类型 33；`apply_binlog_file` 遇到 GTID 不会中止并继续回放 DML；`apply_binlog_bytes` 可跳过 `GtidState.applied` 中已有的 GTID。`SHOW BINLOG EVENTS` 列出 `Gtid` 及 `GTID_NEXT` 信息。不含 `@@gtid_executed`（M176）或校验和字节。

```bash
cargo test -p rusql-storage gtid_event
cargo test -p rusql-server gtid_dump
cargo test -p rusql-server binlog_dump
```

## 上一版：M172 COM_QUERY 中的 DELIMITER（2026-10-17）

**内容**：COM_QUERY 接受客户端 `DELIMITER` 行（无操作 OK），并按会话分隔符拆分脚本，使 `CREATE PROCEDURE … BEGIN …; END//` 类批次可通过协议创建过程。连接 reset/change user 时分隔符恢复为 `;`。字符串字面量内的分号不会被当作分隔符。不是服务端 mysql 客户端；Docker MySQL 的 mysql-diff 仍使用单语句 `CREATE`。

```bash
cargo test -p rusql-sql delimiter_stub
cargo test -p rusql-server delimiter_stub
cargo test -p rusql-server run_mysql_test_subset -- --exact run_mysql_test_subset
```

## 上一版：M171 触发器时机（2026-10-17）

**内容**：六种 MySQL 行级触发器时机（`BEFORE`/`AFTER` × `INSERT`/`UPDATE`/`DELETE`）在对应 DML 上执行。`BEFORE INSERT`/`UPDATE` 支持 `SET NEW.col`；`BEFORE DELETE` 可用 `SIGNAL` 中止 DML。`AFTER INSERT` 与既有 `AFTER UPDATE`/`DELETE` 一样用 `NEW`/`OLD` 替换执行副作用 DML。`DROP TRIGGER IF EXISTS` 解析已修复。非语句级触发器或同一时机多触发器（`FOLLOWS`）。

```bash
cargo test -p rusql-executor trigger_before_update
cargo test -p rusql-executor trigger_timings
node scripts/mysql-diff.mjs
```

## 上一版：M170 条件 handler（2026-10-17）

**内容**：`DECLARE CONTINUE HANDLER FOR NOT FOUND` 捕获游标无数据（errno **1329**）并继续执行；`DECLARE EXIT HANDLER FOR SQLEXCEPTION` 在 `SIGNAL` 时运行 handler 并离开块且不必使整个 `CALL` 失败。可按 MySQL errno 声明 handler。未处理的 `SIGNAL` 仍向客户端返回 ERR；handler 内 `RESIGNAL` 重新抛出被捕获条件。非 `UNDO` handler 或 `GET DIAGNOSTICS`。

```bash
cargo test -p rusql-sql handler_decl
cargo test -p rusql-executor handler_
cargo test -p rusql-server procedure_handlers
```

## 上一版：M169 过程游标（2026-10-17）

**内容**：`DECLARE cur CURSOR FOR SELECT …`、`OPEN cur`、`FETCH cur INTO v`、`CLOSE cur` 在 `CALL` 中执行并把行写入局部变量。每次 `CALL` 仅一个打开游标（重复 `OPEN` errno **1326**）。未打开时 `FETCH`/`CLOSE` errno **1325**；未声明游标 **1328**；读完最后一行后 `FETCH` errno **1329**（可用 M170 `NOT FOUND` handler 捕获）。非嵌套/可更新游标。

```bash
cargo test -p rusql-sql cursor_decl
cargo test -p rusql-executor cursor_fetch
cargo test -p rusql-server procedure_cursors
```

## 上一版：M168 过程控制流（2026-10-17）

**内容**：`IF … THEN … ELSE … END IF`、`WHILE … DO … END WHILE`、带标签的 `LOOP` / `LEAVE` 在 `CALL` 中实际执行（非仅解析）。错误 `LEAVE` 标签 errno **1308**。每次 `CALL` 的 `WHILE`/`LOOP` 合计最多 **1_000_000** 次迭代（文档化上限）。非 `REPEAT` / `CASE` 语句 / `GOTO`。

```bash
cargo test -p rusql-executor proc_if
cargo test -p rusql-executor proc_while
cargo test -p rusql-server procedure_control_flow
```

## 上一版：M167 DECLARE 变量（2026-10-17）

**内容**：`CREATE PROCEDURE gap_decl() BEGIN DECLARE n INT DEFAULT 1; SET n = n + 1; SELECT n; END` 后 `CALL gap_decl()` 返回 `2`。过程体内裸标识符为局部变量；`@name` 仍为用户变量。在其他语句之后 `DECLARE` 会在 `CREATE PROCEDURE` 时失败，errno **1337**（i18n）。重复声明 errno **1338**。非游标/handler（M169/M170）。

```bash
cargo test -p rusql-sql declare_var
cargo test -p rusql-executor declare_var
cargo test -p rusql-server procedure_declare_var
```

## 上一版：M166 SIGNAL / RESIGNAL（2026-10-17）

**内容**：过程体中 `SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'nope', MYSQL_ERRNO = 1644` 后 `CALL` 返回 errno **1644**、SQLSTATE **45000**、消息 **nope**。未指定 `MYSQL_ERRNO` 的 `SIGNAL SQLSTATE '45000'` 默认 errno **1644**（i18n 默认消息）。无 handler 时的 `RESIGNAL` 为 errno **1645**（M170 前）。非 `GET DIAGNOSTICS` 或游标（M169）。

```bash
cargo test -p rusql-sql parse_signal
cargo test -p rusql-executor signal
cargo test -p rusql-server procedure_signal
```

## 上一版：M165 存储过程 OUT / INOUT 参数（2026-10-17）

**内容**：`CREATE PROCEDURE p(OUT x INT) BEGIN SET x = 3; END` 后 `CALL p(@a)`；`SELECT @a` → `3`。`INOUT` 读取调用方用户变量并写回（如 `SET x = x + 1`）。`OUT`/`INOUT` 实参为字面量时 errno **1414**（i18n）。`SHOW CREATE PROCEDURE` 与 `information_schema.PARAMETERS` 包含 `OUT`/`INOUT`。仅 `IN` 的过程（M132）不变。非游标（M169）。

```bash
cargo test -p rusql-sql procedure_out
cargo test -p rusql-executor procedure_out
cargo test -p rusql-server procedure_out_inout
```

**限制**：rusql 仍**不是** MySQL 8.0 即插即用替代。Phase V–Z（含 M209/M210）仍待实现。

## 上一版：M164 GET_LOCK 超时等待（2026-10-17）

**内容**：`GET_LOCK(name, timeout)` 在 `timeout > 0` 时最多阻塞该秒数（负超时则一直等到空闲）；`timeout 0` 仍立即返回 `1`/`0`。持有者 `RELEASE_LOCK` 会唤醒等待者。`IS_FREE_LOCK` / `IS_USED_LOCK` 报告锁状态。NULL/空名称 errno **3057**；名称超过 64 字节 errno **1470**（i18n）。非 InnoDB 行锁（M157）。

```bash
cargo test -p rusql-core user_lock
cargo test -p rusql-executor get_lock_timeout
cargo test -p rusql-server get_lock_timeout
```

**限制**：阻塞发生在查询执行路径内；非亚秒级超时精度。rusql 仍**不是** MySQL 8.0 即插即用替代。Phase V–Z（含 M209/M210）仍待实现。

## 上一版：M163 LOCK TABLES / UNLOCK TABLES（2026-10-17）

**内容**：会话级 `LOCK TABLES t READ|WRITE` 与 `UNLOCK TABLES`（mysqldump 风格表锁）。**`WRITE`** 阻塞其他会话直至解锁或 errno **1205**（i18n）。**`READ`** 允许并发读、阻塞写。未知表 errno **1146**；锁模式下访问未锁定表 errno **1100**；对 `READ` 锁表写入 errno **1099**（i18n）。`LOCK TABLES` 隐式提交已打开事务。

```bash
cargo test -p rusql-storage table_locks
cargo test -p rusql-executor table_lock
cargo test -p rusql-server lock_tables
```

**限制**：非 `READ LOCAL`、全局读锁或视图/临时表。rusql 仍**不是** MySQL 8.0 即插即用替代。Phase U–Z（含 M209/M210）仍待实现。

## 上一版：M162 XA 事务（2026-10-17）

**内容**：单分支 XA（`XA START 'xid'` … `END` … `PREPARE` … `COMMIT`/`ROLLBACK`）。`PREPARE` 将待提交 DML fsync 到增量 WAL；重启后已准备 xid 仍出现在 `XA RECOVER`。非法状态转换 errno **1399**（i18n）。普通 `BEGIN`/`COMMIT` 不变。

```bash
cargo test -p rusql-storage xa
cargo test -p rusql-server xa
```

**限制**：仅引号单段 xid — 无 `JOIN`/`RESUME`/`ONE PHASE` 或多资源 XA。rusql 仍**不是** MySQL 8.0 即插即用替代。Phase U–Z（含 M209/M210）仍待实现。

## 上一版：M161 间隙锁 / next-key 锁（2026-10-17）

**内容**：ADR [adr-m161-gap-next-key-locks.md](../architecture/adr-m161-gap-next-key-locks.md)。在 **REPEATABLE READ** 或 **SERIALIZABLE** 下，对 PK **范围** 的 `SELECT … FOR UPDATE`（如 `WHERE id BETWEEN 10 AND 20`）持有该区间间隙锁。其他连接向区间内 **INSERT** 主键会阻塞至提交或 errno **1205**（i18n）。间隙等待参与 M160 死锁检测（errno **1213**）。**READ COMMITTED** 不加间隙锁。

```bash
cargo test -p rusql-storage gap_lock
cargo test -p rusql-server gap_lock
```

**限制**：单列 PK、字面量 `INSERT … VALUES` 等待路径、`BETWEEN` / 简单 PK 范围 `AND` — 非完整 InnoDB next-key 矩阵、`FOR SHARE` 间隙或 SERIALIZABLE 谓词锁扩展。rusql 仍**不是** MySQL 8.0 即插即用替代。Phase U–Z（含 M209/M210）仍待实现。

## 上一版：M160 死锁检测（2026-10-17）

**内容**：冲突行锁（M157）现检测 wait-for 环，而非一直阻塞到 `innodb_lock_wait_timeout`。典型反向顺序双行 `UPDATE`：一连接得到 errno **1213**（i18n）且事务回滚；另一连接继续完成。牺牲者规则：环内最高 connection id（文档化 MVP）。

```bash
cargo test -p rusql-storage deadlock
cargo test -p rusql-server deadlock
```

**限制**：非 performance_schema 或 InnoDB 式牺牲者权重。rusql 仍**不是** MySQL 8.0 即插即用替代。Phase U–Z（含 M209/M210）仍待实现。

## 上一版：M159 SERIALIZABLE 隔离（2026-10-17）

**内容**：`SET SESSION TRANSACTION ISOLATION LEVEL SERIALIZABLE`（M84 覆盖）现改变引擎行为：**REPEATABLE READ** 快照，并对单列 PRIMARY KEY 基表的 plain `SELECT` 在返回行上隐式 **`FOR UPDATE`** 行锁（文档化 MVP — 非 InnoDB next-key/间隙锁；见 M161）。对已锁行的并发 `UPDATE` 与显式 `FOR UPDATE`（M157）一样阻塞。同一事务内第二次 `SELECT` 不会看到首次扫描后提交的幻行（RR 快照）。**READ COMMITTED** 与默认 RR 不变。

```bash
cargo test -p rusql-storage serializable
cargo test -p rusql-server serializable
```

**限制**：对无已锁行的范围插入尚不 gap 阻塞；JOIN/派生表 `SELECT` 尚不隐式加锁。rusql 仍**不是** MySQL 8.0 即插即用替代。Phase U–Z（含 M209/M210）仍待实现。

## 上一版：M158 READ COMMITTED 与快照（2026-10-17）

**内容**：`SET SESSION TRANSACTION ISOLATION LEVEL READ COMMITTED`（M84 覆盖）现改变显式事务的引擎行为：每条语句能看到其他连接自上一语句以来已提交的行。默认 **REPEATABLE READ** 在整个事务内保持 M32 快照（同一 `BEGIN` 内第二次 `SELECT` 看不到并发提交）。`READ UNCOMMITTED` 不启用脏读。

```bash
cargo test -p rusql-storage read_committed
cargo test -p rusql-server read_committed
cargo test -p rusql-server snapshot_isolation
```

**限制**：rusql 仍**不是** MySQL 8.0 即插即用替代。Phase U–Z（含 M209/M210）仍待实现。

## 上一版：M157 SELECT … FOR UPDATE 等待（2026-10-17）

**内容**：对单列 PRIMARY KEY 表，事务内 `SELECT … FOR UPDATE` 在 `COMMIT`/`ROLLBACK` 前持有排他行锁。另一连接对同一行的 `UPDATE` 会阻塞，直至释放或 `innodb_lock_wait_timeout`（默认 50 秒；`SET SESSION innodb_lock_wait_timeout`）返回 errno 1205（i18n）。M85 锁子句语法仍接受；`FOR SHARE` 尚不锁行；`NOWAIT`/`SKIP LOCKED` 尚不 fail-fast/跳过（非 M157 范围）。非间隙锁（M161）或无单列主键表不锁行。

```bash
cargo test -p rusql-storage for_update_wait
cargo test -p rusql-server for_update_wait
```

**限制**：rusql 仍**不是** MySQL 8.0 即插即用替代。Phase U–Z（含 M209/M210）仍待实现。

## 上一版：M156 information_schema.COLUMNS 扩展（2026-10-16）

**内容**：虚拟表 `information_schema.COLUMNS` 现填充 `COLUMN_DEFAULT`、`EXTRA`、`COLUMN_KEY`（接在既有 M12 列之后）。主键与 `AUTO_INCREMENT` 对应 `COLUMN_KEY=PRI` 且 `EXTRA` 含 `auto_increment`；VIRTUAL 生成列（M146）在 `EXTRA` 中为 `VIRTUAL GENERATED`。二级/唯一索引映射为 `MUL`/`UNI`；外键列为 `MUL`。查询不存在的 `information_schema` 表仍为 errno 1146；过滤到无表的 schema 返回空行。mysql-diff 套件 `information_schema_columns_extra`。

```bash
cargo test -p rusql-executor information_schema_columns
cargo test -p rusql-server columns_extra
```

**限制**：rusql 仍**不是** MySQL 8.0 的即插即用替代。Phase T 出口（简单 mysqldump 加载）及 Phase U–Z（含 M209/M210）仍待实现。

## 上一版：M155 RENAME TABLE 多对（2026-10-16）

**内容**：`RENAME TABLE t1 TO t1_old, t2 TO t1` 在一条语句中重命名多对表（原子交换）。未知源表 errno 1146；目标名冲突 errno 1050；出错时不部分生效。由 `rusql-sql` 解析，存储层 `rename_tables` 执行。单表 `ALTER TABLE … RENAME TO` 行为不变。mysql-diff 套件 `rename_table_multi`。

```bash
cargo test -p rusql-storage rename_table
cargo test -p rusql-executor rename_table
cargo test -p rusql-server rename_table_multi_pair
```

## 上一版：M154 CREATE TABLE LIKE / AS SELECT（2026-10-16）

**内容**：`CREATE TABLE t2 LIKE t1` 将列定义（PRIMARY KEY、默认值、CHECK、VIRTUAL 生成列）复制到空表；不复制 FOREIGN KEY、RANGE 分区或二级索引。`CREATE TABLE t3 AS SELECT id, n FROM t1` 按结果推断类型并插入行。未知 `LIKE` 源为 errno 1146。目标已存在时 `CREATE TABLE IF NOT EXISTS` 静默跳过。不支持对视图 `LIKE` 或 `AS SELECT *`。mysql-diff 套件 `create_table_like_ctas`。

```bash
cargo test -p rusql-executor create_table_like
cargo test -p rusql-executor create_table_as_select
cargo test -p rusql-server create_table_like_ctas
```

**限制**：rusql 仍**不是** MySQL 8.0 的即插即用替代。Phase T 在 M154 之后继续；Phase T–Z（含 M209/M210）仍待实现。

## 上一版：M153 ALTER TABLE 索引 DDL（2026-10-16）

**内容**：mysqldump 常用形式 `ALTER TABLE t ADD INDEX idx_n (n)`、`ALTER TABLE t DROP INDEX idx_n`、`DROP INDEX idx_n ON t`、`ALTER TABLE t ADD UNIQUE (n)` 可执行。`ADD UNIQUE` / `CREATE UNIQUE INDEX` 在 `INSERT`/`UPDATE` 上强制唯一（errno 1062）。WAL 记录 `drop_index`；`rusql-sql` 重写仅 dump 使用的 `DROP INDEX` 写法。不支持 `ALGORITHM`/`LOCK` 或全文索引。mysql-diff 套件 `alter_table_index`。

```bash
cargo test -p rusql-executor alter_index
cargo test -p rusql-sql alter_index
```

## 上一版：M152 RANGE 表分区（2026-10-16）

**内容**：`CREATE TABLE t (id INT PRIMARY KEY) PARTITION BY RANGE (id) (PARTITION p0 VALUES LESS THAN (10), PARTITION p1 VALUES LESS THAN MAXVALUE)` 创建目录与各分区堆；`INSERT` 路由行；`SELECT … WHERE id = 5` 仅读 `p0`；EXPLAIN `Extra` 为 `partitions: p0`。HASH/LIST/KEY 拒绝（i18n）。ADR：[adr-m152-range-partitioning.md](../architecture/adr-m152-range-partitioning.md)。mysql-diff 套件 `partition_range`。

```bash
cargo test -p rusql-storage partition_range
cargo test -p rusql-executor partition_range
cargo test -p rusql-server partition_range
```

## 上一版：M151 函数索引（2026-10-16）

**内容**：`CREATE TABLE t (id INT PRIMARY KEY, n INT, INDEX ((n+1)))`；`INSERT` 后 `SELECT * FROM t WHERE n + 1 = 2` 走函数索引（EXPLAIN `type=ref`）。`CREATE INDEX … ((expr))` 支持列名、整数字面量与 `+` `-` `*` `/`；未知函数在 DDL 时报错（i18n）。不支持降序或前缀函数索引。mysql-diff 套件 `functional_index`。

```bash
cargo test -p rusql-storage functional_index
cargo test -p rusql-planner functional_index
cargo test -p rusql-server functional_index
```

**限制**：rusql 仍**不是** MySQL 8.0 的即插即用替代。Phase T 在 M151 之后继续；Phase T–Z（含 M209/M210）仍待实现。

## 上一版：M150 不可见列 / 索引（2026-10-16）

**内容**：`CREATE TABLE t (id INT PRIMARY KEY, n INT INVISIBLE)` 使 `SELECT *` 省略 `n`；`SELECT n` 仍可用。无默认值的不可见列在 `INSERT` 中必须赋值（errno 1364，i18n）。`SHOW CREATE TABLE` 包含 `INVISIBLE`。`CREATE INDEX idx ON t (n) INVISIBLE` 标记不可见索引；EXPLAIN 与索引扫描会跳过。不支持 `ALTER … SET INVISIBLE`。mysql-diff 套件 `invisible_column`。

```bash
cargo test -p rusql-executor invisible_column
cargo test -p rusql-server invisible_column
```

**限制**：rusql 仍**不是** MySQL 8.0 的即插即用替代。Phase T 在 M150 之后继续；Phase T–Z（含 M209/M210）仍待实现。

## 此前：M149 DEFAULT 表达式（2026-10-16）

**内容**：`CREATE TABLE t (id INT PRIMARY KEY, n INT DEFAULT (1+2), ts DATETIME DEFAULT CURRENT_TIMESTAMP)` 在 catalog/WAL 中保存默认值。省略 `n` 的 `INSERT` 写入 `3`；`CURRENT_TIMESTAMP` 默认通过 `NOW()` 产生 datetime 字符串。`UPDATE t SET n = DEFAULT` 恢复 catalog 默认值。`CREATE TABLE` 时非法 `DEFAULT (expr)` 报错（i18n）。`SHOW CREATE TABLE` / `DESCRIBE` 显示默认值。不支持 `ALTER … SET DEFAULT` 或 VIRTUAL 生成列上的 DEFAULT。mysql-diff 套件 `default_expr`。

```bash
cargo test -p rusql-executor default_expr
cargo test -p rusql-sql default_expr
cargo test -p rusql-server default_expr
```

## 此前：M148 ENUM / SET 类型（2026-10-16）

**内容**：`CREATE TABLE t (id INT PRIMARY KEY, e ENUM('a','b'), s SET('a','b','c'))` 在堆行中保存成员字符串。合法 `INSERT`/`UPDATE` 成功；默认严格 `@@sql_mode` 下非法成员为 errno 1265（i18n）。`SET` 值规范为声明顺序（`'b,a'` → `'a,b'`）。`SHOW CREATE TABLE` 列出 `ENUM`/`SET` 成员。不支持数字 ENUM 下标或 `FIND_IN_SET`。mysql-diff 套件 `enum_set_types`。

```bash
cargo test -p rusql-executor enum_type
cargo test -p rusql-executor set_type
cargo test -p rusql-server enum_set_types
```

**限制**：rusql 仍**不是** MySQL 8.0 的即插即用替代。Phase T 在 M148 之后继续；Phase T–Z（含 M209/M210）仍待实现。

## 此前：M147 CHECK 约束（2026-10-16）

**内容**：`CREATE TABLE t (id INT PRIMARY KEY, n INT CHECK (n > 0))` 与 `CONSTRAINT c CHECK (expr)` 在 catalog/WAL 中保存检查表达式。`INSERT`/`UPDATE` 按行求值；违反为 errno 3819（i18n）。`SHOW CREATE TABLE` 含 `CHECK` 子句。不在 `SELECT` 上求值。`information_schema.TABLE_CONSTRAINTS` 的 CHECK 行未变。不支持 `CHECK NOT ENFORCED`、`ALTER TABLE … ADD CHECK` 或完整 MySQL 约束命名。mysql-diff 套件 `check_constraint`。

```bash
cargo test -p rusql-executor check_constraint
cargo test -p rusql-sql check_constraint
cargo test -p rusql-server check_constraint
```

**限制**：rusql 仍**不是** MySQL 8.0 的即插即用替代。Phase T 在 M147 之后继续；Phase T–Z（含 M209/M210）仍待实现。

## 此前：M146 VIRTUAL 生成列（2026-10-16）

**内容**：`CREATE TABLE t (id INT PRIMARY KEY, n INT, g INT AS (n + 1) VIRTUAL)` 在 catalog/WAL 中保存生成表达式；`SELECT g` 在读时计算 `n + 1`。`SHOW CREATE TABLE` 含 `AS (n + 1) VIRTUAL`（空格可能与 MySQL 略有不同）。对 `g` 显式 `INSERT`/`UPDATE` 为 errno 3105（i18n）。`INSERT (id, n)` 可省略 `g` 且 `SELECT` 仍返回计算值。`STORED` / `PERSISTENT` 生成列报错（i18n）。不实现 STORED 生成列、VIRTUAL 列索引（M151）或全部 MySQL 生成表达式函数。mysql-diff 套件 `generated_column_virtual`。

```bash
cargo test -p rusql-executor generated_column
cargo test -p rusql-storage generated_column
cargo test -p rusql-server generated_column_virtual
```

**限制**：rusql 仍**不是** MySQL 8.0 的即插即用替代。Phase T 自 M146 起；该合并后 Phase T–Z（含 M209/M210）仍待实现。

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

## 此前：M145 EXPLAIN FORMAT=JSON 桩（2026-10-15）

**内容**：`EXPLAIN FORMAT=JSON SELECT …` 返回一行一列（列名 `EXPLAIN`），单元格为 JSON 文档：必须有顶层 `query_block`，其下 `table` 含 `table_name`、`access_type`（与 M49 文本 `EXPLAIN` 相同访问路径），可选 `key` 与 `rows_examined_per_scan`。普通文本 `EXPLAIN` 不变。`EXPLAIN ANALYZE` 仍报错（不会静默返回错误计划）。不是完整 MySQL 优化器 JSON 或真实代价（M49/M205）。mysql-diff 套件 `explain_json` 使用 `compare_output: false`。

```bash
cargo test -p rusql-executor explain_json
cargo test -p rusql-server explain_json
```

**限制**：rusql 仍**不是** MySQL 8.0 的即插即用替代。本合并后 Phase S（M133–M145）在 `main` 上完成；Phase T–Z（含 M209/M210）仍待实现。

## 此前：M144 多表 UPDATE / DELETE（2026-10-14）

**内容**：`UPDATE t1 INNER JOIN t2 ON t1.id = t2.id SET t1.n = t2.n` 将匹配行的值写入 `t1`；`DELETE t1 FROM t1 INNER JOIN t2 ON t1.id = t2.id` 只删除 `t1` 中的匹配行。未知别名/列会报错；单表 DML 不变。目标表需单列主键。不实现多目标 DELETE 或外连接 DML。mysql-diff 套件 `multi_table_dml`。

```bash
cargo test -p rusql-executor multi_update
cargo test -p rusql-executor multi_delete
cargo test -p rusql-server multi_table_dml
```

**限制**：rusql 仍**不是** MySQL 8.0 的即插即用替代。

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

## 此前：M143 INSERT … SET（2026-10-13）

**内容**：`INSERT INTO t SET id=1, n=2` 与 `INSERT INTO t (id, n) VALUES (1, 2)` 插入同一行。未知列错误与列清单 `INSERT` 相同；重复主键为 errno 1062。`INSERT IGNORE … SET` 与 `INSERT IGNORE … VALUES` 一样跳过主键冲突。M68 `INSERT … SELECT` / `ON DUPLICATE KEY UPDATE` 与 M111 `REPLACE INTO` 不变。不是多表 INSERT。mysql-diff 套件 `insert_set`。

```bash
cargo test -p rusql-sql insert_set
cargo test -p rusql-executor insert_set
cargo test -p rusql-server insert_set
```

**限制**：rusql 仍**不是** MySQL 8.0 的即插即用替代。

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

## 此前：M142 GREATEST / LEAST（2026-10-13）

**内容**：`SELECT GREATEST(1, 3, 2)` 返回 `3`；`SELECT LEAST(1, 3, 2)` 返回 `1`。任一 NULL 参数结果为 SQL NULL（`SELECT GREATEST(1, NULL)`）。少于两个参数为 errno 1582。带引号字符串与数字字面量混用时按字符串比较（`GREATEST('10', 2)` → `2`；`LEAST('2', 10)` → `10`）。不是窗口函数。mysql-diff 套件 `greatest_least`。

```bash
cargo test -p rusql-executor greatest_least
cargo test -p rusql-server greatest_least
```

**限制**：NULL 传播仅遵循默认 `sql_mode`（未实现 `HIGH_NOT_PRECEDENCE` / `IGNORE`）。rusql 仍**不是** MySQL 8.0 的即插即用替代。

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

## 此前：M141 字符串包（2026-10-13）

**内容**：`SELECT TRIM('  a  ')` 返回 `a`。`SELECT TRIM(LEADING 'x' FROM 'xxa')` 返回 `a`。`SELECT REPLACE('abc', 'b', 'x')` 返回 `axc`；空搜索串返回原字符串。`SELECT SUBSTRING_INDEX('a.b.c', '.', 2)` 返回 `a.b`；负计数从右侧取段（`-2` 为 `b.c`）。M113 `SUBSTRING`/`ROUND`/`DATE_ADD` 不变。不是 `REGEXP`/`RLIKE`。mysql-diff 套件 `string_pack`。

```bash
cargo test -p rusql-executor trim
cargo test -p rusql-executor replace_fn
cargo test -p rusql-executor substring_index
cargo test -p rusql-server string_pack
```

## 此前：M140 日期包（2026-10-13）

**内容**：`SELECT DATE_SUB('2026-01-02', INTERVAL 1 DAY)` 返回 `2026-01-01`（INTERVAL 单位与日期/日期时间输出规则同 M113 `DATE_ADD`/`ADDDATE`）。`SELECT DATEDIFF('2026-01-02', '2026-01-01')` 返回 `1`（仅比较日期部分，忽略时间）。`SELECT DATE_FORMAT('2026-01-02', '%Y-%m-%d')` 返回 `2026-01-02`；`%Y-%m-%d %H:%i:%s` 可用于日期时间输入。仅支持 `%Y`、`%m`、`%d`、`%H`、`%i`、`%s` 与 `%%` — 其他说明符报错。不含 `STR_TO_DATE` 或完整 MySQL 格式词汇。mysql-diff 套件 `date_pack`。

```bash
cargo test -p rusql-executor date_sub
cargo test -p rusql-executor datediff
cargo test -p rusql-executor date_format
cargo test -p rusql-server date_pack
```

**限制**：`MONTH`/`YEAR` INTERVAL 仍沿用 M105 的 30/365 天近似。rusql 仍**不是** MySQL 8.0 的即插即用替代。

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

## 此前：M139 CAST / CONVERT 字符集（2026-10-12）

**内容**：`SELECT CONVERT('abc' USING utf8mb4)` 返回 `abc`。`CONVERT('abc', CHAR CHARACTER SET utf8mb4)` 在本切片中等价（已是 utf8mb4 时为恒等转换）。未知字符集为 errno 1115 与 i18n 消息（与 M114 同类）。现有 `CAST(x AS CHAR)` 与数值 `CAST` 不变。不含无 `USING`/`CHARACTER SET` 的 `CONVERT(expr, type)`、latin1 转码或 `SET NAMES` 变更。mysql-diff 套件 `convert_charset`。

```bash
cargo test -p rusql-executor convert_charset
cargo test -p rusql-server convert_charset
```

**限制**：字符集转换仅接受 `utf8mb4`；未实现从其他编码的真实转码。rusql 仍**不是** MySQL 8.0 的即插即用替代。

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

## 此前：M138 VALUES 行构造器（2026-10-12）

**内容**：MySQL 表值构造器 `VALUES ROW(1), ROW(2)` 可作为顶层查询或 `FROM` 中的派生表。默认列名为 `column_0`、`column_1`、… 各 `ROW()` 表达式个数不一致为 errno 1136 与 i18n 消息。`INSERT … VALUES` 行列表不变。不是 `TABLE t` 语法糖。mysql-diff 套件 `values_row`。

```bash
cargo test -p rusql-sql values_row
cargo test -p rusql-executor values_row
cargo test -p rusql-server values_row_constructor
```

**限制**：不带 `ROW` 的 `(VALUES (1),(2))` 与 `TABLE t` 糖不在本切片。

## 此前：M137 FULL OUTER JOIN（2026-10-12）

**内容**：两表 `FULL OUTER JOIN` / `FULL JOIN` 在等值 `ON` 上返回匹配行，并对两侧未匹配行用 NULL 填充（LEFT JOIN 再加上未匹配的 RIGHT 行）。`FULL JOIN` 为同义词。`INNER` / `LEFT` / `RIGHT` 连接不变。必须写 `ON`。`USING` 与自然连接仍不支持。Docker MySQL 8.0 不解析 `FULL OUTER JOIN`；rusql 实现规格中的等价行集。mysql-diff 套件 `full_outer_join`。

```bash
cargo test -p rusql-sql full_outer_join
cargo test -p rusql-executor full_outer_join
cargo test -p rusql-server full_outer_join
```

**限制**：三表及以上 `FULL JOIN`、`USING` 与自然连接不在本切片。rusql 仍**不是** MySQL 8.0 的即插即用替代。

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

## 此前：M136 EXCEPT / EXCEPT ALL（2026-10-12）

**内容**：`SELECT 1 EXCEPT SELECT 1` 返回零行。`SELECT 1 EXCEPT SELECT 2` 返回 `1`。`EXCEPT` 为去重（右侧出现过的值会从左侧全部去掉）。`EXCEPT ALL` 保留左侧多出来的重复行：左侧两行 `1` 减去右侧一行 `1` 得到一行 `1`。列数不匹配为 errno 1222 与 i18n 消息。`UNION` / `UNION ALL` / `INTERSECT` 不变。不是 `INTERSECT ALL` 或 `MINUS`。mysql-diff 套件 `except`。

```bash
cargo test -p rusql-sql except
cargo test -p rusql-executor except
cargo test -p rusql-server except
```

**限制**：`INTERSECT ALL` 与 `MINUS` 同义词不在本切片。rusql 仍**不是** MySQL 8.0 的即插即用替代。

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

## 此前：M135 LAG / LEAD / SUM() OVER（2026-10-12）

**内容**：`LAG(col)` / `LAG(col, 1)` 与 `LEAD(col)` 配合 `OVER (ORDER BY id)` 在 3 行夹具上与 MySQL 对齐（第一个 `LAG` 为 NULL，最后一个 `LEAD` 为 NULL）。偏移默认 1；可选第三参数为越界默认值。`SUM(n) OVER (PARTITION BY g ORDER BY id)` 是按分区的累计和，不要求写 `ROWS`。有 `ORDER BY` 且无帧时默认为 `UNBOUNDED PRECEDING` … `CURRENT ROW`；无 `ORDER BY` 时为整个分区之和。M129 的 `ROWS BETWEEN` 帧对 `SUM` 生效。参数个数错误为 errno 1582（消息走 i18n）。已有排名窗口不变。不是 `NTH_VALUE` / `CUME_DIST` / `RANGE` / 命名窗口。mysql-diff 套件 `lag_lead_sum_over`。

```bash
cargo test -p rusql-executor lag_lead
cargo test -p rusql-executor sum_over
cargo test -p rusql-server lag_lead
```

**限制**：`NTH_VALUE`、`CUME_DIST`、`RANGE BETWEEN` 与命名 `WINDOW` 子句不在本切片（M203）。rusql 仍**不是** MySQL 8.0 的即插即用替代。

## 此前：M134 JSON_OBJECT / JSON_ARRAY / JSON_SET（2026-10-11）

**内容**：`SELECT JSON_OBJECT('a', 1, 'b', 'x')` 返回 `{"a": 1, "b": "x"}`。`SELECT JSON_ARRAY(1, 'x')` 返回 `[1, "x"]`。`SELECT JSON_SET('{"a":1}', '$.b', 2)` 会添加 `b`；对已有键执行 `JSON_SET` 会替换该值。父对象存在时会添加缺失的最后一级键（`JSON_SET('{}', '$.a', 1)` → `{"a": 1}`）。父路径缺失的嵌套路径与 MySQL 8.0 一样是空操作（`JSON_SET('{}', '$.a.b', 1)` → `{}`）。奇数个 `JSON_OBJECT` 参数以及不完整的 `JSON_SET` 成对参数为 errno 1582。对象键为 NULL 时为 errno 3158。非法 JSON 文档为 errno 3141（消息走 i18n）。路径为 M115 的 `$.key` / `$.a.b` 子集。不是 `JSON_REPLACE` / `JSON_REMOVE` / `JSON_TABLE` 或完整 JSONPath。mysql-diff 套件 `json_object`。

```bash
cargo test -p rusql-executor json_object
cargo test -p rusql-server json_set
```

**限制**：数组 JSONPath（`$[0]`）、`JSON_REPLACE` / `JSON_REMOVE` / `JSON_INSERT`，以及超出 M40 文本/JSON 单元格的二进制 JSON 存储均不在范围内。rusql 仍**不是** MySQL 8.0 的即插即用替代。

## 此前：M133 JSON_UNQUOTE / -> / ->>（2026-10-11）

**内容**：`SELECT JSON_UNQUOTE(JSON_EXTRACT('{"a":"x"}', '$.a'))` 返回不带引号的 `x`。`col->'$.a'` 与 `JSON_EXTRACT` 相同（JSON 字符串保持带引号）。`col->>'$.a'` 与 `JSON_UNQUOTE(JSON_EXTRACT(...))` 相同。缺失路径为 SQL NULL。非法 JSON 为 errno 3141（消息走 i18n）。`JSON_UNQUOTE` 对非引号文本原样返回。M115 的 `JSON_EXTRACT` 不变。不是 `JSON_OBJECT` / `JSON_SET`（M134）或完整 JSONPath。mysql-diff 套件 `json_unquote`。

```bash
cargo test -p rusql-sql json_unquote
cargo test -p rusql-executor json_unquote
cargo test -p rusql-server json_unquote
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M132 存储过程 IN 参数（2026-10-10）

**内容**：`CREATE PROCEDURE gap_p(IN x INT) BEGIN SELECT x; END` 会持久化 `IN` 参数。`CALL gap_p(3)` 返回一列 `3`。`SHOW CREATE PROCEDURE gap_p` 包含 `IN x INT`。无参过程仍然可用。`CALL` 参数个数不对为 errno 1318。`information_schema.PARAMETERS` 列出已持久化的 `IN` 行。不是 `OUT`/`INOUT`、`SIGNAL`，也不是 mysql CLI `DELIMITER`。mysql-diff 套件 `procedure_in_param` 使用单语句 `CREATE`，以便 Docker MySQL 在不需要 `DELIMITER` 的情况下接受该语句。

```bash
cargo test -p rusql-sql procedure_in
cargo test -p rusql-executor procedure_in
cargo test -p rusql-server procedure_in
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M131 SHOW ENGINE INNODB STATUS 桩（2026-10-10）

**内容**：`SHOW ENGINE INNODB STATUS` 返回一行，列形与 MySQL 接近：`Type`、`Name`、`Status`。`Type` 为 `InnoDB`，`Name` 为空，`Status` 为文档化 i18n 桩（不是实时互斥量/锁统计 — M193）。未知引擎名为 errno 1286。`SHOW ENGINES` 行为不变。mysql-diff 套件 `show_engine_innodb_status` 使用 `compare_output: false`。

```bash
cargo test -p rusql-sql engine_innodb
cargo test -p rusql-executor engine_innodb
cargo test -p rusql-server engine_innodb
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M130 CREATE EVENT DISABLE ON SLAVE（2026-10-10）

**内容**：`CREATE EVENT e_dos ON SCHEDULE EVERY 1 HOUR DISABLE ON SLAVE DO SELECT 1` 会持久化。`SHOW CREATE EVENT e_dos` 重建 `DISABLE ON SLAVE`。调度器不执行带该标志的事件（与 `DISABLE` 相同）；`SHOW EVENTS` 仍列出该行，`Status` 为 `SLAVESIDE_DISABLED`。rusql 尚无副本角色——只跳过执行，不做 `server_id` 门控。不带 `ON SLAVE` 的 `ENABLE` / `DISABLE` 不变。mysql-diff 套件 `event_disable_on_slave`。

```bash
cargo test -p rusql-sql disable_on_slave
cargo test -p rusql-core disable_on_slave
cargo test -p rusql-executor disable_on_slave
cargo test -p rusql-server disable_on_slave
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M129 窗口 ROWS BETWEEN 帧（2026-10-10）

**内容**：`ROW_NUMBER()` / `RANK()` / `DENSE_RANK()` 接受 `OVER (… ROWS BETWEEN …)`，边界为 `UNBOUNDED PRECEDING`、`CURRENT ROW`、`n PRECEDING`、`n FOLLOWING`。排名函数与 MySQL 8.0 一样忽略窗口帧，因此带帧与不带帧的排名相同。非法起止对为 errno 3585。`RANGE` / `GROUPS` 帧与命名 `WINDOW` 子句仍报错。不是聚合 `SUM() OVER`。mysql-diff 套件 `window_frame_rows`。

```bash
cargo test -p rusql-sql window_frame
cargo test -p rusql-executor window_frame
cargo test -p rusql-server window_frame
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M128 INTERSECT（2026-10-09）

**内容**：`SELECT 1 AS n INTERSECT SELECT 1 AS n` 返回一行 `1`。`SELECT 1 AS n INTERSECT SELECT 2 AS n` 返回零行。INTERSECT 为去重（匹配行只出现一次）。列数不匹配为 errno 1222 与 i18n 消息。`UNION` / `UNION ALL` 不变。不是 `INTERSECT ALL` 或 `EXCEPT`。mysql-diff 套件 `intersect`。

```bash
cargo test -p rusql-sql intersect
cargo test -p rusql-executor intersect
cargo test -p rusql-server intersect
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M127 WITH RECURSIVE（2026-10-09）

**内容**：`WITH RECURSIVE cte AS (SELECT 1 AS n UNION ALL SELECT n + 1 FROM cte WHERE n < 3) SELECT n FROM cte` 按生成顺序返回 `1,2,3`（锚点，然后每一步递归）。超过文档化的 `cte_max_recursion_depth` 上限 1000 时为 errno 3636 与 i18n 消息（不会挂起）。非递归 `WITH`（M69）不变。不是 `SEARCH` / `CYCLE`、上限之外的环检测，也不是递归 DML。mysql-diff 套件 `with_recursive`。

```bash
cargo test -p rusql-executor recursive
cargo test -p rusql-server recursive
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M126 SAVEPOINT / ROLLBACK TO / RELEASE SAVEPOINT（2026-10-09）

**内容**：`SAVEPOINT name` / `ROLLBACK TO SAVEPOINT name` / `RELEASE SAVEPOINT name` 是事务内的命名保存点。后续 DML 之后，`ROLLBACK TO SAVEPOINT` 撤销这些更改、保持事务打开，并保留保存点之前的行。`RELEASE SAVEPOINT` 后再 `ROLLBACK TO SAVEPOINT` 为 errno 1305。未 `BEGIN` 时的 `SAVEPOINT`（autocommit）会隐式开启事务。保存点不会在 `COMMIT` / 完整 `ROLLBACK` 后保留。不是 XA。mysql-diff 套件 `savepoint` 将 SAVEPOINT+ROLLBACK TO 放在同一 CLI 连接。

```bash
cargo test -p rusql-sql savepoint
cargo test -p rusql-storage savepoint
cargo test -p rusql-executor savepoint
cargo test -p rusql-server savepoint
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M125 文本 PREPARE / EXECUTE / DEALLOCATE PREPARE（2026-10-08）

**内容**：`PREPARE name FROM 'sql'` / `EXECUTE name` / `DEALLOCATE PREPARE name`（以及 `DROP PREPARE`）为发送 `COM_QUERY` 的客户端提供会话级命名语句。`EXECUTE` 与直接执行存储的 SQL 结果相同。未知名称为 errno 1243。非法 SQL 在 `PREPARE` 失败（errno 1064）。能解析但 rusql 无法执行的 SQL（例如窗口 `RANGE` 框架）在 `EXECUTE` 失败。`COM_RESET_CONNECTION` / `COM_CHANGE_USER` 清空该映射。二进制 `COM_STMT_*` 不变。这不是 `EXECUTE … USING` / `PREPARE … FROM @var`。mysql-diff 套件 `prepare_execute_text` 将 PREPARE+EXECUTE 放在同一 CLI 连接。

```bash
cargo test -p rusql-sql prepare
cargo test -p rusql-executor prepare
cargo test -p rusql-server prepare
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M124 CREATE OR REPLACE VIEW（2026-10-08）

**内容**：`CREATE OR REPLACE VIEW name AS SELECT …` 在视图不存在时创建，已存在时就地替换存储的 SELECT。`SHOW CREATE VIEW` 与查询该视图使用新 SQL。用同名**基表**替换为视图返回 errno 1347。不带 `OR REPLACE` 的 `CREATE VIEW` 在重名时仍报错（M33）。这不是 `ALTER VIEW`、ALGORITHM / DEFINER / SQL SECURITY，也不是物化视图。mysql-diff 套件 `create_or_replace_view` 将视图 DDL 与 SELECT 放在同一 CLI 连接（视图与 M33 一样在会话目录中）；`SHOW CREATE VIEW` 使用 `compare_output: false`，因为 rusql 不输出 ALGORITHM/DEFINER。

```bash
cargo test -p rusql-executor or_replace_view
cargo test -p rusql-server or_replace_view
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M123 SHOW BINLOG EVENTS（2026-09-30）

**内容**：`SHOW BINLOG EVENTS`（可选 `IN 'log_name'`、`FROM pos`、`LIMIT`）从已知 `{data_dir}/binlog/binlog.NNNNNN` 文件列出真实事件，列为 `Log_name`、`Pos`、`Event_type`、`Server_id`、`End_log_pos`、`Info`。binlog 启用时首行是磁盘上的 `Format_desc` 事件。未知类型为 `Unknown`，Info 为空。缺少 binlog 目录时为文档化空列表。未知 `IN` 文件为 errno 1220。`SHOW BINARY LOGS` 行为不变。不宣称 mysqlbinlog 工具兼容。mysql-diff 套件 `show_binlog_events` 使用 `compare_output: false`，因为载荷与 Docker MySQL 不同。

```bash
cargo test -p rusql-sql binlog_events
cargo test -p rusql-storage binlog_events
cargo test -p rusql-executor binlog_events
cargo test -p rusql-server binlog_events
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M122 SHOW BINARY LOGS（2026-09-30）

**内容**：`SHOW BINARY LOGS`（以及 MySQL 同义语句 `SHOW MASTER LOGS`）列出已知 binlog 文件，列为 `Log_name`、`File_size`。binlog 启用时（服务端 `{data_dir}/binlog/`）至少包含当前文件（打开后为 `binlog.000001`）。大小为磁盘文件长度。缺少 binlog 目录时为文档化空列表。不宣称 mysqlbinlog 工具兼容。mysql-diff 套件 `show_binary_logs` 使用 `compare_output: false`，因为文件名与大小和 Docker MySQL 不同。

```bash
cargo test -p rusql-sql binary_log
cargo test -p rusql-executor binary_log
cargo test -p rusql-server binary_log
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M121 information_schema.PARAMETERS（2026-09-30）

**内容**：`SELECT SPECIFIC_NAME FROM information_schema.PARAMETERS LIMIT 1` 可查询（不再是 errno 1146）。文档化列包括 `SPECIFIC_NAME`、`PARAMETER_MODE`、`PARAMETER_NAME`、`DATA_TYPE`（另有 `SPECIFIC_SCHEMA`、`ORDINAL_POSITION`、`ROUTINE_TYPE`）。行来自目录中的存储程序参数。`CREATE PROCEDURE` / `CREATE FUNCTION` 仍不持久化 `IN`/`OUT` 列表（M132），因此结果为空，rusql 不编造参数。`SHOW CREATE PROCEDURE` 仍使用空的 `()` 参数列表。未知 `information_schema` 表仍为 errno 1146。mysql-diff 套件 `information_schema_parameters` 使用 `compare_output: false`，因为 Docker MySQL 会列出 `sys` 参数。

```bash
cargo test -p rusql-executor parameters
cargo test -p rusql-server parameters
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M120 information_schema.PROCESSLIST（2026-09-29）

**内容**：`SELECT ID FROM information_schema.PROCESSLIST` 返回 M53 连接注册表中的实时会话行（至少包含当前 `CONNECTION_ID()`），不再是 errno 1146。I_S 列名为 `ID`、`USER`、`HOST`、`DB`、`COMMAND`、`TIME`、`STATE`、`INFO`。`SHOW PROCESSLIST` 仍使用 M53 的大小写混写列名（`Id`、`User`、`Host`、`db`、`Command`、`Time`、`State`、`Info`）及原列序。`COM_PROCESS_INFO` 不变。mysql-diff 套件 `information_schema_processlist` 对 Time/Info/id 使用 `compare_output: false`。

```bash
cargo test -p rusql-executor processlist
cargo test -p rusql-server processlist
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M119 information_schema.TABLE_CONSTRAINTS（2026-09-29）

**内容**：`SELECT CONSTRAINT_NAME FROM information_schema.TABLE_CONSTRAINTS WHERE TABLE_NAME = 'gap_tc'` 返回主键行（MySQL 名称为 `PRIMARY`）。UNIQUE 列/表约束与 `CREATE UNIQUE INDEX` 的 `CONSTRAINT_TYPE` 为 `UNIQUE`。目录中的 FOREIGN KEY 显示为 `FOREIGN KEY`。可移植列：`CONSTRAINT_SCHEMA`、`CONSTRAINT_NAME`、`TABLE_SCHEMA`、`TABLE_NAME`、`CONSTRAINT_TYPE`。不输出 CHECK（M147）。未知 `information_schema` 表仍为 errno 1146。`KEY_COLUMN_USAGE` 与 `EVENTS` 不变。

```bash
cargo test -p rusql-executor table_constraints
cargo test -p rusql-server table_constraints
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M118 GET_LOCK / RELEASE_LOCK（2026-09-21）

**内容**：`SELECT GET_LOCK('gap_lock', 0)` 在名称空闲时返回 `1`。第二个连接在第一个仍持有时 `GET_LOCK('gap_lock', 0)` 返回 `0`。`SELECT RELEASE_LOCK('gap_lock')` 在持有者上返回 `1`（并释放该名称）；若由其他会话持有则返回 `0`；若该名称未被锁定则返回 NULL。同一会话对已持有名称再次 `GET_LOCK` 仍返回 `1`。断开连接、`COM_RESET_CONNECTION` 与 `COM_CHANGE_USER` 会释放该会话持有的锁。名称为 NULL 或空字符串时为 errno 3057。名称超过 64 字节为 errno 1470。`timeout > 0` 的阻塞等待见 **M164**。M117 `LAST_INSERT_ID(expr)`、M116 `UUID()`、M115 `JSON_EXTRACT` 不变。

```bash
cargo test -p rusql-executor get_lock
cargo test -p rusql-server get_lock
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## M117 LAST_INSERT_ID(expr)（2026-09-21）

**内容**：`SELECT LAST_INSERT_ID(5)` 返回 `5`，并设置该连接的会话值，因此随后的 `SELECT LAST_INSERT_ID()` 也返回 `5`。非整数按 MySQL 无符号转换处理可移植情形：`LAST_INSERT_ID(5.9)` 为 `6`（四舍五入，远离零）；非数字字符串为 `0`；负数按 `BIGINT UNSIGNED` 回绕。其他连接看不到该值。`COM_RESET_CONNECTION` / `COM_CHANGE_USER` 会清零（与 M75 相同）。生成的 `AUTO_INCREMENT` INSERT 仍会覆盖会话值；AUTO_INCREMENT 分配不变。赋值写入 `session.last_insert_id`，因此后续 DML 的 OK 包会报告该值，直到下一次生成型 INSERT 覆盖。多余参数报错（走 i18n）。这不是 `GET_LOCK`。M75 无参 `LAST_INSERT_ID()`、M116 `UUID()`、M115 `JSON_EXTRACT` 不变。

```bash
cargo test -p rusql-executor last_insert
cargo test -p rusql-server last_insert
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M116 UUID（2026-09-20）

**内容**：`SELECT UUID()` 返回 36 字符、带连字符的十六进制字符串（`8-4-4-4-12`）。同一连接上两次调用不相等。多余参数报错（走 i18n）。rusql 实现 RFC 4122 **第 4 版**（随机），不是 MySQL 8.0 的基于时间的第 1 版，因此单元格不会与 Docker MySQL 对齐。这不是 `UUID_TO_BIN`、`BIN_TO_UUID`、`UUID_SHORT` 或 `SYS_GUID`。M115 的 `JSON_EXTRACT` 与 M113 内置函数不变。

```bash
cargo test -p rusql-executor uuid
cargo test -p rusql-server uuid
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M115 JSON_EXTRACT（2026-09-20）

**内容**：`SELECT JSON_EXTRACT('{"a":1}', '$.a')` 返回 MySQL 8.0 的不带引号 `1`。嵌套对象路径如 `$.a.b` 可用。缺失路径（`$.nope`）为 SQL NULL（空单元格），不是错误。非法 JSON 为 errno 3141（`ER_INVALID_JSON_TEXT`），消息走 i18n。这不是 `JSON_SET`、`->` / `->>`、`JSON_OBJECT`、`JSON_TABLE` 或完整 JSONPath。M113 的 `SUBSTRING`/`ROUND`/`DATE_ADD` 与 M46 内置函数不变。

```bash
cargo test -p rusql-executor json_extract
cargo test -p rusql-server json_extract
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：阶段 S–Z 已立案（2026-09-20）

**内容**：后续完全对等阶段现已建成 GitHub Issue：Phase S JSON/查询包 [#285](https://github.com/tanbamboo/rusql/issues/285)–[#297](https://github.com/tanbamboo/rusql/issues/297) 直至 Phase Z [#349](https://github.com/tanbamboo/rusql/issues/349)–[#363](https://github.com/tanbamboo/rusql/issues/363)（里程碑 10–17）。后续阶段均**未**打 `agent-ready`。rusql **仍不是** MySQL 8.0 即插即用替代；完成定义仍是 M209/M210。

```bash
node scripts/create-phase-s-z-issues.mjs
gh issue list --repo tanbamboo/rusql --milestone "Phase S — JSON/query pack (M133–M145)"
```

见 [完全对等路线图](specs/mysql-full-parity-roadmap.md) 与 [rusql 与 MySQL](reports/rusql-vs-mysql.md)。

---

## 最新：M114 CREATE DATABASE CHARACTER SET（2026-09-20）

**内容**：`CREATE DATABASE gap_cs CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci` 成功（亦支持 `CHARSET` 与可选 `DEFAULT`）。`SHOW CREATE DATABASE gap_cs` 与 `information_schema.SCHEMATA` 报告已存储的字符集/排序规则，而不是硬编码桩。省略子句时保持 rusql 默认值（`utf8mb4` / `utf8mb4_unicode_ci`）。支持的排序规则为 `utf8mb4_unicode_ci` 与 `utf8mb4_0900_ai_ci`。未知字符集为 errno 1115；未知排序规则为 errno 1273。这不是 `ALTER DATABASE … CHARACTER SET`，也不覆盖全部 MySQL 字符集。M91 列名不变。

```bash
cargo test -p rusql-sql create_database
cargo test -p rusql-storage create_database
cargo test -p rusql-executor create_database
cargo test -p rusql-server create_database
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：Phase R 已立案（2026-09-20）

**内容**：Phase Q 之后的缺口探测工作现为 Phase R（M114–M132）：19 个 GitHub Issue [#265](https://github.com/tanbamboo/rusql/issues/265)–[#283](https://github.com/tanbamboo/rusql/issues/283)，里程碑 [Phase R](https://github.com/tanbamboo/rusql/milestone/9)。[完全对等路线图](specs/mysql-full-parity-roadmap.md) 同时规定后续阶段 S–Z（直至 M210）。rusql **仍不是** MySQL 8.0 即插即用替代。

```bash
gh issue list --repo tanbamboo/rusql --milestone "Phase R — Post-Q client SQL (M114–M132)"
node scripts/create-phase-r-issues.mjs
```

见 [rusql 与 MySQL](reports/rusql-vs-mysql.md)。

---

## 最新：Phase Q 完成（2026-09-20）

**内容**：已立案的 Phase Q 表 M62–M113 已全部合入 `main`（最后一项：M113 [PR #263](https://github.com/tanbamboo/rusql/pull/263)）。官方 MySQL CLI 会话自省（`DATABASE`/`USER`/`VERSION`/`CONNECTION_ID`/`@@`/`SHOW VARIABLES`/`SET NAMES`）不再返回 `unsupported function`。M113 之后缺口探测：29 条、剩余 19 条 rusql 缺口（属 Phase Q 之后；仍不能作为生产即插即用替代）。

```bash
node scripts/mysql-gap-probe.mjs
```

见 [rusql 与 MySQL](reports/rusql-vs-mysql.md) 与 [mysql-full-parity-roadmap.md](specs/mysql-full-parity-roadmap.md)。

---

## 最新：M113 SUBSTRING / ROUND / DATE_ADD（2026-09-20）

**内容**：`SELECT SUBSTRING('abc', 1, 2)` 与 `SELECT SUBSTR('abc', 1, 2)` 返回 `ab`（MySQL 1-based）。`ROUND(1.4)` 为 `1`，`ROUND(1.5)` 为 `2`，采用远离零的四舍五入（不是银行家舍入；按 `f64` 解析）。`DATE_ADD('2026-01-01', INTERVAL 1 DAY)` 返回 `2026-01-02`。`DAY`/`HOUR`/`MINUTE`/`SECOND`（及 `WEEK`）按秒相加；`MONTH`/`YEAR` 沿用 M105 的 30/365 天近似。仅日期输入加上日历单位返回日期字符串，否则返回日期时间戳。仍不支持 `JSON_EXTRACT` / `UUID()` / `GET_LOCK` / `LAST_INSERT_ID(expr)`。M46 内置函数不变。

```bash
cargo test -p rusql-executor substring
cargo test -p rusql-executor round
cargo test -p rusql-executor date_add
cargo test -p rusql-server substring
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M112 INSERT IGNORE（2026-09-20）

**内容**：`INSERT IGNORE INTO t VALUES (…)` 在主键冲突时跳过该行（`affected_rows` 为实际插入行数，已有行不变）。新主键按普通插入处理（`affected_rows` 为 1）。多行 `INSERT IGNORE` 插入不冲突的行并跳过重复主键。普通 `INSERT` 重复主键仍为 errno 1062。M68 `ON DUPLICATE KEY UPDATE` 与 M111 `REPLACE INTO` 行为不变。不是非主键 UNIQUE IGNORE，也不是 sql_mode 截断 IGNORE，也不生成 `SHOW WARNINGS` 备注。

```bash
cargo test -p rusql-executor insert_ignore
cargo test -p rusql-server insert_ignore
```
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M111 REPLACE INTO（2026-09-20）

**内容**：`REPLACE INTO t VALUES (…)` 在主键为新值时插入（`affected_rows` 为 1）；单列主键冲突时先删后插（`affected_rows` 为 2，旧行消失、新值写入）。复合主键会被拒绝（与 M68 相同限制）。普通 `INSERT` 重复主键仍为 errno 1062。`INSERT … ON DUPLICATE KEY UPDATE` 行为不变。仍不支持 `INSERT IGNORE`。不是多表 REPLACE，也不处理非主键 UNIQUE 冲突。

```bash
cargo test -p rusql-executor replace
cargo test -p rusql-server replace
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M110 TRUNCATE TABLE（2026-09-20）

**内容**：`TRUNCATE TABLE t` 与 `TRUNCATE t` 清空基表全部行（堆删除全部行），若有 `AUTO_INCREMENT` 则将下一个 id 重置为 1。OK 包 `affected_rows` 为 0。未知表 errno 1146。`information_schema` / SHOW 虚表与视图会被拒绝。不触发 `AFTER DELETE` 触发器。这不是 InnoDB 表空间复用，也不实现 `TRUNCATE … PARTITION` / `CASCADE`。`DELETE` / `DROP TABLE` 行为不变。

```bash
cargo test -p rusql-executor truncate
cargo test -p rusql-server truncate
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M109 information_schema.EVENTS（2026-09-20）

**内容**：`SELECT EVENT_NAME FROM information_schema.EVENTS`（以及 `information_schema.events`）按目录事件返回一行，而不再是 errno 1146。文档化列包括 `EVENT_SCHEMA`、`EVENT_NAME`、`DEFINER`（空则桩 `root@%`）、`EVENT_TYPE`、`EXECUTE_AT`、`INTERVAL_VALUE`、`INTERVAL_FIELD`、`STARTS`、`ENDS`、`STATUS`、`ON_COMPLETION`（未设置则为 `NOT PRESERVE`）、`LAST_EXECUTED`（从未执行时为空）、`EVENT_COMMENT`（未设置时为空）。这不是定时线程，不给 `SHOW EVENTS` 加列，也不编造时间戳。M108 COMMENT、M107 DEFINER / ON COMPLETION 与 `SHOW CREATE EVENT` 重建行为不变。

```bash
cargo test -p rusql-executor information_schema
cargo test -p rusql-executor events
cargo test -p rusql-server information_schema
```

见 [user-guide.md](user-guide.md) 与 `node scripts/check-changelog.mjs`。

---

## 最新：M108 事件 COMMENT 持久化（2026-09-20）

**内容**：`CREATE EVENT … COMMENT 'text' DO …` 与 `ALTER EVENT … COMMENT 'text'` 持久化注释。`SHOW CREATE EVENT` 在有值时重建 `COMMENT '…'`，空/未设置时省略该子句（MySQL 默认）。`SHOW EVENTS` 仍为 15 列。这不是 `information_schema.EVENTS`，也不是过程/函数/触发器/视图上的 COMMENT。M107 DEFINER / ON COMPLETION、M106 `STARTS`/`ENDS` 与 M99 的 `SHOW CREATE USER` 行为不变。

```bash
cargo test -p rusql-sql create_event
cargo test -p rusql-sql alter_event
cargo test -p rusql-core programs
cargo test -p rusql-executor show_create_event
cargo test -p rusql-server create_event
```

---

## 最新：rusql 与 MySQL 兼容性报告（2026-09-20）

**内容**：用户向测试报告，对比 rusql 与 MySQL 8.0：生产结论（不能即插即用）、可用 / 桩实现 / 缺失，以及实测套件（`mysql-diff` 297/297、缺口探测、mysql-test 子集）。

见 [rusql-vs-mysql.md](reports/rusql-vs-mysql.md) 与 [user-guide.md](user-guide.md)。变更检查：`node scripts/check-changelog.mjs`。

---

## 最新：mysql-gap-probe 清单（2026-09-20）

**内容**：`node scripts/mysql-gap-probe.mjs` 对 rusql 做客户端 SQL 清单（可选 Docker MySQL 8.0）。始终以 0 退出（不是 CI 门禁）。Phase Q Issue M108–M113 来自 2026-09-20 探测。下一步：实现 [M108](https://github.com/tanbamboo/rusql/issues/250)。

```bash
node scripts/mysql-gap-probe.mjs
```

见 [user-guide.md](user-guide.md) 开发传感器与 `node scripts/check-changelog.mjs`。

---

## 最新：M107 事件 DEFINER / ON COMPLETION（2026-09-20）

**内容**：`CREATE [DEFINER = user] EVENT … [ON COMPLETION [NOT] PRESERVE]` 持久化 definer 与 completion。`SHOW EVENTS` 的 `Definer` 来自目录；`SHOW CREATE EVENT` 重建 `DEFINER=\`u\`@\`h\`` 与 `ON COMPLETION PRESERVE|NOT PRESERVE`。到期 `AT` 在 `PRESERVE` 时执行后保留为 `DISABLED`；`NOT PRESERVE` 仍删除。这不是定时线程。M106 `STARTS`/`ENDS`、M105 水位与 M99 的 `SHOW CREATE USER` 行为不变。

```bash
cargo test -p rusql-sql create_event
cargo test -p rusql-sql alter_event
cargo test -p rusql-core programs
cargo test -p rusql-executor event_scheduler
cargo test -p rusql-executor show_create_event
cargo test -p rusql-server event_scheduler
```

---

## 最新：M106 事件调度器 STARTS / ENDS（2026-09-19）

**内容**：ENABLED 的 `EVERY` 事件在 `now < starts` 或 `now > ends` 时不执行（窗口含端点）。`CREATE EVENT … EVERY n UNIT STARTS 'ts' [ENDS 'ts']` 与 `ALTER EVENT … STARTS` / `ENDS` 持久化时间戳。`SHOW EVENTS` 的 `Starts` / `Ends` 来自目录；`SHOW CREATE EVENT` 重建它们。列数仍为 15。这不是定时线程。M105 间隔水位、M104 一次性 `AT`（执行后删除）与 M99 的 `SHOW CREATE USER` 行为不变。

```bash
cargo test -p rusql-sql create_event
cargo test -p rusql-sql alter_event
cargo test -p rusql-core programs
cargo test -p rusql-executor event_scheduler
cargo test -p rusql-server event_scheduler
```

---

## 最新：M105 事件调度器 EVERY（2026-09-19）

**内容**：ENABLED 的 `RECURRING` `EVERY n {SECOND|MINUTE|HOUR|DAY|WEEK|MONTH|YEAR}` 事件在下一条 COM_QUERY 执行 `DO`，之后按 `last_executed + interval` 再次执行。目录行保留（`SHOW EVENTS` 仍列出；无 last-executed 列）。`MONTH`/`YEAR` 按 30/365 天近似。DISABLED 的 `EVERY` 不执行。M104 一次性 `AT`（执行后删除）与 M99 的 `SHOW CREATE USER` 行为不变。

```bash
cargo test -p rusql-core programs
cargo test -p rusql-executor event_scheduler
cargo test -p rusql-server event_scheduler
```

---

## 最新：M104 事件调度器到期 AT（2026-09-19）

**内容**：到期（UTC `YYYY-MM-DD HH:MM:SS`）的 ENABLED 一次性 `AT` 事件在下一条 COM_QUERY 执行 `DO`，然后删除目录行（`ON COMPLETION NOT PRESERVE`）。`@@event_scheduler` / `SHOW VARIABLES LIKE 'event_scheduler'` 为只读 `ON` stub（SET 为 errno 1238；`SET GLOBAL` 仍为 1229）。DISABLED、未来 `AT` 与 `EVERY` 不执行。`DO` 出错不导致客户端语句失败。这不是定时线程、last-executed 时间戳或 DEFINER。M103 的 `ALTER EVENT` 与 M99 的 `SHOW CREATE USER` 行为不变。

```bash
cargo test -p rusql-executor event_scheduler
cargo test -p rusql-executor session_var
cargo test -p rusql-server event_scheduler
```

---

## 最新：M103 ALTER EVENT 目录（2026-09-18）

**内容**：`ALTER EVENT name` 更新目录 `EventMeta`（`ON SCHEDULE AT` / `EVERY n UNIT`、`ENABLE` / `DISABLE`、`RENAME TO`、`DO stmt`）。未知名称返回 errno 1539。`SHOW EVENTS` 与 `SHOW CREATE EVENT` 反映该行。事件调度器不执行 `DO`。这不是 DEFINER / ON COMPLETION / COMMENT 持久化。M99 的 `SHOW CREATE USER` 与 M98 的 `SHOW FUNCTION STATUS` 行为不变。

```bash
cargo test -p rusql-sql alter_event
cargo test -p rusql-executor alter_event
cargo test -p rusql-server alter_event
```

---

## 最新：M102 CREATE EVENT 目录（2026-09-18）

**内容**：`CREATE EVENT name ON SCHEDULE AT 'timestamp' DO stmt` 与 `CREATE EVENT name ON SCHEDULE EVERY n {SECOND|MINUTE|HOUR|DAY|WEEK|MONTH|YEAR} DO stmt` 将 `EventMeta` 持久化到 `{data_dir}/programs.json`。`SHOW EVENTS` 列出目录行（`Db`/`Name`/`Type`/调度来自目录；Definer/时区/字符集/Originator 为 stub）。`SHOW CREATE EVENT` 重建 `CREATE EVENT \`name\` ON SCHEDULE … DO …`。重复名称返回 errno 1537。未知名称仍为 errno 1539。`DROP EVENT`（可选 `IF EXISTS`）删除该行。事件调度器不执行 `DO`。这不是 `ALTER EVENT`。M99 的 `SHOW CREATE USER` 与 M98 的 `SHOW FUNCTION STATUS` 行为不变。

```bash
cargo test -p rusql-sql create_event
cargo test -p rusql-executor create_event
cargo test -p rusql-executor show_events
cargo test -p rusql-executor show_create_event
cargo test -p rusql-server create_event
```

---

## 最新：M101 SHOW EVENTS stub（2026-09-18）

**内容**：`SHOW EVENTS`（可选 `FROM`/`IN` db 与 `LIKE`）返回与 MySQL 接近的列（`Db`、`Name`、`Definer`、`Time zone`、`Type`、`Execute at`、`Interval value`、`Interval field`、`Starts`、`Ends`、`Status`、`Originator`、`character_set_client`、`collation_connection`、`Database Collation`），目录为空。rusql 尚无事件调度，因此结果为零行（不是解析错误）。不匹配的 `LIKE` 返回零行。未知 `FROM` 数据库返回 errno 1049。这不是 `CREATE EVENT`，也不是重建的 `SHOW CREATE EVENT` DDL。M100 的 `SHOW CREATE EVENT`、M99 的 `SHOW CREATE USER` 与 M98 的 `SHOW FUNCTION STATUS` 行为不变。

```bash
cargo test -p rusql-sql show_events
cargo test -p rusql-executor show_events
cargo test -p rusql-server show_events
```

---

## 最新：M100 SHOW CREATE EVENT stub（2026-09-18）

**内容**：`SHOW CREATE EVENT name`（可选 `db.name`）被接受，不再是解析 / 不支持语句错误。rusql 尚无事件调度目录，因此任意名称返回 errno 1539（`ER_EVENT_DOES_NOT_EXIST`）。这不是重建的事件 DDL，也不是 `CREATE EVENT` 或 `SHOW EVENTS`。M99 的 `SHOW CREATE USER`、M98 的 `SHOW FUNCTION STATUS` 与 M97 的 `SHOW PROCEDURE STATUS` 行为不变。

```bash
cargo test -p rusql-sql show_create_event
cargo test -p rusql-executor show_create_event
cargo test -p rusql-server show_create_event
```

---

## 最新：M99 SHOW CREATE USER stub（2026-09-18）

**内容**：`SHOW CREATE USER`（`'u'@'h'`、`user@host` 或 `CURRENT_USER`）返回与 MySQL 接近的列（`CREATE USER for {user}@{host}`）。单元格由 M55 账户目录重建（`CREATE USER \`u\`@\`h\` IDENTIFIED WITH '{plugin}'`），不含密码哈希、`BY` 或 `AS`。未知账户返回 errno 3162。这不是 TLS / 资源限制 / DEFAULT ROLE dump。M98 的 `SHOW FUNCTION STATUS`、M97 的 `SHOW PROCEDURE STATUS` 与 M96 的 `SHOW CREATE FUNCTION` 行为不变。

```bash
cargo test -p rusql-sql show_create_user
cargo test -p rusql-executor show_create_user
cargo test -p rusql-server show_create_user
```

---

## 最新：M98 SHOW FUNCTION STATUS stub（2026-09-18）

**内容**：`SHOW FUNCTION STATUS`（可选 `LIKE`）返回与 MySQL 接近的列（`Db`、`Name`、`Type`、`Definer`、`Modified`、`Created`、`Security_type`、`Comment`、`character_set_client`、`collation_connection`、`Database Collation`）。`Db` / `Name` 来自目录 `FunctionMeta`；`Type` 为 `FUNCTION`。Definer / 时间戳 / 字符集为文档化 stub（`root@%`、空的 `Modified`/`Created`/`Comment`、`DEFINER`、`utf8mb4` / `utf8mb4_unicode_ci`）。不匹配的 `LIKE` 返回零行。这不是实时 DEFINER 持久化。M97 的 `SHOW PROCEDURE STATUS`、M96 的 `SHOW CREATE FUNCTION` 与 M95 的 `SHOW CREATE PROCEDURE` 行为不变。

```bash
cargo test -p rusql-sql show_function_status
cargo test -p rusql-executor show_function_status
cargo test -p rusql-server show_function_status
```

---

## 最新：M97 SHOW PROCEDURE STATUS stub（2026-09-18）

**内容**：`SHOW PROCEDURE STATUS`（可选 `LIKE`）返回与 MySQL 接近的列（`Db`、`Name`、`Type`、`Definer`、`Modified`、`Created`、`Security_type`、`Comment`、`character_set_client`、`collation_connection`、`Database Collation`）。`Db` / `Name` 来自目录 `ProcedureMeta`；`Type` 为 `PROCEDURE`。Definer / 时间戳 / 字符集为文档化 stub（`root@%`、空的 `Modified`/`Created`/`Comment`、`DEFINER`、`utf8mb4` / `utf8mb4_unicode_ci`）。不匹配的 `LIKE` 返回零行。这不是实时 DEFINER 持久化，也不是 `SHOW FUNCTION STATUS`。M96 的 `SHOW CREATE FUNCTION`、M95 的 `SHOW CREATE PROCEDURE` 与 M94 的 `SHOW CREATE TRIGGER` 行为不变。

```bash
cargo test -p rusql-sql show_procedure_status
cargo test -p rusql-executor show_procedure_status
cargo test -p rusql-server show_procedure_status
```

---

## 最新：M96 SHOW CREATE FUNCTION stub（2026-09-18）

**内容**：`SHOW CREATE FUNCTION` 返回与 MySQL 接近的列（`Function`、`sql_mode`、`Create Function`、`character_set_client`、`collation_connection`、`Database Collation`）。`Create Function` 单元格由目录 `FunctionMeta` 重建（`CREATE FUNCTION \`f\`() RETURNS … BEGIN RETURN … END`，空参数列表）。`sql_mode` / 字符集为文档化 stub（空的 `sql_mode`、`utf8mb4` / `utf8mb4_unicode_ci`）。未知函数返回 errno 1305。这不是 DEFINER / sql_mode dump，也不是发明的 IN/OUT 参数。M95 的 `SHOW CREATE PROCEDURE`、M94 的 `SHOW CREATE TRIGGER` 与 M92 的 `SHOW CREATE VIEW` 行为不变。

```bash
cargo test -p rusql-sql show_create_function
cargo test -p rusql-executor show_create_function
cargo test -p rusql-server show_create_function
```

---

## 最新：M95 SHOW CREATE PROCEDURE stub（2026-09-17）

**内容**：`SHOW CREATE PROCEDURE` 返回与 MySQL 接近的列（`Procedure`、`sql_mode`、`Create Procedure`、`character_set_client`、`collation_connection`、`Database Collation`）。`Create Procedure` 单元格由目录 `ProcedureMeta` 重建（`CREATE PROCEDURE \`p\`() BEGIN … END`，空参数列表）。`sql_mode` / 字符集为文档化 stub（空的 `sql_mode`、`utf8mb4` / `utf8mb4_unicode_ci`）。未知存储过程返回 errno 1305。这不是 DEFINER / sql_mode dump，也不是发明的 IN/OUT 参数。M94 的 `SHOW CREATE TRIGGER`、M93 的 `SHOW TRIGGERS` 与 M92 的 `SHOW CREATE VIEW` 行为不变。

```bash
cargo test -p rusql-sql show_create_procedure
cargo test -p rusql-executor show_create_procedure
cargo test -p rusql-server show_create_procedure
```

---

## 最新：M94 SHOW CREATE TRIGGER stub（2026-09-17）

**内容**：`SHOW CREATE TRIGGER` 返回与 MySQL 接近的列（`Trigger`、`sql_mode`、`SQL Original Statement`、`character_set_client`、`collation_connection`、`Database Collation`、`Created`）。`SQL Original Statement` 单元格由目录 `TriggerMeta` 重建（`CREATE TRIGGER \`t\` {BEFORE|AFTER} {INSERT|UPDATE|DELETE} ON \`table\` FOR EACH ROW …`）。`sql_mode` / 字符集 / `Created` 为文档化 stub（空的 `sql_mode`/`Created`、`utf8mb4` / `utf8mb4_unicode_ci`）。未知触发器返回 errno 1360。这不是 DEFINER / sql_mode dump，也不是完整 mysqldump。M93 的 `SHOW TRIGGERS`、M92 的 `SHOW CREATE VIEW` 与 M13 的 `SHOW CREATE TABLE` 行为不变。

```bash
cargo test -p rusql-sql show_create_trigger
cargo test -p rusql-executor show_create_trigger
cargo test -p rusql-server show_create_trigger
```

---

## 最新：M93 SHOW TRIGGERS stub（2026-09-17）

**内容**：`SHOW TRIGGERS`（可选 `FROM`/`IN` db 与 `LIKE`）返回与 MySQL 接近的列（`Trigger`、`Event`、`Table`、`Statement`、`Timing`、`Created`、`sql_mode`、`Definer`、`character_set_client`、`collation_connection`、`Database Collation`）。目录单元格来自 M48 `TriggerMeta`；Definer / sql_mode / 字符集为文档化 stub（`root@%`、空的 `Created`/`sql_mode`、`utf8mb4` / `utf8mb4_unicode_ci`）。不匹配的 `LIKE` 返回零行。未知 `FROM` 数据库返回 errno 1049。这不是 `SHOW CREATE TRIGGER`，也不是实时 DEFINER 持久化。M92 的 `SHOW CREATE VIEW`、M13 的 `SHOW CREATE TABLE` 与 M91 的 `SHOW CREATE DATABASE` 行为不变。

```bash
cargo test -p rusql-sql show_triggers
cargo test -p rusql-executor show_triggers
cargo test -p rusql-server show_triggers
```

---

## 最新：M92 SHOW CREATE VIEW stub（2026-09-17）

**内容**：`SHOW CREATE VIEW` 返回与 MySQL 接近的列（`View`、`Create View`、`character_set_client`、`collation_connection`）。`Create View` 单元格由目录中的 SELECT 重建（`CREATE VIEW \`v\` AS …`）。`character_set_client` / `collation_connection` 为文档化 stub（`utf8mb4` / `utf8mb4_unicode_ci`）。未知视图返回 errno 1146。这不是 ALGORITHM / DEFINER / SQL SECURITY，也不是完整 mysqld dump。M13 的 `SHOW CREATE TABLE`、M91 的 `SHOW CREATE DATABASE` 与 M90 的 `SHOW WARNINGS` 行为不变。

```bash
cargo test -p rusql-sql show_create_view
cargo test -p rusql-executor show_create_view
cargo test -p rusql-server show_create_view
```

---

## 最新：M91 SHOW CREATE DATABASE stub（2026-09-17）

**内容**：`SHOW CREATE DATABASE` 与 `SHOW CREATE SCHEMA` 返回与 MySQL 接近的列（`Database`、`Create Database`），DDL 为文档化 stub（含 `utf8mb4` 与 rusql 默认排序规则 `utf8mb4_unicode_ci`）。未知数据库返回 errno 1049。这不是按库的实时字符集目录，也不是 `CREATE DATABASE … CHARACTER SET` / `COLLATE`，更不是完整 mysqld dump。M13 的 `SHOW CREATE TABLE` 与 M90 的 `SHOW WARNINGS` 行为不变。

```bash
cargo test -p rusql-sql show_create_database
cargo test -p rusql-executor show_create_database
cargo test -p rusql-server show_create_database
```

---

## 最新：M90 SHOW WARNINGS stub（2026-09-17）

**内容**：`SHOW WARNINGS` 与 `SHOW ERRORS` 返回与 MySQL 接近的列（`Level`、`Code`、`Message`），文档化空诊断列表。成功语句（例如 `SELECT 1`）之后结果为零行，而不是不支持的语句错误。这不是实时截断 / sql_mode / note 生成。未实现 `SHOW COUNT(*) WARNINGS`、`LIMIT` 与 `WHERE`。M89 的 `SHOW CHARACTER SET` 与 M88 的 `SHOW ENGINES` 行为不变。

```bash
cargo test -p rusql-sql warnings
cargo test -p rusql-executor warnings
cargo test -p rusql-server warnings
```

---

## 最新：M89 SHOW CHARACTER SET stub（2026-09-17）

**内容**：`SHOW CHARACTER SET` 与 `SHOW CHARSET` 对文档化 stub 集合返回与 MySQL 接近的列（`Charset`、`Description`、`Default collation`、`Maxlen`）：`utf8mb4`（`Maxlen` = `4`，`Default collation` = `utf8mb4_unicode_ci`，与 M87 `SHOW TABLE STATUS` 的 `Collation` 一致）。`SHOW CHARACTER SET LIKE 'utf8%'` 过滤该集合；不匹配的模式返回空结果。这不是完整的 MySQL 8.0 字符集目录，也不是线协议编码转换。M59 的 `SHOW COLLATION`、M88 的 `SHOW ENGINES` 与 M83 的 `SET CHARACTER SET` 行为不变。

```bash
cargo test -p rusql-sql character_set
cargo test -p rusql-executor character_set
cargo test -p rusql-server character_set
```

---

## 最新：M88 SHOW ENGINES stub（2026-09-17）

**内容**：`SHOW ENGINES` 与 `SHOW STORAGE ENGINES` 对文档化 stub 集合返回与 MySQL 接近的列（`Engine`、`Support`、`Comment`、`Transactions`、`XA`、`Savepoints`）：`InnoDB`（`Support` = `DEFAULT`，与 M87 `SHOW TABLE STATUS` 一致）、`MEMORY`、`MyISAM`、`PERFORMANCE_SCHEMA`（`YES`）。注释与 YES/NO 标志为常量，不是实时插件。rusql 不切换存储引擎。这不是完整的 MySQL 8.0 引擎目录。M87 的 `SHOW TABLE STATUS` 与 M86 的 `SHOW STATUS` 行为不变。未实现 `SHOW ENGINE INNODB STATUS`。

```bash
cargo test -p rusql-sql show_engines
cargo test -p rusql-executor show_engines
cargo test -p rusql-server show_engines
```

---

## 最新：M87 SHOW TABLE STATUS stub（2026-09-17）

**内容**：`SHOW TABLE STATUS`（以及 `SHOW TABLE STATUS LIKE '…'`，可选 `FROM`/`IN` db）对当前库每张表返回一行，列形与 MySQL 接近（`Name`、`Engine`、`Version`、`Row_format`、`Rows`、`Avg_row_length`、`Data_length`、`Max_data_length`、`Index_length`、`Data_free`、`Auto_increment`、`Create_time`、`Update_time`、`Check_time`、`Collation`、`Checksum`、`Create_options`、`Comment`）。`Name` 与 `SHOW TABLES` 一致。`Engine` 为文档化 stub `InnoDB`；`Version`/`Row_format` 为 `10`/`Dynamic`；`Rows` 为堆行数；有自增列时 `Auto_increment` 跟随表计数器；`Collation` 为 `utf8mb4_unicode_ci`。其余数值/时间/注释单元格为 `0` 或空。这不是实时 InnoDB 表空间统计。不匹配的 `LIKE` 返回空结果。M86 的 `SHOW STATUS` 行为不变。未实现 `SHOW ENGINE INNODB STATUS`。

```bash
cargo test -p rusql-sql table_status
cargo test -p rusql-executor table_status
cargo test -p rusql-server table_status
```

---

## 最新：M86 SHOW STATUS stub（2026-09-17）

**内容**：`SHOW STATUS`、`SHOW SESSION STATUS` 与 `SHOW GLOBAL STATUS` 对文档化 stub 集合返回 `Variable_name`/`Value` 行：`Uptime`、`Threads_connected`、`Threads_running`、`Questions`、`Slow_queries`、`Open_tables`、`Connections`、`Aborted_connects`、`Bytes_received`、`Bytes_sent`。取值是稳定常量（`0` 或 `1`），但 `Threads_connected` 为当前连接注册表数量。`SHOW STATUS LIKE 'Threads%'` 过滤该集合；不匹配的模式返回空结果。对本切片 session 与 global 列表相同。这不是完整的 MySQL 8.0 目录 / `performance_schema`。M85 的 `SELECT … FOR UPDATE` 与 M84 的 `SET TRANSACTION ISOLATION LEVEL` 行为不变。

```bash
cargo test -p rusql-executor show_status
cargo test -p rusql-server show_status
```

---

## 最新：M85 SELECT … FOR UPDATE（2026-09-16）

**内容**：`SELECT … FOR UPDATE`、`FOR SHARE` 与 `LOCK IN SHARE MODE`（以及 `NOWAIT` / `SKIP LOCKED`）被接受，并返回与无锁 `SELECT` 相同的行。rusql 不获取行锁、不等待、不跳过已锁行。两个连接可同时对同一行执行 `SELECT … FOR UPDATE`。M84 的 `SET TRANSACTION ISOLATION LEVEL` 覆盖不变；DML 仍为快照隔离。

```bash
cargo test -p rusql-executor for_update
cargo test -p rusql-server for_update
```

---

## 最新：M84 SET TRANSACTION ISOLATION LEVEL（2026-09-16）

**内容**：`SET TRANSACTION ISOLATION LEVEL …` 与 `SET SESSION TRANSACTION ISOLATION LEVEL …` 在该连接上覆盖 `@@transaction_isolation` 与 `@@tx_isolation`（连字符形式：`READ-COMMITTED`、`REPEATABLE-READ`、`SERIALIZABLE`、`READ-UNCOMMITTED`）。`SHOW VARIABLES` / `SHOW SESSION VARIABLES` 可见覆盖；其他连接与 `SHOW GLOBAL VARIABLES` 仍为 `REPEATABLE-READ`。rusql 将无 `SESSION` 的 `SET TRANSACTION` 与 `SET SESSION TRANSACTION` 视为同一内存覆盖（不做 MySQL 的“下一事务”作用域；DML 仍为快照隔离）。`SET GLOBAL TRANSACTION` 被拒绝（errno 1229）。覆盖不写 WAL。`COM_RESET_CONNECTION` / `COM_CHANGE_USER` 恢复默认值。M82/M83 的 `SET NAMES`、`SET CHARACTER SET`、`@foo :=` 行为不变。

```bash
cargo test -p rusql-executor set_transaction
cargo test -p rusql-server set_transaction
```

---

## 最新：M83 SET CHARACTER SET / SELECT @foo := expr（2026-09-16）

**内容**：`SET CHARACTER SET charset` 与 `SET CHARSET charset` 覆盖与 `SET NAMES` 相同的 `@@character_set_client` / `connection` / `results` stub（不改变数据包编码）。`SELECT @foo := expr` 在该连接上赋值并返回该值；随后 `SELECT @foo` 可见。未赋值用户变量仍为空单元格（NULL）。覆盖仅在内存中（不写 WAL）。`COM_RESET_CONNECTION` / `COM_CHANGE_USER` 仍清除用户变量并恢复字符集 stub。M82 的 `SET NAMES` / `SET @foo = expr` 行为不变。

```bash
cargo test -p rusql-executor set_charset
cargo test -p rusql-executor user_var
cargo test -p rusql-server set_charset
cargo test -p rusql-server user_var
```

---

## 最新：M82 SET NAMES / 用户变量 @foo（2026-09-16）

**内容**：`SET NAMES charset [COLLATE collation]` 覆盖 `@@character_set_client` / `connection` / `results`（有 `COLLATE` 时更新 `@@collation_connection`；`utf8mb4` 默认 `utf8mb4_0900_ai_ci`）。`SET NAMES DEFAULT` 恢复文档化字符集 stub。`SET @foo = expr` 后在该连接上 `SELECT @foo` 返回该值；未赋值的 `@bar` 为空单元格（NULL）。覆盖仅在内存中（不写 WAL）。`COM_RESET_CONNECTION` / `COM_CHANGE_USER` 清除用户变量并恢复 `SET NAMES` 默认值。不改变数据包编码。未实现 `SELECT @foo := expr` 赋值表达式。

```bash
cargo test -p rusql-executor set_names
cargo test -p rusql-executor user_var
cargo test -p rusql-server set_names
cargo test -p rusql-server user_var
```

---


**内容**：`SET @@var`、`SET @@session.var`、`SET SESSION var` 与 `SET var` 会在该连接上覆盖文档化的 M77+M79 stub 目录。随后 `SELECT @@var` / `SELECT @@session.var` 以及 `SHOW VARIABLES` / `SHOW SESSION VARIABLES` 看到新值；`SHOW GLOBAL VARIABLES` 与其他连接仍为文档化默认值。覆盖仅在内存中（不写 WAL）。`COM_RESET_CONNECTION` 与 `COM_CHANGE_USER` 恢复默认值。未知名称仍返回 errno 1193。`SET GLOBAL` 被拒绝（errno 1229）。只读 stub `version`、`version_comment`、`license`、`system_time_zone` 拒绝 SET（errno 1238）。autocommit 的 DML 行为不变（仍为自动提交）。未实现 `SET NAMES` 与用户变量 `@foo`。

```bash
cargo test -p rusql-executor set_session_var
cargo test -p rusql-server set_session_var
```

---

## 最新：M80 SHOW VARIABLES stub 目录（2026-09-16）

**内容**：`SHOW VARIABLES`、`SHOW SESSION VARIABLES`、`SHOW GLOBAL VARIABLES` 对文档化的 M77+M79 stub 集合返回 `Variable_name`/`Value` 行（含 `tx_isolation`）。`SHOW VARIABLES LIKE 'auto_increment%'` 过滤该集合；不匹配的模式返回空结果而非错误。对本切片 session 与 global 列表相同（stub 不持久化）。这不是完整的 MySQL 8.0 目录。仍未实现 `SET @@` 与用户变量 `@foo`。

```bash
cargo test -p rusql-executor show_variables
cargo test -p rusql-server show_variables
```

---

## 最新：M79 更多 @@ 连接器探测（2026-09-15）

**内容**：在 M77 之外增加 JDBC/ORM 握手 stub：`@@auto_increment_increment`（`1`）、`@@time_zone`（`SYSTEM`）、`@@system_time_zone`（`UTC`，非主机时区）、`@@transaction_isolation` / `@@tx_isolation`（`REPEATABLE-READ`）、`@@max_allowed_packet`（`67108864`）、`@@license`（`GPL`）。`@@session.var` 与 `@@var` 等价。未知名称仍返回 errno 1193。未实现 `SET @@`、`@foo` 以及 `SHOW VARIABLES`。

```bash
cargo test -p rusql-executor session_var
cargo test -p rusql-server session_var
```

---

## 最新：M78 FOUND_ROWS() / SQL_CALC_FOUND_ROWS（2026-09-15）

**内容**：普通 `SELECT` 之后 `SELECT FOUND_ROWS()` 返回该结果集行数（`LIMIT` 之后）。`SELECT SQL_CALC_FOUND_ROWS … LIMIT n` 再执行 `FOUND_ROWS()` 返回未应用 `LIMIT` 的匹配行数（MySQL 8.0.17 起已弃用；推荐 `COUNT(*)`）。DML 之后与 `ROW_COUNT()` 相同。会话级；`COM_RESET_CONNECTION` / `COM_CHANGE_USER` 重置为 `0`。

```bash
cargo test -p rusql-executor found_rows
cargo test -p rusql-server found_rows
```

---

## 最新：M77 @@ 会话变量（2026-09-15）

**内容**：`SELECT @@version` 与 `VERSION()` 相同（`8.0.33-rusql`）。文档化 stub：`@@version_comment`、`@@autocommit`（`1`）、`@@character_set_client`/`connection`/`results`/`server`（`utf8mb4`）、`@@collation_connection`（`utf8mb4_0900_ai_ci`）、`@@sql_mode`（类 MySQL 8.0 字符串，不强制执行）。对本集合 `@@session.var` 与 `@@var` 等价。未知名称返回 errno 1193。未实现 `SET @@`、`@foo` 以及 `SHOW VARIABLES`。

```bash
cargo test -p rusql-executor session_var
cargo test -p rusql-server session_var
```

---

## 最新：M76 CONNECTION_ID() / ROW_COUNT()（2026-09-14）

**内容**：`SELECT CONNECTION_ID()` 返回该连接握手时的线程 id（会话期内稳定，与 `SHOW PROCESSLIST` 的 `Id` / `COM_PROCESS_INFO` 相同）。`SELECT ROW_COUNT()` 返回该连接上最近一次 `INSERT`/`UPDATE`/`DELETE` 的受影响行数；在返回结果集的语句之后为 `-1`（与 MySQL 一致）。连接之间互不可见；`COM_RESET_CONNECTION` / `COM_CHANGE_USER` 会重置为 `-1`。未实现 `FOUND_ROWS()` / `SQL_CALC_FOUND_ROWS`。

```bash
cargo test -p rusql-executor connection_id
cargo test -p rusql-executor row_count
cargo test -p rusql-server connection_id
cargo test -p rusql-server row_count
```

---

## 最新：M75 LAST_INSERT_ID()（2026-09-14）

**内容**：`SELECT LAST_INSERT_ID()` 返回该连接上最近一次成功 `INSERT` 所生成的第一个 `AUTO_INCREMENT` 值（尚无插入时为 `0`）。该 INSERT 的 OK 包 `last_insert_id` 字段与之相同。显式写入的非生成值以及 `LAST_INSERT_ID(expr)` 赋值形式不在本切片范围。连接之间互不可见；`COM_RESET_CONNECTION` / `COM_CHANGE_USER` 会清零。

```bash
cargo test -p rusql-executor last_insert
cargo test -p rusql-server last_insert
```

---

## 最新：M74 UPDATE/DELETE 行事件（2026-09-14）

**内容**：已提交的 `UPDATE`/`DELETE` 写入 `TABLE_MAP_EVENT` 再写入 `UPDATE_ROWS_EVENT_V1`（类型 24）/ `DELETE_ROWS_EVENT_V1`（类型 25）。单元格编码与 M72 INSERT 相同（UTF-8，u32 长度前缀）。`extract` / `apply_binlog_file` 还原 `UPDATE`/`DELETE` SQL。INSERT 行事件与持续 dump 跟随不变。副本上表必须已存在。

```bash
cargo test -p rusql-storage binlog
cargo test -p rusql-server binlog_dump
```

---

## 最新：M73 持续跟随 COM_BINLOG_DUMP（2026-09-14）

**内容**：`COM_BINLOG_DUMP` 在 flags `0` 时从请求位置流出现有事件并保持连接（不发送 OK）。之后的 `COMMIT` 会追加 `0x00` + 事件包（INSERT 的 `TABLE_MAP` + `WRITE_ROWS`，或 UPDATE/DELETE 的 `QUERY_EVENT`）。`BINLOG_DUMP_NON_BLOCK`（flags `0x01`）仍为一轮导出后 OK（M71）。客户端断开或 `COM_QUIT` 结束跟随。

```bash
cargo test -p rusql-storage binlog
cargo test -p rusql-server binlog_dump
```

---

## 最新：M72 INSERT 的 TABLE_MAP + WRITE_ROWS（2026-09-14）

**内容**：已提交的 `INSERT` 在 `FORMAT_DESCRIPTION` 之后写入 `TABLE_MAP_EVENT`（类型 19）再写入 `WRITE_ROWS_EVENT_V1`（类型 23）。单元格为 UTF-8，带 u32 长度前缀；空单元格为 SQL `NULL`。`extract` / `apply_binlog_file` 会还原 `INSERT INTO … VALUES (…)`。UPDATE/DELETE 仍为 QUERY_EVENT。`COM_BINLOG_DUMP` 仍按事件分包（M71）。副本上表必须已存在（DDL 不进 binlog）。

```bash
cargo test -p rusql-storage binlog
cargo test -p rusql-server binlog_dump
```

---

## 最新：M71 按事件拆分 COM_BINLOG_DUMP（2026-09-14）

**内容**：`COM_BINLOG_DUMP` 从请求的文件位置起，将每个 binlog 事件单独成包（`0x00` + 事件字节）。位置 `4` 首先返回 `FORMAT_DESCRIPTION`；已提交的 `INSERT` 以 `QUERY_EVENT` 出现。一次性导出当前文件（不持续跟随新提交）。

```bash
cargo test -p rusql-storage binlog
cargo test -p rusql-server binlog_dump
```

---

## 最新：M70 窗口排名函数（2026-09-14）

**内容**：`ROW_NUMBER()`、`RANK()`、`DENSE_RANK()` 可作为顶层 `SELECT` 项，支持 `OVER (PARTITION BY … ORDER BY …)`。`WHERE` 在窗口之前生效，外层 `ORDER BY` / `LIMIT` 在窗口之后。不支持窗口框架（`ROWS`/`RANGE`）及其他窗口函数。

```bash
cargo test -p rusql-executor window
cargo test -p rusql-server window
```

---

## 最新：M69 非递归 WITH（CTE）（2026-09-14）

**内容**：`WITH cte AS (SELECT …) SELECT … FROM cte` 可为子查询命名。多个 CTE 可串联（后者可引用前者）。不支持 `WITH RECURSIVE`。

```bash
cargo test -p rusql-executor with_cte
cargo test -p rusql-server with_cte
```

---

## 最新：M68 INSERT … SELECT / ON DUPLICATE KEY UPDATE（2026-09-14）

**内容**：`INSERT INTO dst SELECT … FROM src` 将查询结果写入目标表。单列 `PRIMARY KEY` 冲突返回 errno 1062；带 `ON DUPLICATE KEY UPDATE` 时执行 upsert（支持 `VALUES(col)` 以及 `cnt = cnt + 1` 这类读取已有行的表达式）。

```bash
cargo test -p rusql-executor insert_select
cargo test -p rusql-executor on_duplicate
cargo test -p rusql-server insert_select
```

---

## 最新：M67 SELECT DISTINCT（2026-09-07）

**内容**：`SELECT DISTINCT` 去除投影结果中的重复行（MySQL 语义）。在投影之后、`ORDER BY` / `LIMIT` 之前生效。不支持 `DISTINCT ON`。

```bash
cargo test -p rusql-executor select_distinct
cargo test -p rusql-server select_distinct
```

---

## 最新：M66 CASE / IF 表达式（2026-09-07）

**内容**：支持搜索式与简单式 `CASE … END`，以及 `IF(cond, then, else)`，可用于 `SELECT` 投影（有无 `FROM` 均可）。

```bash
cargo test -p rusql-executor case_searched
cargo test -p rusql-server case_and_if
```

---

## 最新：M65 会话信息函数（2026-09-07）

**内容**：`DATABASE()` / `SCHEMA()`、`USER()` / `CURRENT_USER()` / `SESSION_USER()`、`VERSION()` 返回会话元数据（MySQL 8.0 兼容版本字符串 `8.0.33-rusql`）。

```bash
cargo test -p rusql-executor session_info
cargo test -p rusql-server session_info_functions
```

---

## 最新：M62 utf8mb4_0900_ai_ci（2026-09-02）

**内容**：`utf8mb4_0900_ai_ci` 排序规则，支持 `CREATE TABLE … COLLATE`、`ORDER BY`、`WHERE =`；`SHOW COLLATION` 列出两种 utf8mb4 排序规则。

```bash
cargo test -p rusql-core collation
cargo test -p rusql-executor collation_0900
```

---

## 最新：M63 CREATE FUNCTION（2026-09-01）

**内容**：`CREATE FUNCTION f() RETURNS INT BEGIN RETURN 42; END`、`DROP FUNCTION`；`SELECT f()` 与 `SELECT f() + 1` 标量求值；`information_schema.ROUTINES` 显示 `ROUTINE_TYPE = FUNCTION`。

```bash
cargo test -p rusql-sql parse_create_function
cargo test -p rusql-executor create_function
```

---

## 最新：M64 AFTER UPDATE/DELETE 触发器（2026-09-01）

**内容**：`CREATE TRIGGER … AFTER UPDATE` / `AFTER DELETE` 在 DML 体中支持 `OLD.col` / `NEW.col` 替换（审计表模式）。

```bash
cargo test -p rusql-executor trigger
```

---

## 最新：P3 存储程序与复制 MVP（2026-09-01）

**内容**：`CREATE PROCEDURE` / `CALL`、`CREATE TRIGGER`（BEFORE INSERT + `SET NEW.col`）、`COMMIT` 写 binlog QUERY 事件（GTID 注释桩）、`COM_BINLOG_DUMP` / `COM_REGISTER_SLAVE`、`apply_binlog_file` 副本回放、`SHOW MASTER/SLAVE STATUS` GTID 字段桩。

```bash
cargo test -p rusql-sql stored_programs
cargo test -p rusql-executor programs
cargo test -p rusql-storage binlog
cargo test -p rusql-storage replica
```

---

## 最新：M59 排序规则 + M61 Sysbench（2026-09-01）

**内容**：`utf8mb4_unicode_ci` 比较/排序（`ORDER BY`、`WHERE =`）；Sysbench `oltp_point_select` 对比脚本。

```bash
cargo test -p rusql-core collation
cargo test -p rusql-executor collation_order_by
node scripts/sysbench-rusql.mjs --rusql-port 3307 --mysql-port 3308
```

---

## 最新：PERF-B2/B3 查询与 DML 优化（2026-09-01）

**内容**：`ORDER BY` + `LIMIT` 索引有序扫描（无 `WHERE`）；主键 `UPDATE` 增量索引维护。

```bash
cargo test -p rusql-storage scan_index_ordered_with_limit pk_update_without_index_rebuild
cargo test -p rusql-executor select_order_by_indexed_limit update_pk_by_index
```

---

## 最新：M51–M53 线协议命令（2026-09-01）

**内容**：`COM_CHANGE_USER`、`COM_RESET_CONNECTION`、`COM_FIELD_LIST`、预编译长参数/重置，以及 `SHOW PROCESSLIST` / `COM_PROCESS_INFO`。

```bash
cargo test -p rusql-protocol
cargo test -p rusql-server show_processlist
cargo test -p rusql-server com_field_list
cargo test -p rusql-server com_change_user
```

---

## 最新：PERF-B4/B5/B6 并发、WAL 同步、Sysbench（2026-09-01）

**内容**：多线程基准 harness、可配置 WAL `fsync` 策略、可选 Sysbench `oltp_point_select` 门禁。

```bash
node scripts/bench-rusql-vs-mysql.mjs --thread-matrix --compare --rusql-port 3307 --mysql-port 3308
cargo run -p rusql-server -- --wal-sync batch --port 3307 --data-dir ./.test-data-bench
cargo test -p rusql-storage wal_sync_none
node scripts/sysbench-rusql.mjs --rusql-port 3307 --mysql-port 3308
```

---

## 最新：PERF-B1 持久连接基准（2026-09-01）

**内容**：`scripts/bench-rusql-vs-mysql.mjs` 使用持久 wire 客户端运行与 2026-08-11 CLI 基准相同的 7 项 workload（无每查询进程开销）。

```bash
cargo run -p rusql-server -- --port 3307 --data-dir ./.test-data-bench
node scripts/bench-rusql-vs-mysql.mjs --host 127.0.0.1 --port 3307 --label rusql --output target/bench-rusql.json
```

---

## M55-auth 多用户账户（2026-09-01）

**内容**：`CREATE USER` / `DROP USER`，密码写入 `mysql.user.json`；非 root 用户可通过 `caching_sha2_password` 或 `mysql_native_password` 登录。

---

## M50 复合索引（2026-09-01）

**内容**：多列 `CREATE INDEX idx ON t (a, b)`，前缀等值查询，复合 EXPLAIN，以及 SHOW INDEX / STATISTICS 的 `Seq_in_index`。

---

## M54 GRANT/REVOKE（2026-08-31）

**内容**：MySQL 风格权限授予，持久化至数据目录 `mysql.user.json`；`GRANT`/`REVOKE`/`SHOW GRANTS`；未授权 DML 返回 errno **1142**。用户 `root` 拥有全部权限。

```bash
cargo test -p rusql-core privileges
cargo test -p rusql-server run_basic_compat
```

---

## M39 外键 + M44 UNION（2026-08-31）

**内容**：`UNION`/`UNION ALL` 结果集合并；`CREATE TABLE` 声明 `FOREIGN KEY`，RESTRICT  enforcement（MySQL errno 1451/1452），以及 `information_schema.KEY_COLUMN_USAGE` 桩。

```bash
cargo test -p rusql-executor foreign_key
cargo test -p rusql-server compat_suite
node scripts/mysql-diff.mjs   # 需要 Docker
```

---

## 最新：P1 SQL 缺口 M40–M60（2026-08-31）

**内容**：扩展列类型、外连接、GROUP BY/HAVING/聚合、子查询、SQL 表达式，以及 100 条 mysql-test 线协议用例与 CI 通过率下限。

```bash
cargo test -p rusql-executor aggregate
cargo test -p rusql-server mysql_test_subset
node scripts/mysql-diff.mjs
```

---

## 最新：Issue #73 — metadata EOF + SESSION_TRACK（2026-07-06）

**内容**：在 PR #78 之后完成 MySQL 8.0 CLI 兼容。文本/二进制结果集在列定义与行数据之间发送 metadata EOF/OK（#79）。协商 `CLIENT_SESSION_TRACK` 时 OK 包包含空的 session-state 尾（#80）。命令阶段 OK 响应按客户端能力协商。

```bash
cargo test -p rusql-protocol response::tests
cargo test -p rusql-server mysql_cli
node scripts/mysql-diff.mjs   # 需要 Docker；CI 使用 apt mysql 客户端
```

---

## Issue #73 — MySQL 8.0 CLI COM_QUERY 兼容（2026-07-06）

**内容**：官方 `mysql:8.0` 客户端协商 `CLIENT_QUERY_ATTRIBUTES` 与 `CLIENT_DEPRECATE_EOF`。rusql 在 `COM_QUERY` 上剥离 WL#12542 query-attributes 前缀，并在需要时用 OK 包结束结果集（替代传统 EOF）。

```bash
cargo test -p rusql-protocol command::tests
cargo test -p rusql-server mysql_cli_query_attributes
node scripts/mysql-diff.mjs   # 需要 Docker
```

---

## M31 — COMMIT 持久化 WAL（2026-06-30）

**内容**：`COMMIT` 将待写事务记录追加到 `rusql.wal` 并 `sync_data`；`ROLLBACK` 丢弃覆盖层且不写 WAL。经存储重放与 wire 协议测试验证。

```bash
cargo test -p rusql-storage commit_transaction_survives
cargo test -p rusql-server transaction
```

---

## M30 — mysql-test 子集（2026-06-30）

**内容**：`tests/mysql-test/manifest.json` 中 12 个受 Oracle mysql-test 启发的 wire 用例，经内部测试客户端运行。跳过项见 `tests/mysql-test/SKIPS.md`。

```bash
node scripts/mysql-test-subset.mjs
cargo test -p rusql-server mysql_test_subset
```

---

## M29 — mysql-diff 运行器（2026-06-30）

**内容**：`node scripts/mysql-diff.mjs` 将 `compat/mysql-diff.json` 中的可移植 SQL 与 Docker MySQL 8.0 及 rusql-server 对比（无 Docker 时跳过）。

```bash
node scripts/mysql-diff.mjs
```

---

## M28 — SHOW INDEX（2026-06-30）

**内容**：`SHOW INDEX FROM tbl`（及 `SHOW INDEXES`、`SHOW KEYS`）以 MySQL 列名列出主键与二级索引。

```bash
cargo test -p rusql-sql show_index
cargo test -p rusql-executor show_index
cargo test -p rusql-server compat
```

---

## M27 — information_schema SCHEMATA & STATISTICS（2026-06-30）

**内容**：`SELECT * FROM information_schema.SCHEMATA` 与 `STATISTICS`（主键 + 二级索引）。

```bash
cargo test -p rusql-executor info_schema_schemata
cargo test -p rusql-server compat
```

---

## M26 — caching_sha2 RSA 完整认证（2026-06-30）

**内容**：启用 `--auth-password` 时，非 TLS 客户端可通过 RSA 公钥交换完成 `caching_sha2_password` 认证。

```bash
cargo test -p rusql-server accepts_caching_sha2_rsa
```

---

## M25 — 二进制结果集 COM_STMT_EXECUTE（2026-06-30）

**内容**：预编译 SELECT 返回二进制协议行，列类型正确（`INT` 为 4 字节小端，`VARCHAR` 为 lenenc 字符串）。

```bash
cargo test -p rusql-protocol binary
cargo test -p rusql-server stmt_prepare_execute_binary
```

---

## M24 — ALTER TABLE ADD COLUMN（2026-06-30）

**内容**：`ALTER TABLE t ADD COLUMN c TYPE`（及 MySQL 简写 `ADD c TYPE`）；已有行新列为 NULL（空串）；WAL 重放。

```bash
cargo test -p rusql-executor alter_table_add_column
cargo test -p rusql-server compat
```

---

## M19 — SELECT LIMIT OFFSET（2026-06-30）

**内容**：`LIMIT n OFFSET m`，与 ORDER BY 组合分页。

```sql
SELECT * FROM users ORDER BY id LIMIT 1 OFFSET 1;
```

---

## M18 — SELECT 列别名（2026-06-30）

**内容**：`SELECT id AS user_id` 等，`AS` 别名作为结果集列名。

```sql
SELECT id AS user_id FROM users;
```

---

## M17 — SELECT ORDER BY（2026-06-30）

**内容**：表 `SELECT` 支持 `ORDER BY col [ASC|DESC]`（在投影/过滤之后、`LIMIT` 之前）。

```sql
SELECT * FROM users ORDER BY id;
SELECT name FROM users ORDER BY name DESC;
```

```bash
cargo test -p rusql-executor select_order_by
cargo test -p rusql-server compat
```

---

## M16 — SELECT LIMIT（2026-06-30）

**内容**：`SELECT * FROM tbl LIMIT n` 限制返回行数。

---

## M15 — USE database（2026-06-30）

**内容**：`USE rusql` 设置会话默认数据库。

```sql
USE rusql;
```

---

## 最新：M14 — SELECT 列投影（2026-06-30）

**内容**：`SELECT id, name FROM users` 仅返回所列列；`SELECT *` 行为不变。

```sql
SELECT name FROM users;
```

```bash
cargo test -p rusql-executor select_column_projection
```

---

## 书籍 — Harness Engineering 叙事（#28）

**内容**：中英 mdBook —— 每里程碑一章（M0–M13）、Harness 专篇、指标附录。

**阅读**：[docs/book/README.md](../../docs/book/README.md)

```bash
cargo install mdbook
node scripts/build-book.mjs
node scripts/check-book.mjs
```

---

## M13 — SHOW CREATE TABLE（2026-06-30）

**内容**：`SHOW CREATE TABLE tbl` 返回可重建的 DDL 字符串。

```sql
SHOW CREATE TABLE users;
```

```bash
cargo test -p rusql-executor show_create
```

---

## M12 — DESCRIBE 与 information_schema（2026-06-30）

**内容**：`DESCRIBE tbl`、`SHOW COLUMNS FROM tbl`，以及虚拟表 `information_schema.tables` / `information_schema.columns`。

```sql
DESCRIBE users;
SELECT * FROM information_schema.tables;
SELECT * FROM information_schema.columns WHERE table_name = 'users';
```

```bash
cargo test -p rusql-executor describe
cargo test -p rusql-server describe
cargo test -p rusql-server run_basic_compat_fixtures
```

规范：[m12-describe-info-schema.md](../en/specs/m12-describe-info-schema.md)

---

## M11 — 预编译语句（2026-06-30）

**内容**：`COM_STMT_PREPARE` / `EXECUTE` / `CLOSE`，支持 `?` 占位符。

```bash
cargo test -p rusql-server stmt_prepare
```

---

## M10 — SHOW TABLES / SHOW DATABASES（2026-06-30）

**内容**：列出当前库中的表及默认数据库名 `rusql`。

```sql
SHOW TABLES;
SHOW DATABASES;
```

```bash
cargo test -p rusql-server compat
```

另见根目录 `CHANGELOG.md` 与 PR 合并后的更新约定（Issue #23）。

---

## M9 — 事务（2026-06-30）

**内容**：`BEGIN`、`COMMIT`、`ROLLBACK`；未提交数据仅当前连接可见。

```bash
cargo run -p rusql-server -- --port 3307
```

```sql
CREATE TABLE t (id INT);
BEGIN;
INSERT INTO t VALUES (1);
COMMIT;
```

```bash
cargo test -p rusql-server transaction_commit_and_rollback
```

---

## M8 — UPDATE

`UPDATE … SET … WHERE`，WAL 持久化。

## M7 — caching_sha2_password

MySQL 8 默认认证插件；`--auth-password` 可选启用校验。

## M6 — 认证与 DROP / DELETE

## M5 — 兼容性 JSON 测试套件

```bash
cargo test -p rusql-server compat
```

## M3 — 持久化

`--data-dir`，重启后 WAL 重放。

## M2 — COM_QUERY

## M1 — 握手

## M0 — Harness 工程化

```bash
node scripts/harness-validate.mjs
node scripts/metrics.mjs
```

---

## 更新约定

每次合并影响用户行为的 PR 须：

1. 更新根目录 `CHANGELOG.md` 的 `[Unreleased]`
2. 更新本文件「最新」小节
3. 按需更新 [user-guide.md](user-guide.md)

校验：`node scripts/check-changelog.mjs`
