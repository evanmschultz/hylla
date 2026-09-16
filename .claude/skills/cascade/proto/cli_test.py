#!/usr/bin/env python3
"""Drives the `cascade` parser and dispatch table. Starts no server, touches no record."""

from __future__ import annotations

import importlib.machinery
import importlib.util
import io
import json
import sys
from pathlib import Path
from types import ModuleType, SimpleNamespace
from typing import Callable

PROTO_DIR = Path(__file__).resolve().parent
CLI_PATH = PROTO_DIR / "cascade"

FAILURES: list[str] = []


def load_cli() -> ModuleType:
    """The file has no .py extension, so the loader is named explicitly."""
    spec = importlib.util.spec_from_loader(
        "cascade_cli", importlib.machinery.SourceFileLoader("cascade_cli", str(CLI_PATH))
    )
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


cli = load_cli()


def check(name: str, condition: bool, detail: str = "") -> None:
    if condition:
        print(f"PASS {name}")
    else:
        FAILURES.append(name)
        print(f"FAIL {name}{': ' + detail if detail else ''}")


BOARD = {
    "cascades": [{"name": "47-demo", "total": 3, "buckets": {"seal": ["N1"], "builder": []}}],
    "escalated": [{"cascade": "47-demo", "id": "N2", "title": "t", "receiver": "orch", "body": "b", "ts": "z"}],
    "columns": ["seal", "lens_pair", "decompose", "repair", "capped", "builder", "build_qa", "investigate", "stuck"],
}
RECORD = {"id": "N1", "cascade": "47-demo", "title": "t", "status": "OPEN", "comments": [{"author": "a", "ts": "z", "body": "b"}]}


def stub_modules(calls: list[tuple], ok: bool = True) -> Callable[[str], ModuleType]:
    def project_board(root: str, live_only: bool = True) -> dict:
        calls.append(("board", root, live_only))
        return BOARD

    def project_node(root: str, cascade: str, nid: str) -> dict:
        calls.append(("node", root, cascade, nid))
        return dict(RECORD)

    def write_comment(root: str, cascade: str, nid: str, body: str, author: str,
                      receiver: str | None = None, escalate: bool = False, ts: str = "") -> tuple[bool, str]:
        calls.append(("comment", cascade, nid, body, author, receiver, escalate))
        return (ok, "landed" if ok else "node.py refused")

    project = SimpleNamespace(board=project_board, node=project_node)
    write = SimpleNamespace(comment=write_comment)
    server = SimpleNamespace(make_server=lambda *a, **k: (_ for _ in ()).throw(AssertionError("no server in tests")))
    table = {"project": project, "write": write, "server": server}
    return lambda name: table[name]


def run(argv: list[str], stdin: str = "", calls: list[tuple] | None = None,
        ok: bool = True) -> tuple[int, str, str]:
    cli.load_module = stub_modules(calls if calls is not None else [], ok=ok)
    out, err = io.StringIO(), io.StringIO()
    stream_in = io.StringIO(stdin)
    code = cli.main(argv, cli.Io(stream_in, out, err))
    return code, out.getvalue(), err.getvalue()


# --- parsing ---------------------------------------------------------------

parser = cli.build_parser()

# Derived, never listed: a hardcoded expectation here only proves someone edited two places.
_subparsers = [a for a in parser._subparsers._group_actions if hasattr(a, "choices")]
_declared = set(_subparsers[0].choices) if _subparsers else set()
check("dispatch table and parser declare the same subcommands",
      set(cli.COMMANDS) == _declared,
      f"dispatch={sorted(cli.COMMANDS)} parser={sorted(_declared)}")

serve_args = parser.parse_args(["serve"])
check("serve defaults to 127.0.0.1:8787 without --lan",
      (serve_args.host, serve_args.port, serve_args.lan) == ("127.0.0.1", 8787, False),
      str(serve_args))

lan_args = parser.parse_args(["serve", "--lan", "--port", "9001"])
check("serve --lan parses with an explicit port", lan_args.lan and lan_args.port == 9001, str(lan_args))

board_args = parser.parse_args(["board", "--json"])
check("board --json parses", board_args.command == "board" and board_args.json is True, str(board_args))

node_args = parser.parse_args(["node", "47-demo", "N1"])
check("node takes cascade and id positionally",
      (node_args.cascade, node_args.id, node_args.json) == ("47-demo", "N1", False), str(node_args))

comment_args = parser.parse_args(["comment", "47-demo", "N1", "--author", "orch", "--receiver", "sol"])
check("comment parses author and receiver",
      (comment_args.author, comment_args.receiver) == ("orch", "sol"), str(comment_args))

escalate_args = parser.parse_args(["escalate", "47-demo", "N1", "--author", "orch"])
check("escalate parses", escalate_args.command == "escalate", str(escalate_args))

watch_args = parser.parse_args(["watch"])
check("watch defaults to the local board url", watch_args.url == cli.DEFAULT_URL, str(watch_args))

watch_url = parser.parse_args(["watch", "--url", "http://10.0.0.4:8787"])
check("watch --url parses", watch_url.url == "http://10.0.0.4:8787", str(watch_url))


# --- unknown subcommand and missing required args exit non-zero ------------

for bad, label in ((["frobnicate"], "unknown subcommand"), ([], "no subcommand"),
                   (["comment", "c", "n"], "comment without --author")):
    try:
        parser.parse_args(bad)
        check(f"{label} exits non-zero", False, "parse_args returned")
    except SystemExit as exc:
        check(f"{label} exits non-zero", exc.code not in (0, None), f"code={exc.code}")


# --- board output shape ----------------------------------------------------

