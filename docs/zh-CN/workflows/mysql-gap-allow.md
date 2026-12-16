# 登记一条已知的 MySQL 差距

`node scripts/mysql-gap-probe.mjs` 会对 `crates/rusql-server/compat/mysql-gap-probe.json` 里的每条语句在 rusql 上执行。Docker 可用时，同一条语句也会在 `mysql:8.0` 上执行。

**仅 rusql** 的结果是 `unsupported`、`parse_error`、`wrong_errno`、`shape_mismatch` 或 `error`。`ok`、`both_fail`、`mysql_rejected` 和 `setup_failed` 不是仅 rusql。脚本在某个仅 rusql 的 id 不在 `crates/rusql-server/compat/mysql-gap-allow.json` 里时以退出码 1 结束。

CI 的 `mysql-gap-probe` 任务在 `docker info` 成功时运行这个脚本。Docker 不可用时，任务打印 `SKIP: Docker is not available on this runner` 并以 0 退出。没有 Docker 守护进程、也没有 `mysql` 客户端的机器上，脚本自己也会这样跳过。

## 登记一条差距

1. 在 Docker 可用时运行 `node scripts/mysql-gap-probe.mjs`。
2. 看未预期的 id、它的分类，以及 rusql 的错误。
3. 往 `mysql-gap-allow.json` 的 `known_gaps` 追加一个对象：

```json
{ "id": "the_probe_id", "reason": "rusql 现在仍会怎样，以及为什么暂时接受" }
```

4. 不要为了让脚本通过而从 `mysql-gap-probe.json` 删掉探测语句。
5. 这份允许清单不会关闭 MySQL 8.0 即插即用的议题。那些议题要等需求矩阵和生产门禁真正满足之后才关闭。

某条探测开始返回 `ok` 时，可以继续留在允许清单里。失败只发生在允许清单没有列出的 id 上。
