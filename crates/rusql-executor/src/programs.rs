//! Execute stored programs and triggers (MVP).
use crate::{execute, ExecError, QueryResult};
use rusql_core::{
    ParameterMeta, PrivilegeStore, ProgramStore, Session, TableMeta, TriggerEvent, TriggerTiming,
};
use rusql_sql::{
    is_resignal_statement, parse_for_session, parse_procedure_statements, split_procedure_body,
    try_parse_signal, DeclareBodyError, HandlerCondition, HandlerKind, LocalHandlerDecl,
    ProcedureBodyStmt, SignalInfo, StoredProgramStmt, PROCEDURE_MAX_LOOP_ITERATIONS,
};
use rusql_storage::{Row, StorageEngine};
use std::collections::HashMap;

fn bind_function_schema(schema: &mut String, session: &Session) {
    if schema.eq_ignore_ascii_case(rusql_core::DEFAULT_SCHEMA) {
        *schema = session.database.clone();
    }
}

pub fn apply_before_insert_triggers(
    session: &Session,
    _table: &str,
    meta: &TableMeta,
    row: &mut Row,
) -> Result<(), ExecError> {
    apply_before_row_triggers(session, meta, TriggerEvent::Insert, None, Some(row))
}

pub fn apply_before_update_triggers(
    session: &Session,
    meta: &TableMeta,
    old_row: &Row,
    new_row: &mut Row,
) -> Result<(), ExecError> {
    apply_before_row_triggers(
        session,
        meta,
        TriggerEvent::Update,
        Some(old_row),
        Some(new_row),
    )
}

pub fn apply_before_delete_triggers(
    session: &Session,
    meta: &TableMeta,
    old_row: &Row,
) -> Result<(), ExecError> {
    apply_before_row_triggers(session, meta, TriggerEvent::Delete, Some(old_row), None)
}

pub fn apply_after_insert_triggers<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    meta: &TableMeta,
    new_row: &Row,
    privileges: Option<&PrivilegeStore>,
) -> Result<(), ExecError> {
    let placeholder_old: Row = vec![String::new(); meta.columns.len()];
    apply_after_triggers(
        engine,
        session,
        RowTriggerCtx {
            meta,
            old_row: &placeholder_old,
            new_row: Some(new_row),
        },
        TriggerEvent::Insert,
        privileges,
    )
}

struct RowTriggerCtx<'a> {
    meta: &'a TableMeta,
    old_row: &'a Row,
    new_row: Option<&'a Row>,
}

pub fn apply_after_update_triggers<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    meta: &TableMeta,
    old_row: &Row,
    new_row: &Row,
    privileges: Option<&PrivilegeStore>,
) -> Result<(), ExecError> {
    apply_after_triggers(
        engine,
        session,
        RowTriggerCtx {
            meta,
            old_row,
            new_row: Some(new_row),
        },
        TriggerEvent::Update,
        privileges,
    )
}

pub fn apply_after_delete_triggers<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    meta: &TableMeta,
    old_row: &Row,
    privileges: Option<&PrivilegeStore>,
) -> Result<(), ExecError> {
    apply_after_triggers(
        engine,
        session,
        RowTriggerCtx {
            meta,
            old_row,
            new_row: None,
        },
        TriggerEvent::Delete,
        privileges,
    )
}

fn apply_before_row_triggers(
    session: &Session,
    meta: &TableMeta,
    event: TriggerEvent,
    old_row: Option<&Row>,
    mut new_row: Option<&mut Row>,
) -> Result<(), ExecError> {
    let triggers =
        session
            .catalog
            .triggers_for_table(&meta.schema, &meta.name, TriggerTiming::Before, event);
    for trigger in triggers {
        for stmt in &trigger.body {
            let upper = stmt.to_ascii_uppercase();
            if upper.starts_with("SET NEW.") {
                let row = new_row.as_deref_mut().ok_or_else(|| {
                    ExecError::Message(rusql_i18n::messages::unsupported_program_body(stmt))
                })?;
                apply_set_new(stmt, meta, row)?;
            } else if let Some(old) = old_row {
                let sql = substitute_old_new(stmt, meta, old, new_row.as_deref())?;
                if let Some(signal) = try_parse_signal(&sql) {
                    return Err(exec_error_from_signal(signal));
                }
                return Err(ExecError::Message(
                    rusql_i18n::messages::unsupported_program_body(stmt),
                ));
            } else if let Some(signal) = try_parse_signal(stmt) {
                return Err(exec_error_from_signal(signal));
            } else {
                return Err(ExecError::Message(
                    rusql_i18n::messages::unsupported_program_body(stmt),
                ));
            }
        }
    }
    Ok(())
}

fn apply_after_triggers<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    ctx: RowTriggerCtx<'_>,
    event: TriggerEvent,
    privileges: Option<&PrivilegeStore>,
) -> Result<(), ExecError> {
    let triggers: Vec<_> = session
        .catalog
        .triggers_for_table(
            &ctx.meta.schema,
            &ctx.meta.name,
            TriggerTiming::After,
            event,
        )
        .into_iter()
        .cloned()
        .collect();
    for trigger in triggers {
        for stmt in trigger.body {
            let sql = substitute_old_new(&stmt, ctx.meta, ctx.old_row, ctx.new_row)?;
            let stmts = parse_for_session(&sql, &session.user, &session.host)
                .map_err(|e| ExecError::Message(e.to_string()))?;
            let plans = rusql_planner::plan(session, stmts);
            execute(engine, session, &plans, privileges)?;
        }
    }
    Ok(())
}

fn substitute_old_new(
    stmt: &str,
    meta: &TableMeta,
    old_row: &Row,
    new_row: Option<&Row>,
) -> Result<String, ExecError> {
    let mut out = stmt.to_string();
    for (idx, col) in meta.columns.iter().enumerate() {
        let old_val = old_row.get(idx).map(String::as_str).unwrap_or("");
        replace_row_ref(&mut out, "OLD", &col.name, &quote_sql_string(old_val));
        if let Some(nr) = new_row {
            let new_val = nr.get(idx).map(String::as_str).unwrap_or("");
            replace_row_ref(&mut out, "NEW", &col.name, &quote_sql_string(new_val));
        }
    }
    Ok(out)
}

fn replace_row_ref(out: &mut String, prefix: &str, column: &str, replacement: &str) {
    let pattern = format!("{prefix}.{column}");
    let mut i = 0;
    while i + pattern.len() <= out.len() {
        if out[i..i + pattern.len()].eq_ignore_ascii_case(&pattern) {
            out.replace_range(i..i + pattern.len(), replacement);
            i += replacement.len();
        } else {
            i += 1;
        }
    }
}

fn quote_sql_string(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn apply_set_new(stmt: &str, meta: &TableMeta, row: &mut Row) -> Result<(), ExecError> {
    let rest = stmt.get(4..).unwrap_or("").trim();
    let parts: Vec<&str> = rest.splitn(2, '=').collect();
    if parts.len() != 2 {
        return Err(ExecError::Message(
            rusql_i18n::messages::unsupported_program_body(stmt),
        ));
    }
    let col = parts[0]
        .trim()
        .strip_prefix("NEW.")
        .ok_or_else(|| ExecError::Message(rusql_i18n::messages::unsupported_program_body(stmt)))?;
    let value = strip_quotes(parts[1].trim());
    let idx = meta
        .columns
        .iter()
        .position(|c| c.name.eq_ignore_ascii_case(col))
        .ok_or_else(|| ExecError::Message(format!("column '{col}' not found")))?;
    if idx >= row.len() {
        return Err(ExecError::Message("column index out of range".into()));
    }
    row[idx] = value;
    Ok(())
}

fn strip_quotes(value: &str) -> String {
    if (value.starts_with('\'') && value.ends_with('\''))
        || (value.starts_with('"') && value.ends_with('"'))
    {
        value[1..value.len() - 1].to_string()
    } else {
        value.to_string()
    }
}

/// MySQL `ER_SP_ARG_NOT_VARIABLE`.
const ER_SP_ARG_NOT_VARIABLE: u16 = 1414;
/// MySQL `ER_SIGNAL_EXCEPTION` (default unhandled user-defined condition).
const ER_SIGNAL_EXCEPTION: u16 = 1644;
/// MySQL `ER_RESIGNAL_WHEN_HANDLER_NOT_ACTIVE`.
const ER_RESIGNAL_WHEN_HANDLER_NOT: u16 = 1645;
/// MySQL `ER_SP_UNDECLARED_VAR`.
const ER_SP_UNDECLARED_VAR: u16 = 1337;
/// MySQL `ER_SP_DUP_VAR`.
const ER_SP_DUP_VAR: u16 = 1338;
/// MySQL `ER_SP_LILABEL_MISMATCH`.
const ER_SP_UNDEFINED_LABEL: u16 = 1308;
/// MySQL `ER_SP_CURSOR_NOT_OPEN`.
const ER_SP_CURSOR_NOT_OPEN: u16 = 1325;
/// MySQL `ER_SP_CURSOR_ALREADY_OPEN`.
const ER_SP_CURSOR_ALREADY_OPEN: u16 = 1326;
/// MySQL `ER_SP_UNDECLARED_CURSOR`.
const ER_SP_UNDECLARED_CURSOR: u16 = 1328;
/// MySQL `ER_SP_FETCH_NO_DATA` (cursor end-of-data; catchable via NOT FOUND handler).
const ER_SP_FETCH_NO_DATA: u16 = 1329;

fn declare_body_error(err: DeclareBodyError) -> ExecError {
    match err {
        DeclareBodyError::MisplacedDeclare => ExecError::Mysql {
            code: ER_SP_UNDECLARED_VAR,
            message: rusql_i18n::messages::sp_misplaced_declare(),
        },
        DeclareBodyError::DuplicateVariable(name) => ExecError::Mysql {
            code: ER_SP_DUP_VAR,
            message: rusql_i18n::messages::sp_dup_var(&name),
        },
        DeclareBodyError::InvalidDeclare => ExecError::Mysql {
            code: ER_SP_UNDECLARED_VAR,
            message: rusql_i18n::messages::sp_invalid_declare(),
        },
    }
}

fn validate_procedure_body(body: &[String]) -> Result<(), ExecError> {
    let (_, _, handlers, statements) = split_procedure_body(body).map_err(declare_body_error)?;
    for handler in &handlers {
        parse_procedure_statements(&handler.body)
            .map_err(|_| ExecError::Message(rusql_i18n::messages::sp_invalid_control_flow()))?;
    }
    parse_procedure_statements(&statements)
        .map_err(|_| ExecError::Message(rusql_i18n::messages::sp_invalid_control_flow()))?;
    Ok(())
}

enum ProcFlow {
    Continue,
    Leave(String),
    /// `EXIT` handler finished — skip remaining statements in the current block.
    HandlerExit,
}

#[derive(Debug, Clone)]
enum ActiveHandlerCondition {
    Mysql { code: u16, message: String },
    Signal(SignalInfo),
}

struct ProcedureHandlerRuntime {
    /// Declared handlers in source order (search uses reverse).
    handlers: Vec<(HandlerKind, Vec<HandlerCondition>, Vec<ProcedureBodyStmt>)>,
    /// Set while a handler body runs (for `RESIGNAL`).
    active: Option<ActiveHandlerCondition>,
}

impl ProcedureHandlerRuntime {
    fn from_decls(decls: &[LocalHandlerDecl]) -> Result<Self, ExecError> {
        let mut handlers = Vec::with_capacity(decls.len());
        for decl in decls {
            let body = parse_procedure_statements(&decl.body)
                .map_err(|_| ExecError::Message(rusql_i18n::messages::sp_invalid_control_flow()))?;
            handlers.push((decl.kind, decl.conditions.clone(), body));
        }
        Ok(Self {
            handlers,
            active: None,
        })
    }

    fn handler_matches(condition: &HandlerCondition, err: &ExecError) -> bool {
        match (condition, err) {
            (HandlerCondition::NotFound, ExecError::Mysql { code, .. }) => {
                *code == ER_SP_FETCH_NO_DATA
            }
            (HandlerCondition::SqlException, ExecError::SpSignal { .. }) => true,
            (HandlerCondition::SqlException, ExecError::Mysql { code, .. }) => {
                !matches!(*code, ER_SP_FETCH_NO_DATA)
            }
            (HandlerCondition::SqlState(want), ExecError::SpSignal { sqlstate, .. }) => {
                sqlstate.eq_ignore_ascii_case(want)
            }
            (HandlerCondition::SqlState(_), ExecError::Mysql { .. }) => false,
            (HandlerCondition::MysqlErrno(want), ExecError::Mysql { code, .. }) => *code == *want,
            (HandlerCondition::MysqlErrno(want), ExecError::SpSignal { code, .. }) => {
                *code == *want
            }
            _ => false,
        }
    }

    fn find_handler(&self, err: &ExecError) -> Option<(HandlerKind, usize)> {
        for (idx, (kind, conditions, _)) in self.handlers.iter().enumerate().rev() {
            if conditions.iter().any(|c| Self::handler_matches(c, err)) {
                return Some((*kind, idx));
            }
        }
        None
    }

    fn remember_active(&mut self, err: &ExecError) {
        self.active = Some(match err {
            ExecError::SpSignal {
                code,
                sqlstate,
                message,
            } => ActiveHandlerCondition::Signal(SignalInfo {
                sqlstate: sqlstate.clone(),
                message_text: Some(message.clone()),
                mysql_errno: Some(*code),
            }),
            ExecError::Mysql { code, message } => ActiveHandlerCondition::Mysql {
                code: *code,
                message: message.clone(),
            },
            _ => return,
        });
    }

    fn clear_active(&mut self) {
        self.active = None;
    }

    fn resignal_error(&self) -> ExecError {
        match self.active.as_ref() {
            Some(ActiveHandlerCondition::Signal(info)) => exec_error_from_signal(info.clone()),
            Some(ActiveHandlerCondition::Mysql { code, message }) => ExecError::Mysql {
                code: *code,
                message: message.clone(),
            },
            None => ExecError::Mysql {
                code: ER_RESIGNAL_WHEN_HANDLER_NOT,
                message: rusql_i18n::messages::resignal_without_handler(),
            },
        }
    }
}

enum HandlerOutcome {
    Continue(QueryResult),
    Exit(QueryResult),
    Unhandled(ExecError),
}

fn sql_truthy(value: &str) -> bool {
    let v = value.trim();
    !(v.is_empty() || v == "0" || v.eq_ignore_ascii_case("NULL") || v.eq_ignore_ascii_case("false"))
}

fn eval_procedure_condition<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    condition: &str,
    ctx: &ProcedureExecCtx<'_>,
    privileges: Option<&PrivilegeStore>,
) -> Result<bool, ExecError> {
    let cond = substitute_locals_and_params(
        condition,
        ctx.locals,
        ctx.local_decl_names,
        ctx.params,
        ctx.param_values,
    );
    let sql = format!("SELECT IF({cond}, 1, 0)");
    let value = eval_scalar_select(engine, session, &sql, privileges)?;
    Ok(sql_truthy(&value))
}

