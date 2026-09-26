#!/usr/bin/env python3
"""Board client: drives the real `hylla serve` over stdio MCP.

Every call is a real tool on Hylla's MCP surface, so the board seen here is the
board the desktop app and phone see. Nothing is cached or invented locally.

Card-scoped tools (`hylla_card_get/comment/outcome`) only run on a serve pinned
to that card, so those calls spawn `hylla serve --card-id --agent-id`.

Not on the MCP surface, so refused loudly rather than faked: move, archive,
labels, parent cards. `list --column` and `search` filter `hylla_board_get`
output client-side.

Usage: python3 -B .claude/tools/board.py --data-dir DIR [--json] <command> ...
"""

from __future__ import annotations

import argparse
import json
import os
import selectors
import subprocess
import sys
import tempfile
import time
from pathlib import Path

DEFAULT_HYLLA = str(Path.home() / ".cargo" / "bin" / "hylla")
DEFAULT_AUTHOR = "orchestrator"
PROTOCOL_VERSION = "2025-06-18"
BOARD_PREFIXES = ("hylla_card_", "hylla_board_", "hylla_question_")

EXIT_OK = 0
EXIT_SERVER = 1
EXIT_UNSUPPORTED = 2


class BoardError(Exception):
    """A failure the caller must see verbatim: server message plus its data."""

    def __init__(self, message: str, data: object = None, exit_code: int = EXIT_SERVER):
        super().__init__(message)
        self.message = message
        self.data = data
        self.exit_code = exit_code


class Unsupported(BoardError):
    def __init__(self, message: str):
        super().__init__(message, {"board_py": "unsupported"}, EXIT_UNSUPPORTED)


class Serve:
    """One `hylla serve` process speaking newline-delimited JSON-RPC on stdio."""

    def __init__(self, hylla: str, data_dir: Path, timeout: float, pin: tuple[str, str] | None):
        self.timeout = timeout
        argv = [hylla, "serve"]
        if pin is not None:
            argv += ["--card-id", pin[0], "--agent-id", pin[1]]
        env = dict(os.environ)
        env["HYLLA_DATA_DIR"] = str(data_dir)
        # A temp file, not a pipe: an undrained stderr pipe can block the server.
        self.stderr = tempfile.TemporaryFile()
        try:
            self.proc = subprocess.Popen(
                argv,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=self.stderr,
                env=env,
            )
        except OSError as e:
            raise BoardError(f"cannot start {argv[0]}: {e}") from e
        self.sel = selectors.DefaultSelector()
        self.sel.register(self.proc.stdout, selectors.EVENT_READ)
        self.buf = b""
        self.next_id = 0

    def stderr_tail(self, limit: int = 4000) -> str:
        self.stderr.seek(0)
        text = self.stderr.read().decode("utf-8", "replace").strip()
        return text[-limit:]

    def _died(self, waiting_for: str) -> BoardError:
        code = self.proc.poll()
        tail = self.stderr_tail()
        return BoardError(
            f"hylla serve exited (code {code}) while waiting for {waiting_for}"
            + (f":\n{tail}" if tail else " with no stderr"),
            {"exit_code": code},
        )

    def _send(self, msg: dict) -> None:
        try:
            self.proc.stdin.write(json.dumps(msg).encode() + b"\n")
            self.proc.stdin.flush()
        except BrokenPipeError:
            raise self._died(msg.get("method", "a write")) from None

    def _read_line(self, waiting_for: str) -> dict:
        deadline = time.monotonic() + self.timeout
        while b"\n" not in self.buf:
            left = deadline - time.monotonic()
            if left <= 0:
                raise BoardError(
                    f"no reply to {waiting_for} within {self.timeout}s; stderr:\n{self.stderr_tail()}"
                )
            if not self.sel.select(left):
                continue
            chunk = os.read(self.proc.stdout.fileno(), 65536)
            if not chunk:
                raise self._died(waiting_for)
            self.buf += chunk
        line, self.buf = self.buf.split(b"\n", 1)
        try:
            return json.loads(line)
        except json.JSONDecodeError as e:
            raise BoardError(f"non-JSON line on serve stdout: {line[:200]!r}") from e

    def request(self, method: str, params: dict) -> dict:
        self.next_id += 1
        rid = self.next_id
        self._send({"jsonrpc": "2.0", "id": rid, "method": method, "params": params})
        while True:
            msg = self._read_line(method)
            if msg.get("id") != rid or "method" in msg:
                continue  # server notifications or requests: not ours
            if "error" in msg:
                err = msg["error"]
                raise BoardError(err.get("message", str(err)), err.get("data"))
            return msg.get("result", {})

    def start(self) -> None:
        self.request(
            "initialize",
            {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {"name": "board.py", "version": "1"},
            },
        )
        self._send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def call(self, tool: str, arguments: dict) -> object:
        result = self.request("tools/call", {"name": tool, "arguments": arguments})
        text = "".join(c.get("text", "") for c in result.get("content", []) if c.get("type") == "text")
        if result.get("isError"):
            raise BoardError(f"`{tool}` failed: {text}", result.get("structuredContent"))
        if "structuredContent" in result:
            return result["structuredContent"]
        try:
            return json.loads(text)
        except json.JSONDecodeError:
            return text

    def close(self) -> None:
        try:
            self.proc.stdin.close()
        except OSError:
            pass
        try:
            self.proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
        self.sel.close()
        self.stderr.close()


