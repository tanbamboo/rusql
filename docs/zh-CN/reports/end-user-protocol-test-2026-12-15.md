# 终端用户视角的 MySQL 协议测试 — 2026-12-15

**读者：** 打算把官方 `mysql` 客户端，或任何走 MySQL 协议的应用，从 MySQL 8.0 指到 rusql 的人。

**English:** [end-user-protocol-test-2026-12-15.md](../../en/reports/end-user-protocol-test-2026-12-15.md)

**结论：不能。** rusql 仍是开发者预览，不是 MySQL 8.0 的即插即用替代。

项目自带的协议差异套件，这一次和 Docker MySQL 8.0 的每一步都对齐了。用官方客户端按人真正的输入方式做同一会话时，仍会出现错误结果和错误码，普通应用接受不了。MySQL 8.0 目标没有完成。未关闭的产品工作是 M202–M210。

---

## 1. 这次跑的是什么

上游套件是 Oracle 的 `mysql-test-run.pl`（数千个 `.test` 文件）。它不适合做终端用户检查：大量内容是运行器命令、插件和多连接脚本，不是 `mysql` 提示符发出的语句。[tests/mysql-test/SKIPS.md](../../../tests/mysql-test/SKIPS.md) 记录了这项跳过。

本报告使用 rusql 已经在 MySQL 协议上运行的套件，外加一段日常客户端会话：

| 运行 | 客户端 | 对照 | 结果 |
|------|--------|------|------|
| `node scripts/mysql-diff.mjs` | 官方 `mysql` 8.0.46 | Docker `mysql:8.0`（服务器 **8.0.46**） | **782/782 步，133 个套件，0 处不一致，0 次跳过。** 3 分 6 秒（北京时间 09:10–09:13） |
| `node scripts/mysql-gap-probe.mjs` | 同一客户端 | 同一服务器 | **29 个探针，2 个结果形状不一致**（`information_schema.EVENTS`、`SHOW BINARY LOGS`）。这不是通过/失败门禁 |
| `node scripts/mysql-test-subset.mjs` | rusql 自己的协议客户端，不是官方 CLI | 已记录的期望 | Oracle mysql-test 可移植子集 **101/101** |
| 日常 `mysql` 会话 | 官方 `mysql` 8.0.46，一个服务器进程，默认持久化 | 注明处与 MySQL 8.0.46 对照 | 自动提交的增删改查一致。同一会话里的若干语句不一致。见第 4 节 |

`mysql-diff` 在没有 Docker 或构建失败时会打印 `SKIP` 并以退出码 0 结束。这次没有跳过。

---

## 2. 环境

| 项 | 值 |
|----|----|
| 日期 | 2026-12-15，Asia/Shanghai（北京时间，UTC+8） |
| git | `5b6691a`（运行时的 `main`；PR #462） |
| rusql | `target/release/rusql-server` **0.1.0**，rustc **1.100.1** 构建 |
| 客户端 | `mysql` Ver **8.0.46**-0ubuntu0.24.04.6，`--ssl-mode=DISABLED`，用户 `root` |
| MySQL 对照 | Docker 镜像 `mysql:8.0`，`SELECT VERSION()` = **8.0.46** |
| 主机 | Ubuntu 24.04 |
| 差异对比的服务器参数 | `--wal-sync none`（`scripts/mysql-diff.mjs` 的启动方式） |
| 日常会话的参数 | 默认 `--wal-sync always`（没有传这个参数） |

rusql 上 `VERSION()` 返回 `8.0.33-rusql`。`@@version_comment` 是同一字符串。MySQL 8.0.46 返回 `8.0.46` 和 `MySQL Community Server - GPL`。

---

## 3. 怎么读这份全绿的差异对比

`OK: compared 782 steps across 133 suite(s)` 的意思是：每条语句单独在一条**新的** TCP 连接上发送，成功或失败与 MySQL 相同。夹具没有设置 `compare_output: false` 时，制表符分隔的行文本也相同。

这是真实覆盖：132 个命名套件加上 `protocol_smoke`（2 条语句）。它不是一次会话。

对用户重要的界限：