fn dispatch_stmt_error<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    ctx: &mut ProcedureExecCtx<'_>,
    err: ExecError,
    privileges: Option<&PrivilegeStore>,
    break_labels: &[String],
) -> Result<(QueryResult, ProcFlow), ExecError> {
    match ctx.dispatch_handler(engine, session, err, privileges, break_labels)? {
        HandlerOutcome::Continue(last) => Ok((last, ProcFlow::Continue)),
        HandlerOutcome::Exit(last) => Ok((last, ProcFlow::HandlerExit)),
        HandlerOutcome::Unhandled(e) => Err(e),
    }
}

fn run_procedure_stmts_or_handle<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    stmts: &[ProcedureBodyStmt],
    ctx: &mut ProcedureExecCtx<'_>,
    privileges: Option<&PrivilegeStore>,
    break_labels: &[String],
) -> Result<(QueryResult, ProcFlow), ExecError> {
    match execute_procedure_stmts(engine, session, stmts, ctx, privileges, break_labels) {
        Ok(v) => Ok(v),
        Err(e) => dispatch_stmt_error(engine, session, ctx, e, privileges, break_labels),
    }
}

fn execute_procedure_stmts<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    stmts: &[ProcedureBodyStmt],
    ctx: &mut ProcedureExecCtx<'_>,
    privileges: Option<&PrivilegeStore>,
    break_labels: &[String],
) -> Result<(QueryResult, ProcFlow), ExecError> {
    let mut last = QueryResult::Ok { rows_affected: 0 };
    for stmt in stmts {
        match stmt {
            ProcedureBodyStmt::Sql(sql) => {
                match execute_procedure_statement(engine, session, sql, ctx, privileges) {
                    Ok(results) => {
                        for r in results {
                            last = r;
                        }
                    }
                    Err(e) => {
                        let (r, flow) =
                            dispatch_stmt_error(engine, session, ctx, e, privileges, break_labels)?;
                        last = r;
                        if matches!(flow, ProcFlow::HandlerExit) {
                            return Ok((last, flow));
                        }
                    }
                }
            }
            ProcedureBodyStmt::If {
                condition,
                then_stmts,
                elseifs,
                else_stmts,
            } => {
                let branch =
                    if eval_procedure_condition(engine, session, condition, ctx, privileges)? {
                        then_stmts.as_slice()
                    } else {
                        let mut picked: Option<&[ProcedureBodyStmt]> = None;
                        for (cond, body) in elseifs {
                            if eval_procedure_condition(engine, session, cond, ctx, privileges)? {
                                picked = Some(body.as_slice());
                                break;
                            }
                        }
                        picked.or(else_stmts.as_deref()).unwrap_or(&[])
                    };
                let (r, flow) = run_procedure_stmts_or_handle(
                    engine,
                    session,
                    branch,
                    ctx,
                    privileges,
                    break_labels,
                )?;
                last = r;
                if matches!(flow, ProcFlow::Leave(_) | ProcFlow::HandlerExit) {
                    return Ok((last, flow));
                }
            }
            ProcedureBodyStmt::While {
                label,
                condition,
                body,
            } => {
                let mut iterations = 0u32;
                while eval_procedure_condition(engine, session, condition, ctx, privileges)? {
                    iterations += 1;
                    if iterations > PROCEDURE_MAX_LOOP_ITERATIONS {
                        return Err(ExecError::Message(
                            rusql_i18n::messages::sp_loop_iteration_limit(),
                        ));
                    }
                    let mut labels: Vec<String> = break_labels.to_vec();
                    if let Some(l) = label {
                        labels.push(l.clone());
                    }
                    let (r, flow) = run_procedure_stmts_or_handle(
                        engine, session, body, ctx, privileges, &labels,
                    )?;
                    last = r;
                    match flow {
                        ProcFlow::Continue => {}
                        ProcFlow::HandlerExit => return Ok((last, flow)),
                        ProcFlow::Leave(l) => {
                            if label.as_ref().is_some_and(|x| x.eq_ignore_ascii_case(&l)) {
                                break;
                            }
                            return Ok((last, ProcFlow::Leave(l)));
                        }
                    }
                }
            }
            ProcedureBodyStmt::Loop { label, body } => {
                let mut iterations = 0u32;
                loop {
                    iterations += 1;
                    if iterations > PROCEDURE_MAX_LOOP_ITERATIONS {
                        return Err(ExecError::Message(
                            rusql_i18n::messages::sp_loop_iteration_limit(),
                        ));
                    }
                    let mut labels: Vec<String> = break_labels.to_vec();
                    if let Some(l) = label {
                        labels.push(l.clone());
                    }
                    let (r, flow) = run_procedure_stmts_or_handle(
                        engine, session, body, ctx, privileges, &labels,
                    )?;
                    last = r;
                    match flow {
                        ProcFlow::Continue => {}
                        ProcFlow::HandlerExit => return Ok((last, flow)),
                        ProcFlow::Leave(l) => {
                            if label.as_ref().is_some_and(|x| x.eq_ignore_ascii_case(&l)) {
                                break;
                            }
                            return Ok((last, ProcFlow::Leave(l)));
                        }
                    }
                }
            }
            ProcedureBodyStmt::Leave { label } => {
                if break_labels.iter().any(|l| l.eq_ignore_ascii_case(label)) {
                    return Ok((last, ProcFlow::Leave(label.clone())));
                }
                return Err(ExecError::Mysql {
                    code: ER_SP_UNDEFINED_LABEL,
                    message: rusql_i18n::messages::sp_undefined_label(label),
                });
            }
            ProcedureBodyStmt::OpenCursor { name } => {
                let key = local_var_key(name);
                let select_sql =
                    ctx.cursor_runtime
                        .declared
                        .get(&key)
                        .ok_or_else(|| ExecError::Mysql {
                            code: ER_SP_UNDECLARED_CURSOR,
                            message: rusql_i18n::messages::sp_undeclared_cursor(name),
                        })?;
                let query = substitute_locals_and_params(
                    select_sql,
                    ctx.locals,
                    ctx.local_decl_names,
                    ctx.params,
                    ctx.param_values,
                );
                ctx.cursor_runtime
                    .open_cursor(engine, session, name, &query, privileges)?;
                last = QueryResult::Ok { rows_affected: 0 };
            }
            ProcedureBodyStmt::FetchCursor { name, into_vars } => {
                let assign = ProcedureAssignCtx {
                    local_decl_names: ctx.local_decl_names,
                    params: ctx.params,
                    param_values: ctx.param_values,
                };
                match ctx
                    .cursor_runtime
                    .fetch_into(name, into_vars, ctx.locals, assign, session)
                {
                    Ok(()) => {
                        last = QueryResult::Ok { rows_affected: 0 };
                    }
                    Err(e) => {
                        let (r, flow) =
                            dispatch_stmt_error(engine, session, ctx, e, privileges, break_labels)?;
                        last = r;
                        if matches!(flow, ProcFlow::HandlerExit) {
                            return Ok((last, flow));
                        }
                    }
                }
            }
            ProcedureBodyStmt::CloseCursor { name } => {
                ctx.cursor_runtime.close_cursor(name)?;
                last = QueryResult::Ok { rows_affected: 0 };
            }
        }
    }
    Ok((last, ProcFlow::Continue))
}

fn local_var_key(name: &str) -> String {
    name.trim_matches('`').to_ascii_lowercase()
}

fn sql_literal_for_local(value: &str) -> String {
    let v = value.trim();
    if v.eq_ignore_ascii_case("NULL") {
        return "NULL".to_string();
    }
    if v.starts_with('\'') || v.starts_with('"') {
        return v.to_string();
    }
    if v.chars()
        .all(|c| c.is_ascii_digit() || c == '.' || c == '-' || c == '+')
        && !v.is_empty()
    {
        return v.to_string();
    }
    quote_sql_string(v)
}

fn init_local_vars(
    declares: &[rusql_sql::LocalVarDecl],
) -> Result<HashMap<String, String>, ExecError> {
    let mut locals = HashMap::new();
    for decl in declares {
        let key = local_var_key(&decl.name);
        let default = decl
            .default_value
            .as_deref()
            .map(sql_literal_for_local)
            .unwrap_or_else(|| "NULL".to_string());
        if locals.insert(key, default).is_some() {
            return Err(ExecError::Mysql {
                code: ER_SP_DUP_VAR,
                message: rusql_i18n::messages::sp_dup_var(&decl.name),
            });
        }
    }
    Ok(locals)
}

fn is_declared_local(name: &str, local_decl_names: &[String]) -> bool {
    let key = local_var_key(name);
    local_decl_names.iter().any(|n| local_var_key(n) == key)
}

fn try_parse_local_set(sql: &str) -> Option<(String, String)> {
    let t = sql.trim().trim_end_matches(';').trim();
    let upper = t.to_ascii_uppercase();
    if !upper.starts_with("SET ") {
        return None;
    }
    let rest = t.get(4..)?.trim();
    let rest_upper = rest.to_ascii_uppercase();
    for prefix in [
        "SESSION ",
        "GLOBAL ",
        "NAMES ",
        "CHARACTER ",
        "CHARSET ",
        "TRANSACTION ",
        "@@",
        "@",
    ] {
        if rest_upper.starts_with(prefix) {
            return None;
        }
    }
    let eq = rest.find('=')?;
    let lhs = rest[..eq].trim();
    if lhs.is_empty() || lhs.contains('.') {
        return None;
    }
    let name = lhs.trim_matches('`').to_string();
    if name.is_empty() {
        return None;
    }
    Some((name, rest[eq + 1..].trim().to_string()))
}

