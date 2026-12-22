//! MySQL `@@` session/system variable stubs (M77 + M79), `SHOW VARIABLES` (M80),
//! `SET @@` overlays (M81), `SET NAMES` / `@foo` (M82), `SET CHARACTER SET` /
//! `SELECT @foo := expr` (M83), `SET TRANSACTION ISOLATION LEVEL` (M84), and
//! read-only `@@event_scheduler` (M104).
//!
//! Documented stub set for client/ORM probes. The full MySQL 8.0
//! `SHOW VARIABLES` catalog (~500 names) is out of scope.

use crate::{ExecError, QueryResult};
use rusql_core::Session;
use rusql_storage::{Row, TxIsolationLevel};
use sqlparser::ast::{
    Expr, FunctionArg, FunctionArgExpr, FunctionArguments, Ident, ObjectName, OneOrManyWithParens,
    ShowStatementFilter, Statement, TransactionIsolationLevel, TransactionMode, Value,
};
use std::collections::HashMap;

/// Handshake `server_version`, binlog header, and `VERSION()`.
/// This stays `8.0.33-rusql`. It is rusql's identity, not MySQL's patch level.
pub(crate) const SERVER_VERSION: &str = "8.0.33-rusql";

/// Stable `@@version_comment` stub (same string historically returned by the identifier special-case).
pub(crate) const VERSION_COMMENT: &str = "8.0.33-rusql";

/// MySQL 8.0-like `sql_mode` stub. rusql does not enforce these modes.
pub(crate) const SQL_MODE_STUB: &str = "ONLY_FULL_GROUP_BY,STRICT_TRANS_TABLES,NO_ZERO_IN_DATE,NO_ZERO_DATE,ERROR_FOR_DIVISION_BY_ZERO,NO_ENGINE_SUBSTITUTION";

/// MySQL 8.0.46 `@@optimizer_switch` default. rusql stores the string and does not change plans from it.
pub(crate) const OPTIMIZER_SWITCH_STUB: &str = "index_merge=on,index_merge_union=on,index_merge_sort_union=on,index_merge_intersection=on,engine_condition_pushdown=on,index_condition_pushdown=on,mrr=on,mrr_cost_based=on,block_nested_loop=on,batched_key_access=off,materialization=on,semijoin=on,loosescan=on,firstmatch=on,duplicateweedout=on,subquery_materialization_cost_based=on,use_index_extensions=on,condition_fanout_filter=on,derived_merge=on,use_invisible_indexes=off,skip_scan=on,hash_join=on,subquery_to_derived=off,prefer_ordering_index=on,hypergraph_optimizer=off,derived_condition_pushdown=on";

/// `@@collation_connection` stub (MySQL 8.0 default; rusql also supports `utf8mb4_unicode_ci`).
pub(crate) const COLLATION_CONNECTION: &str = "utf8mb4_0900_ai_ci";

/// `@@auto_increment_increment` stub (MySQL default; rusql does not honor a custom increment).
pub(crate) const AUTO_INCREMENT_INCREMENT: &str = "1";

/// `@@time_zone` stub (`SYSTEM` = follow `@@system_time_zone`; not a live TZ offset).
pub(crate) const TIME_ZONE: &str = "SYSTEM";

/// `@@system_time_zone` stub (fixed UTC; not the host TZ).
pub(crate) const SYSTEM_TIME_ZONE: &str = "UTC";

/// Default `@@transaction_isolation` / `@@tx_isolation` (REPEATABLE READ snapshot).
pub(crate) const TRANSACTION_ISOLATION: &str = "REPEATABLE-READ";

/// Effective engine isolation for explicit transactions from session overlays.
pub fn session_tx_isolation(session: &Session) -> TxIsolationLevel {
    let value = lookup_session_var("transaction_isolation", Some(&session.session_vars))
        .unwrap_or_else(|_| TRANSACTION_ISOLATION.into());
    parse_tx_isolation_value(&value)
}

fn parse_tx_isolation_value(value: &str) -> TxIsolationLevel {
    match value.trim().to_ascii_uppercase().replace(' ', "-").as_str() {
        "READ-COMMITTED" => TxIsolationLevel::ReadCommitted,
        "SERIALIZABLE" => TxIsolationLevel::Serializable,
        "READ-UNCOMMITTED" | "REPEATABLE-READ" => TxIsolationLevel::RepeatableRead,
        _ => TxIsolationLevel::RepeatableRead,
    }
}

/// `@@max_allowed_packet` stub (64 MiB; protocol length is not enforced from this value).
pub(crate) const MAX_ALLOWED_PACKET: &str = "67108864";

/// `@@license` stub (Community-style label; not a license check).
pub(crate) const LICENSE: &str = "GPL";

/// Default `@@long_query_time` in seconds (`0` logs every finished `COM_QUERY` when the slow log is on).
pub const LONG_QUERY_TIME_DEFAULT: &str = "10.000000";

/// MySQL `LONG_TIMEOUT`: `SET long_query_time` above this is stored as this value.
const LONG_QUERY_TIME_MAX_SECONDS: f64 = 31_536_000.0;

/// File name used until the server installs `{data_dir}/rusql-slow.log`.
pub const SLOW_QUERY_LOG_FILE_DEFAULT: &str = "rusql-slow.log";

/// File name used until the server installs `{data_dir}/rusql-general.log`.
pub const GENERAL_LOG_FILE_DEFAULT: &str = "rusql-general.log";

const HIDDEN_SLOW_QUERY_LOG: &str = "__slow_query_log";
const HIDDEN_SLOW_QUERY_LOG_FILE: &str = "__slow_query_log_file";
const HIDDEN_LONG_QUERY_TIME_GLOBAL: &str = "__long_query_time_global";
const HIDDEN_GENERAL_LOG: &str = "__general_log";
const HIDDEN_GENERAL_LOG_FILE: &str = "__general_log_file";
const HIDDEN_LOG_ERROR: &str = "__log_error";

/// `@@log_error` when `--log-error` is omitted. Errors stay on stderr.
pub const LOG_ERROR_STDERR: &str = "stderr";

const CHARSET: &str = "utf8mb4";
const SCOPES: &[&str] = &["session", "local", "global"];

/// Documented M77+M79 stub names (alphabetical, as `SHOW VARIABLES` lists them).
const STUB_NAMES: &[&str] = &[
    "auto_increment_increment",
    "autocommit",
    "big_tables",
    "character_set_client",
    "character_set_connection",
    "character_set_results",
    "character_set_server",
    "collation_connection",
    "connect_timeout",
    "event_scheduler",
    "general_log",
    "general_log_file",
    "gtid_executed",
    "innodb_lock_wait_timeout",
    "join_buffer_size",
    "license",
    "log_error",
    "long_query_time",
    "max_allowed_packet",
    "optimizer_search_depth",
    "optimizer_switch",
    "slow_query_log",
    "slow_query_log_file",
    "sort_buffer_size",
    "sql_buffer_result",
    "sql_mode",
    "system_time_zone",
    "time_zone",
    "transaction_isolation",
    "tx_isolation",
    "version",
    "version_comment",
];

/// Names that reject `SET` (MySQL-like read-only stubs).
const READONLY_NAMES: &[&str] = &[
    "event_scheduler",
    "gtid_executed",
    "license",
    "system_time_zone",
    "version",
    "version_comment",
];

/// MySQL GLOBAL-only variables: `@@session.name` / `@@local.name` → errno 1238.
const GLOBAL_ONLY_NAMES: &[&str] = &["gtid_executed"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum SysVarScope {
    /// Bare `@@var` (MySQL resolves SESSION vs GLOBAL by variable definition).
    Unspecified,
    /// Explicit `@@session.` / `@@local.` / `SET SESSION`.
    Session,
    Global,
}

/// True when `expr` is a `@@` / `@@session.` system-variable reference.
pub(crate) fn is_session_var_expr(expr: &Expr) -> bool {
    match expr {
        Expr::Identifier(id) => id.value.starts_with("@@"),
        Expr::CompoundIdentifier(parts) => {
            parts.first().is_some_and(|id| id.value.starts_with("@@"))
        }
        _ => false,
    }
}

/// True when `expr` is a user variable `@foo` (not `@@sysvar`).
pub(crate) fn is_user_var_expr(expr: &Expr) -> bool {
    user_var_name(expr).is_some()
}

/// `SELECT @foo := expr` rewritten as `__rusql_user_var_assign('foo', expr)`.
pub(crate) fn user_var_assign_parts(expr: &Expr) -> Option<(String, &Expr)> {
    let Expr::Function(func) = expr else {
        return None;
    };
    let fname = func.name.0.last()?.value.as_str();
    if !fname.eq_ignore_ascii_case(rusql_sql::USER_VAR_ASSIGN_FN) {
        return None;
    }
    let FunctionArguments::List(list) = &func.args else {
        return None;
    };
    if list.args.len() != 2 {
        return None;
    }
    let name_expr = unnamed_expr(&list.args[0])?;
    let rhs = unnamed_expr(&list.args[1])?;
    let name = match name_expr {
        Expr::Value(Value::SingleQuotedString(s) | Value::DoubleQuotedString(s)) => s.clone(),
        Expr::Identifier(id) => id.value.clone(),
        _ => return None,
    };
    Some((name.to_ascii_lowercase(), rhs))
}

fn unnamed_expr(arg: &FunctionArg) -> Option<&Expr> {
    match arg {
        FunctionArg::Unnamed(FunctionArgExpr::Expr(expr))
        | FunctionArg::Named {
            arg: FunctionArgExpr::Expr(expr),
            ..
        } => Some(expr),
        _ => None,
    }
}

/// Result-set column name for a `@@` reference (`@@version`, `@@session.autocommit`).
pub(crate) fn session_var_output_name(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Identifier(id) if id.value.starts_with("@@") => Some(id.value.clone()),
        Expr::CompoundIdentifier(parts)
            if parts.first().is_some_and(|id| id.value.starts_with("@@")) =>
        {
            Some(
                parts
                    .iter()
                    .map(|p| p.value.as_str())
                    .collect::<Vec<_>>()
                    .join("."),
            )
        }
        _ => None,
    }
}

