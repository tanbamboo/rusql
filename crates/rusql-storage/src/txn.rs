//! Transaction overlay — uncommitted writes isolated per connection.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use rusql_core::{table_storage_key, IndexMeta, TableMeta, DEFAULT_SCHEMA};

use crate::{
    ColumnAssignment, DeleteFilter, HeapEngine, PersistentEngine, Row, StorageEngine, StorageError,
    WalRecord,
};

/// Engine isolation for explicit transactions (M158, M159).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TxIsolationLevel {
    /// Pinned MVCC snapshot for the transaction (MySQL REPEATABLE READ default).
    #[default]
    RepeatableRead,
    /// Fresh committed reads at each statement boundary.
    ReadCommitted,
    /// REPEATABLE READ snapshot plus implicit row locks on plain `SELECT` (M159 MVP; not gap locks).
    Serializable,
}

/// Overlay clone captured by `SAVEPOINT`.
#[derive(Debug, Clone)]
struct SavepointSnapshot {
    overlay: HeapEngine,
    touched: HashSet<String>,
    pending: Vec<WalRecord>,
    snapshot: HashMap<String, Vec<Row>>,
}

/// Per-connection uncommitted state.
#[derive(Debug, Default)]
pub struct TransactionState {
    overlay: HeapEngine,
    touched: HashSet<String>,
    pending: Vec<WalRecord>,
    /// Pinned committed rows per table (lazy snapshot on first read in this txn).
    snapshot: RwLock<HashMap<String, Vec<Row>>>,
    /// Named savepoints in creation order (same name replaces the previous entry).
    savepoints: Vec<(String, SavepointSnapshot)>,
    isolation: TxIsolationLevel,
}

impl TransactionState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_isolation(isolation: TxIsolationLevel) -> Self {
        Self {
            isolation,
            ..Self::default()
        }
    }

    pub fn isolation(&self) -> TxIsolationLevel {
        self.isolation
    }

    /// READ COMMITTED: drop pinned base rows so the next read sees latest commits.
    pub fn begin_statement(&mut self) {
        if self.isolation == TxIsolationLevel::ReadCommitted {
            self.snapshot.write().unwrap().clear();
        }
    }

    pub fn pending_records(&self) -> &[WalRecord] {
        &self.pending
    }

    pub fn clear(&mut self) {
        self.overlay = HeapEngine::new();
        self.touched.clear();
        self.pending.clear();
        self.snapshot.write().unwrap().clear();
        self.savepoints.clear();
    }

    fn capture_snapshot(&self) -> SavepointSnapshot {
        SavepointSnapshot {
            overlay: self.overlay.clone(),
            touched: self.touched.clone(),
            pending: self.pending.clone(),
            snapshot: self.snapshot.read().unwrap().clone(),
        }
    }

    fn restore_snapshot(&mut self, snap: SavepointSnapshot) {
        self.overlay = snap.overlay;
        self.touched = snap.touched;
        self.pending = snap.pending;
        *self.snapshot.write().unwrap() = snap.snapshot;
    }

    fn savepoint_index(&self, name: &str) -> Option<usize> {
        self.savepoints
            .iter()
            .rposition(|(n, _)| n.eq_ignore_ascii_case(name))
    }

    /// Create or replace a named savepoint of the current overlay.
    pub fn create_savepoint(&mut self, name: &str) {
        self.savepoints
            .retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        self.savepoints
            .push((name.to_string(), self.capture_snapshot()));
    }

    /// Restore overlay to `name`. Keeps that savepoint; drops later ones.
    /// Returns `false` if the name is unknown.
    pub fn rollback_to_savepoint(&mut self, name: &str) -> bool {
        let Some(idx) = self.savepoint_index(name) else {
            return false;
        };
        let snap = self.savepoints[idx].1.clone();
        self.restore_snapshot(snap);
        self.savepoints.truncate(idx + 1);
        true
    }

    /// Drop `name` without restoring. Returns `false` if unknown.
    pub fn release_savepoint(&mut self, name: &str) -> bool {
        let Some(idx) = self.savepoint_index(name) else {
            return false;
        };
        self.savepoints.remove(idx);
        true
    }
}

/// Storage view: reads from overlay when touched, else base; writes go to overlay + pending WAL.
pub struct OverlayEngine<'a> {
    base: &'a PersistentEngine,
    txn: &'a mut TransactionState,
}

impl<'a> OverlayEngine<'a> {
    pub fn new(base: &'a PersistentEngine, txn: &'a mut TransactionState) -> Self {
        Self { base, txn }
    }

