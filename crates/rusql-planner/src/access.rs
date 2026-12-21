//! Index-aware access-path selection for simple single-table SELECT (M49 + M50).

use rusql_sql::validate_functional_index_expression;
use sqlparser::ast::{BinaryOperator, Expr, Select, SetExpr, Value};

/// MySQL EXPLAIN `type` column values (subset).
/// How a two-table equijoin is executed (M205).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinMethod {
    NestedLoop,
    Hash,
}

/// Nested-loop cost is the comparison count `left * right`.
/// Hash cost is one build plus one probe, `left + right`.
/// Hash is chosen only when that product is worse than the hash cost by a small margin.
/// There is no grace-hash spill.
pub fn choose_join_method(left_rows: u64, right_rows: u64) -> JoinMethod {
    let nested = left_rows.saturating_mul(right_rows);
    let hash = left_rows.saturating_add(right_rows);
    if nested > hash.saturating_add(32) {
        JoinMethod::Hash
    } else {
        JoinMethod::NestedLoop
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessType {
    All,
    Const,
    Ref,
    Range,
}

impl AccessType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "ALL",
            Self::Const => "const",
            Self::Ref => "ref",
            Self::Range => "range",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexInfo {
    pub name: String,
    pub columns: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplainPlanRow {
    pub id: u32,
    pub select_type: String,
    pub table: String,
    pub access_type: AccessType,
    pub key: Option<String>,
    pub rows: u64,
    pub extra: String,
}

pub fn explain_simple_select(
    table: &str,
    selection: Option<&Expr>,
    indexes: &[IndexInfo],
    row_count: u64,
) -> ExplainPlanRow {
    explain_simple_select_with_stats(table, selection, indexes, row_count, None)
}

pub fn explain_simple_select_with_stats(
    table: &str,
    selection: Option<&Expr>,
    indexes: &[IndexInfo],
    row_count: u64,
    stats: Option<&rusql_core::TableStats>,
) -> ExplainPlanRow {
    let (access_type, key, estimated_rows) =
        choose_access(selection, indexes, row_count.max(1), stats);
    ExplainPlanRow {
        id: 1,
        select_type: "SIMPLE".into(),
        table: table.to_string(),
        access_type,
        key,
        rows: estimated_rows,
        extra: String::new(),
    }
}

fn choose_access(
    selection: Option<&Expr>,
    indexes: &[IndexInfo],
    row_count: u64,
    stats: Option<&rusql_core::TableStats>,
) -> (AccessType, Option<String>, u64) {
    let Some(expr) = selection else {
        return (AccessType::All, None, row_count);
    };
    let eq_prefix = parse_eq_prefix(expr);
    if !eq_prefix.is_empty() {
        if let Some(idx) = find_best_index(indexes, &eq_prefix) {
            let access = if idx.name.eq_ignore_ascii_case("PRIMARY")
                && eq_prefix.len() == 1
                && value_is_const(&eq_prefix[0].1)
            {
                AccessType::Const
            } else {
                AccessType::Ref
            };
            return (access, Some(idx.name.clone()), 1);
        }
    }
    if let Some((column, low, high)) = parse_between(expr) {
        if let Some(idx) = find_index_by_leading_column(indexes, &column) {
            if let Some(est) = histogram_between_rows(stats, &column, &low, &high) {
                let est = est.max(1);
                if est.saturating_mul(2) > row_count {
                    return (AccessType::All, None, row_count);
                }
                return (AccessType::Range, Some(idx.name.clone()), est);
            }
            let est = (row_count / 10).max(1);
            return (AccessType::Range, Some(idx.name.clone()), est);
        }
    }
    (AccessType::All, None, row_count)
}

fn histogram_between_rows(
    stats: Option<&rusql_core::TableStats>,
    column: &str,
    low: &str,
    high: &str,
) -> Option<u64> {
    let stats = stats?;
    let low: i64 = low.parse().ok()?;
    let high: i64 = high.parse().ok()?;
    stats.between_row_estimate(column, low, high)
}

fn find_best_index<'a>(indexes: &'a [IndexInfo], eq: &[(String, String)]) -> Option<&'a IndexInfo> {
    let mut best: Option<(&IndexInfo, usize)> = None;
    for idx in indexes {
        if idx.columns.len() < eq.len() {
            continue;
        }
        let matches = eq
            .iter()
            .enumerate()
            .all(|(i, (col, _))| idx.columns[i].eq_ignore_ascii_case(col));
        if !matches {
            continue;
        }
        let score = eq.len();
        if best.map(|(_, s)| score > s).unwrap_or(true) {
            best = Some((idx, score));
        }
    }
    best.map(|(idx, _)| idx)
}

fn find_index_by_leading_column<'a>(
    indexes: &'a [IndexInfo],
    column: &str,
) -> Option<&'a IndexInfo> {
    indexes.iter().find(|i| {
        i.columns
            .first()
            .is_some_and(|c| c.eq_ignore_ascii_case(column))
    })
}

