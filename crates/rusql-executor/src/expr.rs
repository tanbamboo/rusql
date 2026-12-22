//! SQL expression evaluation (M46).

use crate::session_var::{
    eval_session_var, eval_user_var, session_var_output_name, user_var_assign_parts, SERVER_VERSION,
};
use crate::ExecError;
use rusql_core::{
    format_ordinate, geom_as_text, geom_dimension, geom_from_wkt, geom_is_empty, geom_latitude,
    geom_longitude, geom_set_srid, geom_srid, geom_type_name, geom_xy, ExpectedGeom, GeometryFault,
    GetLockResult, ReleaseLockResult, Session,
};
use rusql_storage::Row;
use sqlparser::ast::{
    BinaryOperator, CastKind, DataType, DateTimeField, Expr, Function, FunctionArg,
    FunctionArgExpr, FunctionArguments, ObjectName, TrimWhereField, Value,
};
use std::cell::RefCell;
use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Mixes into each `UUID()` so two calls on one connection cannot collide.
static UUID_COUNTER: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static DETERMINISTIC_FN_CACHE: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// Drop per-statement caches of deterministic stored functions.
pub(crate) fn clear_deterministic_function_cache() {
    DETERMINISTIC_FN_CACHE.with(|cache| cache.borrow_mut().clear());
}

pub(crate) fn eval_expr(
    row: &Row,
    columns: &[String],
    expr: &Expr,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    match expr {
        Expr::Value(v) => value_to_string(v),
        Expr::TypedString { value, .. } => Ok(value.clone()),
        Expr::Identifier(id) => {
            if let Some(v) = eval_session_var(expr, session.map(|s| &s.session_vars))? {
                return Ok(v);
            }
            if let Some(v) = eval_user_var(expr, session) {
                return Ok(v);
            }
            cell_value(row, columns, &id.value)
        }
        Expr::CompoundIdentifier(_) => {
            if let Some(v) = eval_session_var(expr, session.map(|s| &s.session_vars))? {
                return Ok(v);
            }
            let name = crate::column_ref::column_ref_name(expr)
                .ok_or_else(|| ExecError::Message("empty compound identifier".into()))?;
            cell_value(row, columns, &name)
        }
        Expr::BinaryOp { left, op, right } => eval_binary(row, columns, left, op, right, session),
        Expr::UnaryOp {
            op: sqlparser::ast::UnaryOperator::Not,
            expr: inner,
        } => {
            let v = eval_expr(row, columns, inner, session)?;
            if is_nullish(&v) {
                return Ok(String::new());
            }
            Ok(if is_truthy(sql_text(&v)) { "0" } else { "1" }.into())
        }
        Expr::UnaryOp {
            op: sqlparser::ast::UnaryOperator::Plus,
            expr: inner,
        } => eval_expr(row, columns, inner, session),
        Expr::UnaryOp {
            op: sqlparser::ast::UnaryOperator::Minus,
            expr: inner,
        } => {
            let v = eval_expr(row, columns, inner, session)?;
            let text = canonical_number(&v);
            if let Some(digits) = text.strip_prefix('-') {
                if digits.chars().all(|c| c.is_ascii_digit()) {
                    return Ok(digits.to_string());
                }
            } else if text.chars().all(|c| c.is_ascii_digit()) {
                return Ok(if text == "0" {
                    "0".into()
                } else {
                    format!("-{text}")
                });
            }
            let n: f64 = v
                .parse()
                .map_err(|_| ExecError::Message("unary minus on non-numeric".into()))?;
            Ok((-n).to_string())
        }
        Expr::Floor { expr, .. } => eval_floor_ceil(row, columns, expr, session, true),
        Expr::Ceil { expr, .. } => eval_floor_ceil(row, columns, expr, session, false),
        Expr::Function(func) => eval_function(row, columns, func, session),
        Expr::Substring {
            expr,
            substring_from,
            substring_for,
            ..
        } => eval_substring(
            row,
            columns,
            expr,
            substring_from.as_deref(),
            substring_for.as_deref(),
            session,
        ),
        Expr::Trim {
            expr,
            trim_where,
            trim_what,
            trim_characters,
        } => {
            if trim_characters.is_some() {
                return Err(ExecError::Message(
                    "TRIM with character list is not supported".into(),
                ));
            }
            eval_trim(
                row,
                columns,
                trim_where,
                trim_what.as_deref(),
                expr,
                session,
            )
        }
        Expr::Cast {
            expr: inner,
            data_type,
            kind,
            ..
        } => eval_cast(row, columns, inner, data_type, kind, session),
        Expr::Convert {
            expr: inner,
            charset,
            data_type,
            is_try,
            target_before_value,
            styles,
        } => {
            if *is_try || *target_before_value || !styles.is_empty() {
                return Err(ExecError::Message(
                    "unsupported CONVERT syntax for this server".into(),
                ));
            }
            if let Some(charset) = charset.as_ref() {
                ensure_supported_convert_charset(charset)?;
                return eval_expr(row, columns, inner, session);
            }
            if data_type.as_ref().is_some_and(is_char_convert_target) {
                return eval_expr(row, columns, inner, session);
            }
            Err(ExecError::Message(
                "unsupported CONVERT: type conversion not implemented".into(),
            ))
        }
        Expr::Nested(inner) => eval_expr(row, columns, inner, session),
        Expr::Case {
            operand,
            conditions,
            results,
            else_result,
        } => eval_case(
            row,
            columns,
            operand.as_deref(),
            conditions,
            results,
            else_result.as_deref(),
            session,
        ),
        Expr::IsNull(inner) => {
            let v = eval_expr(row, columns, inner, session)?;
            Ok(if is_nullish(&v) {
                "1".into()
            } else {
                "0".into()
            })
        }
        Expr::IsNotNull(inner) => {
            let v = eval_expr(row, columns, inner, session)?;
            Ok(if is_nullish(&v) {
                "0".into()
            } else {
                "1".into()
            })
        }
        Expr::IsTrue(inner) => eval_is_bool(row, columns, inner, session, true, false),
        Expr::IsFalse(inner) => eval_is_bool(row, columns, inner, session, false, false),
        Expr::IsUnknown(inner) => eval_is_bool(row, columns, inner, session, false, true),
        Expr::IsNotTrue(inner) => {
            let v = eval_is_bool(row, columns, inner, session, true, false)?;
            Ok(if v == "1" { "0" } else { "1" }.into())
        }
        Expr::IsNotFalse(inner) => {
            let v = eval_is_bool(row, columns, inner, session, false, false)?;
            Ok(if v == "1" { "0" } else { "1" }.into())
        }
        Expr::IsNotUnknown(inner) => {
            let v = eval_is_bool(row, columns, inner, session, false, true)?;
            Ok(if v == "1" { "0" } else { "1" }.into())
        }
        Expr::UnaryOp {
            op: sqlparser::ast::UnaryOperator::PGBitwiseNot,
            expr: inner,
        } => {
            let v = eval_expr(row, columns, inner, session)?;
            if is_nullish(&v) {
                return Ok(String::new());
            }
            let n = bitwise_u64(&v)?;
            Ok((!n).to_string())
        }
        Expr::Like {
            negated,
            any,
            expr,
            pattern,
            escape_char,
        } => {
            if *any {
                return Err(ExecError::Message("LIKE ANY is not supported".into()));
            }
            eval_like_expr(
                row,
                columns,
                expr,
                pattern,
                *negated,
                escape_char.as_deref(),
                session,
            )
        }
        Expr::InList {
            expr,
            list,
            negated,
        } => eval_in_list(row, columns, expr, list, *negated, session),
        Expr::Between {
            expr,
            negated,
            low,
            high,
        } => eval_between(row, columns, expr, low, high, *negated, session),
        Expr::Collate { expr, collation } => {
            let name = collation
                .0
                .last()
                .map(|part| part.value.clone())
                .unwrap_or_default();
            if !name.to_ascii_lowercase().starts_with("utf8mb4_")
                && !name.eq_ignore_ascii_case("binary")
            {
                return Err(ExecError::Mysql {
                    code: 1253,
                    message: rusql_i18n::messages::sql_collation_charset_mismatch(&name, "utf8mb4"),
                });
            }
            eval_expr(row, columns, expr, session)
        }
        other => Err(ExecError::Message(format!(
            "unsupported expression: {other:?}"
        ))),
    }
}

pub(crate) fn expr_output_name(expr: &Expr, alias: Option<&str>) -> Result<String, ExecError> {
    if let Some(a) = alias {
        return Ok(a.to_string());
    }
    if let Some(name) = session_var_output_name(expr) {
        return Ok(name);
    }
    if let Some((name, rhs)) = user_var_assign_parts(expr) {
        return Ok(format!("@{name} := {rhs}"));
    }
    match expr {
        Expr::Identifier(id) => Ok(id.value.clone()),
        Expr::CompoundIdentifier(parts) => parts
            .last()
            .map(|id| id.value.clone())
            .ok_or_else(|| ExecError::Message("empty compound identifier".into())),
        Expr::Function(func) => {
            let name = func
                .name
                .0
                .last()
                .map(|id| id.value.to_ascii_uppercase())
                .unwrap_or_default();
            if name == "BIT_NOT" {
                if let Ok(arg) = function_arg_expr_text(func) {
                    return Ok(format!("~{arg}"));
                }
            }
            if name == "BIT_SHIFT" {
                if let Ok(args) = function_arg_texts(func) {
                    if args.len() == 3 {
                        return Ok(format!(
                            "{}{}{}",
                            args[0],
                            args[1].trim_matches('\''),
                            args[2]
                        ));
                    }
                }
            }
            Ok(format!("{}{}", func.name, func.args))
        }
        Expr::Substring { .. } => Ok(expr.to_string()),
        Expr::Trim { .. } => Ok(expr.to_string()),
        Expr::BinaryOp { .. } => Ok(expr.to_string()),
        Expr::Case { .. } => Ok("CASE".into()),
        Expr::Cast { .. } => Ok(expr.to_string()),
        Expr::Convert { .. } => Ok(expr.to_string()),
        Expr::Value(v) => value_to_string(v),
        Expr::IsNull(inner) => Ok(format!("{inner} IS NULL")),
        Expr::IsNotNull(inner) => Ok(format!("{inner} IS NOT NULL")),
        Expr::IsTrue(_)
        | Expr::IsFalse(_)
        | Expr::IsUnknown(_)
        | Expr::IsNotTrue(_)
        | Expr::IsNotFalse(_)
        | Expr::IsNotUnknown(_) => Ok(expr.to_string()),
        Expr::Like { .. }
        | Expr::UnaryOp { .. }
        | Expr::Nested(_)
        | Expr::TypedString { .. }
        | Expr::Subquery(_)
        | Expr::Exists { .. }
        | Expr::InSubquery { .. } => Ok(expr.to_string()),
        // MySQL names any other select expression with the expression text.
        other => Ok(other.to_string()),
    }
}

/// MySQL hex literals are binary strings, and a numeric operator uses the
/// big-endian integer value of those bytes. `x'3136' + 0` is 12598.
fn eval_numeric_operand(
    row: &Row,
    columns: &[String],
    expr: &Expr,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    if let Expr::Value(Value::HexStringLiteral(hex)) = expr {
        let digits = hex.trim_start_matches("0x").trim_start_matches("0X");
        if let Ok(n) = u128::from_str_radix(digits, 16) {
            return Ok(n.to_string());
        }
    }
    eval_expr(row, columns, expr, session)
}

fn eval_binary(
    row: &Row,
    columns: &[String],
    left: &Expr,
    op: &BinaryOperator,
    right: &Expr,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    if matches!(op, BinaryOperator::Arrow | BinaryOperator::LongArrow) {
        let json_text = eval_expr(row, columns, left, session)?;
        let path = eval_expr(row, columns, right, session)?;
        let extracted = json_extract_value(&json_text, &path)?;
        if *op == BinaryOperator::LongArrow {
            return json_unquote_value(&extracted);
        }
        return Ok(extracted);
    }
    if let (Expr::Tuple(left_items), Expr::Tuple(right_items)) = (left, right) {
        if left_items.len() != right_items.len() {
            return Err(ExecError::Message(
                rusql_i18n::messages::sql_operand_columns(1),
            ));
        }
        let mut saw_null = false;
        let mut equal = true;
        for (left_item, right_item) in left_items.iter().zip(right_items) {
            let left_value = eval_expr(row, columns, left_item, session)?;
            let right_value = eval_expr(row, columns, right_item, session)?;
            if is_nullish(&left_value) || is_nullish(&right_value) {
                if *op == BinaryOperator::Spaceship {
                    if is_nullish(&left_value) != is_nullish(&right_value) {
                        equal = false;
                    }
                } else {
                    saw_null = true;
                }
                continue;
            }
            if compare_for_expr_collated(&left_value, &right_value) != 0 {
                equal = false;
            }
        }
        let result = match op {
            BinaryOperator::Spaceship => Some(equal),
            BinaryOperator::Eq if saw_null && equal => None,
            BinaryOperator::Eq => Some(equal),
            BinaryOperator::NotEq if saw_null && equal => None,
            BinaryOperator::NotEq => Some(!equal),
            _ => {
                return Err(ExecError::Message(
                    rusql_i18n::messages::sql_unsupported_row_comparison(),
                ))
            }
        };
        return Ok(match result {
            Some(true) => "1".into(),
            Some(false) => "0".into(),
            None => String::new(),
        });
    }
    if *op == BinaryOperator::StringConcat {
        let l = eval_expr(row, columns, left, session)?;
        let r = eval_expr(row, columns, right, session)?;
        return Ok(format!("{l}{r}"));
    }
    if matches!(
        op,
        BinaryOperator::And | BinaryOperator::Or | BinaryOperator::Xor
    ) {
        let l = eval_expr(row, columns, left, session)?;
        let r = eval_expr(row, columns, right, session)?;
        let left_null = is_nullish(&l);
        let right_null = is_nullish(&r);
        let left_true = !left_null && is_truthy(sql_text(&l));
        let right_true = !right_null && is_truthy(sql_text(&r));
        let result = match op {
            BinaryOperator::And => {
                if (!left_null && !left_true) || (!right_null && !right_true) {
                    Some(false)
                } else if left_null || right_null {
                    None
                } else {
                    Some(left_true && right_true)
                }
            }
            BinaryOperator::Or => {
                if left_true || right_true {
                    Some(true)
                } else if left_null || right_null {
                    None
                } else {
                    Some(false)
                }
            }
            BinaryOperator::Xor => {
                if left_null || right_null {
                    None
                } else {
                    Some(left_true != right_true)
                }
            }
            _ => unreachable!(),
        };
        return Ok(match result {
            Some(true) => "1".into(),
            Some(false) => "0".into(),
            None => String::new(),
        });
    }
    let l = eval_numeric_operand(row, columns, left, session)?;
    let r = eval_numeric_operand(row, columns, right, session)?;
    if *op == BinaryOperator::Spaceship {
        let left_null = is_nullish(&l);
        let right_null = is_nullish(&r);
        let equal = match (left_null, right_null) {
            (true, true) => true,
            (true, false) | (false, true) => false,
            (false, false) => compare_for_expr_collated(&l, &r) == 0,
        };
        return Ok(if equal { "1".into() } else { "0".into() });
    }
    if matches!(
        op,
        BinaryOperator::Eq
            | BinaryOperator::NotEq
            | BinaryOperator::Lt
            | BinaryOperator::LtEq
            | BinaryOperator::Gt
            | BinaryOperator::GtEq
    ) {
        if is_nullish(&l) || is_nullish(&r) {
            return Ok(String::new());
        }
        let cmp = compare_select_values(left, right, &l, &r, columns, session);
        let result = match op {
            BinaryOperator::Eq => cmp == 0,
            BinaryOperator::NotEq => cmp != 0,
            BinaryOperator::Lt => cmp < 0,
            BinaryOperator::LtEq => cmp <= 0,
            BinaryOperator::Gt => cmp > 0,
            BinaryOperator::GtEq => cmp >= 0,
            _ => unreachable!(),
        };
        return Ok(if result { "1".into() } else { "0".into() });
    }
    if is_nullish(&l) || is_nullish(&r) {
        return Ok(String::new());
    }
    match op {
        BinaryOperator::BitwiseOr | BinaryOperator::BitwiseAnd | BinaryOperator::BitwiseXor => {
            bitwise_op(&l, &r, op)
        }
        BinaryOperator::PGBitwiseShiftLeft | BinaryOperator::PGBitwiseShiftRight => {
            bitwise_shift(&l, &r, op)
        }
        BinaryOperator::Plus => num_op(&l, &r, IntOp::Add, ScaleMode::Max),
        BinaryOperator::Minus => num_op(&l, &r, IntOp::Sub, ScaleMode::Max),
        BinaryOperator::Multiply => num_op(&l, &r, IntOp::Mul, ScaleMode::Sum),
        BinaryOperator::Modulo => modulo_op(&l, &r),
        BinaryOperator::Divide => {
            let a: f64 = l
                .parse()
                .map_err(|_| ExecError::Message("divide non-numeric".into()))?;
            let b: f64 = r
                .parse()
                .map_err(|_| ExecError::Message("divide non-numeric".into()))?;
            if b == 0.0 {
                // MySQL 8 returns NULL for division by zero in a SELECT.
                return Ok(String::new());
            }
            Ok((a / b).to_string())
        }
        other => Err(ExecError::Message(format!(
            "unsupported binary operator: {other:?}"
        ))),
    }
}

