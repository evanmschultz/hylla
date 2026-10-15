"""`lanes.py declare` against a fake desktop that runs in THIS process.

The fake answers WebDriver the way the wdio build does, from a thread here, and this process holds
the settings.db each case names open. So the real `lsof` the verb runs finds this process listening
on the port and sees what it holds: only the app's answers are stood in for, never the checks that
read the process. Every case runs the real CLI in a child process, so exit codes are the ones an
agent sees.

No cargo, no app, no simulator: it runs anywhere `lsof` does. Every scratch root is under BOX, and
CASCADE_REAP_CONFINE_ROOT makes any path outside it raise.

    python3 -B .claude/tools/lanes_declare_test.py
"""

import atexit
import contextlib
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

TOOLS = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, TOOLS)
import lanetest  # noqa: E402
import reap  # noqa: E402

LANES = os.path.join(TOOLS, "lanes.py")
# Named here, never read from lanes.py: a suite that takes the path from the code under test cannot
# catch the code naming the wrong file.
SEED_REL = os.path.join("crates", "hylla-settings", "seed", "phone_link_full_app.json")
SEED = os.path.join(reap.REPO, SEED_REL)
with open(SEED, encoding="utf-8") as _fh:
    SHIPPED = json.load(_fh)

BOX = os.path.realpath(tempfile.mkdtemp(prefix="lanes-declare-test-box-"))
atexit.register(shutil.rmtree, BOX, True)
os.environ[reap.CONFINE_VAR] = BOX
os.environ.pop(reap.REQUIRE_MOUNT_VAR, None)
os.environ.pop(reap.SESSION_ROOT_VAR, None)

failures = []
ran = []


def lane_checkout(commands):
    """A lane checkout under BOX whose shipped full-app list is `commands`. Returns its path."""
    path = os.path.realpath(tempfile.mkdtemp(dir=BOX, prefix="lane-checkout-"))
    seed = os.path.join(path, SEED_REL)
    os.makedirs(os.path.dirname(seed))
    with open(seed, "w", encoding="utf-8") as fh:
        json.dump(commands, fh)
    return path


# The lane every case declares from unless it says otherwise: one shipping this checkout's list.
LANE = lane_checkout(SHIPPED)
# A lane that ships one command more than the checkout running this suite: what a lane adding a
# phone command looks like while `declare` runs from main.
LONGER = SHIPPED + ["lane_only_command"]


def fail(msg):
    failures.append(msg)


class FakeDesktop:
    """A desktop answering on a WebDriver port. `identifier` is what `plugin:app|identifier`
    answers: a string, or a dict such as {"error": ...}. `save` is how a save behaves: "holds",
    "drops" (the list never reaches the row) or "stops" (the link stops listening)."""

    def __init__(self, identifier, full_app=None, save="holds", reuse_port=False):
        self.identifier, self.save = identifier, save
        self.full_app = SHIPPED if full_app is None else full_app
        self.invoked, self.opened, self.closed = [], [], []
        self.current = {"enabled": True, "listen": "127.0.0.1:4973", "commands": [],
                        "tuning": {"settings_recheck_ms": 1000}}
        self.listening = True
        fake = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def _reply(self, value, status=200):
                body = json.dumps({"value": value}).encode()
                self.send_response(status)
                self.send_header("content-type", "application/json")
                self.send_header("content-length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_POST(self):
                raw = self.rfile.read(int(self.headers.get("content-length") or 0))
                if self.path == "/session":
                    sid = f"s{len(fake.opened) + 1}"
                    fake.opened.append(sid)
                    return self._reply({"sessionId": sid, "capabilities": {}})
                m = re.fullmatch(r"/session/([^/]+)/execute/async", self.path)
                if not m or m.group(1) not in fake.opened or m.group(1) in fake.closed:
                    return self._reply({"error": "invalid session id"}, 404)
                cmd, args = json.loads(raw)["args"]
                fake.invoked.append((cmd, args))
                return self._reply(fake.answer(cmd, args))

            def do_DELETE(self):
                m = re.fullmatch(r"/session/([^/]+)", self.path)
                if m and m.group(1) in fake.opened:
                    fake.closed.append(m.group(1))
                    return self._reply(None)
                return self._reply({"error": "invalid session id"}, 404)

        class Server(ThreadingHTTPServer):
            daemon_threads = True

            def server_bind(self):
                if reuse_port:
                    self.socket.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEPORT, 1)
                super().server_bind()

        self.server = Server(("127.0.0.1", 0), Handler)
        self.port = self.server.server_address[1]
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    def view(self):
        return {"settings": dict(self.current), "shipped": {**self.current, "enabled": False,
                                                           "listen": None},
                "fullAppCommands": self.full_app, "listening": self.listening}

    def answer(self, cmd, args):
        if cmd == "plugin:app|identifier":
            return {"view": self.identifier} if isinstance(self.identifier, str) \
                else self.identifier
        if cmd == "remote_link_settings_show":
            return {"view": self.view()}
        if cmd == "remote_link_settings_save":
            settings = dict(args["settings"])
            if self.save == "drops":
                settings["commands"] = []
            if self.save == "stops":
                self.listening = False
            self.current = settings
            return {"view": self.view()}
        return {"error": f"unknown command {cmd}"}

    def saves(self):
        return [a["settings"] for c, a in self.invoked if c == "remote_link_settings_save"]

    def close(self):
        self.server.shutdown()
        self.server.server_close()


