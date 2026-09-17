"""Socket-free tests: routes are driven through the handler class, the stream is
tested at the queue layer where its real failure modes live."""

from __future__ import annotations

import io
import json
import queue
import sys
import tempfile
import threading
import time
import types
from http.server import BaseHTTPRequestHandler
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))

import server  # noqa: E402

FAILURES: list[str] = []


def check(name: str, ok: bool, detail: str = "") -> None:
    print(f"{'PASS' if ok else 'FAIL'}: {name}{'' if ok else '  -- ' + detail}")
    if not ok:
        FAILURES.append(name)


# --- sibling stubs ---------------------------------------------------------


class _Calls:
    def __init__(self) -> None:
        self.comment_args: list[tuple[Any, ...]] = []
        self.comment_result: tuple[bool, str] = (True, "landed")
        self.node_result: dict[str, Any] = {"id": "N1", "comments": []}


CALLS = _Calls()


def _install_stubs() -> None:
    project = types.ModuleType("project")

    def board(cascades_root: str, live_only: bool = True) -> dict[str, Any]:
        return {"cascades": [], "escalated": [], "columns": ["seal"], "live_only": live_only}

    def graph(cascades_root: str, cascade: str | None = None,
              limit: int | None = None) -> dict[str, Any]:
        return {"nodes": [], "edges": [], "cascade": cascade, "limit": limit}

    def node(cascades_root: str, cascade: str, nid: str) -> dict[str, Any]:
        return CALLS.node_result

    project.board = board  # type: ignore[attr-defined]
    project.graph = graph  # type: ignore[attr-defined]
    project.node = node  # type: ignore[attr-defined]

    write = types.ModuleType("write")

    def comment(
        cascades_root: str,
        cascade: str,
        nid: str,
        body: str,
        author: str,
        receiver: str | None = None,
        escalate: bool = False,
        ts: str = "",
    ) -> tuple[bool, str]:
        CALLS.comment_args.append((cascades_root, cascade, nid, body, author, receiver, escalate, ts))
        return CALLS.comment_result

    write.comment = comment  # type: ignore[attr-defined]

    sys.modules["project"] = project
    sys.modules["write"] = write


# --- request driver --------------------------------------------------------


class _Sink(io.RawIOBase):
    """Thread-safe stand-in for wfile: the stream test reads while a worker writes."""

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._chunks: list[bytes] = []

    def write(self, data: Any) -> int:  # type: ignore[override]
        with self._lock:
            self._chunks.append(bytes(data))
        return len(data)

    def writable(self) -> bool:
        return True

    def snapshot(self) -> bytes:
        with self._lock:
            return b"".join(self._chunks)


def _drive(handler_cls: type[BaseHTTPRequestHandler], raw: bytes, sink: _Sink | None = None) -> bytes:
    out = sink if sink is not None else _Sink()

    class H(handler_cls):  # type: ignore[valid-type,misc]
        def __init__(self) -> None:
            self.rfile = io.BytesIO(raw)
            self.wfile = out
            self.connection = None
            self.request = None
            self.client_address = ("127.0.0.1", 0)
            self.server = None
            self.close_connection = True
            self.handle_one_request()

        def log_message(self, fmt: str, *args: Any) -> None:
            return

    H()
    return out.snapshot()


def _status(raw: bytes) -> int:
    return int(raw.split(b"\r\n", 1)[0].split(b" ")[1])


def _body(raw: bytes) -> bytes:
    return raw.split(b"\r\n\r\n", 1)[1]


def _get(handler_cls: type[BaseHTTPRequestHandler], path: str, headers: str = "") -> bytes:
    return _drive(handler_cls, f"GET {path} HTTP/1.0\r\n{headers}\r\n".encode())


def _post(handler_cls: type[BaseHTTPRequestHandler], path: str, body: bytes, length: int | None = None) -> bytes:
    n = len(body) if length is None else length
    head = f"POST {path} HTTP/1.0\r\nContent-Type: application/json\r\nContent-Length: {n}\r\n\r\n"
    return _drive(handler_cls, head.encode() + body)


