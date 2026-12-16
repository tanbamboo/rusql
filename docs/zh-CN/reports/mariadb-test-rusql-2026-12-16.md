# MariaDB mariadb-test 对照 rusql — 2026-12-16

**读者：** 想知道把 MariaDB 自己的测试客户端指到 rusql 时发生了什么，以及这套测试如何记录 MariaDB 与 MySQL 的行为差异。

**English:** [mariadb-test-rusql-2026-12-16.md](../../en/reports/mariadb-test-rusql-2026-12-16.md)

这次运行**没有**推进 MySQL 8.0 目标，也**没有**取代 `mysql-diff`。MariaDB 的 `.result` 是另一套预期：它们描述的是 MariaDB 10.11，不是 MySQL 8.0。即便服务器与 MySQL 8.0 一致，许多这类文件仍会失败。

**环境：** 2026-12-16 10:42（亚洲/上海）。rusql `rusql-server 0.1.0-rc3`（`4fa6579`）监听 `127.0.0.1:3326`，`--wal-sync none`，数据目录 `/tmp/rusql-mtr-data`，用户 `root`，无密码。客户端和套件来自 Ubuntu 包 `mariadb-test` 与 `mariadb-test-data` `1:10.11.14-0ubuntu0.24.04.1`。`mariadb-test` 自报 `Ver 3.5 Distrib 10.11.14-MariaDB`。套件目录 `/usr/share/mysql/mysql-test`。本机安装的 `mariadbd` 不是被测服务器。

## 两个程序分别做什么

`mariadb-test`（旧名 `mysqltest`）读取一个 `.test` 文件，把 SQL 和运行器命令发给一台服务器，再把记录与 `.result` 做 diff。不一致即失败。驱动脚本 `mariadb-test-run.pl`（`mtr`、`mysql-test-run.pl`）是另一个程序：它启动 `mariadbd`，应用 `suite.opt`、`*.opt`、`*.cnf` 和 combinations，并可以在用例之间重启服务器。

套件位于 `mysql-test/main` 和 `mysql-test/suite/<name>`。这个包的 main 套件有 1274 个 `.test` 文件。包含文件是 `*.inc`。Overlay 是引擎目录，用来替换套件中的文件。Combination 用多组 `my.cnf` 段把同一个用例再跑一遍（例如 `binlog-format=row|statement|mixed`）。

`--extern` 让驱动使用已经在跑的服务器。MariaDB 的 `mysql-test/README` 写明默认套件不能这样跑：大量用例要重启服务器、加载插件或再开连接。本报告跑的是点名的一小片，不是默认套件。

rusql 自己的抽取器仍在 [tests/mysql-test/SKIPS.md](../../../tests/mysql-test/SKIPS.md) 里跳过官方运行器。这一行仍然成立：这里试过该运行器，它没有变成门禁。

## 切片怎么跑

rusql 监听 3326。每条用例之前都删除并重建数据库 `test`，避免前一条留下的表影响后一条。

直接客户端，工作目录 `/usr/share/mysql/mysql-test`：

```bash
mariadb-test --no-defaults --host=127.0.0.1 --port=3326 --user=root --skip-ssl \
  --database=test \
  --test-file=main/<name>.test \
  --result-file=main/<name>.result \
  --logdir=/tmp/mtr-rusql/logs
```

驱动探测：

```bash
./mariadb-test-run --vardir=/tmp/mtr-vardir --tmpdir=/tmp/mtr-tmp \
  --extern host=127.0.0.1 --extern port=3326 --extern user=root \
  --skip-ssl --force --max-test-fail=0 main.alias
```

30 个名字都是有 `.result`、且没有 `.opt` 重启文件的 `main` 用例：`alias`、`select`、`comments`、`1st`、`adddate_454`、`almost_full`、`alter_table_lock`、`analyze_stmt`、`ansi`、`bigint`、`binary`、`bool`、`bulk_replace`、`case`、`cast`、`comment_column`、`comment_index`、`comment_table`、`compare`、`check_constraint`、`join`、`insert`、`update`、`delete`、`limit`、`union`、`view`、`order_by`、`group_by`、`having`。

## 汇总