/// Evaluates a `@@` reference. Returns `Ok(None)` when `expr` is not a sysvar.
/// `@@global.` ignores the session overlay; bare `@@` / `@@session.` / `@@local.` use it
/// (except GLOBAL-only names, which reject explicit session scope).
pub(crate) fn eval_session_var(
    expr: &Expr,
    overlay: Option<&HashMap<String, String>>,
) -> Result<Option<String>, ExecError> {
    let Some((scope, name)) = sysvar_ref(expr) else {
        return Ok(None);
    };
    let key = name.to_ascii_lowercase();
    if let Some(value) = eval_slow_log_var(scope, &key, overlay)? {
        return Ok(Some(value));
    }
    if let Some(value) = eval_general_log_var(scope, &key, overlay)? {
        return Ok(Some(value));
    }
    if let Some(value) = eval_log_error_var(scope, &key, overlay)? {
        return Ok(Some(value));
    }
    if GLOBAL_ONLY_NAMES.contains(&key.as_str()) {
        if scope == SysVarScope::Session {
            return Err(ExecError::Mysql {
                code: 1238,
                message: rusql_i18n::messages::sql_variable_is_global_only(&key),
            });
        }
        return Ok(Some(
            overlay
                .and_then(|m| m.get(&key))
                .cloned()
                .unwrap_or_default(),
        ));
    }
    let overlay = overlay.filter(|_| scope != SysVarScope::Global);
    Ok(Some(lookup_session_var(&name, overlay)?))
}

/// Snapshot engine-backed sysvars into the session overlay before each statement.
pub(crate) fn sync_engine_sysvars<E: rusql_storage::StorageEngine>(
    engine: &E,
    session: &mut Session,
) {
    session
        .session_vars
        .insert("gtid_executed".into(), engine.gtid_executed());
}

fn user_var_name(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Identifier(id) if id.value.starts_with('@') && !id.value.starts_with("@@") => {
            Some(id.value.trim_start_matches('@').to_ascii_lowercase())
        }
        _ => None,
    }
}

/// Evaluates `@foo`. Unset variables yield an empty cell (NULL).
pub(crate) fn eval_user_var(expr: &Expr, session: Option<&Session>) -> Option<String> {
    let name = user_var_name(expr)?;
    Some(
        session
            .and_then(|s| {
                s.user_vars
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .get(&name)
                    .cloned()
            })
            .unwrap_or_default(),
    )
}

fn sysvar_ref(expr: &Expr) -> Option<(SysVarScope, String)> {
    match expr {
        Expr::Identifier(id) => {
            let rest = strip_at_at(&id.value)?;
            Some(scope_and_name(&rest, &[]))
        }
        Expr::CompoundIdentifier(parts) => sysvar_ref_from_parts(parts),
        _ => None,
    }
}

fn strip_at_at(raw: &str) -> Option<String> {
    raw.strip_prefix("@@").map(str::to_string)
}

fn sysvar_ref_from_parts(parts: &[Ident]) -> Option<(SysVarScope, String)> {
    let first = parts.first()?;
    let rest = strip_at_at(&first.value)?;
    Some(scope_and_name(&rest, &parts[1..]))
}

fn scope_and_name(first: &str, rest: &[Ident]) -> (SysVarScope, String) {
    if rest.is_empty() {
        return (SysVarScope::Unspecified, first.to_string());
    }
    if SCOPES.iter().any(|s| first.eq_ignore_ascii_case(s)) {
        let scope = if first.eq_ignore_ascii_case("global") {
            SysVarScope::Global
        } else {
            SysVarScope::Session
        };
        let name = rest
            .iter()
            .map(|p| p.value.as_str())
            .collect::<Vec<_>>()
            .join(".");
        return (scope, name);
    }
    let mut name = first.to_string();
    for part in rest {
        name.push('.');
        name.push_str(&part.value);
    }
    (SysVarScope::Unspecified, name)
}

/// Effective `@@sql_mode` for this connection (overlay or documented default).
pub(crate) fn session_sql_mode(session: &Session) -> String {
    lookup_session_var("sql_mode", Some(&session.session_vars))
        .unwrap_or_else(|_| SQL_MODE_STUB.into())
}

fn lookup_session_var(
    name: &str,
    overlay: Option<&HashMap<String, String>>,
) -> Result<String, ExecError> {
    let key = name.to_ascii_lowercase();
    if let Some(map) = overlay {
        if let Some(v) = map.get(&key) {
            if v.is_empty() {
                return Ok(rusql_core::DISPLAY_EMPTY.to_string());
            }
            return Ok(v.clone());
        }
    }
    default_session_var(&key, name)
}

fn default_session_var(key: &str, display_name: &str) -> Result<String, ExecError> {
    match key {
        "version" => Ok(SERVER_VERSION.to_string()),
        "version_comment" => Ok(VERSION_COMMENT.to_string()),
        "autocommit" => Ok("1".into()),
        "sql_mode" => Ok(SQL_MODE_STUB.into()),
        "optimizer_switch" => Ok(OPTIMIZER_SWITCH_STUB.into()),
        "character_set_client"
        | "character_set_connection"
        | "character_set_results"
        | "character_set_server" => Ok(CHARSET.into()),
        "collation_connection" => Ok(COLLATION_CONNECTION.into()),
        "event_scheduler" => Ok("ON".into()),
        "gtid_executed" => Ok(String::new()),
        "auto_increment_increment" => Ok(AUTO_INCREMENT_INCREMENT.into()),
        "time_zone" => Ok(TIME_ZONE.into()),
        "system_time_zone" => Ok(SYSTEM_TIME_ZONE.into()),
        "transaction_isolation" | "tx_isolation" => Ok(TRANSACTION_ISOLATION.into()),
        "max_allowed_packet" => Ok(MAX_ALLOWED_PACKET.into()),
        "innodb_lock_wait_timeout" => Ok("50".into()),
        "optimizer_search_depth" => Ok("62".into()),
        "join_buffer_size" => Ok("262144".into()),
        "sort_buffer_size" => Ok("262144".into()),
        "sql_buffer_result" | "big_tables" => Ok("0".into()),
        "connect_timeout" => Ok("10".into()),
        "license" => Ok(LICENSE.into()),
        "long_query_time" => Ok(LONG_QUERY_TIME_DEFAULT.into()),
        "slow_query_log" => Ok("0".into()),
        "slow_query_log_file" => Ok(SLOW_QUERY_LOG_FILE_DEFAULT.into()),
        "general_log" => Ok("0".into()),
        "general_log_file" => Ok(GENERAL_LOG_FILE_DEFAULT.into()),
        "log_error" => Ok(LOG_ERROR_STDERR.into()),
        "timestamp" => Ok("0".into()),
        _ => Err(ExecError::Mysql {
            code: 1193,
            message: rusql_i18n::messages::sql_unknown_system_variable(display_name),
        }),
    }
}

/// `SHOW [SESSION|GLOBAL] VARIABLES [LIKE …]` over the documented stub catalog.
/// Session lists apply the connection overlay; global lists use documented defaults.
pub(crate) fn show_variables(
    filter: Option<&ShowStatementFilter>,
    overlay: &HashMap<String, String>,
    global: bool,
    gtid_executed: &str,
) -> QueryResult {
    let pattern = filter.and_then(|f| match f {
        ShowStatementFilter::Like(p)
        | ShowStatementFilter::ILike(p)
        | ShowStatementFilter::NoKeyword(p) => Some(p.as_str()),
        ShowStatementFilter::Where(_) => None,
    });
    let full_overlay = overlay;
    let lookup_overlay = if global { None } else { Some(full_overlay) };
    let show_scope = if global {
        SysVarScope::Global
    } else {
        SysVarScope::Unspecified
    };
    let mut rows: Vec<Row> = STUB_NAMES
        .iter()
        .filter_map(|name| {
            let value = if *name == "gtid_executed" {
                gtid_executed.to_string()
            } else if let Some(value) = slow_log_show_value(show_scope, name, full_overlay) {
                value
            } else if let Some(value) = general_log_show_value(show_scope, name, full_overlay) {
                value
            } else if let Some(value) = log_error_show_value(show_scope, name, full_overlay) {
                value
            } else {
                lookup_session_var(name, lookup_overlay).ok()?
            };
            if let Some(pat) = pattern {
                if !like_ci(name, pat) {
                    return None;
                }
            }
            Some(vec![(*name).to_string(), value])
        })
        .collect();
    rows.sort_by(|a, b| a[0].cmp(&b[0]));
    QueryResult::Rows {
        columns: vec!["Variable_name".into(), "Value".into()],
        rows,
    }
}