    fn ensure_table(&mut self, table: &str) -> Result<(), StorageError> {
        if self.txn.touched.contains(table) {
            return Ok(());
        }
        if self
            .txn
            .overlay
            .table_metas()
            .iter()
            .any(|m| m.name == table)
        {
            self.txn.touched.insert(table.to_string());
            return Ok(());
        }
        self.copy_base_table(table)?;
        if let Some(rows) = self.txn.snapshot.read().unwrap().get(table) {
            let _ = self.txn.overlay.delete_rows(table, None)?;
            for row in rows {
                self.txn.overlay.insert(table, row.clone())?;
            }
        }
        self.txn.touched.insert(table.to_string());
        Ok(())
    }

    /// The overlay heap starts with only the default schema. Copy the base schema
    /// before `create_table`, or `INSERT` after `BEGIN` reports an unknown database.
    fn ensure_overlay_database(&mut self, schema: &str) -> Result<(), StorageError> {
        if self
            .txn
            .overlay
            .list_databases()
            .iter()
            .any(|name| name == schema)
        {
            return Ok(());
        }
        let (charset, collation) = self
            .base
            .database_charset_collation(schema)
            .unwrap_or_else(|| ("utf8mb4".to_string(), "utf8mb4_0900_ai_ci".to_string()));
        self.txn
            .overlay
            .create_database_with_charset(schema, Some(&charset), Some(&collation))
    }

    /// Copy committed table + indexes. `create_table` already adds PRIMARY, so skip those.
    fn copy_base_table(&mut self, table: &str) -> Result<(), StorageError> {
        let meta = self
            .base
            .table_metas()
            .into_iter()
            .find(|m| table_storage_key(&m.schema, &m.name) == table)
            .ok_or_else(|| StorageError::table_not_found(table))?;
        self.ensure_overlay_database(&meta.schema)?;
        self.txn.overlay.create_table(meta)?;
        for row in self.base.scan(table)? {
            self.txn.overlay.insert(table, row)?;
        }
        let existing: HashSet<(String, String)> = self
            .txn
            .overlay
            .index_metas()
            .iter()
            .map(|i| (i.table.clone(), i.name.clone()))
            .collect();
        for idx in self
            .base
            .index_metas()
            .into_iter()
            .filter(|i| i.table == table)
        {
            if existing.contains(&(idx.table.clone(), idx.name.clone())) {
                continue;
            }
            self.txn.overlay.create_index(idx)?;
        }
        Ok(())
    }

    fn snapshot_rows(&self, table: &str) -> Result<Vec<Row>, StorageError> {
        if let Some(rows) = self.txn.snapshot.read().unwrap().get(table) {
            return Ok(rows.clone());
        }
        let rows = self.base.scan(table)?;
        self.txn
            .snapshot
            .write()
            .unwrap()
            .insert(table.to_string(), rows.clone());
        Ok(rows)
    }

    fn push_pending(&mut self, record: WalRecord) {
        self.txn.pending.push(record);
    }
}

