//! MySQL server response packets (OK, ERR, resultset).

use crate::binary::{
    binary_resultset_row, mysql_type_for_result_column, MYSQL_TYPE_BLOB, MYSQL_TYPE_DOUBLE,
    MYSQL_TYPE_FLOAT, MYSQL_TYPE_JSON, MYSQL_TYPE_LONG, MYSQL_TYPE_LONGLONG, MYSQL_TYPE_NEWDECIMAL,
    MYSQL_TYPE_SHORT, MYSQL_TYPE_TINY,
};
use crate::command::{deprecate_eof_negotiated, session_track_negotiated, SERVER_CAPABILITIES};
use crate::handshake::{
    encode_err_payload, encode_err_payload_with_sqlstate, encode_ok_payload,
    COLLATION_UTF8MB4_0900_AI_CI,
};

const SERVER_STATUS_AUTOCOMMIT: u16 = 0x0002;
const EOF_MARKER: u8 = 0xFE;

/// Build OK packet with affected rows / last insert id.
pub fn ok_packet(affected_rows: u64, last_insert_id: u64) -> Vec<u8> {
    let mut payload = encode_ok_payload();
    payload[1] = lenenc_byte(affected_rows);
    payload[2] = lenenc_byte(last_insert_id);
    payload
}

fn lenenc_byte(n: u64) -> u8 {
    debug_assert!(n < 251);
    n as u8
}

/// Build OK packet with custom affected row counts (multi-byte lenenc).
pub fn ok_packet_full(affected_rows: u64, last_insert_id: u64) -> Vec<u8> {
    ok_packet_for_client(affected_rows, last_insert_id, 0)
}

/// OK packet with client capability negotiation (session-state trailer only when non-empty).
pub fn ok_packet_for_client(affected_rows: u64, last_insert_id: u64, client_caps: u32) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.push(0x00);
    write_lenenc_int(&mut payload, affected_rows);
    write_lenenc_int(&mut payload, last_insert_id);
    payload.extend_from_slice(&SERVER_STATUS_AUTOCOMMIT.to_le_bytes());
    payload.extend_from_slice(&0u16.to_le_bytes());
    let _ = client_caps;
    payload
}

/// Build ERR packet.
pub fn err_packet(code: u16, message: &str) -> Vec<u8> {
    encode_err_payload(code, message)
}

/// Build ERR packet with an explicit SQLSTATE (M166 SIGNAL).
pub fn err_packet_with_sqlstate(code: u16, sqlstate: &str, message: &str) -> Vec<u8> {
    encode_err_payload_with_sqlstate(code, sqlstate, message)
}

/// COM_FIELD_LIST response: column definitions + EOF (no column-count packet).
pub fn field_list_response(columns: &[(String, u8)], client_caps: u32) -> Vec<Vec<u8>> {
    let mut packets = Vec::with_capacity(columns.len() + 1);
    for (name, ty) in columns {
        packets.push(column_definition(name, *ty, COLLATION_UTF8MB4_0900_AI_CI));
    }
    packets.push(resultset_end_packet(client_caps));
    packets
}

/// Build all payloads for a text resultset (column_count, coldefs, rows, EOF/OK).
pub fn text_resultset(columns: &[String], rows: &[Vec<String>]) -> Vec<Vec<u8>> {
    text_resultset_for_client(columns, rows, 0)
}

/// Text resultset with client capability negotiation (DEPRECATE_EOF).
pub fn text_resultset_for_client(
    columns: &[String],
    rows: &[Vec<String>],
    client_caps: u32,
) -> Vec<Vec<u8>> {
    text_resultset_for_client_collation(columns, rows, client_caps, COLLATION_UTF8MB4_0900_AI_CI)
}

/// Text resultset whose string columns use `string_collation`.
pub fn text_resultset_for_client_collation(
    columns: &[String],
    rows: &[Vec<String>],
    client_caps: u32,
    string_collation: u16,
) -> Vec<Vec<u8>> {
    let types: Vec<u8> = columns
        .iter()
        .map(|c| mysql_type_for_result_column(c))
        .collect();
    text_resultset_typed(columns, &types, rows, client_caps, string_collation)
}