- **129 条语句**（128 个套件步骤，加上 `SELECT @@version_comment`）允许行文本不同。它们仍然必须一起成功或一起失败。这些步骤主要是 `SHOW`、会话变量、各种 id、`UUID()`、binlog 列表，以及单元格不稳定的 `information_schema` 查询。全绿并不表示 `SHOW BINARY LOGS` 或 `information_schema.SCHEMATA` 的文本等于 MySQL。
- **不会把 `USE db` 当成 SQL 发出。** 运行器把 `USE` 步骤变成后续连接的 `-D` 参数。一次调用里写 `USE appdb; BEGIN; INSERT …` 不在这个结果里。
- **每一步都是一条新连接。** 套件不会在一条连接上 `BEGIN`、在下一条连接上 `INSERT`。多语句字符串也不是套件调用客户端的方式，除非夹具在默认库上就是这样写的。
- 差异对比里**关闭了持久化**（`--wal-sync none`）。第 4 节的重启检查用的是默认值。

101 条 mysql-test 子集是另一份语料。它在 rusql 自己的测试客户端里通过。那不是官方 `mysql` 程序。

---

## 4. 日常会话

客户端是同一个 `mysql` 二进制。rusql 以默认设置监听（没有 `--auth-password`，WAL 同步用默认值）。下面的语句按 CLI 实际的发送方式执行。

### 4.1 对齐的部分

在 `CREATE DATABASE` 建出的 `appdb` 上，用 `-D` 选中（每次连接一条语句）：

| 语句 | rusql | MySQL 8.0.46 |
|------|-------|----------------|
| `CREATE TABLE users (id INT PRIMARY KEY AUTO_INCREMENT, name VARCHAR(32) NOT NULL, note VARCHAR(64))` | 成功 | 成功 |
| 插入两行 | 成功 | 成功 |
| `SELECT id, name, note … ORDER BY id` | `1 ada first` / `2 grace second` | 相同行 |
| `UPDATE … SET note = 'updated'` | 成功 | 成功 |
| `SHOW TABLES` | `Tables_in_appdb` / `users` | 相同 |
| 另一条连接上的 `SELECT` | 能看到 `ada` / `updated` | （只测了 rusql） |
| 杀掉进程再打开同一数据目录 | 已提交的行还在 | （只测了 rusql；默认 `--wal-sync always`） |
| `SELECT * FROM no_such_table` | errno **1146**，`Table 'appdb.no_such_table' doesn't exist` | errno **1146**，文本相同。rusql 的 SQLSTATE 是 **HY000**，MySQL 是 **42S02** |
| 在**默认库**上 `BEGIN; INSERT …; ROLLBACK; SELECT` | `ROLLBACK` 之后看不到未提交的名字 | （第一次会话在默认库 `rusql` 上测得） |

`DESCRIBE users` 的六个列名和类型相同。`Key` 和 `Extra` 在 MySQL 里是空单元格的地方，rusql 印出 `NULL`（例如 `name` 的 `Key` 和 `Extra`）。`id` 这一行仍然是 `PRI` 和 `auto_increment`。

### 4.2 连上就能看见的差别

不指定数据库的新连接：

| 表达式 | rusql | MySQL 8.0.46 |
|--------|-------|----------------|
| `DATABASE()` | `rusql` | `NULL` |
| `USER()` | `root@%` | `root@127.0.0.1` |

除非启动时带 `--auth-password`，否则不检查密码。这次会话使用 `--password=wrong`，`SELECT 1` 仍然成功。MySQL 8.0 不会对已锁定的 root 账户接受这个密码。不要把这个默认值暴露到网络上。

### 4.3 差异对比没有覆盖的同一会话失败

下面使用官方客户端，库是 4.1 节刚刚写过数据的 `appdb`。

**在默认库 `rusql` 以外的库上，`BEGIN` 之后执行写语句。**

```text
BEGIN
Query OK, 0 rows affected

INSERT INTO u VALUES (1)
ERROR 1146 (HY000): Unknown database 'appdb'
```

`BEGIN` 本身成功。事务里的 `SELECT` 成功，并返回已提交的行。`INSERT` 和 `UPDATE` 返回 errno **1146**，文本是 `Unknown database 'appdb'`。同一条 `INSERT` 如果**没有** `BEGIN`，并且连接用 `-D appdb` 打开，则会成功。在默认库上，`BEGIN; INSERT …; ROLLBACK` 会去掉未提交的行。应用如果 `USE` 到自己的库再开事务，写入会失败。MySQL 对未知数据库使用 errno **1049**，并且不会对这条 `INSERT` 报这个错。

**表已经存在时的 `CREATE TABLE IF NOT EXISTS`。**

```text
CREATE TABLE t (id INT PRIMARY KEY);
Query OK

CREATE TABLE IF NOT EXISTS t (id INT PRIMARY KEY);
ERROR 1146 (HY000): table 't' already exists
```