impl StorageEngine for OverlayEngine<'_> {
    fn create_table(&mut self, meta: TableMeta) -> Result<(), StorageError> {
        let key = table_storage_key(&meta.schema, &meta.name);
        self.push_pending(WalRecord::from_create(&meta));
        self.txn.overlay.create_table(meta)?;
        self.txn.touched.insert(key);
        Ok(())
    }

    fn insert(&mut self, table: &str, row: Row) -> Result<(), StorageError> {
        self.ensure_table(table)?;
        self.push_pending(WalRecord::from_insert(table, row.clone()));
        self.txn.overlay.insert(table, row)
    }

    fn scan(&self, table: &str) -> Result<Vec<Row>, StorageError> {
        if self.txn.touched.contains(table) {
            return self.txn.overlay.scan(table);
        }
        self.snapshot_rows(table)
    }

    fn scan_with_partition_prune(
        &self,
        table: &str,
        only_partitions: Option<&[String]>,
    ) -> Result<Vec<Row>, StorageError> {
        if only_partitions.is_none() {
            return self.scan(table);
        }
        if self.txn.touched.contains(table) {
            return self
                .txn
                .overlay
                .scan_with_partition_prune(table, only_partitions);
        }
        self.base.scan_with_partition_prune(table, only_partitions)
    }

    fn row_count_with_partition_prune(
        &self,
        table: &str,
        only_partitions: Option<&[String]>,
    ) -> Result<u64, StorageError> {
        if only_partitions.is_none() {
            return self.row_count(table);
        }
        if self.txn.touched.contains(table) {
            return self
                .txn
                .overlay
                .row_count_with_partition_prune(table, only_partitions);
        }
        self.base
            .row_count_with_partition_prune(table, only_partitions)
    }

    fn drop_table(&mut self, table: &str) -> Result<(), StorageError> {
        let in_base = self
            .base
            .table_metas()
            .iter()
            .any(|m| table_storage_key(&m.schema, &m.name) == table);
        let in_overlay = self
            .txn
            .overlay
            .table_metas()
            .iter()
            .any(|m| table_storage_key(&m.schema, &m.name) == table);
        if !in_base && !in_overlay {
            return Err(StorageError::table_not_found(table));
        }
        if in_base {
            self.ensure_table(table)?;
        }
        self.push_pending(WalRecord::from_drop_table(table));
        let _ = self.txn.overlay.drop_table(table);
        self.txn.touched.insert(table.to_string());
        Ok(())
    }

    fn delete_rows(
        &mut self,
        table: &str,
        filter: Option<DeleteFilter>,
    ) -> Result<u64, StorageError> {
        self.ensure_table(table)?;
        self.push_pending(WalRecord::from_delete(table, filter.as_ref()));
        self.txn.overlay.delete_rows(table, filter)
    }

    fn update_rows(
        &mut self,
        table: &str,
        assignments: &[ColumnAssignment],
        filter: Option<DeleteFilter>,
    ) -> Result<u64, StorageError> {
        self.ensure_table(table)?;
        self.push_pending(WalRecord::from_update(table, assignments, filter.as_ref()));
        self.txn.overlay.update_rows(table, assignments, filter)
    }

    fn create_index(&mut self, meta: IndexMeta) -> Result<(), StorageError> {
        self.ensure_table(&meta.table)?;
        self.push_pending(WalRecord::from_create_index(&meta));
        self.txn.overlay.create_index(meta)
    }

    fn drop_index(
        &mut self,
        table: &str,
        index_name: &str,
        if_exists: bool,
    ) -> Result<(), StorageError> {
        self.ensure_table(table)?;
        self.push_pending(WalRecord::DropIndex {
            table: table.to_string(),
            name: index_name.to_string(),
            if_exists,
        });
        self.txn.overlay.drop_index(table, index_name, if_exists)
    }

    fn validate_unique_index(&self, table: &str, index_name: &str) -> Result<(), StorageError> {
        if self.txn.touched.contains(table) {
            return self.txn.overlay.validate_unique_index(table, index_name);
        }
        self.base.validate_unique_index(table, index_name)
    }

    fn scan_eq_prefix(
        &self,
        table: &str,
        eq: &[(&str, &str)],
    ) -> Result<Option<Vec<Row>>, StorageError> {
        if self.txn.touched.contains(table) {
            return self.txn.overlay.scan_eq_prefix(table, eq);
        }
        self.base.scan_eq_prefix(table, eq)
    }

    fn scan_eq(
        &self,
        table: &str,
        column: &str,
        value: &str,
    ) -> Result<Option<Vec<Row>>, StorageError> {
        if self.txn.touched.contains(table) {
            return self.txn.overlay.scan_eq(table, column, value);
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
        if self.txn.touched.contains(table) {
            return self.txn.overlay.scan_range(table, column, low, high);
        }
        self.base.scan_range(table, column, low, high)
    }

    fn scan_index_ordered(
        &self,
        table: &str,
        column: &str,
        ascending: bool,
        offset: usize,
        limit: usize,
    ) -> Result<Option<Vec<Row>>, StorageError> {
        if self.txn.touched.contains(table) {
            return self
                .txn
                .overlay
                .scan_index_ordered(table, column, ascending, offset, limit);
        }
        self.base
            .scan_index_ordered(table, column, ascending, offset, limit)
    }

    fn fulltext_search(
        &self,
        table: &str,
        columns: &[String],
        query: &crate::FulltextBooleanQuery,
    ) -> Result<Option<Vec<Row>>, StorageError> {
        if self.txn.touched.contains(table) {
            return self.txn.overlay.fulltext_search(table, columns, query);
        }
        self.base.fulltext_search(table, columns, query)
    }

    fn row_count(&self, table: &str) -> Result<u64, StorageError> {
        if self.txn.touched.contains(table) {
            return self.txn.overlay.row_count(table);
        }
        self.base.row_count(table)
    }

    fn table_names(&self) -> Vec<String> {
        let mut names: HashSet<String> = self.base.table_names().into_iter().collect();
        for m in self.txn.overlay.table_metas() {
            names.insert(table_storage_key(&m.schema, &m.name));
        }
        for t in &self.txn.touched {
            if !self
                .txn
                .overlay
                .table_metas()
                .iter()
                .any(|m| table_storage_key(&m.schema, &m.name) == *t)
            {
                names.remove(t);
            }
        }
        let mut v: Vec<_> = names.into_iter().collect();
        v.sort();
        v
    }

    fn table_names_in(&self, schema: &str) -> Vec<String> {
        let mut names: HashSet<String> = self.base.table_names_in(schema).into_iter().collect();
        for m in self.txn.overlay.table_metas() {
            if m.schema == schema {
                names.insert(m.name.clone());
            }
        }
        for t in &self.txn.touched {
            let key_prefix_ok = if schema == DEFAULT_SCHEMA {
                !t.contains('.')
            } else {
                t.starts_with(&format!("{schema}."))
            };
            if key_prefix_ok
                && !self
                    .txn
                    .overlay
                    .table_metas()
                    .iter()
                    .any(|m| table_storage_key(&m.schema, &m.name) == *t)
            {
                let bare = t.rsplit_once('.').map(|(_, n)| n).unwrap_or(t.as_str());
                names.remove(bare);
            }
        }
        let mut v: Vec<_> = names.into_iter().collect();
        v.sort();
        v
    }

    fn list_databases(&self) -> Vec<String> {
        let mut dbs: HashSet<String> = self.base.list_databases().into_iter().collect();
        // Overlay may create databases via pending WAL; track via create_database on overlay.
        for name in self.txn.overlay.list_databases() {
            dbs.insert(name);
        }
        let mut v: Vec<_> = dbs.into_iter().collect();
        v.sort();
        v
    }

    fn create_database_with_charset(
        &mut self,
        name: &str,
        character_set: Option<&str>,
        collation: Option<&str>,
    ) -> Result<(), StorageError> {
        self.push_pending(WalRecord::from_create_database_with_charset(
            name,
            character_set,
            collation,
        ));
        StorageEngine::create_database_with_charset(
            &mut self.txn.overlay,
            name,
            character_set,
            collation,
        )
    }

    fn database_charset_collation(&self, name: &str) -> Option<(String, String)> {
        if name != DEFAULT_SCHEMA {
            if let Some(v) = StorageEngine::database_charset_collation(&self.txn.overlay, name) {
                return Some(v);
            }
        }
        StorageEngine::database_charset_collation(self.base, name)
            .or_else(|| StorageEngine::database_charset_collation(&self.txn.overlay, name))
    }

    fn drop_database(&mut self, name: &str) -> Result<(), StorageError> {
        self.push_pending(WalRecord::from_drop_database(name));
        StorageEngine::drop_database(&mut self.txn.overlay, name)
    }

    fn index_metas(&self) -> Vec<IndexMeta> {
        use std::collections::HashSet;
        let visible: HashSet<String> = self.table_names().into_iter().collect();
        let mut out = Vec::new();
        for idx in StorageEngine::index_metas(self.base) {
            if visible.contains(&idx.table) {
                out.push(idx);
            }
        }
        for idx in self.txn.overlay.index_metas() {
            if visible.contains(&idx.table)
                && !out
                    .iter()
                    .any(|m| m.table == idx.table && m.name == idx.name)
            {
                out.push(idx.clone());
            }
        }
        out.sort_by(|a, b| {
            (a.table.as_str(), a.name.as_str()).cmp(&(b.table.as_str(), b.name.as_str()))
        });
        out
    }

    fn add_column(
        &mut self,
        table: &str,
        column: rusql_core::ColumnDef,
    ) -> Result<(), StorageError> {
        self.ensure_table(table)?;
        self.push_pending(WalRecord::from_add_column(table, &column));
        self.txn.overlay.add_column(table, column)
    }

    fn move_column(
        &mut self,
        table: &str,
        column: &str,
        position: usize,
    ) -> Result<(), StorageError> {
        self.ensure_table(table)?;
        self.txn.overlay.move_column(table, column, position)
    }

    fn set_auto_increment(&mut self, table: &str, next: u64) -> Result<(), StorageError> {
        self.ensure_table(table)?;
        self.push_pending(WalRecord::from_set_auto_increment(table, next));
        self.txn.overlay.set_auto_increment(table, next)
    }

    fn store_table_stats(
        &mut self,
        table: &str,
        stats: rusql_core::TableStats,
    ) -> Result<(), StorageError> {
        self.ensure_table(table)?;
        self.push_pending(WalRecord::from_set_table_stats(table, &stats));
        self.txn.overlay.store_table_stats(table, stats)
    }

    fn table_meta(&self, table: &str) -> Option<TableMeta> {
        if self.txn.touched.contains(table) {
            self.txn.overlay.table_meta(table)
        } else {
            self.base.table_meta(table)
        }
    }

    fn drop_column(
        &mut self,
        table: &str,
        column: &str,
        if_exists: bool,
    ) -> Result<(), StorageError> {
        self.ensure_table(table)?;
        self.push_pending(WalRecord::from_drop_column(table, column, if_exists));
        self.txn.overlay.drop_column(table, column, if_exists)
    }

    fn rename_column(
        &mut self,
        table: &str,
        old_name: &str,
        new_name: &str,
    ) -> Result<(), StorageError> {
        self.ensure_table(table)?;
        self.push_pending(WalRecord::from_rename_column(table, old_name, new_name));
        self.txn.overlay.rename_column(table, old_name, new_name)
    }

    fn modify_column(
        &mut self,
        table: &str,
        column: rusql_core::ColumnDef,
    ) -> Result<(), StorageError> {
        self.ensure_table(table)?;
        self.push_pending(WalRecord::from_modify_column(table, &column));
        self.txn.overlay.modify_column(table, column)
    }

    fn rename_table(&mut self, old_name: &str, new_name: &str) -> Result<(), StorageError> {
        self.ensure_table(old_name)?;
        self.push_pending(WalRecord::from_rename_table(old_name, new_name));
        self.txn.overlay.rename_table(old_name, new_name)?;
        self.txn.touched.remove(old_name);
        self.txn.touched.insert(new_name.to_string());
        Ok(())
    }

    fn rename_tables(&mut self, pairs: &[(String, String)]) -> Result<(), StorageError> {
        for (old, _) in pairs {
            self.ensure_table(old)?;
        }
        for (old, new) in pairs {
            self.push_pending(WalRecord::from_rename_table(old, new));
        }
        self.txn.overlay.rename_tables(pairs)?;
        for (old, new) in pairs {
            self.txn.touched.remove(old.as_str());
            self.txn.touched.insert(new.clone());
        }
        Ok(())
    }

    fn binary_log_files(&self) -> Vec<(String, u64)> {
        self.base.binary_log_files()
    }

    fn binlog_events(
        &self,
        log_name: Option<&str>,
        from_pos: Option<u32>,
    ) -> Vec<crate::BinlogEventRow> {
        self.base.binlog_events(log_name, from_pos)
    }

    fn master_binlog_status(&self) -> Option<(String, u32)> {
        self.base.master_binlog_status()
    }

    fn gtid_executed(&self) -> String {
        self.base.gtid_executed()
    }

    fn replication_group_members(&self) -> Vec<crate::ReplicationGroupMember> {
        self.base.replication_group_members()
    }
}