@contextlib.contextmanager
def desktop(*a, **kw):
    d = FakeDesktop(*a, **kw)
    try:
        yield d
    finally:
        d.close()


@contextlib.contextmanager
def lane(job, minted=True, marker=None, held=("data",), slotted=True):
    """A scratch root holding `hylla-lanetest-<job>` as lanetest mints it (or not), holding the
    root's first slot as `lanes.py app` takes it (or none, `slotted`), and this process holding
    open a settings.db at each place `held` names: "data" (the lane's data dir), "elsewhere" (a
    dir outside it). Yields the root."""
    root = os.path.realpath(tempfile.mkdtemp(dir=BOX, prefix="root-"))
    reap.init_root(root, repo=reap.REPO)
    saved = os.environ.get(reap.SCRATCH_VAR)
    os.environ[reap.SCRATCH_VAR] = root
    data = os.path.join(root, lanetest.TESTDIR_PREFIX + job, lanetest.DATA)
    if minted:
        _, data = lanetest.ensure(job, root)
        if slotted and lanetest.app_slot(job, root) != 1:
            raise AssertionError("a fresh root's first lane did not take slot 1")
        if marker is not None:
            with open(os.path.join(os.path.dirname(data), lanetest.MARKER), "w") as fh:
                fh.write(marker + "\n")
    fds = []
    try:
        for where in held:
            d = data if where == "data" else os.path.join(root, "elsewhere")
            os.makedirs(d, exist_ok=True)
            db = os.path.join(d, "settings.db")
            open(db, "a").close()
            fds.append(os.open(db, os.O_RDONLY))
        yield root
    finally:
        for fd in fds:
            os.close(fd)
        if saved is None:
            os.environ.pop(reap.SCRATCH_VAR, None)
        else:
            os.environ[reap.SCRATCH_VAR] = saved


def declare(*argv, env=None, lane=LANE):
    """(exit code, stdout, stderr) of the real CLI, run while this process keeps serving. `lane`
    is the checkout passed as `--lane`; None passes none, so the job's own worktree is read."""
    extra = ["--lane", lane] if lane is not None else []
    p = subprocess.run([sys.executable, "-B", LANES, "declare", *argv, *extra],
                       capture_output=True, text=True, timeout=120, env=env)
    return p.returncode, p.stdout, p.stderr


def expect(case, got, want_code, *needles):
    code, out, err = got
    if code != want_code:
        fail(f"{case}: exit {code}, not {want_code}\nstdout: {out}\nstderr: {err}")
    for n in needles:
        if n not in err:
            fail(f"{case}: stderr lacks {n!r}: {err}")


def case(fn):
    ran.append(fn)
    return fn


