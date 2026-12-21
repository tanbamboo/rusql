//! GROUP BY, HAVING, and aggregate functions (M43).

use crate::where_filter::{filter_rows, literal_predicate, CompareOp, Predicate, WhereFilter};
use crate::ExecError;
use rusql_storage::Row;
use sqlparser::ast::{
    Expr, Function, FunctionArg, FunctionArgExpr, FunctionArguments, GroupByExpr, ObjectName,
    Select, SelectItem,
};
use std::collections::HashMap;

#[derive(Debug, Clone)]
enum AggFn {
    CountStar,
    /// `COUNT(NULL)`: the argument is never a row value.
    CountNone,
    CountCol(String),
    CountExpr(Expr),
    Sum(Expr),
    Min(Expr),
    Max(Expr),
    Avg(Expr),
}

#[derive(Debug, Clone)]
enum ProjItem {
    GroupCol { col: String, alias: Option<String> },
    Aggregate { func: AggFn, alias: Option<String> },
    Literal { value: String, name: String },
    Computed { expr: Expr, alias: Option<String> },
}

pub fn select_has_group_by(select: &Select) -> bool {
    match &select.group_by {
        GroupByExpr::Expressions(exprs, _) => !exprs.is_empty(),
        GroupByExpr::All(_) => false,
    }
}

pub fn execute_group_by(
    select: &Select,
    table_columns: &[String],
    mut rows: Vec<Row>,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    let group_exprs = match &select.group_by {
        GroupByExpr::Expressions(exprs, _) if !exprs.is_empty() => exprs.clone(),
        GroupByExpr::All(_) => {
            return Err(ExecError::Message("GROUP BY ALL not supported".into()));
        }
        _ => return Err(ExecError::Message("GROUP BY required".into())),
    };

    for expr in &group_exprs {
        if matches!(expr, Expr::Function(func) if parse_agg_fn(&Expr::Function(func.clone()))?.is_some())
        {
            return Err(ExecError::Mysql {
                code: 1111,
                message: rusql_i18n::messages::sql_invalid_group_function(),
            });
        }
    }

    let proj = parse_projection(select, table_columns, &group_exprs)?;
    validate_only_full_group_by(&proj, &group_exprs)?;

    let mut groups: HashMap<String, Vec<Row>> = HashMap::new();
    for row in rows.drain(..) {
        let key = group_key_exprs(&row, table_columns, &group_exprs)?;
        groups.entry(key).or_default().push(row);
    }

    let out_columns: Vec<String> = proj
        .iter()
        .map(|p| match p {
            ProjItem::GroupCol { alias, col } => alias.clone().unwrap_or_else(|| col.clone()),
            ProjItem::Aggregate { func, alias } => {
                alias.clone().unwrap_or_else(|| agg_display_name(func))
            }
            ProjItem::Literal { name, .. } => name.clone(),
            ProjItem::Computed { expr, alias } => alias.clone().unwrap_or_else(|| expr.to_string()),
        })
        .collect();

    let extras = having_aggregate_columns(select.having.as_ref(), &out_columns);
    let mut filter_columns = out_columns.clone();
    for (_, display) in &extras {
        filter_columns.push(display.clone());
    }

    let mut out_rows = Vec::with_capacity(groups.len());
    for (_key, group_rows) in groups {
        let mut out_row = Vec::with_capacity(proj.len() + extras.len());
        for item in &proj {
            match item {
                ProjItem::GroupCol { col, .. } => {
                    let idx = column_index(table_columns, col)?;
                    out_row.push(group_rows[0][idx].clone());
                }
                ProjItem::Aggregate { func, .. } => {
                    out_row.push(compute_agg(func, &group_rows, table_columns)?);
                }
                ProjItem::Literal { value, .. } => out_row.push(value.clone()),
                ProjItem::Computed { expr, .. } => {
                    let rewritten = replace_aggregates(expr, table_columns, &group_rows)?;
                    out_row.push(crate::expr::eval_expr(
                        &group_rows[0],
                        table_columns,
                        &rewritten,
                        None,
                    )?);
                }
            }
        }
        for (func, _) in &extras {
            out_row.push(compute_agg(func, &group_rows, table_columns)?);
        }
        out_rows.push(out_row);
    }

    if let Some(having) = select.having.as_ref() {
        let filter = parse_having(having, &filter_columns)?;
        out_rows = filter_rows(out_rows, &filter_columns, &filter, &[])?;
        let visible = out_columns.len();
        for row in &mut out_rows {
            row.truncate(visible);
        }
    }

    Ok((out_columns, out_rows))
}

