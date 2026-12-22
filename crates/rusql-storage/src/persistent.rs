//! Persistent heap engine with WAL backing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rusql_core::{table_storage_key, IndexMeta, TableMeta};

use crate::replica::ReplicaRole;
use crate::wal::{append_record, replay_into, sync_wal, WalRecord, WalSyncPolicy};
use crate::{ColumnAssignment, DeleteFilter, HeapEngine, Row, StorageEngine, StorageError};

/// Heap storage with append-only WAL persistence.
#[derive(Debug)]
pub struct PersistentEngine {
    heap: HeapEngine,
    data_dir: PathBuf,
    wal_path: PathBuf,
    wal_sync_policy: WalSyncPolicy,
    /// Prepared XA branches recovered from WAL (xid → pending DML).
    prepared_xa: HashMap<String, Vec<WalRecord>>,
    /// Manual promote / read-only fence (M177). Default is writable.
    role: ReplicaRole,
}

impl PersistentEngine {
    /// Open or create storage in `data_dir` and replay existing WAL (default durability).
    pub fn open(data_dir: impl AsRef<Path>) -> Result<Self, StorageError> {
        Self::open_with_policy(data_dir, WalSyncPolicy::default())
    }

    /// Open with an explicit WAL sync policy.
    pub fn open_with_policy(
        data_dir: impl AsRef<Path>,
        policy: WalSyncPolicy,
    ) -> Result<Self, StorageError> {
        let data_dir = data_dir.as_ref();
        std::fs::create_dir_all(data_dir)
            .map_err(|e| StorageError::Message(format!("data directory error: {e}")))?;
        let role = ReplicaRole::load(data_dir)?;
        let wal_path = data_dir.join("rusql.wal");
        let mut engine = Self {
            heap: HeapEngine::new(),
            data_dir: data_dir.to_path_buf(),
            wal_path,
            wal_sync_policy: policy,
            prepared_xa: HashMap::new(),
            role,
        };
        engine.replay()?;
        Ok(engine)
    }

    /// Data directory this engine opened (`gtid.json` lives here).
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// M200: fsync the WAL (when present), then copy this data directory into `dest`.
    ///
    /// Does not take a global lock. Concurrent writers may still tear the snapshot.
    pub fn clone_instance_to(&self, dest: &Path) -> Result<(), crate::CloneError> {
        if self.wal_path.exists() {
            crate::wal::sync_wal(&self.wal_path)?;
        }
        crate::clone_instance(&self.data_dir, dest)
    }

    /// Current persisted replica role (writable primary when the file is absent).
    pub fn replica_role(&self) -> ReplicaRole {
        self.role.clone()
    }

    /// `SET GLOBAL read_only`. `OFF` promotes (clears `super_read_only` too).
    pub fn set_replica_read_only(&mut self, on: bool) -> Result<(), StorageError> {
        let mut next = self.role.clone();
        next.set_read_only(on);
        next.save(&self.data_dir)?;
        self.role = next;
        Ok(())
    }

    /// `SET GLOBAL super_read_only`. `ON` also sets `read_only`.
    pub fn set_replica_super_read_only(&mut self, on: bool) -> Result<(), StorageError> {
        let mut next = self.role.clone();
        next.set_super_read_only(on);
        next.save(&self.data_dir)?;
        self.role = next;
        Ok(())
    }

    /// Promote this data directory to accept writes. Other directories are unchanged.
    pub fn promote_replica(&mut self) -> Result<(), StorageError> {
        self.set_replica_read_only(false)
    }

    fn replay(&mut self) -> Result<(), StorageError> {
        let heap = &mut self.heap;
        let prepared = &mut self.prepared_xa;
        replay_into(&self.wal_path, &mut |record| {
            replay_wal_record(heap, prepared, record)
        })
    }

    /// Prepared XA transaction ids (survives restart after PREPARE).
    pub fn prepared_xa_xids(&self) -> Vec<String> {
        let mut ids: Vec<_> = self.prepared_xa.keys().cloned().collect();
        ids.sort();
        ids
    }

    pub fn xa_is_prepared(&self, xid: &str) -> bool {
        self.prepared_xa.contains_key(xid)
    }

    /// Persist a prepared XA branch; DML becomes durable only after `xa_commit`.
    pub fn xa_prepare(&mut self, xid: &str, pending: &[WalRecord]) -> Result<(), StorageError> {
        if self.prepared_xa.contains_key(xid) {
            return Err(StorageError::Message(
                rusql_i18n::messages::storage_xa_duplicate_xid(xid),
            ));
        }
        let record = WalRecord::XaPrepare {
            xid: xid.to_string(),
            records: pending.to_vec(),
        };
        append_record(&self.wal_path, &record, true)?;
        self.prepared_xa.insert(xid.to_string(), pending.to_vec());
        Ok(())
    }

    /// Commit a prepared XA branch (applies pending DML to the heap).
    pub fn xa_commit(&mut self, xid: &str) -> Result<Vec<WalRecord>, StorageError> {
        let pending = self.prepared_xa.remove(xid).ok_or_else(|| {
            StorageError::Message(rusql_i18n::messages::storage_xa_not_exist(xid))
        })?;
        for record in &pending {
            apply_wal_record(&mut self.heap, record.clone())?;
        }
        append_record(
            &self.wal_path,
            &WalRecord::XaCommit {
                xid: xid.to_string(),
            },
            self.wal_sync_policy.sync_after_transaction(),
        )?;
        Ok(pending)
    }