pub(crate) fn compare_for_expr(left: &str, right: &str) -> i32 {
    let left = sql_text(left);
    let right = sql_text(right);
    if let (Ok(a), Ok(b)) = (left.parse::<f64>(), right.parse::<f64>()) {
        return match a.partial_cmp(&b) {
            Some(std::cmp::Ordering::Less) => -1,
            Some(std::cmp::Ordering::Equal) => 0,
            Some(std::cmp::Ordering::Greater) => 1,
            None => 0,
        };
    }
    match left.cmp(right) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

fn compare_select_values(
    left_expr: &Expr,
    right_expr: &Expr,
    left: &str,
    right: &str,
    columns: &[String],
    session: Option<&Session>,
) -> i32 {
    if expr_is_temporal(left_expr, columns, session)
        || expr_is_temporal(right_expr, columns, session)
    {
        if let (Some(left_key), Some(right_key)) =
            (temporal_compare_key(left), temporal_compare_key(right))
        {
            return match left_key.cmp(&right_key) {
                std::cmp::Ordering::Less => -1,
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Greater => 1,
            };
        }
    }
    compare_for_expr_collated(left, right)
}

fn expr_is_temporal(expr: &Expr, columns: &[String], session: Option<&Session>) -> bool {
    match expr {
        Expr::Nested(inner) => expr_is_temporal(inner, columns, session),
        Expr::Cast { data_type, .. } => matches!(
            data_type,
            DataType::Date | DataType::Datetime(_) | DataType::Timestamp(_, _)
        ),
        Expr::Function(func) => {
            let name = func
                .name
                .0
                .last()
                .map(|part| part.value.to_ascii_uppercase())
                .unwrap_or_default();
            matches!(name.as_str(), "STR_TO_DATE" | "DATE" | "TIMESTAMP")
        }
        Expr::Identifier(id) => column_is_temporal(&id.value, columns, session),
        Expr::CompoundIdentifier(parts) => parts
            .last()
            .is_some_and(|id| column_is_temporal(&id.value, columns, session)),
        _ => false,
    }
}

fn column_is_temporal(name: &str, columns: &[String], session: Option<&Session>) -> bool {
    let Some(session) = session else {
        return false;
    };
    if !columns
        .iter()
        .any(|column| column.eq_ignore_ascii_case(name) || column.rsplit('.').next() == Some(name))
    {
        return false;
    }
    session.catalog.iter_tables().any(|table| {
        table.columns.iter().any(|column| {
            column.name.eq_ignore_ascii_case(name) && {
                let kind = column.data_type.to_ascii_uppercase();
                kind.starts_with("DATE")
                    || kind.starts_with("DATETIME")
                    || kind.starts_with("TIMESTAMP")
            }
        })
    })
}

fn temporal_compare_key(value: &str) -> Option<String> {
    let text = sql_text(value).trim();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let year = take_temporal_digits(bytes, &mut i, 4)?;
    let sep = *bytes.get(i)?;
    if sep != b'-' && sep != b'/' {
        return None;
    }
    i += 1;
    let month = take_temporal_digits(bytes, &mut i, 2)?;
    if bytes.get(i) != Some(&sep) {
        return None;
    }
    i += 1;
    let day = take_temporal_digits(bytes, &mut i, 2)?;
    let mut hour = 0u32;
    let mut minute = 0u32;
    let mut second = 0u32;
    if bytes.get(i) == Some(&b' ') {
        i += 1;
        hour = take_temporal_digits(bytes, &mut i, 2).unwrap_or(0);
        if bytes.get(i) == Some(&b':') {
            i += 1;
            minute = take_temporal_digits(bytes, &mut i, 2).unwrap_or(0);
            if bytes.get(i) == Some(&b':') {
                i += 1;
                second = take_temporal_digits(bytes, &mut i, 2).unwrap_or(0);
            }
        }
    }
    if !(1..=12).contains(&month) || day == 0 || day > 31 || hour > 23 || minute > 59 || second > 59
    {
        return None;
    }
    Some(format!(
        "{year:04}{month:02}{day:02}{hour:02}{minute:02}{second:02}"
    ))
}

fn take_temporal_digits(bytes: &[u8], i: &mut usize, max: usize) -> Option<u32> {
    let start = *i;
    while *i < bytes.len() && *i - start < max && bytes[*i].is_ascii_digit() {
        *i += 1;
    }
    if *i == start {
        None
    } else {
        std::str::from_utf8(&bytes[start..*i]).ok()?.parse().ok()
    }
}

/// String comparison for SELECT expressions uses the connection collation.
pub(crate) fn compare_for_expr_collated(left: &str, right: &str) -> i32 {
    let left = sql_text(left);
    let right = sql_text(right);
    if let (Ok(a), Ok(b)) = (left.parse::<f64>(), right.parse::<f64>()) {
        return match a.partial_cmp(&b) {
            Some(std::cmp::Ordering::Less) => -1,
            Some(std::cmp::Ordering::Equal) => 0,
            Some(std::cmp::Ordering::Greater) => 1,
            None => 0,
        };
    }
    match rusql_core::Collation::Utf8Mb4_0900AiCi.compare(left, right) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

pub(crate) fn expr_is_truthy(v: &str) -> bool {
    is_truthy(v)
}

fn is_truthy(v: &str) -> bool {
    if is_nullish(v) {
        return false;
    }
    if let Ok(n) = v.parse::<f64>() {
        return n != 0.0;
    }
    let prefix: String = v
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-' || *c == '+')
        .collect();
    prefix.parse::<f64>().map(|n| n != 0.0).unwrap_or(false)
}

fn eval_case(
    row: &Row,
    columns: &[String],
    operand: Option<&Expr>,
    conditions: &[Expr],
    results: &[Expr],
    else_result: Option<&Expr>,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    if conditions.len() != results.len() {
        return Err(ExecError::Message(
            "CASE WHEN/THEN branch count mismatch".into(),
        ));
    }
    for (cond, result) in conditions.iter().zip(results.iter()) {
        let matched = if let Some(opnd) = operand {
            let left = eval_expr(row, columns, opnd, session)?;
            let right = eval_expr(row, columns, cond, session)?;
            if is_nullish(&left) || is_nullish(&right) {
                false
            } else {
                compare_for_expr_collated(&left, &right) == 0
            }
        } else {
            is_truthy(&eval_expr(row, columns, cond, session)?)
        };
        if matched {
            return eval_expr(row, columns, result, session);
        }
    }
    match else_result {
        Some(e) => eval_expr(row, columns, e, session),
        None => Ok(String::new()),
    }
}

enum ScaleMode {
    /// `+` / `-` keep the wider scale (`1.50 + 2` → `3.50`).
    Max,
    /// `*` adds the scales (`1.50 * 2` → `3.00`).
    Sum,
}

#[derive(Clone, Copy)]
enum IntOp {
    Add,
    Sub,
    Mul,
}

fn bitwise_op(l: &str, r: &str, op: &BinaryOperator) -> Result<String, ExecError> {
    let a = l.parse::<i128>().unwrap_or(0) as u64;
    let b = r.parse::<i128>().unwrap_or(0) as u64;
    let value = match op {
        BinaryOperator::BitwiseOr => a | b,
        BinaryOperator::BitwiseAnd => a & b,
        BinaryOperator::BitwiseXor => a ^ b,
        _ => unreachable!(),
    };
    Ok(value.to_string())
}

fn num_op(l: &str, r: &str, op: IntOp, scale_mode: ScaleMode) -> Result<String, ExecError> {
    if !l.contains('.') && !r.contains('.') {
        if let (Ok(a), Ok(b)) = (l.trim().parse::<i128>(), r.trim().parse::<i128>()) {
            let value = match op {
                IntOp::Add => a.checked_add(b),
                IntOp::Sub => a.checked_sub(b),
                IntOp::Mul => a.checked_mul(b),
            };
            if let Some(value) = value {
                return Ok(value.to_string());
            }
        }
    }
    let a: f64 = l
        .parse()
        .map_err(|_| ExecError::Message("arithmetic on non-numeric".into()))?;
    let b: f64 = r
        .parse()
        .map_err(|_| ExecError::Message("arithmetic on non-numeric".into()))?;
    let scale = match scale_mode {
        ScaleMode::Max => decimal_scale(l).max(decimal_scale(r)),
        ScaleMode::Sum => decimal_scale(l).saturating_add(decimal_scale(r)),
    };
    let value = match op {
        IntOp::Add => a + b,
        IntOp::Sub => a - b,
        IntOp::Mul => a * b,
    };
    Ok(format_scaled(value, scale))
}

fn modulo_op(left: &str, right: &str) -> Result<String, ExecError> {
    let left = sql_text(left);
    let right = sql_text(right);
    if !left.contains('.') && !right.contains('.') {
        if let (Ok(a), Ok(b)) = (left.trim().parse::<i128>(), right.trim().parse::<i128>()) {
            if b == 0 {
                return Ok(String::new());
            }
            return Ok((a % b).to_string());
        }
    }
    let a: f64 = left
        .parse()
        .map_err(|_| ExecError::Message("arithmetic on non-numeric".into()))?;
    let b: f64 = right
        .parse()
        .map_err(|_| ExecError::Message("arithmetic on non-numeric".into()))?;
    if b == 0.0 {
        return Ok(String::new());
    }
    let scale = decimal_scale(left).max(decimal_scale(right));
    Ok(format_scaled(a % b, scale))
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

fn eval_function(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let raw_name = func
        .name
        .0
        .last()
        .map(|id| id.value.as_str())
        .ok_or_else(|| ExecError::Message("empty function name".into()))?;
    if let Some(sess) = session {
        if let Some(udf) = sess.catalog.get_function(&sess.database, raw_name) {
            let no_args = match &func.args {
                FunctionArguments::None => true,
                FunctionArguments::List(list) => list.args.is_empty(),
                FunctionArguments::Subquery(_) => false,
            };
            if udf.deterministic && no_args {
                let key = format!("{}.{}", udf.schema, udf.name.to_ascii_lowercase());
                if let Some(cached) =
                    DETERMINISTIC_FN_CACHE.with(|cache| cache.borrow().get(&key).cloned())
                {
                    return Ok(cached);
                }
                let value = eval_user_function(row, columns, udf, session)?;
                DETERMINISTIC_FN_CACHE.with(|cache| {
                    cache.borrow_mut().insert(key, value.clone());
                });
                return Ok(value);
            }
            return eval_user_function(row, columns, udf, session);
        }
    }
    if raw_name.eq_ignore_ascii_case(rusql_sql::USER_VAR_ASSIGN_FN) {
        return eval_user_var_assign(row, columns, func, session);
    }
    let name = raw_name.to_ascii_uppercase();
    match name.as_str() {
        "BIT_SHIFT" => eval_bit_shift(row, columns, func, session),
        "BIT_NOT" => {
            let arg = single_arg(row, columns, func, session)?;
            if is_nullish(&arg) {
                return Ok(String::new());
            }
            Ok((!bitwise_u64(&arg)?).to_string())
        }
        "MOD" => {
            let args = function_arg_exprs(func)?;
            if args.len() != 2 {
                return Err(ExecError::Message("MOD requires two arguments".into()));
            }
            let left = eval_expr(row, columns, args[0], session)?;
            let right = eval_expr(row, columns, args[1], session)?;
            if is_nullish(&left) || is_nullish(&right) {
                return Ok(String::new());
            }
            modulo_op(&left, &right)
        }
        "CONV" => eval_conv(row, columns, func, session),
        "ELT" => eval_elt(row, columns, func, session),
        "FIELD" => eval_field(row, columns, func, session),
        "CONCAT" => eval_concat(row, columns, func, session),
        "SUBSTRING" | "SUBSTR" => eval_substr_function(row, columns, func, session),
        "SUBSTRING_INDEX" => eval_substring_index(row, columns, func, session),
        "REPLACE" => eval_replace(row, columns, func, session),
        "LTRIM" => eval_side_trim(row, columns, func, session, TrimSide::Leading),
        "RTRIM" => eval_side_trim(row, columns, func, session, TrimSide::Trailing),
        "TRIM" => eval_trim_function(row, columns, func, session),
        "ROUND" => eval_round(row, columns, func, session),
        "DATE_ADD" | "ADDDATE" => eval_date_add(row, columns, func, session),
        "DATE_SUB" | "SUBDATE" => eval_date_sub(row, columns, func, session),
        "DATEDIFF" => eval_datediff(row, columns, func, session),
        "DATE_FORMAT" => eval_date_format(row, columns, func, session),
        "STR_TO_DATE" => eval_str_to_date(row, columns, func, session),
        "FORMAT" => eval_format(row, columns, func, session),
        "FIND_IN_SET" => eval_find_in_set(row, columns, func, session),
        "JSON_EXTRACT" => eval_json_extract(row, columns, func, session),
        "JSON_UNQUOTE" => eval_json_unquote(row, columns, func, session),
        "JSON_OBJECT" => eval_json_object(row, columns, func, session),
        "JSON_ARRAY" => eval_json_array(row, columns, func, session),
        "JSON_SET" => eval_json_set(row, columns, func, session),
        "UUID" => {
            require_no_args(func)?;
            Ok(uuid_v4_string())
        }
        "COALESCE" | "IFNULL" => eval_coalesce(row, columns, func, session),
        "NULLIF" => eval_nullif(row, columns, func, session),
        "NOW" | "CURRENT_TIMESTAMP" | "LOCALTIME" | "LOCALTIMESTAMP" => Ok(now_string(session)),
        "BENCHMARK" => {
            let args = function_arg_exprs(func)?;
            if args.len() != 2 {
                return Err(ExecError::Message(
                    "BENCHMARK requires two arguments".into(),
                ));
            }
            let _ = eval_expr(row, columns, args[1], session)?;
            Ok("0".into())
        }
        "ABS" => {
            let arg = single_arg(row, columns, func, session)?;
            if is_nullish(&arg) {
                return Ok(String::new());
            }
            let text = sql_text(&arg);
            if let Some(digits) = text.strip_prefix('-') {
                return Ok(digits.to_string());
            }
            Ok(text.to_string())
        }
        "FLOOR" => {
            let arg = single_arg(row, columns, func, session)?;
            floor_ceil_value(&arg, true)
        }
        "CEILING" | "CEIL" => {
            let arg = single_arg(row, columns, func, session)?;
            floor_ceil_value(&arg, false)
        }
        "SPACE" => {
            let arg = single_arg(row, columns, func, session)?;
            if is_nullish(&arg) {
                return Ok(String::new());
            }
            let n: usize = sql_text(&arg).parse().unwrap_or(0);
            if n == 0 {
                Ok(rusql_core::DISPLAY_EMPTY.to_string())
            } else {
                Ok(" ".repeat(n))
            }
        }
        "REPEAT" => {
            let args = function_arg_exprs(func)?;
            if args.len() != 2 {
                return Err(ExecError::Message("REPEAT requires two arguments".into()));
            }
            let text = eval_expr(row, columns, args[0], session)?;
            let count = eval_expr(row, columns, args[1], session)?;
            if is_nullish(&text) || is_nullish(&count) {
                return Ok(String::new());
            }
            let n: usize = sql_text(&count).parse().unwrap_or(0);
            let repeated = sql_text(&text).repeat(n);
            if repeated.is_empty() {
                Ok(rusql_core::DISPLAY_EMPTY.to_string())
            } else {
                Ok(repeated)
            }
        }
        "HEX" => eval_hex(row, columns, func, session),
        "UNHEX" => eval_unhex(row, columns, func, session),
        "CHARSET" => eval_charset_or_collation(row, columns, func, session, true),
        "COLLATION" => eval_charset_or_collation(row, columns, func, session, false),
        "STRCMP" => eval_strcmp(row, columns, func, session),
        "UNIX_TIMESTAMP" => eval_unix_timestamp(row, columns, func, session),
        "CURDATE" => Ok(curdate_string()),
        "LENGTH" => {
            let arg = single_arg(row, columns, func, session)?;
            if is_nullish(&arg) {
                return Ok(String::new());
            }
            Ok(sql_text(&arg).len().to_string())
        }
        "CHAR_LENGTH" | "CHARACTER_LENGTH" => {
            let arg = single_arg(row, columns, func, session)?;
            if is_nullish(&arg) {
                return Ok(String::new());
            }
            Ok(sql_text(&arg).chars().count().to_string())
        }
        "CHAR" => eval_char(row, columns, func, session),
        "LOWER" => {
            let arg = single_arg(row, columns, func, session)?;
            Ok(arg.to_ascii_lowercase())
        }
        "UPPER" => {
            let arg = single_arg(row, columns, func, session)?;
            Ok(arg.to_ascii_uppercase())
        }
        "LOCATE" => eval_locate(row, columns, func, session),
        "DATABASE" | "SCHEMA" => {
            require_no_args(func)?;
            let db = session
                .filter(|s| s.database_selected)
                .map(|s| s.database.as_str())
                .unwrap_or("");
            Ok(db.to_string())
        }
        "USER" | "SESSION_USER" => {
            require_no_args(func)?;
            Ok(session_client_user(session))
        }
        "CURRENT_USER" => {
            require_no_args(func)?;
            Ok(session_user_host(session))
        }
        "CURRENT_ROLE" => {
            require_no_args(func)?;
            Ok(session
                .map(|sess| rusql_core::format_current_role(&sess.active_roles))
                .unwrap_or_else(|| "NONE".to_string()))
        }
        "VERSION" => {
            require_no_args(func)?;
            Ok(SERVER_VERSION.to_string())
        }
        "LAST_INSERT_ID" => eval_last_insert_id(row, columns, func, session),
        "GET_LOCK" => eval_get_lock(row, columns, func, session),
        "RELEASE_LOCK" => eval_release_lock(row, columns, func, session),
        "IS_FREE_LOCK" => eval_is_free_lock(row, columns, func, session),
        "IS_USED_LOCK" => eval_is_used_lock(row, columns, func, session),
        "CONNECTION_ID" => {
            require_no_args(func)?;
            Ok(session
                .map(|s| s.id.to_string())
                .unwrap_or_else(|| "0".into()))
        }
        "ROW_COUNT" => {
            require_no_args(func)?;
            Ok(session
                .map(|s| s.row_count.to_string())
                .unwrap_or_else(|| "-1".into()))
        }
        "FOUND_ROWS" => {
            require_no_args(func)?;
            Ok(session
                .map(|s| s.found_rows.to_string())
                .unwrap_or_else(|| "0".into()))
        }
        "IF" => eval_if(row, columns, func, session),
        "GREATEST" => eval_greatest_least(row, columns, func, session, true),
        "LEAST" => eval_greatest_least(row, columns, func, session, false),
        "ST_GEOMFROMTEXT" | "ST_GEOMETRYFROMTEXT" => {
            eval_st_from_text(row, columns, func, session, raw_name, None)
        }
        "ST_POINTFROMTEXT" => eval_st_from_text(
            row,
            columns,
            func,
            session,
            raw_name,
            Some(ExpectedGeom::Point),
        ),
        "ST_LINEFROMTEXT" | "ST_LINESTRINGFROMTEXT" => eval_st_from_text(
            row,
            columns,
            func,
            session,
            raw_name,
            Some(ExpectedGeom::LineString),
        ),
        "ST_POLYFROMTEXT" | "ST_POLYGONFROMTEXT" => eval_st_from_text(
            row,
            columns,
            func,
            session,
            raw_name,
            Some(ExpectedGeom::Polygon),
        ),
        "ST_MPOINTFROMTEXT" | "ST_MULTIPOINTFROMTEXT" => eval_st_from_text(
            row,
            columns,
            func,
            session,
            raw_name,
            Some(ExpectedGeom::MultiPoint),
        ),
        "ST_MLINEFROMTEXT" | "ST_MULTILINESTRINGFROMTEXT" => eval_st_from_text(
            row,
            columns,
            func,
            session,
            raw_name,
            Some(ExpectedGeom::MultiLineString),
        ),
        "ST_MPOLYFROMTEXT" | "ST_MULTIPOLYGONFROMTEXT" => eval_st_from_text(
            row,
            columns,
            func,
            session,
            raw_name,
            Some(ExpectedGeom::MultiPolygon),
        ),
        "ST_GEOMCOLLFROMTEXT" | "ST_GEOMETRYCOLLECTIONFROMTEXT" | "ST_GEOMCOLLECTIONFROMTEXT" => {
            eval_st_from_text(
                row,
                columns,
                func,
                session,
                raw_name,
                Some(ExpectedGeom::GeometryCollection),
            )
        }
        "ST_ASTEXT" | "ST_ASWKT" => eval_st_as_text(row, columns, func, session, raw_name),
        "ST_SRID" => eval_st_srid(row, columns, func, session, raw_name),
        "ST_GEOMETRYTYPE" => eval_st_type_name(row, columns, func, session, raw_name),
        "ST_DIMENSION" => eval_st_dimension(row, columns, func, session, raw_name),
        "ST_ISEMPTY" => eval_st_is_empty(row, columns, func, session, raw_name),
        "ST_X" => eval_st_xy(row, columns, func, session, raw_name, true),
        "ST_Y" => eval_st_xy(row, columns, func, session, raw_name, false),
        "ST_LATITUDE" => eval_st_latlon(row, columns, func, session, raw_name, true),
        "ST_LONGITUDE" => eval_st_latlon(row, columns, func, session, raw_name, false),
        _ => {
            let schema = session
                .map(|sess| sess.database.as_str())
                .filter(|schema| !schema.is_empty())
                .unwrap_or("rusql");
            let qualified = if func.name.0.len() > 1 {
                func.name.to_string()
            } else {
                format!("{schema}.{raw_name}")
            };
            Err(ExecError::Mysql {
                code: 1305,
                message: rusql_i18n::messages::function_not_found(&qualified),
            })
        }
    }
}

fn eval_floor_ceil(
    row: &Row,
    columns: &[String],
    expr: &Expr,
    session: Option<&Session>,
    floor: bool,
) -> Result<String, ExecError> {
    let value = eval_expr(row, columns, expr, session)?;
    floor_ceil_value(&value, floor)
}

fn floor_ceil_value(value: &str, floor: bool) -> Result<String, ExecError> {
    if is_nullish(value) {
        return Ok(String::new());
    }
    let number: f64 = sql_text(value)
        .parse()
        .map_err(|_| ExecError::Message("FLOOR/CEILING on non-numeric".into()))?;
    let rounded = if floor { number.floor() } else { number.ceil() };
    if rounded.fract() == 0.0 && rounded.abs() < i64::MAX as f64 {
        Ok((rounded as i64).to_string())
    } else {
        Ok(rounded.to_string())
    }
}

fn gis_fn(raw: &str) -> String {
    raw.to_ascii_lowercase()
}

fn st_call_args(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
    raw_name: &str,
    min: usize,
    max: usize,
) -> Result<Vec<String>, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() < min || args.len() > max {
        return Err(ExecError::Mysql {
            code: 1582,
            message: rusql_i18n::messages::sql_native_wrong_param_count(raw_name),
        });
    }
    Ok(args)
}

fn gis_fault(fault: GeometryFault, raw_name: &str) -> ExecError {
    let name = gis_fn(raw_name);
    match fault {
        GeometryFault::InvalidData | GeometryFault::NotGeometry => ExecError::Mysql {
            code: 3037,
            message: rusql_i18n::messages::sql_gis_invalid_data(&name),
        },
        GeometryFault::UnexpectedType { expected, actual } => ExecError::Mysql {
            code: 3516,
            message: rusql_i18n::messages::sql_gis_unexpected_type(expected, actual, &name),
        },
        GeometryFault::SrsNotFound(srid) => ExecError::Mysql {
            code: 3548,
            message: rusql_i18n::messages::sql_srs_not_found(srid),
        },
        GeometryFault::LatitudeOutOfRange(value) => ExecError::Mysql {
            code: 3617,
            message: rusql_i18n::messages::sql_latitude_out_of_range(&name, value),
        },
        GeometryFault::LongitudeOutOfRange(value) => ExecError::Mysql {
            code: 3616,
            message: rusql_i18n::messages::sql_longitude_out_of_range(&name, value),
        },
        GeometryFault::NotGeographic { srid } => ExecError::Mysql {
            code: 3726,
            message: rusql_i18n::messages::sql_gis_not_geographic(&name, srid),
        },
        GeometryFault::TypeMismatch | GeometryFault::SridMismatch { .. } => ExecError::Mysql {
            code: 3037,
            message: rusql_i18n::messages::sql_gis_invalid_data(&name),
        },
    }
}

fn parse_srid_arg(text: &str, raw_name: &str) -> Result<u32, ExecError> {
    let name = gis_fn(raw_name);
    let trimmed = text.trim();
    if let Ok(n) = trimmed.parse::<u32>() {
        if trimmed.chars().all(|c| c.is_ascii_digit()) {
            return Ok(n);
        }
    }
    if let Ok(n) = trimmed.parse::<i64>() {
        if trimmed.starts_with('-') || trimmed.starts_with('+') {
            return Err(ExecError::Mysql {
                code: 1690,
                message: rusql_i18n::messages::sql_srid_out_of_range(&name),
            });
        }
        if (0..=i64::from(u32::MAX)).contains(&n) {
            return Ok(u32::try_from(n).unwrap_or(0));
        }
        return Err(ExecError::Mysql {
            code: 1690,
            message: rusql_i18n::messages::sql_srid_out_of_range(&name),
        });
    }
    if let Ok(n) = trimmed.parse::<f64>() {
        if n.is_finite() && (0.0..=f64::from(u32::MAX)).contains(&n) {
            return Ok(n as u32);
        }
    }
    Err(ExecError::Mysql {
        code: 1690,
        message: rusql_i18n::messages::sql_srid_out_of_range(&name),
    })
}

fn eval_st_from_text(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
    raw_name: &str,
    expect: Option<ExpectedGeom>,
) -> Result<String, ExecError> {
    let args = st_call_args(row, columns, func, session, raw_name, 1, 2)?;
    if args.iter().any(|a| is_nullish(a)) {
        return Ok(String::new());
    }
    let srid = if args.len() == 2 {
        parse_srid_arg(&args[1], raw_name)?
    } else {
        0
    };
    geom_from_wkt(&args[0], srid, expect).map_err(|err| gis_fault(err, raw_name))
}

fn eval_st_as_text(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
    raw_name: &str,
) -> Result<String, ExecError> {
    let args = st_call_args(row, columns, func, session, raw_name, 1, 1)?;
    if is_nullish(&args[0]) {
        return Ok(String::new());
    }
    geom_as_text(&args[0]).map_err(|err| gis_fault(err, raw_name))
}

fn eval_st_srid(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
    raw_name: &str,
) -> Result<String, ExecError> {
    let args = st_call_args(row, columns, func, session, raw_name, 1, 2)?;
    if args.iter().any(|a| is_nullish(a)) {
        return Ok(String::new());
    }
    if args.len() == 1 {
        return geom_srid(&args[0])
            .map(|srid| srid.to_string())
            .map_err(|err| gis_fault(err, raw_name));
    }
    let srid = parse_srid_arg(&args[1], raw_name)?;
    geom_set_srid(&args[0], srid).map_err(|err| gis_fault(err, raw_name))
}

fn eval_st_type_name(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
    raw_name: &str,
) -> Result<String, ExecError> {
    let args = st_call_args(row, columns, func, session, raw_name, 1, 1)?;
    if is_nullish(&args[0]) {
        return Ok(String::new());
    }
    geom_type_name(&args[0])
        .map(str::to_string)
        .map_err(|err| gis_fault(err, raw_name))
}

fn eval_st_dimension(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
    raw_name: &str,
) -> Result<String, ExecError> {
    let args = st_call_args(row, columns, func, session, raw_name, 1, 1)?;
    if is_nullish(&args[0]) {
        return Ok(String::new());
    }
    geom_dimension(&args[0])
        .map(|n| n.to_string())
        .map_err(|err| gis_fault(err, raw_name))
}

fn eval_st_is_empty(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
    raw_name: &str,
) -> Result<String, ExecError> {
    let args = st_call_args(row, columns, func, session, raw_name, 1, 1)?;
    if is_nullish(&args[0]) {
        return Ok(String::new());
    }
    geom_is_empty(&args[0])
        .map(|empty| if empty { "1" } else { "0" }.to_string())
        .map_err(|err| gis_fault(err, raw_name))
}

fn eval_st_xy(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
    raw_name: &str,
    x_axis: bool,
) -> Result<String, ExecError> {
    let args = st_call_args(row, columns, func, session, raw_name, 1, 1)?;
    if is_nullish(&args[0]) {
        return Ok(String::new());
    }
    let (x, y) = geom_xy(&args[0]).map_err(|err| gis_fault(err, raw_name))?;
    Ok(format_ordinate(if x_axis { x } else { y }))
}

fn eval_st_latlon(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
    raw_name: &str,
    latitude: bool,
) -> Result<String, ExecError> {
    let args = st_call_args(row, columns, func, session, raw_name, 1, 1)?;
    if is_nullish(&args[0]) {
        return Ok(String::new());
    }
    let value = if latitude {
        geom_latitude(&args[0])
    } else {
        geom_longitude(&args[0])
    }
    .map_err(|err| gis_fault(err, raw_name))?;
    Ok(format_ordinate(value))
}

fn eval_if(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() != 3 {
        return Err(ExecError::Message("IF requires three arguments".into()));
    }
    if is_truthy(&args[0]) {
        Ok(args[1].clone())
    } else {
        Ok(args[2].clone())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GreatestLeastLiteralKind {
    String,
    Numeric,
    Other,
}

fn greatest_least_literal_kinds(
    func: &Function,
) -> Result<Vec<GreatestLeastLiteralKind>, ExecError> {
    let FunctionArguments::List(list) = &func.args else {
        return Ok(vec![]);
    };
    list.args
        .iter()
        .map(|arg| match arg {
            FunctionArg::Unnamed(FunctionArgExpr::Expr(expr))
            | FunctionArg::Named {
                arg: FunctionArgExpr::Expr(expr),
                ..
            } => Ok(match expr {
                Expr::Value(Value::Number(_, _)) => GreatestLeastLiteralKind::Numeric,
                Expr::Value(Value::SingleQuotedString(_))
                | Expr::Value(Value::DoubleQuotedString(_))
                | Expr::Value(Value::HexStringLiteral(_)) => GreatestLeastLiteralKind::String,
                _ => GreatestLeastLiteralKind::Other,
            }),
            other => Err(ExecError::Message(format!(
                "unsupported function argument: {other:?}"
            ))),
        })
        .collect()
}

/// MySQL 8.0: numeric literals compare as double; quoted strings vs numbers compare as strings.
fn compare_greatest_least(left: &str, right: &str, kinds: &[GreatestLeastLiteralKind]) -> i32 {
    let has_string = kinds
        .iter()
        .any(|k| matches!(k, GreatestLeastLiteralKind::String));
    let has_numeric = kinds
        .iter()
        .any(|k| matches!(k, GreatestLeastLiteralKind::Numeric));
    let use_string = has_string && has_numeric
        || kinds
            .iter()
            .all(|k| matches!(k, GreatestLeastLiteralKind::String));
    if use_string {
        return match left.cmp(right) {
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 1,
        };
    }
    compare_for_expr(left, right)
}

/// MySQL `GREATEST` / `LEAST` (M142): two or more args; any NULL → SQL NULL (default sql_mode).
fn eval_greatest_least(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
    pick_max: bool,
) -> Result<String, ExecError> {
    let fname = func
        .name
        .0
        .last()
        .map(|id| id.value.as_str())
        .unwrap_or("GREATEST");
    let kinds = greatest_least_literal_kinds(func)?;
    let args = function_args(row, columns, func, session)?;
    if args.len() < 2 {
        return Err(json_wrong_param_count(fname));
    }
    for arg in &args {
        if is_nullish(arg) {
            return Ok(String::new());
        }
    }
    let mut best = args[0].clone();
    for arg in args.iter().skip(1) {
        let cmp = compare_greatest_least(&best, arg, &kinds);
        let take = if pick_max { cmp < 0 } else { cmp > 0 };
        if take {
            best.clone_from(arg);
        }
    }
    Ok(best)
}

fn eval_substr_function(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let FunctionArguments::List(list) = &func.args else {
        return Err(ExecError::Message(
            "SUBSTRING requires 2 or 3 arguments".into(),
        ));
    };
    if list.args.len() < 2 || list.args.len() > 3 {
        return Err(ExecError::Message(
            "SUBSTRING requires 2 or 3 arguments".into(),
        ));
    }
    let source = function_arg_expr(&list.args[0])?;
    let from = function_arg_expr(&list.args[1])?;
    let length = if list.args.len() == 3 {
        Some(function_arg_expr(&list.args[2])?)
    } else {
        None
    };
    eval_substring(row, columns, source, Some(from), length, session)
}

fn eval_substring(
    row: &Row,
    columns: &[String],
    source: &Expr,
    from: Option<&Expr>,
    length: Option<&Expr>,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let s = eval_expr(row, columns, source, session)?;
    if is_nullish(&s) {
        return Ok(String::new());
    }
    let pos = match from {
        Some(e) => {
            let v = eval_expr(row, columns, e, session)?;
            if is_nullish(&v) {
                return Ok(String::new());
            }
            parse_int_arg(&v)?
        }
        None => 1,
    };
    let len = match length {
        Some(e) => {
            let v = eval_expr(row, columns, e, session)?;
            if is_nullish(&v) {
                return Ok(String::new());
            }
            Some(parse_int_arg(&v)?)
        }
        None => None,
    };
    Ok(mysql_substring(&s, pos, len))
}

/// MySQL `SUBSTRING`/`SUBSTR`: 1-based `pos`; negative `pos` counts from the end.
fn mysql_substring(s: &str, pos: i64, len: Option<i64>) -> String {
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len() as i64;
    if let Some(l) = len {
        if l <= 0 {
            return String::new();
        }
    }
    let start = if pos > 0 {
        pos - 1
    } else if pos < 0 {
        n + pos
    } else {
        return String::new();
    };
    let start = start.max(0);
    if start >= n {
        return String::new();
    }
    let end = match len {
        Some(l) => start.saturating_add(l).min(n),
        None => n,
    };
    chars[start as usize..end as usize].iter().collect()
}

#[derive(Copy, Clone)]
enum TrimSide {
    Both,
    Leading,
    Trailing,
}

fn eval_trim(
    row: &Row,
    columns: &[String],
    trim_where: &Option<TrimWhereField>,
    trim_what: Option<&Expr>,
    expr: &Expr,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let s = eval_expr(row, columns, expr, session)?;
    if is_nullish(&s) {
        return Ok(String::new());
    }
    let rem = match trim_what {
        Some(w) => {
            let r = eval_expr(row, columns, w, session)?;
            if is_nullish(&r) {
                return Ok(String::new());
            }
            Some(r)
        }
        None => None,
    };
    Ok(mysql_trim(&s, trim_where.as_ref().copied(), rem.as_deref()))
}

fn eval_trim_function(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() != 1 {
        return Err(ExecError::Message("TRIM requires one argument".into()));
    }
    if is_nullish(&args[0]) {
        return Ok(String::new());
    }
    Ok(mysql_trim(&args[0], None, None))
}

fn eval_side_trim(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
    side: TrimSide,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.is_empty() || args.len() > 2 {
        return Err(ExecError::Message(format!(
            "{} requires 1 or 2 arguments",
            func.name
        )));
    }
    if is_nullish(&args[0]) {
        return Ok(String::new());
    }
    let rem = if args.len() == 2 {
        if is_nullish(&args[1]) {
            return Ok(String::new());
        }
        Some(args[1].as_str())
    } else {
        None
    };
    Ok(mysql_trim(
        &args[0],
        Some(match side {
            TrimSide::Both => TrimWhereField::Both,
            TrimSide::Leading => TrimWhereField::Leading,
            TrimSide::Trailing => TrimWhereField::Trailing,
        }),
        rem,
    ))
}

/// MySQL `TRIM`: default removes spaces; optional `remstr` removes any of those characters.
fn mysql_trim(s: &str, trim_where: Option<TrimWhereField>, rem: Option<&str>) -> String {
    let side = match trim_where {
        None | Some(TrimWhereField::Both) => TrimSide::Both,
        Some(TrimWhereField::Leading) => TrimSide::Leading,
        Some(TrimWhereField::Trailing) => TrimSide::Trailing,
    };
    match rem {
        None => match side {
            TrimSide::Both => s.trim().to_string(),
            TrimSide::Leading => s.trim_start().to_string(),
            TrimSide::Trailing => s.trim_end().to_string(),
        },
        Some(rem) => mysql_trim_characters(s, side, rem),
    }
}

fn mysql_trim_characters(s: &str, side: TrimSide, rem: &str) -> String {
    if rem.is_empty() {
        return String::new();
    }
    let rem_set: std::collections::HashSet<char> = rem.chars().collect();
    let chars: Vec<char> = s.chars().collect();
    let mut start = 0usize;
    let mut end = chars.len();
    if matches!(side, TrimSide::Both | TrimSide::Leading) {
        while start < end && rem_set.contains(&chars[start]) {
            start += 1;
        }
    }
    if matches!(side, TrimSide::Both | TrimSide::Trailing) {
        while end > start && rem_set.contains(&chars[end - 1]) {
            end -= 1;
        }
    }
    chars[start..end].iter().collect()
}

fn eval_replace(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() != 3 {
        return Err(ExecError::Message(
            "REPLACE requires three arguments".into(),
        ));
    }
    if is_nullish(&args[0]) || is_nullish(&args[2]) {
        return Ok(String::new());
    }
    // Empty `from` is valid (MySQL returns `str` unchanged); rusql uses empty string for SQL NULL.
    Ok(mysql_replace(&args[0], &args[1], &args[2]))
}

/// MySQL `REPLACE(str, from_str, to_str)`: empty `from_str` returns `str` unchanged.
fn mysql_replace(s: &str, from: &str, to: &str) -> String {
    if from.is_empty() {
        return s.to_string();
    }
    s.replace(from, to)
}

fn eval_substring_index(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() != 3 {
        return Err(ExecError::Message(
            "SUBSTRING_INDEX requires three arguments".into(),
        ));
    }
    if is_nullish(&args[0]) || is_nullish(&args[2]) {
        return Ok(String::new());
    }
    let count = parse_int_arg(&args[2])?;
    // Empty delimiter is valid (MySQL returns ''); rusql uses empty string for SQL NULL.
    Ok(mysql_substring_index(&args[0], &args[1], count))
}

fn mysql_substring_index(s: &str, delim: &str, count: i64) -> String {
    if count == 0 || delim.is_empty() {
        return String::new();
    }
    let parts: Vec<&str> = s.split(delim).collect();
    if count > 0 {
        let n = count as usize;
        if n >= parts.len() {
            return s.to_string();
        }
        parts[..n].join(delim)
    } else {
        let n = (-count) as usize;
        if n >= parts.len() {
            return s.to_string();
        }
        let start = parts.len().saturating_sub(n);
        parts[start..].join(delim)
    }
}

fn eval_round(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.is_empty() || args.len() > 2 {
        return Err(ExecError::Message("ROUND requires 1 or 2 arguments".into()));
    }
    if is_nullish(&args[0]) {
        return Ok(String::new());
    }
    let digits_requested = if args.len() == 2 {
        if is_nullish(&args[1]) {
            return Ok(String::new());
        }
        parse_int_arg(&args[1])?
    } else {
        0
    };
    let raw = canonical_number(&args[0]);
    if digits_requested == 0 && raw.chars().all(|c| c.is_ascii_digit() || c == '-') {
        return Ok(raw);
    }
    let x: f64 = args[0]
        .parse()
        .map_err(|_| ExecError::Message("ROUND non-numeric".into()))?;
    let digits = if args.len() == 2 {
        if is_nullish(&args[1]) {
            return Ok(String::new());
        }
        parse_int_arg(&args[1])?
    } else {
        0
    };
    let rounded = round_half_away_from_zero(x, digits);
    Ok(format_round_cell(rounded, digits))
}

/// Half away from zero (MySQL-like for this slice; not banker's rounding).
fn round_half_away_from_zero(x: f64, digits: i64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let digits = digits.clamp(-15, 15);
    let factor = 10f64.powi(digits as i32);
    if !factor.is_finite() || factor == 0.0 {
        return x;
    }
    let scaled = x * factor;
    let rounded = if scaled >= 0.0 {
        (scaled + 0.5).floor()
    } else {
        (scaled - 0.5).ceil()
    };
    rounded / factor
}

fn format_round_cell(n: f64, digits: i64) -> String {
    if !n.is_finite() {
        return String::new();
    }
    if digits <= 0 {
        format!("{n:.0}")
    } else {
        n.to_string()
    }
}

fn eval_date_add(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    eval_date_interval(row, columns, func, session, false)
}

fn eval_date_sub(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    eval_date_interval(row, columns, func, session, true)
}

fn eval_date_interval(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
    subtract: bool,
) -> Result<String, ExecError> {
    let label = if subtract { "DATE_SUB" } else { "DATE_ADD" };
    let FunctionArguments::List(list) = &func.args else {
        return Err(ExecError::Message(format!(
            "{label} requires a datetime and INTERVAL"
        )));
    };
    if list.args.len() != 2 {
        return Err(ExecError::Message(format!(
            "{label} requires a datetime and INTERVAL"
        )));
    }
    let date_expr = function_arg_expr(&list.args[0])?;
    let date_str = eval_expr(row, columns, date_expr, session)?;
    if is_nullish(&date_str) {
        return Ok(String::new());
    }
    let Expr::Interval(interval) = function_arg_expr(&list.args[1])? else {
        return Err(ExecError::Message(format!(
            "{label} requires INTERVAL unit (DAY/HOUR/MINUTE/SECOND)"
        )));
    };
    let value = eval_expr(row, columns, interval.value.as_ref(), session)?;
    if is_nullish(&value) {
        return Ok(String::new());
    }
    let field = interval
        .leading_field
        .as_ref()
        .and_then(interval_field_name)
        .ok_or_else(|| {
            ExecError::Message(format!(
                "{label} requires INTERVAL unit (DAY/HOUR/MINUTE/SECOND)"
            ))
        })?;
    let (stamp, date_only) = datetime_stamp(&date_str);
    let result = if subtract {
        subtract_schedule_interval(&stamp, &value, field)
    } else {
        add_schedule_interval(&stamp, &value, field)
    }
    .ok_or_else(|| ExecError::Message(format!("{label} invalid datetime or INTERVAL unit")))?;
    let calendar_unit = matches!(field, "DAY" | "WEEK" | "MONTH" | "YEAR");
    if date_only && calendar_unit {
        Ok(result.get(..10).unwrap_or(result.as_str()).to_string())
    } else {
        Ok(result)
    }
}

fn eval_datediff(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() != 2 {
        return Err(ExecError::Message("DATEDIFF requires two arguments".into()));
    }
    if is_nullish(&args[0]) || is_nullish(&args[1]) {
        return Ok(String::new());
    }
    let days = datediff_days(&args[0], &args[1])
        .ok_or_else(|| ExecError::Message("DATEDIFF invalid date".into()))?;
    Ok(days.to_string())
}

fn eval_date_format(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() != 2 {
        return Err(ExecError::Message(
            "DATE_FORMAT requires two arguments".into(),
        ));
    }
    if is_nullish(&args[0]) || is_nullish(&args[1]) {
        return Ok(String::new());
    }
    let (stamp, _) = datetime_stamp(&args[0]);
    let secs = parse_stamp_secs(&stamp)
        .ok_or_else(|| ExecError::Message("DATE_FORMAT invalid datetime".into()))?;
    mysql_date_format(secs, &args[1])
}

/// Supported `DATE_FORMAT` specifiers for M140: `%Y`, `%m`, `%d`, `%H`, `%i`, `%s`, and `%%`.
fn mysql_date_format(secs: u64, format: &str) -> Result<String, ExecError> {
    let days = secs / 86400;
    let time = secs % 86400;
    let (y, mo, d) = civil_from_days(days as i64);
    let h = time / 3600;
    let min = (time % 3600) / 60;
    let s = time % 60;
    let mut out = String::new();
    let chars: Vec<char> = format.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '%' {
            if i + 1 >= chars.len() {
                return Err(ExecError::Message(
                    "DATE_FORMAT incomplete format specifier".into(),
                ));
            }
            match chars[i + 1] {
                '%' => out.push('%'),
                'Y' => out.push_str(&format!("{y:04}")),
                'm' => out.push_str(&format!("{mo:02}")),
                'd' => out.push_str(&format!("{d:02}")),
                'H' => out.push_str(&format!("{h:02}")),
                'i' => out.push_str(&format!("{min:02}")),
                's' => out.push_str(&format!("{s:02}")),
                other => {
                    return Err(ExecError::Message(format!(
                        "unsupported DATE_FORMAT specifier: %{other}"
                    )));
                }
            }
            i += 2;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    Ok(out)
}

fn eval_str_to_date(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() != 2 {
        return Err(ExecError::Message(
            "STR_TO_DATE requires two arguments".into(),
        ));
    }
    if is_nullish(&args[0]) || is_nullish(&args[1]) {
        return Ok(String::new());
    }
    Ok(str_to_date(&args[0], &args[1]).unwrap_or_default())
}

fn str_to_date(input: &str, format: &str) -> Option<String> {
    let input = input.trim();
    let mut chars = input.chars().peekable();
    let fmt: Vec<char> = format.chars().collect();
    let mut i = 0;
    let mut year = None;
    let mut month = None;
    let mut day = None;
    let mut hour = 0u32;
    let mut minute = 0u32;
    let mut second = 0u32;
    let mut saw_time = false;
    while i < fmt.len() {
        if fmt[i] == '%' {
            let spec = *fmt.get(i + 1)?;
            i += 2;
            match spec {
                '%' => {
                    if chars.next()? != '%' {
                        return None;
                    }
                }
                'Y' => year = Some(take_digits(&mut chars, 4)?),
                'm' => month = Some(take_digits(&mut chars, 2)?),
                'd' => day = Some(take_digits(&mut chars, 2)?),
                'H' => {
                    hour = take_digits(&mut chars, 2)?;
                    saw_time = true;
                }
                'i' => {
                    minute = take_digits(&mut chars, 2)?;
                    saw_time = true;
                }
                's' => {
                    second = take_digits(&mut chars, 2)?;
                    saw_time = true;
                }
                _ => return None,
            }
        } else {
            if chars.next()? != fmt[i] {
                return None;
            }
            i += 1;
        }
    }
    let year = year?;
    let month = month?;
    let day = day?;
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return None;
    }
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    if saw_time {
        Some(format!(
            "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}"
        ))
    } else {
        Some(format!("{year:04}-{month:02}-{day:02}"))
    }
}

fn take_digits(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, max: usize) -> Option<u32> {
    let mut text = String::new();
    while text.len() < max {
        match chars.peek() {
            Some(ch) if ch.is_ascii_digit() => {
                text.push(*ch);
                chars.next();
            }
            _ => break,
        }
    }
    if text.is_empty() {
        None
    } else {
        text.parse().ok()
    }
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 0,
    }
}

fn eval_find_in_set(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() != 2 {
        return Err(ExecError::Message(
            "FIND_IN_SET requires two arguments".into(),
        ));
    }
    if is_nullish(&args[0]) || is_nullish(&args[1]) {
        return Ok(String::new());
    }
    let needle = if args[0] == rusql_core::DISPLAY_EMPTY {
        ""
    } else {
        args[0].as_str()
    };
    let haystack = if args[1] == rusql_core::DISPLAY_EMPTY {
        ""
    } else {
        args[1].as_str()
    };
    if haystack.is_empty() {
        return Ok("0".into());
    }
    for (index, part) in haystack.split(',').enumerate() {
        if part == needle {
            return Ok((index + 1).to_string());
        }
    }
    Ok("0".into())
}

fn eval_format(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() < 2 || args.len() > 3 {
        return Err(ExecError::Message(
            "FORMAT requires two or three arguments".into(),
        ));
    }
    if args.iter().any(|arg| is_nullish(arg)) {
        return Ok(String::new());
    }
    let value: f64 = args[0]
        .parse()
        .map_err(|_| ExecError::Message("FORMAT on non-numeric".into()))?;
    let decimals: usize = args[1]
        .parse()
        .map_err(|_| ExecError::Message("FORMAT decimals must be an integer".into()))?;
    let locale = args.get(2).map(String::as_str).unwrap_or("en_US");
    let (thousands, decimal) = match locale {
        "sk_SK" | "cs_CZ" | "de_DE" | "fr_FR" => (' ', ','),
        _ => (',', '.'),
    };
    let negative = value.is_sign_negative() && value != 0.0;
    let rounded = format!("{:.*}", decimals, value.abs());
    let (whole, frac) = rounded.split_once('.').unwrap_or((rounded.as_str(), ""));
    let mut grouped = String::new();
    for (idx, ch) in whole.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            grouped.push(thousands);
        }
        grouped.push(ch);
    }
    let mut out: String = grouped.chars().rev().collect();
    if decimals > 0 {
        out.push(decimal);
        out.push_str(frac);
    }
    if negative {
        out.insert(0, '-');
    }
    Ok(out)
}

fn parse_ymd_date(s: &str) -> Option<(i64, i64, i64)> {
    let (stamp, _) = datetime_stamp(s);
    if stamp.len() < 10 {
        return None;
    }
    let y: i64 = stamp.get(0..4)?.parse().ok()?;
    let mo: i64 = stamp.get(5..7)?.parse().ok()?;
    let d: i64 = stamp.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    Some((y, mo, d))
}

fn datediff_days(left: &str, right: &str) -> Option<i64> {
    let (y1, m1, d1) = parse_ymd_date(left)?;
    let (y2, m2, d2) = parse_ymd_date(right)?;
    Some(days_from_civil(y1, m1, d1) - days_from_civil(y2, m2, d2))
}

fn interval_field_name(field: &DateTimeField) -> Option<&'static str> {
    match field {
        DateTimeField::Second => Some("SECOND"),
        DateTimeField::Minute => Some("MINUTE"),
        DateTimeField::Hour => Some("HOUR"),
        DateTimeField::Day => Some("DAY"),
        DateTimeField::Week(_) => Some("WEEK"),
        DateTimeField::Month => Some("MONTH"),
        DateTimeField::Year => Some("YEAR"),
        _ => None,
    }
}