| 结果 | 条数 | 含义 |
|------|-----:|------|
| 通过 | 0 | 记录与 MariaDB `.result` 一致 |
| 协议 | 11 | 客户端没有读完结果集，或查询字节不是 UTF-8 |
| SQL | 19 | rusql 在比较任何 `.result` 行之前就返回了 SQL 错误 |
| MariaDB 与 MySQL 的预期分歧 | 0 | 没有用例走到结果比较 |

驱动没有跑 `main.alias`。它在 “Checking supported features” 阶段执行 `/usr/bin/mariadb --silent -e "use mysql; SHOW VARIABLES"`。这是一个结果集。MariaDB 客户端报错 2000，驱动停止：

```text
mysql-test-run: *** ERROR: Could not connect to extern server using command:
'/usr/bin/mariadb --no-defaults --user=root --user=root --port=3326 --host=127.0.0.1 --silent -e "use mysql; SHOW VARIABLES"'
```

这是 harness 失败。下面的 30 条表来自 `mariadb-test` 本体：它能登录，然后停在第一个结果集，或停在更早的 SQL 错误上。

这次没有 `.result` 的 diff 片段。“第一处停止”是中止该用例的那条语句。

## 结果集为什么回不来

`mariadb-test` 10.11 握手的能力字是 `0x80bfa28d`。`CLIENT_DEPRECATE_EOF`（`0x01000000`）没有置位。命令行 `mariadb` 用的是 `0x00bfa285`，这一位同样是空的。两个客户端都仍期待经典文本协议：列数、列定义、一个 EOF、行、第二个 EOF。

rusql 的文本结果编码在 `crates/rusql-protocol/src/response.rs` 的 `text_resultset_typed`：写列数、列定义、行，然后一个结束包。客户端没有置 `CLIENT_DEPRECATE_EOF` 时，它也不插入元数据 EOF。官方 MySQL 8.0 客户端会置这一位，所以 `mysql-diff` 能读结果集。这个 MariaDB 客户端不置。

对 `main.1st` 里 `SHOW DATABASES` 的抓包是：列数、`Database` 列定义，接着就是行 `information_schema`，而这里本应是元数据 EOF。客户端报 `<Unknown> (2000): Unknown or undefined error code`。空结果更糟：`main.alter_table_lock` 走到空表上的 `SELECT * FROM t1` 后客户端一直等，因为它把最后的 EOF 当成元数据 EOF，然后继续等行。该用例在 8 秒后被杀掉。

`main.alias` 停在另一条协议限制上。`.test` 文件是 latin1。`geprüft` 里 `ü` 的字节是 `0xFC`，不是 UTF-8。rusql 以 errno 1064 `protocol parse error: Invalid MySQL packet` 拒绝这条 COM_QUERY。这条 INSERT 之前的 ASCII 语句，包括 `CREATE TABLE`，返回了 OK。

## 逐条结果