/// Process-wide slow-log settings copied onto a session for `@@` / `SHOW VARIABLES`.
///
/// Hidden keys are not part of the catalog. `SET SESSION long_query_time` stays in
/// the `long_query_time` overlay and is not overwritten here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlowLogGlobals {
    pub enabled: bool,
    pub path: String,
    pub long_query_time: String,
}

/// Copy the server's slow-log globals into this session without touching a session threshold.
pub fn install_slow_log_globals(session: &mut Session, globals: &SlowLogGlobals) {
    session.session_vars.insert(
        HIDDEN_SLOW_QUERY_LOG.into(),
        if globals.enabled { "1" } else { "0" }.into(),
    );
    session
        .session_vars
        .insert(HIDDEN_SLOW_QUERY_LOG_FILE.into(), globals.path.clone());
    session.session_vars.insert(
        HIDDEN_LONG_QUERY_TIME_GLOBAL.into(),
        globals.long_query_time.clone(),
    );
}

/// Read slow-log globals from the session, including values just set by `SET GLOBAL`.
pub fn read_slow_log_globals(session: &Session) -> SlowLogGlobals {
    let enabled = session
        .session_vars
        .get(HIDDEN_SLOW_QUERY_LOG)
        .is_some_and(|v| v == "1");
    let path = session
        .session_vars
        .get(HIDDEN_SLOW_QUERY_LOG_FILE)
        .cloned()
        .unwrap_or_else(|| SLOW_QUERY_LOG_FILE_DEFAULT.into());
    let long_query_time = session
        .session_vars
        .get(HIDDEN_LONG_QUERY_TIME_GLOBAL)
        .cloned()
        .unwrap_or_else(|| LONG_QUERY_TIME_DEFAULT.into());
    SlowLogGlobals {
        enabled,
        path,
        long_query_time,
    }
}

/// Process-wide general-log settings copied onto a session for `@@` / `SHOW VARIABLES`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneralLogGlobals {
    pub enabled: bool,
    pub path: String,
}

/// Copy the server's general-log globals into this session.
pub fn install_general_log_globals(session: &mut Session, globals: &GeneralLogGlobals) {
    session.session_vars.insert(
        HIDDEN_GENERAL_LOG.into(),
        if globals.enabled { "1" } else { "0" }.into(),
    );
    session
        .session_vars
        .insert(HIDDEN_GENERAL_LOG_FILE.into(), globals.path.clone());
}

/// Read general-log globals from the session, including values just set by `SET GLOBAL`.
pub fn read_general_log_globals(session: &Session) -> GeneralLogGlobals {
    let enabled = session
        .session_vars
        .get(HIDDEN_GENERAL_LOG)
        .is_some_and(|v| v == "1");
    let path = session
        .session_vars
        .get(HIDDEN_GENERAL_LOG_FILE)
        .cloned()
        .unwrap_or_else(|| GENERAL_LOG_FILE_DEFAULT.into());
    GeneralLogGlobals { enabled, path }
}

/// Threshold in microseconds. Session overlay wins; otherwise the global value. `0` logs every query.
pub fn effective_long_query_micros(session: &Session) -> u128 {
    let text = session
        .session_vars
        .get("long_query_time")
        .or_else(|| session.session_vars.get(HIDDEN_LONG_QUERY_TIME_GLOBAL))
        .map(String::as_str)
        .unwrap_or(LONG_QUERY_TIME_DEFAULT);
    long_query_micros(text).unwrap_or(10_000_000)
}

/// Format seconds the way `SELECT @@long_query_time` displays them (`10.000000`).
pub fn format_long_query_time(seconds: f64) -> String {
    format!("{seconds:.6}")
}

fn is_slow_log_name(name: &str) -> bool {
    matches!(
        name,
        "long_query_time" | "slow_query_log" | "slow_query_log_file"
    )
}

fn global_long_query_time(overlay: Option<&HashMap<String, String>>) -> String {
    overlay
        .and_then(|map| map.get(HIDDEN_LONG_QUERY_TIME_GLOBAL).cloned())
        .unwrap_or_else(|| LONG_QUERY_TIME_DEFAULT.into())
}

fn eval_slow_log_var(
    scope: SysVarScope,
    key: &str,
    overlay: Option<&HashMap<String, String>>,
) -> Result<Option<String>, ExecError> {
    if !is_slow_log_name(key) {
        return Ok(None);
    }
    if key == "long_query_time" {
        if scope == SysVarScope::Global {
            return Ok(Some(global_long_query_time(overlay)));
        }
        if let Some(value) = overlay.and_then(|map| map.get("long_query_time")) {
            return Ok(Some(value.clone()));
        }
        return Ok(Some(global_long_query_time(overlay)));
    }
    if scope == SysVarScope::Session {
        return Err(ExecError::Mysql {
            code: 1238,
            message: rusql_i18n::messages::sql_variable_is_global_only(key),
        });
    }
    let value = if key == "slow_query_log" {
        overlay
            .and_then(|map| map.get(HIDDEN_SLOW_QUERY_LOG).cloned())
            .unwrap_or_else(|| "0".into())
    } else {
        overlay
            .and_then(|map| map.get(HIDDEN_SLOW_QUERY_LOG_FILE).cloned())
            .unwrap_or_else(|| SLOW_QUERY_LOG_FILE_DEFAULT.into())
    };
    Ok(Some(value))
}

fn slow_log_show_value(
    scope: SysVarScope,
    name: &str,
    overlay: &HashMap<String, String>,
) -> Option<String> {
    eval_slow_log_var(scope, name, Some(overlay)).ok().flatten()
}

fn apply_slow_log_set(
    session: &mut Session,
    scope: SysVarScope,
    key: &str,
    value: &Expr,
) -> Result<QueryResult, ExecError> {
    match key {
        "long_query_time" => {
            let raw = expr_to_set_value(value)?;
            let stored = normalize_long_query_time(key, &raw)?;
            let slot = if scope == SysVarScope::Global {
                HIDDEN_LONG_QUERY_TIME_GLOBAL
            } else {
                "long_query_time"
            };
            session.session_vars.insert(slot.into(), stored);
        }
        "slow_query_log" => {
            if scope != SysVarScope::Global {
                return Err(ExecError::Mysql {
                    code: 1229,
                    message: rusql_i18n::messages::sql_global_variable_requires_set_global(key),
                });
            }
            let raw = expr_to_set_value(value)?;
            let on = parse_on_off(key, &raw)?;
            session.session_vars.insert(
                HIDDEN_SLOW_QUERY_LOG.into(),
                if on { "1" } else { "0" }.into(),
            );
        }
        "slow_query_log_file" => {
            if scope != SysVarScope::Global {
                return Err(ExecError::Mysql {
                    code: 1229,
                    message: rusql_i18n::messages::sql_global_variable_requires_set_global(key),
                });
            }
            let raw = expr_to_set_value(value)?;
            if raw.is_empty() || raw.chars().any(char::is_control) {
                return Err(ExecError::Mysql {
                    code: 1231,
                    message: rusql_i18n::messages::sql_wrong_value_for_var(key, &raw),
                });
            }
            session
                .session_vars
                .insert(HIDDEN_SLOW_QUERY_LOG_FILE.into(), raw);
        }
        _ => {
            return Err(ExecError::Mysql {
                code: 1193,
                message: rusql_i18n::messages::sql_unknown_system_variable(key),
            });
        }
    }
    Ok(QueryResult::Ok { rows_affected: 0 })
}

fn is_general_log_name(name: &str) -> bool {
    matches!(name, "general_log" | "general_log_file")
}

fn eval_general_log_var(
    scope: SysVarScope,
    key: &str,
    overlay: Option<&HashMap<String, String>>,
) -> Result<Option<String>, ExecError> {
    if !is_general_log_name(key) {
        return Ok(None);
    }
    if scope == SysVarScope::Session {
        return Err(ExecError::Mysql {
            code: 1238,
            message: rusql_i18n::messages::sql_variable_is_global_only(key),
        });
    }
    let value = if key == "general_log" {
        overlay
            .and_then(|map| map.get(HIDDEN_GENERAL_LOG).cloned())
            .unwrap_or_else(|| "0".into())
    } else {
        overlay
            .and_then(|map| map.get(HIDDEN_GENERAL_LOG_FILE).cloned())
            .unwrap_or_else(|| GENERAL_LOG_FILE_DEFAULT.into())
    };
    Ok(Some(value))
}