fn datetime_stamp(s: &str) -> (String, bool) {
    let s = s.trim();
    if is_date_only(s) {
        (format!("{s} 00:00:00"), true)
    } else {
        (s.to_string(), false)
    }
}

fn is_date_only(s: &str) -> bool {
    s.len() == 10 && s.as_bytes().get(4) == Some(&b'-') && s.as_bytes().get(7) == Some(&b'-')
}

fn function_arg_expr(arg: &FunctionArg) -> Result<&Expr, ExecError> {
    match arg {
        FunctionArg::Unnamed(FunctionArgExpr::Expr(expr))
        | FunctionArg::Named {
            arg: FunctionArgExpr::Expr(expr),
            ..
        } => Ok(expr),
        other => Err(ExecError::Message(format!(
            "unsupported function argument: {other:?}"
        ))),
    }
}

fn parse_int_arg(s: &str) -> Result<i64, ExecError> {
    let s = s.trim();
    if let Ok(n) = s.parse::<i64>() {
        return Ok(n);
    }
    let f: f64 = s
        .parse()
        .map_err(|_| ExecError::Message("non-numeric function argument".into()))?;
    Ok(f.trunc() as i64)
}

/// `LAST_INSERT_ID(expr)` setter argument when this projection is that call.
pub(crate) fn last_insert_id_expr_arg(expr: &Expr) -> Option<&Expr> {
    let Expr::Function(func) = expr else {
        return None;
    };
    let fname = func.name.0.last()?.value.as_str();
    if !fname.eq_ignore_ascii_case("LAST_INSERT_ID") {
        return None;
    }
    let FunctionArguments::List(list) = &func.args else {
        return None;
    };
    if list.args.len() != 1 {
        return None;
    }
    match &list.args[0] {
        FunctionArg::Unnamed(FunctionArgExpr::Expr(inner))
        | FunctionArg::Named {
            arg: FunctionArgExpr::Expr(inner),
            ..
        } => Some(inner),
        _ => None,
    }
}

