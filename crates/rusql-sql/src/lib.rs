//! SQL parsing for rusql using sqlparser MySQL dialect.

mod alter_index;
mod bind;
mod clone;
mod create_database;
mod delimiter;
mod explain_format;
mod flush;
mod fulltext;
mod functional_index;
mod generated_expr;
mod grants;
mod group_replication;
mod insert_set;
mod invisible;
mod lock_in_share_mode;
mod named_window;
mod partition_range;
mod plugin;
mod prepare;
mod rename_table_multi;
mod replica_control;
mod set_charset;
mod set_global;
mod set_transaction;
mod show_binary_logs;
mod show_binlog_events;
mod show_character_set;
mod show_create_database;
mod show_create_event;
mod show_create_function;
mod show_create_procedure;
mod show_create_trigger;
mod show_create_user;
mod show_engine_status;
mod show_engines;
mod show_events;
mod show_function_status;
mod show_grants;
mod show_index;
mod show_master_status;
mod show_procedure_status;
mod show_processlist;
mod show_table_status;
mod show_triggers;
mod show_warnings;
mod spatial_srid;
mod sql_calc_found_rows;
mod stored_programs;
mod udf;
mod user_var_assign;
mod xa;

use explain_format::rewrite_explain_format;
use grants::rewrite_grant_objects;
pub use grants::{
    parse_role_statement, role_statement_from_ast, role_statement_writes, RoleName, RoleParse,
    RoleStatement, SetRole,
};
use insert_set::rewrite_insert_set;
use invisible::rewrite_invisible_ddl;
use lock_in_share_mode::rewrite_lock_in_share_mode;
use prepare::rewrite_text_prepare;
use set_charset::rewrite_set_charset;
use set_global::rewrite_set_global;
use set_transaction::rewrite_set_transaction;
use show_binary_logs::rewrite_show_binary_logs;
use show_binlog_events::rewrite_show_binlog_events;
use show_character_set::rewrite_show_character_set;
use show_create_database::rewrite_show_create_database;
use show_create_event::rewrite_show_create_event;
use show_create_function::rewrite_show_create_function;
use show_create_procedure::rewrite_show_create_procedure;
use show_create_trigger::rewrite_show_create_trigger;
use show_create_user::{rewrite_show_create_user, rewrite_show_create_user_current};
use show_engine_status::rewrite_show_engine_status;
use show_engines::rewrite_show_engines;
use show_events::rewrite_show_events;
use show_function_status::rewrite_show_function_status;
use show_grants::{
    rewrite_mysql_account_literals, rewrite_show_grants, rewrite_show_grants_current,
};
use show_index::rewrite_show_index;
use show_master_status::rewrite_show_master_status;
use show_procedure_status::rewrite_show_procedure_status;
use show_processlist::rewrite_show_processlist;
use show_table_status::rewrite_show_table_status;
use show_triggers::rewrite_show_triggers;
use show_warnings::rewrite_show_warnings;
use sql_calc_found_rows::rewrite_sql_calc_found_rows;
use sqlparser::ast::{Ident, ObjectName, OneOrManyWithParens, SelectItem, SetExpr, Statement};
use sqlparser::dialect::MySqlDialect;
use sqlparser::parser::Parser;
use user_var_assign::rewrite_user_var_assign;

pub use bind::{bind_placeholders, count_placeholders};
pub use clone::{try_parse_clone, CloneStatement};
pub use create_database::{
    decode_create_database_location, encode_create_database_location,
    parse_create_database_options, rewrite_create_database_charset, CreateDatabaseOptions,
    CREATE_DATABASE_META_PREFIX,
};
pub use delimiter::{
    default_client_delimiter, expand_com_query_batch, parse_delimiter_command,
    uses_delimiter_protocol,
};
pub use flush::{try_parse_flush, FlushStatement};
pub use group_replication::{try_parse_group_replication, GroupReplicationStatement};
pub use invisible::{take_create_index_invisible, INVISIBLE_COMMENT_MARKER};
pub use partition_range::{take_pending_range_partition, PendingRangePartition};
pub use plugin::try_reject_plugin;
pub use rename_table_multi::take_pending_rename_table_pairs;
pub use replica_control::{
    try_parse_replica_control, ChangeMasterOptions, ReplicaControlStatement,
};
pub use stored_programs::{
    function_meta_from_stmt, is_declare_cursor_statement, is_declare_handler_statement,
    is_declare_variable_statement, is_resignal_statement, parse_procedure_statements,
    procedure_meta_from_stmt, split_procedure_body, trigger_meta_from_stmt,
    try_parse_declare_cursor, try_parse_declare_handler, try_parse_declare_variable,
    try_parse_signal, try_parse_stored_program, DeclareBodyError, HandlerCondition, HandlerKind,
    LocalCursorDecl, LocalHandlerDecl, LocalVarDecl, ProcedureBodyStmt, ProcedureControlError,
    SignalInfo, StoredProgramStmt, PROCEDURE_MAX_LOOP_ITERATIONS,
};
pub use udf::try_reject_udf_soname;
pub use xa::{try_parse_xa, XaStatement};

/// SQL parse errors.
#[derive(Debug, thiserror::Error)]
pub enum SqlError {
    #[error("{0}")]
    Parse(String),
}

impl SqlError {
    pub(crate) fn from_parse_err(sql: &str, err: sqlparser::parser::ParserError) -> Self {
        let (near, line) = syntax_near(sql, &err.to_string());
        Self::Parse(rusql_i18n::messages::sql_syntax_error(&near, line))
    }
}

fn parse_dialect(sql: &str) -> Result<Vec<Statement>, SqlError> {
    let mut stmts = Parser::parse_sql(&MySqlDialect {}, sql)
        .map_err(|err| SqlError::from_parse_err(sql, err))?;
    named_window::inline(&mut stmts);
    Ok(stmts)
}

/// MySQL's `near` clause is the statement text at the parser's line and column.
fn syntax_near(sql: &str, err: &str) -> (String, u32) {
    let (line, col) = parser_line_column(err).unwrap_or((1, 1));
    let mut current = 1u32;
    let mut line_start = 0usize;
    for (idx, ch) in sql.char_indices() {
        if current == line {
            line_start = idx;
            break;
        }
        if ch == '\n' {
            current += 1;
            line_start = idx + ch.len_utf8();
        }
    }
    let rest = sql.get(line_start..).unwrap_or(sql);
    let col_idx = col.saturating_sub(1) as usize;
    let start = rest
        .char_indices()
        .nth(col_idx)
        .map(|(idx, _)| idx)
        .unwrap_or(0);
    let snippet: String = rest[start..].chars().take(80).collect();
    let snippet = quote_near(&snippet);
    if snippet.is_empty() {
        (quote_near(sql), line.max(1))
    } else {
        (snippet, line.max(1))
    }
}

/// Password literals must not appear in a client error (`'<redacted>'`).
fn quote_near(sql: &str) -> String {
    redact_identified_by(sql)
        .trim()
        .trim_end_matches(';')
        .trim()
        .replace('\'', "''")
}

fn redact_identified_by(sql: &str) -> String {
    let lower = sql.to_ascii_lowercase();
    let mut out = String::with_capacity(sql.len());
    let mut i = 0;
    while i < sql.len() {
        if let Some(end) = identified_by_end(&lower, i) {
            out.push_str(&sql[i..end]);
            let rest = &sql[end..];
            let ws = rest
                .chars()
                .take_while(|c| c.is_whitespace())
                .map(char::len_utf8)
                .sum::<usize>();
            out.push_str(&rest[..ws]);
            if let Some(lit_len) = quoted_literal_len(&rest[ws..]) {
                out.push_str("'<redacted>'");
                i = end + ws + lit_len;
                continue;
            }
            i = end;
            continue;
        }
        let ch = sql[i..].chars().next().unwrap_or('\u{FFFD}');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn identified_by_end(lower: &str, i: usize) -> Option<usize> {
    let bytes = lower.as_bytes();
    if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
        return None;
    }
    const WORD: &str = "identified";
    if lower.len() < i + WORD.len() || &lower[i..i + WORD.len()] != WORD {
        return None;
    }
    let mut j = i + WORD.len();
    if j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
        return None;
    }
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    const BY: &str = "by";
    if lower.len() < j + BY.len() || &lower[j..j + BY.len()] != BY {
        return None;
    }
    let end = j + BY.len();
    if end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        return None;
    }
    Some(end)
}

fn quoted_literal_len(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let quote = *bytes.first()?;
    if quote != b'\'' && quote != b'"' {
        return None;
    }
    let mut i = 1;
    while i < bytes.len() {
        if bytes[i] == quote {
            if bytes.get(i + 1) == Some(&quote) {
                i += 2;
                continue;
            }
            return Some(i + 1);
        }
        i += 1;
    }
    None
}

fn parser_line_column(err: &str) -> Option<(u32, u32)> {
    let line = number_after(err, "Line: ")?;
    let column = number_after(err, "Column: ")?;
    Some((line, column))
}

