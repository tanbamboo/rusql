# Adding a known MySQL gap

`node scripts/mysql-gap-probe.mjs` runs every statement in `crates/rusql-server/compat/mysql-gap-probe.json` against rusql. When Docker is running it also runs the same statement on `mysql:8.0`.

A **rusql-only** result is one of `unsupported`, `parse_error`, `wrong_errno`, `shape_mismatch`, or `error`. `ok`, `both_fail`, `mysql_rejected`, and `setup_failed` are not rusql-only. The script exits 1 when a rusql-only id is missing from `crates/rusql-server/compat/mysql-gap-allow.json`.

CI runs that script on the `mysql-gap-probe` job when `docker info` succeeds. When Docker is not available the job prints `SKIP: Docker is not available on this runner` and exits 0. A machine with no Docker daemon and no `mysql` client does the same from the script itself.

## Add a gap

1. Run `node scripts/mysql-gap-probe.mjs` with Docker available.
2. Read the unexpected id, its class, and the rusql error.
3. Append one object to `known_gaps` in `mysql-gap-allow.json`:

```json
{ "id": "the_probe_id", "reason": "what rusql still does, and why that is accepted for now" }
```

4. Do not delete the probe from `mysql-gap-probe.json` to make the script pass.
5. This allowfile does not close the MySQL 8.0 drop-in issues. Those stay open until the requirement matrix and the production gate are actually met.

A probe that starts returning `ok` can stay in the allowfile. The failure is only an id the allowfile does not list.