fn eval_last_insert_id(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    match &func.args {
        FunctionArguments::None => Ok(session
            .map(|s| s.last_insert_id.to_string())
            .unwrap_or_else(|| "0".into())),
        FunctionArguments::List(list) if list.args.is_empty() => Ok(session
            .map(|s| s.last_insert_id.to_string())
            .unwrap_or_else(|| "0".into())),
        FunctionArguments::List(list) if list.args.len() == 1 => {
            let raw = single_arg(row, columns, func, session)?;
            Ok(coerce_last_insert_id(&raw).to_string())
        }
        FunctionArguments::List(_) | FunctionArguments::Subquery(_) => Err(ExecError::Message(
            rusql_i18n::messages::sql_incorrect_parameter_count(&func.name.to_string()),
        )),
    }
}

fn eval_get_lock(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() != 2 {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_incorrect_parameter_count(&func.name.to_string()),
        ));
    }
    if is_invalid_lock_name(&args[0]) {
        return Err(user_lock_invalid_name("NULL"));
    }
    if is_nullish(&args[1]) {
        return Ok(String::new());
    }
    let Some(session) = session else {
        return Ok(String::new());
    };
    let timeout_secs = parse_int_arg(&args[1]).unwrap_or(0);
    let wait = user_lock_wait_from_secs(timeout_secs);
    match session.user_locks.get_lock(session.id, &args[0], wait) {
        GetLockResult::Acquired => Ok("1".into()),
        GetLockResult::Timeout => Ok("0".into()),
        GetLockResult::NameTooLong => Err(user_lock_wrong_name(&args[0])),
    }
}

fn user_lock_wait_from_secs(secs: i64) -> rusql_core::UserLockWait {
    use rusql_core::UserLockWait;
    use std::time::Duration;
    if secs == 0 {
        UserLockWait::NonBlocking
    } else if secs < 0 {
        UserLockWait::Forever
    } else {
        UserLockWait::Timed(Duration::from_secs(secs as u64))
    }
}

fn eval_is_free_lock(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() != 1 {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_incorrect_parameter_count(&func.name.to_string()),
        ));
    }
    if is_invalid_lock_name(&args[0]) {
        return Err(user_lock_invalid_name("NULL"));
    }
    let Some(session) = session else {
        return Ok(String::new());
    };
    match session.user_locks.is_free_lock(&args[0]) {
        Some(true) => Ok("1".into()),
        Some(false) => Ok("0".into()),
        None => Err(user_lock_wrong_name(&args[0])),
    }
}

fn eval_is_used_lock(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() != 1 {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_incorrect_parameter_count(&func.name.to_string()),
        ));
    }
    if is_invalid_lock_name(&args[0]) {
        return Err(user_lock_invalid_name("NULL"));
    }
    let Some(session) = session else {
        return Ok(String::new());
    };
    match session.user_locks.is_used_lock(&args[0]) {
        Some(id) => Ok(id.to_string()),
        None => {
            if args[0].len() > rusql_core::USER_LOCK_NAME_MAX_BYTES {
                Err(user_lock_wrong_name(&args[0]))
            } else {
                Ok(String::new())
            }
        }
    }
}

fn eval_release_lock(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() != 1 {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_incorrect_parameter_count(&func.name.to_string()),
        ));
    }
    if is_invalid_lock_name(&args[0]) {
        return Err(user_lock_invalid_name("NULL"));
    }
    let Some(session) = session else {
        return Ok(String::new());
    };
    match session.user_locks.release_lock(session.id, &args[0]) {
        ReleaseLockResult::Released => Ok("1".into()),
        ReleaseLockResult::NotHolder => Ok("0".into()),
        ReleaseLockResult::NotExists => Ok(String::new()),
        ReleaseLockResult::NameTooLong => Err(user_lock_wrong_name(&args[0])),
    }
}

fn user_lock_wrong_name(name: &str) -> ExecError {
    ExecError::Mysql {
        code: 1470,
        message: rusql_i18n::messages::sql_user_lock_wrong_name(name),
    }
}

fn user_lock_invalid_name(name: &str) -> ExecError {
    ExecError::Mysql {
        code: 3057,
        message: rusql_i18n::messages::sql_user_lock_invalid_name(name),
    }
}

/// MySQL-like `LAST_INSERT_ID(expr)` coercion to `BIGINT UNSIGNED`.
/// Finite floats round to nearest integer (half away from zero, matching MySQL
/// `LAST_INSERT_ID(5.9)` → `6`); non-numeric input is `0`; negatives wrap as unsigned.
pub(crate) fn coerce_last_insert_id(raw: &str) -> u64 {
    let s = raw.trim();
    if s.is_empty() {
        return 0;
    }
    if let Ok(n) = s.parse::<u64>() {
        return n;
    }
    if let Ok(n) = s.parse::<i64>() {
        return n as u64;
    }
    if let Ok(f) = s.parse::<f64>() {
        if !f.is_finite() {
            return 0;
        }
        return f.round() as i64 as u64;
    }
    coerce_leading_numeric(s)
}

fn coerce_leading_numeric(s: &str) -> u64 {
    let bytes = s.as_bytes();
    let mut i = 0;
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        i = 1;
    }
    let start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    if i == start {
        return 0;
    }
    coerce_last_insert_id(&s[..i])
}

fn require_no_args(func: &Function) -> Result<(), ExecError> {
    match &func.args {
        FunctionArguments::None => Ok(()),
        FunctionArguments::List(list) if list.args.is_empty() => Ok(()),
        FunctionArguments::List(_) | FunctionArguments::Subquery(_) => Err(ExecError::Message(
            rusql_i18n::messages::sql_incorrect_parameter_count(&func.name.to_string()),
        )),
    }
}

