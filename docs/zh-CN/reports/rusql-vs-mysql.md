# rusql 与 MySQL 8.0 — 兼容性测试报告

**截止日期：** 2026-12-14（`main` 至 M201；阶段 S–Y 与阶段 Z 的 M196–M201 已在 `main`；M202–M210 仍开放；不是即插即用）  
**读者：** 想知道「能不能把 rusql 当 MySQL 用」的用户  
**English:** [rusql-vs-mysql.md](../../en/reports/rusql-vs-mysql.md)

这是当前用户向对比。历史快照：[2026-06](../../en/reports/database-compat-report-2026-06-30.md)、[2026-07](../../en/reports/functional-test-report-2026-07-03.md)、[2026-08 性能](performance-benchmark-2026-08-11.md)、[2026-12 协议实测](end-user-protocol-test-2026-12-15.md)、[2026-12 基础清单](fundamental-protocol-suite-2026-12-15.md)。

---

## 1. 结论：能不能上生产？

**不能把 rusql 当作 MySQL 8.0 的即插即用替代。**

rusql 使用 MySQL 线协议，并且在当前差异测试套件里，每条可移植语句都与 Docker MySQL 8.0 对齐。这是真实进展。它仍是**不断扩展的子集**，不是完整引擎：许多日常语句会报错，部分 `SHOW` 目录是桩数据，单列主键上的 `SELECT … FOR UPDATE` 持有排他行锁（冲突 DML 会等待或返回 errno 1205；`FOR SHARE` / `NOWAIT` / `SKIP LOCKED` 仍只接受语法），复制可以在 `CHANGE MASTER` / `START SLAVE` 之后做一次性 dump 应用，外加手动提升（`SET GLOBAL read_only=OFF`），不是自动故障转移。

| 问题 | 答案 |
|------|------|
| 官方 `mysql` CLI 能否连接并做 CRUD？ | **能**，限于已支持子集 |
| JDBC / 常见连接器能否握手？ | **多数可以**（有会话 `@@` 桩值） |
| 现成生产库 + ORM 能否原样迁移？ | **不能** — 缺完整 JSONPath / `JSON_TABLE` 等 |
| 能否用 GTID 故障转移 / 当 InnoDB 从库？ | **仅手动子集。** `CHANGE MASTER TO` / `START SLAVE` 会连接、dump，并把行事件应用到已存在的表（M179）。先在旧主库 `SET GLOBAL super_read_only=ON`，再在副本数据目录 `SET GLOBAL read_only=OFF`。rusql 不会隔离另一节点，不会自动提升，也不是 InnoDB Cluster 或 GTID 自动定位（M176）。 |
| 能否按 MySQL 语义存放不能丢的生产数据？ | **不能** |

### 生产就绪记分卡

| 领域 | 相对 MySQL 8.0 | 能否用于生产 |
|------|----------------|--------------|
| 线握手 + `COM_QUERY` | 官方客户端可用 | 可用于实验 |
| 核心 DML（`INSERT`/`SELECT`/`UPDATE`/`DELETE`） | 已测步骤对齐 | 简单应用可以 |
| 事务 + WAL 重启 | `BEGIN`/`COMMIT`/`ROLLBACK`；`SAVEPOINT`（M126）；快照隔离 | 子集内可持久化；**不是** InnoDB 锁 |
| 模式（`CREATE`/`ALTER`/`INDEX`/`FK`） | 常见模式可用；`TRUNCATE TABLE`（M110）；`REPLACE INTO`（M111）；`INSERT IGNORE`（M112） | 仅开发 / 子集 |
| 查询 SQL（JOIN、`GROUP BY`、子查询、`UNION`、CTE） | 核心形式通过 `mysql-diff` | 只用这些形式可以 |
| 客户端 `SHOW` / `@@` / `information_schema` | 许多目录是**桩** | 连接器能连；运维看板会不准 |
| 权限 | `GRANT`/`REVOKE` + `CREATE USER` MVP | 不是加固安全模型 |
| 复制 | `CHANGE MASTER` / `START SLAVE` 一次性应用（M179）；行事件 v2 部分镜像 `binlog_row_image` FULL/MINIMAL/NOBLOB（M180）；手动 `read_only` 提升（M177） | **不是高可用** |
| SQL 函数 | 内置集合在增长 | `GET_LOCK`/`RELEASE_LOCK`（M118，超时 0 非阻塞）；`UUID()` 为 RFC 4122 v4（不是 MySQL v1）；`JSON_EXTRACT`（`$.key`，M115）以及 `JSON_UNQUOTE` / `->` / `->>`（M133）和 `JSON_OBJECT` / `JSON_ARRAY` / `JSON_SET`（M134）；`SUBSTRING`/`ROUND`/`DATE_ADD` 可用（M113）；`TABLE_CONSTRAINTS`（M119）；`PROCESSLIST`（M120）；`PARAMETERS`（M121） |
| 官方 `mysql-test`（数千个 `.test`） | 仅 **100** 条可移植用例 | 不能当作完整度证明 |

**今天适合：** 本地原型、教学、连接器冒烟、给 rusql 贡献代码。  
**今天不适合：** 生产替换 MySQL、任意 mysqldump 恢复、不改 SQL 就跑 WordPress/Rails/Django。

路线图对*客户端可见*表面的定性估计约 **45–70%**（不是版本号）。见 [mysql-full-parity-roadmap.md](../specs/mysql-full-parity-roadmap.md)。

---

## 2. 怎么和 MySQL 对比测试

rusql **没有**宣称通过 Oracle 完整 `mysql-test`。实际语料如下。

| 套件 | 对比什么 | 规模（2026-09-20） | 门禁 |
|------|----------|-------------------|------|
| **`mysql-diff`** | 同一 SQL 在 rusql **和** Docker MySQL 8.0 上跑（官方 `mysql` CLI） | **417 步**，79 套件 + 2 条协议冒烟 | **CI** — 最近一次 **417/417** |
| **`mysql-gap-probe`** | 精选「还缺什么」语句对 rusql（可选 MySQL） | **29 条探测** + 15 条 setup | 仅清单（始终 exit 0） |
| **`mysql-test-subset`** | Oracle mysql-test 的可移植切片，rusql 内部线客户端 | **100 用例**，158 条 SQL | **CI** — 100/100 |
| **`basic.json` 固件** | rusql 线协议 CREATE/INSERT/SELECT/INDEX/WHERE | **18 套件**，101 步 | `cargo test -p rusql-server compat` |
| **`cargo test`** | 单元 + 集成（仅 rusql） | 工作区测试 | **CI** |
| **`sysbench-rusql.mjs`** | 相对 MySQL 的 QPS（`oltp_point_select`） | 少量语句形状、大量迭代 | 手动 / `workflow_dispatch` |
| **`bench-rusql-vs-mysql.mjs`** | 7 个微负载的延迟/QPS | 不是 SQL 覆盖率 | 手动 |