fn try_parse_select_into(sql: &str) -> Option<(String, Vec<String>, String)> {
    let t = sql.trim().trim_end_matches(';').trim();
    let upper = t.to_ascii_uppercase();
    if !upper.starts_with("SELECT ") {
        return None;
    }
    let into_pos = upper.find(" INTO ")?;
    let select_expr = t[7..into_pos].trim();
    if select_expr.is_empty() {
        return None;
    }
    let mut tail = t[into_pos + 6..].trim();
    let tail_upper = tail.to_ascii_uppercase();
    let from_pos = tail_upper.find(" FROM ");
    let (vars_part, from_sql) = if let Some(fp) = from_pos {
        (tail[..fp].trim(), tail[fp + 6..].trim().to_string())
    } else {
        (tail, String::new())
    };
    tail = vars_part;
    if tail.is_empty() {
        return None;
    }
    let vars: Vec<String> = tail
        .split(',')
        .map(|v| v.trim().trim_matches('`').to_string())
        .filter(|v| !v.is_empty())
        .collect();
    if vars.is_empty() || vars.iter().any(|v| v.starts_with('@')) {
        return None;
    }
    let query = if from_sql.is_empty() {
        format!("SELECT {select_expr}")
    } else {
        format!("SELECT {select_expr} FROM {from_sql}")
    };
    Some((query, vars, select_expr.to_string()))
}

fn substitute_locals_and_params(
    sql: &str,
    locals: &HashMap<String, String>,
    local_decl_names: &[String],
    params: &[ParameterMeta],
    param_values: &[String],
) -> String {
    let mut pairs: Vec<(String, String)> = local_decl_names
        .iter()
        .filter_map(|name| {
            locals
                .get(&local_var_key(name))
                .map(|v| (name.clone(), sql_literal_for_local(v)))
        })
        .collect();
    for (p, a) in params.iter().zip(param_values.iter()) {
        pairs.push((p.name.clone(), a.clone()));
    }
    pairs.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
    let mut out = sql.to_string();
    for (name, value) in pairs {
        out = replace_ident(&out, &name, &value);
    }
    out
}

fn eval_scalar_select<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    sql: &str,
    privileges: Option<&PrivilegeStore>,
) -> Result<String, ExecError> {
    for r in execute_program_body_statement(engine, session, sql, privileges, None)? {
        if let QueryResult::Rows { rows, .. } = r {
            let Some(row) = rows.first() else {
                return Err(ExecError::Message(
                    rusql_i18n::messages::unsupported_program_body(sql),
                ));
            };
            let Some(cell) = row.first() else {
                return Err(ExecError::Message(
                    rusql_i18n::messages::unsupported_program_body(sql),
                ));
            };
            return Ok(cell.clone());
        }
    }
    Err(ExecError::Message(
        rusql_i18n::messages::unsupported_program_body(sql),
    ))
}

fn assign_local_or_param_out(
    name: &str,
    value: String,
    locals: &mut HashMap<String, String>,
    local_decl_names: &[String],
    params: &[ParameterMeta],
    param_values: &[String],
    session: &mut Session,
) -> Result<(), ExecError> {
    let key = local_var_key(name);
    if local_decl_names.iter().any(|n| local_var_key(n) == key) {
        locals.insert(key, value);
        return Ok(());
    }
    for (param, arg) in params.iter().zip(param_values.iter()) {
        if local_var_key(&param.name) != key {
            continue;
        }
        match parameter_mode(param) {
            "OUT" | "INOUT" => {
                if let Some(uv) = user_var_key_from_call_arg(arg) {
                    session
                        .user_vars
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .insert(uv, value);
                }
                return Ok(());
            }
            _ => {
                return Err(ExecError::Mysql {
                    code: ER_SP_UNDECLARED_VAR,
                    message: rusql_i18n::messages::sp_undeclared_var(name),
                });
            }
        }
    }
    Err(ExecError::Mysql {
        code: ER_SP_UNDECLARED_VAR,
        message: rusql_i18n::messages::sp_undeclared_var(name),
    })
}

struct OpenCursorState {
    name: String,
    rows: Vec<Vec<String>>,
    next_index: usize,
}

struct ProcedureCursorRuntime {
    declared: HashMap<String, String>,
    open: Option<OpenCursorState>,
}

impl ProcedureCursorRuntime {
    fn from_decls(decls: &[rusql_sql::LocalCursorDecl]) -> Self {
        let mut declared = HashMap::new();
        for d in decls {
            declared.insert(local_var_key(&d.name), d.select_sql.clone());
        }
        Self {
            declared,
            open: None,
        }
    }

    fn open_cursor<E: StorageEngine>(
        &mut self,
        engine: &mut E,
        session: &mut Session,
        name: &str,
        query: &str,
        privileges: Option<&PrivilegeStore>,
    ) -> Result<(), ExecError> {
        let key = local_var_key(name);
        if !self.declared.contains_key(&key) {
            return Err(ExecError::Mysql {
                code: ER_SP_UNDECLARED_CURSOR,
                message: rusql_i18n::messages::sp_undeclared_cursor(name),
            });
        }
        if self.open.is_some() {
            return Err(ExecError::Mysql {
                code: ER_SP_CURSOR_ALREADY_OPEN,
                message: rusql_i18n::messages::sp_cursor_already_open(),
            });
        }
        let rows = fetch_query_rows(engine, session, query, privileges)?;
        self.open = Some(OpenCursorState {
            name: key,
            rows,
            next_index: 0,
        });
        Ok(())
    }

    fn fetch_into(
        &mut self,
        name: &str,
        into_vars: &[String],
        locals: &mut HashMap<String, String>,
        assign: ProcedureAssignCtx<'_>,
        session: &mut Session,
    ) -> Result<(), ExecError> {
        let key = local_var_key(name);
        let Some(open) = self.open.as_mut() else {
            return Err(ExecError::Mysql {
                code: ER_SP_CURSOR_NOT_OPEN,
                message: rusql_i18n::messages::sp_cursor_not_open(),
            });
        };
        if open.name != key {
            return Err(ExecError::Mysql {
                code: ER_SP_CURSOR_NOT_OPEN,
                message: rusql_i18n::messages::sp_cursor_not_open(),
            });
        }
        let Some(row) = open.rows.get(open.next_index).cloned() else {
            return Err(ExecError::Mysql {
                code: ER_SP_FETCH_NO_DATA,
                message: rusql_i18n::messages::sp_fetch_no_data(),
            });
        };
        open.next_index += 1;
        if row.len() != into_vars.len() {
            return Err(ExecError::Message(
                rusql_i18n::messages::unsupported_program_body("FETCH"),
            ));
        }
        for (var, val) in into_vars.iter().zip(row.iter()) {
            assign_procedure_target(
                var,
                val.clone(),
                locals,
                assign.local_decl_names,
                assign.params,
                assign.param_values,
                session,
            )?;
        }
        Ok(())
    }

    fn close_cursor(&mut self, name: &str) -> Result<(), ExecError> {
        let key = local_var_key(name);
        let Some(open) = &self.open else {
            return Err(ExecError::Mysql {
                code: ER_SP_CURSOR_NOT_OPEN,
                message: rusql_i18n::messages::sp_cursor_not_open(),
            });
        };
        if open.name != key {
            return Err(ExecError::Mysql {
                code: ER_SP_CURSOR_NOT_OPEN,
                message: rusql_i18n::messages::sp_cursor_not_open(),
            });
        }
        self.open = None;
        Ok(())
    }
}

fn fetch_query_rows<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    sql: &str,
    privileges: Option<&PrivilegeStore>,
) -> Result<Vec<Vec<String>>, ExecError> {
    let mut rows = Vec::new();
    for r in execute_program_body_statement(engine, session, sql, privileges, None)? {
        if let QueryResult::Rows { rows: batch, .. } = r {
            rows.extend(batch);
        }
    }
    Ok(rows)
}

fn assign_procedure_target(
    name: &str,
    value: String,
    locals: &mut HashMap<String, String>,
    local_decl_names: &[String],
    params: &[ParameterMeta],
    param_values: &[String],
    session: &mut Session,
) -> Result<(), ExecError> {
    if is_declared_local(name, local_decl_names) {
        locals.insert(local_var_key(name), value);
        return Ok(());
    }
    assign_local_or_param_out(
        name,
        value,
        locals,
        local_decl_names,
        params,
        param_values,
        session,
    )
}

struct ProcedureAssignCtx<'a> {
    local_decl_names: &'a [String],
    params: &'a [ParameterMeta],
    param_values: &'a [String],
}

struct ProcedureExecCtx<'a> {
    locals: &'a mut HashMap<String, String>,
    local_decl_names: &'a [String],
    params: &'a [ParameterMeta],
    param_values: &'a [String],
    cursor_runtime: &'a mut ProcedureCursorRuntime,
    handler_runtime: &'a mut ProcedureHandlerRuntime,
}

impl<'a> ProcedureExecCtx<'a> {
    fn dispatch_handler<E: StorageEngine>(
        &mut self,
        engine: &mut E,
        session: &mut Session,
        err: ExecError,
        privileges: Option<&PrivilegeStore>,
        break_labels: &[String],
    ) -> Result<HandlerOutcome, ExecError> {
        let Some((kind, idx)) = self.handler_runtime.find_handler(&err) else {
            return Ok(HandlerOutcome::Unhandled(err));
        };
        self.handler_runtime.remember_active(&err);
        let body = self.handler_runtime.handlers[idx].2.clone();
        let dispatch_result =
            execute_procedure_stmts(engine, session, &body, self, privileges, break_labels);
        self.handler_runtime.clear_active();
        let (last, flow) = match dispatch_result {
            Ok(v) => v,
            Err(inner) => {
                return self.dispatch_handler(engine, session, inner, privileges, break_labels);
            }
        };
        if matches!(flow, ProcFlow::HandlerExit) {
            return Ok(HandlerOutcome::Exit(last));
        }
        match kind {
            HandlerKind::Continue => Ok(HandlerOutcome::Continue(last)),
            HandlerKind::Exit => Ok(HandlerOutcome::Exit(last)),
        }
    }
}

fn execute_procedure_statement<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    sql: &str,
    ctx: &mut ProcedureExecCtx<'_>,
    privileges: Option<&PrivilegeStore>,
) -> Result<Vec<QueryResult>, ExecError> {
    if let Some((name, rhs)) = try_parse_local_set(sql) {
        if is_declared_local(&name, ctx.local_decl_names) {
            let rhs_sql = substitute_locals_and_params(
                &rhs,
                ctx.locals,
                ctx.local_decl_names,
                ctx.params,
                ctx.param_values,
            );
            let eval_sql = format!("SELECT {rhs_sql}");
            let value = eval_scalar_select(engine, session, &eval_sql, privileges)?;
            ctx.locals.insert(local_var_key(&name), value);
            return Ok(vec![QueryResult::Ok { rows_affected: 0 }]);
        }
    }
    if let Some((query, into_vars, _)) = try_parse_select_into(sql) {
        let query = substitute_locals_and_params(
            &query,
            ctx.locals,
            ctx.local_decl_names,
            ctx.params,
            ctx.param_values,
        );
        let results = execute_program_body_statement(engine, session, &query, privileges, None)?;
        let mut row: Option<Vec<String>> = None;
        for r in results {
            if let QueryResult::Rows { rows, .. } = r {
                row = rows.into_iter().next();
                break;
            }
        }
        let Some(row) = row else {
            return Err(ExecError::Message(
                rusql_i18n::messages::unsupported_program_body(sql),
            ));
        };
        if row.len() != into_vars.len() {
            return Err(ExecError::Message(
                rusql_i18n::messages::unsupported_program_body(sql),
            ));
        }
        for (var, val) in into_vars.iter().zip(row.iter()) {
            assign_procedure_target(
                var,
                val.clone(),
                ctx.locals,
                ctx.local_decl_names,
                ctx.params,
                ctx.param_values,
                session,
            )?;
        }
        return Ok(vec![QueryResult::Ok { rows_affected: 0 }]);
    }
    let sql = substitute_in_params(sql, ctx.params, ctx.param_values);
    let sql = substitute_locals_and_params(
        &sql,
        ctx.locals,
        ctx.local_decl_names,
        ctx.params,
        ctx.param_values,
    );
    execute_program_body_statement(engine, session, &sql, privileges, Some(ctx.handler_runtime))
}

fn exec_error_from_signal(info: rusql_sql::SignalInfo) -> ExecError {
    let code = info.mysql_errno.unwrap_or(ER_SIGNAL_EXCEPTION);
    let message = info
        .message_text
        .unwrap_or_else(rusql_i18n::messages::signal_unhandled);
    ExecError::SpSignal {
        code,
        sqlstate: info.sqlstate,
        message,
    }
}