/// RFC 4122 version 4 UUID as MySQL's 8-4-4-4-12 lowercase hex form (not MySQL's time-based v1).
fn uuid_v4_string() -> String {
    let mut bytes = [0u8; 16];
    fill_os_entropy(&mut bytes);
    let n = UUID_COUNTER.fetch_add(1, Ordering::Relaxed);
    bytes[0] ^= (n >> 24) as u8;
    bytes[1] ^= (n >> 16) as u8;
    bytes[2] ^= (n >> 8) as u8;
    bytes[3] ^= n as u8;
    // Version 4 (random) and RFC 4122 variant.
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    )
}

fn fill_os_entropy(bytes: &mut [u8; 16]) {
    for chunk in bytes.chunks_mut(8) {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(UUID_COUNTER.load(Ordering::Relaxed));
        hasher.write_u128(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        let n = hasher.finish().to_le_bytes();
        chunk.copy_from_slice(&n[..chunk.len()]);
    }
}

fn account_host(session: &Session) -> &str {
    if session.host.is_empty() {
        "%"
    } else {
        session.host.as_str()
    }
}

/// `CURRENT_USER()`: the account that authenticated (`user@host` pattern).
fn session_user_host(session: Option<&Session>) -> String {
    match session {
        Some(s) => format!("{}@{}", s.user, account_host(s)),
        None => "root@%".into(),
    }
}

/// `USER()` / `SESSION_USER()`: the client address when the server recorded one.
fn session_client_user(session: Option<&Session>) -> String {
    match session {
        Some(s) => {
            let host = if !s.client_host.is_empty() {
                s.client_host.as_str()
            } else {
                account_host(s)
            };
            format!("{}@{}", s.user, host)
        }
        None => "root@%".into(),
    }
}

fn stmt_user_var_assign(stmt: &str) -> Option<String> {
    let trimmed = stmt.trim().trim_end_matches(';').trim();
    let rest = trimmed
        .strip_prefix("SET ")
        .or_else(|| trimmed.strip_prefix("set "))?;
    Some(rest.trim().to_string())
}

fn eval_user_function(
    row: &Row,
    columns: &[String],
    func: &rusql_core::FunctionMeta,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    for stmt in &func.body {
        if rusql_sql::parse(stmt).is_err() {
            return Err(ExecError::Message(
                "unsupported stored function statement".into(),
            ));
        }
        // User-variable SET is applied by evaluating the assignment expression.
        if let Some(assign) = stmt_user_var_assign(stmt) {
            let assign_sql = format!("SELECT {assign}");
            let parsed =
                rusql_sql::parse(&assign_sql).map_err(|e| ExecError::Message(e.to_string()))?;
            if let Some(sqlparser::ast::Statement::Query(query)) = parsed.into_iter().next() {
                if let sqlparser::ast::SetExpr::Select(select) = query.body.as_ref() {
                    if let sqlparser::ast::SelectItem::UnnamedExpr(expr) = &select.projection[0] {
                        let _ = eval_expr(row, columns, expr, session)?;
                    }
                }
            }
        }
    }
    let sql = format!("SELECT {}", func.return_expr);
    let stmt = rusql_sql::parse(&sql)
        .map_err(|e| ExecError::Message(e.to_string()))?
        .into_iter()
        .next()
        .ok_or_else(|| ExecError::Message("empty function body".into()))?;
    let sqlparser::ast::Statement::Query(q) = stmt else {
        return Err(ExecError::Message("invalid function body".into()));
    };
    let sqlparser::ast::SetExpr::Select(select) = q.body.as_ref() else {
        return Err(ExecError::Message("invalid function body".into()));
    };
    let sqlparser::ast::SelectItem::UnnamedExpr(expr) = &select.projection[0] else {
        return Err(ExecError::Message("invalid function body".into()));
    };
    eval_expr(row, columns, expr, session)
}

/// MySQL `JSON_EXTRACT(json, path)` for the `$.key` / `$.a.b` subset (M115).
/// Numbers are unquoted (`1`); missing paths are SQL NULL (empty cell).
/// Invalid JSON is errno 3141 (`ER_INVALID_JSON_TEXT`).
fn eval_json_extract(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() != 2 {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_json_extract_arg_count(),
        ));
    }
    json_extract_value(&args[0], &args[1])
}

/// MySQL `JSON_UNQUOTE(json_val)` (M133). Quoted JSON strings are unescaped;
/// other text is returned as-is. Invalid quoted JSON is errno 3141.
fn eval_json_unquote(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() != 1 {
        return Err(ExecError::Message(
            rusql_i18n::messages::sql_json_unquote_arg_count(),
        ));
    }
    json_unquote_value(&args[0])
}

fn json_extract_value(json_text: &str, path: &str) -> Result<String, ExecError> {
    if is_nullish(json_text) || is_nullish(path) {
        return Ok(String::new());
    }
    let value: serde_json::Value =
        serde_json::from_str(json_text).map_err(|e| ExecError::Mysql {
            code: 3141,
            message: rusql_i18n::messages::sql_invalid_json_text(&e.to_string()),
        })?;
    let Some(keys) = parse_json_object_path(path) else {
        return Ok(String::new());
    };
    let mut current = &value;
    for key in keys {
        match current {
            serde_json::Value::Object(map) => match map.get(&key) {
                Some(next) => current = next,
                None => return Ok(String::new()),
            },
            _ => return Ok(String::new()),
        }
    }
    Ok(current.to_string())
}

fn json_unquote_value(text: &str) -> Result<String, ExecError> {
    if is_nullish(text) {
        return Ok(String::new());
    }
    if text.starts_with('"') && text.ends_with('"') {
        return serde_json::from_str::<String>(text).map_err(|e| ExecError::Mysql {
            code: 3141,
            message: rusql_i18n::messages::sql_invalid_json_text_in_function(
                "json_unquote",
                &e.to_string(),
            ),
        });
    }
    Ok(text.to_string())
}

/// MySQL `JSON_OBJECT(key, val[, key, val] …)` (M134). Odd-length args are errno 1582.
/// NULL keys are errno 3158. Result text uses MySQL's spaced canonical JSON.
fn eval_json_object(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let exprs = function_arg_exprs(func)?;
    if exprs.len() % 2 != 0 {
        return Err(json_wrong_param_count("JSON_OBJECT"));
    }
    let mut map = serde_json::Map::new();
    for pair in exprs.chunks(2) {
        let key = eval_json_object_key(row, columns, pair[0], session)?;
        let val = eval_json_arg(row, columns, pair[1], session)?;
        map.insert(key, val);
    }
    Ok(mysql_json_to_string(&serde_json::Value::Object(map)))
}

/// MySQL `JSON_ARRAY([val[, val] …])` (M134), including `JSON_ARRAY()` → `[]`.
fn eval_json_array(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let exprs = function_arg_exprs(func)?;
    let mut items = Vec::with_capacity(exprs.len());
    for expr in exprs {
        items.push(eval_json_arg(row, columns, expr, session)?);
    }
    Ok(mysql_json_to_string(&serde_json::Value::Array(items)))
}

/// MySQL `JSON_SET(json_doc, path, val[, path, val] …)` (M134).
/// Missing last-component keys are added when the parent object exists
/// (`JSON_SET('{}', '$.a', 1)`). Nested paths whose parent is missing are a
/// no-op like MySQL 8.0. Existing keys are replaced. Invalid JSON is errno
/// 3141. Bad arity is errno 1582.
fn eval_json_set(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let exprs = function_arg_exprs(func)?;
    if exprs.len() < 3 || exprs.len() % 2 == 0 {
        return Err(json_wrong_param_count("JSON_SET"));
    }
    let doc_text = eval_expr(row, columns, exprs[0], session)?;
    if is_nullish(&doc_text) {
        return Ok(String::new());
    }
    let mut doc: serde_json::Value =
        serde_json::from_str(&doc_text).map_err(|e| ExecError::Mysql {
            code: 3141,
            message: rusql_i18n::messages::sql_invalid_json_text_in_function(
                "json_set",
                &e.to_string(),
            ),
        })?;
    for pair in exprs[1..].chunks(2) {
        let path = eval_expr(row, columns, pair[0], session)?;
        if is_nullish(&path) {
            return Ok(String::new());
        }
        let Some(keys) = parse_json_object_path(&path) else {
            return Err(ExecError::Mysql {
                code: 3143,
                message: rusql_i18n::messages::sql_invalid_json_path(&path),
            });
        };
        let val = eval_json_arg(row, columns, pair[1], session)?;
        json_set_path(&mut doc, &keys, val);
    }
    Ok(mysql_json_to_string(&doc))
}

fn json_wrong_param_count(name: &str) -> ExecError {
    ExecError::Mysql {
        code: 1582,
        message: rusql_i18n::messages::sql_incorrect_parameter_count(name),
    }
}

fn eval_json_object_key(
    row: &Row,
    columns: &[String],
    expr: &Expr,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    if matches!(expr, Expr::Value(Value::Null)) {
        return Err(json_null_member_name());
    }
    let key = eval_expr(row, columns, expr, session)?;
    if is_nullish(&key) {
        return Err(json_null_member_name());
    }
    Ok(key)
}

fn json_null_member_name() -> ExecError {
    ExecError::Mysql {
        code: 3158,
        message: rusql_i18n::messages::sql_json_null_member_name(),
    }
}

fn eval_json_arg(
    row: &Row,
    columns: &[String],
    expr: &Expr,
    session: Option<&Session>,
) -> Result<serde_json::Value, ExecError> {
    match expr {
        Expr::Nested(inner) => eval_json_arg(row, columns, inner, session),
        Expr::Value(v) => json_from_sql_value(v),
        Expr::Function(func) => {
            let text = eval_function(row, columns, func, session)?;
            if is_nullish(&text) {
                return Ok(serde_json::Value::Null);
            }
            let name = func
                .name
                .0
                .last()
                .map(|id| id.value.to_ascii_uppercase())
                .unwrap_or_default();
            if matches!(
                name.as_str(),
                "JSON_OBJECT" | "JSON_ARRAY" | "JSON_SET" | "JSON_EXTRACT"
            ) {
                return Ok(parse_json_or_string(text));
            }
            Ok(sql_cell_to_json_value(&text))
        }
        Expr::BinaryOp { op, .. }
            if matches!(op, BinaryOperator::Arrow | BinaryOperator::LongArrow) =>
        {
            let text = eval_expr(row, columns, expr, session)?;
            if is_nullish(&text) {
                return Ok(serde_json::Value::Null);
            }
            if *op == BinaryOperator::Arrow {
                return Ok(parse_json_or_string(text));
            }
            Ok(sql_cell_to_json_value(&text))
        }
        other => {
            let text = eval_expr(row, columns, other, session)?;
            Ok(sql_cell_to_json_value(&text))
        }
    }
}

fn json_from_sql_value(v: &Value) -> Result<serde_json::Value, ExecError> {
    match v {
        Value::Null => Ok(serde_json::Value::Null),
        Value::Number(n, _) => Ok(sql_number_to_json(n)),
        Value::SingleQuotedString(s) | Value::DoubleQuotedString(s) => {
            Ok(serde_json::Value::String(s.clone()))
        }
        Value::Boolean(b) => Ok(serde_json::Value::Bool(*b)),
        other => {
            let s = value_to_string(other)?;
            Ok(sql_cell_to_json_value(&s))
        }
    }
}

fn sql_number_to_json(n: &str) -> serde_json::Value {
    if let Ok(i) = n.parse::<i64>() {
        return serde_json::Value::Number(i.into());
    }
    if let Ok(u) = n.parse::<u64>() {
        return serde_json::Value::Number(u.into());
    }
    match serde_json::from_str::<serde_json::Value>(n) {
        Ok(serde_json::Value::Number(num)) => serde_json::Value::Number(num),
        _ => serde_json::Value::String(n.to_string()),
    }
}

fn sql_cell_to_json_value(s: &str) -> serde_json::Value {
    if is_nullish(s) {
        return serde_json::Value::Null;
    }
    match serde_json::from_str::<serde_json::Value>(s) {
        Ok(serde_json::Value::Number(n)) => serde_json::Value::Number(n),
        _ => serde_json::Value::String(s.to_string()),
    }
}

fn parse_json_or_string(text: String) -> serde_json::Value {
    match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(_) => serde_json::Value::String(text),
    }
}

/// MySQL JSON text: space after `:` and `,`; object keys in sorted order.
fn mysql_json_to_string(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => "null".into(),
        serde_json::Value::Bool(true) => "true".into(),
        serde_json::Value::Bool(false) => "false".into(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::String(s) => {
            serde_json::to_string(s).unwrap_or_else(|_| format!("\"{s}\""))
        }
        serde_json::Value::Array(items) => {
            let inner: Vec<String> = items.iter().map(mysql_json_to_string).collect();
            format!("[{}]", inner.join(", "))
        }
        serde_json::Value::Object(map) => {
            let inner: Vec<String> = map
                .iter()
                .map(|(k, v)| {
                    let key = serde_json::to_string(k).unwrap_or_else(|_| format!("\"{k}\""));
                    format!("{}: {}", key, mysql_json_to_string(v))
                })
                .collect();
            format!("{{{}}}", inner.join(", "))
        }
    }
}

fn json_set_path(root: &mut serde_json::Value, keys: &[String], val: serde_json::Value) {
    if keys.is_empty() {
        *root = val;
        return;
    }
    let mut current = root;
    for key in &keys[..keys.len() - 1] {
        match current {
            serde_json::Value::Object(map) => match map.get_mut(key) {
                Some(next) => current = next,
                None => return,
            },
            _ => return,
        }
    }
    if let serde_json::Value::Object(map) = current {
        map.insert(keys[keys.len() - 1].clone(), val);
    }
}

fn function_arg_exprs(func: &Function) -> Result<Vec<&Expr>, ExecError> {
    match &func.args {
        FunctionArguments::List(list) => list
            .args
            .iter()
            .map(|arg| match arg {
                FunctionArg::Unnamed(arg) | FunctionArg::Named { arg, .. } => match arg {
                    FunctionArgExpr::Expr(expr) => Ok(expr),
                    other => Err(ExecError::Message(format!(
                        "unsupported function argument: {other:?}"
                    ))),
                },
                other => Err(ExecError::Message(format!(
                    "unsupported function argument: {other:?}"
                ))),
            })
            .collect(),
        FunctionArguments::None => Ok(vec![]),
        other => Err(ExecError::Message(format!(
            "unsupported function arguments: {other:?}"
        ))),
    }
}

/// Parses `$` or `$.ident(.ident)*`. Other JSONPath (arrays, quoted keys) is out of scope.
fn parse_json_object_path(path: &str) -> Option<Vec<String>> {
    let path = path.trim();
    let rest = path.strip_prefix('$')?;
    if rest.is_empty() {
        return Some(Vec::new());
    }
    let mut keys = Vec::new();
    let mut s = rest;
    while !s.is_empty() {
        s = s.strip_prefix('.')?;
        if s.is_empty() {
            return None;
        }
        let end = s.find('.').unwrap_or(s.len());
        let key = &s[..end];
        if !is_json_path_ident(key) {
            return None;
        }
        keys.push(key.to_string());
        s = &s[end..];
    }
    Some(keys)
}

fn is_json_path_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn eval_like_expr(
    row: &Row,
    columns: &[String],
    expr: &Expr,
    pattern: &Expr,
    negated: bool,
    escape_char: Option<&str>,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let value = eval_expr(row, columns, expr, session)?;
    let pattern = eval_expr(row, columns, pattern, session)?;
    if is_nullish(&value) || is_nullish(&pattern) {
        return Ok(String::new());
    }
    let escape = like_escape(escape_char)?;
    let matched = sql_like_match(
        sql_text(&value),
        sql_text(&pattern),
        escape,
        rusql_core::DEFAULT_COLLATION,
    );
    let matched = if negated { !matched } else { matched };
    Ok(if matched { "1".into() } else { "0".into() })
}

fn like_escape(escape_char: Option<&str>) -> Result<Option<char>, ExecError> {
    match escape_char {
        None if rusql_sql::no_backslash_escapes() => Ok(None),
        None => Ok(Some('\\')),
        Some(text)
            if text.chars().count() > 1
                || (text.is_empty() && rusql_sql::no_backslash_escapes()) =>
        {
            Err(ExecError::Mysql {
                code: 1210,
                message: rusql_i18n::messages::sql_wrong_arguments("ESCAPE"),
            })
        }
        Some("") => Ok(None),
        Some(text) => Ok(text.chars().next()),
    }
}

/// MySQL `LIKE`: `%` matches any sequence, `_` matches one character.
pub(crate) fn sql_like_match(
    cell: &str,
    pattern: &str,
    escape: Option<char>,
    collation: rusql_core::Collation,
) -> bool {
    let cell: Vec<char> = cell.chars().collect();
    let pattern: Vec<char> = pattern.chars().collect();
    like_chars(&cell, &pattern, escape, collation)
}

fn like_chars(
    cell: &[char],
    pattern: &[char],
    escape: Option<char>,
    collation: rusql_core::Collation,
) -> bool {
    match pattern.split_first() {
        None => cell.is_empty(),
        Some((&ch, rest)) if escape == Some(ch) => match rest.split_first() {
            Some((&lit, tail)) => {
                !cell.is_empty()
                    && like_char_eq(cell[0], lit, collation)
                    && like_chars(&cell[1..], tail, escape, collation)
            }
            None => false,
        },
        Some((&'%', rest)) => {
            like_chars(cell, rest, escape, collation)
                || (!cell.is_empty() && like_chars(&cell[1..], pattern, escape, collation))
        }
        Some((&'_', rest)) => !cell.is_empty() && like_chars(&cell[1..], rest, escape, collation),
        Some((&ch, rest)) => {
            !cell.is_empty()
                && like_char_eq(cell[0], ch, collation)
                && like_chars(&cell[1..], rest, escape, collation)
        }
    }
}

fn like_char_eq(left: char, right: char, collation: rusql_core::Collation) -> bool {
    left == right || collation.eq(&left.to_string(), &right.to_string())
}

fn eval_user_var_assign(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let assign = Expr::Function(func.clone());
    let Some((name, rhs)) = user_var_assign_parts(&assign) else {
        return Err(ExecError::Message(
            "user variable assignment is missing a name".into(),
        ));
    };
    let value = eval_expr(row, columns, rhs, session)?;
    if let Some(session) = session {
        session
            .user_vars
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(name, value.clone());
    }
    Ok(value)
}

fn eval_between(
    row: &Row,
    columns: &[String],
    expr: &Expr,
    low: &Expr,
    high: &Expr,
    negated: bool,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let value = eval_expr(row, columns, expr, session)?;
    let low_value = eval_expr(row, columns, low, session)?;
    let high_value = eval_expr(row, columns, high, session)?;
    if is_nullish(&value) || is_nullish(&low_value) || is_nullish(&high_value) {
        return Ok(String::new());
    }
    let matched = compare_select_values(expr, low, &value, &low_value, columns, session) >= 0
        && compare_select_values(expr, high, &value, &high_value, columns, session) <= 0;
    let matched = if negated { !matched } else { matched };
    Ok(if matched { "1".into() } else { "0".into() })
}