四个 JSON 语料的**不重复 SQL 文本**见 `mysql-diff.json`（已加入 M112、M113、M115、M116、M117、M118、M119、M120、M121、M122、M123、M124、M125、M126、M127、M128、M129、M130、M131 与 M132 套件）。这是语句清单，不是「N 个 MySQL 功能」。

Oracle **mysql-test** 仍有**数千**个 `.test` 文件；几乎全部跳过（[SKIPS.md](../../../tests/mysql-test/SKIPS.md)）。

415 条套件 `mysql-diff` 中有 **101** 条两边都会执行，但不比对行文本（`compare_output: false`）——通常是允许不同的 `SHOW` / 版本 / 元数据 / `UUID()` / processlist id。

### 如何复现

```bash
cargo test -- --skip release_binary
node scripts/mysql-test-subset.mjs
node scripts/mysql-diff.mjs          # 需要 Docker MySQL 8.0
node scripts/mysql-gap-probe.mjs     # 清单；不是通过/失败门禁
```

---

## 3. 进展（相对 MySQL）

| 日期 | 相对 Docker MySQL 8.0 的 `mysql-diff` | 对用户意味着什么 |
|------|--------------------------------------|------------------|
| 2026-06-30 | **7/13** 步对齐（54%） | 官方 CLI：UPDATE/DELETE 报错，跨连接看不到行 |
| 2026-07-03 | 仍是 7/13；协议缺口（#73、#77） | 内部线测试通过；**外部 MySQL 客户端不行** |
| 2026-08-11 | **15/15**；CLI 冒烟 11/11 | 官方客户端在**很小**子集上可用；表面约 15–20% |
| **2026-09-20** | **297/297** 已对比 | 官方客户端在**扩大后的**可移植套件上对齐 MySQL；探测里仍有 26 条 rusql 缺口 |
| **2026-09-20（M110）** | **313/313** 已对比 | 可移植套件加入 `TRUNCATE TABLE`（堆删除全部行 + 重置 `AUTO_INCREMENT`） |
| **2026-09-20（M111）** | **322/322** 已对比 | 可移植套件加入 `REPLACE INTO`（主键先删后插；SELECT 对比 `1,20`） |
| **2026-09-20（M112）** | **327/327** 已对比 | 可移植套件加入 `INSERT IGNORE`（跳过主键冲突；SELECT 对比 `1,10` 与 `2,20`） |
| **2026-09-20（M113）** | 可移植套件 + 函数 | 加入 `SUBSTRING`/`SUBSTR`、`ROUND`、`DATE_ADD` |
| **2026-09-20（Phase Q 退出）** | 缺口探测剩余 **19/29** | M62–M113 完成；官方 MySQL CLI 会话自省无 `unsupported function` |
| **2026-09-20（M114）** | 可移植套件 + 字符集 DDL | 加入 `CREATE DATABASE … CHARACTER SET` / `COLLATE` |
| **2026-09-20（M115）** | **340/340** 已对比 | `JSON_EXTRACT('{"a":1}', '$.a')` 返回不带引号 `1`；mysql-diff 套件 `json_extract` |
| **2026-09-20（M116）** | **341/341** 已对比 | `SELECT UUID()` 已接受（RFC 4122 v4 十六进制形式；相对 MySQL v1 使用 `compare_output: false`） |
| **2026-09-21（M117）** | `last_insert_id` 套件 | `LAST_INSERT_ID(expr)` 赋值已对比（`LAST_INSERT_ID(5)` 随后 `LAST_INSERT_ID()`） |
| **2026-09-21（M118）** | **354/354** 已对比 | `GET_LOCK`/`RELEASE_LOCK`；mysql-diff 套件 `get_lock`（GET 再 RELEASE；NULL/空名称 errno 3057） |
| **2026-09-29（M119）** | **365/365** 已对比 | `information_schema.TABLE_CONSTRAINTS` PK/UNIQUE/FK 目录行；mysql-diff 套件 `table_constraints` |
| **2026-09-29（M120）** | **368/368** 已对比 | `information_schema.PROCESSLIST` 实时会话行；mysql-diff 套件 `information_schema_processlist`（`compare_output: false`） |
| **2026-09-30（M121）** | **374/374** 已对比 | `information_schema.PARAMETERS` 目录视图（M132 前为空）；mysql-diff 套件 `information_schema_parameters`（`compare_output: false`） |
| **2026-09-30（M122）** | **376/376** 已对比 | `SHOW BINARY LOGS` / `SHOW MASTER LOGS`；mysql-diff 套件 `show_binary_logs`（`compare_output: false`） |
| **2026-09-30（M123）** | **377/377** 已对比 | `SHOW BINLOG EVENTS LIMIT 1`；mysql-diff 套件 `show_binlog_events`（`compare_output: false`） |
| **2026-10-08（M124）** | **382/382** 已对比 | `CREATE OR REPLACE VIEW` 创建/替换 + SELECT；mysql-diff 套件 `create_or_replace_view`（`SHOW CREATE VIEW` `compare_output: false`） |
| **2026-10-08（M125）** | **384/384** 已对比 | 文本 `PREPARE` / `EXECUTE` / `DEALLOCATE PREPARE`；mysql-diff 套件 `prepare_execute_text`（同一 CLI 连接批处理） |
| **2026-10-09（M126）** | **387/387** 已对比 | `SAVEPOINT` / `ROLLBACK TO` / `RELEASE SAVEPOINT`；mysql-diff 套件 `savepoint`（同一 CLI 连接批处理） |
| **2026-10-09（M127）** | **388/388** 已对比 | `WITH RECURSIVE` 计数 `UNION ALL`；mysql-diff 套件 `with_recursive` |
| **2026-10-09（M128）** | **391/391** 已对比 | `INTERSECT` 去重；mysql-diff 套件 `intersect` |
| **2026-10-10（M129）** | **403/403** 已对比 | 窗口 `ROWS BETWEEN` 排名函数；mysql-diff 套件 `window_frame_rows` |
| **2026-10-10（M130）** | **410/410** 已对比 | `CREATE EVENT … DISABLE ON SLAVE`；mysql-diff 套件 `event_disable_on_slave` |
| **2026-10-10（M131）** | **412/412** 已对比 | `SHOW ENGINE INNODB STATUS` 桩；mysql-diff 套件 `show_engine_innodb_status`（`compare_output: false`） |
| **2026-10-10（M132）** | **417/417** 已对比 | 存储过程 `IN` 参数；mysql-diff 套件 `procedure_in_param`（CLI 单语句 `CREATE`，无需 `DELIMITER`） |
| **2026-10-11（M133）** | **426/426** 已对比 | `JSON_UNQUOTE` / `->` / `->>`；mysql-diff 套件 `json_unquote` |
| **2026-10-11（M134）** | **432/432** 已对比 | `JSON_OBJECT` / `JSON_ARRAY` / `JSON_SET`；mysql-diff 套件 `json_object` |
| **2026-10-12（M135）** | **440/440** 已对比 | `LAG` / `LEAD` / `SUM() OVER`；mysql-diff 套件 `lag_lead_sum_over` |
| **2026-10-12（M136）** | **444/444** 已对比 | `EXCEPT` / `EXCEPT ALL`；mysql-diff 套件 `except` |

