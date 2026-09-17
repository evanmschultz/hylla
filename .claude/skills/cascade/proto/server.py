"""Local board server: read-only projections, one write route, one SSE stream.

Stdlib only. The stream is the reattach path after a compaction, so event ids and
the replay ring are load-bearing, not decoration.
"""

from __future__ import annotations

import importlib
import json
import mimetypes
import os
import queue
import socket
import sys
import threading
from collections import deque
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from types import ModuleType
from typing import Any
from urllib.parse import parse_qs, unquote, urlsplit

MAX_BODY_BYTES = 64 * 1024
SUBSCRIBER_QUEUE_MAX = 256
REPLAY_RING_MAX = 512
HEARTBEAT_SECONDS = 15.0
# `board` CARRIES A WHOLE BOARD; `node` CARRIES A TOUCHED NODE. Sending a node touch under `board`
# handed the client a payload with no cascades and no columns, which it dutifully rendered — so the
# single action this tool exists for blanked the view behind it.
EVENT_TYPES = ("board", "node", "comment", "escalate")

_SKILL_DIR = Path(__file__).resolve().parent


def _sibling(name: str) -> ModuleType:
    """Imported at call time: a read route must not fail to load because an
    unrelated sibling is mid-edit."""
    if str(_SKILL_DIR) not in sys.path:
        sys.path.insert(0, str(_SKILL_DIR))
    return importlib.import_module(name)


class _Subscriber:
    __slots__ = ("sid", "q", "dropped", "reason")

    def __init__(self, sid: int) -> None:
        self.sid = sid
        self.q: queue.Queue[tuple[int, str, str] | None] = queue.Queue(
            maxsize=SUBSCRIBER_QUEUE_MAX
        )
        self.dropped = False
        self.reason = ""


class _Hub:
    """Fan-out with a bounded per-subscriber queue.

    A consumer that stops draining is evicted rather than allowed to apply
    backpressure to the publisher: one stalled phone must not stop the board.
    """

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._subs: dict[int, _Subscriber] = {}
        self._ring: deque[tuple[int, str, str]] = deque(maxlen=REPLAY_RING_MAX)
        self._next_sid = 1
        self._next_eid = 1
        self.drops: list[tuple[int, str]] = []

    def subscribe(self, last_event_id: int | None = None) -> _Subscriber:
        with self._lock:
            sub = _Subscriber(self._next_sid)
            self._next_sid += 1
            if last_event_id is not None:
                for event in self._ring:
                    if event[0] <= last_event_id:
                        continue
                    try:
                        sub.q.put_nowait(event)
                    except queue.Full:
                        break
            self._subs[sub.sid] = sub
            return sub

    def unsubscribe(self, sub: _Subscriber) -> None:
        with self._lock:
            self._subs.pop(sub.sid, None)

    def publish(self, event_type: str, payload: dict[str, Any]) -> int:
        data = json.dumps(payload, separators=(",", ":"), default=str)
        with self._lock:
            eid = self._next_eid
            self._next_eid += 1
            event = (eid, event_type, data)
            self._ring.append(event)
            for sub in list(self._subs.values()):
                try:
                    sub.q.put_nowait(event)
                except queue.Full:
                    sub.dropped = True
                    sub.reason = (
                        f"subscriber {sub.sid} exceeded {SUBSCRIBER_QUEUE_MAX} "
                        f"queued events at event {eid}"
                    )
                    self._subs.pop(sub.sid, None)
                    self.drops.append((sub.sid, sub.reason))
                    _log(sub.reason)
            return eid

    def close_all(self) -> None:
        with self._lock:
            for sub in list(self._subs.values()):
                sub.dropped = True
                sub.reason = "server shutdown"
                try:
                    sub.q.put_nowait(None)
                except queue.Full:
                    pass
            self._subs.clear()

    def subscriber_count(self) -> int:
        with self._lock:
            return len(self._subs)

    def last_event_id(self) -> int:
        with self._lock:
            return self._next_eid - 1


_HUB = _Hub()


def _log(message: str) -> None:
    print(f"[board] {message}", file=sys.stderr, flush=True)