fn parse_projection(
    select: &Select,
    table_columns: &[String],
    group_exprs: &[Expr],
) -> Result<Vec<ProjItem>, ExecError> {
    let mut items = Vec::with_capacity(select.projection.len());
    for sel_item in &select.projection {
        let (expr, alias) = match sel_item {
            SelectItem::UnnamedExpr(expr) => (expr, None),
            SelectItem::ExprWithAlias { expr, alias } => (expr, Some(alias.value.clone())),
            other => {
                return Err(ExecError::Message(format!(
                    "unsupported SELECT item in GROUP BY query: {other:?}"
                )))
            }
        };
        if let Some(func) = parse_agg_fn(expr)? {
            items.push(ProjItem::Aggregate { func, alias });
        } else if let Some(value) = literal_select_value(expr) {
            let name = alias.unwrap_or_else(|| match expr {
                Expr::Value(sqlparser::ast::Value::Null) => "NULL".into(),
                other => other.to_string(),
            });
            items.push(ProjItem::Literal { value, name });
        } else if expr_contains_aggregate(expr) || expr_column_name(expr).is_err() {
            items.push(ProjItem::Computed {
                expr: expr.clone(),
                alias,
            });
        } else {
            let col = expr_column_name(expr)?;
            if !group_exprs
                .iter()
                .any(|g| expr_column_name(g).ok().as_deref() == Some(&col))
            {
                return Err(ExecError::Mysql {
                    code: 1055,
                    message: rusql_i18n::messages::sql_not_in_group_by(&col),
                });
            }
            let _ = column_index(table_columns, &col)?;
            items.push(ProjItem::GroupCol { col, alias });
        }
    }
    Ok(items)
}

