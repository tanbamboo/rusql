//! Catalog, session, and type system for rusql.

mod collation;
mod geometry;
mod privileges;
mod processlist;
mod programs;
mod types;
mod user_locks;

pub use collation::{
    corpus, is_supported_character_set_name, Collation, DEFAULT_CHARSET, DEFAULT_COLLATION,
};

pub use geometry::{
    format_ordinate, geom_as_text, geom_dimension, geom_from_wkt, geom_is_empty, geom_latitude,
    geom_longitude, geom_set_srid, geom_srid, geom_type_name, geom_xy, is_known_srid,
    store_spatial_cell, validate_spatial_column, ExpectedGeom, GeometryFault,
};
pub use privileges::{
    format_current_role, parse_account_ddl, parse_password_policy_select,
    parse_password_policy_set, password_options_empty, Account, AccountDdl, AccountSpec,
    AlterUserAction, GrantRecord, GrantTarget, MysqlUserAccountView, PasswordExpireMode,
    PasswordOptions, PasswordPolicyAssign, PasswordPolicyConfig, PasswordPolicyField,
    PasswordPolicyRead, PasswordPolicySetParse, PasswordStatus, Privilege, PrivilegeError,
    PrivilegeStore, RoleEdge, RoleRecord, StoredPassword, UserAccountRecord,
    AUTH_PLUGIN_CACHING_SHA2, AUTH_PLUGIN_NATIVE,
};
pub use processlist::{ConnectionRegistry, ProcessListRow};
pub use programs::{
    EventMeta, FunctionMeta, ParameterMeta, ProcedureMeta, ProgramStore, TriggerEvent, TriggerMeta,
    TriggerTiming,
};
pub use types::{
    column_type_display, column_type_show_create, data_type_name, enum_set_members,
    normalize_column_type, type_base, EnumSetKind,
};
pub use user_locks::{
    GetLockResult, ReleaseLockResult, UserLockRegistry, UserLockWait, USER_LOCK_NAME_MAX_BYTES,
};

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Default logical database name (MySQL `rusql` schema).
pub const DEFAULT_SCHEMA: &str = "rusql";

/// Blank non-NULL cell. The storage NULL sentinel is `""`, which the wire encodes
/// as SQL NULL. DESCRIBE uses this so Key/Extra stay empty instead of NULL.
pub const DISPLAY_EMPTY: &str = "\u{E000}";

/// Per-schema character set and collation (M114).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseMeta {
    pub character_set: String,
    pub collation: String,
}

impl DatabaseMeta {
    /// rusql documented defaults (`utf8mb4` / `utf8mb4_unicode_ci`).
    pub fn documented_default() -> Self {
        Self {
            character_set: DEFAULT_CHARSET.to_string(),
            collation: DEFAULT_COLLATION.name().to_string(),
        }
    }
}

fn default_schema() -> String {
    DEFAULT_SCHEMA.to_string()
}

/// Storage map key: bare table name in `rusql`, `schema.table` otherwise (WAL backward compatible).
pub fn table_storage_key(schema: &str, table: &str) -> String {
    if schema == DEFAULT_SCHEMA {
        table.to_string()
    } else {
        format!("{schema}.{table}")
    }
}

/// VIRTUAL generated column metadata (M146).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VirtualGeneratedColumn {
    /// Generation expression SQL (`AS (expr)` body).
    pub expression_sql: String,
}

/// Column DEFAULT metadata (M149): literal or expression evaluated on INSERT omit / SET = DEFAULT.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnDefault {
    /// SQL body after `DEFAULT` (e.g. `5`, `'x'`, `1+2`, `CURRENT_TIMESTAMP`).
    pub expression_sql: String,
    /// True when declared as `DEFAULT (expr)` (MySQL 8.0.13+).
    #[serde(default)]
    pub parenthesized: bool,
}