/// Build all payloads for a binary `COM_STMT_EXECUTE` resultset.
pub fn binary_resultset(
    columns: &[String],
    col_types: &[u8],
    rows: &[Vec<String>],
) -> Vec<Vec<u8>> {
    binary_resultset_for_client(columns, col_types, rows, 0)
}

/// Binary resultset with client capability negotiation (DEPRECATE_EOF).
pub fn binary_resultset_for_client(
    columns: &[String],
    col_types: &[u8],
    rows: &[Vec<String>],
    client_caps: u32,
) -> Vec<Vec<u8>> {
    let mut packets = Vec::new();

    let mut col_count = Vec::new();
    write_lenenc_int(&mut col_count, columns.len() as u64);
    packets.push(col_count);

    for (name, ty) in columns.iter().zip(col_types.iter()) {
        packets.push(column_definition(name, *ty, COLLATION_UTF8MB4_0900_AI_CI));
    }
    push_metadata_eof(&mut packets, client_caps);

    for row in rows {
        packets.push(binary_resultset_row(col_types, row));
    }

    packets.push(resultset_end_packet(client_caps));
    packets
}

fn text_resultset_typed(
    columns: &[String],
    col_types: &[u8],
    rows: &[Vec<String>],
    client_caps: u32,
    string_collation: u16,
) -> Vec<Vec<u8>> {
    let mut packets = Vec::new();

    let mut col_count = Vec::new();
    write_lenenc_int(&mut col_count, columns.len() as u64);
    packets.push(col_count);

    for (col, ty) in columns.iter().zip(col_types.iter()) {
        packets.push(column_definition(col, *ty, string_collation));
    }
    // mysql2 (SQLTools / DataGrip) does not set CLIENT_DEPRECATE_EOF, so it
    // still requires the EOF packet between column definitions and rows.
    push_metadata_eof(&mut packets, client_caps);

    for row in rows {
        packets.push(text_row(row));
    }

    packets.push(resultset_end_packet(client_caps));
    packets
}

fn column_definition(name: &str, mysql_type: u8, string_collation: u16) -> Vec<u8> {
    let mut p = Vec::new();
    write_lenenc_string(&mut p, "def");
    write_lenenc_string(&mut p, "");
    write_lenenc_string(&mut p, "");
    write_lenenc_string(&mut p, "");
    write_lenenc_string(&mut p, name);
    p.push(0); // org_name (empty)
    p.push(0x0c);
    let (charset, col_len, wire_type) = match mysql_type {
        MYSQL_TYPE_LONGLONG
        | MYSQL_TYPE_LONG
        | MYSQL_TYPE_TINY
        | MYSQL_TYPE_SHORT
        | MYSQL_TYPE_FLOAT
        | MYSQL_TYPE_DOUBLE
        | MYSQL_TYPE_NEWDECIMAL
        | MYSQL_TYPE_BLOB
        | MYSQL_TYPE_JSON => (0x003f_u16, 2u32, mysql_type),
        _ => (string_collation, 64u32, 0xFD),
    };
    p.extend_from_slice(&charset.to_le_bytes());
    p.extend_from_slice(&col_len.to_le_bytes());
    p.push(wire_type);
    p.extend_from_slice(&0u16.to_le_bytes());
    p.push(0);
    p.extend_from_slice(&[0u8; 2]);
    p
}

fn text_row(values: &[String]) -> Vec<u8> {
    let mut p = Vec::new();
    for v in values {
        match crate::binary::wire_cell(v) {
            None => p.push(0xFB),
            Some(text) => write_lenenc_string(&mut p, text),
        }
    }
    p
}

fn eof_packet() -> Vec<u8> {
    let mut p = Vec::new();
    p.push(EOF_MARKER);
    p.extend_from_slice(&0u16.to_le_bytes());
    p.extend_from_slice(&SERVER_STATUS_AUTOCOMMIT.to_le_bytes());
    p
}

