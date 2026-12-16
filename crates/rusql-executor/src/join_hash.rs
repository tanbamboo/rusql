//! In-memory hash equijoin (M205). Same row order as the nested loop: left row order,
//! and matching right rows in the order they were scanned. No grace-hash spill.

use std::collections::HashMap;

use rusql_storage::Row;

use crate::{ExecError, JoinKey, JoinSide};

pub(crate) fn hash_inner_join(
    left: &JoinSide,
    left_rows: Vec<Row>,
    right: &JoinSide,
    right_rows: Vec<Row>,
    key: &JoinKey,
) -> Result<(Vec<String>, Vec<Row>), ExecError> {
    let (left_col, right_col) = if side_matches(left, &key.left_qualifier)
        && side_matches(right, &key.right_qualifier)
    {
        (&key.left_col, &key.right_col)
    } else if side_matches(left, &key.right_qualifier) && side_matches(right, &key.left_qualifier) {
        (&key.right_col, &key.left_col)
    } else {
        return Err(ExecError::Message(
            "JOIN ON qualifiers do not match FROM tables".into(),
        ));
    };
    let left_idx = column_index(left, left_col)?;
    let right_idx = column_index(right, right_col)?;

    let mut buckets: HashMap<String, Vec<Row>> = HashMap::new();
    for row in &right_rows {
        let value = row.get(right_idx).cloned().unwrap_or_default();
        buckets.entry(value).or_default().push(row.clone());
    }

    let mut combined_columns = left.columns.clone();
    combined_columns.extend(right.columns.clone());
    let mut out = Vec::new();
    for left_row in left_rows {
        let value = left_row.get(left_idx).cloned().unwrap_or_default();
        let Some(matches) = buckets.get(&value) else {
            continue;
        };
        for right_row in matches {
            let mut row = left_row.clone();
            row.extend(right_row.clone());
            out.push(row);
        }
    }
    Ok((combined_columns, out))
}

fn side_matches(side: &JoinSide, qualifier: &str) -> bool {
    side.alias.eq_ignore_ascii_case(qualifier) || side.table_name.eq_ignore_ascii_case(qualifier)
}

fn column_index(side: &JoinSide, column: &str) -> Result<usize, ExecError> {
    side.columns
        .iter()
        .position(|name| name.eq_ignore_ascii_case(column))
        .ok_or_else(|| ExecError::Message(format!("unknown column '{column}'")))
}

#[cfg(test)]
mod tests {
    use rusql_storage::StorageEngine;
    use sqlparser::ast::{JoinConstraint, JoinOperator, SetExpr, Statement};

    use crate::{
        heap_executor, join_side_from_factor, nested_loop_join, parse_join_on_eq, JoinKind,
        QueryResult,
    };
    use rusql_core::Session;
    use rusql_planner::plan;
    use rusql_sql::parse;

    fn run(
        exec: &mut crate::Executor<rusql_storage::HeapEngine>,
        session: &mut Session,
        sql: &str,
    ) -> QueryResult {
        let stmts = parse(sql).unwrap();
        let plans = plan(session, stmts);
        exec.execute(session, &plans, None)
            .unwrap_or_else(|err| panic!("{sql}: {err}"))
            .pop()
            .unwrap()
    }

    #[test]
    fn hash_join_matches_nested_loop_and_explain_says_so() {
        let mut session = Session::new(1, "root");
        let mut exec = heap_executor();
        run(&mut exec, &mut session, "CREATE TABLE a (aid INT, n INT)");
        run(&mut exec, &mut session, "CREATE TABLE b (bid INT, n INT)");
        for i in 0..20 {
            run(
                &mut exec,
                &mut session,
                &format!("INSERT INTO a VALUES ({i}, {})", i % 5),
            );
            run(
                &mut exec,
                &mut session,
                &format!("INSERT INTO b VALUES ({i}, {})", i % 5),
            );
        }

        let sql = "SELECT a.aid, b.bid FROM a INNER JOIN b ON a.n = b.n ORDER BY a.aid, b.bid";
        let QueryResult::Rows { rows: got, .. } = run(&mut exec, &mut session, sql) else {
            panic!("expected rows");
        };

        let stmt = parse("SELECT a.aid, b.bid FROM a INNER JOIN b ON a.n = b.n").unwrap();
        let Statement::Query(query) = &stmt[0] else {
            panic!("query");
        };
        let SetExpr::Select(select) = query.body.as_ref() else {
            panic!("select");
        };
        let from = &select.from[0];
        let left = join_side_from_factor(&from.relation, &session).unwrap();
        let right = join_side_from_factor(&from.joins[0].relation, &session).unwrap();
        let JoinOperator::Inner(JoinConstraint::On(on)) = &from.joins[0].join_operator else {
            panic!("inner");
        };
        let key = parse_join_on_eq(on).unwrap();
        let left_rows = exec.engine.scan(&left.table_name).unwrap();
        let right_rows = exec.engine.scan(&right.table_name).unwrap();
        let (_columns, nested) = nested_loop_join(
            JoinKind::Inner,
            &left,
            left_rows.clone(),
            &right,
            right_rows.clone(),
            &key,
        )
        .unwrap();
        let (_columns, hashed) =
            super::hash_inner_join(&left, left_rows, &right, right_rows, &key).unwrap();
        assert_eq!(hashed, nested);
        let mut expected: Vec<Vec<String>> = nested
            .into_iter()
            .map(|row| vec![row[0].clone(), row[2].clone()])
            .collect();
        expected.sort();
        assert_eq!(got, expected);

        match run(
            &mut exec,
            &mut session,
            "EXPLAIN SELECT a.aid, b.bid FROM a INNER JOIN b ON a.n = b.n",
        ) {
            QueryResult::Rows { rows, .. } => {
                assert!(
                    rows[0][6].contains("Using hash join"),
                    "extra was {}",
                    rows[0][6]
                );
            }
            other => panic!("expected explain rows, got {other:?}"),
        }
    }
}