fn eval_in_list(
    row: &Row,
    columns: &[String],
    expr: &Expr,
    list: &[Expr],
    negated: bool,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let value = eval_expr(row, columns, expr, session)?;
    if is_nullish(&value) {
        return Ok(String::new());
    }
    let mut found = false;
    let mut saw_null = false;
    for item in list {
        let other = eval_expr(row, columns, item, session)?;
        if is_nullish(&other) {
            saw_null = true;
            continue;
        }
        if value.eq_ignore_ascii_case(&other) {
            found = true;
            break;
        }
    }
    if negated {
        if found {
            return Ok("0".into());
        }
        if saw_null {
            return Ok(String::new());
        }
        return Ok("1".into());
    }
    if found {
        return Ok("1".into());
    }
    if saw_null {
        return Ok(String::new());
    }
    Ok("0".into())
}

fn eval_concat(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.iter().any(|arg| is_nullish(arg)) {
        return Ok(String::new());
    }
    let joined: String = args.iter().map(|arg| sql_text(arg)).collect();
    if joined.is_empty() {
        Ok(rusql_core::DISPLAY_EMPTY.to_string())
    } else {
        Ok(joined)
    }
}

fn eval_coalesce(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    for arg in function_args(row, columns, func, session)? {
        if !is_nullish(&arg) {
            return Ok(arg);
        }
    }
    Ok(String::new())
}

fn eval_nullif(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() != 2 {
        return Err(ExecError::Message("NULLIF requires two arguments".into()));
    }
    if args[0] == args[1] {
        Ok(String::new())
    } else {
        Ok(args[0].clone())
    }
}

fn charset_object_name(name: &ObjectName) -> String {
    name.0
        .iter()
        .map(|id| id.value.clone())
        .collect::<Vec<_>>()
        .join(".")
}

fn ensure_supported_convert_charset(charset: &ObjectName) -> Result<(), ExecError> {
    let name = charset_object_name(charset);
    if rusql_core::is_supported_character_set_name(&name) {
        return Ok(());
    }
    Err(ExecError::Mysql {
        code: 1115,
        message: rusql_i18n::messages::sql_unknown_character_set(&name),
    })
}

fn is_char_convert_target(data_type: &DataType) -> bool {
    matches!(
        data_type,
        DataType::Char(_)
            | DataType::Character(_)
            | DataType::Varchar(_)
            | DataType::CharacterVarying(_)
            | DataType::CharVarying(_)
            | DataType::Nvarchar(_)
            | DataType::Text
            | DataType::String(_)
    )
}

fn eval_cast(
    row: &Row,
    columns: &[String],
    inner: &Expr,
    data_type: &DataType,
    kind: &CastKind,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let _ = kind;
    let v = eval_expr(row, columns, inner, session)?;
    if is_nullish(&v) {
        return Ok(String::new());
    }
    match data_type {
        DataType::Int(_)
        | DataType::Integer(_)
        | DataType::BigInt(_)
        | DataType::SmallInt(_)
        | DataType::UnsignedInt(_)
        | DataType::UnsignedInteger(_)
        | DataType::UnsignedBigInt(_)
        | DataType::UnsignedSmallInt(_)
        | DataType::UnsignedTinyInt(_)
        | DataType::UnsignedMediumInt(_) => cast_integer_text(&v, data_type),
        DataType::Custom(name, _)
            if charset_object_name(name).eq_ignore_ascii_case("unsigned")
                || charset_object_name(name).eq_ignore_ascii_case("rusqlunsigned")
                || charset_object_name(name).eq_ignore_ascii_case("signed") =>
        {
            let unsigned = charset_object_name(name).eq_ignore_ascii_case("unsigned")
                || charset_object_name(name).eq_ignore_ascii_case("rusqlunsigned");
            cast_integer_text(
                &v,
                if unsigned {
                    &DataType::UnsignedBigInt(None)
                } else {
                    &DataType::BigInt(None)
                },
            )
        }
        DataType::Varchar(_) | DataType::Text | DataType::Char(_) | DataType::String(_) => Ok(v),
        DataType::Decimal(_) | DataType::Numeric(_) => {
            let n: f64 = v
                .parse()
                .map_err(|_| ExecError::Message("CAST to DECIMAL failed".into()))?;
            Ok(n.to_string())
        }
        other => Err(ExecError::Message(format!(
            "unsupported CAST target type: {other:?}"
        ))),
    }
}

fn cast_integer_text(value: &str, data_type: &DataType) -> Result<String, ExecError> {
    let unsigned = matches!(
        data_type,
        DataType::UnsignedInt(_)
            | DataType::UnsignedInteger(_)
            | DataType::UnsignedBigInt(_)
            | DataType::UnsignedSmallInt(_)
            | DataType::UnsignedTinyInt(_)
            | DataType::UnsignedMediumInt(_)
    );
    let trimmed = value.trim();
    if unsigned {
        if let Ok(n) = trimmed.parse::<u64>() {
            return Ok(n.to_string());
        }
        if let Ok(n) = trimmed.parse::<i64>() {
            return Ok((n as u64).to_string());
        }
        if let Ok(n) = trimmed.parse::<f64>() {
            if n < 0.0 {
                return Ok((n as i64 as u64).to_string());
            }
            if n <= u64::MAX as f64 {
                return Ok((n as u64).to_string());
            }
        }
        return Err(ExecError::Message("CAST to INT failed".into()));
    }
    if let Ok(n) = trimmed.parse::<i64>() {
        return Ok(n.to_string());
    }
    if let Ok(n) = trimmed.parse::<u64>() {
        return Ok((n as i64).to_string());
    }
    if let Ok(n) = trimmed.parse::<f64>() {
        return Ok((n as i64).to_string());
    }
    Err(ExecError::Message("CAST to INT failed".into()))
}

