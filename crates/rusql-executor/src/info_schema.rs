//! Virtual information_schema and DESCRIBE result helpers.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};

use rusql_core::{
    column_type_display, data_type_name, table_storage_key, Collation, ColumnDef, EventMeta,
    IndexMeta, ProcessListRow, Session, TableMeta, ViewMeta,
    DEFAULT_COLLATION as CORE_DEFAULT_COLLATION, DISPLAY_EMPTY,
};
use rusql_storage::{Row, StorageEngine};

use crate::{ExecError, QueryResult};

pub const DEFAULT_SCHEMA: &str = "rusql";
pub const DEFAULT_CHARSET: &str = "utf8mb4";
pub const DEFAULT_COLLATION: &str = "utf8mb4_unicode_ci";

const SHOW_COLLATION_COLUMNS: [&str; 7] = [
    "Collation",
    "Charset",
    "Id",
    "Default",
    "Compiled",
    "Sortlen",
    "Pad_attribute",
];

const DESCRIBE_COLUMNS: [&str; 6] = ["Field", "Type", "Null", "Key", "Default", "Extra"];

/// MySQL 8.0 `TABLES` subset. `TABLE_CATALOG` is always `def`.
const INFO_TABLES_COLUMNS: [&str; 5] = [
    "TABLE_CATALOG",
    "TABLE_SCHEMA",
    "TABLE_NAME",
    "TABLE_TYPE",
    "TABLE_COMMENT",
];

const INFO_COLUMNS_COLUMNS: [&str; 12] = [
    "TABLE_SCHEMA",
    "TABLE_NAME",
    "COLUMN_NAME",
    "ORDINAL_POSITION",
    "DATA_TYPE",
    "COLUMN_TYPE",
    "IS_NULLABLE",
    "COLUMN_COLLATION",
    "COLUMN_DEFAULT",
    "EXTRA",
    "COLUMN_KEY",
    "COLUMN_COMMENT",
];

/// MySQL 8.0 `SCHEMATA` subset. `CATALOG_NAME` is always `def`.
/// `SQL_PATH` and `DEFAULT_ENCRYPTION` are not in this subset.
const INFO_SCHEMATA_COLUMNS: [&str; 4] = [
    "CATALOG_NAME",
    "SCHEMA_NAME",
    "DEFAULT_CHARACTER_SET_NAME",
    "DEFAULT_COLLATION_NAME",
];

const INFO_STATISTICS_COLUMNS: [&str; 9] = [
    "TABLE_SCHEMA",
    "TABLE_NAME",
    "INDEX_NAME",
    "SEQ_IN_INDEX",
    "COLUMN_NAME",
    "NON_UNIQUE",
    "INDEX_TYPE",
    "COMMENT",
    "INDEX_COMMENT",
];

const INFO_KEY_COLUMN_USAGE_COLUMNS: [&str; 7] = [
    "TABLE_SCHEMA",
    "TABLE_NAME",
    "COLUMN_NAME",
    "CONSTRAINT_NAME",
    "REFERENCED_TABLE_SCHEMA",
    "REFERENCED_TABLE_NAME",
    "REFERENCED_COLUMN_NAME",
];

/// Portable `information_schema.TABLE_CONSTRAINTS` subset (M119).
/// Must include `CONSTRAINT_NAME`, `TABLE_NAME`, `CONSTRAINT_TYPE`.
/// Not the full MySQL 8.0 column set (`CONSTRAINT_CATALOG`, `ENFORCED`, …).
const INFO_TABLE_CONSTRAINTS_COLUMNS: [&str; 5] = [
    "CONSTRAINT_SCHEMA",
    "CONSTRAINT_NAME",
    "TABLE_SCHEMA",
    "TABLE_NAME",
    "CONSTRAINT_TYPE",
];

const INFO_ROUTINES_COLUMNS: [&str; 4] = [
    "ROUTINE_SCHEMA",
    "ROUTINE_NAME",
    "ROUTINE_TYPE",
    "DTD_IDENTIFIER",
];

/// Portable `information_schema.PARAMETERS` subset (M121).
/// Must include `SPECIFIC_NAME`, `PARAMETER_MODE`, `PARAMETER_NAME`, `DATA_TYPE`.
/// Not the full MySQL 8.0 column set (`SPECIFIC_CATALOG`, `DTD_IDENTIFIER`, …).
const INFO_PARAMETERS_COLUMNS: [&str; 7] = [
    "SPECIFIC_SCHEMA",
    "SPECIFIC_NAME",
    "ORDINAL_POSITION",
    "PARAMETER_MODE",
    "PARAMETER_NAME",
    "DATA_TYPE",
    "ROUTINE_TYPE",
];

const INFO_TRIGGERS_COLUMNS: [&str; 6] = [
    "TRIGGER_SCHEMA",
    "TRIGGER_NAME",
    "EVENT_MANIPULATION",
    "EVENT_OBJECT_TABLE",
    "ACTION_TIMING",
    "ACTION_STATEMENT",
];

/// Documented MySQL-like `information_schema.EVENTS` columns (M109).
/// No CREATED / LAST_ALTERED stubs — those would invent timestamps.
const INFO_EVENTS_COLUMNS: [&str; 13] = [
    "EVENT_SCHEMA",
    "EVENT_NAME",
    "DEFINER",
    "EVENT_TYPE",
    "EXECUTE_AT",
    "INTERVAL_VALUE",
    "INTERVAL_FIELD",
    "STARTS",
    "ENDS",
    "STATUS",
    "ON_COMPLETION",
    "LAST_EXECUTED",
    "EVENT_COMMENT",
];

const EVENTS_STUB_DEFINER: &str = "root@%";
const EVENTS_DEFAULT_ON_COMPLETION: &str = "NOT PRESERVE";

const SHOW_INDEX_COLUMNS: [&str; 15] = [
    "Table",
    "Non_unique",
    "Key_name",
    "Seq_in_index",
    "Column_name",
    "Collation",
    "Cardinality",
    "Sub_part",
    "Packed",
    "Null",
    "Index_type",
    "Comment",
    "Index_comment",
    "Visible",
    "Expression",
];

pub const SHOW_INDEX_VIRTUAL_TABLE: &str = "__rusql_show_index";

/// M53 `SHOW PROCESSLIST` column names and order (must not change).
const PROCESSLIST_COLUMNS: [&str; 8] = [
    "Id", "User", "Host", "db", "Command", "Time", "State", "Info",
];

pub const PROCESSLIST_VIRTUAL_TABLE: &str = "__rusql_processlist";

/// MySQL 8.0 `information_schema.PROCESSLIST` names (same 8 cells as SHOW).
const INFO_PROCESSLIST_COLUMNS: [&str; 8] = [
    "ID", "USER", "HOST", "DB", "COMMAND", "TIME", "STATE", "INFO",
];

/// DESCRIBE / SHOW COLUMNS result for one table.
pub fn describe_table(meta: &TableMeta) -> QueryResult {
    let rows: Vec<Row> = meta
        .columns
        .iter()
        .map(|c| {
            vec![
                c.name.clone(),
                column_type_display(&c.data_type),
                if c.nullable {
                    "YES".into()
                } else {
                    "NO".into()
                },
                if c.primary_key {
                    "PRI".into()
                } else {
                    rusql_core::DISPLAY_EMPTY.into()
                },
                c.default
                    .as_ref()
                    .map(crate::default_expr::describe_default_value)
                    .unwrap_or_else(|| "NULL".into()),
                if c.auto_increment {
                    "auto_increment".into()
                } else {
                    rusql_core::DISPLAY_EMPTY.into()
                },
            ]
        })
        .collect();
    QueryResult::Rows {
        columns: DESCRIBE_COLUMNS.iter().map(|s| (*s).to_string()).collect(),
        rows,
    }
}

pub fn describe_table_by_name(session: &Session, table: &str) -> Result<QueryResult, ExecError> {
    let meta =
        session.catalog.get_table(table).cloned().ok_or_else(|| {
            ExecError::Storage(rusql_storage::StorageError::table_not_found(table))
        })?;
    Ok(describe_table(&meta))
}

/// `SHOW CREATE TABLE` result (Table, Create Table).
pub fn show_create_table(meta: &TableMeta) -> QueryResult {
    use std::collections::HashMap;

    let mut checks_by_column: HashMap<&str, Vec<&rusql_core::CheckConstraintMeta>> = HashMap::new();
    let mut table_checks = Vec::new();
    for chk in &meta.check_constraints {
        if let Some(col) = chk.column.as_deref() {
            checks_by_column.entry(col).or_default().push(chk);
        } else {
            table_checks.push(chk);
        }
    }

    let col_defs: Vec<String> = meta
        .columns
        .iter()
        .map(|c| {
            let mut def = format!(
                "`{}` {}",
                c.name,
                rusql_core::column_type_show_create(&c.data_type)
            );
            if !c.nullable {
                def.push_str(" NOT NULL");
            }
            if c.auto_increment {
                def.push_str(" AUTO_INCREMENT");
            }
            if let Some(d) = &c.default {
                def.push_str(&crate::default_expr::format_default_for_show(d));
            }
            if let Some(gen) = &c.virtual_generated {
                def.push_str(" AS (");
                def.push_str(gen.expression_sql.trim());
                def.push_str(") VIRTUAL");
            }
            if c.invisible {
                def.push_str(" INVISIBLE");
            }
            if c.nullable && c.default.is_none() && c.virtual_generated.is_none() {
                def.push_str(" DEFAULT NULL");
            }
            if let Some(checks) = checks_by_column.get(c.name.as_str()) {
                for chk in checks {
                    def.push_str(" CHECK (");
                    def.push_str(chk.expression_sql.trim());
                    def.push(')');
                }
            }
            def
        })
        .collect();
    let mut parts = col_defs;
    let pk_cols: Vec<String> = meta
        .columns
        .iter()
        .filter(|col| col.primary_key)
        .map(|col| format!("`{}`", col.name))
        .collect();
    if !pk_cols.is_empty() {
        parts.push(format!("PRIMARY KEY ({})", pk_cols.join(", ")));
    }
    for chk in table_checks {
        let mut piece = String::new();
        if let Some(n) = &chk.name {
            piece.push_str(&format!("CONSTRAINT `{n}` "));
        }
        piece.push_str("CHECK (");
        piece.push_str(chk.expression_sql.trim());
        piece.push(')');
        parts.push(piece);
    }
    let engine_name = meta.engine_name.as_deref().unwrap_or("InnoDB");
    let mut ddl = format!(
        "CREATE TABLE `{}` (\n  {}\n) ENGINE={engine_name} DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci",
        meta.name,
        parts.join(",\n  ")
    );
    if let Some(rp) = &meta.range_partition {
        ddl.push_str(" PARTITION BY RANGE (");
        ddl.push_str(&rp.key_column);
        ddl.push_str(") (");
        let part_defs: Vec<String> = rp
            .partitions
            .iter()
            .map(|p| {
                let bound = match p.less_than {
                    rusql_core::RangePartitionBound::MaxValue => "MAXVALUE".to_string(),
                    rusql_core::RangePartitionBound::Value(v) => format!("({v})"),
                };
                format!("PARTITION {} VALUES LESS THAN {bound}", p.name)
            })
            .collect();
        ddl.push_str(&part_defs.join(", "));
        ddl.push(')');
    }
    if let Some(n) = meta.auto_increment_next {
        ddl.push_str(&format!(" AUTO_INCREMENT={n}"));
    }
    QueryResult::Rows {
        columns: vec!["Table".into(), "Create Table".into()],
        rows: vec![vec![meta.name.clone(), ddl]],
    }
}

pub fn show_create_table_by_name(session: &Session, table: &str) -> Result<QueryResult, ExecError> {
    let meta =
        session.catalog.get_table(table).cloned().ok_or_else(|| {
            ExecError::Storage(rusql_storage::StorageError::table_not_found(table))
        })?;
    Ok(show_create_table(&meta))
}

/// `SHOW CREATE VIEW` result (View, Create View, character_set_client, collation_connection).
/// DDL is reconstructed from the catalog SELECT — not ALGORITHM / DEFINER / SQL SECURITY.
pub fn show_create_view(meta: &ViewMeta) -> QueryResult {
    let display = view_display_name(&meta.name);
    let ident = display.replace('`', "``");
    let ddl = format!("CREATE VIEW `{ident}` AS {}", meta.sql);
    QueryResult::Rows {
        columns: vec![
            "View".into(),
            "Create View".into(),
            "character_set_client".into(),
            "collation_connection".into(),
        ],
        rows: vec![vec![
            display.to_string(),
            ddl,
            DEFAULT_CHARSET.to_string(),
            DEFAULT_COLLATION.to_string(),
        ]],
    }
}

pub fn show_create_view_by_name(session: &Session, view: &str) -> Result<QueryResult, ExecError> {
    let meta =
        session.catalog.get_view(view).cloned().ok_or_else(|| {
            ExecError::Storage(rusql_storage::StorageError::table_not_found(view))
        })?;
    Ok(show_create_view(&meta))
}

fn view_display_name(storage_key: &str) -> &str {
    storage_key.rsplit('.').next().unwrap_or(storage_key)
}

/// `INFORMATION_SCHEMA.ENGINES`. rusql stores rows in its own engine and reports InnoDB.
pub fn scan_information_schema_engines() -> QueryResult {
    QueryResult::Rows {
        columns: vec![
            "ENGINE".into(),
            "SUPPORT".into(),
            "COMMENT".into(),
            "TRANSACTIONS".into(),
            "XA".into(),
            "SAVEPOINTS".into(),
        ],
        rows: vec![vec![
            "InnoDB".into(),
            "DEFAULT".into(),
            "Supports transactions, row-level locking, and foreign keys".into(),
            "YES".into(),
            "YES".into(),
            "YES".into(),
        ]],
    }
}

