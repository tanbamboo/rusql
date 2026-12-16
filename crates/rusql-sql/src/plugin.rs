//! `INSTALL PLUGIN` / `UNINSTALL PLUGIN` — documented reject (M202).

use crate::SqlError;

/// If `sql` is `INSTALL PLUGIN` or `UNINSTALL PLUGIN`, return a documented parse error.
///
/// rusql does not `dlopen` Oracle or community plugins. The statement must not
/// return an OK packet that pretends a plugin loaded.
pub fn try_reject_plugin(sql: &str) -> Option<SqlError> {
    let trimmed = sql.trim().trim_end_matches(';').trim();
    if trimmed.is_empty() {
        return None;
    }
    if starts_with_plugin_stmt(trimmed, "INSTALL PLUGIN")
        || starts_with_plugin_stmt(trimmed, "UNINSTALL PLUGIN")
    {
        return Some(SqlError::Parse(
            rusql_i18n::messages::sql_plugin_not_supported(),
        ));
    }
    None
}

fn starts_with_plugin_stmt(sql: &str, keyword: &str) -> bool {
    let upper = sql.to_ascii_uppercase();
    if !upper.starts_with(keyword) {
        return false;
    }
    match sql[keyword.len()..].chars().next() {
        None => true,
        Some(c) => !c.is_ascii_alphanumeric() && c != '_',
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    #[test]
    fn install_plugin_rejected() {
        for sql in [
            "INSTALL PLUGIN auth_test SONAME 'auth_test.so'",
            "UNINSTALL PLUGIN auth_test",
            "  install plugin clone soname 'mysql_clone.so';",
        ] {
            let err = try_reject_plugin(sql).expect("must reject plugin statement");
            let text = err.to_string();
            assert!(
                text.contains("does not load plugins"),
                "unexpected message: {text}"
            );
            assert!(parse(sql).is_err(), "parse must not accept {sql}");
        }
    }

    #[test]
    fn plugin_reject_ignores_other_statements() {
        assert!(try_reject_plugin("SELECT 1").is_none());
        assert!(try_reject_plugin("CREATE TABLE t (id INT)").is_none());
        assert!(try_reject_plugin("INSTALL COMPONENT 'file://component'").is_none());
    }
}