fn eof_packet_for_client(client_caps: u32) -> Vec<u8> {
    let mut p = eof_packet();
    if session_track_negotiated(client_caps, SERVER_CAPABILITIES) {
        p.extend_from_slice(&[0u8; 2]);
    }
    p
}

/// EOF/OK after prepared-statement column/param definitions.
pub fn stmt_eof_packet() -> Vec<u8> {
    stmt_eof_packet_for_client(0)
}

/// Prepared-statement metadata terminator with DEPRECATE_EOF negotiation.
pub fn stmt_eof_packet_for_client(client_caps: u32) -> Vec<u8> {
    resultset_end_packet(client_caps)
}

fn resultset_end_packet(client_caps: u32) -> Vec<u8> {
    eof_packet_for_client(client_caps)
}

fn push_metadata_eof(packets: &mut Vec<Vec<u8>>, client_caps: u32) {
    if !deprecate_eof_negotiated(client_caps, SERVER_CAPABILITIES) {
        packets.push(eof_packet_for_client(client_caps));
    }
}

/// Column definition for COM_STMT_PREPARE metadata.
pub fn stmt_field_definition(name: &str, mysql_type: u8) -> Vec<u8> {
    column_definition(name, mysql_type, COLLATION_UTF8MB4_0900_AI_CI)
}

fn write_lenenc_string(buf: &mut Vec<u8>, s: &str) {
    write_lenenc_int(buf, s.len() as u64);
    buf.extend_from_slice(s.as_bytes());
}

fn write_lenenc_int(buf: &mut Vec<u8>, n: u64) {
    if n < 251 {
        buf.push(n as u8);
    } else if n < 65_536 {
        buf.push(0xFC);
        buf.extend_from_slice(&(n as u16).to_le_bytes());
    } else if n < 16_777_216 {
        buf.push(0xFD);
        buf.extend_from_slice(&(n as u32).to_le_bytes()[..3]);
    } else {
        buf.push(0xFE);
        buf.extend_from_slice(&n.to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ok_packet_starts_with_zero() {
        assert_eq!(ok_packet_full(0, 0)[0], 0x00);
    }

    #[test]
    fn deprecate_eof_resultset_ends_with_eof_like_mysql8() {
        use crate::command::{CLIENT_DEPRECATE_EOF, CLIENT_SESSION_TRACK, SERVER_CAPABILITIES};
        let client_caps = CLIENT_DEPRECATE_EOF | CLIENT_SESSION_TRACK | SERVER_CAPABILITIES;
        let packets = text_resultset_for_client(&["id".into()], &[vec!["1".into()]], client_caps);
        let trailer = packets.last().unwrap();
        assert_eq!(trailer[0], EOF_MARKER);
        assert_eq!(trailer.len(), 7);
    }

    #[test]
    fn string_column_collation_is_utf8mb4_0900() {
        let packets = text_resultset_for_client(&["name".into()], &[vec!["苹果".into()]], 0);
        let def = &packets[1];
        let pos = def.iter().position(|byte| *byte == 0x0c).unwrap();
        let collation = u16::from_le_bytes([def[pos + 1], def[pos + 2]]);
        assert_eq!(collation, COLLATION_UTF8MB4_0900_AI_CI);
    }

    #[test]
    fn resultset_structure() {
        let packets = text_resultset(&["id".into()], &[vec!["1".into()]]);
        assert_eq!(packets.len(), 5);
        assert_eq!(packets[0][0], 1);
        assert_eq!(packets[2][0], EOF_MARKER, "metadata EOF before rows");
        assert_eq!(packets[3][0], 1);
        assert_eq!(packets.last().unwrap()[0], EOF_MARKER);
    }

    #[test]
    fn binary_resultset_structure() {
        use crate::binary::MYSQL_TYPE_LONG;
        let packets = binary_resultset(&["id".into()], &[MYSQL_TYPE_LONG], &[vec!["1".into()]]);
        assert_eq!(packets.len(), 5);
        assert_eq!(packets[2][0], EOF_MARKER);
        assert_eq!(packets[3][0], 0x00);
        assert_eq!(packets.last().unwrap()[0], EOF_MARKER);
    }
}