/// Column definition in catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnDef {
    pub name: String,
    pub data_type: String,
    /// `YES` in DESCRIBE when true (MySQL default: nullable).
    #[serde(default = "default_nullable")]
    pub nullable: bool,
    #[serde(default)]
    pub primary_key: bool,
    #[serde(default)]
    pub auto_increment: bool,
    /// Column collation when `COLLATE` is specified (M62).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collation: Option<Collation>,
    /// VIRTUAL `AS (expr)` when set (M146).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_generated: Option<VirtualGeneratedColumn>,
    /// Column DEFAULT literal or expression (M149).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<ColumnDefault>,
    /// Omitted from `SELECT *` when true (M150 / MySQL 8.0.23+).
    #[serde(default)]
    pub invisible: bool,
    /// Column `COMMENT`. Empty when the column has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

fn default_nullable() -> bool {
    true
}

impl ColumnDef {
    pub fn new(name: impl Into<String>, data_type: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            data_type: data_type.into(),
            nullable: true,
            primary_key: false,
            auto_increment: false,
            collation: None,
            virtual_generated: None,
            default: None,
            invisible: false,
            comment: None,
        }
    }

    pub fn is_virtual_generated(&self) -> bool {
        self.virtual_generated.is_some()
    }

    /// Column names included in `SELECT *` (excludes invisible; includes VIRTUAL generated).
    pub fn is_select_star_visible(&self) -> bool {
        !self.invisible
    }

    /// Effective collation for string compare/sort on this column.
    pub fn effective_collation(&self) -> Collation {
        self.collation.unwrap_or(DEFAULT_COLLATION)
    }
}

/// Referential constraint metadata (FOREIGN KEY).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForeignKeyMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub columns: Vec<String>,
    pub referenced_schema: String,
    pub referenced_table: String,
    pub referenced_columns: Vec<String>,
    /// `RESTRICT`, `NO ACTION`, `CASCADE`, …
    #[serde(default = "default_fk_action")]
    pub on_delete: String,
    #[serde(default = "default_fk_action")]
    pub on_update: String,
}

fn default_fk_action() -> String {
    "RESTRICT".to_string()
}

impl ForeignKeyMeta {
    pub fn constraint_name(&self, table: &str, index: usize) -> String {
        self.name
            .clone()
            .unwrap_or_else(|| format!("{table}_ibfk_{}", index + 1))
    }
}

/// CHECK constraint metadata (M147).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckConstraintMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Boolean expression SQL (`CHECK (expr)` body).
    pub expression_sql: String,
    #[serde(default = "default_check_enforced")]
    pub enforced: bool,
    /// Column name when declared as a column constraint (SHOW CREATE placement).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
}

fn default_check_enforced() -> bool {
    true
}

impl CheckConstraintMeta {
    pub fn constraint_name(&self, table: &str, index: usize) -> String {
        self.name
            .clone()
            .unwrap_or_else(|| format!("{table}_chk_{}", index + 1))
    }
}

/// Upper bound for `VALUES LESS THAN` in RANGE partitioning (M152).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RangePartitionBound {
    Value(i64),
    MaxValue,
}

/// One RANGE partition definition (`PARTITION name VALUES LESS THAN …`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RangePartitionDef {
    pub name: String,
    pub less_than: RangePartitionBound,
}

/// RANGE partitioning catalog entry (M152).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RangePartitionMeta {
    pub key_column: String,
    pub partitions: Vec<RangePartitionDef>,
}

impl RangePartitionMeta {
    /// MySQL `VALUES LESS THAN`: value belongs to the first partition with `value < bound`.
    pub fn partition_for_i64(&self, value: i64) -> Option<&str> {
        for part in &self.partitions {
            match part.less_than {
                RangePartitionBound::MaxValue => return Some(part.name.as_str()),
                RangePartitionBound::Value(bound) if value < bound => {
                    return Some(part.name.as_str());
                }
                RangePartitionBound::Value(_) => continue,
            }
        }
        None
    }

    /// Partition names to read when `key_column = value` (equality prune).
    pub fn prune_for_eq(&self, column: &str, value: &str) -> Option<Vec<String>> {
        if !column.eq_ignore_ascii_case(&self.key_column) {
            return None;
        }
        let v: i64 = value.parse().ok()?;
        self.partition_for_i64(v).map(|n| vec![n.to_string()])
    }
}

/// One inclusive numeric range and how many sampled values fell in it.
///
/// This is a small rusql subset, not MySQL's histogram bucket encoding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistogramBucket {
    pub lo: i64,
    pub hi: i64,
    pub count: u64,
}

