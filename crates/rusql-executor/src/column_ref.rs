//! Column lookup for joined rows.
//!
//! Join results store `alias.column`. A bare name matches only when one column
//! has that name. A qualified name matches that alias.

use crate::ExecError;

pub(crate) fn bare_column(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

pub(crate) fn qualify_column(alias: &str, column: &str) -> String {
    if column.contains('.') {
        column.to_string()
    } else {
        format!("{alias}.{column}")
    }
}

pub(crate) fn qualify_columns(alias: &str, columns: &[String]) -> Vec<String> {
    columns
        .iter()
        .map(|column| qualify_column(alias, column))
        .collect()
}

fn split_name(name: &str) -> (Option<&str>, &str) {
    match name.rsplit_once('.') {
        Some((qual, bare)) if !qual.is_empty() && !bare.is_empty() => (Some(qual), bare),
        _ => (None, name),
    }
}

fn qualifier_matches(stored: &str, wanted: &str) -> bool {
    stored.eq_ignore_ascii_case(wanted)
        || stored
            .rsplit('.')
            .next()
            .is_some_and(|bare| bare.eq_ignore_ascii_case(wanted))
}

/// Resolve `name` against `columns`.
///
/// `name` may be `column` or `alias.column`. Join columns are stored as
/// `alias.column`. Single-table columns stay bare, and a qualified reference
/// still matches the bare column.
pub(crate) fn resolve_column_index(columns: &[String], name: &str) -> Result<usize, ExecError> {
    if let Some(index) = columns
        .iter()
        .position(|column| column.eq_ignore_ascii_case(name))
    {
        return Ok(index);
    }
    let (wanted_qual, wanted_bare) = split_name(name);
    let stored_are_bare = columns.iter().all(|column| !column.contains('.'));
    let mut hits = Vec::new();
    for (index, column) in columns.iter().enumerate() {
        let (stored_qual, stored_bare) = split_name(column);
        if !stored_bare.eq_ignore_ascii_case(wanted_bare) {
            continue;
        }
        match (wanted_qual, stored_qual) {
            (Some(wanted), Some(stored)) if qualifier_matches(stored, wanted) => hits.push(index),
            (Some(_), None) if stored_are_bare => hits.push(index),
            (None, _) => hits.push(index),
            _ => {}
        }
    }
    match hits.as_slice() {
        [index] => Ok(*index),
        [] if wanted_qual.is_some() => {
            // A qualifier that is not stored still matches when the bare name is unique.
            let bare_hits: Vec<usize> = columns
                .iter()
                .enumerate()
                .filter(|(_, column)| bare_column(column).eq_ignore_ascii_case(wanted_bare))
                .map(|(index, _)| index)
                .collect();
            match bare_hits.as_slice() {
                [index] => Ok(*index),
                [] => Err(ExecError::Message(format!(
                    "unknown column '{wanted_bare}'"
                ))),
                _ => Err(ExecError::Mysql {
                    code: 1052,
                    message: rusql_i18n::messages::sql_ambiguous_column(wanted_bare),
                }),
            }
        }
        [] => Err(ExecError::Message(format!(
            "unknown column '{wanted_bare}'"
        ))),
        _ => Err(ExecError::Mysql {
            code: 1052,
            message: rusql_i18n::messages::sql_ambiguous_column(wanted_bare),
        }),
    }
}

pub(crate) fn column_ref_name(expr: &sqlparser::ast::Expr) -> Option<String> {
    match expr {
        sqlparser::ast::Expr::Identifier(id) => Some(id.value.clone()),
        sqlparser::ast::Expr::CompoundIdentifier(parts) if parts.len() >= 2 => {
            let bare = parts.last()?.value.as_str();
            let qual = parts[parts.len() - 2].value.as_str();
            Some(format!("{qual}.{bare}"))
        }
        sqlparser::ast::Expr::Nested(inner) => column_ref_name(inner),
        _ => None,
    }
}