| 用例 | 类别 | 第一处停止 |
|------|------|------------|
| `main.alias` | 协议 | 第 56 行，含 latin1 `0xFC` 的 `INSERT`。Errno 1064，非法包 |
| `main.select` | SQL | 包含文件 `default_optimizer_switch.inc` 第 11 行，`SET optimizer_switch=...`。Errno 1193 |
| `main.comments` | 协议 | 第 5 行，`select 1+2/*hello*/+3`。客户端错误 2000 |
| `main.1st` | 协议 | 第 4 行，`show databases`。客户端错误 2000 |
| `main.adddate_454` | 协议 | 第 6 行，`select * from t1`。客户端错误 2000 |
| `main.almost_full` | SQL | 第 5 行，`call mtr.add_suppression(...)`。Errno 1105，过程不存在 |
| `main.alter_table_lock` | 协议 | 日志到达第 9 行，空表 `SELECT * FROM t1`。8 秒后客户端仍未返回 |
| `main.analyze_stmt` | SQL | 第 6 行，`set join_cache_level=2`。Errno 1193 |
| `main.ansi` | 协议 | 第 10 行，`select @@sql_mode`。客户端错误 2000 |
| `main.bigint` | SQL | 第 11 行，`select ... -2147483648 ...`。Errno 1105，不支持一元减 |
| `main.binary` | SQL | 第 9 行，`char(20) binary`。Errno 1064，解析器停在 `binary` |
| `main.bool` | 协议 | 第 9 行，`SELECT IF(NULL AND 1, ...)`。客户端错误 2000 |
| `main.bulk_replace` | SQL | 第 9 行，`replace into t1 values (1,1,1),(2,2,2),(3,1,3)`。键 `t1.b` 上 errno 1062 |
| `main.case` | SQL | 第 5 行，`CASE "b" when "a"`。Errno 1105，双引号字符串 |
| `main.cast` | SQL | 第 6 行，`SET timestamp=...`。Errno 1193 |
| `main.comment_column` | SQL | 第 4 行，`CREATE TABLE ... COMMENT`。Errno 1064，停在 `COMMENT` |
| `main.comment_index` | SQL | 第 4 行，`CREATE TABLE ... COMMENT`。Errno 1064，停在 `COMMENT` |
| `main.comment_table` | SQL | 第 2 行，`CREATE TABLE ... COMMENT`。Errno 1064，停在 `COMMENT` |
| `main.compare` | 协议 | 第 11 行，`explain select * from t1 ...`。客户端错误码 0 |
| `main.check_constraint` | 协议 | 第 7 行，`show create table t1`。客户端错误码 0。它前面的 `CREATE TABLE ... CHECK` 返回了 OK |
| `main.join` | SQL | 与 `main.select` 相同的 `optimizer_switch` 包含文件。Errno 1193 |
| `main.insert` | SQL | 第 11 行，`insert into t1 values (a+2)`。Errno 1105，值列表里的 `a+2` |
| `main.update` | SQL | 第 6 行，mysqltest 的 `if (`select version() like ...`)`。Errno 1105 |
| `main.delete` | SQL | 第 5 行，`call mtr.add_suppression(...)`。Errno 1105 |
| `main.limit` | SQL | 第 10 行，`insert into t1 () values ()`。Errno 1105，列数 2 对 0 |
| `main.union` | 协议 | 第 10 行，`select ... union distinct select ...`。客户端错误 2000。它前面的 INSERT 返回了 OK |
| `main.view` | SQL | 第 1 行，`SELECT COUNT(*) ... FROM INFORMATION_SCHEMA.PLUGINS`。Errno 1146 |
| `main.order_by` | SQL | 第 6 行，`call mtr.add_suppression(...)`。Errno 1105 |
| `main.group_by` | SQL | 第 10 行，`GROUP BY SUM(1)`。rusql errno 1105；用例预期 errno 1111 |
| `main.having` | 协议 | 第 5 行，`select count(a) ... having b > 0`。客户端错误 2000 |

## 为什么 30 条里 0 条通过

`mariadb-test` 只有在整份记录与 `.result` 一致时才算通过。每条用例都停在第一处问题上，所以没有任何记录被比较。MySQL、MariaDB 和 rusql 在日常 SQL 上仍然可以一致。这次运行没有检查这一点。

### 11 条用例的结果，客户端读不出来

这就是上面的协议行。`mariadb-test` 10.11 不置 `CLIENT_DEPRECATE_EOF`，仍然期待列定义和行之间有一个元数据 EOF。`crates/rusql-protocol/src/response.rs` 里的 `text_resultset_typed` 不发送这个 EOF。官方 MySQL 8.0 客户端会置这一位，所以同一构建上的基础清单能读结果集（相对 MySQL 8.0.46 为 94 一致、4 差异、0 缺口）。这个 MariaDB 客户端不能。

非空结果变成客户端错误 2000。空结果会一直等：`main.alter_table_lock` 在空表 `SELECT * FROM t1` 上 8 秒后仍在运行。这个结果之前的语句已经成功：

- `main.union` 里的 `CREATE TABLE` 和 INSERT 返回了 OK。失败的是后面的 `UNION` select。
- `main.check_constraint` 里的 `CREATE TABLE ... CHECK` 返回了 OK。失败的是 `SHOW CREATE TABLE`。
- `main.comments` 死在 `select 1+2/*hello*/+3`，还没到任何 `/*!50700*/` 或 `/*M!*/` 行。
- `main.1st`、`adddate_454`、`ansi`、`bool`、`compare` 和 `having` 死在第一条 `SHOW`、`SELECT` 或 `EXPLAIN`。

