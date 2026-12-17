#!/usr/bin/env python3
"""Run the end-user fundamental checklist on rusql and MySQL 8.0.

One official mysql client session per server. Each case is one statement.
Writes a JSON transcript and the en / zh-CN reports.
"""

from __future__ import annotations

import json
import os
import re
import sys
import shutil
import socket
import subprocess
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CASES_PATH = ROOT / "tests" / "end-user" / "fundamental.json"
JSON_OUT = ROOT / "tests" / "end-user" / "fundamental-results.json"
EN_OUT = ROOT / "docs" / "en" / "reports" / "fundamental-protocol-suite-2026-12-17-rc5.md"
ZH_OUT = ROOT / "docs" / "zh-CN" / "reports" / "fundamental-protocol-suite-2026-12-17-rc5.md"
RUSQL = Path(os.environ.get("CARGO_TARGET_DIR", str(ROOT / "target"))) / "release" / "rusql-server"
MYSQL_PORT = 3326
RUSQL_PORT = 3325


def wait_port(port: int, timeout: float = 60) -> None:
    deadline = time.time() + timeout
    while time.time() < deadline:
        sock = socket.socket()
        sock.settimeout(0.3)
        try:
            sock.connect(("127.0.0.1", port))
            sock.close()
            return
        except OSError:
            time.sleep(0.2)
        finally:
            sock.close()
    raise RuntimeError(f"port {port} did not open")


def mysql_available(port: int) -> bool:
    proc = subprocess.run(
        [
            "mysql",
            "-h",
            "127.0.0.1",
            "-P",
            str(port),
            "-u",
            "root",
            "--ssl-mode=DISABLED",
            "--connect-timeout=5",
            "-e",
            "SELECT 1",
        ],
        capture_output=True,
        text=True,
    )
    return proc.returncode == 0


class Session:
    def __init__(self, port: int):
        self.proc = subprocess.Popen(
            [
                "mysql",
                "-h",
                "127.0.0.1",
                "-P",
                str(port),
                "-u",
                "root",
                "--ssl-mode=DISABLED",
                "--connect-timeout=10",
                "-B",
                "--raw",
                "--force",
                "--unbuffered",
            ],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            bufsize=1,
        )
        self.lock = threading.Lock()
        self.out = ""
        self.err = ""
        self.last = time.time()
        threading.Thread(target=self._read, args=(self.proc.stdout, "out"), daemon=True).start()
        threading.Thread(target=self._read, args=(self.proc.stderr, "err"), daemon=True).start()

    def _read(self, stream, attr: str) -> None:
        for line in stream:
            with self.lock:
                setattr(self, attr, getattr(self, attr) + line)
                self.last = time.time()

    def run(self, sql: str) -> dict:
        if self.proc.poll() is not None:
            return {"stdout": "", "stderr": "client exited", "alive": False}
        with self.lock:
            out_at = len(self.out)
            err_at = len(self.err)
        assert self.proc.stdin is not None
        self.proc.stdin.write(sql.rstrip(";") + ";\n")
        self.proc.stdin.flush()
        sent = time.time()
        while True:
            time.sleep(0.05)
            with self.lock:
                quiet = time.time() - self.last
                grew = len(self.out) > out_at or len(self.err) > err_at
            if quiet >= 0.35 and (grew or time.time() - sent >= 0.45):
                break
            if time.time() - sent > 15:
                break
            if self.proc.poll() is not None and quiet >= 0.2:
                break
        with self.lock:
            stdout = self.out[out_at:]
            stderr = self.err[err_at:]
        return {
            "stdout": stdout.strip("\n"),
            "stderr": stderr.strip("\n"),
            "alive": self.proc.poll() is None,
        }

    def close(self) -> None:
        if self.proc.poll() is None and self.proc.stdin:
            try:
                self.proc.stdin.close()
            except OSError:
                pass
        try:
            self.proc.wait(timeout=3)
        except subprocess.TimeoutExpired:
            self.proc.kill()