    /// Drop a prepared XA branch without applying DML.
    pub fn xa_rollback(&mut self, xid: &str) -> Result<(), StorageError> {
        if self.prepared_xa.remove(xid).is_none() {
            return Err(StorageError::Message(
                rusql_i18n::messages::storage_xa_not_exist(xid),
            ));
        }
        append_record(
            &self.wal_path,
            &WalRecord::XaRollback {
                xid: xid.to_string(),
            },
            self.wal_sync_policy.sync_after_transaction(),
        )?;
        Ok(())
    }

    fn append_wal(&mut self, record: &WalRecord) -> Result<(), StorageError> {
        append_record(
            &self.wal_path,
            record,
            self.wal_sync_policy.sync_after_autocommit(),
        )
    }

    /// Copy committed table state into a heap (for transaction overlay).
    pub fn copy_table_into(
        &self,
        target: &mut HeapEngine,
        table: &str,
    ) -> Result<(), StorageError> {
        let meta = self
            .heap
            .table_metas()
            .into_iter()
            .find(|m| table_storage_key(&m.schema, &m.name) == table)
            .ok_or_else(|| StorageError::table_not_found(table))?;
        target.create_table(meta)?;
        for row in self.heap.scan(table)? {
            target.insert(table, row)?;
        }
        for idx in self
            .heap
            .index_metas()
            .iter()
            .filter(|i| i.table == table)
            .cloned()
        {
            target.create_index(idx)?;
        }
        Ok(())
    }

    /// Flush pending WAL records from a committed transaction.
    pub fn commit_transaction(&mut self, pending: &[WalRecord]) -> Result<(), StorageError> {
        for record in pending {
            append_record(&self.wal_path, record, false)?;
            apply_wal_record(&mut self.heap, record.clone())?;
        }
        if self.wal_sync_policy.sync_after_transaction() {
            sync_wal(&self.wal_path)?;
        }
        Ok(())
    }

    /// All table metadata (for seeding session catalog).
    pub fn table_metas(&self) -> Vec<TableMeta> {
        self.heap.table_metas()
    }

    pub fn list_databases(&self) -> Vec<String> {
        self.heap.list_databases()
    }
}

fn replay_wal_record(
    heap: &mut HeapEngine,
    prepared: &mut HashMap<String, Vec<WalRecord>>,
    record: WalRecord,
) -> Result<(), StorageError> {
    match record {
        WalRecord::XaPrepare { xid, records } => {
            prepared.insert(xid, records);
            Ok(())
        }
        WalRecord::XaCommit { xid } => {
            let pending = prepared.remove(&xid).ok_or_else(|| {
                StorageError::Message(format!("WAL XA commit for unknown xid '{xid}'"))
            })?;
            for r in pending {
                apply_wal_record(heap, r)?;
            }
            Ok(())
        }
        WalRecord::XaRollback { xid } => {
            prepared.remove(&xid);
            Ok(())
        }
        other => apply_wal_record(heap, other),
    }
}

/// Apply one WAL record to a heap engine (replay / commit).
pub fn apply_wal_record(heap: &mut HeapEngine, record: WalRecord) -> Result<(), StorageError> {
    match record {
        WalRecord::XaPrepare { .. } | WalRecord::XaCommit { .. } | WalRecord::XaRollback { .. } => {
            Err(StorageError::Message(
                "XA WAL records must be replayed via PersistentEngine".into(),
            ))
        }
        WalRecord::CreateDatabase {
            name,
            character_set,
            collation,
        } => StorageEngine::create_database_with_charset(
            heap,
            &name,
            character_set.as_deref(),
            collation.as_deref(),
        ),
        WalRecord::DropDatabase { name } => StorageEngine::drop_database(heap, &name),
        WalRecord::CreateTable {
            schema,
            name,
            columns,
            auto_increment_next,
            foreign_keys,
            check_constraints,
            range_partition,
        } => heap.create_table(TableMeta {
            name,
            schema,
            columns,
            auto_increment_next,
            foreign_keys,
            check_constraints,
            range_partition,
            table_stats: None,
            engine_name: None,
            temporary: false,
            comment: None,
        }),
        WalRecord::SetAutoIncrement { table, next } => heap.set_auto_increment(&table, next),
        WalRecord::SetTableStats { table, stats } => heap.store_table_stats(&table, stats),
        WalRecord::Insert { table, row } => heap.insert(&table, row),
        WalRecord::CreateIndex {
            name,
            table,
            columns,
            column,
            comment,
        } => {
            if column.as_deref() == Some(crate::wal::FULLTEXT_INDEX_WAL_MARKER) {
                return heap.create_index(IndexMeta {
                    name,
                    table,
                    columns,
                    invisible: false,
                    functional_key: None,
                    fulltext: true,
                    comment,
                });
            }
            if let Some(ref col) = column {
                if let Some(expr) = col.strip_prefix(crate::wal::FUNCTIONAL_INDEX_WAL_MARKER) {
                    return heap.create_index(IndexMeta {
                        name,
                        table,
                        columns: Vec::new(),
                        invisible: false,
                        functional_key: Some(expr.to_string()),
                        fulltext: false,
                        comment,
                    });
                }
            }
            let cols = if columns.is_empty() {
                vec![column.ok_or_else(|| {
                    StorageError::Message("invalid CREATE INDEX WAL record".into())
                })?]
            } else {
                columns
            };
            heap.create_index(IndexMeta {
                name,
                table,
                columns: cols,
                invisible: false,
                functional_key: None,
                fulltext: false,
                comment,
            })
        }
        WalRecord::DropTable { name } => heap.drop_table(&name),
        WalRecord::DeleteRows {
            table,
            column,
            value,
        } => {
            let filter = match (column, value) {
                (Some(c), Some(v)) => Some(DeleteFilter {
                    column: c,
                    value: v,
                }),
                (None, None) => None,
                _ => return Err(StorageError::Message("invalid DELETE WAL record".into())),
            };
            heap.delete_rows(&table, filter).map(|_| ())
        }
        WalRecord::UpdateRows {
            table,
            assignments,
            where_column,
            where_value,
        } => {
            let filter = match (where_column, where_value) {
                (Some(c), Some(v)) => Some(DeleteFilter {
                    column: c,
                    value: v,
                }),
                (None, None) => None,
                _ => return Err(StorageError::Message("invalid UPDATE WAL record".into())),
            };
            heap.update_rows(&table, &assignments, filter).map(|_| ())
        }
        WalRecord::AddColumn { table, column } => heap.add_column(&table, column),
        WalRecord::DropColumn {
            table,
            column,
            if_exists,
        } => heap.drop_column(&table, &column, if_exists),
        WalRecord::RenameColumn {
            table,
            old_name,
            new_name,
        } => heap.rename_column(&table, &old_name, &new_name),
        WalRecord::ModifyColumn { table, column } => heap.modify_column(&table, column),
        WalRecord::RenameTable { old_name, new_name } => heap.rename_table(&old_name, &new_name),
        WalRecord::DropIndex {
            table,
            name,
            if_exists,
        } => heap.drop_index(&table, &name, if_exists),
    }
}

