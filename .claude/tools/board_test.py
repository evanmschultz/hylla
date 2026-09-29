"""board.py against the real `hylla serve` and a scratch data dir.

Each scratch data dir is declared the way an operator declares one: `hylla
settings set` writes the embedding route serve needs to start, and creates
settings.db doing it. The route is never dialled; no board call embeds.

BOARD_TEST_HYLLA names the binary; it must carry the move and archive tools.
A missing binary or scratch root fails the run: a suite that skips its setup
reports green having tested nothing.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
import uuid
from pathlib import Path

HERE = Path(__file__).resolve().parent
BOARD = HERE / "board.py"
SCRATCH = Path(os.environ.get("BOARD_TEST_SCRATCH") or tempfile.mkdtemp(prefix="board-test-"))
HYLLA = os.environ.get("BOARD_TEST_HYLLA", str(Path.home() / ".cargo" / "bin" / "hylla"))

EMBED_ROWS = {
    "models.embed_content": {
        "model": "fixture/text-embedding-fixture",
        "embedding_dim": 8,
        "max_input_tokens": 32768,
        "margin": 0,
        "tokenizer": "cl100k_base",
        "fallback_policy": "split",
    },
    "providers.fixture": {
        "base_url": "http://127.0.0.1:1/v1",
        "auth_mode": "none",
        "timeout_ms": 30000,
        "connect_timeout_ms": 5000,
    },
}


def setUpModule():
    if not Path(HYLLA).is_file():
        raise RuntimeError(f"no hylla binary at {HYLLA}; set BOARD_TEST_HYLLA")
    if not SCRATCH.is_dir():
        raise RuntimeError(f"scratch root {SCRATCH} does not exist; set BOARD_TEST_SCRATCH")


def settings_set(data_dir: Path, key: str, value: object) -> None:
    r = subprocess.run(
        [HYLLA, "settings", "set", key, json.dumps(value)],
        capture_output=True,
        text=True,
        timeout=120,
        env={**os.environ, "HYLLA_DATA_DIR": str(data_dir)},
    )
    if r.returncode != 0:
        raise RuntimeError(f"hylla settings set {key} refused: {r.stderr}")


def scratch_dir(name: str) -> Path:
    d = SCRATCH / f"test-{name}-{os.getpid()}-{uuid.uuid4().hex[:6]}"
    d.mkdir(parents=True)
    return d


def seed_data_dir(name: str) -> Path:
    d = scratch_dir(name)
    for key, value in EMBED_ROWS.items():
        settings_set(d, key, value)
    if not (d / "settings.db").is_file():
        raise RuntimeError(f"hylla settings set made no settings.db in {d}")
    return d


def board(
    data_dir: Path,
    *args: str,
    author: str | None = None,
    hylla: str = HYLLA,
    stdin: str | None = None,
) -> subprocess.CompletedProcess:
    argv = [sys.executable, "-B", str(BOARD), "--data-dir", str(data_dir), "--hylla", hylla, "--json"]
    if author:
        argv += ["--as", author]
    return subprocess.run(
        argv + list(args), capture_output=True, text=True, timeout=180, input=stdin
    )


def failed(t: unittest.TestCase, r: subprocess.CompletedProcess, code: str) -> dict:
    t.assertEqual(r.returncode, 1, f"stdout={r.stdout}\nstderr={r.stderr}")
    err = json.loads(r.stdout)
    t.assertEqual(err["data"]["hylla_error"], code, err)
    return err


def ok(t: unittest.TestCase, r: subprocess.CompletedProcess) -> object:
    t.assertEqual(r.returncode, 0, f"stdout={r.stdout}\nstderr={r.stderr}")
    return json.loads(r.stdout)


class BoardRoundTrip(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.dir = seed_data_dir("roundtrip")

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.dir, ignore_errors=True)

    def test_round_trip(self):
        tools = {t["name"] for t in ok(self, board(self.dir, "tools"))}
        wanted = {
            "hylla_board_get",
            "hylla_card_create",
            "hylla_card_comment",
            "hylla_card_move",
            "hylla_card_archive",
            "hylla_card_unarchive",
        }
        self.assertTrue(wanted <= tools, f"{HYLLA} lacks {wanted - tools}; set BOARD_TEST_HYLLA")

        key = f"bt-{uuid.uuid4().hex[:8]}"
        made = ok(self, board(self.dir, "create", "--id", key, "--title", "Round trip", "--body", "body text"))
        self.assertEqual(made["card_id"], key)

        card = ok(self, board(self.dir, "get", key))
        self.assertEqual((card["title"], card["column"], card["body"]), ("Round trip", "backlog", "body text"))

        c = ok(self, board(self.dir, "comment", key, "--body", "progress one", author="agent-x"))
        self.assertEqual(c["author"], "agent-x")
        card = ok(self, board(self.dir, "get", key))
        self.assertEqual([e["body"] for e in card["comments"]], ["progress one"])
        for blank in ("", "  \n\t "):
            failed(self, board(self.dir, "comment", key, "--body", blank, author="agent-x"), "body-empty")
        self.assertEqual(len(ok(self, board(self.dir, "get", key))["comments"]), 1, "a blank comment writes nothing")

        r = board(self.dir, "ask", "--card", key, "--title", "Q?", "--body", "why")
        self.assertEqual(r.returncode, 3, f"stdout={r.stdout}\nstderr={r.stderr}")
        self.assertIn("QUESTION PUSH NOT SENT", r.stderr)
        self.assertIn("'disabled'", r.stderr)
        asked = json.loads(r.stdout)
        self.assertEqual(asked["notify"]["status"], "disabled")
        ok(self, board(self.dir, "answer", asked["node_id"], "--body", "because", author="evan"))
        q = ok(self, board(self.dir, "get", key))["questions"][0]
        self.assertFalse(q["open"])
        self.assertEqual(q["answers"][0]["body"], "because")

        listed = ok(self, board(self.dir, "list", "--column", "backlog"))
        self.assertIn(key, [x["card_id"] for x in listed["cards"]])
        self.assertEqual(ok(self, board(self.dir, "list", "--column", "done"))["cards"], [])
        found = ok(self, board(self.dir, "search", "PROGRESS ONE"))
        self.assertEqual([x["card_id"] for x in found["cards"]], [key])

        moved = ok(self, board(self.dir, "move", key, "done"))
        self.assertEqual((moved["card_id"], moved["column"]), (key, "done"))
        self.assertEqual(
            [x["card_id"] for x in ok(self, board(self.dir, "list", "--column", "done"))["cards"]],
            [key],
        )
        failed(self, board(self.dir, "move", key, "no-such-column"), "column-undeclared")
        self.assertEqual(ok(self, board(self.dir, "get", key))["column"], "done")

        archived = ok(self, board(self.dir, "archive", key))
        self.assertTrue(archived["archived"])
        self.assertNotIn(key, [x["card_id"] for x in ok(self, board(self.dir, "list"))["cards"]])
        self.assertEqual(ok(self, board(self.dir, "search", "PROGRESS ONE"))["cards"], [])
        kept = ok(self, board(self.dir, "search", "PROGRESS ONE", "--archived"))["cards"]
        self.assertEqual([(x["card_id"], x["archived"]) for x in kept], [(key, True)])
        self.assertEqual(kept[0]["comments"][0]["body"], "progress one", "archive deletes nothing")

        back = ok(self, board(self.dir, "unarchive", key))
        self.assertFalse(back["archived"])
        self.assertIn(key, [x["card_id"] for x in ok(self, board(self.dir, "list"))["cards"]])
        failed(self, board(self.dir, "archive", "never-made"), "card-not-found")

    def test_parent_card(self):
        parent = f"bt-parent-{uuid.uuid4().hex[:8]}"
        child = f"bt-child-{uuid.uuid4().hex[:8]}"
        ok(self, board(self.dir, "create", "--id", parent, "--title", "Decision", "--body", "b"))
        ok(
            self,
            board(self.dir, "create", "--id", child, "--title", "Lane", "--body", "b", "--parent", parent),
        )
        self.assertEqual(ok(self, board(self.dir, "get", child))["parent_card_id"], parent)
        listed = {x["card_id"]: x for x in ok(self, board(self.dir, "list"))["cards"]}
        self.assertEqual(listed[child]["parent_card_id"], parent)
        self.assertNotIn("parent_card_id", listed[parent])
        failed(
            self,
            board(self.dir, "create", "--title", "t", "--body", "b", "--parent", "no-such-card"),
            "parent-not-found",
        )

    def test_body_file_and_stdin_carry_what_argv_cannot(self):
        key = f"bt-body-{uuid.uuid4().hex[:8]}"
        text = "line one\n'single' \"double\" $HOME `tick` \\back\n\ttab\n"
        ok(
            self,
            board(self.dir, "create", "--id", key, "--title", "Bodies", "--body-file", "-", stdin=text),
        )
        self.assertEqual(ok(self, board(self.dir, "get", key))["body"], text)

        # Over macOS ARG_MAX: no --body could carry it.
        big = ("progress " * 200_000) + "end"
        path = self.dir / f"body-{key}.txt"
        path.write_text(big, encoding="utf-8")
        ok(self, board(self.dir, "comment", key, "--body-file", str(path), author="agent-x"))
        self.assertEqual(ok(self, board(self.dir, "get", key))["comments"][0]["body"], big)

        r = board(self.dir, "comment", key, "--body-file", str(self.dir / "absent.txt"))
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertEqual(json.loads(r.stdout)["data"]["board_py"], "body-file-unreadable")
        self.assertEqual(len(ok(self, board(self.dir, "get", key))["comments"]), 1, "wrote nothing")

    def test_server_error_surfaces(self):
        r = board(self.dir, "create", "--title", "t", "--body", "b", "--column", "no-such-column")
        self.assertEqual(r.returncode, 1, r.stdout)
        err = json.loads(r.stdout)
        self.assertEqual(err["data"]["hylla_error"], "column-undeclared")
        self.assertEqual(err["data"]["column"], "no-such-column")
        self.assertIn("no-such-column", r.stderr)

        r = board(self.dir, "get", "never-made")
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertEqual(json.loads(r.stdout)["data"]["hylla_error"], "card-not-found")


class BoardRefusals(unittest.TestCase):
    def test_missing_data_dir_refuses_and_creates_nothing(self):
        missing = SCRATCH / f"absent-{uuid.uuid4().hex}"
        r = board(missing, "list")
        self.assertEqual(r.returncode, 1)
        self.assertIn("does not exist", r.stderr)
        self.assertFalse(missing.exists())

    def test_data_dir_is_required(self):
        r = subprocess.run([sys.executable, "-B", str(BOARD), "list"], capture_output=True, text=True)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("--data-dir", r.stderr)

    def test_serve_startup_failure_surfaces_stderr(self):
        # No embedding rows: serve refuses to start, and its own error reaches the caller.
        d = scratch_dir("noembed")
        try:
            settings_set(d, "providers.fixture", EMBED_ROWS["providers.fixture"])
            r = board(d, "list")
            self.assertEqual(r.returncode, 1, r.stdout)
            self.assertIn("hylla serve exited", r.stderr)
            self.assertIn("embed", r.stderr.lower())
            self.assertNotIn("\x1b[", r.stderr, "serve's colour codes reach the caller")
        finally:
            shutil.rmtree(d, ignore_errors=True)


# A server answering every tool call with an MCP tool error (`isError`) rather
# than a JSON-RPC error. Hylla uses the latter today; a client that treated the
# former as success would report a failed call as done.
TOOL_ERROR_SERVER = '''\
import json, sys
for line in sys.stdin:
    msg = json.loads(line)
    if "id" not in msg:
        continue
    if msg["method"] == "tools/call":
        result = {"isError": True, "content": [{"type": "text", "text": "tool said no"}]}
    else:
        result = {"protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {"name": "stub"}}
    print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}), flush=True)
'''


class ToolErrorResult(unittest.TestCase):
    def test_an_is_error_result_fails_the_command(self):
        d = scratch_dir("iserror")
        try:
            stub = d / "stub-serve"
            stub.write_text(f"#!{sys.executable}\n{TOOL_ERROR_SERVER}", encoding="utf-8")
            stub.chmod(0o755)
            r = board(d, "list", hylla=str(stub))
            self.assertEqual(r.returncode, 1, f"stdout={r.stdout}\nstderr={r.stderr}")
            self.assertIn("tool said no", r.stderr)
            self.assertIn("tool said no", json.loads(r.stdout)["error"])
        finally:
            shutil.rmtree(d, ignore_errors=True)


# A server that writes each tool call's arguments to a file and answers with an
# empty board, so a test can read exactly what board.py sent.
RECORDING_SERVER = '''\
import json, os, sys
log = os.path.join(os.environ["HYLLA_DATA_DIR"], "calls.jsonl")
for line in sys.stdin:
    msg = json.loads(line)
    if "id" not in msg:
        continue
    if msg["method"] == "tools/call":
        with open(log, "a") as f:
            f.write(json.dumps(msg["params"]) + "\\n")
        result = {"structuredContent": {"cards": [], "truncated": False}, "content": []}
    else:
        result = {"protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {"name": "stub"}}
    print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}), flush=True)
'''


class ArchivedFlag(unittest.TestCase):
    def test_include_archived_is_sent_only_with_archived(self):
        d = scratch_dir("archflag")
        try:
            stub = d / "stub-serve"
            stub.write_text(f"#!{sys.executable}\n{RECORDING_SERVER}", encoding="utf-8")
            stub.chmod(0o755)
            for argv in (["list"], ["search", "x"], ["list", "--archived"], ["search", "x", "--archived"]):
                ok(self, board(d, *argv, hylla=str(stub)))
            calls = [json.loads(x) for x in (d / "calls.jsonl").read_text().splitlines()]
            self.assertEqual(
                [c["arguments"] for c in calls],
                [{}, {}, {"include_archived": True}, {"include_archived": True}],
            )
        finally:
            shutil.rmtree(d, ignore_errors=True)


# A server answering every tool call with the notify object stored in
# `notify.json` in the data dir (absent file: no notify field at all), so a test
# can put each push outcome in front of `ask`.
NOTIFY_SERVER = '''\
import json, os, sys
path = os.path.join(os.environ["HYLLA_DATA_DIR"], "notify.json")
for line in sys.stdin:
    msg = json.loads(line)
    if "id" not in msg:
        continue
    if msg["method"] == "tools/call":
        out = {"node_id": "q-1", "card_id": "c-1"}
        if os.path.exists(path):
            out["notify"] = json.load(open(path))
        result = {"structuredContent": out, "content": []}
    else:
        result = {"protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {"name": "stub"}}
    print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}), flush=True)
'''


class AskPush(unittest.TestCase):
    def ask(self, d: Path, notify: object | None, *flags: str) -> subprocess.CompletedProcess:
        stub = d / "stub-serve"
        stub.write_text(f"#!{sys.executable}\n{NOTIFY_SERVER}", encoding="utf-8")
        stub.chmod(0o755)
        path = d / "notify.json"
        if notify is None:
            path.unlink(missing_ok=True)
        else:
            path.write_text(json.dumps(notify), encoding="utf-8")
        argv = [sys.executable, "-B", str(BOARD), "--data-dir", str(d), "--hylla", str(stub), *flags]
        argv += ["ask", "--card", "c-1", "--title", "Q?", "--body", "why"]
        return subprocess.run(argv, capture_output=True, text=True, timeout=60)

    def test_a_sent_push_exits_zero_and_says_nothing_on_stderr(self):
        d = scratch_dir("asksent")
        try:
            for flags in ((), ("--json",)):
                r = self.ask(d, {"status": "sent"}, *flags)
                self.assertEqual(r.returncode, 0, f"stdout={r.stdout}\nstderr={r.stderr}")
                self.assertEqual(r.stderr, "")
                self.assertIn("q-1", r.stdout)
        finally:
            shutil.rmtree(d, ignore_errors=True)

    def test_every_unsent_push_exits_three_and_says_why(self):
        missing = "the `notices` setting is missing, so nothing was sent"
        cases = [
            ({"status": "failed", "error": missing}, missing),
            ({"status": "off"}, "'off'"),
            ({"status": "disabled"}, "'disabled'"),
            ({"status": "something-new"}, "'something-new'"),
            ({}, "no notify status"),
            (None, "no notify status"),
        ]
        d = scratch_dir("askunsent")
        try:
            for notify, why in cases:
                for flags in ((), ("--json",)):
                    with self.subTest(notify=notify, flags=flags):
                        r = self.ask(d, notify, *flags)
                        self.assertEqual(r.returncode, 3, f"stdout={r.stdout}\nstderr={r.stderr}")
                        self.assertIn("QUESTION PUSH NOT SENT", r.stderr)
                        self.assertIn(why, r.stderr)
                        self.assertIn("q-1", r.stderr, "names the question that was written")
                        self.assertIn("q-1", r.stdout, "the written question is still reported")
                        if flags:
                            self.assertEqual(json.loads(r.stdout)["node_id"], "q-1")
        finally:
            shutil.rmtree(d, ignore_errors=True)


if __name__ == "__main__":
    unittest.main()
