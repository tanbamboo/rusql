//! Subquery execution (M42): IN/EXISTS, scalar, derived tables.

use crate::where_filter::{tri_not, Predicate, Tri, WhereFilter};
use crate::{execute_one, scan_table_factor, ExecError, QueryResult};
use rusql_core::{Collation, PrivilegeStore, Session};
use rusql_planner::Plan;
use rusql_storage::{Row, StorageEngine};
use sqlparser::ast::{Expr, Query, SelectItem, SetExpr, Statement, Visit, Visitor};
use std::ops::ControlFlow;

/// MySQL 8 accepts an outer `SELECT` plus 63 nested `(SELECT ...)` wrappers.
/// The 64th wrapper is errno 1473.
const MYSQL_MAX_SELECT_NESTING: usize = 64;

struct SelectNesting {
    current: usize,
    max: usize,
}

impl Visitor for SelectNesting {
    type Break = ();

    fn pre_visit_query(&mut self, _query: &Query) -> ControlFlow<Self::Break> {
        self.current += 1;
        self.max = self.max.max(self.current);
        ControlFlow::Continue(())
    }

    fn post_visit_query(&mut self, _query: &Query) -> ControlFlow<Self::Break> {
        self.current = self.current.saturating_sub(1);
        ControlFlow::Continue(())
    }
}

pub(crate) fn reject_excessive_select_nesting(stmt: &Statement) -> Result<(), ExecError> {
    let mut nesting = SelectNesting { current: 0, max: 0 };
    let _ = stmt.visit(&mut nesting);
    if nesting.max > MYSQL_MAX_SELECT_NESTING {
        return Err(ExecError::Mysql {
            code: 1473,
            message: rusql_i18n::messages::sql_too_high_select_nesting(),
        });
    }
    Ok(())
}

pub(crate) fn run_query<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    query: Query,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    let default_store = PrivilegeStore::new();
    let result = execute_one(
        engine,
        session,
        &Plan::Statement(Statement::Query(Box::new(query))),
        &default_store,
    )?;
    match result {
        QueryResult::Rows { columns, rows } => Ok((columns, rows)),
        QueryResult::Ok { .. } => Ok((vec![], vec![])),
    }
}

pub(crate) fn filter_rows_with_subqueries<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    rows: Vec<Row>,
    columns: &[String],
    filter: &WhereFilter,
) -> Result<Vec<Row>, ExecError> {
    let mut kept = Vec::new();
    for row in rows {
        if row_matches(engine, session, &row, columns, filter)? == Tri::True {
            kept.push(row);
        }
    }
    Ok(kept)
}

fn row_matches<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    row: &Row,
    columns: &[String],
    filter: &WhereFilter,
) -> Result<Tri, ExecError> {
    match filter {
        WhereFilter::Pred(pred) => match pred {
            Predicate::InSubquery {
                column,
                subquery,
                negated,
            } => {
                let matched =
                    match eval_in_subquery(engine, session, row, columns, column, subquery) {
                        Ok(v) => v,
                        Err(_) => return Ok(Tri::False),
                    };
                let tri = if matched { Tri::True } else { Tri::False };
                if *negated {
                    Ok(tri_not(tri))
                } else {
                    Ok(tri)
                }
            }
            Predicate::Exists { subquery, negated } => {
                let matched = match eval_exists(engine, session, row, columns, subquery) {
                    Ok(v) => v,
                    Err(_) => return Ok(Tri::False),
                };
                let tri = if matched { Tri::True } else { Tri::False };
                if *negated {
                    Ok(tri_not(tri))
                } else {
                    Ok(tri)
                }
            }
            Predicate::Expr(expr) => {
                let ready = materialize_scalar_subqueries(engine, session, row, columns, expr)?;
                match crate::expr::eval_expr(row, columns, &ready, Some(session)) {
                    Ok(value) if value.is_empty() => Ok(Tri::Unknown),
                    Ok(value) => Ok(if crate::expr::expr_is_truthy(&value) {
                        Tri::True
                    } else {
                        Tri::False
                    }),
                    Err(_) => Ok(crate::where_filter::predicate_tri(
                        row,
                        columns,
                        &Predicate::Expr(expr.clone()),
                        Some(session),
                    )),
                }
            }
            other => Ok(crate::where_filter::predicate_tri(
                row,
                columns,
                other,
                Some(session),
            )),
        },
        WhereFilter::And(parts) => {
            let mut saw_unknown = false;
            for part in parts {
                match row_matches(engine, session, row, columns, part)? {
                    Tri::False => return Ok(Tri::False),
                    Tri::Unknown => saw_unknown = true,
                    Tri::True => {}
                }
            }
            if saw_unknown {
                Ok(Tri::Unknown)
            } else {
                Ok(Tri::True)
            }
        }
        WhereFilter::Or(parts) => {
            let mut saw_unknown = false;
            for part in parts {
                match row_matches(engine, session, row, columns, part)? {
                    Tri::True => return Ok(Tri::True),
                    Tri::Unknown => saw_unknown = true,
                    Tri::False => {}
                }
            }
            if saw_unknown {
                Ok(Tri::Unknown)
            } else {
                Ok(Tri::False)
            }
        }
        WhereFilter::Not(inner) => Ok(tri_not(row_matches(engine, session, row, columns, inner)?)),
    }
}