def publish(event_type: str, payload: dict[str, Any]) -> None:
    """Fan an event out to every live SSE subscriber and into the replay ring."""
    if event_type not in EVENT_TYPES:
        raise ValueError(f"unknown event type {event_type!r}; expected one of {EVENT_TYPES}")
    _HUB.publish(event_type, payload)


def shutdown_streams() -> None:
    """Release every open stream so the process can exit."""
    _HUB.close_all()


def records_fingerprint(cascades_root: str) -> tuple[int, float, int]:
    """(record count, newest mtime, total bytes) across every cascade directory.

    Cheap enough to run every few seconds: one `scandir` per cascade dir, no file is opened.
    Bytes are in the tuple because an edit that preserves both the count and the mtime second
    still moves the size, and `node.py` rewrites a record wholesale.
    """
    count, newest, size = 0, 0.0, 0
    try:
        dirs = [e.path for e in os.scandir(cascades_root) if e.is_dir()]
    except OSError:
        return (0, 0.0, 0)
    for d in dirs:
        try:
            entries = list(os.scandir(d))
        except OSError:
            continue
        for e in entries:
            if not e.name.endswith(".json") or e.name.startswith("."):
                continue
            try:
                st = e.stat()
            except OSError:
                continue
            count += 1
            size += st.st_size
            newest = max(newest, st.st_mtime)
    return (count, newest, size)


def watch_records(cascades_root: str, interval: float = 3.0, stop: threading.Event | None = None):
    """Publish a `board` event whenever the records change on disk.

    WHY THIS EXISTS: agents write records through `node.py`, which knows nothing about this
    server, so without a watcher the ONLY publisher is a board comment and every viewer shows
    stale work. Polling a fingerprint is the simple thing that works for every writer, including
    ones that never import this module.
    """
    stop = stop or threading.Event()
    thread = threading.Thread(
        target=_watch_loop, args=(cascades_root, interval, stop), daemon=True,
        name="cascade-record-watch")
    thread.start()
    return stop, thread


def _watch_loop(cascades_root: str, interval: float, stop: threading.Event) -> None:
    last = records_fingerprint(cascades_root)
    while not stop.wait(interval):
        current = records_fingerprint(cascades_root)
        if current == last:
            continue
        publish("board", {"reason": "records changed", "records": current[0],
                          "bytes": current[2]})
        last = current


def encode_event(eid: int, event_type: str, data: str) -> bytes:
    lines = [f"id: {eid}", f"event: {event_type}"]
    lines.extend(f"data: {chunk}" for chunk in data.split("\n"))
    return ("\n".join(lines) + "\n\n").encode("utf-8")


def lan_ip() -> str:
    """Local address the LAN would route from. TEST-NET-1 is unroutable and the
    socket is never sent on, so this discovers a route without traffic."""
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    try:
        sock.connect(("192.0.2.1", 9))
        return str(sock.getsockname()[0])
    except OSError:
        return "127.0.0.1"
    finally:
        sock.close()


def _within(root: Path, candidate: Path) -> bool:
    """APFS is case-insensitive, so a case-varied prefix is the same directory."""
    root_parts = [part.casefold() for part in root.parts]
    cand_parts = [part.casefold() for part in candidate.parts]
    return cand_parts[: len(root_parts)] == root_parts


def _parse_last_event_id(raw: str | None) -> int | None:
    if raw is None:
        return None
    try:
        return int(raw.strip())
    except (TypeError, ValueError):
        return None