/// `INFORMATION_SCHEMA.PLUGINS`. InnoDB is active. Partitioning is not loaded.
pub fn scan_information_schema_plugins() -> QueryResult {
    QueryResult::Rows {
        columns: vec![
            "PLUGIN_NAME".into(),
            "PLUGIN_VERSION".into(),
            "PLUGIN_STATUS".into(),
            "PLUGIN_TYPE".into(),
            "PLUGIN_TYPE_VERSION".into(),
            "PLUGIN_LIBRARY".into(),
            "PLUGIN_LIBRARY_VERSION".into(),
            "PLUGIN_AUTHOR".into(),
            "PLUGIN_DESCRIPTION".into(),
            "PLUGIN_LICENSE".into(),
            "LOAD_OPTION".into(),
        ],
        rows: vec![vec![
            "InnoDB".into(),
            "1.0".into(),
            "ACTIVE".into(),
            "STORAGE ENGINE".into(),
            "80033.0".into(),
            String::new(),
            String::new(),
            "rusql".into(),
            "Supports transactions, row-level locking, and foreign keys".into(),
            "GPL".into(),
            "ON".into(),
        ]],
    }
}

/// `SELECT * FROM information_schema.tables`
pub fn scan_information_schema_tables<E: StorageEngine>(
    engine: &E,
    session: &Session,
    schema: &str,
) -> QueryResult {
    let mut names: std::collections::HashSet<String> =
        engine.table_names_in(schema).into_iter().collect();
    for view in session.catalog.view_names() {
        let bare = if schema == DEFAULT_SCHEMA {
            if view.contains('.') {
                continue;
            }
            view.clone()
        } else if let Some(rest) = view.strip_prefix(&format!("{schema}.")) {
            rest.to_string()
        } else {
            continue;
        };
        names.insert(bare);
    }
    let mut names: Vec<_> = names.into_iter().collect();
    names.sort();
    let rows: Vec<Row> = names
        .into_iter()
        .map(|t| {
            let key = table_storage_key(schema, &t);
            let kind = if session.catalog.is_view(&key) {
                "VIEW"
            } else {
                "BASE TABLE"
            };
            let comment = session
                .catalog
                .get_table(&key)
                .and_then(|meta| meta.comment.clone())
                .filter(|comment| !comment.is_empty())
                .unwrap_or_else(|| DISPLAY_EMPTY.to_string());
            vec!["def".into(), schema.into(), t, kind.into(), comment]
        })
        .collect();
    QueryResult::Rows {
        columns: INFO_TABLES_COLUMNS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        rows,
    }
}

const INFO_VIEWS_COLUMNS: [&str; 3] = ["TABLE_SCHEMA", "TABLE_NAME", "VIEW_DEFINITION"];

/// `SELECT * FROM information_schema.VIEWS`
pub fn scan_information_schema_views(session: &Session) -> QueryResult {
    let mut names: Vec<_> = session.catalog.view_names().cloned().collect();
    names.sort();
    let rows: Vec<Row> = names
        .into_iter()
        .filter_map(|name| {
            session.catalog.get_view(&name).map(|view| {
                vec![
                    session.database.clone(),
                    view.name.clone(),
                    view.sql.clone(),
                ]
            })
        })
        .collect();
    QueryResult::Rows {
        columns: INFO_VIEWS_COLUMNS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        rows,
    }
}

/// Unquote a single-quoted MySQL literal for `information_schema.COLUMNS.COLUMN_DEFAULT`.
fn unquote_mysql_string_literal(expr: &str) -> Option<String> {
    let expr = expr.trim();
    if expr.len() < 2 {
        return None;
    }
    let quoted = (expr.starts_with('\'') && expr.ends_with('\''))
        || (expr.starts_with('"') && expr.ends_with('"'));
    if !quoted {
        return None;
    }
    let inner = &expr[1..expr.len() - 1];
    let mut out = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\'' && chars.peek() == Some(&'\'') {
            chars.next();
            out.push('\'');
        } else {
            out.push(c);
        }
    }
    Some(out)
}

/// `information_schema.COLUMNS.COLUMN_DEFAULT` (SQL NULL when unset).
fn info_schema_column_default(col: &ColumnDef) -> String {
    let Some(def) = col.default.as_ref() else {
        return String::new();
    };
    let expr = def.expression_sql.trim();
    if let Some(unquoted) = unquote_mysql_string_literal(expr) {
        return unquoted;
    }
    crate::default_expr::describe_default_value(def)
}

/// `information_schema.COLUMNS.EXTRA` (MySQL 8.0 subset: auto_increment, VIRTUAL GENERATED).
fn info_schema_column_extra(col: &ColumnDef) -> String {
    let mut parts = Vec::new();
    if col.is_virtual_generated() {
        parts.push("VIRTUAL GENERATED");
    }
    if col.auto_increment {
        parts.push("auto_increment");
    }
    parts.join(" ")
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ColumnKeyRank {
    None = 0,
    Mul = 1,
    Uni = 2,
    Pri = 3,
}

fn column_key_rank(
    col: &ColumnDef,
    meta: &TableMeta,
    table_indexes: &[IndexMeta],
    unique_index_names: &[String],
) -> ColumnKeyRank {
    let mut rank = if col.primary_key {
        ColumnKeyRank::Pri
    } else {
        ColumnKeyRank::None
    };
    let col_name = col.name.as_str();
    for idx in table_indexes {
        if !idx.columns.iter().any(|c| c.eq_ignore_ascii_case(col_name)) {
            continue;
        }
        let idx_rank = if idx.name.eq_ignore_ascii_case("PRIMARY") {
            ColumnKeyRank::Pri
        } else if unique_index_names
            .iter()
            .any(|n| n.eq_ignore_ascii_case(&idx.name))
        {
            ColumnKeyRank::Uni
        } else {
            ColumnKeyRank::Mul
        };
        rank = rank.max(idx_rank);
    }
    if rank < ColumnKeyRank::Mul
        && meta
            .foreign_keys
            .iter()
            .any(|fk| fk.columns.iter().any(|c| c.eq_ignore_ascii_case(col_name)))
    {
        rank = ColumnKeyRank::Mul;
    }
    rank
}

fn column_key_label(rank: ColumnKeyRank) -> &'static str {
    match rank {
        ColumnKeyRank::Pri => "PRI",
        ColumnKeyRank::Uni => "UNI",
        ColumnKeyRank::Mul => "MUL",
        ColumnKeyRank::None => "",
    }
}

fn column_collation_name(col: &ColumnDef) -> String {
    col.collation
        .map(|c| c.name().to_string())
        .unwrap_or_else(|| DEFAULT_COLLATION.into())
}

fn information_schema_column_row(
    schema: &str,
    table: &str,
    ordinal: usize,
    col: &ColumnDef,
    meta: &TableMeta,
    table_indexes: &[IndexMeta],
    unique_index_names: &[String],
) -> Row {
    vec![
        schema.into(),
        table.into(),
        col.name.clone(),
        ordinal.to_string(),
        data_type_name(&col.data_type),
        column_type_display(&col.data_type),
        if col.nullable {
            "YES".into()
        } else {
            "NO".into()
        },
        column_collation_name(col),
        info_schema_column_default(col),
        info_schema_column_extra(col),
        column_key_label(column_key_rank(
            col,
            meta,
            table_indexes,
            unique_index_names,
        ))
        .into(),
        col.comment
            .clone()
            .filter(|comment| !comment.is_empty())
            .unwrap_or_else(|| DISPLAY_EMPTY.to_string()),
    ]
}

/// `SELECT * FROM information_schema.columns [WHERE table_name = '…']`
pub fn scan_information_schema_columns<E: StorageEngine>(
    engine: &E,
    session: &Session,
    table_filter: Option<&str>,
) -> Result<QueryResult, ExecError> {
    let all_indexes = engine.index_metas();
    let mut names = engine.table_names_in(&session.database);
    names.sort();
    let mut rows = Vec::new();
    for table in names {
        if table_filter.is_some_and(|f| !f.eq_ignore_ascii_case(&table)) {
            continue;
        }
        let key = table_storage_key(&session.database, &table);
        let meta = session.catalog.get_table(&key).cloned().ok_or_else(|| {
            ExecError::Storage(rusql_storage::StorageError::table_not_found(&table))
        })?;
        let table_indexes: Vec<IndexMeta> = all_indexes
            .iter()
            .filter(|idx| idx.table.eq_ignore_ascii_case(&table))
            .cloned()
            .collect();
        let mut unique_index_names = unique_constraints_for(&key);
        unique_index_names.sort();
        for (i, col) in meta.columns.iter().enumerate() {
            rows.push(information_schema_column_row(
                &session.database,
                &table,
                i + 1,
                col,
                &meta,
                &table_indexes,
                &unique_index_names,
            ));
        }
    }
    Ok(QueryResult::Rows {
        columns: INFO_COLUMNS_COLUMNS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        rows,
    })
}

const SQLTOOLS_COLUMNS_EXTRA: [&str; 6] = [
    "TABLE_CATALOG",
    "CHARACTER_MAXIMUM_LENGTH",
    "DATETIME_PRECISION",
    "NUMERIC_PRECISION",
    "NUMERIC_SCALE",
    "REFERENCED_COLUMN_NAME",
];

/// Column rows for the SQLTools `fetchColumns` join.
///
/// The extra cells are not part of `SELECT * FROM information_schema.COLUMNS`.
/// `TABLE_CATALOG` is `def`. Length and precision are empty when MySQL would
/// report NULL. `REFERENCED_COLUMN_NAME` comes from the table's foreign keys.
pub fn scan_sqltools_column_listing<E: StorageEngine>(
    engine: &E,
    session: &Session,
) -> Result<QueryResult, ExecError> {
    let all_indexes = engine.index_metas();
    let mut schemas = engine.list_databases();
    schemas.sort();
    let mut rows = Vec::new();
    for schema in schemas {
        let mut names = engine.table_names_in(&schema);
        names.sort();
        for table in names {
            let key = table_storage_key(&schema, &table);
            let meta = session.catalog.get_table(&key).cloned().ok_or_else(|| {
                ExecError::Storage(rusql_storage::StorageError::table_not_found(&table))
            })?;
            let table_indexes: Vec<IndexMeta> = all_indexes
                .iter()
                .filter(|idx| {
                    idx.table.eq_ignore_ascii_case(&table) || idx.table.eq_ignore_ascii_case(&key)
                })
                .cloned()
                .collect();
            let mut unique_index_names = unique_constraints_for(&key);
            unique_index_names.sort();
            for (i, col) in meta.columns.iter().enumerate() {
                let mut row = information_schema_column_row(
                    &schema,
                    &table,
                    i + 1,
                    col,
                    &meta,
                    &table_indexes,
                    &unique_index_names,
                );
                let (char_len, dt_prec, num_prec, num_scale) = column_numeric_attrs(&col.data_type);
                row.push("def".into());
                row.push(char_len);
                row.push(dt_prec);
                row.push(num_prec);
                row.push(num_scale);
                row.push(referenced_column_name(&meta, &col.name));
                rows.push(row);
            }
        }
    }
    let mut columns: Vec<String> = INFO_COLUMNS_COLUMNS
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    columns.extend(SQLTOOLS_COLUMNS_EXTRA.iter().map(|s| (*s).to_string()));
    Ok(QueryResult::Rows { columns, rows })
}

fn column_numeric_attrs(data_type: &str) -> (String, String, String, String) {
    let base = data_type_name(data_type);
    let nums = numeric_type_params(data_type);
    let char_len = match base.as_str() {
        "char" | "varchar" | "binary" | "varbinary" => {
            nums.first().map(|n| n.to_string()).unwrap_or_default()
        }
        _ => String::new(),
    };
    let dt_prec = match base.as_str() {
        "datetime" | "timestamp" | "time" => {
            nums.first().map(|n| n.to_string()).unwrap_or_default()
        }
        _ => String::new(),
    };
    let (num_prec, num_scale) = match base.as_str() {
        "decimal" | "numeric" => {
            let precision = nums.first().copied().unwrap_or(10).to_string();
            let scale = nums.get(1).copied().unwrap_or(0).to_string();
            (precision, scale)
        }
        _ => (String::new(), String::new()),
    };
    (char_len, dt_prec, num_prec, num_scale)
}

fn numeric_type_params(data_type: &str) -> Vec<u32> {
    let Some(open) = data_type.find('(') else {
        return Vec::new();
    };
    let Some(close) = data_type.rfind(')') else {
        return Vec::new();
    };
    if close <= open {
        return Vec::new();
    }
    let inner = &data_type[open + 1..close];
    if inner.contains('\'') || inner.contains('"') {
        return Vec::new();
    }
    inner
        .split(',')
        .filter_map(|part| part.trim().parse().ok())
        .collect()
}

fn referenced_column_name(meta: &TableMeta, column: &str) -> String {
    for fk in &meta.foreign_keys {
        if let Some(pos) = fk
            .columns
            .iter()
            .position(|name| name.eq_ignore_ascii_case(column))
        {
            if let Some(name) = fk.referenced_columns.get(pos) {
                if !name.is_empty() {
                    return name.clone();
                }
            }
        }
    }
    String::new()
}

/// `SELECT * FROM information_schema.SCHEMATA`
pub fn scan_information_schema_schemata<E: StorageEngine>(engine: &E) -> QueryResult {
    let rows: Vec<Row> = engine
        .list_databases()
        .into_iter()
        .map(|schema| {
            let (charset, collation) = engine
                .database_charset_collation(&schema)
                .unwrap_or_else(|| (DEFAULT_CHARSET.into(), DEFAULT_COLLATION.into()));
            // MySQL reports one catalog, `def`, for every schema.
            vec!["def".into(), schema, charset, collation]
        })
        .collect();
    QueryResult::Rows {
        columns: INFO_SCHEMATA_COLUMNS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        rows,
    }
}