从 13 步到 297 步，是**更大子集上的更多测试**加上真实的协议/SQL 工作，不是 MySQL 变小了。

---

## 4. 已可用（在已测子集上对齐 MySQL）

**可用**表示：rusql 接受该语句，且 `mysql-diff`（或等价线测试）对可移植用例期望与 MySQL 相近的结果。

### 协议与客户端

| 能力 | rusql | MySQL 8.0 | 证据 |
|------|-------|-----------|------|
| TCP 握手，`SELECT 1` | 可用 | 可用 | `mysql-diff` 协议冒烟 |
| 官方 `mysql` CLI | 可用 | 可用 | `mysql-diff` 两边用同一 CLI |
| `caching_sha2_password` / `mysql_native_password` | 可用（MVP） | 完整插件集 | 线协议 + 认证测试 |
| `COM_QUERY`，`USE` / `COM_INIT_DB` | 可用 | 可用 | CI |
| 二进制预处理（`COM_STMT_*`） | 可用（MVP） | 完整 | rusql 线测试 |
| 文本 `PREPARE` / `EXECUTE` / `DEALLOCATE PREPARE` | 可用（M125） | 完整（`USING` / `FROM @var`） | mysql-diff 套件 `prepare_execute_text`；未知名 errno 1243 |
| `COM_CHANGE_USER` / `COM_RESET_CONNECTION` | 可用 | 可用 | M51 |
| `SHOW PROCESSLIST` | 可用（连接登记） | 完整 processlist | M53；`information_schema.PROCESSLIST` 为 M120 |

### DDL 与 DML

| 能力 | rusql | MySQL 8.0 |
|------|-------|-----------|
| `CREATE`/`DROP DATABASE`，`USE` | 可用 | 可用 |
| `CREATE`/`DROP TABLE`，`CREATE INDEX` | 可用 | 可用 |
| `PRIMARY KEY`，`NOT NULL`，`UNIQUE` | 可用 | 可用 |
| `AUTO_INCREMENT` + 无参 `LAST_INSERT_ID()` | 可用 | 可用 |
| `ALTER TABLE` ADD/DROP/MODIFY/RENAME COLUMN，`RENAME TABLE` | 可用 | 更广的 ALTER |
| `FOREIGN KEY` + DML 上 RESTRICT | 可用 | 完整参照动作 |
| `INSERT` / `SELECT` / `UPDATE` / `DELETE` | 可用 | 可用 |
| `TRUNCATE TABLE` | 可用（堆删除全部行 + 重置 AI；不触发 DELETE 触发器） | DDL 截断 / 表空间复用 |
| `REPLACE INTO` | 可用（单列主键先删后插；`affected_rows` 为 1 或 2） | 另有非主键 UNIQUE / 多表 REPLACE |
| `INSERT IGNORE` | 可用（主键冲突跳过；`affected_rows` 为实际插入行数） | 另有非主键 UNIQUE / sql_mode 截断 IGNORE |
| `INSERT … SELECT`，`ON DUPLICATE KEY UPDATE` | 可用（主键 upsert） | 可用 |
| `CREATE TEMPORARY TABLE` | 可用 | 可用 |
| 类型：`INT`、`VARCHAR`、`DECIMAL`、`DATETIME`、`TEXT`、`BLOB`、`JSON`（存储） | 可用 | 完整类型系统 |

### 查询 SQL

| 能力 | rusql | MySQL 8.0 |
|------|-------|-----------|
| 投影、别名、`DISTINCT`、`ORDER BY`、`LIMIT`/`OFFSET` | 可用 | 可用 |
| `WHERE`：比较、`AND`/`OR`/`NOT`、`LIKE`、`BETWEEN`、`IN`、`IS NULL` | 可用 | 可用 |
| `INNER JOIN`，`LEFT`/`RIGHT OUTER JOIN` | 可用 | 可用 |
| `GROUP BY` / `HAVING` + `COUNT`/`SUM`/`MIN`/`MAX`/`AVG` | 可用 | 可用 |
| 子查询：`IN (SELECT)`、`EXISTS`、标量、派生表 | 可用 | 更广 |
| `UNION` / `UNION ALL` / `INTERSECT` / `EXCEPT` / `EXCEPT ALL` | 可用 | 还有 `INTERSECT ALL` / `MINUS` |
| `WITH` CTE（含递归计数 `UNION ALL`） | 可用 | 还有 `SEARCH` / `CYCLE` |
| 窗口：`ROW_NUMBER`/`RANK`/`DENSE_RANK` + `PARTITION BY`/`ORDER BY` + `ROWS BETWEEN` + `LAG`/`LEAD`/`SUM() OVER` | 可用 | `RANGE` / 命名窗口 / `NTH_VALUE` / `CUME_DIST` |
| `CASE` / `IF(cond, then, else)` | 可用 | 可用 |
| 视图（`CREATE VIEW` / `CREATE OR REPLACE VIEW` + `SELECT`） | 可用 | 还有 ALGORITHM / DEFINER / SQL SECURITY |

### 会话、表达式、目录（已通过 `mysql-diff`）

| 能力 | 说明 |
|------|------|
| `DATABASE()`/`SCHEMA()`，`USER()`/`CURRENT_USER()`，`VERSION()` | 会话信息 |
| `CONNECTION_ID()`，`ROW_COUNT()`，`FOUND_ROWS()` / `SQL_CALC_FOUND_ROWS` | 已测用例对齐 |
| 算术、`CONCAT`、`COALESCE`/`IFNULL`/`NULLIF`、`CAST`、`NOW`/`CURDATE`、`LENGTH`/`LOWER`/`UPPER`、`SUBSTRING`/`SUBSTR`、`ROUND`、`DATE_ADD`、`UUID()` | 内置函数包（`UUID()` 为 RFC 4122 v4，不是 MySQL v1） |
| `utf8mb4_unicode_ci` / `utf8mb4_0900_ai_ci` 比较/排序（样本语料） | 不是全部校对规则 |
| `EXPLAIN` + 代价规划器索引/范围路径 | 形状，不是 InnoDB EXPLAIN |
| 事务 `BEGIN`/`COMMIT`/`ROLLBACK`；WAL 重启后仍在 | 快照隔离（MVCC） |
| `CREATE PROCEDURE`/`FUNCTION`/`TRIGGER`/`EVENT`（MVP）+ `CALL` | 过程持久化 `IN` 参数（M132）；`OUT`/`INOUT` 见「部分实现」 |
| 事件调度 `AT` / `EVERY` / `STARTS`/`ENDS` / `DEFINER` / `ON COMPLETION` | 在下一次 `COM_QUERY` 上执行，不是定时线程 |