# --- hub tests -------------------------------------------------------------


def test_encode_event() -> None:
    raw = server.encode_event(7, "board", '{"a":1}')
    check("encode_event carries id, event and data", raw == b'id: 7\nevent: board\ndata: {"a":1}\n\n', repr(raw))
    multi = server.encode_event(8, "comment", "one\ntwo")
    check(
        "encode_event splits a multiline payload into data: lines",
        multi == b"id: 8\nevent: comment\ndata: one\ndata: two\n\n",
        repr(multi),
    )


def test_fanout() -> None:
    hub = server._Hub()
    a = hub.subscribe()
    b = hub.subscribe()
    hub.publish("board", {"n": 1})
    ea, eb = a.q.get_nowait(), b.q.get_nowait()
    check("publish reaches every subscriber", ea == eb and ea[1] == "board", f"{ea} {eb}")
    check("event ids start at 1", ea[0] == 1, str(ea))
    hub.unsubscribe(a)
    hub.publish("comment", {"n": 2})
    check("unsubscribed queue receives nothing further", a.q.empty(), "stale subscriber still fed")
    check("remaining subscriber still fed", b.q.get_nowait()[1] == "comment")


def test_overflow_drop() -> None:
    hub = server._Hub()
    slow = hub.subscribe()
    fast = hub.subscribe()
    for i in range(server.SUBSCRIBER_QUEUE_MAX + 5):
        hub.publish("board", {"i": i})
        try:
            fast.q.get_nowait()
        except queue.Empty:
            pass
    check("slow subscriber dropped rather than blocking publisher", slow.dropped, "still live")
    check("drop carries a logged reason", "exceeded" in slow.reason, slow.reason)
    check("fast subscriber survives the drop", not fast.dropped and hub.subscriber_count() == 1)


def test_replay() -> None:
    hub = server._Hub()
    for i in range(3):
        hub.publish("board", {"i": i})
    late = hub.subscribe(last_event_id=1)
    got = [late.q.get_nowait()[0], late.q.get_nowait()[0]]
    check("Last-Event-ID replays only later events", got == [2, 3] and late.q.empty(), str(got))
    fresh = hub.subscribe()
    check("a subscriber with no Last-Event-ID gets no replay", fresh.q.empty())
    ahead = hub.subscribe(last_event_id=99)
    check("a Last-Event-ID beyond the ring replays nothing", ahead.q.empty())


def test_ring_is_bounded() -> None:
    hub = server._Hub()
    for i in range(server.REPLAY_RING_MAX + 10):
        hub.publish("board", {"i": i})
    sub = hub.subscribe(last_event_id=0)
    drained = 0
    while not sub.q.empty():
        sub.q.get_nowait()
        drained += 1
    check(
        "replay ring is bounded",
        drained <= server.REPLAY_RING_MAX,
        f"replayed {drained}",
    )


def test_close_all() -> None:
    hub = server._Hub()
    sub = hub.subscribe()
    hub.close_all()
    check("close_all delivers the stream sentinel", sub.q.get_nowait() is None)
    check("close_all clears the subscriber table", hub.subscriber_count() == 0)


def test_publish_rejects_unknown_type() -> None:
    try:
        server.publish("nonsense", {})
        check("publish refuses an undeclared event type", False, "accepted 'nonsense'")
    except ValueError as exc:
        check("publish refuses an undeclared event type", "nonsense" in str(exc), str(exc))


def test_within() -> None:
    root = Path("/Users/x/WebRoot")
    check("case-varied prefix is inside (APFS)", server._within(root, Path("/users/x/webroot/a.js")))
    check("sibling directory is outside", not server._within(root, Path("/Users/x/WebRootEvil/a.js")))
    check("parent escape is outside", not server._within(root, Path("/Users/x/secret")))


def test_lan_ip() -> None:
    ip = server.lan_ip()
    octets = ip.split(".")
    check("lan_ip returns a dotted quad", len(octets) == 4 and all(o.isdigit() for o in octets), ip)