MySQL 会给出警告并继续。依赖 `IF NOT EXISTS` 的迁移会中止。errno **1146** 也是 rusql 对缺失表的返回，所以单看号码分不清是哪一种。MySQL 的“表已存在”是 errno **1050**。

**`information_schema` 没有按工具真正发出的语句返回。**

`SELECT SCHEMA_NAME FROM information_schema.SCHEMATA WHERE SCHEMA_NAME='appdb'` 同时返回了 `appdb` 和 `rusql`，并且还带上了 `DEFAULT_CHARACTER_SET_NAME` 和 `DEFAULT_COLLATION_NAME`。`WHERE` 和选择列表都没有生效。差异套件里提到这个视图的步骤设置了 `compare_output: false`，所以全绿只要求两边都成功。

`SELECT EVENT_NAME FROM information_schema.EVENTS WHERE EVENT_SCHEMA='appdb'` 只返回了一个事件，过滤留住了这一行，但客户端收到的是 `EVENTS` 的全部列（从 `EVENT_SCHEMA` 到 `EVENT_COMMENT`），不是只有 `EVENT_NAME`。MySQL 只返回一列 `EVENT_NAME`，值是 `e_ise`。

`SELECT TABLE_SCHEMA, TABLE_NAME FROM information_schema.TABLES` 多了一列 `TABLE_TYPE`，并且只列出 `rusql.t`。`appdb.users` 不在其中，尽管在 `appdb` 上 `SHOW TABLES` 有 `users`，对这张表的 `SELECT` 也有行。`SELECT TABLE_NAME FROM information_schema.TABLES WHERE TABLE_SCHEMA='appdb' AND TABLE_NAME='users'` 是空集。`SELECT COLUMN_NAME FROM information_schema.COLUMNS WHERE TABLE_NAME='users' AND COLUMN_NAME='id'` 确实只返回了单元格 `id`。

通过 `information_schema.TABLES` 发现表的 ORM 和迁移工具，看不到 `CREATE DATABASE` 建出的库。

**`JSON_TABLE` 能执行，但列表头是错的。**

```sql
SELECT * FROM JSON_TABLE('[{"a":1}]', '$[*]' COLUMNS (a INT PATH '$.a')) AS jt
```

| 服务器 | 表头 | 值 |
|--------|------|----|
| rusql | `1` | `1` |
| MySQL 8.0.46 | `a` | `1` |

两边退出码都是 0。读取列 `a` 的调用方，从 rusql 拿不到这一列。

**`SHOW BINARY LOGS` 缺少 MySQL 8.0.46 增加的列。**

| 服务器 | 列 |
|--------|----|
| rusql | `Log_name`、`File_size` |
| MySQL 8.0.46 | `Log_name`、`File_size`、`Encrypted` |

两边都成功。这就是缺口探针的 `shape_mismatch`。文件名和大小不能横向比较（两台服务器不同）。缺的 `Encrypted` 列是确定的。

**会报错的语句，以及客户端印出的文本。**

| SQL | rusql |
|-----|-------|
| `INSTALL PLUGIN clone SONAME 'mysql_clone.so'` | errno **1064**：`Expected: an SQL statement, found: INSTALL` |
| `CREATE FUNCTION myudf RETURNS INTEGER SONAME 'libmyudf.so'` | errno **1064**：`CREATE FUNCTION … SONAME (native UDF shared libraries) is out of scope and is not loaded` |
| `SUM(id) OVER (ORDER BY id RANGE BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW)` | errno **1105**：`RANGE and GROUPS window frames are not supported` |
| `FLUSH TABLES` | errno **1235**：`This version of MySQL doesn't yet support 'FLUSH TABLES'` |
| `SET GLOBAL max_connections = 100` | errno **1229**：`Variable 'max_connections' is a SESSION variable and can't be used with SET GLOBAL` |

`INSTALL PLUGIN` 不是一条可识别的语句（M202 仍开放）。`SONAME` 形式是已记录的 M201 安全跳过，不是加载失败。`RANGE` 窗口帧是尚未完成的 M203。`FLUSH TABLES` 和这条 `SET GLOBAL` 是已有的文档化拒绝。MySQL 8.0 接受 `SET GLOBAL max_connections`。

`CREATE PROCEDURE gap_p(IN x INT) BEGIN SELECT x; END` 用 `mysql -e` 发送时，**两边都失败**，因为客户端会在过程体里的分号处把语句拆开。差异套件 `procedure_in_param` 在整句作为一次查询时与 MySQL 对齐。不要把缺口探针里这个 id 的 `both_fail` 读成“存储过程不可用”。