fn general_log_show_value(
    scope: SysVarScope,
    name: &str,
    overlay: &HashMap<String, String>,
) -> Option<String> {
    eval_general_log_var(scope, name, Some(overlay))
        .ok()
        .flatten()
}

fn apply_general_log_set(
    session: &mut Session,
    scope: SysVarScope,
    key: &str,
    value: &Expr,
) -> Result<QueryResult, ExecError> {
    if scope != SysVarScope::Global {
        return Err(ExecError::Mysql {
            code: 1229,
            message: rusql_i18n::messages::sql_global_variable_requires_set_global(key),
        });
    }
    match key {
        "general_log" => {
            let raw = expr_to_set_value(value)?;
            let on = parse_on_off(key, &raw)?;
            session
                .session_vars
                .insert(HIDDEN_GENERAL_LOG.into(), if on { "1" } else { "0" }.into());
        }
        "general_log_file" => {
            let raw = expr_to_set_value(value)?;
            if raw.is_empty() || raw.chars().any(char::is_control) {
                return Err(ExecError::Mysql {
                    code: 1231,
                    message: rusql_i18n::messages::sql_wrong_value_for_var(key, &raw),
                });
            }
            session
                .session_vars
                .insert(HIDDEN_GENERAL_LOG_FILE.into(), raw);
        }
        _ => {
            return Err(ExecError::Mysql {
                code: 1193,
                message: rusql_i18n::messages::sql_unknown_system_variable(key),
            });
        }
    }
    Ok(QueryResult::Ok { rows_affected: 0 })
}

/// Copy the startup error-log path into this session. Empty means stderr.
pub fn install_log_error(session: &mut Session, path: &str) {
    let shown = if path.is_empty() {
        LOG_ERROR_STDERR
    } else {
        path
    };
    session
        .session_vars
        .insert(HIDDEN_LOG_ERROR.into(), shown.to_string());
}

fn eval_log_error_var(
    scope: SysVarScope,
    key: &str,
    overlay: Option<&HashMap<String, String>>,
) -> Result<Option<String>, ExecError> {
    if key != "log_error" {
        return Ok(None);
    }
    if scope == SysVarScope::Session {
        return Err(ExecError::Mysql {
            code: 1238,
            message: rusql_i18n::messages::sql_variable_is_global_only(key),
        });
    }
    let value = overlay
        .and_then(|map| map.get(HIDDEN_LOG_ERROR).cloned())
        .unwrap_or_else(|| LOG_ERROR_STDERR.into());
    Ok(Some(value))
}

fn log_error_show_value(
    scope: SysVarScope,
    name: &str,
    overlay: &HashMap<String, String>,
) -> Option<String> {
    eval_log_error_var(scope, name, Some(overlay))
        .ok()
        .flatten()
}

fn apply_log_error_set(scope: SysVarScope, key: &str) -> Result<QueryResult, ExecError> {
    // `SET GLOBAL` is the only form the parser marks as global. Bare `SET` and
    // `SET SESSION` are not that form: a global read-only name cannot be assigned
    // there (errno 1229). `SET GLOBAL` hits the read-only check (errno 1238).
    if scope == SysVarScope::Global {
        return Err(ExecError::Mysql {
            code: 1238,
            message: rusql_i18n::messages::sql_variable_is_readonly(key),
        });
    }
    Err(ExecError::Mysql {
        code: 1229,
        message: rusql_i18n::messages::sql_global_variable_requires_set_global(key),
    })
}

fn parse_on_off(name: &str, raw: &str) -> Result<bool, ExecError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => Ok(false),
        "1" | "on" | "true" | "yes" => Ok(true),
        _ => Err(ExecError::Mysql {
            code: 1231,
            message: rusql_i18n::messages::sql_wrong_value_for_var(name, raw),
        }),
    }
}

fn normalize_long_query_time(name: &str, raw: &str) -> Result<String, ExecError> {
    let seconds: f64 = raw.trim().parse().map_err(|_| ExecError::Mysql {
        code: 1231,
        message: rusql_i18n::messages::sql_wrong_value_for_var(name, raw),
    })?;
    if !seconds.is_finite() {
        return Err(ExecError::Mysql {
            code: 1231,
            message: rusql_i18n::messages::sql_wrong_value_for_var(name, raw),
        });
    }
    // MySQL stores out-of-range numbers clamped to [0, LONG_TIMEOUT] and returns OK
    // (warning 1292). SHOW WARNINGS is still empty in rusql, so the warning is not surfaced.
    let clamped = seconds.clamp(0.0, LONG_QUERY_TIME_MAX_SECONDS);
    Ok(format_long_query_time(clamped))
}

fn long_query_micros(text: &str) -> Option<u128> {
    let seconds: f64 = text.trim().parse().ok()?;
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    Some((seconds * 1_000_000.0).round() as u128)
}

/// `SET @@` / `SET SESSION` / `SET NAMES` / `SET @foo` / `SET TRANSACTION`.
pub(crate) fn execute_set_statement(
    session: &mut Session,
    stmt: &Statement,
) -> Result<QueryResult, ExecError> {
    match stmt {
        Statement::SetVariable {
            variables, value, ..
        } => apply_set_variable(session, variables, value),
        Statement::SetNames {
            charset_name,
            collation_name,
        } => apply_set_names(session, charset_name, collation_name.as_deref()),
        Statement::SetNamesDefault {} => apply_set_names_default(session),
        Statement::SetTransaction { modes, .. } => apply_set_transaction(session, modes),
        _ => Err(ExecError::Message(
            rusql_i18n::messages::sql_set_multi_assign_unsupported(),
        )),
    }
}

fn apply_set_transaction(
    session: &mut Session,
    modes: &[TransactionMode],
) -> Result<QueryResult, ExecError> {
    for mode in modes {
        if let TransactionMode::IsolationLevel(level) = mode {
            let stored = isolation_overlay_value(*level);
            for overlay_key in overlay_keys("transaction_isolation") {
                session.session_vars.insert(overlay_key, stored.clone());
            }
        }
        // READ ONLY / READ WRITE: documented no-op (engine stays snapshot).
    }
    Ok(QueryResult::Ok { rows_affected: 0 })
}

fn isolation_overlay_value(level: TransactionIsolationLevel) -> String {
    match level {
        TransactionIsolationLevel::ReadUncommitted => "READ-UNCOMMITTED".into(),
        TransactionIsolationLevel::ReadCommitted => "READ-COMMITTED".into(),
        TransactionIsolationLevel::RepeatableRead => "REPEATABLE-READ".into(),
        TransactionIsolationLevel::Serializable => "SERIALIZABLE".into(),
    }
}

fn apply_set_names(
    session: &mut Session,
    charset: &str,
    collation: Option<&str>,
) -> Result<QueryResult, ExecError> {
    let charset = charset.to_ascii_lowercase();
    for key in [
        "character_set_client",
        "character_set_connection",
        "character_set_results",
    ] {
        session
            .session_vars
            .insert(key.to_string(), charset.clone());
    }
    if let Some(collation) = collation {
        session
            .session_vars
            .insert("collation_connection".into(), collation.to_string());
    } else if charset == "utf8mb4" {
        session
            .session_vars
            .insert("collation_connection".into(), COLLATION_CONNECTION.into());
    }
    session.result_collation = collation_id_for_names(&charset, collation);
    Ok(QueryResult::Ok { rows_affected: 0 })
}

fn collation_id_for_names(charset: &str, collation: Option<&str>) -> u16 {
    if let Some(collation) = collation {
        return match collation.to_ascii_lowercase().as_str() {
            "utf8mb4_0900_ai_ci" => 255,
            "utf8mb4_general_ci" => 45,
            "utf8mb4_bin" => 46,
            "utf8mb4_unicode_ci" => 224,
            "latin1_swedish_ci" => 8,
            "binary" => 63,
            _ => 255,
        };
    }
    match charset {
        "utf8mb4" => 255,
        "utf8" | "utf8mb3" => 33,
        "latin1" => 8,
        "binary" => 63,
        _ => 255,
    }
}

fn apply_set_names_default(session: &mut Session) -> Result<QueryResult, ExecError> {
    for key in [
        "character_set_client",
        "character_set_connection",
        "character_set_results",
        "collation_connection",
    ] {
        session.session_vars.remove(key);
    }
    session.result_collation = 255;
    Ok(QueryResult::Ok { rows_affected: 0 })
}