fn function_args(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<Vec<String>, ExecError> {
    match &func.args {
        FunctionArguments::List(list) => list
            .args
            .iter()
            .map(|arg| match arg {
                FunctionArg::Unnamed(arg) | FunctionArg::Named { arg, .. } => match arg {
                    FunctionArgExpr::Expr(expr) => eval_expr(row, columns, expr, session),
                    other => Err(ExecError::Message(format!(
                        "unsupported function argument: {other:?}"
                    ))),
                },
                other => Err(ExecError::Message(format!(
                    "unsupported function argument: {other:?}"
                ))),
            })
            .collect(),
        FunctionArguments::None => Ok(vec![]),
        other => Err(ExecError::Message(format!(
            "unsupported function arguments: {other:?}"
        ))),
    }
}

/// MySQL `LOCATE(substr, str[, pos])`. Position is 1-based. Missing is `0`.
fn eval_locate(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() < 2 || args.len() > 3 {
        return Err(ExecError::Message(
            "LOCATE requires two or three arguments".into(),
        ));
    }
    let start = if args.len() == 3 {
        let pos: i64 = args[2]
            .parse()
            .map_err(|_| ExecError::Message("LOCATE position is not an integer".into()))?;
        if pos < 1 {
            return Ok("0".into());
        }
        pos as usize
    } else {
        1
    };
    let needle = args[0].to_ascii_lowercase();
    let haystack = args[1].to_ascii_lowercase();
    if needle.is_empty() {
        return Ok(start.to_string());
    }
    let start0 = start - 1;
    if start0 > haystack.len() {
        return Ok("0".into());
    }
    Ok(haystack[start0..]
        .find(&needle)
        .map(|index| (index + start).to_string())
        .unwrap_or_else(|| "0".into()))
}

fn single_arg(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    args.into_iter()
        .next()
        .ok_or_else(|| ExecError::Message("function missing argument".into()))
}

fn cell_value(row: &Row, columns: &[String], name: &str) -> Result<String, ExecError> {
    let idx = crate::column_ref::resolve_column_index(columns, name)?;
    Ok(row.get(idx).cloned().unwrap_or_default())
}

fn value_to_string(v: &Value) -> Result<String, ExecError> {
    match v {
        Value::Null => Ok(String::new()),
        Value::Number(n, _) => Ok(canonical_number(n)),
        Value::SingleQuotedString(s) | Value::DoubleQuotedString(s) => {
            if s.is_empty() {
                Ok(rusql_core::DISPLAY_EMPTY.to_string())
            } else {
                Ok(s.clone())
            }
        }
        Value::HexStringLiteral(s) => Ok(s.clone()),
        Value::Boolean(true) => Ok("1".into()),
        Value::Boolean(false) => Ok("0".into()),
        other => Err(ExecError::Message(format!("unsupported value: {other:?}"))),
    }
}

fn is_nullish(v: &str) -> bool {
    v.is_empty()
}

fn is_invalid_lock_name(v: &str) -> bool {
    is_nullish(v) || v == rusql_core::DISPLAY_EMPTY
}

fn canonical_number(raw: &str) -> String {
    let trimmed = raw.trim();
    let (sign, digits) = if let Some(rest) = trimmed.strip_prefix('+') {
        ("", rest)
    } else if let Some(rest) = trimmed.strip_prefix('-') {
        ("-", rest)
    } else {
        ("", trimmed)
    };
    if digits.contains('.') || digits.contains('e') || digits.contains('E') {
        return trimmed.trim_start_matches('+').to_string();
    }
    let stripped = digits.trim_start_matches('0');
    let body = if stripped.is_empty() { "0" } else { stripped };
    if body == "0" {
        "0".into()
    } else {
        format!("{sign}{body}")
    }
}

fn function_arg_texts(func: &Function) -> Result<Vec<String>, ExecError> {
    match &func.args {
        FunctionArguments::List(list) => Ok(list
            .args
            .iter()
            .filter_map(|arg| match arg {
                FunctionArg::Unnamed(FunctionArgExpr::Expr(expr)) => Some(expr.to_string()),
                _ => None,
            })
            .collect()),
        _ => Err(ExecError::Message("unsupported function arguments".into())),
    }
}

fn function_arg_expr_text(func: &Function) -> Result<String, ExecError> {
    function_arg_texts(func)?
        .into_iter()
        .next()
        .ok_or_else(|| ExecError::Message("missing function argument".into()))
}

fn eval_elt(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.is_empty() || is_nullish(&args[0]) {
        return Ok(String::new());
    }
    let idx = args[0].parse::<i64>().unwrap_or(0);
    if idx < 1 || idx as usize >= args.len() {
        return Ok(String::new());
    }
    Ok(args[idx as usize].clone())
}

fn eval_field(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() < 2 || is_nullish(&args[0]) {
        return Ok("0".into());
    }
    for (i, candidate) in args.iter().enumerate().skip(1) {
        if !is_nullish(candidate) && compare_for_expr_collated(&args[0], candidate) == 0 {
            return Ok(i.to_string());
        }
    }
    Ok("0".into())
}

fn eval_conv(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() != 3 {
        return Err(ExecError::Message("CONV requires three arguments".into()));
    }
    if args.iter().any(|arg| is_nullish(arg)) {
        return Ok(String::new());
    }
    let from = args[1].parse::<u32>().unwrap_or(0);
    let to = args[2].parse::<i32>().unwrap_or(0);
    if !(2..=36).contains(&from) || to == 0 || to.unsigned_abs() < 2 || to.unsigned_abs() > 36 {
        return Ok(String::new());
    }
    let negative = args[0].starts_with('-');
    let digits = args[0].trim_start_matches(['+', '-']);
    let Ok(value) = u64::from_str_radix(digits, from) else {
        return Ok("0".into());
    };
    let radix = to.unsigned_abs();
    let mut n = value;
    let mut out = String::new();
    if n == 0 {
        out.push('0');
    }
    while n > 0 {
        let digit = (n % u64::from(radix)) as u32;
        out.push(char::from_digit(digit, radix).unwrap_or('0'));
        n /= u64::from(radix);
    }
    let mut text: String = out.chars().rev().collect();
    if to < 0 && negative {
        text.insert(0, '-');
    }
    Ok(text.to_ascii_uppercase())
}

pub(crate) fn sql_text(value: &str) -> &str {
    if value == rusql_core::DISPLAY_EMPTY {
        ""
    } else {
        value
    }
}

fn eval_is_bool(
    row: &Row,
    columns: &[String],
    inner: &Expr,
    session: Option<&Session>,
    want_true: bool,
    unknown: bool,
) -> Result<String, ExecError> {
    let v = eval_expr(row, columns, inner, session)?;
    if unknown {
        return Ok(if is_nullish(&v) { "1" } else { "0" }.into());
    }
    if is_nullish(&v) {
        return Ok("0".into());
    }
    let truth = is_truthy(sql_text(&v));
    Ok(if truth == want_true { "1" } else { "0" }.into())
}

fn bitwise_u64(value: &str) -> Result<u64, ExecError> {
    let text = sql_text(value).trim();
    if let Ok(n) = text.parse::<u64>() {
        return Ok(n);
    }
    if let Ok(n) = text.parse::<i64>() {
        return Ok(n as u64);
    }
    Err(ExecError::Message(format!(
        "bitwise operand is not an integer: {value}"
    )))
}

fn eval_bit_shift(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() != 3 {
        return Err(ExecError::Message(
            "BIT_SHIFT requires a value, a direction, and a count".into(),
        ));
    }
    let op = if args[1].contains(">>") {
        BinaryOperator::PGBitwiseShiftRight
    } else {
        BinaryOperator::PGBitwiseShiftLeft
    };
    bitwise_shift(&args[0], &args[2], &op)
}

fn bitwise_shift(left: &str, right: &str, op: &BinaryOperator) -> Result<String, ExecError> {
    let a = bitwise_u64(left)?;
    let b = bitwise_u64(right)?;
    let shifted = if b >= 64 {
        0
    } else if matches!(op, BinaryOperator::PGBitwiseShiftLeft) {
        a.wrapping_shl(b as u32)
    } else {
        a.wrapping_shr(b as u32)
    };
    Ok(shifted.to_string())
}

pub(crate) fn now_string(session: Option<&Session>) -> String {
    if let Some(raw) = session.and_then(|sess| sess.session_vars.get("timestamp")) {
        if let Ok(secs) = raw.parse::<u64>() {
            return format_timestamp(secs);
        }
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_timestamp(secs)
}

fn eval_unix_timestamp(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.is_empty() {
        let stamp = now_string(session);
        return unix_seconds(&stamp)
            .map(|secs| secs.to_string())
            .ok_or_else(|| ExecError::Message("UNIX_TIMESTAMP invalid datetime".into()));
    }
    if args.len() != 1 {
        return Err(ExecError::Message(
            "UNIX_TIMESTAMP requires zero or one argument".into(),
        ));
    }
    if is_nullish(&args[0]) {
        return Ok(String::new());
    }
    unix_seconds(&args[0])
        .map(|secs| secs.to_string())
        .ok_or_else(|| ExecError::Message("UNIX_TIMESTAMP invalid datetime".into()))
}

fn unix_seconds(stamp: &str) -> Option<u64> {
    let stamp = stamp.trim();
    if stamp.len() == 10 {
        parse_stamp_secs(&format!("{stamp} 00:00:00"))
    } else {
        parse_stamp_secs(stamp)
    }
}

fn eval_char(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    let mut out = String::new();
    for arg in args {
        if is_nullish(&arg) {
            return Ok(String::new());
        }
        let code: u32 = arg.parse().unwrap_or(0);
        if let Some(ch) = char::from_u32(code) {
            out.push(ch);
        }
    }
    Ok(out)
}

fn eval_strcmp(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let args = function_args(row, columns, func, session)?;
    if args.len() != 2 {
        return Err(ExecError::Message("STRCMP requires 2 arguments".into()));
    }
    if is_nullish(&args[0]) || is_nullish(&args[1]) {
        return Ok(String::new());
    }
    Ok(match args[0].cmp(&args[1]) {
        std::cmp::Ordering::Less => "-1",
        std::cmp::Ordering::Equal => "0",
        std::cmp::Ordering::Greater => "1",
    }
    .into())
}

fn eval_hex(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let value = single_arg(row, columns, func, session)?;
    if is_nullish(&value) {
        return Ok(String::new());
    }
    if let Ok(n) = value.parse::<i64>() {
        return Ok(format!("{n:X}"));
    }
    if let Ok(n) = value.parse::<u64>() {
        return Ok(format!("{n:X}"));
    }
    Ok(value
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect())
}

fn eval_unhex(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
) -> Result<String, ExecError> {
    let value = single_arg(row, columns, func, session)?;
    if is_nullish(&value) {
        return Ok(String::new());
    }
    let mut hex = sql_text(&value).to_string();
    if hex.len() % 2 == 1 {
        hex.insert(0, '0');
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    let bytes = hex.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let pair = std::str::from_utf8(&bytes[i..i + 2]).unwrap_or("");
        let Ok(byte) = u8::from_str_radix(pair, 16) else {
            return Ok(String::new());
        };
        out.push(byte);
        i += 2;
    }
    if out.is_empty() {
        return Ok(rusql_core::DISPLAY_EMPTY.to_string());
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

fn eval_charset_or_collation(
    row: &Row,
    columns: &[String],
    func: &Function,
    session: Option<&Session>,
    charset: bool,
) -> Result<String, ExecError> {
    let arg = first_function_expr(func)?;
    if let Some((cs, coll)) = column_charset(session, columns, arg) {
        return Ok(if charset { cs } else { coll });
    }
    let value = eval_expr(row, columns, arg, session)?;
    if is_nullish(&value) || value.parse::<f64>().is_ok() {
        return Ok("binary".into());
    }
    if charset {
        Ok("utf8mb4".into())
    } else {
        Ok(session
            .and_then(|s| s.session_vars.get("collation_connection").cloned())
            .unwrap_or_else(|| crate::session_var::COLLATION_CONNECTION.to_string()))
    }
}

fn first_function_expr(func: &Function) -> Result<&Expr, ExecError> {
    match &func.args {
        FunctionArguments::List(list) => match list.args.first() {
            Some(FunctionArg::Unnamed(FunctionArgExpr::Expr(expr))) => Ok(expr),
            _ => Err(ExecError::Message("function missing argument".into())),
        },
        _ => Err(ExecError::Message("function missing argument".into())),
    }
}

fn column_charset(
    session: Option<&Session>,
    columns: &[String],
    arg: &Expr,
) -> Option<(String, String)> {
    let name = match arg {
        Expr::Identifier(id) => id.value.as_str(),
        Expr::CompoundIdentifier(parts) => parts.last()?.value.as_str(),
        _ => return None,
    };
    if !columns.iter().any(|c| {
        c.eq_ignore_ascii_case(name)
            || c.rsplit('.')
                .next()
                .is_some_and(|b| b.eq_ignore_ascii_case(name))
    }) {
        return None;
    }
    let session = session?;
    let col = session.catalog.table_names().find_map(|table| {
        let in_db = table
            .split_once('.')
            .map(|(db, _)| db.eq_ignore_ascii_case(&session.database))
            .unwrap_or(true);
        if !in_db {
            return None;
        }
        session.catalog.get_table(table).and_then(|meta| {
            meta.columns
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(name))
        })
    })?;
    let kind = col.data_type.to_ascii_uppercase();
    if kind.starts_with("BINARY") || kind.starts_with("VARBINARY") || kind.contains("BLOB") {
        return Some(("binary".into(), "binary".into()));
    }
    if kind.contains("CHAR")
        || kind.contains("TEXT")
        || kind.starts_with("ENUM")
        || kind.starts_with("SET")
    {
        let coll = col
            .collation
            .map(|c| c.name().to_string())
            .unwrap_or_else(|| crate::session_var::COLLATION_CONNECTION.to_string());
        let coll = if kind.contains("BINARY") {
            "utf8mb4_bin".into()
        } else {
            coll
        };
        return Some(("utf8mb4".into(), coll));
    }
    Some(("binary".into(), "binary".into()))
}

fn curdate_string() -> String {
    now_string(None)
        .split_whitespace()
        .next()
        .unwrap_or("1970-01-01")
        .to_string()
}

pub(crate) fn format_timestamp(secs: u64) -> String {
    let days = secs / 86400;
    let time = secs % 86400;
    let (y, m, d) = civil_from_days(days as i64);
    format!(
        "{y:04}-{m:02}-{d:02} {h:02}:{min:02}:{s:02}",
        h = time / 3600,
        min = (time % 3600) / 60,
        s = time % 60
    )
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y, m, d)
}

/// Parse `YYYY-MM-DD HH:MM:SS` (UTC, zero-padded) to unix seconds.
pub(crate) fn parse_stamp_secs(stamp: &str) -> Option<u64> {
    let stamp = stamp.trim();
    if stamp.len() < 19 {
        return None;
    }
    let y: i64 = stamp.get(0..4)?.parse().ok()?;
    let mo: i64 = stamp.get(5..7)?.parse().ok()?;
    let d: i64 = stamp.get(8..10)?.parse().ok()?;
    let h: u64 = stamp.get(11..13)?.parse().ok()?;
    let mi: u64 = stamp.get(14..16)?.parse().ok()?;
    let s: u64 = stamp.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 59 {
        return None;
    }
    let days = days_from_civil(y, mo, d);
    if days < 0 {
        return None;
    }
    Some(days as u64 * 86400 + h * 3600 + mi * 60 + s)
}

/// Next due stamp after `last` for `EVERY n UNIT`. `MONTH`/`YEAR` are 30/365-day approximations.
fn schedule_interval_secs(value: &str, field: &str) -> Option<u64> {
    let n: u64 = value.parse().ok()?;
    match field.to_ascii_uppercase().as_str() {
        "SECOND" => Some(n),
        "MINUTE" => Some(n.saturating_mul(60)),
        "HOUR" => Some(n.saturating_mul(3600)),
        "DAY" => Some(n.saturating_mul(86400)),
        "WEEK" => Some(n.saturating_mul(7 * 86400)),
        "MONTH" => Some(n.saturating_mul(30 * 86400)),
        "YEAR" => Some(n.saturating_mul(365 * 86400)),
        _ => None,
    }
}

pub(crate) fn add_schedule_interval(last: &str, value: &str, field: &str) -> Option<String> {
    let secs = parse_stamp_secs(last)?;
    let add = schedule_interval_secs(value, field)?;
    Some(format_timestamp(secs.saturating_add(add)))
}

pub(crate) fn subtract_schedule_interval(last: &str, value: &str, field: &str) -> Option<String> {
    let secs = parse_stamp_secs(last)?;
    let sub = schedule_interval_secs(value, field)?;
    Some(format_timestamp(secs.saturating_sub(sub)))
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusql_core::Session;
    use rusql_sql::parse;
    use sqlparser::ast::{SelectItem, SetExpr, Statement};

    fn eval_sql(sql: &str, row: Row, cols: &[&str]) -> String {
        let stmt = parse(sql).unwrap().into_iter().next().unwrap();
        let Statement::Query(q) = stmt else {
            panic!("expected query");
        };
        let SetExpr::Select(select) = q.body.as_ref() else {
            panic!("expected select");
        };
        let SelectItem::UnnamedExpr(expr) = &select.projection[0] else {
            panic!("expected expr");
        };
        eval_expr(
            &row,
            &cols.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            expr,
            None,
        )
        .unwrap()
    }

    fn eval_sql_session(sql: &str, session: &Session) -> String {
        eval_sql_session_result(sql, session).unwrap()
    }

    fn eval_sql_session_result(sql: &str, session: &Session) -> Result<String, ExecError> {
        let stmt = parse(sql).unwrap().into_iter().next().unwrap();
        let Statement::Query(q) = stmt else {
            panic!("expected query");
        };
        let SetExpr::Select(select) = q.body.as_ref() else {
            panic!("expected select");
        };
        let SelectItem::UnnamedExpr(expr) = &select.projection[0] else {
            panic!("expected expr");
        };
        eval_expr(&vec![], &[], expr, Some(session))
    }

    #[test]
    fn arithmetic_add() {
        assert_eq!(
            eval_sql("SELECT id + 1 FROM t", vec!["5".into()], &["id"]),
            "6"
        );
    }

    #[test]
    fn concat_fn() {
        assert_eq!(
            eval_sql(
                "SELECT CONCAT(name, '!') FROM t",
                vec!["hi".into()],
                &["name"]
            ),
            "hi!"
        );
    }

    #[test]
    fn coalesce() {
        assert_eq!(
            eval_sql(
                "SELECT COALESCE(note, 'x') FROM t",
                vec!["".into()],
                &["note"]
            ),
            "x"
        );
    }

    #[test]
    fn session_info_functions_with_session() {
        let mut session = Session::new(1, "app");
        session.host = "localhost".into();
        session.database = "app_db".into();
        assert_eq!(eval_sql_session("SELECT DATABASE()", &session), "app_db");
        assert_eq!(eval_sql_session("SELECT SCHEMA()", &session), "app_db");
        assert_eq!(eval_sql_session("SELECT USER()", &session), "app@localhost");
        assert_eq!(
            eval_sql_session("SELECT SESSION_USER()", &session),
            "app@localhost"
        );
        assert_eq!(
            eval_sql_session("SELECT CURRENT_USER()", &session),
            "app@localhost"
        );
        session.client_host = "127.0.0.1".into();
        assert_eq!(eval_sql_session("SELECT USER()", &session), "app@127.0.0.1");
        assert_eq!(
            eval_sql_session("SELECT SESSION_USER()", &session),
            "app@127.0.0.1"
        );
        assert_eq!(
            eval_sql_session("SELECT CURRENT_USER()", &session),
            "app@localhost"
        );
        assert_eq!(
            eval_sql_session("SELECT VERSION()", &session),
            SERVER_VERSION
        );
        assert!(SERVER_VERSION.contains("8.0"));
        assert_eq!(eval_sql_session("SELECT LAST_INSERT_ID()", &session), "0");
        session.last_insert_id = 42;
        assert_eq!(eval_sql_session("SELECT LAST_INSERT_ID()", &session), "42");
        assert_eq!(eval_sql_session("SELECT LAST_INSERT_ID(5)", &session), "5");
        assert_eq!(
            eval_sql_session("SELECT LAST_INSERT_ID(5.9)", &session),
            "6"
        );
        assert_eq!(
            eval_sql_session("SELECT LAST_INSERT_ID(5.5)", &session),
            "6"
        );
        assert_eq!(
            eval_sql_session("SELECT LAST_INSERT_ID(5.4)", &session),
            "5"
        );
        assert_eq!(
            eval_sql_session("SELECT LAST_INSERT_ID('abc')", &session),
            "0"
        );
        assert_eq!(
            eval_sql_session("SELECT LAST_INSERT_ID('7x')", &session),
            "7"
        );
        assert_eq!(eval_sql_session("SELECT CONNECTION_ID()", &session), "1");
        assert_eq!(eval_sql_session("SELECT ROW_COUNT()", &session), "-1");
        session.row_count = 3;
        assert_eq!(eval_sql_session("SELECT ROW_COUNT()", &session), "3");
        assert_eq!(eval_sql_session("SELECT FOUND_ROWS()", &session), "0");
        session.found_rows = 9;
        assert_eq!(eval_sql_session("SELECT FOUND_ROWS()", &session), "9");
    }

    #[test]
    fn add_schedule_interval_units() {
        assert_eq!(
            add_schedule_interval("2026-09-19 12:00:00", "1", "HOUR").as_deref(),
            Some("2026-09-19 13:00:00")
        );
        assert_eq!(
            add_schedule_interval("2026-09-19 12:00:00", "1", "DAY").as_deref(),
            Some("2026-09-20 12:00:00")
        );
        assert_eq!(
            add_schedule_interval("2026-09-19 12:00:00", "1", "SECOND").as_deref(),
            Some("2026-09-19 12:00:01")
        );
    }

    #[test]
    fn case_searched_and_simple() {
        assert_eq!(
            eval_sql(
                "SELECT CASE WHEN id = 1 THEN 'one' WHEN id = 2 THEN 'two' ELSE 'other' END FROM t",
                vec!["1".into()],
                &["id"]
            ),
            "one"
        );
        assert_eq!(
            eval_sql(
                "SELECT CASE WHEN id = 1 THEN 'one' WHEN id = 2 THEN 'two' ELSE 'other' END FROM t",
                vec!["2".into()],
                &["id"]
            ),
            "two"
        );
        assert_eq!(
            eval_sql(
                "SELECT CASE WHEN id = 1 THEN 'one' WHEN id = 2 THEN 'two' ELSE 'other' END FROM t",
                vec!["9".into()],
                &["id"]
            ),
            "other"
        );
        assert_eq!(
            eval_sql(
                "SELECT CASE name WHEN 'a' THEN 1 WHEN 'b' THEN 2 ELSE 0 END FROM t",
                vec!["b".into()],
                &["name"]
            ),
            "2"
        );
    }

    #[test]
    fn if_builtin() {
        assert_eq!(
            eval_sql(
                "SELECT IF(id > 0, 'yes', 'no') FROM t",
                vec!["3".into()],
                &["id"]
            ),
            "yes"
        );
        assert_eq!(
            eval_sql(
                "SELECT IF(id > 0, 'yes', 'no') FROM t",
                vec!["0".into()],
                &["id"]
            ),
            "no"
        );
        assert_eq!(
            eval_sql("SELECT IF(0, 'a', 'b') FROM t", vec!["1".into()], &["id"]),
            "b"
        );
    }

    #[test]
    fn greatest_least() {
        assert_eq!(
            eval_sql("SELECT GREATEST(1, 3, 2) FROM t", vec![], &[]),
            "3"
        );
        assert_eq!(eval_sql("SELECT LEAST(1, 3, 2) FROM t", vec![], &[]), "1");
        assert!(is_nullish(&eval_sql(
            "SELECT GREATEST(1, NULL) FROM t",
            vec![],
            &[]
        )));
        assert!(is_nullish(&eval_sql(
            "SELECT LEAST(2, NULL, 1) FROM t",
            vec![],
            &[]
        )));
        match eval_sql_result("SELECT GREATEST(1) FROM t") {
            Err(ExecError::Mysql { code, .. }) => assert_eq!(code, 1582),
            other => panic!("expected errno 1582, got {other:?}"),
        }
        match eval_sql_result("SELECT LEAST(1) FROM t") {
            Err(ExecError::Mysql { code, .. }) => assert_eq!(code, 1582),
            other => panic!("expected errno 1582, got {other:?}"),
        }
        // Mixed string/numeric literals: MySQL compares as strings (pinned in mysql-diff).
        assert_eq!(
            eval_sql("SELECT GREATEST('10', 2) FROM t", vec![], &[]),
            "2"
        );
        assert_eq!(eval_sql("SELECT LEAST('2', 10) FROM t", vec![], &[]), "10");
        assert_eq!(
            eval_sql("SELECT GREATEST(1, NULL) IS NULL FROM t", vec![], &[]),
            "1"
        );
    }

    fn eval_sql_err(sql: &str) -> String {
        eval_sql_result(sql).unwrap_err().to_string()
    }

    fn eval_sql_result(sql: &str) -> Result<String, ExecError> {
        let stmt = parse(sql).unwrap().into_iter().next().unwrap();
        let Statement::Query(q) = stmt else {
            panic!("expected query");
        };
        let SetExpr::Select(select) = q.body.as_ref() else {
            panic!("expected select");
        };
        let SelectItem::UnnamedExpr(expr) = &select.projection[0] else {
            panic!("expected expr");
        };
        eval_expr(&vec![], &[], expr, None)
    }

    #[test]
    fn trim_spaces_and_leading() {
        assert_eq!(eval_sql("SELECT TRIM('  a  ') FROM t", vec![], &[]), "a");
        assert_eq!(
            eval_sql("SELECT TRIM(LEADING 'x' FROM 'xxa') FROM t", vec![], &[]),
            "a"
        );
        assert_eq!(eval_sql("SELECT LTRIM('  a') FROM t", vec![], &[]), "a");
        assert_eq!(eval_sql("SELECT RTRIM('a  ') FROM t", vec![], &[]), "a");
    }

    #[test]
    fn replace_fn() {
        assert_eq!(
            eval_sql("SELECT REPLACE('abc', 'b', 'x') FROM t", vec![], &[]),
            "axc"
        );
        assert_eq!(
            eval_sql("SELECT REPLACE('abc', '', 'x') FROM t", vec![], &[]),
            "abc"
        );
    }

    #[test]
    fn substring_index() {
        assert_eq!(
            eval_sql(
                "SELECT SUBSTRING_INDEX('a.b.c', '.', 2) FROM t",
                vec![],
                &[]
            ),
            "a.b"
        );
        assert_eq!(
            eval_sql(
                "SELECT SUBSTRING_INDEX('a.b.c', '.', -2) FROM t",
                vec![],
                &[]
            ),
            "b.c"
        );
    }

    #[test]
    fn substring_abc_1_2() {
        assert_eq!(
            eval_sql("SELECT SUBSTRING('abc', 1, 2) FROM t", vec![], &[]),
            "ab"
        );
        assert_eq!(
            eval_sql("SELECT SUBSTR('abc', 1, 2) FROM t", vec![], &[]),
            "ab"
        );
        assert_eq!(
            eval_sql("SELECT SUBSTRING('abc', 2) FROM t", vec![], &[]),
            "bc"
        );
        assert_eq!(
            eval_sql("SELECT SUBSTRING('abc', -2, 1) FROM t", vec![], &[]),
            "b"
        );
    }

    #[test]
    fn round_1_4_and_1_5() {
        assert_eq!(eval_sql("SELECT ROUND(1.4) FROM t", vec![], &[]), "1");
        assert_eq!(eval_sql("SELECT ROUND(1.5) FROM t", vec![], &[]), "2");
        assert_eq!(eval_sql("SELECT ROUND(-1.5) FROM t", vec![], &[]), "-2");
        assert_eq!(eval_sql("SELECT ROUND(1.25, 1) FROM t", vec![], &[]), "1.3");
    }

    #[test]
    fn date_add_day() {
        assert_eq!(
            eval_sql(
                "SELECT DATE_ADD('2026-01-01', INTERVAL 1 DAY) FROM t",
                vec![],
                &[]
            ),
            "2026-01-02"
        );
        assert_eq!(
            eval_sql(
                "SELECT DATE_ADD('2026-01-01 00:00:00', INTERVAL 1 HOUR) FROM t",
                vec![],
                &[]
            ),
            "2026-01-01 01:00:00"
        );
    }

    #[test]
    fn date_sub_day() {
        assert_eq!(
            eval_sql(
                "SELECT DATE_SUB('2026-01-02', INTERVAL 1 DAY) FROM t",
                vec![],
                &[]
            ),
            "2026-01-01"
        );
        assert_eq!(
            eval_sql(
                "SELECT SUBDATE('2026-01-02', INTERVAL 1 DAY) FROM t",
                vec![],
                &[]
            ),
            "2026-01-01"
        );
    }

    #[test]
    fn datediff_returns_one() {
        assert_eq!(
            eval_sql(
                "SELECT DATEDIFF('2026-01-02', '2026-01-01') FROM t",
                vec![],
                &[]
            ),
            "1"
        );
        assert_eq!(
            eval_sql(
                "SELECT DATEDIFF('2026-01-01', '2026-01-02') FROM t",
                vec![],
                &[]
            ),
            "-1"
        );
    }

    #[test]
    fn date_format_ymd() {
        assert_eq!(
            eval_sql(
                "SELECT DATE_FORMAT('2026-01-02', '%Y-%m-%d') FROM t",
                vec![],
                &[]
            ),
            "2026-01-02"
        );
        assert_eq!(
            eval_sql(
                "SELECT DATE_FORMAT('2026-01-02 03:04:05', '%Y-%m-%d %H:%i:%s') FROM t",
                vec![],
                &[]
            ),
            "2026-01-02 03:04:05"
        );
    }

    #[test]
    fn date_format_unsupported_specifier_errors() {
        match eval_sql_result("SELECT DATE_FORMAT('2026-01-02', '%M') FROM t") {
            Err(ExecError::Message(msg)) => {
                assert!(msg.contains("unsupported DATE_FORMAT specifier"));
            }
            other => panic!("expected unsupported specifier error, got {other:?}"),
        }
    }

    #[test]
    fn json_extract_dollar_a_is_unquoted_1() {
        // MySQL 8.0 CLI prints unquoted `1` for this JSON number (not `"1"`).
        assert_eq!(
            eval_sql(
                "SELECT JSON_EXTRACT('{\"a\":1}', '$.a') FROM t",
                vec![],
                &[]
            ),
            "1"
        );
        assert_eq!(
            eval_sql(
                "SELECT JSON_EXTRACT('{\"a\":{\"b\":2}}', '$.a.b') FROM t",
                vec![],
                &[]
            ),
            "2"
        );
        assert_eq!(
            eval_sql(
                "SELECT JSON_EXTRACT(j, '$.a') FROM t",
                vec!["{\"a\":1}".into()],
                &["j"]
            ),
            "1"
        );
    }

    #[test]
    fn json_extract_missing_path_is_null() {
        assert_eq!(
            eval_sql(
                "SELECT JSON_EXTRACT('{\"a\":1}', '$.nope') FROM t",
                vec![],
                &[]
            ),
            ""
        );
    }

    #[test]
    fn json_extract_invalid_json_is_errno_3141() {
        match eval_sql_result("SELECT JSON_EXTRACT('not json', '$.a')") {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 3141);
                assert!(
                    message.to_ascii_lowercase().contains("json"),
                    "expected i18n invalid JSON text, got {message}"
                );
            }
            other => panic!("expected errno 3141, got {other:?}"),
        }
    }

    #[test]
    fn json_unquote_extract_string_is_unquoted_x() {
        assert_eq!(
            eval_sql(
                "SELECT JSON_UNQUOTE(JSON_EXTRACT('{\"a\":\"x\"}', '$.a')) FROM t",
                vec![],
                &[]
            ),
            "x"
        );
        // M115: JSON_EXTRACT of a JSON string stays quoted.
        assert_eq!(
            eval_sql(
                "SELECT JSON_EXTRACT('{\"a\":\"x\"}', '$.a') FROM t",
                vec![],
                &[]
            ),
            "\"x\""
        );
        assert_eq!(
            eval_sql("SELECT JSON_UNQUOTE('hello') FROM t", vec![], &[]),
            "hello"
        );
    }

    #[test]
    fn json_unquote_arrow_operators_match_extract() {
        assert_eq!(
            eval_sql(
                "SELECT j->'$.a' FROM t",
                vec!["{\"a\":\"x\"}".into()],
                &["j"]
            ),
            "\"x\""
        );
        assert_eq!(
            eval_sql(
                "SELECT j->>'$.a' FROM t",
                vec!["{\"a\":\"x\"}".into()],
                &["j"]
            ),
            "x"
        );
        assert_eq!(
            eval_sql("SELECT j->'$.a' FROM t", vec!["{\"a\":1}".into()], &["j"]),
            "1"
        );
        assert_eq!(
            eval_sql(
                "SELECT j->>'$.nope' FROM t",
                vec!["{\"a\":\"x\"}".into()],
                &["j"]
            ),
            ""
        );
    }

    #[test]
    fn json_unquote_missing_path_is_null() {
        assert_eq!(
            eval_sql(
                "SELECT JSON_UNQUOTE(JSON_EXTRACT('{\"a\":1}', '$.nope')) FROM t",
                vec![],
                &[]
            ),
            ""
        );
    }

    #[test]
    fn json_unquote_arrow_invalid_json_is_errno_3141() {
        match eval_sql_result("SELECT JSON_UNQUOTE('\"\\\\q\"')") {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 3141);
                assert!(
                    message.to_ascii_lowercase().contains("json_unquote"),
                    "expected i18n json_unquote invalid JSON text, got {message}"
                );
            }
            other => panic!("expected errno 3141, got {other:?}"),
        }
        match eval_sql_result("SELECT 'not json'->'$.a'") {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 3141);
                assert!(
                    message.to_ascii_lowercase().contains("json"),
                    "expected i18n invalid JSON text, got {message}"
                );
            }
            other => panic!("expected errno 3141 from ->, got {other:?}"),
        }
    }

    #[test]
    fn json_object_literal_matches_mysql() {
        assert_eq!(
            eval_sql("SELECT JSON_OBJECT('a', 1, 'b', 'x') FROM t", vec![], &[]),
            r#"{"a": 1, "b": "x"}"#
        );
        assert_eq!(
            eval_sql("SELECT JSON_OBJECT('b', 2, 'a', 1) FROM t", vec![], &[]),
            r#"{"a": 1, "b": 2}"#
        );
        assert_eq!(eval_sql("SELECT JSON_OBJECT() FROM t", vec![], &[]), "{}");
        assert_eq!(
            eval_sql("SELECT JSON_OBJECT('a', NULL) FROM t", vec![], &[]),
            r#"{"a": null}"#
        );
    }

    #[test]
    fn json_object_odd_args_errno_1582() {
        match eval_sql_result("SELECT JSON_OBJECT('a')") {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1582);
                assert!(
                    message.to_ascii_lowercase().contains("json_object"),
                    "expected i18n JSON_OBJECT arity, got {message}"
                );
            }
            other => panic!("expected errno 1582, got {other:?}"),
        }
    }

    #[test]
    fn json_object_null_key_errno_3158() {
        match eval_sql_result("SELECT JSON_OBJECT(NULL, 1)") {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 3158);
                assert!(
                    message.to_ascii_lowercase().contains("null"),
                    "expected i18n NULL member name, got {message}"
                );
            }
            other => panic!("expected errno 3158, got {other:?}"),
        }
    }

    #[test]
    fn json_array_literal_matches_mysql() {
        assert_eq!(
            eval_sql("SELECT JSON_ARRAY(1, 'x') FROM t", vec![], &[]),
            r#"[1, "x"]"#
        );
        assert_eq!(eval_sql("SELECT JSON_ARRAY() FROM t", vec![], &[]), "[]");
        assert_eq!(
            eval_sql("SELECT JSON_ARRAY(NULL, 1) FROM t", vec![], &[]),
            "[null, 1]"
        );
        assert_eq!(
            eval_sql(
                "SELECT JSON_OBJECT('a', JSON_ARRAY(1, 2)) FROM t",
                vec![],
                &[]
            ),
            r#"{"a": [1, 2]}"#
        );
    }

    #[test]
    fn json_set_adds_and_replaces() {
        assert_eq!(
            eval_sql("SELECT JSON_SET('{\"a\":1}', '$.b', 2) FROM t", vec![], &[]),
            r#"{"a": 1, "b": 2}"#
        );
        assert_eq!(
            eval_sql("SELECT JSON_SET('{\"a\":1}', '$.a', 2) FROM t", vec![], &[]),
            r#"{"a": 2}"#
        );
        assert_eq!(
            eval_sql("SELECT JSON_SET('{}', '$.a', 1) FROM t", vec![], &[]),
            r#"{"a": 1}"#
        );
        assert_eq!(
            eval_sql("SELECT JSON_SET('{}', '$.a.b', 1) FROM t", vec![], &[]),
            "{}"
        );
        assert_eq!(
            eval_sql(
                "SELECT JSON_SET('{\"a\":{}}', '$.a.b', 1) FROM t",
                vec![],
                &[]
            ),
            r#"{"a": {"b": 1}}"#
        );
        assert_eq!(
            eval_sql(
                "SELECT JSON_SET('{\"a\":1}', '$.a.b', 2) FROM t",
                vec![],
                &[]
            ),
            r#"{"a": 1}"#
        );
        assert_eq!(
            eval_sql("SELECT JSON_SET(NULL, '$.a', 1) FROM t", vec![], &[]),
            ""
        );
    }

    #[test]
    fn json_set_invalid_json_errno_3141() {
        match eval_sql_result("SELECT JSON_SET('not json', '$.a', 1)") {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 3141);
                assert!(
                    message.to_ascii_lowercase().contains("json_set"),
                    "expected i18n json_set invalid JSON text, got {message}"
                );
            }
            other => panic!("expected errno 3141, got {other:?}"),
        }
    }

    #[test]
    fn json_set_odd_remaining_args_errno_1582() {
        match eval_sql_result("SELECT JSON_SET('{\"a\":1}', '$.b')") {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1582);
                assert!(
                    message.to_ascii_lowercase().contains("json_set"),
                    "expected i18n JSON_SET arity, got {message}"
                );
            }
            other => panic!("expected errno 1582, got {other:?}"),
        }
    }

    fn is_uuid_hex_form(s: &str) -> bool {
        let b = s.as_bytes();
        if b.len() != 36 {
            return false;
        }
        const HYPHENS: [usize; 4] = [8, 13, 18, 23];
        for (i, c) in b.iter().enumerate() {
            if HYPHENS.contains(&i) {
                if *c != b'-' {
                    return false;
                }
            } else if !c.is_ascii_hexdigit() {
                return false;
            }
        }
        true
    }

    #[test]
    fn uuid_is_hex_form_and_unique() {
        let a = eval_sql("SELECT UUID() FROM t", vec![], &[]);
        let b = eval_sql("SELECT UUID() FROM t", vec![], &[]);
        assert!(
            is_uuid_hex_form(&a),
            "expected 8-4-4-4-12 hex UUID, got {a}"
        );
        assert!(
            is_uuid_hex_form(&b),
            "expected 8-4-4-4-12 hex UUID, got {b}"
        );
        assert_ne!(a, b, "two UUID() calls on the same session must differ");
        assert_eq!(a.len(), 36);
        assert_eq!(a.chars().filter(|c| *c == '-').count(), 4);
    }

    #[test]
    fn last_insert_id_expr_rejects_extra_args() {
        let err = eval_sql_err("SELECT LAST_INSERT_ID(1, 2)");
        let lower = err.to_ascii_lowercase();
        assert!(
            lower.contains("parameter") || err.contains("参数"),
            "expected i18n arity error, got {err}"
        );
        assert!(
            lower.contains("last_insert_id"),
            "expected function name in arity error, got {err}"
        );
    }

    #[test]
    fn get_lock_acquire_release_and_null() {
        let session = Session::new(1, "root");
        assert_eq!(
            eval_sql_session("SELECT GET_LOCK('gap_lock', 0)", &session),
            "1"
        );
        assert_eq!(
            eval_sql_session("SELECT GET_LOCK('gap_lock', 0)", &session),
            "1"
        );
        assert_eq!(
            eval_sql_session("SELECT RELEASE_LOCK('gap_lock')", &session),
            "1"
        );
        assert_eq!(
            eval_sql_session("SELECT RELEASE_LOCK('gap_lock')", &session),
            ""
        );
        assert_eq!(
            eval_sql_session("SELECT GET_LOCK('gap_lock', NULL)", &session),
            ""
        );
    }

    #[test]
    fn get_lock_null_or_empty_name_is_errno_3057() {
        let session = Session::new(1, "root");
        for sql in [
            "SELECT GET_LOCK(NULL, 0)",
            "SELECT GET_LOCK('', 0)",
            "SELECT RELEASE_LOCK(NULL)",
            "SELECT RELEASE_LOCK('')",
        ] {
            match eval_sql_session_result(sql, &session) {
                Err(ExecError::Mysql { code, message }) => {
                    assert_eq!(code, 3057, "{sql}");
                    assert!(
                        message.to_ascii_lowercase().contains("lock") || message.contains("锁"),
                        "expected i18n invalid lock name, got {message}"
                    );
                }
                other => panic!("expected errno 3057 for {sql}, got {other:?}"),
            }
        }
    }

    #[test]
    fn get_lock_rejects_extra_args() {
        let err = eval_sql_err("SELECT GET_LOCK('a')");
        let lower = err.to_ascii_lowercase();
        assert!(
            lower.contains("parameter") || err.contains("参数"),
            "expected i18n arity error, got {err}"
        );
        let err = eval_sql_err("SELECT RELEASE_LOCK('a', 1)");
        let lower = err.to_ascii_lowercase();
        assert!(
            lower.contains("parameter") || err.contains("参数"),
            "expected i18n arity error, got {err}"
        );
    }

    #[test]
    fn get_lock_name_too_long_is_errno_1470() {
        let session = Session::new(1, "root");
        let name = "x".repeat(65);
        let sql = format!("SELECT GET_LOCK('{name}', 0)");
        match eval_sql_session_result(&sql, &session) {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1470);
                assert!(
                    message.to_ascii_lowercase().contains("lock") || message.contains("锁"),
                    "expected i18n lock name error, got {message}"
                );
            }
            other => panic!("expected errno 1470, got {other:?}"),
        }
    }

    #[test]
    fn uuid_rejects_extra_args() {
        let err = eval_sql_err("SELECT UUID(1)");
        let lower = err.to_ascii_lowercase();
        assert!(
            lower.contains("parameter") || err.contains("参数"),
            "expected i18n arity error, got {err}"
        );
        assert!(
            lower.contains("uuid"),
            "expected function name in arity error, got {err}"
        );
    }

    #[test]
    fn convert_charset_using_utf8mb4_returns_abc() {
        assert_eq!(
            eval_sql("SELECT CONVERT('abc' USING utf8mb4) FROM t", vec![], &[]),
            "abc"
        );
        assert_eq!(
            eval_sql(
                "SELECT CONVERT('abc', CHAR CHARACTER SET utf8mb4) FROM t",
                vec![],
                &[]
            ),
            "abc"
        );
        assert_eq!(
            eval_sql("SELECT CAST('9' AS CHAR) FROM t", vec![], &[]),
            "9"
        );
        assert_eq!(
            eval_sql("SELECT CAST(9 AS DECIMAL(10,2)) FROM t", vec![], &[]),
            "9"
        );
    }

    #[test]
    fn convert_charset_unknown_is_errno_1115() {
        match eval_sql_result("SELECT CONVERT('abc' USING latin1) FROM t") {
            Err(ExecError::Mysql { code, message }) => {
                assert_eq!(code, 1115);
                assert!(message.contains("latin1"));
            }
            other => panic!("expected errno 1115, got {other:?}"),
        }
    }

    #[test]
    fn st_astext_point_round_trip() {
        assert_eq!(
            eval_sql(
                "SELECT ST_AsText(ST_GeomFromText('POINT(1 2)')) FROM t",
                vec![],
                &[]
            ),
            "POINT(1 2)"
        );
        assert_eq!(
            eval_sql(
                "SELECT ST_AsText(ST_GeomFromText('LINESTRING(0 0, 1 1)')) FROM t",
                vec![],
                &[]
            ),
            "LINESTRING(0 0,1 1)"
        );
        assert_eq!(
            eval_sql(
                "SELECT ST_SRID(ST_GeomFromText('POINT(1 2)', 4326)) FROM t",
                vec![],
                &[]
            ),
            "4326"
        );
        assert_eq!(
            eval_sql(
                "SELECT ST_AsText(ST_SRID(ST_GeomFromText('POINT(1 2)'), 4326)) FROM t",
                vec![],
                &[]
            ),
            "POINT(2 1)"
        );
        assert_eq!(
            eval_sql(
                "SELECT ST_X(ST_GeomFromText('POINT(1 2)')) FROM t",
                vec![],
                &[]
            ),
            "1"
        );
        assert_eq!(eval_sql("SELECT ST_AsText(NULL) FROM t", vec![], &[]), "");
        match eval_sql_result("SELECT ST_GeomFromText('POINT(1)') FROM t").unwrap_err() {
            ExecError::Mysql { code, .. } => assert_eq!(code, 3037),
            other => panic!("expected errno 3037, got {other:?}"),
        }
        match eval_sql_result("SELECT ST_GeomFromText('POINT(1 1)', 999999) FROM t").unwrap_err() {
            ExecError::Mysql { code, .. } => assert_eq!(code, 3548),
            other => panic!("expected errno 3548, got {other:?}"),
        }
        match eval_sql_result("SELECT ST_GeomFromText('POINT(200 1)', 4326) FROM t").unwrap_err() {
            ExecError::Mysql { code, .. } => assert_eq!(code, 3617),
            other => panic!("expected errno 3617, got {other:?}"),
        }
        match eval_sql_result("SELECT ST_PointFromText('LINESTRING(0 0,1 1)') FROM t").unwrap_err()
        {
            ExecError::Mysql { code, .. } => assert_eq!(code, 3516),
            other => panic!("expected errno 3516, got {other:?}"),
        }
        match eval_sql_result("SELECT ST_GeomFromText() FROM t").unwrap_err() {
            ExecError::Mysql { code, .. } => assert_eq!(code, 1582),
            other => panic!("expected errno 1582, got {other:?}"),
        }
        match eval_sql_result("SELECT ST_GeomFromText('POINT(1 2)', -1) FROM t").unwrap_err() {
            ExecError::Mysql { code, .. } => assert_eq!(code, 1690),
            other => panic!("expected errno 1690, got {other:?}"),
        }

        let mut session = rusql_core::Session::new(1, "root");
        let mut engine = rusql_storage::HeapEngine::new();
        for sql in [
            "CREATE TABLE gis_t (id INT PRIMARY KEY, p POINT, g GEOMETRY, geo POINT SRID 4326)",
            "INSERT INTO gis_t VALUES (1, ST_GeomFromText('POINT(1 2)'), ST_GeomFromText('LINESTRING(0 0,1 1)'), ST_GeomFromText('POINT(1 2)', 4326))",
        ] {
            let plans = rusql_planner::plan(&session, rusql_sql::parse(sql).unwrap());
            crate::execute(&mut engine, &mut session, &plans, None).unwrap();
        }
        let plans = rusql_planner::plan(
            &session,
            rusql_sql::parse(
                "SELECT ST_AsText(p), ST_AsText(g), ST_SRID(geo), ST_AsText(geo) FROM gis_t",
            )
            .unwrap(),
        );
        match &crate::execute(&mut engine, &mut session, &plans, None).unwrap()[0] {
            crate::QueryResult::Rows { rows, .. } => {
                assert_eq!(
                    rows,
                    &vec![vec![
                        "POINT(1 2)".to_string(),
                        "LINESTRING(0 0,1 1)".to_string(),
                        "4326".to_string(),
                        "POINT(1 2)".to_string(),
                    ]]
                );
            }
            other => panic!("expected stored geometry rows, got {other:?}"),
        }
        let bad = rusql_planner::plan(
            &session,
            rusql_sql::parse(
                "INSERT INTO gis_t (id, p) VALUES (2, ST_GeomFromText('LINESTRING(0 0,1 1)'))",
            )
            .unwrap(),
        );
        match crate::execute(&mut engine, &mut session, &bad, None).unwrap_err() {
            ExecError::Mysql { code, .. } => assert_eq!(code, 1416),
            other => panic!("expected errno 1416, got {other:?}"),
        }
        let mismatch = rusql_planner::plan(
            &session,
            rusql_sql::parse(
                "INSERT INTO gis_t (id, geo) VALUES (3, ST_GeomFromText('POINT(1 2)'))",
            )
            .unwrap(),
        );
        match crate::execute(&mut engine, &mut session, &mismatch, None).unwrap_err() {
            ExecError::Mysql { code, .. } => assert_eq!(code, 3643),
            other => panic!("expected errno 3643, got {other:?}"),
        }
        let unknown = rusql_planner::plan(
            &session,
            rusql_sql::parse("CREATE TABLE bad_srid (p POINT SRID 999999)").unwrap(),
        );
        match crate::execute(&mut engine, &mut session, &unknown, None).unwrap_err() {
            ExecError::Mysql { code, .. } => assert_eq!(code, 3548),
            other => panic!("expected errno 3548, got {other:?}"),
        }
    }

    #[test]
    fn unknown_function_still_unsupported() {
        let err = eval_sql_err("SELECT NO_SUCH_FUNC('x')");
        assert!(
            err.contains("FUNCTION")
                && err.contains("NO_SUCH_FUNC")
                && err.contains("does not exist"),
            "expected missing function, got {err}"
        );
        assert_eq!(
            eval_sql("SELECT CONCAT('a', 'b') FROM t", vec![], &[]),
            "ab"
        );
        assert_eq!(
            eval_sql("SELECT SUBSTRING('abc', 1, 2) FROM t", vec![], &[]),
            "ab"
        );
        assert_eq!(eval_sql("SELECT ROUND(1.5) FROM t", vec![], &[]), "2");
        assert_eq!(
            eval_sql(
                "SELECT DATE_ADD('2026-01-01', INTERVAL 1 DAY) FROM t",
                vec![],
                &[]
            ),
            "2026-01-02"
        );
    }
}