fn number_after(text: &str, tag: &str) -> Option<u32> {
    let pos = text.rfind(tag)?;
    let rest = &text[pos + tag.len()..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// Parse a SQL string into AST statements (MySQL dialect).
pub fn parse(sql: &str) -> Result<Vec<Statement>, SqlError> {
    fulltext::reset_create_index_fulltext();
    UPDATE_IGNORE.with(|flag| flag.set(false));
    INDEX_COMMENTS.with(|slot| slot.borrow_mut().clear());
    if let Some(err) = try_reject_plugin(sql) {
        return Err(err);
    }
    if let Some(err) = try_reject_udf_soname(sql) {
        return Err(err);
    }
    if let Some(rewritten) = rewrite_show_grants(sql) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_create_user(sql) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_processlist(sql) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_table_status(sql) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_triggers(sql) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_procedure_status(sql) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_function_status(sql) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_events(sql) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_engines(sql) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_engine_status(sql) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_binary_logs(sql) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_master_status(sql) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_binlog_events(sql) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_character_set(sql) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_warnings(sql) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_create_database(sql) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_create_trigger(sql) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_create_procedure(sql) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_create_function(sql) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_create_event(sql) {
        return parse_dialect(&rewritten);
    }
    let normalized = rewrite_mysql_account_literals(sql);
    let normalized = rewrite_grant_objects(&normalized);
    let rewritten = rewrite_show_index(&normalized);
    let sql = rewritten.as_deref().unwrap_or(&normalized);
    let sql = rewrite_sql_calc_found_rows(sql).unwrap_or_else(|| sql.to_string());
    let sql = rewrite_set_charset(&sql).unwrap_or(sql);
    let sql = create_database::rewrite_create_database_charset(&sql).unwrap_or(sql);
    let sql = rewrite_user_var_assign(&sql).unwrap_or(sql);
    let sql = rewrite_set_global(&sql).unwrap_or(sql);
    let sql = rewrite_set_transaction(&sql).unwrap_or(sql);
    let sql = rewrite_lock_in_share_mode(&sql).unwrap_or(sql);
    let sql = rewrite_text_prepare(&sql).unwrap_or(sql);
    let sql = rewrite_insert_set(&sql).unwrap_or(sql);
    let sql = rewrite_explain_format(&sql).unwrap_or(sql);
    let sql = functional_index::rewrite_create_table_functional_indexes(&sql);
    let sql = partition_range::rewrite_create_table_range_partitions(&sql)?;
    let sql = fulltext::rewrite_create_fulltext_index(&sql);
    let sql = rewrite_invisible_ddl(&sql);
    let sql = alter_index::rewrite_alter_index_ddl(&sql);
    let sql = rename_table_multi::rewrite_rename_table_multi(&sql)?;
    let sql = spatial_srid::rewrite_spatial_column_srid(&sql);
    let sql = rewrite_mysql_cast_syntax(&sql).unwrap_or(sql);
    let sql = rewrite_update_ignore(&sql).unwrap_or(sql);
    let sql = rewrite_update_limit(&sql).unwrap_or(sql);
    let sql = rewrite_check_table(&sql).unwrap_or(sql);
    let sql = rewrite_char_binary(&sql).unwrap_or(sql);
    let sql = rewrite_index_comment(&sql).unwrap_or(sql);
    let sql = rewrite_zerofill(&sql).unwrap_or(sql);
    let sql = rewrite_mysql_bit_ops(&sql).unwrap_or(sql);
    let sql = rewrite_index_hint(&sql).unwrap_or(sql);
    if let Some(stmt) = parse_multi_user_set(&sql)? {
        return Ok(vec![stmt]);
    }
    let sql = rewrite_index_prefix(&sql).unwrap_or(sql);
    let sql = rewrite_binary_introducer(&sql).unwrap_or(sql);
    parse_dialect(&sql)
}

/// sqlparser rejects the `binary expr` introducer. Drop the keyword so the
/// following expression still parses; binary collation is not applied yet.
fn rewrite_binary_introducer(sql: &str) -> Option<String> {
    let lower = sql.to_ascii_lowercase();
    if !lower.contains("binary ") {
        return None;
    }
    let mut out = String::with_capacity(sql.len());
    let bytes = sql.as_bytes();
    let mut i = 0;
    let mut changed = false;
    while i < sql.len() {
        if matches!(bytes.get(i), Some(b'\'' | b'"' | b'`')) {
            let end = end_sql_quoted(sql, i);
            out.push_str(&sql[i..end]);
            i = end;
            continue;
        }
        if lower[i..].starts_with("binary ") && (i == 0 || !is_sql_ident_byte(bytes[i - 1])) {
            i += "binary ".len();
            changed = true;
            continue;
        }
        let ch = sql[i..].chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }
    changed.then_some(out)
}

/// sqlparser rejects a prefix length in `KEY name (col(10))`.
fn rewrite_index_prefix(sql: &str) -> Option<String> {
    let lower = sql.to_ascii_lowercase();
    if !lower.contains("key") && !lower.contains("index") {
        return None;
    }
    let mut out = String::with_capacity(sql.len());
    let bytes = sql.as_bytes();
    let mut i = 0;
    let mut changed = false;
    while i < sql.len() {
        if matches!(bytes.get(i), Some(b'\'' | b'"' | b'`')) {
            let end = end_sql_quoted(sql, i);
            out.push_str(&sql[i..end]);
            i = end;
            continue;
        }
        if bytes[i] == b'(' && i > 0 && is_sql_ident_byte(bytes[i - 1]) {
            let mut j = i + 1;
            let start_digits = j;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > start_digits && bytes.get(j) == Some(&b')') && looks_like_index_prefix(sql, i) {
                i = j + 1;
                changed = true;
                continue;
            }
        }
        let ch = sql[i..].chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }
    changed.then_some(out)
}

fn looks_like_index_prefix(sql: &str, open: usize) -> bool {
    let before = sql[..open].to_ascii_lowercase();
    let trimmed = before.trim_end();
    let ident_start = trimmed
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .map(|n| n + 1)
        .unwrap_or(0);
    let head = trimmed[..ident_start].trim_end();
    head.ends_with("key") || head.ends_with("index") || head.ends_with(',') || head.ends_with('(')
}

/// sqlparser keeps only the first name in `SET @a=1, @b=2`.
/// Build one `SetVariable` so the client still receives a single OK packet.
fn parse_multi_user_set(sql: &str) -> Result<Option<Statement>, SqlError> {
    let Some((names, values)) = split_multi_user_set(sql) else {
        return Ok(None);
    };
    let mut variables = Vec::new();
    let mut exprs = Vec::new();
    for (name, value) in names.into_iter().zip(values) {
        variables.push(ObjectName(vec![Ident::new(name)]));
        let stmts = parse_dialect(&format!("SELECT {value}"))?;
        let Statement::Query(query) = stmts.into_iter().next().ok_or_else(|| {
            SqlError::from_parse_err(
                &value,
                sqlparser::parser::ParserError::ParserError(
                    "empty user variable assignment".into(),
                ),
            )
        })?
        else {
            return Ok(None);
        };
        let SetExpr::Select(select) = query.body.as_ref() else {
            return Ok(None);
        };
        let Some(SelectItem::UnnamedExpr(expr)) = select.projection.first() else {
            return Ok(None);
        };
        exprs.push(expr.clone());
    }
    Ok(Some(Statement::SetVariable {
        local: false,
        hivevar: false,
        variables: OneOrManyWithParens::Many(variables),
        value: exprs,
    }))
}

fn split_multi_user_set(sql: &str) -> Option<(Vec<String>, Vec<String>)> {
    let trimmed = sql.trim();
    let upper = trimmed.to_ascii_uppercase();
    if !upper.starts_with("SET @") || !trimmed.contains(',') {
        return None;
    }
    let body = trimmed[3..].trim().trim_end_matches(';');
    let mut parts = Vec::new();
    let mut start = 0;
    let bytes = body.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if matches!(bytes[i], b'\'' | b'"' | b'`') {
            i = end_sql_quoted(body, i);
            continue;
        }
        if bytes[i] == b',' {
            parts.push(body[start..i].trim());
            start = i + 1;
        }
        i += 1;
    }
    parts.push(body[start..].trim());
    if parts.len() < 2
        || parts
            .iter()
            .any(|part| !part.starts_with('@') || !part.contains('='))
    {
        return None;
    }
    let mut names = Vec::new();
    let mut values = Vec::new();
    for part in parts {
        let (name, value) = part.split_once('=')?;
        let name = name.trim().trim_end_matches(':').trim();
        let value = value.trim();
        if name.is_empty() || value.is_empty() || name.contains(',') {
            return None;
        }
        names.push(name.to_string());
        values.push(value.to_string());
    }
    Some((names, values))
}

/// sqlparser rejects MySQL `IGNORE INDEX` / `USE INDEX` / `FORCE INDEX` table hints.
fn rewrite_index_hint(sql: &str) -> Option<String> {
    let lower = sql.to_ascii_lowercase();
    if !lower.contains(" index") {
        return None;
    }
    let mut out = String::with_capacity(sql.len());
    let bytes = sql.as_bytes();
    let mut i = 0;
    let mut changed = false;
    while i < sql.len() {
        if matches!(bytes.get(i), Some(b'\'' | b'"' | b'`')) {
            let end = end_sql_quoted(sql, i);
            out.push_str(&sql[i..end]);
            i = end;
            continue;
        }
        let rest = &lower[i..];
        let hint = ["ignore index", "use index", "force index"]
            .into_iter()
            .find(|word| rest.starts_with(word));
        if let Some(word) = hint {
            let after = skip_sql_space(sql, i + word.len());
            if bytes.get(after) == Some(&b'(') {
                if let Some(close) = matching_paren(sql, after) {
                    i = close + 1;
                    changed = true;
                    continue;
                }
            }
        }
        let ch = sql[i..].chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }
    changed.then_some(out)
}

/// sqlparser 0.53 rejects `ZEROFILL`. Keep the display width in a column comment
/// so INSERT can store the zero-padded value MySQL returns from a ZEROFILL column.
fn rewrite_zerofill(sql: &str) -> Option<String> {
    let lower = sql.to_ascii_lowercase();
    if !lower.contains("zerofill") {
        return None;
    }
    let mut out = String::with_capacity(sql.len() + 32);
    let bytes = sql.as_bytes();
    let mut i = 0;
    let mut changed = false;
    while i < sql.len() {
        if matches!(bytes.get(i), Some(b'\'' | b'"' | b'`')) {
            let end = end_sql_quoted(sql, i);
            out.push_str(&sql[i..end]);
            i = end;
            continue;
        }
        if lower[i..].starts_with("zerofill")
            && (i == 0 || !is_sql_ident_byte(bytes[i - 1]))
            && (i + 8 == sql.len() || !is_sql_ident_byte(bytes[i + 8]))
        {
            let width = zerofill_width_before(&out).unwrap_or(0);
            out.push_str(&format!(" COMMENT '__rusql_zf{width}'"));
            i += 8;
            changed = true;
            continue;
        }
        let ch = sql[i..].chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }
    changed.then_some(out)
}

fn zerofill_width_before(sql: &str) -> Option<usize> {
    let bytes = sql.as_bytes();
    let mut i = bytes.len();
    while i > 0 && bytes[i - 1].is_ascii_whitespace() {
        i -= 1;
    }
    if i == 0 || bytes[i - 1] != b')' {
        return None;
    }
    let close = i - 1;
    let mut j = close;
    while j > 0 && bytes[j - 1].is_ascii_digit() {
        j -= 1;
    }
    if j == 0 || bytes[j - 1] != b'(' || j == close {
        return None;
    }
    sql[j..close].parse().ok()
}

fn is_sql_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// sqlparser's MySQL dialect does not parse `<<`, `>>`, or unary `~`.
fn rewrite_mysql_bit_ops(sql: &str) -> Option<String> {
    if !sql.contains("<<") && !sql.contains(">>") && !sql.contains('~') {
        return None;
    }
    let mut current = sql.to_string();
    let mut changed = false;
    for _ in 0..32 {
        let Some(next) = rewrite_one_bit_op(&current) else {
            break;
        };
        current = next;
        changed = true;
    }
    changed.then_some(current)
}

fn rewrite_one_bit_op(sql: &str) -> Option<String> {
    let bytes = sql.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if matches!(bytes[i], b'\'' | b'"' | b'`') {
            i = end_sql_quoted(sql, i);
            continue;
        }
        if bytes[i] == b'~' {
            let start = skip_sql_space(sql, i + 1);
            let end = bit_primary_end(sql, start)?;
            let mut out = String::new();
            out.push_str(&sql[..i]);
            out.push_str("BIT_NOT(");
            out.push_str(&sql[start..end]);
            out.push(')');
            out.push_str(&sql[end..]);
            return Some(out);
        }
        if i + 1 < bytes.len() && (sql[i..].starts_with("<<") || sql[i..].starts_with(">>")) {
            let left_start = bit_primary_start(sql, i)?;
            let right_start = skip_sql_space(sql, i + 2);
            let right_end = bit_shift_right_end(sql, right_start)?;
            let op = if sql[i..].starts_with("<<") {
                "<<"
            } else {
                ">>"
            };
            let mut out = String::new();
            out.push_str(&sql[..left_start]);
            out.push_str("BIT_SHIFT( ");
            out.push_str(&sql[left_start..i]);
            out.push_str(", '");
            out.push_str(op);
            out.push_str("', ");
            out.push_str(&sql[right_start..right_end]);
            out.push(')');
            out.push_str(&sql[right_end..]);
            return Some(out);
        }
        i += 1;
    }
    None
}

fn skip_sql_space(sql: &str, mut i: usize) -> usize {
    let bytes = sql.as_bytes();
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

fn bit_primary_end(sql: &str, start: usize) -> Option<usize> {
    let bytes = sql.as_bytes();
    if start >= bytes.len() {
        return None;
    }
    if bytes[start] == b'(' {
        return Some(matching_paren(sql, start)? + 1);
    }
    let mut i = start;
    if bytes[i] == b'+' || bytes[i] == b'-' {
        i += 1;
    }
    if i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
            i += 1;
        }
        return Some(i);
    }
    if i < bytes.len() && (is_sql_ident_byte(bytes[i]) || bytes[i] == b'`') {
        if bytes[i] == b'`' {
            return Some(end_sql_quoted(sql, i));
        }
        while i < bytes.len() && is_sql_ident_byte(bytes[i]) {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'(' {
            return Some(matching_paren(sql, i)? + 1);
        }
        return Some(i);
    }
    None
}