/// `SHOW INDEX FROM tbl` — MySQL 8.0 column layout for one table.
pub fn show_index_for_table<E: StorageEngine>(
    engine: &E,
    session: &Session,
    table: &str,
) -> Result<QueryResult, ExecError> {
    let meta =
        session.catalog.get_table(table).cloned().ok_or_else(|| {
            ExecError::Storage(rusql_storage::StorageError::table_not_found(table))
        })?;
    let label = table.rsplit('.').next().unwrap_or(table);
    let cardinality = engine.row_count(table).unwrap_or(0).to_string();
    let unique_names = unique_constraint_names(table);
    let mut rows = Vec::new();
    let index_metas: Vec<_> = engine
        .index_metas()
        .into_iter()
        .filter(|idx| idx.table.eq_ignore_ascii_case(table))
        .collect();
    let has_primary_idx = index_metas.iter().any(|idx| idx.name == "PRIMARY");
    if !has_primary_idx {
        for col in &meta.columns {
            if col.primary_key {
                rows.push(show_index_row(ShowIndexCell {
                    table: label,
                    non_unique: "0",
                    key_name: "PRIMARY",
                    seq: 1,
                    column_name: &col.name,
                    nullable: col.nullable,
                    cardinality: &cardinality,
                    index_type: "BTREE",
                    visible: "YES",
                    expression: "",
                    index_comment: "",
                }));
            }
        }
    }
    for idx in index_metas {
        let non_unique = if idx.name == "PRIMARY"
            || unique_names
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&idx.name))
        {
            "0"
        } else {
            "1"
        };
        let index_type = if idx.fulltext { "FULLTEXT" } else { "BTREE" };
        let visible = if idx.invisible { "NO" } else { "YES" };
        let expression = idx.functional_key.as_deref().unwrap_or("");
        let index_comment = idx.comment.as_str();
        let columns = if idx.columns.is_empty() && !expression.is_empty() {
            vec![expression.to_string()]
        } else {
            idx.columns.clone()
        };
        for (seq, col) in columns.iter().enumerate() {
            let nullable = meta
                .columns
                .iter()
                .find(|def| def.name.eq_ignore_ascii_case(col))
                .is_some_and(|def| def.nullable);
            rows.push(show_index_row(ShowIndexCell {
                table: label,
                non_unique,
                key_name: &idx.name,
                seq: seq + 1,
                column_name: col,
                nullable,
                cardinality: &cardinality,
                index_type,
                visible,
                expression,
                index_comment,
            }));
        }
    }
    rows.sort_by(|a, b| {
        (a[2].as_str(), a[4].as_str(), a[3].as_str()).cmp(&(
            b[2].as_str(),
            b[4].as_str(),
            b[3].as_str(),
        ))
    });
    Ok(QueryResult::Rows {
        columns: SHOW_INDEX_COLUMNS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        rows,
    })
}

struct ShowIndexCell<'a> {
    table: &'a str,
    non_unique: &'a str,
    key_name: &'a str,
    seq: usize,
    column_name: &'a str,
    nullable: bool,
    cardinality: &'a str,
    index_type: &'a str,
    visible: &'a str,
    expression: &'a str,
    index_comment: &'a str,
}

fn show_index_row(cell: ShowIndexCell<'_>) -> Row {
    vec![
        cell.table.into(),
        cell.non_unique.into(),
        cell.key_name.into(),
        cell.seq.to_string(),
        cell.column_name.into(),
        "A".into(),
        cell.cardinality.into(),
        String::new(),
        String::new(),
        if cell.nullable {
            "YES".into()
        } else {
            DISPLAY_EMPTY.into()
        },
        cell.index_type.into(),
        DISPLAY_EMPTY.into(),
        if cell.index_comment.is_empty() {
            DISPLAY_EMPTY.into()
        } else {
            cell.index_comment.into()
        },
        cell.visible.into(),
        if cell.expression.is_empty() {
            String::new()
        } else {
            cell.expression.into()
        },
    ]
}

fn processlist_row_cells(r: ProcessListRow) -> Row {
    vec![
        r.id.to_string(),
        r.user,
        r.host,
        r.db,
        r.command,
        r.time.to_string(),
        r.state,
        r.info.unwrap_or_default(),
    ]
}

fn session_processlist_row(session: &Session) -> ProcessListRow {
    ProcessListRow {
        id: session.id,
        user: session.user.clone(),
        host: session.host.clone(),
        db: session.database.clone(),
        command: "Sleep".into(),
        time: 0,
        state: String::new(),
        info: None,
    }
}

/// `SHOW PROCESSLIST` via internal virtual table.
pub fn show_processlist(session: &Session) -> Result<QueryResult, ExecError> {
    let registry = session
        .process_list
        .as_ref()
        .ok_or_else(|| ExecError::Message("process list unavailable".into()))?;
    let rows: Vec<Row> = registry
        .snapshot()
        .into_iter()
        .map(processlist_row_cells)
        .collect();
    Ok(QueryResult::Rows {
        columns: PROCESSLIST_COLUMNS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        rows,
    })
}

/// Live `information_schema.PROCESSLIST` rows from the M53 connection registry (M120).
/// Always includes the current session (`CONNECTION_ID()`), even without a registry.
pub fn scan_information_schema_processlist(session: &Session) -> QueryResult {
    let mut rows: Vec<ProcessListRow> = session
        .process_list
        .as_ref()
        .map(|reg| reg.snapshot())
        .unwrap_or_default();
    if !rows.iter().any(|r| r.id == session.id) {
        let current = session
            .process_list
            .as_ref()
            .and_then(|reg| reg.current(session.id))
            .unwrap_or_else(|| session_processlist_row(session));
        rows.push(current);
        rows.sort_by_key(|r| r.id);
    }
    QueryResult::Rows {
        columns: INFO_PROCESSLIST_COLUMNS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        rows: rows.into_iter().map(processlist_row_cells).collect(),
    }
}

/// `SHOW COLLATION` — supported utf8mb4 collations (M59).
pub fn show_collation(filter: Option<&str>) -> QueryResult {
    let mut rows: Vec<Row> = Collation::supported()
        .iter()
        .enumerate()
        .map(|(i, c)| {
            vec![
                c.name().into(),
                c.charset().into(),
                (i as u32 + 1).to_string(),
                if *c == CORE_DEFAULT_COLLATION {
                    "Yes".into()
                } else {
                    "".into()
                },
                "Yes".into(),
                "8".into(),
                "PAD SPACE".into(),
            ]
        })
        .collect();
    if let Some(name) = filter {
        rows.retain(|r| r[0].eq_ignore_ascii_case(name));
    }
    QueryResult::Rows {
        columns: SHOW_COLLATION_COLUMNS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        rows,
    }
}

/// `SELECT * FROM information_schema.STATISTICS`
pub fn scan_information_schema_statistics<E: StorageEngine>(
    engine: &E,
    session: &Session,
) -> Result<QueryResult, ExecError> {
    let mut rows = Vec::new();
    let mut tables = engine.table_names();
    tables.sort();
    for table in tables {
        let meta = session.catalog.get_table(&table).cloned().ok_or_else(|| {
            ExecError::Storage(rusql_storage::StorageError::table_not_found(&table))
        })?;
        let display_name = meta.name.clone();
        let schema = if meta.schema.is_empty() {
            session.database.clone()
        } else {
            meta.schema.clone()
        };
        let table_indexes: Vec<_> = engine
            .index_metas()
            .into_iter()
            .filter(|idx| idx.table.eq_ignore_ascii_case(&table))
            .collect();
        let has_primary_idx = table_indexes.iter().any(|idx| idx.name == "PRIMARY");
        if !has_primary_idx {
            for col in &meta.columns {
                if col.primary_key {
                    rows.push(vec![
                        schema.clone(),
                        display_name.clone(),
                        "PRIMARY".into(),
                        "1".into(),
                        col.name.clone(),
                        "0".into(),
                        "BTREE".into(),
                        DISPLAY_EMPTY.into(),
                        DISPLAY_EMPTY.into(),
                    ]);
                }
            }
        }
        for idx in table_indexes {
            for (seq, col) in idx.columns.iter().enumerate() {
                rows.push(vec![
                    schema.clone(),
                    display_name.clone(),
                    idx.name.clone(),
                    (seq + 1).to_string(),
                    col.clone(),
                    if idx.name == "PRIMARY" {
                        "0".into()
                    } else {
                        "1".into()
                    },
                    "BTREE".into(),
                    DISPLAY_EMPTY.into(),
                    if idx.comment.is_empty() {
                        DISPLAY_EMPTY.into()
                    } else {
                        idx.comment.clone()
                    },
                ]);
            }
        }
    }
    rows.sort_by(|a, b| {
        (a[1].as_str(), a[2].as_str(), a[4].as_str(), a[3].as_str()).cmp(&(
            b[1].as_str(),
            b[2].as_str(),
            b[4].as_str(),
            b[3].as_str(),
        ))
    });
    Ok(QueryResult::Rows {
        columns: INFO_STATISTICS_COLUMNS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        rows,
    })
}

fn unique_constraint_map() -> &'static Mutex<HashMap<String, Vec<String>>> {
    static MAP: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lock_unique_map() -> MutexGuard<'static, HashMap<String, Vec<String>>> {
    unique_constraint_map()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Record UNIQUE constraint names declared on `CREATE TABLE` (storage key).
pub fn set_unique_constraints(storage_key: &str, names: Vec<String>) {
    lock_unique_map().insert(storage_key.to_string(), names);
}

/// Record one UNIQUE constraint from `CREATE UNIQUE INDEX`.
pub fn add_unique_constraint(storage_key: &str, name: &str) {
    let mut map = lock_unique_map();
    let entry = map.entry(storage_key.to_string()).or_default();
    if !entry.iter().any(|existing| existing == name) {
        entry.push(name.to_string());
    }
}

/// Drop UNIQUE names when the table is dropped.
pub fn clear_unique_constraints(storage_key: &str) {
    lock_unique_map().remove(storage_key);
}

/// Remove one UNIQUE name when an index is dropped.
pub fn remove_unique_constraint(storage_key: &str, name: &str) {
    let mut map = lock_unique_map();
    if let Some(entry) = map.get_mut(storage_key) {
        entry.retain(|existing| !existing.eq_ignore_ascii_case(name));
        if entry.is_empty() {
            map.remove(storage_key);
        }
    }
}

/// UNIQUE constraint / index names for insert-time checks.
pub fn unique_constraint_names(storage_key: &str) -> Vec<String> {
    unique_constraints_for(storage_key)
}

fn unique_constraints_for(storage_key: &str) -> Vec<String> {
    lock_unique_map()
        .get(storage_key)
        .cloned()
        .unwrap_or_default()
}

fn table_constraint_row(meta: &TableMeta, name: &str, constraint_type: &str) -> Row {
    vec![
        meta.schema.clone(),
        name.to_string(),
        meta.schema.clone(),
        meta.name.clone(),
        constraint_type.to_string(),
    ]
}

/// `SELECT * FROM information_schema.TABLE_CONSTRAINTS`
///
/// Catalog rows: PRIMARY KEY from `TableMeta` PK columns (MySQL name `PRIMARY`),
/// UNIQUE from `CREATE TABLE … UNIQUE` / `CREATE UNIQUE INDEX`, FOREIGN KEY from
/// `TableMeta.foreign_keys`. CHECK is not emitted (M147).
pub fn scan_information_schema_table_constraints(session: &Session) -> QueryResult {
    let mut metas: Vec<&TableMeta> = session.catalog.iter_tables().collect();
    metas.sort_by(|a, b| a.schema.cmp(&b.schema).then_with(|| a.name.cmp(&b.name)));
    let mut rows: Vec<Row> = Vec::new();
    for meta in metas {
        if meta.columns.iter().any(|c| c.primary_key) {
            rows.push(table_constraint_row(meta, "PRIMARY", "PRIMARY KEY"));
        }
        let key = table_storage_key(&meta.schema, &meta.name);
        let mut uniques = unique_constraints_for(&key);
        uniques.sort();
        for name in uniques {
            if name.eq_ignore_ascii_case("PRIMARY") {
                continue;
            }
            rows.push(table_constraint_row(meta, &name, "UNIQUE"));
        }
        for (i, fk) in meta.foreign_keys.iter().enumerate() {
            rows.push(table_constraint_row(
                meta,
                &fk.constraint_name(&meta.name, i),
                "FOREIGN KEY",
            ));
        }
    }
    QueryResult::Rows {
        columns: INFO_TABLE_CONSTRAINTS_COLUMNS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        rows,
    }
}

/// `SELECT * FROM information_schema.KEY_COLUMN_USAGE`
pub fn scan_information_schema_key_column_usage(session: &Session) -> QueryResult {
    let mut rows: Vec<Row> = Vec::new();
    for meta in session.catalog.iter_tables() {
        for (i, fk) in meta.foreign_keys.iter().enumerate() {
            for (col, ref_col) in fk.columns.iter().zip(&fk.referenced_columns) {
                rows.push(vec![
                    meta.schema.clone(),
                    meta.name.clone(),
                    col.clone(),
                    fk.constraint_name(&meta.name, i),
                    fk.referenced_schema.clone(),
                    fk.referenced_table.clone(),
                    ref_col.clone(),
                ]);
            }
        }
    }
    rows.sort_by(|a, b| {
        a[0].cmp(&b[0])
            .then(a[1].cmp(&b[1]))
            .then(a[3].cmp(&b[3]))
            .then(a[2].cmp(&b[2]))
    });
    QueryResult::Rows {
        columns: INFO_KEY_COLUMN_USAGE_COLUMNS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        rows,
    }
}