/// Histogram for one column. At most a handful of buckets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnHistogram {
    pub column: String,
    pub buckets: Vec<HistogramBucket>,
}

/// Row count and optional numeric histograms written by `ANALYZE TABLE`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TableStats {
    pub row_count: u64,
    #[serde(default)]
    pub histograms: Vec<ColumnHistogram>,
}

impl TableStats {
    /// Rows whose buckets overlap `[low, high]`.
    ///
    /// A bucket that only partly overlaps is counted in full. `None` means this
    /// column has no histogram. Not MySQL's selectivity formula.
    pub fn between_row_estimate(&self, column: &str, low: i64, high: i64) -> Option<u64> {
        let hist = self
            .histograms
            .iter()
            .find(|h| h.column.eq_ignore_ascii_case(column))?;
        let (low, high) = if low <= high {
            (low, high)
        } else {
            (high, low)
        };
        let mut rows = 0u64;
        for bucket in &hist.buckets {
            if bucket.hi < low || bucket.lo > high {
                continue;
            }
            rows = rows.saturating_add(bucket.count);
        }
        Some(rows)
    }
}

/// Table metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableMeta {
    pub name: String,
    #[serde(default = "default_schema")]
    pub schema: String,
    pub columns: Vec<ColumnDef>,
    /// Next AUTO_INCREMENT value (MySQL-style); `None` if table has no AI column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_increment_next: Option<u64>,
    #[serde(default)]
    pub foreign_keys: Vec<ForeignKeyMeta>,
    #[serde(default)]
    pub check_constraints: Vec<CheckConstraintMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range_partition: Option<RangePartitionMeta>,
    /// `ANALYZE TABLE` row count and a small numeric histogram (M204).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_stats: Option<TableStats>,
    /// `ENGINE=` name. `None` displays as InnoDB, the rusql default (M206).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_name: Option<String>,
    /// Session-scoped table. Not written to the durable WAL (M206).
    #[serde(default)]
    pub temporary: bool,
    /// Table `COMMENT`. Empty when the table has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

impl Default for TableMeta {
    fn default() -> Self {
        Self {
            name: String::new(),
            schema: DEFAULT_SCHEMA.to_string(),
            columns: Vec::new(),
            auto_increment_next: None,
            foreign_keys: Vec::new(),
            check_constraints: Vec::new(),
            range_partition: None,
            table_stats: None,
            engine_name: None,
            temporary: false,
            comment: None,
        }
    }
}

impl TableMeta {
    pub fn has_virtual_generated_columns(&self) -> bool {
        self.columns.iter().any(|c| c.is_virtual_generated())
    }

    /// Column indices persisted in heap rows (non-generated columns).
    pub fn stored_column_indices(&self) -> Vec<usize> {
        self.columns
            .iter()
            .enumerate()
            .filter(|(_, c)| !c.is_virtual_generated())
            .map(|(i, _)| i)
            .collect()
    }

    /// Output columns for bare `SELECT *` on this table.
    pub fn select_star_column_names(&self) -> Vec<String> {
        self.columns
            .iter()
            .filter(|c| c.is_select_star_visible())
            .map(|c| c.name.clone())
            .collect()
    }
}

/// View metadata (read-only SELECT definition).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewMeta {
    pub name: String,
    pub sql: String,
}

/// Secondary index metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexMeta {
    pub name: String,
    pub table: String,
    pub columns: Vec<String>,
    /// When true, optimizer / index scans skip this index (M150).
    #[serde(default)]
    pub invisible: bool,
    /// Canonical expression SQL for functional indexes (M151); empty `columns`.
    #[serde(default)]
    pub functional_key: Option<String>,
    /// Inverted token index for `MATCH … AGAINST` (M197). Not a B-tree equality key.
    #[serde(default)]
    pub fulltext: bool,
    /// MySQL `INDEX_COMMENT`. Empty when the index has no comment.
    #[serde(default)]
    pub comment: String,
}

impl IndexMeta {
    pub fn new(name: impl Into<String>, table: impl Into<String>, columns: Vec<String>) -> Self {
        Self {
            name: name.into(),
            table: table.into(),
            columns,
            invisible: false,
            functional_key: None,
            fulltext: false,
            comment: String::new(),
        }
    }

