//! Inline `WINDOW name AS (...)` into `OVER name` before execution (M203).

use std::collections::HashMap;

use sqlparser::ast::{
    Expr, Function, FunctionArg, FunctionArgExpr, FunctionArguments, NamedWindowDefinition,
    NamedWindowExpr, Query, Select, SelectItem, SetExpr, Statement, TableFactor, WindowSpec,
    WindowType,
};

pub fn inline(stmts: &mut [Statement]) {
    for stmt in stmts {
        if let Statement::Query(query) = stmt {
            inline_query(query);
        }
    }
}

fn inline_query(query: &mut Query) {
    inline_set(&mut query.body);
}

fn resolve_windows(defs: &[NamedWindowDefinition]) -> HashMap<String, WindowSpec> {
    let mut specs = HashMap::new();
    for NamedWindowDefinition(name, expr) in defs {
        let spec = match expr {
            NamedWindowExpr::WindowSpec(spec) => Some(spec.clone()),
            NamedWindowExpr::NamedWindow(other) => {
                specs.get(&other.value.to_ascii_lowercase()).cloned()
            }
        };
        if let Some(mut spec) = spec {
            spec.window_name = None;
            specs.insert(name.value.to_ascii_lowercase(), spec);
        }
    }
    specs
}

fn inline_set(expr: &mut SetExpr) {
    match expr {
        SetExpr::Select(select) => inline_select(select),
        SetExpr::Query(query) => inline_query(query),
        SetExpr::SetOperation { left, right, .. } => {
            inline_set(left);
            inline_set(right);
        }
        _ => {}
    }
}

fn inline_select(select: &mut Select) {
    let specs = resolve_windows(&select.named_window);
    for item in &mut select.projection {
        match item {
            SelectItem::UnnamedExpr(expr) | SelectItem::ExprWithAlias { expr, .. } => {
                inline_expr(expr, &specs);
            }
            _ => {}
        }
    }
    if let Some(selection) = select.selection.as_mut() {
        inline_expr(selection, &specs);
    }
    for table in &mut select.from {
        inline_table(&mut table.relation);
        for join in &mut table.joins {
            inline_table(&mut join.relation);
        }
    }
}

fn inline_table(factor: &mut TableFactor) {
    if let TableFactor::Derived { subquery, .. } = factor {
        inline_query(subquery);
    }
}

fn inline_expr(expr: &mut Expr, specs: &HashMap<String, WindowSpec>) {
    match expr {
        Expr::Function(func) => inline_function(func, specs),
        Expr::BinaryOp { left, right, .. } => {
            inline_expr(left, specs);
            inline_expr(right, specs);
        }
        Expr::UnaryOp { expr, .. } => inline_expr(expr, specs),
        Expr::Nested(expr) => inline_expr(expr, specs),
        Expr::Cast { expr, .. } => inline_expr(expr, specs),
        Expr::IsNull(expr) | Expr::IsNotNull(expr) => inline_expr(expr, specs),
        Expr::Between {
            expr, low, high, ..
        } => {
            inline_expr(expr, specs);
            inline_expr(low, specs);
            inline_expr(high, specs);
        }
        Expr::InList { expr, list, .. } => {
            inline_expr(expr, specs);
            for item in list {
                inline_expr(item, specs);
            }
        }
        Expr::Case {
            operand,
            conditions,
            results,
            else_result,
        } => {
            if let Some(operand) = operand {
                inline_expr(operand, specs);
            }
            for item in conditions.iter_mut().chain(results.iter_mut()) {
                inline_expr(item, specs);
            }
            if let Some(else_result) = else_result {
                inline_expr(else_result, specs);
            }
        }
        Expr::Subquery(query)
        | Expr::Exists {
            subquery: query, ..
        } => inline_query(query),
        Expr::InSubquery { expr, subquery, .. } => {
            inline_expr(expr, specs);
            inline_query(subquery);
        }
        _ => {}
    }
}

fn inline_function(func: &mut Function, specs: &HashMap<String, WindowSpec>) {
    if let FunctionArguments::List(list) = &mut func.args {
        for arg in &mut list.args {
            if let FunctionArg::Unnamed(FunctionArgExpr::Expr(expr)) = arg {
                inline_expr(expr, specs);
            }
        }
    }
    if let FunctionArguments::Subquery(query) = &mut func.args {
        inline_query(query);
    }
    if let Some(over) = func.over.as_mut() {
        inline_over(over, specs);
    }
}

fn inline_over(over: &mut WindowType, specs: &HashMap<String, WindowSpec>) {
    match over {
        WindowType::NamedWindow(name) => {
            if let Some(spec) = specs.get(&name.value.to_ascii_lowercase()) {
                *over = WindowType::WindowSpec(spec.clone());
            }
        }
        WindowType::WindowSpec(spec) => {
            let Some(name) = spec.window_name.clone() else {
                return;
            };
            let Some(base) = specs.get(&name.value.to_ascii_lowercase()) else {
                return;
            };
            if spec.partition_by.is_empty() {
                spec.partition_by = base.partition_by.clone();
            }
            if spec.order_by.is_empty() {
                spec.order_by = base.order_by.clone();
            }
            if spec.window_frame.is_none() {
                spec.window_frame = base.window_frame.clone();
            }
            spec.window_name = None;
        }
    }
}