fn eval_in_subquery<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    row: &Row,
    outer_columns: &[String],
    column: &str,
    subquery: &Query,
) -> Result<bool, ExecError> {
    let col_idx = crate::column_ref::resolve_column_index(outer_columns, column)?;
    let cell = row.get(col_idx).cloned().unwrap_or_default();

    if is_correlated(subquery, outer_columns) {
        let values = correlated_subquery_values(engine, session, row, outer_columns, subquery)?;
        return Ok(values.iter().any(|v| v == &cell));
    }

    let (_cols, sub_rows) = run_query(engine, session, subquery.clone())?;
    Ok(sub_rows
        .iter()
        .any(|r| r.first().map(|v| v == &cell).unwrap_or(false)))
}

fn eval_exists<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    row: &Row,
    outer_columns: &[String],
    subquery: &Query,
) -> Result<bool, ExecError> {
    if is_correlated(subquery, outer_columns) {
        let matched = correlated_subquery_rows(engine, session, row, outer_columns, subquery)?;
        return Ok(!matched.is_empty());
    }
    let (_cols, sub_rows) = run_query(engine, session, subquery.clone())?;
    Ok(!sub_rows.is_empty())
}

fn correlated_subquery_rows<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    outer_row: &Row,
    outer_columns: &[String],
    subquery: &Query,
) -> Result<Vec<Row>, ExecError> {
    let SetExpr::Select(select) = subquery.body.as_ref() else {
        return Err(ExecError::Message("subquery must be SELECT".into()));
    };
    let from = select
        .from
        .first()
        .ok_or_else(|| ExecError::Message("subquery requires FROM".into()))?;
    let (inner_cols, inner_rows) = scan_table_factor(engine, session, &from.relation)?;
    let Some(where_expr) = select.selection.as_ref() else {
        return Ok(inner_rows);
    };
    let eq_pairs = extract_correlation_equalities(where_expr, outer_columns, &inner_cols)?;
    Ok(inner_rows
        .into_iter()
        .filter(|inner| {
            eq_pairs.iter().all(|(outer_col, inner_col)| {
                let oi = outer_columns
                    .iter()
                    .position(|c| c.eq_ignore_ascii_case(outer_col));
                let ii = inner_cols
                    .iter()
                    .position(|c| c.eq_ignore_ascii_case(inner_col));
                match (oi, ii) {
                    (Some(o), Some(i)) => {
                        let left = outer_row.get(o).map(String::as_str).unwrap_or("");
                        let right = inner.get(i).map(String::as_str).unwrap_or("");
                        !left.is_empty() && left == right
                    }
                    _ => false,
                }
            })
        })
        .collect())
}

fn correlated_subquery_values<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    outer_row: &Row,
    outer_columns: &[String],
    subquery: &Query,
) -> Result<Vec<String>, ExecError> {
    let matched = correlated_subquery_rows(engine, session, outer_row, outer_columns, subquery)?;
    Ok(matched.iter().filter_map(|r| r.first().cloned()).collect())
}

