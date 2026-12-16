//! M202: INSTALL/UNINSTALL PLUGIN is an error, and mysql.plugin is not invented.

use rusql_core::Session;
use rusql_executor::{heap_executor, ExecError};
use rusql_planner::plan;
use rusql_sql::parse;

#[test]
fn install_plugin_is_an_error_not_ok() {
    for sql in [
        "INSTALL PLUGIN auth_test SONAME 'auth_test.so'",
        "UNINSTALL PLUGIN auth_test",
    ] {
        let err = parse(sql).expect_err("plugin statements must not parse as success");
        assert!(
            err.to_string().contains("does not load plugins"),
            "{sql} -> {err}"
        );
    }
}

#[test]
fn install_plugin_mysql_plugin_table_stays_missing() {
    let mut session = Session::new(1, "root");
    let mut exec = heap_executor();
    let parsed = parse("SELECT * FROM mysql.plugin").expect("select parses");
    let plans = plan(&session, parsed);
    match exec.execute(&mut session, &plans, None) {
        Err(ExecError::Storage(err)) => {
            let message = err.to_string();
            assert!(
                message.contains("plugin") && message.contains("doesn't exist"),
                "server maps this storage error to errno 1146, got {message}"
            );
        }
        other => panic!("expected a missing-table error, got {other:?}"),
    }
}