/// `SELECT * FROM information_schema.PARAMETERS`
///
/// Catalog rows: one per stored-program parameter on `ProcedureMeta` /
/// `FunctionMeta`. `CREATE PROCEDURE … (IN …)` persists `IN` lists (M132).
/// `CREATE FUNCTION` still has no parameter list. Does not invent parameters
/// or function return-value rows.
pub fn scan_information_schema_parameters(session: &Session) -> QueryResult {
    let mut rows: Vec<Row> = Vec::new();
    let mut procedures: Vec<_> = session.catalog.iter_procedures().collect();
    procedures.sort_by(|a, b| a.schema.cmp(&b.schema).then_with(|| a.name.cmp(&b.name)));
    for meta in procedures {
        for (ordinal, mode, name, data_type) in meta.parameters() {
            rows.push(parameter_info_row(
                &meta.schema,
                &meta.name,
                ordinal,
                mode,
                name,
                data_type,
                "PROCEDURE",
            ));
        }
    }
    let mut functions: Vec<_> = session.catalog.iter_functions().collect();
    functions.sort_by(|a, b| a.schema.cmp(&b.schema).then_with(|| a.name.cmp(&b.name)));
    for meta in functions {
        for (ordinal, mode, name, data_type) in meta.parameters() {
            rows.push(parameter_info_row(
                &meta.schema,
                &meta.name,
                ordinal,
                mode,
                name,
                data_type,
                "FUNCTION",
            ));
        }
    }
    QueryResult::Rows {
        columns: INFO_PARAMETERS_COLUMNS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        rows,
    }
}

fn parameter_info_row(
    schema: &str,
    specific_name: &str,
    ordinal: u32,
    mode: &str,
    name: &str,
    data_type: &str,
    routine_type: &str,
) -> Row {
    vec![
        schema.to_string(),
        specific_name.to_string(),
        ordinal.to_string(),
        mode.to_string(),
        name.to_string(),
        data_type.to_string(),
        routine_type.to_string(),
    ]
}

/// Stub `information_schema.ROUTINES` rows.
pub fn scan_information_schema_routines(session: &Session) -> QueryResult {
    let mut rows: Vec<Row> = session
        .catalog
        .iter_procedures()
        .map(|p| {
            vec![
                p.schema.clone(),
                p.name.clone(),
                "PROCEDURE".into(),
                "NULL".into(),
            ]
        })
        .collect();
    rows.extend(session.catalog.iter_functions().map(|f| {
        vec![
            f.schema.clone(),
            f.name.clone(),
            "FUNCTION".into(),
            f.return_type.clone(),
        ]
    }));
    QueryResult::Rows {
        columns: INFO_ROUTINES_COLUMNS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        rows,
    }
}

/// Catalog `information_schema.EVENTS` rows (M109).
///
/// `DEFINER` matches `SHOW EVENTS`: empty catalog definer is stub `root@%`.
/// `ON_COMPLETION` defaults to `NOT PRESERVE` when unset.
/// `LAST_EXECUTED` / `EVENT_COMMENT` are empty strings when unset (no invented timestamps).
pub fn scan_information_schema_events(session: &Session) -> QueryResult {
    let mut events: Vec<&EventMeta> = session.catalog.iter_events().collect();
    events.sort_by(|a, b| a.schema.cmp(&b.schema).then_with(|| a.name.cmp(&b.name)));
    QueryResult::Rows {
        columns: INFO_EVENTS_COLUMNS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        rows: events.into_iter().map(event_info_row).collect(),
    }
}

fn event_info_row(meta: &EventMeta) -> Row {
    vec![
        meta.schema.clone(),
        meta.name.clone(),
        meta.definer
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(EVENTS_STUB_DEFINER)
            .to_string(),
        meta.schedule_type.clone(),
        meta.execute_at.clone().unwrap_or_default(),
        meta.interval_value.clone().unwrap_or_default(),
        meta.interval_field.clone().unwrap_or_default(),
        meta.starts.clone().unwrap_or_default(),
        meta.ends.clone().unwrap_or_default(),
        meta.display_status().to_string(),
        meta.on_completion
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(EVENTS_DEFAULT_ON_COMPLETION)
            .to_string(),
        meta.last_executed.clone().unwrap_or_default(),
        meta.comment.clone().unwrap_or_default(),
    ]
}

/// Stub `information_schema.TRIGGERS` rows.
pub fn scan_information_schema_triggers(session: &Session) -> QueryResult {
    let rows: Vec<Row> = session
        .catalog
        .iter_triggers()
        .map(|t| {
            let event = match t.event {
                rusql_core::TriggerEvent::Insert => "INSERT",
                rusql_core::TriggerEvent::Update => "UPDATE",
                rusql_core::TriggerEvent::Delete => "DELETE",
            };
            let timing = match t.timing {
                rusql_core::TriggerTiming::Before => "BEFORE",
                rusql_core::TriggerTiming::After => "AFTER",
            };
            vec![
                t.schema.clone(),
                t.name.clone(),
                event.into(),
                t.table.clone(),
                timing.into(),
                t.body.join("; "),
            ]
        })
        .collect();
    QueryResult::Rows {
        columns: INFO_TRIGGERS_COLUMNS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        rows,
    }
}

/// Connector-probe columns of MySQL 8.0 `mysql.user` (M186).
///
/// Names and types match the 8.0 table for this subset. `authentication_string`
/// and the global privilege columns are not part of the subset.
pub const MYSQL_USER_COLUMNS: &[(&str, &str)] = &[
    ("Host", "char(255)"),
    ("User", "char(32)"),
    ("plugin", "char(64)"),
    ("ssl_type", "enum('','ANY','X509','SPECIFIED')"),
];

/// `mysql.user` storage key, any letter case (`mysql.user`, `MYSQL.USER`).
pub fn is_mysql_user_table(storage_key: &str) -> bool {
    storage_key.eq_ignore_ascii_case("mysql.user")
}

/// `mysql.time_zone` storage key. The default MySQL 8 install leaves this table empty.
pub fn is_mysql_time_zone_table(storage_key: &str) -> bool {
    storage_key.eq_ignore_ascii_case("mysql.time_zone")
}

pub fn scan_mysql_time_zone() -> QueryResult {
    QueryResult::Rows {
        columns: vec!["Time_zone_id".into(), "Use_leap_seconds".into()],
        rows: Vec::new(),
    }
}

pub fn mysql_user_column_name(name: &str) -> Option<&'static str> {
    MYSQL_USER_COLUMNS
        .iter()
        .find(|(column, _)| column.eq_ignore_ascii_case(name))
        .map(|(column, _)| *column)
}

/// Errno **1054** when a SELECT list or WHERE names a column this subset does not have.
pub fn ensure_mysql_user_fields(select: &sqlparser::ast::Select) -> Result<(), ExecError> {
    for item in &select.projection {
        match item {
            sqlparser::ast::SelectItem::UnnamedExpr(expr)
            | sqlparser::ast::SelectItem::ExprWithAlias { expr, .. } => {
                if let Some(name) = mysql_user_expr_column(expr) {
                    reject_unknown_mysql_user_column(&name)?;
                }
            }
            sqlparser::ast::SelectItem::Wildcard(_)
            | sqlparser::ast::SelectItem::QualifiedWildcard(_, _) => {}
        }
    }
    if let Some(selection) = &select.selection {
        let mut names = Vec::new();
        collect_mysql_user_expr_columns(selection, &mut names);
        for name in names {
            reject_unknown_mysql_user_column(&name)?;
        }
    }
    Ok(())
}

fn reject_unknown_mysql_user_column(name: &str) -> Result<(), ExecError> {
    if mysql_user_column_name(name).is_some() {
        return Ok(());
    }
    Err(ExecError::Mysql {
        code: 1054,
        message: rusql_i18n::messages::sql_unknown_column_field_list(name),
    })
}

fn mysql_user_expr_column(expr: &sqlparser::ast::Expr) -> Option<String> {
    match expr {
        sqlparser::ast::Expr::Identifier(id) => Some(id.value.clone()),
        sqlparser::ast::Expr::CompoundIdentifier(parts) => parts.last().map(|id| id.value.clone()),
        _ => None,
    }
}

fn collect_mysql_user_expr_columns(expr: &sqlparser::ast::Expr, names: &mut Vec<String>) {
    use sqlparser::ast::Expr;
    match expr {
        Expr::Identifier(_) | Expr::CompoundIdentifier(_) => {
            if let Some(name) = mysql_user_expr_column(expr) {
                names.push(name);
            }
        }
        Expr::BinaryOp { left, right, .. } => {
            collect_mysql_user_expr_columns(left, names);
            collect_mysql_user_expr_columns(right, names);
        }
        Expr::Nested(inner) => collect_mysql_user_expr_columns(inner, names),
        Expr::UnaryOp { expr, .. } => collect_mysql_user_expr_columns(expr, names),
        Expr::IsNull(inner) | Expr::IsNotNull(inner) => {
            collect_mysql_user_expr_columns(inner, names);
        }
        Expr::Like { expr, pattern, .. } => {
            collect_mysql_user_expr_columns(expr, names);
            collect_mysql_user_expr_columns(pattern, names);
        }
        Expr::Between {
            expr, low, high, ..
        } => {
            collect_mysql_user_expr_columns(expr, names);
            collect_mysql_user_expr_columns(low, names);
            collect_mysql_user_expr_columns(high, names);
        }
        Expr::InList { expr, list, .. } => {
            collect_mysql_user_expr_columns(expr, names);
            for item in list {
                collect_mysql_user_expr_columns(item, names);
            }
        }
        _ => {}
    }
}

/// Virtual `mysql.user` rows from login accounts. Not a dump of `mysql.user.json`.
pub fn scan_mysql_user(store: &rusql_core::PrivilegeStore) -> QueryResult {
    let columns: Vec<String> = MYSQL_USER_COLUMNS
        .iter()
        .map(|(name, _)| (*name).to_string())
        .collect();
    let rows = store
        .mysql_user_accounts()
        .into_iter()
        .map(|account| {
            vec![
                account.host,
                account.user,
                account.auth_plugin,
                if account.require_ssl {
                    "ANY".to_string()
                } else {
                    String::new()
                },
            ]
        })
        .collect();
    QueryResult::Rows { columns, rows }
}

/// `performance_schema` variable tables (M189). Same two columns as MySQL 8.0.
pub const PS_VARIABLE_COLUMNS: &[(&str, &str)] = &[
    ("VARIABLE_NAME", "varchar(64)"),
    ("VARIABLE_VALUE", "varchar(1024)"),
];

/// `performance_schema.accounts` counter columns. Instruments stay off, so the table is empty.
pub const PS_ACCOUNTS_COLUMNS: &[(&str, &str)] = &[
    ("USER", "char(32)"),
    ("HOST", "char(255)"),
    ("CURRENT_CONNECTIONS", "bigint unsigned"),
    ("TOTAL_CONNECTIONS", "bigint unsigned"),
];

/// Subset of `events_statements_summary_by_digest` (the `events_statements_digest` probe).
/// Not persisted and not incremented.
pub const PS_DIGEST_COLUMNS: &[(&str, &str)] = &[
    ("SCHEMA_NAME", "varchar(64)"),
    ("DIGEST", "varchar(64)"),
    ("DIGEST_TEXT", "longtext"),
    ("COUNT_STAR", "bigint unsigned"),
    ("SUM_ERRORS", "bigint unsigned"),
    ("SUM_WARNINGS", "bigint unsigned"),
    ("SUM_ROWS_AFFECTED", "bigint unsigned"),
    ("SUM_ROWS_SENT", "bigint unsigned"),
    ("SUM_ROWS_EXAMINED", "bigint unsigned"),
    ("FIRST_SEEN", "timestamp(6)"),
    ("LAST_SEEN", "timestamp(6)"),
];

/// Empty `performance_schema.threads` probe columns. Not a live thread list.
pub const PS_THREADS_COLUMNS: &[(&str, &str)] = &[
    ("THREAD_ID", "bigint unsigned"),
    ("NAME", "varchar(128)"),
    ("TYPE", "varchar(10)"),
    ("PROCESSLIST_ID", "bigint unsigned"),
    ("PROCESSLIST_USER", "varchar(32)"),
    ("PROCESSLIST_HOST", "varchar(255)"),
    ("PROCESSLIST_DB", "varchar(64)"),
    ("PROCESSLIST_COMMAND", "varchar(16)"),
    ("PROCESSLIST_INFO", "longtext"),
    ("INSTRUMENTED", "enum('YES','NO')"),
];

/// `performance_schema.replication_group_members` (M199 membership subset).
pub const PS_REPLICATION_GROUP_MEMBERS_COLUMNS: &[(&str, &str)] = &[
    ("MEMBER_ID", "char(36)"),
    ("MEMBER_HOST", "char(255)"),
    ("MEMBER_PORT", "int"),
    ("MEMBER_STATE", "char(64)"),
    ("MEMBER_ROLE", "char(64)"),
    ("MEMBER_VERSION", "char(64)"),
];

/// Implemented `performance_schema` table, any letter case. Other names are not this stub.
pub fn performance_schema_kind(storage_key: &str) -> Option<&'static str> {
    let (schema, table) = storage_key.split_once('.')?;
    if !schema.eq_ignore_ascii_case("performance_schema") {
        return None;
    }
    Some(match table.to_ascii_lowercase().as_str() {
        "session_variables" => "session_variables",
        "global_variables" => "global_variables",
        "accounts" => "accounts",
        "events_statements_summary_by_digest" => "events_statements_summary_by_digest",
        "threads" => "threads",
        "replication_group_members" => "replication_group_members",
        _ => return None,
    })
}