/// `SET GLOBAL read_only` / `super_read_only` for manual replica promote (M177).
///
/// `Ok(None)` when `stmt` is not one of those assignments (caller keeps the normal SET path).
pub fn global_read_only_assignment(
    stmt: &Statement,
) -> Result<Option<GlobalReadOnlyAssignment>, ExecError> {
    let Statement::SetVariable {
        variables, value, ..
    } = stmt
    else {
        return Ok(None);
    };
    let vars: &[ObjectName] = variables.as_ref();
    if vars.len() != 1 || value.len() != 1 {
        return Ok(None);
    }
    if let Some(ident) = vars[0].0.first() {
        let raw = ident.value.as_str();
        if raw.starts_with('@') && !raw.starts_with("@@") {
            return Ok(None);
        }
    }
    let (scope, name) = parse_set_target(&vars[0])?;
    let key = name.to_ascii_lowercase();
    if key != "read_only" && key != "super_read_only" {
        return Ok(None);
    }
    if scope != SysVarScope::Global {
        return Err(ExecError::Mysql {
            code: 1229,
            message: rusql_i18n::messages::sql_global_variable_requires_set_global(&key),
        });
    }
    let raw = expr_to_set_value(&value[0])?;
    let on = match raw.trim().to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" | "default" => false,
        "1" | "on" | "true" | "yes" => true,
        _ => {
            return Err(ExecError::Mysql {
                code: 1231,
                message: rusql_i18n::messages::sql_wrong_value_for_var(&key, &raw),
            });
        }
    };
    Ok(Some(match key.as_str() {
        "read_only" => GlobalReadOnlyAssignment::ReadOnly(on),
        _ => GlobalReadOnlyAssignment::SuperReadOnly(on),
    }))
}

/// Which global read-only flag a promote/fence statement assigns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlobalReadOnlyAssignment {
    ReadOnly(bool),
    SuperReadOnly(bool),
}

fn apply_set_variable(
    session: &mut Session,
    variables: &OneOrManyWithParens<ObjectName>,
    values: &[Expr],
) -> Result<QueryResult, ExecError> {
    let vars: &[ObjectName] = variables.as_ref();
    if vars.len() > 1 || values.len() > 1 {
        if vars.len() != values.len() {
            return Err(ExecError::Message(
                rusql_i18n::messages::sql_set_multi_assign_unsupported(),
            ));
        }
        for (name, value) in vars.iter().zip(values.iter()) {
            apply_set_variable(
                session,
                &OneOrManyWithParens::One(name.clone()),
                std::slice::from_ref(value),
            )?;
        }
        return Ok(QueryResult::Ok { rows_affected: 0 });
    }
    if vars.len() != 1 || values.len() != 1 {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_set_multi_assign_unsupported(),
        ));
    }
    if let Some(ident) = vars[0].0.first() {
        let raw = ident.value.as_str();
        if raw.starts_with('@') && !raw.starts_with("@@") {
            return apply_user_var_set(session, raw, &values[0]);
        }
    }
    let (scope, name) = parse_set_target(&vars[0])?;
    let key = name.to_ascii_lowercase();
    if is_slow_log_name(&key) {
        return apply_slow_log_set(session, scope, &key, &values[0]);
    }
    if is_general_log_name(&key) {
        return apply_general_log_set(session, scope, &key, &values[0]);
    }
    if key == "log_error" {
        return apply_log_error_set(scope, &key);
    }
    if scope == SysVarScope::Global {
        return Err(ExecError::Mysql {
            code: 1229,
            message: rusql_i18n::messages::sql_set_global_rejected(&name),
        });
    }
    default_session_var(&key, &name)?;
    if GLOBAL_ONLY_NAMES.contains(&key.as_str()) && scope == SysVarScope::Session {
        return Err(ExecError::Mysql {
            code: 1238,
            message: rusql_i18n::messages::sql_variable_is_global_only(&key),
        });
    }
    if READONLY_NAMES.contains(&key.as_str()) {
        return Err(ExecError::Mysql {
            code: 1238,
            message: rusql_i18n::messages::sql_variable_is_readonly(&key),
        });
    }
    let raw = {
        let empty_row: rusql_storage::Row = Vec::new();
        let empty_cols: Vec<String> = Vec::new();
        expr_to_set_value(&values[0]).or_else(|_| {
            crate::expr::eval_expr(&empty_row, &empty_cols, &values[0], Some(session))
        })?
    };
    let stored = normalize_assignment(&key, &raw)?;
    for overlay_key in overlay_keys(&key) {
        session.session_vars.insert(overlay_key, stored.clone());
    }
    Ok(QueryResult::Ok { rows_affected: 0 })
}

fn apply_user_var_set(
    session: &mut Session,
    raw_name: &str,
    value: &Expr,
) -> Result<QueryResult, ExecError> {
    let key = raw_name
        .trim_start_matches('@')
        .trim_matches('`')
        .to_ascii_lowercase();
    let empty_row: rusql_storage::Row = Vec::new();
    let empty_cols: Vec<String> = Vec::new();
    let stored = if let Some(sys) = eval_session_var(value, Some(&session.session_vars))? {
        sys
    } else {
        expr_to_set_value(value)
            .or_else(|_| crate::expr::eval_expr(&empty_row, &empty_cols, value, Some(session)))?
    };
    session
        .user_vars
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key, stored);
    Ok(QueryResult::Ok { rows_affected: 0 })
}

fn parse_set_target(name: &ObjectName) -> Result<(SysVarScope, String), ExecError> {
    let parts = &name.0;
    let first = parts.first().ok_or_else(|| ExecError::Mysql {
        code: 1193,
        message: rusql_i18n::messages::sql_unknown_system_variable(""),
    })?;
    let raw = first.value.as_str();
    if let Some(stripped) = strip_at_at(raw) {
        return Ok(scope_and_name(&stripped, &parts[1..]));
    }
    if parts.len() > 1 && SCOPES.iter().any(|s| raw.eq_ignore_ascii_case(s)) {
        return Ok(scope_and_name(raw, &parts[1..]));
    }
    let joined = parts
        .iter()
        .map(|p| p.value.as_str())
        .collect::<Vec<_>>()
        .join(".");
    Ok((SysVarScope::Unspecified, joined))
}

fn overlay_keys(name: &str) -> Vec<String> {
    match name {
        "transaction_isolation" | "tx_isolation" => {
            vec!["transaction_isolation".into(), "tx_isolation".into()]
        }
        other => vec![other.to_string()],
    }
}

fn expr_to_set_value(expr: &Expr) -> Result<String, ExecError> {
    match expr {
        Expr::Value(Value::Null) => Ok(String::new()),
        Expr::Value(Value::Number(n, _)) => Ok(n.clone()),
        Expr::Value(Value::SingleQuotedString(s) | Value::DoubleQuotedString(s)) => Ok(s.clone()),
        Expr::Value(Value::Boolean(b)) => Ok(if *b { "1".into() } else { "0".into() }),
        Expr::Identifier(id) if id.value.starts_with('@') => Err(ExecError::Mysql {
            code: 1231,
            message: rusql_i18n::messages::sql_wrong_value_for_var("SET", &id.value),
        }),
        Expr::Identifier(id) => Ok(id.value.clone()),
        Expr::UnaryOp {
            op: sqlparser::ast::UnaryOperator::Minus,
            expr: inner,
        } => {
            let v = expr_to_set_value(inner)?;
            Ok(format!("-{v}"))
        }
        other => Err(ExecError::Mysql {
            code: 1231,
            message: rusql_i18n::messages::sql_wrong_value_for_var("SET", &format!("{other}")),
        }),
    }
}

fn normalize_assignment(name: &str, raw: &str) -> Result<String, ExecError> {
    if name == "sql_mode" && raw.eq_ignore_ascii_case("default") {
        return Ok(SQL_MODE_STUB.into());
    }
    if name == "sql_mode" {
        return normalize_sql_mode(raw);
    }
    if name == "optimizer_switch" {
        return normalize_optimizer_switch(raw);
    }
    if name == "sql_buffer_result" || name == "big_tables" {
        return match raw.trim().to_ascii_lowercase().as_str() {
            "0" | "off" | "false" | "no" => Ok("0".into()),
            "1" | "on" | "true" | "yes" => Ok("1".into()),
            _ => Err(ExecError::Mysql {
                code: 1231,
                message: rusql_i18n::messages::sql_wrong_value_for_var(name, raw),
            }),
        };
    }
    if name == "autocommit" {
        return match raw.trim().to_ascii_lowercase().as_str() {
            "0" | "off" | "false" | "no" => Ok("0".into()),
            "1" | "on" | "true" | "yes" => Ok("1".into()),
            _ => Err(ExecError::Mysql {
                code: 1231,
                message: rusql_i18n::messages::sql_wrong_value_for_var(name, raw),
            }),
        };
    }
    Ok(raw.to_string())
}