fn value_is_const(value: &str) -> bool {
    !value.is_empty()
}

fn parse_eq_prefix(expr: &Expr) -> Vec<(String, String)> {
    match expr {
        Expr::BinaryOp {
            left,
            op: BinaryOperator::And,
            right,
        } => {
            let mut out = parse_eq_prefix(left);
            out.extend(parse_eq_prefix(right));
            out
        }
        _ => parse_eq(expr).into_iter().collect(),
    }
}

fn parse_eq(expr: &Expr) -> Option<(String, String)> {
    let Expr::BinaryOp { left, op, right } = expr else {
        return None;
    };
    if !matches!(op, BinaryOperator::Eq) {
        return None;
    }
    let column = expr_column(left).or_else(|| functional_eq_key(left))?;
    let value = expr_literal(right)?;
    Some((column, value))
}

fn functional_eq_key(expr: &Expr) -> Option<String> {
    validate_functional_index_expression(expr).ok()
}

fn parse_between(expr: &Expr) -> Option<(String, String, String)> {
    let Expr::Between {
        expr,
        low,
        high,
        negated,
        ..
    } = expr
    else {
        return None;
    };
    if *negated {
        return None;
    }
    let column = expr_column(expr)?;
    let low_v = expr_literal(low)?;
    let high_v = expr_literal(high)?;
    Some((column, low_v, high_v))
}

fn expr_column(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Identifier(id) => Some(id.value.clone()),
        Expr::CompoundIdentifier(parts) => parts.last().map(|id| id.value.clone()),
        _ => None,
    }
}

fn expr_literal(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Value(Value::Number(n, _)) => Some(n.clone()),
        Expr::Value(Value::SingleQuotedString(s)) => Some(s.clone()),
        Expr::Value(Value::Null) => Some(String::new()),
        _ => None,
    }
}

pub fn table_name_from_select(select: &Select) -> Option<String> {
    let from = select.from.first()?;
    table_name_from_factor(&from.relation)
}

fn table_name_from_factor(factor: &sqlparser::ast::TableFactor) -> Option<String> {
    match factor {
        sqlparser::ast::TableFactor::Table { name, .. } => Some(name.0.last()?.value.clone()),
        sqlparser::ast::TableFactor::NestedJoin {
            table_with_joins, ..
        } => table_name_from_factor(&table_with_joins.relation).or_else(|| {
            table_with_joins
                .joins
                .iter()
                .find_map(|join| table_name_from_factor(&join.relation))
        }),
        _ => None,
    }
}

pub fn explain_query_statement(
    statement: &sqlparser::ast::Statement,
    indexes: &[IndexInfo],
    row_count: u64,
) -> Option<ExplainPlanRow> {
    explain_query_statement_with_stats(statement, indexes, row_count, None)
}