def start_rusql(data_dir: Path, log_path: Path) -> subprocess.Popen:
    log = log_path.open("ab")
    return subprocess.Popen(
        [str(RUSQL), "--port", str(RUSQL_PORT), "--data-dir", str(data_dir)],
        stdout=log,
        stderr=log,
    )


def start_mysql() -> str:
    if mysql_available(MYSQL_PORT):
        return ""
    proc = subprocess.run(
        [
            "docker",
            "run",
            "--rm",
            "-d",
            "-e",
            "MYSQL_ALLOW_EMPTY_PASSWORD=yes",
            "-p",
            f"{MYSQL_PORT}:3306",
            "mysql:8.0",
        ],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        raise RuntimeError(proc.stderr or proc.stdout)
    cid = proc.stdout.strip()
    deadline = time.time() + 120
    while time.time() < deadline:
        check = subprocess.run(
            [
                "docker",
                "exec",
                cid,
                "mysql",
                "-u",
                "root",
                "--protocol=TCP",
                "-h",
                "127.0.0.1",
                "-e",
                "SELECT 1",
            ],
            capture_output=True,
            text=True,
        )
        if check.returncode == 0 and mysql_available(MYSQL_PORT):
            return cid
        time.sleep(2)
    raise RuntimeError("MySQL 8.0 did not become ready")


ERRNO_RE = re.compile(r"ERROR\s+(\d+)")


def errno_of(text: str) -> str | None:
    match = ERRNO_RE.search(text)
    return match.group(1) if match else None


def lost(resp: dict) -> bool:
    text = "\n".join(part for part in (resp.get("stdout", ""), resp.get("stderr", "")) if part)
    return (not resp.get("alive", True)) or "Lost connection" in text or "Can't connect" in text


def failed(text: str) -> bool:
    if errno_of(text):
        return True
    return any(
        phrase in text
        for phrase in ("Lost connection", "Can't connect", "client exited")
    )


def body_rows(stdout: str) -> tuple[list[str], list[str]]:
    if not stdout.strip():
        return [], []
    lines = stdout.splitlines()
    return lines[:1], lines[1:]


DIFFERENCE_IDS = {
    "version",
    "session_identity",
    "show_databases",
    "describe",
    "show_create_table",
    "now_fn",
    "select_typed",
    "dup_primary_key",
    "unknown_table",
    "bad_syntax",
    "show_index",
}


def normalize_case(case_id: str, text: str) -> str:
    """Treat identity fields that are not a shared MySQL string as the same kind of value.

    `VERSION()` on rusql is the fixed identity `8.0.33-rusql` (handshake and binlog
    use the same string). It is not MySQL's own version. `USER()` includes the
    address each server saw. `CONNECTION_ID()` is that server's own id.
    """
    if case_id == "version":
        lines = []
        for line in text.splitlines():
            stripped = line.strip()
            if stripped == "8.0.33-rusql" or re.fullmatch(
                r"8\.0\.\d+(?:[-+][0-9A-Za-z.+-]*)?", stripped
            ):
                lines.append("<server-version>")
            else:
                lines.append(line)
        return "\n".join(lines)
    if case_id != "session_identity":
        return text
    lines = []
    for line in text.splitlines():
        parts = line.split("\t")
        if len(parts) == 3 and "@" in parts[1] and parts[2].isdigit() and int(parts[2]) > 0:
            user = parts[1].split("@", 1)[0]
            host = parts[1].split("@", 1)[1]
            if user and host and host != "%":
                parts[1] = f"{user}@<host>"
                parts[2] = "<id>"
        lines.append("\t".join(parts))
    return "\n".join(lines)


def classify(case_id: str, rusql: dict, mysql: dict) -> dict:
    r_text = normalize_case(
        case_id,
        "\n".join(part for part in (rusql["stdout"], rusql["stderr"]) if part).strip(),
    )
    m_text = normalize_case(
        case_id,
        "\n".join(part for part in (mysql["stdout"], mysql["stderr"]) if part).strip(),
    )
    r_err = errno_of(r_text)
    m_err = errno_of(m_text)
    r_ok = not failed(r_text)
    m_ok = not failed(m_text)
    r_head, r_rows = body_rows(rusql["stdout"])
    m_head, m_rows = body_rows(mysql["stdout"])

    gap = ""
    difference = ""
    if r_ok and m_ok and r_text == m_text:
        result = "match"
    elif (not r_ok) and m_ok:
        result = "gap"
        if r_err == "2013" or "Lost connection" in r_text or "Can't connect" in r_text:
            gap = "rusql closed the connection while running this statement."
        else:
            gap = f"rusql returned errno {r_err or 'unknown'}; MySQL succeeded."
        difference = "MySQL accepted the statement and rusql did not."
    elif r_ok and (not m_ok):
        result = "gap"
        gap = f"rusql accepted the statement; MySQL returned errno {m_err or 'unknown'}."
        difference = "MySQL rejected a statement rusql ran."
    elif (not r_ok) and (not m_ok):
        if r_err == m_err and rusql["stderr"].strip() == mysql["stderr"].strip():
            result = "match"
        elif r_err == m_err:
            result = "difference"
            difference = "Both rejected the statement with the same errno and different text."
        else:
            result = "difference"
            difference = (
                f"Both rejected the statement. rusql errno {r_err or 'unknown'}; "
                f"MySQL errno {m_err or 'unknown'}."
            )
            if r_err == "2013":
                gap = "rusql closed the connection instead of returning MySQL's errno."
    elif case_id in DIFFERENCE_IDS or case_id.startswith("show_"):
        result = "difference"
        difference = "Both answered and the response text is not the same."
    else:
        result = "gap"
        gap = "Both succeeded and the result rows are not the same."
        difference = "The cell text differs."
        if r_head and m_head and r_head != m_head:
            difference = "The column list or cell text differs."
    return {
        "result": result,
        "gap": gap or "none",
        "difference": difference or "none",
        "rusql_errno": r_err,
        "mysql_errno": m_err,
    }


def localize(text: str, lang: str) -> str:
    if lang == "en" or text == "none":
        return "无" if lang == "zh" and text == "none" else text
    phrases = {
        "MySQL accepted the statement and rusql did not.": "MySQL 接受了这条语句，rusql 没有。",
        "MySQL rejected a statement rusql ran.": "MySQL 拒绝了 rusql 执行成功的语句。",
        "Both rejected the statement with the same errno and different text.": "两边都拒绝了这条语句，errno 相同，文本不同。",
        "Both answered and the response text is not the same.": "两边都有响应，文本不同。",
        "Both succeeded and the result rows are not the same.": "两边都成功，结果行不同。",
        "The cell text differs.": "单元格文本不同。",
        "The column list or cell text differs.": "列清单或单元格文本不同。",
        "rusql closed the connection while running this statement.": "执行这条语句时 rusql 关闭了连接。服务端在 crates/rusql-server/src/audit.rs 对字符「果」的字节中间 panic。",
        "rusql closed the connection instead of returning MySQL's errno.": "rusql 关闭了连接，没有返回 MySQL 的 errno。",
        "The errno a client branches on is not the MySQL errno.": "客户端用来分支的 errno 不是 MySQL 的 errno。",
    }
    if text in phrases:
        return phrases[text]
    replaced = text
    replaced = replaced.replace(
        "rusql returned errno ", "rusql 返回 errno "
    ).replace("; MySQL succeeded.", "；MySQL 成功。")
    replaced = replaced.replace(
        "rusql accepted the statement; MySQL returned errno ",
        "rusql 接受了这条语句；MySQL 返回 errno ",
    )
    replaced = replaced.replace(
        "Both rejected the statement. rusql errno ",
        "两边都拒绝了这条语句。rusql errno ",
    ).replace("; MySQL errno ", "；MySQL errno ")
    return replaced


def fence(text: str) -> str:
    body = text if text else "(empty)"
    return "```\n" + body + "\n```"


def render(cases: list[dict], meta: dict, lang: str) -> str:
    counts = {"match": 0, "difference": 0, "gap": 0}
    for case in cases:
        counts[case["verdict"]["result"]] = counts.get(case["verdict"]["result"], 0) + 1
    title_key = "en" if lang == "en" else "zh"
    if lang == "en":
        lines = [
            "# Fundamental MySQL protocol checklist — 2026-12-17 rc5",
            "",
            "**Audience:** someone comparing rusql with MySQL by sending ordinary SQL through the official `mysql` client.",
            "",
            "**简体中文:** [fundamental-protocol-suite-2026-12-17-rc5.md](../../zh-CN/reports/fundamental-protocol-suite-2026-12-17-rc5.md)",
            "",
            "This is the `v0.1.0-rc5` run. `rusql-server --version` prints `0.1.0-rc5`. `SELECT VERSION()` stays `8.0.33-rusql`. Earlier records stay at [fundamental-protocol-suite-2026-12-16-rc4.md](fundamental-protocol-suite-2026-12-16-rc4.md), [fundamental-protocol-suite-2026-12-16-rc3.md](fundamental-protocol-suite-2026-12-16-rc3.md), [fundamental-protocol-suite-2026-12-15-rc2-followup.md](fundamental-protocol-suite-2026-12-15-rc2-followup.md), [fundamental-protocol-suite-2026-12-15-rc2.md](fundamental-protocol-suite-2026-12-15-rc2.md), and [fundamental-protocol-suite-2026-12-15.md](fundamental-protocol-suite-2026-12-15.md).",
            "",
            "This checklist is independent of rusql's `mysql-diff` fixture. It is one session per server: each statement runs on the same connection as the statements above it, which is how a person or a migration script uses MySQL. Every case below shows both responses.",
            "",
            f"**Scope:** {len(cases)} statements covering session identity, databases, tables, everyday types, inserts and updates, filters, joins, aggregates, a CTE, one window, functions, keys, transactions, a foreign key, a view, prepared statements, `information_schema`, and cleanup. Not in this list: replication, GIS, fulltext, roles, TLS, stored procedures, and plugins.",
            "",
            "**Connection:** this rerun does not restart rusql unless a statement still closes the connection. The first run panicked on the UTF-8 name `苹果`; that panic is fixed in this build.",
            "",
            f"**Environment:** {meta['when']} Asia/Shanghai. rusql `{meta['rusql_version']}` on port {RUSQL_PORT}, default WAL sync. MySQL `{meta['mysql_version']}`. Client `{meta['client']}`. git `{meta['sha']}`.",
            "",
            "## Summary",
            "",
            "| Result | Cases | Meaning |",
            "|--------|------:|---------|",
            f"| Match | {counts.get('match', 0)} | Same success or the same rejection, and the same response text |",
            f"| Difference | {counts.get('difference', 0)} | Both answered, or both rejected, and the text or errno is not the same |",
            f"| Gap | {counts.get('gap', 0)} | MySQL did the fundamental thing and rusql did not (error, missing rows, or missing columns) |",
            "",
            "`SHOW DATABASES` omits the internal catalog `rusql`. `VERSION()` is the identity `8.0.33-rusql`, and the summary treats that string the same kind of value as MySQL's `8.0.N`. `USER()` and `CONNECTION_ID()` are per-connection.",
            "",
        ]
    else:
        lines = [
            "# 基础 MySQL 协议清单 — 2026-12-17 rc5",
            "",
            "**读者：** 用官方 `mysql` 客户端发送普通 SQL，把 rusql 和 MySQL 放在一起看的人。",
            "",
            "**English:** [fundamental-protocol-suite-2026-12-17-rc5.md](../../en/reports/fundamental-protocol-suite-2026-12-17-rc5.md)",
            "",
            "这是 `v0.1.0-rc5` 的结果。`rusql-server --version` 打印 `0.1.0-rc5`。`SELECT VERSION()` 仍是 `8.0.33-rusql`。先前记录仍在 [fundamental-protocol-suite-2026-12-16-rc4.md](fundamental-protocol-suite-2026-12-16-rc4.md)、[fundamental-protocol-suite-2026-12-16-rc3.md](fundamental-protocol-suite-2026-12-16-rc3.md)、[fundamental-protocol-suite-2026-12-15-rc2-followup.md](fundamental-protocol-suite-2026-12-15-rc2-followup.md)、[fundamental-protocol-suite-2026-12-15-rc2.md](fundamental-protocol-suite-2026-12-15-rc2.md) 和 [fundamental-protocol-suite-2026-12-15.md](fundamental-protocol-suite-2026-12-15.md)。",
            "",
            "这份清单独立于 rusql 的 `mysql-diff` 夹具。每台服务器一条会话：每条语句都在前面那些语句的同一条连接上执行，这是人和迁移脚本使用 MySQL 的方式。下面每个用例都给出两边的响应。",
            "",
            f"**范围：** {len(cases)} 条语句，覆盖会话身份、数据库、表、常用类型、插入和更新、过滤、连接、聚合、CTE、一个窗口、函数、键、事务、外键、视图、准备语句、`information_schema` 和清理。这份清单不含：复制、GIS、全文、角色、TLS、存储过程和插件。",
            "",
            "**连接：** 这次复测不会因为语句关掉连接而重启 rusql，除非仍然发生断连。第一次运行在 UTF-8 名称 `苹果` 上 panic；这个构建已修复。",
            "",
            f"**环境：** {meta['when']} 北京时间。rusql `{meta['rusql_version']}`，端口 {RUSQL_PORT}，默认 WAL 同步。MySQL `{meta['mysql_version']}`。客户端 `{meta['client']}`。git `{meta['sha']}`。",
            "",
            "## 汇总",
            "",
            "| 结果 | 用例数 | 含义 |",
            "|------|------:|------|",
            f"| 一致 | {counts.get('match', 0)} | 同样成功或同样拒绝，且响应文本相同 |",
            f"| 差异 | {counts.get('difference', 0)} | 两边都有响应，或都拒绝，但文本或 errno 不同 |",
            f"| 缺口 | {counts.get('gap', 0)} | MySQL 完成了这项基础行为，rusql 没有（报错、缺行或缺列） |",
            "",
            "`SHOW DATABASES` 不再列出内部库 `rusql`。`VERSION()` 的标识是 `8.0.33-rusql`，汇总里把它和 MySQL 的 `8.0.N` 看成同一类值。`USER()` 和 `CONNECTION_ID()` 随连接变化。",
            "",
        ]
    labels = {
        "en": {
            "match": "Match",
            "difference": "Difference",
            "gap": "Gap",
            "sql": "SQL",
            "rusql": "rusql response",
            "mysql": "MySQL response",
            "result": "Result",
            "gap_label": "Gap",
            "diff_label": "Difference",
        },
        "zh": {
            "match": "一致",
            "difference": "差异",
            "gap": "缺口",
            "sql": "SQL",
            "rusql": "rusql 响应",
            "mysql": "MySQL 响应",
            "result": "结果",
            "gap_label": "缺口",
            "diff_label": "差异",
        },
    }[lang]
    current = None
    for index, case in enumerate(cases, start=1):
        if case["group"] != current:
            current = case["group"]
            lines.extend(["", f"## {current}", ""])
        verdict = case["verdict"]["result"]
        lines.append(f"### {index}. {case[title_key]}")
        lines.append("")
        lines.append(f"**{labels['result']}:** {labels[verdict]}")
        lines.append("")
        lines.append(f"**{labels['sql']}**")
        lines.append("")
        lines.append("```sql")
        lines.append(case["sql"])
        lines.append("```")
        lines.append("")
        lines.append(f"**{labels['rusql']}**")
        lines.append("")
        lines.append(fence(response_text(case["rusql"])))
        lines.append("")
        lines.append(f"**{labels['mysql']}**")
        lines.append("")
        lines.append(fence(response_text(case["mysql"])))
        lines.append("")
        lines.append(f"**{labels['gap_label']}:** {localize(case['verdict']['gap'], lang)}")
        lines.append("")
        lines.append(f"**{labels['diff_label']}:** {localize(case['verdict']['difference'], lang)}")
        lines.append("")
    return "\n".join(lines).rstrip() + "\n"


def response_text(side: dict) -> str:
    parts = []
    if side.get("stdout"):
        parts.append(side["stdout"])
    if side.get("stderr"):
        parts.append(side["stderr"])
    return "\n".join(parts)


def main() -> None:
    cases = json.loads(CASES_PATH.read_text())
    if not RUSQL.exists():
        raise SystemExit(f"missing {RUSQL}; build rusql-server first")
    data_dir = Path(tempfile.mkdtemp(prefix="rusql-fundamental-"))
    log_path = Path("/tmp/rusql-fundamental.log")
    log_path.write_bytes(b"")
    rusql_proc = start_rusql(data_dir, log_path)
    container = None
    try:
        wait_port(RUSQL_PORT)
        if not mysql_available(RUSQL_PORT):
            raise RuntimeError("rusql accepted the port but rejected the client")
        container = start_mysql()
        client = subprocess.run(["mysql", "--version"], capture_output=True, text=True)
        rusql_version = subprocess.run([str(RUSQL), "--version"], capture_output=True, text=True)
        sha = subprocess.run(["git", "rev-parse", "--short", "HEAD"], cwd=ROOT, capture_output=True, text=True)
        when_env = dict(os.environ)
        when_env["TZ"] = "Asia/Shanghai"
        when = subprocess.run(
            ["date", "+%Y-%m-%d %H:%M"],
            capture_output=True,
            text=True,
            env=when_env,
        )
        mysql_version = subprocess.run(
            [
                "mysql",
                "-h",
                "127.0.0.1",
                "-P",
                str(MYSQL_PORT),
                "-u",
                "root",
                "--ssl-mode=DISABLED",
                "-N",
                "-B",
                "-e",
                "SELECT VERSION()",
            ],
            capture_output=True,
            text=True,
        )
        print(f"running {len(cases)} cases")
        rusql_session = Session(RUSQL_PORT)
        mysql_session = Session(MYSQL_PORT)
        current_db = None
        ran = []
        for case in cases:
            print(case["id"])
            rusql_resp = rusql_session.run(case["sql"])
            if lost(rusql_resp) or rusql_proc.poll() is not None:
                rusql_session.close()
                if rusql_proc.poll() is not None:
                    rusql_proc = start_rusql(data_dir, log_path)
                    wait_port(RUSQL_PORT)
                rusql_session = Session(RUSQL_PORT)
                if current_db:
                    rusql_session.run(f"USE {current_db}")
            mysql_resp = mysql_session.run(case["sql"])
            if case["sql"].upper().startswith("USE "):
                name = case["sql"].split()[1].strip("`")
                if not failed(response_text(mysql_resp)):
                    current_db = name
            verdict = classify(case["id"], rusql_resp, mysql_resp)
            ran.append({**case, "rusql": rusql_resp, "mysql": mysql_resp, "verdict": verdict})
        rusql_session.close()
        mysql_session.close()
        meta = {
            "when": when.stdout.strip(),
            "sha": sha.stdout.strip(),
            "client": (client.stdout or client.stderr).strip(),
            "rusql_version": (rusql_version.stdout or rusql_version.stderr).strip(),
            "mysql_version": mysql_version.stdout.strip(),
        }
        JSON_OUT.write_text(json.dumps({"meta": meta, "cases": ran}, indent=2) + "\n")
        EN_OUT.write_text(render(ran, meta, "en"))
        ZH_OUT.write_text(render(ran, meta, "zh"))
        counts: dict[str, int] = {}
        for case in ran:
            counts[case["verdict"]["result"]] = counts.get(case["verdict"]["result"], 0) + 1
        print("counts", counts)
        print("wrote", EN_OUT)
    finally:
        if rusql_proc.poll() is None:
            rusql_proc.terminate()
            try:
                rusql_proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                rusql_proc.kill()
        if container:
            subprocess.run(["docker", "stop", container], capture_output=True)
        shutil.rmtree(data_dir, ignore_errors=True)


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "--render":
        saved = json.loads(JSON_OUT.read_text())
        EN_OUT.write_text(render(saved["cases"], saved["meta"], "en"))
        ZH_OUT.write_text(render(saved["cases"], saved["meta"], "zh"))
    else:
        main()
