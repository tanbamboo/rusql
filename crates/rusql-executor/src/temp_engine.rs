//! Session-scoped `CREATE TEMPORARY TABLE` (M206).

use rusql_core::{table_storage_key, Session, TableMeta};
use rusql_storage::StorageEngine;
use sqlparser::ast::CreateTable;

use crate::info_schema;
use crate::{ExecError, QueryResult};

pub(crate) fn execute_temporary_table<E: StorageEngine>(
    engine: &mut E,
    session: &mut Session,
    create: &CreateTable,
    mut meta: TableMeta,
    unique_names: Vec<String>,
) -> Result<QueryResult, ExecError> {
    let requested = create
        .engine
        .as_ref()
        .map(|table_engine| table_engine.name.clone());
    if let Some(name) = &requested {
        let allowed = name.eq_ignore_ascii_case("InnoDB") || name.eq_ignore_ascii_case("MEMORY");
        if !allowed {
            return Err(ExecError::Mysql {
                code: 1286,
                message: rusql_i18n::messages::sql_unknown_storage_engine(name),
            });
        }
    }
    let display = requested.unwrap_or_else(|| "InnoDB".into());
    let user_key = table_storage_key(&meta.schema, &meta.name);
    if create.if_not_exists && session.temporary_keys.contains_key(&user_key) {
        let _ = rusql_sql::take_pending_functional_indexes();
        return Ok(QueryResult::Ok { rows_affected: 0 });
    }
    let temp_schema = format!("__rusql_tmp_{}", session.id);
    let _ = engine.create_ephemeral_database(&temp_schema);
    meta.schema = temp_schema;
    meta.temporary = true;
    meta.engine_name = Some(if display.eq_ignore_ascii_case("MEMORY") {
        "MEMORY".into()
    } else {
        "InnoDB".into()
    });
    let ephemeral_key = table_storage_key(&meta.schema, &meta.name);
    engine.create_ephemeral_table(meta.clone())?;
    session.catalog.create_table(meta);
    session
        .temporary_keys
        .insert(user_key, ephemeral_key.clone());
    info_schema::set_unique_constraints(&ephemeral_key, unique_names);
    for pending in rusql_sql::take_pending_functional_indexes() {
        crate::functional_index::create_pending_functional_index(engine, &ephemeral_key, &pending)?;
    }
    Ok(QueryResult::Ok { rows_affected: 0 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap_executor;
    use rusql_planner::plan;
    use rusql_sql::parse;

    fn run(
        exec: &mut crate::Executor<rusql_storage::HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) {
        let plans = plan(session, parse(sql).unwrap());
        exec.execute(session, &plans, None).unwrap();
    }

    #[test]
    fn temp_engine_memory_is_session_scoped_and_unknown_engine_errors() {
        let mut session = Session::new(7, "root");
        let mut exec = heap_executor();
        run(
            &mut exec,
            &mut session,
            "CREATE TEMPORARY TABLE mem (id INT) ENGINE=MEMORY",
        );
        run(&mut exec, &mut session, "INSERT INTO mem VALUES (1)");
        let plans = plan(&session, parse("SELECT id FROM mem").unwrap());
        let rows = exec.execute(&mut session, &plans, None).unwrap();
        match &rows[0] {
            QueryResult::Rows { rows, .. } => assert_eq!(rows, &vec![vec!["1".to_string()]]),
            other => panic!("select: {other:?}"),
        }
        let plans = plan(&session, parse("SHOW CREATE TABLE mem").unwrap());
        let shown = exec.execute(&mut session, &plans, None).unwrap();
        match &shown[0] {
            QueryResult::Rows { rows, .. } => assert!(rows[0][1].contains("ENGINE=MEMORY")),
            other => panic!("show create: {other:?}"),
        }
        let plans = plan(&session, parse("SHOW TABLE STATUS LIKE 'mem'").unwrap());
        let status = exec.execute(&mut session, &plans, None).unwrap();
        match &status[0] {
            QueryResult::Rows { rows, .. } => {
                assert_eq!(rows[0][0], "mem");
                assert_eq!(rows[0][1], "MEMORY");
            }
            other => panic!("status: {other:?}"),
        }

        let bad = plan(
            &session,
            parse("CREATE TABLE t (id INT) ENGINE=foo").unwrap(),
        );
        let err = exec.execute(&mut session, &bad, None).unwrap_err();
        match err {
            ExecError::Mysql { code, .. } => assert_eq!(code, 1286),
            other => panic!("engine=foo: {other:?}"),
        }

        run(
            &mut exec,
            &mut session,
            "CREATE TEMPORARY TABLE inn (id INT) ENGINE=InnoDB",
        );
        let plans = plan(&session, parse("SHOW CREATE TABLE inn").unwrap());
        let shown = exec.execute(&mut session, &plans, None).unwrap();
        match &shown[0] {
            QueryResult::Rows { rows, .. } => assert!(rows[0][1].contains("ENGINE=InnoDB")),
            other => panic!("innodb temp: {other:?}"),
        }

        let mut other = Session::new(8, "root");
        let hidden = plan(&other, parse("SELECT id FROM mem").unwrap());
        let missing = exec.execute(&mut other, &hidden, None);
        assert!(missing.is_err(), "another session must not see the table");

        let _ = exec.engine.drop_ephemeral_database("__rusql_tmp_7");
        session.temporary_keys.clear();
        let after = plan(&session, parse("SELECT id FROM mem").unwrap());
        let gone = exec.execute(&mut session, &after, None);
        assert!(gone.is_err(), "dropped ephemeral schema removes the table");
    }
}
