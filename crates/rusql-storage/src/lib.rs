//! Storage engine abstraction for rusql.

mod binlog;
mod btree_index;
mod clone;
mod composite_key;
mod fulltext;
mod functional_index;
mod group_replication;
mod partition_range;
mod persistent;
mod replica;
mod row_locks;
mod table_locks;
mod txn;
mod wal;

use composite_key::{encode_index_key, leading_between_bounds, prefix_range_bounds};
use fulltext::matching_row_ids;

use rusql_core::{
    table_storage_key, DatabaseMeta, IndexMeta, TableMeta, TableStats, DEFAULT_CHARSET,
    DEFAULT_COLLATION, DEFAULT_SCHEMA,
};
use std::collections::{BTreeMap, HashMap};

pub use binlog::{
    apply_binlog_bytes, apply_partial_update, binlog_event_rows, binlog_row_image_assignment,
    decode_update_rows_v2, dump_event_packets, dump_events_with_next_position,
    encode_heartbeat_log_event, event_type_at, event_type_name, events_from_position,
    extract_query_events, format_executed_gtid_set, list_binary_logs, list_binlog_events,
    load_gtid_executed, master_binlog_status, master_heartbeat_period_default,
    master_heartbeat_period_from_dump, parse_binlog_row_image, parse_gtid_log_event,
    partial_update_images, read_binlog_file, strip_gtid_comment, wal_record_to_sql,
    write_binlog_spike, BinaryLogFile, BinlogEventRow, BinlogRowImage, BinlogWriter,
    DecodedUpdateRows, GtidState, ImageColumn, MasterBinlogStatus, RowEventError, BINLOG_MAGIC,
    DEFAULT_BINLOG_ROW_IMAGE, DEFAULT_MASTER_HEARTBEAT_PERIOD_SECS, ER_SLAVE_CORRUPT_EVENT,
    EVENT_TYPE_DELETE_ROWS_V1, EVENT_TYPE_DELETE_ROWS_V2, EVENT_TYPE_GTID_LOG,
    EVENT_TYPE_HEARTBEAT, EVENT_TYPE_TABLE_MAP, EVENT_TYPE_UPDATE_ROWS_V1,
    EVENT_TYPE_UPDATE_ROWS_V2, EVENT_TYPE_WRITE_ROWS_V1, EVENT_TYPE_WRITE_ROWS_V2,
};
pub use btree_index::BTreeSecondaryIndex;
pub use clone::{
    clone_instance, CloneError, ER_CLONE_DISALLOWED, ER_CLONE_OS, ER_CLONE_SYS_CONFIG,
};
pub use fulltext::{
    document_matches, fulltext_columns_match, parse_boolean_query, tokenize, FulltextBooleanQuery,
    FulltextParseError, FT_MIN_TOKEN_LEN,
};
pub use group_replication::{
    load_replication_group_members, GroupMemberEndpoint, GroupReplicationCatalog,
    GroupReplicationError, GroupReplicationState, ReplicationGroupMember,
    ER_GROUP_REPLICATION_CONFIGURATION, ER_GROUP_REPLICATION_RUNNING,
};
pub use partition_range::partition_heap_key;
pub use persistent::{PersistentEngine, ReadOnlyEngine};
pub use replica::{
    apply_binlog_file, probe_master_tcp, ReplicaConfig, ReplicaControlError, ReplicaRole,
    ReplicaRuntimeStatus, ReplicaState, CR_CONN_HOST_ERROR, DEFAULT_MASTER_PORT, ER_BAD_SLAVE,
    ER_SLAVE_MUST_STOP, ER_WRONG_VALUE_FOR_VAR, MASTER_CONNECT_TIMEOUT,
};
pub use row_locks::{
    GapLockKey, LockTarget, RowKey, RowLockAcquireError, RowLockDeadlock, RowLockRegistry,
    RowLockWaitTimeout,
};
pub use table_locks::{TableLockMode, TableLockRegistry, TableLockWaitTimeout};
pub use txn::{
    begin_open_txn, clear_open_txn_locks, end_open_txn, note_open_txn_lock, open_txn_snapshot,
    set_open_txn_registry, OpenTxn, OpenTxnRegistry, OverlayEngine, TransactionState,
    TxIsolationLevel, TxnLockNote,
};
pub use wal::{WalRecord, WalSyncPolicy};

/// Storage-level errors.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("{0}")]
    Message(String),
}

impl StorageError {
    pub fn table_not_found(name: &str) -> Self {
        Self::Message(rusql_i18n::messages::storage_table_not_found(name))
    }

    pub fn table_exists(name: &str) -> Self {
        Self::Message(rusql_i18n::messages::storage_table_exists(name))
    }

    pub fn database_not_found(name: &str) -> Self {
        Self::Message(rusql_i18n::messages::storage_database_not_found(name))
    }

    pub fn database_exists(name: &str) -> Self {
        Self::Message(rusql_i18n::messages::storage_database_exists(name))
    }

    pub fn database_not_empty(name: &str) -> Self {
        Self::Message(rusql_i18n::messages::storage_database_not_empty(name))
    }
}

/// Row as ordered string values (MVP).
pub type Row = Vec<String>;

/// Optional equality filter for DELETE / UPDATE WHERE.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteFilter {
    pub column: String,
    pub value: String,
}

/// Column assignment for UPDATE.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ColumnAssignment {
    pub column: String,
    pub value: String,
    /// When true, `value` is ignored and the column catalog DEFAULT is evaluated (M149).
    #[serde(default)]
    pub use_column_default: bool,
}