`main.alias` 是同一类，原因不同。文件是 latin1。`geprüft` 里的 `ü` 是字节 `0xFC`。rusql 要求 UTF-8，于是以 errno 1064 `Invalid MySQL packet` 拒绝这条 COM_QUERY。MySQL 和 MariaDB 接受连接字符集。这条 INSERT 前面的 `CREATE TABLE` 返回了 OK。

这 11 条没有说明 `SELECT`、`SHOW` 或 `UNION` 的行是错的。它们说明这个客户端读不了这些行。

### 19 条用例死在第一条被拒绝的语句上

其中几条是 MariaDB 的测试辅助语句，不是人对着 MySQL 或 MariaDB 会输入的语句：

- `almost_full`、`delete`、`order_by` 里的 `call mtr.add_suppression(...)`。Errno 1105。这个过程只存在于 `mtr` 里。
- `select` 和 `join` 里来自 `include/default_optimizer_switch.inc` 的 `SET optimizer_switch=...`。Errno 1193。真正的 `SELECT` 和 `JOIN` 正文没有跑到。
- `analyze_stmt` 里的 `SET join_cache_level=2`。Errno 1193。这个变量是 MariaDB 的，不是 MySQL 8.0 的基础功能。
- `view` 第 1 行的 `INFORMATION_SCHEMA.PLUGINS`。Errno 1146。这是用例自己的插件检查。
- `update` 里的 `if (select version() like ...)`。这是 mysqltest 的条件。rusql 把它当成 SQL，并以 errno 1105 拒绝 `LIKE`。

其余停止点是 rusql 的真实缺口，比“基础功能不能用”窄：

- `binary` 和三个 `comment_*` 里，`char(20) binary` 和列上的 `COMMENT` 是解析拒绝（errno 1064）。
- `bigint` 里 `select ... -2147483648` 在一元减上失败（errno 1105）。
- `case` 里 `CASE "b"` 失败，因为执行器不接受双引号字符串（errno 1105）。
- `bulk_replace` 里 `REPLACE` 撞上重复键（errno 1062），没有替换那一行。
- `insert` 和 `limit` 里 `INSERT ... VALUES (a+2)` 与 `INSERT () VALUES ()` 失败（errno 1105）。
- `cast` 里 `SET timestamp=...` 是未知变量（errno 1193）。
- `GROUP BY SUM(1)` 在 MySQL 和 MariaDB 上同样非法。rusql 也拒绝它，但 errno 是 1105 而不是 1111（`group_by`）。两边都失败。用例仍算失败，因为 errno 文本不一致。

### 这个 0 表示什么

- 它表示这个客户端和这个运行器没能跑完一条用例。
- 它不表示 `CREATE`、`INSERT`、`SELECT 1` 或简单过滤被比较后发现不一致。失败用例里已有若干这类语句返回了 OK。
- 它不否定 MySQL 8.0 清单。那份清单用的是官方 MySQL 客户端，该客户端会置 `CLIENT_DEPRECATE_EOF`。
- 以后的运行要测量基础功能是否一致，rusql 得先给未置 `CLIENT_DEPRECATE_EOF` 的客户端发送经典元数据 EOF，并且切片要跳过 `mtr.*` 辅助过程和只属于 MariaDB 的准备变量。

## MariaDB 如何记录与 MySQL 的差异

MariaDB 把自己的预期记录写在 `.result` 里。套件里没有第二份“这是 MySQL 会打印的内容”的文件。10.11.14 这棵树用四个地方记录 MariaDB 与 MySQL 的差异。这次 rusql 运行没有走到结果比较，所以 30 条失败都不是这类差异。下面描述的是套件文件本身在做什么。

### 1. 可执行注释

`main/comments.test` 和 `main/comments.result` 是可移植 SQL 的机制。同一段脚本在两台服务器上都能用，因为决定哪段注释体执行的是服务器，不是第二份结果文件。

安装包里 MariaDB 10.11.14 的 `comments.result`：