    pub fn is_functional(&self) -> bool {
        self.functional_key.is_some()
    }

    /// Column or canonical expression keys used for planner / equality lookup.
    pub fn lookup_keys(&self) -> Vec<String> {
        if let Some(ref key) = self.functional_key {
            vec![key.clone()]
        } else {
            self.columns.clone()
        }
    }

    pub fn is_visible_to_planner(&self) -> bool {
        !self.invisible
    }

    pub fn single_column(
        name: impl Into<String>,
        table: impl Into<String>,
        column: impl Into<String>,
    ) -> Self {
        Self::new(name, table, vec![column.into()])
    }
}

/// In-memory database catalog (MVP).
#[derive(Debug, Default)]
pub struct Catalog {
    tables: HashMap<String, TableMeta>,
    views: HashMap<String, ViewMeta>,
    procedures: HashMap<String, ProcedureMeta>,
    functions: HashMap<String, FunctionMeta>,
    triggers: HashMap<String, TriggerMeta>,
    events: HashMap<String, EventMeta>,
}

impl Catalog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn create_table(&mut self, meta: TableMeta) {
        let key = table_storage_key(&meta.schema, &meta.name);
        self.tables.insert(key, meta);
    }

    pub fn get_table(&self, name: &str) -> Option<&TableMeta> {
        self.tables.get(name)
    }

    pub fn drop_table(&mut self, name: &str) {
        self.tables.remove(name);
    }

    pub fn table_names(&self) -> impl Iterator<Item = &String> {
        self.tables.keys()
    }

    pub fn iter_tables(&self) -> impl Iterator<Item = &TableMeta> {
        self.tables.values()
    }

    pub fn create_view(&mut self, meta: ViewMeta) {
        self.views.insert(meta.name.clone(), meta);
    }

    pub fn drop_view(&mut self, name: &str) -> bool {
        self.views.remove(name).is_some()
    }

    pub fn get_view(&self, name: &str) -> Option<&ViewMeta> {
        self.views.get(name)
    }

    pub fn view_names(&self) -> impl Iterator<Item = &String> {
        self.views.keys()
    }

    pub fn is_view(&self, name: &str) -> bool {
        self.views.contains_key(name)
    }

    pub fn create_procedure(&mut self, meta: ProcedureMeta) {
        let key = format!("{}.{}", meta.schema, meta.name);
        self.procedures.insert(key, meta);
    }

    pub fn get_procedure(&self, schema: &str, name: &str) -> Option<&ProcedureMeta> {
        self.procedures.get(&format!("{schema}.{name}"))
    }

    pub fn drop_procedure(&mut self, schema: &str, name: &str) {
        self.procedures.remove(&format!("{schema}.{name}"));
    }

    pub fn iter_procedures(&self) -> impl Iterator<Item = &ProcedureMeta> {
        self.procedures.values()
    }

    pub fn create_function(&mut self, meta: FunctionMeta) {
        let key = format!("{}.{}", meta.schema, meta.name);
        self.functions.insert(key, meta);
    }

    pub fn get_function(&self, schema: &str, name: &str) -> Option<&FunctionMeta> {
        self.functions
            .values()
            .find(|f| f.schema == schema && f.name.eq_ignore_ascii_case(name))
    }

    pub fn drop_function(&mut self, schema: &str, name: &str) {
        let key = self
            .functions
            .iter()
            .find(|(_, f)| f.schema == schema && f.name.eq_ignore_ascii_case(name))
            .map(|(k, _)| k.clone());
        if let Some(key) = key {
            self.functions.remove(&key);
        }
    }

    pub fn iter_functions(&self) -> impl Iterator<Item = &FunctionMeta> {
        self.functions.values()
    }

    pub fn create_event(&mut self, meta: EventMeta) {
        let key = format!("{}.{}", meta.schema, meta.name);
        self.events.insert(key, meta);
    }

    pub fn get_event(&self, schema: &str, name: &str) -> Option<&EventMeta> {
        self.events
            .values()
            .find(|e| e.schema == schema && e.name.eq_ignore_ascii_case(name))
    }

    pub fn drop_event(&mut self, schema: &str, name: &str) {
        let key = self
            .events
            .iter()
            .find(|(_, e)| e.schema == schema && e.name.eq_ignore_ascii_case(name))
            .map(|(k, _)| k.clone());
        if let Some(key) = key {
            self.events.remove(&key);
        }
    }

    pub fn iter_events(&self) -> impl Iterator<Item = &EventMeta> {
        self.events.values()
    }

    pub fn create_trigger(&mut self, meta: TriggerMeta) {
        let key = format!("{}.{}", meta.schema, meta.name);
        self.triggers.insert(key, meta);
    }

    pub fn get_trigger(&self, schema: &str, name: &str) -> Option<&TriggerMeta> {
        self.triggers.get(&format!("{schema}.{name}"))
    }

    pub fn drop_trigger(&mut self, schema: &str, name: &str) {
        self.triggers.remove(&format!("{schema}.{name}"));
    }

    pub fn triggers_for_table(
        &self,
        schema: &str,
        table: &str,
        timing: TriggerTiming,
        event: TriggerEvent,
    ) -> Vec<&TriggerMeta> {
        self.triggers
            .values()
            .filter(|t| {
                t.schema == schema && t.table == table && t.timing == timing && t.event == event
            })
            .collect()
    }

    pub fn iter_triggers(&self) -> impl Iterator<Item = &TriggerMeta> {
        self.triggers.values()
    }
}