@case
def refuses_every_app_but_the_jobs_lane_test_app():
    """The installed app, the dev app, a phone test app, a lookalike, another job's lane app, an
    empty answer and no answer: refused, nothing saved, and the session it opened is ended."""
    for ident, shown in (("app.hylla", "'app.hylla'"), ("app.hylla.dev", "'app.hylla.dev'"),
                         ("io.hylla.mobile.test.x", "'io.hylla.mobile.test.x'"),
                         ("app.hylla.test.slot1.extra", "'app.hylla.test.slot1.extra'"),
                         ("app.hylla.test.slot2", "'app.hylla.test.slot2'"),
                         ("app.hylla.test.x", "'app.hylla.test.x'"), ("", "'unknown'"),
                         ({"error": "denied"}, "'unknown'")):
        with lane("x"), desktop(ident) as d:
            got = declare("x", "full-app", "--port", str(d.port))
            expect(f"identifier {ident!r}", got, 3, shown, "not the lane test app app.hylla.test.slot1")
            if d.saves():
                fail(f"identifier {ident!r}: saved {d.saves()}")
            if d.opened != d.closed:
                fail(f"identifier {ident!r}: sessions opened {d.opened}, ended {d.closed}")


@case
def refuses_a_lane_that_never_built_its_app_and_never_asks_it():
    """A test dir holding no slot never had `lanes.py app` run for it: no identity to accept."""
    with lane("x", slotted=False), desktop("app.hylla.test.slot1") as d:
        expect("no slot", declare("x", "full-app", "--port", str(d.port)), 3,
               "no lane test app was built for x")
        if d.opened or d.invoked:
            fail(f"no slot: the app was asked anyway: {d.opened} {d.invoked}")


@case
def refuses_without_a_lane_test_dir_and_never_asks_the_app():
    with lane("x", minted=False, held=("elsewhere",)), desktop("app.hylla.test.slot1") as d:
        expect("no lane test dir", declare("x", "full-app", "--port", str(d.port)), 3,
               "hylla-lanetest-x", "does not exist")
        if d.opened or d.invoked:
            fail(f"no lane test dir: the app was asked anyway: {d.opened} {d.invoked}")


@case
def refuses_a_lane_test_dir_lanetest_did_not_mint_for_the_job():
    with lane("x", marker="y"), desktop("app.hylla.test.slot1") as d:
        expect("marker names y", declare("x", "full-app", "--port", str(d.port)), 3, "names 'y'")
        if d.opened or d.saves():
            fail(f"marker names y: the app was asked or saved: {d.opened} {d.saves()}")


@case
def refuses_a_listener_holding_a_settings_db_outside_the_lane():
    for held in (("elsewhere",), ("data", "elsewhere")):
        with lane("x", held=held), desktop("app.hylla.test.slot1") as d:
            expect(f"held {held}", declare("x", "full-app", "--port", str(d.port)), 3, "outside")
            if d.opened or d.saves():
                fail(f"held {held}: the app was asked or saved: {d.opened} {d.saves()}")


@case
def refuses_another_jobs_app_holding_its_own_lane():
    """Job y's lane app, holding y's data, is never declared for x, though x's lane exists."""
    root = os.path.realpath(tempfile.mkdtemp(dir=BOX, prefix="root-"))
    reap.init_root(root, repo=reap.REPO)
    saved = os.environ.get(reap.SCRATCH_VAR)
    os.environ[reap.SCRATCH_VAR] = root
    fd = None
    try:
        lanetest.ensure("x", root)
        _, ydata = lanetest.ensure("y", root)
        db = os.path.join(ydata, "settings.db")
        open(db, "a").close()
        fd = os.open(db, os.O_RDONLY)
        with desktop("app.hylla.test.y") as d:
            expect("y's app for x", declare("x", "full-app", "--port", str(d.port)), 3, "outside")
            if d.saves():
                fail(f"y's app for x: saved {d.saves()}")
    finally:
        if fd is not None:
            os.close(fd)
        if saved is None:
            os.environ.pop(reap.SCRATCH_VAR, None)
        else:
            os.environ[reap.SCRATCH_VAR] = saved