/// One row or gap lock held by an open rusql transaction (M193).
///
/// These are rusql lock notes, not Oracle InnoDB mutex counters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TxnLockNote {
    Record {
        table: String,
        pk: String,
    },
    Gap {
        table: String,
        low: String,
        high: String,
    },
}

/// One explicit transaction visible to `SHOW ENGINE INNODB STATUS`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenTxn {
    pub connection_id: u64,
    pub trx_id: u64,
    pub locks: Vec<TxnLockNote>,
}

/// Open transactions for one server process (one instance per listener).
///
/// Tests run many servers in one process, so each server keeps its own
/// registry. Executor unit tests use the process default when none is installed.
pub struct OpenTxnRegistry {
    inner: Mutex<OpenTxnInner>,
}

struct OpenTxnInner {
    next_trx_id: u64,
    open: Vec<OpenTxn>,
}

impl Default for OpenTxnRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl OpenTxnRegistry {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(OpenTxnInner {
                next_trx_id: 1,
                open: Vec::new(),
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, OpenTxnInner> {
        self.inner.lock().unwrap_or_else(|err| err.into_inner())
    }

    /// Record an explicit transaction. A second begin keeps the existing id.
    pub fn begin(&self, connection_id: u64) -> u64 {
        let mut guard = self.lock();
        if let Some(existing) = guard
            .open
            .iter()
            .find(|txn| txn.connection_id == connection_id)
        {
            return existing.trx_id;
        }
        let trx_id = guard.next_trx_id;
        guard.next_trx_id = guard.next_trx_id.saturating_add(1);
        guard.open.push(OpenTxn {
            connection_id,
            trx_id,
            locks: Vec::new(),
        });
        trx_id
    }

    /// Drop the transaction and its lock notes.
    pub fn end(&self, connection_id: u64) {
        self.lock()
            .open
            .retain(|txn| txn.connection_id != connection_id);
    }

    /// Drop lock notes. The transaction line stays.
    pub fn clear_locks(&self, connection_id: u64) {
        if let Some(txn) = self
            .lock()
            .open
            .iter_mut()
            .find(|txn| txn.connection_id == connection_id)
        {
            txn.locks.clear();
        }
    }

    /// Append a lock note. No open transaction and duplicates are ignored.
    pub fn note_lock(&self, connection_id: u64, note: TxnLockNote) {
        let mut guard = self.lock();
        let Some(txn) = guard
            .open
            .iter_mut()
            .find(|txn| txn.connection_id == connection_id)
        else {
            return;
        };
        if txn.locks.iter().any(|existing| existing == &note) {
            return;
        }
        txn.locks.push(note);
    }

    /// Transactions in begin order.
    pub fn snapshot(&self) -> Vec<OpenTxn> {
        self.lock().open.clone()
    }
}

fn default_open_txn_registry() -> &'static Arc<OpenTxnRegistry> {
    static REGISTRY: OnceLock<Arc<OpenTxnRegistry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Arc::new(OpenTxnRegistry::new()))
}