fn is_correlated(subquery: &Query, outer_columns: &[String]) -> bool {
    let SetExpr::Select(select) = subquery.body.as_ref() else {
        return false;
    };
    if select
        .selection
        .as_ref()
        .is_some_and(|expr| references_outer_columns(expr, outer_columns))
    {
        return true;
    }
    select.projection.iter().any(|item| match item {
        SelectItem::UnnamedExpr(expr) | SelectItem::ExprWithAlias { expr, .. } => {
            references_outer_columns(expr, outer_columns)
        }
        _ => false,
    })
}

fn references_outer_columns(expr: &Expr, outer_columns: &[String]) -> bool {
    match expr {
        Expr::Identifier(id) => outer_columns
            .iter()
            .any(|column| crate::column_ref::bare_column(column).eq_ignore_ascii_case(&id.value)),
        Expr::CompoundIdentifier(parts) if parts.len() >= 2 => {
            let bare = parts.last().map(|id| id.value.as_str()).unwrap_or("");
            let qual = parts[parts.len() - 2].value.as_str();
            outer_columns.iter().any(|column| {
                crate::column_ref::bare_column(column).eq_ignore_ascii_case(bare)
                    && column
                        .rsplit_once('.')
                        .map(|(stored, _)| {
                            stored.eq_ignore_ascii_case(qual)
                                || stored
                                    .rsplit('.')
                                    .next()
                                    .is_some_and(|name| name.eq_ignore_ascii_case(qual))
                        })
                        .unwrap_or(true)
            })
        }
        Expr::CompoundIdentifier(parts) => parts.last().is_some_and(|id| {
            outer_columns.iter().any(|column| {
                crate::column_ref::bare_column(column).eq_ignore_ascii_case(&id.value)
            })
        }),
        Expr::BinaryOp { left, right, .. } => {
            references_outer_columns(left, outer_columns)
                || references_outer_columns(right, outer_columns)
        }
        Expr::UnaryOp { expr, .. } => references_outer_columns(expr, outer_columns),
        Expr::Nested(inner) => references_outer_columns(inner, outer_columns),
        _ => false,
    }
}

fn extract_correlation_equalities(
    expr: &Expr,
    outer_columns: &[String],
    inner_columns: &[String],
) -> Result<Vec<(String, String)>, ExecError> {
    let mut pairs = Vec::new();
    collect_eq_pairs(expr, outer_columns, inner_columns, &mut pairs)?;
    if pairs.is_empty() {
        return Err(ExecError::Message(
            "correlated subquery requires equality join".into(),
        ));
    }
    Ok(pairs)
}

fn collect_eq_pairs(
    expr: &Expr,
    outer_columns: &[String],
    inner_columns: &[String],
    out: &mut Vec<(String, String)>,
) -> Result<(), ExecError> {
    match expr {
        Expr::BinaryOp {
            left,
            op: sqlparser::ast::BinaryOperator::And,
            right,
        } => {
            collect_eq_pairs(left, outer_columns, inner_columns, out)?;
            collect_eq_pairs(right, outer_columns, inner_columns, out)?;
        }
        Expr::BinaryOp {
            left,
            op: sqlparser::ast::BinaryOperator::Eq,
            right,
        } => {
            if let Some(pair) = correlation_pair(left, right, outer_columns, inner_columns) {
                out.push(pair);
            }
        }
        Expr::Nested(inner) => collect_eq_pairs(inner, outer_columns, inner_columns, out)?,
        _ => {}
    }
    Ok(())
}

fn correlation_pair(
    left: &Expr,
    right: &Expr,
    outer_columns: &[String],
    inner_columns: &[String],
) -> Option<(String, String)> {
    if let (Some(o), Some(i)) = (
        expr_in_columns(left, outer_columns),
        expr_in_columns(right, inner_columns),
    ) {
        return Some((o, i));
    }
    if let (Some(i), Some(o)) = (
        expr_in_columns(left, inner_columns),
        expr_in_columns(right, outer_columns),
    ) {
        return Some((o, i));
    }
    None
}

fn expr_in_columns(expr: &Expr, columns: &[String]) -> Option<String> {
    match expr {
        Expr::Identifier(id) if columns.iter().any(|c| c.eq_ignore_ascii_case(&id.value)) => {
            Some(id.value.clone())
        }
        Expr::CompoundIdentifier(parts) => parts.last().and_then(|id| {
            if columns.iter().any(|c| c.eq_ignore_ascii_case(&id.value)) {
                Some(id.value.clone())
            } else {
                None
            }
        }),
        _ => None,
    }
}