fn normalize_sql_mode(raw: &str) -> Result<String, ExecError> {
    const MODES: &[&str] = &[
        "ALLOW_INVALID_DATES",
        "ANSI",
        "ANSI_QUOTES",
        "ERROR_FOR_DIVISION_BY_ZERO",
        "HIGH_NOT_PRECEDENCE",
        "IGNORE_SPACE",
        "NO_AUTO_VALUE_ON_ZERO",
        "NO_BACKSLASH_ESCAPES",
        "NO_DIR_IN_CREATE",
        "NO_ENGINE_SUBSTITUTION",
        "NO_FIELD_OPTIONS",
        "NO_KEY_OPTIONS",
        "NO_TABLE_OPTIONS",
        "NO_UNSIGNED_SUBTRACTION",
        "NO_ZERO_DATE",
        "NO_ZERO_IN_DATE",
        "ONLY_FULL_GROUP_BY",
        "PAD_CHAR_TO_FULL_LENGTH",
        "PIPES_AS_CONCAT",
        "REAL_AS_FLOAT",
        "STRICT_ALL_TABLES",
        "STRICT_TRANS_TABLES",
        "TIME_TRUNCATE_FRACTIONAL",
        "TRADITIONAL",
    ];
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let mut out = Vec::new();
    for part in trimmed.split(',') {
        let mode = part.trim().to_ascii_uppercase();
        if !MODES.contains(&mode.as_str()) {
            return Err(ExecError::Mysql {
                code: 1231,
                message: rusql_i18n::messages::sql_wrong_value_for_var("sql_mode", raw),
            });
        }
        out.push(mode);
    }
    Ok(out.join(","))
}

fn normalize_optimizer_switch(raw: &str) -> Result<String, ExecError> {
    const FLAGS: &[&str] = &[
        "batched_key_access",
        "block_nested_loop",
        "condition_fanout_filter",
        "derived_condition_pushdown",
        "derived_merge",
        "duplicateweedout",
        "engine_condition_pushdown",
        "firstmatch",
        "hash_join",
        "hypergraph_optimizer",
        "index_condition_pushdown",
        "index_merge",
        "index_merge_intersection",
        "index_merge_sort_union",
        "index_merge_union",
        "loosescan",
        "materialization",
        "mrr",
        "mrr_cost_based",
        "prefer_ordering_index",
        "semijoin",
        "skip_scan",
        "subquery_materialization_cost_based",
        "subquery_to_derived",
        "use_index_extensions",
        "use_invisible_indexes",
    ];
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("default") {
        return Ok(OPTIMIZER_SWITCH_STUB.into());
    }
    for part in trimmed.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((flag, value)) = part.split_once('=') else {
            return Err(ExecError::Mysql {
                code: 1231,
                message: rusql_i18n::messages::sql_wrong_value_for_var("optimizer_switch", raw),
            });
        };
        let flag = flag.trim().to_ascii_lowercase();
        let value = value.trim().to_ascii_lowercase();
        if !FLAGS.contains(&flag.as_str()) || !matches!(value.as_str(), "on" | "off" | "default") {
            return Err(ExecError::Mysql {
                code: 1231,
                message: rusql_i18n::messages::sql_wrong_value_for_var("optimizer_switch", raw),
            });
        }
    }
    Ok(trimmed.to_string())
}

fn like_ci(name: &str, pattern: &str) -> bool {
    like_bytes(
        name.to_ascii_lowercase().as_bytes(),
        pattern.to_ascii_lowercase().as_bytes(),
    )
}