thread_local! {
    static ACTIVE_OPEN_TXN_REGISTRY: RefCell<Option<Arc<OpenTxnRegistry>>> = const { RefCell::new(None) };
}

/// Install the server's transaction list for this thread (one command poll).
pub fn set_open_txn_registry(reg: Option<Arc<OpenTxnRegistry>>) {
    ACTIVE_OPEN_TXN_REGISTRY.with(|cell| *cell.borrow_mut() = reg);
}

fn active_open_txn_registry() -> Arc<OpenTxnRegistry> {
    ACTIVE_OPEN_TXN_REGISTRY
        .with(|cell| cell.borrow().clone())
        .unwrap_or_else(|| Arc::clone(default_open_txn_registry()))
}

/// Record an explicit transaction for `connection_id`. Returns its trx id.
/// A second begin for the same connection keeps the existing id.
pub fn begin_open_txn(connection_id: u64) -> u64 {
    active_open_txn_registry().begin(connection_id)
}

/// Drop the open transaction for `connection_id`, including its lock notes.
pub fn end_open_txn(connection_id: u64) {
    active_open_txn_registry().end(connection_id);
}

/// Drop lock notes for an open transaction. The transaction line stays.
pub fn clear_open_txn_locks(connection_id: u64) {
    active_open_txn_registry().clear_locks(connection_id);
}