class Board:
    def __init__(self, args: argparse.Namespace):
        self.hylla = args.hylla
        self.data_dir = Path(args.data_dir)
        self.author = args.author
        self.timeout = args.timeout
        if not self.data_dir.is_dir():
            raise BoardError(
                f"data dir {self.data_dir} does not exist; board.py never creates one "
                "(pass the data dir the desktop app or a scratch copy uses)",
                {"board_py": "data-dir-missing", "data_dir": str(self.data_dir)},
            )

    def _with(self, pin, fn):
        serve = Serve(self.hylla, self.data_dir, self.timeout, pin)
        try:
            serve.start()
            return fn(serve)
        finally:
            serve.close()

    def call(self, tool: str, arguments: dict, card: str | None = None) -> object:
        pin = (card, self.author) if card is not None else None
        return self._with(pin, lambda s: s.call(tool, arguments))

    def tools(self) -> list[dict]:
        listed = self._with(None, lambda s: s.request("tools/list", {}))
        return [t for t in listed.get("tools", []) if t["name"].startswith(BOARD_PREFIXES)]

    def board(self) -> dict:
        return self.call("hylla_board_get", {})


def card_line(c: dict) -> str:
    open_q = sum(1 for q in c.get("questions", []) if q.get("open"))
    title = c.get("title") or (c.get("body") or "").partition("\n")[0][:60]
    extra = f"  {len(c.get('comments', []))}c" + (f" {open_q}q open" if open_q else "")
    return f"{c['card_id']}  [{c.get('column') or '-'}]  {title}{extra}"


def matches(card: dict, needle: str) -> bool:
    texts = [card.get("title") or "", card.get("body") or "", card["card_id"]]
    for group in ("comments", "outcomes"):
        texts += [e.get("body", "") for e in card.get(group, [])]
    for q in card.get("questions", []):
        texts += [q.get("title") or "", q.get("body", "")]
        texts += [a.get("body", "") for a in q.get("answers", [])]
    return any(needle in t.lower() for t in texts)


def render_card(c: dict) -> str:
    lines = [card_line(c), f"author: {c['author']}  node: {c['node_id']}"]
    if c.get("branch"):
        lines.append(f"branch: {c['branch']}")
    lines += ["", c.get("body", "")]
    for e in c.get("comments", []):
        lines.append(f"- comment ({e['author']}): {e['body']}")
    for q in c.get("questions", []):
        state = "OPEN" if q.get("open") else "answered"
        lines.append(f"- question {q['node_id']} [{state}] ({q['author']}): {q.get('title') or q['body']}")
        for a in q.get("answers", []):
            lines.append(f"    answer ({a['author']}): {a['body']}")
    for e in c.get("outcomes", []):
        lines.append(f"- outcome ({e['author']}): {e['body']}")
    return "\n".join(lines)