fn performance_schema_columns(kind: &str) -> &'static [(&'static str, &'static str)] {
    match kind {
        "session_variables" | "global_variables" => PS_VARIABLE_COLUMNS,
        "accounts" => PS_ACCOUNTS_COLUMNS,
        "events_statements_summary_by_digest" => PS_DIGEST_COLUMNS,
        "threads" => PS_THREADS_COLUMNS,
        "replication_group_members" => PS_REPLICATION_GROUP_MEMBERS_COLUMNS,
        _ => &[],
    }
}

/// Errno **1054** when a SELECT list or WHERE names a column this stub does not have.
pub fn ensure_performance_schema_fields(
    kind: &str,
    select: &sqlparser::ast::Select,
) -> Result<(), ExecError> {
    let columns = performance_schema_columns(kind);
    for item in &select.projection {
        match item {
            sqlparser::ast::SelectItem::UnnamedExpr(expr)
            | sqlparser::ast::SelectItem::ExprWithAlias { expr, .. } => {
                if let Some(name) = mysql_user_expr_column(expr) {
                    reject_unknown_performance_schema_column(columns, &name)?;
                }
            }
            sqlparser::ast::SelectItem::Wildcard(_)
            | sqlparser::ast::SelectItem::QualifiedWildcard(_, _) => {}
        }
    }
    if let Some(selection) = &select.selection {
        let mut names = Vec::new();
        collect_mysql_user_expr_columns(selection, &mut names);
        for name in names {
            reject_unknown_performance_schema_column(columns, &name)?;
        }
    }
    Ok(())
}

fn reject_unknown_performance_schema_column(
    columns: &[(&str, &str)],
    name: &str,
) -> Result<(), ExecError> {
    if columns
        .iter()
        .any(|(column, _)| column.eq_ignore_ascii_case(name))
    {
        return Ok(());
    }
    Err(ExecError::Mysql {
        code: 1054,
        message: rusql_i18n::messages::sql_unknown_column_field_list(name),
    })
}

fn empty_performance_schema(columns: &[(&str, &str)]) -> QueryResult {
    QueryResult::Rows {
        columns: columns
            .iter()
            .map(|(name, _)| (*name).to_string())
            .collect(),
        rows: Vec::new(),
    }
}

fn scan_performance_schema_variables(
    session: &Session,
    global: bool,
    gtid_executed: &str,
) -> QueryResult {
    let shown =
        crate::session_var::show_variables(None, &session.session_vars, global, gtid_executed);
    let QueryResult::Rows { rows, .. } = shown else {
        return empty_performance_schema(PS_VARIABLE_COLUMNS);
    };
    QueryResult::Rows {
        columns: PS_VARIABLE_COLUMNS
            .iter()
            .map(|(name, _)| (*name).to_string())
            .collect(),
        rows,
    }
}

fn scan_replication_group_members(
    members: &[rusql_storage::ReplicationGroupMember],
) -> QueryResult {
    let columns = PS_REPLICATION_GROUP_MEMBERS_COLUMNS
        .iter()
        .map(|(name, _)| (*name).to_string())
        .collect();
    let rows = members
        .iter()
        .map(|m| {
            vec![
                m.member_id.clone(),
                m.member_host.clone(),
                m.member_port.to_string(),
                m.member_state.clone(),
                m.member_role.clone(),
                m.member_version.clone(),
            ]
        })
        .collect();
    QueryResult::Rows { columns, rows }
}

/// Virtual `performance_schema` rows. Variable tables reuse the SHOW VARIABLES stub.
/// `accounts`, digest, and `threads` stay empty: statement instruments are off and nothing is written to the WAL.
/// `replication_group_members` is the M199 membership subset (three ONLINE rows when started).
pub fn scan_performance_schema(
    kind: &str,
    session: &Session,
    gtid_executed: &str,
    group_members: &[rusql_storage::ReplicationGroupMember],
) -> QueryResult {
    match kind {
        "session_variables" => scan_performance_schema_variables(session, false, gtid_executed),
        "global_variables" => scan_performance_schema_variables(session, true, gtid_executed),
        "accounts" => empty_performance_schema(PS_ACCOUNTS_COLUMNS),
        "events_statements_summary_by_digest" => empty_performance_schema(PS_DIGEST_COLUMNS),
        "threads" => empty_performance_schema(PS_THREADS_COLUMNS),
        "replication_group_members" => scan_replication_group_members(group_members),
        _ => empty_performance_schema(&[]),
    }
}

/// Documented `information_schema.INNODB_TRX` columns (M194).
///
/// Names and `SELECT *` order match this subset of MySQL 8.0. Empty cells are SQL NULL.
/// `TRX_ID` is the rusql listener-local id (the same decimal as `SHOW ENGINE INNODB STATUS`),
/// not an InnoDB transaction id.
pub const INNODB_TRX_COLUMNS: &[(&str, &str)] = &[
    ("TRX_ID", "varchar(18)"),
    ("TRX_STATE", "varchar(13)"),
    ("TRX_STARTED", "datetime"),
    ("TRX_REQUESTED_LOCK_ID", "varchar(105)"),
    ("TRX_WAIT_STARTED", "datetime"),
    ("TRX_MYSQL_THREAD_ID", "bigint unsigned"),
    ("TRX_QUERY", "varchar(1024)"),
    ("TRX_ROWS_LOCKED", "bigint unsigned"),
    ("TRX_ROWS_MODIFIED", "bigint unsigned"),
    ("TRX_ISOLATION_LEVEL", "varchar(16)"),
];

/// Documented `information_schema.INNODB_LOCKS` columns (M194).
///
/// MySQL 5.7 names. MySQL 8.0 removed this table; rusql keeps it so monitors are not errno 1146.
/// `LOCK_SPACE`, `LOCK_PAGE`, and `LOCK_REC` stay NULL. `LOCK_ID` is `rusql:{trx_id}:{ordinal}`
/// (0-based note order), which is not an InnoDB `trx:space:page:heap` id.
pub const INNODB_LOCKS_COLUMNS: &[(&str, &str)] = &[
    ("LOCK_ID", "varchar(81)"),
    ("LOCK_TRX_ID", "varchar(18)"),
    ("LOCK_MODE", "varchar(32)"),
    ("LOCK_TYPE", "varchar(32)"),
    ("LOCK_TABLE", "varchar(1024)"),
    ("LOCK_INDEX", "varchar(1024)"),
    ("LOCK_SPACE", "bigint unsigned"),
    ("LOCK_PAGE", "bigint unsigned"),
    ("LOCK_REC", "bigint unsigned"),
    ("LOCK_DATA", "varchar(8192)"),
];

/// Implemented `information_schema.INNODB_*` table, any letter case.
/// Other `INNODB_*` names, including `INNODB_SYS_*`, are not this stub.
pub fn innodb_info_schema_kind(storage_key: &str) -> Option<&'static str> {
    let (schema, table) = storage_key.split_once('.')?;
    if !schema.eq_ignore_ascii_case("information_schema") {
        return None;
    }
    Some(match table.to_ascii_lowercase().as_str() {
        "innodb_trx" => "innodb_trx",
        "innodb_locks" => "innodb_locks",
        _ => return None,
    })
}

fn innodb_info_schema_columns(kind: &str) -> &'static [(&'static str, &'static str)] {
    match kind {
        "innodb_trx" => INNODB_TRX_COLUMNS,
        "innodb_locks" => INNODB_LOCKS_COLUMNS,
        _ => &[],
    }
}

/// Errno **1054** when a SELECT list or WHERE names a column this stub does not have.
pub fn ensure_innodb_info_schema_fields(
    kind: &str,
    select: &sqlparser::ast::Select,
) -> Result<(), ExecError> {
    let columns = innodb_info_schema_columns(kind);
    for item in &select.projection {
        match item {
            sqlparser::ast::SelectItem::UnnamedExpr(expr)
            | sqlparser::ast::SelectItem::ExprWithAlias { expr, .. } => {
                if let Some(name) = mysql_user_expr_column(expr) {
                    reject_unknown_innodb_column(columns, &name)?;
                }
            }
            sqlparser::ast::SelectItem::Wildcard(_)
            | sqlparser::ast::SelectItem::QualifiedWildcard(_, _) => {}
        }
    }
    if let Some(selection) = &select.selection {
        let mut names = Vec::new();
        collect_mysql_user_expr_columns(selection, &mut names);
        for name in names {
            reject_unknown_innodb_column(columns, &name)?;
        }
    }
    Ok(())
}

fn reject_unknown_innodb_column(columns: &[(&str, &str)], name: &str) -> Result<(), ExecError> {
    if columns
        .iter()
        .any(|(column, _)| column.eq_ignore_ascii_case(name))
    {
        return Ok(());
    }
    Err(ExecError::Mysql {
        code: 1054,
        message: rusql_i18n::messages::sql_unknown_column_field_list(name),
    })
}

fn innodb_column_names(columns: &[(&str, &str)]) -> Vec<String> {
    columns
        .iter()
        .map(|(name, _)| (*name).to_string())
        .collect()
}

fn scan_innodb_trx() -> QueryResult {
    let rows = rusql_storage::open_txn_snapshot()
        .into_iter()
        .map(|txn| {
            let rows_locked = txn
                .locks
                .iter()
                .filter(|note| matches!(note, rusql_storage::TxnLockNote::Record { .. }))
                .count();
            vec![
                txn.trx_id.to_string(),
                "RUNNING".to_string(),
                String::new(),
                String::new(),
                String::new(),
                txn.connection_id.to_string(),
                String::new(),
                rows_locked.to_string(),
                "0".to_string(),
                String::new(),
            ]
        })
        .collect();
    QueryResult::Rows {
        columns: innodb_column_names(INNODB_TRX_COLUMNS),
        rows,
    }
}

fn innodb_gap_bound(bound: &str) -> &str {
    if bound.is_empty() {
        "-"
    } else {
        bound
    }
}