/// Client session state.
#[derive(Debug)]
pub struct Session {
    pub id: u64,
    pub user: String,
    /// Account host that authenticated this session (`%` when unknown).
    /// `CURRENT_USER()` uses this value.
    pub host: String,
    /// TCP peer address for this connection. Empty in in-process tests.
    /// `USER()` and `SESSION_USER()` use this when it is set.
    pub client_host: String,
    /// Current default database (`USE db`).
    pub database: String,
    /// False until the client selects a database (`USE`, `COM_INIT_DB`, or the handshake).
    /// `DATABASE()` is NULL while this is false, even though unqualified names use `rusql`.
    pub database_selected: bool,
    pub catalog: Catalog,
    /// Active connection registry for SHOW PROCESSLIST (server-only).
    pub process_list: Option<Arc<ConnectionRegistry>>,
    /// Session `LAST_INSERT_ID()` value: first generated `AUTO_INCREMENT` of the last
    /// successful `INSERT`, or the last `LAST_INSERT_ID(expr)` setter on this connection.
    /// `0` until either happens. Also used as the OK-packet `last_insert_id` field.
    pub last_insert_id: u64,
    /// Affected-row count of the last statement (`ROW_COUNT()`). `-1` after a result-set
    /// statement (MySQL) and before any statement on a new or reset connection.
    pub row_count: i64,
    /// `FOUND_ROWS()`: last SELECT result size, or un-LIMITed size after `SQL_CALC_FOUND_ROWS`,
    /// or last DML affected-row count. `0` on a new or reset connection.
    pub found_rows: i64,
    /// Set while executing a rewritten `SELECT SQL_CALC_FOUND_ROWS` statement.
    pub sql_calc_found_rows: bool,
    /// In-memory `SET @@` overlay for this connection (not WAL).
    pub session_vars: HashMap<String, String>,
    /// In-memory user variables (`@foo`) for this connection (not WAL).
    /// `Mutex` so expression evaluation can assign `@foo := expr` through `&Session`.
    pub user_vars: Mutex<HashMap<String, String>>,
    /// Named advisory locks for `GET_LOCK` / `RELEASE_LOCK` (shared across connections).
    pub user_locks: Arc<UserLockRegistry>,
    /// Session-scoped text `PREPARE` statements (`PREPARE name FROM 'sql'`).
    /// Separate from binary `COM_STMT_*` ids.
    pub text_prepared: HashMap<String, String>,
    /// Client `DELIMITER` for COM_QUERY batch splitting (mysql CLI scripts).
    pub client_delimiter: String,
    /// Result-column collation id. `255` is MySQL 8.0 `utf8mb4_0900_ai_ci`.
    pub result_collation: u16,
    /// Roles activated by `SET ROLE` on this connection. Not written to `mysql.user.json`.
    pub active_roles: Vec<Account>,
    /// Normal storage key (`t` or `db.t`) to the ephemeral key of a temporary table (M206).
    pub temporary_keys: HashMap<String, String>,
    /// Original SQL of the statement being executed. Used so result column names
    /// keep the client's keyword case (`NULL and 0`).
    pub statement_sql: String,
}