/// Append a lock note when `connection_id` has an open transaction.
/// Duplicate notes and connections with no open transaction are ignored.
pub fn note_open_txn_lock(connection_id: u64, note: TxnLockNote) {
    active_open_txn_registry().note_lock(connection_id, note);
}

/// Snapshot of explicit transactions for the active server, in begin order.
pub fn open_txn_snapshot() -> Vec<OpenTxn> {
    active_open_txn_registry().snapshot()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusql_core::ColumnDef;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    static TXN_TEST_COUNTER: AtomicU32 = AtomicU32::new(0);

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let n = TXN_TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("rusql-txn-{name}-{n}"))
    }

    #[test]
    fn commit_persists_overlay_writes() {
        let dir = temp_dir("commit");
        let _ = std::fs::remove_dir_all(&dir);
        let mut base = PersistentEngine::open(&dir).unwrap();
        let mut txn = TransactionState::new();
        {
            let mut eng = OverlayEngine::new(&base, &mut txn);
            eng.create_table(TableMeta {
                name: "t".into(),
                schema: "rusql".into(),
                columns: vec![ColumnDef::new("id", "INT")],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
            eng.insert("t", vec!["1".into()]).unwrap();
        }
        base.commit_transaction(&txn.pending).unwrap();
        txn.clear();
        assert_eq!(base.scan("t").unwrap().len(), 1);
        drop(base);
        let reopened = PersistentEngine::open(&dir).unwrap();
        assert_eq!(reopened.scan("t").unwrap(), vec![vec!["1".to_string()]]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollback_does_not_append_wal() {
        let dir = temp_dir("rollback-wal");
        let _ = std::fs::remove_dir_all(&dir);
        let wal_path = dir.join("rusql.wal");
        let base = PersistentEngine::open(&dir).unwrap();
        let mut txn = TransactionState::new();
        {
            let mut eng = OverlayEngine::new(&base, &mut txn);
            eng.create_table(TableMeta {
                name: "t".into(),
                schema: "rusql".into(),
                columns: vec![ColumnDef::new("id", "INT")],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
            eng.insert("t", vec!["9".into()]).unwrap();
        }
        assert!(!txn.pending.is_empty());
        let wal_before = std::fs::read_to_string(&wal_path).unwrap_or_default();
        txn.clear();
        let wal_after = std::fs::read_to_string(&wal_path).unwrap_or_default();
        assert_eq!(
            wal_before, wal_after,
            "ROLLBACK must not append WAL records"
        );
        assert!(base.scan("t").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn overlay_insert_keeps_nondefault_schema() {
        let dir = temp_dir("shop-schema");
        let _ = std::fs::remove_dir_all(&dir);
        let mut base = PersistentEngine::open(&dir).unwrap();
        base.create_database_with_charset("shop", None, None)
            .unwrap();
        base.create_table(TableMeta {
            name: "products".into(),
            schema: "shop".into(),
            columns: vec![
                ColumnDef::new("id", "INT"),
                ColumnDef::new("name", "VARCHAR(64)"),
            ],
            auto_increment_next: None,
            ..Default::default()
        })
        .unwrap();
        base.insert("shop.products", vec!["1".into(), "apple".into()])
            .unwrap();
        let mut txn = TransactionState::new();
        {
            let mut eng = OverlayEngine::new(&base, &mut txn);
            eng.insert("shop.products", vec!["2".into(), "pear".into()])
                .unwrap();
        }
        base.commit_transaction(&txn.pending).unwrap();
        assert_eq!(base.scan("shop.products").unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_committed_sees_concurrent_commit_between_statements() {
        let dir = temp_dir("read-committed");
        let _ = std::fs::remove_dir_all(&dir);
        let mut base = PersistentEngine::open(&dir).unwrap();
        base.create_table(TableMeta {
            name: "t".into(),
            schema: "rusql".into(),
            columns: vec![ColumnDef::new("id", "INT")],
            auto_increment_next: None,
            ..Default::default()
        })
        .unwrap();
        base.insert("t", vec!["1".into()]).unwrap();

        let mut reader = TransactionState::with_isolation(TxIsolationLevel::ReadCommitted);
        {
            let eng = OverlayEngine::new(&base, &mut reader);
            assert_eq!(eng.scan("t").unwrap(), vec![vec!["1".to_string()]]);
        }

        let mut writer = TransactionState::new();
        {
            let mut eng = OverlayEngine::new(&base, &mut writer);
            eng.insert("t", vec!["2".into()]).unwrap();
        }
        base.commit_transaction(&writer.pending).unwrap();

        reader.begin_statement();
        let eng = OverlayEngine::new(&base, &mut reader);
        assert_eq!(
            eng.scan("t").unwrap(),
            vec![vec!["1".to_string()], vec!["2".to_string()]],
            "READ COMMITTED must see rows committed after the prior statement"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn snapshot_read_isolated_from_concurrent_commit() {
        let dir = temp_dir("snapshot");
        let _ = std::fs::remove_dir_all(&dir);
        let mut base = PersistentEngine::open(&dir).unwrap();
        base.create_table(TableMeta {
            name: "t".into(),
            schema: "rusql".into(),
            columns: vec![ColumnDef::new("id", "INT")],
            auto_increment_next: None,
            ..Default::default()
        })
        .unwrap();
        base.insert("t", vec!["1".into()]).unwrap();

        let mut reader = TransactionState::new();
        {
            let eng = OverlayEngine::new(&base, &mut reader);
            assert_eq!(eng.scan("t").unwrap(), vec![vec!["1".to_string()]]);
        }

        let mut writer = TransactionState::new();
        {
            let mut eng = OverlayEngine::new(&base, &mut writer);
            eng.update_rows(
                "t",
                &[ColumnAssignment {
                    column: "id".into(),
                    value: "2".into(),
                    use_column_default: false,
                }],
                None,
            )
            .unwrap();
        }
        base.commit_transaction(&writer.pending).unwrap();

        let eng = OverlayEngine::new(&base, &mut reader);
        assert_eq!(
            eng.scan("t").unwrap(),
            vec![vec!["1".to_string()]],
            "reader txn must keep pinned snapshot after writer commit"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn savepoint_rollback_restores_overlay_and_release_drops_name() {
        let dir = temp_dir("savepoint");
        let _ = std::fs::remove_dir_all(&dir);
        let base = PersistentEngine::open(&dir).unwrap();
        let mut txn = TransactionState::new();
        {
            let mut eng = OverlayEngine::new(&base, &mut txn);
            eng.create_table(TableMeta {
                name: "t".into(),
                schema: "rusql".into(),
                columns: vec![ColumnDef::new("id", "INT")],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
            eng.insert("t", vec!["1".into()]).unwrap();
        }
        txn.create_savepoint("gap_sp1");
        {
            let mut eng = OverlayEngine::new(&base, &mut txn);
            eng.insert("t", vec!["2".into()]).unwrap();
            assert_eq!(eng.scan("t").unwrap().len(), 2);
        }
        assert!(txn.rollback_to_savepoint("gap_sp1"));
        {
            let eng = OverlayEngine::new(&base, &mut txn);
            assert_eq!(
                eng.scan("t").unwrap(),
                vec![vec!["1".to_string()]],
                "ROLLBACK TO must undo inserts after the savepoint"
            );
        }
        assert!(
            txn.rollback_to_savepoint("gap_sp1"),
            "savepoint must remain after ROLLBACK TO"
        );
        txn.create_savepoint("gap_sp2");
        {
            let mut eng = OverlayEngine::new(&base, &mut txn);
            eng.insert("t", vec!["3".into()]).unwrap();
        }
        assert!(txn.rollback_to_savepoint("gap_sp1"));
        assert!(
            !txn.rollback_to_savepoint("gap_sp2"),
            "later savepoints must be dropped"
        );
        assert!(txn.release_savepoint("gap_sp1"));
        assert!(!txn.rollback_to_savepoint("gap_sp1"));
        txn.clear();
        assert!(
            !txn.rollback_to_savepoint("gap_sp1"),
            "COMMIT/ROLLBACK must not keep savepoints"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn savepoint_on_committed_primary_key_table() {
        let dir = temp_dir("savepoint-pk");
        let _ = std::fs::remove_dir_all(&dir);
        let mut base = PersistentEngine::open(&dir).unwrap();
        let mut pk = ColumnDef::new("id", "INT");
        pk.primary_key = true;
        pk.nullable = false;
        base.create_table(TableMeta {
            name: "gap_sp".into(),
            schema: "rusql".into(),
            columns: vec![pk],
            auto_increment_next: None,
            ..Default::default()
        })
        .unwrap();
        let mut txn = TransactionState::new();
        {
            let mut eng = OverlayEngine::new(&base, &mut txn);
            eng.insert("gap_sp", vec!["1".into()]).unwrap();
        }
        txn.create_savepoint("gap_sp1");
        {
            let mut eng = OverlayEngine::new(&base, &mut txn);
            eng.insert("gap_sp", vec!["2".into()]).unwrap();
        }
        assert!(txn.rollback_to_savepoint("gap_sp1"));
        {
            let eng = OverlayEngine::new(&base, &mut txn);
            assert_eq!(eng.scan("gap_sp").unwrap(), vec![vec!["1".to_string()]]);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn serializable_pins_snapshot_and_skips_read_committed_refresh() {
        let dir = temp_dir("serializable");
        let _ = std::fs::remove_dir_all(&dir);
        let mut base = PersistentEngine::open(&dir).unwrap();
        base.create_table(TableMeta {
            name: "t".into(),
            schema: "rusql".into(),
            columns: vec![ColumnDef::new("id", "INT")],
            auto_increment_next: None,
            ..Default::default()
        })
        .unwrap();
        base.insert("t", vec!["1".into()]).unwrap();

        let mut reader = TransactionState::with_isolation(TxIsolationLevel::Serializable);
        {
            let eng = OverlayEngine::new(&base, &mut reader);
            assert_eq!(eng.scan("t").unwrap(), vec![vec!["1".to_string()]]);
        }

        let mut writer = TransactionState::new();
        {
            let mut eng = OverlayEngine::new(&base, &mut writer);
            eng.insert("t", vec!["2".into()]).unwrap();
        }
        base.commit_transaction(&writer.pending).unwrap();

        reader.begin_statement();
        let eng = OverlayEngine::new(&base, &mut reader);
        assert_eq!(
            eng.scan("t").unwrap(),
            vec![vec!["1".to_string()]],
            "SERIALIZABLE must pin RR snapshot across statements (no RC refresh)"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_txn_snapshot_includes_connection_and_lock() {
        let conn = 919_193u64;
        end_open_txn(conn);
        assert!(open_txn_snapshot()
            .iter()
            .all(|txn| txn.connection_id != conn));
        let trx = begin_open_txn(conn);
        assert_eq!(begin_open_txn(conn), trx);
        note_open_txn_lock(
            conn,
            TxnLockNote::Record {
                table: "m193_reg".into(),
                pk: "1".into(),
            },
        );
        note_open_txn_lock(
            conn,
            TxnLockNote::Record {
                table: "m193_reg".into(),
                pk: "1".into(),
            },
        );
        note_open_txn_lock(
            7,
            TxnLockNote::Record {
                table: "other".into(),
                pk: "9".into(),
            },
        );
        let snap = open_txn_snapshot();
        let mine = snap.iter().find(|txn| txn.connection_id == conn).unwrap();
        assert_eq!(mine.trx_id, trx);
        assert_eq!(mine.locks.len(), 1);
        clear_open_txn_locks(conn);
        let cleared = open_txn_snapshot()
            .into_iter()
            .find(|txn| txn.connection_id == conn)
            .unwrap();
        assert!(cleared.locks.is_empty());
        end_open_txn(conn);
        assert!(open_txn_snapshot()
            .iter()
            .all(|txn| txn.connection_id != conn));
    }

    #[test]
    fn separate_open_txn_registries_do_not_share_locks() {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                set_open_txn_registry(None);
            }
        }
        let _reset = Reset;
        let first = Arc::new(OpenTxnRegistry::new());
        let second = Arc::new(OpenTxnRegistry::new());
        set_open_txn_registry(Some(Arc::clone(&first)));
        let trx = begin_open_txn(1);
        note_open_txn_lock(
            1,
            TxnLockNote::Record {
                table: "t".into(),
                pk: "1".into(),
            },
        );
        set_open_txn_registry(Some(Arc::clone(&second)));
        begin_open_txn(1);
        clear_open_txn_locks(1);
        assert!(open_txn_snapshot()
            .iter()
            .find(|txn| txn.connection_id == 1)
            .unwrap()
            .locks
            .is_empty());
        set_open_txn_registry(Some(first));
        let mine = open_txn_snapshot()
            .into_iter()
            .find(|txn| txn.connection_id == 1)
            .unwrap();
        assert_eq!(mine.trx_id, trx);
        assert_eq!(mine.locks.len(), 1);
        end_open_txn(1);
    }
}