@case
def refuses_a_listener_holding_no_settings_db():
    with lane("x", held=()), desktop("app.hylla.test.slot1") as d:
        expect("holds none", declare("x", "full-app", "--port", str(d.port)), 3,
               "holds no settings.db")


@case
def refuses_when_nothing_listens():
    with lane("x"):
        d = FakeDesktop("app.hylla.test.slot1")
        d.close()
        expect("nothing listens", declare("x", "full-app", "--port", str(d.port)), 3,
               "no process listens")


@case
def refuses_two_listeners_on_the_port():
    if not hasattr(socket, "SO_REUSEPORT"):
        print("SKIP refuses_two_listeners_on_the_port: no SO_REUSEPORT here")
        return
    with lane("x"), desktop("app.hylla.test.slot1", reuse_port=True) as d:
        other = subprocess.Popen(
            [sys.executable, "-c",
             "import socket,sys,time\ns=socket.socket()\n"
             "s.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEPORT,1)\n"
             "s.bind(('127.0.0.1',int(sys.argv[1])))\ns.listen()\nprint('up',flush=True)\n"
             "time.sleep(120)\n", str(d.port)],
            stdout=subprocess.PIPE, text=True)
        try:
            if other.stdout.readline().strip() != "up":
                return fail("control: the second listener never came up")
            expect("two listeners", declare("x", "full-app", "--port", str(d.port)), 3,
                   "more than one process listens")
            if d.opened or d.saves():
                fail(f"two listeners: the app was asked or saved: {d.opened} {d.saves()}")
        finally:
            other.kill()
            other.wait()


@case
def refuses_a_list_that_does_not_ship_before_anything_else():
    with lane("x"), desktop("app.hylla.test.slot1") as d:
        for name in ("board", "files", ""):
            expect(f"list {name!r}", declare("x", name, "--port", str(d.port)), 3,
                   "the one that ships is full-app")
            expect(f"--check {name!r}", declare("x", name, "--check"), 3,
                   "the one that ships is full-app")
        if d.opened or d.invoked:
            fail(f"a list that does not ship still asked the app: {d.opened} {d.invoked}")


@case
def check_reads_nothing_but_the_job_and_the_list():
    env = {k: v for k, v in os.environ.items() if k != reap.SCRATCH_VAR}
    code, out, err = declare("x", "full-app", "--check", env=env)
    if code != 0 or f"full-app ships {len(SHIPPED)} commands" not in out:
        fail(f"--check full-app with no scratch root: exit {code}\n{out}{err}")
    expect("--check Not_A_Job", declare("Not_A_Job", "full-app", "--check", env=env), 3,
           "lowercase")
    code, _, err = declare("x", "full-app", env=env)
    if code != 2 or "--port" not in err:
        fail(f"a declaration with no --port did not ask for one: exit {code} {err}")


@case
def refuses_a_desktop_whose_whole_app_list_is_not_this_checkouts():
    with lane("x"), desktop("app.hylla.test.slot1", full_app=SHIPPED[1:]) as d:
        expect("other list", declare("x", "full-app", "--port", str(d.port)), 1,
               "phone_link_full_app.json")
        if d.saves():
            fail(f"other list: saved {d.saves()}")
        if d.opened != d.closed:
            fail(f"other list: sessions opened {d.opened}, ended {d.closed}")


@case
def fails_loud_when_the_save_does_not_hold():
    for mode, needle in (("drops", "did not hold"), ("stops", "stopped listening")):
        with lane("x"), desktop("app.hylla.test.slot1", save=mode) as d:
            expect(f"save {mode}", declare("x", "full-app", "--port", str(d.port)), 1, needle)