覆盖以上内容的 `mysql-diff` 套件包括 `portable_dml`、`extended_where`、`outer_join`、`group_by_aggregate`、`subquery_*`、`union_queries`、`with_cte`、`with_recursive`、`window_functions`、`window_frame_rows`、`lag_lead_sum_over`、`insert_select`、`on_duplicate_key_update`、`replace_into`、`insert_ignore`、`substring_round_date_add`、`json_extract`、`json_unquote`、`uuid`、`foreign_key_restrict`、`alter_table_extended`、`auto_increment`、`last_insert_id`、`session_info`、`case_if`、事件调度套件、`table_constraints`、`procedure_in_param` 等，完整列表见 `crates/rusql-server/compat/mysql-diff.json`。

---

## 5. 部分实现：能执行，但不是 MySQL 等价

这些语句常常**成功**，以便客户端和 ORM 能连上。不要当成 InnoDB。

| 功能 | rusql 做什么 | MySQL 8.0 做什么 |
|------|--------------|------------------|
| `SHOW VARIABLES` / `@@` 桩 | 小型文档化目录；`SET SESSION` 仅内存 | 数百个实时变量 |
| `SET GLOBAL` | 拒绝（errno 1229） | 服务器范围 |
| `SET TRANSACTION ISOLATION LEVEL` | 只覆盖 `@@transaction_isolation` | 改变引擎隔离级别 |
| 引擎隔离 | 快照（MVCC） | InnoDB REPEATABLE READ + next-key 锁 |
| `SELECT … FOR UPDATE`（单列主键） | **部分（M157）** — 排他行锁；冲突 DML 等待或 errno 1205 | 完整 InnoDB 锁 |
| `FOR SHARE` / `SKIP LOCKED` / `NOWAIT` | 仅语法；无共享锁 / 跳过 / 不等待的对等行为 | 行锁 |
| `SHOW STATUS` / `SHOW TABLE STATUS` / `SHOW ENGINES` | M190：`Questions`、`Uptime`、`Threads_connected` 为实时值；其余状态名和引擎单元格仍是桩 | 实时引擎统计 |
| `SHOW ENGINE INNODB STATUS` | M193 rusql 事务与行锁/间隙锁快照；头部 `INNODB MONITOR OUTPUT`；未知引擎 errno 1286；无缓冲池 | 实时 InnoDB monitor 转储 |
| `SHOW WARNINGS` / `SHOW ERRORS` | 空列表（除非填入） | 实时诊断 |
| `SHOW CREATE DATABASE` | 按库真实字符集（utf8mb4 排序规则） | 每库真实字符集 |
| `SHOW CREATE PROCEDURE`/`FUNCTION` | 重建函数体；过程持久化 `IN` 列表（M132）；函数仍为空参数 | 真实参数以及 DEFINER、sql_mode、`OUT`/`INOUT` |
| `SHOW TRIGGERS` 的 Definer / 时间戳 | 桩（`root@%`、空日期） | 实时 |
| `SHOW CREATE USER` | 插件名，**无密码哈希** | 完整 `CREATE USER` 转储 |
| `GRANT`/`REVOKE` | MVP 权限检查 | 完整权限表 |
| 存储过程 / 函数 | `BEGIN…END` MVP；`IN` 参数（M132）；无 `OUT`/`INOUT`/`SIGNAL` | 完整存储程序 |
| 触发器 | BEFORE INSERT；AFTER UPDATE/DELETE | 全部时机及更多 |
| 事件 | 目录 + COM_QUERY 调度；已持久化 COMMENT；`information_schema.EVENTS` | 定时线程 |
| `information_schema` | 虚拟子集（`TABLES`、`COLUMNS`、`SCHEMATA`、`STATISTICS`、`ROUTINES`、`TRIGGERS`、`EVENTS`、`TABLE_CONSTRAINTS`、`PROCESSLIST`、`PARAMETERS` 等） | 完整目录 |
| Binlog / 从库 | COMMIT 上行事件 v2（`binlog_row_image` FULL/MINIMAL/NOBLOB，M180）；`COM_BINLOG_DUMP` follow；`CHANGE MASTER` / `START SLAVE` 一次性应用（M179）；手动提升（M177）；半同步以 errno 1524 拒绝，持久性仍是异步 WAL（M178）；已执行 GTID 仍属 M176 | 生产复制、半同步 ACK 等待、自动 GTID 故障转移 |
| 握手 `VERSION()` | `8.0.33-rusql` | Oracle 版本串 |
| JSON 类型 | 可存储；**`JSON_EXTRACT($.key)`（M115）以及 `JSON_UNQUOTE` / `->` / `->>`（M133）和 `JSON_OBJECT` / `JSON_ARRAY` / `JSON_SET`（M134）** | 完整 JSON 函数 |
| 事件间隔 `MONTH`/`YEAR` | 按 30/365 天近似 | 日历月/年 |

---

## 6. 不可用（相对 MySQL 失败或未实现）

来自 **2026-09-20（M113 之后）缺口探测**：29 条探测，**19 条 rusql 缺口**，9 条成功（含 M108–M113 以及 `CREATE TEMPORARY TABLE`、`UNIQUE`），1 条两边失败（`CREATE PROCEDURE … IN`，因 `DELIMITER` / 方言）。Phase Q 会话自省退出标准已满足（官方 `mysql:8.0` CLI：`DATABASE`/`USER`/`VERSION`/`CONNECTION_ID`/`@@`/`SHOW VARIABLES`/`SET NAMES` 无 `unsupported function`）。`information_schema.EVENTS` 可查询（不是 errno 1146），空目录时批量表头相对 MySQL 可能 `shape_mismatch`。

### 已立案的 Phase Q Issue（已完成）