fn bit_primary_start(sql: &str, op_at: usize) -> Option<usize> {
    let bytes = sql.as_bytes();
    let mut i = op_at;
    while i > 0 && bytes[i - 1].is_ascii_whitespace() {
        i -= 1;
    }
    if i == 0 {
        return None;
    }
    if bytes[i - 1] == b')' {
        let mut depth = 0i32;
        let mut j = i;
        while j > 0 {
            j -= 1;
            match bytes[j] {
                b')' => depth += 1,
                b'(' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(j);
                    }
                }
                _ => {}
            }
        }
        return None;
    }
    let mut j = i;
    while j > 0 && (is_sql_ident_byte(bytes[j - 1]) || bytes[j - 1] == b'.') {
        j -= 1;
    }
    if j == i {
        None
    } else {
        Some(j)
    }
}

/// Right side of `<<` includes `+`/`-` because MySQL shift binds looser than addition.
fn bit_shift_right_end(sql: &str, start: usize) -> Option<usize> {
    let mut end = bit_primary_end(sql, start)?;
    loop {
        let next = skip_sql_space(sql, end);
        let bytes = sql.as_bytes();
        if next < bytes.len() && matches!(bytes[next], b'+' | b'-' | b'*' | b'/' | b'%') {
            let rhs = skip_sql_space(sql, next + 1);
            end = bit_primary_end(sql, rhs)?;
            continue;
        }
        return Some(end);
    }
}

thread_local! {
    static UPDATE_IGNORE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// True when the last `parse()` rewrote `UPDATE IGNORE`.
pub fn take_update_ignore() -> bool {
    UPDATE_IGNORE.with(|flag| {
        let value = flag.get();
        flag.set(false);
        value
    })
}

thread_local! {
    static UPDATE_LIMIT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// `LIMIT` stripped from the last `UPDATE ... LIMIT n`, if any.
pub fn take_update_limit() -> Option<usize> {
    UPDATE_LIMIT.with(|limit| {
        let value = limit.get();
        limit.set(None);
        value
    })
}

/// sqlparser rejects `UPDATE ... LIMIT n`. The limit is applied by the executor.
fn rewrite_update_limit(sql: &str) -> Option<String> {
    UPDATE_LIMIT.with(|limit| limit.set(None));
    let trimmed = sql.trim();
    let upper = trimmed.to_ascii_uppercase();
    if !upper.starts_with("UPDATE ") {
        return None;
    }
    let at = upper.rfind(" LIMIT ")?;
    let tail = trimmed[at + " LIMIT ".len()..]
        .trim()
        .trim_end_matches(';')
        .trim();
    let n: usize = tail.parse().ok()?;
    UPDATE_LIMIT.with(|limit| limit.set(Some(n)));
    Some(trimmed[..at].to_string())
}

/// sqlparser has no `CHECK TABLE`. Return the MySQL status row shape.
fn rewrite_check_table(sql: &str) -> Option<String> {
    let trimmed = sql.trim().trim_end_matches(';').trim();
    let upper = trimmed.to_ascii_uppercase();
    let rest = upper.strip_prefix("CHECK TABLE ")?;
    let names = trimmed[trimmed.len() - rest.len()..].trim();
    if names.is_empty() || names.contains(';') {
        return None;
    }
    let mut selects = Vec::new();
    for name in names.split(',') {
        let name = name.trim().trim_matches('`');
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        {
            return None;
        }
        let label = if name.contains('.') {
            format!("'{name}'")
        } else {
            format!("CONCAT(DATABASE(), '.{name}')")
        };
        selects.push(format!(
            "SELECT {label} AS `Table`, 'check' AS Op, 'status' AS Msg_type, 'OK' AS Msg_text"
        ));
    }
    Some(selects.join(" UNION ALL "))
}

fn rewrite_update_ignore(sql: &str) -> Option<String> {
    let trimmed = sql.trim_start();
    let lead = sql.len() - trimmed.len();
    let upper = trimmed.to_ascii_uppercase();
    if !upper.starts_with("UPDATE IGNORE ") && !upper.starts_with("UPDATE IGNORE\t") {
        UPDATE_IGNORE.with(|flag| flag.set(false));
        return None;
    }
    UPDATE_IGNORE.with(|flag| flag.set(true));
    let mut out = String::with_capacity(sql.len());
    out.push_str(&sql[..lead]);
    out.push_str("UPDATE ");
    out.push_str(trimmed["UPDATE IGNORE".len()..].trim_start());
    Some(out)
}

/// sqlparser rejects `CHAR(20) BINARY`. The column stays a character column.
fn rewrite_char_binary(sql: &str) -> Option<String> {
    let lower = sql.to_ascii_lowercase();
    if !lower.contains("binary") {
        return None;
    }
    let mut out = String::with_capacity(sql.len());
    let bytes = sql.as_bytes();
    let mut i = 0;
    let mut changed = false;
    while i < sql.len() {
        let rest = &lower[i..];
        let keyword = ["varchar", "character", "char"]
            .into_iter()
            .find(|word| rest.starts_with(word));
        if let Some(word) = keyword {
            let after = i + word.len();
            let mut j = after;
            while bytes.get(j).is_some_and(|b| b.is_ascii_whitespace()) {
                j += 1;
            }
            if bytes.get(j) == Some(&b'(') {
                if let Some(close) = sql[j..].find(')') {
                    j += close + 1;
                }
            }
            let mut k = j;
            while bytes.get(k).is_some_and(|b| b.is_ascii_whitespace()) {
                k += 1;
            }
            if lower[k..].starts_with("binary")
                && !lower[k + 6..]
                    .chars()
                    .next()
                    .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            {
                out.push_str(&sql[i..j]);
                i = k + "binary".len();
                changed = true;
                continue;
            }
        }
        let ch = sql[i..].chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }
    changed.then_some(out)
}

thread_local! {
    static INDEX_COMMENTS: std::cell::RefCell<Vec<(String, String)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Comments stripped from the last parse of `INDEX ... COMMENT '...'`, in SQL order.
pub fn take_index_comments() -> Vec<(String, String)> {
    INDEX_COMMENTS.with(|slot| slot.replace(Vec::new()))
}

/// sqlparser rejects `INDEX name (cols) COMMENT '...'`.
/// Column comments and the table comment stay in the statement.
fn rewrite_index_comment(sql: &str) -> Option<String> {
    INDEX_COMMENTS.with(|slot| slot.borrow_mut().clear());
    let lower = sql.to_ascii_lowercase();
    if !lower.contains("comment") || !(lower.contains("index") || lower.contains("key")) {
        return None;
    }
    let mut out = String::with_capacity(sql.len());
    let bytes = sql.as_bytes();
    let mut i = 0;
    let mut changed = false;
    while i < sql.len() {
        if matches!(bytes.get(i), Some(b'\'' | b'"' | b'`')) {
            let end = end_sql_quoted(sql, i);
            out.push_str(&sql[i..end]);
            i = end;
            continue;
        }
        let index_comment = lower[i..].starts_with("comment")
            && (i == 0 || !is_sql_ident_byte(bytes[i - 1]))
            && index_comment_follows_index_list(sql, i);
        if index_comment {
            let mut k = i + "comment".len();
            while bytes.get(k).is_some_and(|b| b.is_ascii_whitespace()) {
                k += 1;
            }
            if bytes.get(k) == Some(&b'=') {
                k += 1;
                while bytes.get(k).is_some_and(|b| b.is_ascii_whitespace()) {
                    k += 1;
                }
            }
            if matches!(bytes.get(k), Some(b'\'' | b'"')) {
                let end = end_sql_quoted(sql, k);
                let raw = &sql[k + 1..end.saturating_sub(1)];
                let name = index_name_before_comment(sql, i);
                INDEX_COMMENTS.with(|slot| slot.borrow_mut().push((name, raw.to_string())));
                i = end;
                changed = true;
                continue;
            }
        }
        let ch = sql[i..].chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }
    changed.then_some(out)
}

/// True when `COMMENT` follows the closing `)` of an index column list.
fn index_comment_follows_index_list(sql: &str, comment_at: usize) -> bool {
    let before = sql[..comment_at].trim_end();
    if !before.ends_with(')') {
        return false;
    }
    let close = before.len() - 1;
    let Some(open) = matching_open_paren(sql, close) else {
        return false;
    };
    looks_like_index_prefix(sql, open)
}

fn matching_open_paren(sql: &str, close: usize) -> Option<usize> {
    let bytes = sql.as_bytes();
    let mut depth = 0i32;
    let mut i = close + 1;
    while i > 0 {
        i -= 1;
        match bytes[i] {
            b')' => depth += 1,
            b'(' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn index_name_before_comment(sql: &str, comment_at: usize) -> String {
    let before = sql[..comment_at].trim_end();
    let Some(close) = before.rfind(')') else {
        return String::new();
    };
    let Some(open) = matching_open_paren(sql, close) else {
        return String::new();
    };
    let head = sql[..open].trim_end();
    let start = head
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '`'))
        .map(|n| n + 1)
        .unwrap_or(0);
    head[start..].trim_matches('`').to_string()
}

/// SQLTools lists columns with `CAST(expr AS CHAR CHARACTER SET utf8)` and
/// `CAST(expr AS UNSIGNED)`. sqlparser accepts `CONVERT(expr, CHAR CHARACTER SET …)`
/// and `CAST(expr AS BIGINT)`, and it rejects those two CAST targets.
fn rewrite_mysql_cast_syntax(sql: &str) -> Option<String> {
    let unsigned = rewrite_cast_as_unsigned(sql);
    let base = unsigned.as_deref().unwrap_or(sql);
    let signed = rewrite_cast_as_signed_integer(base);
    let base = signed.as_deref().unwrap_or(base);
    match rewrite_cast_char_charset(base) {
        Some(rewritten) => Some(rewritten),
        None => signed.or(unsigned),
    }
}

/// sqlparser rejects `CAST(expr AS SIGNED INTEGER)`.
fn rewrite_cast_as_signed_integer(sql: &str) -> Option<String> {
    let lower = sql.to_ascii_lowercase();
    if !lower.contains("signed") {
        return None;
    }
    let mut out = String::with_capacity(sql.len());
    let bytes = sql.as_bytes();
    let mut i = 0;
    let mut changed = false;
    while i < sql.len() {
        if let Some(end) = skip_sql_comment(sql, i) {
            out.push_str(&sql[i..end]);
            i = end;
            continue;
        }
        if matches!(bytes.get(i), Some(b'\'' | b'"' | b'`')) {
            let end = end_sql_quoted(sql, i);
            out.push_str(&sql[i..end]);
            i = end;
            continue;
        }
        if let Some(end) = match_as_signed_integer(&lower, i) {
            out.push_str(" AS BIGINT");
            i = end;
            changed = true;
            continue;
        }
        let ch = sql[i..].chars().next().unwrap_or('\u{FFFD}');
        out.push(ch);
        i += ch.len_utf8();
    }
    changed.then_some(out)
}

fn match_as_signed_integer(lower: &str, i: usize) -> Option<usize> {
    if !word_at(lower, i, "as") {
        return None;
    }
    let bytes = lower.as_bytes();
    let mut j = i + 2;
    let ws_start = j;
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if j == ws_start || !word_at(lower, j, "signed") {
        return None;
    }
    j += "signed".len();
    let ws = j;
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if j == ws || !word_at(lower, j, "integer") {
        return None;
    }
    Some(j + "integer".len())
}

fn rewrite_cast_as_unsigned(sql: &str) -> Option<String> {
    let lower = sql.to_ascii_lowercase();
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len());
    let mut i = 0;
    let mut changed = false;
    while i < sql.len() {
        if let Some(end) = skip_sql_comment(sql, i) {
            out.push_str(&sql[i..end]);
            i = end;
            continue;
        }
        if matches!(bytes.get(i), Some(b'\'' | b'"' | b'`')) {
            let end = end_sql_quoted(sql, i);
            out.push_str(&sql[i..end]);
            i = end;
            continue;
        }
        if let Some(end) = match_as_unsigned(&lower, i) {
            out.push_str(" AS BIGINT UNSIGNED");
            i = end;
            changed = true;
            continue;
        }
        let ch = sql[i..].chars().next().unwrap_or('\u{FFFD}');
        out.push(ch);
        i += ch.len_utf8();
    }
    changed.then_some(out)
}

fn rewrite_cast_char_charset(sql: &str) -> Option<String> {
    let once = rewrite_cast_char_charset_once(sql)?;
    Some(rewrite_cast_char_charset(&once).unwrap_or(once))
}

fn rewrite_cast_char_charset_once(sql: &str) -> Option<String> {
    let lower = sql.to_ascii_lowercase();
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len());
    let mut i = 0;
    let mut changed = false;
    while i < sql.len() {
        if let Some(end) = skip_sql_comment(sql, i) {
            out.push_str(&sql[i..end]);
            i = end;
            continue;
        }
        if matches!(bytes.get(i), Some(b'\'' | b'"' | b'`')) {
            let end = end_sql_quoted(sql, i);
            out.push_str(&sql[i..end]);
            i = end;
            continue;
        }
        if word_at(&lower, i, "cast") {
            if let Some((text, consumed)) = rewrite_one_cast_charset(sql, &lower, i) {
                out.push_str(&text);
                i += consumed;
                changed = true;
                continue;
            }
        }
        let ch = sql[i..].chars().next().unwrap_or('\u{FFFD}');
        out.push(ch);
        i += ch.len_utf8();
    }
    changed.then_some(out)
}

fn rewrite_one_cast_charset(sql: &str, lower: &str, i: usize) -> Option<(String, usize)> {
    let bytes = sql.as_bytes();
    let mut j = i + 4;
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if bytes.get(j) != Some(&b'(') {
        return None;
    }
    let open = j;
    let close = matching_paren(sql, open)?;
    let as_at = last_as_at_depth_one(sql, lower, open, close)?;
    let type_start = skip_ascii_ws(sql.as_bytes(), as_at + 2, close);
    if !cast_char_charset_target(lower, type_start, close) {
        return None;
    }
    let expr = sql[open + 1..as_at].trim();
    let ty = sql[type_start..close].trim();
    let rewritten = format!("CONVERT({expr}, {ty})");
    Some((rewritten, close + 1 - i))
}

fn cast_char_charset_target(lower: &str, mut i: usize, close: usize) -> bool {
    let bytes = lower.as_bytes();
    if word_at(lower, i, "character") {
        i += "character".len();
    } else if word_at(lower, i, "char") {
        i += "char".len();
    } else {
        return false;
    }
    i = skip_ascii_ws(bytes, i, close);
    if word_at(lower, i, "varying") {
        return false;
    }
    if i < close && bytes[i] == b'(' {
        let Some(end) = matching_paren(lower, i) else {
            return false;
        };
        if end >= close {
            return false;
        }
        i = end + 1;
    }
    i = skip_ascii_ws(bytes, i, close);
    if !word_at(lower, i, "character") {
        return false;
    }
    i += "character".len();
    i = skip_ascii_ws(bytes, i, close);
    word_at(lower, i, "set")
}

fn last_as_at_depth_one(sql: &str, lower: &str, open: usize, close: usize) -> Option<usize> {
    let bytes = sql.as_bytes();
    let mut depth = 1i32;
    let mut i = open + 1;
    let mut found = None;
    while i < close {
        if let Some(end) = skip_sql_comment(sql, i) {
            i = end.min(close);
            continue;
        }
        match bytes[i] {
            b'\'' | b'"' | b'`' => i = end_sql_quoted(sql, i),
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth -= 1;
                i += 1;
            }
            _ if depth == 1 && word_at(lower, i, "as") => {
                found = Some(i);
                i += 2;
            }
            _ => {
                let ch = sql[i..].chars().next().unwrap_or('\u{FFFD}');
                i += ch.len_utf8();
            }
        }
    }
    found
}

fn matching_paren(sql: &str, open: usize) -> Option<usize> {
    let bytes = sql.as_bytes();
    let mut depth = 0i32;
    let mut i = open;
    while i < bytes.len() {
        if let Some(end) = skip_sql_comment(sql, i) {
            i = end;
            continue;
        }
        match bytes.get(i).copied() {
            Some(b'\'' | b'"' | b'`') => i = end_sql_quoted(sql, i),
            Some(b'(') => {
                depth += 1;
                i += 1;
            }
            Some(b')') => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
                i += 1;
            }
            Some(_) => {
                let ch = sql[i..].chars().next().unwrap_or('\u{FFFD}');
                i += ch.len_utf8();
            }
            None => break,
        }
    }
    None
}