/// Storage engine trait.
pub trait StorageEngine: Send + Sync {
    fn create_table(&mut self, meta: TableMeta) -> Result<(), StorageError>;
    fn insert(&mut self, table: &str, row: Row) -> Result<(), StorageError>;
    fn scan(&self, table: &str) -> Result<Vec<Row>, StorageError>;
    /// When `only_partitions` is set, read only those RANGE partition buckets (M152).
    fn scan_with_partition_prune(
        &self,
        table: &str,
        only_partitions: Option<&[String]>,
    ) -> Result<Vec<Row>, StorageError> {
        let _ = only_partitions;
        self.scan(table)
    }
    fn drop_table(&mut self, table: &str) -> Result<(), StorageError>;
    fn delete_rows(
        &mut self,
        table: &str,
        filter: Option<DeleteFilter>,
    ) -> Result<u64, StorageError>;
    fn update_rows(
        &mut self,
        table: &str,
        assignments: &[ColumnAssignment],
        filter: Option<DeleteFilter>,
    ) -> Result<u64, StorageError>;
    fn create_index(&mut self, meta: IndexMeta) -> Result<(), StorageError>;
    fn drop_index(
        &mut self,
        table: &str,
        index_name: &str,
        if_exists: bool,
    ) -> Result<(), StorageError>;
    /// Returns an error when any key in the index maps to multiple rows (unique DDL).
    fn validate_unique_index(&self, table: &str, index_name: &str) -> Result<(), StorageError>;
    fn add_column(
        &mut self,
        table: &str,
        column: rusql_core::ColumnDef,
    ) -> Result<(), StorageError>;
    /// Move `column` to `position` (0 = FIRST). Used by `ADD COLUMN ... FIRST/AFTER`.
    fn move_column(
        &mut self,
        table: &str,
        column: &str,
        position: usize,
    ) -> Result<(), StorageError> {
        let _ = (table, column, position);
        Err(StorageError::Message(
            "column reorder is not stored by this engine".into(),
        ))
    }
    /// Update next AUTO_INCREMENT counter for a table.
    fn set_auto_increment(&mut self, table: &str, next: u64) -> Result<(), StorageError>;
    /// Store `ANALYZE TABLE` stats on the catalog row (M204).
    fn store_table_stats(&mut self, table: &str, stats: TableStats) -> Result<(), StorageError> {
        let _ = (table, stats);
        Err(StorageError::Message(
            "table stats are not stored by this engine".into(),
        ))
    }
    /// Catalog row for `table`, including stats when this engine keeps them.
    fn table_meta(&self, table: &str) -> Option<TableMeta> {
        let _ = table;
        None
    }
    /// Create a table that must not be written to the durable log (M206 `ENGINE=MEMORY`).
    fn create_ephemeral_database(&mut self, name: &str) -> Result<(), StorageError> {
        self.create_database(name)
    }
    fn create_ephemeral_table(&mut self, meta: TableMeta) -> Result<(), StorageError> {
        self.create_table(meta)
    }
    fn drop_ephemeral_database(&mut self, name: &str) -> Result<(), StorageError> {
        self.drop_database(name)
    }
    fn drop_ephemeral_table(&mut self, name: &str) -> Result<(), StorageError> {
        self.drop_table(name)
    }
    fn drop_column(
        &mut self,
        table: &str,
        column: &str,
        if_exists: bool,
    ) -> Result<(), StorageError>;
    fn rename_column(
        &mut self,
        table: &str,
        old_name: &str,
        new_name: &str,
    ) -> Result<(), StorageError>;
    fn modify_column(
        &mut self,
        table: &str,
        column: rusql_core::ColumnDef,
    ) -> Result<(), StorageError>;
    fn rename_table(&mut self, old_name: &str, new_name: &str) -> Result<(), StorageError>;
    fn rename_tables(&mut self, pairs: &[(String, String)]) -> Result<(), StorageError>;
    /// Multi-column equality lookup via the best matching index prefix.
    fn scan_eq_prefix(
        &self,
        table: &str,
        eq: &[(&str, &str)],
    ) -> Result<Option<Vec<Row>>, StorageError>;
    /// Point lookup via secondary index; `None` if no index on `column`.
    fn scan_eq(
        &self,
        table: &str,
        column: &str,
        value: &str,
    ) -> Result<Option<Vec<Row>>, StorageError>;
    /// Range lookup via secondary index; `None` if no index on `column`.
    fn scan_range(
        &self,
        table: &str,
        column: &str,
        low: &str,
        high: &str,
    ) -> Result<Option<Vec<Row>>, StorageError>;
    /// Ordered index scan with offset/limit; `None` if no single-column index on `column`.
    fn scan_index_ordered(
        &self,
        table: &str,
        column: &str,
        ascending: bool,
        offset: usize,
        limit: usize,
    ) -> Result<Option<Vec<Row>>, StorageError>;
    /// Rows matching a FULLTEXT boolean query.
    ///
    /// `Ok(None)` when `table` has no FULLTEXT index on `columns` (same order).
    /// `Ok(Some(_))` when that index exists, including zero hits.
    fn fulltext_search(
        &self,
        table: &str,
        columns: &[String],
        query: &FulltextBooleanQuery,
    ) -> Result<Option<Vec<Row>>, StorageError>;
    /// Heap row count for cost estimates / EXPLAIN.
    fn row_count(&self, table: &str) -> Result<u64, StorageError>;
    fn row_count_with_partition_prune(
        &self,
        table: &str,
        only_partitions: Option<&[String]>,
    ) -> Result<u64, StorageError> {
        let _ = only_partitions;
        self.row_count(table)
    }
    /// All table names visible to this engine view (bare names, all schemas).
    fn table_names(&self) -> Vec<String>;
    /// Bare table names in one schema.
    fn table_names_in(&self, schema: &str) -> Vec<String>;
    /// Logical databases known to storage.
    fn list_databases(&self) -> Vec<String>;
    /// Create a logical database with documented defaults (`utf8mb4` / `utf8mb4_unicode_ci`).
    fn create_database(&mut self, name: &str) -> Result<(), StorageError> {
        self.create_database_with_charset(name, None, None)
    }
    /// Create a logical database, optionally storing charset/collation (M114).
    fn create_database_with_charset(
        &mut self,
        name: &str,
        character_set: Option<&str>,
        collation: Option<&str>,
    ) -> Result<(), StorageError>;
    /// Charset and collation for an existing schema.
    fn database_charset_collation(&self, name: &str) -> Option<(String, String)>;
    fn drop_database(&mut self, name: &str) -> Result<(), StorageError>;
    /// Secondary index metadata visible to this engine view.
    fn index_metas(&self) -> Vec<IndexMeta>;
    /// Known binary log files (`Log_name`, `File_size`) for `SHOW BINARY LOGS`.
    /// Empty when the binlog directory is missing (in-memory engines).
    fn binary_log_files(&self) -> Vec<(String, u64)> {
        Vec::new()
    }
    /// Events in a known binlog file for `SHOW BINLOG EVENTS`.
    /// Empty when the binlog directory is missing (in-memory engines).
    fn binlog_events(&self, log_name: Option<&str>, from_pos: Option<u32>) -> Vec<BinlogEventRow> {
        let _ = (log_name, from_pos);
        Vec::new()
    }
    /// Current binlog file and end position for `SHOW MASTER STATUS`.
    /// `None` when the binlog directory is missing (in-memory engines).
    fn master_binlog_status(&self) -> Option<(String, u32)> {
        None
    }
    /// Persisted `@@gtid_executed` text; empty when no GTID state (in-memory engines).
    fn gtid_executed(&self) -> String {
        String::new()
    }
    /// `performance_schema.replication_group_members` rows (M199). Empty when stopped
    /// or when the engine has no data directory.
    fn replication_group_members(&self) -> Vec<ReplicationGroupMember> {
        Vec::new()
    }
}

pub(crate) fn column_index(meta: &TableMeta, column: &str) -> Result<usize, StorageError> {
    meta.columns
        .iter()
        .position(|c| c.name.eq_ignore_ascii_case(column))
        .ok_or_else(|| StorageError::Message(format!("column '{column}' not found")))
}

fn row_index_key(
    row: &Row,
    table_meta: &TableMeta,
    def: &IndexMeta,
) -> Result<String, StorageError> {
    if let Some(ref expr_sql) = def.functional_key {
        let val = functional_index::eval_functional_index_key(row, table_meta, expr_sql)?;
        return Ok(encode_index_key(&[val]));
    }
    let mut parts = Vec::with_capacity(def.columns.len());
    for col in &def.columns {
        let idx = column_index(table_meta, col)?;
        parts.push(row.get(idx).cloned().unwrap_or_default());
    }
    Ok(encode_index_key(&parts))
}

fn fulltext_tokens(
    row: &Row,
    table_meta: &TableMeta,
    def: &IndexMeta,
) -> Result<Vec<String>, StorageError> {
    let mut text = String::new();
    for col in &def.columns {
        let idx = column_index(table_meta, col)?;
        if let Some(cell) = row.get(idx) {
            text.push(' ');
            text.push_str(cell);
        }
    }
    Ok(tokenize(&text))
}

fn find_best_index<'a>(
    metas: &'a [IndexMeta],
    table: &str,
    eq: &[(&str, &str)],
) -> Option<&'a IndexMeta> {
    let mut best: Option<(&IndexMeta, usize)> = None;
    for def in metas
        .iter()
        .filter(|d| d.table == table && d.is_visible_to_planner() && !d.fulltext)
    {
        let keys = def.lookup_keys();
        if keys.len() < eq.len() {
            continue;
        }
        let matches = eq
            .iter()
            .enumerate()
            .all(|(i, (col, _))| keys[i].eq_ignore_ascii_case(col));
        if !matches {
            continue;
        }
        let score = eq.len();
        if best.map(|(_, s)| score > s).unwrap_or(true) {
            best = Some((def, score));
        }
    }
    best.map(|(d, _)| d)
}

