//! WHERE clause parsing and row filtering (M20 + M45).

use crate::expr::eval_expr;
use crate::fulltext::{
    boolean_operator_feature, boolean_query_matches, match_document, natural_language_feature,
    query_expansion_feature,
};
use crate::ExecError;
use rusql_core::{Collation, Session, DEFAULT_COLLATION};
use rusql_sql::{parse_generation_expression, validate_functional_index_expression};
use rusql_storage::{parse_boolean_query, FulltextBooleanQuery, Row};
use sqlparser::ast::{BinaryOperator, Expr, Query, SearchModifier, Value};
use std::cell::Cell;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompareOp {
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
}

#[derive(Debug, Clone)]
pub(crate) struct LiteralPredicate {
    column: String,
    op: CompareOp,
    value: String,
}

#[derive(Debug, Clone)]
pub(crate) enum Predicate {
    Compare(LiteralPredicate),
    IsNull {
        column: String,
    },
    IsNotNull {
        column: String,
    },
    Like {
        column: String,
        pattern: String,
        negated: bool,
        escape: Option<String>,
    },
    Between {
        column: String,
        low: String,
        high: String,
        negated: bool,
    },
    In {
        column: String,
        values: Vec<String>,
        negated: bool,
    },
    InSubquery {
        column: String,
        subquery: Box<Query>,
        negated: bool,
    },
    Exists {
        subquery: Box<Query>,
        negated: bool,
    },
    /// `MATCH (cols) AGAINST (...)`.
    Fulltext {
        columns: Vec<String>,
        query: FulltextQuery,
    },
    /// Both sides are non-NULL literals, such as `1 = 1`.
    Const(bool),
    /// A boolean expression, such as `WHERE IF(a AND 1, 0, 1)`.
    Expr(Box<Expr>),
}