fn execute_program_body_statement<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    sql: &str,
    privileges: Option<&PrivilegeStore>,
    handler: Option<&mut ProcedureHandlerRuntime>,
) -> Result<Vec<QueryResult>, ExecError> {
    if let Some(signal) = try_parse_signal(sql) {
        return Err(exec_error_from_signal(signal));
    }
    if is_resignal_statement(sql) {
        if let Some(h) = handler {
            if h.active.is_some() {
                return Err(h.resignal_error());
            }
        }
        return Err(ExecError::Mysql {
            code: ER_RESIGNAL_WHEN_HANDLER_NOT,
            message: rusql_i18n::messages::resignal_without_handler(),
        });
    }
    let stmts = parse_for_session(sql, &session.user, &session.host)
        .map_err(|e| ExecError::Message(e.to_string()))?;
    let plans = rusql_planner::plan(session, stmts);
    execute(engine, session, &plans, privileges)
}

fn parameter_mode(meta: &ParameterMeta) -> &str {
    if meta.mode.is_empty() {
        "IN"
    } else {
        meta.mode.as_str()
    }
}

/// `CALL` args for `OUT`/`INOUT` must be user variables (`@name`).
fn is_call_user_variable(arg: &str) -> bool {
    let arg = arg.trim();
    if !arg.starts_with('@') || arg.starts_with("@@") {
        return false;
    }
    let name = arg.trim_start_matches('@').trim();
    !name.is_empty()
        && name
            .trim_matches('`')
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

fn user_var_key_from_call_arg(arg: &str) -> Option<String> {
    if !is_call_user_variable(arg) {
        return None;
    }
    let raw = arg.trim().trim_start_matches('@').trim();
    let stripped = raw.trim_matches('`');
    Some(stripped.to_ascii_lowercase())
}

fn prepare_call_arguments(
    proc_name: &str,
    params: &[ParameterMeta],
    args: &[String],
    session: &mut Session,
) -> Result<Vec<String>, ExecError> {
    let mut subst = Vec::with_capacity(args.len());
    for (param, arg) in params.iter().zip(args.iter()) {
        match parameter_mode(param) {
            "IN" => subst.push(arg.clone()),
            "OUT" | "INOUT" => {
                if !is_call_user_variable(arg) {
                    return Err(ExecError::Mysql {
                        code: ER_SP_ARG_NOT_VARIABLE,
                        message: rusql_i18n::messages::procedure_out_inout_not_variable(proc_name),
                    });
                }
                if param.mode.eq_ignore_ascii_case("OUT") {
                    if let Some(key) = user_var_key_from_call_arg(arg) {
                        session
                            .user_vars
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .insert(key, String::new());
                    }
                }
                subst.push(arg.trim().to_string());
            }
            _ => subst.push(arg.clone()),
        }
    }
    Ok(subst)
}

fn substitute_in_params(sql: &str, params: &[ParameterMeta], args: &[String]) -> String {
    let mut pairs: Vec<(&str, &str)> = params
        .iter()
        .zip(args.iter())
        .map(|(p, a)| (p.name.as_str(), a.as_str()))
        .collect();
    pairs.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
    let mut out = sql.to_string();
    for (name, value) in pairs {
        out = replace_ident(&out, name, value);
    }
    out
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$'
}

fn replace_ident(sql: &str, name: &str, replacement: &str) -> String {
    let chars: Vec<(usize, char)> = sql.char_indices().collect();
    let mut out = String::with_capacity(sql.len());
    let mut idx = 0usize;
    let mut quote: Option<char> = None;
    while idx < chars.len() {
        let (byte_i, c) = chars[idx];
        if let Some(q) = quote {
            out.push(c);
            if c == q {
                quote = None;
            }
            idx += 1;
            continue;
        }
        if c == '\'' || c == '"' {
            quote = Some(c);
            out.push(c);
            idx += 1;
            continue;
        }
        if c == '@' {
            let start_byte = byte_i;
            idx += 1;
            if idx < chars.len() && chars[idx].1 == '@' {
                idx += 1;
            }
            if idx < chars.len() && chars[idx].1 == '`' {
                idx += 1;
                while idx < chars.len() && chars[idx].1 != '`' {
                    idx += 1;
                }
                if idx < chars.len() {
                    idx += 1;
                }
            } else {
                while idx < chars.len() && is_ident_char(chars[idx].1) {
                    idx += 1;
                }
            }
            let end_byte = if idx < chars.len() {
                chars[idx].0
            } else {
                sql.len()
            };
            out.push_str(&sql[start_byte..end_byte]);
            continue;
        }
        if c == '`' {
            idx += 1;
            let ident_start = if idx < chars.len() {
                chars[idx].0
            } else {
                sql.len()
            };
            while idx < chars.len() && chars[idx].1 != '`' {
                idx += 1;
            }
            let ident_end = if idx < chars.len() {
                chars[idx].0
            } else {
                sql.len()
            };
            if idx < chars.len() {
                idx += 1;
            }
            let ident = &sql[ident_start..ident_end];
            if ident.eq_ignore_ascii_case(name) {
                out.push_str(replacement);
            } else {
                out.push('`');
                out.push_str(ident);
                out.push('`');
            }
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' || c == '$' {
            let start_byte = byte_i;
            let mut end_idx = idx;
            while end_idx < chars.len() && is_ident_char(chars[end_idx].1) {
                end_idx += 1;
            }
            let end_byte = if end_idx < chars.len() {
                chars[end_idx].0
            } else {
                sql.len()
            };
            let ident = &sql[start_byte..end_byte];
            if ident.eq_ignore_ascii_case(name) {
                out.push_str(replacement);
            } else {
                out.push_str(ident);
            }
            idx = end_idx;
            continue;
        }
        out.push(c);
        idx += 1;
    }
    out
}

pub fn execute_stored_program<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    store: &mut ProgramStore,
    stmt: StoredProgramStmt,
    privileges: Option<&PrivilegeStore>,
) -> Result<QueryResult, ExecError> {
    match stmt {
        StoredProgramStmt::CreateProcedure(meta) => {
            validate_procedure_body(&meta.body)?;
            store
                .create_procedure(meta.clone())
                .map_err(ExecError::Message)?;
            session.catalog.create_procedure(meta);
            Ok(QueryResult::Ok { rows_affected: 0 })
        }
        StoredProgramStmt::CreateFunction(mut meta) => {
            bind_function_schema(&mut meta.schema, session);
            store
                .create_function(meta.clone())
                .map_err(ExecError::Message)?;
            session.catalog.create_function(meta);
            Ok(QueryResult::Ok { rows_affected: 0 })
        }
        StoredProgramStmt::DropProcedure {
            schema,
            name,
            if_exists,
        } => match store.drop_procedure(&schema, &name) {
            Ok(()) => {
                session.catalog.drop_procedure(&schema, &name);
                Ok(QueryResult::Ok { rows_affected: 0 })
            }
            Err(_) if if_exists => Ok(QueryResult::Ok { rows_affected: 0 }),
            Err(e) => Err(ExecError::Message(e)),
        },
        StoredProgramStmt::DropFunction {
            mut schema,
            name,
            if_exists,
        } => {
            bind_function_schema(&mut schema, session);
            match store.drop_function(&schema, &name) {
                Ok(()) => {
                    session.catalog.drop_function(&schema, &name);
                    Ok(QueryResult::Ok { rows_affected: 0 })
                }
                Err(_) if if_exists => Ok(QueryResult::Ok { rows_affected: 0 }),
                Err(_) => Err(ExecError::Mysql {
                    code: 1305,
                    message: rusql_i18n::messages::function_not_found(&format!("{schema}.{name}")),
                }),
            }
        }
        StoredProgramStmt::CreateTrigger(meta) => {
            store
                .create_trigger(meta.clone())
                .map_err(ExecError::Message)?;
            session.catalog.create_trigger(meta);
            Ok(QueryResult::Ok { rows_affected: 0 })
        }
        StoredProgramStmt::DropTrigger {
            schema,
            name,
            if_exists,
        } => match store.drop_trigger_by_name(&schema, &name) {
            Ok(()) => {
                session.catalog.drop_trigger(&schema, &name);
                Ok(QueryResult::Ok { rows_affected: 0 })
            }
            Err(_) if if_exists => {
                session.catalog.drop_trigger(&schema, &name);
                Ok(QueryResult::Ok { rows_affected: 0 })
            }
            Err(e) => Err(ExecError::Message(e)),
        },
        StoredProgramStmt::CreateEvent {
            mut meta,
            if_not_exists,
        } => {
            if meta
                .definer
                .as_deref()
                .map_or(true, |d| d.eq_ignore_ascii_case("CURRENT_USER"))
            {
                meta.definer = Some(format!("{}@{}", session.user, session.host));
            }
            if meta.on_completion.is_none() {
                meta.on_completion = Some("NOT PRESERVE".to_string());
            }
            match store.create_event(meta.clone()) {
                Ok(()) => {
                    session.catalog.create_event(meta);
                    Ok(QueryResult::Ok { rows_affected: 0 })
                }
                Err(_) if if_not_exists => Ok(QueryResult::Ok { rows_affected: 0 }),
                Err(_) => Err(ExecError::Mysql {
                    code: 1537,
                    message: rusql_i18n::messages::event_exists(&meta.name),
                }),
            }
        }
        StoredProgramStmt::DropEvent {
            schema,
            name,
            if_exists,
        } => match store.drop_event(&schema, &name) {
            Ok(()) => {
                session.catalog.drop_event(&schema, &name);
                Ok(QueryResult::Ok { rows_affected: 0 })
            }
            Err(_) if if_exists => Ok(QueryResult::Ok { rows_affected: 0 }),
            Err(_) => Err(ExecError::Mysql {
                code: 1539,
                message: rusql_i18n::messages::event_not_found(&name),
            }),
        },
        StoredProgramStmt::AlterEvent {
            schema,
            name,
            schedule_type,
            execute_at,
            interval_value,
            interval_field,
            status,
            rename_schema,
            rename_name,
            body,
            starts,
            ends,
            definer,
            on_completion,
            comment,
            disable_on_slave,
        } => {
            let mut meta =
                store
                    .get_event(&schema, &name)
                    .cloned()
                    .ok_or_else(|| ExecError::Mysql {
                        code: 1539,
                        message: rusql_i18n::messages::event_not_found(&name),
                    })?;
            if let Some(schedule_type) = schedule_type {
                meta.schedule_type = schedule_type;
                meta.execute_at = execute_at;
                meta.interval_value = interval_value;
                meta.interval_field = interval_field;
            }
            if let Some(status) = status {
                meta.status = status;
            }
            if let Some(disable_on_slave) = disable_on_slave {
                meta.disable_on_slave = disable_on_slave;
            }
            if let Some(body) = body {
                meta.body = body;
            }
            if let Some(starts) = starts {
                meta.starts = Some(starts);
            }
            if let Some(ends) = ends {
                meta.ends = Some(ends);
            }
            if let Some(definer) = definer {
                if definer.eq_ignore_ascii_case("CURRENT_USER") {
                    meta.definer = Some(format!("{}@{}", session.user, session.host));
                } else {
                    meta.definer = Some(definer);
                }
            }
            if let Some(on_completion) = on_completion {
                meta.on_completion = Some(on_completion);
            }
            if let Some(comment) = comment {
                meta.comment = if comment.is_empty() {
                    None
                } else {
                    Some(comment)
                };
            }
            let old_schema = schema;
            let old_name = name;
            if let (Some(new_schema), Some(new_name)) = (rename_schema, rename_name) {
                let same = new_schema.eq_ignore_ascii_case(&old_schema)
                    && new_name.eq_ignore_ascii_case(&old_name);
                if !same && store.get_event(&new_schema, &new_name).is_some() {
                    return Err(ExecError::Mysql {
                        code: 1537,
                        message: rusql_i18n::messages::event_exists(&new_name),
                    });
                }
                store
                    .drop_event(&old_schema, &old_name)
                    .map_err(ExecError::Message)?;
                session.catalog.drop_event(&old_schema, &old_name);
                meta.schema = new_schema;
                meta.name = new_name;
            }
            store.put_event(meta.clone());
            session.catalog.create_event(meta);
            Ok(QueryResult::Ok { rows_affected: 0 })
        }
        StoredProgramStmt::Call { schema, name, args } => {
            let proc = store
                .get_procedure(&schema, &name)
                .ok_or_else(|| {
                    let qualified = if schema.is_empty() {
                        name.clone()
                    } else {
                        format!("{schema}.{name}")
                    };
                    ExecError::Mysql {
                        code: 1305,
                        message: rusql_i18n::messages::call_no_such_procedure(&qualified),
                    }
                })?
                .clone();
            if proc.parameters.len() != args.len() {
                return Err(ExecError::Mysql {
                    code: 1318,
                    message: rusql_i18n::messages::procedure_wrong_arg_count(
                        &name,
                        proc.parameters.len(),
                        args.len(),
                    ),
                });
            }
            let subst_args = prepare_call_arguments(&name, &proc.parameters, &args, session)?;
            let (declares, cursor_decls, handler_decls, statements) =
                split_procedure_body(&proc.body).map_err(declare_body_error)?;
            let local_decl_names: Vec<String> = declares.iter().map(|d| d.name.clone()).collect();
            let mut locals = init_local_vars(&declares)?;
            let mut cursor_runtime = ProcedureCursorRuntime::from_decls(&cursor_decls);
            let mut handler_runtime = ProcedureHandlerRuntime::from_decls(&handler_decls)?;
            let mut exec_ctx = ProcedureExecCtx {
                locals: &mut locals,
                local_decl_names: &local_decl_names,
                params: &proc.parameters,
                param_values: &subst_args,
                cursor_runtime: &mut cursor_runtime,
                handler_runtime: &mut handler_runtime,
            };
            let parsed = parse_procedure_statements(&statements)
                .map_err(|_| ExecError::Message(rusql_i18n::messages::sp_invalid_control_flow()))?;
            let (last, flow) = run_procedure_stmts_or_handle(
                engine,
                session,
                &parsed,
                &mut exec_ctx,
                privileges,
                &[],
            )?;
            if let ProcFlow::Leave(label) = flow {
                return Err(ExecError::Mysql {
                    code: ER_SP_UNDEFINED_LABEL,
                    message: rusql_i18n::messages::sp_undefined_label(&label),
                });
            }
            Ok(last)
        }
    }
}