impl StorageEngine for PersistentEngine {
    fn create_table(&mut self, meta: TableMeta) -> Result<(), StorageError> {
        self.append_wal(&WalRecord::from_create(&meta))?;
        self.heap.create_table(meta)
    }

    fn insert(&mut self, table: &str, row: Row) -> Result<(), StorageError> {
        self.append_wal(&WalRecord::from_insert(table, row.clone()))?;
        self.heap.insert(table, row)
    }

    fn scan(&self, table: &str) -> Result<Vec<Row>, StorageError> {
        self.heap.scan(table)
    }

    fn scan_with_partition_prune(
        &self,
        table: &str,
        only_partitions: Option<&[String]>,
    ) -> Result<Vec<Row>, StorageError> {
        self.heap.scan_with_partition_prune(table, only_partitions)
    }

    fn row_count_with_partition_prune(
        &self,
        table: &str,
        only_partitions: Option<&[String]>,
    ) -> Result<u64, StorageError> {
        self.heap
            .row_count_with_partition_prune(table, only_partitions)
    }

    fn drop_table(&mut self, table: &str) -> Result<(), StorageError> {
        self.append_wal(&WalRecord::from_drop_table(table))?;
        self.heap.drop_table(table)
    }

    fn delete_rows(
        &mut self,
        table: &str,
        filter: Option<DeleteFilter>,
    ) -> Result<u64, StorageError> {
        self.append_wal(&WalRecord::from_delete(table, filter.as_ref()))?;
        self.heap.delete_rows(table, filter)
    }

    fn update_rows(
        &mut self,
        table: &str,
        assignments: &[ColumnAssignment],
        filter: Option<DeleteFilter>,
    ) -> Result<u64, StorageError> {
        self.append_wal(&WalRecord::from_update(table, assignments, filter.as_ref()))?;
        self.heap.update_rows(table, assignments, filter)
    }

    fn create_index(&mut self, meta: IndexMeta) -> Result<(), StorageError> {
        self.append_wal(&WalRecord::from_create_index(&meta))?;
        self.heap.create_index(meta)
    }

    fn drop_index(
        &mut self,
        table: &str,
        index_name: &str,
        if_exists: bool,
    ) -> Result<(), StorageError> {
        self.append_wal(&WalRecord::DropIndex {
            table: table.to_string(),
            name: index_name.to_string(),
            if_exists,
        })?;
        self.heap.drop_index(table, index_name, if_exists)
    }

    fn validate_unique_index(&self, table: &str, index_name: &str) -> Result<(), StorageError> {
        self.heap.validate_unique_index(table, index_name)
    }

    fn scan_eq_prefix(
        &self,
        table: &str,
        eq: &[(&str, &str)],
    ) -> Result<Option<Vec<Row>>, StorageError> {
        self.heap.scan_eq_prefix(table, eq)
    }

    fn scan_eq(
        &self,
        table: &str,
        column: &str,
        value: &str,
    ) -> Result<Option<Vec<Row>>, StorageError> {
        self.heap.scan_eq(table, column, value)
    }

    fn scan_range(
        &self,
        table: &str,
        column: &str,
        low: &str,
        high: &str,
    ) -> Result<Option<Vec<Row>>, StorageError> {
        self.heap.scan_range(table, column, low, high)
    }