pub(crate) fn eval_scalar_subquery<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    query: Query,
    outer_row: &Row,
    outer_columns: &[String],
) -> Result<String, ExecError> {
    let rows = if is_correlated(&query, outer_columns) {
        let rewritten =
            substitute_outer_references(engine, session, outer_row, outer_columns, &query)?;
        run_query(engine, session, rewritten)?.1
    } else {
        run_query(engine, session, query)?.1
    };
    match rows.len() {
        0 => Ok(String::new()),
        1 => Ok(rows[0].first().cloned().unwrap_or_default()),
        _ => Err(ExecError::Mysql {
            code: 1242,
            message: rusql_i18n::messages::sql_subquery_no_1_row(),
        }),
    }
}

fn substitute_outer_references<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    outer_row: &Row,
    outer_columns: &[String],
    query: &Query,
) -> Result<Query, ExecError> {
    let SetExpr::Select(select) = query.body.as_ref() else {
        return Ok(query.clone());
    };
    let (inner_columns, inner_alias) = if let Some(from) = select.from.first() {
        let (inner_columns, _) = scan_table_factor(engine, session, &from.relation)?;
        let inner_alias = match &from.relation {
            sqlparser::ast::TableFactor::Table { name, alias, .. } => alias
                .as_ref()
                .map(|alias| alias.name.value.clone())
                .or_else(|| name.0.last().map(|ident| ident.value.clone())),
            _ => None,
        };
        (inner_columns, inner_alias)
    } else {
        (Vec::new(), None)
    };
    let mut rewritten = query.clone();
    let SetExpr::Select(select) = rewritten.body.as_mut() else {
        return Ok(rewritten);
    };
    if let Some(selection) = select.selection.as_mut() {
        *selection = substitute_expr(
            selection,
            outer_row,
            outer_columns,
            &inner_columns,
            inner_alias.as_deref(),
        );
    }
    for item in &mut select.projection {
        match item {
            SelectItem::UnnamedExpr(expr) | SelectItem::ExprWithAlias { expr, .. } => {
                *expr = substitute_expr(
                    expr,
                    outer_row,
                    outer_columns,
                    &inner_columns,
                    inner_alias.as_deref(),
                );
            }
            _ => {}
        }
    }
    Ok(rewritten)
}

fn substitute_expr(
    expr: &Expr,
    outer_row: &Row,
    outer_columns: &[String],
    inner_columns: &[String],
    inner_alias: Option<&str>,
) -> Expr {
    if let Some(value) = outer_literal(expr, outer_row, outer_columns, inner_columns, inner_alias) {
        return value;
    }
    match expr {
        Expr::BinaryOp { left, op, right } => Expr::BinaryOp {
            left: Box::new(substitute_expr(
                left,
                outer_row,
                outer_columns,
                inner_columns,
                inner_alias,
            )),
            op: op.clone(),
            right: Box::new(substitute_expr(
                right,
                outer_row,
                outer_columns,
                inner_columns,
                inner_alias,
            )),
        },
        Expr::UnaryOp { op, expr } => Expr::UnaryOp {
            op: *op,
            expr: Box::new(substitute_expr(
                expr,
                outer_row,
                outer_columns,
                inner_columns,
                inner_alias,
            )),
        },
        Expr::Nested(inner) => Expr::Nested(Box::new(substitute_expr(
            inner,
            outer_row,
            outer_columns,
            inner_columns,
            inner_alias,
        ))),
        Expr::IsNull(inner) => Expr::IsNull(Box::new(substitute_expr(
            inner,
            outer_row,
            outer_columns,
            inner_columns,
            inner_alias,
        ))),
        Expr::IsNotNull(inner) => Expr::IsNotNull(Box::new(substitute_expr(
            inner,
            outer_row,
            outer_columns,
            inner_columns,
            inner_alias,
        ))),
        Expr::Subquery(query) => {
            let mut query = query.clone();
            if let SetExpr::Select(select) = query.body.as_mut() {
                if let Some(selection) = select.selection.as_mut() {
                    *selection = substitute_expr(
                        selection,
                        outer_row,
                        outer_columns,
                        inner_columns,
                        inner_alias,
                    );
                }
                for item in &mut select.projection {
                    if let SelectItem::UnnamedExpr(expr) | SelectItem::ExprWithAlias { expr, .. } =
                        item
                    {
                        *expr = substitute_expr(
                            expr,
                            outer_row,
                            outer_columns,
                            inner_columns,
                            inner_alias,
                        );
                    }
                }
            }
            Expr::Subquery(query)
        }
        other => other.clone(),
    }
}