pub fn explain_query_statement_with_stats(
    statement: &sqlparser::ast::Statement,
    indexes: &[IndexInfo],
    row_count: u64,
    stats: Option<&rusql_core::TableStats>,
) -> Option<ExplainPlanRow> {
    let inner = match statement {
        sqlparser::ast::Statement::Explain { statement, .. } => statement.as_ref(),
        other => other,
    };
    let sqlparser::ast::Statement::Query(query) = inner else {
        return None;
    };
    let SetExpr::Select(select) = query.body.as_ref() else {
        return None;
    };
    let table = table_name_from_select(select)?;
    Some(explain_simple_select_with_stats(
        &table,
        select.selection.as_ref(),
        indexes,
        row_count,
        stats,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusql_sql::parse;

    fn indexes() -> Vec<IndexInfo> {
        vec![
            IndexInfo {
                name: "PRIMARY".into(),
                columns: vec!["id".into()],
            },
            IndexInfo {
                name: "idx_k".into(),
                columns: vec!["k".into()],
            },
            IndexInfo {
                name: "idx_ab".into(),
                columns: vec!["a".into(), "b".into()],
            },
        ]
    }

    #[test]
    fn eq_on_index_uses_ref() {
        let stmts = parse("SELECT * FROM t WHERE k = 42").unwrap();
        let row = explain_query_statement(&stmts[0], &indexes(), 10_000).unwrap();
        assert_eq!(row.access_type, AccessType::Ref);
        assert_eq!(row.key.as_deref(), Some("idx_k"));
        assert_eq!(row.rows, 1);
    }

    #[test]
    fn composite_eq_uses_composite_index() {
        let stmts = parse("SELECT * FROM t WHERE a = 1 AND b = 2").unwrap();
        let row = explain_query_statement(&stmts[0], &indexes(), 10_000).unwrap();
        assert_eq!(row.access_type, AccessType::Ref);
        assert_eq!(row.key.as_deref(), Some("idx_ab"));
    }

    #[test]
    fn eq_on_pk_uses_const() {
        let stmts = parse("SELECT * FROM t WHERE id = 1").unwrap();
        let row = explain_query_statement(&stmts[0], &indexes(), 10_000).unwrap();
        assert_eq!(row.access_type, AccessType::Const);
        assert_eq!(row.key.as_deref(), Some("PRIMARY"));
    }

    #[test]
    fn between_uses_range() {
        let stmts = parse("SELECT * FROM t WHERE k BETWEEN 1 AND 100").unwrap();
        let row = explain_query_statement(&stmts[0], &indexes(), 10_000).unwrap();
        assert_eq!(row.access_type, AccessType::Range);
        assert_eq!(row.key.as_deref(), Some("idx_k"));
    }

    #[test]
    fn no_predicate_full_scan() {
        let stmts = parse("SELECT * FROM t").unwrap();
        let row = explain_query_statement(&stmts[0], &indexes(), 10_000).unwrap();
        assert_eq!(row.access_type, AccessType::All);
        assert!(row.key.is_none());
        assert_eq!(row.rows, 10_000);
    }

    #[test]
    fn functional_index_eq_uses_index() {
        let indexes = vec![IndexInfo {
            name: "idx_n_plus_1".into(),
            columns: vec!["n + 1".into()],
        }];
        let stmts = parse("SELECT * FROM t WHERE n + 1 = 2").unwrap();
        let row = explain_query_statement(&stmts[0], &indexes, 100).unwrap();
        assert_eq!(row.access_type, AccessType::Ref);
        assert_eq!(row.key.as_deref(), Some("idx_n_plus_1"));
    }

    #[test]
    fn large_table_plan_prefers_index() {
        use rusql_core::{ColumnDef, TableMeta};
        use rusql_storage::{HeapEngine, StorageEngine};
        let mut eng = HeapEngine::new();
        eng.create_table(TableMeta {
            name: "big".into(),
            schema: "rusql".into(),
            columns: vec![ColumnDef::new("id", "INT"), ColumnDef::new("k", "INT")],
            auto_increment_next: None,
            ..Default::default()
        })
        .unwrap();
        eng.create_index(rusql_core::IndexMeta::single_column("idx_k", "big", "k"))
            .unwrap();
        for i in 0..10_000 {
            eng.insert("big", vec![i.to_string(), (i % 100).to_string()])
                .unwrap();
        }
        let indexes = vec![IndexInfo {
            name: "idx_k".into(),
            columns: vec!["k".into()],
        }];
        let stmts = rusql_sql::parse("SELECT * FROM big WHERE k = 42").unwrap();
        let row = explain_query_statement(&stmts[0], &indexes, 10_000).unwrap();
        assert_eq!(row.access_type, AccessType::Ref);
        assert_eq!(row.key.as_deref(), Some("idx_k"));
    }

    #[test]
    fn hash_join_when_nested_loop_cost_is_worse() {
        assert_eq!(choose_join_method(20, 20), JoinMethod::Hash);
        assert_eq!(choose_join_method(2, 2), JoinMethod::NestedLoop);
        assert_eq!(choose_join_method(0, 1000), JoinMethod::NestedLoop);
    }

    #[test]
    fn histogram_picks_scan_when_range_covers_most_rows() {
        use rusql_core::{ColumnHistogram, HistogramBucket, TableStats};
        let stats = TableStats {
            row_count: 10,
            histograms: vec![ColumnHistogram {
                column: "n".into(),
                buckets: vec![
                    HistogramBucket {
                        lo: 1,
                        hi: 1,
                        count: 9,
                    },
                    HistogramBucket {
                        lo: 50,
                        hi: 50,
                        count: 1,
                    },
                ],
            }],
        };
        let indexes = vec![IndexInfo {
            name: "idx_n".into(),
            columns: vec!["n".into()],
        }];
        let wide = parse("SELECT * FROM t WHERE n BETWEEN 1 AND 50").unwrap();
        let wide_row =
            explain_query_statement_with_stats(&wide[0], &indexes, 10, Some(&stats)).unwrap();
        assert_eq!(wide_row.access_type, AccessType::All);
        assert!(wide_row.key.is_none());

        let narrow = parse("SELECT * FROM t WHERE n BETWEEN 100 AND 101").unwrap();
        let narrow_row =
            explain_query_statement_with_stats(&narrow[0], &indexes, 10, Some(&stats)).unwrap();
        assert_eq!(narrow_row.access_type, AccessType::Range);
        assert_eq!(narrow_row.key.as_deref(), Some("idx_n"));
        assert_eq!(narrow_row.rows, 1);
    }
}