/// UTC `YYYY-MM-DD HH:MM:SS` used to decide whether an `AT` event is due (M104).
pub fn utc_now_stamp() -> String {
    crate::expr::now_string(None)
}

fn event_is_due(meta: &rusql_core::EventMeta, now: &str) -> bool {
    if !meta.scheduler_enabled() {
        return false;
    }
    if meta.schedule_type.eq_ignore_ascii_case("ONE TIME") {
        let Some(at) = meta.execute_at.as_deref() else {
            return false;
        };
        return at <= now;
    }
    if !meta.schedule_type.eq_ignore_ascii_case("RECURRING") {
        return false;
    }
    if meta.starts.as_deref().is_some_and(|starts| now < starts) {
        return false;
    }
    if meta.ends.as_deref().is_some_and(|ends| now > ends) {
        return false;
    }
    let Some(value) = meta.interval_value.as_deref() else {
        return false;
    };
    let Some(field) = meta.interval_field.as_deref() else {
        return false;
    };
    match meta.last_executed.as_deref() {
        None => true,
        Some(last) => crate::expr::add_schedule_interval(last, value, field)
            .is_some_and(|next| next.as_str() <= now),
    }
}

fn execute_event_body<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    sql: &str,
    privileges: Option<&PrivilegeStore>,
) -> Result<(), ExecError> {
    execute_program_body_statement(engine, session, sql, privileges, None)?;
    Ok(())
}

