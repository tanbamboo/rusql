//! Wire check that `ENGINE=MEMORY` temporary tables vanish on disconnect (M206).

use rusql_protocol::client_decode::QueryResponse;

use crate::test_support::TestServer;

#[tokio::test]
async fn temp_engine_table_is_gone_after_disconnect() {
    let server = TestServer::start("temp_engine").await;
    let mut client = server.connect().await;
    let created = client
        .query("CREATE TEMPORARY TABLE mem (id INT) ENGINE=MEMORY")
        .await;
    assert!(
        matches!(created, QueryResponse::Ok { .. }),
        "create: {created:?}"
    );
    let inserted = client.query("INSERT INTO mem VALUES (1)").await;
    assert!(matches!(inserted, QueryResponse::Ok { .. }), "{inserted:?}");
    let seen = client.query("SELECT id FROM mem").await;
    match seen {
        QueryResponse::Rows { rows, .. } => assert_eq!(rows, vec![vec!["1".to_string()]]),
        other => panic!("select: {other:?}"),
    }

    let mut other = server.connect().await;
    let hidden = other.query("SELECT id FROM mem").await;
    match hidden {
        QueryResponse::Err { code, .. } => assert_eq!(code, 1146),
        other => panic!("second connection saw the table: {other:?}"),
    }

    let unknown = client
        .query("CREATE TABLE durable (id INT) ENGINE=foo")
        .await;
    match unknown {
        QueryResponse::Err { code, .. } => assert_eq!(code, 1286),
        other => panic!("ENGINE=foo: {other:?}"),
    }

    client.quit().await;
    let mut again = server.connect().await;
    let gone = again.query("SELECT id FROM mem").await;
    match gone {
        QueryResponse::Err { code, .. } => assert_eq!(code, 1146),
        other => panic!("table survived disconnect: {other:?}"),
    }
    let _ = std::fs::remove_dir_all(&server.data_dir);
}
