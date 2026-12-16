//! Locks one fundamental-checklist reproduction per file in `tests/checklist-bugs/`.
//!
//! Each `NNN.sql` runs in its own session. `NNN.expected` is the transcript.
//! A file whose expected text is exactly `TIMESTAMP` checks that the last cell
//! is a `YYYY-MM-DD` value (`NOW()`), not a clock equal to another server.

use std::fs;
use std::path::{Path, PathBuf};

use rusql_core::{Session, DISPLAY_EMPTY};
use rusql_executor::{heap_executor, ExecError, QueryResult};
use rusql_planner::plan;
use rusql_sql::parse;

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/checklist-bugs")
}

fn split_sql(sql: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for c in sql.chars() {
        if let Some(q) = quote {
            cur.push(c);
            if c == q {
                quote = None;
            }
            continue;
        }
        if c == '\'' || c == '"' || c == '`' {
            quote = Some(c);
            cur.push(c);
            continue;
        }
        if c == ';' {
            push_stmt(&mut out, &cur);
            cur.clear();
            continue;
        }
        cur.push(c);
    }
    push_stmt(&mut out, &cur);
    out
}

fn push_stmt(out: &mut Vec<String>, raw: &str) {
    let kept: String = raw
        .lines()
        .filter(|line| !line.trim_start().starts_with("--"))
        .collect::<Vec<_>>()
        .join("\n");
    let trimmed = kept.trim();
    if !trimmed.is_empty() {
        out.push(trimmed.to_string());
    }
}

fn render_err(err: &ExecError) -> String {
    match err {
        ExecError::Mysql { code, message } => format!("ERR {code} {message}"),
        ExecError::Message(message) => format!("ERR 1105 {message}"),
        ExecError::Storage(err) => {
            let message = err.to_string();
            // Same codes the server writes: missing schema is 1049, missing table is 1146.
            let code = if message.contains("Unknown database") {
                1049
            } else {
                1146
            };
            format!("ERR {code} {message}")
        }
        ExecError::SpSignal {
            code,
            sqlstate,
            message,
        } => format!("ERR {code} {sqlstate} {message}"),
    }
}

fn render_ok(result: &QueryResult) -> String {
    match result {
        QueryResult::Ok { rows_affected } => format!("OK {rows_affected}"),
        QueryResult::Rows { columns, rows } => {
            let cell = |value: &str| value.replace(DISPLAY_EMPTY, "");
            let mut text = columns
                .iter()
                .map(|c| cell(c))
                .collect::<Vec<_>>()
                .join("\t");
            for row in rows {
                text.push('\n');
                text.push_str(&row.iter().map(|c| cell(c)).collect::<Vec<_>>().join("\t"));
            }
            text
        }
    }
}

fn run_script(sql: &str) -> String {
    let mut session = Session::new(1, "root");
    let mut exec = heap_executor();
    let mut transcript = String::new();
    for statement in split_sql(sql) {
        if !transcript.is_empty() {
            transcript.push_str("\n---\n");
        }
        transcript.push_str(&statement);
        transcript.push('\n');
        let parsed = match parse(&statement) {
            Ok(parsed) => parsed,
            Err(err) => {
                transcript.push_str(&format!("ERR parse {err}"));
                continue;
            }
        };
        let plans = plan(&session, parsed);
        match exec.execute(&mut session, &plans, None) {
            Ok(results) => {
                if let Some(last) = results.last() {
                    transcript.push_str(&render_ok(last));
                } else {
                    transcript.push_str("OK 0");
                }
            }
            Err(err) => transcript.push_str(&render_err(&err)),
        }
    }
    transcript.push('\n');
    transcript
}

fn is_timestamp_cell(text: &str) -> bool {
    let mut lines = text.lines();
    let header = lines.next().unwrap_or("");
    let value = lines.next().unwrap_or("");
    header == "NOW()"
        && value.len() >= 19
        && value.as_bytes()[4] == b'-'
        && value.as_bytes()[7] == b'-'
        && value.as_bytes()[10] == b' '
}

/// `NOW()` is a clock, so a one-second skew still matches.
fn normalize_transcript(text: &str) -> String {
    text.split("\n---\n")
        .map(normalize_now_block)
        .collect::<Vec<_>>()
        .join("\n---\n")
}

fn normalize_now_block(block: &str) -> String {
    let Some((statement, rest)) = block.split_once('\n') else {
        return block.to_string();
    };
    if !statement.trim().eq_ignore_ascii_case("SELECT NOW()") {
        return block.to_string();
    }
    let newline = if rest.ends_with('\n') { "\n" } else { "" };
    let trimmed = rest.trim_end_matches('\n');
    if !is_timestamp_cell(trimmed) {
        return block.to_string();
    }
    let mut lines: Vec<&str> = trimmed.lines().collect();
    if lines.len() >= 2 {
        lines[1] = "<timestamp>";
    }
    format!("{statement}\n{}{newline}", lines.join("\n"))
}

fn load_expected(path: &Path, actual: &str) -> String {
    if std::env::var("RUSQL_RECORD_CHECKLIST").ok().as_deref() == Some("1") {
        fs::write(path, actual).unwrap_or_else(|err| panic!("write {}: {err}", path.display()));
        return actual.to_string();
    }
    fs::read_to_string(path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

#[test]
fn checklist_bug_reproductions_match_their_expected_transcripts() {
    let root = dir();
    let mut files: Vec<_> = fs::read_dir(&root)
        .unwrap_or_else(|err| panic!("read {}: {err}", root.display()))
        .map(|entry| entry.expect("dir entry").path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("sql"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "tests/checklist-bugs has no scripts");
    for sql_path in files {
        let sql = fs::read_to_string(&sql_path).unwrap();
        let actual = run_script(&sql);
        let expected_path = sql_path.with_extension("expected");
        let expected = load_expected(&expected_path, &actual);
        if expected.trim() == "TIMESTAMP" {
            let last = actual.rsplit("\n---\n").next().unwrap_or(&actual);
            let body = last.split_once('\n').map(|(_, body)| body).unwrap_or(last);
            assert!(
                is_timestamp_cell(body.trim_end()),
                "{} did not return a timestamp:\n{actual}",
                sql_path.display()
            );
            continue;
        }
        assert_eq!(
            normalize_transcript(&actual),
            normalize_transcript(&expected),
            "transcript mismatch for {}",
            sql_path.display()
        );
    }
}