def test_protocol_and_daemon() -> None:
    cls = server.make_handler("/tmp/cascades", "/tmp/web")
    check("handler stays on HTTP/1.0 for the open-ended stream", cls.protocol_version == "HTTP/1.0")
    check("server sets daemon_threads", server.BoardServer.daemon_threads is True)


# --- route tests -----------------------------------------------------------


def test_routes(webroot: Path) -> None:
    cls = server.make_handler("/tmp/cascades", str(webroot))

    raw = _get(cls, "/api/board")
    check("GET /api/board is 200 JSON", _status(raw) == 200 and json.loads(_body(raw))["columns"] == ["seal"], raw[:80].decode())

    raw = _get(cls, "/api/board?live_only=0")
    check("live_only=0 reaches project.board", json.loads(_body(raw))["live_only"] is False)

    raw = _get(cls, "/api/graph?cascade=31-foo")
    check("GET /api/graph passes the cascade through", json.loads(_body(raw))["cascade"] == "31-foo")

    raw = _get(cls, "/api/node?cascade=c&id=N1")
    check("GET /api/node returns the record", _status(raw) == 200 and json.loads(_body(raw))["id"] == "N1")

    raw = _get(cls, "/api/node?cascade=c")
    check("GET /api/node without id is 400", _status(raw) == 400, str(_status(raw)))

    CALLS.node_result = {"error": "no such node"}
    raw = _get(cls, "/api/node?cascade=c&id=NOPE")
    check(
        "an unreadable node is 404 carrying node.py's message",
        _status(raw) == 404 and json.loads(_body(raw))["error"] == "no such node",
        raw[:80].decode(),
    )
    CALLS.node_result = {"id": "N1", "comments": []}

    raw = _get(cls, "/")
    check("GET / serves index.html", _status(raw) == 200 and b"<title>board" in _body(raw))

    raw = _get(cls, "/assets/app.js")
    check("GET /assets serves a static file", _status(raw) == 200 and _body(raw) == b"console.log(1)")
    check("asset carries its mime type", b"text/javascript" in raw or b"application/javascript" in raw)

    raw = _get(cls, "/assets/../../etc/passwd")
    check("traversal out of webroot is refused", _status(raw) == 403, str(_status(raw)))

    raw = _get(cls, "/assets/nested/../../outside.txt")
    check("traversal via a nested segment is refused", _status(raw) == 403, str(_status(raw)))

    raw = _get(cls, "/assets/missing.js")
    check("a missing asset is 404", _status(raw) == 404)

    raw = _get(cls, "/nope")
    check("an unknown route is 404", _status(raw) == 404)

    raw = _drive(cls, b"POST /nope HTTP/1.0\r\nContent-Length: 2\r\n\r\n{}")
    check("an unknown POST route is 404", _status(raw) == 404)