- `SELECT 1 /*!50699 +1*/` 打印 `2`。注释会执行。
- `SELECT 1 /*!50700 +1*/`、`/*!50999*/`、`/*!99999*/` 和 `/*!110000*/` 打印 `1`。MariaDB 忽略版本号落在 10.x 尚未实现范围内的 MySQL 风格注释（MDEV-5009）。结果文件自己的标题是 “MySQL versions >= 5.7.x and < 10.0.0 are ignored”。
- `SELECT 1 /*M!50700 +1*/` 打印 `2`。`/*M!###### */` 在 MariaDB 上会执行，即便同一个版本号写在 `/*!###### */` 里会被忽略。
- `SELECT 1 /*M!110000 +1*/` 打印 `1`。10.11 的版本号低于 `110000`，这段注释保持隐藏。

rusql 上的 `main.comments` 停在第 5 行 `select 1+2/*hello*/+3`，客户端错误 2000。`/*!50700*/` 和 `/*M!*/` 那些行没有发出去，因此没有测量 rusql 对它们的处理。

这个包之后的 MariaDB 开发版本增加了反向注释 `/*!!version */` 和 `/*M!!version */`（MDEV-7381）：仅当服务器比该版本更旧时才执行注释体。10.11.14 的 `comments.test` 没有这些语句。它们不属于这次运行。

### 2. 模式

`SQL_MODE` 用来让 MariaDB 模拟其他 SQL 方言。`main/sql_mode.test` 依次设置 `""`、`ansi_quotes`、`mysql323`、`mysql40` 以及 `postgresql,oracle,mssql,db2,maxdb`，再检查 `SHOW CREATE TABLE`。`OLD_MODE` 是另一个变量，用于升级期间恢复较旧的 MariaDB 或 MySQL 行为。这棵树里的一个 spider 用例会设置 `@@global.old_mode`。这两个变量都不会去跑 MySQL 8.0 的测试语料，也不会去选一份 MySQL `.result`。

`main.ansi` 死在 `select @@sql_mode`，客户端错误 2000。这是上面的结果集问题，不是测到的 `sql_mode` 取值差异。

### 3. `.rdiff` 记录的是 MariaDB 自己的变体

这个包有 315 个 `.rdiff` 文件。`lib/mtr_cases.pm` 按优先顺序选预期文件：组合标签越多越优先，overlay 目录先于基础套件，同一特异度下 `.result` 先于 `.rdiff`。若选中的是 `.rdiff`，`mariadb-test-run.pl` 用 `patch` 打到下一份 `.result` 上，再把客户端记录与生成的 `.result~` 比较。

`main/innodb_ext_key,off.rdiff` 是典型文件。它为同一条 MariaDB 用例的 `off` 组合改 `key_len` 和 `Handler_read_next`。它不表示“MySQL 打印了别的内容”。

`--extern` 探测在检查服务器特性时就中止了，还没有跑任何用例，所以这次没有应用任何 `.rdiff`。

### 4. 跳过文件和改写输出

`main/disabled.def` 列出驱动不该跑的用例，注释写在 `:` 后面。这个包里的例子：`tablespace`（“disabled in MariaDB”）、`events_time_zone`（依赖时间）、`max_statement_time`（依赖时间）。`include/have_*.inc` 在缺少引擎或 debug 构建时跳过用例。不确定的单元格在 `.test` 里用 `--replace_column` 和 `--replace_regex` 改写。

这次切片的驱动没有加载 `disabled.def`，因为它更早中止了。若干直接用例仍然碰到只在 `mtr` 下存在的辅助 SQL：`call mtr.add_suppression`（`almost_full`、`delete`、`order_by` 的 errno 1105）和 `INFORMATION_SCHEMA.PLUGINS`（`view` 的 errno 1146）。这些是 rusql 相对 MariaDB 测试库的 SQL 缺口，已经记在上面的表里。

## 这次没有说明的事

- 没有说明 rusql 对普通 `SELECT` 文本是失败还是通过了 MariaDB 的黄金输出。客户端读不了结果集，diff 没有发生。
- 没有说明 MySQL 8.0 兼容性。即便用上了预期文件，那份预期也是 MariaDB 10.11。
- 没有取代 [mysql-diff](../../../scripts/mysql-diff.mjs)，也没有取代 [fundamental-protocol-suite-2026-12-16-rc3.md](fundamental-protocol-suite-2026-12-16-rc3.md) 里的基础清单。
