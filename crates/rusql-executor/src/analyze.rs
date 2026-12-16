//! `ANALYZE TABLE` stores a row count and a small numeric histogram (M204).

use rusql_core::{ColumnHistogram, HistogramBucket, TableMeta, TableStats};
use rusql_storage::StorageEngine;
use sqlparser::ast::ObjectName;

use crate::{resolve_object_storage_key, ExecError, QueryResult, Session};

const ANALYZE_COLUMNS: [&str; 4] = ["Table", "Op", "Msg_type", "Msg_text"];
const MAX_HISTOGRAM_COLUMNS: usize = 4;
const MAX_BUCKETS: usize = 8;

pub fn execute_analyze<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    table_name: &ObjectName,
) -> Result<QueryResult, ExecError> {
    let key = resolve_object_storage_key(session, table_name)?;
    let meta = engine
        .table_meta(&key)
        .ok_or_else(|| ExecError::Storage(rusql_storage::StorageError::table_not_found(&key)))?;
    let rows = engine.scan(&key)?;
    let stats = TableStats {
        row_count: rows.len() as u64,
        histograms: integer_histograms(&meta, &rows),
    };
    engine.store_table_stats(&key, stats.clone())?;
    if let Some(mut catalog) = session.catalog.get_table(&key).cloned() {
        catalog.table_stats = Some(stats);
        session.catalog.create_table(catalog);
    }
    Ok(QueryResult::Rows {
        columns: ANALYZE_COLUMNS.iter().map(|c| (*c).to_string()).collect(),
        rows: vec![vec![key, "analyze".into(), "status".into(), "OK".into()]],
    })
}

fn integer_histograms(meta: &TableMeta, rows: &[Vec<String>]) -> Vec<ColumnHistogram> {
    let mut out = Vec::new();
    for (idx, column) in meta.columns.iter().enumerate() {
        if out.len() == MAX_HISTOGRAM_COLUMNS {
            break;
        }
        if !column.data_type.to_ascii_uppercase().contains("INT") {
            continue;
        }
        let mut values = Vec::new();
        let mut numeric = true;
        for row in rows {
            let cell = row.get(idx).map(String::as_str).unwrap_or("");
            if cell.is_empty() {
                continue;
            }
            match cell.parse::<i64>() {
                Ok(value) => values.push(value),
                Err(_) => {
                    numeric = false;
                    break;
                }
            }
        }
        if numeric {
            out.push(numeric_histogram(&column.name, values));
        }
    }
    out
}

fn numeric_histogram(column: &str, mut values: Vec<i64>) -> ColumnHistogram {
    values.sort();
    if values.is_empty() {
        return ColumnHistogram {
            column: column.to_string(),
            buckets: Vec::new(),
        };
    }
    let bucket_count = values.len().min(MAX_BUCKETS);
    let chunk = values.len().div_ceil(bucket_count);
    let buckets = values
        .chunks(chunk)
        .map(|chunk_vals| HistogramBucket {
            lo: *chunk_vals.first().expect("chunk"),
            hi: *chunk_vals.last().expect("chunk"),
            count: chunk_vals.len() as u64,
        })
        .collect();
    ColumnHistogram {
        column: column.to_string(),
        buckets,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap_executor;
    use rusql_core::Session;
    use rusql_planner::plan;
    use rusql_sql::parse;

    fn run(
        exec: &mut crate::Executor<rusql_storage::HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> QueryResult {
        let stmts = parse(sql).unwrap();
        let plans = plan(session, stmts);
        exec.execute(session, &plans, None)
            .unwrap_or_else(|err| panic!("{sql}: {err}"))
            .pop()
            .unwrap()
    }

    #[test]
    fn analyze_table_stores_histogram_and_explain_uses_it() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        run(&mut exec, &mut session, "CREATE TABLE t (id INT, n INT)");
        run(&mut exec, &mut session, "CREATE INDEX idx_n ON t (n)");
        for i in 0..9 {
            run(
                &mut exec,
                &mut session,
                &format!("INSERT INTO t VALUES ({i}, 1)"),
            );
        }
        run(&mut exec, &mut session, "INSERT INTO t VALUES (9, 50)");

        match run(&mut exec, &mut session, "ANALYZE TABLE t") {
            QueryResult::Rows { columns, rows } => {
                assert_eq!(
                    columns,
                    vec![
                        "Table".to_string(),
                        "Op".into(),
                        "Msg_type".into(),
                        "Msg_text".into()
                    ]
                );
                assert_eq!(rows[0][3], "OK");
            }
            other => panic!("expected rows, got {other:?}"),
        }

        let meta = exec.engine.table_meta("t").expect("catalog row");
        let stats = meta.table_stats.expect("stats");
        assert_eq!(stats.row_count, 10);
        assert!(stats
            .histograms
            .iter()
            .any(|h| h.column == "n" && h.buckets.iter().map(|b| b.count).sum::<u64>() == 10));

        match run(
            &mut exec,
            &mut session,
            "EXPLAIN SELECT * FROM t WHERE n BETWEEN 1 AND 50",
        ) {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows[0][3], "ALL");
                assert!(rows[0][4].is_empty());
            }
            other => panic!("expected explain rows, got {other:?}"),
        }
        match run(
            &mut exec,
            &mut session,
            "EXPLAIN SELECT * FROM t WHERE n BETWEEN 100 AND 101",
        ) {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows[0][3], "range");
                assert_eq!(rows[0][4], "idx_n");
            }
            other => panic!("expected explain rows, got {other:?}"),
        }
    }
}