def test_comment_route(webroot: Path) -> None:
    cls = server.make_handler("/tmp/cascades", str(webroot))
    before = server._HUB.last_event_id()

    CALLS.comment_args.clear()
    CALLS.comment_result = (True, "landed")
    payload = json.dumps(
        {"cascade": "31-foo", "id": "N1", "body": "looks right", "author": "dev", "receiver": "orch"}
    ).encode()
    raw = _post(cls, "/api/comment", payload)
    check("POST /api/comment is 200 on success", _status(raw) == 200 and json.loads(_body(raw))["ok"] is True, raw[:90].decode())
    check("write.comment received the fields verbatim", CALLS.comment_args[0][1:6] == ("31-foo", "N1", "looks right", "dev", "orch"), str(CALLS.comment_args))
    check("a landed comment publishes two events", server._HUB.last_event_id() == before + 2, str(server._HUB.last_event_id() - before))

    sub = server._HUB.subscribe(last_event_id=before)
    kinds = [sub.q.get_nowait()[1], sub.q.get_nowait()[1]]
    server._HUB.unsubscribe(sub)
    # The second event announces a TOUCHED NODE, not a board. Publishing it as `board` handed the
    # client a payload with no columns, which it rendered as a board with no work in it.
    check("a plain comment publishes comment then node", kinds == ["comment", "node"], str(kinds))

    before = server._HUB.last_event_id()
    esc = json.dumps(
        {"cascade": "c", "id": "N2", "body": "need a ruling", "author": "orch", "receiver": "dev", "escalate": True}
    ).encode()
    raw = _post(cls, "/api/comment", esc)
    sub = server._HUB.subscribe(last_event_id=before)
    kinds = [sub.q.get_nowait()[1], sub.q.get_nowait()[1]]
    server._HUB.unsubscribe(sub)
    check("an escalation publishes escalate then node", _status(raw) == 200 and kinds == ["escalate", "node"], str(kinds))

    raw = _post(cls, "/api/comment", json.dumps({"cascade": "c", "id": "N1", "author": "dev"}).encode())
    check(
        "a missing body field is refused by name",
        _status(raw) == 400 and "body" in json.loads(_body(raw))["error"],
        raw[:120].decode(),
    )

    raw = _post(cls, "/api/comment", json.dumps({"cascade": "c", "id": "N", "body": "b", "author": "a", "escalate": True}).encode())
    check("escalate without receiver is refused", _status(raw) == 400 and "receiver" in json.loads(_body(raw))["error"])

    raw = _post(cls, "/api/comment", b"{not json")
    check("an unparseable body is 400", _status(raw) == 400 and "not JSON" in json.loads(_body(raw))["error"])

    raw = _post(cls, "/api/comment", json.dumps(["a"]).encode())
    check("a non-object body is 400", _status(raw) == 400)

    raw = _post(cls, "/api/comment", b"", length=0)
    check("an empty body is 400", _status(raw) == 400)

    raw = _post(cls, "/api/comment", b"x" * 16, length=server.MAX_BODY_BYTES + 1)
    check("an oversized body is 413", _status(raw) == 413, str(_status(raw)))

    before = server._HUB.last_event_id()
    CALLS.comment_result = (False, "node.py: refuses an empty body")
    raw = _post(cls, "/api/comment", json.dumps({"cascade": "c", "id": "N", "body": " ", "author": "a"}).encode())
    check(
        "write.comment's refusal is returned verbatim with a 4xx",
        _status(raw) == 400 and json.loads(_body(raw))["error"] == "node.py: refuses an empty body",
        raw[:140].decode(),
    )
    check("a refused comment publishes nothing", server._HUB.last_event_id() == before)
    CALLS.comment_result = (True, "landed")


def test_event_stream(webroot: Path) -> None:
    cls = server.make_handler("/tmp/cascades", str(webroot))
    sink = _Sink()
    before = server._HUB.last_event_id()

    worker = threading.Thread(
        target=_drive,
        args=(cls, f"GET /api/events HTTP/1.0\r\nLast-Event-ID: {before}\r\n\r\n".encode(), sink),
        daemon=True,
    )
    worker.start()

    deadline = time.monotonic() + 5.0
    while server._HUB.subscriber_count() == 0 and time.monotonic() < deadline:
        time.sleep(0.01)
    check("the stream route registers a subscriber", server._HUB.subscriber_count() == 1)

    server.publish("board", {"hello": "world"})
    while b"event: board" not in sink.snapshot() and time.monotonic() < deadline:
        time.sleep(0.01)

    server.shutdown_streams()
    worker.join(timeout=5.0)
    out = sink.snapshot()

    check("stream worker exits on shutdown_streams", not worker.is_alive())
    check("stream declares text/event-stream", b"text/event-stream" in out, out[:120].decode(errors="replace"))
    check("stream forbids caching", b"Cache-Control: no-cache" in out)
    check("stream sends no Content-Length", b"Content-Length" not in out)
    check("stream opens with an SSE comment", b": open\n\n" in out)
    check(
        "a published event reaches the socket with its id",
        f"id: {before + 1}\nevent: board\n".encode() in out and b'"hello"' in out,
        out[-200:].decode(errors="replace"),
    )