fn collect_rows_by_ids(rows: &[Row], ids: &[u64]) -> Vec<Row> {
    ids.iter()
        .filter_map(|&id| rows.get(id as usize).cloned())
        .collect()
}

/// In-memory heap storage (MVP).
#[derive(Debug, Clone)]
pub struct HeapEngine {
    databases: BTreeMap<String, DatabaseMeta>,
    tables: HashMap<String, Vec<Row>>,
    meta: HashMap<String, TableMeta>,
    indexes: HashMap<(String, String), BTreeSecondaryIndex>,
    index_meta: Vec<IndexMeta>,
}

impl Default for HeapEngine {
    fn default() -> Self {
        let mut databases = BTreeMap::new();
        databases.insert(
            DEFAULT_SCHEMA.to_string(),
            DatabaseMeta::documented_default(),
        );
        for name in ["mysql", "performance_schema", "sys"] {
            databases.insert((*name).to_string(), DatabaseMeta::documented_default());
        }
        Self {
            databases,
            tables: HashMap::new(),
            meta: HashMap::new(),
            indexes: HashMap::new(),
            index_meta: Vec::new(),
        }
    }
}

impl HeapEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn list_databases(&self) -> Vec<String> {
        self.databases.keys().cloned().collect()
    }

    pub fn table_names_in(&self, schema: &str) -> Vec<String> {
        let mut names: Vec<_> = self
            .meta
            .values()
            .filter(|m| m.schema == schema)
            .map(|m| m.name.clone())
            .collect();
        names.sort();
        names
    }

    fn meta_key(meta: &TableMeta) -> String {
        table_storage_key(&meta.schema, &meta.name)
    }

    pub fn table_metas(&self) -> Vec<TableMeta> {
        self.meta.values().cloned().collect()
    }

    pub fn index_metas(&self) -> &[IndexMeta] {
        &self.index_meta
    }

    fn index_key(table: &str, index_name: &str) -> (String, String) {
        (table.to_string(), index_name.to_string())
    }

    fn update_indexes_on_insert(&mut self, table: &str, row: &Row, row_id: u64) {
        for def in &self.index_meta {
            if def.table != table {
                continue;
            }
            let Some(meta) = self.meta.get(table) else {
                continue;
            };
            let key = Self::index_key(table, &def.name);
            if def.fulltext {
                if let Ok(tokens) = fulltext_tokens(row, meta, def) {
                    if let Some(idx) = self.indexes.get_mut(&key) {
                        for token in tokens {
                            idx.insert(token, row_id);
                        }
                    }
                }
                continue;
            }
            if let Ok(encoded) = row_index_key(row, meta, def) {
                if let Some(idx) = self.indexes.get_mut(&key) {
                    idx.insert(encoded, row_id);
                }
            }
        }
    }

    fn backfill_index(&mut self, def: &IndexMeta) -> Result<(), StorageError> {
        let table_meta = self
            .meta
            .get(&def.table)
            .ok_or_else(|| StorageError::table_not_found(&def.table))?;
        if def.functional_key.is_none() {
            for col in &def.columns {
                column_index(table_meta, col)?;
            }
        }
        let rows = self.tables.get(&def.table).cloned().unwrap_or_default();
        let key = Self::index_key(&def.table, &def.name);
        let btree = self.indexes.entry(key).or_default();
        for (row_id, row) in rows.iter().enumerate() {
            if def.fulltext {
                if let Ok(tokens) = fulltext_tokens(row, table_meta, def) {
                    for token in tokens {
                        btree.insert(token, row_id as u64);
                    }
                }
            } else if let Ok(encoded) = row_index_key(row, table_meta, def) {
                btree.insert(encoded, row_id as u64);
            }
        }
        Ok(())
    }

    fn rebuild_indexes_for_table(&mut self, table: &str) -> Result<(), StorageError> {
        let defs: Vec<IndexMeta> = self
            .index_meta
            .iter()
            .filter(|d| d.table == table)
            .cloned()
            .collect();
        for def in defs {
            let key = Self::index_key(table, &def.name);
            if let Some(idx) = self.indexes.get_mut(&key) {
                *idx = BTreeSecondaryIndex::default();
            }
            self.backfill_index(&def)?;
        }
        Ok(())
    }

    fn ensure_primary_index(&mut self, table_key: &str) -> Result<(), StorageError> {
        let meta = self.meta.get(table_key).cloned().ok_or_else(|| {
            StorageError::Message(format!("table metadata missing for '{table_key}'"))
        })?;
        if let Some(pk) = meta.columns.iter().find(|c| c.primary_key) {
            let has_primary = self
                .index_meta
                .iter()
                .any(|d| d.table == table_key && d.name == "PRIMARY");
            if !has_primary {
                StorageEngine::create_index(
                    self,
                    IndexMeta::single_column("PRIMARY", table_key, pk.name.clone()),
                )?;
            }
        }
        Ok(())
    }

    fn index_def_for_column(&self, table: &str, column: &str) -> Option<&IndexMeta> {
        self.index_meta.iter().find(|d| {
            d.table == table
                && d.is_visible_to_planner()
                && !d.fulltext
                && !d.is_functional()
                && d.columns.len() == 1
                && d.columns[0].eq_ignore_ascii_case(column)
        })
    }

    fn row_ids_for_eq(&self, table: &str, column: &str, value: &str) -> Option<Vec<u64>> {
        let def = self.index_def_for_column(table, column)?;
        let key = Self::index_key(table, &def.name);
        let btree = self.indexes.get(&key)?;
        Some(btree.lookup(value).to_vec())
    }

    fn assignment_touches_index(&self, table: &str, assignments: &[ColumnAssignment]) -> bool {
        let assigned: std::collections::HashSet<_> = assignments
            .iter()
            .map(|a| a.column.to_ascii_lowercase())
            .collect();
        self.index_meta.iter().any(|def| {
            if def.table != table {
                return false;
            }
            if let Some(ref sql) = def.functional_key {
                return rusql_sql::functional_index_column_refs(sql)
                    .map(|cols| {
                        cols.iter()
                            .any(|c| assigned.contains(&c.to_ascii_lowercase()))
                    })
                    .unwrap_or(false);
            }
            def.columns
                .iter()
                .any(|c| assigned.contains(&c.to_ascii_lowercase()))
        })
    }

    fn patch_indexes_for_row(
        &mut self,
        table: &str,
        row_id: u64,
        old_row: &Row,
        new_row: &Row,
    ) -> Result<(), StorageError> {
        let table_meta = self
            .meta
            .get(table)
            .ok_or_else(|| StorageError::table_not_found(table))?;
        for def in &self.index_meta {
            if def.table != table {
                continue;
            }
            let btree_key = Self::index_key(table, &def.name);
            if def.fulltext {
                let old_tokens = fulltext_tokens(old_row, table_meta, def)?;
                let new_tokens = fulltext_tokens(new_row, table_meta, def)?;
                if let Some(btree) = self.indexes.get_mut(&btree_key) {
                    for token in &old_tokens {
                        btree.remove(token, row_id);
                    }
                    for token in new_tokens {
                        btree.insert(token, row_id);
                    }
                }
                continue;
            }
            let old_key = row_index_key(old_row, table_meta, def)?;
            let new_key = row_index_key(new_row, table_meta, def)?;
            if old_key == new_key {
                continue;
            }
            if let Some(btree) = self.indexes.get_mut(&btree_key) {
                btree.remove(&old_key, row_id);
                btree.insert(new_key, row_id);
            }
        }
        Ok(())
    }

    fn validate_rename_table_pairs(&self, pairs: &[(String, String)]) -> Result<(), StorageError> {
        use std::collections::HashSet;
        let old_set: HashSet<&str> = pairs.iter().map(|(o, _)| o.as_str()).collect();
        if old_set.len() != pairs.len() {
            return Err(StorageError::Message(
                rusql_i18n::messages::sql_rename_duplicate_name(),
            ));
        }
        let new_set: HashSet<&str> = pairs.iter().map(|(_, n)| n.as_str()).collect();
        if new_set.len() != pairs.len() {
            return Err(StorageError::Message(
                rusql_i18n::messages::sql_rename_duplicate_name(),
            ));
        }
        for (old, new) in pairs {
            if !self.meta.contains_key(old) {
                return Err(StorageError::table_not_found(old));
            }
            if self.meta.contains_key(new) && !old_set.contains(new.as_str()) {
                return Err(StorageError::table_exists(new));
            }
        }
        Ok(())
    }

    fn apply_rename_table_pair(&mut self, old_name: &str, new_name: &str) {
        let mut meta = self.meta.remove(old_name).expect("rename validated");
        meta.name = new_name.to_string();
        self.meta.insert(new_name.to_string(), meta);
        if let Some(rows) = self.tables.remove(old_name) {
            self.tables.insert(new_name.to_string(), rows);
        }
        for idx in &mut self.index_meta {
            if idx.table == old_name {
                idx.table = new_name.to_string();
            }
        }
        let old_indexes: Vec<_> = self
            .indexes
            .keys()
            .filter(|(t, _)| t == old_name)
            .cloned()
            .collect();
        for (t, n) in old_indexes {
            if let Some(btree) = self.indexes.remove(&(t, n.clone())) {
                self.indexes.insert((new_name.to_string(), n), btree);
            }
        }
    }
}