impl Session {
    pub fn new(id: u64, user: impl Into<String>) -> Self {
        Self {
            id,
            user: user.into(),
            host: "%".into(),
            client_host: String::new(),
            database: DEFAULT_SCHEMA.into(),
            database_selected: true,
            catalog: Catalog::new(),
            process_list: None,
            last_insert_id: 0,
            row_count: -1,
            found_rows: 0,
            sql_calc_found_rows: false,
            session_vars: HashMap::new(),
            user_vars: Mutex::new(HashMap::new()),
            user_locks: Arc::new(UserLockRegistry::new()),
            text_prepared: HashMap::new(),
            client_delimiter: ";".to_string(),
            result_collation: 255,
            active_roles: Vec::new(),
            temporary_keys: HashMap::new(),
            statement_sql: String::new(),
        }
    }

    /// Restore documented `@@` stub defaults and clear `@foo` plus text `PREPARE`
    /// names (`COM_RESET_CONNECTION` / `COM_CHANGE_USER`).
    pub fn clear_session_vars(&mut self) {
        self.session_vars.clear();
        self.user_vars
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        self.text_prepared.clear();
        self.client_delimiter = ";".to_string();
        self.active_roles.clear();
    }

    /// Store or replace a text prepared statement (names are not case sensitive).
    pub fn prepare_text_statement(&mut self, name: &str, sql: String) {
        self.text_prepared
            .insert(normalize_prepared_name(name), sql);
    }

    /// SQL text for a named statement, if it exists on this session.
    pub fn get_text_prepared(&self, name: &str) -> Option<&str> {
        self.text_prepared
            .get(&normalize_prepared_name(name))
            .map(String::as_str)
    }

    /// Drop a named statement. Returns whether it existed.
    pub fn deallocate_text_prepared(&mut self, name: &str) -> bool {
        self.text_prepared
            .remove(&normalize_prepared_name(name))
            .is_some()
    }

    /// Drop every named lock held by this connection (`COM_RESET_CONNECTION` / `COM_CHANGE_USER`).
    pub fn release_user_locks(&self) {
        self.user_locks.release_all(self.id);
    }
}

fn normalize_prepared_name(name: &str) -> String {
    name.trim_matches('`').to_ascii_lowercase()
}

impl Drop for Session {
    fn drop(&mut self) {
        self.release_user_locks();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_create_and_lookup() {
        let mut cat = Catalog::new();
        cat.create_table(TableMeta {
            name: "users".into(),
            schema: DEFAULT_SCHEMA.into(),
            columns: vec![ColumnDef::new("id", "INT")],
            auto_increment_next: None,
            ..Default::default()
        });
        assert!(cat.get_table("users").is_some());
    }

    #[test]
    fn drop_session_releases_user_locks() {
        let locks = Arc::new(UserLockRegistry::new());
        {
            let mut session = Session::new(1, "root");
            session.user_locks = locks.clone();
            assert_eq!(
                locks.get_lock(1, "gap_lock", UserLockWait::NonBlocking),
                GetLockResult::Acquired
            );
            assert_eq!(
                locks.get_lock(2, "gap_lock", UserLockWait::NonBlocking),
                GetLockResult::Timeout
            );
        }
        assert_eq!(
            locks.get_lock(2, "gap_lock", UserLockWait::NonBlocking),
            GetLockResult::Acquired
        );
    }

    #[test]
    fn text_prepared_is_session_scoped_and_cleared() {
        let mut session = Session::new(1, "root");
        session.prepare_text_statement("Gap_Stmt", "SELECT 1".into());
        assert_eq!(session.get_text_prepared("gap_stmt"), Some("SELECT 1"));
        assert!(session.deallocate_text_prepared("GAP_STMT"));
        assert!(session.get_text_prepared("gap_stmt").is_none());
        session.prepare_text_statement("gap_stmt", "SELECT 2".into());
        session.clear_session_vars();
        assert!(session.get_text_prepared("gap_stmt").is_none());
    }
}
