//! Query executor for rusql.

mod aggregate;
mod alter_index;
mod analyze;
mod check_constraint;
mod clone;
mod column_ref;
mod create_table_ddl;
mod cte;
mod default_expr;
mod enum_set;
mod explain;
mod expr;
mod fk;
mod fulltext;
mod functional_index;
mod generated_column;
mod group_replication;
mod info_schema;
mod invisible_column;
mod join_hash;
mod multi_table_dml;
mod partition_range;
mod privileges;
mod programs;
mod rename_table;
mod replica;
mod row_lock;
mod session_var;
mod show_binary_logs;
mod show_binlog_events;
mod show_character_set;
mod show_create_database;
mod show_create_event;
mod show_create_function;
mod show_create_procedure;
mod show_create_trigger;
mod show_create_user;
mod show_engine_status;
mod show_engines;
mod show_events;
mod show_function_status;
mod show_master_status;
mod show_procedure_status;
mod show_status;
mod show_table_status;
mod show_triggers;
mod show_warnings;
mod subquery;
mod table_lock;
mod temp_engine;
mod values_row;
mod where_filter;
mod window;

pub use clone::execute_clone;
pub use group_replication::execute_group_replication;
pub use info_schema::DEFAULT_SCHEMA;
pub use privileges::{
    check_statement_privilege, execute_flush_privileges, execute_grant, execute_revoke,
    execute_role_statement, mysql_user_stub_rows, show_grants_result, MYSQL_USER_VIRTUAL_TABLE,
    SHOW_GRANTS_VIRTUAL_TABLE,
};
pub use programs::{execute_stored_program, run_due_events, utc_now_stamp};
pub use replica::{execute_replica_control, show_slave_status};
pub use row_lock::{
    clear_row_lock_registry, collect_insert_lock_pks, collect_update_lock_keys,
    exec_error_is_deadlock, lock_wait_timeout_for, set_row_lock_registry, wait_on_insert_pks,
    wait_on_registry_ids,
};
pub use session_var::{
    effective_long_query_micros, format_long_query_time, global_read_only_assignment,
    install_general_log_globals, install_log_error, install_slow_log_globals,
    read_general_log_globals, read_slow_log_globals, session_tx_isolation, GeneralLogGlobals,
    GlobalReadOnlyAssignment, SlowLogGlobals, GENERAL_LOG_FILE_DEFAULT, LOG_ERROR_STDERR,
    LONG_QUERY_TIME_DEFAULT, SLOW_QUERY_LOG_FILE_DEFAULT,
};
pub use table_lock::{
    acquire_lock_tables, clear_table_lock_context, ensure_table_lock_access,
    plan_statement_table_lock_waits, release_lock_tables, resolve_lock_table_spec,
    set_table_lock_context, wait_planned_table_locks, wait_statement_table_locks,
    wait_statement_table_locks_blocking,
};

use crate::aggregate::{
    execute_group_by_with_session, execute_scalar_aggregate, select_has_aggregate,
    select_has_group_by,
};
use crate::expr::{coerce_last_insert_id, eval_expr, expr_output_name, last_insert_id_expr_arg};
use crate::fk::{
    apply_assignments, check_delete, check_insert, check_update, foreign_key_from_constraint,
    matching_rows, validate_foreign_keys,
};
use crate::session_var::{is_session_var_expr, is_user_var_expr, user_var_assign_parts};
use crate::subquery::{
    eval_scalar_subquery, filter_inline_rows, parse_where_with_subqueries, select_from_subquery,
};
use crate::values_row::execute_values;

use crate::programs::{
    apply_after_delete_triggers, apply_after_insert_triggers, apply_after_update_triggers,
    apply_before_delete_triggers, apply_before_insert_triggers, apply_before_update_triggers,
};
use crate::where_filter::{
    between_predicate_from_filter, eq_predicate_from_filter, eq_prefix_from_filter,
    extract_eq_predicate, parse_where_filter,
};
use rusql_core::{
    normalize_column_type, table_storage_key, Collation, ColumnDef, PrivilegeStore, Session,
    TableMeta, ViewMeta, VirtualGeneratedColumn, DEFAULT_COLLATION,
    DEFAULT_SCHEMA as CORE_DEFAULT_SCHEMA,
};
use rusql_planner::{plan, Plan};
use rusql_sql::{parse_default_expression, parse_generation_expression, SQL_CALC_FOUND_ROWS_CTE};
use rusql_storage::{ColumnAssignment, DeleteFilter, HeapEngine, Row, StorageEngine, StorageError};
use sqlparser::ast::{
    AlterTableOperation, Assignment, AssignmentTarget, BinaryOperator, ColumnOption, DescribeAlias,
    Distinct, Expr, FromTable, Function, FunctionArg, FunctionArgExpr, FunctionArguments,
    GeneratedAs, GeneratedExpressionMode, Ident, JoinConstraint, JoinOperator, ObjectName,
    ObjectType, Offset, OnInsert, OrderBy, SelectItem, SetExpr, SetOperator, SetQuantifier,
    ShowCreateObject, Statement, TableAlias, TableConstraint, TableFactor, Use, Value,
};
use std::collections::{HashMap, HashSet};
use thiserror::Error;

/// Execution errors.
#[derive(Debug, Error)]
pub enum ExecError {
    #[error("{0}")]
    Message(String),
    #[error("{message}")]
    Mysql { code: u16, message: String },
    /// User-defined condition from `SIGNAL` (custom SQLSTATE + errno).
    #[error("{message}")]
    SpSignal {
        code: u16,
        sqlstate: String,
        message: String,
    },
    #[error(transparent)]
    Storage(#[from] rusql_storage::StorageError),
}

/// Query result (MVP).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryResult {
    Ok {
        rows_affected: u64,
    },
    Rows {
        columns: Vec<String>,
        rows: Vec<Row>,
    },
}

/// Execute planned statements against storage.
pub fn execute<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    plans: &[Plan],
    privileges: Option<&PrivilegeStore>,
) -> Result<Vec<QueryResult>, ExecError> {
    let default_store = PrivilegeStore::new();
    let store = privileges.unwrap_or(&default_store);
    let mut results = Vec::with_capacity(plans.len());
    for plan in plans {
        session.sql_calc_found_rows = false;
        session_var::sync_engine_sysvars(engine, session);
        let mut result = execute_one(engine, session, plan, store)?;
        if statement_is_do(&session.statement_sql) {
            // MySQL `DO` evaluates the expression and returns no result set.
            if let QueryResult::Rows { .. } = result {
                result = QueryResult::Ok { rows_affected: 0 };
            }
        }
        if let QueryResult::Rows { columns, rows } = result {
            result = finish_select_into(session, columns, rows)?;
        } else {
            let _ = rusql_sql::take_select_into_vars();
        }
        apply_row_count(session, &result);
        results.push(result);
    }
    Ok(results)
}

fn reject_mixed_select_quantifiers(sql: &str) -> Result<(), ExecError> {
    let trimmed = sql.trim_start();
    let upper = trimmed.to_ascii_uppercase();
    if !upper.starts_with("SELECT") {
        return Ok(());
    }
    let mut rest = trimmed["SELECT".len()..].trim_start();
    let mut seen_all = false;
    let mut seen_distinct = false;
    loop {
        let upper_rest = rest.to_ascii_uppercase();
        if upper_rest.starts_with("ALL")
            && upper_rest[3..]
                .chars()
                .next()
                .map_or(true, |ch| ch.is_whitespace())
        {
            seen_all = true;
            rest = rest[3..].trim_start();
        } else if upper_rest.starts_with("DISTINCT")
            && upper_rest[8..]
                .chars()
                .next()
                .map_or(true, |ch| ch.is_whitespace())
        {
            seen_distinct = true;
            rest = rest[8..].trim_start();
        } else {
            break;
        }
    }
    if seen_all && seen_distinct {
        return Err(ExecError::Mysql {
            code: 1221,
            message: rusql_i18n::messages::sql_wrong_usage("ALL", "DISTINCT"),
        });
    }
    Ok(())
}

fn finish_select_into(
    session: &mut Session,
    columns: Vec<String>,
    rows: Vec<Row>,
) -> Result<QueryResult, ExecError> {
    let targets = rusql_sql::take_select_into_vars();
    if targets.is_empty() {
        return Ok(QueryResult::Rows { columns, rows });
    }
    if rows.len() > 1 {
        return Err(ExecError::Mysql {
            code: 1172,
            message: rusql_i18n::messages::sql_subquery_no_1_row(),
        });
    }
    if targets.len() != columns.len() {
        return Err(ExecError::Message(
            "SELECT INTO variable count does not match column count".into(),
        ));
    }
    let values = rows
        .first()
        .cloned()
        .unwrap_or_else(|| vec![String::new(); targets.len()]);
    let mut vars = session
        .user_vars
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for (name, value) in targets.into_iter().zip(values) {
        vars.insert(name, value);
    }
    Ok(QueryResult::Ok { rows_affected: 0 })
}

fn statement_is_do(sql: &str) -> bool {
    let trimmed = sql.trim_start();
    trimmed
        .get(..2)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("DO"))
        && trimmed
            .as_bytes()
            .get(2)
            .map_or(true, |byte| byte.is_ascii_whitespace())
}

/// MySQL `ROW_COUNT()`: DML/DDL OK packets store `rows_affected`; result-set statements yield `-1`.
/// `FOUND_ROWS()`: DML affected rows, or SELECT result size (un-LIMITed when `SQL_CALC_FOUND_ROWS`).
fn apply_row_count(session: &mut Session, result: &QueryResult) {
    match result {
        QueryResult::Ok { rows_affected } => {
            session.row_count = *rows_affected as i64;
            session.found_rows = *rows_affected as i64;
            session.sql_calc_found_rows = false;
        }
        QueryResult::Rows { rows, .. } => {
            session.row_count = -1;
            if !session.sql_calc_found_rows {
                session.found_rows = rows.len() as i64;
            }
            session.sql_calc_found_rows = false;
        }
    }
}

/// Execute planned statements against an owned engine.
pub struct Executor<E: StorageEngine> {
    engine: E,
}

impl<E: StorageEngine> Executor<E> {
    pub fn new(engine: E) -> Self {
        Self { engine }
    }

    pub fn execute(
        &mut self,
        session: &mut Session,
        plans: &[Plan],
        privileges: Option<&PrivilegeStore>,
    ) -> Result<Vec<QueryResult>, ExecError> {
        execute(&mut self.engine, session, plans, privileges)
    }
}

fn execute_one<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    plan: &Plan,
    privileges: &PrivilegeStore,
) -> Result<QueryResult, ExecError> {
    let Plan::Statement(stmt) = plan;
    crate::expr::clear_deterministic_function_cache();
    subquery::reject_excessive_select_nesting(stmt)?;
    let sql_mode = crate::session_var::session_sql_mode(session);
    rusql_sql::set_no_backslash_escapes(
        sql_mode
            .split(',')
            .any(|mode| mode.trim().eq_ignore_ascii_case("NO_BACKSLASH_ESCAPES")),
    );
    let high_not = sql_mode
        .split(',')
        .any(|mode| mode.trim().eq_ignore_ascii_case("HIGH_NOT_PRECEDENCE"));
    let prev_high_not = crate::where_filter::set_high_not_precedence(high_not);
    let result = execute_one_stmt(engine, session, stmt, privileges);
    crate::where_filter::set_high_not_precedence(prev_high_not);
    result
}

fn execute_one_stmt<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    stmt: &Statement,
    privileges: &PrivilegeStore,
) -> Result<QueryResult, ExecError> {
    match stmt {
        Statement::CreateTable(create) => {
            if create.like.is_some() || create.query.is_some() {
                return create_table_ddl::execute_create_table(
                    engine,
                    session,
                    create,
                    privileges,
                    table_meta_from_create,
                );
            }
            let mut meta = table_meta_from_create(create, session_schema(session))?;
            if let Some(pending) = rusql_sql::take_pending_range_partition() {
                attach_pending_range_partition(&mut meta, &pending)?;
            }
            validate_foreign_keys(session, &meta)?;
            let unique_names = unique_constraint_names_from_create(create);
            if create.temporary {
                return temp_engine::execute_temporary_table(
                    engine,
                    session,
                    create,
                    meta,
                    unique_names,
                );
            }
            if let Some(name) = create.engine.as_ref().map(|engine| engine.name.as_str()) {
                if !name.eq_ignore_ascii_case("InnoDB") && !name.eq_ignore_ascii_case("MyISAM") {
                    return Err(ExecError::Mysql {
                        code: 1286,
                        message: rusql_i18n::messages::sql_unknown_storage_engine(name),
                    });
                }
            }
            let table_key = table_storage_key(&meta.schema, &meta.name);
            if create.if_not_exists
                && (session.catalog.get_table(&table_key).is_some()
                    || engine.table_names().iter().any(|name| name == &table_key))
            {
                let _ = rusql_sql::take_pending_functional_indexes();
                return Ok(QueryResult::Ok { rows_affected: 0 });
            }
            engine.create_table(meta.clone())?;
            session.catalog.create_table(meta.clone());
            info_schema::set_unique_constraints(&table_key, unique_names);
            let mut index_comments = rusql_sql::take_index_comments();
            for constraint in &create.constraints {
                if matches!(
                    constraint,
                    TableConstraint::Index { .. } | TableConstraint::Unique { .. }
                ) {
                    alter_index::add_index_from_constraint(
                        engine, session, &table_key, constraint,
                    )?;
                    alter_index::apply_pending_index_comment(
                        engine,
                        &table_key,
                        constraint,
                        &mut index_comments,
                    )?;
                }
            }
            for pending in rusql_sql::take_pending_functional_indexes() {
                functional_index::create_pending_functional_index(engine, &table_key, &pending)?;
            }
            Ok(QueryResult::Ok { rows_affected: 0 })
        }
        Statement::CreateDatabase {
            db_name,
            if_not_exists,
            location,
            ..
        } => {
            let name = object_name_to_string(db_name);
            let (raw_cs, raw_col) = rusql_sql::decode_create_database_location(location.as_deref());
            let (character_set, collation) =
                resolve_database_charset_collation(raw_cs.as_deref(), raw_col.as_deref())?;
            let persist = if raw_cs.is_some() || raw_col.is_some() {
                (Some(character_set.as_str()), Some(collation.as_str()))
            } else {
                (None, None)
            };
            match engine.create_database_with_charset(&name, persist.0, persist.1) {
                Ok(()) => Ok(QueryResult::Ok { rows_affected: 0 }),
                Err(_) if *if_not_exists => Ok(QueryResult::Ok { rows_affected: 0 }),
                Err(e) => Err(e.into()),
            }
        }
        Statement::CreateView {
            materialized,
            name,
            query,
            if_not_exists,
            or_replace,
            ..
        } => {
            if *materialized {
                return Err(ExecError::Message(
                    "materialized views are not supported".into(),
                ));
            }
            let view_name = resolve_object_storage_key(session, name)?;
            if session.catalog.get_table(&view_name).is_some() {
                if *or_replace {
                    return Err(wrong_object_not_view(session, &view_name));
                }
                return Err(ExecError::Message(format!(
                    "table '{view_name}' already exists"
                )));
            }
            if session.catalog.get_view(&view_name).is_some() && !*or_replace {
                if *if_not_exists {
                    return Ok(QueryResult::Ok { rows_affected: 0 });
                }
                return Err(ExecError::Message(format!(
                    "view '{view_name}' already exists"
                )));
            }
            reject_blank_view_columns(query)?;
            let sql = query.to_string();
            rusql_sql::parse(&sql).map_err(|e| ExecError::Message(e.to_string()))?;
            session.catalog.create_view(ViewMeta {
                name: view_name,
                sql,
            });
            Ok(QueryResult::Ok { rows_affected: 0 })
        }
        Statement::AlterView {
            name,
            columns,
            query,
            ..
        } => {
            let view_name = resolve_object_storage_key(session, name)?;
            if session.catalog.get_view(&view_name).is_none() {
                let bare = view_name.rsplit('.').next().unwrap_or(view_name.as_str());
                return Err(ExecError::Mysql {
                    code: 1146,
                    message: rusql_i18n::messages::sql_unknown_table(bare),
                });
            }
            for column in columns {
                if column.value.trim().is_empty() {
                    return Err(ExecError::Mysql {
                        code: 1166,
                        message: rusql_i18n::messages::sql_incorrect_column_name(&column.value),
                    });
                }
            }
            reject_blank_view_columns(query)?;
            let sql = query.to_string();
            rusql_sql::parse(&sql).map_err(|e| ExecError::Message(e.to_string()))?;
            session.catalog.create_view(ViewMeta {
                name: view_name,
                sql,
            });
            Ok(QueryResult::Ok { rows_affected: 0 })
        }
        Statement::Insert(insert) => execute_insert(engine, session, insert, privileges),
        Statement::CreateIndex(create) => {
            let table = resolve_object_storage_key(session, &create.table_name)?;
            if create.columns.is_empty() {
                return Err(ExecError::Message("CREATE INDEX requires a column".into()));
            }
            let lead = create
                .columns
                .first()
                .and_then(|c| match &c.expr {
                    Expr::Identifier(id) => Some(id.value.clone()),
                    other => rusql_sql::validate_functional_index_expression(other).ok(),
                })
                .unwrap_or_else(|| "expr".into());
            let name = create
                .name
                .as_ref()
                .map(object_name_to_string)
                .unwrap_or_else(|| format!("idx_{table}_{lead}"));
            let mut meta =
                functional_index::index_meta_from_order_columns(&table, &name, &create.columns)?;
            if rusql_sql::take_create_index_invisible() {
                meta.invisible = true;
            }
            if rusql_sql::take_create_index_fulltext() {
                fulltext::enforce_fulltext_meta(session, &table, &mut meta)?;
            }
            if let Some((_, comment)) =
                rusql_sql::take_index_comments()
                    .into_iter()
                    .find(|(index_name, _)| {
                        index_name.eq_ignore_ascii_case(&name) || index_name.is_empty()
                    })
            {
                meta.comment = comment;
            }
            engine.create_index(meta.clone())?;
            if create.unique {
                if let Err(e) = engine.validate_unique_index(&table, &meta.name) {
                    let _ = engine.drop_index(&table, &meta.name, true);
                    return Err(e.into());
                }
                info_schema::add_unique_constraint(&table, &meta.name);
            }
            Ok(QueryResult::Ok { rows_affected: 0 })
        }
        Statement::Drop {
            object_type,
            names,
            if_exists,
            ..
        } => {
            if *object_type == ObjectType::Database || *object_type == ObjectType::Schema {
                let mut affected = 0u64;
                for name in names {
                    let db = object_name_to_string(name);
                    match engine.drop_database(&db) {
                        Ok(()) => {
                            let table_keys: Vec<String> =
                                session.catalog.table_names().cloned().collect();
                            for key in table_keys {
                                if session
                                    .catalog
                                    .get_table(&key)
                                    .is_some_and(|meta| meta.schema == db)
                                {
                                    session.catalog.drop_table(&key);
                                    info_schema::clear_unique_constraints(&key);
                                }
                            }
                            let view_keys: Vec<String> =
                                session.catalog.view_names().cloned().collect();
                            for key in view_keys {
                                if key == db || key.starts_with(&format!("{db}.")) {
                                    session.catalog.drop_view(&key);
                                }
                            }
                            if session.database == db {
                                session.database = CORE_DEFAULT_SCHEMA.into();
                            }
                            affected += 1;
                        }
                        Err(_) if *if_exists => continue,
                        Err(e) => return Err(e.into()),
                    }
                }
                return Ok(QueryResult::Ok {
                    rows_affected: affected,
                });
            }
            if *object_type == ObjectType::View {
                let mut affected = 0u64;
                for name in names {
                    let view = resolve_object_storage_key(session, name)?;
                    if session.catalog.drop_view(&view) {
                        affected += 1;
                    } else if *if_exists {
                        continue;
                    } else {
                        return Err(ExecError::Message(format!("Unknown view '{view}'")));
                    }
                }
                return Ok(QueryResult::Ok {
                    rows_affected: affected,
                });
            }
            if *object_type != ObjectType::Table {
                return Err(ExecError::Message(format!(
                    "unsupported DROP type: {object_type}"
                )));
            }
            let mut affected = 0u64;
            for name in names {
                let table = resolve_object_storage_key(session, name)?;
                let ephemeral = session.temporary_keys.values().any(|key| key == &table);
                let dropped = if ephemeral {
                    engine.drop_ephemeral_table(&table)
                } else {
                    engine.drop_table(&table)
                };
                match dropped {
                    Ok(()) => {
                        if ephemeral {
                            session.temporary_keys.retain(|_, key| key != &table);
                        }
                        session.catalog.drop_table(&table);
                        info_schema::clear_unique_constraints(&table);
                        affected += 1;
                    }
                    Err(_) if *if_exists => continue,
                    Err(e) => return Err(e.into()),
                }
            }
            Ok(QueryResult::Ok {
                rows_affected: affected,
            })
        }
        Statement::Delete(delete) => {
            if multi_table_dml::delete_has_inner_join(delete) {
                return multi_table_dml::execute_delete_inner_join(
                    engine, session, delete, privileges,
                );
            }
            let table = resolve_object_storage_key(session, &delete_table_object_name(delete)?)?;
            ensure_table_lock_access(&table, true)?;
            let meta = session
                .catalog
                .get_table(&table)
                .cloned()
                .ok_or_else(|| ExecError::Storage(StorageError::table_not_found(&table)))?;
            let filter = extract_eq_predicate(delete.selection.as_ref())
                .map(|(column, value)| DeleteFilter { column, value });
            let mut rows = matching_rows(engine, &meta, filter.as_ref())?;
            if let Some(limit) = extract_limit(delete.limit.as_ref())? {
                rows.truncate(limit);
            }
            for row in &rows {
                apply_before_delete_triggers(session, &meta, row)?;
            }
            check_delete(engine, session, &meta, &rows)?;
            for row in &rows {
                apply_after_delete_triggers(engine, session, &meta, row, Some(privileges))?;
            }
            let affected = if delete.limit.is_some() {
                let mut affected = 0u64;
                for row in &rows {
                    let row_filter = row_update_identity_filter(&meta, row);
                    affected += engine.delete_rows(&table, Some(row_filter))?;
                }
                affected
            } else {
                engine.delete_rows(&table, filter)?
            };
            Ok(QueryResult::Ok {
                rows_affected: affected,
            })
        }
        Statement::Update {
            table,
            assignments,
            selection,
            from,
            ..
        } => {
            if from.is_some() {
                return Err(ExecError::Message(
                    "UPDATE ... FROM is not supported".into(),
                ));
            }
            if multi_table_dml::update_has_inner_join(table) {
                return multi_table_dml::execute_update_inner_join(
                    engine,
                    session,
                    table,
                    assignments,
                    selection.as_ref(),
                    privileges,
                );
            }
            let table_name = resolve_table_with_joins(session, table)?;
            ensure_table_lock_access(&table_name, true)?;
            let meta = session
                .catalog
                .get_table(&table_name)
                .cloned()
                .ok_or_else(|| ExecError::Storage(StorageError::table_not_found(&table_name)))?;
            let mut assigns = extract_assignments(session, assignments).unwrap_or_else(|_| {
                assignments
                    .iter()
                    .filter_map(|assignment| match &assignment.target {
                        AssignmentTarget::ColumnName(name) => Some(ColumnAssignment {
                            column: object_name_to_string(name),
                            value: String::new(),
                            use_column_default: false,
                        }),
                        _ => None,
                    })
                    .collect()
            });
            let eval_assignments_per_row = extract_assignments(session, assignments).is_err();
            for a in &assigns {
                generated_column::reject_update_of_generated(&meta, &a.column)?;
            }
            let filter = extract_eq_predicate(selection.as_ref())
                .map(|(column, value)| DeleteFilter { column, value });
            let mut rows = matching_rows(engine, &meta, filter.as_ref())?;
            if let Some(limit) = rusql_sql::take_update_limit() {
                rows.truncate(limit);
            }
            row_lock::acquire_update_row_locks(session, &table_name, &meta, &rows)?;
            let per_row_default = assigns.iter().any(|a| a.use_column_default);
            if per_row_default {
                let mut affected = 0u64;
                for row in &rows {
                    let mut resolved = resolve_update_assignments(&meta, row, &assigns, session)?;
                    enum_set::coerce_column_assignments(session, &meta, &mut resolved)?;
                    let mut new_row = apply_assignments(&meta, row, &resolved)?;
                    apply_before_update_triggers(session, &meta, row, &mut new_row)?;
                    clamp_unsigned_subtraction(session, &meta, &mut new_row);
                    check_update(engine, session, &meta, row, &new_row)?;
                    let row_filter = row_equality_filter(&meta, row)?;
                    let row_assigns = column_assignments_from_rows(&meta, row, &new_row);
                    if !row_assigns.is_empty() {
                        affected +=
                            engine.update_rows(&table_name, &row_assigns, Some(row_filter))?;
                    }
                    apply_after_update_triggers(
                        engine,
                        session,
                        &meta,
                        row,
                        &new_row,
                        Some(privileges),
                    )?;
                }
                return Ok(QueryResult::Ok {
                    rows_affected: affected,
                });
            }
            enum_set::coerce_column_assignments(session, &meta, &mut assigns)?;
            let mut affected = 0u64;
            let columns: Vec<String> = meta.columns.iter().map(|col| col.name.clone()).collect();
            let update_ignore = rusql_sql::take_update_ignore();
            for row in &rows {
                let row_assigns = if eval_assignments_per_row {
                    let mut evaluated = Vec::new();
                    for assignment in assignments {
                        let column = match &assignment.target {
                            AssignmentTarget::ColumnName(name) => object_name_to_string(name),
                            other => {
                                return Err(ExecError::Message(format!(
                                    "unsupported assignment target: {other:?}"
                                )))
                            }
                        };
                        evaluated.push(ColumnAssignment {
                            column,
                            value: match expr::eval_expr(
                                row,
                                &columns,
                                &assignment.value,
                                Some(session),
                            ) {
                                Ok(value) => value,
                                Err(_) if update_ignore => String::new(),
                                Err(err) => return Err(err),
                            },
                            use_column_default: false,
                        });
                    }
                    evaluated
                } else {
                    assigns.clone()
                };
                let mut new_row = apply_assignments(&meta, row, &row_assigns)?;
                apply_before_update_triggers(session, &meta, row, &mut new_row)?;
                clamp_unsigned_subtraction(session, &meta, &mut new_row);
                check_update(engine, session, &meta, row, &new_row)?;
                let row_assigns = column_assignments_from_rows(&meta, row, &new_row);
                if !row_assigns.is_empty() {
                    let row_filter = row_update_identity_filter(&meta, row);
                    affected += engine.update_rows(&table_name, &row_assigns, Some(row_filter))?;
                }
                apply_after_update_triggers(
                    engine,
                    session,
                    &meta,
                    row,
                    &new_row,
                    Some(privileges),
                )?;
            }
            Ok(QueryResult::Ok {
                rows_affected: affected,
            })
        }
        Statement::Explain {
            analyze,
            verbose,
            query_plan,
            statement,
            format,
            ..
        } => {
            reject_missing_index_hints(engine, session)?;
            if *analyze || *verbose || *query_plan {
                return Err(ExecError::Message(
                    "EXPLAIN ANALYZE/VERBOSE/QUERY PLAN not supported".into(),
                ));
            }
            use sqlparser::ast::AnalyzeFormat;
            match format {
                Some(AnalyzeFormat::JSON) => {
                    explain::explain_statement_json(engine, session, statement.as_ref())
                }
                Some(AnalyzeFormat::TEXT) | None => {
                    explain::explain_statement(engine, session, statement.as_ref())
                }
                Some(other) => Err(ExecError::Message(format!(
                    "EXPLAIN FORMAT={other} not supported"
                ))),
            }
        }
        Statement::ExplainTable {
            describe_alias,
            table_name,
            ..
        } => {
            if !matches!(
                describe_alias,
                DescribeAlias::Describe | DescribeAlias::Desc
            ) {
                return Err(ExecError::Message(
                    "EXPLAIN is not supported yet; use DESCRIBE tbl".into(),
                ));
            }
            let table = resolve_object_storage_key(session, table_name)?;
            info_schema::describe_table_by_name(session, &table)
        }
        Statement::ShowColumns { show_options, .. } => {
            let table = show_options
                .show_in
                .as_ref()
                .and_then(|i| i.parent_name.as_ref())
                .ok_or_else(|| ExecError::Message("SHOW COLUMNS requires a table".into()))?;
            let table = resolve_object_storage_key(session, table)?;
            info_schema::describe_table_by_name(session, &table)
        }
        Statement::ShowCreate { obj_type, obj_name } => {
            let name = resolve_object_storage_key(session, obj_name)?;
            match obj_type {
                ShowCreateObject::Table => info_schema::show_create_table_by_name(session, &name),
                ShowCreateObject::View => info_schema::show_create_view_by_name(session, &name),
                other => Err(ExecError::Message(format!(
                    "unsupported SHOW CREATE type: {other}"
                ))),
            }
        }
        Statement::AlterTable {
            name, operations, ..
        } => execute_alter_table(engine, session, name, operations),
        Statement::Use(use_expr) => {
            let db = use_database_name(use_expr)?;
            let builtin = matches!(db.as_str(), "mysql" | "performance_schema" | "sys");
            if !builtin && !engine.list_databases().iter().any(|d| d == &db) {
                return Err(ExecError::Storage(StorageError::database_not_found(&db)));
            }
            session.database = db;
            session.database_selected = true;
            Ok(QueryResult::Ok { rows_affected: 0 })
        }
        Statement::ShowTables { show_options, .. } => {
            let db = show_options
                .show_in
                .as_ref()
                .and_then(|show_in| show_in.parent_name.as_ref())
                .map(object_name_to_string)
                .unwrap_or_else(|| session.database.clone());
            if db != session.database
                && !matches!(
                    db.as_str(),
                    "mysql" | "information_schema" | "performance_schema" | "sys"
                )
                && !engine.list_databases().iter().any(|name| name == &db)
            {
                return Err(ExecError::Storage(StorageError::database_not_found(&db)));
            }
            let col = format!("Tables_in_{db}");
            let mut tables = show_table_status::list_show_tables(engine, session, &db);
            if db.eq_ignore_ascii_case("mysql")
                && !tables.iter().any(|name| name.eq_ignore_ascii_case("user"))
            {
                tables.push("user".into());
                tables.sort();
            }
            let rows: Vec<Row> = tables.into_iter().map(|t| vec![t]).collect();
            Ok(QueryResult::Rows {
                columns: vec![col],
                rows,
            })
        }
        Statement::ShowDatabases { .. } => {
            let mut names = engine.list_databases();
            // `rusql` is the internal default catalog. MySQL 8.0 has no such schema.
            // `USE rusql` still works; it is only hidden from this list.
            names.retain(|name| name != "rusql" && !name.starts_with("__rusql_tmp_"));
            for name in ["information_schema", "mysql", "performance_schema", "sys"] {
                if !names.iter().any(|existing| existing == name) {
                    names.push(name.into());
                }
            }
            names.sort();
            let rows: Vec<Row> = names.into_iter().map(|d| vec![d]).collect();
            Ok(QueryResult::Rows {
                columns: vec!["Database".into()],
                rows,
            })
        }
        Statement::ShowCollation { filter } => {
            let name_filter = filter.as_ref().and_then(|f| match f {
                sqlparser::ast::ShowStatementFilter::Like(pattern) => Some(pattern.as_str()),
                sqlparser::ast::ShowStatementFilter::ILike(pattern) => Some(pattern.as_str()),
                sqlparser::ast::ShowStatementFilter::NoKeyword(pattern) => Some(pattern.as_str()),
                sqlparser::ast::ShowStatementFilter::Where(_) => None,
            });
            Ok(info_schema::show_collation(name_filter))
        }
        Statement::ShowVariables { filter, global, .. } => Ok(session_var::show_variables(
            filter.as_ref(),
            &session.session_vars,
            *global,
            &engine.gtid_executed(),
        )),
        Statement::ShowStatus { filter, .. } => {
            Ok(show_status::show_status(filter.as_ref(), session))
        }
        Statement::SetVariable { .. }
        | Statement::SetNames { .. }
        | Statement::SetNamesDefault {}
        | Statement::SetTransaction { .. } => session_var::execute_set_statement(session, stmt),
        Statement::Query(query) => {
            reject_missing_index_hints(engine, session)?;
            let select_lock = row_lock::effective_select_lock_mode(session, &query.locks);
            row_lock::accept_select_lock_clauses(&query.locks);
            if query.with.is_some() {
                if query_has_sql_calc_sentinel(query) {
                    session.sql_calc_found_rows = true;
                }
                let rewritten = cte::rewrite_query_with_clause(engine, session, query, privileges)?;
                return execute_one(
                    engine,
                    session,
                    &Plan::Statement(Statement::Query(Box::new(rewritten))),
                    privileges,
                );
            }
            if let SetExpr::Insert(stmt) = query.body.as_ref() {
                return execute_one(engine, session, &Plan::Statement(stmt.clone()), privileges);
            }
            let limit = extract_limit(query.limit.as_ref())?;
            let offset = extract_offset(query.offset.as_ref())?;
            let order_by = query.order_by.as_ref();
            if let SetExpr::Values(values) = query.body.as_ref() {
                let (columns, rows) = execute_values(engine, session, values)?;
                let rows = finish_row_set(session, rows, &columns, order_by, offset, limit, &[])?;
                return Ok(QueryResult::Rows { columns, rows });
            }
            reject_mixed_select_quantifiers(&session.statement_sql)?;
            if matches!(query.body.as_ref(), SetExpr::SetOperation { .. }) {
                reject_union_order_table(order_by)?;
                let (columns, rows) =
                    execute_set_expr(engine, session, query.body.as_ref(), privileges)?;
                let rows = finish_row_set(session, rows, &columns, order_by, offset, limit, &[])?;
                return Ok(QueryResult::Rows { columns, rows });
            }
            if let SetExpr::Query(inner) = query.body.as_ref() {
                let mut inner = inner.clone();
                if inner.order_by.is_none() {
                    inner.order_by = query.order_by.clone();
                }
                let pushed_order = inner.order_by.is_some() && query.order_by.is_some();
                let result = execute_one(
                    engine,
                    session,
                    &Plan::Statement(Statement::Query(inner)),
                    privileges,
                )?;
                let order_by = if pushed_order { None } else { order_by };
                let QueryResult::Rows { columns, rows } = result else {
                    return Ok(result);
                };
                let rows = finish_row_set(session, rows, &columns, order_by, offset, limit, &[])?;
                return Ok(QueryResult::Rows { columns, rows });
            }
            if let SetExpr::Select(select) = query.body.as_ref() {
                if let Some(from) = select.from.first() {
                    if select.from.len() > 1
                        || !from.joins.is_empty()
                        || matches!(from.relation, TableFactor::NestedJoin { .. })
                    {
                        return execute_join_select(
                            engine, session, select, from, order_by, offset, limit,
                        );
                    }
                    if let TableFactor::Derived { subquery, .. } = &from.relation {
                        return execute_derived_select(
                            engine, session, select, subquery, order_by, offset, limit,
                        );
                    }
                    if let TableFactor::Table { name, .. } = &from.relation {
                        let table = resolve_object_storage_key(session, name)?;
                        ensure_table_lock_access(&table, false)?;
                        if info_schema::is_mysql_time_zone_table(&table) {
                            return finish_information_schema_select(
                                session,
                                info_schema::scan_mysql_time_zone(),
                                select,
                                order_by,
                                offset,
                                limit,
                            );
                        }
                        if info_schema::is_mysql_user_table(&table) {
                            info_schema::ensure_mysql_user_fields(select)?;
                            let scanned = info_schema::scan_mysql_user(privileges);
                            return finish_information_schema_select(
                                session, scanned, select, order_by, offset, limit,
                            );
                        }
                        if session.catalog.is_view(&table) {
                            let result = execute_view_query(engine, session, &table, privileges)?;
                            return finish_view_select(
                                engine, session, &table, result, select, order_by, offset, limit,
                            );
                        }
                        let bare_table = table.rsplit('.').next().unwrap_or(table.as_str());
                        if bare_table.eq_ignore_ascii_case("dual")
                            && session.catalog.get_table(&table).is_none()
                        {
                            let (columns, rows) = eval_or_project_select(
                                engine,
                                session,
                                select,
                                Vec::new(),
                                &[],
                                vec![Vec::new()],
                            )?;
                            let rows = finish_row_set(
                                session,
                                rows,
                                &columns,
                                order_by,
                                offset,
                                limit,
                                &[],
                            )?;
                            return Ok(QueryResult::Rows { columns, rows });
                        }
                        if bare_object_name(&table) == privileges::SHOW_GRANTS_VIRTUAL_TABLE {
                            let account = extract_eq_predicate(select.selection.as_ref())
                                .filter(|(col, _)| col == "__account__")
                                .map(|(_, v)| v)
                                .ok_or_else(|| {
                                    ExecError::Message("SHOW GRANTS requires account".into())
                                })?;
                            let (user, host) = account.split_once('@').map_or_else(
                                || (account.clone(), "%".to_string()),
                                |(user, host)| (user.to_string(), host.to_string()),
                            );
                            return show_grants_result(privileges, &user, &host);
                        }
                        if bare_object_name(&table) == privileges::MYSQL_USER_VIRTUAL_TABLE {
                            return Ok(mysql_user_stub_rows(privileges));
                        }
                        if bare_object_name(&table) == show_create_user::CREATE_USER_VIRTUAL_TABLE {
                            let eqs = parse_where_filter(select.selection.as_ref())
                                .ok()
                                .flatten()
                                .map(|f| eq_prefix_from_filter(&f))
                                .unwrap_or_default();
                            let user = eqs
                                .iter()
                                .find(|(col, _)| col == "__user__")
                                .map(|(_, v)| v.as_str())
                                .ok_or_else(|| {
                                    ExecError::Message("SHOW CREATE USER requires a user".into())
                                })?;
                            let host = eqs
                                .iter()
                                .find(|(col, _)| col == "__host__")
                                .map(|(_, v)| v.as_str())
                                .unwrap_or("%");
                            return show_create_user::show_create_user(privileges, user, host);
                        }
                        if bare_object_name(&table) == show_create_event::CREATE_EVENT_VIRTUAL_TABLE
                        {
                            let eqs = parse_where_filter(select.selection.as_ref())
                                .ok()
                                .flatten()
                                .map(|f| eq_prefix_from_filter(&f))
                                .unwrap_or_default();
                            let name = eqs
                                .iter()
                                .find(|(col, _)| col == "__name__")
                                .map(|(_, v)| v.as_str())
                                .ok_or_else(|| {
                                    ExecError::Message("SHOW CREATE EVENT requires an event".into())
                                })?;
                            let database = eqs
                                .iter()
                                .find(|(col, _)| col == "__db__")
                                .map(|(_, v)| v.as_str());
                            return show_create_event::show_create_event(session, database, name);
                        }
                        if bare_object_name(&table) == info_schema::SHOW_INDEX_VIRTUAL_TABLE {
                            let table_name = extract_eq_predicate(select.selection.as_ref())
                                .filter(|(col, _)| col == "__table__")
                                .map(|(_, v)| v)
                                .ok_or_else(|| {
                                    ExecError::Message("SHOW INDEX requires a table".into())
                                })?;
                            let qualified = if table_name.contains('.') {
                                table_name
                            } else {
                                table_storage_key(session_schema(session), &table_name)
                            };
                            return info_schema::show_index_for_table(engine, session, &qualified);
                        }
                        if bare_object_name(&table) == info_schema::PROCESSLIST_VIRTUAL_TABLE {
                            return info_schema::show_processlist(session);
                        }
                        if bare_object_name(&table) == show_engines::ENGINES_VIRTUAL_TABLE {
                            return Ok(show_engines::show_engines());
                        }
                        if bare_object_name(&table)
                            == show_engine_status::ENGINE_STATUS_VIRTUAL_TABLE
                        {
                            let engine_name = extract_eq_predicate(select.selection.as_ref())
                                .filter(|(col, _)| col == "__engine__")
                                .map(|(_, v)| v)
                                .unwrap_or_default();
                            return show_engine_status::show_engine_status(&engine_name);
                        }
                        if bare_object_name(&table) == show_binary_logs::BINARY_LOGS_VIRTUAL_TABLE {
                            return Ok(show_binary_logs::show_binary_logs(engine));
                        }
                        if bare_object_name(&table)
                            == show_master_status::MASTER_STATUS_VIRTUAL_TABLE
                        {
                            return Ok(show_master_status::show_master_status(engine));
                        }
                        if bare_object_name(&table)
                            == show_binlog_events::BINLOG_EVENTS_VIRTUAL_TABLE
                        {
                            let eqs = parse_where_filter(select.selection.as_ref())
                                .ok()
                                .flatten()
                                .map(|f| eq_prefix_from_filter(&f))
                                .unwrap_or_default();
                            let log_name = eqs
                                .iter()
                                .find(|(col, _)| col == "__log__")
                                .map(|(_, v)| v.as_str());
                            let from_pos = eqs
                                .iter()
                                .find(|(col, _)| col == "__from__")
                                .and_then(|(_, v)| v.parse::<u32>().ok());
                            let QueryResult::Rows { columns, rows } =
                                show_binlog_events::show_binlog_events(engine, log_name, from_pos)?
                            else {
                                unreachable!("SHOW BINLOG EVENTS always returns rows");
                            };
                            let rows = apply_pagination(rows, offset, limit);
                            return Ok(QueryResult::Rows { columns, rows });
                        }
                        if bare_object_name(&table)
                            == show_character_set::CHARACTER_SET_VIRTUAL_TABLE
                        {
                            let eqs = parse_where_filter(select.selection.as_ref())
                                .ok()
                                .flatten()
                                .map(|f| eq_prefix_from_filter(&f))
                                .unwrap_or_default();
                            let like = eqs
                                .iter()
                                .find(|(col, _)| col == "__like__")
                                .map(|(_, v)| v.as_str());
                            return Ok(show_character_set::show_character_set(like));
                        }
                        if bare_object_name(&table) == show_warnings::WARNINGS_VIRTUAL_TABLE {
                            return Ok(show_warnings::show_warnings());
                        }
                        if bare_object_name(&table)
                            == show_create_database::CREATE_DATABASE_VIRTUAL_TABLE
                        {
                            let eqs = parse_where_filter(select.selection.as_ref())
                                .ok()
                                .flatten()
                                .map(|f| eq_prefix_from_filter(&f))
                                .unwrap_or_default();
                            let database = eqs
                                .iter()
                                .find(|(col, _)| col == "__db__")
                                .map(|(_, v)| v.as_str())
                                .ok_or_else(|| {
                                    ExecError::Message(
                                        "SHOW CREATE DATABASE requires a database".into(),
                                    )
                                })?;
                            return show_create_database::show_create_database(engine, database);
                        }
                        if bare_object_name(&table)
                            == show_create_trigger::CREATE_TRIGGER_VIRTUAL_TABLE
                        {
                            let eqs = parse_where_filter(select.selection.as_ref())
                                .ok()
                                .flatten()
                                .map(|f| eq_prefix_from_filter(&f))
                                .unwrap_or_default();
                            let name = eqs
                                .iter()
                                .find(|(col, _)| col == "__name__")
                                .map(|(_, v)| v.as_str())
                                .ok_or_else(|| {
                                    ExecError::Message(
                                        "SHOW CREATE TRIGGER requires a trigger".into(),
                                    )
                                })?;
                            let database = eqs
                                .iter()
                                .find(|(col, _)| col == "__db__")
                                .map(|(_, v)| v.as_str());
                            return show_create_trigger::show_create_trigger(
                                session, database, name,
                            );
                        }
                        if bare_object_name(&table)
                            == show_create_procedure::CREATE_PROCEDURE_VIRTUAL_TABLE
                        {
                            let eqs = parse_where_filter(select.selection.as_ref())
                                .ok()
                                .flatten()
                                .map(|f| eq_prefix_from_filter(&f))
                                .unwrap_or_default();
                            let name = eqs
                                .iter()
                                .find(|(col, _)| col == "__name__")
                                .map(|(_, v)| v.as_str())
                                .ok_or_else(|| {
                                    ExecError::Message(
                                        "SHOW CREATE PROCEDURE requires a procedure".into(),
                                    )
                                })?;
                            let database = eqs
                                .iter()
                                .find(|(col, _)| col == "__db__")
                                .map(|(_, v)| v.as_str());
                            return show_create_procedure::show_create_procedure(
                                session, database, name,
                            );
                        }
                        if bare_object_name(&table)
                            == show_create_function::CREATE_FUNCTION_VIRTUAL_TABLE
                        {
                            let eqs = parse_where_filter(select.selection.as_ref())
                                .ok()
                                .flatten()
                                .map(|f| eq_prefix_from_filter(&f))
                                .unwrap_or_default();
                            let name = eqs
                                .iter()
                                .find(|(col, _)| col == "__name__")
                                .map(|(_, v)| v.as_str())
                                .ok_or_else(|| {
                                    ExecError::Message(
                                        "SHOW CREATE FUNCTION requires a function".into(),
                                    )
                                })?;
                            let database = eqs
                                .iter()
                                .find(|(col, _)| col == "__db__")
                                .map(|(_, v)| v.as_str());
                            return show_create_function::show_create_function(
                                session, database, name,
                            );
                        }
                        if bare_object_name(&table) == show_table_status::TABLE_STATUS_VIRTUAL_TABLE
                        {
                            let eqs = parse_where_filter(select.selection.as_ref())
                                .ok()
                                .flatten()
                                .map(|f| eq_prefix_from_filter(&f))
                                .unwrap_or_default();
                            let database = eqs
                                .iter()
                                .find(|(col, _)| col == "__db__")
                                .map(|(_, v)| v.as_str());
                            let like = eqs
                                .iter()
                                .find(|(col, _)| col == "__like__")
                                .map(|(_, v)| v.as_str());
                            return show_table_status::show_table_status(
                                engine, session, database, like,
                            );
                        }
                        if bare_object_name(&table) == show_triggers::TRIGGERS_VIRTUAL_TABLE {
                            let eqs = parse_where_filter(select.selection.as_ref())
                                .ok()
                                .flatten()
                                .map(|f| eq_prefix_from_filter(&f))
                                .unwrap_or_default();
                            let database = eqs
                                .iter()
                                .find(|(col, _)| col == "__db__")
                                .map(|(_, v)| v.as_str());
                            let like = eqs
                                .iter()
                                .find(|(col, _)| col == "__like__")
                                .map(|(_, v)| v.as_str());
                            return show_triggers::show_triggers(engine, session, database, like);
                        }
                        if bare_object_name(&table)
                            == show_procedure_status::PROCEDURE_STATUS_VIRTUAL_TABLE
                        {
                            let eqs = parse_where_filter(select.selection.as_ref())
                                .ok()
                                .flatten()
                                .map(|f| eq_prefix_from_filter(&f))
                                .unwrap_or_default();
                            let like = eqs
                                .iter()
                                .find(|(col, _)| col == "__like__")
                                .map(|(_, v)| v.as_str());
                            return Ok(show_procedure_status::show_procedure_status(session, like));
                        }
                        if bare_object_name(&table)
                            == show_function_status::FUNCTION_STATUS_VIRTUAL_TABLE
                        {
                            let eqs = parse_where_filter(select.selection.as_ref())
                                .ok()
                                .flatten()
                                .map(|f| eq_prefix_from_filter(&f))
                                .unwrap_or_default();
                            let like = eqs
                                .iter()
                                .find(|(col, _)| col == "__like__")
                                .map(|(_, v)| v.as_str());
                            return Ok(show_function_status::show_function_status(session, like));
                        }
                        if bare_object_name(&table) == show_events::EVENTS_VIRTUAL_TABLE {
                            let eqs = parse_where_filter(select.selection.as_ref())
                                .ok()
                                .flatten()
                                .map(|f| eq_prefix_from_filter(&f))
                                .unwrap_or_default();
                            let database = eqs
                                .iter()
                                .find(|(col, _)| col == "__db__")
                                .map(|(_, v)| v.as_str());
                            let like = eqs
                                .iter()
                                .find(|(col, _)| col == "__like__")
                                .map(|(_, v)| v.as_str());
                            return show_events::show_events(engine, session, database, like);
                        }
                        if let Some(kind) = info_schema::performance_schema_kind(&table) {
                            if session.catalog.get_table(&table).is_none() {
                                info_schema::ensure_performance_schema_fields(kind, select)?;
                                let group_members = engine.replication_group_members();
                                let scanned = info_schema::scan_performance_schema(
                                    kind,
                                    session,
                                    &engine.gtid_executed(),
                                    &group_members,
                                );
                                return finish_information_schema_select(
                                    session, scanned, select, order_by, offset, limit,
                                );
                            }
                        }
                        if let Some(kind) = info_schema::innodb_info_schema_kind(&table) {
                            if session.catalog.get_table(&table).is_none() {
                                info_schema::ensure_innodb_info_schema_fields(kind, select)?;
                                let scanned = info_schema::scan_innodb_info_schema(kind);
                                return finish_information_schema_select(
                                    session, scanned, select, order_by, offset, limit,
                                );
                            }
                        }
                        if let Some(kind) = info_schema::is_information_schema_table(&table) {
                            let table_filter = if kind == "columns" {
                                extract_eq_predicate(select.selection.as_ref())
                                    .filter(|(col, _)| col.eq_ignore_ascii_case("table_name"))
                                    .map(|(_, v)| v)
                            } else {
                                None
                            };
                            let result = match kind {
                                "tables" => {
                                    let scanned = info_schema::scan_information_schema_tables(
                                        engine,
                                        session,
                                        session_schema(session),
                                    );
                                    return finish_information_schema_select(
                                        session, scanned, select, order_by, offset, limit,
                                    );
                                }
                                "columns" => {
                                    let scanned = info_schema::scan_information_schema_columns(
                                        engine,
                                        session,
                                        table_filter.as_deref(),
                                    )?;
                                    return finish_information_schema_select(
                                        session, scanned, select, order_by, offset, limit,
                                    );
                                }
                                "schemata" => {
                                    let scanned =
                                        info_schema::scan_information_schema_schemata(engine);
                                    return finish_information_schema_select(
                                        session, scanned, select, order_by, offset, limit,
                                    );
                                }
                                "statistics" => {
                                    let scanned = info_schema::scan_information_schema_statistics(
                                        engine, session,
                                    )?;
                                    return finish_information_schema_select(
                                        session, scanned, select, order_by, offset, limit,
                                    );
                                }
                                "views" => info_schema::scan_information_schema_views(session),
                                "key_column_usage" => {
                                    info_schema::scan_information_schema_key_column_usage(session)
                                }
                                "table_constraints" => {
                                    let scanned =
                                        info_schema::scan_information_schema_table_constraints(
                                            session,
                                        );
                                    return finish_information_schema_select(
                                        session, scanned, select, order_by, offset, limit,
                                    );
                                }
                                "routines" => {
                                    info_schema::scan_information_schema_routines(session)
                                }
                                "parameters" => {
                                    let scanned =
                                        info_schema::scan_information_schema_parameters(session);
                                    return finish_information_schema_select(
                                        session, scanned, select, order_by, offset, limit,
                                    );
                                }
                                "triggers" => {
                                    info_schema::scan_information_schema_triggers(session)
                                }
                                "events" => info_schema::scan_information_schema_events(session),
                                "processlist" => {
                                    let scanned =
                                        info_schema::scan_information_schema_processlist(session);
                                    return finish_information_schema_select(
                                        session, scanned, select, order_by, offset, limit,
                                    );
                                }
                                "plugins" => {
                                    return finish_information_schema_select(
                                        session,
                                        info_schema::scan_information_schema_plugins(),
                                        select,
                                        order_by,
                                        offset,
                                        limit,
                                    );
                                }
                                "engines" => {
                                    return finish_information_schema_select(
                                        session,
                                        info_schema::scan_information_schema_engines(),
                                        select,
                                        order_by,
                                        offset,
                                        limit,
                                    );
                                }
                                other => {
                                    return Err(ExecError::Message(format!(
                                        "unsupported information_schema view: {other}"
                                    )))
                                }
                            };
                            return finish_rows_query(session, result, order_by, offset, limit);
                        }
                        let table_meta = session.catalog.get_table(&table).cloned();
                        if table_meta.is_none()
                            && table
                                .to_ascii_lowercase()
                                .starts_with("information_schema.")
                        {
                            let bare = table.rsplit('.').next().unwrap_or(table.as_str());
                            return Err(ExecError::Mysql {
                                code: 1109,
                                message:
                                    rusql_i18n::messages::sql_unknown_table_in_information_schema(
                                        &bare.to_ascii_uppercase(),
                                    ),
                            });
                        }
                        let table_columns: Vec<String> = table_meta
                            .as_ref()
                            .map(|m| m.columns.iter().map(|c| c.name.clone()).collect())
                            .unwrap_or_default();
                        let wildcard_columns =
                            select_star_columns(table_meta.as_ref(), &table_columns);
                        let table_collations = table_column_collations(session, &table);
                        if let (Some(meta), Some(selection)) =
                            (table_meta.as_ref(), select.selection.as_ref())
                        {
                            reject_invalid_date_comparisons(selection, meta)?;
                        }
                        if let (Some(meta), Some(having)) =
                            (table_meta.as_ref(), select.having.as_ref())
                        {
                            reject_invalid_date_comparisons(having, meta)?;
                        }
                        if select_has_group_by(select) || select_has_aggregate(select) {
                            let rows = match parse_where_with_subqueries(select.selection.as_ref())?
                            {
                                None => partition_range::scan_table_rows(
                                    engine,
                                    &table,
                                    table_meta.as_ref(),
                                    None,
                                )?,
                                Some(filter) => filter_inline_rows(
                                    engine,
                                    session,
                                    partition_range::scan_table_rows(
                                        engine,
                                        &table,
                                        table_meta.as_ref(),
                                        select.selection.as_ref(),
                                    )?,
                                    &table_columns,
                                    &filter,
                                    &table_collations,
                                    Some(table.as_str()),
                                )?,
                            };
                            let rows = materialize_table_rows(table_meta.as_ref(), session, rows)?;
                            if select_lock == row_lock::SelectLockMode::ForUpdate {
                                if let Some(ref meta) = table_meta {
                                    row_lock::acquire_for_update_scan(
                                        session,
                                        &table,
                                        meta,
                                        &rows,
                                        select.selection.as_ref(),
                                    )?;
                                }
                            }
                            let (mut columns, rows) = if select_has_group_by(select) {
                                execute_group_by_with_session(
                                    select,
                                    &table_columns,
                                    rows,
                                    Some(session),
                                    &engine.index_metas(),
                                )?
                            } else {
                                execute_scalar_aggregate(select, &table_columns, rows)?
                            };
                            apply_statement_column_names(session, select, &mut columns);
                            let rows = apply_select_distinct(select, rows)?;
                            let out_collations =
                                collations_for_output_columns(table_meta.as_ref(), &columns);
                            let rows = finish_row_set(
                                session,
                                rows,
                                &columns,
                                order_by,
                                offset,
                                limit,
                                &out_collations,
                            )?;
                            return Ok(QueryResult::Rows { columns, rows });
                        }
                        // DISTINCT must run before LIMIT; skip index ORDER BY+LIMIT shortcut.
                        if select.selection.is_none()
                            && order_by.is_some()
                            && select.distinct.is_none()
                        {
                            if let Some(indexed_rows) = try_index_ordered_scan(
                                engine,
                                &table,
                                table_meta.as_ref(),
                                &table_columns,
                                order_by,
                                offset,
                                limit,
                            )? {
                                let indexed_rows = materialize_table_rows(
                                    table_meta.as_ref(),
                                    session,
                                    indexed_rows,
                                )?;
                                if select_lock == row_lock::SelectLockMode::ForUpdate {
                                    if let Some(ref meta) = table_meta {
                                        row_lock::acquire_for_update_scan(
                                            session,
                                            &table,
                                            meta,
                                            &indexed_rows,
                                            select.selection.as_ref(),
                                        )?;
                                    }
                                }
                                let (columns, rows) = eval_or_project_select(
                                    engine,
                                    session,
                                    select,
                                    table_columns,
                                    &wildcard_columns,
                                    indexed_rows,
                                )?;
                                return Ok(QueryResult::Rows { columns, rows });
                            }
                        }
                        let rows = match parse_where_with_subqueries(select.selection.as_ref())? {
                            None => partition_range::scan_table_rows(
                                engine,
                                &table,
                                table_meta.as_ref(),
                                None,
                            )?,
                            Some(filter) => {
                                if let Some(indexed) =
                                    fulltext::try_fulltext_scan(engine, &table, &filter)?
                                {
                                    indexed
                                } else {
                                    let eq_prefix = eq_prefix_from_filter(&filter);
                                    let textual_eq = table_meta.as_ref().is_some_and(|meta| {
                                        eq_prefix.iter().any(|(col, _)| {
                                            meta.columns.iter().any(|c| {
                                                c.name.eq_ignore_ascii_case(col)
                                                    && column_uses_collation(c)
                                            })
                                        })
                                    });
                                    if !eq_prefix.is_empty() && !textual_eq {
                                        let eq_refs: Vec<(&str, &str)> = eq_prefix
                                            .iter()
                                            .map(|(c, v)| (c.as_str(), v.as_str()))
                                            .collect();
                                        match engine.scan_eq_prefix(&table, &eq_refs)? {
                                            Some(indexed) => filter_inline_rows(
                                                engine,
                                                session,
                                                indexed,
                                                &table_columns,
                                                &filter,
                                                &table_collations,
                                                Some(table.as_str()),
                                            )?,
                                            None => filter_inline_rows(
                                                engine,
                                                session,
                                                partition_range::scan_table_rows(
                                                    engine,
                                                    &table,
                                                    table_meta.as_ref(),
                                                    select.selection.as_ref(),
                                                )?,
                                                &table_columns,
                                                &filter,
                                                &table_collations,
                                                Some(table.as_str()),
                                            )?,
                                        }
                                    } else if let Some((ref col, ref val)) =
                                        eq_predicate_from_filter(&filter).filter(|(col, _)| {
                                            !table_meta.as_ref().is_some_and(|meta| {
                                                meta.columns.iter().any(|c| {
                                                    c.name.eq_ignore_ascii_case(col)
                                                        && column_uses_collation(c)
                                                })
                                            })
                                        })
                                    {
                                        match engine.scan_eq(&table, col, val)? {
                                            Some(indexed) => indexed,
                                            None => filter_inline_rows(
                                                engine,
                                                session,
                                                partition_range::scan_table_rows(
                                                    engine,
                                                    &table,
                                                    table_meta.as_ref(),
                                                    select.selection.as_ref(),
                                                )?,
                                                &table_columns,
                                                &filter,
                                                &table_collations,
                                                Some(table.as_str()),
                                            )?,
                                        }
                                    } else if let Some((ref col, ref low, ref high)) =
                                        between_predicate_from_filter(&filter).filter(
                                            |(col, _, _)| {
                                                !table_meta.as_ref().is_some_and(|meta| {
                                                    meta.columns.iter().any(|c| {
                                                        c.name.eq_ignore_ascii_case(col)
                                                            && column_uses_collation(c)
                                                    })
                                                })
                                            },
                                        )
                                    {
                                        match engine.scan_range(&table, col, low, high)? {
                                            Some(indexed) => indexed,
                                            None => filter_inline_rows(
                                                engine,
                                                session,
                                                partition_range::scan_table_rows(
                                                    engine,
                                                    &table,
                                                    table_meta.as_ref(),
                                                    select.selection.as_ref(),
                                                )?,
                                                &table_columns,
                                                &filter,
                                                &table_collations,
                                                Some(table.as_str()),
                                            )?,
                                        }
                                    } else {
                                        filter_inline_rows(
                                            engine,
                                            session,
                                            partition_range::scan_table_rows(
                                                engine,
                                                &table,
                                                table_meta.as_ref(),
                                                select.selection.as_ref(),
                                            )?,
                                            &table_columns,
                                            &filter,
                                            &table_collations,
                                            Some(table.as_str()),
                                        )?
                                    }
                                }
                            }
                        };
                        let mut rows = materialize_table_rows(table_meta.as_ref(), session, rows)?;
                        if let Some(having) = select.having.as_ref() {
                            if let Some(filter) = parse_where_filter(Some(having))? {
                                rows = filter_inline_rows(
                                    engine,
                                    session,
                                    rows,
                                    &table_columns,
                                    &filter,
                                    &table_collations,
                                    Some(table.as_str()),
                                )?;
                            }
                        }
                        let source_order =
                            try_resolve_order_by(order_by, &table_columns, &table_collations)?;
                        let mut ordered_on_source = source_order.is_some();
                        if let Some(keys) = &source_order {
                            rows = apply_order_by(rows, keys);
                        } else if let Some(order) = order_by {
                            if order
                                .exprs
                                .iter()
                                .any(|item| expr_column_name(&item.expr).is_err())
                                && order.exprs.iter().all(|item| {
                                    eval_expr(
                                        rows.first().unwrap_or(&Vec::new()),
                                        &table_columns,
                                        &item.expr,
                                        Some(session),
                                    )
                                    .is_ok()
                                        || rows.is_empty()
                                })
                            {
                                rows = sort_rows_by_order_exprs(&table_columns, rows, order)?;
                                ordered_on_source = true;
                            }
                        }
                        if select_lock == row_lock::SelectLockMode::ForUpdate {
                            if let Some(ref meta) = table_meta {
                                row_lock::acquire_for_update_scan(
                                    session,
                                    &table,
                                    meta,
                                    &rows,
                                    select.selection.as_ref(),
                                )?;
                            }
                        }
                        let (columns, rows) = eval_or_project_select(
                            engine,
                            session,
                            select,
                            table_columns,
                            &wildcard_columns,
                            rows,
                        )?;
                        let rows = apply_select_distinct(select, rows)?;
                        let out_collations =
                            collations_for_output_columns(table_meta.as_ref(), &columns);
                        let rows = finish_row_set(
                            session,
                            rows,
                            &columns,
                            if ordered_on_source { None } else { order_by },
                            offset,
                            limit,
                            &out_collations,
                        )?;
                        return Ok(QueryResult::Rows { columns, rows });
                    }
                }
                if select.from.is_empty() {
                    // Literals, LIKE, unary minus, and multi-column constant
                    // selects must return their values. A stub row of `1`
                    // made `SELECT 1, 2` and `SELECT 'g'` both print `1`.
                    let (columns, rows) =
                        eval_projection_select(engine, session, select, &[], &[], vec![vec![]])?;
                    let rows = apply_select_distinct(select, rows)?;
                    let rows =
                        finish_row_set(session, rows, &columns, order_by, offset, limit, &[])?;
                    return Ok(QueryResult::Rows { columns, rows });
                }
            }
            Err(ExecError::Message("unsupported SELECT".into()))
        }
        Statement::Prepare {
            name, statement, ..
        } => execute_text_prepare(session, name, statement),
        Statement::Execute {
            name,
            parameters,
            using,
            ..
        } => execute_text_execute(engine, session, privileges, name, parameters, using),
        Statement::Deallocate { name, .. } => execute_text_deallocate(session, name),
        Statement::Analyze { table_name, .. } => {
            analyze::execute_analyze(engine, session, table_name)
        }
        Statement::Truncate {
            table_names,
            partitions,
            cascade,
            on_cluster,
            ..
        } => execute_truncate(
            engine,
            session,
            table_names,
            partitions,
            cascade,
            on_cluster,
        ),
        other => Err(ExecError::Message(format!(
            "unsupported statement: {other:?}"
        ))),
    }
}

fn execute_text_prepare(
    session: &mut Session,
    name: &Ident,
    statement: &Statement,
) -> Result<QueryResult, ExecError> {
    if matches!(
        statement,
        Statement::Prepare { .. } | Statement::Execute { .. } | Statement::Deallocate { .. }
    ) {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_prepare_nested_unsupported(),
        ));
    }
    let sql = statement.to_string();
    rusql_sql::parse(&sql).map_err(|e| ExecError::Message(e.to_string()))?;
    session.prepare_text_statement(&name.value, sql);
    Ok(QueryResult::Ok { rows_affected: 0 })
}

fn execute_text_execute<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    privileges: &PrivilegeStore,
    name: &ObjectName,
    parameters: &[Expr],
    using: &[Expr],
) -> Result<QueryResult, ExecError> {
    if !parameters.is_empty() {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_execute_using_unsupported(),
        ));
    }
    let stmt_name = object_name_to_string(name);
    let sql = session
        .get_text_prepared(&stmt_name)
        .ok_or_else(|| ExecError::Mysql {
            code: 1243,
            message: rusql_i18n::messages::sql_unknown_prepared_statement(&stmt_name, "EXECUTE"),
        })?
        .to_string();
    let sql = if using.is_empty() {
        sql
    } else {
        let mut params = Vec::with_capacity(using.len());
        for expr in using {
            let value = expr::eval_expr(&Vec::new(), &[], expr, Some(session))?;
            if value.is_empty() {
                params.push(None);
            } else if value == rusql_core::DISPLAY_EMPTY {
                params.push(Some(String::new()));
            } else {
                params.push(Some(value));
            }
        }
        rusql_sql::bind_placeholders(&sql, &params).map_err(|_| ExecError::Mysql {
            code: 1210,
            message: rusql_i18n::messages::sql_incorrect_execute_arguments(),
        })?
    };
    let stmts = rusql_sql::parse(&sql).map_err(|e| ExecError::Message(e.to_string()))?;
    if stmts.len() != 1 {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_prepare_nested_unsupported(),
        ));
    }
    check_statement_privilege(privileges, session, &stmts[0])?;
    let plans = plan(session, stmts);
    execute_one(engine, session, &plans[0], privileges)
}

fn execute_text_deallocate(session: &mut Session, name: &Ident) -> Result<QueryResult, ExecError> {
    if session.deallocate_text_prepared(&name.value) {
        Ok(QueryResult::Ok { rows_affected: 0 })
    } else {
        Err(ExecError::Mysql {
            code: 1243,
            message: rusql_i18n::messages::sql_unknown_prepared_statement(
                &name.value,
                "DEALLOCATE PREPARE",
            ),
        })
    }
}

/// Empty a base table and reset `AUTO_INCREMENT` when present.
///
/// MySQL-shaped OK uses `rows_affected = 0` (not the deleted count). Does not
/// fire `AFTER DELETE` triggers and does not call foreign-key `check_delete`.
fn execute_truncate<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    table_names: &[sqlparser::ast::TruncateTableTarget],
    partitions: &Option<Vec<Expr>>,
    cascade: &Option<sqlparser::ast::TruncateCascadeOption>,
    on_cluster: &Option<Ident>,
) -> Result<QueryResult, ExecError> {
    if partitions.is_some() {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_truncate_partitions_unsupported(),
        ));
    }
    if cascade.is_some() {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_truncate_cascade_unsupported(),
        ));
    }
    if on_cluster.is_some() {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_truncate_on_cluster_unsupported(),
        ));
    }
    if table_names.len() != 1 {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_truncate_multiple_tables_unsupported(),
        ));
    }
    let table = resolve_object_storage_key(session, &table_names[0].name)?;
    if is_truncate_virtual_or_info_schema(&table) {
        return Err(ExecError::Storage(StorageError::table_not_found(&table)));
    }
    if session.catalog.is_view(&table) {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_truncate_not_base_table(&table),
        ));
    }
    let meta = session
        .catalog
        .get_table(&table)
        .cloned()
        .ok_or_else(|| ExecError::Storage(StorageError::table_not_found(&table)))?;
    engine.delete_rows(&table, None)?;
    let has_auto_increment =
        meta.auto_increment_next.is_some() || meta.columns.iter().any(|c| c.auto_increment);
    if has_auto_increment {
        engine.set_auto_increment(&table, 1)?;
        let mut updated = meta;
        updated.auto_increment_next = Some(1);
        session.catalog.create_table(updated);
    }
    Ok(QueryResult::Ok { rows_affected: 0 })
}

fn is_truncate_virtual_or_info_schema(table: &str) -> bool {
    if info_schema::is_information_schema_table(table).is_some() {
        return true;
    }
    let lower = table.to_ascii_lowercase();
    if lower.starts_with("information_schema.") {
        return true;
    }
    let bare = table.rsplit('.').next().unwrap_or(table);
    bare.starts_with("__rusql_")
}

pub(crate) fn execute_set_expr<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    expr: &SetExpr,
    privileges: &PrivilegeStore,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    match expr {
        SetExpr::SetOperation {
            op,
            set_quantifier,
            left,
            right,
        } => match op {
            SetOperator::Union => {
                let union_all = matches!(set_quantifier, SetQuantifier::All);
                let (left_cols, left_rows) = execute_set_expr(engine, session, left, privileges)?;
                let (right_cols, right_rows) =
                    execute_set_expr(engine, session, right, privileges)?;
                if left_cols.len() != right_cols.len() {
                    return Err(ExecError::Message("UNION column count mismatch".into()));
                }
                let mut rows = left_rows;
                rows.extend(right_rows);
                if !union_all {
                    rows = dedupe_rows(rows);
                }
                Ok((left_cols, rows))
            }
            SetOperator::Intersect => {
                if !matches!(
                    set_quantifier,
                    SetQuantifier::None | SetQuantifier::Distinct
                ) {
                    return Err(ExecError::Message(
                        rusql_i18n::messages::sql_intersect_all_unsupported(),
                    ));
                }
                let (left_cols, left_rows) = execute_set_expr(engine, session, left, privileges)?;
                let (right_cols, right_rows) =
                    execute_set_expr(engine, session, right, privileges)?;
                if left_cols.len() != right_cols.len() {
                    return Err(ExecError::Mysql {
                        code: 1222,
                        message: rusql_i18n::messages::sql_set_op_column_count_mismatch(),
                    });
                }
                Ok((left_cols, intersect_distinct_rows(left_rows, right_rows)))
            }
            SetOperator::Except => {
                let except_all = matches!(set_quantifier, SetQuantifier::All);
                if !except_all
                    && !matches!(
                        set_quantifier,
                        SetQuantifier::None | SetQuantifier::Distinct
                    )
                {
                    return Err(ExecError::Message(
                        rusql_i18n::messages::sql_unsupported_set_operator("EXCEPT"),
                    ));
                }
                let (left_cols, left_rows) = execute_set_expr(engine, session, left, privileges)?;
                let (right_cols, right_rows) =
                    execute_set_expr(engine, session, right, privileges)?;
                if left_cols.len() != right_cols.len() {
                    return Err(ExecError::Mysql {
                        code: 1222,
                        message: rusql_i18n::messages::sql_set_op_column_count_mismatch(),
                    });
                }
                let rows = if except_all {
                    except_all_rows(left_rows, right_rows)
                } else {
                    except_distinct_rows(left_rows, right_rows)
                };
                Ok((left_cols, rows))
            }
        },
        SetExpr::Query(q) => {
            let result = execute_one(
                engine,
                session,
                &Plan::Statement(Statement::Query(q.clone())),
                privileges,
            )?;
            match result {
                QueryResult::Rows { columns, rows } => Ok((columns, rows)),
                QueryResult::Ok { .. } => Ok((vec![], vec![])),
            }
        }
        SetExpr::Select(select) => {
            let nested = sqlparser::ast::Query {
                with: None,
                body: Box::new(SetExpr::Select(select.clone())),
                order_by: None,
                limit: None,
                limit_by: vec![],
                offset: None,
                fetch: None,
                locks: vec![],
                for_clause: None,
                settings: None,
                format_clause: None,
            };
            let result = execute_one(
                engine,
                session,
                &Plan::Statement(Statement::Query(Box::new(nested))),
                privileges,
            )?;
            match result {
                QueryResult::Rows { columns, rows } => Ok((columns, rows)),
                QueryResult::Ok { .. } => Ok((vec![], vec![])),
            }
        }
        SetExpr::Values(values) => execute_values(engine, session, values),
        other => Err(ExecError::Message(format!(
            "unsupported set expression: {other:?}"
        ))),
    }
}

pub(crate) fn dedupe_rows(rows: Vec<Row>) -> Vec<Row> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let key = row
            .iter()
            .map(|cell| {
                if cell.parse::<f64>().is_ok() {
                    cell.clone()
                } else {
                    rusql_core::Collation::Utf8Mb4_0900AiCi.weight(cell)
                }
            })
            .collect::<Vec<_>>()
            .join("\x1f");
        if seen.insert(key) {
            out.push(row);
        }
    }
    out
}

/// Distinct INTERSECT: rows present in both sides, once, in left-side order.
fn intersect_distinct_rows(left: Vec<Row>, right: Vec<Row>) -> Vec<Row> {
    let right_keys: HashSet<String> = right.iter().map(|row| row.join("\x1f")).collect();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for row in left {
        let key = row.join("\x1f");
        if right_keys.contains(&key) && seen.insert(key) {
            out.push(row);
        }
    }
    out
}

/// Distinct EXCEPT: rows on the left that never appear on the right, once, in left-side order.
fn except_distinct_rows(left: Vec<Row>, right: Vec<Row>) -> Vec<Row> {
    let right_keys: HashSet<String> = right.iter().map(|row| row.join("\x1f")).collect();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for row in left {
        let key = row.join("\x1f");
        if !right_keys.contains(&key) && seen.insert(key) {
            out.push(row);
        }
    }
    out
}

/// EXCEPT ALL: multiset difference — leftover left duplicates stay, in left-side order.
fn except_all_rows(left: Vec<Row>, right: Vec<Row>) -> Vec<Row> {
    let mut right_counts: HashMap<String, usize> = HashMap::new();
    for row in &right {
        *right_counts.entry(row.join("\x1f")).or_insert(0) += 1;
    }
    let mut out = Vec::new();
    for row in left {
        let key = row.join("\x1f");
        match right_counts.get_mut(&key) {
            Some(count) if *count > 0 => {
                *count -= 1;
            }
            _ => out.push(row),
        }
    }
    out
}

/// Apply `SELECT DISTINCT` after projection and before `ORDER BY` / `LIMIT`.
fn apply_select_distinct(
    select: &sqlparser::ast::Select,
    rows: Vec<Row>,
) -> Result<Vec<Row>, ExecError> {
    match &select.distinct {
        None => Ok(rows),
        Some(Distinct::Distinct) => Ok(dedupe_rows(rows)),
        Some(Distinct::On(_)) => Err(ExecError::Message("DISTINCT ON is not supported".into())),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JoinKind {
    Inner,
    Left,
    Right,
    Full,
}

#[derive(Clone)]
pub(crate) struct JoinSide {
    table_name: String,
    alias: String,
    columns: Vec<String>,
}

pub(crate) fn join_side_from_factor(
    factor: &TableFactor,
    session: &Session,
) -> Result<JoinSide, ExecError> {
    let TableFactor::Table { name, alias, .. } = factor else {
        return Err(ExecError::Message("JOIN requires base tables".into()));
    };
    let table_name = resolve_object_storage_key(session, name)?;
    let alias = alias
        .as_ref()
        .map(|a| a.name.value.clone())
        .unwrap_or_else(|| {
            table_name
                .rsplit('.')
                .next()
                .unwrap_or(table_name.as_str())
                .to_string()
        });
    let columns = session
        .catalog
        .get_table(&table_name)
        .map(|m| m.columns.iter().map(|c| c.name.clone()).collect())
        .unwrap_or_default();
    Ok(JoinSide {
        table_name,
        alias,
        columns,
    })
}

pub(crate) fn scan_table_factor<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    factor: &TableFactor,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    let (_, columns, rows) = scan_table_or_view(engine, session, factor)?;
    Ok((columns, rows))
}

fn scan_table_or_view<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    factor: &TableFactor,
) -> Result<(String, Vec<String>, Vec<Row>), ExecError> {
    let side = join_side_from_factor(factor, session)?;
    if session.catalog.is_view(&side.table_name) {
        let privileges = PrivilegeStore::new();
        let result = execute_view_query(engine, session, &side.table_name, &privileges)?;
        let QueryResult::Rows { columns, rows } = result else {
            return Ok((side.alias, Vec::new(), Vec::new()));
        };
        return Ok((side.alias, columns, rows));
    }
    let rows = engine.scan(&side.table_name)?;
    Ok((side.alias, side.columns, rows))
}

pub(crate) struct JoinKey {
    left_qualifier: String,
    left_col: String,
    right_qualifier: String,
    right_col: String,
}

fn qualified_column(expr: &Expr) -> Result<(String, String), ExecError> {
    match expr {
        Expr::CompoundIdentifier(parts) if parts.len() >= 2 => Ok((
            parts[parts.len() - 2].value.clone(),
            parts.last().unwrap().value.clone(),
        )),
        Expr::Identifier(id) => Ok((String::new(), id.value.clone())),
        other => Err(ExecError::Message(format!(
            "unsupported JOIN column: {other:?}"
        ))),
    }
}

pub(crate) fn parse_join_on_eq(expr: &Expr) -> Result<JoinKey, ExecError> {
    let Expr::BinaryOp {
        left,
        op: BinaryOperator::Eq,
        right,
    } = expr
    else {
        return Err(ExecError::Message("JOIN ON requires equality".into()));
    };
    let (left_qualifier, left_col) = qualified_column(left)?;
    let (right_qualifier, right_col) = qualified_column(right)?;
    Ok(JoinKey {
        left_qualifier,
        left_col,
        right_qualifier,
        right_col,
    })
}

fn side_matches(side: &JoinSide, qualifier: &str) -> bool {
    let bare = |name: &str| name.rsplit('.').next().unwrap_or(name).to_string();
    side.alias.eq_ignore_ascii_case(qualifier)
        || side.table_name.eq_ignore_ascii_case(qualifier)
        || bare(&side.alias).eq_ignore_ascii_case(qualifier)
        || bare(&side.table_name).eq_ignore_ascii_case(qualifier)
}

fn locate_join_column(
    left: &JoinSide,
    right: &JoinSide,
    qualifier: &str,
    column: &str,
) -> Result<(bool, usize), ExecError> {
    if !qualifier.is_empty() {
        if side_matches(left, qualifier) {
            let idx = left
                .columns
                .iter()
                .position(|c| c.eq_ignore_ascii_case(column))
                .ok_or_else(|| ExecError::Message(format!("unknown column '{column}'")))?;
            return Ok((true, idx));
        }
        if side_matches(right, qualifier) {
            let idx = right
                .columns
                .iter()
                .position(|c| c.eq_ignore_ascii_case(column))
                .ok_or_else(|| ExecError::Message(format!("unknown column '{column}'")))?;
            return Ok((false, idx));
        }
        return Err(ExecError::Message(
            "JOIN ON qualifiers do not match FROM tables".into(),
        ));
    }
    let on_left = left
        .columns
        .iter()
        .position(|c| c.eq_ignore_ascii_case(column));
    let on_right = right
        .columns
        .iter()
        .position(|c| c.eq_ignore_ascii_case(column));
    match (on_left, on_right) {
        (Some(idx), None) => Ok((true, idx)),
        (None, Some(idx)) => Ok((false, idx)),
        (Some(_), Some(_)) => Err(ExecError::Mysql {
            code: 1052,
            message: rusql_i18n::messages::sql_ambiguous_column(column),
        }),
        (None, None) => Err(ExecError::Message(format!("unknown column '{column}'"))),
    }
}

pub(crate) fn join_key_indices(
    left: &JoinSide,
    right: &JoinSide,
    key: &JoinKey,
) -> Result<(usize, usize), ExecError> {
    let (left_on_left, left_idx) =
        locate_join_column(left, right, &key.left_qualifier, &key.left_col)?;
    let (right_on_left, right_idx) =
        locate_join_column(left, right, &key.right_qualifier, &key.right_col)?;
    match (left_on_left, right_on_left) {
        (true, false) => Ok((left_idx, right_idx)),
        (false, true) => Ok((right_idx, left_idx)),
        _ => Err(ExecError::Message(
            "JOIN ON qualifiers do not match FROM tables".into(),
        )),
    }
}

fn null_row(width: usize) -> Row {
    vec![String::new(); width]
}

/// MySQL join equality is unknown when either side is NULL.
fn join_values_match(left: Option<&String>, right: Option<&String>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) if !left.is_empty() && !right.is_empty() => left == right,
        _ => false,
    }
}

pub(crate) fn nested_loop_join(
    kind: JoinKind,
    left: &JoinSide,
    left_rows: Vec<Row>,
    right: &JoinSide,
    right_rows: Vec<Row>,
    key: &JoinKey,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    let (left_idx, right_idx) = join_key_indices(left, right, key)?;

    let mut combined_columns = left.columns.clone();
    combined_columns.extend(right.columns.clone());

    let rows_match = |lr: &Row, rr: &Row| join_values_match(lr.get(left_idx), rr.get(right_idx));

    let mut out = Vec::new();
    match kind {
        JoinKind::Inner => {
            for lr in left_rows {
                for rr in &right_rows {
                    if rows_match(&lr, rr) {
                        let mut row = lr.clone();
                        row.extend(rr.clone());
                        out.push(row);
                    }
                }
            }
        }
        JoinKind::Left => {
            for lr in left_rows {
                let mut matched = false;
                for rr in &right_rows {
                    if rows_match(&lr, rr) {
                        let mut row = lr.clone();
                        row.extend(rr.clone());
                        out.push(row);
                        matched = true;
                    }
                }
                if !matched {
                    let mut row = lr;
                    row.extend(null_row(right.columns.len()));
                    out.push(row);
                }
            }
        }
        JoinKind::Right => {
            for rr in right_rows {
                let mut matched = false;
                for lr in &left_rows {
                    if rows_match(lr, &rr) {
                        let mut row = lr.clone();
                        row.extend(rr.clone());
                        out.push(row);
                        matched = true;
                    }
                }
                if !matched {
                    let mut row = null_row(left.columns.len());
                    row.extend(rr);
                    out.push(row);
                }
            }
        }
        JoinKind::Full => {
            let mut right_matched = vec![false; right_rows.len()];
            for lr in left_rows {
                let mut matched = false;
                for (ri, rr) in right_rows.iter().enumerate() {
                    if rows_match(&lr, rr) {
                        let mut row = lr.clone();
                        row.extend(rr.clone());
                        out.push(row);
                        matched = true;
                        right_matched[ri] = true;
                    }
                }
                if !matched {
                    let mut row = lr;
                    row.extend(null_row(right.columns.len()));
                    out.push(row);
                }
            }
            for (ri, rr) in right_rows.into_iter().enumerate() {
                if !right_matched[ri] {
                    let mut row = null_row(left.columns.len());
                    row.extend(rr);
                    out.push(row);
                }
            }
        }
    }
    Ok((combined_columns, out))
}

/// SQLTools lists functions and procedures with a left join from
/// `information_schema.ROUTINES` to a derived `PARAMETERS` aggregate.
/// The derived side only supplies `args`. An empty argument list is `""`.
fn try_sqltools_routines_listing(
    session: &mut Session,
    select: &sqlparser::ast::Select,
    from: &sqlparser::ast::TableWithJoins,
    order_by: Option<&OrderBy>,
    offset: Option<usize>,
    limit: Option<usize>,
) -> Result<Option<QueryResult>, ExecError> {
    if from.joins.len() != 1 {
        return Ok(None);
    }
    let TableFactor::Table { name, .. } = &from.relation else {
        return Ok(None);
    };
    let key = resolve_object_storage_key(session, name)?;
    if info_schema::is_information_schema_table(&key) != Some("routines") {
        return Ok(None);
    }
    let join = &from.joins[0];
    if !matches!(join.relation, TableFactor::Derived { .. }) {
        return Ok(None);
    }
    if !matches!(
        join.join_operator,
        JoinOperator::LeftOuter(JoinConstraint::On(_)) | JoinOperator::Inner(JoinConstraint::On(_))
    ) {
        return Ok(None);
    }
    let mut rows = Vec::new();
    let mut procedures: Vec<_> = session.catalog.iter_procedures().cloned().collect();
    procedures.sort_by(|a, b| a.schema.cmp(&b.schema).then_with(|| a.name.cmp(&b.name)));
    for procedure in procedures {
        let args = routine_arg_list(procedure.parameters());
        rows.push(vec![
            procedure.schema,
            procedure.name,
            "PROCEDURE".into(),
            "NULL".into(),
            "NULL".into(),
            args,
        ]);
    }
    let mut functions: Vec<_> = session.catalog.iter_functions().cloned().collect();
    functions.sort_by(|a, b| a.schema.cmp(&b.schema).then_with(|| a.name.cmp(&b.name)));
    for function in functions {
        let return_type = function.return_type.clone();
        rows.push(vec![
            function.schema,
            function.name,
            "FUNCTION".into(),
            return_type.clone(),
            return_type,
            String::new(),
        ]);
    }
    let scanned = QueryResult::Rows {
        columns: vec![
            "ROUTINE_SCHEMA".into(),
            "ROUTINE_NAME".into(),
            "ROUTINE_TYPE".into(),
            "DTD_IDENTIFIER".into(),
            "DATA_TYPE".into(),
            "args".into(),
        ],
        rows,
    };
    Ok(Some(finish_information_schema_select(
        session, scanned, select, order_by, offset, limit,
    )?))
}

fn routine_arg_list<'a>(params: impl Iterator<Item = (u32, &'a str, &'a str, &'a str)>) -> String {
    let mut items: Vec<_> = params.filter(|(_, _, _, ty)| !ty.is_empty()).collect();
    items.sort_by_key(|item| item.0);
    items
        .into_iter()
        .map(|(_, _, _, ty)| ty.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// SQLTools lists columns with a join of `COLUMNS`, `KEY_COLUMN_USAGE`, and `TABLES`.
/// The selected foreign-key flag is `REFERENCED_COLUMN_NAME`. One row per column
/// is enough. The join is not executed as a general multi-table join.
fn try_sqltools_columns_listing<E: StorageEngine>(
    engine: &E,
    session: &mut Session,
    select: &sqlparser::ast::Select,
    from: &sqlparser::ast::TableWithJoins,
    order_by: Option<&OrderBy>,
    offset: Option<usize>,
    limit: Option<usize>,
) -> Result<Option<QueryResult>, ExecError> {
    let TableFactor::Table { name, .. } = &from.relation else {
        return Ok(None);
    };
    let key = object_name_to_string(name);
    if info_schema::is_information_schema_table(&key) != Some("columns") {
        return Ok(None);
    }
    if from.joins.is_empty() {
        return Ok(None);
    }
    for join in &from.joins {
        let TableFactor::Table { name, .. } = &join.relation else {
            return Ok(None);
        };
        let kind = info_schema::is_information_schema_table(&object_name_to_string(name));
        if !matches!(kind, Some("tables" | "key_column_usage")) {
            return Ok(None);
        }
        if !matches!(
            join.join_operator,
            JoinOperator::Inner(_) | JoinOperator::LeftOuter(_)
        ) {
            return Ok(None);
        }
    }
    let scanned = info_schema::scan_sqltools_column_listing(engine, session)?;
    Ok(Some(finish_information_schema_select(
        session, scanned, select, order_by, offset, limit,
    )?))
}

fn execute_join_select<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    select: &sqlparser::ast::Select,
    from: &sqlparser::ast::TableWithJoins,
    order_by: Option<&OrderBy>,
    offset: Option<usize>,
    limit: Option<usize>,
) -> Result<QueryResult, ExecError> {
    if let Some(result) =
        try_sqltools_columns_listing(engine, session, select, from, order_by, offset, limit)?
    {
        return Ok(result);
    }
    if let Some(result) =
        try_sqltools_routines_listing(session, select, from, order_by, offset, limit)?
    {
        return Ok(result);
    }
    let (table_columns, mut rows) = if select.from.len() > 1
        && select
            .from
            .iter()
            .any(|from| !from.joins.is_empty() || from_has_nested_join(from))
    {
        cartesian_nested_from(engine, session, select)?
    } else if from_is_cartesian(select) {
        cartesian_from(engine, session, select)?
    } else {
        join_tables(engine, session, select)?
    };

    if let Some(filter) = parse_where_with_subqueries(select.selection.as_ref())? {
        rows = filter_inline_rows(engine, session, rows, &table_columns, &filter, &[], None)?;
    }

    if select_has_group_by(select) || select_has_aggregate(select) {
        let (mut columns, rows) = if select_has_group_by(select) {
            execute_group_by_with_session(
                select,
                &table_columns,
                rows,
                Some(session),
                &engine.index_metas(),
            )?
        } else {
            execute_scalar_aggregate(select, &table_columns, rows)?
        };
        apply_statement_column_names(session, select, &mut columns);
        let rows = apply_select_distinct(select, rows)?;
        let order_by = if order_by.is_some_and(|order| {
            order.exprs.iter().any(|item| {
                expr_column_name(&item.expr)
                    .ok()
                    .is_some_and(|col| column_ref::resolve_column_index(&columns, &col).is_err())
            })
        }) {
            None
        } else {
            order_by
        };
        let rows = finish_row_set(session, rows, &columns, order_by, offset, limit, &[])?;
        return Ok(QueryResult::Rows { columns, rows });
    }

    let (rows, order_by) = order_join_source_rows(rows, &table_columns, order_by)?;
    let wildcard_columns = join_star_names(select, &table_columns);
    let (columns, rows) = if select_is_star_only(select) {
        project_join_star(select, &table_columns, &wildcard_columns, rows)?
    } else {
        eval_or_project_select(
            engine,
            session,
            select,
            table_columns,
            &wildcard_columns,
            rows,
        )?
    };
    let rows = apply_select_distinct(select, rows)?;
    let rows = finish_row_set(session, rows, &columns, order_by, offset, limit, &[])?;
    Ok(QueryResult::Rows { columns, rows })
}

/// Sort joined source rows when ORDER BY names a source column that projection drops.
fn order_join_source_rows<'a>(
    rows: Vec<Row>,
    table_columns: &[String],
    order_by: Option<&'a OrderBy>,
) -> Result<(Vec<Row>, Option<&'a OrderBy>), ExecError> {
    let Some(order) = order_by else {
        return Ok((rows, None));
    };
    if order.exprs.is_empty() {
        return Ok((rows, order_by));
    }
    let mut keys = Vec::new();
    for ob in &order.exprs {
        let Ok(col) = expr_column_name(&ob.expr) else {
            return Ok((rows, order_by));
        };
        let Ok(idx) = column_ref::resolve_column_index(table_columns, &col) else {
            return Ok((rows, order_by));
        };
        keys.push(SortKey {
            col_idx: idx,
            ascending: ob.asc.unwrap_or(true),
            collation: DEFAULT_COLLATION,
        });
    }
    Ok((apply_order_by(rows, &keys), None))
}

/// MySQL rejects `USE INDEX`, `IGNORE INDEX`, and `FORCE INDEX` names that the table does not have.
fn reject_missing_index_hints<E: StorageEngine>(
    engine: &E,
    session: &Session,
) -> Result<(), ExecError> {
    let sql = session.statement_sql.as_str();
    let lower = sql.to_ascii_lowercase();
    if !lower.contains(" index") {
        return Ok(());
    }
    let bytes = sql.as_bytes();
    let mut i = 0usize;
    while i < sql.len() {
        let rest = &lower[i..];
        let hint = ["ignore index", "use index", "force index"]
            .into_iter()
            .find(|word| rest.starts_with(word));
        let Some(word) = hint else {
            i += 1;
            continue;
        };
        let table = table_name_before_hint(sql, i);
        let mut at = i + word.len();
        while bytes.get(at).is_some_and(|b| b.is_ascii_whitespace()) {
            at += 1;
        }
        if bytes.get(at) != Some(&b'(') {
            i += word.len();
            continue;
        }
        let Some(close) = sql[at..].find(')') else {
            break;
        };
        let list = &sql[at + 1..at + close];
        if let Some(table) = table {
            for raw in list.split(',') {
                let key = raw.trim().trim_matches('`');
                if key.is_empty() {
                    continue;
                }
                if !table_has_key(engine, session, &table, key) {
                    return Err(ExecError::Mysql {
                        code: 1176,
                        message: rusql_i18n::messages::sql_key_does_not_exist(key, &table),
                    });
                }
            }
        }
        i = at + close + 1;
    }
    Ok(())
}

fn table_name_before_hint(sql: &str, hint_at: usize) -> Option<String> {
    let before = sql[..hint_at].trim_end();
    let token = before
        .rsplit(|ch: char| ch.is_whitespace() || ch == ',' || ch == '(')
        .find(|part| !part.is_empty())?;
    let bare = token.rsplit('.').next().unwrap_or(token).trim_matches('`');
    if bare.is_empty() {
        None
    } else {
        Some(bare.to_string())
    }
}

fn table_has_key<E: StorageEngine>(engine: &E, session: &Session, table: &str, key: &str) -> bool {
    let storage = if table.contains('.') {
        table.to_string()
    } else {
        format!("{}.{}", session.database, table)
    };
    let Some(meta) = session.catalog.get_table(&storage) else {
        return true;
    };
    if key.eq_ignore_ascii_case("PRIMARY") && meta.columns.iter().any(|column| column.primary_key) {
        return true;
    }
    engine.index_metas().iter().any(|index| {
        index.name.eq_ignore_ascii_case(key)
            && (index.table.eq_ignore_ascii_case(&storage)
                || index
                    .table
                    .rsplit('.')
                    .next()
                    .is_some_and(|name| name.eq_ignore_ascii_case(table)))
    })
}

fn select_is_star_only(select: &sqlparser::ast::Select) -> bool {
    !select.projection.is_empty()
        && select.projection.iter().all(|item| {
            matches!(
                item,
                SelectItem::Wildcard(_) | SelectItem::QualifiedWildcard(_, _)
            )
        })
}

fn join_star_names(select: &sqlparser::ast::Select, table_columns: &[String]) -> Vec<String> {
    join_star_plan(select, table_columns)
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

/// `SELECT *` names and source indexes. USING columns appear once.
fn join_star_plan(
    select: &sqlparser::ast::Select,
    table_columns: &[String],
) -> Vec<(String, usize)> {
    let mut using = using_columns(select);
    if using.is_empty() {
        using = table_columns
            .iter()
            .filter(|name| !name.contains('.'))
            .cloned()
            .collect();
    }
    let using_aliases = using_join_aliases(select);
    let physical: Vec<(usize, &String)> = table_columns
        .iter()
        .enumerate()
        .filter(|(_, name)| name.contains('.'))
        .collect();
    if using.is_empty() {
        return physical
            .into_iter()
            .map(|(index, name)| (column_ref::bare_column(name).to_string(), index))
            .collect();
    }
    let outer_using = select.from.iter().any(|from| {
        from.joins.iter().any(|join| {
            matches!(
                join.join_operator,
                JoinOperator::Inner(JoinConstraint::Using(_) | JoinConstraint::Natural)
                    | JoinOperator::LeftOuter(JoinConstraint::Using(_) | JoinConstraint::Natural)
                    | JoinOperator::RightOuter(JoinConstraint::Using(_) | JoinConstraint::Natural)
                    | JoinOperator::FullOuter(JoinConstraint::Using(_) | JoinConstraint::Natural)
            )
        })
    });
    if !outer_using {
        // USING inside a parenthesized join coalesces that join only. The outer
        // SELECT * keeps FROM order, including a later comma or ON join.
        return star_columns_in_from_order(select, table_columns);
    }
    let right_first = select.from.first().is_some_and(|from| {
        from.joins.iter().any(|join| {
            matches!(
                join.join_operator,
                JoinOperator::RightOuter(JoinConstraint::Using(_))
            )
        })
    });
    let mut plan = Vec::new();
    for column in &using {
        if let Ok(index) = column_ref::resolve_column_index(table_columns, column) {
            plan.push((column.clone(), index));
        }
    }
    let left_alias = physical
        .first()
        .and_then(|(_, name)| name.split_once('.').map(|(qual, _)| qual.to_string()));
    let mut left = Vec::new();
    let mut right = Vec::new();
    for (index, name) in physical {
        let bare = column_ref::bare_column(name);
        let qual = name.split_once('.').map(|(qual, _)| qual).unwrap_or("");
        if using.iter().any(|column| column.eq_ignore_ascii_case(bare))
            && (using_aliases.is_empty()
                || using_aliases
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(qual)))
        {
            continue;
        }
        let qual = name.split_once('.').map(|(qual, _)| qual).unwrap_or("");
        if left_alias
            .as_deref()
            .is_some_and(|alias| alias.eq_ignore_ascii_case(qual))
        {
            left.push((bare.to_string(), index));
        } else {
            right.push((bare.to_string(), index));
        }
    }
    if right_first {
        plan.extend(right);
        plan.extend(left);
    } else {
        plan.extend(left);
        plan.extend(right);
    }
    plan
}

fn using_columns(select: &sqlparser::ast::Select) -> Vec<String> {
    let mut columns = Vec::new();
    for from in &select.from {
        collect_using_columns(from, &mut columns);
    }
    columns
}

fn collect_using_columns(from: &sqlparser::ast::TableWithJoins, columns: &mut Vec<String>) {
    collect_factor_using(&from.relation, columns);
    for join in &from.joins {
        collect_factor_using(&join.relation, columns);
        let ids = match &join.join_operator {
            JoinOperator::Inner(JoinConstraint::Using(ids))
            | JoinOperator::LeftOuter(JoinConstraint::Using(ids))
            | JoinOperator::RightOuter(JoinConstraint::Using(ids))
            | JoinOperator::FullOuter(JoinConstraint::Using(ids)) => ids,
            _ => continue,
        };
        for id in ids {
            if !columns
                .iter()
                .any(|column: &String| column.eq_ignore_ascii_case(&id.value))
            {
                columns.push(id.value.clone());
            }
        }
    }
}

fn star_columns_in_from_order(
    select: &sqlparser::ast::Select,
    table_columns: &[String],
) -> Vec<(String, usize)> {
    let mut plan = Vec::new();
    let mut used = vec![false; table_columns.len()];
    for from in &select.from {
        append_factor_star(&from.relation, table_columns, &mut used, &mut plan);
        for join in &from.joins {
            append_factor_star(&join.relation, table_columns, &mut used, &mut plan);
        }
    }
    plan
}

fn append_factor_star(
    factor: &TableFactor,
    table_columns: &[String],
    used: &mut [bool],
    plan: &mut Vec<(String, usize)>,
) {
    match factor {
        TableFactor::NestedJoin {
            table_with_joins, ..
        } => {
            let mut nested = sqlparser::ast::Select {
                select_token: sqlparser::ast::helpers::attached_token::AttachedToken::empty(),
                distinct: None,
                top: None,
                top_before_distinct: false,
                projection: vec![],
                into: None,
                from: vec![*table_with_joins.clone()],
                lateral_views: vec![],
                prewhere: None,
                selection: None,
                group_by: sqlparser::ast::GroupByExpr::Expressions(vec![], vec![]),
                cluster_by: vec![],
                distribute_by: vec![],
                sort_by: vec![],
                having: None,
                named_window: vec![],
                qualify: None,
                window_before_qualify: false,
                value_table_mode: None,
                connect_by: None,
            };
            let _ = &mut nested;
            for (name, index) in join_star_plan(&nested, table_columns) {
                if !used.get(index).copied().unwrap_or(true) {
                    used[index] = true;
                    plan.push((name, index));
                }
            }
        }
        TableFactor::Table { name, alias, .. } => {
            let alias = alias
                .as_ref()
                .map(|item| item.name.value.clone())
                .unwrap_or_else(|| object_name_to_string(name));
            let bare = alias.rsplit('.').next().unwrap_or(alias.as_str());
            for (index, column) in table_columns.iter().enumerate() {
                if used[index] || !column.contains('.') {
                    continue;
                }
                let qual = column.split_once('.').map(|(qual, _)| qual).unwrap_or("");
                if qual.eq_ignore_ascii_case(bare) {
                    used[index] = true;
                    plan.push((column_ref::bare_column(column).to_string(), index));
                }
            }
        }
        _ => {}
    }
}

fn using_join_aliases(select: &sqlparser::ast::Select) -> Vec<String> {
    let mut aliases = Vec::new();
    for from in &select.from {
        collect_using_aliases(from, &mut aliases);
    }
    aliases
}

fn collect_using_aliases(from: &sqlparser::ast::TableWithJoins, aliases: &mut Vec<String>) {
    let join_uses = from.joins.iter().any(|join| {
        matches!(
            join.join_operator,
            JoinOperator::Inner(JoinConstraint::Using(_) | JoinConstraint::Natural)
                | JoinOperator::LeftOuter(JoinConstraint::Using(_) | JoinConstraint::Natural)
                | JoinOperator::RightOuter(JoinConstraint::Using(_) | JoinConstraint::Natural)
                | JoinOperator::FullOuter(JoinConstraint::Using(_) | JoinConstraint::Natural)
        )
    });
    if join_uses {
        collect_factor_alias(&from.relation, aliases);
        for join in &from.joins {
            collect_factor_alias(&join.relation, aliases);
        }
    } else {
        collect_using_aliases_in_factor(&from.relation, aliases);
        for join in &from.joins {
            collect_using_aliases_in_factor(&join.relation, aliases);
        }
    }
}

fn collect_using_aliases_in_factor(factor: &TableFactor, aliases: &mut Vec<String>) {
    if let TableFactor::NestedJoin {
        table_with_joins, ..
    } = factor
    {
        collect_using_aliases(table_with_joins, aliases);
    }
}

fn collect_factor_alias(factor: &TableFactor, aliases: &mut Vec<String>) {
    match factor {
        TableFactor::Table { name, alias, .. } => {
            let alias = alias
                .as_ref()
                .map(|item| item.name.value.clone())
                .unwrap_or_else(|| object_name_to_string(name));
            let bare = alias
                .rsplit('.')
                .next()
                .unwrap_or(alias.as_str())
                .to_string();
            if !aliases.iter().any(|item| item.eq_ignore_ascii_case(&bare)) {
                aliases.push(bare);
            }
        }
        TableFactor::NestedJoin {
            table_with_joins, ..
        } => {
            collect_factor_alias(&table_with_joins.relation, aliases);
            for join in &table_with_joins.joins {
                collect_factor_alias(&join.relation, aliases);
            }
        }
        _ => {}
    }
}

fn collect_factor_using(factor: &TableFactor, columns: &mut Vec<String>) {
    if let TableFactor::NestedJoin {
        table_with_joins, ..
    } = factor
    {
        collect_using_columns(table_with_joins, columns);
    }
}

fn project_join_star(
    select: &sqlparser::ast::Select,
    table_columns: &[String],
    star_names: &[String],
    rows: Vec<Row>,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    let mut names = Vec::new();
    let mut indices = Vec::new();
    for item in &select.projection {
        match item {
            SelectItem::Wildcard(_) => {
                let plan = join_star_plan(select, table_columns);
                for (name, index) in plan {
                    names.push(name);
                    indices.push(index);
                }
                let _ = star_names;
            }
            SelectItem::QualifiedWildcard(prefix, _) => {
                let prefix = object_name_to_string(prefix);
                let bare = prefix.rsplit('.').next().unwrap_or(prefix.as_str());
                for name in table_columns {
                    if let Some((qual, _)) = name.split_once('.') {
                        if qual.eq_ignore_ascii_case(bare)
                            || qual
                                .rsplit('.')
                                .next()
                                .is_some_and(|part| part.eq_ignore_ascii_case(bare))
                        {
                            names.push(column_ref::bare_column(name).to_string());
                            indices.push(column_ref::resolve_column_index(table_columns, name)?);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let rows = rows
        .into_iter()
        .map(|row| {
            indices
                .iter()
                .map(|index| row.get(*index).cloned().unwrap_or_default())
                .collect()
        })
        .collect();
    Ok((names, rows))
}

fn eval_join_factor<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    factor: &TableFactor,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    match factor {
        TableFactor::NestedJoin {
            table_with_joins, ..
        } => eval_table_with_joins(engine, session, table_with_joins),
        TableFactor::Table { .. } => {
            let (alias, columns, rows) = scan_table_or_view(engine, session, factor)?;
            Ok((column_ref::qualify_columns(&alias, &columns), rows))
        }
        _ => Err(ExecError::Message("JOIN requires base tables".into())),
    }
}

fn eval_table_with_joins<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    from: &sqlparser::ast::TableWithJoins,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    reject_ambiguous_using_before_join(session, from)?;
    let (mut columns, mut rows) = eval_join_factor(engine, session, &from.relation)?;
    let mut coalesced = Vec::new();
    for join in &from.joins {
        let (right_columns, right_rows) = eval_join_factor(engine, session, &join.relation)?;
        if let JoinOperator::Inner(JoinConstraint::Using(ids))
        | JoinOperator::LeftOuter(JoinConstraint::Using(ids))
        | JoinOperator::RightOuter(JoinConstraint::Using(ids))
        | JoinOperator::FullOuter(JoinConstraint::Using(ids)) = &join.join_operator
        {
            for id in ids {
                reject_ambiguous_join_column(&columns, &id.value)?;
            }
        }
        let (kind, keys, on_filter) = join_keys(&join.join_operator, &right_columns, &columns)?;
        if kind == JoinKind::Inner
            && keys.len() == 1
            && on_filter.is_none()
            && from.joins.len() == 1
            && matches!(from.relation, TableFactor::Table { .. })
            && matches!(join.relation, TableFactor::Table { .. })
        {
            let left = join_side_from_factor(&from.relation, session)?;
            let right = join_side_from_factor(&join.relation, session)?;
            let key = JoinKey {
                left_qualifier: String::new(),
                left_col: keys[0].0.clone(),
                right_qualifier: String::new(),
                right_col: keys[0].1.clone(),
            };
            if let Ok((_, mut joined_rows)) =
                join_hash::hash_inner_join(&left, rows.clone(), &right, right_rows.clone(), &key)
            {
                columns.extend(right_columns);
                append_named_using_columns(&[], &mut columns, &mut joined_rows, false)?;
                return Ok((columns, joined_rows));
            }
        }
        if let Some(filter) = on_filter.as_ref() {
            reject_join_on_outside_scope(filter, &columns, &right_columns)?;
        }
        let joined = join_relations(
            &columns,
            &rows,
            &right_columns,
            &right_rows,
            kind,
            &keys,
            on_filter.as_ref(),
        )?;
        columns = joined.0;
        rows = joined.1;
        let coalesce_keys = matches!(
            join.join_operator,
            JoinOperator::Inner(JoinConstraint::Using(_) | JoinConstraint::Natural)
                | JoinOperator::LeftOuter(JoinConstraint::Using(_) | JoinConstraint::Natural)
                | JoinOperator::RightOuter(JoinConstraint::Using(_) | JoinConstraint::Natural)
                | JoinOperator::FullOuter(JoinConstraint::Using(_) | JoinConstraint::Natural)
        );
        if coalesce_keys {
            let right_join = matches!(join.join_operator, JoinOperator::RightOuter(_));
            let mut step = Vec::new();
            for (left_name, _) in &keys {
                if !left_name.contains('.')
                    && !coalesced
                        .iter()
                        .any(|name: &String| name.eq_ignore_ascii_case(left_name))
                {
                    coalesced.push(left_name.clone());
                    step.push(left_name.clone());
                }
            }
            append_named_using_columns(&step, &mut columns, &mut rows, right_join)?;
        }
    }
    let right_join = from
        .joins
        .iter()
        .any(|join| matches!(join.join_operator, JoinOperator::RightOuter(_)));
    append_named_using_columns(&coalesced, &mut columns, &mut rows, right_join)?;
    Ok((columns, rows))
}

fn join_tables<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    select: &sqlparser::ast::Select,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    if select.from.len() != 1 {
        return Err(ExecError::Message("only single JOIN supported".into()));
    }
    let from = &select.from[0];
    if from.joins.is_empty() && !matches!(from.relation, TableFactor::NestedJoin { .. }) {
        return Err(ExecError::Message("JOIN required".into()));
    }
    eval_table_with_joins(engine, session, from)
}

fn join_relations(
    left_columns: &[String],
    left_rows: &[Row],
    right_columns: &[String],
    right_rows: &[Row],
    kind: JoinKind,
    keys: &[(String, String)],
    on_filter: Option<&Expr>,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    let mut next = Vec::new();
    let mut right_matched = vec![false; right_rows.len()];
    let mut combined_columns = left_columns.to_vec();
    combined_columns.extend(right_columns.iter().cloned());
    for left_row in left_rows {
        let mut matched = false;
        for (right_index, right_row) in right_rows.iter().enumerate() {
            if !join_row_matches(left_row, right_row, left_columns, right_columns, keys)? {
                continue;
            }
            let mut row = left_row.clone();
            row.extend(right_row.iter().cloned());
            if let Some(filter) = on_filter {
                if !join_on_keeps(&row, &combined_columns, filter)? {
                    continue;
                }
            }
            next.push(row);
            matched = true;
            right_matched[right_index] = true;
        }
        if !matched && matches!(kind, JoinKind::Left | JoinKind::Full) {
            let mut row = left_row.clone();
            row.extend(null_row(right_columns.len()));
            next.push(row);
        }
    }
    if matches!(kind, JoinKind::Right | JoinKind::Full) {
        for (right_index, right_row) in right_rows.iter().enumerate() {
            if !right_matched[right_index] {
                let mut row = null_row(left_columns.len());
                row.extend(right_row.iter().cloned());
                next.push(row);
            }
        }
    }
    Ok((combined_columns, next))
}

/// A JOIN ... ON clause can name only the tables in that join.
fn reject_join_on_outside_scope(
    filter: &Expr,
    left_columns: &[String],
    right_columns: &[String],
) -> Result<(), ExecError> {
    let mut names = Vec::new();
    collect_join_on_names(filter, &mut names);
    for name in names {
        let Some((qualifier, _)) = name.split_once('.') else {
            continue;
        };
        let known = left_columns
            .iter()
            .chain(right_columns.iter())
            .any(|column| {
                column
                    .split_once('.')
                    .is_some_and(|(alias, _)| alias.eq_ignore_ascii_case(qualifier))
            });
        if !known {
            return Err(ExecError::Mysql {
                code: 1054,
                message: rusql_i18n::messages::sql_unknown_column_on_clause(&name),
            });
        }
    }
    Ok(())
}

fn collect_join_on_names(expr: &Expr, names: &mut Vec<String>) {
    match expr {
        Expr::CompoundIdentifier(parts) if parts.len() >= 2 => {
            names.push(format!(
                "{}.{}",
                parts[parts.len() - 2].value,
                parts[parts.len() - 1].value
            ));
        }
        Expr::BinaryOp { left, right, .. } => {
            collect_join_on_names(left, names);
            collect_join_on_names(right, names);
        }
        Expr::Nested(inner) | Expr::UnaryOp { expr: inner, .. } | Expr::IsNull(inner) => {
            collect_join_on_names(inner, names);
        }
        _ => {}
    }
}

fn join_on_keeps(row: &Row, columns: &[String], filter: &Expr) -> Result<bool, ExecError> {
    let value = eval_expr(row, columns, filter, None)?;
    Ok(matches!(value.to_ascii_lowercase().as_str(), "1" | "true")
        || value.parse::<f64>().is_ok_and(|n| n != 0.0))
}

type JoinKeyPlan = (JoinKind, Vec<(String, String)>, Option<Expr>);

fn join_keys(
    operator: &JoinOperator,
    right_columns: &[String],
    left_columns: &[String],
) -> Result<JoinKeyPlan, ExecError> {
    let (kind, constraint) = match operator {
        JoinOperator::Inner(constraint) => (JoinKind::Inner, constraint),
        JoinOperator::LeftOuter(constraint) => (JoinKind::Left, constraint),
        JoinOperator::RightOuter(constraint) => (JoinKind::Right, constraint),
        JoinOperator::FullOuter(constraint) => (JoinKind::Full, constraint),
        JoinOperator::CrossJoin => (JoinKind::Inner, &JoinConstraint::None),
        _ => {
            return Err(ExecError::Message(
                "only INNER/LEFT/RIGHT JOIN ... ON supported".into(),
            ))
        }
    };
    if matches!(constraint, JoinConstraint::None) {
        return Ok((
            kind,
            Vec::new(),
            Some(Expr::Value(sqlparser::ast::Value::Boolean(true))),
        ));
    }
    let keys = match constraint {
        JoinConstraint::On(expr) => {
            let Ok(key) = parse_join_on_eq(expr) else {
                return Ok((kind, Vec::new(), Some(expr.clone())));
            };
            let left_name = if key.left_qualifier.is_empty() {
                key.left_col.clone()
            } else {
                format!("{}.{}", key.left_qualifier, key.left_col)
            };
            let right_name = if key.right_qualifier.is_empty() {
                key.right_col.clone()
            } else {
                format!("{}.{}", key.right_qualifier, key.right_col)
            };
            // Orient the equality so the first name is on the accumulated left side.
            if column_ref::resolve_column_index(left_columns, &left_name).is_ok()
                && right_columns.iter().any(|column| {
                    column.eq_ignore_ascii_case(&key.right_col)
                        || column_ref::bare_column(column).eq_ignore_ascii_case(&key.right_col)
                })
            {
                vec![(left_name, key.right_col.clone())]
            } else {
                vec![(right_name, key.left_col.clone())]
            }
        }
        JoinConstraint::Using(ids) => ids
            .iter()
            .map(|id| {
                reject_ambiguous_join_column(left_columns, &id.value)?;
                let on_left = left_columns
                    .iter()
                    .any(|column| column_ref::bare_column(column).eq_ignore_ascii_case(&id.value));
                let on_right = right_columns
                    .iter()
                    .any(|column| column_ref::bare_column(column).eq_ignore_ascii_case(&id.value));
                if !on_left || !on_right {
                    return Err(ExecError::Message(format!("unknown column '{}'", id.value)));
                }
                Ok((id.value.clone(), id.value.clone()))
            })
            .collect::<Result<Vec<_>, _>>()?,
        JoinConstraint::None => Vec::new(),
        JoinConstraint::Natural => {
            let mut keys = Vec::new();
            for column in left_columns {
                let bare = column_ref::bare_column(column);
                if right_columns
                    .iter()
                    .any(|right| column_ref::bare_column(right).eq_ignore_ascii_case(bare))
                    && !keys
                        .iter()
                        .any(|(name, _): &(String, String)| name.eq_ignore_ascii_case(bare))
                {
                    keys.push((bare.to_string(), bare.to_string()));
                }
            }
            for (name, _) in &keys {
                reject_ambiguous_join_column(left_columns, name)?;
            }
            keys
        }
    };
    Ok((kind, keys, None))
}

/// MySQL reports an ambiguous USING column before a missing column in an earlier ON clause.
fn reject_ambiguous_using_before_join(
    session: &Session,
    from: &sqlparser::ast::TableWithJoins,
) -> Result<(), ExecError> {
    let Ok(mut left) = join_side_from_factor(&from.relation, session) else {
        return Ok(());
    };
    let mut columns = column_ref::qualify_columns(&left.alias, &left.columns);
    for join in &from.joins {
        if let JoinOperator::Inner(JoinConstraint::Using(ids))
        | JoinOperator::LeftOuter(JoinConstraint::Using(ids))
        | JoinOperator::RightOuter(JoinConstraint::Using(ids))
        | JoinOperator::FullOuter(JoinConstraint::Using(ids)) = &join.join_operator
        {
            for id in ids {
                reject_ambiguous_join_column(&columns, &id.value)?;
            }
        }
        let Ok(right) = join_side_from_factor(&join.relation, session) else {
            return Ok(());
        };
        columns.extend(column_ref::qualify_columns(&right.alias, &right.columns));
        left = right;
    }
    let _ = left;
    Ok(())
}

/// USING and NATURAL JOIN need one visible column of that name on the left.
fn reject_ambiguous_join_column(columns: &[String], name: &str) -> Result<(), ExecError> {
    if columns
        .iter()
        .any(|column| !column.contains('.') && column.eq_ignore_ascii_case(name))
    {
        return Ok(());
    }
    let hits = columns
        .iter()
        .filter(|column| column_ref::bare_column(column).eq_ignore_ascii_case(name))
        .count();
    if hits > 1 {
        return Err(ExecError::Mysql {
            code: 1052,
            message: rusql_i18n::messages::sql_ambiguous_column(name),
        });
    }
    Ok(())
}

fn join_row_matches(
    left_row: &Row,
    right_row: &Row,
    left_columns: &[String],
    right_columns: &[String],
    keys: &[(String, String)],
) -> Result<bool, ExecError> {
    if keys.is_empty() {
        return Ok(true);
    }
    for (left_name, right_name) in keys {
        let left_idx = resolve_join_column(left_columns, left_name)?;
        let right_idx = resolve_join_column(right_columns, right_name)?;
        if !join_values_match(left_row.get(left_idx), right_row.get(right_idx)) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn resolve_join_column(columns: &[String], name: &str) -> Result<usize, ExecError> {
    if let Some(index) = columns
        .iter()
        .position(|column| column.eq_ignore_ascii_case(name))
    {
        return Ok(index);
    }
    let bare = column_ref::bare_column(name);
    let hits: Vec<usize> = columns
        .iter()
        .enumerate()
        .filter(|(_, column)| column_ref::bare_column(column).eq_ignore_ascii_case(bare))
        .map(|(index, _)| index)
        .collect();
    match hits.as_slice() {
        [index] => Ok(*index),
        // Prefer the coalesced USING column when both sides still store the source columns.
        _ => columns
            .iter()
            .position(|column| !column.contains('.') && column.eq_ignore_ascii_case(bare))
            .or_else(|| hits.first().copied())
            .ok_or_else(|| ExecError::Message(format!("unknown column '{name}'"))),
    }
}

fn append_named_using_columns(
    using: &[String],
    columns: &mut Vec<String>,
    rows: &mut [Row],
    right_join: bool,
) -> Result<(), ExecError> {
    if using.is_empty() {
        return Ok(());
    }
    for name in using {
        let mut hits = Vec::new();
        for (index, column) in columns.iter().enumerate() {
            if column.contains('.') && column_ref::bare_column(column).eq_ignore_ascii_case(name) {
                hits.push(index);
            }
        }
        let existing = columns
            .iter()
            .position(|column| !column.contains('.') && column.eq_ignore_ascii_case(name));
        if hits.len() < 2 {
            if existing.is_some() {
                continue;
            }
            return Err(ExecError::Message(format!("unknown column '{name}'")));
        }
        let left_idx = existing.unwrap_or(hits[0]);
        let right_idx = hits[hits.len() - 1];
        for row in rows.iter_mut() {
            let left = row.get(left_idx).cloned().unwrap_or_default();
            let right = row.get(right_idx).cloned().unwrap_or_default();
            let value = if right_join {
                if right.is_empty() {
                    left
                } else {
                    right
                }
            } else if left.is_empty() {
                right
            } else {
                left
            };
            if let Some(index) = existing {
                row[index] = value;
            } else {
                row.push(value);
            }
        }
        if existing.is_none() {
            columns.push(name.clone());
        }
    }
    Ok(())
}

fn join_is_cartesian(join: &sqlparser::ast::Join) -> bool {
    matches!(
        join.join_operator,
        JoinOperator::CrossJoin | JoinOperator::Inner(JoinConstraint::None)
    )
}

fn from_is_cartesian(select: &sqlparser::ast::Select) -> bool {
    if select.from.len() > 1 {
        return select
            .from
            .iter()
            .all(|from| from.joins.iter().all(join_is_cartesian));
    }
    select
        .from
        .first()
        .is_some_and(|from| !from.joins.is_empty() && from.joins.iter().all(join_is_cartesian))
}

fn from_has_nested_join(from: &sqlparser::ast::TableWithJoins) -> bool {
    factor_has_nested_join(&from.relation)
        || from
            .joins
            .iter()
            .any(|join| factor_has_nested_join(&join.relation))
}

fn factor_has_nested_join(factor: &TableFactor) -> bool {
    match factor {
        TableFactor::NestedJoin {
            table_with_joins, ..
        } => {
            let _ = table_with_joins;
            true
        }
        _ => false,
    }
}

fn cartesian_nested_from<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    select: &sqlparser::ast::Select,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    let mut columns = Vec::new();
    let mut rows = Vec::new();
    for (index, from) in select.from.iter().enumerate() {
        let (next_columns, next_rows) = eval_table_with_joins(engine, session, from)?;
        if index == 0 {
            columns = next_columns;
            rows = next_rows;
            continue;
        }
        let mut combined = Vec::new();
        for left in &rows {
            for right in &next_rows {
                let mut row = left.clone();
                row.extend(right.iter().cloned());
                combined.push(row);
            }
        }
        columns.extend(next_columns);
        rows = combined;
    }
    Ok((columns, rows))
}

fn cartesian_from<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    select: &sqlparser::ast::Select,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    if select.from.iter().any(from_has_nested_join) {
        return cartesian_nested_from(engine, session, select);
    }
    let mut factors = Vec::new();
    for from in &select.from {
        factors.push(&from.relation);
        for join in &from.joins {
            factors.push(&join.relation);
        }
    }
    let mut sides = Vec::new();
    let mut scans = Vec::new();
    for factor in factors {
        let side = join_side_from_factor(factor, session)?;
        let (_, columns, scanned) = scan_table_or_view(engine, session, factor)?;
        let mut side = side;
        side.columns = columns;
        sides.push(side);
        scans.push(scanned);
    }
    let filter = parse_where_with_subqueries(select.selection.as_ref())?;
    let mut known = Vec::new();
    for side in &sides {
        known.extend(side.columns.iter().cloned());
    }
    if let Some(selection) = select.selection.as_ref() {
        reject_unknown_join_columns(selection, &known)?;
    }
    let mut columns = sides[0].columns.clone();
    let mut rows = scans[0].clone();
    let mut left_sides = vec![sides[0].clone()];
    for index in 1..sides.len() {
        let right = &sides[index];
        let right_rows = &scans[index];
        if let Some(key) = where_equijoin_key(select.selection.as_ref(), &left_sides, right) {
            // The accumulated left side may already contain earlier tables, so
            // resolve the equality against the combined column list.
            let (left_idx, right_idx) = comma_join_indices(&columns, &left_sides, right, &key)?;
            let mut next = Vec::new();
            for left_row in &rows {
                for right_row in right_rows {
                    if join_values_match(left_row.get(left_idx), right_row.get(right_idx)) {
                        let mut row = left_row.clone();
                        row.extend(right_row.iter().cloned());
                        next.push(row);
                    }
                }
            }
            rows = next;
        } else {
            let mut next = Vec::new();
            let mut next_columns = columns.clone();
            next_columns.extend(right.columns.clone());
            let mut filter_columns = Vec::new();
            for side in left_sides.iter().chain(std::iter::once(right)) {
                filter_columns.extend(column_ref::qualify_columns(&side.alias, &side.columns));
            }
            for left_row in &rows {
                for right_row in right_rows {
                    let mut row = left_row.clone();
                    row.extend(right_row.iter().cloned());
                    if index + 1 == sides.len() {
                        if let Some(filter) = filter.as_ref() {
                            let kept = filter_inline_rows(
                                engine,
                                session,
                                vec![row],
                                &filter_columns,
                                filter,
                                &[],
                                None,
                            )?;
                            next.extend(kept);
                        } else {
                            next.push(row);
                        }
                    } else {
                        next.push(row);
                    }
                }
            }
            rows = next;
        }
        columns.extend(right.columns.clone());
        left_sides.push(right.clone());
    }
    let mut qualified = Vec::new();
    for side in &sides {
        qualified.extend(column_ref::qualify_columns(&side.alias, &side.columns));
    }
    if let Some(filter) = filter.as_ref() {
        rows = filter_inline_rows(engine, session, rows, &qualified, filter, &[], None)?;
    }
    Ok((qualified, rows))
}

fn reject_unknown_join_columns(expr: &Expr, columns: &[String]) -> Result<(), ExecError> {
    match expr {
        Expr::Identifier(id) => {
            if !columns.iter().any(|c| c.eq_ignore_ascii_case(&id.value)) {
                return Err(ExecError::Message(format!("unknown column '{}'", id.value)));
            }
        }
        Expr::CompoundIdentifier(parts) => {
            if let Some(name) = parts.last() {
                if !columns.iter().any(|c| c.eq_ignore_ascii_case(&name.value)) {
                    return Err(ExecError::Message(format!(
                        "unknown column '{}'",
                        name.value
                    )));
                }
            }
        }
        Expr::BinaryOp { left, right, .. } => {
            reject_unknown_join_columns(left, columns)?;
            reject_unknown_join_columns(right, columns)?;
        }
        Expr::UnaryOp { expr, .. }
        | Expr::Nested(expr)
        | Expr::IsNull(expr)
        | Expr::IsNotNull(expr) => {
            reject_unknown_join_columns(expr, columns)?;
        }
        Expr::Between {
            expr, low, high, ..
        } => {
            reject_unknown_join_columns(expr, columns)?;
            reject_unknown_join_columns(low, columns)?;
            reject_unknown_join_columns(high, columns)?;
        }
        Expr::Like { expr, pattern, .. } => {
            reject_unknown_join_columns(expr, columns)?;
            reject_unknown_join_columns(pattern, columns)?;
        }
        _ => {}
    }
    Ok(())
}

fn where_equijoin_key(
    selection: Option<&Expr>,
    left_sides: &[JoinSide],
    right: &JoinSide,
) -> Option<JoinKey> {
    let mut pairs = Vec::new();
    collect_column_equalities(selection?, &mut pairs);
    for (left_expr, right_expr) in required_or_equalities(selection?) {
        pairs.push((left_expr, right_expr));
    }
    for (left_expr, right_expr) in pairs {
        let Some((left_qual, left_col)) = column_ref(&left_expr) else {
            continue;
        };
        let Some((right_qual, right_col)) = column_ref(&right_expr) else {
            continue;
        };
        if column_on_sides(&left_qual, &left_col, left_sides)
            && column_on_side(&right_qual, &right_col, right)
        {
            return Some(JoinKey {
                left_qualifier: left_qual.unwrap_or_default(),
                left_col,
                right_qualifier: right_qual.unwrap_or_default(),
                right_col,
            });
        }
        if column_on_sides(&right_qual, &right_col, left_sides)
            && column_on_side(&left_qual, &left_col, right)
        {
            return Some(JoinKey {
                left_qualifier: right_qual.unwrap_or_default(),
                left_col: right_col,
                right_qualifier: left_qual.unwrap_or_default(),
                right_col: left_col,
            });
        }
    }
    None
}

/// Equalities that every OR branch requires, so a comma join can still use them.
fn required_or_equalities(expr: &Expr) -> Vec<(Expr, Expr)> {
    match expr {
        Expr::Nested(inner) => required_or_equalities(inner),
        Expr::BinaryOp {
            left,
            op: BinaryOperator::And,
            right,
        } => {
            let mut out = required_or_equalities(left);
            out.extend(required_or_equalities(right));
            out
        }
        Expr::BinaryOp {
            left,
            op: BinaryOperator::Or,
            right,
        } => {
            let left_eq = equality_keys(left);
            let right_eq = equality_keys(right);
            left_eq
                .into_iter()
                .filter(|pair| right_eq.iter().any(|other| equality_same(pair, other)))
                .collect()
        }
        _ => Vec::new(),
    }
}

fn equality_keys(expr: &Expr) -> Vec<(Expr, Expr)> {
    let mut out = Vec::new();
    collect_column_equalities(expr, &mut out);
    out.extend(required_or_equalities(expr));
    out
}

fn equality_same(left: &(Expr, Expr), right: &(Expr, Expr)) -> bool {
    let key = |pair: &(Expr, Expr)| {
        let mut parts = [pair.0.to_string(), pair.1.to_string()];
        parts.sort();
        parts
    };
    key(left) == key(right)
}

fn collect_column_equalities(expr: &Expr, out: &mut Vec<(Expr, Expr)>) {
    match expr {
        Expr::BinaryOp {
            left,
            op: BinaryOperator::And,
            right,
        } => {
            collect_column_equalities(left, out);
            collect_column_equalities(right, out);
        }
        Expr::BinaryOp {
            op: BinaryOperator::Or,
            ..
        } => {}
        Expr::Nested(inner) => collect_column_equalities(inner, out),
        Expr::BinaryOp {
            left,
            op: BinaryOperator::Eq,
            right,
        } if column_ref(left).is_some() && column_ref(right).is_some() => {
            out.push((*left.clone(), *right.clone()));
        }
        _ => {}
    }
}

fn column_ref(expr: &Expr) -> Option<(Option<String>, String)> {
    match expr {
        Expr::Identifier(id) => Some((None, id.value.clone())),
        Expr::CompoundIdentifier(parts) if parts.len() >= 2 => Some((
            Some(parts[parts.len() - 2].value.clone()),
            parts.last()?.value.clone(),
        )),
        Expr::Nested(inner) => column_ref(inner),
        _ => None,
    }
}

fn column_on_side(qualifier: &Option<String>, column: &str, side: &JoinSide) -> bool {
    let owns = side.columns.iter().any(|c| c.eq_ignore_ascii_case(column));
    if !owns {
        return false;
    }
    match qualifier {
        Some(qual) => side_matches(side, qual),
        None => true,
    }
}

fn column_on_sides(qualifier: &Option<String>, column: &str, sides: &[JoinSide]) -> bool {
    sides
        .iter()
        .any(|side| column_on_side(qualifier, column, side))
}

fn comma_join_indices(
    left_columns: &[String],
    left_sides: &[JoinSide],
    right: &JoinSide,
    key: &JoinKey,
) -> Result<(usize, usize), ExecError> {
    let left_idx = if key.left_qualifier.is_empty() {
        left_columns
            .iter()
            .position(|c| c.eq_ignore_ascii_case(&key.left_col))
    } else if left_sides
        .iter()
        .any(|side| side_matches(side, &key.left_qualifier))
    {
        left_columns
            .iter()
            .position(|c| c.eq_ignore_ascii_case(&key.left_col))
    } else {
        None
    }
    .ok_or_else(|| ExecError::Message(format!("unknown column '{}'", key.left_col)))?;
    let right_idx = right
        .columns
        .iter()
        .position(|c| c.eq_ignore_ascii_case(&key.right_col))
        .ok_or_else(|| ExecError::Message(format!("unknown column '{}'", key.right_col)))?;
    Ok((left_idx, right_idx))
}

pub(crate) fn table_meta_from_create(
    create: &sqlparser::ast::CreateTable,
    default_schema: &str,
) -> Result<TableMeta, ExecError> {
    let parts: Vec<_> = create.name.0.iter().map(|i| i.value.clone()).collect();
    let (schema, table_name) = match parts.as_slice() {
        [t] => (default_schema.to_string(), t.clone()),
        [s, t] => (s.clone(), t.clone()),
        _ => (
            default_schema.to_string(),
            object_name_to_string(&create.name),
        ),
    };
    let mut columns: Vec<ColumnDef> = create
        .columns
        .iter()
        .map(column_def_from_ast)
        .collect::<Result<_, _>>()?;
    let mut foreign_keys = Vec::new();
    let check_constraints = check_constraints_from_create(create)?;

    for constraint in &create.constraints {
        if let TableConstraint::PrimaryKey {
            columns: pk_cols, ..
        } = constraint
        {
            for id in pk_cols {
                if let Some(col) = columns
                    .iter_mut()
                    .find(|c| c.name.eq_ignore_ascii_case(&id.value))
                {
                    col.primary_key = true;
                    col.nullable = false;
                }
            }
        }
        if let Some(fk) = foreign_key_from_constraint(constraint, &schema)? {
            foreign_keys.push(fk);
        }
    }

    reject_zero_date_defaults(&columns)?;

    let auto_increment_next = if columns.iter().any(|c| c.auto_increment) {
        Some(
            rusql_sql::take_table_auto_increment()
                .or_else(|| create.auto_increment_offset.map(|n| n as u64))
                .unwrap_or(1),
        )
    } else {
        let _ = rusql_sql::take_table_auto_increment();
        None
    };

    Ok(TableMeta {
        name: table_name,
        schema,
        columns,
        auto_increment_next,
        foreign_keys,
        check_constraints,
        range_partition: None,
        table_stats: None,
        engine_name: None,
        temporary: false,
        comment: create.comment.as_ref().map(comment_def_text),
    })
}

fn comment_def_text(comment: &sqlparser::ast::CommentDef) -> String {
    match comment {
        sqlparser::ast::CommentDef::WithEq(text)
        | sqlparser::ast::CommentDef::WithoutEq(text)
        | sqlparser::ast::CommentDef::AfterColumnDefsWithoutEq(text) => text.clone(),
    }
}

fn attach_pending_range_partition(
    meta: &mut TableMeta,
    pending: &rusql_sql::PendingRangePartition,
) -> Result<(), ExecError> {
    if !meta.name.eq_ignore_ascii_case(&pending.table) {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_range_partition_table_mismatch(),
        ));
    }
    if !meta
        .columns
        .iter()
        .any(|c| c.name.eq_ignore_ascii_case(&pending.meta.key_column))
    {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_range_partition_unknown_column(&pending.meta.key_column),
        ));
    }
    meta.range_partition = Some(pending.meta.clone());
    Ok(())
}

fn check_constraints_from_create(
    create: &sqlparser::ast::CreateTable,
) -> Result<Vec<rusql_core::CheckConstraintMeta>, ExecError> {
    use rusql_core::CheckConstraintMeta;
    use rusql_sql::parse_check_expression;

    let mut out = Vec::new();
    for col_def in &create.columns {
        for opt in &col_def.options {
            if let ColumnOption::Check(expr) = &opt.option {
                let expression_sql = expr.to_string();
                parse_check_expression(&expression_sql).map_err(|e| {
                    ExecError::Message(rusql_i18n::messages::sql_parse_error(&e.to_string()))
                })?;
                out.push(CheckConstraintMeta {
                    name: None,
                    expression_sql,
                    enforced: true,
                    column: Some(col_def.name.value.clone()),
                });
            }
        }
    }
    for constraint in &create.constraints {
        if let TableConstraint::Check { name, expr } = constraint {
            let expression_sql = expr.to_string();
            parse_check_expression(&expression_sql).map_err(|e| {
                ExecError::Message(rusql_i18n::messages::sql_parse_error(&e.to_string()))
            })?;
            out.push(CheckConstraintMeta {
                name: name.as_ref().map(|i| i.value.clone()),
                expression_sql,
                enforced: true,
                column: None,
            });
        }
    }
    Ok(out)
}

pub(crate) fn unique_constraint_names_from_create(
    create: &sqlparser::ast::CreateTable,
) -> Vec<String> {
    let mut names = Vec::new();
    for col in &create.columns {
        for opt in &col.options {
            if let ColumnOption::Unique { is_primary, .. } = &opt.option {
                if !*is_primary {
                    names.push(col.name.value.clone());
                }
            }
        }
    }
    for constraint in &create.constraints {
        if let TableConstraint::Unique {
            name,
            index_name,
            columns,
            ..
        } = constraint
        {
            let n = name
                .as_ref()
                .or(index_name.as_ref())
                .map(|i| i.value.clone())
                .unwrap_or_else(|| {
                    columns
                        .first()
                        .map(|c| c.value.clone())
                        .unwrap_or_else(|| "UNIQUE".into())
                });
            names.push(n);
        }
    }
    names.sort();
    names.dedup();
    names
}

fn column_def_from_ast(c: &sqlparser::ast::ColumnDef) -> Result<ColumnDef, ExecError> {
    let mut col = ColumnDef::new(
        c.name.value.clone(),
        normalize_column_type(&c.data_type.to_string()),
    );
    for opt in &c.options {
        match &opt.option {
            ColumnOption::NotNull => col.nullable = false,
            ColumnOption::Null => col.nullable = true,
            ColumnOption::Unique { is_primary, .. } if *is_primary => {
                col.primary_key = true;
                col.nullable = false;
            }
            ColumnOption::DialectSpecific(tokens)
                if tokens
                    .iter()
                    .any(|t| t.to_string().eq_ignore_ascii_case("AUTO_INCREMENT")) =>
            {
                col.auto_increment = true;
                col.nullable = false;
            }
            ColumnOption::DialectSpecific(tokens)
                if tokens
                    .iter()
                    .any(|t| t.to_string().eq_ignore_ascii_case("INVISIBLE")) =>
            {
                col.invisible = true;
            }
            ColumnOption::CharacterSet(name) => {
                col.collation = Collation::from_name(&object_name_to_string(name));
            }
            ColumnOption::DialectSpecific(tokens) => {
                col.collation = collation_from_dialect_tokens(tokens);
            }
            ColumnOption::Default(expr) => {
                col.default = Some(default_expr::column_default_from_ast(expr)?);
                default_expr::reject_default_on_generated(&col)?;
            }
            ColumnOption::Comment(comment) => {
                invisible_column::apply_invisible_from_column_options(&mut col, &opt.option);
                col.comment = Some(comment.clone());
            }
            ColumnOption::Generated {
                generation_expr,
                generation_expr_mode,
                generated_as,
                ..
            } => {
                if matches!(generation_expr_mode, Some(GeneratedExpressionMode::Stored)) {
                    return Err(generated_column::stored_generated_unsupported_error());
                }
                if matches!(generated_as, GeneratedAs::ByDefault) {
                    return Err(ExecError::Message(
                        "GENERATED BY DEFAULT AS IDENTITY is not supported".into(),
                    ));
                }
                let Some(expr) = generation_expr else {
                    return Err(ExecError::Message(
                        rusql_i18n::messages::sql_virtual_generated_requires_expr(),
                    ));
                };
                let expression_sql = expr.to_string();
                parse_generation_expression(&expression_sql).map_err(|e| {
                    ExecError::Message(rusql_i18n::messages::sql_parse_error(&e.to_string()))
                })?;
                col.virtual_generated = Some(VirtualGeneratedColumn { expression_sql });
            }
            _ => {}
        }
    }
    if col.is_virtual_generated() && col.auto_increment {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_auto_increment_on_generated_column(),
        ));
    }
    if let Some(def) = col.default.as_ref() {
        parse_default_expression(&def.expression_sql).map_err(|e| {
            ExecError::Message(rusql_i18n::messages::sql_parse_error(&e.to_string()))
        })?;
    }
    reject_unknown_spatial_srid(&col.data_type)?;
    Ok(col)
}

fn reject_unknown_spatial_srid(data_type: &str) -> Result<(), ExecError> {
    match rusql_core::validate_spatial_column(data_type) {
        Ok(()) => Ok(()),
        Err(rusql_core::GeometryFault::SrsNotFound(srid)) => Err(ExecError::Mysql {
            code: 3548,
            message: rusql_i18n::messages::sql_srs_not_found(srid),
        }),
        Err(_) => Err(ExecError::Mysql {
            code: 3037,
            message: rusql_i18n::messages::sql_gis_invalid_data("create"),
        }),
    }
}

fn collation_from_dialect_tokens(tokens: &[sqlparser::tokenizer::Token]) -> Option<Collation> {
    let joined = tokens
        .iter()
        .map(|t| t.to_string())
        .collect::<Vec<_>>()
        .join(" ");
    Collation::supported()
        .iter()
        .find(|c| {
            joined
                .to_ascii_lowercase()
                .contains(&c.name().to_ascii_lowercase())
        })
        .copied()
}

fn execute_alter_table<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    name: &ObjectName,
    operations: &[AlterTableOperation],
) -> Result<QueryResult, ExecError> {
    let table = resolve_object_storage_key(session, name)?;
    let mut index_comments = rusql_sql::take_index_comments();
    for op in operations {
        match op {
            AlterTableOperation::AddColumn {
                if_not_exists,
                column_def,
                column_position,
                ..
            } => {
                let col = column_def_from_ast(column_def)?;
                if *if_not_exists && catalog_has_column(session, &table, &col.name) {
                    continue;
                }
                match engine.add_column(&table, col.clone()) {
                    Ok(()) => {
                        catalog_push_column(session, &table, col.clone())?;
                        if let Some(position) =
                            alter_column_position(session, &table, column_position.as_ref())?
                        {
                            engine.move_column(&table, &col.name, position)?;
                            catalog_move_column(session, &table, &col.name, position)?;
                        }
                    }
                    Err(StorageError::Message(msg))
                        if *if_not_exists && msg.contains("duplicate column") => {}
                    Err(e) => return Err(e.into()),
                }
            }
            AlterTableOperation::DropColumn {
                column_name,
                if_exists,
                ..
            } => {
                engine.drop_column(&table, &column_name.value, *if_exists)?;
                catalog_drop_column(session, &table, &column_name.value, *if_exists)?;
            }
            AlterTableOperation::RenameColumn {
                old_column_name,
                new_column_name,
            } => {
                engine.rename_column(&table, &old_column_name.value, &new_column_name.value)?;
                catalog_rename_column(
                    session,
                    &table,
                    &old_column_name.value,
                    &new_column_name.value,
                )?;
            }
            AlterTableOperation::ModifyColumn {
                col_name,
                data_type,
                options,
                column_position,
            } => {
                if column_position.is_some() {
                    return Err(ExecError::Message(
                        "ALTER TABLE column position (FIRST/AFTER) not supported".into(),
                    ));
                }
                let col = column_from_modify(&col_name.value, data_type, options)?;
                engine.modify_column(&table, col.clone())?;
                catalog_replace_column(session, &table, col)?;
            }
            AlterTableOperation::ChangeColumn {
                old_name,
                new_name,
                data_type,
                options,
                column_position,
            } => {
                if column_position.is_some() {
                    return Err(ExecError::Message(
                        "ALTER TABLE column position (FIRST/AFTER) not supported".into(),
                    ));
                }
                if old_name.value != new_name.value {
                    engine.rename_column(&table, &old_name.value, &new_name.value)?;
                    catalog_rename_column(session, &table, &old_name.value, &new_name.value)?;
                }
                let col = column_from_modify(&new_name.value, data_type, options)?;
                engine.modify_column(&table, col.clone())?;
                catalog_replace_column(session, &table, col)?;
            }
            AlterTableOperation::RenameTable { table_name } => {
                if let Some(pairs) = rusql_sql::take_pending_rename_table_pairs() {
                    return rename_table::execute_rename_table_pairs(engine, session, &pairs);
                }
                let new_name = object_name_to_string(table_name);
                let resolved_new = rename_table::resolve_table_storage_name(session, &new_name)?;
                engine
                    .rename_table(&table, &resolved_new)
                    .map_err(rename_table::exec_error_from_storage)?;
                catalog_rename_table(session, &table, &resolved_new)?;
            }
            AlterTableOperation::AddConstraint(constraint) => {
                alter_index::add_index_from_constraint(engine, session, &table, constraint)?;
                alter_index::apply_pending_index_comment(
                    engine,
                    &table,
                    constraint,
                    &mut index_comments,
                )?;
            }
            AlterTableOperation::DropConstraint {
                name, if_exists, ..
            } => alter_index::drop_index_by_name(engine, session, &table, &name.value, *if_exists)?,
            AlterTableOperation::DropPrimaryKey => {
                alter_index::drop_primary_key(engine, session, &table)?;
            }
            other => {
                return Err(ExecError::Message(format!(
                    "unsupported ALTER TABLE operation: {other}"
                )))
            }
        }
    }
    Ok(QueryResult::Ok { rows_affected: 0 })
}

fn catalog_has_column(session: &Session, table: &str, column: &str) -> bool {
    session.catalog.get_table(table).is_some_and(|meta| {
        meta.columns
            .iter()
            .any(|c| c.name.eq_ignore_ascii_case(column))
    })
}

fn catalog_push_column(
    session: &mut Session,
    table: &str,
    column: ColumnDef,
) -> Result<(), ExecError> {
    let mut meta =
        session.catalog.get_table(table).cloned().ok_or_else(|| {
            ExecError::Storage(rusql_storage::StorageError::table_not_found(table))
        })?;
    if column.auto_increment {
        let rows = session
            .catalog
            .get_table(table)
            .map(|meta| meta.columns.len())
            .unwrap_or(0);
        let _ = rows;
        meta.auto_increment_next = Some(1);
    }
    meta.columns.push(column);
    session.catalog.create_table(meta);
    Ok(())
}

fn alter_column_position(
    session: &Session,
    table: &str,
    position: Option<&sqlparser::ast::MySQLColumnPosition>,
) -> Result<Option<usize>, ExecError> {
    let Some(position) = position else {
        return Ok(None);
    };
    match position {
        sqlparser::ast::MySQLColumnPosition::First => Ok(Some(0)),
        sqlparser::ast::MySQLColumnPosition::After(ident) => {
            let meta = session.catalog.get_table(table).ok_or_else(|| {
                ExecError::Storage(rusql_storage::StorageError::table_not_found(table))
            })?;
            let idx = meta
                .columns
                .iter()
                .position(|c| c.name.eq_ignore_ascii_case(&ident.value))
                .ok_or_else(|| ExecError::Message(format!("unknown column '{}'", ident.value)))?;
            // The new column is currently last, so AFTER idx is idx+1 before the move,
            // and idx+1 is still correct after removing the last column when idx is not last.
            Ok(Some(idx + 1))
        }
    }
}

fn catalog_move_column(
    session: &mut Session,
    table: &str,
    column: &str,
    position: usize,
) -> Result<(), ExecError> {
    let mut meta =
        session.catalog.get_table(table).cloned().ok_or_else(|| {
            ExecError::Storage(rusql_storage::StorageError::table_not_found(table))
        })?;
    let from = meta
        .columns
        .iter()
        .position(|c| c.name.eq_ignore_ascii_case(column))
        .ok_or_else(|| ExecError::Message(format!("unknown column '{column}'")))?;
    if from != position && position < meta.columns.len() {
        let col = meta.columns.remove(from);
        meta.columns.insert(position, col);
        session.catalog.create_table(meta);
    }
    Ok(())
}

fn column_from_modify(
    name: &str,
    data_type: &sqlparser::ast::DataType,
    options: &[ColumnOption],
) -> Result<ColumnDef, ExecError> {
    let mut col = ColumnDef::new(name, normalize_column_type(&data_type.to_string()));
    for opt in options {
        match opt {
            ColumnOption::NotNull => col.nullable = false,
            ColumnOption::Null => col.nullable = true,
            ColumnOption::Unique { is_primary, .. } if *is_primary => {
                col.primary_key = true;
                col.nullable = false;
            }
            _ => {}
        }
    }
    reject_unknown_spatial_srid(&col.data_type)?;
    Ok(col)
}

fn catalog_drop_column(
    session: &mut Session,
    table: &str,
    column: &str,
    if_exists: bool,
) -> Result<(), ExecError> {
    let mut meta =
        session.catalog.get_table(table).cloned().ok_or_else(|| {
            ExecError::Storage(rusql_storage::StorageError::table_not_found(table))
        })?;
    let Some(idx) = meta
        .columns
        .iter()
        .position(|c| c.name.eq_ignore_ascii_case(column))
    else {
        if if_exists {
            return Ok(());
        }
        return Err(ExecError::Message(format!("column '{column}' not found")));
    };
    meta.columns.remove(idx);
    session.catalog.create_table(meta);
    Ok(())
}

fn catalog_rename_column(
    session: &mut Session,
    table: &str,
    old_name: &str,
    new_name: &str,
) -> Result<(), ExecError> {
    let mut meta =
        session.catalog.get_table(table).cloned().ok_or_else(|| {
            ExecError::Storage(rusql_storage::StorageError::table_not_found(table))
        })?;
    let col = meta
        .columns
        .iter_mut()
        .find(|c| c.name.eq_ignore_ascii_case(old_name))
        .ok_or_else(|| ExecError::Message(format!("column '{old_name}' not found")))?;
    col.name = new_name.to_string();
    session.catalog.create_table(meta);
    Ok(())
}

fn catalog_replace_column(
    session: &mut Session,
    table: &str,
    column: ColumnDef,
) -> Result<(), ExecError> {
    let mut meta =
        session.catalog.get_table(table).cloned().ok_or_else(|| {
            ExecError::Storage(rusql_storage::StorageError::table_not_found(table))
        })?;
    let col = meta
        .columns
        .iter_mut()
        .find(|c| c.name.eq_ignore_ascii_case(&column.name))
        .ok_or_else(|| ExecError::Message(format!("column '{}' not found", column.name)))?;
    *col = column;
    session.catalog.create_table(meta);
    Ok(())
}

fn catalog_rename_table(
    session: &mut Session,
    old_name: &str,
    new_name: &str,
) -> Result<(), ExecError> {
    let mut meta = session
        .catalog
        .get_table(old_name)
        .cloned()
        .ok_or_else(|| {
            ExecError::Storage(rusql_storage::StorageError::table_not_found(old_name))
        })?;
    session.catalog.drop_table(old_name);
    meta.name = new_name.to_string();
    session.catalog.create_table(meta);
    Ok(())
}

pub(crate) fn object_name_to_string(name: &ObjectName) -> String {
    name.0
        .iter()
        .map(|i| i.value.clone())
        .collect::<Vec<_>>()
        .join(".")
}

fn resolve_database_charset_collation(
    character_set: Option<&str>,
    collation: Option<&str>,
) -> Result<(String, String), ExecError> {
    if let Some(cs) = character_set {
        if !cs.eq_ignore_ascii_case(rusql_core::DEFAULT_CHARSET) {
            return Err(ExecError::Mysql {
                code: 1115,
                message: rusql_i18n::messages::sql_unknown_character_set(cs),
            });
        }
    }
    let collation = if let Some(col) = collation {
        rusql_core::Collation::from_name(col).ok_or_else(|| ExecError::Mysql {
            code: 1273,
            message: rusql_i18n::messages::sql_unknown_collation(col),
        })?
    } else {
        rusql_core::DEFAULT_COLLATION
    };
    Ok((
        rusql_core::DEFAULT_CHARSET.to_string(),
        collation.name().to_string(),
    ))
}

/// MySQL ER_WRONG_OBJECT (1347): `'schema.name' is not VIEW`.
fn wrong_object_not_view(session: &Session, storage_key: &str) -> ExecError {
    let qualified = if storage_key.contains('.') {
        storage_key.to_string()
    } else {
        format!("{}.{}", session.database, storage_key)
    };
    ExecError::Mysql {
        code: 1347,
        message: rusql_i18n::messages::sql_wrong_object(&qualified, "VIEW"),
    }
}

/// Resolve `db.table` or bare `table` (using session default schema) to a storage key.
pub(crate) fn resolve_object_storage_key(
    session: &Session,
    name: &ObjectName,
) -> Result<String, ExecError> {
    let parts: Vec<_> = name.0.iter().map(|i| i.value.as_str()).collect();
    let key = match parts.as_slice() {
        [table] => table_storage_key(session_schema(session), table),
        [schema, table] => table_storage_key(schema, table),
        other => {
            return Err(ExecError::Message(format!(
                "unsupported table name: {}",
                other.join(".")
            )))
        }
    };
    if let Some(ephemeral) = session.temporary_keys.get(&key) {
        return Ok(ephemeral.clone());
    }
    Ok(key)
}

/// Schema used for unqualified names. An empty session database (no `USE` yet)
/// still stores objects in the built-in `rusql` schema.
fn session_schema(session: &Session) -> &str {
    if session.database.is_empty() {
        CORE_DEFAULT_SCHEMA
    } else {
        session.database.as_str()
    }
}

fn bare_object_name(key: &str) -> &str {
    key.rsplit('.').next().unwrap_or(key)
}

fn use_database_name(use_expr: &Use) -> Result<String, ExecError> {
    let name = match use_expr {
        Use::Object(n) | Use::Database(n) | Use::Schema(n) => object_name_to_string(n),
        Use::Default => return Ok(info_schema::DEFAULT_SCHEMA.into()),
        other => {
            return Err(ExecError::Message(format!(
                "unsupported USE statement: {other}"
            )))
        }
    };
    Ok(name.split('.').next().unwrap_or(name.as_str()).to_string())
}

fn delete_table_object_name(delete: &sqlparser::ast::Delete) -> Result<ObjectName, ExecError> {
    let tables = match &delete.from {
        FromTable::WithFromKeyword(t) | FromTable::WithoutKeyword(t) => t,
    };
    let first = tables
        .first()
        .ok_or_else(|| ExecError::Message("DELETE requires a table".into()))?;
    match &first.relation {
        TableFactor::Table { name, .. } => Ok(name.clone()),
        other => Err(ExecError::Message(format!(
            "unsupported DELETE target: {other:?}"
        ))),
    }
}

fn resolve_table_with_joins(
    session: &Session,
    table: &sqlparser::ast::TableWithJoins,
) -> Result<String, ExecError> {
    match &table.relation {
        TableFactor::Table { name, .. } => resolve_object_storage_key(session, name),
        other => Err(ExecError::Message(format!(
            "unsupported UPDATE target: {other:?}"
        ))),
    }
}

fn extract_assignments(
    session: &Session,
    assignments: &[Assignment],
) -> Result<Vec<ColumnAssignment>, ExecError> {
    let mut out = Vec::with_capacity(assignments.len());
    for a in assignments {
        let column = match &a.target {
            AssignmentTarget::ColumnName(name) => object_name_to_string(name),
            other => {
                return Err(ExecError::Message(format!(
                    "unsupported assignment target: {other:?}"
                )))
            }
        };
        if default_expr::is_default_keyword_expr(&a.value) {
            out.push(ColumnAssignment {
                column,
                value: String::new(),
                use_column_default: true,
            });
        } else {
            out.push(ColumnAssignment {
                column,
                value: value_expr_to_string(&a.value, Some(session))?,
                use_column_default: false,
            });
        }
    }
    Ok(out)
}

fn query_has_sql_calc_sentinel(query: &sqlparser::ast::Query) -> bool {
    query.with.as_ref().is_some_and(|with| {
        with.cte_tables.iter().any(|cte| {
            cte.alias
                .name
                .value
                .eq_ignore_ascii_case(SQL_CALC_FOUND_ROWS_CTE)
        })
    })
}

pub(crate) fn inline_nonrecursive_ctes(
    query: &sqlparser::ast::Query,
) -> Result<sqlparser::ast::Query, ExecError> {
    let Some(with) = &query.with else {
        return Ok(query.clone());
    };
    if with.recursive {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_with_recursive_unsupported(),
        ));
    }
    let mut bound: Vec<(String, sqlparser::ast::Query)> = Vec::new();
    for cte in &with.cte_tables {
        let name = cte.alias.name.value.clone();
        let mut inner = (*cte.query).clone();
        substitute_ctes_in_query(&mut inner, &bound)?;
        bound.push((name, inner));
    }
    let mut out = query.clone();
    out.with = None;
    substitute_ctes_in_query(&mut out, &bound)?;
    Ok(out)
}

pub(crate) fn substitute_ctes_in_query(
    query: &mut sqlparser::ast::Query,
    bound: &[(String, sqlparser::ast::Query)],
) -> Result<(), ExecError> {
    if query.with.is_some() {
        *query = inline_nonrecursive_ctes(query)?;
    }
    substitute_ctes_in_set_expr(query.body.as_mut(), bound)
}

pub(crate) fn substitute_ctes_in_set_expr(
    expr: &mut SetExpr,
    bound: &[(String, sqlparser::ast::Query)],
) -> Result<(), ExecError> {
    match expr {
        SetExpr::Select(select) => {
            for from in &mut select.from {
                substitute_ctes_in_factor(&mut from.relation, bound)?;
                for join in &mut from.joins {
                    substitute_ctes_in_factor(&mut join.relation, bound)?;
                }
            }
            Ok(())
        }
        SetExpr::Query(nested) => substitute_ctes_in_query(nested, bound),
        SetExpr::SetOperation { left, right, .. } => {
            substitute_ctes_in_set_expr(left, bound)?;
            substitute_ctes_in_set_expr(right, bound)
        }
        SetExpr::Insert(stmt) => {
            if let Statement::Insert(insert) = stmt {
                if let Some(source) = insert.source.as_deref_mut() {
                    substitute_ctes_in_query(source, bound)?;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn substitute_ctes_in_factor(
    factor: &mut TableFactor,
    bound: &[(String, sqlparser::ast::Query)],
) -> Result<(), ExecError> {
    match factor {
        TableFactor::Table { name, alias, .. } => {
            if let Some((cte_name, cte_query)) = lookup_cte(name, bound) {
                let alias = alias.clone().unwrap_or(TableAlias {
                    name: Ident::new(cte_name),
                    columns: vec![],
                });
                *factor = TableFactor::Derived {
                    lateral: false,
                    subquery: Box::new(cte_query),
                    alias: Some(alias),
                };
            }
            Ok(())
        }
        TableFactor::Derived { subquery, .. } => substitute_ctes_in_query(subquery, bound),
        _ => Ok(()),
    }
}

fn lookup_cte(
    name: &ObjectName,
    bound: &[(String, sqlparser::ast::Query)],
) -> Option<(String, sqlparser::ast::Query)> {
    let n = object_name_to_string(name);
    bound
        .iter()
        .rev()
        .find(|(cte, _)| cte.eq_ignore_ascii_case(&n))
        .map(|(cte, q)| (cte.clone(), q.clone()))
}

fn execute_insert<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    insert: &sqlparser::ast::Insert,
    privileges: &PrivilegeStore,
) -> Result<QueryResult, ExecError> {
    let odku = match &insert.on {
        None => None,
        Some(OnInsert::DuplicateKeyUpdate(assigns)) => Some(assigns.as_slice()),
        Some(_) => {
            return Err(ExecError::Message(
                rusql_i18n::messages::sql_on_conflict_unsupported(),
            ));
        }
    };
    let table = resolve_object_storage_key(session, &insert.table_name)?;
    ensure_table_lock_access(&table, true)?;
    let meta = session
        .catalog
        .get_table(&table)
        .cloned()
        .ok_or_else(|| ExecError::Storage(StorageError::table_not_found(&table)))?;
    let pk_names: Vec<String> = meta
        .columns
        .iter()
        .filter(|c| c.primary_key)
        .map(|c| c.name.clone())
        .collect();
    if odku.is_some() && pk_names.len() > 1 {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_odku_composite_pk_unsupported(),
        ));
    }
    if insert.replace_into && pk_names.len() > 1 {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_replace_composite_pk_unsupported(),
        ));
    }
    let insert_alias = insert
        .insert_alias
        .as_ref()
        .map(|a| object_name_to_string(&a.row_alias));
    let value_rows = collect_insert_rows_for_table(
        engine,
        session,
        insert.source.as_deref(),
        privileges,
        &meta,
        &insert.columns,
    )?;
    let mut affected = 0u64;
    let mut next_ai = meta.auto_increment_next;
    let mut first_generated: Option<u64> = None;
    for (row_idx, values) in value_rows.into_iter().enumerate() {
        let (mut row, bumped, generated) = expand_insert_row(
            session,
            &meta,
            &insert.columns,
            values,
            next_ai,
            (row_idx as u32) + 1,
            insert.ignore,
        )?;
        if insert.replace_into {
            delete_replace_unique_conflicts(engine, &table, &meta, &row)?;
        }
        reject_unique_conflicts(engine, &table, &meta, &row)?;
        if let Some(n) = bumped {
            next_ai = Some(n);
        }
        if let Some(existing) = find_pk_conflict(engine, &table, &meta, &row)? {
            if let Some(assigns) = odku {
                let mut new_assigns = eval_odku_assignments(
                    &meta,
                    &existing,
                    &row,
                    assigns,
                    insert_alias.as_deref(),
                    Some(session),
                )?;
                enum_set::coerce_column_assignments(session, &meta, &mut new_assigns)?;
                let mut updated_row = apply_assignments(&meta, &existing, &new_assigns)?;
                apply_before_update_triggers(session, &meta, &existing, &mut updated_row)?;
                clamp_unsigned_subtraction(session, &meta, &mut updated_row);
                check_update(engine, session, &meta, &existing, &updated_row)?;
                let filter = DeleteFilter {
                    column: pk_names[0].clone(),
                    value: row_cell(&meta, &row, &pk_names[0])?,
                };
                let row_assigns = column_assignments_from_rows(&meta, &existing, &updated_row);
                if !row_assigns.is_empty() {
                    engine.update_rows(&table, &row_assigns, Some(filter))?;
                }
                apply_after_update_triggers(
                    engine,
                    session,
                    &meta,
                    &existing,
                    &updated_row,
                    Some(privileges),
                )?;
                if updated_row != existing {
                    affected += 2;
                }
            } else if insert.replace_into {
                apply_before_delete_triggers(session, &meta, &existing)?;
                check_delete(engine, session, &meta, std::slice::from_ref(&existing))?;
                apply_after_delete_triggers(engine, session, &meta, &existing, Some(privileges))?;
                let filter = DeleteFilter {
                    column: pk_names[0].clone(),
                    value: row_cell(&meta, &row, &pk_names[0])?,
                };
                engine.delete_rows(&table, Some(filter))?;
                apply_before_insert_triggers(session, &table, &meta, &mut row)?;
                check_insert(engine, session, &meta, &row, None, insert.ignore)?;
                let inserted = row.clone();
                engine.insert(&table, row)?;
                apply_after_insert_triggers(engine, session, &meta, &inserted, Some(privileges))?;
                affected += 2;
            } else if insert.ignore {
                // Skip the conflicting row; do not modify the existing row or count it.
                continue;
            } else {
                return Err(duplicate_pk_error(&meta, &row, &pk_names));
            }
        } else {
            apply_before_insert_triggers(session, &table, &meta, &mut row)?;
            check_insert(engine, session, &meta, &row, None, insert.ignore)?;
            let inserted = row.clone();
            engine.insert(&table, row)?;
            apply_after_insert_triggers(engine, session, &meta, &inserted, Some(privileges))?;
            affected += 1;
            if first_generated.is_none() {
                first_generated = generated;
            }
        }
    }
    if next_ai != meta.auto_increment_next {
        if let Some(n) = next_ai {
            engine.set_auto_increment(&table, n)?;
            let mut updated = meta;
            updated.auto_increment_next = Some(n);
            session.catalog.create_table(updated);
        }
    }
    if let Some(id) = first_generated {
        session.last_insert_id = id;
    }
    Ok(QueryResult::Ok {
        rows_affected: affected,
    })
}

fn collect_insert_rows_for_table<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    source: Option<&sqlparser::ast::Query>,
    privileges: &PrivilegeStore,
    meta: &TableMeta,
    columns: &[sqlparser::ast::Ident],
) -> Result<Vec<Row>, ExecError> {
    let Some(query) = source else {
        return Ok(vec![]);
    };
    if let SetExpr::Values(values) = query.body.as_ref() {
        let names: Vec<String> = meta.columns.iter().map(|col| col.name.clone()).collect();
        let defaults = insert_default_row(meta);
        let mut rows = Vec::new();
        for row in &values.rows {
            let mut out = Vec::new();
            for expr in row {
                if matches!(expr, Expr::Value(sqlparser::ast::Value::Null)) {
                    out.push(INSERT_NULL.to_string());
                    continue;
                }
                match value_expr_to_string(expr, Some(session)) {
                    Ok(value) => out.push(value),
                    Err(_) => out.push(expr::eval_expr(&defaults, &names, expr, Some(session))?),
                }
            }
            let _ = columns;
            rows.push(out);
        }
        return Ok(rows);
    }
    collect_insert_source_rows(engine, session, source, privileges)
}

fn insert_default_row(meta: &TableMeta) -> Row {
    meta.columns
        .iter()
        .map(|col| {
            if let Some(default) = &col.default {
                let raw = default.expression_sql.trim();
                if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
                    return raw[1..raw.len() - 1].to_string();
                }
                if !raw.eq_ignore_ascii_case("NULL") {
                    return raw.to_string();
                }
            }
            if col.nullable {
                String::new()
            } else if col.data_type.to_ascii_uppercase().contains("INT")
                || col.data_type.to_ascii_uppercase().contains("DEC")
                || col.data_type.to_ascii_uppercase().contains("FLOAT")
                || col.data_type.to_ascii_uppercase().contains("DOUBLE")
            {
                "0".into()
            } else {
                String::new()
            }
        })
        .collect()
}

pub(crate) fn collect_insert_source_rows<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    source: Option<&sqlparser::ast::Query>,
    privileges: &PrivilegeStore,
) -> Result<Vec<Row>, ExecError> {
    let Some(query) = source else {
        return Ok(vec![]);
    };
    if let SetExpr::Values(values) = query.body.as_ref() {
        let mut rows = Vec::new();
        for row in &values.rows {
            let mut out = Vec::new();
            for expr in row {
                if matches!(expr, Expr::Value(sqlparser::ast::Value::Null)) {
                    out.push(INSERT_NULL.to_string());
                } else {
                    out.push(value_expr_to_string(expr, Some(session))?);
                }
            }
            rows.push(out);
        }
        return Ok(rows);
    }
    let result = execute_one(
        engine,
        session,
        &Plan::Statement(Statement::Query(Box::new(query.clone()))),
        privileges,
    )?;
    match result {
        QueryResult::Rows { rows, .. } => Ok(rows),
        QueryResult::Ok { .. } => Ok(vec![]),
    }
}

fn find_pk_conflict<E: StorageEngine>(
    engine: &E,
    table: &str,
    meta: &TableMeta,
    row: &Row,
) -> Result<Option<Row>, ExecError> {
    let pk_indices: Vec<usize> = meta
        .columns
        .iter()
        .enumerate()
        .filter(|(_, c)| c.primary_key)
        .map(|(i, _)| i)
        .collect();
    if pk_indices.is_empty() {
        return Ok(None);
    }
    let first_name = &meta.columns[pk_indices[0]].name;
    let first_val = row.get(pk_indices[0]).cloned().unwrap_or_default();
    let textual = pk_indices
        .iter()
        .any(|&idx| column_uses_collation(&meta.columns[idx]));
    let candidates = if textual {
        engine.scan(table)?
    } else {
        match engine.scan_eq(table, first_name, &first_val)? {
            Some(rows) => rows,
            None => engine.scan(table)?,
        }
    };
    for existing in candidates {
        if pk_indices
            .iter()
            .all(|&idx| pk_cells_equal(meta, idx, existing.get(idx), row.get(idx)))
        {
            return Ok(Some(existing));
        }
    }
    Ok(None)
}

pub(crate) fn column_uses_collation(col: &rusql_core::ColumnDef) -> bool {
    let kind = col.data_type.to_ascii_uppercase();
    if kind.starts_with("BINARY") || kind.starts_with("VARBINARY") || kind.contains("BLOB") {
        return false;
    }
    kind.contains("CHAR")
        || kind.contains("TEXT")
        || kind.starts_with("ENUM")
        || kind.starts_with("SET")
}

pub(crate) fn pk_cells_equal(
    meta: &TableMeta,
    idx: usize,
    left: Option<&String>,
    right: Option<&String>,
) -> bool {
    match (left, right) {
        (Some(a), Some(b)) if column_uses_collation(&meta.columns[idx]) => {
            meta.columns[idx].effective_collation().eq(a, b)
        }
        (a, b) => a == b,
    }
}

fn duplicate_pk_error(meta: &TableMeta, row: &Row, pk_names: &[String]) -> ExecError {
    let value = pk_names
        .iter()
        .map(|name| row_cell(meta, row, name).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("-");
    ExecError::Mysql {
        code: 1062,
        message: rusql_i18n::messages::sql_duplicate_entry(
            &value,
            &format!("{}.PRIMARY", meta.name),
        ),
    }
}

fn row_cell(meta: &TableMeta, row: &Row, name: &str) -> Result<String, ExecError> {
    let idx = meta
        .columns
        .iter()
        .position(|c| c.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| ExecError::Message(format!("Unknown column '{name}'")))?;
    Ok(row.get(idx).cloned().unwrap_or_default())
}

fn eval_odku_assignments(
    meta: &TableMeta,
    existing: &Row,
    proposed: &Row,
    assigns: &[Assignment],
    insert_alias: Option<&str>,
    session: Option<&Session>,
) -> Result<Vec<ColumnAssignment>, ExecError> {
    let columns: Vec<String> = meta.columns.iter().map(|c| c.name.clone()).collect();
    let mut out = Vec::with_capacity(assigns.len());
    for a in assigns {
        let column = match &a.target {
            AssignmentTarget::ColumnName(name) => object_name_to_string(name),
            other => {
                return Err(ExecError::Message(format!(
                    "unsupported assignment target: {other:?}"
                )))
            }
        };
        let rewritten = rewrite_odku_expr(&a.value, meta, proposed, insert_alias)?;
        let value = eval_expr(existing, &columns, &rewritten, session)?;
        out.push(ColumnAssignment {
            column,
            value,
            use_column_default: false,
        });
    }
    Ok(out)
}

fn resolve_update_assignments(
    meta: &TableMeta,
    row: &Row,
    assigns: &[ColumnAssignment],
    session: &Session,
) -> Result<Vec<ColumnAssignment>, ExecError> {
    let mut out = Vec::with_capacity(assigns.len());
    for a in assigns {
        let mut resolved = a.clone();
        if a.use_column_default {
            resolved.value = default_expr::resolve_update_assignment(meta, row, a, session)?;
            resolved.use_column_default = false;
        }
        out.push(resolved);
    }
    Ok(out)
}

fn row_update_identity_filter(meta: &TableMeta, row: &Row) -> DeleteFilter {
    if let Some(pk) = meta.columns.iter().find(|c| c.primary_key) {
        let idx = meta
            .columns
            .iter()
            .position(|c| c.name == pk.name)
            .unwrap_or(0);
        return DeleteFilter {
            column: pk.name.clone(),
            value: row.get(idx).cloned().unwrap_or_default(),
        };
    }
    DeleteFilter {
        column: meta
            .columns
            .first()
            .map(|c| c.name.clone())
            .unwrap_or_default(),
        value: row.first().cloned().unwrap_or_default(),
    }
}

pub(crate) fn column_assignments_from_rows(
    meta: &TableMeta,
    old_row: &Row,
    new_row: &Row,
) -> Vec<rusql_storage::ColumnAssignment> {
    meta.columns
        .iter()
        .enumerate()
        .filter_map(|(idx, col)| {
            let old_val = old_row.get(idx).map(String::as_str).unwrap_or("");
            let new_val = new_row.get(idx).map(String::as_str).unwrap_or("");
            if old_val == new_val {
                None
            } else {
                Some(rusql_storage::ColumnAssignment {
                    column: col.name.clone(),
                    value: new_val.to_string(),
                    use_column_default: false,
                })
            }
        })
        .collect()
}

fn row_equality_filter(meta: &TableMeta, row: &Row) -> Result<DeleteFilter, ExecError> {
    let pk = meta.columns.iter().find(|c| c.primary_key).ok_or_else(|| {
        ExecError::Message("UPDATE SET DEFAULT requires a PRIMARY KEY to identify rows".into())
    })?;
    let idx = meta.columns.iter().position(|c| c.name == pk.name).unwrap();
    Ok(DeleteFilter {
        column: pk.name.clone(),
        value: row.get(idx).cloned().unwrap_or_default(),
    })
}

fn rewrite_odku_expr(
    expr: &Expr,
    meta: &TableMeta,
    proposed: &Row,
    insert_alias: Option<&str>,
) -> Result<Expr, ExecError> {
    match expr {
        Expr::Function(func) if is_values_function(func) => {
            let col = values_function_column(func)?;
            let v = row_cell(meta, proposed, &col)?;
            Ok(Expr::Value(Value::SingleQuotedString(v)))
        }
        Expr::CompoundIdentifier(parts) if insert_alias_matches(parts, insert_alias) => {
            let col = parts
                .last()
                .map(|id| id.value.as_str())
                .ok_or_else(|| ExecError::Message("empty compound identifier".into()))?;
            let v = row_cell(meta, proposed, col)?;
            Ok(Expr::Value(Value::SingleQuotedString(v)))
        }
        Expr::BinaryOp { left, op, right } => Ok(Expr::BinaryOp {
            left: Box::new(rewrite_odku_expr(left, meta, proposed, insert_alias)?),
            op: op.clone(),
            right: Box::new(rewrite_odku_expr(right, meta, proposed, insert_alias)?),
        }),
        Expr::Nested(inner) => Ok(Expr::Nested(Box::new(rewrite_odku_expr(
            inner,
            meta,
            proposed,
            insert_alias,
        )?))),
        Expr::UnaryOp { op, expr: inner } => Ok(Expr::UnaryOp {
            op: *op,
            expr: Box::new(rewrite_odku_expr(inner, meta, proposed, insert_alias)?),
        }),
        other => Ok(other.clone()),
    }
}

fn is_values_function(func: &Function) -> bool {
    func.name
        .0
        .last()
        .is_some_and(|id| id.value.eq_ignore_ascii_case("VALUES"))
}

fn values_function_column(func: &Function) -> Result<String, ExecError> {
    match &func.args {
        FunctionArguments::List(list) if list.args.len() == 1 => match &list.args[0] {
            FunctionArg::Unnamed(FunctionArgExpr::Expr(Expr::Identifier(id))) => {
                Ok(id.value.clone())
            }
            FunctionArg::Unnamed(FunctionArgExpr::Expr(Expr::CompoundIdentifier(parts))) => parts
                .last()
                .map(|id| id.value.clone())
                .ok_or_else(|| ExecError::Message("VALUES() requires a column".into())),
            other => Err(ExecError::Message(format!(
                "unsupported VALUES() argument: {other:?}"
            ))),
        },
        _ => Err(ExecError::Message(
            "VALUES() requires a single column argument".into(),
        )),
    }
}

fn insert_alias_matches(parts: &[sqlparser::ast::Ident], alias: Option<&str>) -> bool {
    let Some(alias) = alias else {
        return false;
    };
    parts
        .first()
        .is_some_and(|id| id.value.eq_ignore_ascii_case(alias))
}

/// Expand INSERT values to full-width row; assign AUTO_INCREMENT when omitted.
/// Returns `(row, Some(next_counter))` when the AI counter was consumed/bumped.
fn expand_insert_row(
    session: &Session,
    meta: &TableMeta,
    columns: &[sqlparser::ast::Ident],
    values: Vec<String>,
    next_ai: Option<u64>,
    row_no: u32,
    ignore: bool,
) -> Result<(Row, Option<u64>, Option<u64>), ExecError> {
    let target_indices: Vec<usize> = if columns.is_empty() {
        meta.stored_column_indices()
    } else {
        columns
            .iter()
            .map(|id| {
                meta.columns
                    .iter()
                    .position(|c| c.name.eq_ignore_ascii_case(&id.value))
                    .ok_or_else(|| {
                        ExecError::Message(format!("Unknown column '{}' in INSERT", id.value))
                    })
            })
            .collect::<Result<Vec<_>, _>>()?
    };
    let omitted_values = columns.is_empty() && values.is_empty();
    let values = if omitted_values {
        vec![String::new(); target_indices.len()]
    } else {
        values
    };
    if values.len() != target_indices.len() {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_insert_column_count(target_indices.len(), values.len()),
        ));
    }
    generated_column::reject_insert_into_generated(meta, &target_indices, &values)?;

    let mut row = vec![String::new(); meta.columns.len()];
    let mut provided = vec![false; meta.columns.len()];
    for (idx, val) in target_indices.into_iter().zip(values) {
        if generated_column::is_default_insert_value(&val) {
            continue;
        }
        let stored = if val == INSERT_NULL { sql_null() } else { val };
        let stored = pad_zerofill(&meta.columns[idx], &stored);
        row[idx] = enum_set::coerce_enum_set_cell(session, &meta.columns[idx], &stored)?;
        provided[idx] = true;
    }

    default_expr::apply_insert_column_defaults(session, meta, &mut row, &mut provided)?;
    invisible_column::validate_invisible_insert(meta, &row, &provided)?;

    let mut bumped = next_ai;
    let mut generated_id = None;
    for (i, col) in meta.columns.iter().enumerate() {
        if !col.auto_increment {
            continue;
        }
        // MySQL treats 0 as "assign the next value" unless NO_AUTO_VALUE_ON_ZERO.
        let needs_ai = !provided[i] || row[i].is_empty() || row[i] == "0";
        if needs_ai {
            let n = bumped.ok_or_else(|| {
                ExecError::Message(format!(
                    "no AUTO_INCREMENT counter for column '{}'",
                    col.name
                ))
            })?;
            row[i] = n.to_string();
            if generated_id.is_none() {
                generated_id = Some(n);
            }
            bumped = Some(n + 1);
        } else if let Ok(v) = row[i].parse::<u64>() {
            let cur = bumped.unwrap_or(1);
            if v >= cur {
                bumped = Some(v + 1);
            }
        }
    }
    for (i, col) in meta.columns.iter().enumerate() {
        if is_json_column(&col.data_type) && !row[i].is_empty() {
            if let Some(normalized) = mysql_json_text(&row[i]) {
                row[i] = normalized;
            }
        }
        if col.auto_increment || col.is_virtual_generated() || col.nullable {
            continue;
        }
        if row[i].is_empty() && (ignore || omitted_values || !provided[i]) {
            if let Some(value) = implicit_not_null_default(col) {
                row[i] = value;
            }
        }
        if row[i].is_empty() && !col.data_type.to_ascii_uppercase().starts_with("ENUM") {
            return Err(ExecError::Mysql {
                code: 1048,
                message: rusql_i18n::messages::sql_column_cannot_be_null(&col.name),
            });
        }
    }
    if !ignore {
        reject_zero_dates(meta, &row, row_no)?;
    }
    clamp_unsigned_subtraction(session, meta, &mut row);
    if ignore {
        clamp_integer_row(meta, &mut row);
    }
    reject_integer_range(meta, &row, row_no)?;
    Ok((row, bumped, generated_id))
}

/// MySQL implicit default for a NOT NULL column that was omitted or ignored.
fn implicit_not_null_default(col: &rusql_core::ColumnDef) -> Option<String> {
    let kind = col.data_type.to_ascii_uppercase();
    if kind.contains("INT")
        || kind.starts_with("YEAR")
        || kind.starts_with("DECIMAL")
        || kind.starts_with("FLOAT")
        || kind.starts_with("DOUBLE")
    {
        return Some("0".into());
    }
    if kind.starts_with("ENUM") {
        let first = col.data_type.split('\'').nth(1).unwrap_or("").to_string();
        if first.is_empty() {
            return Some(rusql_core::DISPLAY_EMPTY.into());
        }
        return Some(first);
    }
    if kind.starts_with("CHAR") || kind.starts_with("VARCHAR") || kind.contains("TEXT") {
        return Some(rusql_core::DISPLAY_EMPTY.into());
    }
    None
}

/// `NO_UNSIGNED_SUBTRACTION` stores a negative unsigned assignment as 0.
fn clamp_unsigned_subtraction(session: &Session, meta: &TableMeta, row: &mut [String]) {
    let mode = crate::session_var::session_sql_mode(session);
    if !mode
        .split(',')
        .any(|part| part.trim().eq_ignore_ascii_case("NO_UNSIGNED_SUBTRACTION"))
    {
        return;
    }
    for (i, col) in meta.columns.iter().enumerate() {
        let Some(value) = row.get(i) else {
            continue;
        };
        let kind = col.data_type.to_ascii_uppercase();
        if !kind.contains("UNSIGNED") || !kind.contains("INT") {
            continue;
        }
        if value.parse::<i128>().is_ok_and(|n| n < 0) {
            row[i] = "0".into();
        }
    }
}

fn clamp_integer_row(meta: &TableMeta, row: &mut [String]) {
    for (i, col) in meta.columns.iter().enumerate() {
        let Some(value) = row.get(i).cloned() else {
            continue;
        };
        if value.is_empty() || value == rusql_core::DISPLAY_EMPTY {
            continue;
        }
        let kind = col.data_type.to_ascii_uppercase();
        if !kind.contains("INT") || !integer_out_of_range(&kind, &value) {
            continue;
        }
        if let Some(clamped) = clamp_integer_value(&kind, &value) {
            row[i] = clamped;
        }
    }
}

fn clamp_integer_value(kind: &str, value: &str) -> Option<String> {
    let bits = if kind.contains("BIGINT") {
        64
    } else if kind.contains("MEDIUMINT") {
        24
    } else if kind.contains("SMALLINT") {
        16
    } else if kind.contains("TINYINT") {
        8
    } else if kind.contains("INT") {
        32
    } else {
        return None;
    };
    if kind.contains("UNSIGNED") {
        let max = (1u128 << bits) - 1;
        if let Ok(n) = value.parse::<u128>() {
            return Some(n.min(max).to_string());
        }
        if let Ok(n) = value.parse::<i128>() {
            return Some(n.max(0).min(max as i128).to_string());
        }
        return None;
    }
    let min = -(1i128 << (bits - 1));
    let max = (1i128 << (bits - 1)) - 1;
    let n = if let Ok(n) = value.parse::<i128>() {
        n
    } else if let Ok(n) = value.parse::<u128>() {
        if n > i128::MAX as u128 {
            max + 1
        } else {
            n as i128
        }
    } else {
        return None;
    };
    Some(n.clamp(min, max).to_string())
}

pub(crate) fn reject_zero_date_defaults(
    columns: &[rusql_core::ColumnDef],
) -> Result<(), ExecError> {
    for col in columns {
        let kind = col.data_type.to_ascii_uppercase();
        if !(kind.starts_with("DATE")
            || kind.starts_with("DATETIME")
            || kind.starts_with("TIMESTAMP"))
        {
            continue;
        }
        let Some(default) = &col.default else {
            continue;
        };
        let raw = default.expression_sql.trim().trim_matches('\'');
        if zero_date_value(raw) {
            return Err(ExecError::Mysql {
                code: 1067,
                message: rusql_i18n::messages::sql_invalid_default_value(&col.name),
            });
        }
    }
    Ok(())
}

pub(crate) fn reject_integer_range(
    meta: &TableMeta,
    row: &[String],
    row_no: u32,
) -> Result<(), ExecError> {
    for (i, col) in meta.columns.iter().enumerate() {
        let Some(value) = row.get(i) else {
            continue;
        };
        if value.is_empty() || value == rusql_core::DISPLAY_EMPTY {
            continue;
        }
        let kind = col.data_type.to_ascii_uppercase();
        if !kind.contains("INT") {
            continue;
        }
        if integer_out_of_range(&kind, value) {
            return Err(ExecError::Mysql {
                code: 1264,
                message: rusql_i18n::messages::sql_out_of_range_value(&col.name, row_no),
            });
        }
    }
    Ok(())
}

fn integer_out_of_range(kind: &str, value: &str) -> bool {
    let bits = if kind.contains("BIGINT") {
        64
    } else if kind.contains("MEDIUMINT") {
        24
    } else if kind.contains("SMALLINT") {
        16
    } else if kind.contains("TINYINT") {
        8
    } else if kind.contains("INT") {
        32
    } else {
        return false;
    };
    if kind.contains("UNSIGNED") {
        let max = (1u128 << bits) - 1;
        if let Ok(n) = value.parse::<u128>() {
            return n > max;
        }
        if let Ok(n) = value.parse::<i128>() {
            return n < 0;
        }
        return false;
    }
    let min = -(1i128 << (bits - 1));
    let max = (1i128 << (bits - 1)) - 1;
    match value.parse::<i128>() {
        Ok(n) => n < min || n > max,
        Err(_) => value
            .parse::<u128>()
            .map(|n| n > max as u128)
            .unwrap_or(false),
    }
}

/// MySQL 8.0 default `sql_mode` rejects a DATE or DATETIME with a zero month or day.
pub(crate) fn reject_zero_dates(
    meta: &TableMeta,
    row: &[String],
    row_no: u32,
) -> Result<(), ExecError> {
    for (i, col) in meta.columns.iter().enumerate() {
        let Some(value) = row.get(i) else {
            continue;
        };
        if value.is_empty() || value == rusql_core::DISPLAY_EMPTY {
            continue;
        }
        let kind = col.data_type.to_ascii_uppercase();
        if !(kind.starts_with("DATE")
            || kind.starts_with("DATETIME")
            || kind.starts_with("TIMESTAMP"))
        {
            continue;
        }
        if zero_date_value(value) {
            return Err(ExecError::Mysql {
                code: 1292,
                message: rusql_i18n::messages::sql_incorrect_date_value(value, &col.name, row_no),
            });
        }
    }
    Ok(())
}

fn date_column_type(data_type: &str) -> bool {
    let kind = data_type.to_ascii_uppercase();
    kind.starts_with("DATE") || kind.starts_with("DATETIME") || kind.starts_with("TIMESTAMP")
}

fn date_compare_literal_ok(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() {
        return false;
    }
    if value.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    let (date, time) = match value.split_once([' ', 'T']) {
        Some((date, time)) => (date, Some(time)),
        None => (value, None),
    };
    let mut parts = date.split('-');
    let (Some(year), Some(month), Some(day), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    if year.len() != 4 || month.len() != 2 || day.len() != 2 {
        return false;
    }
    let (Ok(year), Ok(month), Ok(day)) = (
        year.parse::<u32>(),
        month.parse::<u32>(),
        day.parse::<u32>(),
    ) else {
        return false;
    };
    if year == 0 && month == 0 && day == 0 {
        return time.map_or(true, |time| time.starts_with("00:00:00"));
    }
    if !(1..=12).contains(&month) {
        return false;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let dim = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    if day == 0 || day > dim {
        return false;
    }
    time.map_or(true, |time| {
        let mut parts = time.split(':');
        matches!(
            (parts.next(), parts.next(), parts.next(), parts.next()),
            (Some(h), Some(m), Some(s), None)
                if h.len() == 2 && m.len() == 2 && s.len() >= 2
        )
    })
}

fn expr_column_name_for_date(expr: &sqlparser::ast::Expr) -> Option<String> {
    match expr {
        sqlparser::ast::Expr::Identifier(id) => Some(id.value.clone()),
        sqlparser::ast::Expr::CompoundIdentifier(ids) => ids.last().map(|id| id.value.clone()),
        sqlparser::ast::Expr::Nested(inner) => expr_column_name_for_date(inner),
        _ => None,
    }
}

fn expr_string_literal(expr: &sqlparser::ast::Expr) -> Option<String> {
    match expr {
        sqlparser::ast::Expr::Value(sqlparser::ast::Value::SingleQuotedString(value))
        | sqlparser::ast::Expr::Value(sqlparser::ast::Value::DoubleQuotedString(value)) => {
            Some(value.clone())
        }
        sqlparser::ast::Expr::Nested(inner) => expr_string_literal(inner),
        _ => None,
    }
}

fn column_is_date(meta: &TableMeta, name: &str) -> bool {
    meta.columns
        .iter()
        .any(|col| col.name.eq_ignore_ascii_case(name) && date_column_type(&col.data_type))
}

pub(crate) fn reject_invalid_date_comparisons(
    expr: &sqlparser::ast::Expr,
    meta: &TableMeta,
) -> Result<(), ExecError> {
    match expr {
        sqlparser::ast::Expr::BinaryOp {
            left,
            op:
                sqlparser::ast::BinaryOperator::Eq
                | sqlparser::ast::BinaryOperator::NotEq
                | sqlparser::ast::BinaryOperator::Lt
                | sqlparser::ast::BinaryOperator::LtEq
                | sqlparser::ast::BinaryOperator::Gt
                | sqlparser::ast::BinaryOperator::GtEq,
            right,
        } => {
            reject_invalid_date_comparisons(left, meta)?;
            reject_invalid_date_comparisons(right, meta)?;
            let pair = expr_column_name_for_date(left)
                .zip(expr_string_literal(right))
                .or_else(|| expr_column_name_for_date(right).zip(expr_string_literal(left)));
            if let Some((column, literal)) = pair {
                if column_is_date(meta, &column) && !date_compare_literal_ok(&literal) {
                    return Err(ExecError::Mysql {
                        code: 1525,
                        message: rusql_i18n::messages::sql_incorrect_date_compare(&literal),
                    });
                }
            }
            Ok(())
        }
        sqlparser::ast::Expr::BinaryOp { left, right, .. } => {
            reject_invalid_date_comparisons(left, meta)?;
            reject_invalid_date_comparisons(right, meta)
        }
        sqlparser::ast::Expr::UnaryOp { expr, .. }
        | sqlparser::ast::Expr::Nested(expr)
        | sqlparser::ast::Expr::IsNull(expr)
        | sqlparser::ast::Expr::IsNotNull(expr) => reject_invalid_date_comparisons(expr, meta),
        _ => Ok(()),
    }
}

fn view_base_table_meta(session: &Session, view_name: &str) -> Option<TableMeta> {
    let view = session.catalog.get_view(view_name)?;
    let stmts = rusql_sql::parse(&view.sql).ok()?;
    let sqlparser::ast::Statement::Query(query) = stmts.into_iter().next()? else {
        return None;
    };
    let sqlparser::ast::SetExpr::Select(select) = query.body.as_ref() else {
        return None;
    };
    let table = select.from.first()?.relation.to_string();
    let bare = table
        .rsplit('.')
        .next()
        .unwrap_or(table.as_str())
        .trim_matches('`');
    let key = table_storage_key(&session.database, bare);
    session
        .catalog
        .get_table(&key)
        .or_else(|| session.catalog.get_table(bare))
        .cloned()
}

fn zero_date_value(value: &str) -> bool {
    if value == "0" || value.starts_with("0000-00-00") {
        return true;
    }
    let date = value.split([' ', 'T']).next().unwrap_or(value);
    let mut parts = date.split('-');
    let _year = parts.next();
    let month = parts.next().and_then(|p| p.parse::<u32>().ok());
    let day = parts.next().and_then(|p| p.parse::<u32>().ok());
    matches!((month, day), (Some(0), _) | (_, Some(0)))
}

fn is_json_column(data_type: &str) -> bool {
    data_type.trim().eq_ignore_ascii_case("json")
}

fn mysql_json_text(text: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    Some(format_mysql_json(&value))
}

fn format_mysql_json(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => "null".into(),
        serde_json::Value::Bool(flag) => flag.to_string(),
        serde_json::Value::Number(number) => number.to_string(),
        serde_json::Value::String(text) => {
            serde_json::to_string(text).unwrap_or_else(|_| "\"\"".into())
        }
        serde_json::Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(format_mysql_json).collect();
            format!("[{}]", parts.join(", "))
        }
        serde_json::Value::Object(map) => {
            let parts: Vec<String> = map
                .iter()
                .map(|(key, child)| {
                    let name = serde_json::to_string(key).unwrap_or_else(|_| "\"\"".into());
                    format!("{name}: {}", format_mysql_json(child))
                })
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
    }
}

fn delete_replace_unique_conflicts<E: StorageEngine>(
    engine: &mut E,
    table: &str,
    meta: &TableMeta,
    row: &Row,
) -> Result<(), ExecError> {
    let names = info_schema::unique_constraint_names(table);
    if names.is_empty() {
        return Ok(());
    }
    let indexes = engine.index_metas();
    let existing = engine.scan(table)?;
    let pk_indices: Vec<usize> = meta
        .columns
        .iter()
        .enumerate()
        .filter(|(_, col)| col.primary_key)
        .map(|(idx, _)| idx)
        .collect();
    for name in names {
        let cols = indexes
            .iter()
            .find(|idx| idx.table == table && idx.name.eq_ignore_ascii_case(&name))
            .map(|idx| idx.columns.clone())
            .or_else(|| {
                meta.columns
                    .iter()
                    .find(|col| col.name.eq_ignore_ascii_case(&name))
                    .map(|col| vec![col.name.clone()])
            })
            .unwrap_or_default();
        if cols.len() != 1 {
            continue;
        }
        let Some(idx) = meta
            .columns
            .iter()
            .position(|candidate| candidate.name.eq_ignore_ascii_case(&cols[0]))
        else {
            continue;
        };
        let Some(value) = row.get(idx).filter(|value| !value.is_empty()) else {
            continue;
        };
        let conflict = existing.iter().any(|old| {
            old.get(idx) == Some(value)
                && (pk_indices.is_empty()
                    || pk_indices.iter().any(|&pk| old.get(pk) != row.get(pk)))
        });
        if conflict {
            engine.delete_rows(
                table,
                Some(DeleteFilter {
                    column: cols[0].clone(),
                    value: value.clone(),
                }),
            )?;
        }
    }
    Ok(())
}

fn reject_unique_conflicts<E: StorageEngine>(
    engine: &E,
    table: &str,
    meta: &TableMeta,
    row: &Row,
) -> Result<(), ExecError> {
    let names = info_schema::unique_constraint_names(table);
    if names.is_empty() {
        return Ok(());
    }
    let indexes = engine.index_metas();
    let existing = engine.scan(table)?;
    for name in names {
        let cols = indexes
            .iter()
            .find(|idx| idx.table == table && idx.name.eq_ignore_ascii_case(&name))
            .map(|idx| idx.columns.clone())
            .or_else(|| {
                meta.columns
                    .iter()
                    .find(|col| col.name.eq_ignore_ascii_case(&name))
                    .map(|col| vec![col.name.clone()])
            })
            .unwrap_or_default();
        if cols.is_empty() {
            continue;
        }
        let idxs: Vec<usize> = cols
            .iter()
            .filter_map(|col| {
                meta.columns
                    .iter()
                    .position(|candidate| candidate.name.eq_ignore_ascii_case(col))
            })
            .collect();
        if idxs.len() != cols.len() {
            continue;
        }
        if idxs
            .iter()
            .any(|&idx| row.get(idx).map(|value| value.is_empty()).unwrap_or(true))
        {
            continue;
        }
        let duplicated = existing.iter().any(|old| {
            idxs.iter()
                .all(|&idx| pk_cells_equal(meta, idx, old.get(idx), row.get(idx)))
        });
        if duplicated {
            let value = idxs
                .iter()
                .map(|&idx| row.get(idx).cloned().unwrap_or_default())
                .collect::<Vec<_>>()
                .join("-");
            return Err(ExecError::Mysql {
                code: 1062,
                message: rusql_i18n::messages::sql_duplicate_entry(
                    &value,
                    &format!("{}.{}", meta.name, name),
                ),
            });
        }
    }
    Ok(())
}

/// Stored representation of SQL NULL in heap rows (empty string).
fn sql_null() -> String {
    String::new()
}

fn pad_zerofill(col: &rusql_core::ColumnDef, value: &str) -> String {
    let Some(comment) = col.comment.as_deref() else {
        return value.to_string();
    };
    let Some(width) = comment
        .strip_prefix("__rusql_zf")
        .and_then(|w| w.parse::<usize>().ok())
    else {
        return value.to_string();
    };
    if width == 0 || value.is_empty() || value == rusql_core::DISPLAY_EMPTY {
        return value.to_string();
    }
    let negative = value.starts_with('-');
    let digits = value.trim_start_matches(['+', '-']);
    if !digits.chars().all(|c| c.is_ascii_digit()) {
        return value.to_string();
    }
    if digits.len() >= width {
        return value.to_string();
    }
    let padded = format!("{digits:0>width$}");
    if negative {
        format!("-{padded}")
    } else {
        padded
    }
}

/// Empty SQL strings cannot be stored as `""`, because that cell means NULL.
fn stored_text(value: &str) -> String {
    if value.is_empty() {
        rusql_core::DISPLAY_EMPTY.to_string()
    } else {
        value.to_string()
    }
}

/// Explicit SQL NULL during INSERT. An empty string is also the stored NULL,
/// and an empty string is treated as DEFAULT, so explicit NULL needs its own marker.
const INSERT_NULL: &str = "\u{0}NULL";

fn value_expr_to_string(expr: &Expr, session: Option<&Session>) -> Result<String, ExecError> {
    match expr {
        Expr::Function(_) => expr::eval_expr(&Vec::new(), &[], expr, session),
        other => expr_to_string(other),
    }
}

fn expr_to_string(expr: &Expr) -> Result<String, ExecError> {
    match expr {
        Expr::Value(Value::Null) => Ok(sql_null()),
        Expr::Value(Value::Number(n, _)) => Ok(n.clone()),
        Expr::Value(Value::SingleQuotedString(s) | Value::DoubleQuotedString(s)) => {
            Ok(stored_text(s))
        }
        Expr::Value(Value::Boolean(v)) => Ok(if *v { "1" } else { "0" }.into()),
        Expr::Value(Value::HexStringLiteral(hex)) => {
            let digits = hex.trim_start_matches("0x").trim_start_matches("0X");
            u128::from_str_radix(digits, 16)
                .map(|n| n.to_string())
                .map_err(|_| ExecError::Message(format!("unsupported hex literal: {hex}")))
        }
        Expr::Identifier(id) if id.value.eq_ignore_ascii_case("default") => Ok("DEFAULT".into()),
        other => Err(ExecError::Message(format!("unsupported expr: {other:?}"))),
    }
}

fn execute_derived_select<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    select: &sqlparser::ast::Select,
    subquery: &sqlparser::ast::Query,
    order_by: Option<&OrderBy>,
    offset: Option<usize>,
    limit: Option<usize>,
) -> Result<QueryResult, ExecError> {
    let (table_columns, mut rows) = select_from_subquery(engine, session, subquery.clone())?;
    if select_has_group_by(select) || select_has_aggregate(select) {
        if let Some(filter) = parse_where_with_subqueries(select.selection.as_ref())? {
            rows = filter_inline_rows(engine, session, rows, &table_columns, &filter, &[], None)?;
        }
        let (columns, rows) = if select_has_group_by(select) {
            execute_group_by_with_session(
                select,
                &table_columns,
                rows,
                Some(session),
                &engine.index_metas(),
            )?
        } else {
            execute_scalar_aggregate(select, &table_columns, rows)?
        };
        let rows = apply_select_distinct(select, rows)?;
        let rows = finish_row_set(session, rows, &columns, order_by, offset, limit, &[])?;
        return Ok(QueryResult::Rows { columns, rows });
    }
    if let Some(filter) = parse_where_with_subqueries(select.selection.as_ref())? {
        rows = filter_inline_rows(engine, session, rows, &table_columns, &filter, &[], None)?;
    }
    let wildcard_columns = select_star_columns(None, &table_columns);
    let (columns, rows) = eval_or_project_select(
        engine,
        session,
        select,
        table_columns,
        &wildcard_columns,
        rows,
    )?;
    let rows = apply_select_distinct(select, rows)?;
    let rows = finish_row_set(session, rows, &columns, order_by, offset, limit, &[])?;
    Ok(QueryResult::Rows { columns, rows })
}

fn materialize_table_rows(
    meta: Option<&TableMeta>,
    session: &Session,
    rows: Vec<Row>,
) -> Result<Vec<Row>, ExecError> {
    if let Some(m) = meta {
        generated_column::materialize_virtual_columns(m, rows, session)
    } else {
        Ok(rows)
    }
}

fn select_star_columns(meta: Option<&TableMeta>, table_columns: &[String]) -> Vec<String> {
    meta.map(TableMeta::select_star_column_names)
        .unwrap_or_else(|| table_columns.to_vec())
}

fn eval_or_project_select<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    select: &sqlparser::ast::Select,
    table_columns: Vec<String>,
    wildcard_columns: &[String],
    rows: Vec<Row>,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    if projection_needs_eval(&select.projection) {
        eval_projection_select(
            engine,
            session,
            select,
            &table_columns,
            wildcard_columns,
            rows,
        )
    } else {
        let (out_columns, proj_indices) = resolve_projection(
            session,
            select,
            &select.projection,
            &table_columns,
            wildcard_columns,
        )?;
        finalize_select_rows(out_columns, proj_indices, table_columns, rows)
    }
}

/// Keep result headers in the client's spelling, including `NULL and 0`.
fn apply_statement_column_names(
    session: &Session,
    select: &sqlparser::ast::Select,
    out_columns: &mut [String],
) {
    let Some(names) = rusql_sql::select_list_source_names(&session.statement_sql) else {
        return;
    };
    if select.projection.iter().any(|item| {
        matches!(
            item,
            SelectItem::Wildcard(_) | SelectItem::QualifiedWildcard(_, _)
        )
    }) {
        return;
    }
    if names.len() != out_columns.len() || names.len() != select.projection.len() {
        return;
    }
    for (slot, name) in out_columns.iter_mut().zip(names) {
        *slot = name;
    }
}

fn projection_needs_eval(projection: &[SelectItem]) -> bool {
    projection.iter().any(|item| match item {
        SelectItem::Wildcard(_) | SelectItem::QualifiedWildcard(_, _) => false,
        SelectItem::UnnamedExpr(expr) | SelectItem::ExprWithAlias { expr, .. } => {
            is_session_var_expr(expr)
                || is_user_var_expr(expr)
                || matches!(
                    expr,
                    Expr::Value(
                        Value::Number(_, _)
                            | Value::SingleQuotedString(_)
                            | Value::Null
                            | Value::Boolean(_)
                            | Value::HexStringLiteral(_)
                    )
                )
                || !matches!(
                    expr,
                    Expr::Identifier(_) | Expr::CompoundIdentifier(_) | Expr::Value(_)
                )
        }
    })
}

fn eval_projection_select<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    select: &sqlparser::ast::Select,
    table_columns: &[String],
    wildcard_columns: &[String],
    rows: Vec<Row>,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    if select.projection.len() == 1 {
        match &select.projection[0] {
            SelectItem::Wildcard(_) => {
                let indices =
                    invisible_column::indices_for_wildcard(table_columns, wildcard_columns)?;
                let out_rows = project_rows(rows, &indices);
                return Ok((wildcard_columns.to_vec(), out_rows));
            }
            SelectItem::QualifiedWildcard(prefix, _) => {
                let prefix = object_name_to_string(prefix);
                let cols = qualified_wildcard_names(
                    session,
                    select,
                    &prefix,
                    table_columns,
                    wildcard_columns,
                )?;
                let indices = invisible_column::indices_for_wildcard(table_columns, &cols)?;
                let out_rows = rows
                    .into_iter()
                    .map(|row| indices.iter().map(|i| row[*i].clone()).collect())
                    .collect();
                return Ok((cols, out_rows));
            }
            _ => {}
        }
    }
    let mut out_columns = Vec::with_capacity(select.projection.len());
    for item in &select.projection {
        match item {
            SelectItem::UnnamedExpr(expr) => {
                out_columns.push(expr_output_name(expr, None)?);
            }
            SelectItem::ExprWithAlias { expr, alias } => {
                out_columns.push(expr_output_name(expr, Some(alias.value.as_str()))?);
            }
            SelectItem::Wildcard(_) => out_columns.extend(wildcard_columns.iter().cloned()),
            SelectItem::QualifiedWildcard(prefix, _) => {
                let cols = qualified_wildcard_names(
                    session,
                    select,
                    &object_name_to_string(prefix),
                    table_columns,
                    wildcard_columns,
                )?;
                out_columns.extend(cols);
            }
        }
    }
    apply_statement_column_names(session, select, &mut out_columns);
    let window_cols = window::precompute(select, table_columns, &rows)?;
    let mut out_rows = Vec::with_capacity(rows.len());
    for (row_idx, row) in rows.iter().enumerate() {
        let mut out_row = Vec::with_capacity(select.projection.len());
        for (proj_idx, item) in select.projection.iter().enumerate() {
            let (expr, _alias) = match item {
                SelectItem::UnnamedExpr(expr) => (expr, None),
                SelectItem::ExprWithAlias { expr, alias } => (expr, Some(alias.value.as_str())),
                SelectItem::Wildcard(_) | SelectItem::QualifiedWildcard(_, _) => {
                    let cols = match item {
                        SelectItem::Wildcard(_) => wildcard_columns.to_vec(),
                        SelectItem::QualifiedWildcard(prefix, _) => qualified_wildcard_names(
                            session,
                            select,
                            &object_name_to_string(prefix),
                            table_columns,
                            wildcard_columns,
                        )?,
                        _ => unreachable!(),
                    };
                    let idxs = invisible_column::indices_for_wildcard(table_columns, &cols)?;
                    for idx in idxs {
                        out_row.push(row[idx].clone());
                    }
                    continue;
                }
            };
            let val = if let Some(vals) = &window_cols[proj_idx] {
                vals[row_idx].clone()
            } else {
                match expr {
                    Expr::Subquery(q) => {
                        eval_scalar_subquery(engine, session, *q.clone(), row, table_columns)?
                    }
                    other if subquery::expr_contains_subquery(other) => {
                        let ready = subquery::materialize_scalar_subqueries(
                            engine,
                            session,
                            row,
                            table_columns,
                            other,
                        )?;
                        eval_projected_expr(row, table_columns, &ready, session)?
                    }
                    other => eval_projected_expr(row, table_columns, other, session)?,
                }
            };
            out_row.push(val);
        }
        out_rows.push(out_row);
    }
    Ok((out_columns, out_rows))
}

fn eval_projected_expr(
    row: &Row,
    table_columns: &[String],
    expr: &Expr,
    session: &mut Session,
) -> Result<String, ExecError> {
    if let Some((name, rhs)) = user_var_assign_parts(expr) {
        let val = eval_expr(row, table_columns, rhs, Some(session))?;
        session
            .user_vars
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(name, val.clone());
        return Ok(val);
    }
    if let Some(arg) = last_insert_id_expr_arg(expr) {
        let raw = eval_expr(row, table_columns, arg, Some(session))?;
        let id = coerce_last_insert_id(&raw);
        session.last_insert_id = id;
        return Ok(id.to_string());
    }
    eval_expr(row, table_columns, expr, Some(session))
}

/// Columns named by `table.*`. A single-table `FROM` uses unqualified names, so
/// the prefix has to match the table or its alias. A join keeps one slice per side.
fn qualified_wildcard_names(
    session: &Session,
    select: &sqlparser::ast::Select,
    prefix: &str,
    table_columns: &[String],
    wildcard_columns: &[String],
) -> Result<Vec<String>, ExecError> {
    let dotted: Vec<String> = wildcard_columns
        .iter()
        .filter(|c| {
            c.len() > prefix.len() + 1
                && c.as_bytes().get(prefix.len()) == Some(&b'.')
                && c[..prefix.len()].eq_ignore_ascii_case(prefix)
        })
        .cloned()
        .collect();
    if !dotted.is_empty() {
        return Ok(dotted);
    }
    let bare = prefix.rsplit('.').next().unwrap_or(prefix);
    let mut offset = 0usize;
    for from in &select.from {
        if qualifier_matches_factor(session, &from.relation, bare) {
            let width = factor_column_count(session, &from.relation, table_columns.len());
            return Ok(slice_wildcard(wildcard_columns, offset, width));
        }
        offset += factor_column_count(session, &from.relation, 0);
        for join in &from.joins {
            if qualifier_matches_factor(session, &join.relation, bare) {
                let width = factor_column_count(session, &join.relation, table_columns.len());
                return Ok(slice_wildcard(wildcard_columns, offset, width));
            }
            offset += factor_column_count(session, &join.relation, 0);
        }
    }
    if select.from.len() == 1
        && select.from[0].joins.is_empty()
        && qualifier_matches_factor(session, &select.from[0].relation, bare)
    {
        return Ok(wildcard_columns.to_vec());
    }
    Err(ExecError::Mysql {
        code: 1051,
        message: rusql_i18n::messages::sql_unknown_table(bare),
    })
}

fn slice_wildcard(columns: &[String], offset: usize, width: usize) -> Vec<String> {
    columns.iter().skip(offset).take(width).cloned().collect()
}

fn qualifier_matches_factor(
    session: &Session,
    factor: &sqlparser::ast::TableFactor,
    bare: &str,
) -> bool {
    match factor {
        sqlparser::ast::TableFactor::Table { name, alias, .. } => {
            if alias
                .as_ref()
                .is_some_and(|a| a.name.value.eq_ignore_ascii_case(bare))
            {
                return true;
            }
            if alias.is_some() {
                return false;
            }
            let table = object_name_to_string(name);
            let table_bare = table.rsplit('.').next().unwrap_or(table.as_str());
            table_bare.eq_ignore_ascii_case(bare)
                || resolve_object_storage_key(session, name)
                    .ok()
                    .and_then(|key| key.rsplit('.').next().map(|n| n.eq_ignore_ascii_case(bare)))
                    .unwrap_or(false)
        }
        sqlparser::ast::TableFactor::Derived { alias, .. } => alias
            .as_ref()
            .is_some_and(|a| a.name.value.eq_ignore_ascii_case(bare)),
        _ => false,
    }
}

fn factor_column_count(
    session: &Session,
    factor: &sqlparser::ast::TableFactor,
    fallback: usize,
) -> usize {
    match factor {
        sqlparser::ast::TableFactor::Table { name, .. } => {
            resolve_object_storage_key(session, name)
                .ok()
                .and_then(|key| session.catalog.get_table(&key).map(|m| m.columns.len()))
                .unwrap_or(fallback)
        }
        _ => fallback,
    }
}

/// `SELECT` list ? output column names and optional source indices (`None` = `*`).
fn resolve_projection(
    session: &Session,
    select: &sqlparser::ast::Select,
    projection: &[SelectItem],
    table_columns: &[String],
    wildcard_columns: &[String],
) -> Result<(Vec<String>, Option<Vec<usize>>), ExecError> {
    if projection.len() == 1 {
        match &projection[0] {
            SelectItem::Wildcard(_) => {
                let indices =
                    invisible_column::indices_for_wildcard(table_columns, wildcard_columns)?;
                return Ok((wildcard_columns.to_vec(), Some(indices)));
            }
            SelectItem::QualifiedWildcard(prefix, _) => {
                let prefix = object_name_to_string(prefix);
                let cols = qualified_wildcard_names(
                    session,
                    select,
                    &prefix,
                    table_columns,
                    wildcard_columns,
                )?;
                let indices = invisible_column::indices_for_wildcard(table_columns, &cols)?;
                return Ok((cols, Some(indices)));
            }
            _ => {}
        }
    }
    let mut names = Vec::with_capacity(projection.len());
    let mut indices = Vec::with_capacity(projection.len());
    for item in projection {
        match item {
            SelectItem::Wildcard(_) => {
                let star = invisible_column::indices_for_wildcard(table_columns, wildcard_columns)?;
                names.extend(wildcard_columns.iter().cloned());
                indices.extend(star);
            }
            SelectItem::QualifiedWildcard(prefix, _) => {
                let prefix = object_name_to_string(prefix);
                let cols = qualified_wildcard_names(
                    session,
                    select,
                    &prefix,
                    table_columns,
                    wildcard_columns,
                )?;
                let star = invisible_column::indices_for_wildcard(table_columns, &cols)?;
                names.extend(cols);
                indices.extend(star);
            }
            SelectItem::UnnamedExpr(expr) => {
                let col = expr_column_name(expr)?;
                let idx = column_ref::resolve_column_index(table_columns, &col)?;
                names.push(column_ref::bare_column(&col).to_string());
                indices.push(idx);
            }
            SelectItem::ExprWithAlias { expr, alias } => {
                let col = expr_column_name(expr)?;
                let idx = column_ref::resolve_column_index(table_columns, &col)?;
                names.push(alias.value.clone());
                indices.push(idx);
            }
        }
    }
    Ok((names, Some(indices)))
}

fn expr_column_name(expr: &Expr) -> Result<String, ExecError> {
    match expr {
        Expr::Identifier(id) => Ok(id.value.clone()),
        Expr::CompoundIdentifier(_) => column_ref::column_ref_name(expr)
            .ok_or_else(|| ExecError::Message("empty compound identifier".into())),
        // SQLTools quotes aliases and ORDER BY keys with `"name"`. sqlparser's
        // MySQL dialect stores that as a double-quoted string, not an identifier.
        Expr::Value(Value::DoubleQuotedString(name)) => Ok(name.clone()),
        other => Err(ExecError::Message(format!(
            "unsupported SELECT expression: {other:?}"
        ))),
    }
}

fn project_rows(rows: Vec<Row>, indices: &[usize]) -> Vec<Row> {
    rows.into_iter()
        .map(|row| indices.iter().map(|i| row[*i].clone()).collect())
        .collect()
}

fn extract_offset(offset: Option<&Offset>) -> Result<Option<usize>, ExecError> {
    let Some(off) = offset else {
        return Ok(None);
    };
    match &off.value {
        Expr::Value(Value::Number(n, _)) => n
            .parse::<usize>()
            .map(Some)
            .map_err(|_| ExecError::Message("invalid OFFSET value".into())),
        other => Err(ExecError::Message(format!("unsupported OFFSET: {other:?}"))),
    }
}

/// MySQL rejects a view column whose name is empty or only spaces.
fn reject_blank_view_columns(query: &sqlparser::ast::Query) -> Result<(), ExecError> {
    reject_blank_view_set_expr(query.body.as_ref())
}

fn reject_blank_view_set_expr(body: &sqlparser::ast::SetExpr) -> Result<(), ExecError> {
    match body {
        sqlparser::ast::SetExpr::Select(select) => {
            for item in &select.projection {
                let name = match item {
                    sqlparser::ast::SelectItem::ExprWithAlias { alias, .. } => {
                        Some(alias.value.as_str())
                    }
                    sqlparser::ast::SelectItem::UnnamedExpr(Expr::Identifier(id)) => {
                        Some(id.value.as_str())
                    }
                    _ => None,
                };
                if let Some(name) = name {
                    if name.trim().is_empty() {
                        return Err(ExecError::Mysql {
                            code: 1166,
                            message: rusql_i18n::messages::sql_incorrect_column_name(name),
                        });
                    }
                }
            }
            for item in &select.projection {
                if let sqlparser::ast::SelectItem::UnnamedExpr(Expr::Subquery(query))
                | sqlparser::ast::SelectItem::ExprWithAlias {
                    expr: Expr::Subquery(query),
                    ..
                } = item
                {
                    reject_blank_view_columns(query)?;
                }
            }
            Ok(())
        }
        sqlparser::ast::SetExpr::Query(query) => reject_blank_view_columns(query),
        sqlparser::ast::SetExpr::SetOperation { left, right, .. } => {
            reject_blank_view_set_expr(left)?;
            reject_blank_view_set_expr(right)
        }
        _ => Ok(()),
    }
}

fn extract_limit(limit: Option<&Expr>) -> Result<Option<usize>, ExecError> {
    let Some(expr) = limit else {
        return Ok(None);
    };
    match expr {
        Expr::Value(Value::Number(n, _)) => n
            .parse::<usize>()
            .map(Some)
            .map_err(|_| ExecError::Message("invalid LIMIT value".into())),
        Expr::UnaryOp {
            op: sqlparser::ast::UnaryOperator::Minus,
            ..
        } => Err(ExecError::Mysql {
            code: 1064,
            message: rusql_i18n::messages::sql_syntax_error("-1", 1),
        }),
        _ => Err(ExecError::Mysql {
            code: 1210,
            message: rusql_i18n::messages::sql_incorrect_execute_arguments(),
        }),
    }
}

struct SortKey {
    col_idx: usize,
    ascending: bool,
    collation: Collation,
}

fn collations_for_output_columns(
    meta: Option<&TableMeta>,
    output_columns: &[String],
) -> Vec<Collation> {
    output_columns
        .iter()
        .map(|name| {
            meta.and_then(|m| {
                m.columns
                    .iter()
                    .find(|c| c.name.eq_ignore_ascii_case(name))
                    .map(|c| c.effective_collation())
            })
            .unwrap_or(DEFAULT_COLLATION)
        })
        .collect()
}

fn table_column_collations(session: &Session, table: &str) -> Vec<Collation> {
    session
        .catalog
        .get_table(table)
        .map(|m| m.columns.iter().map(|c| c.effective_collation()).collect())
        .unwrap_or_default()
}

/// Index-ordered scan when ORDER BY is a single indexed column and there is no WHERE.
fn try_index_ordered_scan<E: StorageEngine>(
    engine: &E,
    table: &str,
    table_meta: Option<&TableMeta>,
    table_columns: &[String],
    order_by: Option<&OrderBy>,
    offset: Option<usize>,
    limit: Option<usize>,
) -> Result<Option<Vec<Row>>, ExecError> {
    let Some(order_by) = order_by else {
        return Ok(None);
    };
    if order_by.exprs.len() != 1 {
        return Ok(None);
    }
    let ob = &order_by.exprs[0];
    if ob.nulls_first.is_some() {
        return Ok(None);
    }
    let Ok(col) = expr_column_name(&ob.expr) else {
        return Ok(None);
    };
    if !table_columns.iter().any(|c| c.eq_ignore_ascii_case(&col)) {
        return Ok(None);
    }
    if table_meta.is_some_and(|meta| {
        meta.columns
            .iter()
            .any(|c| c.name.eq_ignore_ascii_case(&col) && column_uses_collation(c))
    }) {
        return Ok(None);
    }
    let ascending = ob.asc.unwrap_or(true);
    let off = offset.unwrap_or(0);
    let lim = limit.unwrap_or(usize::MAX);
    engine
        .scan_index_ordered(table, &col, ascending, off, lim)
        .map_err(Into::into)
}

fn reject_union_order_table(order_by: Option<&OrderBy>) -> Result<(), ExecError> {
    let Some(order_by) = order_by else {
        return Ok(());
    };
    for ob in &order_by.exprs {
        if let Expr::CompoundIdentifier(parts) = &ob.expr {
            if parts.len() > 1 {
                let table = parts[0].value.clone();
                return Err(ExecError::Mysql {
                    code: 1250,
                    message: rusql_i18n::messages::sql_union_order_table(&table),
                });
            }
        }
    }
    Ok(())
}

fn resolve_order_by(
    order_by: Option<&OrderBy>,
    columns: &[String],
    column_collations: &[Collation],
) -> Result<Vec<SortKey>, ExecError> {
    let Some(order_by) = order_by else {
        return Ok(vec![]);
    };
    let mut keys = Vec::with_capacity(order_by.exprs.len());
    for ob in &order_by.exprs {
        if ob.nulls_first.is_some() {
            return Err(ExecError::Message(
                "NULLS FIRST/LAST in ORDER BY not supported".into(),
            ));
        }
        if matches!(&ob.expr, Expr::Value(sqlparser::ast::Value::Null)) {
            continue;
        }
        let idx = if let Expr::Value(sqlparser::ast::Value::Number(n, _)) = &ob.expr {
            let ordinal: usize = n
                .parse()
                .map_err(|_| ExecError::Message(format!("unknown ORDER BY column '{n}'")))?;
            if ordinal == 0 || ordinal > columns.len() {
                return Err(ExecError::Message(format!(
                    "unknown ORDER BY column '{ordinal}'"
                )));
            }
            ordinal - 1
        } else {
            let col = expr_column_name(&ob.expr)?;
            column_ref::resolve_column_index(columns, &col)
                .map_err(|_| ExecError::Message(format!("unknown ORDER BY column '{col}'")))?
        };
        keys.push(SortKey {
            col_idx: idx,
            ascending: ob.asc.unwrap_or(true),
            collation: column_collations
                .get(idx)
                .copied()
                .unwrap_or(DEFAULT_COLLATION),
        });
    }
    Ok(keys)
}

/// Sort by source-table columns before projection when every ORDER BY key is one
/// of those columns. Returns `None` when a key is an output alias instead.
fn try_resolve_order_by(
    order_by: Option<&OrderBy>,
    columns: &[String],
    column_collations: &[Collation],
) -> Result<Option<Vec<SortKey>>, ExecError> {
    let Some(order_by) = order_by else {
        return Ok(None);
    };
    if order_by.exprs.is_empty() {
        return Ok(None);
    }
    let mut keys = Vec::with_capacity(order_by.exprs.len());
    for ob in &order_by.exprs {
        if ob.nulls_first.is_some() {
            return Err(ExecError::Message(
                "NULLS FIRST/LAST in ORDER BY not supported".into(),
            ));
        }
        let Ok(col) = expr_column_name(&ob.expr) else {
            return Ok(None);
        };
        let Ok(idx) = column_ref::resolve_column_index(columns, &col) else {
            return Ok(None);
        };
        keys.push(SortKey {
            col_idx: idx,
            ascending: ob.asc.unwrap_or(true),
            collation: column_collations
                .get(idx)
                .copied()
                .unwrap_or(DEFAULT_COLLATION),
        });
    }
    Ok(Some(keys))
}

fn apply_order_by(mut rows: Vec<Row>, keys: &[SortKey]) -> Vec<Row> {
    if keys.is_empty() {
        return rows;
    }
    rows.sort_by(|a, b| {
        for key in keys {
            let va = a.get(key.col_idx).map(|s| s.as_str()).unwrap_or("");
            let vb = b.get(key.col_idx).map(|s| s.as_str()).unwrap_or("");
            let ord = key.collation.compare(va, vb);
            let ord = if key.ascending { ord } else { ord.reverse() };
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        }
        std::cmp::Ordering::Equal
    });
    rows
}

fn finish_row_set(
    session: &mut Session,
    rows: Vec<Row>,
    columns: &[String],
    order_by: Option<&OrderBy>,
    offset: Option<usize>,
    limit: Option<usize>,
    column_collations: &[Collation],
) -> Result<Vec<Row>, ExecError> {
    let ordered = match resolve_order_by(order_by, columns, column_collations) {
        Ok(keys) => apply_order_by(rows, &keys),
        Err(err) => {
            let Some(order) = order_by else {
                return Err(err);
            };
            if order
                .exprs
                .iter()
                .all(|item| expr_column_name(&item.expr).is_ok())
            {
                return Err(err);
            }
            sort_rows_by_order_exprs(columns, rows, order)?
        }
    };
    if session.sql_calc_found_rows {
        session.found_rows = ordered.len() as i64;
    }
    Ok(apply_pagination(ordered, offset, limit))
}

fn finish_rows_query(
    session: &mut Session,
    result: QueryResult,
    order_by: Option<&OrderBy>,
    offset: Option<usize>,
    limit: Option<usize>,
) -> Result<QueryResult, ExecError> {
    match result {
        QueryResult::Rows { columns, rows } => {
            let rows = finish_row_set(session, rows, &columns, order_by, offset, limit, &[])?;
            Ok(QueryResult::Rows { columns, rows })
        }
        other => Ok(other),
    }
}

/// Apply WHERE + projection for information_schema views that must match mysql-diff
/// column lists (M119 TABLE_CONSTRAINTS, M120 PROCESSLIST, M121 PARAMETERS, M156 COLUMNS).
/// Does not change EVENTS (M109).
fn finish_information_schema_select(
    session: &mut Session,
    result: QueryResult,
    select: &sqlparser::ast::Select,
    order_by: Option<&OrderBy>,
    offset: Option<usize>,
    limit: Option<usize>,
) -> Result<QueryResult, ExecError> {
    let QueryResult::Rows { columns, rows } = result else {
        return Ok(result);
    };
    let rows = match parse_where_filter(select.selection.as_ref())? {
        None => rows,
        Some(filter) => {
            if where_filter::filter_contains_fulltext(&filter) {
                return Err(fulltext::missing_index());
            }
            crate::where_filter::filter_rows_with_session(
                rows,
                &columns,
                &filter,
                &[],
                Some(session),
            )?
        }
    };
    if select_has_group_by(select) || select_has_aggregate(select) {
        let (columns, rows) = if select_has_group_by(select) {
            execute_group_by_with_session(select, &columns, rows, Some(session), &[])?
        } else {
            execute_scalar_aggregate(select, &columns, rows)?
        };
        return finish_rows_query(
            session,
            QueryResult::Rows { columns, rows },
            order_by,
            offset,
            limit,
        );
    }
    // SQLTools orders the database list by `schema_name <> '<db>', schema_name`
    // before the select list replaces those names with aliases and literals.
    // A name that is an output column, including an alias, stays on the later sort.
    let output_names = information_schema_output_names(session, select, &columns)?;
    let order_on_source = order_by_uses_source_columns(order_by, &columns, &output_names);
    let rows = if order_on_source {
        let order_by = order_by.expect("source ORDER BY");
        sort_rows_by_order_exprs(&columns, rows, order_by)?
    } else {
        rows
    };
    let (columns, rows) = project_information_schema_rows(session, select, columns, rows)?;
    let rows = apply_select_distinct(select, rows)?;
    finish_rows_query(
        session,
        QueryResult::Rows { columns, rows },
        if order_on_source { None } else { order_by },
        offset,
        limit,
    )
}

fn projection_is_column_refs(projection: &[SelectItem]) -> bool {
    projection.iter().all(|item| match item {
        SelectItem::Wildcard(_) | SelectItem::QualifiedWildcard(_, _) => true,
        SelectItem::UnnamedExpr(expr) | SelectItem::ExprWithAlias { expr, .. } => {
            matches!(expr, Expr::Identifier(_) | Expr::CompoundIdentifier(_))
        }
    })
}

/// Column refs stay on the index projection. Literals (SQLTools `'connection.database'`)
/// are evaluated per row.
fn project_information_schema_rows(
    session: &Session,
    select: &sqlparser::ast::Select,
    columns: Vec<String>,
    rows: Vec<Row>,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    if projection_is_column_refs(&select.projection) {
        let (out_columns, proj_indices) =
            resolve_projection(session, select, &select.projection, &columns, &columns)?;
        return finalize_select_rows(out_columns, proj_indices, columns, rows);
    }
    let mut out_columns = Vec::with_capacity(select.projection.len());
    for item in &select.projection {
        let (expr, alias) = match item {
            SelectItem::UnnamedExpr(expr) => (expr, None),
            SelectItem::ExprWithAlias { expr, alias } => (expr, Some(alias.value.as_str())),
            other => {
                return Err(ExecError::Message(format!(
                    "unsupported SELECT item: {other:?}"
                )))
            }
        };
        out_columns.push(expr_output_name(expr, alias)?);
    }
    let mut out_rows = Vec::with_capacity(rows.len());
    for row in &rows {
        let mut out_row = Vec::with_capacity(select.projection.len());
        for item in &select.projection {
            let expr = match item {
                SelectItem::UnnamedExpr(expr) | SelectItem::ExprWithAlias { expr, .. } => expr,
                other => {
                    return Err(ExecError::Message(format!(
                        "unsupported SELECT item: {other:?}"
                    )))
                }
            };
            out_row.push(eval_expr(row, &columns, expr, None)?);
        }
        out_rows.push(out_row);
    }
    Ok((out_columns, out_rows))
}

fn information_schema_output_names(
    session: &Session,
    select: &sqlparser::ast::Select,
    source_columns: &[String],
) -> Result<Vec<String>, ExecError> {
    if select.projection.len() == 1 {
        match &select.projection[0] {
            SelectItem::Wildcard(_) => return Ok(source_columns.to_vec()),
            SelectItem::QualifiedWildcard(prefix, _) => {
                let prefix = object_name_to_string(prefix);
                return qualified_wildcard_names(
                    session,
                    select,
                    &prefix,
                    source_columns,
                    source_columns,
                );
            }
            _ => {}
        }
    }
    let mut names = Vec::with_capacity(select.projection.len());
    for item in &select.projection {
        let (expr, alias) = match item {
            SelectItem::UnnamedExpr(expr) => (expr, None),
            SelectItem::ExprWithAlias { expr, alias } => (expr, Some(alias.value.as_str())),
            other => {
                return Err(ExecError::Message(format!(
                    "unsupported SELECT item: {other:?}"
                )))
            }
        };
        names.push(expr_output_name(expr, alias)?);
    }
    Ok(names)
}

/// True when every ORDER BY key is a source column that is not an output name,
/// or an expression. Output names, including aliases, sort after projection.
fn order_by_uses_source_columns(
    order_by: Option<&OrderBy>,
    source_columns: &[String],
    output_names: &[String],
) -> bool {
    let Some(order_by) = order_by else {
        return false;
    };
    if order_by.exprs.is_empty() {
        return false;
    }
    order_by
        .exprs
        .iter()
        .all(|ob| match expr_column_name(&ob.expr) {
            Ok(col) => {
                let bare = column_ref::bare_column(&col);
                let in_output = output_names
                    .iter()
                    .any(|c| c.eq_ignore_ascii_case(&col) || c.eq_ignore_ascii_case(bare));
                let in_source = column_ref::resolve_column_index(source_columns, &col).is_ok();
                in_source && !in_output
            }
            Err(_) => true,
        })
}

fn order_key_compare(left: &str, right: &str) -> std::cmp::Ordering {
    match (left.parse::<f64>(), right.parse::<f64>()) {
        (Ok(left), Ok(right)) => left
            .partial_cmp(&right)
            .unwrap_or(std::cmp::Ordering::Equal),
        _ => DEFAULT_COLLATION.compare(left, right),
    }
}

fn sort_rows_by_order_exprs(
    columns: &[String],
    rows: Vec<Row>,
    order_by: &OrderBy,
) -> Result<Vec<Row>, ExecError> {
    for ob in &order_by.exprs {
        if ob.nulls_first.is_some() {
            return Err(ExecError::Message(
                "NULLS FIRST/LAST in ORDER BY not supported".into(),
            ));
        }
    }
    let mut keyed: Vec<(Vec<String>, Row)> = Vec::with_capacity(rows.len());
    for row in rows {
        let mut keys = Vec::with_capacity(order_by.exprs.len());
        for ob in &order_by.exprs {
            keys.push(eval_expr(&row, columns, &ob.expr, None)?);
        }
        keyed.push((keys, row));
    }
    keyed.sort_by(|left, right| {
        for (idx, ob) in order_by.exprs.iter().enumerate() {
            let ord = order_key_compare(&left.0[idx], &right.0[idx]);
            let ord = if ob.asc.unwrap_or(true) {
                ord
            } else {
                ord.reverse()
            };
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        }
        std::cmp::Ordering::Equal
    });
    Ok(keyed.into_iter().map(|(_, row)| row).collect())
}

fn execute_view_query<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    view_name: &str,
    privileges: &PrivilegeStore,
) -> Result<QueryResult, ExecError> {
    let view = session
        .catalog
        .get_view(view_name)
        .cloned()
        .ok_or_else(|| ExecError::Message(format!("view '{view_name}' not found")))?;
    let stmts = rusql_sql::parse(&view.sql).map_err(|e| ExecError::Message(e.to_string()))?;
    let stmt = stmts
        .into_iter()
        .next()
        .ok_or_else(|| ExecError::Message("empty view definition".into()))?;
    let Statement::Query(view_query) = stmt else {
        return Err(ExecError::Message(
            "view definition must be a SELECT query".into(),
        ));
    };
    execute_one(
        engine,
        session,
        &Plan::Statement(Statement::Query(view_query)),
        privileges,
    )
}

#[allow(clippy::too_many_arguments)]
fn finish_view_select<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    view_name: &str,
    result: QueryResult,
    outer: &sqlparser::ast::Select,
    order_by: Option<&OrderBy>,
    offset: Option<usize>,
    limit: Option<usize>,
) -> Result<QueryResult, ExecError> {
    let QueryResult::Rows { columns, mut rows } = result else {
        return Ok(result);
    };
    if let Some(meta) = view_base_table_meta(session, view_name) {
        if let Some(selection) = outer.selection.as_ref() {
            reject_invalid_date_comparisons(selection, &meta)?;
        }
        if let Some(having) = outer.having.as_ref() {
            reject_invalid_date_comparisons(having, &meta)?;
        }
    }
    if let Some(filter) = parse_where_with_subqueries(outer.selection.as_ref())? {
        rows = filter_inline_rows(engine, session, rows, &columns, &filter, &[], None)?;
    }
    if let Some(having) = outer.having.as_ref() {
        if let Some(filter) = parse_where_filter(Some(having))? {
            rows = filter_inline_rows(engine, session, rows, &columns, &filter, &[], None)?;
        }
    }
    let source_order = try_resolve_order_by(order_by, &columns, &[])?;
    if let Some(keys) = &source_order {
        rows = apply_order_by(rows, keys);
    }
    let wildcard = columns.clone();
    let (out_columns, rows) =
        eval_or_project_select(engine, session, outer, columns, &wildcard, rows)?;
    let rows = apply_select_distinct(outer, rows)?;
    let rows = finish_row_set(
        session,
        rows,
        &out_columns,
        if source_order.is_some() {
            None
        } else {
            order_by
        },
        offset,
        limit,
        &[],
    )?;
    Ok(QueryResult::Rows {
        columns: out_columns,
        rows,
    })
}

fn apply_pagination(rows: Vec<Row>, offset: Option<usize>, limit: Option<usize>) -> Vec<Row> {
    let rows = match offset {
        Some(n) => rows.into_iter().skip(n).collect(),
        None => rows,
    };
    apply_limit(rows, limit)
}

fn apply_limit(rows: Vec<Row>, limit: Option<usize>) -> Vec<Row> {
    match limit {
        Some(n) => rows.into_iter().take(n).collect(),
        None => rows,
    }
}

fn finalize_select_rows(
    out_columns: Vec<String>,
    proj_indices: Option<Vec<usize>>,
    table_columns: Vec<String>,
    rows: Vec<Row>,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    let columns = if out_columns.is_empty() && table_columns.is_empty() {
        if rows.is_empty() {
            vec![]
        } else {
            (0..rows[0].len())
                .map(|i| format!("col{}", i + 1))
                .collect()
        }
    } else if out_columns.is_empty() {
        table_columns
    } else {
        out_columns
    };
    let rows = match proj_indices {
        Some(indices) => project_rows(rows, &indices),
        None => rows,
    };
    Ok((columns, rows))
}

/// Convenience constructor with in-memory heap engine.
pub fn heap_executor() -> Executor<HeapEngine> {
    Executor::new(HeapEngine::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusql_planner::plan;
    use rusql_sql::parse;

    #[test]
    fn qualified_star_and_mysql_string_functions() {
        let mut session = Session::new(1, "root");
        session.database = "rusql".into();
        let mut exec = heap_executor();
        exec_ok(
            &mut exec,
            &mut session,
            "CREATE TABLE star_t (a CHAR(4), b CHAR(4), n INT)",
        );
        let plans = plan(
            &session,
            parse("INSERT INTO star_t VALUES ('ab', 'cd', 7)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let rows = exec_rows(&mut exec, &mut session, "SELECT star_t.* FROM star_t");
        assert_eq!(
            rows,
            vec![vec!["ab".to_string(), "cd".to_string(), "7".to_string()]]
        );
        assert_eq!(
            exec_rows(&mut exec, &mut session, "SELECT a, star_t.* FROM star_t"),
            vec![vec![
                "ab".to_string(),
                "ab".to_string(),
                "cd".to_string(),
                "7".to_string()
            ]]
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT HEX(UNHEX('6162'))"),
            "6162"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT CHARSET(a) FROM star_t"),
            "utf8mb4"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT COLLATION(n) FROM star_t"),
            "binary"
        );
        let plans = plan(&session, parse("SELECT nosuch.* FROM star_t").unwrap());
        let err = exec.execute(&mut session, &plans, None).unwrap_err();
        assert!(
            matches!(err, ExecError::Mysql { code: 1051, .. }),
            "unknown qualified star must be errno 1051, got {err:?}"
        );
        let nested = exec_rows(
            &mut exec,
            &mut session,
            "SELECT (SELECT a FROM star_t LIMIT 1)",
        );
        assert_eq!(nested, vec![vec!["ab".to_string()]]);
        assert_eq!(
            exec_scalar(
                &mut exec,
                &mut session,
                "SELECT 'honeysuckle' LIKE 'honeysuckl_'"
            ),
            "1"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT 'honeysuckle' LIKE 'h%le'"),
            "1"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT UNHEX('')"),
            rusql_core::DISPLAY_EMPTY
        );
    }

    #[test]
    fn comma_join_and_table_auto_increment_match_mysql8() {
        let mut session = Session::new(1, "root");
        session.database = "rusql".into();
        let mut exec = heap_executor();
        exec_ok(
            &mut exec,
            &mut session,
            "CREATE TABLE comma_t1 (Period INT, n INT)",
        );
        exec_ok(
            &mut exec,
            &mut session,
            "CREATE TABLE comma_t2 (fld3 CHAR(8), companynr INT)",
        );
        let plans = plan(
            &session,
            parse("INSERT INTO comma_t1 VALUES (9410, 1)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let plans = plan(
            &session,
            parse("INSERT INTO comma_t2 VALUES ('Omaha', 37), ('Rome', 37)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let rows = exec_rows(
            &mut exec,
            &mut session,
            "SELECT DISTINCT comma_t2.fld3, period FROM comma_t2, comma_t1 WHERE companynr=37 AND fld3 LIKE 'O%'",
        );
        assert_eq!(rows, vec![vec!["Omaha".to_string(), "9410".to_string()]]);
        exec_ok(
            &mut exec,
            &mut session,
            "CREATE TABLE comma_ai (id BIGINT AUTO_INCREMENT PRIMARY KEY, a INT) AUTO_INCREMENT=9999999999",
        );
        let plans = plan(
            &session,
            parse("INSERT INTO comma_ai VALUES (NULL, 1)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT id FROM comma_ai"),
            "9999999999"
        );
        exec_ok(
            &mut exec,
            &mut session,
            "CREATE TABLE comma_dec (quantity DECIMAL(2) UNSIGNED)",
        );
        let plans = plan(
            &session,
            parse("CREATE TABLE comma_dbl (price DOUBLE(11,0))").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
    }

    #[test]
    fn select_nesting_matches_mysql8_limit() {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                fn nested_select(wrappers: usize) -> String {
                    let mut sql = String::from("1");
                    for _ in 0..wrappers {
                        sql = format!("(SELECT {sql})");
                    }
                    format!("SELECT {sql}")
                }
                let mut session = Session::new(1, "root");
                let mut exec = heap_executor();
                let accepted = nested_select(63);
                let rows = exec_rows(&mut exec, &mut session, &accepted);
                assert_eq!(rows, vec![vec!["1".to_string()]]);
                let rejected = nested_select(64);
                let plans = plan(&session, parse(&rejected).unwrap());
                let err = exec.execute(&mut session, &plans, None).unwrap_err();
                assert!(
                    matches!(err, ExecError::Mysql { code: 1473, .. }),
                    "64 nested SELECT wrappers must be errno 1473, got {err:?}"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn describe_primary_key_and_not_null() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let create =
            parse("CREATE TABLE pk_t (id INT PRIMARY KEY, label VARCHAR(16) NOT NULL)").unwrap();
        let plans = plan(&session, create);
        exec.execute(&mut session, &plans, None).unwrap();

        let describe = parse("DESCRIBE pk_t").unwrap();
        let plans = plan(&session, describe);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0][2], "NO");
                assert_eq!(rows[0][3], "PRI");
                assert_eq!(rows[1][2], "NO");
                assert_eq!(rows[1][3], rusql_core::DISPLAY_EMPTY);
            }
            _ => panic!("expected rows"),
        }

        let show = parse("SHOW CREATE TABLE pk_t").unwrap();
        let plans = plan(&session, show);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert!(rows[0][1].contains("PRIMARY KEY"));
                assert!(rows[0][1].contains("NOT NULL"));
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn checklist_constraints_aggregates_order_and_views() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let exec_sql = |exec: &mut Executor<HeapEngine>, session: &mut Session, sql: &str| {
            let plans = plan(session, parse(sql).unwrap());
            exec.execute(session, &plans, None)
        };
        exec_sql(
            &mut exec,
            &mut session,
            "CREATE TABLE products (id INT PRIMARY KEY, name VARCHAR(64) NOT NULL, price DECIMAL(10,2) NOT NULL, category VARCHAR(32) NOT NULL DEFAULT 'misc')",
        )
        .unwrap();
        exec_sql(
            &mut exec,
            &mut session,
            "INSERT INTO products (id, name, price) VALUES (1, 'apple', 1.50)",
        )
        .unwrap();
        match exec_sql(
            &mut exec,
            &mut session,
            "INSERT INTO products (id, name, price) VALUES (5, NULL, 1.00)",
        ) {
            Err(ExecError::Mysql { code: 1048, .. }) => {}
            other => panic!("expected errno 1048, got {other:?}"),
        }
        exec_sql(
            &mut exec,
            &mut session,
            "CREATE TABLE IF NOT EXISTS products (id INT PRIMARY KEY, name VARCHAR(64) NOT NULL)",
        )
        .unwrap();
        exec_sql(
            &mut exec,
            &mut session,
            "CREATE TABLE codes (id INT PRIMARY KEY, code VARCHAR(8) UNIQUE)",
        )
        .unwrap();
        exec_sql(&mut exec, &mut session, "INSERT INTO codes VALUES (1, 'A')").unwrap();
        match exec_sql(&mut exec, &mut session, "INSERT INTO codes VALUES (2, 'A')") {
            Err(ExecError::Mysql { code: 1062, .. }) => {}
            other => panic!("expected errno 1062, got {other:?}"),
        }
        exec_sql(
            &mut exec,
            &mut session,
            "CREATE TABLE empty_t (id INT PRIMARY KEY)",
        )
        .unwrap();
        match exec_sql(&mut exec, &mut session, "SELECT COUNT(*) AS n FROM empty_t")
            .unwrap()
            .remove(0)
        {
            QueryResult::Rows { rows, .. } => assert_eq!(rows, vec![vec!["0".to_string()]]),
            other => panic!("expected a zero count, got {other:?}"),
        }
        match exec_sql(
            &mut exec,
            &mut session,
            "SELECT name FROM products ORDER BY price",
        )
        .unwrap()
        .remove(0)
        {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, vec!["name".to_string()]);
                assert_eq!(rows, vec![vec!["apple".to_string()]]);
            }
            other => panic!("expected ordered name, got {other:?}"),
        }
        match exec_sql(
            &mut exec,
            &mut session,
            "SELECT name, price * 2 AS doubled FROM products WHERE id = 1",
        )
        .unwrap()
        .remove(0)
        {
            QueryResult::Rows { rows, .. } => assert_eq!(rows[0][1], "3.00"),
            other => panic!("expected decimal product, got {other:?}"),
        }
        exec_sql(
            &mut exec,
            &mut session,
            "INSERT INTO products (id, name, price, category) VALUES (2, 'pear', 3.25, 'fruit')",
        )
        .unwrap();
        exec_sql(
            &mut exec,
            &mut session,
            "CREATE VIEW fruit AS SELECT id, name FROM products WHERE category = 'fruit'",
        )
        .unwrap();
        match exec_sql(&mut exec, &mut session, "SELECT name FROM fruit")
            .unwrap()
            .remove(0)
        {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, vec!["name".to_string()]);
                assert_eq!(rows, vec![vec!["pear".to_string()]]);
            }
            other => panic!("expected view projection, got {other:?}"),
        }
        exec_sql(&mut exec, &mut session, "DROP VIEW fruit").unwrap();
        exec_sql(
            &mut exec,
            &mut session,
            "ALTER TABLE products ADD COLUMN active TINYINT NOT NULL DEFAULT 1",
        )
        .unwrap();
        match exec_sql(
            &mut exec,
            &mut session,
            "SELECT active FROM products WHERE id = 1",
        )
        .unwrap()
        .remove(0)
        {
            QueryResult::Rows { rows, .. } => assert_eq!(rows, vec![vec!["1".to_string()]]),
            other => panic!("expected default backfill, got {other:?}"),
        }
        match exec_sql(
            &mut exec,
            &mut session,
            "SELECT TABLE_NAME FROM information_schema.TABLES WHERE TABLE_SCHEMA = 'rusql' AND TABLE_NAME = 'products'",
        )
        .unwrap()
        .remove(0)
        {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, vec!["TABLE_NAME".to_string()]);
                assert_eq!(rows, vec![vec!["products".to_string()]]);
            }
            other => panic!("expected projected tables, got {other:?}"),
        }
        match exec_sql(
            &mut exec,
            &mut session,
            "SELECT SUM(price) AS total, MIN(price) AS lo, MAX(price) AS hi FROM products",
        )
        .unwrap()
        .remove(0)
        {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    vec![vec![
                        "4.75".to_string(),
                        "1.50".to_string(),
                        "3.25".to_string()
                    ]]
                );
            }
            other => panic!("expected decimal aggregates, got {other:?}"),
        }
        match exec_sql(
            &mut exec,
            &mut session,
            "SELECT category FROM products GROUP BY category HAVING COUNT(*) >= 1",
        )
        .unwrap()
        .remove(0)
        {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, vec!["category".to_string()]);
                assert!(!rows.is_empty());
            }
            other => panic!("expected having count, got {other:?}"),
        }
        exec_sql(
            &mut exec,
            &mut session,
            "CREATE TABLE docs (id INT PRIMARY KEY, payload JSON)",
        )
        .unwrap();
        exec_sql(
            &mut exec,
            &mut session,
            "INSERT INTO docs (id, payload) VALUES (1, '{\"a\":1}')",
        )
        .unwrap();
        match exec_sql(&mut exec, &mut session, "SELECT payload FROM docs")
            .unwrap()
            .remove(0)
        {
            QueryResult::Rows { rows, .. } => assert_eq!(rows[0][0], "{\"a\": 1}"),
            other => panic!("expected spaced json, got {other:?}"),
        }
        match exec_sql(&mut exec, &mut session, "SHOW INDEX FROM products")
            .unwrap()
            .remove(0)
        {
            QueryResult::Rows { rows, .. } => assert!(!rows.is_empty()),
            other => panic!("expected show index, got {other:?}"),
        }
        exec_sql(&mut exec, &mut session, "CREATE DATABASE shop").unwrap();
        exec_sql(&mut exec, &mut session, "USE shop").unwrap();
        exec_sql(&mut exec, &mut session, "CREATE TABLE t (id INT)").unwrap();
        exec_sql(&mut exec, &mut session, "DROP DATABASE shop").unwrap();
        assert!(exec_sql(&mut exec, &mut session, "USE shop").is_err());
    }

    #[test]
    fn create_insert_and_select() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let create = parse("CREATE TABLE t (id INT)").unwrap();
        let plans = plan(&session, create);
        exec.execute(&mut session, &plans, None).unwrap();

        let insert = parse("INSERT INTO t VALUES (1)").unwrap();
        let plans = plan(&session, insert);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        assert_eq!(results[0], QueryResult::Ok { rows_affected: 1 });

        let select = parse("SELECT * FROM t").unwrap();
        let plans = plan(&session, select);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["id".to_string()]);
                assert_eq!(rows.len(), 1);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn truncate_table_removes_all_rows() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t (id INT)",
            "INSERT INTO t VALUES (1)",
            "INSERT INTO t VALUES (2)",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let plans = plan(&session, parse("TRUNCATE TABLE t").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        assert_eq!(results[0], QueryResult::Ok { rows_affected: 0 });

        let plans = plan(&session, parse("SELECT * FROM t").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => assert!(rows.is_empty()),
            other => panic!("expected empty rows, got {other:?}"),
        }
    }

    #[test]
    fn truncate_without_table_keyword() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in ["CREATE TABLE t (id INT)", "INSERT INTO t VALUES (1)"] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let plans = plan(&session, parse("TRUNCATE t").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        assert_eq!(results[0], QueryResult::Ok { rows_affected: 0 });

        let plans = plan(&session, parse("SELECT * FROM t").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => assert!(rows.is_empty()),
            other => panic!("expected empty rows, got {other:?}"),
        }
    }

    #[test]
    fn truncate_resets_auto_increment() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t (id INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(16))",
            "INSERT INTO t (name) VALUES ('a')",
            "INSERT INTO t (name) VALUES ('b')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let plans = plan(&session, parse("TRUNCATE TABLE t").unwrap());
        exec.execute(&mut session, &plans, None).unwrap();

        let plans = plan(
            &session,
            parse("INSERT INTO t (name) VALUES ('c')").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        assert_eq!(session.last_insert_id, 1);

        let plans = plan(&session, parse("SELECT id FROM t").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            other => panic!("expected id 1 after truncate, got {other:?}"),
        }

        let plans = plan(&session, parse("SELECT LAST_INSERT_ID()").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            other => panic!("expected LAST_INSERT_ID 1, got {other:?}"),
        }
    }

    #[test]
    fn truncate_unknown_table_is_1146() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(&session, parse("TRUNCATE TABLE no_such").unwrap());
        let err = exec.execute(&mut session, &plans, None).unwrap_err();
        assert!(
            matches!(err, ExecError::Storage(_)),
            "unknown table must be Storage/1146, got {err:?}"
        );
        let msg = err.to_string();
        assert!(
            msg.contains("doesn't exist") || msg.contains("不存在"),
            "{msg}"
        );
    }

    #[test]
    fn truncate_rejects_information_schema_and_virtual() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "TRUNCATE TABLE information_schema.tables",
            "TRUNCATE TABLE __rusql_show_index",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            let err = exec.execute(&mut session, &plans, None).unwrap_err();
            assert!(
                matches!(err, ExecError::Storage(_)),
                "{sql} should reject virtual/info_schema, got {err:?}"
            );
        }
    }

    #[test]
    fn truncate_rejects_views() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t (id INT)",
            "CREATE VIEW v AS SELECT id FROM t",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let plans = plan(&session, parse("TRUNCATE TABLE v").unwrap());
        let err = exec.execute(&mut session, &plans, None).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("not BASE TABLE") || msg.contains("不是基表"),
            "{msg}"
        );
    }

    #[test]
    fn truncate_does_not_fire_after_delete_triggers() {
        use rusql_core::ProgramStore;
        use rusql_sql::try_parse_stored_program;

        let mut engine = HeapEngine::new();
        let mut session = Session::new(1, "root");
        let mut store = ProgramStore::default();
        for sql in [
            "CREATE TABLE src (id INT, name VARCHAR(16))",
            "CREATE TABLE audit (id INT, action VARCHAR(16))",
            "INSERT INTO src VALUES (1, 'a')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            execute(&mut engine, &mut session, &plans, None).unwrap();
        }
        let create = try_parse_stored_program(
            "CREATE TRIGGER tr AFTER DELETE ON src FOR EACH ROW INSERT INTO audit VALUES (OLD.id, 'deleted')",
        )
        .unwrap();
        execute_stored_program(&mut engine, &mut session, &mut store, create, None).unwrap();

        let plans = plan(&session, parse("TRUNCATE TABLE src").unwrap());
        execute(&mut engine, &mut session, &plans, None).unwrap();
        assert!(
            engine.scan("src").unwrap().is_empty(),
            "truncate must empty src"
        );
        assert!(
            engine.scan("audit").unwrap().is_empty(),
            "TRUNCATE must not fire AFTER DELETE triggers"
        );
    }

    #[test]
    fn delete_still_works_alongside_truncate() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE keep_t (id INT)",
            "CREATE TABLE del_t (id INT)",
            "INSERT INTO keep_t VALUES (1)",
            "INSERT INTO del_t VALUES (1)",
            "INSERT INTO del_t VALUES (2)",
            "TRUNCATE TABLE keep_t",
            "DELETE FROM del_t WHERE id = 1",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let plans = plan(&session, parse("SELECT id FROM keep_t").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => assert!(rows.is_empty()),
            other => panic!("expected keep_t empty, got {other:?}"),
        }

        let plans = plan(&session, parse("SELECT id FROM del_t").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["2".to_string()]]);
            }
            other => panic!("expected remaining DELETE row, got {other:?}"),
        }
    }

    #[test]
    fn select_distinct_dedupes_projected_rows() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE d (id INT, tag VARCHAR(8))",
            "INSERT INTO d VALUES (1, 'a')",
            "INSERT INTO d VALUES (2, 'a')",
            "INSERT INTO d VALUES (3, 'b')",
            "INSERT INTO d VALUES (4, 'a')",
        ] {
            let stmts = parse(sql).unwrap();
            let plans = plan(&session, stmts);
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let select = parse("SELECT DISTINCT tag FROM d ORDER BY tag").unwrap();
        let plans = plan(&session, select);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["tag".to_string()]);
                assert_eq!(rows, &vec![vec!["a".to_string()], vec!["b".to_string()]]);
            }
            _ => panic!("expected rows"),
        }

        let multi = parse("SELECT DISTINCT tag, id FROM d WHERE tag = 'a' ORDER BY id").unwrap();
        let plans = plan(&session, multi);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows.len(), 3);
            }
            _ => panic!("expected rows"),
        }

        let limited = parse("SELECT DISTINCT tag FROM d ORDER BY tag LIMIT 1").unwrap();
        let plans = plan(&session, limited);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["a".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn create_table_like_copies_pk_empty() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t1 (id INT PRIMARY KEY, n INT DEFAULT 5)",
            "INSERT INTO t1 (id, n) VALUES (1, 10)",
            "CREATE TABLE t2 LIKE t1",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let t2 = session.catalog.get_table("t2").expect("t2");
        assert_eq!(t2.columns.len(), 2);
        assert!(t2.columns[0].primary_key);
        let empty = plan(&session, parse("SELECT id FROM t2").unwrap());
        match &exec.execute(&mut session, &empty, None).unwrap()[0] {
            QueryResult::Rows { rows, .. } => assert!(rows.is_empty()),
            other => panic!("expected empty t2, got {other:?}"),
        }
        let plans = plan(
            &session,
            parse("INSERT INTO t2 (id, n) VALUES (2, 3)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let rows = plan(&session, parse("SELECT id, n FROM t2").unwrap());
        match &exec.execute(&mut session, &rows, None).unwrap()[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["2".to_string(), "3".to_string()]])
            }
            other => panic!("expected rows, got {other:?}"),
        }
    }

    #[test]
    fn create_table_like_unknown_source_is_1146() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(&session, parse("CREATE TABLE t2 LIKE no_such").unwrap());
        assert!(matches!(
            exec.execute(&mut session, &plans, None).unwrap_err(),
            ExecError::Storage(_)
        ));
    }

    #[test]
    fn create_table_as_select_columns_and_rows() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t1 (id INT PRIMARY KEY, n INT)",
            "INSERT INTO t1 VALUES (1, 10), (2, 20)",
            "CREATE TABLE t3 AS SELECT id, n FROM t1 WHERE n >= 10",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let t3 = session.catalog.get_table("t3").expect("t3");
        assert_eq!(t3.columns.len(), 2);
        assert_eq!(t3.columns[0].name, "id");
        assert_eq!(t3.columns[0].data_type, "INT");
        let select = plan(&session, parse("SELECT id, n FROM t3 ORDER BY id").unwrap());
        match &exec.execute(&mut session, &select, None).unwrap()[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    &vec![
                        vec!["1".to_string(), "10".to_string()],
                        vec!["2".to_string(), "20".to_string()],
                    ]
                );
            }
            other => panic!("expected rows, got {other:?}"),
        }
    }

    #[test]
    fn create_table_if_not_exists_like_skips_when_exists() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t1 (id INT PRIMARY KEY, label VARCHAR(8))",
            "CREATE TABLE t2 (id INT PRIMARY KEY)",
            "CREATE TABLE IF NOT EXISTS t2 LIKE t1",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let t2 = session.catalog.get_table("t2").expect("t2");
        assert_eq!(t2.columns.len(), 1);
        assert!(!t2.columns[0].primary_key || t2.columns[0].name == "id");
    }

    #[test]
    fn insert_select_copies_rows_with_where_and_exprs() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE src (id INT PRIMARY KEY, name VARCHAR(16), n INT)",
            "CREATE TABLE dst (id INT PRIMARY KEY, name VARCHAR(16), n INT)",
            "INSERT INTO src VALUES (1, 'a', 10)",
            "INSERT INTO src VALUES (2, 'b', 20)",
            "INSERT INTO src VALUES (3, 'c', 30)",
            "INSERT INTO dst (id, name, n) SELECT id, name, n + 1 FROM src WHERE id >= 2",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let select = parse("SELECT id, name, n FROM dst ORDER BY id").unwrap();
        let plans = plan(&session, select);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    &vec![
                        vec!["2".to_string(), "b".to_string(), "21".to_string()],
                        vec!["3".to_string(), "c".to_string(), "31".to_string()],
                    ]
                );
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn insert_select_column_count_mismatch_errors() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE src (id INT PRIMARY KEY, name VARCHAR(16))",
            "CREATE TABLE dst (id INT PRIMARY KEY, name VARCHAR(16))",
            "INSERT INTO src VALUES (1, 'a')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let bad = plan(
            &session,
            parse("INSERT INTO dst (id, name) SELECT id FROM src").unwrap(),
        );
        let err = exec.execute(&mut session, &bad, None).unwrap_err();
        assert!(err.to_string().contains("Column count") || err.to_string().contains("列数"));
    }

    #[test]
    fn duplicate_primary_key_without_odku_is_1062() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t (id INT PRIMARY KEY, name VARCHAR(16))",
            "INSERT INTO t VALUES (1, 'a')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let dup = plan(&session, parse("INSERT INTO t VALUES (1, 'b')").unwrap());
        assert!(matches!(
            exec.execute(&mut session, &dup, None).unwrap_err(),
            ExecError::Mysql { code: 1062, .. }
        ));
    }

    #[test]
    fn generated_column_virtual_select_and_show_create() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE gc_t (id INT PRIMARY KEY, n INT, g INT AS (n + 1) VIRTUAL)",
            "INSERT INTO gc_t (id, n) VALUES (1, 4), (2, 10)",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let select = plan(
            &session,
            parse("SELECT id, n, g FROM gc_t ORDER BY id").unwrap(),
        );
        match &exec.execute(&mut session, &select, None).unwrap()[0] {
            QueryResult::Rows { rows, .. } => {
                let expected = vec![
                    vec!["1".to_string(), "4".to_string(), "5".to_string()],
                    vec!["2".to_string(), "10".to_string(), "11".to_string()],
                ];
                assert_eq!(rows, &expected);
            }
            _ => panic!("expected rows"),
        }
        let show = plan(&session, parse("SHOW CREATE TABLE gc_t").unwrap());
        match &exec.execute(&mut session, &show, None).unwrap()[0] {
            QueryResult::Rows { rows, .. } => {
                let ddl = &rows[0][1];
                assert!(ddl.contains("AS (n + 1) VIRTUAL") || ddl.contains("AS (n+1) VIRTUAL"));
            }
            _ => panic!("expected show create"),
        }
    }

    #[test]
    fn generated_column_insert_update_rejected_with_3105() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE gc_w (id INT PRIMARY KEY, n INT, g INT AS (n + 1) VIRTUAL)",
            "INSERT INTO gc_w (id, n) VALUES (1, 1)",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let bad_insert = plan(
            &session,
            parse("INSERT INTO gc_w (id, n, g) VALUES (2, 2, 99)").unwrap(),
        );
        assert!(matches!(
            exec.execute(&mut session, &bad_insert, None).unwrap_err(),
            ExecError::Mysql { code: 3105, .. }
        ));
        let bad_update = plan(
            &session,
            parse("UPDATE gc_w SET g = 9 WHERE id = 1").unwrap(),
        );
        assert!(matches!(
            exec.execute(&mut session, &bad_update, None).unwrap_err(),
            ExecError::Mysql { code: 3105, .. }
        ));
    }

    #[test]
    fn generated_column_stored_keyword_errors() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("CREATE TABLE bad (id INT PRIMARY KEY, g INT AS (id + 1) STORED)").unwrap(),
        );
        let err = exec.execute(&mut session, &plans, None).unwrap_err();
        assert!(err.to_string().contains("STORED"));
    }

    #[test]
    fn insert_double_quoted_string_and_default() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        exec_sql(
            &mut exec,
            &mut session,
            "CREATE TABLE t (id INT PRIMARY KEY, name CHAR(8))",
        );
        exec_sql(&mut exec, &mut session, "INSERT INTO t VALUES (1, \"ab\")");
        exec_sql(
            &mut exec,
            &mut session,
            "CREATE TABLE d (id INT NOT NULL AUTO_INCREMENT PRIMARY KEY, name CHAR(8) DEFAULT 'z')",
        );
        exec_sql(
            &mut exec,
            &mut session,
            "INSERT INTO d VALUES (default, default)",
        );
        let select = plan(&session, parse("SELECT name FROM t").unwrap());
        let results = exec.execute(&mut session, &select, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => assert_eq!(rows[0][0], "ab"),
            other => panic!("expected rows, got {other:?}"),
        }
    }

    #[test]
    fn insert_set_matches_column_list_insert() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("CREATE TABLE t (id INT PRIMARY KEY, n INT)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let set = plan(&session, parse("INSERT INTO t SET id=1, n=2").unwrap());
        exec.execute(&mut session, &set, None).unwrap();
        let select = parse("SELECT id, n FROM t").unwrap();
        let plans = plan(&session, select);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string(), "2".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn insert_set_duplicate_pk_is_1062() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t (id INT PRIMARY KEY, n INT)",
            "INSERT INTO t SET id=1, n=2",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let dup = plan(&session, parse("INSERT INTO t SET id=1, n=9").unwrap());
        assert!(matches!(
            exec.execute(&mut session, &dup, None).unwrap_err(),
            ExecError::Mysql { code: 1062, .. }
        ));
    }

    #[test]
    fn insert_set_unknown_column_errors() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("CREATE TABLE t (id INT PRIMARY KEY, n INT)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let bad = plan(&session, parse("INSERT INTO t SET id=1, nope=2").unwrap());
        let err = exec.execute(&mut session, &bad, None).unwrap_err();
        assert!(
            err.to_string().contains("Unknown column")
                || err.to_string().contains("unknown column")
        );
    }

    #[test]
    fn insert_set_ignore_skips_duplicate_pk() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t (id INT PRIMARY KEY, n INT)",
            "INSERT INTO t SET id=1, n=2",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let ignore = plan(
            &session,
            parse("INSERT IGNORE INTO t SET id=1, n=99").unwrap(),
        );
        let results = exec.execute(&mut session, &ignore, None).unwrap();
        assert_eq!(results[0], QueryResult::Ok { rows_affected: 0 });
        let select = parse("SELECT id, n FROM t").unwrap();
        let plans = plan(&session, select);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string(), "2".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn on_duplicate_key_update_values_and_increment() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t (id INT PRIMARY KEY, name VARCHAR(16), cnt INT)",
            "INSERT INTO t VALUES (1, 'a', 1)",
            "INSERT INTO t VALUES (1, 'b', 9) ON DUPLICATE KEY UPDATE name = VALUES(name), cnt = cnt + 1",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let select = parse("SELECT id, name, cnt FROM t").unwrap();
        let plans = plan(&session, select);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    &vec![vec!["1".to_string(), "b".to_string(), "2".to_string()]]
                );
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn insert_select_on_duplicate_key_update() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE src (id INT PRIMARY KEY, name VARCHAR(16))",
            "CREATE TABLE dst (id INT PRIMARY KEY, name VARCHAR(16))",
            "INSERT INTO src VALUES (1, 'new')",
            "INSERT INTO dst VALUES (1, 'old')",
            "INSERT INTO dst (id, name) SELECT id, name FROM src ON DUPLICATE KEY UPDATE name = VALUES(name)",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let select = parse("SELECT id, name FROM dst").unwrap();
        let plans = plan(&session, select);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string(), "new".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn from_less_select_returns_each_literal() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(&session, parse("SELECT 1, 2").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["1".to_string(), "2".to_string()]);
                assert_eq!(rows, &vec![vec!["1".to_string(), "2".to_string()]]);
            }
            other => panic!("expected literal row, got {other:?}"),
        }
        let plans = plan(&session, parse("SELECT -2147483648").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["-2147483648".to_string()]]);
            }
            other => panic!("expected unary minus, got {other:?}"),
        }
    }

    #[test]
    fn insert_ignore_existing_pk_skips_and_leaves_row() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t (id INT PRIMARY KEY, v INT)",
            "INSERT INTO t VALUES (1, 10)",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let ignore = plan(
            &session,
            parse("INSERT IGNORE INTO t VALUES (1, 99)").unwrap(),
        );
        let results = exec.execute(&mut session, &ignore, None).unwrap();
        assert_eq!(results[0], QueryResult::Ok { rows_affected: 0 });
        let select = parse("SELECT id, v FROM t").unwrap();
        let plans = plan(&session, select);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string(), "10".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn insert_ignore_new_pk_inserts() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("CREATE TABLE t (id INT PRIMARY KEY, v INT)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let ignore = plan(
            &session,
            parse("INSERT IGNORE INTO t VALUES (1, 10)").unwrap(),
        );
        let results = exec.execute(&mut session, &ignore, None).unwrap();
        assert_eq!(results[0], QueryResult::Ok { rows_affected: 1 });
        let select = parse("SELECT id, v FROM t").unwrap();
        let plans = plan(&session, select);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string(), "10".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn insert_ignore_multi_row_skips_pk_conflicts() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t (id INT PRIMARY KEY, v INT)",
            "INSERT INTO t VALUES (1, 10)",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let ignore = plan(
            &session,
            parse("INSERT IGNORE INTO t VALUES (1, 99), (2, 20)").unwrap(),
        );
        let results = exec.execute(&mut session, &ignore, None).unwrap();
        assert_eq!(results[0], QueryResult::Ok { rows_affected: 1 });
        let select = parse("SELECT id, v FROM t ORDER BY id").unwrap();
        let plans = plan(&session, select);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    &vec![
                        vec!["1".to_string(), "10".to_string()],
                        vec!["2".to_string(), "20".to_string()],
                    ]
                );
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn insert_ignore_unknown_column_still_errors() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("CREATE TABLE t (id INT PRIMARY KEY, v INT)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let ignore = plan(
            &session,
            parse("INSERT IGNORE INTO t (id, nope) VALUES (1, 99)").unwrap(),
        );
        let err = exec.execute(&mut session, &ignore, None).unwrap_err();
        assert!(
            err.to_string().contains("Unknown column")
                || err.to_string().contains("unknown column")
        );
    }

    #[test]
    fn replace_into_inserts_when_pk_is_new() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("CREATE TABLE t (id INT PRIMARY KEY, v INT)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let replace = plan(&session, parse("REPLACE INTO t VALUES (1, 10)").unwrap());
        let results = exec.execute(&mut session, &replace, None).unwrap();
        assert_eq!(results[0], QueryResult::Ok { rows_affected: 1 });
        let select = parse("SELECT id, v FROM t").unwrap();
        let plans = plan(&session, select);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string(), "10".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn replace_into_existing_pk_replaces_row() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t (id INT PRIMARY KEY, v INT)",
            "REPLACE INTO t VALUES (1, 10)",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let replace = plan(&session, parse("REPLACE INTO t VALUES (1, 20)").unwrap());
        let results = exec.execute(&mut session, &replace, None).unwrap();
        assert_eq!(results[0], QueryResult::Ok { rows_affected: 2 });
        let select = parse("SELECT id, v FROM t").unwrap();
        let plans = plan(&session, select);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string(), "20".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn with_cte_selects_and_chaining() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t (id INT PRIMARY KEY, name VARCHAR(16))",
            "INSERT INTO t VALUES (1, 'a')",
            "INSERT INTO t VALUES (2, 'b')",
            "INSERT INTO t VALUES (3, 'c')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let select = parse(
            "WITH c AS (SELECT id, name FROM t WHERE id >= 2) SELECT id, name FROM c ORDER BY id",
        )
        .unwrap();
        let plans = plan(&session, select);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    &vec![
                        vec!["2".to_string(), "b".to_string()],
                        vec!["3".to_string(), "c".to_string()],
                    ]
                );
            }
            _ => panic!("expected rows"),
        }

        let chained = parse(
            "WITH a AS (SELECT id FROM t WHERE id = 1), b AS (SELECT id FROM a) SELECT id FROM b",
        )
        .unwrap();
        let plans = plan(&session, chained);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn with_recursive_counts_union_all() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let rec = plan(
            &session,
            parse(
                "WITH RECURSIVE cte AS (SELECT 1 AS n UNION ALL SELECT n + 1 FROM cte WHERE n < 3) SELECT n FROM cte",
            )
            .unwrap(),
        );
        let results = exec.execute(&mut session, &rec, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, columns } => {
                assert_eq!(columns, &vec!["n".to_string()]);
                assert_eq!(
                    rows,
                    &vec![
                        vec!["1".to_string()],
                        vec!["2".to_string()],
                        vec!["3".to_string()],
                    ],
                    "generation order is anchor then each recursive step"
                );
            }
            other => panic!("expected rows, got {other:?}"),
        }
    }

    #[test]
    fn with_recursive_without_self_ref_matches_nonrecursive() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t (id INT PRIMARY KEY)",
            "INSERT INTO t VALUES (7)",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let rec = plan(
            &session,
            parse("WITH RECURSIVE c AS (SELECT id FROM t) SELECT id FROM c").unwrap(),
        );
        let results = exec.execute(&mut session, &rec, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["7".to_string()]]);
            }
            other => panic!("expected rows, got {other:?}"),
        }
    }

    #[test]
    fn with_recursive_exceeds_cap_is_errno_3636() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let rec = plan(
            &session,
            parse(
                "WITH RECURSIVE cte AS (SELECT 1 AS n UNION ALL SELECT n + 1 FROM cte) SELECT n FROM cte",
            )
            .unwrap(),
        );
        match exec.execute(&mut session, &rec, None) {
            Err(ExecError::Mysql {
                code: 3636,
                message,
            }) => {
                assert!(
                    message.contains("1000")
                        || message.contains("cte_max_recursion_depth")
                        || message.contains("递归"),
                    "cap error should mention depth, got {message}"
                );
            }
            other => panic!("expected errno 3636, got {other:?}"),
        }
    }

    #[test]
    fn with_literal_cte_keeps_column_alias() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let select = plan(
            &session,
            parse("WITH c AS (SELECT 1 AS n) SELECT n FROM c").unwrap(),
        );
        let results = exec.execute(&mut session, &select, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, columns } => {
                assert_eq!(columns, &vec!["n".to_string()]);
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            other => panic!("expected rows, got {other:?}"),
        }
    }

    #[test]
    fn with_cte_insert_select() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE src (id INT PRIMARY KEY, name VARCHAR(16))",
            "CREATE TABLE dst (id INT PRIMARY KEY, name VARCHAR(16))",
            "INSERT INTO src VALUES (1, 'a')",
            "WITH c AS (SELECT id, name FROM src) INSERT INTO dst (id, name) SELECT id, name FROM c",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let select = parse("SELECT id, name FROM dst").unwrap();
        let plans = plan(&session, select);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string(), "a".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn window_row_number_rank_and_dense_rank() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t (id INT PRIMARY KEY, grp VARCHAR(8), score INT)",
            "INSERT INTO t VALUES (1, 'a', 10)",
            "INSERT INTO t VALUES (2, 'a', 10)",
            "INSERT INTO t VALUES (3, 'a', 20)",
            "INSERT INTO t VALUES (4, 'b', 5)",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let numbered =
            parse("SELECT id, ROW_NUMBER() OVER (ORDER BY id) AS n FROM t ORDER BY id").unwrap();
        let plans = plan(&session, numbered);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    &vec![
                        vec!["1".to_string(), "1".to_string()],
                        vec!["2".to_string(), "2".to_string()],
                        vec!["3".to_string(), "3".to_string()],
                        vec!["4".to_string(), "4".to_string()],
                    ]
                );
            }
            _ => panic!("expected rows"),
        }

        let ranked = parse(
            "SELECT grp, id, RANK() OVER (PARTITION BY grp ORDER BY score) AS r FROM t ORDER BY grp, id",
        )
        .unwrap();
        let plans = plan(&session, ranked);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    &vec![
                        vec!["a".to_string(), "1".to_string(), "1".to_string()],
                        vec!["a".to_string(), "2".to_string(), "1".to_string()],
                        vec!["a".to_string(), "3".to_string(), "3".to_string()],
                        vec!["b".to_string(), "4".to_string(), "1".to_string()],
                    ]
                );
            }
            _ => panic!("expected rows"),
        }

        let dense = parse(
            "SELECT grp, id, DENSE_RANK() OVER (PARTITION BY grp ORDER BY score) AS d FROM t ORDER BY grp, id",
        )
        .unwrap();
        let plans = plan(&session, dense);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    &vec![
                        vec!["a".to_string(), "1".to_string(), "1".to_string()],
                        vec!["a".to_string(), "2".to_string(), "1".to_string()],
                        vec!["a".to_string(), "3".to_string(), "2".to_string()],
                        vec!["b".to_string(), "4".to_string(), "1".to_string()],
                    ]
                );
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn window_applies_after_where() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t (id INT PRIMARY KEY)",
            "INSERT INTO t VALUES (1)",
            "INSERT INTO t VALUES (2)",
            "INSERT INTO t VALUES (3)",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let select = parse(
            "SELECT id, ROW_NUMBER() OVER (ORDER BY id) AS n FROM t WHERE id >= 2 ORDER BY id",
        )
        .unwrap();
        let plans = plan(&session, select);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    &vec![
                        vec!["2".to_string(), "1".to_string()],
                        vec!["3".to_string(), "2".to_string()],
                    ]
                );
            }
            _ => panic!("expected rows"),
        }

        let limited =
            parse("SELECT id, ROW_NUMBER() OVER (ORDER BY id) AS n FROM t ORDER BY id LIMIT 2")
                .unwrap();
        let plans = plan(&session, limited);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    &vec![
                        vec!["1".to_string(), "1".to_string()],
                        vec!["2".to_string(), "2".to_string()],
                    ]
                );
            }
            _ => panic!("expected rows"),
        }
    }

    fn window_frame_setup() -> (Session, Executor<HeapEngine>) {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t (id INT PRIMARY KEY, grp VARCHAR(8), score INT)",
            "INSERT INTO t VALUES (1, 'a', 10)",
            "INSERT INTO t VALUES (2, 'a', 10)",
            "INSERT INTO t VALUES (3, 'a', 20)",
            "INSERT INTO t VALUES (4, 'b', 5)",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        (session, exec)
    }

    fn window_frame_rows(
        session: &mut Session,
        exec: &mut Executor<HeapEngine>,
        sql: &str,
    ) -> Vec<Row> {
        let plans = plan(session, parse(sql).unwrap());
        match exec.execute(session, &plans, None).unwrap().remove(0) {
            QueryResult::Rows { rows, .. } => rows,
            other => panic!("expected rows, got {other:?}"),
        }
    }

    #[test]
    fn window_frame_rows_matches_unframed_ranks() {
        let (mut session, mut exec) = window_frame_setup();
        let unframed = window_frame_rows(
            &mut session,
            &mut exec,
            "SELECT id, ROW_NUMBER() OVER (ORDER BY id) AS n FROM t ORDER BY id",
        );
        let framed = window_frame_rows(
            &mut session,
            &mut exec,
            "SELECT id, ROW_NUMBER() OVER (ORDER BY id ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS n FROM t ORDER BY id",
        );
        assert_eq!(framed, unframed);
        assert_eq!(
            framed,
            vec![
                vec!["1".to_string(), "1".to_string()],
                vec!["2".to_string(), "2".to_string()],
                vec!["3".to_string(), "3".to_string()],
                vec!["4".to_string(), "4".to_string()],
            ]
        );

        let rank_unframed = window_frame_rows(
            &mut session,
            &mut exec,
            "SELECT grp, id, RANK() OVER (PARTITION BY grp ORDER BY score) AS r FROM t ORDER BY grp, id",
        );
        let rank_framed = window_frame_rows(
            &mut session,
            &mut exec,
            "SELECT grp, id, RANK() OVER (PARTITION BY grp ORDER BY score ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS r FROM t ORDER BY grp, id",
        );
        assert_eq!(rank_framed, rank_unframed);

        let dense_unframed = window_frame_rows(
            &mut session,
            &mut exec,
            "SELECT grp, id, DENSE_RANK() OVER (PARTITION BY grp ORDER BY score) AS d FROM t ORDER BY grp, id",
        );
        let dense_framed = window_frame_rows(
            &mut session,
            &mut exec,
            "SELECT grp, id, DENSE_RANK() OVER (PARTITION BY grp ORDER BY score ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS d FROM t ORDER BY grp, id",
        );
        assert_eq!(dense_framed, dense_unframed);
    }

    #[test]
    fn window_frame_rows_offset_bounds_match_unframed_ranks() {
        let (mut session, mut exec) = window_frame_setup();
        let unframed = window_frame_rows(
            &mut session,
            &mut exec,
            "SELECT id, ROW_NUMBER() OVER (ORDER BY id) AS n FROM t ORDER BY id",
        );
        for sql in [
            "SELECT id, ROW_NUMBER() OVER (ORDER BY id ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS n FROM t ORDER BY id",
            "SELECT id, ROW_NUMBER() OVER (ORDER BY id ROWS BETWEEN CURRENT ROW AND CURRENT ROW) AS n FROM t ORDER BY id",
            "SELECT id, ROW_NUMBER() OVER (ORDER BY id ROWS BETWEEN CURRENT ROW AND 1 FOLLOWING) AS n FROM t ORDER BY id",
            "SELECT id, ROW_NUMBER() OVER (ORDER BY id ROWS BETWEEN UNBOUNDED PRECEDING AND 1 FOLLOWING) AS n FROM t ORDER BY id",
            "SELECT id, ROW_NUMBER() OVER (ORDER BY id ROWS 1 PRECEDING) AS n FROM t ORDER BY id",
        ] {
            let framed = window_frame_rows(&mut session, &mut exec, sql);
            assert_eq!(framed, unframed, "ranking ignores ROWS bounds like MySQL: {sql}");
        }
    }

    #[test]
    fn window_frame_range_sum_and_groups_error() {
        let (mut session, mut exec) = window_frame_setup();
        let range_rows = window_frame_rows(
            &mut session,
            &mut exec,
            "SELECT id, SUM(id) OVER (ORDER BY id RANGE BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS s FROM t ORDER BY id",
        );
        assert_eq!(
            range_rows,
            vec![
                vec!["1".to_string(), "1".to_string()],
                vec!["2".to_string(), "3".to_string()],
                vec!["3".to_string(), "6".to_string()],
                vec!["4".to_string(), "10".to_string()],
            ]
        );
        let peer_rows = window_frame_rows(
            &mut session,
            &mut exec,
            "SELECT id, SUM(score) OVER (PARTITION BY grp ORDER BY score RANGE BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS s FROM t ORDER BY id",
        );
        assert_eq!(
            peer_rows,
            vec![
                vec!["1".to_string(), "20".to_string()],
                vec!["2".to_string(), "20".to_string()],
                vec!["3".to_string(), "40".to_string()],
                vec!["4".to_string(), "5".to_string()],
            ]
        );

        let groups_plans = plan(
            &session,
            parse(
                "SELECT ROW_NUMBER() OVER (ORDER BY id GROUPS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) FROM t",
            )
            .unwrap(),
        );
        let groups_err = exec.execute(&mut session, &groups_plans, None).unwrap_err();
        let groups_msg = groups_err.to_string();
        assert!(
            groups_msg.to_ascii_uppercase().contains("GROUPS") || groups_msg.contains("框架"),
            "GROUPS must stay unsupported, got {groups_msg}"
        );

        let named_rows = window_frame_rows(
            &mut session,
            &mut exec,
            "SELECT id, ROW_NUMBER() OVER w AS n FROM t WINDOW w AS (ORDER BY id) ORDER BY id",
        );
        assert_eq!(
            named_rows,
            vec![
                vec!["1".to_string(), "1".to_string()],
                vec!["2".to_string(), "2".to_string()],
                vec!["3".to_string(), "3".to_string()],
                vec!["4".to_string(), "4".to_string()],
            ]
        );
    }

    #[test]
    fn window_frame_illegal_bounds_error() {
        let (mut session, mut exec) = window_frame_setup();
        let plans = plan(
            &session,
            parse(
                "SELECT ROW_NUMBER() OVER (ORDER BY id ROWS BETWEEN CURRENT ROW AND UNBOUNDED PRECEDING) FROM t",
            )
            .unwrap(),
        );
        let err = exec.execute(&mut session, &plans, None).unwrap_err();
        match err {
            ExecError::Mysql { code, message } => {
                assert_eq!(code, 3585);
                assert!(
                    message.to_ascii_lowercase().contains("illegal") || message.contains("非法"),
                    "illegal frame message, got {message}"
                );
            }
            other => panic!("expected errno 3585, got {other:?}"),
        }
    }

    #[test]
    fn window_sum_over_running_sum() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("CREATE TABLE t (id INT PRIMARY KEY, score INT)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        for sql in [
            "INSERT INTO t VALUES (1, 10)",
            "INSERT INTO t VALUES (2, 20)",
        ] {
            let insert = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &insert, None).unwrap();
        }
        let sum_over = plan(
            &session,
            parse("SELECT SUM(score) OVER (ORDER BY id) FROM t").unwrap(),
        );
        let results = exec.execute(&mut session, &sum_over, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["10".to_string()], vec!["30".to_string()]]);
            }
            other => panic!("expected running SUM, got {other:?}"),
        }
    }

    #[test]
    fn create_index_and_where_lookup() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t (id INT, name VARCHAR(32))",
            "INSERT INTO t VALUES (1, 'a')",
            "INSERT INTO t VALUES (2, 'b')",
            "CREATE INDEX idx_id ON t (id)",
        ] {
            let stmts = parse(sql).unwrap();
            let plans = plan(&session, stmts);
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let select = parse("SELECT * FROM t WHERE id = 2").unwrap();
        let plans = plan(&session, select);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["2".to_string(), "b".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn show_tables_lists_created_table() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let create = parse("CREATE TABLE items (id INT)").unwrap();
        let plans = plan(&session, create);
        exec.execute(&mut session, &plans, None).unwrap();

        let show = parse("SHOW TABLES").unwrap();
        let plans = plan(&session, show);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["Tables_in_rusql".to_string()]);
                assert_eq!(rows, &vec![vec!["items".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn extended_column_types_describe() {
        let meta = TableMeta {
            name: "types_t".into(),
            schema: "rusql".into(),
            columns: vec![
                ColumnDef::new("amount", "DECIMAL(10,2)"),
                ColumnDef::new("created_at", "DATETIME"),
                ColumnDef::new("payload", "JSON"),
            ],
            auto_increment_next: None,
            ..Default::default()
        };
        match info_schema::describe_table(&meta) {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows[0][1], "decimal(10,2)");
                assert_eq!(rows[1][1], "datetime");
                assert_eq!(rows[2][1], "json");
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn enum_type() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let create = parse("CREATE TABLE enum_t (id INT PRIMARY KEY, e ENUM('a','b'))").unwrap();
        let plans = plan(&session, create);
        exec.execute(&mut session, &plans, None).unwrap();
        let plans = plan(
            &session,
            parse("INSERT INTO enum_t (id, e) VALUES (1, 'a')").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let plans = plan(
            &session,
            parse("INSERT INTO enum_t (id, e) VALUES (2, 'c')").unwrap(),
        );
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code, .. }) => assert_eq!(code, 1265),
            other => panic!("expected errno 1265, got {other:?}"),
        }
        let plans = plan(&session, parse("SHOW CREATE TABLE enum_t").unwrap());
        let show = exec.execute(&mut session, &plans, None).unwrap();
        match &show[0] {
            QueryResult::Rows { rows, .. } => {
                let ddl = rows[0][1].replace(' ', "");
                assert!(ddl.contains("enum('a','b')"));
            }
            _ => panic!("expected SHOW CREATE"),
        }
    }

    #[test]
    fn set_type() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let create = parse("CREATE TABLE set_t (id INT PRIMARY KEY, s SET('a','b','c'))").unwrap();
        let plans = plan(&session, create);
        exec.execute(&mut session, &plans, None).unwrap();
        let plans = plan(
            &session,
            parse("INSERT INTO set_t (id, s) VALUES (1, 'b,a')").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let plans = plan(&session, parse("SELECT s FROM set_t WHERE id = 1").unwrap());
        let sel = exec.execute(&mut session, &plans, None).unwrap();
        match &sel[0] {
            QueryResult::Rows { rows, .. } => assert_eq!(rows[0][0], "a,b"),
            _ => panic!("expected row"),
        }
        let plans = plan(
            &session,
            parse("INSERT INTO set_t (id, s) VALUES (2, 'x')").unwrap(),
        );
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code, .. }) => assert_eq!(code, 1265),
            other => panic!("expected errno 1265, got {other:?}"),
        }
    }

    #[test]
    fn check_constraint_create_insert_update() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let create = parse(
            "CREATE TABLE chk_t (id INT PRIMARY KEY, n INT CHECK (n > 0), CONSTRAINT c CHECK (id < 100))",
        )
        .unwrap();
        let plans = plan(&session, create);
        exec.execute(&mut session, &plans, None).unwrap();
        let plans = plan(
            &session,
            parse("INSERT INTO chk_t (id, n) VALUES (1, 5)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let plans = plan(
            &session,
            parse("INSERT INTO chk_t (id, n) VALUES (2, 0)").unwrap(),
        );
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code, .. }) => assert_eq!(code, 3819),
            other => panic!("expected errno 3819, got {other:?}"),
        }
        let plans = plan(
            &session,
            parse("UPDATE chk_t SET n = 0 WHERE id = 1").unwrap(),
        );
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code, .. }) => assert_eq!(code, 3819),
            other => panic!("expected errno 3819 on UPDATE, got {other:?}"),
        }
        let plans = plan(&session, parse("SHOW CREATE TABLE chk_t").unwrap());
        let show = exec.execute(&mut session, &plans, None).unwrap();
        match &show[0] {
            QueryResult::Rows { rows, .. } => {
                let ddl = &rows[0][1];
                assert!(ddl.contains("CHECK (n > 0)"));
                assert!(ddl.contains("CONSTRAINT `c` CHECK"));
            }
            _ => panic!("expected SHOW CREATE rows"),
        }
    }

    #[test]
    fn show_create_table_statement() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let create = parse("CREATE TABLE items (id INT, label VARCHAR(16))").unwrap();
        let plans = plan(&session, create);
        exec.execute(&mut session, &plans, None).unwrap();

        let show = parse("SHOW CREATE TABLE items").unwrap();
        let plans = plan(&session, show);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "Table");
                assert_eq!(rows[0][0], "items");
                assert!(rows[0][1].contains("CREATE TABLE `items`"));
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn describe_and_show_columns() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let create = parse("CREATE TABLE users (id INT, name VARCHAR(32))").unwrap();
        let plans = plan(&session, create);
        exec.execute(&mut session, &plans, None).unwrap();

        for sql in ["DESCRIBE users", "SHOW COLUMNS FROM users"] {
            let stmts = parse(sql).unwrap();
            let plans = plan(&session, stmts);
            let results = exec.execute(&mut session, &plans, None).unwrap();
            match &results[0] {
                QueryResult::Rows { columns, rows } => {
                    assert_eq!(columns[0], "Field");
                    assert_eq!(rows.len(), 2);
                    assert_eq!(rows[0][0], "id");
                    assert_eq!(rows[1][0], "name");
                }
                _ => panic!("expected rows for {sql}"),
            }
        }
    }

    #[test]
    fn select_limit() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t (id INT, name VARCHAR(8))",
            "INSERT INTO t VALUES (1, 'a')",
            "INSERT INTO t VALUES (2, 'b')",
            "INSERT INTO t VALUES (3, 'c')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let plans = plan(&session, parse("SELECT * FROM t LIMIT 2").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => assert_eq!(rows.len(), 2),
            _ => panic!("expected rows"),
        }

        let plans = plan(
            &session,
            parse("SELECT name FROM t WHERE id = 3 LIMIT 1").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["name".to_string()]);
                assert_eq!(rows, &vec![vec!["c".to_string()]]);
            }
            _ => panic!("expected rows"),
        }

        let plans = plan(
            &session,
            parse("SELECT * FROM t ORDER BY id LIMIT 2 OFFSET 1").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    &vec![
                        vec!["2".to_string(), "b".to_string()],
                        vec!["3".to_string(), "c".to_string()],
                    ]
                );
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn select_order_by() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t (id INT, name VARCHAR(8))",
            "INSERT INTO t VALUES (2, 'b')",
            "INSERT INTO t VALUES (1, 'a')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let plans = plan(&session, parse("SELECT * FROM t ORDER BY id").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    &vec![
                        vec!["1".to_string(), "a".to_string()],
                        vec!["2".to_string(), "b".to_string()],
                    ]
                );
            }
            _ => panic!("expected rows"),
        }

        let plans = plan(
            &session,
            parse("SELECT name FROM t ORDER BY name DESC").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["name".to_string()]);
                assert_eq!(rows, &vec![vec!["b".to_string()], vec!["a".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn select_order_by_indexed_limit() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE bench_t (id INT PRIMARY KEY, k INT, name VARCHAR(32))",
            "CREATE INDEX idx_bench_k ON bench_t (k)",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        for i in 0..20 {
            let sql = format!(
                "INSERT INTO bench_t (id, k, name) VALUES ({i}, {}, 'n{i}')",
                19 - i
            );
            let plans = plan(&session, parse(&sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let plans = plan(
            &session,
            parse("SELECT id FROM bench_t ORDER BY k LIMIT 5").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["id".to_string()]);
                assert_eq!(rows.len(), 5);
                let ids: Vec<&str> = rows.iter().map(|r| r[0].as_str()).collect();
                assert_eq!(ids, vec!["19", "18", "9", "8", "7"]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn update_pk_by_index() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE bench_t (id INT PRIMARY KEY, k INT, name VARCHAR(32))",
            "CREATE INDEX idx_bench_k ON bench_t (k)",
            "INSERT INTO bench_t (id, k, name) VALUES (1, 1, 'a')",
            "INSERT INTO bench_t (id, k, name) VALUES (2, 2, 'b')",
            "INSERT INTO bench_t (id, k, name) VALUES (3, 3, 'c')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let plans = plan(
            &session,
            parse("UPDATE bench_t SET name = 'u' WHERE id = 2").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        assert_eq!(results[0], QueryResult::Ok { rows_affected: 1 });
        let plans = plan(
            &session,
            parse("SELECT name FROM bench_t WHERE id = 2").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["u".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn use_database() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();

        let plans = plan(&session, parse("USE rusql").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        assert_eq!(results[0], QueryResult::Ok { rows_affected: 0 });
        assert_eq!(session.database, "rusql");

        let plans = plan(&session, parse("USE unknown_db").unwrap());
        assert!(exec.execute(&mut session, &plans, None).is_err());
    }

    #[test]
    fn create_drop_database_and_use() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();

        for sql in [
            "CREATE DATABASE app_db",
            "USE app_db",
            "CREATE TABLE t (id INT)",
            "INSERT INTO t VALUES (7)",
            "SHOW DATABASES",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            let results = exec.execute(&mut session, &plans, None).unwrap();
            if sql == "SHOW DATABASES" {
                match &results[0] {
                    QueryResult::Rows { rows, .. } => {
                        assert!(rows.iter().any(|r| r[0] == "app_db"));
                        assert!(rows.iter().any(|r| r[0] == "information_schema"));
                        assert!(rows.iter().any(|r| r[0] == "mysql"));
                        assert!(rows.iter().any(|r| r[0] == "performance_schema"));
                        assert!(rows.iter().any(|r| r[0] == "sys"));
                        assert!(rows.iter().all(|r| r[0] != "rusql"));
                    }
                    _ => panic!("expected rows"),
                }
            }
        }
        assert_eq!(session.database, "app_db");

        let plans = plan(&session, parse("SELECT * FROM t").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["7".to_string()]]);
            }
            _ => panic!("expected rows"),
        }

        let plans = plan(&session, parse("DROP DATABASE app_db").unwrap());
        exec.execute(&mut session, &plans, None).unwrap();
        assert_eq!(session.database, "rusql");
        let plans = plan(&session, parse("DROP DATABASE app_db").unwrap());
        assert!(exec.execute(&mut session, &plans, None).is_err());
    }

    #[test]
    fn auto_increment_insert_and_show_create() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE ai_t (id INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(16))",
            "INSERT INTO ai_t (name) VALUES ('alice')",
            "INSERT INTO ai_t (name) VALUES ('bob')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let plans = plan(&session, parse("SELECT id, name FROM ai_t").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    &vec![
                        vec!["1".to_string(), "alice".to_string()],
                        vec!["2".to_string(), "bob".to_string()],
                    ]
                );
            }
            _ => panic!("expected rows"),
        }

        let plans = plan(&session, parse("SHOW CREATE TABLE ai_t").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert!(rows[0][1].contains("AUTO_INCREMENT"));
                assert!(rows[0][1].contains("AUTO_INCREMENT=3"));
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn last_insert_id_tracks_generated_auto_increment() {
        let mut session = Session::new(1, "root");
        let mut other = Session::new(2, "root");
        let mut exec = heap_executor();
        assert_eq!(session.last_insert_id, 0);

        for sql in [
            "CREATE TABLE li_t (id INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(16))",
            "INSERT INTO li_t (name) VALUES ('alice')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        assert_eq!(session.last_insert_id, 1);
        assert_eq!(other.last_insert_id, 0);

        let plans = plan(&session, parse("SELECT LAST_INSERT_ID()").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            other => panic!("expected LAST_INSERT_ID rows, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("INSERT INTO li_t (name) VALUES ('bob'), ('carol')").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        assert_eq!(session.last_insert_id, 2);

        let plans = plan(&session, parse("SELECT LAST_INSERT_ID()").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["2".to_string()]]);
            }
            other => panic!("expected LAST_INSERT_ID rows, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("INSERT INTO li_t (id, name) VALUES (10, 'explicit')").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        assert_eq!(
            session.last_insert_id, 2,
            "explicit AUTO_INCREMENT values do not change LAST_INSERT_ID()"
        );

        let plans = plan(&other, parse("SELECT LAST_INSERT_ID()").unwrap());
        let results = exec.execute(&mut other, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["0".to_string()]]);
            }
            other => panic!("expected isolated LAST_INSERT_ID rows, got {other:?}"),
        }
    }

    #[test]
    fn last_insert_id_expr_sets_session_value() {
        let mut session = Session::new(1, "root");
        let mut other = Session::new(2, "root");
        let mut exec = heap_executor();

        let plans = plan(&session, parse("SELECT LAST_INSERT_ID(5)").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["5".to_string()]]);
            }
            other => panic!("expected LAST_INSERT_ID(5) rows, got {other:?}"),
        }
        assert_eq!(session.last_insert_id, 5);
        assert_eq!(other.last_insert_id, 0);

        let plans = plan(&session, parse("SELECT LAST_INSERT_ID()").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["5".to_string()]]);
            }
            other => panic!("expected LAST_INSERT_ID() 5, got {other:?}"),
        }

        let plans = plan(&session, parse("SELECT LAST_INSERT_ID(5.9)").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["6".to_string()]]);
            }
            other => panic!("expected LAST_INSERT_ID(5.9) rows, got {other:?}"),
        }
        assert_eq!(session.last_insert_id, 6);

        let plans = plan(&session, parse("SELECT LAST_INSERT_ID('abc')").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["0".to_string()]]);
            }
            other => panic!("expected LAST_INSERT_ID('abc') 0, got {other:?}"),
        }
        assert_eq!(session.last_insert_id, 0);

        let plans = plan(&session, parse("SELECT LAST_INSERT_ID(9)").unwrap());
        exec.execute(&mut session, &plans, None).unwrap();
        assert_eq!(session.last_insert_id, 9);

        let plans = plan(&other, parse("SELECT LAST_INSERT_ID()").unwrap());
        let results = exec.execute(&mut other, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["0".to_string()]]);
            }
            other => panic!("expected isolated LAST_INSERT_ID 0, got {other:?}"),
        }

        for sql in [
            "CREATE TABLE li_expr (id INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(16))",
            "INSERT INTO li_expr (name) VALUES ('alice')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        assert_eq!(
            session.last_insert_id, 1,
            "generated AUTO_INCREMENT still overwrites LAST_INSERT_ID(expr)"
        );

        let bad = plan(&session, parse("SELECT LAST_INSERT_ID(1, 2)").unwrap());
        let err = exec
            .execute(&mut session, &bad, None)
            .unwrap_err()
            .to_string();
        let lower = err.to_ascii_lowercase();
        assert!(
            lower.contains("parameter") || err.contains("参数"),
            "expected i18n arity error, got {err}"
        );
    }

    #[test]
    fn get_lock_contention_and_release_semantics() {
        use rusql_core::UserLockRegistry;
        use std::sync::Arc;

        let locks = Arc::new(UserLockRegistry::new());
        let mut holder = Session::new(1, "root");
        let mut other = Session::new(2, "root");
        holder.user_locks = locks.clone();
        other.user_locks = locks;
        let mut exec = heap_executor();

        assert_eq!(
            exec_scalar(&mut exec, &mut holder, "SELECT GET_LOCK('gap_lock', 0)"),
            "1"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut other, "SELECT GET_LOCK('gap_lock', 0)"),
            "0"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut other, "SELECT RELEASE_LOCK('gap_lock')"),
            "0"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut holder, "SELECT RELEASE_LOCK('gap_lock')"),
            "1"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut other, "SELECT RELEASE_LOCK('gap_lock')"),
            ""
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut other, "SELECT GET_LOCK('gap_lock', 0)"),
            "1"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut holder, "SELECT GET_LOCK('other_lock', 5)"),
            "1",
            "timeout > 0 still acquires when the name is free"
        );
        other.release_user_locks();
        assert_eq!(
            exec_scalar(&mut exec, &mut holder, "SELECT GET_LOCK('gap_lock', 0)"),
            "1",
            "release_all must free names held by the other session"
        );

        let bad = plan(&holder, parse("SELECT GET_LOCK(NULL, 0)").unwrap());
        match exec.execute(&mut holder, &bad, None) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 3057);
                assert!(
                    message.to_ascii_lowercase().contains("lock") || message.contains("锁"),
                    "expected i18n invalid lock name, got {message}"
                );
            }
            other => panic!("expected errno 3057 for GET_LOCK(NULL), got {other:?}"),
        }
    }

    #[test]
    fn get_lock_timeout_waits_and_times_out() {
        use rusql_core::UserLockRegistry;
        use std::sync::Arc;
        use std::thread;
        use std::time::{Duration, Instant};

        let locks = Arc::new(UserLockRegistry::new());
        let mut holder = Session::new(1, "root");
        let mut other = Session::new(2, "root");
        holder.user_locks = locks.clone();
        other.user_locks = locks.clone();
        let mut exec = heap_executor();

        assert_eq!(
            exec_scalar(&mut exec, &mut holder, "SELECT GET_LOCK('wait_lock', 0)"),
            "1"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut other, "SELECT IS_FREE_LOCK('wait_lock')"),
            "0"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut other, "SELECT IS_USED_LOCK('wait_lock')"),
            "1"
        );

        let locks_bg = locks.clone();
        let waiter = thread::spawn(move || {
            let mut other = Session::new(2, "root");
            other.user_locks = locks_bg;
            let mut exec = heap_executor();
            let start = Instant::now();
            let got = exec_scalar(&mut exec, &mut other, "SELECT GET_LOCK('wait_lock', 2)");
            (got, start.elapsed())
        });
        thread::sleep(Duration::from_millis(80));
        assert_eq!(
            exec_scalar(&mut exec, &mut holder, "SELECT RELEASE_LOCK('wait_lock')"),
            "1"
        );
        let (got, elapsed) = waiter.join().expect("waiter");
        assert_eq!(got, "1", "waiter should acquire after release");
        assert!(
            elapsed < Duration::from_secs(2),
            "waiter should not wait full timeout after release, got {elapsed:?}"
        );
        other.release_user_locks();

        assert_eq!(
            exec_scalar(&mut exec, &mut holder, "SELECT GET_LOCK('wait_lock', 0)"),
            "1"
        );
        let start = Instant::now();
        assert_eq!(
            exec_scalar(&mut exec, &mut other, "SELECT GET_LOCK('wait_lock', 1)"),
            "0"
        );
        assert!(
            start.elapsed() >= Duration::from_millis(900),
            "expected ~1s timeout wait, got {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn connection_id_returns_session_id() {
        let mut session = Session::new(7, "root");
        let mut other = Session::new(9, "root");
        let mut exec = heap_executor();

        let plans = plan(&session, parse("SELECT CONNECTION_ID()").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["7".to_string()]]);
            }
            other => panic!("expected CONNECTION_ID rows, got {other:?}"),
        }

        let plans = plan(&other, parse("SELECT CONNECTION_ID()").unwrap());
        let results = exec.execute(&mut other, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["9".to_string()]]);
            }
            other => panic!("expected isolated CONNECTION_ID rows, got {other:?}"),
        }
    }

    #[test]
    fn row_count_tracks_dml_and_select() {
        let mut session = Session::new(1, "root");
        let mut other = Session::new(2, "root");
        let mut exec = heap_executor();
        assert_eq!(session.row_count, -1);

        for sql in [
            "CREATE TABLE rc_t (id INT PRIMARY KEY, name VARCHAR(16))",
            "INSERT INTO rc_t (id, name) VALUES (1, 'alice')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        assert_eq!(session.row_count, 1);
        assert_eq!(other.row_count, -1);

        let plans = plan(&session, parse("SELECT ROW_COUNT()").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            other => panic!("expected ROW_COUNT rows, got {other:?}"),
        }
        assert_eq!(
            session.row_count, -1,
            "SELECT ROW_COUNT() itself is a result-set statement"
        );

        let plans = plan(
            &session,
            parse("INSERT INTO rc_t (id, name) VALUES (2, 'bob'), (3, 'carol')").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        assert_eq!(session.row_count, 2);

        let plans = plan(
            &session,
            parse("UPDATE rc_t SET name = 'Alice' WHERE id = 1").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        assert_eq!(session.row_count, 1);

        let plans = plan(
            &session,
            parse("SELECT name FROM rc_t WHERE id = 1").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        assert_eq!(session.row_count, -1);

        let plans = plan(&session, parse("SELECT ROW_COUNT()").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["-1".to_string()]]);
            }
            other => panic!("expected ROW_COUNT -1 after SELECT, got {other:?}"),
        }

        let plans = plan(&session, parse("DELETE FROM rc_t WHERE id = 2").unwrap());
        exec.execute(&mut session, &plans, None).unwrap();
        assert_eq!(session.row_count, 1);

        let plans = plan(&session, parse("SELECT ROW_COUNT()").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            other => panic!("expected ROW_COUNT 1 after DELETE, got {other:?}"),
        }

        let plans = plan(&other, parse("SELECT ROW_COUNT()").unwrap());
        let results = exec.execute(&mut other, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["-1".to_string()]]);
            }
            other => panic!("expected isolated ROW_COUNT -1, got {other:?}"),
        }
    }

    #[test]
    fn session_var_execute_stub_set() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();

        let plans = plan(&session, parse("SELECT @@version").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["@@version".to_string()]);
                assert_eq!(rows[0][0], crate::session_var::SERVER_VERSION);
                assert!(rows[0][0].contains("8.0"));
            }
            other => panic!("expected @@version rows, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("SELECT @@version_comment, @@autocommit, @@session.autocommit").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(
                    columns,
                    &vec![
                        "@@version_comment".to_string(),
                        "@@autocommit".to_string(),
                        "@@session.autocommit".to_string()
                    ]
                );
                assert_eq!(rows[0][0], crate::session_var::VERSION_COMMENT);
                assert_eq!(rows[0][1], "1");
                assert_eq!(rows[0][2], "1");
            }
            other => panic!("expected multi @@ rows, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse(
                "SELECT @@character_set_client, @@character_set_connection, @@character_set_results, @@character_set_server, @@collation_connection, @@sql_mode",
            )
            .unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows[0][0], "utf8mb4");
                assert_eq!(rows[0][1], "utf8mb4");
                assert_eq!(rows[0][2], "utf8mb4");
                assert_eq!(rows[0][3], "utf8mb4");
                assert_eq!(rows[0][4], crate::session_var::COLLATION_CONNECTION);
                assert_eq!(rows[0][5], crate::session_var::SQL_MODE_STUB);
            }
            other => panic!("expected charset/sql_mode rows, got {other:?}"),
        }

        let plans = plan(&session, parse("select @@version_comment limit 1").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["@@version_comment".to_string()]);
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0][0], crate::session_var::VERSION_COMMENT);
            }
            other => panic!("expected version_comment limit rows, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse(
                "SELECT @@auto_increment_increment, @@session.auto_increment_increment, @@time_zone, @@system_time_zone, @@transaction_isolation, @@tx_isolation, @@max_allowed_packet, @@license",
            )
            .unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows[0][0], crate::session_var::AUTO_INCREMENT_INCREMENT);
                assert_eq!(rows[0][1], crate::session_var::AUTO_INCREMENT_INCREMENT);
                assert_eq!(rows[0][2], crate::session_var::TIME_ZONE);
                assert_eq!(rows[0][3], crate::session_var::SYSTEM_TIME_ZONE);
                assert_eq!(rows[0][4], crate::session_var::TRANSACTION_ISOLATION);
                assert_eq!(rows[0][5], crate::session_var::TRANSACTION_ISOLATION);
                assert_eq!(rows[0][6], crate::session_var::MAX_ALLOWED_PACKET);
                assert_eq!(rows[0][7], crate::session_var::LICENSE);
            }
            other => panic!("expected M79 connector probe rows, got {other:?}"),
        }
    }

    #[test]
    fn session_var_unknown_is_errno_1193() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(&session, parse("SELECT @@not_a_real_var").unwrap());
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1193);
                assert!(message.contains("not_a_real_var"));
            }
            other => panic!("expected errno 1193, got {other:?}"),
        }
    }

    fn exec_ok(exec: &mut Executor<HeapEngine>, session: &mut Session, sql: &str) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        assert!(
            matches!(results[0], QueryResult::Ok { rows_affected: 0 }),
            "expected OK for {sql}, got {:?}",
            results[0]
        );
    }

    fn exec_scalar(exec: &mut Executor<HeapEngine>, session: &mut Session, sql: &str) -> String {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => rows[0][0].clone(),
            other => panic!("expected scalar rows for {sql}, got {other:?}"),
        }
    }

    fn exec_rows(
        exec: &mut Executor<HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> Vec<Vec<String>> {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => rows.clone(),
            other => panic!("expected rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn select_for_update_returns_unlocked_rows() {
        let mut session = Session::new(1, "root");
        let mut other = Session::new(2, "root");
        let mut exec = heap_executor();

        for sql in [
            "CREATE TABLE fu_t (id INT PRIMARY KEY, name VARCHAR(16))",
            "INSERT INTO fu_t VALUES (1, 'a')",
            "INSERT INTO fu_t VALUES (2, 'b')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let unlocked = exec_rows(&mut exec, &mut session, "SELECT id FROM fu_t ORDER BY id");
        assert_eq!(unlocked, vec![vec!["1".to_string()], vec!["2".to_string()]]);

        for sql in [
            "SELECT id FROM fu_t ORDER BY id FOR UPDATE",
            "SELECT id FROM fu_t ORDER BY id FOR SHARE",
            "SELECT id FROM fu_t ORDER BY id LOCK IN SHARE MODE",
            "SELECT id FROM fu_t ORDER BY id FOR UPDATE NOWAIT",
            "SELECT id FROM fu_t ORDER BY id FOR UPDATE SKIP LOCKED",
            "SELECT id FROM fu_t ORDER BY id FOR SHARE NOWAIT",
            "SELECT id FROM fu_t ORDER BY id FOR SHARE SKIP LOCKED",
        ] {
            assert_eq!(
                exec_rows(&mut exec, &mut session, sql),
                unlocked,
                "lock clause should be a no-op for {sql}"
            );
        }

        assert_eq!(
            exec_rows(
                &mut exec,
                &mut session,
                "SELECT id FROM fu_t WHERE id = 1 FOR UPDATE"
            ),
            vec![vec!["1".to_string()]]
        );
        assert_eq!(
            exec_rows(&mut exec, &mut session, "SELECT id FROM fu_t WHERE id = 1"),
            vec![vec!["1".to_string()]]
        );

        exec_ok(
            &mut exec,
            &mut session,
            "SET TRANSACTION ISOLATION LEVEL READ COMMITTED",
        );
        assert_eq!(
            exec_rows(
                &mut exec,
                &mut session,
                "SELECT id FROM fu_t WHERE id = 1 FOR UPDATE"
            ),
            vec![vec!["1".to_string()]]
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@transaction_isolation"),
            "READ-COMMITTED"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut other, "SELECT @@transaction_isolation"),
            crate::session_var::TRANSACTION_ISOLATION
        );
    }

    #[test]
    fn set_session_var_persists_on_connection() {
        let mut session = Session::new(1, "root");
        let mut other = Session::new(2, "root");
        let mut exec = heap_executor();

        exec_ok(&mut exec, &mut session, "SET @@autocommit = 0");
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@autocommit"),
            "0"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@session.autocommit"),
            "0"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut other, "SELECT @@autocommit"),
            "1"
        );

        exec_ok(&mut exec, &mut session, "SET SESSION autocommit = 1");
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@autocommit"),
            "1"
        );
        exec_ok(&mut exec, &mut session, "SET @@session.autocommit = 0");
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@autocommit"),
            "0"
        );

        let plans = plan(&session, parse("SHOW SESSION VARIABLES").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                let row = rows.iter().find(|r| r[0] == "autocommit").unwrap();
                assert_eq!(row[1], "0");
            }
            other => panic!("expected SHOW SESSION overlay, got {other:?}"),
        }
        let plans = plan(&session, parse("SHOW GLOBAL VARIABLES").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                let row = rows.iter().find(|r| r[0] == "autocommit").unwrap();
                assert_eq!(row[1], "1");
            }
            other => panic!("expected SHOW GLOBAL defaults, got {other:?}"),
        }

        exec_ok(&mut exec, &mut session, "SET autocommit = ON");
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@autocommit"),
            "1"
        );

        exec_ok(
            &mut exec,
            &mut session,
            "SET @@transaction_isolation = 'READ-COMMITTED'",
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@tx_isolation"),
            "READ-COMMITTED"
        );

        session.clear_session_vars();
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@autocommit"),
            "1"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@tx_isolation"),
            crate::session_var::TRANSACTION_ISOLATION
        );
    }

    #[test]
    fn set_session_var_rejects_global_readonly_unknown_and_names() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();

        let plans = plan(&session, parse("SET GLOBAL autocommit = 0").unwrap());
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1229);
                assert!(message.contains("autocommit"));
            }
            other => panic!("expected errno 1229, got {other:?}"),
        }

        let plans = plan(&session, parse("SET @@global.autocommit = 0").unwrap());
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code, .. }) => assert_eq!(code, 1229),
            other => panic!("expected errno 1229 for @@global, got {other:?}"),
        }

        let plans = plan(&session, parse("SET @@license = 'MIT'").unwrap());
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1238);
                assert!(message.contains("license"));
            }
            other => panic!("expected errno 1238, got {other:?}"),
        }

        let plans = plan(&session, parse("SET @@not_a_real_var = 1").unwrap());
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1193);
                assert!(message.contains("not_a_real_var"));
            }
            other => panic!("expected errno 1193, got {other:?}"),
        }
    }

    #[test]
    fn set_names_overlays_charset_and_collation() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        exec_ok(&mut exec, &mut session, "SET NAMES utf8mb4");
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@character_set_client"),
            "utf8mb4"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@character_set_connection"),
            "utf8mb4"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@character_set_results"),
            "utf8mb4"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@collation_connection"),
            crate::session_var::COLLATION_CONNECTION
        );

        exec_ok(
            &mut exec,
            &mut session,
            "SET NAMES utf8mb4 COLLATE utf8mb4_unicode_ci",
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@collation_connection"),
            "utf8mb4_unicode_ci"
        );

        exec_ok(&mut exec, &mut session, "SET NAMES DEFAULT");
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@collation_connection"),
            crate::session_var::COLLATION_CONNECTION
        );
    }

    #[test]
    fn user_var_persists_per_connection() {
        let mut session = Session::new(1, "root");
        let mut other = Session::new(2, "root");
        let mut exec = heap_executor();

        exec_ok(&mut exec, &mut session, "SET @foo = 1");
        assert_eq!(exec_scalar(&mut exec, &mut session, "SELECT @foo"), "1");
        assert_eq!(exec_scalar(&mut exec, &mut other, "SELECT @foo"), "");
        assert_eq!(exec_scalar(&mut exec, &mut session, "SELECT @bar"), "");

        exec_ok(&mut exec, &mut session, "SET @foo = 'hi'");
        assert_eq!(exec_scalar(&mut exec, &mut session, "SELECT @foo"), "hi");

        session.clear_session_vars();
        assert_eq!(exec_scalar(&mut exec, &mut session, "SELECT @foo"), "");
    }

    #[test]
    fn set_charset_overlays_same_stubs_as_names() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        exec_ok(&mut exec, &mut session, "SET CHARACTER SET utf8mb4");
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@character_set_client"),
            "utf8mb4"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@character_set_connection"),
            "utf8mb4"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@character_set_results"),
            "utf8mb4"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@collation_connection"),
            crate::session_var::COLLATION_CONNECTION
        );

        exec_ok(&mut exec, &mut session, "SET CHARSET latin1");
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@character_set_client"),
            "latin1"
        );

        exec_ok(&mut exec, &mut session, "SET NAMES utf8mb4");
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@character_set_client"),
            "utf8mb4"
        );
    }

    #[test]
    fn user_var_assign_in_select_persists() {
        let mut session = Session::new(1, "root");
        let mut other = Session::new(2, "root");
        let mut exec = heap_executor();

        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @foo := 1"),
            "1"
        );
        assert_eq!(exec_scalar(&mut exec, &mut session, "SELECT @foo"), "1");
        assert_eq!(exec_scalar(&mut exec, &mut other, "SELECT @foo"), "");
        assert_eq!(exec_scalar(&mut exec, &mut session, "SELECT @bar"), "");

        exec_ok(&mut exec, &mut session, "SET @foo = 1");
        assert_eq!(exec_scalar(&mut exec, &mut session, "SELECT @foo"), "1");

        session.clear_session_vars();
        assert_eq!(exec_scalar(&mut exec, &mut session, "SELECT @foo"), "");
    }

    #[test]
    fn set_transaction_isolation_overlays_session_stubs() {
        let mut session = Session::new(1, "root");
        let mut other = Session::new(2, "root");
        let mut exec = heap_executor();

        exec_ok(
            &mut exec,
            &mut session,
            "SET TRANSACTION ISOLATION LEVEL READ COMMITTED",
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@transaction_isolation"),
            "READ-COMMITTED"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@tx_isolation"),
            "READ-COMMITTED"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut other, "SELECT @@transaction_isolation"),
            crate::session_var::TRANSACTION_ISOLATION
        );

        exec_ok(
            &mut exec,
            &mut session,
            "SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ",
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@transaction_isolation"),
            "REPEATABLE-READ"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@tx_isolation"),
            "REPEATABLE-READ"
        );

        exec_ok(
            &mut exec,
            &mut session,
            "SET TRANSACTION ISOLATION LEVEL SERIALIZABLE",
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@transaction_isolation"),
            "SERIALIZABLE"
        );
        exec_ok(
            &mut exec,
            &mut session,
            "SET TRANSACTION ISOLATION LEVEL READ UNCOMMITTED",
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@tx_isolation"),
            "READ-UNCOMMITTED"
        );

        let plans = plan(
            &session,
            parse("SHOW SESSION VARIABLES LIKE 'transaction_isolation'").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    &vec![vec![
                        "transaction_isolation".to_string(),
                        "READ-UNCOMMITTED".to_string()
                    ]]
                );
            }
            other => panic!("expected SHOW SESSION overlay, got {other:?}"),
        }
        let plans = plan(
            &session,
            parse("SHOW GLOBAL VARIABLES LIKE 'transaction_isolation'").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    &vec![vec![
                        "transaction_isolation".to_string(),
                        crate::session_var::TRANSACTION_ISOLATION.to_string()
                    ]]
                );
            }
            other => panic!("expected SHOW GLOBAL defaults, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("SET GLOBAL TRANSACTION ISOLATION LEVEL READ COMMITTED").unwrap(),
        );
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1229);
                assert!(message.contains("transaction_isolation"));
            }
            other => panic!("expected errno 1229, got {other:?}"),
        }

        exec_ok(&mut exec, &mut session, "SET TRANSACTION READ ONLY");
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@tx_isolation"),
            "READ-UNCOMMITTED"
        );
        exec_ok(&mut exec, &mut session, "SET NAMES utf8mb4");
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@character_set_client"),
            "utf8mb4"
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @foo := 1"),
            "1"
        );

        session.clear_session_vars();
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@transaction_isolation"),
            crate::session_var::TRANSACTION_ISOLATION
        );
        assert_eq!(
            exec_scalar(&mut exec, &mut session, "SELECT @@tx_isolation"),
            crate::session_var::TRANSACTION_ISOLATION
        );
    }

    #[test]
    fn found_rows_plain_select_and_sql_calc() {
        let mut session = Session::new(1, "root");
        let mut other = Session::new(2, "root");
        let mut exec = heap_executor();
        assert_eq!(session.found_rows, 0);

        for sql in [
            "CREATE TABLE fr_t (id INT PRIMARY KEY, name VARCHAR(16))",
            "INSERT INTO fr_t VALUES (1, 'a')",
            "INSERT INTO fr_t VALUES (2, 'b')",
            "INSERT INTO fr_t VALUES (3, 'c')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        assert_eq!(session.found_rows, 1);
        assert_eq!(other.found_rows, 0);

        let plans = plan(&session, parse("SELECT id FROM fr_t LIMIT 1").unwrap());
        exec.execute(&mut session, &plans, None).unwrap();
        let plans = plan(&session, parse("SELECT FOUND_ROWS()").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            other => panic!("expected FOUND_ROWS 1, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("SELECT SQL_CALC_FOUND_ROWS id FROM fr_t LIMIT 1").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let plans = plan(&session, parse("SELECT FOUND_ROWS()").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["3".to_string()]]);
            }
            other => panic!("expected FOUND_ROWS 3 after SQL_CALC, got {other:?}"),
        }

        let plans = plan(&other, parse("SELECT FOUND_ROWS()").unwrap());
        let results = exec.execute(&mut other, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["0".to_string()]]);
            }
            other => panic!("expected isolated FOUND_ROWS 0, got {other:?}"),
        }
    }

    #[test]
    fn select_column_projection() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE users (id INT, name VARCHAR(32))",
            "INSERT INTO users VALUES (1, 'alice')",
            "INSERT INTO users VALUES (2, 'bob')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let plans = plan(&session, parse("SELECT name FROM users").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["name".to_string()]);
                assert_eq!(
                    rows,
                    &vec![vec!["alice".to_string()], vec!["bob".to_string()]]
                );
            }
            _ => panic!("expected rows"),
        }

        let plans = plan(
            &session,
            parse("SELECT id, name FROM users WHERE id = 2").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["id".to_string(), "name".to_string()]);
                assert_eq!(rows, &vec![vec!["2".to_string(), "bob".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn select_column_aliases() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE users (id INT, name VARCHAR(32))",
            "INSERT INTO users VALUES (1, 'alice')",
            "INSERT INTO users VALUES (2, 'bob')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let plans = plan(&session, parse("SELECT id AS user_id FROM users").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["user_id".to_string()]);
                assert_eq!(rows, &vec![vec!["1".to_string()], vec!["2".to_string()]]);
            }
            _ => panic!("expected rows"),
        }

        let plans = plan(
            &session,
            parse("SELECT id AS user_id, name AS display_name FROM users WHERE id = 2").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(
                    columns,
                    &vec!["user_id".to_string(), "display_name".to_string()]
                );
                assert_eq!(rows, &vec![vec!["2".to_string(), "bob".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn where_comparisons_and() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE scores (id INT, name VARCHAR(8))",
            "INSERT INTO scores VALUES (1, 'a')",
            "INSERT INTO scores VALUES (2, 'b')",
            "INSERT INTO scores VALUES (3, 'c')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let plans = plan(
            &session,
            parse("SELECT * FROM scores WHERE id >= 2").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => assert_eq!(rows.len(), 2),
            _ => panic!("expected rows"),
        }

        let plans = plan(
            &session,
            parse("SELECT name FROM scores WHERE id = 2 AND name = 'b'").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["name".to_string()]);
                assert_eq!(rows, &vec![vec!["b".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn inner_join_two_tables() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE orders (id INT, customer VARCHAR(8))",
            "CREATE TABLE order_items (order_id INT, sku VARCHAR(8))",
            "INSERT INTO orders VALUES (1, 'a')",
            "INSERT INTO order_items VALUES (1, 'x')",
            "INSERT INTO order_items VALUES (2, 'y')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let plans = plan(
            &session,
            parse(
                "SELECT orders.id, order_items.sku FROM orders INNER JOIN order_items ON orders.id = order_items.order_id",
            )
            .unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["id".to_string(), "sku".to_string()]);
                assert_eq!(rows, &vec![vec!["1".to_string(), "x".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn union_deduplicates_and_union_all_preserves() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE u_a (id INT, tag VARCHAR(8))",
            "CREATE TABLE u_b (id INT, tag VARCHAR(8))",
            "INSERT INTO u_a VALUES (1, 'x'), (2, 'y')",
            "INSERT INTO u_b VALUES (2, 'y'), (3, 'z')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let plans = plan(
            &session,
            parse("SELECT id, tag FROM u_a UNION SELECT id, tag FROM u_b ORDER BY id, tag")
                .unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows.len(), 3);
            }
            _ => panic!("expected rows"),
        }
        let plans = plan(
            &session,
            parse("SELECT id FROM u_a UNION ALL SELECT id FROM u_b ORDER BY id").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows.len(), 4);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn intersect_matching_literals_returns_one_row() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("SELECT 1 AS n INTERSECT SELECT 1 AS n").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["n".to_string()]);
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            other => panic!("expected one INTERSECT row, got {other:?}"),
        }
    }

    #[test]
    fn intersect_disjoint_literals_returns_zero_rows() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("SELECT 1 AS n INTERSECT SELECT 2 AS n").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["n".to_string()]);
                assert!(rows.is_empty());
            }
            other => panic!("expected empty INTERSECT, got {other:?}"),
        }
    }

    #[test]
    fn intersect_column_count_mismatch_is_errno_1222() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("SELECT 1 AS n INTERSECT SELECT 1 AS n, 2 AS m").unwrap(),
        );
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code: 1222, .. }) => {}
            other => panic!("expected errno 1222, got {other:?}"),
        }
    }

    #[test]
    fn intersect_distinct_dedupes_and_union_all_unchanged() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE i_a (id INT)",
            "CREATE TABLE i_b (id INT)",
            "INSERT INTO i_a VALUES (1), (1), (2)",
            "INSERT INTO i_b VALUES (1), (3)",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let plans = plan(
            &session,
            parse("SELECT id FROM i_a INTERSECT SELECT id FROM i_b").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            other => panic!("expected distinct INTERSECT, got {other:?}"),
        }
        let plans = plan(
            &session,
            parse("SELECT id FROM i_a UNION ALL SELECT id FROM i_b ORDER BY id").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows.len(), 5);
            }
            other => panic!("expected UNION ALL duplicates preserved, got {other:?}"),
        }
    }

    #[test]
    fn intersect_all_is_unsupported() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("SELECT 1 AS n INTERSECT ALL SELECT 1 AS n").unwrap(),
        );
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Message(message)) => {
                assert!(
                    message.to_ascii_uppercase().contains("INTERSECT ALL"),
                    "unexpected message: {message}"
                );
            }
            other => panic!("expected INTERSECT ALL unsupported, got {other:?}"),
        }
    }

    #[test]
    fn except_identical_literals_returns_zero_rows() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(&session, parse("SELECT 1 EXCEPT SELECT 1").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert!(rows.is_empty());
            }
            other => panic!("expected empty EXCEPT, got {other:?}"),
        }
    }

    #[test]
    fn except_disjoint_literals_returns_left_row() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(&session, parse("SELECT 1 EXCEPT SELECT 2").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            other => panic!("expected EXCEPT row 1, got {other:?}"),
        }
    }

    #[test]
    fn except_column_count_mismatch_is_errno_1222() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("SELECT 1 AS n EXCEPT SELECT 1 AS n, 2 AS m").unwrap(),
        );
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code: 1222, .. }) => {}
            other => panic!("expected errno 1222, got {other:?}"),
        }
    }

    #[test]
    fn projection_needs_eval_for_convert_using() {
        use sqlparser::ast::{SetExpr, Statement};
        let stmts = parse("SELECT CONVERT('abc' USING utf8mb4)").unwrap();
        let Statement::Query(q) = &stmts[0] else {
            panic!("expected query");
        };
        let SetExpr::Select(select) = q.body.as_ref() else {
            panic!("expected select");
        };
        assert!(
            projection_needs_eval(&select.projection),
            "CONVERT USING must use eval projection path"
        );
    }

    #[test]
    fn convert_charset_top_level_returns_abc() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("SELECT CONVERT('abc' USING utf8mb4)").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["abc".to_string()]]);
            }
            other => panic!("expected CONVERT rows, got {other:?}"),
        }
    }

    #[test]
    fn values_row_top_level_returns_column_0() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(&session, parse("VALUES ROW(1), ROW(2)").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["column_0".to_string()]);
                assert_eq!(rows, &vec![vec!["1".to_string()], vec!["2".to_string()]]);
            }
            other => panic!("expected VALUES rows, got {other:?}"),
        }
    }

    #[test]
    fn values_row_in_from_derived_table() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("SELECT column_0 FROM (VALUES ROW(1), ROW(2)) AS t ORDER BY column_0").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string()], vec!["2".to_string()]]);
            }
            other => panic!("expected derived VALUES rows, got {other:?}"),
        }
    }

    #[test]
    fn values_row_column_count_mismatch_is_errno_1136() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(&session, parse("VALUES ROW(1), ROW(1, 2)").unwrap());
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code: 1136, .. }) => {}
            other => panic!("expected errno 1136, got {other:?}"),
        }
    }

    #[test]
    fn insert_values_row_list_unchanged() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE vr_t (id INT PRIMARY KEY, name VARCHAR(8))",
            "INSERT INTO vr_t VALUES (1, 'a'), (2, 'b')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let plans = plan(
            &session,
            parse("SELECT id, name FROM vr_t ORDER BY id").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    &vec![
                        vec!["1".to_string(), "a".to_string()],
                        vec!["2".to_string(), "b".to_string()],
                    ]
                );
            }
            other => panic!("expected INSERT VALUES rows, got {other:?}"),
        }
    }

    #[test]
    fn except_all_keeps_unmatched_left_duplicate() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE e_a (id INT)",
            "CREATE TABLE e_b (id INT)",
            "INSERT INTO e_a VALUES (1), (1)",
            "INSERT INTO e_b VALUES (1)",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let plans = plan(
            &session,
            parse("SELECT id FROM e_a EXCEPT ALL SELECT id FROM e_b").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            other => panic!("expected one leftover EXCEPT ALL row, got {other:?}"),
        }
        let plans = plan(
            &session,
            parse("SELECT id FROM e_a EXCEPT SELECT id FROM e_b").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert!(rows.is_empty());
            }
            other => panic!("expected empty distinct EXCEPT, got {other:?}"),
        }
        let plans = plan(
            &session,
            parse("SELECT id FROM e_a UNION ALL SELECT id FROM e_b ORDER BY id").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows.len(), 3);
            }
            other => panic!("expected UNION ALL duplicates preserved, got {other:?}"),
        }
        let plans = plan(
            &session,
            parse("SELECT 1 AS n INTERSECT SELECT 1 AS n").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            other => panic!("expected INTERSECT unchanged, got {other:?}"),
        }
    }

    #[test]
    fn full_outer_join_null_pads_both_unmatched_sides() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE fo_a (id INT, name VARCHAR(8))",
            "CREATE TABLE fo_b (a_id INT, label VARCHAR(8))",
            "INSERT INTO fo_a VALUES (1, 'alice')",
            "INSERT INTO fo_a VALUES (2, 'bob')",
            "INSERT INTO fo_b VALUES (1, 'x')",
            "INSERT INTO fo_b VALUES (3, 'y')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let expected = vec![
            vec!["1".to_string(), "alice".to_string(), "x".to_string()],
            vec!["2".to_string(), "bob".to_string(), String::new()],
            vec![String::new(), String::new(), "y".to_string()],
        ];
        for sql in [
            "SELECT fo_a.id, fo_a.name, fo_b.label FROM fo_a FULL OUTER JOIN fo_b ON fo_a.id = fo_b.a_id",
            "SELECT fo_a.id, fo_a.name, fo_b.label FROM fo_a FULL JOIN fo_b ON fo_a.id = fo_b.a_id",
            "SELECT fo_a.id, fo_a.name, fo_b.label FROM fo_a LEFT JOIN fo_b ON fo_a.id = fo_b.a_id UNION ALL SELECT fo_a.id, fo_a.name, fo_b.label FROM fo_a RIGHT JOIN fo_b ON fo_a.id = fo_b.a_id WHERE fo_a.id IS NULL",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            let results = exec.execute(&mut session, &plans, None).unwrap();
            match &results[0] {
                QueryResult::Rows { rows, .. } => {
                    assert_eq!(rows, &expected, "{sql}");
                }
                other => panic!("expected FULL OUTER JOIN rows for {sql}, got {other:?}"),
            }
        }
        let plans = plan(
            &session,
            parse(
                "SELECT fo_a.id, fo_b.label FROM fo_a LEFT JOIN fo_b ON fo_a.id = fo_b.a_id ORDER BY fo_a.id",
            )
            .unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    &vec![
                        vec!["1".to_string(), "x".to_string()],
                        vec!["2".to_string(), String::new()],
                    ]
                );
            }
            other => panic!("expected LEFT JOIN unchanged, got {other:?}"),
        }
    }

    #[test]
    fn left_outer_join_null_pads_unmatched() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE oj_a (id INT, name VARCHAR(8))",
            "CREATE TABLE oj_b (a_id INT, label VARCHAR(8))",
            "INSERT INTO oj_a VALUES (1, 'alice')",
            "INSERT INTO oj_a VALUES (2, 'bob')",
            "INSERT INTO oj_b VALUES (1, 'x')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let plans = plan(
            &session,
            parse(
                "SELECT oj_a.id, oj_b.label FROM oj_a LEFT JOIN oj_b ON oj_a.id = oj_b.a_id ORDER BY oj_a.id",
            )
            .unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    &vec![
                        vec!["1".to_string(), "x".to_string()],
                        vec!["2".to_string(), String::new()],
                    ]
                );
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn where_is_null() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE nullable_t (id INT, note VARCHAR(16))",
            "INSERT INTO nullable_t VALUES (1, NULL)",
            "INSERT INTO nullable_t VALUES (2, 'ok')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let plans = plan(
            &session,
            parse("SELECT id FROM nullable_t WHERE note IS NULL").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["id".to_string()]);
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            _ => panic!("expected rows"),
        }

        let plans = plan(
            &session,
            parse("SELECT id FROM nullable_t WHERE note IS NOT NULL").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["2".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn alter_table_add_column() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE alter_t (id INT)",
            "INSERT INTO alter_t VALUES (1)",
            "ALTER TABLE alter_t ADD COLUMN note VARCHAR(16)",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let plans = plan(&session, parse("SELECT id, note FROM alter_t").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["id".to_string(), "note".to_string()]);
                assert_eq!(rows, &vec![vec!["1".to_string(), "".to_string()]]);
            }
            _ => panic!("expected rows"),
        }

        let plans = plan(&session, parse("DESCRIBE alter_t").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[1][0], "note");
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn alter_table_add_column_mysql_shorthand() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE alter_t2 (id INT)",
            "ALTER TABLE alter_t2 ADD score INT",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let meta = session.catalog.get_table("alter_t2").unwrap();
        assert_eq!(meta.columns.len(), 2);
        assert_eq!(meta.columns[1].name, "score");
    }

    #[test]
    fn rename_table_multi_pair_swap() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE rt_t1 (id INT PRIMARY KEY, tag VARCHAR(8))",
            "CREATE TABLE rt_t2 (id INT PRIMARY KEY, tag VARCHAR(8))",
            "INSERT INTO rt_t1 VALUES (1, 'from_t1')",
            "INSERT INTO rt_t2 VALUES (2, 'from_t2')",
            "RENAME TABLE rt_t1 TO rt_t1_old, rt_t2 TO rt_t1",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        assert!(session.catalog.get_table("rt_t2").is_none());
        assert!(session.catalog.get_table("rt_t1_old").is_some());

        let plans = plan(&session, parse("SELECT tag FROM rt_t1").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["from_t2".to_string()]]);
            }
            other => panic!("expected rt_t1 rows from old t2, got {other:?}"),
        }
        let plans = plan(&session, parse("SELECT tag FROM rt_t1_old").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["from_t1".to_string()]]);
            }
            other => panic!("expected rt_t1_old rows, got {other:?}"),
        }
    }

    #[test]
    fn rename_table_unknown_table_is_1146_no_partial_apply() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE rt_ok (id INT)",
            "INSERT INTO rt_ok VALUES (1)",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let plans = plan(
            &session,
            parse("RENAME TABLE rt_ok TO rt_ok2, no_such TO x").unwrap(),
        );
        match exec.execute(&mut session, &plans, None).unwrap_err() {
            ExecError::Storage(_) => {}
            other => panic!("expected Storage/1146, got {other:?}"),
        }
        assert!(session.catalog.get_table("rt_ok").is_some());
        assert!(session.catalog.get_table("rt_ok2").is_none());

        let plans = plan(&session, parse("SELECT id FROM rt_ok").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            other => panic!("expected rt_ok row, got {other:?}"),
        }
    }

    #[test]
    fn rename_table_name_conflict_is_1050() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE rt_a (id INT)",
            "CREATE TABLE rt_b (id INT)",
            "CREATE TABLE rt_c (id INT)",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let plans = plan(
            &session,
            parse("RENAME TABLE rt_a TO rt_c, rt_b TO rt_d").unwrap(),
        );
        match exec.execute(&mut session, &plans, None).unwrap_err() {
            ExecError::Mysql { code, .. } => assert_eq!(code, 1050),
            other => panic!("expected errno 1050, got {other:?}"),
        }
        assert!(session.catalog.get_table("rt_a").is_some());
        assert!(session.catalog.get_table("rt_b").is_some());
    }

    #[test]
    fn alter_table_drop_rename_modify_and_rename_table() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE alt (id INT, extra VARCHAR(8), name VARCHAR(16))",
            "INSERT INTO alt VALUES (1, 'x', 'alice')",
            "ALTER TABLE alt DROP COLUMN extra",
            "ALTER TABLE alt RENAME COLUMN name TO label",
            "ALTER TABLE alt MODIFY COLUMN label VARCHAR(32) NOT NULL",
            "ALTER TABLE alt RENAME TO alt2",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        assert!(session.catalog.get_table("alt").is_none());
        let meta = session.catalog.get_table("alt2").unwrap();
        assert_eq!(meta.columns.len(), 2);
        assert_eq!(meta.columns[1].name, "label");
        assert!(!meta.columns[1].nullable);

        let plans = plan(&session, parse("SELECT * FROM alt2").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["id".to_string(), "label".to_string()]);
                assert_eq!(rows, &vec![vec!["1".to_string(), "alice".to_string()]]);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn information_schema_tables_and_columns() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let create = parse("CREATE TABLE t (id INT)").unwrap();
        let plans = plan(&session, create);
        exec.execute(&mut session, &plans, None).unwrap();

        let tables = parse("SELECT * FROM information_schema.tables").unwrap();
        let plans = plan(&session, tables);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "TABLE_CATALOG");
                assert_eq!(columns[1], "TABLE_SCHEMA");
                assert_eq!(
                    rows,
                    &vec![vec![
                        "def".to_string(),
                        "rusql".to_string(),
                        "t".to_string(),
                        "BASE TABLE".to_string(),
                        rusql_core::DISPLAY_EMPTY.to_string(),
                    ]]
                );
            }
            _ => panic!("expected rows"),
        }

        let cols =
            parse("SELECT * FROM information_schema.columns WHERE table_name = 't'").unwrap();
        let plans = plan(&session, cols);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0][2], "id");
                assert_eq!(rows[0][4], "int");
                assert_eq!(rows[0][7], "utf8mb4_unicode_ci");
                assert_eq!(rows[0][8], "");
                assert_eq!(rows[0][9], "");
                assert_eq!(rows[0][10], "");
                assert_eq!(rows[0][11], rusql_core::DISPLAY_EMPTY);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn information_schema_events_query_and_show_events_columns() {
        use rusql_core::ProgramStore;
        use rusql_sql::try_parse_stored_program;
        use rusql_storage::HeapEngine;

        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let mut store = ProgramStore::default();
        let mut program_engine = HeapEngine::new();

        let plans = plan(
            &session,
            parse("SELECT EVENT_NAME FROM information_schema.EVENTS").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert!(
                    columns.iter().any(|c| c == "EVENT_NAME"),
                    "EVENT_NAME must be present, got {columns:?}"
                );
                assert!(rows.is_empty());
            }
            other => {
                panic!("empty information_schema.EVENTS must not be errno 1146, got {other:?}")
            }
        }

        let create = try_parse_stored_program(
            "CREATE EVENT e ON SCHEDULE EVERY 1 HOUR COMMENT 'hi' DO SELECT 1",
        )
        .unwrap();
        execute_stored_program(&mut program_engine, &mut session, &mut store, create, None)
            .unwrap();

        let plans = plan(
            &session,
            parse("SELECT EVENT_NAME FROM information_schema.EVENTS").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                let name_i = columns.iter().position(|c| c == "EVENT_NAME").unwrap();
                let comment_i = columns.iter().position(|c| c == "EVENT_COMMENT").unwrap();
                let last_i = columns.iter().position(|c| c == "LAST_EXECUTED").unwrap();
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0][name_i], "e");
                assert_eq!(rows[0][comment_i], "hi");
                assert_eq!(rows[0][last_i], "");
            }
            other => panic!("expected EVENTS catalog row, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("SELECT EVENT_NAME FROM information_schema.events").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => assert_eq!(rows.len(), 1),
            other => panic!("lowercase information_schema.events must work, got {other:?}"),
        }

        let (show_cols, show_rows) = show_events_rows(&mut exec, &mut session, "SHOW EVENTS");
        assert_eq!(show_cols.len(), 15);
        assert_eq!(show_rows.len(), 1);
    }

    #[test]
    fn table_constraints_pk_unique_fk_where_and_unknown_1146() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();

        let plans = plan(
            &session,
            parse("CREATE TABLE gap_tc (id INT PRIMARY KEY)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();

        let plans = plan(
            &session,
            parse(
                "SELECT CONSTRAINT_NAME FROM information_schema.TABLE_CONSTRAINTS WHERE TABLE_NAME = 'gap_tc'",
            )
            .unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["CONSTRAINT_NAME".to_string()]);
                assert_eq!(rows, &vec![vec!["PRIMARY".to_string()]]);
            }
            other => panic!("expected PRIMARY CONSTRAINT_NAME, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("SELECT CONSTRAINT_NAME FROM information_schema.table_constraints WHERE TABLE_NAME = 'gap_tc'")
                .unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["PRIMARY".to_string()]]);
            }
            other => panic!("lowercase table_constraints must work, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("CREATE TABLE tc_uq (id INT PRIMARY KEY, name VARCHAR(8) UNIQUE)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let plans = plan(
            &session,
            parse(
                "SELECT CONSTRAINT_NAME, CONSTRAINT_TYPE FROM information_schema.TABLE_CONSTRAINTS WHERE TABLE_NAME = 'tc_uq' ORDER BY CONSTRAINT_TYPE, CONSTRAINT_NAME",
            )
            .unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert!(
                    rows.iter()
                        .any(|r| r[0] == "PRIMARY" && r[1] == "PRIMARY KEY"),
                    "missing PK row: {rows:?}"
                );
                assert!(
                    rows.iter().any(|r| r[0] == "name" && r[1] == "UNIQUE"),
                    "missing UNIQUE row: {rows:?}"
                );
                assert!(rows.iter().all(|r| r[1] != "CHECK"));
            }
            other => panic!("expected UNIQUE + PK rows, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("CREATE TABLE tc_parent (id INT PRIMARY KEY)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let plans = plan(
            &session,
            parse(
                "CREATE TABLE tc_child (id INT PRIMARY KEY, parent_id INT, CONSTRAINT fk_tc_child FOREIGN KEY (parent_id) REFERENCES tc_parent (id))",
            )
            .unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let plans = plan(
            &session,
            parse(
                "SELECT CONSTRAINT_NAME, CONSTRAINT_TYPE FROM information_schema.TABLE_CONSTRAINTS WHERE TABLE_NAME = 'tc_child' ORDER BY CONSTRAINT_TYPE, CONSTRAINT_NAME",
            )
            .unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert!(
                    rows.iter()
                        .any(|r| r[0] == "fk_tc_child" && r[1] == "FOREIGN KEY"),
                    "missing FK row: {rows:?}"
                );
                assert!(
                    rows.iter()
                        .any(|r| r[0] == "PRIMARY" && r[1] == "PRIMARY KEY"),
                    "missing child PK: {rows:?}"
                );
            }
            other => panic!("expected FK + PK rows, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse(
                "SELECT CONSTRAINT_NAME FROM information_schema.KEY_COLUMN_USAGE WHERE TABLE_NAME = 'tc_child'",
            )
            .unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows.len(), 1);
                assert!(
                    rows[0].iter().any(|c| c == "fk_tc_child"),
                    "KEY_COLUMN_USAGE must still list the FK, got {rows:?}"
                );
            }
            other => panic!("KEY_COLUMN_USAGE unchanged expected FK row, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("SELECT * FROM information_schema.NO_SUCH_IS_TABLE").unwrap(),
        );
        let err = exec.execute(&mut session, &plans, None).unwrap_err();
        assert!(
            matches!(err, ExecError::Mysql { code: 1109, .. }),
            "unknown information_schema table must be errno 1109, got {err:?}"
        );
    }

    #[test]
    fn information_schema_processlist_id_matches_connection_id() {
        use rusql_core::ConnectionRegistry;
        use std::sync::Arc;

        let mut session = Session::new(11, "root");
        let mut exec = heap_executor();

        let plans = plan(
            &session,
            parse("SELECT ID FROM information_schema.PROCESSLIST").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["ID".to_string()]);
                assert!(
                    rows.iter().any(|r| r[0] == "11"),
                    "PROCESSLIST ID must match CONNECTION_ID, got {rows:?}"
                );
            }
            other => panic!("expected PROCESSLIST ID, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("SELECT ID FROM information_schema.processlist").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert!(
                    rows.iter().any(|r| r[0] == "11"),
                    "lowercase processlist must include current id, got {rows:?}"
                );
            }
            other => panic!("lowercase processlist must work, got {other:?}"),
        }

        let cid = plan(&session, parse("SELECT CONNECTION_ID()").unwrap());
        let cid_rows = exec.execute(&mut session, &cid, None).unwrap();
        let connection_id = match &cid_rows[0] {
            QueryResult::Rows { rows, .. } => rows[0][0].clone(),
            other => panic!("expected CONNECTION_ID, got {other:?}"),
        };
        assert_eq!(connection_id, "11");

        let registry = Arc::new(ConnectionRegistry::new());
        registry.register(11, "root", "%", "rusql");
        registry.register(12, "app", "%", "rusql");
        session.process_list = Some(registry);

        let plans = plan(
            &session,
            parse("SELECT ID FROM information_schema.PROCESSLIST").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert!(rows.iter().any(|r| r[0] == "11"));
                assert!(rows.iter().any(|r| r[0] == "12"));
            }
            other => panic!("expected registry IDs, got {other:?}"),
        }

        let plans = plan(&session, parse("SHOW PROCESSLIST").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "Id");
                assert_eq!(columns.len(), 8);
                assert!(rows.iter().any(|r| r[0] == "11"));
                assert!(rows.iter().any(|r| r[0] == "12"));
            }
            other => panic!("SHOW PROCESSLIST must stay M53 columns, got {other:?}"),
        }
    }

    #[test]
    fn information_schema_parameters_query_empty_and_unknown_1146() {
        use rusql_core::{FunctionMeta, ProcedureMeta, DEFAULT_SCHEMA};

        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();

        let plans = plan(
            &session,
            parse("SELECT SPECIFIC_NAME FROM information_schema.PARAMETERS LIMIT 1").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["SPECIFIC_NAME".to_string()]);
                assert!(
                    rows.is_empty(),
                    "empty PARAMETERS catalog must be 0 rows, got {rows:?}"
                );
            }
            other => panic!("expected PARAMETERS rows, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("SELECT SPECIFIC_NAME FROM information_schema.parameters LIMIT 1").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert!(rows.is_empty());
            }
            other => panic!("lowercase parameters must work, got {other:?}"),
        }

        session.catalog.create_procedure(ProcedureMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "gap_param".into(),
            body: vec!["SELECT 1".into()],
            parameters: Vec::new(),
        });
        session.catalog.create_function(FunctionMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "gap_fn".into(),
            return_type: "INT".into(),
            return_expr: "1".into(),
            body: Vec::new(),
            deterministic: false,
        });
        let plans = plan(
            &session,
            parse(
                "SELECT SPECIFIC_NAME, PARAMETER_MODE, PARAMETER_NAME, DATA_TYPE FROM information_schema.PARAMETERS LIMIT 1",
            )
            .unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(
                    columns,
                    &vec![
                        "SPECIFIC_NAME".to_string(),
                        "PARAMETER_MODE".to_string(),
                        "PARAMETER_NAME".to_string(),
                        "DATA_TYPE".to_string(),
                    ]
                );
                assert!(
                    rows.is_empty(),
                    "zero-arg CREATE PROCEDURE must not invent parameters, got {rows:?}"
                );
            }
            other => panic!("expected projected PARAMETERS columns, got {other:?}"),
        }

        let (columns, rows) =
            show_create_procedure_rows(&mut exec, &mut session, "SHOW CREATE PROCEDURE gap_param");
        assert_eq!(columns[0], "Procedure");
        assert_eq!(rows.len(), 1);
        assert!(
            rows[0][2].contains("CREATE PROCEDURE `gap_param`()"),
            "SHOW CREATE PROCEDURE empty list for zero-arg procedure, got {}",
            rows[0][2]
        );

        let plans = plan(
            &session,
            parse("SELECT * FROM information_schema.NO_SUCH_IS_TABLE").unwrap(),
        );
        let err = exec.execute(&mut session, &plans, None).unwrap_err();
        assert!(
            matches!(err, ExecError::Mysql { code: 1109, .. }),
            "unknown information_schema table must be errno 1109, got {err:?}"
        );
    }

    #[test]
    fn collation_order_by_and_where_eq() {
        use rusql_core::corpus::EQUAL_PAIRS;
        use rusql_core::DEFAULT_COLLATION;

        // ASCII-only sort corpus (UTF-8 literals may round-trip via sqlparser on some hosts).
        const SORT_ASC: &[&str] = &[
            "alpha", "Bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india",
            "juliet", "kilo",
        ];

        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("CREATE TABLE names (id INT, name VARCHAR(64))").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();

        for (i, s) in SORT_ASC.iter().enumerate() {
            let sql = format!("INSERT INTO names VALUES ({}, '{s}')", i + 1);
            let plans = plan(&session, parse(&sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let plans = plan(
            &session,
            parse("SELECT name FROM names ORDER BY name").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                let got: Vec<_> = rows.iter().map(|r| r[0].as_str()).collect();
                assert_eq!(got.len(), SORT_ASC.len());
                for w in got.windows(2) {
                    assert!(
                        DEFAULT_COLLATION.compare(w[0], w[1]).is_le(),
                        "not sorted: {:?} vs {:?}",
                        w[0],
                        w[1]
                    );
                }
            }
            _ => panic!("expected rows"),
        }

        let mut session2 = Session::new(2, "root");
        let mut exec2 = heap_executor();
        let plans = plan(
            &session2,
            parse("CREATE TABLE eq_t (id INT, name VARCHAR(64))").unwrap(),
        );
        exec2.execute(&mut session2, &plans, None).unwrap();
        for (i, (stored, _)) in EQUAL_PAIRS.iter().enumerate() {
            if !stored.is_ascii() {
                continue;
            }
            let sql = format!("INSERT INTO eq_t VALUES ({}, '{stored}')", i + 1);
            let plans = plan(&session2, parse(&sql).unwrap());
            exec2.execute(&mut session2, &plans, None).unwrap();
        }
        for (stored, query) in EQUAL_PAIRS {
            if !stored.is_ascii() {
                continue;
            }
            let sql = format!("SELECT id FROM eq_t WHERE name = '{query}'");
            let plans = plan(&session2, parse(&sql).unwrap());
            let results = exec2.execute(&mut session2, &plans, None).unwrap();
            match &results[0] {
                QueryResult::Rows { rows, .. } => {
                    assert!(
                        !rows.is_empty(),
                        "WHERE name = '{query}' should match stored '{stored}'"
                    );
                }
                _ => panic!("expected rows"),
            }
        }
    }

    #[test]
    fn show_collation_lists_supported_collations() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(&session, parse("SHOW COLLATION").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "Collation");
                assert!(rows.iter().any(|r| r[0] == "utf8mb4_unicode_ci"));
                assert!(rows.iter().any(|r| r[0] == "utf8mb4_0900_ai_ci"));
                let default_row = rows.iter().find(|r| r[0] == "utf8mb4_unicode_ci").unwrap();
                assert_eq!(default_row[3], "Yes");
                let ai_row = rows.iter().find(|r| r[0] == "utf8mb4_0900_ai_ci").unwrap();
                assert_eq!(ai_row[3], "");
            }
            _ => panic!("expected rows"),
        }
    }

    fn show_variables_rows(
        exec: &mut Executor<HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected SHOW VARIABLES rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn show_variables_stub_catalog_session_global_and_like() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let (columns, rows) = show_variables_rows(&mut exec, &mut session, "SHOW VARIABLES");
        assert_eq!(
            columns,
            vec!["Variable_name".to_string(), "Value".to_string()]
        );
        assert!(rows.iter().any(|r| r[0] == "autocommit" && r[1] == "1"));
        assert!(rows
            .iter()
            .any(|r| r[0] == "tx_isolation" && r[1] == "REPEATABLE-READ"));
        assert!(rows.iter().any(|r| r[0] == "transaction_isolation"));
        assert!(rows
            .iter()
            .any(|r| r[0] == "auto_increment_increment" && r[1] == "1"));

        let (_, session_rows) =
            show_variables_rows(&mut exec, &mut session, "SHOW SESSION VARIABLES");
        let (_, global_rows) =
            show_variables_rows(&mut exec, &mut session, "SHOW GLOBAL VARIABLES");
        assert_eq!(session_rows, rows);
        assert_eq!(global_rows, rows);

        let (_, like_rows) = show_variables_rows(
            &mut exec,
            &mut session,
            "SHOW VARIABLES LIKE 'auto_increment%'",
        );
        assert_eq!(
            like_rows,
            vec![vec![
                "auto_increment_increment".to_string(),
                "1".to_string()
            ]]
        );

        let (_, miss) = show_variables_rows(
            &mut exec,
            &mut session,
            "SHOW VARIABLES LIKE 'not_a_real_var%'",
        );
        assert!(miss.is_empty());
    }

    fn show_status_rows(
        exec: &mut Executor<HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected SHOW STATUS rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn show_status_stub_catalog_session_global_and_like() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let (columns, rows) = show_status_rows(&mut exec, &mut session, "SHOW STATUS");
        assert_eq!(
            columns,
            vec!["Variable_name".to_string(), "Value".to_string()]
        );
        assert!(rows.iter().any(|r| r[0] == "Uptime" && r[1] == "0"));
        assert!(rows
            .iter()
            .any(|r| r[0] == "Threads_connected" && r[1] == "1"));
        assert!(rows
            .iter()
            .any(|r| r[0] == "Threads_running" && r[1] == "1"));
        assert!(rows.iter().any(|r| r[0] == "Questions" && r[1] == "0"));
        assert!(rows.iter().any(|r| r[0] == "Slow_queries" && r[1] == "0"));
        assert!(rows.iter().any(|r| r[0] == "Open_tables" && r[1] == "0"));
        assert!(rows.iter().any(|r| r[0] == "Connections" && r[1] == "1"));
        assert!(rows
            .iter()
            .any(|r| r[0] == "Aborted_connects" && r[1] == "0"));
        assert!(rows.iter().any(|r| r[0] == "Bytes_received" && r[1] == "0"));
        assert!(rows.iter().any(|r| r[0] == "Bytes_sent" && r[1] == "0"));

        let (_, session_rows) = show_status_rows(&mut exec, &mut session, "SHOW SESSION STATUS");
        let (_, global_rows) = show_status_rows(&mut exec, &mut session, "SHOW GLOBAL STATUS");
        assert_eq!(session_rows, rows);
        assert_eq!(global_rows, rows);

        let (_, like_rows) =
            show_status_rows(&mut exec, &mut session, "SHOW STATUS LIKE 'Threads%'");
        let names: Vec<_> = like_rows.iter().map(|r| r[0].as_str()).collect();
        assert_eq!(names, vec!["Threads_connected", "Threads_running"]);

        let (_, miss) = show_status_rows(
            &mut exec,
            &mut session,
            "SHOW STATUS LIKE 'not_a_real_status%'",
        );
        assert!(miss.is_empty());
    }

    fn show_table_status_rows(
        exec: &mut Executor<HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected SHOW TABLE STATUS rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn show_table_status_current_db_like_and_show_status_unchanged() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE sts_a (id INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(16))",
            "CREATE TABLE sts_b (id INT PRIMARY KEY)",
            "INSERT INTO sts_a (name) VALUES ('x')",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let (columns, rows) = show_table_status_rows(&mut exec, &mut session, "SHOW TABLE STATUS");
        assert_eq!(
            columns,
            show_table_status::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        let names: Vec<_> = rows.iter().map(|r| r[0].as_str()).collect();
        assert_eq!(names, vec!["sts_a", "sts_b"]);
        let a = rows.iter().find(|r| r[0] == "sts_a").unwrap();
        assert_eq!(a[1], "InnoDB");
        assert_eq!(a[2], "10");
        assert_eq!(a[3], "Dynamic");
        assert_eq!(a[4], "1");
        assert_eq!(a[10], "2");
        assert_eq!(a[14], info_schema::DEFAULT_COLLATION);
        let b = rows.iter().find(|r| r[0] == "sts_b").unwrap();
        assert_eq!(b[4], "0");
        assert_eq!(b[10], "");

        let show_tables = show_table_status_rows(&mut exec, &mut session, "SHOW TABLES");
        let table_names: Vec<_> = show_tables.1.iter().map(|r| r[0].as_str()).collect();
        assert_eq!(table_names, names);

        let (_, like_rows) =
            show_table_status_rows(&mut exec, &mut session, "SHOW TABLE STATUS LIKE 'sts_a%'");
        assert_eq!(like_rows.len(), 1);
        assert_eq!(like_rows[0][0], "sts_a");

        let (_, miss) =
            show_table_status_rows(&mut exec, &mut session, "SHOW TABLE STATUS LIKE 'no_such%'");
        assert!(miss.is_empty());

        let (status_cols, status_rows) = show_status_rows(&mut exec, &mut session, "SHOW STATUS");
        assert_eq!(
            status_cols,
            vec!["Variable_name".to_string(), "Value".to_string()]
        );
        assert!(status_rows.iter().any(|r| r[0] == "Uptime" && r[1] == "0"));

        let plans = plan(&session, parse("CREATE DATABASE sts_db").unwrap());
        exec.execute(&mut session, &plans, None).unwrap();
        session.database = "sts_db".into();
        let plans = plan(
            &session,
            parse("CREATE TABLE only_here (id INT PRIMARY KEY)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        session.database = "rusql".into();
        let (_, from_rows) =
            show_table_status_rows(&mut exec, &mut session, "SHOW TABLE STATUS FROM sts_db");
        assert_eq!(from_rows.len(), 1);
        assert_eq!(from_rows[0][0], "only_here");
    }

    fn show_engines_rows(
        exec: &mut Executor<HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected SHOW ENGINES rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn show_engines_stub_catalog_and_neighbors_unchanged() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let (columns, rows) = show_engines_rows(&mut exec, &mut session, "SHOW ENGINES");
        assert_eq!(
            columns,
            show_engines::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        let innodb = rows.iter().find(|r| r[0] == "InnoDB").expect("InnoDB");
        assert_eq!(innodb[1], "DEFAULT");
        assert_eq!(innodb[3], "YES");
        assert_eq!(innodb[4], "YES");
        assert_eq!(innodb[5], "YES");
        assert!(rows.iter().any(|r| r[0] == "MEMORY" && r[1] == "YES"));
        assert!(rows.iter().any(|r| r[0] == "MyISAM" && r[1] == "YES"));
        assert!(rows
            .iter()
            .any(|r| r[0] == "PERFORMANCE_SCHEMA" && r[1] == "YES"));

        let (storage_cols, storage_rows) =
            show_engines_rows(&mut exec, &mut session, "SHOW STORAGE ENGINES");
        assert_eq!(storage_cols, columns);
        assert_eq!(storage_rows, rows);

        let plans = plan(
            &session,
            parse("CREATE TABLE eng_t (id INT PRIMARY KEY)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let (sts_cols, sts_rows) =
            show_table_status_rows(&mut exec, &mut session, "SHOW TABLE STATUS");
        assert_eq!(
            sts_cols,
            show_table_status::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert!(sts_rows.iter().any(|r| r[0] == "eng_t" && r[1] == "InnoDB"));

        let (status_cols, status_rows) = show_status_rows(&mut exec, &mut session, "SHOW STATUS");
        assert_eq!(
            status_cols,
            vec!["Variable_name".to_string(), "Value".to_string()]
        );
        assert!(status_rows.iter().any(|r| r[0] == "Uptime" && r[1] == "0"));
    }

    fn show_engine_status_rows(
        exec: &mut Executor<HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected SHOW ENGINE STATUS rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn innodb_status_live() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let conn = 424_242u64;
        struct End(u64);
        impl Drop for End {
            fn drop(&mut self) {
                rusql_storage::end_open_txn(self.0);
            }
        }
        let trx = rusql_storage::begin_open_txn(conn);
        let end = End(conn);
        rusql_storage::note_open_txn_lock(
            conn,
            rusql_storage::TxnLockNote::Record {
                table: "m193_live".into(),
                pk: "7".into(),
            },
        );
        rusql_storage::note_open_txn_lock(
            conn,
            rusql_storage::TxnLockNote::Gap {
                table: "m193_live".into(),
                low: "1".into(),
                high: "9".into(),
            },
        );
        let (_, rows) =
            show_engine_status_rows(&mut exec, &mut session, "SHOW ENGINE INNODB STATUS");
        let status = &rows[0][2];
        assert_eq!(rows[0][0], "InnoDB");
        assert_eq!(rows[0][1], "");
        assert!(status.contains("INNODB MONITOR OUTPUT"));
        assert!(status.contains(&format!("---TRANSACTION {trx}, ACTIVE")));
        assert!(status.contains(&format!("MySQL thread id {conn}")));
        assert!(status.contains("RECORD LOCK table m193_live"));
        assert!(status.contains("trx id"));
        assert!(status.contains("pk 7"));
        assert!(status.contains("GAP LOCK table m193_live"));
        assert!(!status.contains("BUFFER POOL"));
        assert!(!status.contains("SEMAPHORES"));
        drop(end);
        let (_, rows) =
            show_engine_status_rows(&mut exec, &mut session, "SHOW ENGINE INNODB STATUS");
        assert!(!rows[0][2].contains(&format!("MySQL thread id {conn}")));
        assert!(!rows[0][2].contains("m193_live"));
    }

    #[test]
    fn show_engine_innodb_status_stub_and_unknown_engine() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let (columns, rows) =
            show_engine_status_rows(&mut exec, &mut session, "SHOW ENGINE INNODB STATUS");
        assert_eq!(
            columns,
            show_engine_status::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], "InnoDB");
        assert_eq!(rows[0][1], "");
        assert!(rows[0][2].contains("INNODB MONITOR OUTPUT"));
        assert!(rows[0][2].contains("TRANSACTIONS"));
        assert!(rows[0][2].contains("LOCKS"));
        assert!(!rows[0][2].contains("BUFFER POOL"));

        let (lower_cols, lower_rows) =
            show_engine_status_rows(&mut exec, &mut session, "show engine innodb status");
        assert_eq!(lower_cols, columns);
        assert_eq!(lower_rows, rows);

        let plans = plan(&session, parse("SHOW ENGINE MUSQL STATUS").unwrap());
        let err = exec.execute(&mut session, &plans, None).unwrap_err();
        match err {
            ExecError::Mysql { code, message } => {
                assert_eq!(code, 1286);
                assert!(message.contains("MUSQL"));
            }
            other => panic!("expected errno 1286, got {other:?}"),
        }

        let (eng_cols, eng_rows) = show_engines_rows(&mut exec, &mut session, "SHOW ENGINES");
        assert_eq!(
            eng_cols,
            show_engines::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert!(eng_rows
            .iter()
            .any(|r| r[0] == "InnoDB" && r[1] == "DEFAULT"));
    }

    fn show_binary_logs_rows<E: StorageEngine>(
        exec: &mut Executor<E>,
        session: &mut Session,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected SHOW BINARY LOGS rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn show_binary_logs_empty_when_missing_and_neighbors_unchanged() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let (columns, rows) = show_binary_logs_rows(&mut exec, &mut session, "SHOW BINARY LOGS");
        assert_eq!(
            columns,
            show_binary_logs::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert!(rows.is_empty());

        let (master_cols, master_rows) =
            show_binary_logs_rows(&mut exec, &mut session, "SHOW MASTER LOGS");
        assert_eq!(master_cols, columns);
        assert_eq!(master_rows, rows);

        let (ev_cols, ev_rows) =
            show_binlog_events_rows(&mut exec, &mut session, "SHOW BINLOG EVENTS");
        assert_eq!(
            ev_cols,
            show_binlog_events::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert!(ev_rows.is_empty());

        let (eng_cols, eng_rows) = show_engines_rows(&mut exec, &mut session, "SHOW ENGINES");
        assert_eq!(
            eng_cols,
            show_engines::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert!(eng_rows
            .iter()
            .any(|r| r[0] == "InnoDB" && r[1] == "DEFAULT"));
    }

    #[test]
    fn show_binary_logs_lists_current_file_when_present() {
        let dir = std::env::temp_dir().join(format!(
            "rusql-exec-binary-logs-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let _writer = rusql_storage::BinlogWriter::open(&dir, 1).unwrap();
        let mut exec = Executor::new(rusql_storage::PersistentEngine::open(&dir).unwrap());
        let mut session = Session::new(1, "root");
        let (columns, rows) = show_binary_logs_rows(&mut exec, &mut session, "SHOW BINARY LOGS");
        assert_eq!(
            columns,
            vec!["Log_name".to_string(), "File_size".to_string()]
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], "binlog.000001");
        assert!(rows[0][1].parse::<u64>().unwrap() > 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn show_master_status_rows<E: StorageEngine>(
        exec: &mut Executor<E>,
        session: &mut Session,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected SHOW MASTER STATUS rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn show_master_status_empty_when_missing_and_binary_logs_unchanged() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let (columns, rows) =
            show_master_status_rows(&mut exec, &mut session, "SHOW MASTER STATUS");
        assert_eq!(
            columns,
            show_master_status::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert!(rows.is_empty());

        let (syn_cols, syn_rows) =
            show_master_status_rows(&mut exec, &mut session, "SHOW BINARY LOG STATUS");
        assert_eq!(syn_cols, columns);
        assert_eq!(syn_rows, rows);

        let (log_cols, log_rows) =
            show_binary_logs_rows(&mut exec, &mut session, "SHOW BINARY LOGS");
        assert_eq!(
            log_cols,
            show_binary_logs::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert!(log_rows.is_empty());
    }

    #[test]
    fn show_master_status_position_advances_after_insert() {
        let dir = std::env::temp_dir().join(format!(
            "rusql-exec-master-status-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut writer = rusql_storage::BinlogWriter::open(&dir, 1).unwrap();
        let before_pos = writer.current_position();
        let record = rusql_storage::WalRecord::from_insert("t", vec!["1".into()]);
        writer
            .append_commit(&dir, "rusql", std::slice::from_ref(&record))
            .unwrap();
        let mut exec = Executor::new(rusql_storage::PersistentEngine::open(&dir).unwrap());
        let mut session = Session::new(1, "root");
        let (columns, rows) =
            show_master_status_rows(&mut exec, &mut session, "SHOW MASTER STATUS");
        assert_eq!(
            columns,
            show_master_status::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], "binlog.000001");
        let pos: u32 = rows[0][1].parse().expect("Position");
        assert!(pos > before_pos);
        assert_eq!(pos, writer.current_position());
        assert!(rows[0][2].is_empty());
        assert!(rows[0][3].is_empty());
        assert!(
            !rows[0][4].is_empty(),
            "Executed_Gtid_Set after COMMIT (M176)"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gtid_executed_after_commit_and_select() {
        let dir = std::env::temp_dir().join(format!(
            "rusql-exec-gtid-exec-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut writer = rusql_storage::BinlogWriter::open(&dir, 1).unwrap();
        writer.gtid_state_mut().server_uuid = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".into();
        writer.gtid_state_mut().sequence = 0;
        let record = rusql_storage::WalRecord::from_insert("t", vec!["1".into()]);
        writer.append_commit(&dir, "rusql", &[record]).unwrap();
        let expected = writer.gtid_state().executed_gtid_set();
        drop(writer);
        let mut exec = Executor::new(rusql_storage::PersistentEngine::open(&dir).unwrap());
        let mut session = Session::new(1, "root");
        let plans = plan(&session, parse("SELECT @@global.gtid_executed").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows[0][0], expected);
            }
            other => panic!("expected gtid_executed row, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn show_binlog_events_rows<E: StorageEngine>(
        exec: &mut Executor<E>,
        session: &mut Session,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected SHOW BINLOG EVENTS rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn show_binlog_events_lists_format_desc_and_honors_limit() {
        let dir = std::env::temp_dir().join(format!(
            "rusql-exec-binlog-events-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut writer = rusql_storage::BinlogWriter::open(&dir, 1).unwrap();
        let record = rusql_storage::WalRecord::from_insert("t", vec!["1".into()]);
        writer.append_commit(&dir, "rusql", &[record]).unwrap();
        let mut exec = Executor::new(rusql_storage::PersistentEngine::open(&dir).unwrap());
        let mut session = Session::new(1, "root");

        let (columns, rows) =
            show_binlog_events_rows(&mut exec, &mut session, "SHOW BINLOG EVENTS");
        assert_eq!(
            columns,
            vec![
                "Log_name".to_string(),
                "Pos".to_string(),
                "Event_type".to_string(),
                "Server_id".to_string(),
                "End_log_pos".to_string(),
                "Info".to_string(),
            ]
        );
        assert!(
            rows.len() >= 2,
            "FORMAT_DESCRIPTION plus at least one DML event"
        );
        assert_eq!(rows[0][0], "binlog.000001");
        assert_eq!(rows[0][2], "Format_desc");
        assert!(rows.iter().any(|r| r[2] == "Table_map"));
        assert!(rows.iter().any(|r| r[2] == "Write_rows"));

        let (limited_cols, limited) =
            show_binlog_events_rows(&mut exec, &mut session, "SHOW BINLOG EVENTS LIMIT 1");
        assert_eq!(limited_cols, columns);
        assert_eq!(limited.len(), 1);
        assert_eq!(limited[0], rows[0]);

        let in_sql = "SHOW BINLOG EVENTS IN 'binlog.000001' LIMIT 1";
        let (_, in_rows) = show_binlog_events_rows(&mut exec, &mut session, in_sql);
        assert_eq!(in_rows, limited);

        let (log_cols, log_rows) =
            show_binary_logs_rows(&mut exec, &mut session, "SHOW BINARY LOGS");
        assert_eq!(
            log_cols,
            vec!["Log_name".to_string(), "File_size".to_string()]
        );
        assert_eq!(log_rows[0][0], "binlog.000001");

        let plans = plan(
            &session,
            parse("SHOW BINLOG EVENTS IN 'no_such_log'").unwrap(),
        );
        let err = exec.execute(&mut session, &plans, None).unwrap_err();
        match err {
            ExecError::Mysql { code, message } => {
                assert_eq!(code, 1220);
                assert!(message.contains("no_such_log"));
            }
            other => panic!("expected errno 1220, got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn show_character_set_rows(
        exec: &mut Executor<HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected SHOW CHARACTER SET rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn show_character_set_stub_catalog_like_and_neighbors_unchanged() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let (columns, rows) =
            show_character_set_rows(&mut exec, &mut session, "SHOW CHARACTER SET");
        assert_eq!(
            columns,
            show_character_set::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], "utf8mb4");
        assert_eq!(rows[0][2], info_schema::DEFAULT_COLLATION);
        assert_eq!(rows[0][3], "4");

        let (charset_cols, charset_rows) =
            show_character_set_rows(&mut exec, &mut session, "SHOW CHARSET");
        assert_eq!(charset_cols, columns);
        assert_eq!(charset_rows, rows);

        let (_, like_rows) =
            show_character_set_rows(&mut exec, &mut session, "SHOW CHARACTER SET LIKE 'utf8%'");
        assert_eq!(like_rows, rows);
        let (_, miss) = show_character_set_rows(
            &mut exec,
            &mut session,
            "SHOW CHARACTER SET LIKE 'no_such_charset%'",
        );
        assert!(miss.is_empty());

        let (eng_cols, eng_rows) = show_engines_rows(&mut exec, &mut session, "SHOW ENGINES");
        assert_eq!(
            eng_cols,
            show_engines::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert!(eng_rows
            .iter()
            .any(|r| r[0] == "InnoDB" && r[1] == "DEFAULT"));

        let plans = plan(&session, parse("SHOW COLLATION").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "Collation");
                assert!(rows.iter().any(|r| r[0] == "utf8mb4_unicode_ci"));
                assert!(rows.iter().any(|r| r[0] == "utf8mb4_0900_ai_ci"));
            }
            other => panic!("SHOW COLLATION must stay unchanged, got {other:?}"),
        }

        let plans = plan(&session, parse("SET CHARACTER SET utf8mb4").unwrap());
        exec.execute(&mut session, &plans, None).unwrap();
    }

    fn show_warnings_rows(
        exec: &mut Executor<HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected SHOW WARNINGS rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn show_warnings_empty_after_success_and_neighbors_unchanged() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(&session, parse("SELECT 1").unwrap());
        exec.execute(&mut session, &plans, None).unwrap();

        let (columns, rows) = show_warnings_rows(&mut exec, &mut session, "SHOW WARNINGS");
        assert_eq!(
            columns,
            show_warnings::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert!(rows.is_empty());

        let (err_cols, err_rows) = show_warnings_rows(&mut exec, &mut session, "SHOW ERRORS");
        assert_eq!(err_cols, columns);
        assert!(err_rows.is_empty());

        let (cs_cols, cs_rows) =
            show_character_set_rows(&mut exec, &mut session, "SHOW CHARACTER SET");
        assert_eq!(
            cs_cols,
            show_character_set::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(cs_rows.len(), 1);
        assert_eq!(cs_rows[0][0], "utf8mb4");

        let (eng_cols, eng_rows) = show_engines_rows(&mut exec, &mut session, "SHOW ENGINES");
        assert_eq!(
            eng_cols,
            show_engines::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert!(eng_rows
            .iter()
            .any(|r| r[0] == "InnoDB" && r[1] == "DEFAULT"));
    }

    fn show_create_database_rows(
        exec: &mut Executor<HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected SHOW CREATE DATABASE rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn show_create_database_stub_unknown_and_neighbors_unchanged() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();

        let (columns, rows) =
            show_create_database_rows(&mut exec, &mut session, "SHOW CREATE DATABASE rusql");
        assert_eq!(
            columns,
            show_create_database::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], "rusql");
        assert!(rows[0][1].contains("CREATE DATABASE `rusql`"));
        assert!(rows[0][1].contains("utf8mb4"));
        assert!(rows[0][1].contains(info_schema::DEFAULT_COLLATION));

        let plans = plan(&session, parse("CREATE DATABASE app_db").unwrap());
        exec.execute(&mut session, &plans, None).unwrap();
        let (schema_cols, schema_rows) =
            show_create_database_rows(&mut exec, &mut session, "SHOW CREATE SCHEMA app_db");
        assert_eq!(schema_cols, columns);
        assert_eq!(schema_rows[0][0], "app_db");
        assert!(schema_rows[0][1].contains("CREATE DATABASE `app_db`"));
        assert!(schema_rows[0][1].contains("utf8mb4"));
        assert!(schema_rows[0][1].contains(info_schema::DEFAULT_COLLATION));

        let plans = plan(&session, parse("SHOW CREATE DATABASE no_such_db").unwrap());
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1049);
                assert!(message.contains("no_such_db"));
            }
            other => panic!("expected errno 1049, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("CREATE TABLE items (id INT, label VARCHAR(16))").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let show = parse("SHOW CREATE TABLE items").unwrap();
        let plans = plan(&session, show);
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "Table");
                assert_eq!(rows[0][0], "items");
                assert!(rows[0][1].contains("CREATE TABLE `items`"));
            }
            other => panic!("SHOW CREATE TABLE must stay unchanged, got {other:?}"),
        }

        let (warn_cols, warn_rows) = show_warnings_rows(&mut exec, &mut session, "SHOW WARNINGS");
        assert_eq!(
            warn_cols,
            show_warnings::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert!(warn_rows.is_empty());
    }

    #[test]
    fn create_database_charset_collation_schemata_and_unknown() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();

        exec_ok(
            &mut exec,
            &mut session,
            "CREATE DATABASE gap_cs CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci",
        );
        let (_, rows) =
            show_create_database_rows(&mut exec, &mut session, "SHOW CREATE DATABASE gap_cs");
        assert!(rows[0][1].contains("utf8mb4"));
        assert!(rows[0][1].contains("utf8mb4_unicode_ci"));

        exec_ok(
            &mut exec,
            &mut session,
            "CREATE DATABASE gap_cs2 CHARSET utf8mb4 COLLATE utf8mb4_0900_ai_ci",
        );
        let (_, rows) =
            show_create_database_rows(&mut exec, &mut session, "SHOW CREATE DATABASE gap_cs2");
        assert!(rows[0][1].contains("utf8mb4_0900_ai_ci"));

        exec_ok(
            &mut exec,
            &mut session,
            "CREATE DATABASE gap_def DEFAULT CHARACTER SET utf8mb4",
        );
        let (_, rows) =
            show_create_database_rows(&mut exec, &mut session, "SHOW CREATE DATABASE gap_def");
        assert!(rows[0][1].contains("utf8mb4_unicode_ci"));

        exec_ok(&mut exec, &mut session, "CREATE DATABASE plain_db");
        let (_, rows) =
            show_create_database_rows(&mut exec, &mut session, "SHOW CREATE DATABASE plain_db");
        assert!(rows[0][1].contains("utf8mb4_unicode_ci"));

        let plans = plan(
            &session,
            parse(
                "SELECT SCHEMA_NAME, DEFAULT_CHARACTER_SET_NAME, DEFAULT_COLLATION_NAME FROM information_schema.SCHEMATA",
            )
            .unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                let gap = rows.iter().find(|r| r[0] == "gap_cs").unwrap();
                assert_eq!(gap[1], "utf8mb4");
                assert_eq!(gap[2], "utf8mb4_unicode_ci");
                let ai = rows.iter().find(|r| r[0] == "gap_cs2").unwrap();
                assert_eq!(ai[2], "utf8mb4_0900_ai_ci");
            }
            other => panic!("expected SCHEMATA rows, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("CREATE DATABASE bad_cs CHARACTER SET latin1").unwrap(),
        );
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1115);
                assert!(message.contains("latin1"));
            }
            other => panic!("expected errno 1115, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("CREATE DATABASE bad_col CHARACTER SET utf8mb4 COLLATE latin1_swedish_ci")
                .unwrap(),
        );
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1273);
                assert!(message.contains("latin1_swedish_ci"));
            }
            other => panic!("expected errno 1273, got {other:?}"),
        }
    }

    /// SQLTools / DataGrip `fetchDatabases` (GetChildrenForTreeItem on the connection).
    #[test]
    fn sqltools_schemata_catalog_name_lists_databases() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        exec_ok(&mut exec, &mut session, "CREATE DATABASE appdb");
        exec_ok(&mut exec, &mut session, "CREATE DATABASE otherdb");

        let plans = plan(
            &session,
            parse("SELECT catalog_name FROM information_schema.schemata").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &["catalog_name".to_string()]);
                assert!(rows.iter().all(|r| r[0] == "def"));
                assert!(rows.len() >= 2);
            }
            other => panic!("expected catalog rows, got {other:?}"),
        }

        let sql = "SELECT schema_name AS \"label\", schema_name AS \"database\", catalog_name AS \"catalog\", 'connection.database' AS \"type\", 'database' AS \"detail\" FROM information_schema.schemata WHERE schema_name NOT IN ('information_schema', 'performance_schema', 'sys', 'mysql') OR schema_name = 'appdb' ORDER BY schema_name <> 'appdb', schema_name";
        let plans = plan(&session, parse(sql).unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(
                    columns,
                    &[
                        "label".to_string(),
                        "database".to_string(),
                        "catalog".to_string(),
                        "type".to_string(),
                        "detail".to_string(),
                    ]
                );
                let labels: Vec<&str> = rows.iter().map(|r| r[0].as_str()).collect();
                assert_eq!(labels.first().copied(), Some("appdb"));
                assert!(labels.contains(&"otherdb"));
                assert!(labels.contains(&"rusql"));
                assert!(!labels.contains(&"mysql"));
                assert!(!labels.contains(&"information_schema"));
                assert!(rows.iter().all(|r| {
                    r[1] == r[0]
                        && r[2] == "def"
                        && r[3] == "connection.database"
                        && r[4] == "database"
                }));
            }
            other => panic!("expected SQLTools database rows, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("SELECT sql_path FROM information_schema.schemata").unwrap(),
        );
        match exec.execute(&mut session, &plans, None) {
            Err(err) => assert!(err.to_string().contains("unknown column 'sql_path'")),
            other => panic!("SQL_PATH stays unknown, got {other:?}"),
        }
    }

    /// SQLTools folders under a database: tables, views, functions, procedures.
    #[test]
    fn sqltools_tree_folders_list_objects() {
        use rusql_core::{FunctionMeta, ProcedureMeta, DEFAULT_SCHEMA};

        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE items (id INT)",
            "CREATE VIEW item_ids AS SELECT id FROM items",
        ] {
            exec_ok(&mut exec, &mut session, sql);
        }
        session.catalog.create_function(FunctionMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "double_it".into(),
            return_type: "INT".into(),
            return_expr: "1".into(),
            body: Vec::new(),
            deterministic: false,
        });
        session.catalog.create_procedure(ProcedureMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "save_item".into(),
            body: vec!["SELECT 1".into()],
            parameters: Vec::new(),
        });

        let tables = "SELECT T.TABLE_NAME AS label, 'connection.table' AS type, T.TABLE_SCHEMA AS \"schema\", T.TABLE_SCHEMA AS \"database\", T.TABLE_CATALOG AS catalog, 0 AS isView FROM INFORMATION_SCHEMA.TABLES AS T WHERE T.TABLE_SCHEMA = 'rusql' AND UPPER(T.TABLE_TYPE) = 'BASE TABLE' ORDER BY T.TABLE_NAME";
        let (columns, rows) = query_rows(&mut exec, &mut session, tables);
        assert_eq!(columns[0], "label");
        assert_eq!(
            rows,
            vec![vec![
                "items".to_string(),
                "connection.table".to_string(),
                "rusql".to_string(),
                "rusql".to_string(),
                "def".to_string(),
                "0".to_string(),
            ]]
        );

        let views = "SELECT T.TABLE_NAME AS label, 'connection.view' AS type, T.TABLE_SCHEMA AS \"schema\", T.TABLE_SCHEMA AS \"database\", T.TABLE_CATALOG AS catalog, 1 AS isView FROM INFORMATION_SCHEMA.TABLES AS T WHERE T.TABLE_SCHEMA = 'rusql' AND UPPER(T.TABLE_TYPE) = 'VIEW' ORDER BY T.TABLE_NAME";
        let (_, rows) = query_rows(&mut exec, &mut session, views);
        assert_eq!(rows[0][0], "item_ids");
        assert_eq!(rows[0][5], "1");
        assert_eq!(rows.len(), 1);

        let routines = |kind: &str| {
            format!(
                "SELECT 'connection.{kind}' AS \"type\", f.ROUTINE_NAME AS \"name\", f.ROUTINE_NAME AS \"label\", '' AS \"schema\", f.ROUTINE_SCHEMA AS \"database\", f.ROUTINE_NAME AS signature, p.args AS \"args\", f.data_type AS \"resultType\", CONCAT('(', IFNULL(p.args, ''), ')') AS \"detail\", '{kind}' AS \"iconName\", 'NO_CHILD' AS \"childType\" FROM INFORMATION_SCHEMA.ROUTINES AS f LEFT JOIN (SELECT SPECIFIC_SCHEMA, SPECIFIC_NAME, DATA_TYPE AS args FROM INFORMATION_SCHEMA.PARAMETERS WHERE ORDINAL_POSITION > 0) AS p ON p.SPECIFIC_SCHEMA = f.ROUTINE_SCHEMA AND p.SPECIFIC_NAME = f.ROUTINE_NAME WHERE f.routine_schema NOT IN ('information_schema', 'performance_schema', 'mysql', 'sys') AND LOCATE(LOWER(f.ROUTINE_TYPE), 'connection.{kind}') > 0 AND f.ROUTINE_SCHEMA = 'rusql' ORDER BY f.ROUTINE_NAME"
            )
        };
        let (_, rows) = query_rows(&mut exec, &mut session, &routines("function"));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][1], "double_it");
        assert_eq!(rows[0][7], "INT");
        assert_eq!(rows[0][8], "()");

        let (_, rows) = query_rows(&mut exec, &mut session, &routines("procedure"));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][1], "save_item");

        let err = rusql_sql::validate_functional_index_sql("UPPER(n)").unwrap_err();
        assert!(
            err.to_string().contains("UPPER"),
            "functional index must still reject UPPER, got {err}"
        );
    }

    /// SQLTools `fetchColumns` under a table, including when that schema is not current.
    #[test]
    fn sqltools_columns_under_table() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE DATABASE appdb",
            "USE appdb",
            "CREATE TABLE orgs (id INT PRIMARY KEY)",
            "CREATE TABLE users (id INT NOT NULL PRIMARY KEY, name VARCHAR(64) NULL, note TEXT, price DECIMAL(10,2) NOT NULL, org_id INT, CONSTRAINT fk_users_org FOREIGN KEY (org_id) REFERENCES orgs (id))",
            "USE rusql",
        ] {
            exec_ok(&mut exec, &mut session, sql);
        }
        assert_eq!(session.database, "rusql");

        let sql = r#"SELECT
  C.COLUMN_NAME AS label,
  'connection.column' as "type",
  C.TABLE_NAME AS "table",
  C.DATA_TYPE AS "dataType",
  CAST(C.CHARACTER_MAXIMUM_LENGTH AS UNSIGNED) AS size,
  CAST(UPPER(
    CONCAT(
      C.DATA_TYPE,
      CASE
        WHEN C.DATA_TYPE NOT LIKE '%text' AND C.CHARACTER_MAXIMUM_LENGTH IS NOT NULL
          THEN CONCAT('(', CONVERT(C.CHARACTER_MAXIMUM_LENGTH, CHAR), ')')
        WHEN C.DATETIME_PRECISION IS NOT NULL
          THEN CONCAT('(', CONVERT(C.DATETIME_PRECISION, CHAR), ')')
        WHEN C.DATA_TYPE IN ('decimal')
          THEN CONCAT('(', CONVERT(C.NUMERIC_PRECISION, CHAR), ', ', CONVERT(C.NUMERIC_SCALE, CHAR), ')')
        ELSE ''
      END,
      ', ',
      CASE WHEN C.IS_NULLABLE = 'YES' THEN 'NULL' ELSE 'NOT NULL' END
    )
  ) AS CHAR CHARACTER SET utf8) AS "detail",
  C.TABLE_CATALOG AS "catalog",
  C.TABLE_SCHEMA AS "database",
  C.TABLE_SCHEMA AS "schema",
  C.COLUMN_DEFAULT AS "defaultValue",
  C.IS_NULLABLE AS "isNullable",
  (CASE WHEN C.COLUMN_KEY = 'PRI' THEN 1 ELSE 0 END) AS "isPk",
  (CASE WHEN KCU.REFERENCED_COLUMN_NAME IS NULL THEN 0 ELSE 1 END) AS "isFk"
FROM
  INFORMATION_SCHEMA.COLUMNS AS C
  LEFT JOIN INFORMATION_SCHEMA.KEY_COLUMN_USAGE AS KCU ON (
    C.TABLE_NAME = KCU.TABLE_NAME
    AND C.TABLE_SCHEMA = KCU.TABLE_SCHEMA
    AND C.COLUMN_NAME = KCU.COLUMN_NAME
  )
  JOIN INFORMATION_SCHEMA.TABLES AS T ON C.TABLE_NAME = T.TABLE_NAME
  AND C.TABLE_SCHEMA = T.TABLE_SCHEMA
WHERE
  C.TABLE_SCHEMA = 'appdb'
  AND C.TABLE_NAME = 'users'
ORDER BY
  C.TABLE_NAME,
  C.ORDINAL_POSITION"#;
        let (columns, rows) = query_rows(&mut exec, &mut session, sql);
        assert_eq!(columns[0], "label");
        assert_eq!(columns[5], "detail");
        let labels: Vec<&str> = rows.iter().map(|r| r[0].as_str()).collect();
        assert_eq!(labels, vec!["id", "name", "note", "price", "org_id"]);
        let by_label = |name: &str| rows.iter().find(|r| r[0] == name).unwrap();
        let id = by_label("id");
        assert_eq!(id[3], "int");
        assert_eq!(id[4], "");
        assert_eq!(id[5], "INT, NOT NULL");
        assert_eq!(id[6], "def");
        assert_eq!(id[7], "appdb");
        assert_eq!(id[11], "1");
        assert_eq!(id[12], "0");
        let name = by_label("name");
        assert_eq!(name[3], "varchar");
        assert_eq!(name[4], "64");
        assert_eq!(name[5], "VARCHAR(64), NULL");
        assert_eq!(name[11], "0");
        assert_eq!(name[12], "0");
        let note = by_label("note");
        assert_eq!(note[3], "text");
        assert_eq!(note[5], "TEXT, NULL");
        let price = by_label("price");
        assert_eq!(price[5], "DECIMAL(10, 2), NOT NULL");
        assert_eq!(price[11], "0");
        let org = by_label("org_id");
        assert_eq!(org[11], "0");
        assert_eq!(org[12], "1");

        let (star_columns, _) = query_rows(
            &mut exec,
            &mut session,
            "SELECT * FROM information_schema.COLUMNS WHERE TABLE_NAME = 'users'",
        );
        assert!(
            !star_columns.iter().any(|c| c == "CHARACTER_MAXIMUM_LENGTH"),
            "SELECT * column list must stay unchanged, got {star_columns:?}"
        );

        let plans = plan(
            &session,
            parse("SELECT CAST('abc' AS CHAR CHARACTER SET latin1)").unwrap(),
        );
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code: 1115, .. }) => {}
            other => panic!("latin1 cast must stay errno 1115, got {other:?}"),
        }
        let (columns, rows) = query_rows(&mut exec, &mut session, "SELECT CAST('b' AS CHAR)");
        assert_eq!(columns.len(), 1);
        assert_eq!(rows, vec![vec!["b".to_string()]]);
    }

    #[test]
    fn sqltools_show_records_and_indexes() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE DATABASE appdb",
            "USE appdb",
            "CREATE TABLE users (id INT NOT NULL PRIMARY KEY, name VARCHAR(64) NULL)",
            "USE rusql",
        ] {
            exec_ok(&mut exec, &mut session, sql);
        }
        assert_eq!(session.database, "rusql");

        let (columns, rows) = query_rows(
            &mut exec,
            &mut session,
            "SELECT count(1) AS total FROM `appdb`.`users`",
        );
        assert_eq!(columns, vec!["total".to_string()]);
        assert_eq!(rows, vec![vec!["0".to_string()]]);

        let plans = plan(
            &session,
            parse("INSERT INTO `appdb`.`users` (id, name) VALUES (1, 'ada'), (2, NULL)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let (_, rows) = query_rows(
            &mut exec,
            &mut session,
            "SELECT count(1) AS total FROM `appdb`.`users`",
        );
        assert_eq!(rows, vec![vec!["2".to_string()]]);
        let (_, rows) = query_rows(
            &mut exec,
            &mut session,
            "SELECT COUNT(name) AS n FROM `appdb`.`users`",
        );
        assert_eq!(rows, vec![vec!["1".to_string()]]);

        let (columns, rows) = query_rows(
            &mut exec,
            &mut session,
            "SELECT * FROM `appdb`.`users` LIMIT 1 OFFSET 1",
        );
        assert_eq!(columns, vec!["id".to_string(), "name".to_string()]);
        assert_eq!(rows, vec![vec!["2".to_string(), String::new()]]);

        let (columns, rows) = query_rows(
            &mut exec,
            &mut session,
            r#"SELECT "name" FROM `appdb`.`users` ORDER BY "name""#,
        );
        assert_eq!(columns, vec!["name".to_string()]);
        assert_eq!(rows, vec![vec![String::new()], vec!["ada".to_string()]]);

        let (_, literal_rows) = query_rows(
            &mut exec,
            &mut session,
            "SELECT 'name' FROM `appdb`.`users`",
        );
        assert_eq!(
            literal_rows,
            vec![vec!["name".to_string()], vec!["name".to_string()]]
        );

        let (star_columns, _) = query_rows(
            &mut exec,
            &mut session,
            "SELECT * FROM information_schema.STATISTICS WHERE TABLE_NAME = 'users'",
        );
        assert_eq!(
            star_columns,
            vec![
                "TABLE_SCHEMA".to_string(),
                "TABLE_NAME".to_string(),
                "INDEX_NAME".to_string(),
                "SEQ_IN_INDEX".to_string(),
                "COLUMN_NAME".to_string(),
                "NON_UNIQUE".to_string(),
                "INDEX_TYPE".to_string(),
                "COMMENT".to_string(),
                "INDEX_COMMENT".to_string(),
            ]
        );

        let sql = r#"SELECT
  DISTINCT
  'connection.index' AS "type",
  ix.INDEX_NAME AS "name",
  ix.INDEX_NAME AS "label",
  CONCAT(
    '(',
    CASE WHEN ix.NON_UNIQUE THEN 'non-' ELSE '' END, 'unique',
    ')'
  ) AS "detail",
  CASE
    WHEN ix.INDEX_NAME = 'PRIMARY' THEN 'pk'
    WHEN NOT ix.NON_UNIQUE THEN 'index-uq'
    ELSE 'index'
  END AS "iconName",
  'NO_CHILD' AS "childType"
FROM INFORMATION_SCHEMA.STATISTICS AS ix
WHERE 1=1
  AND ix.TABLE_NAME = 'users'
  AND ix.TABLE_SCHEMA = 'appdb'
ORDER BY
  "name""#;
        let (columns, rows) = query_rows(&mut exec, &mut session, sql);
        assert_eq!(
            columns,
            vec![
                "type".to_string(),
                "name".to_string(),
                "label".to_string(),
                "detail".to_string(),
                "iconName".to_string(),
                "childType".to_string(),
            ]
        );
        assert_eq!(rows.len(), 1, "rows: {rows:?}");
        assert_eq!(rows[0][0], "connection.index");
        assert_eq!(rows[0][1], "PRIMARY");
        assert_eq!(rows[0][2], "PRIMARY");
        assert_eq!(rows[0][3], "(unique)");
        assert_eq!(rows[0][4], "pk");
        assert_eq!(rows[0][5], "NO_CHILD");
    }

    fn query_rows(
        exec: &mut Executor<HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn show_create_view_from_catalog_and_neighbors_unchanged() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE vt (id INT, label VARCHAR(16))",
            "CREATE VIEW v_ids AS SELECT id FROM vt",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let plans = plan(&session, parse("SHOW CREATE VIEW v_ids").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "View");
                assert!(columns.contains(&"Create View".to_string()));
                assert!(columns.contains(&"character_set_client".to_string()));
                assert!(columns.contains(&"collation_connection".to_string()));
                assert_eq!(rows[0][0], "v_ids");
                assert!(rows[0][1].contains("CREATE VIEW `v_ids` AS"));
                assert!(rows[0][1].contains("SELECT"));
                assert!(rows[0][1].contains("id"));
                assert_eq!(rows[0][2], info_schema::DEFAULT_CHARSET);
                assert_eq!(rows[0][3], info_schema::DEFAULT_COLLATION);
            }
            other => panic!("expected SHOW CREATE VIEW rows, got {other:?}"),
        }

        let plans = plan(&session, parse("SHOW CREATE VIEW no_such_view").unwrap());
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Storage(e)) => {
                assert!(e.to_string().contains("no_such_view"));
            }
            other => panic!("expected missing-view storage error, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("CREATE TABLE items (id INT, label VARCHAR(16))").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let plans = plan(&session, parse("SHOW CREATE TABLE items").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "Table");
                assert_eq!(rows[0][0], "items");
                assert!(rows[0][1].contains("CREATE TABLE `items`"));
            }
            other => panic!("SHOW CREATE TABLE must stay unchanged, got {other:?}"),
        }

        let (db_cols, db_rows) =
            show_create_database_rows(&mut exec, &mut session, "SHOW CREATE DATABASE rusql");
        assert_eq!(db_cols[0], "Database");
        assert_eq!(db_rows[0][0], "rusql");

        let (warn_cols, warn_rows) = show_warnings_rows(&mut exec, &mut session, "SHOW WARNINGS");
        assert_eq!(warn_cols[0], "Level");
        assert!(warn_rows.is_empty());
    }

    fn show_triggers_rows(
        exec: &mut Executor<HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected SHOW TRIGGERS rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn show_triggers_from_catalog_and_neighbors_unchanged() {
        use rusql_core::{TriggerEvent, TriggerMeta, TriggerTiming, DEFAULT_SCHEMA};

        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("CREATE TABLE src (id INT PRIMARY KEY)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        session.catalog.create_trigger(TriggerMeta {
            schema: DEFAULT_SCHEMA.into(),
            table: "src".into(),
            name: "tr_src".into(),
            timing: TriggerTiming::Before,
            event: TriggerEvent::Insert,
            body: vec!["SET NEW.id = NEW.id".into()],
        });
        session.catalog.create_trigger(TriggerMeta {
            schema: DEFAULT_SCHEMA.into(),
            table: "src".into(),
            name: "tr_other".into(),
            timing: TriggerTiming::After,
            event: TriggerEvent::Update,
            body: vec!["INSERT INTO src VALUES (OLD.id)".into()],
        });

        let (columns, rows) = show_triggers_rows(&mut exec, &mut session, "SHOW TRIGGERS");
        assert_eq!(
            columns,
            show_triggers::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(rows.len(), 2);
        let names: Vec<_> = rows.iter().map(|r| r[0].as_str()).collect();
        assert!(names.contains(&"tr_src"));
        assert!(names.contains(&"tr_other"));
        let src = rows.iter().find(|r| r[0] == "tr_src").unwrap();
        assert_eq!(src[1], "INSERT");
        assert_eq!(src[2], "src");
        assert_eq!(src[3], "SET NEW.id = NEW.id");
        assert_eq!(src[4], "BEFORE");
        assert_eq!(src[7], "root@%");
        assert_eq!(src[8], info_schema::DEFAULT_CHARSET);
        assert_eq!(src[9], info_schema::DEFAULT_COLLATION);
        assert_eq!(src[10], info_schema::DEFAULT_COLLATION);

        let (_, like_rows) =
            show_triggers_rows(&mut exec, &mut session, "SHOW TRIGGERS LIKE 'tr_s%'");
        assert_eq!(like_rows.len(), 1);
        assert_eq!(like_rows[0][0], "tr_src");

        let (_, miss) =
            show_triggers_rows(&mut exec, &mut session, "SHOW TRIGGERS LIKE 'no_such%'");
        assert!(miss.is_empty());

        let plans = plan(&session, parse("CREATE DATABASE trg_db").unwrap());
        exec.execute(&mut session, &plans, None).unwrap();
        session.catalog.create_trigger(TriggerMeta {
            schema: "trg_db".into(),
            table: "only_here".into(),
            name: "tr_db".into(),
            timing: TriggerTiming::Before,
            event: TriggerEvent::Insert,
            body: vec!["SET NEW.id = 1".into()],
        });
        let (_, from_rows) =
            show_triggers_rows(&mut exec, &mut session, "SHOW TRIGGERS FROM trg_db");
        assert_eq!(from_rows.len(), 1);
        assert_eq!(from_rows[0][0], "tr_db");
        let (_, in_rows) = show_triggers_rows(&mut exec, &mut session, "SHOW TRIGGERS IN trg_db");
        assert_eq!(in_rows, from_rows);

        let plans = plan(&session, parse("SHOW TRIGGERS FROM missing_db").unwrap());
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1049);
                assert!(message.contains("missing_db"));
            }
            other => panic!("expected errno 1049, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("CREATE VIEW v_ids AS SELECT id FROM src").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let plans = plan(&session, parse("SHOW CREATE VIEW v_ids").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "View");
                assert!(rows[0][1].contains("CREATE VIEW `v_ids` AS"));
            }
            other => panic!("SHOW CREATE VIEW must stay unchanged, got {other:?}"),
        }

        let plans = plan(&session, parse("SHOW CREATE TABLE src").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "Table");
                assert_eq!(rows[0][0], "src");
                assert!(rows[0][1].contains("CREATE TABLE `src`"));
            }
            other => panic!("SHOW CREATE TABLE must stay unchanged, got {other:?}"),
        }

        let (db_cols, db_rows) =
            show_create_database_rows(&mut exec, &mut session, "SHOW CREATE DATABASE rusql");
        assert_eq!(db_cols[0], "Database");
        assert_eq!(db_rows[0][0], "rusql");
    }

    fn show_create_trigger_rows(
        exec: &mut Executor<HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected SHOW CREATE TRIGGER rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn show_create_trigger_from_catalog_and_neighbors_unchanged() {
        use rusql_core::{TriggerEvent, TriggerMeta, TriggerTiming, DEFAULT_SCHEMA};

        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("CREATE TABLE src (id INT PRIMARY KEY)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        session.catalog.create_trigger(TriggerMeta {
            schema: DEFAULT_SCHEMA.into(),
            table: "src".into(),
            name: "tr_src".into(),
            timing: TriggerTiming::Before,
            event: TriggerEvent::Insert,
            body: vec!["SET NEW.id = NEW.id".into()],
        });
        session.catalog.create_trigger(TriggerMeta {
            schema: DEFAULT_SCHEMA.into(),
            table: "src".into(),
            name: "tr_after".into(),
            timing: TriggerTiming::After,
            event: TriggerEvent::Update,
            body: vec!["INSERT INTO src VALUES (OLD.id)".into()],
        });

        let (columns, rows) =
            show_create_trigger_rows(&mut exec, &mut session, "SHOW CREATE TRIGGER tr_src");
        assert_eq!(
            columns,
            show_create_trigger::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], "tr_src");
        assert_eq!(rows[0][1], "");
        assert_eq!(
            rows[0][2],
            "CREATE TRIGGER `tr_src` BEFORE INSERT ON `src` FOR EACH ROW SET NEW.id = NEW.id"
        );
        assert_eq!(rows[0][3], info_schema::DEFAULT_CHARSET);
        assert_eq!(rows[0][4], info_schema::DEFAULT_COLLATION);
        assert_eq!(rows[0][5], info_schema::DEFAULT_COLLATION);
        assert_eq!(rows[0][6], "");
        assert!(!rows[0][2].contains("DEFINER"));

        let (_, after_rows) =
            show_create_trigger_rows(&mut exec, &mut session, "SHOW CREATE TRIGGER `tr_after`");
        assert_eq!(
            after_rows[0][2],
            "CREATE TRIGGER `tr_after` AFTER UPDATE ON `src` FOR EACH ROW INSERT INTO src VALUES (OLD.id)"
        );

        let (_, qualified) =
            show_create_trigger_rows(&mut exec, &mut session, "SHOW CREATE TRIGGER rusql.tr_src");
        assert_eq!(qualified, rows);

        let plans = plan(
            &session,
            parse("SHOW CREATE TRIGGER no_such_trigger").unwrap(),
        );
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1360);
                assert!(message.contains("no_such_trigger"));
            }
            other => panic!("expected errno 1360, got {other:?}"),
        }

        let (trig_cols, trig_rows) = show_triggers_rows(&mut exec, &mut session, "SHOW TRIGGERS");
        assert_eq!(
            trig_cols,
            show_triggers::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(trig_rows.len(), 2);
        let src = trig_rows.iter().find(|r| r[0] == "tr_src").unwrap();
        assert_eq!(src[1], "INSERT");
        assert_eq!(src[3], "SET NEW.id = NEW.id");
        assert_eq!(src[7], "root@%");

        let plans = plan(
            &session,
            parse("CREATE VIEW v_ids AS SELECT id FROM src").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let plans = plan(&session, parse("SHOW CREATE VIEW v_ids").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "View");
                assert!(rows[0][1].contains("CREATE VIEW `v_ids` AS"));
            }
            other => panic!("SHOW CREATE VIEW must stay unchanged, got {other:?}"),
        }

        let plans = plan(&session, parse("SHOW CREATE TABLE src").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "Table");
                assert_eq!(rows[0][0], "src");
                assert!(rows[0][1].contains("CREATE TABLE `src`"));
            }
            other => panic!("SHOW CREATE TABLE must stay unchanged, got {other:?}"),
        }
    }

    fn show_create_procedure_rows(
        exec: &mut Executor<HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected SHOW CREATE PROCEDURE rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn show_create_procedure_from_catalog_and_neighbors_unchanged() {
        use rusql_core::{ProcedureMeta, TriggerEvent, TriggerMeta, TriggerTiming, DEFAULT_SCHEMA};

        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("CREATE TABLE src (id INT PRIMARY KEY)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        session.catalog.create_procedure(ProcedureMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "p".into(),
            body: vec!["INSERT INTO src VALUES (42)".into()],
            parameters: Vec::new(),
        });
        session.catalog.create_trigger(TriggerMeta {
            schema: DEFAULT_SCHEMA.into(),
            table: "src".into(),
            name: "tr_src".into(),
            timing: TriggerTiming::Before,
            event: TriggerEvent::Insert,
            body: vec!["SET NEW.id = NEW.id".into()],
        });

        let (columns, rows) =
            show_create_procedure_rows(&mut exec, &mut session, "SHOW CREATE PROCEDURE p");
        assert_eq!(
            columns,
            show_create_procedure::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], "p");
        assert_eq!(rows[0][1], "");
        assert_eq!(
            rows[0][2],
            "CREATE PROCEDURE `p`() BEGIN INSERT INTO src VALUES (42); END"
        );
        assert!(!rows[0][2].contains("DEFINER"));
        assert_eq!(rows[0][3], info_schema::DEFAULT_CHARSET);
        assert_eq!(rows[0][4], info_schema::DEFAULT_COLLATION);
        assert_eq!(rows[0][5], info_schema::DEFAULT_COLLATION);

        let (_, qualified) =
            show_create_procedure_rows(&mut exec, &mut session, "SHOW CREATE PROCEDURE rusql.p");
        assert_eq!(qualified, rows);

        let plans = plan(
            &session,
            parse("SHOW CREATE PROCEDURE no_such_proc").unwrap(),
        );
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1305);
                assert!(message.contains("no_such_proc"));
            }
            other => panic!("expected errno 1305, got {other:?}"),
        }

        let (trig_cols, trig_rows) =
            show_create_trigger_rows(&mut exec, &mut session, "SHOW CREATE TRIGGER tr_src");
        assert_eq!(trig_cols[0], "Trigger");
        assert!(trig_rows[0][2].contains("CREATE TRIGGER `tr_src`"));

        let (list_cols, list_rows) = show_triggers_rows(&mut exec, &mut session, "SHOW TRIGGERS");
        assert_eq!(list_cols[0], "Trigger");
        assert_eq!(list_rows[0][0], "tr_src");

        let plans = plan(
            &session,
            parse("CREATE VIEW v_ids AS SELECT id FROM src").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let plans = plan(&session, parse("SHOW CREATE VIEW v_ids").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "View");
                assert!(rows[0][1].contains("CREATE VIEW `v_ids` AS"));
            }
            other => panic!("SHOW CREATE VIEW must stay unchanged, got {other:?}"),
        }
    }

    fn show_create_function_rows(
        exec: &mut Executor<HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected SHOW CREATE FUNCTION rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn show_create_function_from_catalog_and_neighbors_unchanged() {
        use rusql_core::{
            FunctionMeta, ProcedureMeta, TriggerEvent, TriggerMeta, TriggerTiming, DEFAULT_SCHEMA,
        };

        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("CREATE TABLE src (id INT PRIMARY KEY)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        session.catalog.create_function(FunctionMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "f".into(),
            return_type: "INT".into(),
            return_expr: "42".into(),
            body: Vec::new(),
            deterministic: false,
        });
        session.catalog.create_procedure(ProcedureMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "p".into(),
            body: vec!["INSERT INTO src VALUES (42)".into()],
            parameters: Vec::new(),
        });
        session.catalog.create_trigger(TriggerMeta {
            schema: DEFAULT_SCHEMA.into(),
            table: "src".into(),
            name: "tr_src".into(),
            timing: TriggerTiming::Before,
            event: TriggerEvent::Insert,
            body: vec!["SET NEW.id = NEW.id".into()],
        });

        let (columns, rows) =
            show_create_function_rows(&mut exec, &mut session, "SHOW CREATE FUNCTION f");
        assert_eq!(
            columns,
            show_create_function::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], "f");
        assert_eq!(rows[0][1], "");
        assert_eq!(
            rows[0][2],
            "CREATE FUNCTION `f`() RETURNS INT BEGIN RETURN 42; END"
        );
        assert!(!rows[0][2].contains("DEFINER"));
        assert_eq!(rows[0][3], info_schema::DEFAULT_CHARSET);
        assert_eq!(rows[0][4], info_schema::DEFAULT_COLLATION);
        assert_eq!(rows[0][5], info_schema::DEFAULT_COLLATION);

        let (_, qualified) =
            show_create_function_rows(&mut exec, &mut session, "SHOW CREATE FUNCTION rusql.f");
        assert_eq!(qualified, rows);

        let plans = plan(&session, parse("SHOW CREATE FUNCTION no_such_fn").unwrap());
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1305);
                assert!(message.contains("no_such_fn"));
            }
            other => panic!("expected errno 1305, got {other:?}"),
        }

        let (proc_cols, proc_rows) =
            show_create_procedure_rows(&mut exec, &mut session, "SHOW CREATE PROCEDURE p");
        assert_eq!(proc_cols[0], "Procedure");
        assert!(proc_rows[0][2].contains("CREATE PROCEDURE `p`()"));

        let (trig_cols, trig_rows) =
            show_create_trigger_rows(&mut exec, &mut session, "SHOW CREATE TRIGGER tr_src");
        assert_eq!(trig_cols[0], "Trigger");
        assert!(trig_rows[0][2].contains("CREATE TRIGGER `tr_src`"));

        let plans = plan(
            &session,
            parse("CREATE VIEW v_ids AS SELECT id FROM src").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let plans = plan(&session, parse("SHOW CREATE VIEW v_ids").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "View");
                assert!(rows[0][1].contains("CREATE VIEW `v_ids` AS"));
            }
            other => panic!("SHOW CREATE VIEW must stay unchanged, got {other:?}"),
        }
    }

    fn show_procedure_status_rows(
        exec: &mut Executor<HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected SHOW PROCEDURE STATUS rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn show_procedure_status_from_catalog_and_neighbors_unchanged() {
        use rusql_core::{
            FunctionMeta, ProcedureMeta, TriggerEvent, TriggerMeta, TriggerTiming, DEFAULT_SCHEMA,
        };

        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("CREATE TABLE src (id INT PRIMARY KEY)").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        session.catalog.create_procedure(ProcedureMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "p".into(),
            body: vec!["INSERT INTO src VALUES (42)".into()],
            parameters: Vec::new(),
        });
        session.catalog.create_function(FunctionMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "f".into(),
            return_type: "INT".into(),
            return_expr: "42".into(),
            body: Vec::new(),
            deterministic: false,
        });
        session.catalog.create_trigger(TriggerMeta {
            schema: DEFAULT_SCHEMA.into(),
            table: "src".into(),
            name: "tr_src".into(),
            timing: TriggerTiming::Before,
            event: TriggerEvent::Insert,
            body: vec!["SET NEW.id = NEW.id".into()],
        });

        let (columns, rows) =
            show_procedure_status_rows(&mut exec, &mut session, "SHOW PROCEDURE STATUS");
        assert_eq!(
            columns,
            show_procedure_status::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], DEFAULT_SCHEMA);
        assert_eq!(rows[0][1], "p");
        assert_eq!(rows[0][2], "PROCEDURE");
        assert_eq!(rows[0][3], "root@%");
        assert_eq!(rows[0][6], "DEFINER");
        assert_eq!(rows[0][8], info_schema::DEFAULT_CHARSET);

        let (_, like_rows) =
            show_procedure_status_rows(&mut exec, &mut session, "SHOW PROCEDURE STATUS LIKE 'p%'");
        assert_eq!(like_rows, rows);

        let (_, empty) = show_procedure_status_rows(
            &mut exec,
            &mut session,
            "SHOW PROCEDURE STATUS LIKE 'no_such%'",
        );
        assert!(empty.is_empty());

        let (fn_cols, fn_rows) =
            show_create_function_rows(&mut exec, &mut session, "SHOW CREATE FUNCTION f");
        assert_eq!(fn_cols[0], "Function");
        assert!(fn_rows[0][2].contains("CREATE FUNCTION `f`()"));

        let (proc_cols, proc_rows) =
            show_create_procedure_rows(&mut exec, &mut session, "SHOW CREATE PROCEDURE p");
        assert_eq!(proc_cols[0], "Procedure");
        assert!(proc_rows[0][2].contains("CREATE PROCEDURE `p`()"));

        let (trig_cols, trig_rows) =
            show_create_trigger_rows(&mut exec, &mut session, "SHOW CREATE TRIGGER tr_src");
        assert_eq!(trig_cols[0], "Trigger");
        assert!(trig_rows[0][2].contains("CREATE TRIGGER `tr_src`"));
    }

    fn show_function_status_rows(
        exec: &mut Executor<HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected SHOW FUNCTION STATUS rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn show_function_status_from_catalog_and_neighbors_unchanged() {
        use rusql_core::{FunctionMeta, ProcedureMeta, DEFAULT_SCHEMA};

        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        session.catalog.create_function(FunctionMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "f".into(),
            return_type: "INT".into(),
            return_expr: "42".into(),
            body: Vec::new(),
            deterministic: false,
        });
        session.catalog.create_procedure(ProcedureMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "p".into(),
            body: vec!["INSERT INTO src VALUES (42)".into()],
            parameters: Vec::new(),
        });

        let (columns, rows) =
            show_function_status_rows(&mut exec, &mut session, "SHOW FUNCTION STATUS");
        assert_eq!(
            columns,
            show_function_status::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], DEFAULT_SCHEMA);
        assert_eq!(rows[0][1], "f");
        assert_eq!(rows[0][2], "FUNCTION");
        assert_eq!(rows[0][3], "root@%");
        assert_eq!(rows[0][6], "DEFINER");
        assert_eq!(rows[0][8], info_schema::DEFAULT_CHARSET);

        let (_, like_rows) =
            show_function_status_rows(&mut exec, &mut session, "SHOW FUNCTION STATUS LIKE 'f%'");
        assert_eq!(like_rows, rows);

        let (_, empty) = show_function_status_rows(
            &mut exec,
            &mut session,
            "SHOW FUNCTION STATUS LIKE 'no_such%'",
        );
        assert!(empty.is_empty());

        let (proc_cols, proc_rows) =
            show_procedure_status_rows(&mut exec, &mut session, "SHOW PROCEDURE STATUS");
        assert_eq!(proc_cols[0], "Db");
        assert_eq!(proc_rows[0][1], "p");
        assert_eq!(proc_rows[0][2], "PROCEDURE");

        let (fn_cols, fn_rows) =
            show_create_function_rows(&mut exec, &mut session, "SHOW CREATE FUNCTION f");
        assert_eq!(fn_cols[0], "Function");
        assert!(fn_rows[0][2].contains("CREATE FUNCTION `f`()"));

        let (create_cols, create_rows) =
            show_create_procedure_rows(&mut exec, &mut session, "SHOW CREATE PROCEDURE p");
        assert_eq!(create_cols[0], "Procedure");
        assert!(create_rows[0][2].contains("CREATE PROCEDURE `p`()"));
    }

    fn show_create_user_rows(
        exec: &mut Executor<HeapEngine>,
        session: &mut Session,
        store: &PrivilegeStore,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, Some(store)).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected SHOW CREATE USER rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn show_create_user_from_privilege_store_and_neighbors_unchanged() {
        use rusql_core::{
            Account, FunctionMeta, ProcedureMeta, AUTH_PLUGIN_NATIVE, DEFAULT_SCHEMA,
        };
        use rusql_sql::parse_for_session;

        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let mut store = PrivilegeStore::new();
        store
            .create_user(
                &Account::new("app", "%"),
                "secret",
                AUTH_PLUGIN_NATIVE,
                false,
            )
            .unwrap();
        session.catalog.create_function(FunctionMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "f".into(),
            return_type: "INT".into(),
            return_expr: "42".into(),
            body: Vec::new(),
            deterministic: false,
        });
        session.catalog.create_procedure(ProcedureMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "p".into(),
            body: vec!["SELECT 1".into()],
            parameters: Vec::new(),
        });

        let (columns, rows) = show_create_user_rows(
            &mut exec,
            &mut session,
            &store,
            "SHOW CREATE USER 'app'@'%'",
        );
        assert_eq!(columns, vec!["CREATE USER for app@%".to_string()]);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0][0],
            "CREATE USER `app`@`%` IDENTIFIED WITH 'mysql_native_password'"
        );
        assert!(!rows[0][0].contains("secret"));
        assert!(!rows[0][0].contains("BY "));
        assert!(!rows[0][0].contains("AS "));

        let plans = plan(
            &session,
            parse_for_session("SHOW CREATE USER", "app", "%").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, Some(&store)).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "CREATE USER for app@%");
                assert_eq!(
                    rows[0][0],
                    "CREATE USER `app`@`%` IDENTIFIED WITH 'mysql_native_password'"
                );
            }
            other => panic!("expected current-user SHOW CREATE USER rows, got {other:?}"),
        }

        let plans = plan(&session, parse("SHOW CREATE USER 'no_such'@'%'").unwrap());
        match exec.execute(&mut session, &plans, Some(&store)) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 3162);
                assert!(message.contains("no_such"));
            }
            other => panic!("expected errno 3162, got {other:?}"),
        }

        let (fn_status_cols, fn_status_rows) =
            show_function_status_rows(&mut exec, &mut session, "SHOW FUNCTION STATUS");
        assert_eq!(fn_status_cols[0], "Db");
        assert_eq!(fn_status_rows[0][1], "f");
        assert_eq!(fn_status_rows[0][2], "FUNCTION");

        let (proc_status_cols, proc_status_rows) =
            show_procedure_status_rows(&mut exec, &mut session, "SHOW PROCEDURE STATUS");
        assert_eq!(proc_status_cols[0], "Db");
        assert_eq!(proc_status_rows[0][1], "p");
        assert_eq!(proc_status_rows[0][2], "PROCEDURE");

        let (fn_cols, fn_rows) =
            show_create_function_rows(&mut exec, &mut session, "SHOW CREATE FUNCTION f");
        assert_eq!(fn_cols[0], "Function");
        assert!(fn_rows[0][2].contains("CREATE FUNCTION `f`()"));
    }

    #[test]
    fn show_create_event_missing_and_neighbors_unchanged() {
        use rusql_core::{
            Account, FunctionMeta, ProcedureMeta, AUTH_PLUGIN_NATIVE, DEFAULT_SCHEMA,
        };

        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let mut store = PrivilegeStore::new();
        store
            .create_user(
                &Account::new("app", "%"),
                "secret",
                AUTH_PLUGIN_NATIVE,
                false,
            )
            .unwrap();
        session.catalog.create_function(FunctionMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "f".into(),
            return_type: "INT".into(),
            return_expr: "42".into(),
            body: Vec::new(),
            deterministic: false,
        });
        session.catalog.create_procedure(ProcedureMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "p".into(),
            body: vec!["SELECT 1".into()],
            parameters: Vec::new(),
        });

        let plans = plan(&session, parse("SHOW CREATE EVENT e").unwrap());
        match exec.execute(&mut session, &plans, Some(&store)) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1539);
                assert!(message.contains("e"));
            }
            other => panic!("expected errno 1539, got {other:?}"),
        }
        let plans = plan(
            &session,
            parse("SHOW CREATE EVENT rusql.`no_such`").unwrap(),
        );
        match exec.execute(&mut session, &plans, Some(&store)) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1539);
                assert!(message.contains("no_such"));
            }
            other => panic!("expected errno 1539, got {other:?}"),
        }

        let (columns, rows) = show_create_user_rows(
            &mut exec,
            &mut session,
            &store,
            "SHOW CREATE USER 'app'@'%'",
        );
        assert_eq!(columns, vec!["CREATE USER for app@%".to_string()]);
        assert_eq!(
            rows[0][0],
            "CREATE USER `app`@`%` IDENTIFIED WITH 'mysql_native_password'"
        );

        let (fn_status_cols, fn_status_rows) =
            show_function_status_rows(&mut exec, &mut session, "SHOW FUNCTION STATUS");
        assert_eq!(fn_status_cols[0], "Db");
        assert_eq!(fn_status_rows[0][1], "f");
        assert_eq!(fn_status_rows[0][2], "FUNCTION");

        let (proc_status_cols, proc_status_rows) =
            show_procedure_status_rows(&mut exec, &mut session, "SHOW PROCEDURE STATUS");
        assert_eq!(proc_status_cols[0], "Db");
        assert_eq!(proc_status_rows[0][1], "p");
        assert_eq!(proc_status_rows[0][2], "PROCEDURE");
    }

    fn show_events_rows(
        exec: &mut Executor<HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> (Vec<String>, Vec<Row>) {
        let plans = plan(session, parse(sql).unwrap());
        let results = exec.execute(session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => (columns, rows),
            other => panic!("expected SHOW EVENTS rows for {sql}, got {other:?}"),
        }
    }

    #[test]
    fn show_events_empty_catalog_and_neighbors_unchanged() {
        use rusql_core::{Account, FunctionMeta, AUTH_PLUGIN_NATIVE, DEFAULT_SCHEMA};

        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let mut store = PrivilegeStore::new();
        store
            .create_user(
                &Account::new("app", "%"),
                "secret",
                AUTH_PLUGIN_NATIVE,
                false,
            )
            .unwrap();
        session.catalog.create_function(FunctionMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "f".into(),
            return_type: "INT".into(),
            return_expr: "42".into(),
            body: Vec::new(),
            deterministic: false,
        });

        let (columns, rows) = show_events_rows(&mut exec, &mut session, "SHOW EVENTS");
        assert_eq!(
            columns,
            show_events::COLUMNS
                .iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(columns[0], "Db");
        assert_eq!(columns[1], "Name");
        assert_eq!(columns[10], "Status");
        assert!(rows.is_empty());

        let (_, like_rows) = show_events_rows(&mut exec, &mut session, "SHOW EVENTS LIKE 'e%'");
        assert!(like_rows.is_empty());

        let plans = plan(&session, parse("SHOW EVENTS FROM no_such_db").unwrap());
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1049);
                assert!(message.contains("no_such_db"));
            }
            other => panic!("expected errno 1049, got {other:?}"),
        }

        let plans = plan(&session, parse("SHOW CREATE EVENT e").unwrap());
        match exec.execute(&mut session, &plans, None) {
            Err(ExecError::Mysql { code, .. }) => assert_eq!(code, 1539),
            other => panic!("SHOW CREATE EVENT must stay errno 1539, got {other:?}"),
        }

        let (user_cols, user_rows) = show_create_user_rows(
            &mut exec,
            &mut session,
            &store,
            "SHOW CREATE USER 'app'@'%'",
        );
        assert_eq!(user_cols, vec!["CREATE USER for app@%".to_string()]);
        assert_eq!(
            user_rows[0][0],
            "CREATE USER `app`@`%` IDENTIFIED WITH 'mysql_native_password'"
        );

        let (fn_status_cols, fn_status_rows) =
            show_function_status_rows(&mut exec, &mut session, "SHOW FUNCTION STATUS");
        assert_eq!(fn_status_cols[0], "Db");
        assert_eq!(fn_status_rows[0][1], "f");
        assert_eq!(fn_status_rows[0][2], "FUNCTION");
    }

    #[test]
    fn create_event_catalog_lists_and_reconstructs() {
        use rusql_core::{Account, EventMeta, FunctionMeta, AUTH_PLUGIN_NATIVE, DEFAULT_SCHEMA};

        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let mut store = PrivilegeStore::new();
        store
            .create_user(
                &Account::new("app", "%"),
                "secret",
                AUTH_PLUGIN_NATIVE,
                false,
            )
            .unwrap();
        session.catalog.create_function(FunctionMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "f".into(),
            return_type: "INT".into(),
            return_expr: "42".into(),
            body: Vec::new(),
            deterministic: false,
        });
        session.catalog.create_event(EventMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "e".into(),
            schedule_type: "ONE TIME".into(),
            execute_at: Some("2038-01-01 00:00:00".into()),
            interval_value: None,
            interval_field: None,
            status: "ENABLED".into(),
            body: "SELECT 1".into(),
            last_executed: None,
            starts: None,
            ends: None,
            definer: None,
            on_completion: None,
            comment: None,
            disable_on_slave: false,
        });

        let (columns, rows) = show_events_rows(&mut exec, &mut session, "SHOW EVENTS");
        assert_eq!(rows.len(), 1);
        assert_eq!(columns[0], "Db");
        assert_eq!(rows[0][1], "e");
        assert_eq!(rows[0][4], "ONE TIME");
        assert_eq!(rows[0][5], "2038-01-01 00:00:00");

        let (_, like_rows) = show_events_rows(&mut exec, &mut session, "SHOW EVENTS LIKE 'e%'");
        assert_eq!(like_rows.len(), 1);
        let (_, miss) = show_events_rows(&mut exec, &mut session, "SHOW EVENTS LIKE 'no_such%'");
        assert!(miss.is_empty());

        let plans = plan(&session, parse("SHOW CREATE EVENT e").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match results.into_iter().next().unwrap() {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "Event");
                assert!(rows[0][3].contains("DEFINER=`root`@`%`"));
                assert!(rows[0][3].contains("EVENT `e` ON SCHEDULE AT"));
                assert!(rows[0][3].contains("ON COMPLETION NOT PRESERVE"));
            }
            other => panic!("expected reconstructed SHOW CREATE EVENT, got {other:?}"),
        }

        let (user_cols, user_rows) = show_create_user_rows(
            &mut exec,
            &mut session,
            &store,
            "SHOW CREATE USER 'app'@'%'",
        );
        assert_eq!(user_cols, vec!["CREATE USER for app@%".to_string()]);
        assert_eq!(
            user_rows[0][0],
            "CREATE USER `app`@`%` IDENTIFIED WITH 'mysql_native_password'"
        );

        let (fn_status_cols, fn_status_rows) =
            show_function_status_rows(&mut exec, &mut session, "SHOW FUNCTION STATUS");
        assert_eq!(fn_status_cols[0], "Db");
        assert_eq!(fn_status_rows[0][1], "f");
        assert_eq!(fn_status_rows[0][2], "FUNCTION");
    }

    #[test]
    fn collation_0900_order_by_and_where_eq() {
        use rusql_core::corpus::utf8mb4_0900_ai_ci::{COLLATION, EQUAL_PAIRS, SORT_ASC};

        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("CREATE TABLE names (id INT, name VARCHAR(64) COLLATE utf8mb4_0900_ai_ci)")
                .unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();

        for (i, s) in SORT_ASC.iter().enumerate() {
            let sql = format!("INSERT INTO names VALUES ({}, '{s}')", i + 1);
            let plans = plan(&session, parse(&sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }

        let plans = plan(
            &session,
            parse("SELECT name FROM names ORDER BY name").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                let got: Vec<_> = rows.iter().map(|r| r[0].as_str()).collect();
                assert_eq!(got.len(), SORT_ASC.len());
                for w in got.windows(2) {
                    assert!(
                        COLLATION.compare(w[0], w[1]).is_le(),
                        "not sorted: {:?} vs {:?}",
                        w[0],
                        w[1]
                    );
                }
            }
            _ => panic!("expected rows"),
        }

        let mut session2 = Session::new(2, "root");
        let mut exec2 = heap_executor();
        let plans = plan(
            &session2,
            parse("CREATE TABLE eq_t (id INT, name VARCHAR(64) COLLATE utf8mb4_0900_ai_ci)")
                .unwrap(),
        );
        exec2.execute(&mut session2, &plans, None).unwrap();
        for (i, (stored, _)) in EQUAL_PAIRS.iter().enumerate() {
            if !stored.is_ascii() {
                continue;
            }
            let sql = format!("INSERT INTO eq_t VALUES ({}, '{stored}')", i + 1);
            let plans = plan(&session2, parse(&sql).unwrap());
            exec2.execute(&mut session2, &plans, None).unwrap();
        }
        for (stored, query) in EQUAL_PAIRS {
            if !stored.is_ascii() {
                continue;
            }
            let sql = format!("SELECT id FROM eq_t WHERE name = '{query}'");
            let plans = plan(&session2, parse(&sql).unwrap());
            let results = exec2.execute(&mut session2, &plans, None).unwrap();
            match &results[0] {
                QueryResult::Rows { rows, .. } => {
                    assert!(
                        !rows.is_empty(),
                        "WHERE name = '{query}' should match stored '{stored}'"
                    );
                }
                _ => panic!("expected rows"),
            }
        }
    }

    #[test]
    fn create_view_and_select() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE vt (id INT, label VARCHAR(16))",
            "INSERT INTO vt VALUES (1, 'a')",
            "CREATE VIEW v_ids AS SELECT id FROM vt",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let plans = plan(&session, parse("SELECT * FROM v_ids").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["id".to_string()]);
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            other => panic!("expected rows, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("SELECT * FROM information_schema.VIEWS").unwrap(),
        );
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "TABLE_SCHEMA");
                assert_eq!(columns[2], "VIEW_DEFINITION");
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0][1], "v_ids");
                assert!(rows[0][2].contains("SELECT id FROM vt"));
            }
            other => panic!("expected views rows, got {other:?}"),
        }
    }

    #[test]
    fn or_replace_view_creates_replaces_and_rejects_base_table() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE gap_v (id INT PRIMARY KEY, label VARCHAR(16))",
            "INSERT INTO gap_v VALUES (1, 'a')",
            "CREATE OR REPLACE VIEW gap_vw AS SELECT id FROM gap_v",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let plans = plan(&session, parse("SELECT * FROM gap_vw").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["id".to_string()]);
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            other => panic!("expected id rows after create, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("CREATE OR REPLACE VIEW gap_vw AS SELECT label FROM gap_v").unwrap(),
        );
        exec.execute(&mut session, &plans, None).unwrap();
        let plans = plan(&session, parse("SELECT * FROM gap_vw").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["label".to_string()]);
                assert_eq!(rows, &vec![vec!["a".to_string()]]);
            }
            other => panic!("expected replaced label rows, got {other:?}"),
        }

        let plans = plan(&session, parse("SHOW CREATE VIEW gap_vw").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert!(
                    rows[0][1].contains("SELECT label FROM gap_v"),
                    "SHOW CREATE VIEW should use replaced SQL, got {}",
                    rows[0][1]
                );
            }
            other => panic!("expected SHOW CREATE VIEW rows, got {other:?}"),
        }

        let plans = plan(
            &session,
            parse("CREATE VIEW gap_vw AS SELECT id FROM gap_v").unwrap(),
        );
        let err = exec.execute(&mut session, &plans, None).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("already exists") || msg.contains("已存在"),
            "plain CREATE VIEW must still error on duplicate, got {msg}"
        );

        let plans = plan(
            &session,
            parse("CREATE OR REPLACE VIEW gap_v AS SELECT id FROM gap_v").unwrap(),
        );
        match exec.execute(&mut session, &plans, None).unwrap_err() {
            ExecError::Mysql { code, message } => {
                assert_eq!(code, 1347);
                assert!(
                    message.contains("VIEW")
                        && (message.contains("gap_v") || message.contains("rusql.gap_v")),
                    "expected errno 1347 not VIEW, got {message}"
                );
            }
            other => panic!("expected errno 1347 replacing a base table, got {other:?}"),
        }
    }

    #[test]
    fn show_index_from_table() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE idx_show (id INT PRIMARY KEY, name VARCHAR(16))",
            "CREATE INDEX idx_show_name ON idx_show (name)",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let plans = plan(&session, parse("SHOW INDEX FROM idx_show").unwrap());
        let results = exec.execute(&mut session, &plans, None).unwrap();
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns.len(), 15);
                assert_eq!(columns[0], "Table");
                assert_eq!(columns[5], "Collation");
                assert_eq!(columns[13], "Visible");
                assert_eq!(columns[14], "Expression");
                let blank = rusql_core::DISPLAY_EMPTY;
                let index_row = |table: &str,
                                 non_unique: &str,
                                 key: &str,
                                 column: &str,
                                 null: &str|
                 -> Vec<String> {
                    vec![
                        table.into(),
                        non_unique.into(),
                        key.into(),
                        "1".into(),
                        column.into(),
                        "A".into(),
                        "0".into(),
                        String::new(),
                        String::new(),
                        null.into(),
                        "BTREE".into(),
                        blank.into(),
                        blank.into(),
                        "YES".into(),
                        String::new(),
                    ]
                };
                assert_eq!(
                    rows,
                    &vec![
                        index_row("idx_show", "0", "PRIMARY", "id", blank),
                        index_row("idx_show", "1", "idx_show_name", "name", "YES"),
                    ]
                );
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn foreign_key_insert_and_delete_restrict() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE fk_parent (id INT PRIMARY KEY)",
            "CREATE TABLE fk_child (id INT PRIMARY KEY, parent_id INT, CONSTRAINT fk_c_p FOREIGN KEY (parent_id) REFERENCES fk_parent (id))",
            "INSERT INTO fk_parent VALUES (1)",
            "INSERT INTO fk_child VALUES (1, 1)",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            exec.execute(&mut session, &plans, None).unwrap();
        }
        let bad = plan(
            &session,
            parse("INSERT INTO fk_child VALUES (2, 9)").unwrap(),
        );
        assert!(matches!(
            exec.execute(&mut session, &bad, None).unwrap_err(),
            ExecError::Mysql { code: 1452, .. }
        ));
        let del = plan(
            &session,
            parse("DELETE FROM fk_parent WHERE id = 1").unwrap(),
        );
        assert!(matches!(
            exec.execute(&mut session, &del, None).unwrap_err(),
            ExecError::Mysql { code: 1451, .. }
        ));
    }

    fn exec_sql(exec: &mut Executor<HeapEngine>, session: &mut Session, sql: &str) {
        session.statement_sql = sql.to_string();
        let plans = plan(session, parse(sql).unwrap());
        exec.execute(session, &plans, None).unwrap();
    }

    fn exec_sql_err(
        exec: &mut Executor<HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> ExecError {
        session.statement_sql = sql.to_string();
        let plans = plan(session, parse(sql).unwrap());
        exec.execute(session, &plans, None).unwrap_err()
    }

    #[test]
    fn prepare_execute_deallocate_text() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        exec_sql(&mut exec, &mut session, "PREPARE gap_stmt FROM 'SELECT 1'");
        let results = {
            let plans = plan(&session, parse("EXECUTE gap_stmt").unwrap());
            exec.execute(&mut session, &plans, None).unwrap()
        };
        match &results[0] {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns, &vec!["1".to_string()]);
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            other => panic!("expected SELECT 1 rows, got {other:?}"),
        }

        exec_sql(&mut exec, &mut session, "DEALLOCATE PREPARE gap_stmt");
        let err = exec_sql_err(&mut exec, &mut session, "EXECUTE gap_stmt");
        match err {
            ExecError::Mysql { code, message } => {
                assert_eq!(code, 1243);
                assert!(
                    message.contains("gap_stmt"),
                    "unknown handler should name the statement, got {message}"
                );
            }
            other => panic!("expected errno 1243, got {other:?}"),
        }
    }

    #[test]
    fn prepare_text_is_session_scoped() {
        let mut a = Session::new(1, "root");
        let mut b = Session::new(2, "root");
        let mut exec = heap_executor();
        exec_sql(&mut exec, &mut a, "PREPARE gap_stmt FROM 'SELECT 1'");
        assert!(matches!(
            exec_sql_err(&mut exec, &mut b, "EXECUTE gap_stmt"),
            ExecError::Mysql { code: 1243, .. }
        ));
        let results = {
            let plans = plan(&a, parse("EXECUTE gap_stmt").unwrap());
            exec.execute(&mut a, &plans, None).unwrap()
        };
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            other => panic!("session A should still EXECUTE, got {other:?}"),
        }
    }

    #[test]
    fn prepare_replace_and_drop_prepare_and_unsupported_using() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE gap_p (id INT PRIMARY KEY)",
            "INSERT INTO gap_p VALUES (1)",
            "PREPARE gap_stmt FROM 'SELECT id FROM gap_p'",
        ] {
            exec_sql(&mut exec, &mut session, sql);
        }
        exec_sql(&mut exec, &mut session, "PREPARE gap_stmt FROM 'SELECT 2'");
        let results = {
            let plans = plan(&session, parse("EXECUTE gap_stmt").unwrap());
            exec.execute(&mut session, &plans, None).unwrap()
        };
        match &results[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["2".to_string()]]);
            }
            other => panic!("re-PREPARE should replace SQL, got {other:?}"),
        }

        exec_sql(&mut exec, &mut session, "DROP PREPARE gap_stmt");
        assert!(matches!(
            exec_sql_err(&mut exec, &mut session, "EXECUTE gap_stmt"),
            ExecError::Mysql { code: 1243, .. }
        ));

        exec_sql(&mut exec, &mut session, "PREPARE gap_stmt FROM 'SELECT 1'");
        let err = exec_sql_err(&mut exec, &mut session, "EXECUTE gap_stmt USING @a");
        assert!(
            matches!(err, ExecError::Mysql { code: 1210, .. }),
            "USING with the wrong argument count must be errno 1210, got {err:?}"
        );

        let bad_prepare = parse("PREPARE gap_bad FROM 'NOT A STATEMENT'");
        assert!(
            bad_prepare.is_err(),
            "unsupported/invalid SQL must fail at PREPARE parse"
        );
    }

    #[test]
    fn prepare_unsupported_sql_fails_at_execute() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        exec_sql(
            &mut exec,
            &mut session,
            "PREPARE gap_stmt FROM 'SELECT ROW_NUMBER() OVER (ORDER BY 1 GROUPS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW)'",
        );
        let msg = exec_sql_err(&mut exec, &mut session, "EXECUTE gap_stmt").to_string();
        assert!(
            msg.to_ascii_lowercase().contains("groups")
                || msg.to_ascii_lowercase().contains("frame")
                || msg.contains("框架"),
            "unsupported inner SQL should fail at EXECUTE, got {msg}"
        );
    }

    fn exec_overlay(
        overlay: &mut rusql_storage::OverlayEngine<'_>,
        session: &mut Session,
        sql: &str,
    ) -> QueryResult {
        let plans = plan(session, parse(sql).unwrap());
        execute(overlay, session, &plans, None).unwrap().remove(0)
    }

    #[test]
    fn savepoint_rollback_restores_inserts_through_executor() {
        let dir = std::env::temp_dir().join(format!(
            "rusql-exec-savepoint-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let base = rusql_storage::PersistentEngine::open(&dir).unwrap();
        let mut txn = rusql_storage::TransactionState::new();
        let mut session = Session::new(1, "root");
        {
            let mut overlay = rusql_storage::OverlayEngine::new(&base, &mut txn);
            exec_overlay(
                &mut overlay,
                &mut session,
                "CREATE TABLE gap_sp (id INT PRIMARY KEY)",
            );
            exec_overlay(&mut overlay, &mut session, "INSERT INTO gap_sp VALUES (1)");
        }
        txn.create_savepoint("gap_sp1");
        {
            let mut overlay = rusql_storage::OverlayEngine::new(&base, &mut txn);
            exec_overlay(&mut overlay, &mut session, "INSERT INTO gap_sp VALUES (2)");
        }
        assert!(txn.rollback_to_savepoint("gap_sp1"));
        {
            let mut overlay = rusql_storage::OverlayEngine::new(&base, &mut txn);
            match exec_overlay(
                &mut overlay,
                &mut session,
                "SELECT id FROM gap_sp ORDER BY id",
            ) {
                QueryResult::Rows { rows, .. } => {
                    assert_eq!(rows, vec![vec!["1".to_string()]]);
                }
                other => panic!("expected remaining savepoint row, got {other:?}"),
            }
        }
        assert!(txn.release_savepoint("gap_sp1"));
        assert!(!txn.rollback_to_savepoint("gap_sp1"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn match_against_boolean_plus_word() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE ft_t (id INT PRIMARY KEY, body VARCHAR(64))",
            "INSERT INTO ft_t VALUES (1, 'foo bar'), (2, 'baz qux')",
        ] {
            exec_sql(&mut exec, &mut session, sql);
        }
        match exec_sql_err(
            &mut exec,
            &mut session,
            "SELECT id FROM ft_t WHERE MATCH(body) AGAINST ('+foo' IN BOOLEAN MODE)",
        ) {
            ExecError::Mysql { code, .. } => assert_eq!(code, 1191),
            other => panic!("expected errno 1191 without a FULLTEXT index, got {other:?}"),
        }
        exec_sql(
            &mut exec,
            &mut session,
            "CREATE FULLTEXT INDEX ft_body ON ft_t (body)",
        );
        let plans = plan(
            &session,
            parse("SELECT id FROM ft_t WHERE MATCH(body) AGAINST ('+foo' IN BOOLEAN MODE) ORDER BY id")
                .unwrap(),
        );
        match &exec.execute(&mut session, &plans, None).unwrap()[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string()]]);
            }
            other => panic!("expected foo row, got {other:?}"),
        }
        exec_sql(
            &mut exec,
            &mut session,
            "INSERT INTO ft_t VALUES (3, 'Foo extra')",
        );
        let plans = plan(
            &session,
            parse("SELECT id FROM ft_t WHERE MATCH(body) AGAINST ('+foo' IN BOOLEAN MODE) ORDER BY id")
                .unwrap(),
        );
        match &exec.execute(&mut session, &plans, None).unwrap()[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["1".to_string()], vec!["3".to_string()]]);
            }
            other => panic!("expected case-insensitive foo rows, got {other:?}"),
        }
        exec_sql(
            &mut exec,
            &mut session,
            "UPDATE ft_t SET body = 'gone' WHERE id = 1",
        );
        let plans = plan(
            &session,
            parse("SELECT id FROM ft_t WHERE MATCH(body) AGAINST ('+foo' IN BOOLEAN MODE) ORDER BY id")
                .unwrap(),
        );
        match &exec.execute(&mut session, &plans, None).unwrap()[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows, &vec![vec!["3".to_string()]]);
            }
            other => panic!("expected updated index, got {other:?}"),
        }
        match exec_sql_err(
            &mut exec,
            &mut session,
            "CREATE FULLTEXT INDEX ft_id ON ft_t (id)",
        ) {
            ExecError::Mysql { code, .. } => assert_eq!(code, 1283),
            other => panic!("expected errno 1283 for a non-text column, got {other:?}"),
        }
        exec_sql(
            &mut exec,
            &mut session,
            "CREATE FULLTEXT INDEX ft_body2 ON ft_t (body)",
        );
        match exec_sql_err(
            &mut exec,
            &mut session,
            "SELECT id FROM ft_t WHERE MATCH(body) AGAINST ('foo' IN NATURAL LANGUAGE MODE)",
        ) {
            ExecError::Mysql { code, .. } => assert_eq!(code, 1235),
            other => panic!("expected errno 1235 for natural language mode, got {other:?}"),
        }
        match exec_sql_err(
            &mut exec,
            &mut session,
            "SELECT id FROM ft_t WHERE MATCH(body) AGAINST ('foo' WITH QUERY EXPANSION)",
        ) {
            ExecError::Mysql { code, .. } => assert_eq!(code, 1235),
            other => panic!("expected errno 1235 for query expansion, got {other:?}"),
        }
        exec_sql(
            &mut exec,
            &mut session,
            "CREATE TABLE ft_plain (id INT PRIMARY KEY, body VARCHAR(64))",
        );
        exec_sql(
            &mut exec,
            &mut session,
            "INSERT INTO ft_plain VALUES (1, 'foo')",
        );
        match exec_sql_err(
            &mut exec,
            &mut session,
            "SELECT id FROM ft_plain WHERE MATCH(body) AGAINST ('+foo')",
        ) {
            ExecError::Mysql { code, .. } => assert_eq!(code, 1191),
            other => panic!("expected errno 1191 before natural-language rejection, got {other:?}"),
        }
    }

    #[test]
    fn unqualified_join_on_matches_mysql() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        for sql in [
            "CREATE TABLE t1 (id1 INT NOT NULL)",
            "CREATE TABLE t2 (id2 INT NOT NULL)",
            "INSERT INTO t1 VALUES (1),(2)",
            "INSERT INTO t2 VALUES (1)",
        ] {
            exec_sql(&mut exec, &mut session, sql);
        }
        let plans = plan(
            &session,
            parse("SELECT * FROM t1 LEFT JOIN t2 ON id1 = id2").unwrap(),
        );
        match exec.execute(&mut session, &plans, None) {
            Ok(results) => match &results[0] {
                QueryResult::Rows { columns, rows } => {
                    assert_eq!(columns, &["id1".to_string(), "id2".to_string()]);
                    assert_eq!(rows.len(), 2);
                }
                other => panic!("expected rows, got {other:?}"),
            },
            Err(err) => panic!("unqualified join failed: {err}"),
        }
    }
}