fn column_default_fill(column: &rusql_core::ColumnDef) -> String {
    let Some(def) = &column.default else {
        return String::new();
    };
    let text = def.expression_sql.trim();
    if text.eq_ignore_ascii_case("null") {
        return String::new();
    }
    if text.len() >= 2
        && ((text.starts_with('\'') && text.ends_with('\''))
            || (text.starts_with('"') && text.ends_with('"')))
    {
        return text[1..text.len() - 1].replace("''", "'");
    }
    text.to_string()
}

impl StorageEngine for HeapEngine {
    fn create_table(&mut self, meta: TableMeta) -> Result<(), StorageError> {
        if !self.databases.contains_key(&meta.schema) {
            return Err(StorageError::database_not_found(&meta.schema));
        }
        let key = Self::meta_key(&meta);
        if self.meta.contains_key(&key) {
            return Err(StorageError::Message(format!(
                "table '{}' already exists",
                meta.name
            )));
        }
        self.meta.insert(key.clone(), meta.clone());
        if meta.range_partition.is_some() {
            for pkey in self.partition_data_keys(&key)? {
                self.tables.entry(pkey).or_default();
            }
        } else {
            self.tables.entry(key.clone()).or_default();
            self.ensure_primary_index(&key)?;
        }
        Ok(())
    }

    fn insert(&mut self, table: &str, row: Row) -> Result<(), StorageError> {
        if !self.meta.contains_key(table) {
            return Err(StorageError::table_not_found(table));
        }
        let meta = self.meta.get(table).cloned().unwrap();
        let target = if meta.range_partition.is_some() {
            let part = partition_range::resolve_partition_for_row(&meta, &row)?;
            partition_range::partition_heap_key(table, &part)
        } else {
            table.to_string()
        };
        let row_id = self
            .tables
            .get(&target)
            .map(|t| t.len() as u64)
            .unwrap_or(0);
        self.tables.entry(target).or_default().push(row.clone());
        if meta.range_partition.is_none() {
            self.update_indexes_on_insert(table, &row, row_id);
        }
        Ok(())
    }

    fn scan(&self, table: &str) -> Result<Vec<Row>, StorageError> {
        if !self.meta.contains_key(table) {
            return Err(StorageError::table_not_found(table));
        }
        self.scan_heap(table, None)
    }

    fn scan_with_partition_prune(
        &self,
        table: &str,
        only_partitions: Option<&[String]>,
    ) -> Result<Vec<Row>, StorageError> {
        if !self.meta.contains_key(table) {
            return Err(StorageError::table_not_found(table));
        }
        self.scan_heap(table, only_partitions)
    }

    fn row_count_with_partition_prune(
        &self,
        table: &str,
        only_partitions: Option<&[String]>,
    ) -> Result<u64, StorageError> {
        if !self.meta.contains_key(table) {
            return Err(StorageError::table_not_found(table));
        }
        self.row_count_heap(table, only_partitions)
    }

    fn drop_table(&mut self, table: &str) -> Result<(), StorageError> {
        if self.meta.remove(table).is_none() {
            return Err(StorageError::table_not_found(table));
        }
        self.drop_partition_heaps(table);
        self.tables.remove(table);
        self.index_meta.retain(|d| d.table != table);
        self.indexes.retain(|(t, _), _| t != table);
        Ok(())
    }

    fn delete_rows(
        &mut self,
        table: &str,
        filter: Option<DeleteFilter>,
    ) -> Result<u64, StorageError> {
        if !self.meta.contains_key(table) {
            return Err(StorageError::table_not_found(table));
        }
        let table_meta = self.meta.get(table).unwrap().clone();
        let keys = self.partition_data_keys(table)?;
        let mut deleted = 0u64;
        for key in keys {
            let Some(rows) = self.tables.get_mut(&key) else {
                continue;
            };
            let before = rows.len();
            if let Some(f) = &filter {
                let col_idx = column_index(&table_meta, &f.column)?;
                rows.retain(|r| r.get(col_idx).map(|v| v != &f.value).unwrap_or(true));
            } else {
                rows.clear();
            }
            deleted += (before - rows.len()) as u64;
        }
        if table_meta.range_partition.is_none() {
            self.rebuild_indexes_for_table(table)?;
        }
        Ok(deleted)
    }

    fn update_rows(
        &mut self,
        table: &str,
        assignments: &[ColumnAssignment],
        filter: Option<DeleteFilter>,
    ) -> Result<u64, StorageError> {
        if !self.meta.contains_key(table) {
            return Err(StorageError::table_not_found(table));
        }
        if assignments.is_empty() {
            return Ok(0);
        }
        let table_meta = self.meta.get(table).unwrap().clone();
        if table_meta.range_partition.is_some() {
            return self.update_rows_partitioned(table, &table_meta, assignments, filter);
        }
        let mut col_indices = Vec::with_capacity(assignments.len());
        for a in assignments {
            col_indices.push((column_index(&table_meta, &a.column)?, a.value.clone()));
        }
        let touches_index = self.assignment_touches_index(table, assignments);

        if let Some(ref f) = filter {
            if let Some(row_ids) = self.row_ids_for_eq(table, &f.column, &f.value) {
                let mut pending: Vec<(u64, Row, Row)> = Vec::with_capacity(row_ids.len());
                {
                    let rows = self.tables.get(table).unwrap();
                    for row_id in row_ids {
                        let row = rows
                            .get(row_id as usize)
                            .ok_or_else(|| StorageError::Message("row id out of range".into()))?;
                        let mut new_row = row.clone();
                        for &(idx, ref val) in &col_indices {
                            if idx >= new_row.len() {
                                return Err(StorageError::Message(format!(
                                    "column index out of range for table '{table}'"
                                )));
                            }
                            new_row[idx] = val.clone();
                        }
                        pending.push((row_id, row.clone(), new_row));
                    }
                }
                let mut updated = 0u64;
                {
                    let rows = self.tables.get_mut(table).unwrap();
                    for (row_id, _, new_row) in &pending {
                        rows[*row_id as usize] = new_row.clone();
                        updated += 1;
                    }
                }
                if touches_index {
                    for (row_id, old_row, new_row) in &pending {
                        self.patch_indexes_for_row(table, *row_id, old_row, new_row)?;
                    }
                }
                return Ok(updated);
            }
        }

        let mut pending: Vec<(u64, Row, Row)> = Vec::new();
        {
            let rows = self.tables.get(table).unwrap();
            for (row_id, row) in rows.iter().enumerate() {
                let matches = match &filter {
                    None => true,
                    Some(f) => {
                        let idx = column_index(&table_meta, &f.column)?;
                        row.get(idx).map(|v| v == &f.value).unwrap_or(false)
                    }
                };
                if !matches {
                    continue;
                }
                let mut new_row = row.clone();
                for &(idx, ref val) in &col_indices {
                    if idx >= new_row.len() {
                        return Err(StorageError::Message(format!(
                            "column index out of range for table '{table}'"
                        )));
                    }
                    new_row[idx] = val.clone();
                }
                pending.push((row_id as u64, row.clone(), new_row));
            }
        }
        let mut updated = 0u64;
        {
            let rows = self.tables.get_mut(table).unwrap();
            for (row_id, _, new_row) in &pending {
                rows[*row_id as usize] = new_row.clone();
                updated += 1;
            }
        }
        if touches_index {
            for (row_id, old_row, new_row) in &pending {
                self.patch_indexes_for_row(table, *row_id, old_row, new_row)?;
            }
        }
        Ok(updated)
    }