fn scan_innodb_locks() -> QueryResult {
    let mut rows = Vec::new();
    for txn in rusql_storage::open_txn_snapshot() {
        for (ordinal, note) in txn.locks.iter().enumerate() {
            let (mode, table, data) = match note {
                rusql_storage::TxnLockNote::Record { table, pk } => {
                    ("X", table.as_str(), pk.clone())
                }
                rusql_storage::TxnLockNote::Gap { table, low, high } => (
                    "X,GAP",
                    table.as_str(),
                    format!("{}/{}", innodb_gap_bound(low), innodb_gap_bound(high)),
                ),
            };
            rows.push(vec![
                format!("rusql:{}:{ordinal}", txn.trx_id),
                txn.trx_id.to_string(),
                mode.to_string(),
                "RECORD".to_string(),
                table.to_string(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                data,
            ]);
        }
    }
    QueryResult::Rows {
        columns: innodb_column_names(INNODB_LOCKS_COLUMNS),
        rows,
    }
}

/// Virtual `information_schema.INNODB_TRX` / `INNODB_LOCKS` rows from the open-transaction registry.
///
/// Explicit rusql transactions only. Autocommit work is not left in the list.
/// Lock ids use the `rusql:` prefix. Page and space numbers are not invented.
pub fn scan_innodb_info_schema(kind: &str) -> QueryResult {
    match kind {
        "innodb_trx" => scan_innodb_trx(),
        "innodb_locks" => scan_innodb_locks(),
        _ => QueryResult::Rows {
            columns: Vec::new(),
            rows: Vec::new(),
        },
    }
}

pub fn is_information_schema_table(name: &str) -> Option<&'static str> {
    let (schema, table) = name.split_once('.')?;
    if !schema.eq_ignore_ascii_case("information_schema") {
        return None;
    }
    Some(match table {
        t if t.eq_ignore_ascii_case("tables") => "tables",
        t if t.eq_ignore_ascii_case("columns") => "columns",
        t if t.eq_ignore_ascii_case("schemata") => "schemata",
        t if t.eq_ignore_ascii_case("statistics") => "statistics",
        t if t.eq_ignore_ascii_case("views") => "views",
        t if t.eq_ignore_ascii_case("key_column_usage") => "key_column_usage",
        t if t.eq_ignore_ascii_case("table_constraints") => "table_constraints",
        t if t.eq_ignore_ascii_case("routines") => "routines",
        t if t.eq_ignore_ascii_case("parameters") => "parameters",
        t if t.eq_ignore_ascii_case("triggers") => "triggers",
        t if t.eq_ignore_ascii_case("events") => "events",
        t if t.eq_ignore_ascii_case("processlist") => "processlist",
        t if t.eq_ignore_ascii_case("plugins") => "plugins",
        t if t.eq_ignore_ascii_case("engines") => "engines",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusql_core::ColumnDef;
    use rusql_storage::HeapEngine;

    fn pk_col(name: &str) -> ColumnDef {
        ColumnDef {
            name: name.into(),
            data_type: "INT".into(),
            nullable: false,
            primary_key: true,
            auto_increment: false,
            collation: None,
            virtual_generated: None,
            default: None,
            invisible: false,
            comment: None,
        }
    }

    #[test]
    fn describe_primary_key_metadata() {
        let meta = TableMeta {
            name: "pk_t".into(),
            schema: "rusql".into(),
            columns: vec![
                pk_col("id"),
                ColumnDef {
                    name: "label".into(),
                    data_type: "VARCHAR(16)".into(),
                    nullable: false,
                    primary_key: false,
                    auto_increment: false,
                    collation: None,
                    virtual_generated: None,
                    default: None,
                    invisible: false,
                    comment: None,
                },
            ],
            auto_increment_next: None,
            ..Default::default()
        };
        match describe_table(&meta) {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows[0][2], "NO");
                assert_eq!(rows[0][3], "PRI");
                assert_eq!(rows[1][2], "NO");
                assert_eq!(rows[1][3], rusql_core::DISPLAY_EMPTY);
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn show_create_shape() {
        let meta = TableMeta {
            name: "t".into(),
            schema: "rusql".into(),
            columns: vec![
                ColumnDef::new("id", "int"),
                ColumnDef::new("name", "varchar(32)"),
            ],
            auto_increment_next: None,
            ..Default::default()
        };
        match show_create_table(&meta) {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(
                    columns,
                    vec!["Table".to_string(), "Create Table".to_string()]
                );
                assert_eq!(rows[0][0], "t");
                assert!(rows[0][1].contains("CREATE TABLE `t`"));
                assert!(rows[0][1].contains("`id` int"));
                assert!(rows[0][1].contains("`name` varchar(32)"));
                assert!(rows[0][1].contains("ENGINE=InnoDB"));
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn show_create_view_shape() {
        let meta = ViewMeta {
            name: "v_ids".into(),
            sql: "SELECT id FROM vt".into(),
        };
        match show_create_view(&meta) {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(
                    columns,
                    vec![
                        "View".to_string(),
                        "Create View".to_string(),
                        "character_set_client".to_string(),
                        "collation_connection".to_string(),
                    ]
                );
                assert_eq!(rows[0][0], "v_ids");
                assert!(rows[0][1].contains("CREATE VIEW `v_ids` AS"));
                assert!(rows[0][1].contains("SELECT id FROM vt"));
                assert_eq!(rows[0][2], DEFAULT_CHARSET);
                assert_eq!(rows[0][3], DEFAULT_COLLATION);
            }
            other => panic!("expected rows, got {other:?}"),
        }
    }

    #[test]
    fn describe_shape() {
        let meta = TableMeta {
            name: "t".into(),
            schema: "rusql".into(),
            columns: vec![ColumnDef::new("id", "INT")],
            auto_increment_next: None,
            ..Default::default()
        };
        match describe_table(&meta) {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "Field");
                assert_eq!(rows[0][0], "id");
                assert_eq!(rows[0][1], "int");
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn show_index_lists_primary_and_secondary() {
        let mut eng = HeapEngine::new();
        eng.create_table(TableMeta {
            name: "idx_t".into(),
            schema: "rusql".into(),
            columns: vec![pk_col("id"), ColumnDef::new("name", "VARCHAR(32)")],
            auto_increment_next: None,
            ..Default::default()
        })
        .unwrap();
        eng.create_index(rusql_core::IndexMeta::single_column(
            "idx_name", "idx_t", "name",
        ))
        .unwrap();

        let mut session = rusql_core::Session::new(1, "root");
        session.catalog.create_table(TableMeta {
            name: "idx_t".into(),
            schema: "rusql".into(),
            columns: vec![pk_col("id"), ColumnDef::new("name", "VARCHAR(32)")],
            auto_increment_next: None,
            ..Default::default()
        });
        match show_index_for_table(&eng, &session, "idx_t").unwrap() {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[2], "Key_name");
                assert_eq!(columns[3], "Seq_in_index");
                assert_eq!(columns[4], "Column_name");
                assert!(rows.iter().any(|r| r[2] == "PRIMARY" && r[4] == "id"));
                assert!(rows.iter().any(|r| r[2] == "idx_name" && r[4] == "name"));
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn info_schema_schemata_and_statistics() {
        let mut eng = HeapEngine::new();
        eng.create_table(TableMeta {
            name: "idx_t".into(),
            schema: "rusql".into(),
            columns: vec![pk_col("id"), ColumnDef::new("name", "VARCHAR(32)")],
            auto_increment_next: None,
            ..Default::default()
        })
        .unwrap();
        eng.create_index(rusql_core::IndexMeta::single_column(
            "idx_name", "idx_t", "name",
        ))
        .unwrap();

        match scan_information_schema_schemata(&eng) {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "CATALOG_NAME");
                assert!(rows.iter().all(|r| r[0] == "def"));
                let schema_idx = columns
                    .iter()
                    .position(|c| c == "SCHEMA_NAME")
                    .expect("SCHEMA_NAME");
                let names: Vec<&str> = rows.iter().map(|r| r[schema_idx].as_str()).collect();
                assert_eq!(names, vec!["mysql", "performance_schema", "rusql", "sys"]);
            }
            _ => panic!("expected rows"),
        }

        let mut session = rusql_core::Session::new(1, "root");
        session.catalog.create_table(TableMeta {
            name: "idx_t".into(),
            schema: "rusql".into(),
            columns: vec![pk_col("id"), ColumnDef::new("name", "VARCHAR(32)")],
            auto_increment_next: None,
            ..Default::default()
        });
        match scan_information_schema_statistics(&eng, &session).unwrap() {
            QueryResult::Rows { rows, .. } => {
                assert!(rows.iter().any(|r| r[2] == "PRIMARY" && r[4] == "id"));
                assert!(rows.iter().any(|r| r[2] == "idx_name" && r[4] == "name"));
            }
            _ => panic!("expected rows"),
        }
    }

    #[test]
    fn info_schema_tables() {
        let mut eng = HeapEngine::new();
        eng.create_table(TableMeta {
            name: "a".into(),
            schema: "rusql".into(),
            columns: vec![ColumnDef::new("x", "INT")],
            auto_increment_next: None,
            ..Default::default()
        })
        .unwrap();
        let session = rusql_core::Session::new(1, "root");
        match scan_information_schema_tables(&eng, &session, DEFAULT_SCHEMA) {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "TABLE_CATALOG");
                assert_eq!(
                    rows,
                    vec![vec![
                        "def".to_string(),
                        "rusql".to_string(),
                        "a".to_string(),
                        "BASE TABLE".to_string(),
                        rusql_core::DISPLAY_EMPTY.to_string(),
                    ]]
                );
            }
            _ => panic!("expected rows"),
        }
    }

    fn sample_event(name: &str, comment: Option<&str>) -> EventMeta {
        EventMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: name.into(),
            schedule_type: "RECURRING".into(),
            execute_at: None,
            interval_value: Some("1".into()),
            interval_field: Some("HOUR".into()),
            status: "ENABLED".into(),
            body: "SELECT 1".into(),
            last_executed: None,
            starts: None,
            ends: None,
            definer: None,
            on_completion: None,
            comment: comment.map(str::to_string),
            disable_on_slave: false,
        }
    }

    #[test]
    fn information_schema_events_empty_and_catalog() {
        assert_eq!(
            is_information_schema_table("information_schema.EVENTS"),
            Some("events")
        );
        assert_eq!(
            is_information_schema_table("information_schema.events"),
            Some("events")
        );

        let session = rusql_core::Session::new(1, "root");
        match scan_information_schema_events(&session) {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(
                    columns,
                    INFO_EVENTS_COLUMNS
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect::<Vec<_>>()
                );
                assert!(rows.is_empty());
            }
            other => panic!("empty EVENTS must return rows, got {other:?}"),
        }

        let mut session = rusql_core::Session::new(1, "root");
        session.catalog.create_event(sample_event("e", Some("hi")));
        match scan_information_schema_events(&session) {
            QueryResult::Rows { columns, rows } => {
                let name_i = columns.iter().position(|c| c == "EVENT_NAME").unwrap();
                let comment_i = columns.iter().position(|c| c == "EVENT_COMMENT").unwrap();
                let last_i = columns.iter().position(|c| c == "LAST_EXECUTED").unwrap();
                let definer_i = columns.iter().position(|c| c == "DEFINER").unwrap();
                let on_comp_i = columns.iter().position(|c| c == "ON_COMPLETION").unwrap();
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0][name_i], "e");
                assert_eq!(rows[0][comment_i], "hi");
                assert_eq!(rows[0][last_i], "");
                assert_eq!(rows[0][definer_i], EVENTS_STUB_DEFINER);
                assert_eq!(rows[0][on_comp_i], EVENTS_DEFAULT_ON_COMPLETION);
            }
            other => panic!("expected EVENTS catalog row, got {other:?}"),
        }
    }

    #[test]
    fn table_constraints_pk_unique_fk_and_no_check() {
        assert_eq!(
            is_information_schema_table("information_schema.TABLE_CONSTRAINTS"),
            Some("table_constraints")
        );
        assert_eq!(
            is_information_schema_table("information_schema.table_constraints"),
            Some("table_constraints")
        );
        assert_eq!(
            is_information_schema_table("information_schema.NO_SUCH"),
            None
        );

        let mut session = rusql_core::Session::new(1, "root");
        session.catalog.create_table(TableMeta {
            name: "tc_pk".into(),
            schema: "rusql".into(),
            columns: vec![pk_col("id"), ColumnDef::new("label", "VARCHAR(8)")],
            auto_increment_next: None,
            ..Default::default()
        });
        set_unique_constraints("tc_pk", vec!["label".into()]);
        session.catalog.create_table(TableMeta {
            name: "tc_child".into(),
            schema: "rusql".into(),
            columns: vec![pk_col("id"), ColumnDef::new("parent_id", "INT")],
            auto_increment_next: None,
            foreign_keys: vec![rusql_core::ForeignKeyMeta {
                name: Some("fk_tc_child".into()),
                columns: vec!["parent_id".into()],
                referenced_schema: "rusql".into(),
                referenced_table: "tc_pk".into(),
                referenced_columns: vec!["id".into()],
                on_delete: "RESTRICT".into(),
                on_update: "RESTRICT".into(),
            }],
            ..Default::default()
        });

        match scan_information_schema_table_constraints(&session) {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(
                    columns,
                    INFO_TABLE_CONSTRAINTS_COLUMNS
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect::<Vec<_>>()
                );
                let name_i = columns.iter().position(|c| c == "CONSTRAINT_NAME").unwrap();
                let table_i = columns.iter().position(|c| c == "TABLE_NAME").unwrap();
                let type_i = columns.iter().position(|c| c == "CONSTRAINT_TYPE").unwrap();
                assert!(rows.iter().any(|r| {
                    r[table_i] == "tc_pk" && r[name_i] == "PRIMARY" && r[type_i] == "PRIMARY KEY"
                }));
                assert!(rows.iter().any(|r| {
                    r[table_i] == "tc_pk" && r[name_i] == "label" && r[type_i] == "UNIQUE"
                }));
                assert!(rows.iter().any(|r| {
                    r[table_i] == "tc_child"
                        && r[name_i] == "fk_tc_child"
                        && r[type_i] == "FOREIGN KEY"
                }));
                assert!(rows.iter().all(|r| r[type_i] != "CHECK"));
            }
            other => panic!("expected TABLE_CONSTRAINTS rows, got {other:?}"),
        }

        match scan_information_schema_key_column_usage(&session) {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[3], "CONSTRAINT_NAME");
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0][1], "tc_child");
                assert_eq!(rows[0][3], "fk_tc_child");
            }
            other => panic!("KEY_COLUMN_USAGE must stay FK-only, got {other:?}"),
        }

        clear_unique_constraints("tc_pk");
    }

    #[test]
    fn information_schema_processlist_live_rows_not_empty_stub() {
        assert_eq!(
            is_information_schema_table("information_schema.PROCESSLIST"),
            Some("processlist")
        );
        assert_eq!(
            is_information_schema_table("information_schema.processlist"),
            Some("processlist")
        );
        assert_eq!(
            PROCESSLIST_COLUMNS,
            ["Id", "User", "Host", "db", "Command", "Time", "State", "Info"]
        );

        let session = rusql_core::Session::new(42, "root");
        match scan_information_schema_processlist(&session) {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(
                    columns,
                    INFO_PROCESSLIST_COLUMNS
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect::<Vec<_>>()
                );
                assert_eq!(columns[0], "ID");
                assert!(
                    rows.iter().any(|r| r[0] == "42"),
                    "must include current CONNECTION_ID, got {rows:?}"
                );
            }
            other => panic!("expected PROCESSLIST rows, got {other:?}"),
        }

        let mut session = rusql_core::Session::new(7, "app");
        let registry = std::sync::Arc::new(rusql_core::ConnectionRegistry::new());
        registry.register(7, "app", "127.0.0.1:1", "rusql");
        registry.register(8, "root", "127.0.0.1:2", "app_db");
        session.process_list = Some(registry);
        match scan_information_schema_processlist(&session) {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(columns[0], "ID");
                assert!(rows.iter().any(|r| r[0] == "7" && r[1] == "app"));
                assert!(rows.iter().any(|r| r[0] == "8" && r[3] == "app_db"));
            }
            other => panic!("expected registry PROCESSLIST rows, got {other:?}"),
        }

        match show_processlist(&session) {
            Ok(QueryResult::Rows { columns, rows }) => {
                assert_eq!(
                    columns,
                    PROCESSLIST_COLUMNS
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect::<Vec<_>>()
                );
                assert_eq!(columns[0], "Id");
                assert!(rows.iter().any(|r| r[0] == "7"));
                assert!(rows.iter().any(|r| r[0] == "8"));
            }
            other => panic!("SHOW PROCESSLIST columns must stay M53, got {other:?}"),
        }
    }

    #[test]
    fn information_schema_parameters_catalog_empty_until_m132() {
        use rusql_core::{FunctionMeta, ProcedureMeta};

        assert_eq!(
            is_information_schema_table("information_schema.PARAMETERS"),
            Some("parameters")
        );
        assert_eq!(
            is_information_schema_table("information_schema.parameters"),
            Some("parameters")
        );
        assert_eq!(
            is_information_schema_table("information_schema.NO_SUCH"),
            None
        );

        let session = rusql_core::Session::new(1, "root");
        match scan_information_schema_parameters(&session) {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(
                    columns,
                    INFO_PARAMETERS_COLUMNS
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect::<Vec<_>>()
                );
                assert_eq!(columns[1], "SPECIFIC_NAME");
                assert_eq!(columns[3], "PARAMETER_MODE");
                assert_eq!(columns[4], "PARAMETER_NAME");
                assert_eq!(columns[5], "DATA_TYPE");
                assert!(
                    rows.is_empty(),
                    "empty catalog must not invent parameters, got {rows:?}"
                );
            }
            other => panic!("empty PARAMETERS must return rows, got {other:?}"),
        }

        let mut session = rusql_core::Session::new(1, "root");
        session.catalog.create_procedure(ProcedureMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "p".into(),
            body: vec!["SELECT 1".into()],
            parameters: Vec::new(),
        });
        session.catalog.create_function(FunctionMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "f".into(),
            return_type: "INT".into(),
            return_expr: "1".into(),
            body: Vec::new(),
            deterministic: false,
        });
        match scan_information_schema_parameters(&session) {
            QueryResult::Rows { rows, .. } => {
                assert!(
                    rows.is_empty(),
                    "CREATE PROCEDURE/FUNCTION must not invent IN params, got {rows:?}"
                );
            }
            other => panic!("expected empty PARAMETERS catalog rows, got {other:?}"),
        }

        let injected = parameter_info_row("rusql", "p", 1, "IN", "x", "INT", "PROCEDURE");
        assert_eq!(
            injected,
            vec![
                "rusql".to_string(),
                "p".to_string(),
                "1".to_string(),
                "IN".to_string(),
                "x".to_string(),
                "INT".to_string(),
                "PROCEDURE".to_string(),
            ]
        );

        session.catalog.create_procedure(rusql_core::ProcedureMeta {
            schema: DEFAULT_SCHEMA.into(),
            name: "gap_p".into(),
            body: vec!["SELECT x".into()],
            parameters: vec![rusql_core::ParameterMeta {
                name: "x".into(),
                mode: "IN".into(),
                data_type: "INT".into(),
                ordinal_position: 1,
            }],
        });
        match scan_information_schema_parameters(&session) {
            QueryResult::Rows { rows, .. } => {
                let found = rows.iter().find(|r| r[1] == "gap_p");
                assert_eq!(
                    found,
                    Some(&vec![
                        DEFAULT_SCHEMA.to_string(),
                        "gap_p".to_string(),
                        "1".to_string(),
                        "IN".to_string(),
                        "x".to_string(),
                        "INT".to_string(),
                        "PROCEDURE".to_string(),
                    ])
                );
            }
            other => panic!("expected IN parameter catalog row, got {other:?}"),
        }
    }

    #[test]
    fn information_schema_columns_extras() {
        use rusql_core::{ColumnDefault, VirtualGeneratedColumn};

        let mut eng = HeapEngine::new();
        let mut session = rusql_core::Session::new(1, "root");
        session.catalog.create_table(TableMeta {
            name: "is_cols".into(),
            schema: DEFAULT_SCHEMA.into(),
            columns: vec![
                ColumnDef {
                    name: "id".into(),
                    data_type: "INT".into(),
                    nullable: false,
                    primary_key: true,
                    auto_increment: true,
                    collation: None,
                    virtual_generated: None,
                    default: None,
                    invisible: false,
                    comment: None,
                },
                ColumnDef {
                    name: "tag".into(),
                    data_type: "VARCHAR(8)".into(),
                    nullable: true,
                    primary_key: false,
                    auto_increment: false,
                    collation: None,
                    virtual_generated: None,
                    default: Some(ColumnDefault {
                        expression_sql: "'x'".into(),
                        parenthesized: false,
                    }),
                    invisible: false,
                    comment: None,
                },
                ColumnDef {
                    name: "note".into(),
                    data_type: "VARCHAR(8)".into(),
                    nullable: true,
                    primary_key: false,
                    auto_increment: false,
                    collation: None,
                    virtual_generated: None,
                    default: None,
                    invisible: false,
                    comment: None,
                },
            ],
            auto_increment_next: Some(1),
            ..Default::default()
        });
        eng.create_table(session.catalog.get_table("is_cols").unwrap().clone())
            .unwrap();
        eng.create_index(rusql_core::IndexMeta::single_column(
            "idx_note", "is_cols", "note",
        ))
        .unwrap();

        match scan_information_schema_columns(&eng, &session, Some("is_cols")).unwrap() {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(
                    columns,
                    INFO_COLUMNS_COLUMNS
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect::<Vec<_>>()
                );
                let key_i = columns.iter().position(|c| c == "COLUMN_KEY").unwrap();
                let extra_i = columns.iter().position(|c| c == "EXTRA").unwrap();
                let default_i = columns.iter().position(|c| c == "COLUMN_DEFAULT").unwrap();
                let name_i = columns.iter().position(|c| c == "COLUMN_NAME").unwrap();

                let id = rows.iter().find(|r| r[name_i] == "id").unwrap();
                assert_eq!(id[key_i], "PRI");
                assert!(id[extra_i].contains("auto_increment"));
                assert!(id[default_i].is_empty());

                let tag = rows.iter().find(|r| r[name_i] == "tag").unwrap();
                assert_eq!(tag[key_i], "");
                assert_eq!(tag[extra_i], "");
                assert_eq!(tag[default_i], "x");

                let note = rows.iter().find(|r| r[name_i] == "note").unwrap();
                assert_eq!(note[key_i], "MUL");
                assert_eq!(note[extra_i], "");
            }
            other => panic!("expected COLUMNS rows, got {other:?}"),
        }

        let gen_meta = TableMeta {
            name: "is_gen".into(),
            schema: DEFAULT_SCHEMA.into(),
            columns: vec![ColumnDef {
                name: "n".into(),
                data_type: "INT".into(),
                nullable: true,
                primary_key: false,
                auto_increment: false,
                collation: None,
                virtual_generated: Some(VirtualGeneratedColumn {
                    expression_sql: "1 + 1".into(),
                }),
                default: None,
                invisible: false,
                comment: None,
            }],
            auto_increment_next: None,
            ..Default::default()
        };
        session.catalog.create_table(gen_meta.clone());
        eng.create_table(gen_meta).unwrap();
        match scan_information_schema_columns(&eng, &session, Some("is_gen")).unwrap() {
            QueryResult::Rows { columns, rows } => {
                let extra_i = columns.iter().position(|c| c == "EXTRA").unwrap();
                assert_eq!(rows[0][extra_i], "VIRTUAL GENERATED");
            }
            other => panic!("expected generated EXTRA, got {other:?}"),
        }
    }

    #[test]
    fn mysql_user_table_returns_catalog_columns_without_password() {
        use std::collections::BTreeSet;

        use rusql_core::{
            Account, GrantTarget, PasswordOptions, Privilege, PrivilegeStore, Session,
            AUTH_PLUGIN_CACHING_SHA2, AUTH_PLUGIN_NATIVE,
        };
        use rusql_planner::plan;
        use rusql_sql::parse;

        use crate::{check_statement_privilege, heap_executor, ExecError, QueryResult};

        const SECRET: &str = "sentinel-password-not-for-select";

        fn rows_of(result: &QueryResult) -> (Vec<String>, Vec<Vec<String>>) {
            match result {
                QueryResult::Rows { columns, rows } => (columns.clone(), rows.clone()),
                other => panic!("expected rows, got {other:?}"),
            }
        }

        fn mysql_code(err: ExecError) -> u16 {
            match err {
                ExecError::Mysql { code, .. } => code,
                other => panic!("expected mysql error, got {other:?}"),
            }
        }

        let mut store = PrivilegeStore::new();
        let options = PasswordOptions {
            require_ssl: Some(true),
            ..PasswordOptions::default()
        };
        store
            .create_user_with_options(
                &Account::new("m186ssl", "%"),
                SECRET,
                AUTH_PLUGIN_CACHING_SHA2,
                false,
                &options,
                1,
            )
            .unwrap();
        store
            .create_user(
                &Account::new("m186", "localhost"),
                SECRET,
                AUTH_PLUGIN_NATIVE,
                false,
            )
            .unwrap();
        store
            .create_roles(&[Account::new("auditor", "%")], false)
            .unwrap();

        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let plans = plan(
            &session,
            parse("SELECT Host, User, plugin FROM mysql.user").unwrap(),
        );
        let result = exec
            .execute(&mut session, &plans, Some(&store))
            .unwrap()
            .remove(0);
        let (columns, rows) = rows_of(&result);
        assert_eq!(
            columns,
            vec!["Host".to_string(), "User".to_string(), "plugin".to_string()]
        );
        assert_eq!(
            rows,
            vec![
                vec![
                    "%".to_string(),
                    "m186ssl".to_string(),
                    AUTH_PLUGIN_CACHING_SHA2.to_string(),
                ],
                vec![
                    "localhost".to_string(),
                    "m186".to_string(),
                    AUTH_PLUGIN_NATIVE.to_string(),
                ],
            ]
        );
        assert!(
            rows.iter().all(|row| row.iter().all(|cell| cell != SECRET)),
            "password must not appear in mysql.user, got {rows:?}"
        );

        let plans = plan(&session, parse("SELECT * FROM mysql.USER").unwrap());
        let result = exec
            .execute(&mut session, &plans, Some(&store))
            .unwrap()
            .remove(0);
        let (columns, rows) = rows_of(&result);
        assert_eq!(
            columns,
            MYSQL_USER_COLUMNS
                .iter()
                .map(|(name, _)| (*name).to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            MYSQL_USER_COLUMNS
                .iter()
                .map(|(_, ty)| *ty)
                .collect::<Vec<_>>(),
            vec![
                "char(255)",
                "char(32)",
                "char(64)",
                "enum('','ANY','X509','SPECIFIED')",
            ]
        );
        let ssl_i = columns.iter().position(|c| c == "ssl_type").unwrap();
        assert_eq!(rows[0][ssl_i], "ANY");
        assert_eq!(rows[1][ssl_i], "");
        assert!(rows
            .iter()
            .all(|row| !row.iter().any(|cell| cell == "auditor")));
        assert!(rows.iter().all(|row| row.iter().all(|cell| cell != SECRET)));

        let plans = plan(
            &session,
            parse("SELECT plugin, ssl_type FROM mysql.user WHERE User = 'm186ssl'").unwrap(),
        );
        let result = exec
            .execute(&mut session, &plans, Some(&store))
            .unwrap()
            .remove(0);
        let (_, rows) = rows_of(&result);
        assert_eq!(
            rows,
            vec![vec![
                AUTH_PLUGIN_CACHING_SHA2.to_string(),
                "ANY".to_string()
            ]]
        );

        let empty = PrivilegeStore::new();
        let plans = plan(&session, parse("SELECT Host FROM mysql.user").unwrap());
        let result = exec
            .execute(&mut session, &plans, Some(&empty))
            .unwrap()
            .remove(0);
        let (columns, rows) = rows_of(&result);
        assert_eq!(columns, vec!["Host".to_string()]);
        assert!(rows.is_empty(), "empty catalog is zero rows, not 1146");

        let plans = plan(&session, parse("SELECT Host FROM mysql.db").unwrap());
        let err = exec
            .execute(&mut session, &plans, Some(&store))
            .unwrap_err();
        assert!(
            matches!(err, ExecError::Storage(_)),
            "unknown mysql table must be Storage/1146, got {err:?}"
        );

        let plans = plan(
            &session,
            parse("SELECT authentication_string FROM mysql.user").unwrap(),
        );
        let err = exec
            .execute(&mut session, &plans, Some(&store))
            .unwrap_err();
        assert_eq!(mysql_code(err), 1054);

        let mut app = Session::new(2, "app");
        store
            .create_user(
                &Account::new("app", "%"),
                SECRET,
                AUTH_PLUGIN_CACHING_SHA2,
                false,
            )
            .unwrap();
        let select = parse("SELECT Host, User, plugin FROM mysql.user")
            .unwrap()
            .remove(0);
        assert_eq!(
            mysql_code(check_statement_privilege(&store, &mut app, &select).unwrap_err()),
            1142
        );
        store.grant(
            &Account::new("app", "%"),
            GrantTarget {
                schema: "mysql".into(),
                table: Some("user".into()),
            },
            BTreeSet::from([Privilege::Select]),
        );
        check_statement_privilege(&store, &mut app, &select).unwrap();
        let plans = plan(
            &app,
            parse("SELECT User FROM mysql.user WHERE User = 'app'").unwrap(),
        );
        let result = exec
            .execute(&mut app, &plans, Some(&store))
            .unwrap()
            .remove(0);
        let (_, rows) = rows_of(&result);
        assert_eq!(rows, vec![vec!["app".to_string()]]);
        assert!(rows.iter().all(|row| row.iter().all(|cell| cell != SECRET)));
    }

    #[test]
    fn performance_schema_stub_tables() {
        use std::collections::BTreeSet;

        use rusql_core::{Account, GrantTarget, Privilege, PrivilegeStore};
        use rusql_planner::plan;
        use rusql_sql::parse;

        use crate::{check_statement_privilege, heap_executor, ExecError, QueryResult};

        fn rows_of(result: &QueryResult) -> (Vec<String>, Vec<Vec<String>>) {
            match result {
                QueryResult::Rows { columns, rows } => (columns.clone(), rows.clone()),
                other => panic!("expected rows, got {other:?}"),
            }
        }

        fn mysql_code(err: ExecError) -> u16 {
            match err {
                ExecError::Mysql { code, .. } => code,
                other => panic!("expected mysql error, got {other:?}"),
            }
        }

        fn cell(rows: &[Vec<String>], columns: &[String], name: &str, value_col: &str) -> String {
            let name_i = columns.iter().position(|c| c == name).unwrap();
            let value_i = columns.iter().position(|c| c == value_col).unwrap();
            rows.iter().find(|row| row[name_i] == "autocommit").unwrap()[value_i].clone()
        }

        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();

        let plans = plan(
            &session,
            parse("SELECT * FROM performance_schema.session_variables").unwrap(),
        );
        let result = exec.execute(&mut session, &plans, None).unwrap().remove(0);
        let (columns, rows) = rows_of(&result);
        assert_eq!(
            columns,
            vec!["VARIABLE_NAME".to_string(), "VARIABLE_VALUE".to_string()]
        );
        assert!(!rows.is_empty(), "session_variables must not be errno 1146");
        assert_eq!(
            cell(&rows, &columns, "VARIABLE_NAME", "VARIABLE_VALUE"),
            "1"
        );

        let plans = plan(
            &session,
            parse("SELECT * FROM PERFORMANCE_SCHEMA.SESSION_VARIABLES").unwrap(),
        );
        let result = exec.execute(&mut session, &plans, None).unwrap().remove(0);
        let (columns, _) = rows_of(&result);
        assert_eq!(columns[0], "VARIABLE_NAME");

        let plans = plan(&session, parse("SET @@autocommit = 0").unwrap());
        exec.execute(&mut session, &plans, None).unwrap();
        let plans = plan(
            &session,
            parse("SELECT VARIABLE_NAME, VARIABLE_VALUE FROM performance_schema.session_variables WHERE VARIABLE_NAME = 'autocommit'").unwrap(),
        );
        let result = exec.execute(&mut session, &plans, None).unwrap().remove(0);
        let (_, rows) = rows_of(&result);
        assert_eq!(rows, vec![vec!["autocommit".to_string(), "0".to_string()]]);
        let plans = plan(
            &session,
            parse("SELECT VARIABLE_VALUE FROM performance_schema.global_variables WHERE VARIABLE_NAME = 'autocommit'").unwrap(),
        );
        let result = exec.execute(&mut session, &plans, None).unwrap().remove(0);
        let (_, rows) = rows_of(&result);
        assert_eq!(rows, vec![vec!["1".to_string()]]);

        for sql in [
            "SELECT * FROM performance_schema.accounts",
            "SELECT * FROM performance_schema.events_statements_summary_by_digest",
            "SELECT * FROM performance_schema.threads",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            let result = exec.execute(&mut session, &plans, None).unwrap().remove(0);
            let (columns, rows) = rows_of(&result);
            assert!(
                rows.is_empty(),
                "{sql} must be zero rows, not errno 1146, columns={columns:?}"
            );
        }

        let plans = plan(
            &session,
            parse("SELECT USER, HOST, CURRENT_CONNECTIONS, TOTAL_CONNECTIONS FROM performance_schema.accounts").unwrap(),
        );
        let result = exec.execute(&mut session, &plans, None).unwrap().remove(0);
        let (columns, rows) = rows_of(&result);
        assert_eq!(
            columns,
            vec![
                "USER".to_string(),
                "HOST".to_string(),
                "CURRENT_CONNECTIONS".to_string(),
                "TOTAL_CONNECTIONS".to_string(),
            ]
        );
        assert!(rows.is_empty());

        let plans = plan(
            &session,
            parse("SELECT SCHEMA_NAME, DIGEST, COUNT_STAR FROM performance_schema.events_statements_summary_by_digest").unwrap(),
        );
        let result = exec.execute(&mut session, &plans, None).unwrap().remove(0);
        let (columns, rows) = rows_of(&result);
        assert_eq!(
            columns,
            vec![
                "SCHEMA_NAME".to_string(),
                "DIGEST".to_string(),
                "COUNT_STAR".to_string(),
            ]
        );
        assert!(rows.is_empty());

        let plans = plan(
            &session,
            parse("SELECT THREAD_ID, PROCESSLIST_ID FROM performance_schema.threads").unwrap(),
        );
        let result = exec.execute(&mut session, &plans, None).unwrap().remove(0);
        let (columns, rows) = rows_of(&result);
        assert_eq!(
            columns,
            vec!["THREAD_ID".to_string(), "PROCESSLIST_ID".to_string()]
        );
        assert!(rows.is_empty(), "threads must not be errno 1146");

        let plans = plan(
            &session,
            parse("SELECT NO_SUCH FROM performance_schema.session_variables").unwrap(),
        );
        assert_eq!(
            mysql_code(exec.execute(&mut session, &plans, None).unwrap_err()),
            1054
        );

        for sql in [
            "SELECT * FROM performance_schema.events_waits_current",
            "SELECT * FROM performance_schema.session_status",
            "SELECT THREAD_ID FROM performance_schema.setup_instruments",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            let err = exec.execute(&mut session, &plans, None).unwrap_err();
            assert!(
                matches!(err, ExecError::Storage(_)),
                "{sql} must be Storage/1146, got {err:?}"
            );
        }

        let plans = plan(
            &session,
            parse("INSERT INTO performance_schema.accounts (USER, HOST) VALUES ('a', 'b')")
                .unwrap(),
        );
        let err = exec.execute(&mut session, &plans, None).unwrap_err();
        assert!(
            matches!(err, ExecError::Storage(_)),
            "accounts is not writable, got {err:?}"
        );

        let mut app = Session::new(2, "app");
        app.host = "%".into();
        let store = PrivilegeStore::new();
        let select = parse("SELECT VARIABLE_NAME FROM performance_schema.session_variables")
            .unwrap()
            .remove(0);
        assert_eq!(
            mysql_code(check_statement_privilege(&store, &mut app, &select).unwrap_err()),
            1142
        );
        let mut store = store;
        store.grant(
            &Account::new("app", "%"),
            GrantTarget {
                schema: "performance_schema".into(),
                table: Some("session_variables".into()),
            },
            BTreeSet::from([Privilege::Select]),
        );
        check_statement_privilege(&store, &mut app, &select).unwrap();
    }

    #[test]
    fn innodb_trx_and_locks_not_1146() {
        use std::collections::BTreeSet;

        use rusql_core::{Account, GrantTarget, Privilege, PrivilegeStore};
        use rusql_planner::plan;
        use rusql_sql::parse;

        use crate::{check_statement_privilege, heap_executor, ExecError, QueryResult};

        fn rows_of(result: &QueryResult) -> (Vec<String>, Vec<Vec<String>>) {
            match result {
                QueryResult::Rows { columns, rows } => (columns.clone(), rows.clone()),
                other => panic!("expected rows, got {other:?}"),
            }
        }

        fn mysql_code(err: ExecError) -> u16 {
            match err {
                ExecError::Mysql { code, .. } => code,
                other => panic!("expected mysql error, got {other:?}"),
            }
        }

        fn run(
            exec: &mut crate::Executor<HeapEngine>,
            session: &mut Session,
            sql: &str,
        ) -> (Vec<String>, Vec<Vec<String>>) {
            let plans = plan(session, parse(sql).unwrap());
            let result = exec.execute(session, &plans, None).unwrap().remove(0);
            rows_of(&result)
        }

        let conn = 910_194_347_u64;
        struct End(u64);
        impl Drop for End {
            fn drop(&mut self) {
                rusql_storage::end_open_txn(self.0);
            }
        }
        let _end = End(conn);

        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        let thread = conn.to_string();
        let filter = format!(
            "SELECT TRX_ID, TRX_STATE, TRX_MYSQL_THREAD_ID, TRX_ROWS_LOCKED, TRX_ROWS_MODIFIED, TRX_STARTED FROM information_schema.INNODB_TRX WHERE TRX_MYSQL_THREAD_ID = '{thread}'"
        );
        let (columns, rows) = run(&mut exec, &mut session, &filter);
        assert_eq!(
            columns,
            vec![
                "TRX_ID".to_string(),
                "TRX_STATE".to_string(),
                "TRX_MYSQL_THREAD_ID".to_string(),
                "TRX_ROWS_LOCKED".to_string(),
                "TRX_ROWS_MODIFIED".to_string(),
                "TRX_STARTED".to_string(),
            ]
        );
        assert!(rows.is_empty(), "no explicit txn is zero rows, not 1146");

        let (columns, _) = run(
            &mut exec,
            &mut session,
            "SELECT * FROM information_schema.INNODB_TRX",
        );
        assert_eq!(
            columns,
            INNODB_TRX_COLUMNS
                .iter()
                .map(|(name, _)| (*name).to_string())
                .collect::<Vec<_>>()
        );
        let (columns, _) = run(
            &mut exec,
            &mut session,
            "SELECT * FROM INFORMATION_SCHEMA.innodb_trx",
        );
        assert_eq!(columns[0], "TRX_ID");

        let trx = rusql_storage::begin_open_txn(conn);
        rusql_storage::note_open_txn_lock(
            conn,
            rusql_storage::TxnLockNote::Record {
                table: "m194_live".into(),
                pk: "7".into(),
            },
        );
        rusql_storage::note_open_txn_lock(
            conn,
            rusql_storage::TxnLockNote::Gap {
                table: "m194_live".into(),
                low: String::new(),
                high: "9".into(),
            },
        );

        let (_, rows) = run(&mut exec, &mut session, &filter);
        assert_eq!(
            rows,
            vec![vec![
                trx.to_string(),
                "RUNNING".to_string(),
                thread.clone(),
                "1".to_string(),
                "0".to_string(),
                String::new(),
            ]]
        );

        let lock_sql = format!(
            "SELECT LOCK_ID, LOCK_TRX_ID, LOCK_MODE, LOCK_TYPE, LOCK_TABLE, LOCK_DATA, LOCK_SPACE, LOCK_PAGE, LOCK_REC FROM information_schema.INNODB_LOCKS WHERE LOCK_TRX_ID = '{trx}'"
        );
        let (columns, rows) = run(&mut exec, &mut session, &lock_sql);
        assert_eq!(
            columns,
            vec![
                "LOCK_ID".to_string(),
                "LOCK_TRX_ID".to_string(),
                "LOCK_MODE".to_string(),
                "LOCK_TYPE".to_string(),
                "LOCK_TABLE".to_string(),
                "LOCK_DATA".to_string(),
                "LOCK_SPACE".to_string(),
                "LOCK_PAGE".to_string(),
                "LOCK_REC".to_string(),
            ]
        );
        assert_eq!(
            rows,
            vec![
                vec![
                    format!("rusql:{trx}:0"),
                    trx.to_string(),
                    "X".to_string(),
                    "RECORD".to_string(),
                    "m194_live".to_string(),
                    "7".to_string(),
                    String::new(),
                    String::new(),
                    String::new(),
                ],
                vec![
                    format!("rusql:{trx}:1"),
                    trx.to_string(),
                    "X,GAP".to_string(),
                    "RECORD".to_string(),
                    "m194_live".to_string(),
                    "-/9".to_string(),
                    String::new(),
                    String::new(),
                    String::new(),
                ],
            ]
        );
        assert!(rows.iter().all(|row| row[0].starts_with("rusql:")));

        let (columns, _) = run(
            &mut exec,
            &mut session,
            "SELECT * FROM information_schema.innodb_locks",
        );
        assert_eq!(
            columns,
            INNODB_LOCKS_COLUMNS
                .iter()
                .map(|(name, _)| (*name).to_string())
                .collect::<Vec<_>>()
        );

        let plans = plan(
            &session,
            parse("SELECT TRX_WEIGHT FROM information_schema.INNODB_TRX").unwrap(),
        );
        assert_eq!(
            mysql_code(exec.execute(&mut session, &plans, None).unwrap_err()),
            1054
        );
        let plans = plan(
            &session,
            parse("SELECT LOCK_HEAP FROM information_schema.INNODB_LOCKS").unwrap(),
        );
        assert_eq!(
            mysql_code(exec.execute(&mut session, &plans, None).unwrap_err()),
            1054
        );

        for sql in [
            "SELECT * FROM information_schema.INNODB_LOCK_WAITS",
            "SELECT * FROM information_schema.INNODB_SYS_TABLES",
            "SELECT * FROM information_schema.INNODB_METRICS",
            "SELECT * FROM information_schema.INNODB_BUFFER_PAGE",
        ] {
            let plans = plan(&session, parse(sql).unwrap());
            let err = exec.execute(&mut session, &plans, None).unwrap_err();
            assert!(
                matches!(err, crate::ExecError::Mysql { code: 1109, .. }),
                "{sql} must be errno 1109, got {err:?}"
            );
        }

        let plans = plan(
            &session,
            parse("INSERT INTO information_schema.INNODB_TRX (TRX_ID) VALUES ('1')").unwrap(),
        );
        let err = exec.execute(&mut session, &plans, None).unwrap_err();
        assert!(
            matches!(err, ExecError::Storage(_)),
            "INNODB_TRX is not writable, got {err:?}"
        );

        rusql_storage::end_open_txn(conn);
        let (_, rows) = run(&mut exec, &mut session, &filter);
        assert!(rows.is_empty(), "COMMIT-equivalent end removes the row");
        let (_, rows) = run(
            &mut exec,
            &mut session,
            &format!(
                "SELECT LOCK_ID FROM information_schema.INNODB_LOCKS WHERE LOCK_TRX_ID = '{trx}'"
            ),
        );
        assert!(rows.is_empty());

        let mut app = Session::new(3, "app");
        app.host = "%".into();
        let store = PrivilegeStore::new();
        let select = parse("SELECT TRX_ID FROM information_schema.INNODB_TRX")
            .unwrap()
            .remove(0);
        assert_eq!(
            mysql_code(check_statement_privilege(&store, &mut app, &select).unwrap_err()),
            1142
        );
        let mut store = store;
        store.grant(
            &Account::new("app", "%"),
            GrantTarget {
                schema: "information_schema".into(),
                table: Some("INNODB_TRX".into()),
            },
            BTreeSet::from([Privilege::Select]),
        );
        check_statement_privilege(&store, &mut app, &select).unwrap();
    }
}