---

## 5. 缺口探针：客户端实际看到的

29 个探针。脚本自己的汇总：`probed 29; gaps 2`。

| 探针 | 分类 | 客户端得到的 |
|------|------|----------------|
| `information_schema_events` | `shape_mismatch` | rusql 的表头是完整的 `EVENTS` 列；MySQL 的表头是 `EVENT_NAME` |
| `show_binary_logs` | `shape_mismatch` | rusql 两列；MySQL 8.0.46 第三列是 `Encrypted` |
| `procedure_in_param` | `both_fail` | 两边都拒绝了被拆开的语句（第 4.3 节） |
| 其余 26 个 | `ok` | rusql 和 MySQL 都接受该语句，并且第一行表头一致 |

这 26 个包括 `TRUNCATE`、`REPLACE`、`INSERT IGNORE`、`CREATE TEMPORARY TABLE`、`JSON_EXTRACT`、`UUID()`、`GET_LOCK`、窗口 `ROWS BETWEEN`、`WITH RECURSIVE`、`INTERSECT` 和 `SAVEPOINT`。“表头一致”不是完整的行文本对比。`UUID()` 尤其不能和 MySQL 的第 1 版文本对齐；差异套件把该套件标成 `compare_output: false`。

---

## 6. 能不能把应用指过来

| 你想做的事 | 现在 |
|------------|------|
| 用官方 `mysql` 客户端，在已支持的子集上做自动提交的 `INSERT` / `SELECT` / `UPDATE` / `DELETE` | 可以。782 步差异对比对齐，`appdb` 上的增删改查逐行对齐 |
| 进程被杀掉之后保留已提交的行 | 可以，使用默认 `--wal-sync always`。在 `appdb.users` 上测过 |
| 另一条连接看到已提交的行 | 可以 |
| 在默认库 `rusql` 上 `BEGIN` / `ROLLBACK` | `ROLLBACK` 之后未提交的行不在 |
| 在自己创建的库上 `BEGIN` 然后 `INSERT` 或 `UPDATE` | **不行。** errno 1146，`Unknown database` |
| 让迁移工具执行 `CREATE TABLE IF NOT EXISTS` | **不行**，表已经存在时会失败 |
| 让 ORM 读 `information_schema.TABLES` / `SCHEMATA` | **不行。** 过滤和列清单不可靠，非默认库可能不出现在 `TABLES` 里 |
| 加载插件、原生 UDF，或 `RANGE` 窗口 | **不行** |
| 把它当作 MySQL 8.0 来做转储、高可用或存放生产数据 | **不行** |

现在合适的用法：本地原型，停留在自动提交的增删改查和差异夹具里的语句上，并且能接受 `VERSION()` 显示 `8.0.33-rusql`。

现在不合适的用法：把框架指到 rusql 上，并期望它的迁移、目录查询和事务与 MySQL 8.0.46 一样。

---

## 7. 这个 SHA 上的项目状态

`5b6691a` 的 `main` 在 Phase Z **M201** 之前（含 M201）是 CI 绿色。M201 是原生 UDF `.so` 的安全跳过（errno 1064），不是加载器。未完成的产品队列只有 **M202–M210**（[#355](https://github.com/tanbamboo/rusql/issues/355)–[#363](https://github.com/tanbamboo/rusql/issues/363)）。公开宣称 MySQL 8.0 即插即用，要等 M209 和 M210。这次测试没有关闭它们。

现行对比 [rusql-vs-mysql.md](rusql-vs-mysql.md) 仍引用更早的语料规模（417 步 / 79 个套件）。实际跑过的夹具是 [mysql-diff.json](../../../crates/rusql-server/compat/mysql-diff.json)：132 个套件、780 个套件步骤，加上 2 条协议冒烟语句。

---

## 8. 复现

```bash
cargo build --release -p rusql-server
node scripts/mysql-diff.mjs          # 需要 Docker mysql:8.0；以 SKIP 退出码 0 不算通过
node scripts/mysql-gap-probe.mjs
node scripts/mysql-test-subset.mjs
```

日常会话（默认 WAL 同步，官方客户端）：

```bash
rusql-server --port 3312 --data-dir /tmp/rusql-user-session
mysql -h 127.0.0.1 -P 3312 -u root --ssl-mode=DISABLED
```

然后 `CREATE DATABASE appdb`，用 `-D appdb` 重新连接，执行第 4 节的语句。把 `BEGIN; INSERT` 和 `information_schema` 查询与另一端口上的 MySQL 8.0 对照。