    fn create_index(&mut self, meta: IndexMeta) -> Result<(), StorageError> {
        if !self.meta.contains_key(&meta.table) {
            return Err(StorageError::table_not_found(&meta.table));
        }
        let table_meta = self.meta.get(&meta.table).unwrap();
        if meta.is_functional() {
            if meta
                .functional_key
                .as_ref()
                .map_or(true, |s| s.trim().is_empty())
            {
                return Err(StorageError::Message(
                    rusql_i18n::messages::sql_functional_index_unsupported_expr(),
                ));
            }
        } else {
            for col in &meta.columns {
                column_index(table_meta, col)?;
            }
            if meta.columns.is_empty() {
                return Err(StorageError::Message(
                    "index requires at least one column".into(),
                ));
            }
        }
        let key = Self::index_key(&meta.table, &meta.name);
        if self.indexes.contains_key(&key) {
            return Err(StorageError::Message(format!(
                "index '{}' already exists on table '{}'",
                meta.name, meta.table
            )));
        }
        self.indexes.insert(key, BTreeSecondaryIndex::default());
        self.backfill_index(&meta)?;
        self.index_meta.push(meta);
        Ok(())
    }

    fn drop_index(
        &mut self,
        table: &str,
        index_name: &str,
        if_exists: bool,
    ) -> Result<(), StorageError> {
        if !self.meta.contains_key(table) {
            return Err(StorageError::table_not_found(table));
        }
        let key = Self::index_key(table, index_name);
        let pos = self
            .index_meta
            .iter()
            .position(|d| d.table == table && d.name.eq_ignore_ascii_case(index_name));
        let Some(pos) = pos else {
            if if_exists {
                return Ok(());
            }
            return Err(StorageError::Message(
                rusql_i18n::messages::sql_drop_index_not_found(index_name, table),
            ));
        };
        self.index_meta.remove(pos);
        self.indexes.remove(&key);
        Ok(())
    }

    fn validate_unique_index(&self, table: &str, index_name: &str) -> Result<(), StorageError> {
        let key = Self::index_key(table, index_name);
        let btree = self.indexes.get(&key).ok_or_else(|| {
            StorageError::Message(rusql_i18n::messages::sql_drop_index_not_found(
                index_name, table,
            ))
        })?;
        if let Some(dup_key) = btree.first_duplicate_key() {
            return Err(StorageError::Message(
                rusql_i18n::messages::sql_duplicate_entry(&dup_key, index_name),
            ));
        }
        Ok(())
    }

    fn scan_eq_prefix(
        &self,
        table: &str,
        eq: &[(&str, &str)],
    ) -> Result<Option<Vec<Row>>, StorageError> {
        if eq.is_empty() {
            return Ok(None);
        }
        let def = find_best_index(&self.index_meta, table, eq);
        let Some(def) = def else {
            return Ok(None);
        };
        let rows = self
            .tables
            .get(table)
            .ok_or_else(|| StorageError::table_not_found(table))?;
        let key = Self::index_key(table, &def.name);
        let btree = self
            .indexes
            .get(&key)
            .ok_or_else(|| StorageError::Message(format!("index '{}' missing", def.name)))?;
        let ids = if eq.len() == def.lookup_keys().len() {
            let values: Vec<String> = eq.iter().map(|(_, v)| (*v).to_string()).collect();
            let encoded = encode_index_key(&values);
            btree.lookup(&encoded).to_vec()
        } else {
            let (low, high) = prefix_range_bounds(eq[0].1);
            btree.range(&low, &high)
        };
        Ok(Some(collect_rows_by_ids(rows, &ids)))
    }

    fn scan_eq(
        &self,
        table: &str,
        column: &str,
        value: &str,
    ) -> Result<Option<Vec<Row>>, StorageError> {
        if let Some(rp) = self.range_partition_meta(table) {
            if let Some(parts) = rp.prune_for_eq(column, value) {
                let table_meta = self.meta.get(table).unwrap();
                let col_idx = column_index(table_meta, column)?;
                let rows = self.scan_heap(table, Some(&parts))?;
                let filtered: Vec<Row> = rows
                    .into_iter()
                    .filter(|r| r.get(col_idx).map(|v| v == value).unwrap_or(false))
                    .collect();
                return Ok(Some(filtered));
            }
        }
        self.scan_eq_prefix(table, &[(column, value)])
    }

    fn scan_range(
        &self,
        table: &str,
        column: &str,
        low: &str,
        high: &str,
    ) -> Result<Option<Vec<Row>>, StorageError> {
        let def = self.index_meta.iter().find(|d| {
            d.table == table
                && d.is_visible_to_planner()
                && !d.fulltext
                && d.columns
                    .first()
                    .is_some_and(|c| c.eq_ignore_ascii_case(column))
        });
        let Some(def) = def else {
            return Ok(None);
        };
        let rows = self
            .tables
            .get(table)
            .ok_or_else(|| StorageError::table_not_found(table))?;
        let key = Self::index_key(table, &def.name);
        let btree = self
            .indexes
            .get(&key)
            .ok_or_else(|| StorageError::Message(format!("index '{}' missing", def.name)))?;
        let ids = if def.columns.len() == 1 {
            btree.range(low, high)
        } else {
            let (low_key, high_key) = leading_between_bounds(low, high);
            btree.range(&low_key, &high_key)
        };
        Ok(Some(collect_rows_by_ids(rows, &ids)))
    }

    fn scan_index_ordered(
        &self,
        table: &str,
        column: &str,
        ascending: bool,
        offset: usize,
        limit: usize,
    ) -> Result<Option<Vec<Row>>, StorageError> {
        let def = self.index_def_for_column(table, column);
        let Some(def) = def else {
            return Ok(None);
        };
        let rows = self
            .tables
            .get(table)
            .ok_or_else(|| StorageError::table_not_found(table))?;
        let key = Self::index_key(table, &def.name);
        let btree = self
            .indexes
            .get(&key)
            .ok_or_else(|| StorageError::Message(format!("index '{}' missing", def.name)))?;
        let ids = btree.ordered_ids(ascending, offset, limit);
        Ok(Some(collect_rows_by_ids(rows, &ids)))
    }