fn outer_literal(
    expr: &Expr,
    outer_row: &Row,
    outer_columns: &[String],
    inner_columns: &[String],
    inner_alias: Option<&str>,
) -> Option<Expr> {
    let (qual, bare) = match expr {
        Expr::Identifier(id) => (None, id.value.as_str()),
        Expr::CompoundIdentifier(parts) if parts.len() >= 2 => (
            Some(parts[parts.len() - 2].value.as_str()),
            parts.last()?.value.as_str(),
        ),
        _ => return None,
    };
    if let Some(qual) = qual {
        if inner_alias.is_some_and(|alias| alias.eq_ignore_ascii_case(qual)) {
            return None;
        }
    } else if inner_columns
        .iter()
        .any(|column| column.eq_ignore_ascii_case(bare))
    {
        return None;
    }
    let index = outer_columns.iter().position(|column| {
        crate::column_ref::bare_column(column).eq_ignore_ascii_case(bare)
            && qual.map_or(true, |wanted| {
                column.rsplit_once('.').is_some_and(|(stored, _)| {
                    stored.eq_ignore_ascii_case(wanted)
                        || stored
                            .rsplit('.')
                            .next()
                            .is_some_and(|name| name.eq_ignore_ascii_case(wanted))
                }) || !column.contains('.')
            })
    })?;
    let cell = outer_row.get(index).map(String::as_str).unwrap_or("");
    Some(Expr::Value(sqlparser::ast::Value::SingleQuotedString(
        if cell.is_empty() {
            return Some(Expr::Value(sqlparser::ast::Value::Null));
        } else if cell == rusql_core::DISPLAY_EMPTY {
            String::new()
        } else {
            crate::expr::sql_text(cell).to_string()
        },
    )))
}

pub(crate) fn select_from_subquery<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    subquery: Query,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    run_query(engine, session, subquery)
}

pub(crate) fn filter_inline_rows<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    rows: Vec<Row>,
    columns: &[String],
    filter: &WhereFilter,
    column_collations: &[Collation],
    fulltext_table: Option<&str>,
) -> Result<Vec<Row>, ExecError> {
    crate::fulltext::guard_fulltext(engine, fulltext_table, filter)?;
    if filter_has_subquery(filter) {
        filter_rows_with_subqueries(engine, session, rows, columns, filter)
    } else {
        crate::where_filter::filter_rows_with_session(
            rows,
            columns,
            filter,
            column_collations,
            Some(session),
        )
    }
}

fn expr_has_subquery(expr: &Expr) -> bool {
    match expr {
        Expr::Subquery(_) | Expr::Exists { .. } | Expr::InSubquery { .. } => true,
        Expr::BinaryOp { left, right, .. } => expr_has_subquery(left) || expr_has_subquery(right),
        Expr::UnaryOp { expr, .. }
        | Expr::Nested(expr)
        | Expr::IsNull(expr)
        | Expr::IsNotNull(expr) => expr_has_subquery(expr),
        Expr::Tuple(items) => items.iter().any(expr_has_subquery),
        _ => false,
    }
}

pub(crate) fn expr_contains_subquery(expr: &Expr) -> bool {
    expr_has_subquery(expr)
}

