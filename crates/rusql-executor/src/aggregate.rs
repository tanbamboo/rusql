//! GROUP BY, HAVING, and aggregate functions (M43).

use crate::where_filter::{filter_rows, literal_predicate, CompareOp, Predicate, WhereFilter};
use crate::ExecError;
use rusql_storage::Row;
use sqlparser::ast::{
    Expr, Function, FunctionArg, FunctionArgExpr, FunctionArgumentClause, FunctionArguments,
    GroupByExpr, ObjectName, OrderByExpr, Select, SelectItem,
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
    /// Population standard deviation. MySQL `STD`, `STDDEV`, and `STDDEV_POP`.
    StdPop(Expr),
    StdSamp(Expr),
    /// Population variance. MySQL `VARIANCE` and `VAR_POP`.
    VarPop(Expr),
    VarSamp(Expr),
    GroupConcat {
        expr: Expr,
        order_by: Vec<OrderByExpr>,
        separator: String,
    },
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

#[cfg(test)]
pub fn execute_group_by(
    select: &Select,
    table_columns: &[String],
    rows: Vec<Row>,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    execute_group_by_with_session(select, table_columns, rows, None, &[])
}

pub fn execute_group_by_with_session(
    select: &Select,
    table_columns: &[String],
    mut rows: Vec<Row>,
    session: Option<&rusql_core::Session>,
    indexes: &[rusql_core::IndexMeta],
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    let group_exprs = match &select.group_by {
        GroupByExpr::Expressions(exprs, _) if !exprs.is_empty() => resolve_ambiguous_group_columns(
            select,
            table_columns,
            &resolve_group_aliases(select, &resolve_group_ordinals(select, exprs)?),
        ),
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

    let determined =
        determined_group_columns(select, table_columns, &group_exprs, session, indexes);
    let proj = parse_projection(select, table_columns, &group_exprs, &determined)?;
    validate_only_full_group_by(&proj, &group_exprs, &determined)?;

    let source_rows = rows.clone();
    let mut groups: HashMap<String, Vec<Row>> = HashMap::new();
    let mut group_order = Vec::new();
    for row in rows.drain(..) {
        let key = group_key_exprs(&row, table_columns, &group_exprs)?;
        if !groups.contains_key(&key) {
            group_order.push(key.clone());
        }
        groups.entry(key).or_default().push(row);
    }

    let out_columns: Vec<String> = proj
        .iter()
        .map(|p| match p {
            ProjItem::GroupCol { alias, col } => alias
                .clone()
                .unwrap_or_else(|| crate::column_ref::bare_column(col).to_string()),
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
    for key in group_order {
        let group_rows = groups.remove(&key).unwrap_or_default();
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
    if rusql_sql::take_with_rollup() {
        append_rollup_rows(
            &mut out_rows,
            &proj,
            &group_exprs,
            &source_rows,
            table_columns,
            &extras,
        )?;
    }

    if let Some(having) = select.having.as_ref() {
        let rewritten = rewrite_having_aggregates(having);
        let filter = match parse_having(&rewritten, &filter_columns) {
            Ok(filter) => filter,
            Err(_) => WhereFilter::Pred(Predicate::Expr(Box::new(rewritten))),
        };
        out_rows = filter_rows(out_rows, &filter_columns, &filter, &[])?;
        let visible = out_columns.len();
        for row in &mut out_rows {
            row.truncate(visible);
        }
    }

    Ok((out_columns, out_rows))
}

fn append_rollup_rows(
    out_rows: &mut Vec<Row>,
    proj: &[ProjItem],
    group_exprs: &[Expr],
    source_rows: &[Row],
    table_columns: &[String],
    extras: &[(AggFn, String)],
) -> Result<(), ExecError> {
    for keep in (0..group_exprs.len()).rev() {
        let mut buckets: HashMap<String, Vec<Row>> = HashMap::new();
        let mut order = Vec::new();
        for row in source_rows {
            let key = if keep == 0 {
                String::new()
            } else {
                group_key_exprs(row, table_columns, &group_exprs[..keep])?
            };
            if !buckets.contains_key(&key) {
                order.push(key.clone());
            }
            buckets.entry(key).or_default().push(row.clone());
        }
        for key in order {
            let group_rows = buckets.remove(&key).unwrap_or_default();
            let mut out_row = Vec::with_capacity(proj.len() + extras.len());
            for item in proj {
                match item {
                    ProjItem::GroupCol { col, .. } => {
                        let grouped = group_exprs.iter().take(keep).any(|expr| {
                            expr_column_name(expr).ok().is_some_and(|name| {
                                crate::column_ref::bare_column(&name)
                                    .eq_ignore_ascii_case(crate::column_ref::bare_column(col))
                            })
                        });
                        if grouped {
                            let idx = column_index(table_columns, col)?;
                            out_row.push(group_rows[0][idx].clone());
                        } else {
                            out_row.push(String::new());
                        }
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
            for (func, _) in extras {
                out_row.push(compute_agg(func, &group_rows, table_columns)?);
            }
            out_rows.push(out_row);
        }
    }
    Ok(())
}

fn parse_projection(
    select: &Select,
    table_columns: &[String],
    group_exprs: &[Expr],
    determined: &[String],
) -> Result<Vec<ProjItem>, ExecError> {
    let mut items = Vec::with_capacity(select.projection.len());
    for sel_item in &select.projection {
        if matches!(
            sel_item,
            SelectItem::Wildcard(_) | SelectItem::QualifiedWildcard(_, _)
        ) {
            let prefix = match sel_item {
                SelectItem::QualifiedWildcard(name, _) => {
                    Some(name.to_string().trim_matches('`').to_string())
                }
                _ => None,
            };
            for column in table_columns {
                if let Some(prefix) = prefix.as_deref() {
                    let qualified = column
                        .split_once('.')
                        .is_some_and(|(alias, _)| alias.eq_ignore_ascii_case(prefix));
                    if !qualified {
                        continue;
                    }
                }
                if !column_is_determined(column, determined) {
                    return Err(ExecError::Mysql {
                        code: 1055,
                        message: rusql_i18n::messages::sql_not_in_group_by(
                            crate::column_ref::bare_column(column),
                        ),
                    });
                }
                items.push(ProjItem::GroupCol {
                    col: column.clone(),
                    alias: None,
                });
            }
            continue;
        }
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
            let alias_grouped = alias.as_ref().is_some_and(|name| {
                group_exprs.iter().any(|expr| {
                    expr_column_name(expr)
                        .ok()
                        .is_some_and(|group| group.eq_ignore_ascii_case(name))
                })
            });
            if !group_exprs.is_empty() && !alias_grouped && !column_is_determined(&col, determined)
            {
                return Err(ExecError::Mysql {
                    code: 1055,
                    message: rusql_i18n::messages::sql_not_in_group_by(
                        crate::column_ref::bare_column(&col),
                    ),
                });
            }
            let _ = column_index(table_columns, &col)?;
            items.push(ProjItem::GroupCol { col, alias });
        }
    }
    Ok(items)
}

fn validate_only_full_group_by(
    proj: &[ProjItem],
    group_exprs: &[Expr],
    determined: &[String],
) -> Result<(), ExecError> {
    let group_sql: Vec<String> = group_exprs.iter().map(|expr| expr.to_string()).collect();
    for item in proj {
        match item {
            ProjItem::GroupCol { col, alias } => {
                let alias_grouped = alias.as_ref().is_some_and(|name| {
                    group_exprs.iter().any(|expr| {
                        expr_column_name(expr)
                            .ok()
                            .is_some_and(|group| group.eq_ignore_ascii_case(name))
                    })
                });
                if !alias_grouped && !column_is_determined(col, determined) {
                    return Err(ExecError::Mysql {
                        code: 1055,
                        message: rusql_i18n::messages::sql_not_in_group_by(
                            crate::column_ref::bare_column(col),
                        ),
                    });
                }
            }
            ProjItem::Computed { expr, alias, .. } if !expr_contains_aggregate(expr) => {
                let sql = expr.to_string();
                let alias_grouped = alias.as_ref().is_some_and(|name| {
                    group_exprs.iter().any(|group| {
                        expr_column_name(group)
                            .ok()
                            .is_some_and(|group_name| group_name.eq_ignore_ascii_case(name))
                    })
                });
                let grouped = alias_grouped
                    || group_sql.iter().any(|g| g.eq_ignore_ascii_case(&sql))
                    || expr_columns_determined(expr, determined)
                    || collect_expr_columns_empty(expr);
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

fn column_is_determined(column: &str, determined: &[String]) -> bool {
    determined.iter().any(|item| {
        if item.eq_ignore_ascii_case(column) {
            return true;
        }
        let item_bare = crate::column_ref::bare_column(item);
        let column_bare = crate::column_ref::bare_column(column);
        if !item_bare.eq_ignore_ascii_case(column_bare) {
            return false;
        }
        // A bare GROUP BY column determines that name. Two qualified names
        // match only when the qualifiers match.
        !item.contains('.') || !column.contains('.')
    })
}

fn collect_expr_columns_empty(expr: &Expr) -> bool {
    let mut columns = Vec::new();
    collect_expr_columns(expr, &mut columns);
    columns.is_empty()
}

fn expr_columns_determined(expr: &Expr, determined: &[String]) -> bool {
    let mut columns = Vec::new();
    collect_expr_columns(expr, &mut columns);
    !columns.is_empty()
        && columns
            .iter()
            .all(|column| column_is_determined(column, determined))
}

fn collect_expr_columns(expr: &Expr, out: &mut Vec<String>) {
    if let Some(name) = crate::column_ref::column_ref_name(expr) {
        out.push(name);
        return;
    }
    match expr {
        Expr::BinaryOp { left, right, .. } => {
            collect_expr_columns(left, out);
            collect_expr_columns(right, out);
        }
        Expr::UnaryOp { expr, .. }
        | Expr::Nested(expr)
        | Expr::IsNull(expr)
        | Expr::IsNotNull(expr) => {
            collect_expr_columns(expr, out);
        }
        Expr::Function(func) => {
            if let FunctionArguments::List(list) = &func.args {
                for arg in &list.args {
                    if let FunctionArg::Unnamed(FunctionArgExpr::Expr(inner))
                    | FunctionArg::Named {
                        arg: FunctionArgExpr::Expr(inner),
                        ..
                    } = arg
                    {
                        collect_expr_columns(inner, out);
                    }
                }
            }
        }
        Expr::Cast { expr, .. } => collect_expr_columns(expr, out),
        _ => {}
    }
}

/// Columns MySQL `ONLY_FULL_GROUP_BY` treats as determined by the GROUP BY list.
/// MySQL resolves an ambiguous `GROUP BY a` to the select-list column when that
/// list names exactly one `a`.
fn resolve_ambiguous_group_columns(
    select: &Select,
    table_columns: &[String],
    exprs: &[Expr],
) -> Vec<Expr> {
    exprs
        .iter()
        .map(|expr| {
            let Ok(name) = expr_column_name(expr) else {
                return expr.clone();
            };
            if name.contains('.') || column_index(table_columns, &name).is_ok() {
                return expr.clone();
            }
            let mut hits = Vec::new();
            for item in &select.projection {
                let (SelectItem::UnnamedExpr(inner)
                | SelectItem::ExprWithAlias { expr: inner, .. }) = item
                else {
                    continue;
                };
                let Ok(selected) = expr_column_name(inner) else {
                    continue;
                };
                if crate::column_ref::bare_column(&selected).eq_ignore_ascii_case(&name)
                    && !hits
                        .iter()
                        .any(|existing: &String| existing.eq_ignore_ascii_case(&selected))
                {
                    hits.push(selected);
                }
            }
            if hits.len() == 1 {
                Expr::Identifier(sqlparser::ast::Ident::new(hits[0].clone()))
            } else {
                expr.clone()
            }
        })
        .collect()
}

fn resolve_group_ordinals(select: &Select, exprs: &[Expr]) -> Result<Vec<Expr>, ExecError> {
    exprs
        .iter()
        .map(|expr| {
            let Some(ordinal) = group_ordinal(expr) else {
                return Ok(expr.clone());
            };
            if ordinal == 0 || ordinal > select.projection.len() {
                return Err(ExecError::Mysql {
                    code: 1054,
                    message: rusql_i18n::messages::sql_unknown_column_group_statement(
                        &ordinal.to_string(),
                    ),
                });
            }
            match &select.projection[ordinal - 1] {
                SelectItem::UnnamedExpr(inner) | SelectItem::ExprWithAlias { expr: inner, .. } => {
                    Ok(inner.clone())
                }
                _ => Ok(expr.clone()),
            }
        })
        .collect()
}

fn group_ordinal(expr: &Expr) -> Option<usize> {
    match expr {
        Expr::Value(sqlparser::ast::Value::Number(text, _)) => text.parse().ok(),
        Expr::Nested(inner) => group_ordinal(inner),
        _ => None,
    }
}

fn resolve_group_aliases(select: &Select, exprs: &[Expr]) -> Vec<Expr> {
    exprs
        .iter()
        .map(|expr| {
            let Ok(name) = expr_column_name(expr) else {
                return expr.clone();
            };
            for item in &select.projection {
                if let SelectItem::ExprWithAlias { expr: inner, alias } = item {
                    if alias.value.eq_ignore_ascii_case(&name) {
                        return inner.clone();
                    }
                }
            }
            expr.clone()
        })
        .collect()
}

fn determined_group_columns(
    select: &Select,
    table_columns: &[String],
    group_exprs: &[Expr],
    session: Option<&rusql_core::Session>,
    indexes: &[rusql_core::IndexMeta],
) -> Vec<String> {
    let mut determined = Vec::new();
    for expr in group_exprs {
        if let Ok(name) = expr_column_name(expr) {
            determined.push(name);
        } else {
            collect_expr_columns(expr, &mut determined);
        }
    }
    if let Some(selection) = select.selection.as_ref() {
        collect_constant_equalities(selection, &mut determined);
        let mut pairs = Vec::new();
        collect_where_equalities(selection, &mut pairs);
        let mut changed = true;
        while changed {
            changed = false;
            for (left, right) in &pairs {
                let left_known = column_is_determined(left, &determined);
                let right_known = column_is_determined(right, &determined);
                if left_known && !right_known {
                    determined.push(right.clone());
                    changed = true;
                } else if right_known && !left_known {
                    determined.push(left.clone());
                    changed = true;
                }
            }
        }
    }
    if let Some(session) = session {
        for table in session.catalog.table_names() {
            let Some(meta) = session.catalog.get_table(table) else {
                continue;
            };
            let pk: Vec<&str> = meta
                .columns
                .iter()
                .filter(|column| column.primary_key)
                .map(|column| column.name.as_str())
                .collect();
            let bare = table.rsplit('.').next().unwrap_or(table);
            let pk_determined = !pk.is_empty()
                && pk.iter().all(|column| {
                    column_is_determined(column, &determined)
                        || column_is_determined(&format!("{bare}.{column}"), &determined)
                });
            if pk_determined {
                for column in &meta.columns {
                    let qualified = format!("{bare}.{}", column.name);
                    if table_columns.iter().any(|item| {
                        item.eq_ignore_ascii_case(&column.name)
                            || item.eq_ignore_ascii_case(&qualified)
                    }) && !column_is_determined(&column.name, &determined)
                    {
                        determined.push(qualified);
                        determined.push(column.name.clone());
                    }
                }
            }
            // A UNIQUE NOT NULL key determines the other columns of that table.
            let uniques = crate::info_schema::unique_constraint_names(table);
            for index in indexes {
                let same_table = index.table.eq_ignore_ascii_case(table)
                    || index
                        .table
                        .rsplit('.')
                        .next()
                        .is_some_and(|bare| bare.eq_ignore_ascii_case(bare_table_name(table)));
                if !same_table
                    || !uniques
                        .iter()
                        .any(|name| name.eq_ignore_ascii_case(&index.name))
                    || index.columns.is_empty()
                {
                    continue;
                }
                let key_ready = index.columns.iter().all(|column| {
                    let not_null = meta
                        .columns
                        .iter()
                        .any(|item| item.name.eq_ignore_ascii_case(column) && !item.nullable);
                    not_null
                        && (column_is_determined(column, &determined)
                            || column_is_determined(&format!("{bare}.{column}"), &determined))
                });
                if !key_ready {
                    continue;
                }
                for column in &meta.columns {
                    let qualified = format!("{bare}.{}", column.name);
                    if table_columns.iter().any(|item| {
                        item.eq_ignore_ascii_case(&column.name)
                            || item.eq_ignore_ascii_case(&qualified)
                    }) && !column_is_determined(&column.name, &determined)
                    {
                        determined.push(qualified);
                        determined.push(column.name.clone());
                    }
                }
            }
        }
    }
    if let Some(session) = session {
        propagate_left_join_unique_keys(select, session, table_columns, &mut determined);
    }
    if let Some(selection) = select.selection.as_ref() {
        let mut pairs = Vec::new();
        collect_where_equalities(selection, &mut pairs);
        let mut changed = true;
        while changed {
            changed = false;
            for (left, right) in &pairs {
                let left_known = column_is_determined(left, &determined);
                let right_known = column_is_determined(right, &determined);
                if left_known && !right_known {
                    determined.push(right.clone());
                    changed = true;
                } else if right_known && !left_known {
                    determined.push(left.clone());
                    changed = true;
                }
            }
        }
    }
    determined
}

/// A LEFT JOIN that equates a table's primary key to a determined value
/// determines the other columns of that table. MySQL 8 does this for the
/// nullable side of the outer join.
fn propagate_left_join_unique_keys(
    select: &Select,
    session: &rusql_core::Session,
    table_columns: &[String],
    determined: &mut Vec<String>,
) {
    for from in &select.from {
        for join in &from.joins {
            let sqlparser::ast::JoinOperator::LeftOuter(sqlparser::ast::JoinConstraint::On(expr)) =
                &join.join_operator
            else {
                continue;
            };
            let mut pairs = Vec::new();
            collect_where_equalities(expr, &mut pairs);
            for (left, right) in pairs {
                for (key, other) in [(&left, &right), (&right, &left)] {
                    if !column_is_determined(other, determined) {
                        continue;
                    }
                    let Some(table) = primary_key_table(session, key) else {
                        continue;
                    };
                    let Some(meta) = session.catalog.get_table(&table) else {
                        continue;
                    };
                    let alias = key
                        .split_once('.')
                        .map(|(alias, _)| alias.to_string())
                        .unwrap_or_else(|| table.rsplit('.').next().unwrap_or(&table).to_string());
                    for column in &meta.columns {
                        let qualified = format!("{alias}.{}", column.name);
                        if table_columns.iter().any(|item| {
                            item.eq_ignore_ascii_case(&qualified)
                                || item.eq_ignore_ascii_case(&column.name)
                        }) && !column_is_determined(&qualified, determined)
                        {
                            determined.push(qualified);
                        }
                    }
                }
            }
        }
    }
}

fn primary_key_table(session: &rusql_core::Session, column: &str) -> Option<String> {
    let bare = crate::column_ref::bare_column(column);
    let qualifier = column.split_once('.').map(|(alias, _)| alias);
    let mut found = None;
    for table in session.catalog.table_names() {
        let name = table.rsplit('.').next().unwrap_or(table);
        if qualifier.is_some_and(|alias| !alias.eq_ignore_ascii_case(name)) {
            continue;
        }
        let Some(meta) = session.catalog.get_table(table) else {
            continue;
        };
        let pk: Vec<_> = meta
            .columns
            .iter()
            .filter(|item| item.primary_key)
            .collect();
        if pk.len() == 1 && pk[0].name.eq_ignore_ascii_case(bare) {
            if found.is_some() {
                return None;
            }
            found = Some(table.to_string());
        }
    }
    found
}

fn bare_table_name(table: &str) -> &str {
    table.rsplit('.').next().unwrap_or(table)
}

fn collect_constant_equalities(expr: &Expr, determined: &mut Vec<String>) {
    match expr {
        Expr::BinaryOp {
            left,
            op: sqlparser::ast::BinaryOperator::And,
            right,
        } => {
            collect_constant_equalities(left, determined);
            collect_constant_equalities(right, determined);
        }
        Expr::Nested(inner) => collect_constant_equalities(inner, determined),
        Expr::BinaryOp {
            left,
            op: sqlparser::ast::BinaryOperator::Eq,
            right,
        } => {
            if let Some(column) = crate::column_ref::column_ref_name(left) {
                if matches!(right.as_ref(), Expr::Value(_)) {
                    determined.push(column);
                }
            }
            if let Some(column) = crate::column_ref::column_ref_name(right) {
                if matches!(left.as_ref(), Expr::Value(_)) {
                    determined.push(column);
                }
            }
        }
        _ => {}
    }
}

fn collect_where_equalities(expr: &Expr, out: &mut Vec<(String, String)>) {
    match expr {
        Expr::BinaryOp {
            left,
            op: sqlparser::ast::BinaryOperator::And,
            right,
        } => {
            collect_where_equalities(left, out);
            collect_where_equalities(right, out);
        }
        Expr::Nested(inner) => collect_where_equalities(inner, out),
        Expr::BinaryOp {
            left,
            op: sqlparser::ast::BinaryOperator::Eq,
            right,
        } => {
            if let (Some(left), Some(right)) = (
                crate::column_ref::column_ref_name(left),
                crate::column_ref::column_ref_name(right),
            ) {
                out.push((left, right));
            }
        }
        _ => {}
    }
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
        "STD" | "STDDEV" | "STDDEV_POP" => Ok(Some(AggFn::StdPop(function_arg_expr(func)?))),
        "STDDEV_SAMP" => Ok(Some(AggFn::StdSamp(function_arg_expr(func)?))),
        "VARIANCE" | "VAR_POP" => Ok(Some(AggFn::VarPop(function_arg_expr(func)?))),
        "VAR_SAMP" => Ok(Some(AggFn::VarSamp(function_arg_expr(func)?))),
        "GROUP_CONCAT" => Ok(Some(parse_group_concat(func)?)),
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

/// MySQL `AVG` converts a non-numeric string to 0, using any leading number.
fn mysql_avg_number(text: &str) -> f64 {
    let text = text.trim();
    if let Ok(value) = text.parse::<f64>() {
        return value;
    }
    let mut end = 0usize;
    let bytes = text.as_bytes();
    if bytes.first() == Some(&b'-') || bytes.first() == Some(&b'+') {
        end = 1;
    }
    let mut seen_dot = false;
    while end < bytes.len() {
        let b = bytes[end];
        if b.is_ascii_digit() {
            end += 1;
        } else if b == b'.' && !seen_dot {
            seen_dot = true;
            end += 1;
        } else {
            break;
        }
    }
    text.get(..end)
        .and_then(|prefix| prefix.parse::<f64>().ok())
        .unwrap_or(0.0)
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
                if value.is_empty() {
                    continue;
                }
                let text = agg_text(&value);
                sum += mysql_avg_number(text);
                n += 1;
            }
            Ok(if n == 0 {
                sql_null()
            } else {
                format_avg(sum / n as f64)
            })
        }
        AggFn::StdPop(expr) => variance(rows, table_columns, expr, false, true),
        AggFn::StdSamp(expr) => variance(rows, table_columns, expr, true, true),
        AggFn::VarPop(expr) => variance(rows, table_columns, expr, false, false),
        AggFn::VarSamp(expr) => variance(rows, table_columns, expr, true, false),
        AggFn::GroupConcat {
            expr,
            order_by,
            separator,
        } => group_concat(rows, table_columns, expr, order_by, separator),
    }
}

fn parse_group_concat(func: &Function) -> Result<AggFn, ExecError> {
    let FunctionArguments::List(list) = &func.args else {
        return Err(ExecError::Message(
            "GROUP_CONCAT requires an argument".into(),
        ));
    };
    let Some(
        FunctionArg::Unnamed(FunctionArgExpr::Expr(expr))
        | FunctionArg::Named {
            arg: FunctionArgExpr::Expr(expr),
            ..
        },
    ) = list.args.first()
    else {
        return Err(ExecError::Message(
            "GROUP_CONCAT requires an argument".into(),
        ));
    };
    let mut order_by = Vec::new();
    let mut separator = ",".to_string();
    for clause in &list.clauses {
        match clause {
            FunctionArgumentClause::OrderBy(items) => order_by.extend(items.iter().cloned()),
            FunctionArgumentClause::Separator(value) => {
                separator = value.to_string().trim_matches('\'').to_string();
            }
            _ => {}
        }
    }
    Ok(AggFn::GroupConcat {
        expr: expr.clone(),
        order_by,
        separator,
    })
}

fn group_concat(
    rows: &[Row],
    table_columns: &[String],
    expr: &Expr,
    order_by: &[OrderByExpr],
    separator: &str,
) -> Result<String, ExecError> {
    let mut indexed: Vec<(usize, &Row)> = rows.iter().enumerate().collect();
    for item in order_by.iter().rev() {
        if let Expr::Value(sqlparser::ast::Value::Number(text, _)) = &item.expr {
            return Err(ExecError::Mysql {
                code: 1054,
                message: rusql_i18n::messages::sql_unknown_column_order_clause(text),
            });
        }
        indexed.sort_by(|(_, left), (_, right)| {
            let left_value =
                crate::expr::eval_expr(left, table_columns, &item.expr, None).unwrap_or_default();
            let right_value =
                crate::expr::eval_expr(right, table_columns, &item.expr, None).unwrap_or_default();
            let ord = left_value.cmp(&right_value);
            if item.asc == Some(false) {
                ord.reverse()
            } else {
                ord
            }
        });
    }
    let mut parts = Vec::new();
    for (_, row) in indexed {
        let value = crate::expr::eval_expr(row, table_columns, expr, None)?;
        if !value.is_empty() {
            parts.push(if value == rusql_core::DISPLAY_EMPTY {
                String::new()
            } else {
                value
            });
        }
    }
    if parts.is_empty() {
        Ok(sql_null())
    } else {
        Ok(parts.join(separator))
    }
}

fn variance(
    rows: &[Row],
    table_columns: &[String],
    expr: &Expr,
    sample: bool,
    sqrt: bool,
) -> Result<String, ExecError> {
    let mut values = Vec::new();
    for value in agg_values(rows, table_columns, expr)? {
        if value.is_empty() {
            continue;
        }
        let text = agg_text(&value);
        let number = text
            .parse::<f64>()
            .map_err(|_| ExecError::Message(format!("STD on non-numeric '{text}'")))?;
        values.push(number);
    }
    if values.is_empty() || (sample && values.len() < 2) {
        return Ok(sql_null());
    }
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let sum_sq = values
        .iter()
        .map(|value| (value - mean).powi(2))
        .sum::<f64>();
    let denom = if sample { n - 1.0 } else { n };
    let var = sum_sq / denom;
    let result = if sqrt { var.sqrt() } else { var };
    Ok(format_stat(result))
}

fn format_stat(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    let text = format!("{value}");
    text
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
    let ord = if a.parse::<f64>().is_ok() && b.parse::<f64>().is_ok() {
        crate::expr::compare_for_expr(a, b)
    } else {
        match rusql_core::Collation::Utf8Mb4_0900AiCi.compare(a, b) {
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 1,
        }
    };
    if min {
        ord < 0
    } else {
        ord > 0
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
        Expr::Function(func) => {
            if let FunctionArguments::List(list) = &func.args {
                list.args.iter().any(|arg| match arg {
                    FunctionArg::Unnamed(FunctionArgExpr::Expr(inner))
                    | FunctionArg::Named {
                        arg: FunctionArgExpr::Expr(inner),
                        ..
                    } => expr_contains_aggregate(inner),
                    _ => false,
                })
            } else {
                false
            }
        }
        Expr::BinaryOp { left, right, .. } => {
            expr_contains_aggregate(left) || expr_contains_aggregate(right)
        }
        Expr::Nested(inner) | Expr::UnaryOp { expr: inner, .. } => expr_contains_aggregate(inner),
        Expr::Floor { expr, .. } | Expr::Ceil { expr, .. } => expr_contains_aggregate(expr),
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
    let proj = parse_projection(select, table_columns, &[], &[])?;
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
            ProjItem::GroupCol { col, .. } => {
                return Err(ExecError::Mysql {
                    code: 1140,
                    message: rusql_i18n::messages::sql_mix_of_group_func_and_fields(
                        crate::column_ref::bare_column(col),
                    ),
                });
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
        Expr::Nested(inner) | Expr::IsNull(inner) | Expr::IsNotNull(inner) => {
            collect_having_aggs(inner, found)
        }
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
            parts.push(group_weight(row.get(idx).map(String::as_str).unwrap_or("")));
        } else {
            parts.push(group_weight(&crate::expr::eval_expr(
                row,
                table_columns,
                expr,
                None,
            )?));
        }
    }
    Ok(parts.join("\x1f"))
}

fn group_weight(value: &str) -> String {
    if value.parse::<f64>().is_ok() {
        value.to_string()
    } else {
        rusql_core::Collation::Utf8Mb4_0900AiCi.weight(value)
    }
}

fn column_index(columns: &[String], name: &str) -> Result<usize, ExecError> {
    crate::column_ref::resolve_column_index(columns, name)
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
        Expr::Function(func) => {
            let mut func = func.clone();
            if let FunctionArguments::List(list) = &mut func.args {
                for arg in &mut list.args {
                    match arg {
                        FunctionArg::Unnamed(FunctionArgExpr::Expr(inner))
                        | FunctionArg::Named {
                            arg: FunctionArgExpr::Expr(inner),
                            ..
                        } => {
                            *inner = replace_aggregates(inner, table_columns, rows)?;
                        }
                        _ => {}
                    }
                }
            }
            Ok(Expr::Function(func))
        }
        Expr::UnaryOp { op, expr } => Ok(Expr::UnaryOp {
            op: *op,
            expr: Box::new(replace_aggregates(expr, table_columns, rows)?),
        }),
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
        Expr::CompoundIdentifier(parts) if parts.len() >= 2 => {
            crate::column_ref::column_ref_name(expr)
                .ok_or_else(|| ExecError::Message("empty compound identifier".into()))
        }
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
        AggFn::StdPop(expr) => format!("STD({expr})"),
        AggFn::StdSamp(expr) => format!("STDDEV_SAMP({expr})"),
        AggFn::VarPop(expr) => format!("VARIANCE({expr})"),
        AggFn::VarSamp(expr) => format!("VAR_SAMP({expr})"),
        AggFn::GroupConcat { expr, .. } => format!("GROUP_CONCAT({expr})"),
    }
}

fn rewrite_having_aggregates(expr: &Expr) -> Expr {
    if parse_agg_fn(expr).ok().flatten().is_some() {
        if let Expr::Function(func) = expr {
            return Expr::Identifier(sqlparser::ast::Ident::new(function_display(func)));
        }
    }
    match expr {
        Expr::BinaryOp { left, op, right } => Expr::BinaryOp {
            left: Box::new(rewrite_having_aggregates(left)),
            op: op.clone(),
            right: Box::new(rewrite_having_aggregates(right)),
        },
        Expr::Nested(inner) => Expr::Nested(Box::new(rewrite_having_aggregates(inner))),
        Expr::UnaryOp { op, expr } => Expr::UnaryOp {
            op: *op,
            expr: Box::new(rewrite_having_aggregates(expr)),
        },
        other => other.clone(),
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
    if let Expr::IsNull(inner) = expr {
        let column = having_column_name(inner, output_columns)?;
        return Ok(Predicate::IsNull { column });
    }
    if let Expr::IsNotNull(inner) = expr {
        let column = having_column_name(inner, output_columns)?;
        return Ok(Predicate::IsNotNull { column });
    }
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