def make_handler(cascades_root: str, webroot: str) -> type[BaseHTTPRequestHandler]:
    """Handler class bound to its roots. Separate from make_server so the routes
    are drivable without a socket."""
    root_dir = Path(cascades_root)
    web_dir = Path(webroot).resolve()

    class BoardHandler(BaseHTTPRequestHandler):
        server_version = "CascadeBoard/1"
        # HTTP/1.0: an HTTP/1.1 server owes an accurate Content-Length on every
        # response, which an open-ended event stream cannot supply.
        protocol_version = "HTTP/1.0"
        wbufsize = 0
        cascades_root = str(root_dir)
        webroot = str(web_dir)

        def log_message(self, fmt: str, *args: Any) -> None:
            _log(fmt % args)

        # -- responses -----------------------------------------------------

        def _send(self, code: int, body: bytes, content_type: str) -> None:
            self.send_response(code)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            self.wfile.flush()

        def _json(self, payload: Any, code: int = 200) -> None:
            body = json.dumps(payload, default=str).encode("utf-8")
            self._send(code, body, "application/json; charset=utf-8")

        def _fail(self, code: int, message: str) -> None:
            self._json({"error": message}, code)

        # -- routes --------------------------------------------------------

        def do_GET(self) -> None:  # noqa: N802 - stdlib dispatch name
            parts = urlsplit(self.path)
            path = unquote(parts.path)
            params = parse_qs(parts.query)
            try:
                if path == "/":
                    self._serve_index()
                elif path.startswith("/assets/"):
                    self._serve_asset(path[len("/assets/") :])
                elif path == "/api/board":
                    self._api_board(params)
                elif path == "/api/graph":
                    self._api_graph(params)
                elif path == "/api/node":
                    self._api_node(params)
                elif path == "/api/events":
                    self._api_events(params)
                else:
                    self._fail(404, f"no route {path}")
            except BrokenPipeError:
                pass
            except Exception as exc:  # surfaced, never swallowed into a blank 200
                self._fail(500, f"{type(exc).__name__}: {exc}")

        def do_POST(self) -> None:  # noqa: N802 - stdlib dispatch name
            path = urlsplit(self.path).path
            try:
                if path == "/api/comment":
                    self._api_comment()
                else:
                    self._fail(404, f"no route {path}")
            except BrokenPipeError:
                pass
            except Exception as exc:
                self._fail(500, f"{type(exc).__name__}: {exc}")

        def _serve_index(self) -> None:
            index = web_dir / "index.html"
            if not index.is_file():
                self._fail(404, f"no index.html under {web_dir}")
                return
            self._send(200, index.read_bytes(), "text/html; charset=utf-8")

        def _serve_asset(self, rel: str) -> None:
            if not rel:
                self._fail(404, "no asset named")
                return
            target = (web_dir / rel).resolve()
            if not _within(web_dir, target):
                self._fail(403, "asset path escapes webroot")
                return
            if not target.is_file():
                self._fail(404, f"no asset {rel}")
                return
            ctype, _ = mimetypes.guess_type(target.name)
            self._send(200, target.read_bytes(), ctype or "application/octet-stream")

        def _api_board(self, params: dict[str, list[str]]) -> None:
            live_only = params.get("live_only", ["1"])[0] not in ("0", "false", "no")
            self._json(_sibling("project").board(self.cascades_root, live_only=live_only))

        def _api_graph(self, params: dict[str, list[str]]) -> None:
            cascade = params.get("cascade", [None])[0] or None
            raw = params.get("limit", [""])[0]
            try:
                limit = int(raw) if raw else None
            except ValueError:
                # A cap nobody can read back is worse than no cap: refuse rather than
                # silently substituting a number the caller did not choose.
                self._fail(400, f"limit must be an integer, got {raw!r}")
                return
            self._json(_sibling("project").graph(self.cascades_root, cascade=cascade, limit=limit))

        def _api_node(self, params: dict[str, list[str]]) -> None:
            cascade = params.get("cascade", [""])[0]
            nid = params.get("id", [""])[0]
            if not cascade or not nid:
                self._fail(400, "cascade and id are both required")
                return
            record = _sibling("project").node(self.cascades_root, cascade, nid)
            self._json(record, 404 if isinstance(record, dict) and record.get("error") else 200)

        def _api_comment(self) -> None:
            raw_len = self.headers.get("Content-Length")
            try:
                length = int(raw_len or 0)
            except ValueError:
                self._fail(400, "unparseable Content-Length")
                return
            if length <= 0:
                self._fail(400, "empty request body")
                return
            if length > MAX_BODY_BYTES:
                self._fail(413, f"body exceeds {MAX_BODY_BYTES} bytes")
                return
            raw = self.rfile.read(length)
            try:
                payload = json.loads(raw.decode("utf-8"))
            except (UnicodeDecodeError, json.JSONDecodeError) as exc:
                self._fail(400, f"body is not JSON: {exc}")
                return
            if not isinstance(payload, dict):
                self._fail(400, "body must be a JSON object")
                return
            missing = [k for k in ("cascade", "id", "body", "author") if not payload.get(k)]
            if missing:
                self._fail(400, f"missing required field(s): {', '.join(missing)}")
                return
            escalate = bool(payload.get("escalate"))
            receiver = payload.get("receiver") or None
            if escalate and not receiver:
                self._fail(400, "escalate requires receiver")
                return
            ok, message = _sibling("write").comment(
                self.cascades_root,
                str(payload["cascade"]),
                str(payload["id"]),
                str(payload["body"]),
                str(payload["author"]),
                receiver=receiver,
                escalate=escalate,
                ts=str(payload.get("ts") or ""),
            )
            if not ok:
                self._fail(400, message)
                return
            landed = {
                "cascade": str(payload["cascade"]),
                "id": str(payload["id"]),
                "author": str(payload["author"]),
                "receiver": receiver,
                "body": str(payload["body"]),
            }
            publish("escalate" if escalate else "comment", landed)
            publish("node", {"cascade": landed["cascade"], "id": landed["id"]})
            self._json({"ok": True, "message": message})

        def _api_events(self, params: dict[str, list[str]]) -> None:
            last_id = _parse_last_event_id(
                self.headers.get("Last-Event-ID") or params.get("last_event_id", [None])[0]
            )
            sub = _HUB.subscribe(last_id)
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Cache-Control", "no-cache")
            self.send_header("X-Accel-Buffering", "no")
            self.end_headers()
            self.wfile.write(b": open\n\n")
            self.wfile.flush()
            try:
                while True:
                    try:
                        event = sub.q.get(timeout=HEARTBEAT_SECONDS)
                    except queue.Empty:
                        self.wfile.write(b": keepalive\n\n")
                        self.wfile.flush()
                        continue
                    if event is None:
                        return
                    self.wfile.write(encode_event(*event))
                    self.wfile.flush()
            except (BrokenPipeError, ConnectionResetError, ValueError):
                pass
            finally:
                _HUB.unsubscribe(sub)

    return BoardHandler