pub(crate) fn materialize_scalar_subqueries<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    row: &Row,
    columns: &[String],
    expr: &Expr,
) -> Result<Expr, ExecError> {
    match expr {
        Expr::Subquery(query) => {
            let value = eval_scalar_subquery(engine, session, *query.clone(), row, columns)?;
            if value.is_empty() {
                Ok(Expr::Value(sqlparser::ast::Value::Null))
            } else if value == rusql_core::DISPLAY_EMPTY {
                Ok(Expr::Value(sqlparser::ast::Value::SingleQuotedString(
                    String::new(),
                )))
            } else {
                Ok(Expr::Value(sqlparser::ast::Value::SingleQuotedString(
                    crate::expr::sql_text(&value).to_string(),
                )))
            }
        }
        Expr::BinaryOp { left, op, right } => Ok(Expr::BinaryOp {
            left: Box::new(materialize_scalar_subqueries(
                engine, session, row, columns, left,
            )?),
            op: op.clone(),
            right: Box::new(materialize_scalar_subqueries(
                engine, session, row, columns, right,
            )?),
        }),
        Expr::UnaryOp { op, expr } => Ok(Expr::UnaryOp {
            op: *op,
            expr: Box::new(materialize_scalar_subqueries(
                engine, session, row, columns, expr,
            )?),
        }),
        Expr::Nested(inner) => Ok(Expr::Nested(Box::new(materialize_scalar_subqueries(
            engine, session, row, columns, inner,
        )?))),
        Expr::Tuple(items) => {
            let mut ready = Vec::with_capacity(items.len());
            for item in items {
                ready.push(materialize_scalar_subqueries(
                    engine, session, row, columns, item,
                )?);
            }
            Ok(Expr::Tuple(ready))
        }
        other => Ok(other.clone()),
    }
}

fn filter_has_subquery(filter: &WhereFilter) -> bool {
    match filter {
        WhereFilter::Pred(Predicate::InSubquery { .. } | Predicate::Exists { .. }) => true,
        WhereFilter::Pred(Predicate::Expr(expr)) => expr_has_subquery(expr),
        WhereFilter::And(parts) | WhereFilter::Or(parts) => parts.iter().any(filter_has_subquery),
        WhereFilter::Not(inner) => filter_has_subquery(inner),
        _ => false,
    }
}

pub(crate) fn parse_where_with_subqueries(
    selection: Option<&Expr>,
) -> Result<Option<WhereFilter>, ExecError> {
    parse_where_filter_extended(selection)
}

fn parse_where_filter_extended(selection: Option<&Expr>) -> Result<Option<WhereFilter>, ExecError> {
    let Some(expr) = selection else {
        return Ok(None);
    };
    let rewritten;
    let expr = if crate::where_filter::high_not_precedence() {
        rewritten = crate::where_filter::rewrite_high_not_precedence(expr);
        &rewritten
    } else {
        expr
    };
    Ok(Some(parse_or_extended(expr)?))
}

fn parse_or_extended(expr: &Expr) -> Result<WhereFilter, ExecError> {
    if let Expr::BinaryOp {
        left,
        op: sqlparser::ast::BinaryOperator::Or,
        right,
    } = expr
    {
        return Ok(WhereFilter::Or(vec![
            parse_or_extended(left)?,
            parse_or_extended(right)?,
        ]));
    }
    parse_and_extended(expr)
}

fn parse_and_extended(expr: &Expr) -> Result<WhereFilter, ExecError> {
    if let Expr::BinaryOp {
        left,
        op: sqlparser::ast::BinaryOperator::And,
        right,
    } = expr
    {
        return Ok(WhereFilter::And(vec![
            parse_and_extended(left)?,
            parse_and_extended(right)?,
        ]));
    }
    parse_not_extended(expr)
}

fn parse_not_extended(expr: &Expr) -> Result<WhereFilter, ExecError> {
    if let Expr::UnaryOp {
        op: sqlparser::ast::UnaryOperator::Not,
        expr: inner,
    } = expr
    {
        return Ok(WhereFilter::Not(Box::new(parse_not_extended(inner)?)));
    }
    if let Expr::Exists { subquery, negated } = expr {
        return Ok(WhereFilter::Pred(Predicate::Exists {
            subquery: subquery.clone(),
            negated: *negated,
        }));
    }
    Ok(WhereFilter::Pred(parse_predicate_extended(expr)?))
}

fn parse_predicate_extended(expr: &Expr) -> Result<Predicate, ExecError> {
    if let Expr::InSubquery {
        expr: inner,
        subquery,
        negated,
    } = expr
    {
        return Ok(Predicate::InSubquery {
            column: crate::where_filter::expr_column_name_public(inner)?,
            subquery: subquery.clone(),
            negated: *negated,
        });
    }
    crate::where_filter::parse_predicate_public(expr)
}