/// Boolean `MATCH` or a modifier this slice rejects after the index check.
#[derive(Debug, Clone)]
pub(crate) enum FulltextQuery {
    Boolean(FulltextBooleanQuery),
    /// SQL fragment passed to the i18n "not supported yet" message.
    Rejected(&'static str),
}

#[derive(Debug, Clone)]
pub(crate) enum WhereFilter {
    Pred(Predicate),
    And(Vec<WhereFilter>),
    Or(Vec<WhereFilter>),
    Not(Box<WhereFilter>),
}

pub(crate) fn literal_predicate(column: String, op: CompareOp, value: String) -> Predicate {
    Predicate::Compare(LiteralPredicate { column, op, value })
}

thread_local! {
    static HIGH_NOT_PRECEDENCE: Cell<bool> = const { Cell::new(false) };
}

/// Remember whether this statement parses `NOT` tighter than `BETWEEN`.
pub(crate) fn set_high_not_precedence(enabled: bool) -> bool {
    HIGH_NOT_PRECEDENCE.with(|flag| {
        let prev = flag.get();
        flag.set(enabled);
        prev
    })
}

pub(crate) fn high_not_precedence() -> bool {
    HIGH_NOT_PRECEDENCE.with(Cell::get)
}

/// MySQL `HIGH_NOT_PRECEDENCE`: `NOT a BETWEEN 1 AND 2` means `(NOT a) BETWEEN 1 AND 2`.
pub(crate) fn rewrite_high_not_precedence(expr: &Expr) -> Expr {
    match expr {
        Expr::Between {
            expr: inner,
            negated: true,
            low,
            high,
        } => Expr::Between {
            expr: Box::new(Expr::UnaryOp {
                op: sqlparser::ast::UnaryOperator::Not,
                expr: Box::new(rewrite_high_not_precedence(inner)),
            }),
            negated: false,
            low: Box::new(rewrite_high_not_precedence(low)),
            high: Box::new(rewrite_high_not_precedence(high)),
        },
        Expr::UnaryOp {
            op: sqlparser::ast::UnaryOperator::Not,
            expr: inner,
        } => {
            let rewritten = rewrite_high_not_precedence(inner);
            if let Expr::Between {
                expr: between_expr,
                negated: false,
                low,
                high,
            } = rewritten
            {
                Expr::Between {
                    expr: Box::new(Expr::UnaryOp {
                        op: sqlparser::ast::UnaryOperator::Not,
                        expr: between_expr,
                    }),
                    negated: false,
                    low,
                    high,
                }
            } else {
                Expr::UnaryOp {
                    op: sqlparser::ast::UnaryOperator::Not,
                    expr: Box::new(rewritten),
                }
            }
        }
        Expr::Nested(inner) => Expr::Nested(Box::new(rewrite_high_not_precedence(inner))),
        Expr::BinaryOp { left, op, right } => Expr::BinaryOp {
            left: Box::new(rewrite_high_not_precedence(left)),
            op: op.clone(),
            right: Box::new(rewrite_high_not_precedence(right)),
        },
        other => other.clone(),
    }
}

fn selection_for_parse(expr: &Expr) -> Expr {
    if high_not_precedence() {
        rewrite_high_not_precedence(expr)
    } else {
        expr.clone()
    }
}

pub(crate) fn parse_where_filter(
    selection: Option<&Expr>,
) -> Result<Option<WhereFilter>, ExecError> {
    let Some(expr) = selection else {
        return Ok(None);
    };
    let expr = selection_for_parse(expr);
    Ok(Some(parse_or(&expr)?))
}

pub(crate) fn filter_rows(
    rows: Vec<Row>,
    columns: &[String],
    filter: &WhereFilter,
    column_collations: &[Collation],
) -> Result<Vec<Row>, ExecError> {
    filter_rows_with_session(rows, columns, filter, column_collations, None)
}

pub(crate) fn filter_rows_with_session(
    rows: Vec<Row>,
    columns: &[String],
    filter: &WhereFilter,
    column_collations: &[Collation],
    session: Option<&Session>,
) -> Result<Vec<Row>, ExecError> {
    Ok(rows
        .into_iter()
        .filter(|r| row_matches_filter(r, columns, filter, column_collations, session) == Tri::True)
        .collect())
}

fn collation_at(column_collations: &[Collation], idx: usize) -> Collation {
    column_collations
        .get(idx)
        .copied()
        .unwrap_or(DEFAULT_COLLATION)
}

pub(crate) fn extract_eq_predicate(selection: Option<&Expr>) -> Option<(String, String)> {
    let filter = parse_where_filter(selection).ok()??;
    eq_predicate_from_filter(&filter)
}

pub(crate) fn eq_prefix_from_filter(filter: &WhereFilter) -> Vec<(String, String)> {
    match filter {
        WhereFilter::And(parts) => parts
            .iter()
            .filter_map(|part| {
                if let WhereFilter::Pred(Predicate::Compare(lit)) = part {
                    if lit.op == CompareOp::Eq {
                        return Some((lit.column.clone(), lit.value.clone()));
                    }
                }
                None
            })
            .collect(),
        WhereFilter::Pred(Predicate::Compare(lit)) if lit.op == CompareOp::Eq => {
            vec![(lit.column.clone(), lit.value.clone())]
        }
        _ => Vec::new(),
    }
}

pub(crate) fn eq_predicate_from_filter(filter: &WhereFilter) -> Option<(String, String)> {
    let WhereFilter::Pred(Predicate::Compare(pred)) = filter else {
        return None;
    };
    if pred.op != CompareOp::Eq {
        return None;
    }
    Some((pred.column.clone(), pred.value.clone()))
}

pub(crate) fn between_predicate_from_filter(
    filter: &WhereFilter,
) -> Option<(String, String, String)> {
    let WhereFilter::Pred(Predicate::Between {
        column,
        low,
        high,
        negated: false,
    }) = filter
    else {
        return None;
    };
    Some((column.clone(), low.clone(), high.clone()))
}

/// PK range for gap locks: `BETWEEN` or `>= low AND <= high` on one column (M161).
pub(crate) fn pk_range_from_filter(
    filter: &WhereFilter,
    pk_col: &str,
) -> Option<(String, bool, String, bool)> {
    if let Some((col, low, high)) = between_predicate_from_filter(filter) {
        if col.eq_ignore_ascii_case(pk_col) {
            return Some((low, true, high, true));
        }
        return None;
    }
    let WhereFilter::And(parts) = filter else {
        return None;
    };
    let mut low: Option<(String, bool)> = None;
    let mut high: Option<(String, bool)> = None;
    for part in parts {
        let WhereFilter::Pred(Predicate::Compare(pred)) = part else {
            return None;
        };
        if !pred.column.eq_ignore_ascii_case(pk_col) {
            return None;
        }
        match pred.op {
            CompareOp::Gt => low = Some((pred.value.clone(), false)),
            CompareOp::GtEq => low = Some((pred.value.clone(), true)),
            CompareOp::Lt => high = Some((pred.value.clone(), false)),
            CompareOp::LtEq => high = Some((pred.value.clone(), true)),
            CompareOp::Eq | CompareOp::NotEq => return None,
        }
    }
    let (low_val, low_inc) = low?;
    let (high_val, high_inc) = high?;
    Some((low_val, low_inc, high_val, high_inc))
}

fn parse_or(expr: &Expr) -> Result<WhereFilter, ExecError> {
    if let Expr::BinaryOp {
        left,
        op: BinaryOperator::Or,
        right,
    } = expr
    {
        return Ok(WhereFilter::Or(vec![parse_or(left)?, parse_or(right)?]));
    }
    parse_and(expr)
}

fn parse_and(expr: &Expr) -> Result<WhereFilter, ExecError> {
    if let Expr::BinaryOp {
        left,
        op: BinaryOperator::And,
        right,
    } = expr
    {
        return Ok(WhereFilter::And(vec![parse_and(left)?, parse_and(right)?]));
    }
    parse_not(expr)
}

fn parse_not(expr: &Expr) -> Result<WhereFilter, ExecError> {
    if let Expr::UnaryOp {
        op: sqlparser::ast::UnaryOperator::Not,
        expr: inner,
    } = expr
    {
        return Ok(WhereFilter::Not(Box::new(parse_not(inner)?)));
    }
    Ok(WhereFilter::Pred(parse_predicate(expr)?))
}

pub(crate) fn parse_predicate_public(expr: &Expr) -> Result<Predicate, ExecError> {
    parse_predicate(expr)
}

pub(crate) fn expr_column_name_public(expr: &Expr) -> Result<String, ExecError> {
    expr_column_name(expr)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tri {
    True,
    False,
    Unknown,
}

pub(crate) fn predicate_tri(
    row: &Row,
    columns: &[String],
    pred: &Predicate,
    session: Option<&Session>,
) -> Tri {
    row_matches_predicate_impl(row, columns, pred, &[], session)
}

fn tri_from_bool(value: bool) -> Tri {
    if value {
        Tri::True
    } else {
        Tri::False
    }
}

pub(crate) fn tri_not(value: Tri) -> Tri {
    match value {
        Tri::True => Tri::False,
        Tri::False => Tri::True,
        Tri::Unknown => Tri::Unknown,
    }
}

fn parse_predicate(expr: &Expr) -> Result<Predicate, ExecError> {
    if let Some(value) = const_comparison(expr) {
        return Ok(Predicate::Const(value));
    }
    match expr {
        Expr::IsNull(inner) => match expr_column_name(inner) {
            Ok(column) => Ok(Predicate::IsNull { column }),
            Err(_) => Ok(Predicate::Expr(Box::new(expr.clone()))),
        },
        Expr::IsNotNull(inner) => match expr_column_name(inner) {
            Ok(column) => Ok(Predicate::IsNotNull { column }),
            Err(_) => Ok(Predicate::Expr(Box::new(expr.clone()))),
        },
        Expr::Like {
            negated,
            expr: inner,
            pattern,
            escape_char,
            any: _,
        } => {
            if let Some(escape) = escape_char {
                let len = escape.chars().count();
                if len > 1 || (len == 0 && rusql_sql::no_backslash_escapes()) {
                    return Err(ExecError::Mysql {
                        code: 1210,
                        message: rusql_i18n::messages::sql_wrong_arguments("ESCAPE"),
                    });
                }
            }
            match expr_column_name(inner) {
                Ok(column) => Ok(Predicate::Like {
                    column,
                    pattern: expr_to_string(pattern)?,
                    negated: *negated,
                    escape: escape_char.clone(),
                }),
                Err(_) => Ok(Predicate::Expr(Box::new(expr.clone()))),
            }
        }
        Expr::Between {
            expr: inner,
            negated,
            low,
            high,
        } => match (
            expr_column_name(inner),
            expr_to_string(low),
            expr_to_string(high),
        ) {
            (Ok(column), Ok(low), Ok(high)) => Ok(Predicate::Between {
                column,
                low,
                high,
                negated: *negated,
            }),
            _ => Ok(Predicate::Expr(Box::new(expr.clone()))),
        },
        Expr::InList {
            expr: inner,
            list,
            negated,
        } => {
            let values = list
                .iter()
                .map(expr_to_string)
                .collect::<Result<Vec<_>, _>>();
            match (expr_column_name(inner), values) {
                (Ok(column), Ok(values)) => Ok(Predicate::In {
                    column,
                    values,
                    negated: *negated,
                }),
                _ => Ok(Predicate::Expr(Box::new(expr.clone()))),
            }
        }
        Expr::MatchAgainst {
            columns,
            match_value,
            opt_search_modifier,
        } => Ok(Predicate::Fulltext {
            columns: columns.iter().map(|ident| ident.value.clone()).collect(),
            query: fulltext_query_from_match(match_value, opt_search_modifier.as_ref()),
        }),
        _ => match parse_literal_predicate(expr) {
            Ok(pred) => Ok(Predicate::Compare(pred)),
            Err(_) => Ok(Predicate::Expr(Box::new(expr.clone()))),
        },
    }
}

fn empty_boolean_query() -> FulltextBooleanQuery {
    FulltextBooleanQuery {
        required: Vec::new(),
        excluded: Vec::new(),
        optional: Vec::new(),
    }
}

fn fulltext_query_from_match(value: &Value, modifier: Option<&SearchModifier>) -> FulltextQuery {
    match modifier {
        None | Some(SearchModifier::InNaturalLanguageMode) => {
            FulltextQuery::Rejected(natural_language_feature())
        }
        Some(
            SearchModifier::WithQueryExpansion
            | SearchModifier::InNaturalLanguageModeWithQueryExpansion,
        ) => FulltextQuery::Rejected(query_expansion_feature()),
        Some(SearchModifier::InBooleanMode) => {
            let text = match value {
                Value::SingleQuotedString(text)
                | Value::DoubleQuotedString(text)
                | Value::NationalStringLiteral(text) => text.as_str(),
                Value::Null => return FulltextQuery::Boolean(empty_boolean_query()),
                _ => return FulltextQuery::Rejected(boolean_operator_feature()),
            };
            match parse_boolean_query(text) {
                Ok(query) => FulltextQuery::Boolean(query),
                Err(_) => FulltextQuery::Rejected(boolean_operator_feature()),
            }
        }
    }
}

pub(crate) fn filter_contains_fulltext(filter: &WhereFilter) -> bool {
    match filter {
        WhereFilter::Pred(Predicate::Fulltext { .. }) => true,
        WhereFilter::And(parts) | WhereFilter::Or(parts) => {
            parts.iter().any(filter_contains_fulltext)
        }
        WhereFilter::Not(inner) => filter_contains_fulltext(inner),
        WhereFilter::Pred(_) => false,
    }
}

fn parse_literal_predicate(expr: &Expr) -> Result<LiteralPredicate, ExecError> {
    let Expr::BinaryOp { left, op, right } = expr else {
        return Err(ExecError::Message(format!(
            "unsupported WHERE expression: {expr:?}"
        )));
    };
    let column = lookup_predicate_key(left)?;
    let op = match op {
        BinaryOperator::Eq => CompareOp::Eq,
        BinaryOperator::NotEq => CompareOp::NotEq,
        BinaryOperator::Lt => CompareOp::Lt,
        BinaryOperator::LtEq => CompareOp::LtEq,
        BinaryOperator::Gt => CompareOp::Gt,
        BinaryOperator::GtEq => CompareOp::GtEq,
        other => {
            return Err(ExecError::Message(format!(
                "unsupported WHERE operator: {other:?}"
            )))
        }
    };
    let value = expr_to_string(right)?;
    Ok(LiteralPredicate { column, op, value })
}

fn row_matches_filter(
    row: &Row,
    columns: &[String],
    filter: &WhereFilter,
    column_collations: &[Collation],
    session: Option<&Session>,
) -> Tri {
    match filter {
        WhereFilter::Pred(pred) => {
            row_matches_predicate_impl(row, columns, pred, column_collations, session)
        }
        WhereFilter::And(parts) => {
            let mut saw_unknown = false;
            for part in parts {
                match row_matches_filter(row, columns, part, column_collations, session) {
                    Tri::False => return Tri::False,
                    Tri::Unknown => saw_unknown = true,
                    Tri::True => {}
                }
            }
            if saw_unknown {
                Tri::Unknown
            } else {
                Tri::True
            }
        }
        WhereFilter::Or(parts) => {
            let mut saw_unknown = false;
            for part in parts {
                match row_matches_filter(row, columns, part, column_collations, session) {
                    Tri::True => return Tri::True,
                    Tri::Unknown => saw_unknown = true,
                    Tri::False => {}
                }
            }
            if saw_unknown {
                Tri::Unknown
            } else {
                Tri::False
            }
        }
        WhereFilter::Not(inner) => tri_not(row_matches_filter(
            row,
            columns,
            inner,
            column_collations,
            session,
        )),
    }
}

fn row_matches_predicate_impl(
    row: &Row,
    columns: &[String],
    pred: &Predicate,
    column_collations: &[Collation],
    session: Option<&Session>,
) -> Tri {
    match pred {
        Predicate::Compare(p) => {
            let col_idx = crate::column_ref::resolve_column_index(columns, &p.column).ok();
            match col_idx {
                Some(i) => row
                    .get(i)
                    .map(|cell| {
                        if is_null_cell(cell) {
                            Tri::Unknown
                        } else {
                            let collation = collation_at(column_collations, i);
                            tri_from_bool(compare_values(cell, p.op, &p.value, collation))
                        }
                    })
                    .unwrap_or(Tri::False),
                None => eval_predicate_key(row, columns, &p.column)
                    .map(|cell| {
                        if is_null_cell(&cell) {
                            Tri::Unknown
                        } else {
                            tri_from_bool(compare_values(&cell, p.op, &p.value, DEFAULT_COLLATION))
                        }
                    })
                    .unwrap_or(Tri::False),
            }
        }
        Predicate::IsNull { column } => {
            let col_idx = crate::column_ref::resolve_column_index(columns, column).ok();
            tri_from_bool(
                col_idx
                    .and_then(|i| row.get(i))
                    .map(|cell| is_null_cell(cell.as_str()))
                    .unwrap_or(true),
            )
        }
        Predicate::IsNotNull { column } => {
            let col_idx = crate::column_ref::resolve_column_index(columns, column).ok();
            tri_from_bool(
                col_idx
                    .and_then(|i| row.get(i))
                    .map(|cell| !is_null_cell(cell.as_str()))
                    .unwrap_or(false),
            )
        }
        Predicate::Like {
            column,
            pattern,
            negated,
            escape,
        } => {
            let col_idx = crate::column_ref::resolve_column_index(columns, column).ok();
            let matched = match col_idx {
                Some(i) => match row.get(i) {
                    Some(cell) if is_null_cell(cell) => Tri::Unknown,
                    Some(cell) => {
                        let collation = collation_at(column_collations, i);
                        tri_from_bool(like_match(cell, pattern, escape.as_deref(), collation))
                    }
                    None => Tri::False,
                },
                None => Tri::False,
            };
            if *negated {
                tri_not(matched)
            } else {
                matched
            }
        }
        Predicate::Between {
            column,
            low,
            high,
            negated,
        } => {
            let col_idx = crate::column_ref::resolve_column_index(columns, column).ok();
            let matched = match col_idx {
                Some(i) => match row.get(i) {
                    Some(cell) if is_null_cell(cell) => Tri::Unknown,
                    Some(cell) => {
                        let collation = collation_at(column_collations, i);
                        tri_from_bool(between_inclusive(cell, low, high, collation))
                    }
                    None => Tri::False,
                },
                None => Tri::False,
            };
            if *negated {
                tri_not(matched)
            } else {
                matched
            }
        }
        Predicate::In {
            column,
            values,
            negated,
        } => {
            let col_idx = crate::column_ref::resolve_column_index(columns, column).ok();
            let matched = match col_idx {
                Some(i) => match row.get(i) {
                    Some(cell) if is_null_cell(cell) => Tri::Unknown,
                    Some(cell) => {
                        let collation = collation_at(column_collations, i);
                        tri_from_bool(values.iter().any(|v| collation.eq(cell, v)))
                    }
                    None => Tri::False,
                },
                None => Tri::False,
            };
            if *negated {
                tri_not(matched)
            } else {
                matched
            }
        }
        Predicate::Const(value) => tri_from_bool(*value),
        Predicate::Expr(expr) => match eval_expr(row, columns, expr, session) {
            Ok(value) if is_null_cell(&value) => Tri::Unknown,
            Ok(value) => tri_from_bool(crate::expr::expr_is_truthy(&value)),
            Err(_) => Tri::False,
        },
        Predicate::InSubquery { .. } | Predicate::Exists { .. } => Tri::False,
        Predicate::Fulltext {
            columns: match_columns,
            query,
        } => {
            let FulltextQuery::Boolean(query) = query else {
                return Tri::False;
            };
            let text = match_document(row, columns, match_columns);
            tri_from_bool(boolean_query_matches(&text, query))
        }
    }
}

fn const_comparison(expr: &Expr) -> Option<bool> {
    let Expr::BinaryOp { left, op, right } = expr else {
        return None;
    };
    let left = non_null_literal(left)?;
    let right = non_null_literal(right)?;
    let op = match op {
        BinaryOperator::Eq => CompareOp::Eq,
        BinaryOperator::NotEq => CompareOp::NotEq,
        BinaryOperator::Lt => CompareOp::Lt,
        BinaryOperator::LtEq => CompareOp::LtEq,
        BinaryOperator::Gt => CompareOp::Gt,
        BinaryOperator::GtEq => CompareOp::GtEq,
        _ => return None,
    };
    Some(compare_values(&left, op, &right, DEFAULT_COLLATION))
}

fn non_null_literal(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Value(Value::Number(n, _)) => Some(n.clone()),
        Expr::Value(Value::SingleQuotedString(s) | Value::DoubleQuotedString(s)) => Some(s.clone()),
        Expr::Nested(inner) => non_null_literal(inner),
        _ => None,
    }
}

fn compare_values(cell: &str, op: CompareOp, literal: &str, collation: Collation) -> bool {
    let cell = sql_text(cell);
    let literal = sql_text(literal);
    if let (Ok(a), Ok(b)) = (cell.parse::<i64>(), literal.parse::<i64>()) {
        return match op {
            CompareOp::Eq => a == b,
            CompareOp::NotEq => a != b,
            CompareOp::Lt => a < b,
            CompareOp::LtEq => a <= b,
            CompareOp::Gt => a > b,
            CompareOp::GtEq => a >= b,
        };
    }
    match op {
        CompareOp::Eq => collation.eq(cell, literal),
        CompareOp::NotEq => !collation.eq(cell, literal),
        CompareOp::Lt => collation.compare(cell, literal).is_lt(),
        CompareOp::LtEq => {
            matches!(
                collation.compare(cell, literal),
                std::cmp::Ordering::Less | std::cmp::Ordering::Equal
            )
        }
        CompareOp::Gt => collation.compare(cell, literal).is_gt(),
        CompareOp::GtEq => {
            matches!(
                collation.compare(cell, literal),
                std::cmp::Ordering::Greater | std::cmp::Ordering::Equal
            )
        }
    }
}

/// SQL LIKE with `%` and `_`. Default escape is `\` unless `NO_BACKSLASH_ESCAPES`.
fn like_match(cell: &str, pattern: &str, escape: Option<&str>, collation: Collation) -> bool {
    let escape = match escape {
        Some("") => None,
        Some(text) => text.chars().next(),
        None if rusql_sql::no_backslash_escapes() => None,
        None => Some('\\'),
    };
    crate::expr::sql_like_match(sql_text(cell), pattern, escape, collation)
}

fn between_inclusive(cell: &str, low: &str, high: &str, collation: Collation) -> bool {
    if let (Ok(c), Ok(lo), Ok(hi)) = (cell.parse::<i64>(), low.parse::<i64>(), high.parse::<i64>())
    {
        return lo <= c && c <= hi;
    }
    if collation.compare(low, high) != std::cmp::Ordering::Greater {
        collation.compare(cell, low).is_ge() && collation.compare(cell, high).is_le()
    } else {
        false
    }
}

fn is_null_cell(cell: &str) -> bool {
    cell.is_empty()
}

fn sql_text(value: &str) -> &str {
    if value == rusql_core::DISPLAY_EMPTY {
        ""
    } else {
        value
    }
}

pub(crate) fn literal_expr_to_string(expr: &Expr) -> Result<String, ExecError> {
    expr_to_string(expr)
}

fn expr_to_string(expr: &Expr) -> Result<String, ExecError> {
    match expr {
        Expr::Value(Value::Null) => Ok(String::new()),
        Expr::Value(Value::Number(n, _)) => Ok(n.clone()),
        Expr::Value(Value::SingleQuotedString(s) | Value::DoubleQuotedString(s)) => {
            if s.is_empty() {
                Ok(rusql_core::DISPLAY_EMPTY.to_string())
            } else {
                Ok(s.clone())
            }
        }
        Expr::Value(Value::HexStringLiteral(hex)) => {
            let digits = hex.trim_start_matches("0x").trim_start_matches("0X");
            u64::from_str_radix(digits, 16)
                .map(|n| n.to_string())
                .map_err(|_| ExecError::Message(format!("unsupported hex literal: {hex}")))
        }
        Expr::Identifier(id) if id.value.eq_ignore_ascii_case("default") => Ok("DEFAULT".into()),
        other => Err(ExecError::Message(format!("unsupported expr: {other:?}"))),
    }
}

fn lookup_predicate_key(expr: &Expr) -> Result<String, ExecError> {
    if let Ok(name) = expr_column_name(expr) {
        return Ok(name);
    }
    // Arithmetic such as `n + 1` stays a functional-index key.
    if let Ok(sql) = validate_functional_index_expression(expr) {
        return Ok(sql);
    }
    // SQLTools filters with `UPPER(TABLE_TYPE)` and `LOCATE(LOWER(ROUTINE_TYPE), …)`.
    // Those calls are row expressions, not index keys.
    if matches!(expr, Expr::Function(_)) {
        return Ok(expr.to_string());
    }
    validate_functional_index_expression(expr).map_err(|e| ExecError::Message(e.to_string()))
}

fn expr_column_name(expr: &Expr) -> Result<String, ExecError> {
    crate::column_ref::column_ref_name(expr)
        .ok_or_else(|| ExecError::Message(format!("unsupported WHERE column: {expr:?}")))
}

fn eval_predicate_key(row: &Row, columns: &[String], key: &str) -> Option<String> {
    if columns.iter().any(|c| c.eq_ignore_ascii_case(key)) {
        return None;
    }
    let expr = parse_generation_expression(key).ok()?;
    eval_expr(row, columns, &expr, None).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusql_sql::parse;

    fn filter_sql(sql: &str) -> Vec<Row> {
        let stmt = parse(sql).unwrap().into_iter().next().unwrap();
        let sqlparser::ast::Statement::Query(q) = stmt else {
            panic!("expected query");
        };
        let sqlparser::ast::SetExpr::Select(select) = q.body.as_ref() else {
            panic!("expected select");
        };
        let filter = parse_where_filter(select.selection.as_ref())
            .unwrap()
            .unwrap();
        let columns = vec!["id".into(), "name".into()];
        let rows = vec![
            vec!["1".into(), "alice".into()],
            vec!["2".into(), "bob".into()],
            vec!["3".into(), "carol".into()],
        ];
        filter_rows(rows, &columns, &filter, &[]).unwrap()
    }

    #[test]
    fn collation_case_insensitive_eq() {
        let out = filter_sql("SELECT * FROM t WHERE name = 'ALICE'");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0][1], "alice");
    }

    #[test]
    fn where_drops_unknown_not() {
        let columns = vec!["a".into()];
        let rows = vec![vec!["0".into()], vec!["1".into()], vec![String::new()]];
        let stmt = parse("SELECT a FROM t WHERE NOT (a AND 1)")
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        let sqlparser::ast::Statement::Query(q) = stmt else {
            panic!("expected query");
        };
        let sqlparser::ast::SetExpr::Select(select) = q.body.as_ref() else {
            panic!("expected select");
        };
        let filter = parse_where_filter(select.selection.as_ref())
            .unwrap()
            .unwrap();
        let out = filter_rows(rows, &columns, &filter, &[]).unwrap();
        assert_eq!(out, vec![vec!["0".to_string()]]);
    }

    #[test]
    fn where_not_parenthesized_between_drops_null() {
        let columns = vec!["a".into()];
        let rows = vec![vec!["0".into()], vec!["1".into()], vec![String::new()]];
        let stmt = parse("SELECT a FROM t WHERE NOT (a BETWEEN 2 AND 3)")
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        let sqlparser::ast::Statement::Query(q) = stmt else {
            panic!("expected query");
        };
        let sqlparser::ast::SetExpr::Select(select) = q.body.as_ref() else {
            panic!("expected select");
        };
        let filter = parse_where_filter(select.selection.as_ref())
            .unwrap()
            .unwrap();
        let out = filter_rows(rows, &columns, &filter, &[]).unwrap();
        assert_eq!(out, vec![vec!["0".to_string()], vec!["1".to_string()]]);
    }

    #[test]
    fn high_not_precedence_rewrites_not_between() {
        let columns = vec!["a".into()];
        let rows = vec![vec!["0".into()], vec!["1".into()], vec![String::new()]];
        let stmt = parse("SELECT a FROM t WHERE NOT a BETWEEN 2 AND 3")
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        let sqlparser::ast::Statement::Query(q) = stmt else {
            panic!("expected query");
        };
        let sqlparser::ast::SetExpr::Select(select) = q.body.as_ref() else {
            panic!("expected select");
        };
        let prev = set_high_not_precedence(true);
        let filter = parse_where_filter(select.selection.as_ref())
            .unwrap()
            .unwrap();
        set_high_not_precedence(prev);
        let out = filter_rows(rows, &columns, &filter, &[]).unwrap();
        assert!(out.is_empty());
    }

    #[test]
    fn or_predicate() {
        let out = filter_sql("SELECT * FROM t WHERE id = 1 OR id = 3");
        assert_eq!(out.len(), 2);
        assert_eq!(out[0][0], "1");
        assert_eq!(out[1][0], "3");
    }

    #[test]
    fn and_or_precedence() {
        let out = filter_sql("SELECT * FROM t WHERE id = 1 OR id = 2 AND name = 'bob'");
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn like_prefix_wildcard() {
        let out = filter_sql("SELECT * FROM t WHERE name LIKE 'a%'");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0][1], "alice");
    }

    #[test]
    fn between_inclusive() {
        let out = filter_sql("SELECT * FROM t WHERE id BETWEEN 2 AND 3");
        assert_eq!(out.len(), 2);
        assert_eq!(out[0][0], "2");
        assert_eq!(out[1][0], "3");
    }

    #[test]
    fn in_list() {
        let out = filter_sql("SELECT * FROM t WHERE id IN (1, 3)");
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn not_in_list() {
        let out = filter_sql("SELECT * FROM t WHERE id NOT IN (1, 3)");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0][0], "2");
    }

    #[test]
    fn not_like() {
        let out = filter_sql("SELECT * FROM t WHERE name NOT LIKE 'a%'");
        assert_eq!(out.len(), 2);
    }
}