fn validate_only_full_group_by(proj: &[ProjItem], group_exprs: &[Expr]) -> Result<(), ExecError> {
    let group_names: Vec<String> = group_exprs
        .iter()
        .filter_map(|expr| expr_column_name(expr).ok())
        .collect();
    let group_sql: Vec<String> = group_exprs.iter().map(|expr| expr.to_string()).collect();
    for item in proj {
        match item {
            ProjItem::GroupCol { col, .. } => {
                if !group_names.iter().any(|g| g.eq_ignore_ascii_case(col)) {
                    return Err(ExecError::Mysql {
                        code: 1055,
                        message: rusql_i18n::messages::sql_not_in_group_by(col),
                    });
                }
            }
            ProjItem::Computed { expr, .. } if !expr_contains_aggregate(expr) => {
                let sql = expr.to_string();
                let grouped = group_sql.iter().any(|g| g.eq_ignore_ascii_case(&sql))
                    || expr_column_name(expr).ok().is_some_and(|col| {
                        group_names.iter().any(|g| g.eq_ignore_ascii_case(&col))
                    });
                if !grouped {
                    return Err(ExecError::Mysql {
                        code: 1055,
                        message: rusql_i18n::messages::sql_not_in_group_by(&sql),
                    });
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn parse_agg_fn(expr: &Expr) -> Result<Option<AggFn>, ExecError> {
    let Expr::Function(func) = expr else {
        return Ok(None);
    };
    let name = object_name_last(&func.name)?.to_ascii_uppercase();
    match name.as_str() {
        "COUNT" => {
            let arg = single_function_arg(func)?;
            Ok(Some(match arg {
                FunctionArgExpr::Wildcard => AggFn::CountStar,
                FunctionArgExpr::Expr(inner) => match count_literal(&inner) {
                    // `COUNT(1)` and other non-NULL literals count every row.
                    Some(true) => AggFn::CountStar,
                    // `COUNT(NULL)` is always zero.
                    Some(false) => AggFn::CountNone,
                    None => match expr_column_name(&inner) {
                        Ok(col) => AggFn::CountCol(col),
                        Err(_) => AggFn::CountExpr(inner),
                    },
                },
                other => {
                    return Err(ExecError::Message(format!(
                        "unsupported COUNT argument: {other:?}"
                    )))
                }
            }))
        }
        "SUM" => Ok(Some(AggFn::Sum(function_arg_expr(func)?))),
        "MIN" => Ok(Some(AggFn::Min(function_arg_expr(func)?))),
        "MAX" => Ok(Some(AggFn::Max(function_arg_expr(func)?))),
        "AVG" => Ok(Some(AggFn::Avg(function_arg_expr(func)?))),
        _ => Ok(None),
    }
}

fn function_arg_expr(func: &Function) -> Result<Expr, ExecError> {
    match &func.args {
        FunctionArguments::List(list) if list.args.len() == 1 => match &list.args[0] {
            FunctionArg::Unnamed(arg) | FunctionArg::Named { arg, .. } => match arg {
                FunctionArgExpr::Expr(expr) => Ok(expr.clone()),
                other => Err(ExecError::Message(format!(
                    "unsupported function argument: {other:?}"
                ))),
            },
            other => Err(ExecError::Message(format!(
                "unsupported function argument: {other:?}"
            ))),
        },
        other => Err(ExecError::Message(format!(
            "unsupported aggregate arguments: {other:?}"
        ))),
    }
}

fn single_function_arg(func: &Function) -> Result<FunctionArgExpr, ExecError> {
    match &func.args {
        FunctionArguments::List(list) if list.args.len() == 1 => match &list.args[0] {
            FunctionArg::Unnamed(arg) | FunctionArg::Named { arg, .. } => Ok(arg.clone()),
            other => Err(ExecError::Message(format!(
                "unsupported function argument: {other:?}"
            ))),
        },
        other => Err(ExecError::Message(format!(
            "unsupported COUNT arguments: {other:?}"
        ))),
    }
}

fn compute_agg(func: &AggFn, rows: &[Row], table_columns: &[String]) -> Result<String, ExecError> {
    match func {
        AggFn::CountStar => Ok(rows.len().to_string()),
        AggFn::CountNone => Ok("0".into()),
        AggFn::CountCol(col) => {
            let idx = column_index(table_columns, col)?;
            let n = rows.iter().filter(|r| !r[idx].is_empty()).count();
            Ok(n.to_string())
        }
        AggFn::CountExpr(expr) => {
            let mut n = 0usize;
            for value in agg_values(rows, table_columns, expr)? {
                if !value.is_empty() {
                    n += 1;
                }
            }
            Ok(n.to_string())
        }
        AggFn::Sum(expr) => {
            let mut sum = 0.0f64;
            let mut scale = 0u32;
            let mut any = false;
            for value in agg_values(rows, table_columns, expr)? {
                if !value.is_empty() {
                    let text = agg_text(&value);
                    sum += text
                        .parse::<f64>()
                        .map_err(|_| ExecError::Message(format!("SUM on non-numeric '{text}'")))?;
                    scale = scale.max(decimal_scale(text));
                    any = true;
                }
            }
            Ok(if any {
                format_scaled(sum, scale)
            } else {
                sql_null()
            })
        }
        AggFn::Min(expr) => extremum(rows, table_columns, expr, true),
        AggFn::Max(expr) => extremum(rows, table_columns, expr, false),
        AggFn::Avg(expr) => {
            let mut sum = 0.0f64;
            let mut n = 0u64;
            for value in agg_values(rows, table_columns, expr)? {
                if !value.is_empty() {
                    let text = agg_text(&value);
                    sum += text
                        .parse::<f64>()
                        .map_err(|_| ExecError::Message(format!("AVG on non-numeric '{text}'")))?;
                    n += 1;
                }
            }
            Ok(if n == 0 {
                sql_null()
            } else {
                format_avg(sum / n as f64)
            })
        }
    }
}

fn agg_text(value: &str) -> &str {
    if value == rusql_core::DISPLAY_EMPTY {
        ""
    } else {
        value
    }
}

fn agg_values(
    rows: &[Row],
    table_columns: &[String],
    expr: &Expr,
) -> Result<Vec<String>, ExecError> {
    if let Ok(col) = expr_column_name(expr) {
        let idx = column_index(table_columns, &col)?;
        return Ok(rows
            .iter()
            .map(|row| row.get(idx).cloned().unwrap_or_default())
            .collect());
    }
    rows.iter()
        .map(|row| crate::expr::eval_expr(row, table_columns, expr, None))
        .collect()
}

fn extremum(
    rows: &[Row],
    table_columns: &[String],
    expr: &Expr,
    min: bool,
) -> Result<String, ExecError> {
    let mut best: Option<String> = None;
    for value in agg_values(rows, table_columns, expr)? {
        if value.is_empty() {
            continue;
        }
        best = Some(match &best {
            None => value,
            Some(cur) => {
                if compare_extremum(&value, cur, min) {
                    value
                } else {
                    cur.clone()
                }
            }
        });
    }
    Ok(best.unwrap_or_else(sql_null))
}

fn compare_extremum(a: &str, b: &str, min: bool) -> bool {
    if let (Ok(x), Ok(y)) = (a.parse::<f64>(), b.parse::<f64>()) {
        return if min { x < y } else { x > y };
    }
    if min {
        a < b
    } else {
        a > b
    }
}

fn decimal_scale(text: &str) -> u32 {
    text.split_once('.')
        .map(|(_, frac)| frac.len() as u32)
        .unwrap_or(0)
}

fn format_scaled(value: f64, scale: u32) -> String {
    if scale == 0 {
        if value.fract() == 0.0 && value.abs() < i64::MAX as f64 {
            format!("{}", value as i64)
        } else {
            format!("{value}")
        }
    } else {
        format!("{:.*}", scale as usize, value)
    }
}

/// True when the select list contains `COUNT`/`SUM`/`MIN`/`MAX`/`AVG`.
pub fn select_has_aggregate(select: &Select) -> bool {
    select.projection.iter().any(|item| {
        let expr = match item {
            SelectItem::UnnamedExpr(expr) | SelectItem::ExprWithAlias { expr, .. } => expr,
            _ => return false,
        };
        expr_contains_aggregate(expr)
    })
}

fn expr_contains_aggregate(expr: &Expr) -> bool {
    match expr {
        Expr::Function(func)
            if func.over.is_none() && matches!(parse_agg_fn(expr), Ok(Some(_))) =>
        {
            true
        }
        Expr::BinaryOp { left, right, .. } => {
            expr_contains_aggregate(left) || expr_contains_aggregate(right)
        }
        Expr::Nested(inner) | Expr::UnaryOp { expr: inner, .. } => expr_contains_aggregate(inner),
        _ => false,
    }
}

/// One aggregate row for `SELECT COUNT(*)` / `SUM` without `GROUP BY`.
/// An empty input still returns one row (`COUNT(*)` is `0`).
pub fn execute_scalar_aggregate(
    select: &Select,
    table_columns: &[String],
    rows: Vec<Row>,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    if select.projection.iter().any(|item| match item {
        SelectItem::UnnamedExpr(expr) | SelectItem::ExprWithAlias { expr, .. } => {
            expr_contains_aggregate(expr) && parse_agg_fn(expr).ok().flatten().is_none()
        }
        _ => false,
    }) {
        return execute_aggregate_expressions(select, table_columns, &rows);
    }
    let proj = parse_projection(select, table_columns, &[])?;
    let out_columns: Vec<String> = proj
        .iter()
        .map(|item| match item {
            ProjItem::Aggregate { func, alias } => {
                alias.clone().unwrap_or_else(|| agg_display_name(func))
            }
            ProjItem::GroupCol { col, .. } => col.clone(),
            ProjItem::Literal { name, .. } => name.clone(),
            ProjItem::Computed { expr, alias } => alias.clone().unwrap_or_else(|| expr.to_string()),
        })
        .collect();
    let mut out_row = Vec::with_capacity(proj.len());
    for item in &proj {
        match item {
            ProjItem::Aggregate { func, .. } => {
                out_row.push(compute_agg(func, &rows, table_columns)?);
            }
            ProjItem::Literal { value, .. } => out_row.push(value.clone()),
            ProjItem::Computed { expr, .. } => {
                let rewritten = replace_aggregates(expr, table_columns, &rows)?;
                let sample = rows.first().cloned().unwrap_or_default();
                out_row.push(crate::expr::eval_expr(
                    &sample,
                    table_columns,
                    &rewritten,
                    None,
                )?);
            }
            ProjItem::GroupCol { .. } => {
                return Err(ExecError::Message(
                    "mixing columns and aggregates requires GROUP BY".into(),
                ));
            }
        }
    }
    Ok((out_columns, vec![out_row]))
}

fn having_aggregate_columns(having: Option<&Expr>, visible: &[String]) -> Vec<(AggFn, String)> {
    let Some(expr) = having else {
        return Vec::new();
    };
    let mut found = Vec::new();
    collect_having_aggs(expr, &mut found);
    found.retain(|(_, display)| !visible.iter().any(|col| col.eq_ignore_ascii_case(display)));
    found
}

fn collect_having_aggs(expr: &Expr, found: &mut Vec<(AggFn, String)>) {
    if let Ok(Some(agg)) = parse_agg_fn(expr) {
        if let Expr::Function(func) = expr {
            found.push((agg, function_display(func)));
            return;
        }
    }
    match expr {
        Expr::BinaryOp { left, right, .. } => {
            collect_having_aggs(left, found);
            collect_having_aggs(right, found);
        }
        Expr::Nested(inner) => collect_having_aggs(inner, found),
        Expr::UnaryOp { expr, .. } => collect_having_aggs(expr, found),
        _ => {}
    }
}

fn format_avg(v: f64) -> String {
    format!("{:.4}", v)
}

fn group_key_exprs(
    row: &Row,
    table_columns: &[String],
    exprs: &[Expr],
) -> Result<String, ExecError> {
    let mut parts = Vec::with_capacity(exprs.len());
    for expr in exprs {
        if let Ok(name) = expr_column_name(expr) {
            let idx = column_index(table_columns, &name)?;
            parts.push(row.get(idx).cloned().unwrap_or_default());
        } else {
            parts.push(crate::expr::eval_expr(row, table_columns, expr, None)?);
        }
    }
    Ok(parts.join("\x1f"))
}

fn column_index(columns: &[String], name: &str) -> Result<usize, ExecError> {
    columns
        .iter()
        .position(|c| c.eq_ignore_ascii_case(name))
        .ok_or_else(|| ExecError::Message(format!("unknown column '{name}'")))
}

/// `Some(true)` counts every row. `Some(false)` is `COUNT(NULL)`.
fn count_literal(expr: &Expr) -> Option<bool> {
    match expr {
        Expr::Value(sqlparser::ast::Value::Null) => Some(false),
        Expr::Value(sqlparser::ast::Value::Number(_, _))
        | Expr::Value(sqlparser::ast::Value::SingleQuotedString(_))
        | Expr::Value(sqlparser::ast::Value::DoubleQuotedString(_))
        | Expr::Value(sqlparser::ast::Value::HexStringLiteral(_))
        | Expr::Value(sqlparser::ast::Value::NationalStringLiteral(_)) => Some(true),
        Expr::Nested(inner) => count_literal(inner),
        _ => None,
    }
}

fn execute_aggregate_expressions(
    select: &Select,
    table_columns: &[String],
    rows: &[Row],
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    let mut out_columns = Vec::new();
    let mut out_row = Vec::new();
    for item in &select.projection {
        let (expr, alias) = match item {
            SelectItem::UnnamedExpr(expr) => (expr, None),
            SelectItem::ExprWithAlias { expr, alias } => (expr, Some(alias.value.clone())),
            other => {
                return Err(ExecError::Message(format!(
                    "unsupported SELECT item: {other:?}"
                )))
            }
        };
        let rewritten = replace_aggregates(expr, table_columns, rows)?;
        let empty_row: Vec<String> = Vec::new();
        let empty_cols: Vec<String> = Vec::new();
        let value = crate::expr::eval_expr(&empty_row, &empty_cols, &rewritten, None)?;
        out_columns.push(alias.unwrap_or_else(|| expr.to_string()));
        out_row.push(value);
    }
    Ok((out_columns, vec![out_row]))
}

fn replace_aggregates(
    expr: &Expr,
    table_columns: &[String],
    rows: &[Row],
) -> Result<Expr, ExecError> {
    if let Some(func) = parse_agg_fn(expr)? {
        let value = compute_agg(&func, rows, table_columns)?;
        return Ok(Expr::Value(sqlparser::ast::Value::SingleQuotedString(
            value,
        )));
    }
    match expr {
        Expr::BinaryOp { left, op, right } => Ok(Expr::BinaryOp {
            left: Box::new(replace_aggregates(left, table_columns, rows)?),
            op: op.clone(),
            right: Box::new(replace_aggregates(right, table_columns, rows)?),
        }),
        Expr::Nested(inner) => Ok(Expr::Nested(Box::new(replace_aggregates(
            inner,
            table_columns,
            rows,
        )?))),
        other => Ok(other.clone()),
    }
}

fn literal_select_value(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Value(sqlparser::ast::Value::Null) => Some(String::new()),
        Expr::Value(sqlparser::ast::Value::Number(n, _)) => Some(n.clone()),
        Expr::Value(sqlparser::ast::Value::SingleQuotedString(s))
        | Expr::Value(sqlparser::ast::Value::DoubleQuotedString(s)) => Some(s.clone()),
        Expr::Nested(inner) => literal_select_value(inner),
        _ => None,
    }
}

fn expr_column_name(expr: &Expr) -> Result<String, ExecError> {
    match expr {
        Expr::Identifier(id) => Ok(id.value.clone()),
        Expr::CompoundIdentifier(parts) => parts
            .last()
            .map(|id| id.value.clone())
            .ok_or_else(|| ExecError::Message("empty compound identifier".into())),
        other => Err(ExecError::Message(format!(
            "unsupported column expression: {other:?}"
        ))),
    }
}

fn object_name_last(name: &ObjectName) -> Result<String, ExecError> {
    name.0
        .last()
        .map(|id| id.value.clone())
        .ok_or_else(|| ExecError::Message("empty function name".into()))
}

fn agg_display_name(func: &AggFn) -> String {
    match func {
        AggFn::CountStar => "COUNT(*)".into(),
        AggFn::CountNone => "COUNT(NULL)".into(),
        AggFn::CountCol(c) => format!("COUNT({c})"),
        AggFn::CountExpr(expr) => format!("COUNT({expr})"),
        AggFn::Sum(expr) => format!("SUM({expr})"),
        AggFn::Min(expr) => format!("MIN({expr})"),
        AggFn::Max(expr) => format!("MAX({expr})"),
        AggFn::Avg(expr) => format!("AVG({expr})"),
    }
}

fn parse_having(expr: &Expr, output_columns: &[String]) -> Result<WhereFilter, ExecError> {
    let rewritten;
    let expr = if crate::where_filter::high_not_precedence() {
        rewritten = crate::where_filter::rewrite_high_not_precedence(expr);
        &rewritten
    } else {
        expr
    };
    parse_having_or(expr, output_columns)
}

fn parse_having_or(expr: &Expr, output_columns: &[String]) -> Result<WhereFilter, ExecError> {
    if let Expr::BinaryOp {
        left,
        op: sqlparser::ast::BinaryOperator::Or,
        right,
    } = expr
    {
        return Ok(WhereFilter::Or(vec![
            parse_having_or(left, output_columns)?,
            parse_having_or(right, output_columns)?,
        ]));
    }
    parse_having_and(expr, output_columns)
}

fn parse_having_and(expr: &Expr, output_columns: &[String]) -> Result<WhereFilter, ExecError> {
    if let Expr::BinaryOp {
        left,
        op: sqlparser::ast::BinaryOperator::And,
        right,
    } = expr
    {
        return Ok(WhereFilter::And(vec![
            parse_having_and(left, output_columns)?,
            parse_having_and(right, output_columns)?,
        ]));
    }
    Ok(WhereFilter::Pred(parse_having_pred(expr, output_columns)?))
}

fn parse_having_pred(expr: &Expr, output_columns: &[String]) -> Result<Predicate, ExecError> {
    let Expr::BinaryOp { left, op, right } = expr else {
        return Err(ExecError::Message(format!(
            "unsupported HAVING expression: {expr:?}"
        )));
    };
    let column = having_column_name(left, output_columns)?;
    let op = match op {
        sqlparser::ast::BinaryOperator::Eq => CompareOp::Eq,
        sqlparser::ast::BinaryOperator::NotEq => CompareOp::NotEq,
        sqlparser::ast::BinaryOperator::Lt => CompareOp::Lt,
        sqlparser::ast::BinaryOperator::LtEq => CompareOp::LtEq,
        sqlparser::ast::BinaryOperator::Gt => CompareOp::Gt,
        sqlparser::ast::BinaryOperator::GtEq => CompareOp::GtEq,
        other => {
            return Err(ExecError::Message(format!(
                "unsupported HAVING operator: {other:?}"
            )))
        }
    };
    let value = having_literal(right)?;
    Ok(literal_predicate(column, op, value))
}

fn having_column_name(expr: &Expr, output_columns: &[String]) -> Result<String, ExecError> {
    match expr {
        Expr::Identifier(id) => {
            let name = &id.value;
            if output_columns.iter().any(|c| c.eq_ignore_ascii_case(name)) {
                Ok(output_columns
                    .iter()
                    .find(|c| c.eq_ignore_ascii_case(name))
                    .unwrap()
                    .clone())
            } else {
                Err(ExecError::Message(format!(
                    "unknown HAVING column '{name}'"
                )))
            }
        }
        Expr::Function(func) => {
            let display = function_display(func);
            if output_columns
                .iter()
                .any(|c| c.eq_ignore_ascii_case(&display))
            {
                Ok(output_columns
                    .iter()
                    .find(|c| c.eq_ignore_ascii_case(&display))
                    .unwrap()
                    .clone())
            } else {
                Err(ExecError::Message(format!(
                    "unknown HAVING aggregate '{display}'"
                )))
            }
        }
        other => Err(ExecError::Message(format!(
            "unsupported HAVING column: {other:?}"
        ))),
    }
}

fn function_display(func: &Function) -> String {
    format!("{}{}", func.name, func.args)
}

fn having_literal(expr: &Expr) -> Result<String, ExecError> {
    match expr {
        Expr::Value(sqlparser::ast::Value::Null) => Ok(String::new()),
        Expr::Value(sqlparser::ast::Value::Number(n, _)) => Ok(n.clone()),
        Expr::Value(sqlparser::ast::Value::SingleQuotedString(s)) => Ok(s.clone()),
        other => Err(ExecError::Message(format!(
            "unsupported HAVING literal: {other:?}"
        ))),
    }
}

fn sql_null() -> String {
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusql_sql::parse;
    use sqlparser::ast::{SetExpr, Statement};

    fn select_from(sql: &str) -> Select {
        let stmt = parse(sql).unwrap().into_iter().next().unwrap();
        let Statement::Query(q) = stmt else {
            panic!("expected query");
        };
        let SetExpr::Select(select) = q.body.as_ref() else {
            panic!("expected select");
        };
        (*select).as_ref().clone()
    }

    #[test]
    fn group_by_count_star() {
        let select =
            select_from("SELECT dept, COUNT(*) AS cnt FROM t GROUP BY dept HAVING cnt > 1");
        let cols = vec!["id".into(), "dept".into(), "salary".into()];
        let rows = vec![
            vec!["1".into(), "eng".into(), "100".into()],
            vec!["2".into(), "eng".into(), "200".into()],
            vec!["3".into(), "sales".into(), "150".into()],
        ];
        let (out_cols, out_rows) = execute_group_by(&select, &cols, rows).unwrap();
        assert_eq!(out_cols, vec!["dept", "cnt"]);
        assert_eq!(out_rows.len(), 1);
        assert_eq!(out_rows[0][0], "eng");
        assert_eq!(out_rows[0][1], "2");
    }

    #[test]
    fn group_by_sum_avg() {
        let select = select_from("SELECT dept, SUM(salary) AS total FROM t GROUP BY dept");
        let cols = vec!["dept".into(), "salary".into()];
        let rows = vec![
            vec!["eng".into(), "100".into()],
            vec!["eng".into(), "200".into()],
            vec!["sales".into(), "150".into()],
        ];
        let (out_cols, out_rows) = execute_group_by(&select, &cols, rows).unwrap();
        assert_eq!(out_cols, vec!["dept", "total"]);
        assert_eq!(out_rows.len(), 2);
        let eng = out_rows.iter().find(|r| r[0] == "eng").unwrap();
        assert_eq!(eng[1], "300");
    }
}