code, out, err = run(["board", "--json"])
try:
    parsed = json.loads(out)
    json_ok = parsed == BOARD
except json.JSONDecodeError as exc:
    parsed, json_ok = None, False
    err = str(exc)
check("board --json emits the board dict verbatim as JSON on stdout", code == 0 and json_ok, out[:120])

code, human_out, human_err = run(["board"])
check("board without --json emits human text, not JSON", code == 0 and "47-demo" in human_out and not human_out.lstrip().startswith("{"), human_out[:120])
check("board --json and board differ in shape", human_out != out)
check("board keeps stdout clean of diagnostics", human_err == "", human_err)

calls: list[tuple] = []
run(["board"], calls=calls)
check("board passes live_only=True by default", calls and calls[0][2] is True, str(calls))
calls = []
run(["board", "--all"], calls=calls)
check("board --all passes live_only=False", calls and calls[0][2] is False, str(calls))


# --- node output shape -----------------------------------------------------

code, out, _ = run(["node", "47-demo", "N1", "--json"])
check("node --json emits the record as JSON", code == 0 and json.loads(out)["id"] == "N1", out[:120])

code, human_out, _ = run(["node", "47-demo", "N1"])
check("node without --json emits human text", code == 0 and "N1" in human_out and not human_out.lstrip().startswith("{"), human_out[:120])
check("node --json and node differ in shape", human_out != out)

calls = []
run(["node", "47-demo", "N9"], calls=calls)
check("node forwards cascade and id to project.node", calls == [("node", str(cli.DEFAULT_CASCADES_ROOT), "47-demo", "N9")], str(calls))


# --- stdin bodies ----------------------------------------------------------

calls = []
code, out, err = run(["comment", "47-demo", "N1", "--author", "orch"], stdin="from stdin\n", calls=calls)
check("comment reads its body from stdin", code == 0 and calls and calls[0][3] == "from stdin\n", str(calls))
check("comment defaults escalate to False", calls and calls[0][6] is False, str(calls))

calls = []
run(["escalate", "47-demo", "N1", "--author", "orch", "--receiver", "sol"], stdin="urgent", calls=calls)
check("escalate sets escalate=True and forwards the receiver",
      calls and calls[0][6] is True and calls[0][5] == "sol", str(calls))

calls = []
run(["comment", "47-demo", "N1", "--author", "orch", "--escalate"], stdin="urgent", calls=calls)
check("comment --escalate routes to the escalate handler", calls and calls[0][6] is True, str(calls))

code, out, err = run(["comment", "47-demo", "N1", "--author", "orch"], stdin="   \n  ")
check("an empty stdin body is refused non-zero", code != 0 and "empty" in err, f"code={code} err={err!r}")

code, out, err = run(["comment", "47-demo", "N1", "--author", "orch"], stdin="body", ok=False)
check("a write refusal surfaces verbatim on stderr and exits non-zero",
      code == 1 and "node.py refused" in err and out == "", f"code={code} out={out!r} err={err!r}")


# --- watch parses SSE frames into JSON lines -------------------------------

class FakeResponse:
    def __init__(self, blob: bytes) -> None:
        self._lines = blob.splitlines(keepends=True)
        self.status = 200

    def readline(self) -> bytes:
        return self._lines.pop(0) if self._lines else b""


class FakeConnection:
    seen: dict[str, str] = {}

    def __init__(self, host: str, port: int, timeout: float | None = None) -> None:
        self.host, self.port = host, port

    def request(self, method: str, path: str, headers: dict[str, str]) -> None:
        FakeConnection.seen = {"method": method, "path": path, **headers}

    def getresponse(self) -> FakeResponse:
        return FakeResponse(
            b"event: board\ndata: {\"n\": 1}\nid: 7\n\n"
            b": keepalive\n"
            b"event: node\ndata: {\"id\": \"N1\"}\nid: 8\n\n"
        )

    def close(self) -> None:
        pass


real_connection = cli.http.client.HTTPConnection
cli.http.client.HTTPConnection = FakeConnection
try:
    sink = io.StringIO()
    last = cli.stream_once("http://127.0.0.1:8787", "3", sink)
    lines = [json.loads(line) for line in sink.getvalue().splitlines()]
finally:
    cli.http.client.HTTPConnection = real_connection

check("watch emits one JSON line per SSE event", len(lines) == 2, sink.getvalue())
check("watch discriminates events by the SSE event field",
      [line["event"] for line in lines] == ["board", "node"], str(lines))
check("watch parses the data payload", lines[0]["data"] == {"n": 1}, str(lines))
check("watch ignores SSE comment lines", all(line["event"] != "" for line in lines), str(lines))
check("watch returns the last seen id for reconnect", last == "8", last)
check("watch sends Last-Event-ID on reconnect", FakeConnection.seen.get("Last-Event-ID") == "3", str(FakeConnection.seen))
check("watch requests /api/events as an event stream",
      FakeConnection.seen.get("path") == "/api/events" and FakeConnection.seen.get("Accept") == "text/event-stream",
      str(FakeConnection.seen))

code, out, err = run(["watch", "--once", "--url", "http://127.0.0.1:1"])
check("watch survives a dropped connection instead of raising",
      code == 0 and "stream dropped" in err, f"code={code} err={err!r}")


# --- no shell composition --------------------------------------------------

source = CLI_PATH.read_text(encoding="utf-8")
check("no shell composition in the CLI",
      "shell=True" not in source and "os.system" not in source and "os.popen" not in source)

print()
print(f"RESULT: {'FAIL' if FAILURES else 'PASS'}" + (f" ({len(FAILURES)} failed: {', '.join(FAILURES)})" if FAILURES else ""))
sys.exit(1 if FAILURES else 0)