    fn scan_index_ordered(
        &self,
        table: &str,
        column: &str,
        ascending: bool,
        offset: usize,
        limit: usize,
    ) -> Result<Option<Vec<Row>>, StorageError> {
        self.heap
            .scan_index_ordered(table, column, ascending, offset, limit)
    }

    fn fulltext_search(
        &self,
        table: &str,
        columns: &[String],
        query: &crate::FulltextBooleanQuery,
    ) -> Result<Option<Vec<Row>>, StorageError> {
        self.heap.fulltext_search(table, columns, query)
    }

    fn row_count(&self, table: &str) -> Result<u64, StorageError> {
        self.heap.row_count(table)
    }

    fn table_names(&self) -> Vec<String> {
        self.heap.table_names()
    }

    fn table_names_in(&self, schema: &str) -> Vec<String> {
        self.heap.table_names_in(schema)
    }

    fn list_databases(&self) -> Vec<String> {
        self.heap.list_databases()
    }

    fn create_database_with_charset(
        &mut self,
        name: &str,
        character_set: Option<&str>,
        collation: Option<&str>,
    ) -> Result<(), StorageError> {
        self.append_wal(&WalRecord::from_create_database_with_charset(
            name,
            character_set,
            collation,
        ))?;
        StorageEngine::create_database_with_charset(&mut self.heap, name, character_set, collation)
    }

    fn database_charset_collation(&self, name: &str) -> Option<(String, String)> {
        StorageEngine::database_charset_collation(&self.heap, name)
    }

    fn drop_database(&mut self, name: &str) -> Result<(), StorageError> {
        self.append_wal(&WalRecord::from_drop_database(name))?;
        StorageEngine::drop_database(&mut self.heap, name)
    }

    fn index_metas(&self) -> Vec<IndexMeta> {
        self.heap.index_metas().to_vec()
    }

    fn binary_log_files(&self) -> Vec<(String, u64)> {
        let Some(data_dir) = self.wal_path.parent() else {
            return Vec::new();
        };
        crate::list_binary_logs(data_dir)
            .into_iter()
            .map(|f| (f.name, f.size))
            .collect()
    }

    fn binlog_events(
        &self,
        log_name: Option<&str>,
        from_pos: Option<u32>,
    ) -> Vec<crate::BinlogEventRow> {
        let Some(data_dir) = self.wal_path.parent() else {
            return Vec::new();
        };
        crate::list_binlog_events(data_dir, log_name, from_pos)
    }

    fn master_binlog_status(&self) -> Option<(String, u32)> {
        let data_dir = self.wal_path.parent()?;
        crate::master_binlog_status(data_dir).map(|s| (s.file, s.position))
    }

    fn gtid_executed(&self) -> String {
        let Some(data_dir) = self.wal_path.parent() else {
            return String::new();
        };
        crate::load_gtid_executed(data_dir)
    }

    fn replication_group_members(&self) -> Vec<crate::ReplicationGroupMember> {
        let Some(data_dir) = self.wal_path.parent() else {
            return Vec::new();
        };
        crate::load_replication_group_members(data_dir)
    }

    fn add_column(
        &mut self,
        table: &str,
        column: rusql_core::ColumnDef,
    ) -> Result<(), StorageError> {
        self.append_wal(&WalRecord::from_add_column(table, &column))?;
        self.heap.add_column(table, column)
    }

    fn move_column(
        &mut self,
        table: &str,
        column: &str,
        position: usize,
    ) -> Result<(), StorageError> {
        self.heap.move_column(table, column, position)
    }

    fn set_auto_increment(&mut self, table: &str, next: u64) -> Result<(), StorageError> {
        self.append_wal(&WalRecord::from_set_auto_increment(table, next))?;
        self.heap.set_auto_increment(table, next)
    }

    fn store_table_stats(
        &mut self,
        table: &str,
        stats: rusql_core::TableStats,
    ) -> Result<(), StorageError> {
        self.append_wal(&WalRecord::from_set_table_stats(table, &stats))?;
        self.heap.store_table_stats(table, stats)
    }

    fn table_meta(&self, table: &str) -> Option<rusql_core::TableMeta> {
        self.heap.table_meta(table)
    }

    fn create_ephemeral_database(&mut self, name: &str) -> Result<(), StorageError> {
        StorageEngine::create_database(&mut self.heap, name)
    }

    fn create_ephemeral_table(&mut self, meta: rusql_core::TableMeta) -> Result<(), StorageError> {
        StorageEngine::create_table(&mut self.heap, meta)
    }

    fn drop_ephemeral_database(&mut self, name: &str) -> Result<(), StorageError> {
        StorageEngine::drop_database(&mut self.heap, name)
    }

    fn drop_ephemeral_table(&mut self, name: &str) -> Result<(), StorageError> {
        StorageEngine::drop_table(&mut self.heap, name)
    }

    fn drop_column(
        &mut self,
        table: &str,
        column: &str,
        if_exists: bool,
    ) -> Result<(), StorageError> {
        self.append_wal(&WalRecord::from_drop_column(table, column, if_exists))?;
        self.heap.drop_column(table, column, if_exists)
    }

    fn rename_column(
        &mut self,
        table: &str,
        old_name: &str,
        new_name: &str,
    ) -> Result<(), StorageError> {
        self.append_wal(&WalRecord::from_rename_column(table, old_name, new_name))?;
        self.heap.rename_column(table, old_name, new_name)
    }

