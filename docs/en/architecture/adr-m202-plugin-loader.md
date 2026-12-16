# ADR: M202 plugin loader — documented reject

**Status**: Accepted (M202 / [#355](https://github.com/tanbamboo/rusql/issues/355))  
**Date**: 2026-12-16

## Context

MySQL 8.0 installs server plugins with `INSTALL PLUGIN name SONAME 'library.so'` and removes them with `UNINSTALL PLUGIN name`. That path loads a shared library into the server process. Community plugins such as `clone` and `group_replication` need a loader story before they can be real plugins.

rusql already rejects native UDF `.so` files (M201) and does not report Enterprise plugins as loaded (M188). A silent ignore of `INSTALL PLUGIN`, or an OK packet that pretends the library loaded, would hide that gap. This ADR chooses the documented reject. It does not change `CONSTITUTION.md`.

## Decision

1. **No plugin loader and no `dlopen`.** rusql does not load Oracle or community plugin libraries. There is no in-process plugin registry.

2. **`INSTALL PLUGIN` and `UNINSTALL PLUGIN` error.** They are a documented parser reject (errno **1064**) with an i18n message that states rusql does not load plugins. Not a silent ignore. Not an OK packet.

3. **`mysql.plugin` is not created.** `SELECT * FROM mysql.plugin` stays a missing table. The server reports that storage error as errno **1146**. No row is invented for `clone`, `group_replication`, or semisync.

4. **Not a drop-in.** Documenting this reject finishes M202 only. M209 and M210 stay open. This ADR does not say MySQL 8.0 compatibility is complete.

## Consequences

- Clients that install a plugin get errno 1064 instead of a false success.
- Later work that needs a real loader must replace this ADR. It must not `dlopen` an untrusted path by default.
- M201 stored functions and the M200 local clone snapshot stay as they are.

## Out of scope for this ADR

- Loading Oracle closed-source plugins
- A `.so` plugin or component loader
- Creating `mysql.plugin`
- Claiming MySQL 8.0 compatibility is complete

## How to verify

```bash
cargo test -p rusql-executor install_plugin
cargo test -p rusql-sql install_plugin_rejected
```

```sql
INSTALL PLUGIN auth_test SONAME 'auth_test.so';
-- Expect errno 1064. The library is not loaded.
SELECT * FROM mysql.plugin;
-- Expect errno 1146.
```