/// Run due ENABLED events: one-time `AT` (then drop) and recurring `EVERY` (keep + watermark).
///
/// `DO` errors leave the catalog row in place and do not fail the caller.
pub fn run_due_events<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    store: &mut ProgramStore,
    privileges: Option<&PrivilegeStore>,
    now: &str,
) -> Result<(), ExecError> {
    let due: Vec<_> = store
        .events
        .values()
        .filter(|meta| event_is_due(meta, now))
        .cloned()
        .collect();
    for mut meta in due {
        match execute_event_body(engine, session, &meta.body, privileges) {
            Ok(()) => {
                if meta.schedule_type.eq_ignore_ascii_case("ONE TIME") {
                    let preserve = meta
                        .on_completion
                        .as_deref()
                        .is_some_and(|c| c.eq_ignore_ascii_case("PRESERVE"));
                    if preserve {
                        meta.status = "DISABLED".to_string();
                        store.put_event(meta.clone());
                        session.catalog.create_event(meta);
                    } else {
                        let _ = store.drop_event(&meta.schema, &meta.name);
                        session.catalog.drop_event(&meta.schema, &meta.name);
                    }
                } else {
                    meta.last_executed = Some(now.to_string());
                    store.put_event(meta.clone());
                    session.catalog.create_event(meta);
                }
            }
            Err(_) => {
                // Keep the row so a later COM_QUERY can retry; do not fail the client.
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusql_core::{ColumnDef, TriggerMeta, DEFAULT_SCHEMA};
    use rusql_storage::HeapEngine;

    #[test]
    fn before_insert_trigger_sets_column() {
        let mut session = Session::new(1, "root");
        let meta = TableMeta {
            name: "t".into(),
            schema: DEFAULT_SCHEMA.into(),
            columns: vec![
                ColumnDef::new("id", "INT"),
                ColumnDef::new("status", "VARCHAR(16)"),
            ],
            auto_increment_next: None,
            ..Default::default()
        };
        session.catalog.create_table(meta.clone());
        session.catalog.create_trigger(TriggerMeta {
            schema: DEFAULT_SCHEMA.into(),
            table: "t".into(),
            name: "tr".into(),
            timing: TriggerTiming::Before,
            event: TriggerEvent::Insert,
            body: vec!["SET NEW.status = 'active'".into()],
        });
        let mut row = vec!["1".into(), "".into()];
        apply_before_insert_triggers(&session, "t", &meta, &mut row).unwrap();
        assert_eq!(row[1], "active");
    }

    #[test]
    fn call_procedure_inserts_row() {
        use rusql_sql::try_parse_stored_program;
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();
        engine
            .create_table(TableMeta {
                name: "t".into(),
                schema: DEFAULT_SCHEMA.into(),
                columns: vec![ColumnDef::new("id", "INT")],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
        session.catalog.create_table(TableMeta {
            name: "t".into(),
            schema: DEFAULT_SCHEMA.into(),
            columns: vec![ColumnDef::new("id", "INT")],
            auto_increment_next: None,
            ..Default::default()
        });
        let create =
            try_parse_stored_program("CREATE PROCEDURE p() BEGIN INSERT INTO t VALUES (42); END")
                .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create, None).unwrap();
        let call = try_parse_stored_program("CALL p()").unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, call, None).unwrap();
        assert_eq!(engine.scan("t").unwrap(), vec![vec!["42".to_string()]]);
    }

    #[test]
    fn procedure_in_param_call_returns_literal() {
        use rusql_sql::{parse, try_parse_stored_program};
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();
        let create =
            try_parse_stored_program("CREATE PROCEDURE gap_p(IN x INT) BEGIN SELECT x; END")
                .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create, None).unwrap();
        let created = store.get_procedure("rusql", "gap_p").unwrap();
        assert_eq!(created.parameters.len(), 1);
        assert_eq!(created.parameters[0].name, "x");

        let call = try_parse_stored_program("CALL gap_p(3)").unwrap();
        let result =
            execute_stored_program(&mut engine, &mut session, &mut store, call, None).unwrap();
        let QueryResult::Rows { rows, .. } = result else {
            panic!("expected rows, got {result:?}");
        };
        assert_eq!(rows, vec![vec!["3".to_string()]]);

        let mismatch = try_parse_stored_program("CALL gap_p()").unwrap();
        match execute_stored_program(&mut engine, &mut session, &mut store, mismatch, None) {
            Err(ExecError::Mysql { code, .. }) => assert_eq!(code, 1318),
            other => panic!("expected errno 1318, got {other:?}"),
        }

        let plans = rusql_planner::plan(&session, parse("SHOW CREATE PROCEDURE gap_p").unwrap());
        let shown = execute(&mut engine, &mut session, &plans, None).unwrap();
        let QueryResult::Rows { rows, .. } = &shown[0] else {
            panic!("expected SHOW CREATE rows");
        };
        assert!(
            rows[0][2].contains("IN x INT"),
            "SHOW CREATE PROCEDURE must include IN x INT, got {}",
            rows[0][2]
        );

        let plans = rusql_planner::plan(
            &session,
            parse(
                "SELECT PARAMETER_NAME, PARAMETER_MODE, DATA_TYPE FROM information_schema.PARAMETERS WHERE SPECIFIC_NAME = 'gap_p'",
            )
            .unwrap(),
        );
        let params = execute(&mut engine, &mut session, &plans, None).unwrap();
        let QueryResult::Rows { rows, .. } = &params[0] else {
            panic!("expected PARAMETERS rows");
        };
        assert_eq!(
            rows,
            &vec![vec!["x".to_string(), "IN".to_string(), "INT".to_string()]]
        );

        let zero = try_parse_stored_program("CREATE PROCEDURE p() BEGIN SELECT 1; END").unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, zero, None).unwrap();
        let call_zero = try_parse_stored_program("CALL p()").unwrap();
        let result =
            execute_stored_program(&mut engine, &mut session, &mut store, call_zero, None).unwrap();
        let QueryResult::Rows { rows, .. } = result else {
            panic!("expected rows");
        };
        assert_eq!(rows, vec![vec!["1".to_string()]]);
    }

    #[test]
    fn procedure_out_inout_call_assigns_user_vars() {
        use rusql_sql::{parse, try_parse_stored_program};
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();

        let create =
            try_parse_stored_program("CREATE PROCEDURE gap_out(OUT x INT) BEGIN SET x = 3; END")
                .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create, None).unwrap();

        let call = try_parse_stored_program("CALL gap_out(@a)").unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, call, None).unwrap();

        let plans = rusql_planner::plan(&session, parse("SELECT @a").unwrap());
        let sel = execute(&mut engine, &mut session, &plans, None).unwrap();
        let QueryResult::Rows { rows, .. } = &sel[0] else {
            panic!("expected SELECT @a rows");
        };
        assert_eq!(rows, &vec![vec!["3".to_string()]]);

        let inout_create = try_parse_stored_program(
            "CREATE PROCEDURE gap_io(INOUT x INT) BEGIN SET x = x + 1; END",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, inout_create, None).unwrap();
        let set_plans = rusql_planner::plan(&session, parse("SET @b = 5").unwrap());
        execute(&mut engine, &mut session, &set_plans, None).unwrap();
        let io_call = try_parse_stored_program("CALL gap_io(@b)").unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, io_call, None).unwrap();
        let plans = rusql_planner::plan(&session, parse("SELECT @b").unwrap());
        let sel = execute(&mut engine, &mut session, &plans, None).unwrap();
        let QueryResult::Rows { rows, .. } = &sel[0] else {
            panic!("expected SELECT @b rows");
        };
        assert_eq!(rows, &vec![vec!["6".to_string()]]);

        let bad = try_parse_stored_program("CALL gap_out(3)").unwrap();
        match execute_stored_program(&mut engine, &mut session, &mut store, bad, None) {
            Err(ExecError::Mysql { code, .. }) => assert_eq!(code, ER_SP_ARG_NOT_VARIABLE),
            other => panic!("expected errno 1414, got {other:?}"),
        }

        let plans = rusql_planner::plan(&session, parse("SHOW CREATE PROCEDURE gap_out").unwrap());
        let shown = execute(&mut engine, &mut session, &plans, None).unwrap();
        let QueryResult::Rows { rows, .. } = &shown[0] else {
            panic!("expected SHOW CREATE rows");
        };
        assert!(
            rows[0][2].contains("OUT x INT"),
            "SHOW CREATE PROCEDURE must include OUT x INT, got {}",
            rows[0][2]
        );
        let plans = rusql_planner::plan(&session, parse("SHOW CREATE PROCEDURE gap_io").unwrap());
        let shown = execute(&mut engine, &mut session, &plans, None).unwrap();
        let QueryResult::Rows { rows, .. } = &shown[0] else {
            panic!("expected SHOW CREATE rows");
        };
        assert!(rows[0][2].contains("INOUT x INT"), "got {}", rows[0][2]);
    }

    #[test]
    fn signal_procedure_raises_errno_and_message() {
        use rusql_sql::try_parse_stored_program;
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();

        let create = try_parse_stored_program(
            "CREATE PROCEDURE sig_nope() BEGIN SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'nope', MYSQL_ERRNO = 1644; END",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create, None).unwrap();
        let call = try_parse_stored_program("CALL sig_nope()").unwrap();
        match execute_stored_program(&mut engine, &mut session, &mut store, call, None) {
            Err(ExecError::SpSignal {
                code,
                sqlstate,
                message,
            }) => {
                assert_eq!(code, 1644);
                assert_eq!(sqlstate, "45000");
                assert_eq!(message, "nope");
            }
            other => panic!("expected SpSignal, got {other:?}"),
        }

        let create_default = try_parse_stored_program(
            "CREATE PROCEDURE sig_def() BEGIN SIGNAL SQLSTATE '45000'; END",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create_default, None)
            .unwrap();
        let call_def = try_parse_stored_program("CALL sig_def()").unwrap();
        match execute_stored_program(&mut engine, &mut session, &mut store, call_def, None) {
            Err(ExecError::SpSignal {
                code,
                sqlstate,
                message,
            }) => {
                assert_eq!(code, ER_SIGNAL_EXCEPTION);
                assert_eq!(sqlstate, "45000");
                assert_eq!(message, rusql_i18n::messages::signal_unhandled());
            }
            other => panic!("expected default SpSignal, got {other:?}"),
        }
    }

    #[test]
    fn proc_if_branch_selects_then_or_else() {
        use rusql_sql::try_parse_stored_program;
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();

        let create_pos = try_parse_stored_program(
            "CREATE PROCEDURE gap_if() BEGIN DECLARE n INT DEFAULT 1; IF n > 0 THEN SELECT 1; ELSE SELECT 0; END IF; END",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create_pos, None).unwrap();
        let call = try_parse_stored_program("CALL gap_if()").unwrap();
        let result =
            execute_stored_program(&mut engine, &mut session, &mut store, call, None).unwrap();
        let QueryResult::Rows { rows, .. } = result else {
            panic!("expected rows");
        };
        assert_eq!(rows, vec![vec!["1".to_string()]]);

        let create_zero = try_parse_stored_program(
            "CREATE PROCEDURE gap_if0() BEGIN DECLARE n INT DEFAULT 0; IF n > 0 THEN SELECT 1; ELSE SELECT 0; END IF; END",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create_zero, None).unwrap();
        let call0 = try_parse_stored_program("CALL gap_if0()").unwrap();
        let result0 =
            execute_stored_program(&mut engine, &mut session, &mut store, call0, None).unwrap();
        let QueryResult::Rows { rows, .. } = result0 else {
            panic!("expected rows");
        };
        assert_eq!(rows, vec![vec!["0".to_string()]]);
    }

    #[test]
    fn proc_while_and_leave_loop() {
        use rusql_sql::try_parse_stored_program;
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();

        let create_while = try_parse_stored_program(
            "CREATE PROCEDURE gap_wh() BEGIN DECLARE n INT DEFAULT 3; WHILE n > 0 DO SET n = n - 1; END WHILE; SELECT n; END",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create_while, None).unwrap();
        let call = try_parse_stored_program("CALL gap_wh()").unwrap();
        let result =
            execute_stored_program(&mut engine, &mut session, &mut store, call, None).unwrap();
        let QueryResult::Rows { rows, .. } = result else {
            panic!("expected rows");
        };
        assert_eq!(rows, vec![vec!["0".to_string()]]);

        let create_loop = try_parse_stored_program(
            "CREATE PROCEDURE gap_lp() BEGIN DECLARE n INT DEFAULT 0; outer_l: LOOP SET n = n + 1; IF n >= 2 THEN LEAVE outer_l; END IF; END LOOP; SELECT n; END",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create_loop, None).unwrap();
        let call_lp = try_parse_stored_program("CALL gap_lp()").unwrap();
        let result_lp =
            execute_stored_program(&mut engine, &mut session, &mut store, call_lp, None).unwrap();
        let QueryResult::Rows { rows, .. } = result_lp else {
            panic!("expected rows");
        };
        assert_eq!(rows, vec![vec!["2".to_string()]]);
    }

    #[test]
    fn cursor_fetch() {
        use rusql_sql::{parse, try_parse_stored_program};
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();
        for sql in [
            "CREATE TABLE cur_t (id INT PRIMARY KEY)",
            "INSERT INTO cur_t VALUES (1), (2), (3)",
        ] {
            let stmts = parse(sql).unwrap();
            let plans = rusql_planner::plan(&session, stmts);
            execute(&mut engine, &mut session, &plans, None).unwrap();
        }

        let create = try_parse_stored_program(
            "CREATE PROCEDURE gap_cur() BEGIN \
             DECLARE v INT; \
             DECLARE cur CURSOR FOR SELECT id FROM cur_t ORDER BY id; \
             OPEN cur; \
             FETCH cur INTO v; \
             CLOSE cur; \
             SELECT v; \
             END",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create, None).unwrap();
        let call = try_parse_stored_program("CALL gap_cur()").unwrap();
        let result =
            execute_stored_program(&mut engine, &mut session, &mut store, call, None).unwrap();
        let QueryResult::Rows { rows, .. } = result else {
            panic!("expected rows");
        };
        assert_eq!(rows, vec![vec!["1".to_string()]]);

        let create_sum = try_parse_stored_program(
            "CREATE PROCEDURE gap_cur_sum() BEGIN \
             DECLARE v INT DEFAULT 0; \
             DECLARE total INT DEFAULT 0; \
             DECLARE done INT DEFAULT 0; \
             DECLARE CONTINUE HANDLER FOR NOT FOUND SET done = 1; \
             DECLARE cur CURSOR FOR SELECT id FROM cur_t ORDER BY id; \
             OPEN cur; \
             read_loop: LOOP \
               FETCH cur INTO v; \
               IF done THEN LEAVE read_loop; END IF; \
               SET total = total + v; \
             END LOOP; \
             CLOSE cur; \
             SELECT total; \
             END",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create_sum, None).unwrap();
        let call_sum = try_parse_stored_program("CALL gap_cur_sum()").unwrap();
        let result_sum =
            execute_stored_program(&mut engine, &mut session, &mut store, call_sum, None).unwrap();
        let QueryResult::Rows { rows, .. } = result_sum else {
            panic!("expected total rows");
        };
        assert_eq!(rows, vec![vec!["6".to_string()]]);

        let create_bad = try_parse_stored_program(
            "CREATE PROCEDURE gap_cur_open() BEGIN \
             DECLARE cur CURSOR FOR SELECT 1; \
             OPEN cur; \
             OPEN cur; \
             END",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create_bad, None).unwrap();
        let call_bad = try_parse_stored_program("CALL gap_cur_open()").unwrap();
        match execute_stored_program(&mut engine, &mut session, &mut store, call_bad, None) {
            Err(ExecError::Mysql { code, .. }) => assert_eq!(code, ER_SP_CURSOR_ALREADY_OPEN),
            other => panic!("expected cursor already open, got {other:?}"),
        }
    }

    #[test]
    fn declare_var_default_set_and_select() {
        use rusql_sql::{parse, try_parse_stored_program};
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();

        let create = try_parse_stored_program(
            "CREATE PROCEDURE gap_decl() BEGIN DECLARE n INT DEFAULT 1; SET n = n + 1; SELECT n; END",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create, None).unwrap();
        let call = try_parse_stored_program("CALL gap_decl()").unwrap();
        let result =
            execute_stored_program(&mut engine, &mut session, &mut store, call, None).unwrap();
        let QueryResult::Rows { rows, .. } = result else {
            panic!("expected rows, got {result:?}");
        };
        assert_eq!(rows, vec![vec!["2".to_string()]]);

        session
            .user_vars
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert("n".into(), "99".into());
        let create2 = try_parse_stored_program(
            "CREATE PROCEDURE gap_uv() BEGIN DECLARE n INT DEFAULT 1; SELECT n, @n; END",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create2, None).unwrap();
        let call2 = try_parse_stored_program("CALL gap_uv()").unwrap();
        let result2 =
            execute_stored_program(&mut engine, &mut session, &mut store, call2, None).unwrap();
        let QueryResult::Rows { rows, .. } = result2 else {
            panic!("expected rows");
        };
        assert_eq!(rows, vec![vec!["1".to_string(), "99".to_string()]]);

        let bad_create = try_parse_stored_program(
            "CREATE PROCEDURE bad_decl() BEGIN SET n = 1; DECLARE n INT; END",
        )
        .unwrap();
        match execute_stored_program(&mut engine, &mut session, &mut store, bad_create, None) {
            Err(ExecError::Mysql { code, .. }) => assert_eq!(code, ER_SP_UNDECLARED_VAR),
            other => panic!("expected misplaced declare errno, got {other:?}"),
        }

        let plans = rusql_planner::plan(&session, parse("SHOW CREATE PROCEDURE gap_decl").unwrap());
        let shown = execute(&mut engine, &mut session, &plans, None).unwrap();
        let QueryResult::Rows { rows, .. } = &shown[0] else {
            panic!("expected SHOW CREATE rows");
        };
        assert!(
            rows[0][2].contains("DECLARE n INT DEFAULT 1"),
            "SHOW CREATE must retain DECLARE, got {}",
            rows[0][2]
        );
    }

    #[test]
    fn handler_continue_not_found_cursor_loop() {
        use rusql_sql::{parse, try_parse_stored_program};
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();
        for sql in [
            "CREATE TABLE cur_t (id INT PRIMARY KEY)",
            "INSERT INTO cur_t VALUES (1), (2), (3)",
        ] {
            let stmts = parse(sql).unwrap();
            let plans = rusql_planner::plan(&session, stmts);
            execute(&mut engine, &mut session, &plans, None).unwrap();
        }
        let create = try_parse_stored_program(
            "CREATE PROCEDURE gap_done() BEGIN \
             DECLARE v INT; \
             DECLARE done INT DEFAULT 0; \
             DECLARE CONTINUE HANDLER FOR NOT FOUND SET done = 1; \
             DECLARE cur CURSOR FOR SELECT id FROM cur_t ORDER BY id; \
             OPEN cur; \
             lp: LOOP FETCH cur INTO v; IF done THEN LEAVE lp; END IF; END LOOP; \
             CLOSE cur; \
             SELECT done; \
             END",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create, None).unwrap();
        let call = try_parse_stored_program("CALL gap_done()").unwrap();
        let result =
            execute_stored_program(&mut engine, &mut session, &mut store, call, None).unwrap();
        let QueryResult::Rows { rows, .. } = result else {
            panic!("expected done flag");
        };
        assert_eq!(rows, vec![vec!["1".to_string()]]);
    }

    #[test]
    fn handler_exit_sqlexception_completes_call() {
        use rusql_sql::{parse, try_parse_stored_program};
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();

        let create = try_parse_stored_program(
            "CREATE PROCEDURE gap_exit(OUT o INT) BEGIN \
             DECLARE EXIT HANDLER FOR SQLEXCEPTION SET o = 42; \
             SIGNAL SQLSTATE '45000'; \
             SET o = 0; \
             END",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create, None).unwrap();
        let call = try_parse_stored_program("CALL gap_exit(@x)").unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, call, None).unwrap();
        let plans = rusql_planner::plan(&session, parse("SELECT @x").unwrap());
        let sel = execute(&mut engine, &mut session, &plans, None).unwrap();
        let QueryResult::Rows { rows, .. } = &sel[0] else {
            panic!("expected @x");
        };
        assert_eq!(rows, &vec![vec!["42".to_string()]]);
    }

    #[test]
    fn resignal_outside_handler_errno_1645() {
        use rusql_sql::try_parse_stored_program;
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();

        let create =
            try_parse_stored_program("CREATE PROCEDURE sig_re() BEGIN RESIGNAL; END").unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create, None).unwrap();
        let call = try_parse_stored_program("CALL sig_re()").unwrap();
        match execute_stored_program(&mut engine, &mut session, &mut store, call, None) {
            Err(ExecError::Mysql { code, .. }) => assert_eq!(code, ER_RESIGNAL_WHEN_HANDLER_NOT),
            other => panic!("expected errno 1645, got {other:?}"),
        }
    }

    #[test]
    fn after_update_trigger_inserts_audit_row() {
        use rusql_sql::{parse, try_parse_stored_program};
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();
        for sql in [
            "CREATE TABLE src (id INT, name VARCHAR(16))",
            "CREATE TABLE audit (id INT, name VARCHAR(16))",
            "INSERT INTO src VALUES (1, 'a')",
        ] {
            let stmts = parse(sql).unwrap();
            let plans = rusql_planner::plan(&session, stmts);
            execute(&mut engine, &mut session, &plans, None).unwrap();
        }
        let create = try_parse_stored_program(
            "CREATE TRIGGER tr AFTER UPDATE ON src FOR EACH ROW INSERT INTO audit VALUES (OLD.id, NEW.name)",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create, None).unwrap();
        let update = parse("UPDATE src SET name = 'b' WHERE id = 1").unwrap();
        let plans = rusql_planner::plan(&session, update);
        execute(&mut engine, &mut session, &plans, None).unwrap();
        assert_eq!(
            engine.scan("audit").unwrap(),
            vec![vec!["1".to_string(), "b".to_string()]]
        );
    }

    #[test]
    fn trigger_before_update() {
        use rusql_sql::{parse, try_parse_stored_program};
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();
        for sql in [
            "CREATE TABLE src (id INT PRIMARY KEY, tag VARCHAR(16))",
            "INSERT INTO src VALUES (1, 'old')",
        ] {
            let stmts = parse(sql).unwrap();
            let plans = rusql_planner::plan(&session, stmts);
            execute(&mut engine, &mut session, &plans, None).unwrap();
        }
        let create = try_parse_stored_program(
            "CREATE TRIGGER tr BEFORE UPDATE ON src FOR EACH ROW SET NEW.tag = 'from_trigger'",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create, None).unwrap();
        let update = parse("UPDATE src SET tag = 'ignored' WHERE id = 1").unwrap();
        let plans = rusql_planner::plan(&session, update);
        execute(&mut engine, &mut session, &plans, None).unwrap();
        assert_eq!(
            engine.scan("src").unwrap(),
            vec![vec!["1".to_string(), "from_trigger".to_string()]]
        );
    }

    #[test]
    fn trigger_timings() {
        use rusql_sql::{parse, try_parse_stored_program};

        fn run_sql(engine: &mut HeapEngine, session: &mut Session, sql: &str) -> Vec<QueryResult> {
            let stmts = parse(sql).unwrap();
            let plans = rusql_planner::plan(session, stmts);
            execute(engine, session, &plans, None).unwrap()
        }

        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();
        run_sql(
            &mut engine,
            &mut session,
            "CREATE TABLE t (id INT PRIMARY KEY, v VARCHAR(32))",
        );
        run_sql(
            &mut engine,
            &mut session,
            "CREATE TABLE log (id INT, evt VARCHAR(32))",
        );

        let bi = try_parse_stored_program(
            "CREATE TRIGGER bi BEFORE INSERT ON t FOR EACH ROW SET NEW.v = 'bi'",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, bi, None).unwrap();
        run_sql(&mut engine, &mut session, "INSERT INTO t VALUES (1, '')");
        let bi_rows = run_sql(&mut engine, &mut session, "SELECT v FROM t WHERE id = 1");
        let QueryResult::Rows { rows, .. } = &bi_rows[0] else {
            panic!("expected BEFORE INSERT row");
        };
        assert_eq!(rows, &vec![vec!["bi".to_string()]]);

        let ai = try_parse_stored_program(
            "CREATE TRIGGER ai AFTER INSERT ON t FOR EACH ROW INSERT INTO log VALUES (NEW.id, 'ai')",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, ai, None).unwrap();
        run_sql(&mut engine, &mut session, "INSERT INTO t VALUES (2, 'x')");
        let ai_rows = run_sql(
            &mut engine,
            &mut session,
            "SELECT evt FROM log WHERE id = 2",
        );
        let QueryResult::Rows { rows, .. } = &ai_rows[0] else {
            panic!("expected AFTER INSERT log");
        };
        assert_eq!(rows, &vec![vec!["ai".to_string()]]);

        let bu = try_parse_stored_program(
            "CREATE TRIGGER bu BEFORE UPDATE ON t FOR EACH ROW SET NEW.v = 'bu'",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, bu, None).unwrap();
        run_sql(
            &mut engine,
            &mut session,
            "UPDATE t SET v = 'z' WHERE id = 2",
        );
        let bu_rows = run_sql(&mut engine, &mut session, "SELECT v FROM t WHERE id = 2");
        let QueryResult::Rows { rows, .. } = &bu_rows[0] else {
            panic!("expected BEFORE UPDATE row");
        };
        assert_eq!(rows, &vec![vec!["bu".to_string()]]);

        let au = try_parse_stored_program(
            "CREATE TRIGGER au AFTER UPDATE ON t FOR EACH ROW INSERT INTO log VALUES (NEW.id, 'au')",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, au, None).unwrap();
        run_sql(
            &mut engine,
            &mut session,
            "UPDATE t SET v = 'y' WHERE id = 2",
        );
        let au_rows = run_sql(
            &mut engine,
            &mut session,
            "SELECT evt FROM log WHERE id = 2 ORDER BY evt",
        );
        let QueryResult::Rows { rows, .. } = &au_rows[0] else {
            panic!("expected AFTER UPDATE log");
        };
        assert_eq!(rows, &vec![vec!["ai".to_string()], vec!["au".to_string()]]);

        let bd = try_parse_stored_program(
            "CREATE TRIGGER bd BEFORE DELETE ON t FOR EACH ROW SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'no delete', MYSQL_ERRNO = 1644",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, bd, None).unwrap();
        let delete_plans =
            rusql_planner::plan(&session, parse("DELETE FROM t WHERE id = 1").unwrap());
        match execute(&mut engine, &mut session, &delete_plans, None) {
            Err(ExecError::SpSignal { code, message, .. }) => {
                assert_eq!(code, 1644);
                assert_eq!(message, "no delete");
            }
            other => panic!("expected BEFORE DELETE SIGNAL, got {other:?}"),
        }

        let drop_bd = try_parse_stored_program("DROP TRIGGER IF EXISTS bd").unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, drop_bd, None).unwrap();
        let ad = try_parse_stored_program(
            "CREATE TRIGGER ad AFTER DELETE ON t FOR EACH ROW INSERT INTO log VALUES (OLD.id, 'ad')",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, ad, None).unwrap();
        run_sql(&mut engine, &mut session, "DELETE FROM t WHERE id = 2");
        let ad_rows = run_sql(
            &mut engine,
            &mut session,
            "SELECT evt FROM log WHERE evt = 'ad'",
        );
        let QueryResult::Rows { rows, .. } = &ad_rows[0] else {
            panic!("expected AFTER DELETE log");
        };
        assert_eq!(rows, &vec![vec!["ad".to_string()]]);
    }

    #[test]
    fn after_delete_trigger_inserts_audit_row() {
        use rusql_sql::{parse, try_parse_stored_program};
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();
        for sql in [
            "CREATE TABLE src (id INT, name VARCHAR(16))",
            "CREATE TABLE audit (id INT, action VARCHAR(16))",
            "INSERT INTO src VALUES (1, 'a')",
        ] {
            let stmts = parse(sql).unwrap();
            let plans = rusql_planner::plan(&session, stmts);
            execute(&mut engine, &mut session, &plans, None).unwrap();
        }
        let create = try_parse_stored_program(
            "CREATE TRIGGER tr AFTER DELETE ON src FOR EACH ROW INSERT INTO audit VALUES (OLD.id, 'deleted')",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create, None).unwrap();
        let delete = parse("DELETE FROM src WHERE id = 1").unwrap();
        let plans = rusql_planner::plan(&session, delete);
        execute(&mut engine, &mut session, &plans, None).unwrap();
        assert_eq!(
            engine.scan("audit").unwrap(),
            vec![vec!["1".to_string(), "deleted".to_string()]]
        );
    }

    #[test]
    fn create_function_scalar_in_select() {
        use rusql_sql::{parse, try_parse_stored_program};
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();
        let create = try_parse_stored_program(
            "CREATE FUNCTION forty_two() RETURNS INT BEGIN RETURN 42; END",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create, None).unwrap();
        let q = parse("SELECT forty_two()").unwrap();
        let plans = rusql_planner::plan(&session, q);
        let results = execute(&mut engine, &mut session, &plans, None).unwrap();
        let QueryResult::Rows { rows, .. } = &results[0] else {
            panic!("expected rows");
        };
        assert_eq!(rows[0][0], "42");
    }

    #[test]
    fn create_function_used_in_expression() {
        use rusql_sql::{parse, try_parse_stored_program};
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();
        let create =
            try_parse_stored_program("CREATE FUNCTION one() RETURNS INT BEGIN RETURN 1; END")
                .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create, None).unwrap();
        let q = parse("SELECT one() + 1").unwrap();
        let plans = rusql_planner::plan(&session, q);
        let results = execute(&mut engine, &mut session, &plans, None).unwrap();
        let QueryResult::Rows { rows, .. } = &results[0] else {
            panic!("expected rows");
        };
        assert_eq!(rows[0][0], "2");
    }

    #[test]
    fn create_event_catalog_show_and_drop() {
        use rusql_sql::try_parse_stored_program;
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();
        let create = try_parse_stored_program(
            "CREATE EVENT e ON SCHEDULE AT '2038-01-01 00:00:00' DO SELECT 1",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create, None).unwrap();
        let created = session.catalog.get_event("rusql", "e").unwrap();
        assert_eq!(created.definer.as_deref(), Some("root@%"));
        assert_eq!(created.on_completion.as_deref(), Some("NOT PRESERVE"));
        assert!(created.comment.is_none());

        let dup = try_parse_stored_program("CREATE EVENT e ON SCHEDULE EVERY 1 HOUR DO SELECT 1")
            .unwrap();
        match execute_stored_program(&mut engine, &mut session, &mut store, dup, None) {
            Err(ExecError::Mysql { code, .. }) => assert_eq!(code, 1537),
            other => panic!("expected errno 1537, got {other:?}"),
        }

        let if_not = try_parse_stored_program(
            "CREATE EVENT IF NOT EXISTS e ON SCHEDULE EVERY 1 HOUR DO SELECT 1",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, if_not, None).unwrap();

        let drop = try_parse_stored_program("DROP EVENT e").unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, drop, None).unwrap();
        assert!(session.catalog.get_event("rusql", "e").is_none());

        let missing = try_parse_stored_program("DROP EVENT e").unwrap();
        match execute_stored_program(&mut engine, &mut session, &mut store, missing, None) {
            Err(ExecError::Mysql { code, .. }) => assert_eq!(code, 1539),
            other => panic!("expected errno 1539, got {other:?}"),
        }
        let if_exists = try_parse_stored_program("DROP EVENT IF EXISTS e").unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, if_exists, None).unwrap();
    }

    #[test]
    fn alter_event_updates_catalog() {
        use rusql_sql::try_parse_stored_program;
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();
        let create = try_parse_stored_program(
            "CREATE EVENT e ON SCHEDULE AT '2038-01-01 00:00:00' DO SELECT 1",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create, None).unwrap();

        let alter = try_parse_stored_program("ALTER EVENT e ON SCHEDULE EVERY 1 DAY").unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, alter, None).unwrap();
        let meta = session.catalog.get_event("rusql", "e").unwrap();
        assert_eq!(meta.schedule_type, "RECURRING");
        assert_eq!(meta.interval_field.as_deref(), Some("DAY"));
        assert!(meta.execute_at.is_none());

        let disable = try_parse_stored_program("ALTER EVENT e DISABLE").unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, disable, None).unwrap();
        let disabled = session.catalog.get_event("rusql", "e").unwrap();
        assert_eq!(disabled.status, "DISABLED");
        assert!(!disabled.disable_on_slave);

        let rename = try_parse_stored_program("ALTER EVENT e RENAME TO e2 DO SELECT 2").unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, rename, None).unwrap();
        assert!(session.catalog.get_event("rusql", "e").is_none());
        let renamed = session.catalog.get_event("rusql", "e2").unwrap();
        assert_eq!(renamed.body, "SELECT 2");
        assert_eq!(renamed.status, "DISABLED");

        let window = try_parse_stored_program(
            "ALTER EVENT e2 STARTS '2026-01-01 00:00:00' ENDS '2026-12-31 00:00:00'",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, window, None).unwrap();
        let windowed = session.catalog.get_event("rusql", "e2").unwrap();
        assert_eq!(windowed.starts.as_deref(), Some("2026-01-01 00:00:00"));
        assert_eq!(windowed.ends.as_deref(), Some("2026-12-31 00:00:00"));

        let comment = try_parse_stored_program("ALTER EVENT e2 COMMENT 'x'").unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, comment, None).unwrap();
        assert_eq!(
            session
                .catalog
                .get_event("rusql", "e2")
                .unwrap()
                .comment
                .as_deref(),
            Some("x")
        );
        let clear = try_parse_stored_program("ALTER EVENT e2 COMMENT ''").unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, clear, None).unwrap();
        assert!(session
            .catalog
            .get_event("rusql", "e2")
            .unwrap()
            .comment
            .is_none());

        let missing = try_parse_stored_program("ALTER EVENT e ENABLE").unwrap();
        match execute_stored_program(&mut engine, &mut session, &mut store, missing, None) {
            Err(ExecError::Mysql { code, .. }) => assert_eq!(code, 1539),
            other => panic!("expected errno 1539, got {other:?}"),
        }
    }

    #[test]
    fn event_scheduler_runs_due_at_and_skips_neighbors() {
        use rusql_sql::try_parse_stored_program;
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();
        engine
            .create_table(TableMeta {
                name: "t".into(),
                schema: DEFAULT_SCHEMA.into(),
                columns: vec![ColumnDef::new("id", "INT")],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
        session.catalog.create_table(TableMeta {
            name: "t".into(),
            schema: DEFAULT_SCHEMA.into(),
            columns: vec![ColumnDef::new("id", "INT")],
            auto_increment_next: None,
            ..Default::default()
        });
        for sql in [
            "CREATE EVENT due_e ON SCHEDULE AT '2000-01-01 00:00:00' DO INSERT INTO t VALUES (1)",
            "CREATE EVENT future_e ON SCHEDULE AT '2038-01-01 00:00:00' DO INSERT INTO t VALUES (2)",
            "CREATE EVENT rec_e ON SCHEDULE EVERY 1 HOUR DO INSERT INTO t VALUES (3)",
            "CREATE EVENT rec_off ON SCHEDULE EVERY 1 MINUTE DISABLE DO INSERT INTO t VALUES (5)",
            "CREATE EVENT off_e ON SCHEDULE AT '2000-01-01 00:00:00' DISABLE DO INSERT INTO t VALUES (4)",
            "CREATE EVENT bad_e ON SCHEDULE AT '2000-01-01 00:00:00' DO INSERT INTO missing VALUES (9)",
        ] {
            let stmt = try_parse_stored_program(sql).unwrap();
            execute_stored_program(&mut engine, &mut session, &mut store, stmt, None).unwrap();
        }

        run_due_events(
            &mut engine,
            &mut session,
            &mut store,
            None,
            "2026-09-19 12:00:00",
        )
        .unwrap();
        let mut rows = engine.scan("t").unwrap();
        rows.sort();
        assert_eq!(rows, vec![vec!["1".to_string()], vec!["3".to_string()]]);
        assert!(store.get_event("rusql", "due_e").is_none());
        assert!(session.catalog.get_event("rusql", "due_e").is_none());
        assert!(store.get_event("rusql", "future_e").is_some());
        let rec = store.get_event("rusql", "rec_e").unwrap();
        assert_eq!(rec.last_executed.as_deref(), Some("2026-09-19 12:00:00"));
        assert!(store.get_event("rusql", "off_e").is_some());
        assert!(store.get_event("rusql", "bad_e").is_some());
        assert!(store
            .get_event("rusql", "rec_off")
            .unwrap()
            .last_executed
            .is_none());

        run_due_events(
            &mut engine,
            &mut session,
            &mut store,
            None,
            "2026-09-19 12:00:00",
        )
        .unwrap();
        let mut rows = engine.scan("t").unwrap();
        rows.sort();
        assert_eq!(
            rows,
            vec![vec!["1".to_string()], vec!["3".to_string()]],
            "EVERY 1 HOUR must not re-fire at the same timestamp"
        );

        run_due_events(
            &mut engine,
            &mut session,
            &mut store,
            None,
            "2026-09-19 13:00:00",
        )
        .unwrap();
        let mut rows = engine.scan("t").unwrap();
        rows.sort();
        assert_eq!(
            rows,
            vec![
                vec!["1".to_string()],
                vec!["3".to_string()],
                vec!["3".to_string()]
            ]
        );
        assert_eq!(
            store
                .get_event("rusql", "rec_e")
                .unwrap()
                .last_executed
                .as_deref(),
            Some("2026-09-19 13:00:00")
        );

        let alter = try_parse_stored_program("ALTER EVENT future_e DISABLE").unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, alter, None).unwrap();
        assert_eq!(
            session
                .catalog
                .get_event("rusql", "future_e")
                .unwrap()
                .status,
            "DISABLED"
        );
    }

    #[test]
    fn event_scheduler_starts_ends_gates() {
        use rusql_sql::try_parse_stored_program;
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();
        engine
            .create_table(TableMeta {
                name: "t".into(),
                schema: DEFAULT_SCHEMA.into(),
                columns: vec![ColumnDef::new("id", "INT")],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
        session.catalog.create_table(TableMeta {
            name: "t".into(),
            schema: DEFAULT_SCHEMA.into(),
            columns: vec![ColumnDef::new("id", "INT")],
            auto_increment_next: None,
            ..Default::default()
        });
        for sql in [
            "CREATE EVENT before_s ON SCHEDULE EVERY 1 HOUR STARTS '2026-09-19 13:00:00' DO INSERT INTO t VALUES (1)",
            "CREATE EVENT after_e ON SCHEDULE EVERY 1 HOUR STARTS '2000-01-01 00:00:00' ENDS '2026-09-19 11:00:00' DO INSERT INTO t VALUES (2)",
            "CREATE EVENT in_win ON SCHEDULE EVERY 1 HOUR STARTS '2026-09-19 12:00:00' ENDS '2026-09-19 12:00:00' DO INSERT INTO t VALUES (3)",
            "CREATE EVENT due_at ON SCHEDULE AT '2000-01-01 00:00:00' DO INSERT INTO t VALUES (4)",
        ] {
            let stmt = try_parse_stored_program(sql).unwrap();
            execute_stored_program(&mut engine, &mut session, &mut store, stmt, None).unwrap();
        }

        run_due_events(
            &mut engine,
            &mut session,
            &mut store,
            None,
            "2026-09-19 12:00:00",
        )
        .unwrap();
        let mut rows = engine.scan("t").unwrap();
        rows.sort();
        assert_eq!(
            rows,
            vec![vec!["3".to_string()], vec!["4".to_string()]],
            "STARTS/ENDS gates EVERY; inclusive window fires; due AT still drops"
        );
        assert!(store
            .get_event("rusql", "before_s")
            .unwrap()
            .last_executed
            .is_none());
        assert!(store
            .get_event("rusql", "after_e")
            .unwrap()
            .last_executed
            .is_none());
        assert_eq!(
            store
                .get_event("rusql", "in_win")
                .unwrap()
                .last_executed
                .as_deref(),
            Some("2026-09-19 12:00:00")
        );
        assert!(store.get_event("rusql", "due_at").is_none());

        run_due_events(
            &mut engine,
            &mut session,
            &mut store,
            None,
            "2026-09-19 12:00:00",
        )
        .unwrap();
        let mut rows = engine.scan("t").unwrap();
        rows.sort();
        assert_eq!(
            rows,
            vec![vec!["3".to_string()], vec!["4".to_string()]],
            "watermark must still suppress a second fire at the same timestamp"
        );

        let alter =
            try_parse_stored_program("ALTER EVENT before_s STARTS '2000-01-01 00:00:00'").unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, alter, None).unwrap();
        run_due_events(
            &mut engine,
            &mut session,
            &mut store,
            None,
            "2026-09-19 12:00:00",
        )
        .unwrap();
        let mut rows = engine.scan("t").unwrap();
        rows.sort();
        assert_eq!(
            rows,
            vec![
                vec!["1".to_string()],
                vec!["3".to_string()],
                vec!["4".to_string()]
            ]
        );
        assert_eq!(
            store
                .get_event("rusql", "before_s")
                .unwrap()
                .starts
                .as_deref(),
            Some("2000-01-01 00:00:00")
        );
    }

    #[test]
    fn event_scheduler_on_completion_preserve_keeps_disabled_at() {
        use rusql_sql::try_parse_stored_program;
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();
        engine
            .create_table(TableMeta {
                name: "t".into(),
                schema: DEFAULT_SCHEMA.into(),
                columns: vec![ColumnDef::new("id", "INT")],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
        session.catalog.create_table(TableMeta {
            name: "t".into(),
            schema: DEFAULT_SCHEMA.into(),
            columns: vec![ColumnDef::new("id", "INT")],
            auto_increment_next: None,
            ..Default::default()
        });
        let create = try_parse_stored_program(
            "CREATE EVENT keep_e ON SCHEDULE AT '2000-01-01 00:00:00' ON COMPLETION PRESERVE DO INSERT INTO t VALUES (1)",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create, None).unwrap();
        run_due_events(
            &mut engine,
            &mut session,
            &mut store,
            None,
            "2026-09-19 12:00:00",
        )
        .unwrap();
        assert_eq!(engine.scan("t").unwrap(), vec![vec!["1".to_string()]]);
        let kept = store.get_event("rusql", "keep_e").unwrap();
        assert_eq!(kept.status, "DISABLED");
        assert_eq!(kept.on_completion.as_deref(), Some("PRESERVE"));
        assert_eq!(kept.definer.as_deref(), Some("root@%"));

        run_due_events(
            &mut engine,
            &mut session,
            &mut store,
            None,
            "2026-09-19 13:00:00",
        )
        .unwrap();
        assert_eq!(
            engine.scan("t").unwrap(),
            vec![vec!["1".to_string()]],
            "DISABLED PRESERVE AT must not re-fire"
        );
    }

    #[test]
    fn disable_on_slave_skips_scheduler_like_disabled() {
        use rusql_sql::try_parse_stored_program;
        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();
        engine
            .create_table(TableMeta {
                name: "t".into(),
                schema: DEFAULT_SCHEMA.into(),
                columns: vec![ColumnDef::new("id", "INT")],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
        session.catalog.create_table(TableMeta {
            name: "t".into(),
            schema: DEFAULT_SCHEMA.into(),
            columns: vec![ColumnDef::new("id", "INT")],
            auto_increment_next: None,
            ..Default::default()
        });
        for sql in [
            "CREATE EVENT e_dos ON SCHEDULE AT '2000-01-01 00:00:00' DISABLE ON SLAVE DO INSERT INTO t VALUES (1)",
            "CREATE EVENT e_on ON SCHEDULE AT '2000-01-01 00:00:00' DO INSERT INTO t VALUES (2)",
            "CREATE EVENT e_off ON SCHEDULE AT '2000-01-01 00:00:00' DISABLE DO INSERT INTO t VALUES (3)",
        ] {
            let stmt = try_parse_stored_program(sql).unwrap();
            execute_stored_program(&mut engine, &mut session, &mut store, stmt, None).unwrap();
        }
        let dos = store.get_event("rusql", "e_dos").unwrap();
        assert!(dos.disable_on_slave);
        assert_eq!(dos.status, "ENABLED");

        run_due_events(
            &mut engine,
            &mut session,
            &mut store,
            None,
            "2026-09-19 12:00:00",
        )
        .unwrap();
        assert_eq!(engine.scan("t").unwrap(), vec![vec!["2".to_string()]]);
        assert!(store.get_event("rusql", "e_dos").is_some());
        assert!(store.get_event("rusql", "e_off").is_some());
        assert!(store.get_event("rusql", "e_on").is_none());

        let enable = try_parse_stored_program("ALTER EVENT e_dos ENABLE").unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, enable, None).unwrap();
        assert!(!store.get_event("rusql", "e_dos").unwrap().disable_on_slave);
        run_due_events(
            &mut engine,
            &mut session,
            &mut store,
            None,
            "2026-09-19 12:00:00",
        )
        .unwrap();
        let mut rows = engine.scan("t").unwrap();
        rows.sort();
        assert_eq!(
            rows,
            vec![vec!["1".to_string()], vec!["2".to_string()]],
            "ENABLE must clear DISABLE ON SLAVE and allow the due AT to run"
        );
        assert!(store.get_event("rusql", "e_dos").is_none());
    }
}