    fn fulltext_search(
        &self,
        table: &str,
        columns: &[String],
        query: &FulltextBooleanQuery,
    ) -> Result<Option<Vec<Row>>, StorageError> {
        if !self.meta.contains_key(table) {
            return Err(StorageError::table_not_found(table));
        }
        let def = self.index_meta.iter().find(|d| {
            d.table == table && d.fulltext && fulltext_columns_match(&d.columns, columns)
        });
        let Some(def) = def else {
            return Ok(None);
        };
        let rows = self
            .tables
            .get(table)
            .ok_or_else(|| StorageError::table_not_found(table))?;
        let key = Self::index_key(table, &def.name);
        let Some(btree) = self.indexes.get(&key) else {
            return Ok(Some(Vec::new()));
        };
        let ids = matching_row_ids(|token| btree.lookup(token).to_vec(), query);
        Ok(Some(collect_rows_by_ids(rows, &ids)))
    }

    fn row_count(&self, table: &str) -> Result<u64, StorageError> {
        if !self.meta.contains_key(table) {
            return Err(StorageError::table_not_found(table));
        }
        self.row_count_heap(table, None)
    }

    fn table_names(&self) -> Vec<String> {
        self.meta.keys().cloned().collect()
    }

    fn table_names_in(&self, schema: &str) -> Vec<String> {
        let mut names: Vec<_> = self
            .meta
            .values()
            .filter(|m| m.schema == schema)
            .map(|m| m.name.clone())
            .collect();
        names.sort();
        names
    }

    fn list_databases(&self) -> Vec<String> {
        self.databases.keys().cloned().collect()
    }

    fn create_database_with_charset(
        &mut self,
        name: &str,
        character_set: Option<&str>,
        collation: Option<&str>,
    ) -> Result<(), StorageError> {
        if self.databases.contains_key(name) {
            return Err(StorageError::database_exists(name));
        }
        self.databases.insert(
            name.to_string(),
            DatabaseMeta {
                character_set: character_set.unwrap_or(DEFAULT_CHARSET).to_string(),
                collation: collation
                    .unwrap_or_else(|| DEFAULT_COLLATION.name())
                    .to_string(),
            },
        );
        Ok(())
    }

    fn database_charset_collation(&self, name: &str) -> Option<(String, String)> {
        self.databases
            .get(name)
            .map(|m| (m.character_set.clone(), m.collation.clone()))
    }

    fn drop_database(&mut self, name: &str) -> Result<(), StorageError> {
        if !self.databases.contains_key(name) {
            return Err(StorageError::database_not_found(name));
        }
        if name == DEFAULT_SCHEMA {
            return Err(StorageError::Message(format!(
                "cannot drop default database '{name}'"
            )));
        }
        let keys: Vec<String> = self
            .meta
            .iter()
            .filter(|(_, m)| m.schema == name)
            .map(|(key, _)| key.clone())
            .collect();
        for key in keys {
            StorageEngine::drop_table(self, &key)?;
        }
        self.databases.remove(name);
        Ok(())
    }

    fn index_metas(&self) -> Vec<IndexMeta> {
        self.index_meta.clone()
    }

    fn add_column(
        &mut self,
        table: &str,
        column: rusql_core::ColumnDef,
    ) -> Result<(), StorageError> {
        let meta = self
            .meta
            .get_mut(table)
            .ok_or_else(|| StorageError::table_not_found(table))?;
        if meta
            .columns
            .iter()
            .any(|c| c.name.eq_ignore_ascii_case(&column.name))
        {
            return Err(StorageError::Message(format!(
                "duplicate column '{}'",
                column.name
            )));
        }
        let auto_increment = column.auto_increment;
        let fill = column_default_fill(&column);
        meta.columns.push(column);
        if let Some(rows) = self.tables.get_mut(table) {
            if auto_increment {
                for (index, row) in rows.iter_mut().enumerate() {
                    row.push((index as u64 + 1).to_string());
                }
                meta.auto_increment_next = Some(rows.len() as u64 + 1);
            } else {
                for row in rows.iter_mut() {
                    row.push(fill.clone());
                }
            }
        } else if auto_increment {
            meta.auto_increment_next = Some(1);
        }
        Ok(())
    }