def test_record_watch() -> None:
    """The watcher publishes on a record change and stays silent otherwise.

    WHY BOTH HALVES: a watcher that fires on every tick looks identical to a working one when
    you only check that an event arrived, and it would wake every viewer forever.
    """
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        cascade = root / "01-fixture"
        cascade.mkdir()
        rec = cascade / "A.json"
        rec.write_text('{"id": "A"}', encoding="utf-8")

        first = server.records_fingerprint(str(root))
        check("fingerprint counts a record", first[0] == 1, str(first))
        check("fingerprint is stable when nothing changes",
              server.records_fingerprint(str(root)) == first, "fingerprint moved on its own")

        rec.write_text('{"id": "A", "status": "complete"}', encoding="utf-8")
        changed = server.records_fingerprint(str(root))
        check("fingerprint moves when a record is rewritten", changed != first,
              f"{first} -> {changed}")

        (cascade / ".hidden.json").write_text("{}", encoding="utf-8")
        (cascade / "notes.txt").write_text("x", encoding="utf-8")
        check("dotfiles and non-records are ignored",
              server.records_fingerprint(str(root))[0] == 1, "non-record counted")

        hub_sub = server._HUB.subscribe()
        stop, thread = server.watch_records(str(root), interval=0.05)
        try:
            (cascade / "B.json").write_text('{"id": "B"}', encoding="utf-8")
            got = hub_sub.q.get(timeout=3.0)
            check("a record write publishes a board event", got[1] == "board", str(got))
            check("the watcher is a daemon thread", thread.daemon, "watcher would block exit")
            time.sleep(0.3)
            check("no further event without a change", hub_sub.q.empty(),
                  "watcher republishes on every tick")
        finally:
            stop.set()
            server._HUB.unsubscribe(hub_sub)
        thread.join(timeout=2.0)
        check("the watcher stops when asked", not thread.is_alive(), "watcher outlived its stop")


def test_make_server_starts_the_watcher() -> None:
    """`make_server` is what the `cascade serve` CLI calls, so the watcher must start THERE.

    Measured: with the watcher started only in this module's `_main`, a real record write through
    `node.py` published nothing, because the CLI never runs `_main`.
    """
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "01-fixture").mkdir()
        (root / "web").mkdir()
        srv = server.make_server(str(root), "127.0.0.1", 0, str(root / "web"), watch_interval=0.05)
        try:
            check("make_server exposes a watcher stop", srv.stop_watch is not None,
                  "no stop handle — the CLI path would run unwatched")
            names = [t.name for t in threading.enumerate()]
            check("make_server started the record watcher",
                  "cascade-record-watch" in names, str(names))
            sub = server._HUB.subscribe()
            try:
                (root / "01-fixture" / "C.json").write_text('{"id": "C"}', encoding="utf-8")
                got = sub.q.get(timeout=3.0)
                check("a write reaches the stream through make_server", got[1] == "board", str(got))
            finally:
                server._HUB.unsubscribe(sub)
        finally:
            srv.server_close()
        check("server_close stops the watcher", srv.stop_watch.is_set(), "watcher left running")


def main() -> int:
    _install_stubs()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        webroot = root / "web"
        (webroot / "nested").mkdir(parents=True)
        (webroot / "index.html").write_text("<title>board</title>", encoding="utf-8")
        (webroot / "app.js").write_text("console.log(1)", encoding="utf-8")
        (root / "outside.txt").write_text("secret", encoding="utf-8")

        test_encode_event()
        test_fanout()
        test_overflow_drop()
        test_replay()
        test_ring_is_bounded()
        test_close_all()
        test_publish_rejects_unknown_type()
        test_within()
        test_lan_ip()
        test_protocol_and_daemon()
        test_routes(webroot)
        test_comment_route(webroot)
        test_event_stream(webroot)
        test_record_watch()
        test_make_server_starts_the_watcher()

    print(f"RESULT: {'FAIL' if FAILURES else 'PASS'}")
    if FAILURES:
        print("failed: " + ", ".join(FAILURES))
    return 1 if FAILURES else 0


if __name__ == "__main__":
    raise SystemExit(main())