class BoardServer(ThreadingHTTPServer):
    # Without this a single held stream keeps the interpreter alive.
    daemon_threads = True
    allow_reuse_address = True
    # Set by `make_server`; stopping it ends the record watcher.
    stop_watch: threading.Event | None = None

    def server_close(self) -> None:
        if self.stop_watch is not None:
            self.stop_watch.set()
        super().server_close()


def make_server(cascades_root: str, host: str, port: int, webroot: str,
                watch_interval: float = 3.0) -> BoardServer:
    """Build the server AND start its record watcher.

    THE WATCHER BELONGS HERE, NOT IN `_main`: the `cascade serve` CLI calls this function
    directly, so a watcher started only in this module's entry point never runs for the command
    anyone actually types — measured, the stream stayed silent through a real record write.
    """
    srv = BoardServer((host, port), make_handler(cascades_root, webroot))
    srv.stop_watch, _thread = watch_records(cascades_root, interval=watch_interval)
    return srv


def _main(argv: list[str]) -> int:
    import argparse

    ap = argparse.ArgumentParser(description="cascade board server")
    ap.add_argument("--cascades-root", required=True)
    ap.add_argument("--webroot", default=str(_SKILL_DIR / "web" / "dist"))
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--port", type=int, default=8787)
    ap.add_argument("--lan", action="store_true", help="bind 0.0.0.0 and print the LAN URL")
    ap.add_argument("--watch-interval", type=float, default=3.0,
                    help="seconds between record-change scans; a `board` event publishes on change")
    args = ap.parse_args(argv)

    host = "0.0.0.0" if args.lan else args.host
    srv = make_server(args.cascades_root, host, args.port, args.webroot,
                      watch_interval=args.watch_interval)
    shown = lan_ip() if args.lan else host
    _log(f"serving http://{shown}:{args.port} from {args.webroot}")
    _log(f"watching records every {args.watch_interval:g}s")
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        shutdown_streams()
        srv.shutdown()
        srv.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(_main(sys.argv[1:]))