fn like_bytes(name: &[u8], pattern: &[u8]) -> bool {
    match pattern.split_first() {
        None => name.is_empty(),
        Some((b'%', rest)) => {
            like_bytes(name, rest) || (!name.is_empty() && like_bytes(&name[1..], pattern))
        }
        Some((b'_', rest)) => !name.is_empty() && like_bytes(&name[1..], rest),
        Some((ch, rest)) => name.first() == Some(ch) && like_bytes(&name[1..], rest),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusql_sql::parse;
    use sqlparser::ast::{SelectItem, SetExpr, Statement};

    fn first_expr(sql: &str) -> Expr {
        let stmt = parse(sql).unwrap().into_iter().next().unwrap();
        let Statement::Query(q) = stmt else {
            panic!("expected query");
        };
        let SetExpr::Select(select) = q.body.as_ref() else {
            panic!("expected select");
        };
        match &select.projection[0] {
            SelectItem::UnnamedExpr(expr) => expr.clone(),
            other => panic!("expected unnamed expr, got {other:?}"),
        }
    }

    #[test]
    fn global_read_only_assignment_promote_and_errno() {
        let on = parse("SET GLOBAL super_read_only = ON")
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        assert_eq!(
            global_read_only_assignment(&on).unwrap(),
            Some(GlobalReadOnlyAssignment::SuperReadOnly(true))
        );
        let promote = parse("SET @@GLOBAL.read_only = OFF")
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        assert_eq!(
            global_read_only_assignment(&promote).unwrap(),
            Some(GlobalReadOnlyAssignment::ReadOnly(false))
        );
        let session = parse("SET read_only = 1")
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        match global_read_only_assignment(&session) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1229);
                assert!(message.contains("read_only"));
                assert!(message.contains("SET GLOBAL"));
            }
            other => panic!("expected errno 1229, got {other:?}"),
        }
        let bad = parse("SET GLOBAL read_only = 'maybe'")
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        match global_read_only_assignment(&bad) {
            Err(ExecError::Mysql { code, .. }) => assert_eq!(code, 1231),
            other => panic!("expected errno 1231, got {other:?}"),
        }
        let other = parse("SET GLOBAL autocommit = 1")
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        assert!(global_read_only_assignment(&other).unwrap().is_none());
    }

    fn eval_sql(sql: &str) -> String {
        eval_session_var(&first_expr(sql), None)
            .unwrap()
            .expect("expected sysvar")
    }

    fn eval_sql_overlay(sql: &str, overlay: &HashMap<String, String>) -> String {
        eval_session_var(&first_expr(sql), Some(overlay))
            .unwrap()
            .expect("expected sysvar")
    }

    #[test]
    fn session_var_stub_values() {
        assert_eq!(eval_sql("SELECT @@version"), SERVER_VERSION);
        assert!(SERVER_VERSION.contains("8.0"));
        assert_eq!(eval_sql("SELECT @@version_comment"), VERSION_COMMENT);
        assert_eq!(eval_sql("SELECT @@autocommit"), "1");
        assert_eq!(eval_sql("SELECT @@sql_mode"), SQL_MODE_STUB);
        assert_eq!(eval_sql("SELECT @@character_set_client"), CHARSET);
        assert_eq!(eval_sql("SELECT @@character_set_connection"), CHARSET);
        assert_eq!(eval_sql("SELECT @@character_set_results"), CHARSET);
        assert_eq!(eval_sql("SELECT @@character_set_server"), CHARSET);
        assert_eq!(
            eval_sql("SELECT @@collation_connection"),
            COLLATION_CONNECTION
        );
        assert_eq!(
            eval_sql("SELECT @@auto_increment_increment"),
            AUTO_INCREMENT_INCREMENT
        );
        assert_eq!(eval_sql("SELECT @@time_zone"), TIME_ZONE);
        assert_eq!(eval_sql("SELECT @@system_time_zone"), SYSTEM_TIME_ZONE);
        assert_eq!(
            eval_sql("SELECT @@transaction_isolation"),
            TRANSACTION_ISOLATION
        );
        assert_eq!(eval_sql("SELECT @@tx_isolation"), TRANSACTION_ISOLATION);
        assert_eq!(eval_sql("SELECT @@max_allowed_packet"), MAX_ALLOWED_PACKET);
        assert_eq!(eval_sql("SELECT @@license"), LICENSE);
        assert_eq!(eval_sql("SELECT @@event_scheduler"), "ON");
    }

    #[test]
    fn session_var_session_prefix_equivalent() {
        assert_eq!(
            eval_sql("SELECT @@session.version"),
            eval_sql("SELECT @@version")
        );
        assert_eq!(
            eval_sql("SELECT @@session.autocommit"),
            eval_sql("SELECT @@autocommit")
        );
        assert_eq!(
            eval_sql("SELECT @@SESSION.character_set_client"),
            eval_sql("SELECT @@character_set_client")
        );
        assert_eq!(
            eval_sql("SELECT @@local.sql_mode"),
            eval_sql("SELECT @@sql_mode")
        );
        assert_eq!(
            eval_sql("SELECT @@session.auto_increment_increment"),
            eval_sql("SELECT @@auto_increment_increment")
        );
        assert_eq!(
            eval_sql("SELECT @@session.time_zone"),
            eval_sql("SELECT @@time_zone")
        );
        assert_eq!(
            eval_sql("SELECT @@session.transaction_isolation"),
            eval_sql("SELECT @@transaction_isolation")
        );
        assert_eq!(
            eval_sql("SELECT @@session.tx_isolation"),
            eval_sql("SELECT @@tx_isolation")
        );
        assert_eq!(
            eval_sql("SELECT @@session.max_allowed_packet"),
            eval_sql("SELECT @@max_allowed_packet")
        );
        assert_eq!(
            eval_sql("SELECT @@session.license"),
            eval_sql("SELECT @@license")
        );
        assert_eq!(
            eval_sql("SELECT @@session.system_time_zone"),
            eval_sql("SELECT @@system_time_zone")
        );
    }

    #[test]
    fn gtid_executed_empty_by_default_and_global_only() {
        assert_eq!(eval_sql("SELECT @@gtid_executed"), "");
        assert_eq!(eval_sql("SELECT @@global.gtid_executed"), "");
        match eval_session_var(&first_expr("SELECT @@session.gtid_executed"), None) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1238);
                assert!(message.contains("gtid_executed"));
                assert!(message.contains("GLOBAL"));
            }
            other => panic!("expected GLOBAL-only errno 1238, got {other:?}"),
        }
        match eval_session_var(&first_expr("SELECT @@local.gtid_executed"), None) {
            Err(ExecError::Mysql { code, .. }) => assert_eq!(code, 1238),
            other => panic!("expected GLOBAL-only errno 1238 for @@local., got {other:?}"),
        }
        let mut overlay = HashMap::new();
        overlay.insert(
            "gtid_executed".into(),
            "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee:1-3".into(),
        );
        assert_eq!(
            eval_sql_overlay("SELECT @@gtid_executed", &overlay),
            "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee:1-3"
        );
        assert_eq!(
            eval_sql_overlay("SELECT @@global.gtid_executed", &overlay),
            "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee:1-3"
        );
        match show_variables(
            Some(&ShowStatementFilter::Like("gtid_executed".into())),
            &overlay,
            true,
            "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee:1-3",
        ) {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0][1], "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee:1-3");
            }
            other => panic!("expected SHOW VARIABLES row, got {other:?}"),
        }
    }

    #[test]
    fn gtid_executed_rejects_set() {
        let mut session = Session::new(1, "root");
        let set = parse("SET @@gtid_executed = 'x'")
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        match execute_set_statement(&mut session, &set) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1238);
                assert!(message.to_ascii_lowercase().contains("read only"));
            }
            other => panic!("expected read-only errno 1238, got {other:?}"),
        }
        let set_session = parse("SET @@session.gtid_executed = 'x'")
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        match execute_set_statement(&mut session, &set_session) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1238);
                assert!(message.contains("GLOBAL"));
            }
            other => panic!("expected GLOBAL-only errno 1238, got {other:?}"),
        }
    }

    #[test]
    fn session_var_unknown_errno_1193() {
        match eval_session_var(&first_expr("SELECT @@not_a_real_var"), None) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1193);
                assert!(message.contains("not_a_real_var"));
            }
            other => panic!("expected errno 1193, got {other:?}"),
        }
        match eval_session_var(&first_expr("SELECT @@session.not_a_real_var"), None) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1193);
                assert!(message.contains("not_a_real_var"));
            }
            other => panic!("expected errno 1193 for @@session., got {other:?}"),
        }
    }

    #[test]
    fn session_var_output_names() {
        let version = first_expr("SELECT @@version");
        assert_eq!(
            session_var_output_name(&version).as_deref(),
            Some("@@version")
        );
        let scoped = first_expr("SELECT @@session.autocommit");
        assert_eq!(
            session_var_output_name(&scoped).as_deref(),
            Some("@@session.autocommit")
        );
    }

    #[test]
    fn show_variables_catalog_and_like() {
        let overlay = HashMap::new();
        match show_variables(None, &overlay, false, "") {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(
                    columns,
                    vec!["Variable_name".to_string(), "Value".to_string()]
                );
                assert_eq!(rows.len(), STUB_NAMES.len());
                assert!(rows.windows(2).all(|w| w[0][0] <= w[1][0]));
                for name in STUB_NAMES {
                    let row = rows.iter().find(|r| r[0] == *name).unwrap();
                    assert_eq!(row[1], lookup_session_var(name, None).unwrap());
                }
            }
            other => panic!("expected SHOW VARIABLES rows, got {other:?}"),
        }

        let like = ShowStatementFilter::Like("auto_increment%".into());
        match show_variables(Some(&like), &overlay, false, "") {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    vec![vec![
                        "auto_increment_increment".to_string(),
                        AUTO_INCREMENT_INCREMENT.to_string()
                    ]]
                );
            }
            other => panic!("expected LIKE rows, got {other:?}"),
        }

        let miss = ShowStatementFilter::Like("not_a_real_var%".into());
        match show_variables(Some(&miss), &overlay, false, "") {
            QueryResult::Rows { rows, .. } => {
                assert!(rows.is_empty());
            }
            other => panic!("expected empty LIKE rows, got {other:?}"),
        }
    }

    #[test]
    fn set_session_var_overlay_and_global_unaffected() {
        let mut overlay = HashMap::new();
        overlay.insert("autocommit".into(), "0".into());
        assert_eq!(eval_sql_overlay("SELECT @@autocommit", &overlay), "0");
        assert_eq!(
            eval_sql_overlay("SELECT @@session.autocommit", &overlay),
            "0"
        );
        assert_eq!(
            eval_sql_overlay("SELECT @@global.autocommit", &overlay),
            "1"
        );

        match show_variables(None, &overlay, false, "") {
            QueryResult::Rows { rows, .. } => {
                let row = rows.iter().find(|r| r[0] == "autocommit").unwrap();
                assert_eq!(row[1], "0");
            }
            other => panic!("expected session SHOW overlay, got {other:?}"),
        }
        match show_variables(None, &overlay, true, "") {
            QueryResult::Rows { rows, .. } => {
                let row = rows.iter().find(|r| r[0] == "autocommit").unwrap();
                assert_eq!(row[1], "1");
            }
            other => panic!("expected global SHOW defaults, got {other:?}"),
        }
    }

    #[test]
    fn set_session_var_execute_autocommit_and_reset() {
        let mut session = Session::new(1, "root");
        let set0 = parse("SET @@autocommit = 0")
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        execute_set_statement(&mut session, &set0).unwrap();
        assert_eq!(
            eval_session_var(
                &first_expr("SELECT @@autocommit"),
                Some(&session.session_vars)
            )
            .unwrap()
            .unwrap(),
            "0"
        );

        let set_session = parse("SET SESSION autocommit = 1")
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        execute_set_statement(&mut session, &set_session).unwrap();
        assert_eq!(
            eval_session_var(
                &first_expr("SELECT @@session.autocommit"),
                Some(&session.session_vars)
            )
            .unwrap()
            .unwrap(),
            "1"
        );

        let set_scoped = parse("SET @@session.autocommit = 0")
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        execute_set_statement(&mut session, &set_scoped).unwrap();
        session.clear_session_vars();
        assert_eq!(
            eval_session_var(
                &first_expr("SELECT @@autocommit"),
                Some(&session.session_vars)
            )
            .unwrap()
            .unwrap(),
            "1"
        );
    }

    #[test]
    fn set_session_var_rejects_global_readonly_unknown() {
        let mut session = Session::new(1, "root");
        let global = parse("SET GLOBAL autocommit = 0")
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        match execute_set_statement(&mut session, &global) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1229);
                assert!(message.contains("autocommit"));
            }
            other => panic!("expected errno 1229, got {other:?}"),
        }

        let ro = parse("SET @@version = 'nope'")
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        match execute_set_statement(&mut session, &ro) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1238);
                assert!(message.contains("version"));
            }
            other => panic!("expected errno 1238, got {other:?}"),
        }

        let ro_event = parse("SET @@event_scheduler = 'OFF'")
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        match execute_set_statement(&mut session, &ro_event) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1238);
                assert!(message.contains("event_scheduler"));
            }
            other => panic!("expected errno 1238 for event_scheduler, got {other:?}"),
        }

        let unknown = parse("SET @@not_a_real_var = 1")
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        match execute_set_statement(&mut session, &unknown) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1193);
                assert!(message.contains("not_a_real_var"));
            }
            other => panic!("expected errno 1193, got {other:?}"),
        }

        let names = parse("SET NAMES utf8mb4")
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        execute_set_statement(&mut session, &names).unwrap();
        assert_eq!(
            session
                .session_vars
                .get("character_set_client")
                .map(String::as_str),
            Some("utf8mb4")
        );

        session.clear_session_vars();
        let charset = parse("SET CHARACTER SET utf8mb4")
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        execute_set_statement(&mut session, &charset).unwrap();
        assert_eq!(
            session
                .session_vars
                .get("character_set_client")
                .map(String::as_str),
            Some("utf8mb4")
        );
        assert_eq!(
            session
                .session_vars
                .get("character_set_connection")
                .map(String::as_str),
            Some("utf8mb4")
        );
        assert_eq!(
            session
                .session_vars
                .get("character_set_results")
                .map(String::as_str),
            Some("utf8mb4")
        );
    }

    fn set_ok(session: &mut Session, sql: &str) {
        let stmt = parse(sql).unwrap().into_iter().next().unwrap();
        execute_set_statement(session, &stmt).unwrap();
    }

    fn set_err(session: &mut Session, sql: &str) -> (u16, String) {
        let stmt = parse(sql).unwrap().into_iter().next().unwrap();
        match execute_set_statement(session, &stmt) {
            Err(ExecError::Mysql { code, message }) => (code, message),
            other => panic!("expected mysql error for {sql}, got {other:?}"),
        }
    }

    fn var_of(session: &Session, sql: &str) -> String {
        eval_session_var(&first_expr(sql), Some(&session.session_vars))
            .unwrap()
            .expect("sysvar")
    }

    #[test]
    fn slow_query_log_session_threshold_and_global_switches() {
        let mut session = Session::new(1, "root");
        assert_eq!(var_of(&session, "SELECT @@long_query_time"), "10.000000");
        assert_eq!(var_of(&session, "SELECT @@slow_query_log"), "0");
        assert_eq!(
            var_of(&session, "SELECT @@slow_query_log_file"),
            SLOW_QUERY_LOG_FILE_DEFAULT
        );
        assert_eq!(effective_long_query_micros(&session), 10_000_000);

        set_ok(&mut session, "SET SESSION long_query_time = 0");
        assert_eq!(
            var_of(&session, "SELECT @@session.long_query_time"),
            "0.000000"
        );
        assert_eq!(
            var_of(&session, "SELECT @@global.long_query_time"),
            "10.000000"
        );
        assert_eq!(effective_long_query_micros(&session), 0);

        set_ok(&mut session, "SET GLOBAL long_query_time = 1.5");
        assert_eq!(
            var_of(&session, "SELECT @@global.long_query_time"),
            "1.500000"
        );
        assert_eq!(
            var_of(&session, "SELECT @@session.long_query_time"),
            "0.000000"
        );

        let (code, message) = set_err(&mut session, "SET SESSION slow_query_log = ON");
        assert_eq!(code, 1229);
        assert!(message.contains("slow_query_log"));
        let (code, _) = set_err(&mut session, "SET @@session.slow_query_log_file = 'x.log'");
        assert_eq!(code, 1229);
        match eval_session_var(
            &first_expr("SELECT @@session.slow_query_log"),
            Some(&session.session_vars),
        ) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1238);
                assert!(message.contains("slow_query_log"));
            }
            other => panic!("expected errno 1238, got {other:?}"),
        }

        set_ok(&mut session, "SET GLOBAL slow_query_log = ON");
        set_ok(
            &mut session,
            "SET GLOBAL slow_query_log_file = 'D:/rusql-slow.log'",
        );
        assert_eq!(var_of(&session, "SELECT @@slow_query_log"), "1");
        assert_eq!(var_of(&session, "SELECT @@global.slow_query_log"), "1");
        assert_eq!(
            var_of(&session, "SELECT @@slow_query_log_file"),
            "D:/rusql-slow.log"
        );
        let globals = read_slow_log_globals(&session);
        assert!(globals.enabled);
        assert_eq!(globals.path, "D:/rusql-slow.log");
        assert_eq!(globals.long_query_time, "1.500000");

        set_ok(&mut session, "SET SESSION long_query_time = -1");
        assert_eq!(
            var_of(&session, "SELECT @@session.long_query_time"),
            "0.000000"
        );
        set_ok(&mut session, "SET SESSION long_query_time = 31536001");
        assert_eq!(
            var_of(&session, "SELECT @@session.long_query_time"),
            "31536000.000000"
        );
        assert_eq!(
            var_of(&session, "SELECT @@global.long_query_time"),
            "1.500000"
        );
        set_ok(&mut session, "SET SESSION long_query_time = 0");
        let (code, _) = set_err(&mut session, "SET SESSION long_query_time = 'nope'");
        assert_eq!(code, 1231);
        let (code, _) = set_err(&mut session, "SET GLOBAL slow_query_log = 'maybe'");
        assert_eq!(code, 1231);

        match show_variables(None, &session.session_vars, false, "") {
            QueryResult::Rows { rows, .. } => {
                let row = rows.iter().find(|r| r[0] == "long_query_time").unwrap();
                assert_eq!(row[1], "0.000000");
                let flag = rows.iter().find(|r| r[0] == "slow_query_log").unwrap();
                assert_eq!(flag[1], "1");
            }
            other => panic!("expected rows, got {other:?}"),
        }
        match show_variables(None, &session.session_vars, true, "") {
            QueryResult::Rows { rows, .. } => {
                let row = rows.iter().find(|r| r[0] == "long_query_time").unwrap();
                assert_eq!(row[1], "1.500000");
            }
            other => panic!("expected global rows, got {other:?}"),
        }
    }

    #[test]
    fn general_log_global_switches() {
        let mut session = Session::new(1, "root");
        assert_eq!(var_of(&session, "SELECT @@general_log"), "0");
        assert_eq!(
            var_of(&session, "SELECT @@general_log_file"),
            GENERAL_LOG_FILE_DEFAULT
        );
        install_general_log_globals(
            &mut session,
            &GeneralLogGlobals {
                enabled: false,
                path: "D:/from-server.log".into(),
            },
        );
        assert_eq!(var_of(&session, "SELECT @@general_log"), "0");
        assert_eq!(
            var_of(&session, "SELECT @@general_log_file"),
            "D:/from-server.log"
        );

        let (code, message) = set_err(&mut session, "SET SESSION general_log = ON");
        assert_eq!(code, 1229);
        assert!(message.contains("general_log"));
        let (code, _) = set_err(&mut session, "SET @@session.general_log_file = 'x.log'");
        assert_eq!(code, 1229);
        match eval_session_var(
            &first_expr("SELECT @@session.general_log"),
            Some(&session.session_vars),
        ) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1238);
                assert!(message.contains("general_log"));
            }
            other => panic!("expected errno 1238, got {other:?}"),
        }
        match eval_session_var(
            &first_expr("SELECT @@session.general_log_file"),
            Some(&session.session_vars),
        ) {
            Err(ExecError::Mysql { code, .. }) => assert_eq!(code, 1238),
            other => panic!("expected errno 1238, got {other:?}"),
        }

        set_ok(&mut session, "SET GLOBAL general_log = ON");
        set_ok(
            &mut session,
            "SET GLOBAL general_log_file = 'D:/rusql-general.log'",
        );
        assert_eq!(var_of(&session, "SELECT @@general_log"), "1");
        assert_eq!(var_of(&session, "SELECT @@global.general_log"), "1");
        assert_eq!(
            var_of(&session, "SELECT @@general_log_file"),
            "D:/rusql-general.log"
        );
        let globals = read_general_log_globals(&session);
        assert!(globals.enabled);
        assert_eq!(globals.path, "D:/rusql-general.log");

        set_ok(&mut session, "SET GLOBAL general_log = OFF");
        assert_eq!(var_of(&session, "SELECT @@general_log"), "0");
        assert!(!read_general_log_globals(&session).enabled);
        let (code, _) = set_err(&mut session, "SET GLOBAL general_log = 'maybe'");
        assert_eq!(code, 1231);
        let (code, _) = set_err(&mut session, "SET GLOBAL general_log_file = ''");
        assert_eq!(code, 1231);

        match show_variables(None, &session.session_vars, true, "") {
            QueryResult::Rows { rows, .. } => {
                let flag = rows.iter().find(|r| r[0] == "general_log").unwrap();
                assert_eq!(flag[1], "0");
                let file = rows.iter().find(|r| r[0] == "general_log_file").unwrap();
                assert_eq!(file[1], "D:/rusql-general.log");
            }
            other => panic!("expected rows, got {other:?}"),
        }
    }

    #[test]
    fn log_error_is_global_read_only() {
        let mut session = Session::new(1, "root");
        assert_eq!(var_of(&session, "SELECT @@log_error"), LOG_ERROR_STDERR);
        assert_eq!(
            var_of(&session, "SELECT @@global.log_error"),
            LOG_ERROR_STDERR
        );
        install_log_error(&mut session, "D:/rusql.err");
        assert_eq!(var_of(&session, "SELECT @@log_error"), "D:/rusql.err");
        assert_eq!(
            var_of(&session, "SELECT @@global.log_error"),
            "D:/rusql.err"
        );
        install_log_error(&mut session, "");
        assert_eq!(var_of(&session, "SELECT @@log_error"), LOG_ERROR_STDERR);

        let (code, message) = set_err(&mut session, "SET SESSION log_error = 'x'");
        assert_eq!(code, 1229);
        assert!(message.contains("log_error"), "{message}");
        let (code, message) = set_err(&mut session, "SET GLOBAL log_error = 'x'");
        assert_eq!(code, 1238);
        assert!(message.contains("log_error"), "{message}");
        let (code, _) = set_err(&mut session, "SET log_error = 'x'");
        assert_eq!(code, 1229);
        match eval_session_var(
            &first_expr("SELECT @@session.log_error"),
            Some(&session.session_vars),
        ) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1238);
                assert!(message.contains("log_error"), "{message}");
            }
            other => panic!("expected errno 1238, got {other:?}"),
        }
        match show_variables(None, &session.session_vars, true, "") {
            QueryResult::Rows { rows, .. } => {
                let row = rows.iter().find(|r| r[0] == "log_error").unwrap();
                assert_eq!(row[1], LOG_ERROR_STDERR);
            }
            other => panic!("expected rows, got {other:?}"),
        }
    }
}