| SQL / 功能 | rusql | MySQL 8.0 | Issue |
|------------|-------|-----------|-------|
| `CREATE EVENT … COMMENT '…'` | 完成（M108） | 持久化注释 | [M108 #250](https://github.com/tanbamboo/rusql/issues/250) |
| `information_schema.EVENTS` | 完成（M109） | 目录视图 | [M109 #251](https://github.com/tanbamboo/rusql/issues/251) |
| `TRUNCATE TABLE` | 完成（M110） | 堆删除全部行 + 重置 `AUTO_INCREMENT` | [M110 #252](https://github.com/tanbamboo/rusql/issues/252) |
| `REPLACE INTO` | 完成（M111） | 单列主键先删后插 | [M111 #253](https://github.com/tanbamboo/rusql/issues/253) |
| `INSERT IGNORE` | 完成（M112） | 跳过主键冲突，插入其余行 | [M112 #254](https://github.com/tanbamboo/rusql/issues/254) |
| `SUBSTRING` / `ROUND` / `DATE_ADD` | 完成（M113） | 内置函数 | [M113 #255](https://github.com/tanbamboo/rusql/issues/255) |

### Phase R（进行中）

| SQL / 功能 | rusql | MySQL 8.0 | Issue |
|------------|-------|-----------|-------|
| `CREATE DATABASE … CHARACTER SET … COLLATE …` | 完成（M114） | 库级字符集 | [M114 #265](https://github.com/tanbamboo/rusql/issues/265) |
| `JSON_EXTRACT('{"a":1}', '$.a')` | 完成（M115） | `$.key` / `$.a.b`；缺失路径为 NULL；非法 JSON errno 3141 | [M115 #266](https://github.com/tanbamboo/rusql/issues/266) |
| `UUID()` | 完成（M116） | RFC 4122 v4 十六进制形式（不是 MySQL 基于时间的 v1） | [M116 #267](https://github.com/tanbamboo/rusql/issues/267) |
| `LAST_INSERT_ID(expr)` | 完成（M117） | 赋值 + 无参读取；四舍五入 / 非数字为 0 | [M117 #268](https://github.com/tanbamboo/rusql/issues/268) |
| `GET_LOCK` / `RELEASE_LOCK` | 完成（M118） | 超时 0 非阻塞；NULL/空名称 errno 3057；`timeout>0` 不等待（M164） | [M118 #269](https://github.com/tanbamboo/rusql/issues/269) |
| `information_schema.TABLE_CONSTRAINTS` | 完成（M119） | 主键名为 `PRIMARY`；UNIQUE / FOREIGN KEY 来自目录；可移植列子集 | [M119 #270](https://github.com/tanbamboo/rusql/issues/270) |
| `information_schema.PROCESSLIST` | 完成（M120） | 注册表实时行；`ID` 与 `CONNECTION_ID()` 相同；SHOW PROCESSLIST 列不变 | [M120 #271](https://github.com/tanbamboo/rusql/issues/271) |
| `information_schema.PARAMETERS` | 完成（M121 / M132） | 目录视图；`CREATE PROCEDURE (IN …)` 后有 `IN` 行；不是 errno 1146 | [M121 #272](https://github.com/tanbamboo/rusql/issues/272) / [M132 #283](https://github.com/tanbamboo/rusql/issues/283) |
| `SHOW BINARY LOGS` | 完成（M122） | 列出已知 `binlog.NNNNNN` 文件（`Log_name`、`File_size`）；缺失时为空；不宣称 mysqlbinlog | [M122 #273](https://github.com/tanbamboo/rusql/issues/273) |
| `SHOW BINLOG EVENTS` | 完成（M123） | 从已知文件列出真实事件（`Log_name`、`Pos`、`Event_type`、`Server_id`、`End_log_pos`、`Info`）；缺失时为空 | [M123 #274](https://github.com/tanbamboo/rusql/issues/274) |
| `CREATE OR REPLACE VIEW` | 完成（M124） | 创建或替换存储的 SELECT；同名基表为 errno 1347 | [M124 #275](https://github.com/tanbamboo/rusql/issues/275) |
| 文本 `PREPARE` / `EXECUTE` | 完成（M125） | 会话级 `PREPARE FROM` / `EXECUTE` / `DEALLOCATE PREPARE`；未知名 errno 1243；不是 `USING` / `FROM @var` | [M125 #276](https://github.com/tanbamboo/rusql/issues/276) |
| `SAVEPOINT` / `ROLLBACK TO` / `RELEASE` | 完成（M126） | 命名保存点；`ROLLBACK TO` 恢复 overlay 并保持事务；`RELEASE` 后再 `ROLLBACK TO` 为 errno 1305 | [M126 #277](https://github.com/tanbamboo/rusql/issues/277) |
| `WITH RECURSIVE` | 完成（M127） | 计数 `UNION ALL`；生成顺序；上限 1000 为 errno 3636；不是 SEARCH/CYCLE | [M127 #278](https://github.com/tanbamboo/rusql/issues/278) |
| `INTERSECT` | 完成（M128） | 去重集合交集；列数不匹配为 errno 1222；不是 INTERSECT ALL / EXCEPT | [M128 #279](https://github.com/tanbamboo/rusql/issues/279) |
| 窗口 `ROWS BETWEEN` | 完成（M129） | 排名窗口支持 `UNBOUNDED PRECEDING` / `CURRENT ROW` / `n PRECEDING` / `FOLLOWING`；`RANGE` / 命名窗口仍报错 | [M129 #280](https://github.com/tanbamboo/rusql/issues/280) |
| `CREATE EVENT … DISABLE ON SLAVE` | 完成（M130） | 持久化标志；调度器跳过；`SHOW CREATE EVENT` 重建；`SHOW EVENTS` Status 为 `SLAVESIDE_DISABLED` | [M130 #281](https://github.com/tanbamboo/rusql/issues/281) |
| `SHOW ENGINE INNODB STATUS` | 完成（M193） | 实时 rusql 事务/锁文本（`Type`/`Name`/`Status`）；未知引擎 errno 1286；不是缓冲池或互斥量计数；不是 `information_schema.INNODB_*` | [M193 #345](https://github.com/tanbamboo/rusql/issues/345) |
| `information_schema.INNODB_TRX` / `INNODB_LOCKS` | 完成（M194） | 可查询；其余 `INNODB_*` 为 errno 1146；`LOCK_ID` 以 `rusql:` 开头；不是表空间 | [M194 #347](https://github.com/tanbamboo/rusql/issues/347) |
| 错误日志 `--log-error` | 完成（M195） | 启动、登录失败（1045）和 SQL 错误写入文件；省略则 stderr 且不建文件；密码已脱敏；不轮转 | [M195 #348](https://github.com/tanbamboo/rusql/issues/348) |
| GIS / `ST_AsText` | 完成（M196） | `POINT` 及其他几何类型经 `ST_GeomFromText` 存储 WKT；SRID 0/4326/3857；3857 不投影；无空间索引 | [M196 #349](https://github.com/tanbamboo/rusql/issues/349) |
| FULLTEXT `MATCH … AGAINST` | 完成（M197） | FULLTEXT 索引上的布尔 `+word` / `-word`；无索引为 errno 1191；自然语言和查询扩展为 errno 1235；不是 InnoDB 相关度或 ngram | [M197 #350](https://github.com/tanbamboo/rusql/issues/350) |
| 崩溃恢复 / 表空间 | 完成（M198） | 默认 WAL 同步下，已提交的行在进程被杀掉后仍在；撕裂的 WAL 尾部丢掉；不是 `.ibd`、双写或 `innodb_file_per_table`（errno 1193） | [M198 #351](https://github.com/tanbamboo/rusql/issues/351) |
| Group Replication 成员 | 完成（M199） | `START`/`STOP GROUP_REPLICATION`；`performance_schema.replication_group_members` 中三个 ONLINE 成员；单主桩；无 XCom；不是 InnoDB Cluster | [M199 #352](https://github.com/tanbamboo/rusql/issues/352) |
| `CREATE PROCEDURE … IN` | 完成（M132） | 解析/存储 `IN` 参数；`CALL` 匹配实参；`SHOW CREATE PROCEDURE` 列出 `IN x INT`；不是 `OUT`/`INOUT` | [M132 #283](https://github.com/tanbamboo/rusql/issues/283) |

### 阶段 S（进行中）

| SQL / 功能 | rusql | MySQL 8.0 | Issue |
|------------|-------|-----------|-------|
| `JSON_UNQUOTE` / `->` / `->>` | 完成（M133） | 去掉 JSON 字符串引号；`col->'$.a'` 为提取；`col->>'$.a'` 为提取后再去引号；`$.key` / `$.a.b` | [M133 #285](https://github.com/tanbamboo/rusql/issues/285) |
| `JSON_OBJECT` / `JSON_ARRAY` / `JSON_SET` | 完成（M134） | 构造/更新 JSON；缺失的最后一级键会添加；奇数个 `JSON_OBJECT` 参数为 errno 1582 | [M134 #286](https://github.com/tanbamboo/rusql/issues/286) |
| `LAG` / `LEAD` / `SUM() OVER` | 完成（M135） | 偏移默认 1；第一个 LAG / 最后一个 LEAD 为 NULL；按分区累计 SUM；不是 NTH_VALUE / RANGE | [M135 #287](https://github.com/tanbamboo/rusql/issues/287) |
| `EXCEPT` / `EXCEPT ALL` | 完成（M136） | 去重集合差；`EXCEPT ALL` 保留左侧多出来的重复行；列数不匹配 errno 1222；不是 MINUS | [M136 #288](https://github.com/tanbamboo/rusql/issues/288) |
| `FULL OUTER JOIN` / `FULL JOIN` | 完成（M137） | 两表对两侧未匹配行填 NULL；必须写 `ON`；Docker MySQL 8.0 拒绝该语法；不是 USING / 自然连接 | [M137 #289](https://github.com/tanbamboo/rusql/issues/289) |

### Phase Q 之后的探测缺口（Phase R）

Phase R（M114–M132）已在 `main`。阶段 S 已开始；M133–M137 已完成。剩余工作是阶段 S–Z（M138–M210），包括 M209/M210 证据。总体 MySQL 8.0 目标**尚未**完成。

### 后续阶段已立案（未打 agent-ready）

阶段 S–Z 已有 GitHub Issue 与 `.github/issue-bodies/` 规格（里程碑 10–17）。阶段 X 的 M181–M188 已在 `main`（M188 是下面的企业插件跳过）。M189 是 `performance_schema` 存根（五张表，不是完整 instrument）。阶段 Y–Z 的其余部分仍开放。M189、M190、M191、M192 与 M193 已在 `main`。M191 写入慢查询日志文件。M192 写入通用查询日志文件。M193 用 rusql 事务和锁填写 `SHOW ENGINE INNODB STATUS`（不是缓冲池）。M194 提供 `information_schema.INNODB_TRX` 与 `INNODB_LOCKS`（其余 `INNODB_*` 名字仍是 errno 1146）。M195 写入错误日志文件（`--log-error`；省略时走 stderr）。阶段 Y 到 M195 已完成。M196 已存储几何并实现 `ST_AsText` / `ST_GeomFromText`（[#349](https://github.com/tanbamboo/rusql/issues/349)）。M197 建立 FULLTEXT 索引并过滤 `MATCH … AGAINST ('+word' IN BOOLEAN MODE)`（[#350](https://github.com/tanbamboo/rusql/issues/350)）。M198 在进程被杀掉后重放 WAL（[#351](https://github.com/tanbamboo/rusql/issues/351)）。M199 是 Group Replication 成员子集（`START`/`STOP GROUP_REPLICATION`，`performance_schema.replication_group_members` 三个成员；无 XCom）（[#352](https://github.com/tanbamboo/rusql/issues/352)）。M200 是本地数据目录 clone 快照（CLONE LOCAL DATA DIRECTORY；不是已加载的 clone 插件）（[#353](https://github.com/tanbamboo/rusql/issues/353)）。M201 是原生 UDF `.so` 的 **out of scope**（安全）跳过（`CREATE FUNCTION … SONAME` 为 errno **1064**；不 `dlopen`）（[#354](https://github.com/tanbamboo/rusql/issues/354)）。下一顺序议题是 M202（[#355](https://github.com/tanbamboo/rusql/issues/355)）。不要批量标记阶段 Z。MySQL 8.0 北极星目标**尚未**完成。

| 阶段 | 范围 | 里程碑 | Issue |
|------|------|--------|-------|
| S JSON/查询包 | M133–M145 | [10](https://github.com/tanbamboo/rusql/milestone/10) | [#285](https://github.com/tanbamboo/rusql/issues/285)–[#297](https://github.com/tanbamboo/rusql/issues/297) |
| T Schema | M146–M156 | [11](https://github.com/tanbamboo/rusql/milestone/11) | [#298](https://github.com/tanbamboo/rusql/issues/298)–[#308](https://github.com/tanbamboo/rusql/issues/308) |
| U 锁 | M157–M164 | [12](https://github.com/tanbamboo/rusql/milestone/12) | [#309](https://github.com/tanbamboo/rusql/issues/309)–[#316](https://github.com/tanbamboo/rusql/issues/316) |
| V 存储程序 | M165–M172 | [13](https://github.com/tanbamboo/rusql/milestone/13) | [#317](https://github.com/tanbamboo/rusql/issues/317)–[#324](https://github.com/tanbamboo/rusql/issues/324) |
| W 复制 | M173–M180 | [14](https://github.com/tanbamboo/rusql/milestone/14) | [#325](https://github.com/tanbamboo/rusql/issues/325)–[#332](https://github.com/tanbamboo/rusql/issues/332) |
| X 安全/TLS | M181–M188 | [15](https://github.com/tanbamboo/rusql/milestone/15) | [#333](https://github.com/tanbamboo/rusql/issues/333)–[#340](https://github.com/tanbamboo/rusql/issues/340)（M188 企业插件 **out of scope**） |
| Y 可观测 | M189–M195 | [16](https://github.com/tanbamboo/rusql/milestone/16) | [#341](https://github.com/tanbamboo/rusql/issues/341)–[#345](https://github.com/tanbamboo/rusql/issues/345)、[#347](https://github.com/tanbamboo/rusql/issues/347)、[#348](https://github.com/tanbamboo/rusql/issues/348) |
| Z 剩余表面 | M196–M210 | [17](https://github.com/tanbamboo/rusql/milestone/17) | [#349](https://github.com/tanbamboo/rusql/issues/349)–[#363](https://github.com/tanbamboo/rusql/issues/363) |

**北极星目标尚未完成。** 完成定义是 M209/M210。

### 企业插件（M188）— out of scope（范围外）

记录于 2026-10-27。Oracle MySQL 企业版带有不属于 MySQL 8.0 社区版的闭源服务器插件。rusql **不**加载它们，也不报告它们已加载。这是显式跳过（[#340](https://github.com/tanbamboo/rusql/issues/340)，[adr-m188-enterprise-plugins.md](../architecture/adr-m188-enterprise-plugins.md)），不是静默成功。同名清单在 [SKIPS.md](../../../tests/mysql-test/SKIPS.md)。写下这份清单**并不**完成 MySQL 8.0 兼容（阶段 Y–Z，含 M209/M210，仍然开放）。

| 插件 / 组件 | 产品 | rusql |
|-------------|------|-------|
| `audit_log` | MySQL Enterprise Audit（企业版审计） | **Out of scope**。不是 M185 的 `--audit-log` JSON 文件 |
| `mysql_firewall` | MySQL Enterprise Firewall（企业版防火墙） | **Out of scope** |
| `data_masking` | MySQL Enterprise Data Masking and De-identification（data masking，数据脱敏） | **Out of scope** |
| `component_masking` | 数据脱敏组件（8.0.33+），包含 `component_masking_functions` | **Out of scope** |
| `thread_pool` | MySQL Enterprise Thread Pool plugin（线程池插件） | **Out of scope** |
| `authentication_pam` | 企业版 PAM 认证 | **Out of scope** |
| `authentication_ldap_sasl` | 企业版 LDAP（SASL） | **Out of scope** |
| `authentication_ldap_simple` | 企业版 LDAP（简单绑定） | **Out of scope** |
| `authentication_windows` | 企业版 Windows 本机认证 | **Out of scope** |
| `keyring_okv` | Oracle Key Vault 密钥环 | **Out of scope** |
| `keyring_aws` | AWS 密钥环 | **Out of scope** |
| `keyring_hashicorp` | HashiCorp Vault 密钥环 | **Out of scope** |
| `keyring_oci` | OCI Vault 密钥环 | **Out of scope** |
| `enterprise_encryption` | MySQL Enterprise Encryption（企业版加密） | **Out of scope** |
| `version_tokens` | 企业版 version tokens | **Out of scope** |

阶段 W–Z 仍需要的社区行为**不在**这次跳过里：超出 M189 存根的 `performance_schema` instrument（外加 M199 的 `replication_group_members` 成员视图）、`validate_password`（M183）、`caching_sha2_password`、`mysql_native_password`、`rpl_semi_sync_master`（M178）、`keyring_file`。通用查询日志文件是 M192 子集。错误日志文件是 M195 子集。`rewriter` 与 `connection_control` 是社区插件。`group_replication` 成员（M199）已作为桩进入 `main`；完整 GR / XCom 仍在范围内。本地 `CLONE LOCAL DATA DIRECTORY`（M200）已作为数据目录快照进入 `main`（不是已加载插件）；远程 Oracle clone 不在该切片内。原生 UDF `.so` 是下方单独的 M201 安全跳过。`INSTALL PLUGIN`（M202）是单独议题；本清单不会为一次加载返回 OK。

### UDF `.so`（M201）— out of scope（安全）

记录于 2026-11-09。用 `CREATE FUNCTION … SONAME` / `CREATE AGGREGATE FUNCTION … SONAME` 安装的原生用户定义函数因**安全**原因列为 **out of scope**（[#354](https://github.com/tanbamboo/rusql/issues/354)，[adr-m201-udf-so.md](../architecture/adr-m201-udf-so.md)）。rusql **不** `dlopen` 用户共享库。这些语句是文档化的解析拒绝（errno **1064**），不是静默成功，也不是 OK 包。SQL 存储函数（`CREATE FUNCTION … BEGIN … END`，M63）仍在范围内。这不是插件 / 组件加载器（M202）。相同表述在 [SKIPS.md](../../../tests/mysql-test/SKIPS.md)。写下本次跳过**并不**完成 MySQL 8.0 兼容（M202–M210，含 M209/M210，仍然开放）。

| 表面 | rusql |
|------|-------|
| `CREATE FUNCTION … SONAME 'lib.so'` | **Out of scope**（安全）。Errno **1064**。不加载 |
| `CREATE AGGREGATE FUNCTION … SONAME` | **Out of scope**（安全）。Errno **1064**。不加载 |
| SQL 存储函数（M63） | 在范围内 |
| `INSTALL PLUGIN` / 组件加载器 | M202（不是本次跳过） |

### rusql 不宣称覆盖的更大 MySQL 表面

- 完整 InnoDB（`.ibd` 表空间、双写、与 Oracle 相同的重做、超出当前子集的 XA、超出当前子集的 gap lock）。M198 在进程被杀掉后重放 rusql WAL，并丢掉撕裂的尾部。它打不开 MySQL 的 `.ibd`
- 分区、生成列、FK 以外的 check 约束
- 完整 `performance_schema` instrument 仍要做。M189 是存根（`session_variables`、`global_variables`，以及空的 `accounts`、`events_statements_summary_by_digest`、`threads`）。M199 增加 `replication_group_members`（`START GROUP_REPLICATION` 后三行 ONLINE）。该库中的其他名字是 errno 1146。原生 UDF `.so` 为 **out of scope**（M201，安全）。`INSTALL PLUGIN` 是 M202。它们不是 M188 的企业插件跳过
- 完整 GIS 谓词、EPSG 目录和空间索引。M196 存储 `POINT` 及其他几何类型，并实现 `ST_AsText` / `ST_GeomFromText` 与三个 SRID。M197 是布尔 FULLTEXT（`+word`）；InnoDB 相关度、自然语言模式和 ngram 不在这一片
- Oracle 企业插件为 **out of scope**（M188）：audit（`audit_log`）、firewall（`mysql_firewall`）、data masking（`data_masking`）、thread pool plugin（`thread_pool`），以及上表其余名字。未加载。服务器 TLS 为 `--ssl-cert` / `--ssl-key`（M181）。账号级 `REQUIRE SSL` 用 errno 1045 拒绝明文（M184）。不含 `REQUIRE X509`
- 原生 UDF 共享库为 **out of scope**（M201，安全）：`CREATE FUNCTION … SONAME` / `CREATE AGGREGATE FUNCTION … SONAME` 为 errno **1064**。不 `dlopen`。SQL 存储函数（M63）仍保留
- 完整 Group Replication / InnoDB Cluster（XCom、认证、多主）以及远程 Oracle clone。M199 仅是配置驱动的三成员成员桩。M200 是本地数据目录快照（CLONE LOCAL DATA DIRECTORY），不是已加载的 clone 插件（不是企业插件跳过）
- 与 MySQL 功能对等的代价优化器
- 恢复任意现有生产库的 `mysqldump`

---

## 7. SQL 函数速查

| 函数 / 表达式 | rusql | MySQL 8.0 |
|---------------|-------|-----------|
| `CONCAT`，`LENGTH`，`LOWER`，`UPPER` | 可用 | 可用 |
| `COALESCE`，`IFNULL`，`NULLIF`，`CAST` | 可用 | 可用 |
| `NOW`，`CURDATE` | 可用 | 更完整的日期 API |
| `CASE`，`IF(...)` | 可用 | 可用 |
| `COUNT`/`SUM`/`MIN`/`MAX`/`AVG` | 可用 | 可用 |
| `DATABASE`，`USER`，`VERSION`，`CONNECTION_ID`，`ROW_COUNT` | 可用 | 可用 |
| `LAST_INSERT_ID()` | 可用 | 可用 |
| `LAST_INSERT_ID(expr)` | 可用（M117：赋值；四舍五入 / 非数字为 0） | 可用 |
| `FOUND_ROWS` | 可用 | 8.0.17+ 已弃用但仍存在 |
| `ROW_NUMBER`/`RANK`/`DENSE_RANK` | 可用（`ROWS BETWEEN`；排名函数与 MySQL 一样忽略帧） | `RANGE` 与更多窗口函数 |
| `LAG`/`LEAD`/`SUM() OVER` | 可用（M135：偏移默认 1；第一个 LAG / 最后一个 LEAD 为 NULL；按分区累计 SUM） | 还有 `NTH_VALUE` / `CUME_DIST` / `RANGE` |
| `SUBSTRING`，`ROUND`，`DATE_ADD` | 可用（M113：1-based 截取；远离零四舍五入；`DATE_ADD` INTERVAL；`MONTH`/`YEAR` 为 30/365 天近似） | 可用 |
| `JSON_EXTRACT` | 可用（M115：`$.key` / `$.a.b`；缺失路径为 NULL；非法 JSON errno 3141） | 可用 |
| `JSON_UNQUOTE` / `->` / `->>` | 可用（M133：去掉 JSON 字符串引号；`->` 为提取；`->>` 为提取后再去引号） | 可用 |
| `JSON_OBJECT` / `JSON_ARRAY` / `JSON_SET` | 可用（M134：构造/更新 JSON；`$.key` / `$.a.b`；不是 `JSON_TABLE` / 完整 JSONPath） | 可用 |
| `UUID()` | 可用（M116：RFC 4122 v4 十六进制形式；不是 MySQL 基于时间的 v1） | 可用（v1） |
| `GET_LOCK` / `RELEASE_LOCK` | 可用（M118：超时 0 非阻塞；NULL/空名称 errno 3057；`timeout>0` 不等待） | 可用 |
| `information_schema.TABLE_CONSTRAINTS` | 可用（M119：主键 `PRIMARY`；UNIQUE / FOREIGN KEY 来自目录） | 可用 |
| `information_schema.PROCESSLIST` | 可用（M120：实时会话行；`ID` = `CONNECTION_ID()`） | 可用 |
| `information_schema.PARAMETERS` | 可用（M121/M132：目录视图；`CREATE PROCEDURE (IN …)` 后有 `IN` 行） | 可用 |

---

## 8. 性能（不是兼容分数）

吞吐数字**不能**代替 SQL 覆盖。2026 年 8 月单连接 CLI 循环（[详情](performance-benchmark-2026-08-11.md)）：

| 负载 | 当时 rusql / MySQL QPS |
|------|------------------------|
| `SELECT 1` | 1.55× |
| 主键点查 | 0.92× |
| 索引查找 | 0.91× |
| 扫描 + `ORDER BY` + `LIMIT` | 0.74× |
| 单行 `INSERT` | 1.96× |
| 主键 `UPDATE` | 0.62× |
| `BEGIN`+`INSERT`+`COMMIT` | 0.92× |

这些运行包含 CLI 拉起开销。Sysbench `oltp_point_select` 是行业形态的读门禁（`scripts/sysbench-rusql.mjs`，工具可用时默认 rusql ≥ MySQL 的 0.7×）。两个基准都不扩大 SQL 表面。

---

## 9. 使用决策

| 你的情况 | 用 rusql？ |
|----------|------------|
| 学习 MySQL 协议 / 给 rusql 贡献 | **可以** |
| 新应用只用上文「可用」表，并能接受快照隔离 | **也许**（开发 / 非关键） |
| 已有 MySQL 应用、未知 SQL、dump、带迁移的 ORM | **还不行** |
| 需要 `JSON_TABLE` / 完整 JSONPath / InnoDB 锁 | **还不行**（积压中） |
| 需要 InnoDB 锁、XA、GTID 故障转移、实时 `SHOW ENGINE` 互斥量/锁转储 | **不行** |
| 生产数据、合规、多 AZ 高可用 | **不行** — 用 MySQL 8.0 或生产级分支 |

拿不准时，把你自己的 SQL 两边都跑一遍：

```bash
# rusql
mysql -h 127.0.0.1 -P 3307 -u root --protocol=TCP

# 用同一批语句对比
node scripts/mysql-diff.mjs
node scripts/mysql-gap-probe.mjs
```

---

## 10. 相关文档

| 文档 | 作用 |
|------|------|
| [用户指南](../user-guide.md) | 如何运行与验证功能 |
| [完整对齐路线图](../specs/mysql-full-parity-roadmap.md) | 里程碑积压（M108+） |
| [版本说明](../release-notes.md) | `main` 已合入内容 |
| [mysql-test SKIPS](../../../tests/mysql-test/SKIPS.md) | 为何 Oracle MTR 不是门禁 |

*`mysql-diff` 步数、缺口探测结果或生产结论变化时，请更新本报告。*