fn match_as_unsigned(lower: &str, i: usize) -> Option<usize> {
    if !word_at(lower, i, "as") {
        return None;
    }
    let bytes = lower.as_bytes();
    let mut j = i + 2;
    let ws_start = j;
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if j == ws_start {
        return None;
    }
    if !word_at(lower, j, "unsigned") {
        return None;
    }
    j += "unsigned".len();
    let ws = j;
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if j > ws && word_at(lower, j, "integer") {
        j += "integer".len();
    }
    Some(j)
}

fn word_at(lower: &str, i: usize, word: &str) -> bool {
    let bytes = lower.as_bytes();
    if i > 0 && is_ident_byte(bytes[i - 1]) {
        return false;
    }
    if !lower[i..].starts_with(word) {
        return false;
    }
    let end = i + word.len();
    end >= bytes.len() || !is_ident_byte(bytes[end])
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn skip_ascii_ws(bytes: &[u8], mut i: usize, end: usize) -> usize {
    while i < end && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

fn skip_sql_comment(sql: &str, i: usize) -> Option<usize> {
    let bytes = sql.as_bytes();
    if bytes.get(i) == Some(&b'/') && bytes.get(i + 1) == Some(&b'*') {
        return Some(
            sql[i + 2..]
                .find("*/")
                .map(|end| i + 2 + end + 2)
                .unwrap_or(sql.len()),
        );
    }
    if bytes.get(i) == Some(&b'-') && bytes.get(i + 1) == Some(&b'-') {
        let third = bytes.get(i + 2).copied();
        if third.is_none()
            || third.is_some_and(|c| c == b' ' || c == b'\t' || c == b'\n' || c == b'\r')
        {
            return Some(
                sql[i..]
                    .find('\n')
                    .map(|end| i + end + 1)
                    .unwrap_or(sql.len()),
            );
        }
    }
    None
}

fn end_sql_quoted(sql: &str, start: usize) -> usize {
    let bytes = sql.as_bytes();
    let quote = bytes[start];
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == quote {
            if bytes.get(i + 1) == Some(&quote) {
                i += 2;
                continue;
            }
            return i + 1;
        }
        i += 1;
    }
    sql.len()
}

/// Parse SQL for a connected session (`SHOW GRANTS` / `SHOW CREATE USER` without a name).
pub fn parse_for_session(sql: &str, user: &str, host: &str) -> Result<Vec<Statement>, SqlError> {
    if let Some(err) = try_reject_plugin(sql) {
        return Err(err);
    }
    if let Some(err) = try_reject_udf_soname(sql) {
        return Err(err);
    }
    if let Some(rewritten) = rewrite_show_grants_current(sql, user, host) {
        return parse_dialect(&rewritten);
    }
    if let Some(rewritten) = rewrite_show_create_user_current(sql, user, host) {
        return parse_dialect(&rewritten);
    }
    parse(sql)
}

/// Result column names taken from the SELECT list text, preserving keyword case.
pub fn select_list_source_names(sql: &str) -> Option<Vec<String>> {
    let trimmed = sql.trim().trim_end_matches(';').trim();
    let upper = trimmed.to_ascii_uppercase();
    let select_at = upper.find("SELECT")?;
    if select_at != 0 && !upper[..select_at].chars().all(char::is_whitespace) {
        return None;
    }
    let mut i = select_at + "SELECT".len();
    let bytes = trimmed.as_bytes();
    while bytes.get(i).is_some_and(|b| b.is_ascii_whitespace()) {
        i += 1;
    }
    for prefix in ["DISTINCT", "ALL"] {
        if upper[i..].starts_with(prefix)
            && upper[i + prefix.len()..]
                .chars()
                .next()
                .is_some_and(|ch| ch.is_whitespace())
        {
            i += prefix.len();
            while bytes.get(i).is_some_and(|b| b.is_ascii_whitespace()) {
                i += 1;
            }
        }
    }
    let list_start = i;
    let mut depth = 0i32;
    let mut end = trimmed.len();
    while i < trimmed.len() {
        if matches!(bytes[i], b'\'' | b'"' | b'`') {
            i = end_sql_quoted(trimmed, i);
            continue;
        }
        match bytes[i] {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            let rest = &upper[i..];
            if rest.starts_with(" FROM ")
                || rest.starts_with(" WHERE ")
                || rest.starts_with(" GROUP ")
                || rest.starts_with(" HAVING ")
                || rest.starts_with(" ORDER ")
                || rest.starts_with(" LIMIT ")
                || rest.starts_with(" UNION ")
            {
                end = i;
                break;
            }
        }
        i += 1;
    }
    let list = trimmed[list_start..end].trim();
    if list.is_empty() || list == "*" {
        return None;
    }
    let mut names = Vec::new();
    let mut start = 0usize;
    let bytes = list.as_bytes();
    let mut depth = 0i32;
    let mut i = 0usize;
    while i < list.len() {
        if matches!(bytes[i], b'\'' | b'"' | b'`') {
            i = end_sql_quoted(list, i);
            continue;
        }
        match bytes[i] {
            b'(' => depth += 1,
            b')' => depth -= 1,
            b',' if depth == 0 => {
                names.push(select_item_source_name(list[start..i].trim()));
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    names.push(select_item_source_name(list[start..].trim()));
    if names.iter().any(|name| name.is_empty() || name == "*") {
        return None;
    }
    Some(names)
}

fn select_item_source_name(item: &str) -> String {
    let upper = item.to_ascii_uppercase();
    let bytes = item.as_bytes();
    let mut depth = 0i32;
    let mut i = 0usize;
    let mut alias_at = None;
    while i < item.len() {
        if matches!(bytes[i], b'\'' | b'"' | b'`') {
            i = end_sql_quoted(item, i);
            continue;
        }
        match bytes[i] {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        if depth == 0 && upper[i..].starts_with(" AS ") {
            alias_at = Some(i + 4);
        }
        i += 1;
    }
    if let Some(at) = alias_at {
        return item[at..].trim().trim_matches('`').to_string();
    }
    item.to_string()
}

pub use fulltext::take_create_index_fulltext;
pub use functional_index::{
    canonical_functional_index_sql, functional_index_column_refs,
    rewrite_create_table_functional_indexes, take_pending_functional_indexes,
    validate_functional_index_expression, validate_functional_index_sql, PendingFunctionalIndex,
};
pub use generated_expr::{
    parse_check_expression, parse_default_expression, parse_generation_expression,
};
pub use show_binary_logs::{parse_show_binary_logs, BINARY_LOGS_VIRTUAL_TABLE};
pub use show_binlog_events::{
    parse_show_binlog_events, ShowBinlogEvents, BINLOG_EVENTS_VIRTUAL_TABLE,
};
pub use show_character_set::{
    parse_show_character_set, ShowCharacterSet, CHARACTER_SET_VIRTUAL_TABLE,
};
pub use show_create_database::{
    parse_show_create_database, ShowCreateDatabase, CREATE_DATABASE_VIRTUAL_TABLE,
};
pub use show_create_event::{parse_show_create_event, ShowCreateEvent, CREATE_EVENT_VIRTUAL_TABLE};
pub use show_create_function::{
    parse_show_create_function, ShowCreateFunction, CREATE_FUNCTION_VIRTUAL_TABLE,
};
pub use show_create_procedure::{
    parse_show_create_procedure, ShowCreateProcedure, CREATE_PROCEDURE_VIRTUAL_TABLE,
};
pub use show_create_trigger::{
    parse_show_create_trigger, ShowCreateTrigger, CREATE_TRIGGER_VIRTUAL_TABLE,
};
pub use show_create_user::{parse_show_create_user, ShowCreateUser, CREATE_USER_VIRTUAL_TABLE};
pub use show_engine_status::{
    parse_show_engine_status, ShowEngineStatus, ENGINE_STATUS_VIRTUAL_TABLE,
};
pub use show_engines::{parse_show_engines, ENGINES_VIRTUAL_TABLE};
pub use show_events::{parse_show_events, ShowEvents, EVENTS_VIRTUAL_TABLE};
pub use show_function_status::{
    parse_show_function_status, ShowFunctionStatus, FUNCTION_STATUS_VIRTUAL_TABLE,
};
pub use show_grants::parse_show_grants;
pub use show_index::parse_show_index_table;
pub use show_master_status::{parse_show_master_status, MASTER_STATUS_VIRTUAL_TABLE};
pub use show_procedure_status::{
    parse_show_procedure_status, ShowProcedureStatus, PROCEDURE_STATUS_VIRTUAL_TABLE,
};
pub use show_table_status::{parse_show_table_status, ShowTableStatus, TABLE_STATUS_VIRTUAL_TABLE};
pub use show_triggers::{parse_show_triggers, ShowTriggers, TRIGGERS_VIRTUAL_TABLE};
pub use show_warnings::{parse_show_warnings, WARNINGS_VIRTUAL_TABLE};
pub use sql_calc_found_rows::SQL_CALC_FOUND_ROWS_CTE;
pub use user_var_assign::USER_VAR_ASSIGN_FN;

#[cfg(test)]
mod tests {
    use super::*;
    use sqlparser::ast::{ShowCreateObject, ShowStatementFilter, Statement};

    #[test]
    fn parse_create_table() {
        let stmts = parse("CREATE TABLE t (id INT PRIMARY KEY)").unwrap();
        assert_eq!(stmts.len(), 1);
    }

    #[test]
    fn parse_create_table_like_and_as_select() {
        use sqlparser::ast::Statement;
        let like = parse("CREATE TABLE t2 LIKE t1").unwrap();
        match &like[0] {
            Statement::CreateTable(c) => {
                assert!(c.like.is_some());
                assert!(c.query.is_none());
            }
            other => panic!("expected CreateTable LIKE, got {other:?}"),
        }
        let ctas = parse("CREATE TABLE t3 AS SELECT id, n FROM t1").unwrap();
        match &ctas[0] {
            Statement::CreateTable(c) => {
                assert!(c.query.is_some());
                assert!(c.like.is_none());
            }
            other => panic!("expected CreateTable AS SELECT, got {other:?}"),
        }
    }

    #[test]
    fn parse_select() {
        let stmts = parse("SELECT 1").unwrap();
        assert_eq!(stmts.len(), 1);
    }

    #[test]
    fn not_sql_uses_mysql_syntax_text() {
        let err = parse("NOT SQL AT ALL").unwrap_err().to_string();
        assert_eq!(
            err,
            "You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'NOT SQL AT ALL' at line 1"
        );
    }

    #[test]
    fn syntax_error_redacts_identified_by() {
        let err = parse("CREATE USER 'b'@'%' IDENTIFIED BY 'unit-error-secret' BOGUS")
            .unwrap_err()
            .to_string();
        assert!(!err.contains("unit-error-secret"), "{err}");
        assert!(err.contains("<redacted>"), "{err}");
    }

    #[test]
    fn parse_create_index() {
        let stmts = parse("CREATE INDEX idx ON t (id)").unwrap();
        assert_eq!(stmts.len(), 1);
    }

    #[test]
    fn parse_show_tables() {
        let stmts = parse("SHOW TABLES").unwrap();
        assert!(matches!(stmts[0], Statement::ShowTables { .. }));
    }

    #[test]
    fn parse_show_databases() {
        let stmts = parse("SHOW DATABASES").unwrap();
        assert!(matches!(stmts[0], Statement::ShowDatabases { .. }));
    }

    #[test]
    fn parse_show_create_table() {
        let stmts = parse("SHOW CREATE TABLE users").unwrap();
        assert!(matches!(stmts[0], Statement::ShowCreate { .. }));
    }

    #[test]
    fn parse_show_create_view() {
        let stmts = parse("SHOW CREATE VIEW v_ids").unwrap();
        match &stmts[0] {
            Statement::ShowCreate { obj_type, obj_name } => {
                assert_eq!(*obj_type, ShowCreateObject::View);
                assert_eq!(obj_name.0.last().unwrap().value, "v_ids");
            }
            other => panic!("expected SHOW CREATE VIEW, got {other:?}"),
        }
        let table = parse("SHOW CREATE TABLE users").unwrap();
        match &table[0] {
            Statement::ShowCreate { obj_type, .. } => {
                assert_eq!(*obj_type, ShowCreateObject::Table);
            }
            other => panic!("SHOW CREATE TABLE must stay ShowCreate Table, got {other:?}"),
        }
        let db = parse("SHOW CREATE DATABASE rusql").unwrap();
        match &db[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW CREATE DATABASE must stay rewritten Query, got {other:?}"),
        }
    }

    #[test]
    fn parse_show_index() {
        let stmts = parse("SHOW INDEX FROM users").unwrap();
        assert_eq!(stmts.len(), 1);
        assert!(matches!(stmts[0], Statement::Query(_)));
    }

    #[test]
    fn parse_use_database() {
        let stmts = parse("USE rusql").unwrap();
        assert!(matches!(stmts[0], Statement::Use(_)));
    }

    #[test]
    fn parse_grant_mysql() {
        let stmts = parse("GRANT SELECT, INSERT ON rusql.* TO app").unwrap();
        assert!(matches!(stmts[0], Statement::Grant { .. }));
    }

    #[test]
    fn parse_revoke_mysql() {
        let stmts = parse("REVOKE INSERT ON rusql.* FROM app").unwrap();
        assert!(matches!(stmts[0], Statement::Revoke { .. }));
    }

    #[test]
    fn parse_insert_select() {
        let stmts = parse("INSERT INTO dst (id, name) SELECT id, name FROM src").unwrap();
        assert!(matches!(stmts[0], Statement::Insert(_)));
    }

    #[test]
    fn parse_insert_on_duplicate_key_update() {
        let stmts =
            parse("INSERT INTO t VALUES (1, 'a') ON DUPLICATE KEY UPDATE name = VALUES(name)")
                .unwrap();
        match &stmts[0] {
            Statement::Insert(insert) => {
                assert!(insert.on.is_some());
            }
            other => panic!("expected Insert, got {other:?}"),
        }
    }

    #[test]
    fn parse_with_cte() {
        let stmts = parse("WITH c AS (SELECT 1 AS id) SELECT id FROM c").unwrap();
        match &stmts[0] {
            Statement::Query(q) => assert!(q.with.is_some()),
            other => panic!("expected Query, got {other:?}"),
        }
    }

    #[test]
    fn parse_window_frame_rows() {
        for sql in [
            "SELECT ROW_NUMBER() OVER (ORDER BY id ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) FROM t",
            "SELECT RANK() OVER (ORDER BY id ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) FROM t",
            "SELECT DENSE_RANK() OVER (ORDER BY id ROWS BETWEEN CURRENT ROW AND 1 FOLLOWING) FROM t",
            "SELECT ROW_NUMBER() OVER (ORDER BY id ROWS 1 PRECEDING) FROM t",
        ] {
            let stmts = parse(sql).unwrap();
            match &stmts[0] {
                Statement::Query(_) => {}
                other => panic!("expected Query for {sql}, got {other:?}"),
            }
        }
    }

    #[test]
    fn parse_intersect() {
        let stmts = parse("SELECT 1 AS n INTERSECT SELECT 1 AS n").unwrap();
        match &stmts[0] {
            Statement::Query(q) => match q.body.as_ref() {
                sqlparser::ast::SetExpr::SetOperation { op, .. } => {
                    assert_eq!(*op, sqlparser::ast::SetOperator::Intersect);
                }
                other => panic!("expected INTERSECT set op, got {other:?}"),
            },
            other => panic!("expected Query, got {other:?}"),
        }
    }

    #[test]
    fn parse_full_outer_join() {
        for sql in [
            "SELECT a.id FROM a FULL OUTER JOIN b ON a.id = b.a_id",
            "SELECT a.id FROM a FULL JOIN b ON a.id = b.a_id",
        ] {
            let stmts = parse(sql).unwrap();
            match &stmts[0] {
                Statement::Query(q) => match q.body.as_ref() {
                    sqlparser::ast::SetExpr::Select(select) => {
                        assert!(
                            matches!(
                                select.from[0].joins[0].join_operator,
                                sqlparser::ast::JoinOperator::FullOuter(
                                    sqlparser::ast::JoinConstraint::On(_)
                                )
                            ),
                            "{sql}"
                        );
                    }
                    other => panic!("expected Select for {sql}, got {other:?}"),
                },
                other => panic!("expected Query for {sql}, got {other:?}"),
            }
        }
    }

    #[test]
    fn parse_values_row_constructor() {
        for sql in [
            "VALUES ROW(1), ROW(2)",
            "SELECT * FROM (VALUES ROW(1), ROW(2)) AS t",
        ] {
            let stmts = parse(sql).unwrap();
            match &stmts[0] {
                Statement::Query(q) => match q.body.as_ref() {
                    sqlparser::ast::SetExpr::Values(v) => {
                        assert_eq!(v.rows.len(), 2, "{sql}");
                        assert!(v.explicit_row, "{sql}");
                    }
                    sqlparser::ast::SetExpr::Select(select) => {
                        assert!(!select.from.is_empty(), "{sql}");
                    }
                    other => panic!("expected VALUES or SELECT for {sql}, got {other:?}"),
                },
                other => panic!("expected Query for {sql}, got {other:?}"),
            }
        }
    }

    #[test]
    fn parse_except_and_except_all() {
        let stmts = parse("SELECT 1 EXCEPT SELECT 1").unwrap();
        match &stmts[0] {
            Statement::Query(q) => match q.body.as_ref() {
                sqlparser::ast::SetExpr::SetOperation {
                    op, set_quantifier, ..
                } => {
                    assert_eq!(*op, sqlparser::ast::SetOperator::Except);
                    assert_eq!(*set_quantifier, sqlparser::ast::SetQuantifier::None);
                }
                other => panic!("expected EXCEPT set op, got {other:?}"),
            },
            other => panic!("expected Query, got {other:?}"),
        }
        let stmts = parse("SELECT 1 AS n EXCEPT ALL SELECT 1 AS n").unwrap();
        match &stmts[0] {
            Statement::Query(q) => match q.body.as_ref() {
                sqlparser::ast::SetExpr::SetOperation {
                    op, set_quantifier, ..
                } => {
                    assert_eq!(*op, sqlparser::ast::SetOperator::Except);
                    assert_eq!(*set_quantifier, sqlparser::ast::SetQuantifier::All);
                }
                other => panic!("expected EXCEPT ALL set op, got {other:?}"),
            },
            other => panic!("expected Query, got {other:?}"),
        }
    }

    #[test]
    fn parse_json_unquote_and_arrow_operators() {
        assert!(matches!(
            parse("SELECT JSON_UNQUOTE(JSON_EXTRACT('{\"a\":\"x\"}', '$.a'))").unwrap()[0],
            Statement::Query(_)
        ));
        match &parse("SELECT col->'$.a'").unwrap()[0] {
            Statement::Query(q) => match q.body.as_ref() {
                sqlparser::ast::SetExpr::Select(select) => match &select.projection[0] {
                    sqlparser::ast::SelectItem::UnnamedExpr(sqlparser::ast::Expr::BinaryOp {
                        op,
                        ..
                    }) => {
                        assert_eq!(*op, sqlparser::ast::BinaryOperator::Arrow);
                    }
                    other => panic!("expected -> BinaryOp, got {other:?}"),
                },
                other => panic!("expected Select, got {other:?}"),
            },
            other => panic!("expected Query, got {other:?}"),
        }
        match &parse("SELECT col->>'$.a'").unwrap()[0] {
            Statement::Query(q) => match q.body.as_ref() {
                sqlparser::ast::SetExpr::Select(select) => match &select.projection[0] {
                    sqlparser::ast::SelectItem::UnnamedExpr(sqlparser::ast::Expr::BinaryOp {
                        op,
                        ..
                    }) => {
                        assert_eq!(*op, sqlparser::ast::BinaryOperator::LongArrow);
                    }
                    other => panic!("expected ->> BinaryOp, got {other:?}"),
                },
                other => panic!("expected Select, got {other:?}"),
            },
            other => panic!("expected Query, got {other:?}"),
        }
    }

    #[test]
    fn parse_session_system_variable() {
        let stmts = parse("SELECT @@version, @@session.autocommit").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected Query, got {other:?}"),
        }
    }

    #[test]
    fn parse_show_variables() {
        let stmts = parse("SHOW VARIABLES").unwrap();
        match &stmts[0] {
            Statement::ShowVariables {
                filter: None,
                session: false,
                global: false,
            } => {}
            other => panic!("expected SHOW VARIABLES, got {other:?}"),
        }

        let stmts = parse("SHOW SESSION VARIABLES").unwrap();
        match &stmts[0] {
            Statement::ShowVariables {
                session: true,
                global: false,
                ..
            } => {}
            other => panic!("expected SHOW SESSION VARIABLES, got {other:?}"),
        }

        let stmts = parse("SHOW GLOBAL VARIABLES").unwrap();
        match &stmts[0] {
            Statement::ShowVariables {
                global: true,
                session: false,
                ..
            } => {}
            other => panic!("expected SHOW GLOBAL VARIABLES, got {other:?}"),
        }

        let stmts = parse("SHOW VARIABLES LIKE 'auto_increment%'").unwrap();
        match &stmts[0] {
            Statement::ShowVariables {
                filter: Some(ShowStatementFilter::Like(pattern)),
                ..
            } => assert_eq!(pattern, "auto_increment%"),
            other => panic!("expected SHOW VARIABLES LIKE, got {other:?}"),
        }
    }

    #[test]
    fn parse_show_table_status_rewrite() {
        let stmts = parse("SHOW TABLE STATUS").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW TABLE STATUS query, got {other:?}"),
        }

        let stmts = parse("SHOW TABLE STATUS LIKE 't%'").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW TABLE STATUS LIKE query, got {other:?}"),
        }

        assert!(parse_show_table_status("SHOW STATUS").is_none());
        let status = parse("SHOW STATUS").unwrap();
        match &status[0] {
            Statement::ShowStatus { .. } => {}
            other => panic!("SHOW STATUS must stay ShowStatus, got {other:?}"),
        }
    }

    #[test]
    fn parse_show_engines_rewrite() {
        let stmts = parse("SHOW ENGINES").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW ENGINES query, got {other:?}"),
        }

        let stmts = parse("SHOW STORAGE ENGINES").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW STORAGE ENGINES query, got {other:?}"),
        }

        assert!(parse_show_engines("SHOW ENGINE INNODB STATUS").is_none());
        assert!(parse_show_engines("SHOW TABLE STATUS").is_none());
    }

    #[test]
    fn parse_show_engine_innodb_status_rewrite() {
        let stmts = parse("SHOW ENGINE INNODB STATUS").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW ENGINE INNODB STATUS query, got {other:?}"),
        }
        let stmts = parse("show engine innodb status;").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten lowercase SHOW ENGINE query, got {other:?}"),
        }
        assert_eq!(
            parse_show_engine_status("SHOW ENGINE INNODB STATUS"),
            Some(ShowEngineStatus {
                engine: "INNODB".into()
            })
        );
        assert!(parse_show_engine_status("SHOW ENGINES").is_none());
        assert!(parse_show_engine_status("SHOW ENGINE INNODB MUTEX").is_none());
        let engines = parse("SHOW ENGINES").unwrap();
        match &engines[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW ENGINES must stay rewritten Query, got {other:?}"),
        }
        assert!(parse_show_engines("SHOW ENGINE INNODB STATUS").is_none());
        assert!(parse_show_engines("SHOW TABLE STATUS").is_none());
        let status = parse("SHOW STATUS").unwrap();
        match &status[0] {
            Statement::ShowStatus { .. } => {}
            other => panic!("SHOW STATUS must stay ShowStatus, got {other:?}"),
        }
        let table_status = parse("SHOW TABLE STATUS").unwrap();
        match &table_status[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW TABLE STATUS must stay rewritten Query, got {other:?}"),
        }
    }

    #[test]
    fn parse_show_binary_logs_rewrite() {
        let stmts = parse("SHOW BINARY LOGS").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW BINARY LOGS query, got {other:?}"),
        }

        let stmts = parse("SHOW MASTER LOGS").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW MASTER LOGS query, got {other:?}"),
        }

        assert!(parse_show_binary_logs("SHOW BINLOG EVENTS").is_none());
        assert!(parse_show_binary_logs("SHOW MASTER STATUS").is_none());
        let binlog_events = parse("SHOW BINLOG EVENTS").unwrap();
        match &binlog_events[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW BINLOG EVENTS query, got {other:?}"),
        }
        let limited = parse("SHOW BINLOG EVENTS LIMIT 1").unwrap();
        match &limited[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW BINLOG EVENTS LIMIT 1 query, got {other:?}"),
        }
        let engines = parse("SHOW ENGINES").unwrap();
        match &engines[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW ENGINES must stay rewritten Query, got {other:?}"),
        }
    }

    #[test]
    fn parse_show_character_set_rewrite() {
        let stmts = parse("SHOW CHARACTER SET").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW CHARACTER SET query, got {other:?}"),
        }
        let stmts = parse("SHOW CHARSET LIKE 'utf8%'").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW CHARSET LIKE query, got {other:?}"),
        }
        assert!(parse_show_character_set("SET CHARACTER SET utf8mb4").is_none());
        assert!(parse_show_character_set("SHOW COLLATION").is_none());
        assert!(parse_show_character_set("SHOW ENGINES").is_none());
        let engines = parse("SHOW ENGINES").unwrap();
        match &engines[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW ENGINES must stay rewritten Query, got {other:?}"),
        }
        let collation = parse("SHOW COLLATION").unwrap();
        match &collation[0] {
            Statement::ShowCollation { .. } => {}
            other => panic!("SHOW COLLATION must stay ShowCollation, got {other:?}"),
        }
    }

    #[test]
    fn parse_show_warnings_rewrite() {
        let stmts = parse("SHOW WARNINGS").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW WARNINGS query, got {other:?}"),
        }
        let stmts = parse("SHOW ERRORS").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW ERRORS query, got {other:?}"),
        }
        assert!(parse_show_warnings("SHOW COUNT(*) WARNINGS").is_none());
        assert!(parse_show_warnings("SHOW WARNINGS LIMIT 1").is_none());
        assert!(parse_show_warnings("SHOW CHARACTER SET").is_none());
        assert!(parse_show_warnings("SHOW ENGINES").is_none());
        let charset = parse("SHOW CHARACTER SET").unwrap();
        match &charset[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW CHARACTER SET must stay rewritten Query, got {other:?}"),
        }
        let engines = parse("SHOW ENGINES").unwrap();
        match &engines[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW ENGINES must stay rewritten Query, got {other:?}"),
        }
    }

    #[test]
    fn parse_show_create_database_rewrite() {
        let stmts = parse("SHOW CREATE DATABASE rusql").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW CREATE DATABASE query, got {other:?}"),
        }
        let stmts = parse("SHOW CREATE SCHEMA `app_db`").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW CREATE SCHEMA query, got {other:?}"),
        }
        assert!(parse_show_create_database("SHOW CREATE TABLE users").is_none());
        assert!(parse_show_create_database("SHOW CREATE DATABASE IF NOT EXISTS rusql").is_none());
        let table = parse("SHOW CREATE TABLE users").unwrap();
        match &table[0] {
            Statement::ShowCreate { .. } => {}
            other => panic!("SHOW CREATE TABLE must stay ShowCreate, got {other:?}"),
        }
        let warnings = parse("SHOW WARNINGS").unwrap();
        match &warnings[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW WARNINGS must stay rewritten Query, got {other:?}"),
        }
    }

    #[test]
    fn parse_show_triggers_rewrite() {
        let stmts = parse("SHOW TRIGGERS").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW TRIGGERS query, got {other:?}"),
        }
        let stmts = parse("SHOW TRIGGERS LIKE 'tr%'").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW TRIGGERS LIKE query, got {other:?}"),
        }
        let stmts = parse("SHOW TRIGGERS FROM rusql").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW TRIGGERS FROM query, got {other:?}"),
        }
        assert!(parse_show_triggers("SHOW CREATE TRIGGER t").is_none());
        assert!(parse_show_triggers("SHOW CREATE VIEW v").is_none());
        assert!(parse_show_triggers("SHOW CREATE TABLE users").is_none());
        assert!(parse_show_triggers("SHOW CREATE DATABASE rusql").is_none());
        let view = parse("SHOW CREATE VIEW v_ids").unwrap();
        match &view[0] {
            Statement::ShowCreate { obj_type, .. } => {
                assert_eq!(*obj_type, ShowCreateObject::View);
            }
            other => panic!("SHOW CREATE VIEW must stay ShowCreate View, got {other:?}"),
        }
        let table = parse("SHOW CREATE TABLE users").unwrap();
        match &table[0] {
            Statement::ShowCreate { obj_type, .. } => {
                assert_eq!(*obj_type, ShowCreateObject::Table);
            }
            other => panic!("SHOW CREATE TABLE must stay ShowCreate Table, got {other:?}"),
        }
        let db = parse("SHOW CREATE DATABASE rusql").unwrap();
        match &db[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW CREATE DATABASE must stay rewritten Query, got {other:?}"),
        }
    }

    #[test]
    fn parse_show_procedure_status_rewrite() {
        let stmts = parse("SHOW PROCEDURE STATUS").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW PROCEDURE STATUS query, got {other:?}"),
        }
        let stmts = parse("SHOW PROCEDURE STATUS LIKE 'p%'").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW PROCEDURE STATUS LIKE query, got {other:?}"),
        }
        assert!(parse_show_procedure_status("SHOW CREATE PROCEDURE p").is_none());
        assert!(parse_show_procedure_status("SHOW FUNCTION STATUS").is_none());
        assert!(parse_show_procedure_status("SHOW STATUS").is_none());
        let create = parse("SHOW CREATE PROCEDURE p").unwrap();
        match &create[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW CREATE PROCEDURE must stay rewritten Query, got {other:?}"),
        }
        let function = parse("SHOW CREATE FUNCTION f").unwrap();
        match &function[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW CREATE FUNCTION must stay rewritten Query, got {other:?}"),
        }
        let trigger = parse("SHOW CREATE TRIGGER tr_src").unwrap();
        match &trigger[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW CREATE TRIGGER must stay rewritten Query, got {other:?}"),
        }
    }

    #[test]
    fn parse_show_function_status_rewrite() {
        let stmts = parse("SHOW FUNCTION STATUS").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW FUNCTION STATUS query, got {other:?}"),
        }
        let stmts = parse("SHOW FUNCTION STATUS LIKE 'f%'").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW FUNCTION STATUS LIKE query, got {other:?}"),
        }
        assert!(parse_show_function_status("SHOW CREATE FUNCTION f").is_none());
        assert!(parse_show_function_status("SHOW PROCEDURE STATUS").is_none());
        assert!(parse_show_function_status("SHOW STATUS").is_none());
        let procedure_status = parse("SHOW PROCEDURE STATUS").unwrap();
        match &procedure_status[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW PROCEDURE STATUS must stay rewritten Query, got {other:?}"),
        }
        let create = parse("SHOW CREATE FUNCTION f").unwrap();
        match &create[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW CREATE FUNCTION must stay rewritten Query, got {other:?}"),
        }
        let procedure = parse("SHOW CREATE PROCEDURE p").unwrap();
        match &procedure[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW CREATE PROCEDURE must stay rewritten Query, got {other:?}"),
        }
    }

    #[test]
    fn parse_show_create_user_rewrite() {
        let stmts = parse("SHOW CREATE USER 'app'@'%'").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW CREATE USER query, got {other:?}"),
        }
        assert!(parse_show_create_user("SHOW CREATE FUNCTION f").is_none());
        assert!(parse_show_create_user("SHOW FUNCTION STATUS").is_none());
        assert!(parse_show_create_user("SHOW PROCEDURE STATUS").is_none());
        let function_status = parse("SHOW FUNCTION STATUS").unwrap();
        match &function_status[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW FUNCTION STATUS must stay rewritten Query, got {other:?}"),
        }
        let procedure_status = parse("SHOW PROCEDURE STATUS").unwrap();
        match &procedure_status[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW PROCEDURE STATUS must stay rewritten Query, got {other:?}"),
        }
        let function = parse("SHOW CREATE FUNCTION f").unwrap();
        match &function[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW CREATE FUNCTION must stay rewritten Query, got {other:?}"),
        }
        let current = parse_for_session("SHOW CREATE USER", "app", "%").unwrap();
        match &current[0] {
            Statement::Query(_) => {}
            other => panic!("expected session SHOW CREATE USER query, got {other:?}"),
        }
    }

    #[test]
    fn parse_show_create_event_rewrite() {
        let stmts = parse("SHOW CREATE EVENT e").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW CREATE EVENT query, got {other:?}"),
        }
        let stmts = parse("SHOW CREATE EVENT rusql.`e`").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => {
                panic!("expected rewritten qualified SHOW CREATE EVENT query, got {other:?}")
            }
        }
        assert!(parse_show_create_event("SHOW CREATE USER 'app'@'%'").is_none());
        assert!(parse_show_create_event("SHOW FUNCTION STATUS").is_none());
        assert!(parse_show_create_event("SHOW PROCEDURE STATUS").is_none());
        let user = parse("SHOW CREATE USER 'app'@'%'").unwrap();
        match &user[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW CREATE USER must stay rewritten Query, got {other:?}"),
        }
        let function_status = parse("SHOW FUNCTION STATUS").unwrap();
        match &function_status[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW FUNCTION STATUS must stay rewritten Query, got {other:?}"),
        }
        let procedure_status = parse("SHOW PROCEDURE STATUS").unwrap();
        match &procedure_status[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW PROCEDURE STATUS must stay rewritten Query, got {other:?}"),
        }
    }

    #[test]
    fn parse_show_events_rewrite() {
        let stmts = parse("SHOW EVENTS").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW EVENTS query, got {other:?}"),
        }
        let stmts = parse("SHOW EVENTS FROM rusql LIKE 'e%'").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW EVENTS FROM/LIKE query, got {other:?}"),
        }
        assert!(parse_show_events("SHOW CREATE EVENT e").is_none());
        assert!(parse_show_events("SHOW CREATE USER 'app'@'%'").is_none());
        assert!(parse_show_events("SHOW FUNCTION STATUS").is_none());
        let create_event = parse("SHOW CREATE EVENT e").unwrap();
        match &create_event[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW CREATE EVENT must stay rewritten Query, got {other:?}"),
        }
        let user = parse("SHOW CREATE USER 'app'@'%'").unwrap();
        match &user[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW CREATE USER must stay rewritten Query, got {other:?}"),
        }
        let function_status = parse("SHOW FUNCTION STATUS").unwrap();
        match &function_status[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW FUNCTION STATUS must stay rewritten Query, got {other:?}"),
        }
    }

    #[test]
    fn parse_show_create_trigger_rewrite() {
        let stmts = parse("SHOW CREATE TRIGGER tr_src").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW CREATE TRIGGER query, got {other:?}"),
        }
        let stmts = parse("SHOW CREATE TRIGGER rusql.`tr_src`").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => {
                panic!("expected rewritten qualified SHOW CREATE TRIGGER query, got {other:?}")
            }
        }
        assert!(parse_show_create_trigger("SHOW CREATE TABLE users").is_none());
        assert!(parse_show_create_trigger("SHOW CREATE VIEW v").is_none());
        assert!(parse_show_create_trigger("SHOW CREATE DATABASE rusql").is_none());
        assert!(parse_show_create_trigger("SHOW TRIGGERS").is_none());
        let view = parse("SHOW CREATE VIEW v_ids").unwrap();
        match &view[0] {
            Statement::ShowCreate { obj_type, .. } => {
                assert_eq!(*obj_type, ShowCreateObject::View);
            }
            other => panic!("SHOW CREATE VIEW must stay ShowCreate View, got {other:?}"),
        }
        let table = parse("SHOW CREATE TABLE users").unwrap();
        match &table[0] {
            Statement::ShowCreate { obj_type, .. } => {
                assert_eq!(*obj_type, ShowCreateObject::Table);
            }
            other => panic!("SHOW CREATE TABLE must stay ShowCreate Table, got {other:?}"),
        }
        let triggers = parse("SHOW TRIGGERS").unwrap();
        match &triggers[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW TRIGGERS must stay rewritten Query, got {other:?}"),
        }
    }

    #[test]
    fn parse_show_create_procedure_rewrite() {
        let stmts = parse("SHOW CREATE PROCEDURE p").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW CREATE PROCEDURE query, got {other:?}"),
        }
        let stmts = parse("SHOW CREATE PROCEDURE rusql.`p`").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => {
                panic!("expected rewritten qualified SHOW CREATE PROCEDURE query, got {other:?}")
            }
        }
        assert!(parse_show_create_procedure("SHOW CREATE TABLE users").is_none());
        assert!(parse_show_create_procedure("SHOW CREATE VIEW v").is_none());
        assert!(parse_show_create_procedure("SHOW CREATE TRIGGER t").is_none());
        assert!(parse_show_create_procedure("SHOW CREATE FUNCTION f").is_none());
        let function = parse("SHOW CREATE FUNCTION f").unwrap();
        match &function[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW CREATE FUNCTION must be rewritten Query, got {other:?}"),
        }
        let trigger = parse("SHOW CREATE TRIGGER tr_src").unwrap();
        match &trigger[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW CREATE TRIGGER must stay rewritten Query, got {other:?}"),
        }
        let view = parse("SHOW CREATE VIEW v_ids").unwrap();
        match &view[0] {
            Statement::ShowCreate { obj_type, .. } => {
                assert_eq!(*obj_type, ShowCreateObject::View);
            }
            other => panic!("SHOW CREATE VIEW must stay ShowCreate View, got {other:?}"),
        }
    }

    #[test]
    fn parse_show_create_function_rewrite() {
        let stmts = parse("SHOW CREATE FUNCTION f").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected rewritten SHOW CREATE FUNCTION query, got {other:?}"),
        }
        let stmts = parse("SHOW CREATE FUNCTION rusql.`f`").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => {
                panic!("expected rewritten qualified SHOW CREATE FUNCTION query, got {other:?}")
            }
        }
        assert!(parse_show_create_function("SHOW CREATE TABLE users").is_none());
        assert!(parse_show_create_function("SHOW CREATE VIEW v").is_none());
        assert!(parse_show_create_function("SHOW CREATE TRIGGER t").is_none());
        assert!(parse_show_create_function("SHOW CREATE PROCEDURE p").is_none());
        let procedure = parse("SHOW CREATE PROCEDURE p").unwrap();
        match &procedure[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW CREATE PROCEDURE must stay rewritten Query, got {other:?}"),
        }
        let trigger = parse("SHOW CREATE TRIGGER tr_src").unwrap();
        match &trigger[0] {
            Statement::Query(_) => {}
            other => panic!("SHOW CREATE TRIGGER must stay rewritten Query, got {other:?}"),
        }
        let view = parse("SHOW CREATE VIEW v_ids").unwrap();
        match &view[0] {
            Statement::ShowCreate { obj_type, .. } => {
                assert_eq!(*obj_type, ShowCreateObject::View);
            }
            other => panic!("SHOW CREATE VIEW must stay ShowCreate View, got {other:?}"),
        }
    }

    #[test]
    fn parse_show_status() {
        let stmts = parse("SHOW STATUS").unwrap();
        match &stmts[0] {
            Statement::ShowStatus {
                filter: None,
                session: false,
                global: false,
            } => {}
            other => panic!("expected SHOW STATUS, got {other:?}"),
        }

        let stmts = parse("SHOW SESSION STATUS").unwrap();
        match &stmts[0] {
            Statement::ShowStatus {
                session: true,
                global: false,
                ..
            } => {}
            other => panic!("expected SHOW SESSION STATUS, got {other:?}"),
        }

        let stmts = parse("SHOW GLOBAL STATUS").unwrap();
        match &stmts[0] {
            Statement::ShowStatus {
                global: true,
                session: false,
                ..
            } => {}
            other => panic!("expected SHOW GLOBAL STATUS, got {other:?}"),
        }

        let stmts = parse("SHOW STATUS LIKE 'Threads%'").unwrap();
        match &stmts[0] {
            Statement::ShowStatus {
                filter: Some(ShowStatementFilter::Like(pattern)),
                ..
            } => assert_eq!(pattern, "Threads%"),
            other => panic!("expected SHOW STATUS LIKE, got {other:?}"),
        }
    }

    #[test]
    fn parse_set_session_and_global() {
        for sql in [
            "SET @@autocommit = 0",
            "SET @@session.autocommit = 1",
            "SET SESSION autocommit = 1",
            "SET autocommit = 0",
        ] {
            let stmts = parse(sql).unwrap();
            match &stmts[0] {
                Statement::SetVariable { .. } => {}
                other => panic!("expected SET variable for {sql}, got {other:?}"),
            }
        }

        let stmts = parse("SET GLOBAL autocommit = 0").unwrap();
        match &stmts[0] {
            Statement::SetVariable { variables, .. } => {
                let rendered = variables.to_string();
                assert!(
                    rendered.to_ascii_lowercase().contains("global"),
                    "SET GLOBAL should parse as @@global, got {rendered}"
                );
            }
            other => panic!("expected SET GLOBAL as SetVariable, got {other:?}"),
        }

        let stmts = parse("SET NAMES utf8mb4").unwrap();
        match &stmts[0] {
            Statement::SetNames { .. } => {}
            other => panic!("expected SET NAMES, got {other:?}"),
        }

        let stmts = parse("SET NAMES DEFAULT").unwrap();
        match &stmts[0] {
            Statement::SetNamesDefault {} => {}
            other => panic!("expected SET NAMES DEFAULT, got {other:?}"),
        }

        for sql in ["SET CHARACTER SET utf8mb4", "SET CHARSET utf8mb4"] {
            let stmts = parse(sql).unwrap();
            match &stmts[0] {
                Statement::SetNames { charset_name, .. } => {
                    assert_eq!(charset_name.to_ascii_lowercase(), "utf8mb4");
                }
                other => panic!("expected SET NAMES alias for {sql}, got {other:?}"),
            }
        }
    }

    #[test]
    fn parse_set_transaction_isolation() {
        for sql in [
            "SET TRANSACTION ISOLATION LEVEL READ COMMITTED",
            "SET SESSION TRANSACTION ISOLATION LEVEL REPEATABLE READ",
            "SET TRANSACTION ISOLATION LEVEL SERIALIZABLE",
            "SET TRANSACTION ISOLATION LEVEL READ UNCOMMITTED",
        ] {
            let stmts = parse(sql).unwrap();
            match &stmts[0] {
                Statement::SetTransaction { .. } => {}
                other => panic!("expected SET TRANSACTION for {sql}, got {other:?}"),
            }
        }

        let stmts = parse("SET GLOBAL TRANSACTION ISOLATION LEVEL READ COMMITTED").unwrap();
        match &stmts[0] {
            Statement::SetVariable { variables, .. } => {
                let rendered = variables.to_string();
                assert!(
                    rendered.to_ascii_lowercase().contains("global"),
                    "SET GLOBAL TRANSACTION should parse as @@global, got {rendered}"
                );
            }
            other => panic!("expected SET GLOBAL TRANSACTION as SetVariable, got {other:?}"),
        }
    }

    #[test]
    fn parse_set_user_variable() {
        let stmts = parse("SET @foo = 1").unwrap();
        match &stmts[0] {
            Statement::SetVariable { variables, .. } => {
                assert!(
                    variables.to_string().contains("@foo") || variables.to_string().contains("foo"),
                    "expected @foo, got {variables}"
                );
            }
            other => panic!("expected SET @foo, got {other:?}"),
        }

        let stmts = parse("SET @foo = 1, @bar = 2").unwrap();
        assert_eq!(stmts.len(), 1);
        match &stmts[0] {
            Statement::SetVariable {
                variables, value, ..
            } => {
                assert_eq!(variables.len(), 2);
                assert_eq!(value.len(), 2);
            }
            other => panic!("expected multi SET, got {other:?}"),
        }

        let stmts = parse("SET @foo := 2").unwrap();
        match &stmts[0] {
            Statement::SetVariable { variables, .. } => {
                assert!(
                    variables.to_string().contains("@foo") || variables.to_string().contains("foo"),
                    "expected @foo, got {variables}"
                );
            }
            other => panic!("expected SET @foo :=, got {other:?}"),
        }
    }

    #[test]
    fn parse_select_user_var_assign() {
        let stmts = parse("SELECT @foo := 1").unwrap();
        match &stmts[0] {
            Statement::Query(_) => {}
            other => panic!("expected Query for SELECT @foo := 1, got {other:?}"),
        }
    }

    #[test]
    fn parse_sql_calc_found_rows() {
        let stmts = parse("SELECT SQL_CALC_FOUND_ROWS id FROM t LIMIT 1").unwrap();
        match &stmts[0] {
            Statement::Query(q) => {
                assert!(q.with.is_some());
            }
            other => panic!("expected Query, got {other:?}"),
        }
    }

    #[test]
    fn parse_select_for_update_and_share() {
        use sqlparser::ast::{LockType, NonBlock};

        for sql in [
            "SELECT id FROM t FOR UPDATE",
            "SELECT id FROM t FOR SHARE",
            "SELECT id FROM t LOCK IN SHARE MODE",
            "SELECT id FROM t FOR UPDATE NOWAIT",
            "SELECT id FROM t FOR UPDATE SKIP LOCKED",
            "SELECT id FROM t FOR SHARE NOWAIT",
            "SELECT id FROM t FOR SHARE SKIP LOCKED",
        ] {
            let stmts = parse(sql).unwrap();
            match &stmts[0] {
                Statement::Query(q) => {
                    assert_eq!(q.locks.len(), 1, "expected one lock clause for {sql}");
                }
                other => panic!("expected Query for {sql}, got {other:?}"),
            }
        }

        match &parse("SELECT id FROM t FOR UPDATE").unwrap()[0] {
            Statement::Query(q) => {
                assert_eq!(q.locks[0].lock_type, LockType::Update);
                assert!(q.locks[0].nonblock.is_none());
            }
            other => panic!("expected FOR UPDATE, got {other:?}"),
        }
        match &parse("SELECT id FROM t FOR SHARE").unwrap()[0] {
            Statement::Query(q) => {
                assert_eq!(q.locks[0].lock_type, LockType::Share);
            }
            other => panic!("expected FOR SHARE, got {other:?}"),
        }
        match &parse("SELECT id FROM t LOCK IN SHARE MODE").unwrap()[0] {
            Statement::Query(q) => {
                assert_eq!(q.locks[0].lock_type, LockType::Share);
            }
            other => panic!("expected LOCK IN SHARE MODE as FOR SHARE, got {other:?}"),
        }
        match &parse("SELECT id FROM t FOR UPDATE NOWAIT").unwrap()[0] {
            Statement::Query(q) => {
                assert_eq!(q.locks[0].nonblock, Some(NonBlock::Nowait));
            }
            other => panic!("expected NOWAIT, got {other:?}"),
        }
        match &parse("SELECT id FROM t FOR UPDATE SKIP LOCKED").unwrap()[0] {
            Statement::Query(q) => {
                assert_eq!(q.locks[0].nonblock, Some(NonBlock::SkipLocked));
            }
            other => panic!("expected SKIP LOCKED, got {other:?}"),
        }
    }

    #[test]
    fn parse_create_database_charset_rewrites_to_location() {
        let stmts =
            parse("CREATE DATABASE gap_cs CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci")
                .unwrap();
        match &stmts[0] {
            Statement::CreateDatabase {
                db_name,
                location,
                if_not_exists,
                ..
            } => {
                assert_eq!(db_name.0.last().unwrap().value, "gap_cs");
                assert!(!*if_not_exists);
                let loc = location.as_deref().expect("encoded LOCATION");
                assert!(loc.starts_with(CREATE_DATABASE_META_PREFIX));
                let (cs, col) = decode_create_database_location(Some(loc));
                assert_eq!(cs.as_deref(), Some("utf8mb4"));
                assert_eq!(col.as_deref(), Some("utf8mb4_unicode_ci"));
            }
            other => panic!("expected CreateDatabase, got {other:?}"),
        }

        let plain = parse("CREATE DATABASE app_db").unwrap();
        match &plain[0] {
            Statement::CreateDatabase {
                db_name, location, ..
            } => {
                assert_eq!(db_name.0.last().unwrap().value, "app_db");
                assert_eq!(location.as_deref(), None);
            }
            other => panic!("plain CREATE DATABASE must stay CreateDatabase, got {other:?}"),
        }
    }

    #[test]
    fn parse_prepare_from_execute_deallocate() {
        let stmts = parse("PREPARE gap_stmt FROM 'SELECT 1'").unwrap();
        match &stmts[0] {
            Statement::Prepare {
                name, statement, ..
            } => {
                assert_eq!(name.value, "gap_stmt");
                assert!(matches!(statement.as_ref(), Statement::Query(_)));
            }
            other => panic!("expected Prepare, got {other:?}"),
        }
        let exec = parse("EXECUTE gap_stmt").unwrap();
        assert!(matches!(exec[0], Statement::Execute { .. }));
        let drop = parse("DROP PREPARE gap_stmt").unwrap();
        match &drop[0] {
            Statement::Deallocate { name, prepare } => {
                assert_eq!(name.value, "gap_stmt");
                assert!(*prepare);
            }
            other => panic!("expected Deallocate, got {other:?}"),
        }
        let dealloc = parse("DEALLOCATE PREPARE gap_stmt").unwrap();
        assert!(matches!(dealloc[0], Statement::Deallocate { .. }));
        let batched = parse("PREPARE gap_stmt FROM 'SELECT 1'; EXECUTE gap_stmt").unwrap();
        assert_eq!(batched.len(), 2);
        assert!(
            parse("PREPARE gap_stmt FROM @sql").is_err(),
            "PREPARE … FROM @var is out of scope"
        );
    }

    #[test]
    fn parse_lock_tables_and_unlock() {
        use sqlparser::ast::{LockTableType, Statement};
        match &parse("LOCK TABLES gap_lt READ, gap_lt2 WRITE").unwrap()[0] {
            Statement::LockTables { tables } => {
                assert_eq!(tables.len(), 2);
                assert!(matches!(tables[0].lock_type, LockTableType::Read { .. }));
                assert!(matches!(tables[1].lock_type, LockTableType::Write { .. }));
            }
            other => panic!("expected LockTables, got {other:?}"),
        }
        assert!(matches!(
            parse("UNLOCK TABLES").unwrap()[0],
            Statement::UnlockTables
        ));
    }

    #[test]
    fn parse_savepoint_rollback_to_release() {
        match &parse("SAVEPOINT gap_sp1").unwrap()[0] {
            Statement::Savepoint { name } => assert_eq!(name.value, "gap_sp1"),
            other => panic!("expected Savepoint, got {other:?}"),
        }
        match &parse("ROLLBACK TO SAVEPOINT gap_sp1").unwrap()[0] {
            Statement::Rollback {
                savepoint: Some(name),
                ..
            } => assert_eq!(name.value, "gap_sp1"),
            other => panic!("expected ROLLBACK TO SAVEPOINT, got {other:?}"),
        }
        match &parse("ROLLBACK TO gap_sp1").unwrap()[0] {
            Statement::Rollback {
                savepoint: Some(name),
                ..
            } => assert_eq!(name.value, "gap_sp1"),
            other => panic!("expected ROLLBACK TO name, got {other:?}"),
        }
        match &parse("RELEASE SAVEPOINT gap_sp1").unwrap()[0] {
            Statement::ReleaseSavepoint { name } => assert_eq!(name.value, "gap_sp1"),
            other => panic!("expected ReleaseSavepoint, got {other:?}"),
        }
        match &parse("ROLLBACK").unwrap()[0] {
            Statement::Rollback {
                savepoint: None, ..
            } => {}
            other => panic!("plain ROLLBACK must stay full rollback, got {other:?}"),
        }
    }

    #[test]
    fn parse_convert_charset() {
        use sqlparser::ast::{Expr, SelectItem, SetExpr, Statement};
        let sql = "SELECT CONVERT('abc' USING utf8mb4)";
        for stmts in [
            parse(sql).unwrap(),
            parse_for_session(sql, "root", "localhost").unwrap(),
        ] {
            match &stmts[0] {
                Statement::Query(q) => {
                    let SetExpr::Select(select) = q.body.as_ref() else {
                        panic!("expected select");
                    };
                    assert!(select.from.is_empty(), "unexpected FROM: {:?}", select.from);
                    let SelectItem::UnnamedExpr(Expr::Convert { charset, .. }) =
                        &select.projection[0]
                    else {
                        panic!("expected CONVERT USING, got {:?}", select.projection[0]);
                    };
                    assert!(charset.is_some());
                }
                other => panic!("expected query, got {other:?}"),
            }
        }
    }

    #[test]
    fn parse_cast_char_character_set_and_unsigned() {
        use sqlparser::ast::{DataType, Expr, SelectItem, SetExpr, Statement};
        let sql = "SELECT CAST(UPPER('a') AS CHAR CHARACTER SET utf8) AS \"detail\", CAST(1 AS UNSIGNED), CAST('b' AS CHAR)";
        let stmts = parse(sql).unwrap();
        let Statement::Query(q) = &stmts[0] else {
            panic!("expected query");
        };
        let SetExpr::Select(select) = q.body.as_ref() else {
            panic!("expected select");
        };
        match &select.projection[0] {
            SelectItem::ExprWithAlias {
                expr: Expr::Convert { charset, .. },
                alias,
            } => {
                assert_eq!(alias.value, "detail");
                let name = charset
                    .as_ref()
                    .unwrap()
                    .0
                    .iter()
                    .map(|id| id.value.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                assert!(name.eq_ignore_ascii_case("utf8"));
            }
            other => panic!("expected CONVERT charset cast, got {other:?}"),
        }
        match &select.projection[1] {
            SelectItem::UnnamedExpr(Expr::Cast { data_type, .. }) => {
                assert!(matches!(
                    data_type,
                    DataType::UnsignedBigInt(_) | DataType::Custom(_, _)
                ));
            }
            other => panic!("expected CAST AS BIGINT UNSIGNED, got {other:?}"),
        }
        match &select.projection[2] {
            SelectItem::UnnamedExpr(Expr::Cast {
                data_type: DataType::Char(_),
                ..
            }) => {}
            other => panic!("plain CAST AS CHAR must stay a cast, got {other:?}"),
        }
    }
}