@case
def declares_the_shipped_list_on_the_jobs_lane_test_app():
    with lane("x") as root, desktop("app.hylla.test.slot1") as d:
        code, out, err = declare("x", "full-app", "--port", str(d.port))
        if (code, err) != (0, ""):
            return fail(f"declare on app.hylla.test.slot1: exit {code}\nstdout: {out}\nstderr: {err}")
        saved = d.saves()
        if len(saved) != 1:
            return fail(f"declare saved {len(saved)} times: {saved}")
        if saved[0]["commands"] != SHIPPED:
            fail(f"declare saved commands {saved[0]['commands']}, not the seed's")
        if [saved[0]["enabled"], saved[0]["listen"]] != [True, "127.0.0.1:4973"]:
            fail(f"declare did not keep enabled/listen: {saved[0]}")
        if saved[0]["tuning"] != {"settings_recheck_ms": 1000}:
            fail(f"declare did not keep the rest of the row: {saved[0]}")
        if d.opened != ["s1"] or d.closed != ["s1"]:
            fail(f"declare did not open and end one session: {d.opened} {d.closed}")
        data = os.path.join(root, lanetest.TESTDIR_PREFIX + "x", lanetest.DATA)
        head = f"declared full-app on app.hylla.test.slot1: {len(SHIPPED)} commands (pid {os.getpid()}"
        if head not in out or data not in out:
            fail(f"declare did not say what it declared, on which pid and data: {out}")
        printed = [line[2:] for line in out.splitlines() if line.startswith("  ")]
        if printed != SHIPPED:
            fail(f"declare printed {printed}, not every command of the seed")


@case
def declares_the_list_the_lane_ships_not_the_running_checkouts():
    """Run from main, a lane that adds a phone command is declared with ITS list: the app was built
    from the lane, so the lane's list is the one the app's own must equal."""
    longer = lane_checkout(LONGER)
    with lane("x"), desktop("app.hylla.test.slot1", full_app=LONGER) as d:
        code, out, err = declare("x", "full-app", "--port", str(d.port), lane=longer)
        if (code, err) != (0, ""):
            return fail(f"a lane shipping a longer list: exit {code}\nstdout: {out}\n"
                        f"stderr: {err}")
        saved = d.saves()
        if len(saved) != 1 or saved[0]["commands"] != LONGER:
            fail(f"a lane shipping a longer list saved {saved}, not the lane's list")
        if os.path.join(longer, SEED_REL) not in out:
            fail(f"declare did not name the lane's list it declared: {out}")
    code, out, err = declare("x", "full-app", "--check", lane=longer)
    if code != 0 or f"full-app ships {len(LONGER)} commands ({longer}" not in out:
        fail(f"--check on a lane shipping a longer list: exit {code}\n{out}{err}")


@case
def with_no_lane_named_reads_the_jobs_own_worktree_and_refuses_when_it_is_absent():
    """No --lane: the list is read from the job's worktree, never from the checkout running the
    tool. Job x has none here, so it is refused before the app is asked."""
    with lane("x"), desktop("app.hylla.test.slot1") as d:
        for argv in (("--port", str(d.port)), ("--check",)):
            expect(f"no lane checkout {argv}", declare("x", "full-app", *argv, lane=None), 3,
                   "no lane checkout", f"{os.sep}wt-x")
        if d.opened or d.invoked:
            fail(f"no lane checkout: the app was asked anyway: {d.opened} {d.invoked}")


@case
def the_default_lane_checkout_is_the_worktree_the_app_is_built_from():
    """In-process: with no --lane, the checkout is `_lane_path(repo, job)`, where `app` builds."""
    import lanes
    repo = os.path.realpath(tempfile.mkdtemp(dir=BOX, prefix="repo-"))
    subprocess.run(["git", "init", "-q", repo], check=True)
    want = lanes._lane_path(repo, "x")
    got = lanes.lane_checkout(repo, "x", None)
    if got != want:
        fail(f"the default lane checkout is {got}, not the worktree `app` builds from {want}")
    named = lane_checkout(LONGER)
    if lanes.lane_checkout(repo, "x", named) != named:
        fail("--lane did not name the checkout read")


def main():
    for fn in ran:
        try:
            fn()
        except Exception as e:  # noqa: BLE001 - a crashing case is a failure, never a skip
            fail(f"{fn.__name__} crashed: {type(e).__name__}: {e}")
    for f in failures:
        print(f)
    print(f"lanes_declare: {len(ran)} case(s), {len(failures)} failure(s)")
    return 1 if failures or not ran else 0


if __name__ == "__main__":
    sys.exit(main())