    fn move_column(
        &mut self,
        table: &str,
        column: &str,
        position: usize,
    ) -> Result<(), StorageError> {
        let meta = self
            .meta
            .get_mut(table)
            .ok_or_else(|| StorageError::table_not_found(table))?;
        let from = meta
            .columns
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(column))
            .ok_or_else(|| StorageError::Message(format!("unknown column '{column}'")))?;
        if position >= meta.columns.len() {
            return Err(StorageError::Message(format!(
                "column position {position} is out of range"
            )));
        }
        if from == position {
            return Ok(());
        }
        let col = meta.columns.remove(from);
        meta.columns.insert(position, col);
        if let Some(rows) = self.tables.get_mut(table) {
            for row in rows.iter_mut() {
                if from < row.len() {
                    let value = row.remove(from);
                    let dest = position.min(row.len());
                    row.insert(dest, value);
                }
            }
        }
        Ok(())
    }

    fn set_auto_increment(&mut self, table: &str, next: u64) -> Result<(), StorageError> {
        let meta = self
            .meta
            .get_mut(table)
            .ok_or_else(|| StorageError::table_not_found(table))?;
        meta.auto_increment_next = Some(next);
        Ok(())
    }

    fn store_table_stats(&mut self, table: &str, stats: TableStats) -> Result<(), StorageError> {
        let meta = self
            .meta
            .get_mut(table)
            .ok_or_else(|| StorageError::table_not_found(table))?;
        meta.table_stats = Some(stats);
        Ok(())
    }

    fn table_meta(&self, table: &str) -> Option<TableMeta> {
        self.meta.get(table).cloned()
    }

    fn drop_column(
        &mut self,
        table: &str,
        column: &str,
        if_exists: bool,
    ) -> Result<(), StorageError> {
        let meta = self
            .meta
            .get_mut(table)
            .ok_or_else(|| StorageError::table_not_found(table))?;
        let Some(idx) = meta
            .columns
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(column))
        else {
            if if_exists {
                return Ok(());
            }
            return Err(StorageError::Message(format!(
                "column '{column}' not found"
            )));
        };
        meta.columns.remove(idx);
        if let Some(rows) = self.tables.get_mut(table) {
            for row in rows.iter_mut() {
                if idx < row.len() {
                    row.remove(idx);
                }
            }
        }
        self.index_meta.retain(|d| {
            !(d.table == table && d.columns.iter().any(|c| c.eq_ignore_ascii_case(column)))
        });
        self.rebuild_indexes_for_table(table)
    }

    fn rename_column(
        &mut self,
        table: &str,
        old_name: &str,
        new_name: &str,
    ) -> Result<(), StorageError> {
        let meta = self
            .meta
            .get_mut(table)
            .ok_or_else(|| StorageError::table_not_found(table))?;
        if meta
            .columns
            .iter()
            .any(|c| c.name.eq_ignore_ascii_case(new_name))
        {
            return Err(StorageError::Message(format!(
                "duplicate column '{new_name}'"
            )));
        }
        let col = meta
            .columns
            .iter_mut()
            .find(|c| c.name.eq_ignore_ascii_case(old_name))
            .ok_or_else(|| StorageError::Message(format!("column '{old_name}' not found")))?;
        col.name = new_name.to_string();
        for idx in &mut self.index_meta {
            if idx.table == table {
                for col in &mut idx.columns {
                    if col.eq_ignore_ascii_case(old_name) {
                        *col = new_name.to_string();
                    }
                }
            }
        }
        Ok(())
    }

    fn modify_column(
        &mut self,
        table: &str,
        column: rusql_core::ColumnDef,
    ) -> Result<(), StorageError> {
        let meta = self
            .meta
            .get_mut(table)
            .ok_or_else(|| StorageError::table_not_found(table))?;
        let col = meta
            .columns
            .iter_mut()
            .find(|c| c.name.eq_ignore_ascii_case(&column.name))
            .ok_or_else(|| StorageError::Message(format!("column '{}' not found", column.name)))?;
        *col = column;
        Ok(())
    }

    fn rename_table(&mut self, old_name: &str, new_name: &str) -> Result<(), StorageError> {
        let pair = [(old_name.to_string(), new_name.to_string())];
        self.validate_rename_table_pairs(&pair)?;
        self.apply_rename_table_pair(old_name, new_name);
        Ok(())
    }

    fn rename_tables(&mut self, pairs: &[(String, String)]) -> Result<(), StorageError> {
        if pairs.is_empty() {
            return Ok(());
        }
        self.validate_rename_table_pairs(pairs)?;
        let mapping: HashMap<String, String> = pairs.iter().cloned().collect();
        let mut staged: Vec<(String, TableMeta, Option<Vec<Row>>)> =
            Vec::with_capacity(pairs.len());
        for (old, new) in pairs {
            let mut meta = self.meta.remove(old).expect("rename validated");
            let rows = self.tables.remove(old);
            meta.name = new.clone();
            staged.push((new.clone(), meta, rows));
        }
        for (new, meta, rows) in staged {
            self.meta.insert(new.clone(), meta);
            if let Some(rows) = rows {
                self.tables.insert(new, rows);
            }
        }
        for idx in &mut self.index_meta {
            if let Some(new) = mapping.get(&idx.table) {
                idx.table = new.clone();
            }
        }
        let index_moves: Vec<_> = self
            .indexes
            .keys()
            .filter_map(|(t, n)| {
                mapping
                    .get(t)
                    .map(|new_t| (t.clone(), n.clone(), new_t.clone()))
            })
            .collect();
        for (old_t, n, new_t) in index_moves {
            if let Some(btree) = self.indexes.remove(&(old_t, n.clone())) {
                self.indexes.insert((new_t, n), btree);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusql_core::ColumnDef;

    #[test]
    fn generated_column_catalog_persisted() {
        use rusql_core::VirtualGeneratedColumn;
        let mut engine = HeapEngine::new();
        let mut gen_col = ColumnDef::new("g", "INT");
        gen_col.virtual_generated = Some(VirtualGeneratedColumn {
            expression_sql: "n + 1".into(),
        });
        engine
            .create_table(TableMeta {
                name: "gen_t".into(),
                schema: "rusql".into(),
                columns: vec![ColumnDef::new("id", "INT"), gen_col],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
        let meta = engine
            .table_metas()
            .into_iter()
            .find(|m| m.name == "gen_t")
            .unwrap();
        assert_eq!(
            meta.columns[1]
                .virtual_generated
                .as_ref()
                .unwrap()
                .expression_sql,
            "n + 1"
        );
    }

    #[test]
    fn heap_insert_and_scan() {
        let mut engine = HeapEngine::new();
        engine
            .create_table(TableMeta {
                name: "t".into(),
                schema: "rusql".into(),
                columns: vec![ColumnDef::new("id", "INT")],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
        engine.insert("t", vec!["1".into()]).unwrap();
        assert_eq!(engine.scan("t").unwrap().len(), 1);
    }

    #[test]
    fn composite_index_lookup() {
        let mut engine = HeapEngine::new();
        engine
            .create_table(TableMeta {
                name: "t".into(),
                schema: "rusql".into(),
                columns: vec![
                    ColumnDef::new("a", "INT"),
                    ColumnDef::new("b", "INT"),
                    ColumnDef::new("v", "INT"),
                ],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
        engine
            .insert("t", vec!["1".into(), "1".into(), "10".into()])
            .unwrap();
        engine
            .insert("t", vec!["1".into(), "2".into(), "20".into()])
            .unwrap();
        engine
            .insert("t", vec!["2".into(), "1".into(), "30".into()])
            .unwrap();
        engine
            .create_index(IndexMeta {
                name: "idx_ab".into(),
                table: "t".into(),
                columns: vec!["a".into(), "b".into()],
                invisible: false,
                functional_key: None,
                fulltext: false,
                comment: String::new(),
            })
            .unwrap();
        let rows = engine
            .scan_eq_prefix("t", &[("a", "1"), ("b", "2")])
            .unwrap()
            .unwrap();
        assert_eq!(
            rows,
            vec![vec!["1".to_string(), "2".to_string(), "20".to_string()]]
        );
        let prefix = engine.scan_eq_prefix("t", &[("a", "1")]).unwrap().unwrap();
        assert_eq!(prefix.len(), 2);
    }

    #[test]
    fn index_point_lookup() {
        let mut engine = HeapEngine::new();
        engine
            .create_table(TableMeta {
                name: "t".into(),
                schema: "rusql".into(),
                columns: vec![
                    ColumnDef::new("id", "INT"),
                    ColumnDef::new("name", "VARCHAR"),
                ],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
        engine
            .insert("t", vec!["1".into(), "alice".into()])
            .unwrap();
        engine.insert("t", vec!["2".into(), "bob".into()]).unwrap();
        engine
            .create_index(IndexMeta {
                name: "idx_id".into(),
                table: "t".into(),
                columns: vec!["id".into()],
                invisible: false,
                functional_key: None,
                fulltext: false,
                comment: String::new(),
            })
            .unwrap();
        let rows = engine.scan_eq("t", "id", "2").unwrap().unwrap();
        assert_eq!(rows, vec![vec!["2".to_string(), "bob".to_string()]]);
    }

    #[test]
    fn heap_add_column_extends_rows() {
        let mut engine = HeapEngine::new();
        engine
            .create_table(TableMeta {
                name: "t".into(),
                schema: "rusql".into(),
                columns: vec![ColumnDef::new("id", "INT")],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
        engine.insert("t", vec!["1".into()]).unwrap();
        engine
            .add_column("t", ColumnDef::new("note", "VARCHAR(16)"))
            .unwrap();
        let rows = engine.scan("t").unwrap();
        assert_eq!(rows, vec![vec!["1".to_string(), String::new()]]);
        let meta = engine.table_metas().into_iter().next().unwrap();
        assert_eq!(meta.columns.len(), 2);
    }

    #[test]
    fn drop_and_delete_rows() {
        let mut engine = HeapEngine::new();
        engine
            .create_table(TableMeta {
                name: "t".into(),
                schema: "rusql".into(),
                columns: vec![ColumnDef::new("id", "INT")],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
        engine.insert("t", vec!["1".into()]).unwrap();
        engine.insert("t", vec!["2".into()]).unwrap();
        let n = engine
            .delete_rows(
                "t",
                Some(DeleteFilter {
                    column: "id".into(),
                    value: "1".into(),
                }),
            )
            .unwrap();
        assert_eq!(n, 1);
        assert_eq!(engine.scan("t").unwrap(), vec![vec!["2".to_string()]]);
        engine.drop_table("t").unwrap();
        assert!(engine.scan("t").is_err());
    }

    #[test]
    fn scan_index_ordered_with_limit() {
        let mut engine = HeapEngine::new();
        engine
            .create_table(TableMeta {
                name: "bench_t".into(),
                schema: "rusql".into(),
                columns: vec![
                    ColumnDef::new("id", "INT"),
                    ColumnDef::new("k", "INT"),
                    ColumnDef::new("name", "VARCHAR(32)"),
                ],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
        for i in 0..20 {
            engine
                .insert(
                    "bench_t",
                    vec![i.to_string(), (19 - i).to_string(), format!("n{i}")],
                )
                .unwrap();
        }
        engine
            .create_index(IndexMeta {
                name: "idx_bench_k".into(),
                table: "bench_t".into(),
                columns: vec!["k".into()],
                invisible: false,
                functional_key: None,
                fulltext: false,
                comment: String::new(),
            })
            .unwrap();
        let rows = engine
            .scan_index_ordered("bench_t", "k", true, 0, 5)
            .unwrap()
            .unwrap();
        assert_eq!(rows.len(), 5);
        let ks: Vec<_> = rows.iter().map(|r| r[1].as_str()).collect();
        // MVP compares index keys as strings (same as apply_order_by).
        assert_eq!(ks, vec!["0", "1", "10", "11", "12"]);
        let rows = engine
            .scan_index_ordered("bench_t", "k", false, 0, 3)
            .unwrap()
            .unwrap();
        let ks: Vec<_> = rows.iter().map(|r| r[1].as_str()).collect();
        assert_eq!(ks, vec!["9", "8", "7"]);
    }

    #[test]
    fn pk_update_without_index_rebuild() {
        let mut engine = HeapEngine::new();
        engine
            .create_table(TableMeta {
                name: "bench_t".into(),
                schema: "rusql".into(),
                columns: vec![
                    ColumnDef {
                        name: "id".into(),
                        data_type: "INT".into(),
                        nullable: false,
                        primary_key: true,
                        auto_increment: false,
                        collation: None,
                        virtual_generated: None,
                        default: None,
                        invisible: false,
                        comment: None,
                    },
                    ColumnDef::new("k", "INT"),
                    ColumnDef::new("name", "VARCHAR(32)"),
                ],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
        for i in 0..10 {
            engine
                .insert(
                    "bench_t",
                    vec![i.to_string(), i.to_string(), format!("n{i}")],
                )
                .unwrap();
        }
        engine
            .create_index(IndexMeta {
                name: "idx_bench_k".into(),
                table: "bench_t".into(),
                columns: vec!["k".into()],
                invisible: false,
                functional_key: None,
                fulltext: false,
                comment: String::new(),
            })
            .unwrap();
        let n = engine
            .update_rows(
                "bench_t",
                &[ColumnAssignment {
                    column: "name".into(),
                    value: "u".into(),
                    use_column_default: false,
                }],
                Some(DeleteFilter {
                    column: "id".into(),
                    value: "5".into(),
                }),
            )
            .unwrap();
        assert_eq!(n, 1);
        let row = engine.scan_eq("bench_t", "id", "5").unwrap().unwrap();
        assert_eq!(row[0][2], "u");
        let by_k = engine.scan_eq("bench_t", "k", "5").unwrap().unwrap();
        assert_eq!(by_k[0][2], "u");
    }

    #[test]
    fn functional_index_point_lookup() {
        let mut engine = HeapEngine::new();
        engine
            .create_table(TableMeta {
                name: "t".into(),
                schema: "rusql".into(),
                columns: vec![ColumnDef::new("id", "INT"), ColumnDef::new("n", "INT")],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
        engine
            .create_index(IndexMeta {
                name: "idx_n1".into(),
                table: "t".into(),
                columns: Vec::new(),
                invisible: false,
                functional_key: Some("n + 1".into()),
                fulltext: false,
                comment: String::new(),
            })
            .unwrap();
        engine.insert("t", vec!["1".into(), "1".into()]).unwrap();
        engine.insert("t", vec!["2".into(), "5".into()]).unwrap();
        let rows = engine
            .scan_eq_prefix("t", &[("n + 1", "2")])
            .unwrap()
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][1], "1");
    }

    #[test]
    fn create_database_stores_charset_collation_and_defaults() {
        let mut engine = HeapEngine::new();
        StorageEngine::create_database(&mut engine, "plain_db").unwrap();
        assert_eq!(
            engine
                .database_charset_collation("plain_db")
                .as_ref()
                .map(|(a, b)| (a.as_str(), b.as_str())),
            Some(("utf8mb4", "utf8mb4_unicode_ci"))
        );
        engine
            .create_database_with_charset("gap_cs", Some("utf8mb4"), Some("utf8mb4_0900_ai_ci"))
            .unwrap();
        assert_eq!(
            engine
                .database_charset_collation("gap_cs")
                .as_ref()
                .map(|(a, b)| (a.as_str(), b.as_str())),
            Some(("utf8mb4", "utf8mb4_0900_ai_ci"))
        );
        assert_eq!(
            engine
                .database_charset_collation("rusql")
                .as_ref()
                .map(|(a, b)| (a.as_str(), b.as_str())),
            Some(("utf8mb4", "utf8mb4_unicode_ci"))
        );
        assert!(StorageEngine::create_database(&mut engine, "plain_db").is_err());
    }

    #[test]
    fn rename_table_swap_two_tables() {
        let mut engine = HeapEngine::new();
        for (name, val) in [("t1", "a"), ("t2", "b")] {
            engine
                .create_table(TableMeta {
                    name: name.into(),
                    schema: "rusql".into(),
                    columns: vec![
                        ColumnDef::new("id", "INT"),
                        ColumnDef::new("v", "VARCHAR(8)"),
                    ],
                    auto_increment_next: None,
                    ..Default::default()
                })
                .unwrap();
            engine.insert(name, vec!["1".into(), val.into()]).unwrap();
        }
        engine
            .rename_tables(&[("t1".into(), "t1_old".into()), ("t2".into(), "t1".into())])
            .unwrap();
        assert!(!engine.meta.contains_key("t2"));
        assert_eq!(
            engine.scan("t1").unwrap()[0][1],
            "b",
            "t1 should hold former t2 row"
        );
        assert_eq!(engine.scan("t1_old").unwrap()[0][1], "a");
    }

    #[test]
    fn fulltext_index_filters_plus_word_and_tracks_writes() {
        let mut engine = HeapEngine::new();
        engine
            .create_table(TableMeta {
                name: "t".into(),
                schema: "rusql".into(),
                columns: vec![
                    ColumnDef::new("id", "INT"),
                    ColumnDef::new("body", "VARCHAR"),
                ],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
        engine
            .insert("t", vec!["1".into(), "foo bar".into()])
            .unwrap();
        engine
            .insert("t", vec!["2".into(), "baz qux".into()])
            .unwrap();
        let query = parse_boolean_query("+foo").unwrap();
        assert!(engine
            .fulltext_search("t", &["body".into()], &query)
            .unwrap()
            .is_none());
        let mut meta = IndexMeta::new("ft_body", "t", vec!["body".into()]);
        meta.fulltext = true;
        engine.create_index(meta).unwrap();
        let hits = engine
            .fulltext_search("t", &["body".into()], &query)
            .unwrap()
            .unwrap();
        assert_eq!(hits, vec![vec!["1".to_string(), "foo bar".to_string()]]);
        engine
            .insert("t", vec!["3".into(), "Foo again".into()])
            .unwrap();
        let hits = engine
            .fulltext_search("t", &["body".into()], &query)
            .unwrap()
            .unwrap();
        assert_eq!(hits.len(), 2);
        engine
            .update_rows(
                "t",
                &[ColumnAssignment {
                    column: "body".into(),
                    value: "nope".into(),
                    use_column_default: false,
                }],
                Some(DeleteFilter {
                    column: "id".into(),
                    value: "1".into(),
                }),
            )
            .unwrap();
        let hits = engine
            .fulltext_search("t", &["body".into()], &query)
            .unwrap()
            .unwrap();
        assert_eq!(hits, vec![vec!["3".to_string(), "Foo again".to_string()]]);
        engine
            .delete_rows(
                "t",
                Some(DeleteFilter {
                    column: "id".into(),
                    value: "3".into(),
                }),
            )
            .unwrap();
        let hits = engine
            .fulltext_search("t", &["body".into()], &query)
            .unwrap()
            .unwrap();
        assert!(hits.is_empty());
        let excluded = parse_boolean_query("+foo -again").unwrap();
        engine
            .insert("t", vec!["4".into(), "foo again".into()])
            .unwrap();
        let hits = engine
            .fulltext_search("t", &["body".into()], &excluded)
            .unwrap()
            .unwrap();
        assert!(hits.is_empty());
    }
}