    fn modify_column(
        &mut self,
        table: &str,
        column: rusql_core::ColumnDef,
    ) -> Result<(), StorageError> {
        self.append_wal(&WalRecord::from_modify_column(table, &column))?;
        self.heap.modify_column(table, column)
    }

    fn rename_table(&mut self, old_name: &str, new_name: &str) -> Result<(), StorageError> {
        self.append_wal(&WalRecord::from_rename_table(old_name, new_name))?;
        self.heap.rename_table(old_name, new_name)
    }

    fn rename_tables(&mut self, pairs: &[(String, String)]) -> Result<(), StorageError> {
        for (old, new) in pairs {
            self.append_wal(&WalRecord::from_rename_table(old, new))?;
        }
        self.heap.rename_tables(pairs)
    }
}

fn read_only_error() -> StorageError {
    StorageError::Message("read-only storage view".into())
}

/// Read-only view over committed storage (for concurrent snapshot reads).
pub struct ReadOnlyEngine<'a>(&'a PersistentEngine);

impl<'a> ReadOnlyEngine<'a> {
    pub fn new(engine: &'a PersistentEngine) -> Self {
        Self(engine)
    }
}

impl StorageEngine for ReadOnlyEngine<'_> {
    fn create_table(&mut self, _meta: TableMeta) -> Result<(), StorageError> {
        Err(read_only_error())
    }

    fn insert(&mut self, _table: &str, _row: Row) -> Result<(), StorageError> {
        Err(read_only_error())
    }

    fn scan(&self, table: &str) -> Result<Vec<Row>, StorageError> {
        self.0.scan(table)
    }

    fn scan_with_partition_prune(
        &self,
        table: &str,
        only_partitions: Option<&[String]>,
    ) -> Result<Vec<Row>, StorageError> {
        self.0.scan_with_partition_prune(table, only_partitions)
    }

    fn row_count_with_partition_prune(
        &self,
        table: &str,
        only_partitions: Option<&[String]>,
    ) -> Result<u64, StorageError> {
        self.0
            .row_count_with_partition_prune(table, only_partitions)
    }

    fn drop_table(&mut self, _table: &str) -> Result<(), StorageError> {
        Err(read_only_error())
    }

    fn delete_rows(
        &mut self,
        _table: &str,
        _filter: Option<DeleteFilter>,
    ) -> Result<u64, StorageError> {
        Err(read_only_error())
    }

    fn update_rows(
        &mut self,
        _table: &str,
        _assignments: &[ColumnAssignment],
        _filter: Option<DeleteFilter>,
    ) -> Result<u64, StorageError> {
        Err(read_only_error())
    }

    fn create_index(&mut self, _meta: IndexMeta) -> Result<(), StorageError> {
        Err(read_only_error())
    }

    fn drop_index(
        &mut self,
        _table: &str,
        _index_name: &str,
        _if_exists: bool,
    ) -> Result<(), StorageError> {
        Err(read_only_error())
    }

    fn validate_unique_index(&self, table: &str, index_name: &str) -> Result<(), StorageError> {
        self.0.validate_unique_index(table, index_name)
    }

    fn scan_eq_prefix(
        &self,
        table: &str,
        eq: &[(&str, &str)],
    ) -> Result<Option<Vec<Row>>, StorageError> {
        self.0.scan_eq_prefix(table, eq)
    }

    fn scan_eq(
        &self,
        table: &str,
        column: &str,
        value: &str,
    ) -> Result<Option<Vec<Row>>, StorageError> {
        self.0.scan_eq(table, column, value)
    }

    fn scan_range(
        &self,
        table: &str,
        column: &str,
        low: &str,
        high: &str,
    ) -> Result<Option<Vec<Row>>, StorageError> {
        self.0.scan_range(table, column, low, high)
    }

    fn scan_index_ordered(
        &self,
        table: &str,
        column: &str,
        ascending: bool,
        offset: usize,
        limit: usize,
    ) -> Result<Option<Vec<Row>>, StorageError> {
        self.0
            .scan_index_ordered(table, column, ascending, offset, limit)
    }

    fn fulltext_search(
        &self,
        table: &str,
        columns: &[String],
        query: &crate::FulltextBooleanQuery,
    ) -> Result<Option<Vec<Row>>, StorageError> {
        self.0.fulltext_search(table, columns, query)
    }

    fn row_count(&self, table: &str) -> Result<u64, StorageError> {
        self.0.row_count(table)
    }

    fn table_names(&self) -> Vec<String> {
        self.0.table_names()
    }

    fn table_names_in(&self, schema: &str) -> Vec<String> {
        self.0.table_names_in(schema)
    }

    fn list_databases(&self) -> Vec<String> {
        self.0.list_databases()
    }

    fn create_database_with_charset(
        &mut self,
        _name: &str,
        _character_set: Option<&str>,
        _collation: Option<&str>,
    ) -> Result<(), StorageError> {
        Err(read_only_error())
    }

    fn database_charset_collation(&self, name: &str) -> Option<(String, String)> {
        StorageEngine::database_charset_collation(self.0, name)
    }

    fn drop_database(&mut self, _name: &str) -> Result<(), StorageError> {
        Err(read_only_error())
    }

    fn index_metas(&self) -> Vec<IndexMeta> {
        self.0.index_metas()
    }

    fn binary_log_files(&self) -> Vec<(String, u64)> {
        self.0.binary_log_files()
    }

    fn binlog_events(
        &self,
        log_name: Option<&str>,
        from_pos: Option<u32>,
    ) -> Vec<crate::BinlogEventRow> {
        self.0.binlog_events(log_name, from_pos)
    }

    fn master_binlog_status(&self) -> Option<(String, u32)> {
        self.0.master_binlog_status()
    }

    fn gtid_executed(&self) -> String {
        self.0.gtid_executed()
    }

    fn replication_group_members(&self) -> Vec<crate::ReplicationGroupMember> {
        self.0.replication_group_members()
    }

    fn add_column(
        &mut self,
        _table: &str,
        _column: rusql_core::ColumnDef,
    ) -> Result<(), StorageError> {
        Err(read_only_error())
    }

    fn move_column(
        &mut self,
        _table: &str,
        _column: &str,
        _position: usize,
    ) -> Result<(), StorageError> {
        Err(read_only_error())
    }

    fn set_auto_increment(&mut self, _table: &str, _next: u64) -> Result<(), StorageError> {
        Err(read_only_error())
    }

    fn store_table_stats(
        &mut self,
        _table: &str,
        _stats: rusql_core::TableStats,
    ) -> Result<(), StorageError> {
        Err(read_only_error())
    }

    fn table_meta(&self, table: &str) -> Option<rusql_core::TableMeta> {
        self.0.table_meta(table)
    }

    fn drop_column(
        &mut self,
        _table: &str,
        _column: &str,
        _if_exists: bool,
    ) -> Result<(), StorageError> {
        Err(read_only_error())
    }

    fn rename_column(
        &mut self,
        _table: &str,
        _old_name: &str,
        _new_name: &str,
    ) -> Result<(), StorageError> {
        Err(read_only_error())
    }

    fn modify_column(
        &mut self,
        _table: &str,
        _column: rusql_core::ColumnDef,
    ) -> Result<(), StorageError> {
        Err(read_only_error())
    }

    fn rename_table(&mut self, _old_name: &str, _new_name: &str) -> Result<(), StorageError> {
        Err(read_only_error())
    }

    fn rename_tables(&mut self, _pairs: &[(String, String)]) -> Result<(), StorageError> {
        Err(read_only_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{StorageEngine, TransactionState};
    use rusql_core::ColumnDef;

    fn temp_dir(suffix: &str) -> PathBuf {
        std::env::temp_dir().join(format!("rusql-persist-{}-{}", std::process::id(), suffix))
    }

    #[test]
    fn commit_transaction_survives_reopen() {
        let dir = temp_dir("commit-reopen");
        let _ = std::fs::remove_dir_all(&dir);

        let pending = {
            let base = PersistentEngine::open(&dir).unwrap();
            let mut txn = TransactionState::new();
            {
                let mut eng = crate::txn::OverlayEngine::new(&base, &mut txn);
                eng.create_table(TableMeta {
                    name: "t".into(),
                    schema: "rusql".into(),
                    columns: vec![ColumnDef::new("id", "INT")],
                    auto_increment_next: None,
                    ..Default::default()
                })
                .unwrap();
                eng.insert("t", vec!["42".into()]).unwrap();
            }
            txn.pending_records().to_vec()
        };

        {
            let mut e = PersistentEngine::open(&dir).unwrap();
            e.commit_transaction(&pending).unwrap();
        }

        let e = PersistentEngine::open(&dir).unwrap();
        assert_eq!(e.scan("t").unwrap(), vec![vec!["42".to_string()]]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn xa_prepare_commit_survives_reopen() {
        let dir = temp_dir("xa-reopen");
        let _ = std::fs::remove_dir_all(&dir);
        let xid = "m162-xid";
        let pending = {
            let base = PersistentEngine::open(&dir).unwrap();
            let mut txn = TransactionState::new();
            {
                let mut eng = crate::txn::OverlayEngine::new(&base, &mut txn);
                eng.create_table(TableMeta {
                    name: "xa_t".into(),
                    schema: "rusql".into(),
                    columns: vec![ColumnDef::new("id", "INT")],
                    auto_increment_next: None,
                    ..Default::default()
                })
                .unwrap();
                eng.insert("xa_t", vec!["7".into()]).unwrap();
            }
            txn.pending_records().to_vec()
        };
        {
            let mut e = PersistentEngine::open(&dir).unwrap();
            e.xa_prepare(xid, &pending).unwrap();
            assert!(e.xa_is_prepared(xid));
            assert!(e.scan("xa_t").is_err());
        }
        {
            let mut e = PersistentEngine::open(&dir).unwrap();
            assert!(e.xa_is_prepared(xid));
            e.xa_commit(xid).unwrap();
        }
        let e = PersistentEngine::open(&dir).unwrap();
        assert!(!e.xa_is_prepared(xid));
        assert_eq!(e.scan("xa_t").unwrap(), vec![vec!["7".to_string()]]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn xa_prepare_rollback_drops_branch() {
        let dir = temp_dir("xa-rollback");
        let _ = std::fs::remove_dir_all(&dir);
        let xid = "rb-xid";
        let pending = vec![WalRecord::from_insert("t", vec!["1".into()])];
        {
            let mut e = PersistentEngine::open(&dir).unwrap();
            e.create_table(TableMeta {
                name: "t".into(),
                schema: "rusql".into(),
                columns: vec![ColumnDef::new("id", "INT")],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
            e.xa_prepare(xid, &pending).unwrap();
            e.xa_rollback(xid).unwrap();
        }
        let e = PersistentEngine::open(&dir).unwrap();
        assert!(!e.xa_is_prepared(xid));
        assert!(e.scan("t").unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wal_replay_has_all_inserts() {
        let dir = temp_dir("two-inserts");
        let _ = std::fs::remove_dir_all(&dir);
        {
            let mut e = PersistentEngine::open(&dir).unwrap();
            e.create_table(TableMeta {
                name: "md_t".into(),
                schema: "rusql".into(),
                columns: vec![
                    ColumnDef::new("id", "INT"),
                    ColumnDef::new("name", "VARCHAR(32)"),
                ],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
            e.insert("md_t", vec!["1".into(), "alice".into()]).unwrap();
            e.insert("md_t", vec!["2".into(), "bob".into()]).unwrap();
        }
        let e = PersistentEngine::open(&dir).unwrap();
        assert_eq!(
            e.scan("md_t").unwrap(),
            vec![
                vec!["1".to_string(), "alice".to_string()],
                vec!["2".to_string(), "bob".to_string()],
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn survives_reopen() {
        let dir = temp_dir("reopen");
        let _ = std::fs::remove_dir_all(&dir);

        {
            let mut e = PersistentEngine::open(&dir).unwrap();
            e.create_table(TableMeta {
                name: "t".into(),
                schema: "rusql".into(),
                columns: vec![ColumnDef::new("id", "INT")],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
            e.insert("t", vec!["42".into()]).unwrap();
        }

        let e = PersistentEngine::open(&dir).unwrap();
        let rows = e.scan("t").unwrap();
        assert_eq!(rows, vec![vec!["42".to_string()]]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn index_survives_reopen() {
        let dir = temp_dir("index");
        let _ = std::fs::remove_dir_all(&dir);

        {
            let mut e = PersistentEngine::open(&dir).unwrap();
            e.create_table(TableMeta {
                name: "t".into(),
                schema: "rusql".into(),
                columns: vec![ColumnDef::new("id", "INT")],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
            e.insert("t", vec!["7".into()]).unwrap();
            e.create_index(IndexMeta {
                name: "idx_id".into(),
                table: "t".into(),
                columns: vec!["id".into()],
                invisible: false,
                functional_key: None,
                fulltext: false,
                comment: String::new(),
            })
            .unwrap();
        }

        let e = PersistentEngine::open(&dir).unwrap();
        let rows = e.scan_eq("t", "id", "7").unwrap().unwrap();
        assert_eq!(rows, vec![vec!["7".to_string()]]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fulltext_survives_reopen() {
        let dir = temp_dir("fulltext");
        let _ = std::fs::remove_dir_all(&dir);
        {
            let mut e = PersistentEngine::open(&dir).unwrap();
            e.create_table(TableMeta {
                name: "t".into(),
                schema: "rusql".into(),
                columns: vec![ColumnDef::new("id", "INT"), ColumnDef::new("body", "TEXT")],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
            e.insert("t", vec!["1".into(), "foo bar".into()]).unwrap();
            let mut meta = rusql_core::IndexMeta::new("ft_body", "t", vec!["body".into()]);
            meta.fulltext = true;
            e.create_index(meta).unwrap();
        }
        let e = PersistentEngine::open(&dir).unwrap();
        let query = crate::parse_boolean_query("+foo").unwrap();
        let rows = e
            .fulltext_search("t", &["body".into()], &query)
            .unwrap()
            .unwrap();
        assert_eq!(rows, vec![vec!["1".to_string(), "foo bar".to_string()]]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn create_database_survives_reopen() {
        let dir = temp_dir("create-db");
        let _ = std::fs::remove_dir_all(&dir);
        {
            let mut e = PersistentEngine::open(&dir).unwrap();
            StorageEngine::create_database(&mut e, "app_db").unwrap();
            e.create_table(TableMeta {
                name: "t".into(),
                schema: "app_db".into(),
                columns: vec![ColumnDef::new("id", "INT")],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
            e.insert("app_db.t", vec!["1".into()]).unwrap();
        }
        let e = PersistentEngine::open(&dir).unwrap();
        assert!(e.list_databases().iter().any(|d| d == "app_db"));
        assert_eq!(e.scan("app_db.t").unwrap(), vec![vec!["1".to_string()]]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn create_database_charset_survives_reopen() {
        let dir = temp_dir("create-db-charset");
        let _ = std::fs::remove_dir_all(&dir);
        {
            let mut e = PersistentEngine::open(&dir).unwrap();
            e.create_database_with_charset("gap_cs", Some("utf8mb4"), Some("utf8mb4_0900_ai_ci"))
                .unwrap();
        }
        let e = PersistentEngine::open(&dir).unwrap();
        assert_eq!(
            e.database_charset_collation("gap_cs")
                .as_ref()
                .map(|(a, b)| (a.as_str(), b.as_str())),
            Some(("utf8mb4", "utf8mb4_0900_ai_ci"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_increment_counter_survives_reopen() {
        let dir = temp_dir("auto-inc");
        let _ = std::fs::remove_dir_all(&dir);
        {
            let mut e = PersistentEngine::open(&dir).unwrap();
            e.create_table(TableMeta {
                name: "ai".into(),
                schema: "rusql".into(),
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
                    ColumnDef::new("name", "VARCHAR(16)"),
                ],
                auto_increment_next: Some(1),
                ..Default::default()
            })
            .unwrap();
            e.insert("ai", vec!["1".into(), "a".into()]).unwrap();
            e.set_auto_increment("ai", 2).unwrap();
        }
        let e = PersistentEngine::open(&dir).unwrap();
        let meta = e
            .table_metas()
            .into_iter()
            .find(|m| m.name == "ai")
            .unwrap();
        assert_eq!(meta.auto_increment_next, Some(2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn alter_drop_column_survives_reopen() {
        let dir = temp_dir("drop-col");
        let _ = std::fs::remove_dir_all(&dir);
        {
            let mut e = PersistentEngine::open(&dir).unwrap();
            e.create_table(TableMeta {
                name: "t".into(),
                schema: "rusql".into(),
                columns: vec![
                    ColumnDef::new("id", "INT"),
                    ColumnDef::new("extra", "VARCHAR(8)"),
                ],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
            e.insert("t", vec!["1".into(), "x".into()]).unwrap();
            e.drop_column("t", "extra", false).unwrap();
        }
        let e = PersistentEngine::open(&dir).unwrap();
        assert_eq!(e.scan("t").unwrap(), vec![vec!["1".to_string()]]);
        let meta = e.table_metas().into_iter().find(|m| m.name == "t").unwrap();
        assert_eq!(meta.columns.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wal_sync_none_skips_fsync_but_always_replays() {
        use crate::wal::WalSyncPolicy;

        let dir = temp_dir("wal-sync-none");
        let _ = std::fs::remove_dir_all(&dir);

        assert!(!WalSyncPolicy::None.sync_after_autocommit());
        assert!(!WalSyncPolicy::None.sync_after_transaction());
        assert!(WalSyncPolicy::Batch.sync_after_transaction());
        assert!(WalSyncPolicy::Always.sync_after_autocommit());

        {
            let mut e = PersistentEngine::open_with_policy(&dir, WalSyncPolicy::None).unwrap();
            e.create_table(TableMeta {
                name: "t".into(),
                schema: "rusql".into(),
                columns: vec![ColumnDef::new("id", "INT")],
                auto_increment_next: None,
                ..Default::default()
            })
            .unwrap();
            e.insert("t", vec!["1".into()]).unwrap();
            e.insert("t", vec!["2".into()]).unwrap();
        }

        let e = PersistentEngine::open_with_policy(&dir, WalSyncPolicy::None).unwrap();
        assert_eq!(
            e.scan("t").unwrap(),
            vec![vec!["1".to_string()], vec!["2".to_string()]]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Process death after `COMMIT` returns: the heap is memory-only, so dropping
    /// the engine is the kill-9 model (no `Drop` flush). Default sync fsyncs the
    /// WAL before commit returns. A later torn tail must not hide those rows.
    #[test]
    fn crash_recovery_kill_after_commit_data_present() {
        let dir = temp_dir("crash-recovery-commit");
        let _ = std::fs::remove_dir_all(&dir);

        {
            let mut e = PersistentEngine::open(&dir).unwrap();
            let committed = {
                let mut txn = TransactionState::new();
                {
                    let mut eng = crate::txn::OverlayEngine::new(&e, &mut txn);
                    eng.create_table(TableMeta {
                        name: "t".into(),
                        schema: "rusql".into(),
                        columns: vec![ColumnDef::new("id", "INT")],
                        auto_increment_next: None,
                        ..Default::default()
                    })
                    .unwrap();
                    eng.insert("t", vec!["42".into()]).unwrap();
                }
                txn.pending_records().to_vec()
            };
            e.commit_transaction(&committed).unwrap();
            e.insert("t", vec!["7".into()]).unwrap();
            let mut open = TransactionState::new();
            {
                let mut eng = crate::txn::OverlayEngine::new(&e, &mut open);
                eng.insert("t", vec!["99".into()]).unwrap();
            }
            assert!(!open.pending_records().is_empty());
        }

        let wal = dir.join("rusql.wal");
        {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new().append(true).open(&wal).unwrap();
            write!(
                file,
                "{{\"op\":\"insert\",\"table\":\"t\",\"row\":[\"torn\"]"
            )
            .unwrap();
            file.flush().unwrap();
        }

        let e = PersistentEngine::open(&dir).unwrap();
        assert_eq!(
            e.scan("t").unwrap(),
            vec![vec!["42".to_string()], vec!["7".to_string()]]
        );
        let text = std::fs::read_to_string(&wal).unwrap();
        assert!(!text.contains("torn"));
        assert!(!text.contains("99"));
        drop(e);

        {
            let mut e = PersistentEngine::open(&dir).unwrap();
            e.insert("t", vec!["8".into()]).unwrap();
        }
        let e = PersistentEngine::open(&dir).unwrap();
        assert_eq!(
            e.scan("t").unwrap(),
            vec![
                vec!["42".to_string()],
                vec!["7".to_string()],
                vec!["8".to_string()]
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