def run(args: argparse.Namespace) -> tuple[object, str]:
    """Returns (json payload, human text)."""
    cmd = args.cmd
    if cmd == "move":
        raise Unsupported(
            "move: no MCP tool moves a card. WorkGraph::move_card exists but only the desktop "
            "app / devserver call it; add a hylla_card_move tool to use it from here"
        )
    if cmd == "archive":
        raise Unsupported(
            "archive: the board has no archive or delete operation on any surface yet (DL-391 item 1 "
            "requires one)"
        )
    if cmd == "create" and (args.label or args.parent):
        raise Unsupported(
            "create: cards carry no labels and no parent on the MCP surface; "
            "use --work-ref <node_id> to link related work nodes"
        )
    if cmd == "list" and args.label:
        raise Unsupported("list --label: cards carry no labels")

    board = Board(args)
    if cmd == "tools":
        tools = board.tools()
        return tools, "\n".join(f"{t['name']}: {t.get('description', '')}" for t in tools)
    if cmd in ("list", "search"):
        out = board.board()
        cards = out["cards"]
        if cmd == "list" and args.column:
            cards = [c for c in cards if c.get("column") == args.column]
        if cmd == "search":
            needle = args.text.lower()
            cards = [c for c in cards if matches(c, needle)]
        payload = {"cards": cards, "truncated": out.get("truncated", False)}
        text = "\n".join(card_line(c) for c in cards) or "(no cards)"
        return payload, text
    if cmd == "get":
        card = board.call("hylla_card_get", {"card_id": args.id}, card=args.id)
        return card, render_card(card)
    if cmd == "create":
        params = {
            "author": board.author,
            "column": args.column,
            "title": args.title,
            "body": args.body,
            "work_refs": args.work_ref or [],
        }
        if args.id:
            params["card_id"] = args.id
        out = board.call("hylla_card_create", params)
        return out, f"created {out['card_id']} in {args.column}"
    if cmd in ("comment", "outcome"):
        tool = f"hylla_card_{cmd}"
        out = board.call(
            tool, {"card_id": args.id, "agent_id": board.author, "body": args.body}, card=args.id
        )
        return out, f"{cmd} {out['node_id']} on {args.id}"
    if cmd == "ask":
        out = board.call(
            "hylla_question_ask",
            {"card_id": args.card, "author": board.author, "title": args.title, "body": args.body},
        )
        n = out.get("notify") or {}
        note = n.get("status", "?") + (f" ({n['error']})" if n.get("error") else "")
        return out, f"asked {out['node_id']} on {args.card}; notify: {note}"
    if cmd == "answer":
        params = {"question_id": args.id, "author": board.author, "body": args.body}
        if args.follow_up_title:
            params["follow_up"] = {"title": args.follow_up_title}
        out = board.call("hylla_question_answer", params)
        return out, f"{out['kind']} {out['node_id']} on question {args.id}"
    raise Unsupported(f"unknown command {cmd}")


def parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(prog="board.py", description="Hylla board over real MCP.")
    p.add_argument("--data-dir", required=True, help="Hylla data dir (HYLLA_DATA_DIR); never created")
    p.add_argument("--hylla", default=DEFAULT_HYLLA, help=f"hylla binary (default {DEFAULT_HYLLA})")
    p.add_argument("--as", dest="author", default=DEFAULT_AUTHOR, help="author / agent id")
    p.add_argument("--json", action="store_true", help="JSON on stdout")
    p.add_argument("--timeout", type=float, default=60.0, help="seconds per server reply")
    sub = p.add_subparsers(dest="cmd", required=True)
    sub.add_parser("tools", help="list board tools")
    s = sub.add_parser("list", help="all cards")
    s.add_argument("--column")
    s.add_argument("--label")
    s = sub.add_parser("get", help="one card with comments, questions, outcomes")
    s.add_argument("id")
    s = sub.add_parser("create", help="post a card")
    s.add_argument("--title", required=True)
    s.add_argument("--body", required=True)
    s.add_argument("--column", default="backlog")
    s.add_argument("--id", help="card key; omitted mints one")
    s.add_argument("--work-ref", action="append", help="related work node id")
    s.add_argument("--label", action="append")
    s.add_argument("--parent")
    s = sub.add_parser("move", help="UNSUPPORTED: no MCP move tool")
    s.add_argument("id")
    s.add_argument("column")
    for name in ("comment", "outcome"):
        s = sub.add_parser(name, help=f"add a {name} to a card")
        s.add_argument("id")
        s.add_argument("--body", required=True)
    s = sub.add_parser("ask", help="question to the developer on a card")
    s.add_argument("--card", required=True)
    s.add_argument("--title", required=True, help="one line; what the push shows")
    s.add_argument("--body", required=True)
    s = sub.add_parser("answer", help="answer a question by node id")
    s.add_argument("id")
    s.add_argument("--body", required=True)
    s.add_argument("--follow-up-title", help="reply with a follow-up question instead")
    s = sub.add_parser("archive", help="UNSUPPORTED: no archive/delete on the board")
    s.add_argument("id")
    s = sub.add_parser("search", help="case-insensitive text search over the board (client-side)")
    s.add_argument("text")
    return p


def main(argv: list[str] | None = None) -> int:
    args = parser().parse_args(argv)
    try:
        payload, text = run(args)
    except BoardError as e:
        if args.json:
            print(json.dumps({"error": e.message, "data": e.data}))
        print(f"board.py: {e.message}", file=sys.stderr)
        if e.data:
            print(f"board.py: data: {json.dumps(e.data)}", file=sys.stderr)
        return e.exit_code
    print(json.dumps(payload, indent=2) if args.json else text)
    return EXIT_OK


if __name__ == "__main__":
    sys.exit(main())
