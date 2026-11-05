"""`lanes.py declare` against the REAL desktop, and against the real `lsof` for every refusal.

Three kinds of case, each the narrowest that can see what it checks:

- The real-desktop tier builds this checkout's desktop with the in-app WebDriver server, as
  `lanes.py app <job> --wdio` builds it (`real_desktops`): once as a slot a holder job takes on the
  real scratch root, and once under each identity the verbs must refuse (the phone test app's, a
  lookalike, the per-job name). Each is launched as `lanes.py app` launches it, on a lane test dir.
  Every declaration, every refusal that needs the app's own answers (its identity, its whole-app
  list) and what the app saved are read from that app. The gate's tool-suites step requires it
  (REQUIRE_VAR); elsewhere it SKIPs, loudly, where no scratch root or build dir is declared.
  A run killed mid-case leaves its desktop running; the next run ends it (LAUNCHES,
  `lanes_real_tier_test.py`).
- A refusal that must come before the app is asked anything needs only a port something listens on
  (`Listener`): any connection to it is the failure.
- `FakeDesktop` stays only for answers no real build may give: the installed (`app.hylla`) or dev
  (`app.hylla.dev`) identity, which would share the developer's own app state macOS keys by
  identifier; an empty or error answer, which the real app never gives; and a save that does not
  hold, which the real app never does.

Every case runs the real CLI in a child process, so exit codes are the ones an agent sees. Every
scratch root is under BOX, and CASCADE_REAP_CONFINE_ROOT makes any path outside it raise.

    python3 -B .claude/tools/lanes_declare_test.py
"""

import atexit
import contextlib
import json
import os
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

TOOLS = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, TOOLS)
import focus  # noqa: E402
import lanes  # noqa: E402
import lanetest  # noqa: E402
import reap  # noqa: E402

LANES = os.path.join(TOOLS, "lanes.py")
# Named here, never read from lanes.py: a suite that takes the path from the code under test cannot
# catch the code naming the wrong file.
SEED_REL = os.path.join("crates", "hylla-settings", "seed", "phone_link_full_app.json")
SEED = os.path.join(reap.REPO, SEED_REL)
with open(SEED, encoding="utf-8") as _fh:
    SHIPPED = json.load(_fh)

# The real scratch root, read before any case points the variable at its own: where this
# checkout's lane builds its desktop. None where none is declared.
try:
    REAL_ROOT = reap.scratch_root()
except reap.ReapError:
    REAL_ROOT = None

BOX_PREFIX = "lanes-declare-test-box-"
BOX = os.path.realpath(tempfile.mkdtemp(prefix=BOX_PREFIX))
atexit.register(shutil.rmtree, BOX, True)
os.environ[reap.CONFINE_VAR] = BOX
os.environ.pop(reap.REQUIRE_MOUNT_VAR, None)
os.environ.pop(reap.SESSION_ROOT_VAR, None)
# A release here deletes app state under this Library, never the developer's.
lanetest.LIBRARY = os.path.join(BOX, "Library")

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


class Listener:
    """Something listening on a port and answering nothing. A case that must refuse before the
    app is asked anything holds the port with this; any connection to it is that case failing."""

    def __init__(self, reuse_port=False):
        self.sock = socket.socket()
        if reuse_port:
            self.sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEPORT, 1)
        self.sock.bind(("127.0.0.1", 0))
        self.sock.listen()
        self.sock.settimeout(0.1)
        self.port = self.sock.getsockname()[1]
        self.contacted = []
        self.done = threading.Event()
        self.thread = threading.Thread(target=self._accept, daemon=True)
        self.thread.start()

    def _accept(self):
        while not self.done.is_set():
            try:
                conn, addr = self.sock.accept()
            except (TimeoutError, socket.timeout):
                continue
            except OSError:
                return
            self.contacted.append(addr)
            conn.close()

    def close(self):
        self.done.set()
        self.thread.join(5)
        self.sock.close()


@contextlib.contextmanager
def listener(**kw):
    held = Listener(**kw)
    try:
        yield held
    finally:
        held.close()


class FakeDesktop:
    """A desktop answering on a WebDriver port with what the real app never answers (module
    docstring). `identifier` is what `plugin:app|identifier` answers: a string, or a dict such as
    {"error": ...}. `save` is how a save behaves: "holds", "drops" (the list never reaches the
    row) or "stops" (the link stops listening)."""

    def __init__(self, identifier, full_app=None, save="holds"):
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
                if cmd == "__lane_window_label":
                    return self._reply("main")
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
def scratch_root():
    """A fresh scratch root under BOX, declared for the case and restored after. Yields it."""
    root = os.path.realpath(tempfile.mkdtemp(dir=BOX, prefix="root-"))
    reap.init_root(root, repo=reap.REPO)
    # A real launch goes through the guards, and the host's memory is not what these cases test.
    lanes.write_run_guards(root, {"load1_limit": 1000000.0, "pressure_max": 4,
                                  "free_memory_min_pct": 1, "app_memory_limit_bytes": 2 ** 60})
    saved = os.environ.get(reap.SCRATCH_VAR)
    os.environ[reap.SCRATCH_VAR] = root
    try:
        yield root
    finally:
        if saved is None:
            os.environ.pop(reap.SCRATCH_VAR, None)
        else:
            os.environ[reap.SCRATCH_VAR] = saved


@contextlib.contextmanager
def lane(job, minted=True, marker=None, held=("data",), slotted=True):
    """A scratch root holding `hylla-lanetest-<job>` as lanetest mints it (or not), holding the
    root's first slot as `lanes.py app` takes it (or none, `slotted`), and this process holding
    open a settings.db at each place `held` names: "data" (the lane's data dir), "elsewhere" (a
    dir outside it). Yields the root."""
    with scratch_root() as root:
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


# ------------------------------------------------------------------ the real desktop

# Set by `cargo xtask tool-suites` (xtask/src/tool_suites.rs): the gate selected these suites, so
# the real-desktop tier must run, and a run that cannot build its desktops FAILS instead of SKIPping.
REQUIRE_VAR = "XTASK_TOOL_SUITES_REQUIRE_REAL"
REAL_WAIT_S = 90
CHECKOUT = os.path.dirname(os.path.dirname(TOOLS))
# The identities the verbs must refuse, each a real wdio build: the phone test app's, a lookalike
# of the lane's slot, and the per-job name lane apps ran as before slots. Every one is a test
# identifier (`lanetest.TEST_ID`), so a build under it shares no state with the developer's apps,
# and the holder records it, so its release clears what macOS kept under it.
PHONE_BUILD = ("io.hylla.mobile.test.x", "Hylla Test phone x")
LOOKALIKE_BUILD = ("app.hylla.test.slot1.extra", "Hylla Test slot1 extra")
PER_JOB_BUILD = ("app.hylla.test.x", "Hylla Test x")
REFUSED_BUILDS = (PHONE_BUILD, LOOKALIKE_BUILD, PER_JOB_BUILD)


def holder_job(checkout=CHECKOUT):
    """The job holding the real slot this checkout's real-desktop tier builds as, on the real
    scratch root: one per checkout, so two checkouts' runs never share a slot or a release."""
    slug = re.sub(r"[^a-z0-9]+", "-", os.path.basename(checkout).lower()).strip("-")[:40]
    return lanetest.check_job(f"suites-{slug or 'checkout'}")


def desktops_tauri_target():
    """The tauri build dir whose DESKTOPS dir the tier builds in: beside CARGO_TARGET_DIR, as the
    gate passes it, else this lane's own under the real scratch root. None when neither is
    known."""
    target = os.environ.get("CARGO_TARGET_DIR")
    if target:
        return target.rstrip(os.sep) + reap.TAURI
    name = os.path.basename(CHECKOUT)
    if REAL_ROOT and name.startswith("wt-"):
        return lanes.lane_target(REAL_ROOT, name[len("wt-"):], "tauri")
    return None


@contextlib.contextmanager
def _real_state():
    """The real scratch root, unconfined, and the real per-user app state, for the holder alone:
    minting its slot, building, and releasing it (which clears what the real builds left under
    their identifiers). Every case runs confined to BOX again."""
    saved = {k: os.environ.get(k) for k in (reap.CONFINE_VAR, reap.SCRATCH_VAR)}
    lib, dirs = lanetest.LIBRARY, lanetest.USER_DIRS
    os.environ.pop(reap.CONFINE_VAR, None)
    os.environ[reap.SCRATCH_VAR] = REAL_ROOT
    lanetest.LIBRARY, lanetest.USER_DIRS = lanetest.HOME_LIBRARY, None
    try:
        yield
    finally:
        for k, v in saved.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v
        lanetest.LIBRARY, lanetest.USER_DIRS = lib, dirs


@contextlib.contextmanager
def real_desktops(extras=()):
    """This checkout's desktop built for real, with the in-app WebDriver server, once as the slot
    the holder takes on the real scratch root and once per identity in `extras`; held under the
    build dir's lock while the suite runs, then the holder released. Yields {"slot": (bundle,
    identifier, slot), <identifier>: bundle per extra}, or None: SKIP where no scratch root or
    build dir is declared (FAIL under REQUIRE_VAR), and a failed build is a failure, never a skip.

    WHY THE HOLDER'S OWN SLOT: a slot is a live lane's app identity; one no lane holds is one no
    lane app is running as, so `open` starts this build and never brings up a lane's app."""
    tauri = desktops_tauri_target()
    if REAL_ROOT is None or tauri is None:
        why = ("no scratch root declared" if REAL_ROOT is None
               else "no CARGO_TARGET_DIR and this checkout is no lane")
        if os.environ.get(REQUIRE_VAR):
            fail(f"the real-desktop tier must run here ({REQUIRE_VAR} is set), but {why}")
        else:
            print(f"SKIP the real-desktop tier (every real case): {why}; run it with the gate's "
                  "CARGO_TARGET_DIR and a declared scratch root")
        yield None
        return
    global _DESKTOPS
    holder = holder_job()
    with _real_state():
        os.makedirs(tauri, exist_ok=True)
    target = lanes.desktops_target(tauri)
    with lanes._dir_lock(target, exclusive=True), contextlib.ExitStack() as taken:
        built = None
        _DESKTOPS = target
        try:
            with _real_state():
                # Before the notes are read: from here to the release, no sweep takes the dir.
                taken.enter_context(_holder_taken(REAL_ROOT))
                for line in reclaim_killed_runs():
                    print(line)
                ident, product, _ = lanes.desktop_identity(holder, REAL_ROOT)
                slot = lanetest.recorded_slot(holder, REAL_ROOT)
                for extra, _ in extras:
                    lanetest.record_identifier(holder, extra, REAL_ROOT)
                got = lanes.desktop_builds(CHECKOUT, tauri, [(ident, product), *extras])
                _stamp_desktops(target)
            built = {"slot": (got[ident], ident, slot), **{e: got[e] for e, _ in extras}}
            print(f"real-desktop tier: {got[ident]} ({ident}), holder {holder}")
        except Exception as e:  # noqa: BLE001 - a build that fails is the tier failing
            fail(f"the real-desktop tier could not build its desktops: {type(e).__name__}: {e}")
        try:
            yield built
        finally:
            _DESKTOPS = None
            # Let go first: the run's own release keeps a held dir, as the sweep does.
            taken.close()
            with _real_state():
                report = lanetest.release(holder, REAL_ROOT, sims=False)
            if report["failed"] or report["kept"]:
                fail(f"the real-desktop holder {holder} was not released: {report}")


# What `main` builds for this suite; None until then, and when the tier does not run.
REAL = None


def wd(port, method, path, body=None):
    """The `value` of one W3C WebDriver call on the app at 127.0.0.1:`port`."""
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(f"http://127.0.0.1:{port}{path}", data=data, method=method,
                                 headers={"content-type": "application/json"})
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(req, timeout=60) as r:
        return json.loads(r.read() or b"{}").get("value")


def ask(port, cmd, args=None):
    """What the app's Tauri command `cmd` answers, on a session of this suite's own."""
    sid = wd(port, "POST", "/session",
             {"capabilities": {"alwaysMatch": {}, "firstMatch": [{}]}})["sessionId"]
    try:
        got = wd(port, "POST", f"/session/{sid}/execute/async", {
            "script": "const d=arguments[arguments.length-1];window.__TAURI_INTERNALS__"
                      ".invoke(arguments[0],arguments[1]).then(v=>d({view:v}))"
                      ".catch(e=>d({error:e}));",
            "args": [cmd, args or {}]})
    finally:
        wd(port, "DELETE", f"/session/{sid}")
    if not isinstance(got, dict) or "view" not in got:
        raise AssertionError(f"{cmd} on the real desktop answered {got!r}")
    return got["view"]


def _wait_webdriver(port, pid):
    """Until the app answers a command through its page: the WebDriver server answers /status
    before the page has loaded, and a dev build loading its front end from a server was measured
    answering 500 to a command then."""
    deadline = time.monotonic() + REAL_WAIT_S
    # Whether any try got an answer: only when none ever did is the deadline the machine's. An
    # answer that was wrong, at any try, is the app's, and stays a plain failure.
    answered = False
    while True:
        try:
            wd(port, "GET", "/status")
            ask(port, "plugin:app|identifier")
            return
        except (urllib.error.URLError, OSError) as e:
            answered = answered or isinstance(e, urllib.error.HTTPError)
        except (ValueError, AssertionError, TypeError, KeyError):
            answered = True
        if lanetest.identity(pid) is None:
            raise AssertionError(f"the real desktop pid {pid} ended before its WebDriver answered")
        if time.monotonic() >= deadline:
            expired = AssertionError if answered else lanetest.BoundExpired
            raise expired(f"the real desktop's WebDriver on {port} never answered in "
                          f"{REAL_WAIT_S}s")
        time.sleep(0.5)


def _exe_dir(bundle):
    return os.path.realpath(os.path.join(bundle, "Contents", "MacOS")) + os.sep


def _inside(pid, exe_dir):
    """True while `pid` is a process whose executable lies in `exe_dir`: never this one."""
    now = lanetest.identity(pid) if isinstance(pid, int) and pid > 1 and pid != os.getpid() \
        else None
    return now is not None and os.path.realpath(now[1]).startswith(exe_dir)


def _holding(path):
    """The pids `lsof` shows holding a file in `path`; none when it no longer exists."""
    if not os.path.isdir(path):
        return set()
    out, why = lanetest.lsof_run([lanetest.LSOF, "-nP", "-Fpfn", "+D", path], timeout=60)
    why = why or lanetest.lsof_failure(out)
    if why:
        raise lanetest.LaneTestError(f"cannot list the holders of {path}: {why}")
    if out.returncode == 1 and not out.stdout:
        # lsof's own "nothing listed" for a search term; `_holders` reads only a listing.
        return set()
    return lanetest._holders(out.stdout, path)


def _term_inside(pids, exe_dir, wait_s=30):
    """TERM each of `pids` that is a process of the bundle whose executables are in `exe_dir`,
    and wait until none is. Every other pid is left alone. Returns the pids signalled. One that
    outlives TERM is the app's own failure, never the machine's speed."""
    mine = [p for p in sorted(pids) if _inside(p, exe_dir)]
    for p in mine:
        with contextlib.suppress(ProcessLookupError):
            os.kill(p, signal.SIGTERM)
    deadline = time.monotonic() + wait_s
    while any(_inside(p, exe_dir) for p in mine):
        if time.monotonic() >= deadline:
            raise AssertionError(f"the real desktop's processes {mine} outlived TERM")
        time.sleep(0.25)
    return mine


def _end_ours(pid, bundle, path):
    """TERM `pid`, then whatever the bundle's own executable left holding the test dir `path`
    (the app's terminal-sessions daemon detaches and outlives it), each only while it is still
    a process of this bundle."""
    _term_inside({pid} | _holding(path), _exe_dir(bundle))


# ------------------------------------------------------------------ what a killed run leaves

# A run killed mid-case (SIGKILL runs no handler) leaves its real desktop running, and the next
# run's launch of that identity is refused. Every launch is noted here, in the holder's test dir on
# the REAL scratch root, before it starts; the next run, holding the build dir's lock, ends what a
# dead run noted (`reclaim_killed_runs`). A note under BOX alone would be lost with the run.
# WHY EACH NOTE NAMES ITS OWN DESKTOPS DIR: one checkout's tier runs under more than one
# CARGO_TARGET_DIR, and every run builds the holder's one slot identity, so a killed run's desktop
# under one build dir blocks the next launch under any other, and the next run's release deletes
# the holder's test dir and the notes in it. Each note is judged against the desktops dir it was
# made under, accepted only where that dir carries this checkout's stamp (OWNER_STAMP).
LAUNCHES = "real-tier-launches.json"
OWNER_STAMP = "real-tier-checkout"
# The desktops dir the running tier builds in, set by `real_desktops`: launches are noted under it.
_DESKTOPS = None
# Set only by lanes_real_tier_test.py: the file a run writes once its real desktop answers, then
# waits there to be killed, as a run killed mid-case is.
HOLD_VAR = "LANES_REAL_TIER_HOLD"
HOLD_S = 600
# Comma-separated case names: the run runs only these (lanes_real_tier_test.py).
CASES_VAR = "LANES_DECLARE_TEST_CASES"


def _launches_path():
    return os.path.join(lanetest.testdir(holder_job(), REAL_ROOT), LAUNCHES)


# The sweep releases a lane test dir no registered lane worktree owns, and the holder's job is no
# lane's, so a sweep during a run took the dir and the notes in it. The run keeps this file open
# in the dir while it uses it: the sweep keeps a dir a process holds. A killed run's closes with it.
HELD = "real-tier-run.held"


@contextlib.contextmanager
def _holder_taken(root):
    """The holder's test dir under `root`, minted, and held open for as long as the run uses it.
    Yields it."""
    path, _ = lanetest.ensure(holder_job(), root)
    with open(os.path.join(path, HELD), "a", encoding="utf-8"):
        yield path


def _read_launches():
    try:
        with open(_launches_path(), encoding="utf-8") as fh:
            notes = json.load(fh)
    except FileNotFoundError:
        return {}
    if not isinstance(notes, dict):
        raise AssertionError(f"{_launches_path()} is not a map of launches")
    return notes


def _write_launches(notes):
    path = _launches_path()
    with open(path + ".tmp", "w", encoding="utf-8") as fh:
        json.dump(notes, fh, indent=1)
    os.replace(path + ".tmp", path)


def _stamp_desktops(desktops):
    """Mark the desktops dir `desktops` as this checkout's (OWNER_STAMP)."""
    with open(os.path.join(desktops, OWNER_STAMP), "w", encoding="utf-8") as fh:
        fh.write(os.path.realpath(CHECKOUT) + "\n")


def _not_ours(desktops):
    """Why the desktops dir `desktops` is not one this checkout's tier builds in, or None."""
    real = os.path.realpath(desktops or "")
    if not desktops or os.path.basename(real) != lanes.DESKTOPS or not os.path.isdir(real):
        return f"{desktops!r} is no desktops dir"
    stamp = os.path.join(real, OWNER_STAMP)
    try:
        if os.path.islink(stamp):
            raise OSError("a link")
        with open(stamp, encoding="utf-8") as fh:
            named = fh.read().strip()
    except OSError as e:
        return f"{real} carries no {OWNER_STAMP} ({e})"
    if named != os.path.realpath(CHECKOUT):
        return f"{real} belongs to the checkout {named}"
    return None


def _note_launch(key, **fields):
    if not _DESKTOPS:
        raise AssertionError("a real-tier launch noted outside `real_desktops`")
    notes = _read_launches()
    notes[key] = {**notes.get(key, {}), **fields, "desktops": os.path.realpath(_DESKTOPS)}
    _write_launches(notes)


def _forget_launch(key):
    notes = _read_launches()
    notes.pop(key, None)
    _write_launches(notes)


def reclaim_killed_runs():
    """End what a killed run of this tier left running, from its notes (LAUNCHES), under whichever
    build dir it ran. Called with the current build dir's lock held; the note's own run is still
    proven dead (its pid no longer runs as recorded). Signalled: only processes whose executable
    lies inside the noted bundle, itself inside the desktops dir the note was made under, which
    carries this checkout's stamp (`_not_ours`), found as the noted pid, as a running app of the
    bundle's identifier, or as a holder of the dead run's test dir. Returns one line per launch
    ended; a note it may not act on is a failure, kept."""
    said = []
    notes = _read_launches()
    for key, note in sorted(notes.items()):
        owner, owner_id = note.get("owner"), note.get("owner_id")
        if isinstance(owner, int) and owner > 1 and owner_id is not None \
                and list(lanetest.identity(owner) or ()) == owner_id:
            fail(f"real-tier launch {key}: its run, pid {owner}, still runs; kept")
            continue
        desktops = note.get("desktops")
        why = _not_ours(desktops)
        if why:
            fail(f"real-tier launch {key}: {why}; kept")
            continue
        bundle = os.path.realpath(note.get("bundle") or "")
        if not bundle.startswith(os.path.realpath(desktops) + os.sep):
            fail(f"real-tier launch {key}: bundle {bundle} is not inside {desktops}; kept")
            continue
        found = {note["pid"]} if isinstance(note.get("pid"), int) else set()
        with contextlib.suppress(focus.FocusError):
            found |= set(focus.app_pids(focus.bundle_id(bundle)))
        found |= _holding(note.get("testdir") or "")
        ended = _term_inside(found, _exe_dir(bundle))
        box = note.get("box") or ""
        if os.path.basename(box).startswith(BOX_PREFIX) and not os.path.islink(box) \
                and os.path.dirname(os.path.realpath(box)) == os.path.dirname(BOX) \
                and os.path.realpath(box) != BOX:
            shutil.rmtree(box, ignore_errors=True)
        del notes[key]
        _write_launches(notes)
        said.append(f"real-tier: a killed run's {os.path.basename(bundle)} ended "
                    f"(pids {ended or 'none left'})")
    return said


_launch_count = 0


def _hold_if_asked(pid, bundle):
    """Under HOLD_VAR alone: say which real desktop runs, then wait to be killed."""
    hold = os.environ.get(HOLD_VAR)
    if not hold:
        return
    with open(hold + ".tmp", "w", encoding="utf-8") as fh:
        json.dump({"pid": pid, "bundle": bundle, "box": BOX}, fh)
    os.replace(hold + ".tmp", hold)
    time.sleep(HOLD_S)
    fail(f"held {HOLD_S}s under {HOLD_VAR} and never killed")


@contextlib.contextmanager
def real_lane(job, bundle, ident, slot, recorded=True, env=None):
    """A scratch root where `job` holds slot `slot`, named by `lanes.desktop_identity` (as
    `lanes.py app` and self-pair.sh name a desktop), with the real desktop `bundle`, whose bundle
    identifier is `ident`, running on that job's data and a WebDriver port, given `env` as well.
    `ident` is the slot's own for the lane's build, another for a build the verbs must refuse.
    `recorded` launches it as `lanes.py app` does (`lanes.launch_app`, which records it as the
    job's app); otherwise as self-pair.sh does, by `focus` alone. Noted for the next run before it
    starts (LAUNCHES). Yields {"root", "port", "pid", "data"}."""
    global _launch_count
    with scratch_root() as root:
        # Lanes holding the slots below: a fresh root's lane takes the lowest free slot.
        for n in range(1, slot):
            lanetest.app_slot(f"below-{n}", root)
        got, _, data = lanes.desktop_identity(job, root)
        if got != lanetest.slot_identity(slot)[0]:
            raise AssertionError(f"{job} took {got}, not slot {slot}")
        port = lanes._free_port()
        env = {**(env or {}), "TAURI_WEBDRIVER_PORT": str(port)}
        path = lanetest.testdir(job, root)
        pid = None
        _launch_count += 1
        key = f"{os.getpid()}-{_launch_count}"
        _note_launch(key, owner=os.getpid(), owner_id=list(lanetest.identity(os.getpid())),
                     bundle=os.path.realpath(bundle), testdir=path, box=BOX, pid=None)
        try:
            try:
                if recorded:
                    pid, verdict, _ = lanes.launch_app(job, bundle, {"identifier": ident}, data,
                                                       root, env=env, owner=os.getpid())
                else:
                    app_env, args = focus.lane_env(job, {"HYLLA_DATA_DIR": data, **env}, root)
                    pid = focus.launch(bundle, app_env, os.path.join(path, "app.log"), args=args)
            except focus.WaitExpired as e:
                # The launch's own wait for the app or its window: the clock's, not a wrong value.
                raise lanetest.BoundExpired(str(e)) from None
            _note_launch(key, pid=pid)
            if recorded and focus.failed(verdict):
                fail(f"the real desktop took the front: {focus.describe(verdict)}")
            _wait_webdriver(port, pid)
            _hold_if_asked(pid, bundle)
            yield {"root": root, "port": port, "pid": pid, "data": data}
        finally:
            if pid is not None:
                _end_ours(pid, bundle, path)
            _forget_launch(key)
            report = lanetest.release(job, root, sims=False)
            if report["failed"] or report["kept"]:
                fail(f"the real desktop's lane was not released: {report}")


def declare(*argv, env=None, lane=LANE, timeout=120):
    """(exit code, stdout, stderr) of the real CLI, run while this process keeps serving. `lane`
    is the checkout passed as `--lane`; None passes none, so the job's own worktree is read. One
    that does not end is its own hang, a plain failure."""
    extra = ["--lane", lane] if lane is not None else []
    p = subprocess.run([sys.executable, "-B", LANES, "declare", *argv, *extra],
                       capture_output=True, text=True, timeout=timeout, env=env)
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
def a_hung_cli_and_an_ignored_term_are_plain_failures():
    """`lanes.py declare` not ending, and a process that outlives TERM, are this tooling's own
    failures, never a deadline the gate may re-run: no real desktop is needed to see either."""
    try:
        declare("--help", timeout=0.001)
    except lanetest.BoundExpired as e:
        fail(f"a declare that did not end is a deadline: {e}")
    except subprocess.TimeoutExpired:
        pass
    else:
        fail("control: lanes.py declare ended within 1 ms")
    child = subprocess.Popen(
        [sys.executable, "-c", "import signal, time; signal.signal(signal.SIGTERM, signal.SIG_IGN);"
         " print('ready', flush=True); time.sleep(60)"], stdout=subprocess.PIPE, text=True)
    try:
        child.stdout.readline()
        now = lanetest.identity(child.pid)
        exe_dir = os.path.dirname(os.path.realpath(now[1])) + os.sep if now else None
        if exe_dir is None:
            return fail(f"control: the TERM-ignoring child {child.pid} is not running")
        try:
            _term_inside({child.pid}, exe_dir, wait_s=0.5)
        except lanetest.BoundExpired as e:
            fail(f"a process that outlived TERM is a deadline: {e}")
        except AssertionError:
            pass
        else:
            fail("control: TERM ended a process that ignores it")
    finally:
        child.kill()
        child.wait()


@case
def declares_on_the_real_desktop_and_only_on_its_own_lane():
    """The real wdio desktop, named and launched as `lanes.py app` does. Each refusal is read off
    the app's own answers and saves nothing; then the declaration saves the shipped list, keeps
    the rest of the row, and says what it declared, on which pid and data."""
    if REAL is None:
        return
    bundle, ident, slot = REAL["slot"]
    with real_lane("x", bundle, ident, slot) as r:
        port, root = r["port"], r["root"]
        before = ask(port, "remote_link_settings_show")
        base = before.get("settings") or before.get("shipped")
        if before.get("fullAppCommands") != SHIPPED:
            return fail(f"control: the real desktop does not ship {SEED}: {before}")
        slot_file = os.path.join(lanetest.testdir("x", root), lanetest.SLOT)
        # What self-pair.sh recorded before it took a slot: the identifier alone.
        os.rename(slot_file, slot_file + ".away")
        lanetest.record_identifier("x", "app.hylla.test.x", root)
        expect("real app, x holds no slot", declare("x", "full-app", "--port", str(port)), 3,
               "no lane test app was built for x")
        os.rename(slot_file + ".away", slot_file)
        # The app is another slot's build than the one x holds.
        other = lanetest.slot_identity(slot + 1)[0]
        with open(slot_file, "w", encoding="utf-8") as fh:
            fh.write(f"{slot + 1}\n")
        expect("real app, x holds another slot", declare("x", "full-app", "--port", str(port)),
               3, f"'{ident}'", f"not the lane test app {other}")
        with open(slot_file, "w", encoding="utf-8") as fh:
            fh.write(f"{slot}\n")
        # Job y's lane, while the app holds x's data.
        lanetest.app_slot("y", root)
        expect("real app declared for y", declare("y", "full-app", "--port", str(port)), 3,
               "outside")
        # Read from the lane named, never the running checkout, whose list the app ships.
        longer = lane_checkout(LONGER)
        expect("real app, a lane shipping one command more",
               declare("x", "full-app", "--port", str(port), lane=longer), 1,
               "phone_link_full_app.json")
        after = ask(port, "remote_link_settings_show")
        if after.get("settings") != before.get("settings"):
            fail(f"a refused declaration changed the real row: {before.get('settings')} -> "
                 f"{after.get('settings')}")

        code, out, err = declare("x", "full-app", "--port", str(port))
        if (code, err) != (0, ""):
            return fail(f"declare on the real {ident}: exit {code}\nstdout: {out}\nstderr: {err}")
        head = f"declared full-app on {ident}: {len(SHIPPED)} commands (pid {r['pid']}"
        if head not in out or r["data"] not in out:
            fail(f"declare did not say what it declared, on which pid and data: {out}")
        printed = [line[2:] for line in out.splitlines() if line.startswith("  ")]
        if printed != SHIPPED:
            fail(f"declare printed {printed}, not every command of the seed")
        row = (ask(port, "remote_link_settings_show").get("settings") or {})
        if row.get("commands") != SHIPPED:
            fail(f"the real desktop's row holds {row.get('commands')}, not the seed's")
        kept = {k: v for k, v in base.items() if k != "commands"}
        if {k: row.get(k) for k in kept} != kept:
            fail(f"declare did not keep the rest of the real row: {base} -> {row}")


@case
def refuses_the_real_desktop_built_as_any_other_app():
    """The real wdio desktop built as the phone test app, as a lookalike of the lane's slot, and
    as the per-job name lane apps ran as before slots, each launched on x's data as `lanes.py app`
    launches x's app: refused by name, and the real row is unchanged. The sessions those refusals
    end are seen only by the stand-in below: the app lists none."""
    if REAL is None:
        return
    for ident, _ in REFUSED_BUILDS:
        with real_lane("x", REAL[ident], ident, 1) as r:
            port = r["port"]
            if ask(port, "plugin:app|identifier") != ident:
                fail(f"control: the build for {ident} answers "
                     f"{ask(port, 'plugin:app|identifier')!r}")
                continue
            before = ask(port, "remote_link_settings_show").get("settings")
            expect(f"real app built as {ident}", declare("x", "full-app", "--port", str(port)), 3,
                   f"'{ident}'", "not the lane test app app.hylla.test.slot1")
            after = ask(port, "remote_link_settings_show").get("settings")
            if after != before:
                fail(f"real app built as {ident}: a refusal changed the row: {before} -> {after}")


@contextlib.contextmanager
def _noted_in(root):
    """The launch notes kept under `root`'s holder test dir instead of the real one's, with
    desktops dirs under `root` to note them in: `a` and `b`, two build dirs this checkout's tier
    ran under (stamped); `unstamped`, one it never built in; `foreign`, one another checkout
    stamped. Each holds `<name>.app`. Yields those dirs and "note": `note(desktops, key, bundle)`
    notes a launch made under `desktops` by a run that is dead (its recorded identity no longer
    matches), of `bundle`."""
    global REAL_ROOT, _DESKTOPS
    saved = REAL_ROOT, _DESKTOPS
    REAL_ROOT = root
    lanetest.ensure(holder_job(), root)
    dirs = {}
    for name in ("a", "b", "unstamped", "foreign"):
        dirs[name] = os.path.join(root, f"build-{name}", lanes.DESKTOPS)
        os.makedirs(os.path.join(dirs[name], f"{name}.app"))
    _stamp_desktops(dirs["a"])
    _stamp_desktops(dirs["b"])
    with open(os.path.join(dirs["foreign"], OWNER_STAMP), "w", encoding="utf-8") as fh:
        fh.write(os.path.join(root, "another-checkout") + "\n")

    def note(desktops, key, bundle):
        run_under(desktops)
        _note_launch(key, owner=os.getpid(), owner_id=["a run", "that is dead"],
                     bundle=os.path.realpath(bundle), testdir="", box="", pid=None)

    def run_under(desktops):
        """The build dir the run is under, as `real_desktops` sets it."""
        global _DESKTOPS
        _DESKTOPS = desktops
    try:
        yield {**dirs, "note": note, "run_under": run_under}
    finally:
        REAL_ROOT, _DESKTOPS = saved


def _failures_since(n):
    """The failures recorded since there were `n`, taken back: what a case expected."""
    got = failures[n:]
    del failures[n:]
    return got


@case
def the_next_run_under_any_build_dir_ends_a_killed_runs_launch():
    """This checkout's tier run under two build dirs (two CARGO_TARGET_DIRs): the run under `b`
    killed, the next run under `a`. Every run builds the holder's one slot identity, so `b`'s
    desktop would block `a`'s launch: the run under `a` ends it, judged against `b`, where it was
    launched, fails on nothing, and drops the note."""
    with scratch_root() as root, _noted_in(root) as n:
        a, b = n["a"], n["b"]
        n["note"](b, "killed-under-b", os.path.join(b, "b.app"))
        n["run_under"](a)
        before = len(failures)
        said = reclaim_killed_runs()
        got = _failures_since(before)
        if got or len(said) != 1 or "b.app ended" not in said[0]:
            fail(f"a run under {a} did not end the killed run's launch under {b}: {said} {got}")
        before = len(failures)
        said = reclaim_killed_runs()
        got = _failures_since(before)
        if said or got:
            fail(f"an ended launch was noted still: {said} {got}")


@contextlib.contextmanager
def _no_simulators():
    """lanetest's simctl replaced by a recorder that lists no device, so a release this suite
    reaches never drives the real simctl, and a runner with no simctl at all (Linux CI) does not
    fail it. Yields the calls it saw."""
    calls = []

    def runner(argv):
        calls.append(list(argv))
        if argv[:4] == ["xcrun", "simctl", "list", "devices"]:
            return (0, json.dumps({"devices": {}}), "")
        return (1, "", f"this suite lists simulators only, not {argv}")
    saved = lanetest.SIM_RUNNER
    lanetest.SIM_RUNNER = runner
    try:
        yield calls
    finally:
        lanetest.SIM_RUNNER = saved


@case
def a_sweep_while_a_run_holds_the_holders_dir_keeps_it():
    """The sweep releases a lane test dir no registered lane worktree owns (`reap`'s testdir
    arm), and the holder's job is no lane's. While a run has the holder's dir (`_holder_taken`),
    the sweep keeps it and its notes; once the run lets it go, the sweep takes it."""
    def sweep(root):
        report = {"kept": [], "failed": [], "deleted": [], "notes": []}
        reap._sweep_testdir(os.path.basename(lanetest.testdir(holder_job(), root)), root,
                            reap.REPO, [], None, lambda _: 0, False, report, idle_s=0)
        return report
    with _no_simulators(), scratch_root() as root:
        with _holder_taken(root) as path:
            with open(os.path.join(path, LAUNCHES), "w", encoding="utf-8") as fh:
                fh.write("{}")
            report = sweep(root)
            if not os.path.isfile(os.path.join(path, LAUNCHES)):
                fail(f"a sweep during a run deleted the holder's dir {path}: {report}")
        report = sweep(root)
        if os.path.lexists(path):
            fail(f"control: a sweep once the run let the holder's dir go kept it: {report}")


@case
def a_note_outside_a_desktops_dir_this_checkout_owns_is_kept():
    """A note of a desktops dir this checkout never built in, of one another checkout stamped,
    and of a bundle outside the dir it was noted under: each refused, kept for the next run, and
    nothing is signalled."""
    with scratch_root() as root, _noted_in(root) as n:
        for label, desktops, bundle, needle in (
                ("never built in", n["unstamped"], os.path.join(n["unstamped"], "unstamped.app"),
                 f"carries no {OWNER_STAMP}"),
                ("another checkout's", n["foreign"], os.path.join(n["foreign"], "foreign.app"),
                 "belongs to the checkout"),
                ("a bundle outside it", n["a"], os.path.join(n["b"], "b.app"), "is not inside")):
            with open(_launches_path(), "w", encoding="utf-8") as fh:
                json.dump({}, fh)
            n["note"](desktops, "note", bundle)
            n["run_under"](n["a"])
            for attempt in ("first", "next"):
                before = len(failures)
                said = reclaim_killed_runs()
                got = _failures_since(before)
                if said or len(got) != 1 or needle not in got[0] or "kept" not in got[0]:
                    fail(f"{label}, {attempt} run: took the note, or not for {needle!r}: "
                         f"{said} {got}")


@case
def refuses_every_app_but_the_jobs_lane_test_app():
    """Answers no real build may give, so a stand-in gives them, each for its own reason. The
    installed (`app.hylla`) and dev (`app.hylla.dev`) identities: a build under either would share
    the developer's own app state, which macOS keys by identifier. An empty answer and an error:
    the real app answers its compiled identifier and nothing else. Refused, nothing saved, and the
    session it opened is ended."""
    for ident, shown in (("app.hylla", "'app.hylla'"), ("app.hylla.dev", "'app.hylla.dev'"),
                         ("", "'unknown'"), ({"error": "denied"}, "'unknown'")):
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
    with lane("x", slotted=False), listener() as port:
        expect("no slot", declare("x", "full-app", "--port", str(port.port)), 3,
               "no lane test app was built for x")
        if port.contacted:
            fail(f"no slot: the app was asked anyway: {port.contacted}")


@case
def refuses_without_a_lane_test_dir_and_never_asks_the_app():
    with lane("x", minted=False, held=("elsewhere",)), listener() as port:
        expect("no lane test dir", declare("x", "full-app", "--port", str(port.port)), 3,
               "hylla-lanetest-x", "does not exist")
        if port.contacted:
            fail(f"no lane test dir: the app was asked anyway: {port.contacted}")


@case
def refuses_a_lane_test_dir_lanetest_did_not_mint_for_the_job():
    with lane("x", marker="y"), listener() as port:
        expect("marker names y", declare("x", "full-app", "--port", str(port.port)), 3,
               "names 'y'")
        if port.contacted:
            fail(f"marker names y: the app was asked: {port.contacted}")


@case
def refuses_a_listener_holding_a_settings_db_outside_the_lane():
    for held in (("elsewhere",), ("data", "elsewhere")):
        with lane("x", held=held), listener() as port:
            expect(f"held {held}", declare("x", "full-app", "--port", str(port.port)), 3,
                   "outside")
            if port.contacted:
                fail(f"held {held}: the app was asked: {port.contacted}")


@case
def refuses_another_jobs_app_holding_its_own_lane():
    """Job y's lane app, holding y's data, is never declared for x, though x's lane exists."""
    with scratch_root() as root:
        lanetest.ensure("x", root)
        lanetest.app_slot("x", root)
        _, ydata = lanetest.ensure("y", root)
        db = os.path.join(ydata, "settings.db")
        open(db, "a").close()
        fd = os.open(db, os.O_RDONLY)
        try:
            with listener() as port:
                expect("y's app for x", declare("x", "full-app", "--port", str(port.port)), 3,
                       "outside")
                if port.contacted:
                    fail(f"y's app for x: the app was asked: {port.contacted}")
        finally:
            os.close(fd)


@case
def refuses_a_listener_holding_no_settings_db():
    with lane("x", held=()), listener() as port:
        expect("holds none", declare("x", "full-app", "--port", str(port.port)), 3,
               "holds no settings.db")


@case
def refuses_when_nothing_listens():
    with lane("x"):
        held = Listener()
        held.close()
        expect("nothing listens", declare("x", "full-app", "--port", str(held.port)), 3,
               "no process listens")


@case
def refuses_two_listeners_on_the_port():
    if not hasattr(socket, "SO_REUSEPORT"):
        print("SKIP refuses_two_listeners_on_the_port: no SO_REUSEPORT here")
        return
    with lane("x"), listener(reuse_port=True) as port:
        other = subprocess.Popen(
            [sys.executable, "-c",
             "import socket,sys,time\ns=socket.socket()\n"
             "s.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEPORT,1)\n"
             "s.bind(('127.0.0.1',int(sys.argv[1])))\ns.listen()\nprint('up',flush=True)\n"
             "time.sleep(120)\n", str(port.port)],
            stdout=subprocess.PIPE, text=True)
        try:
            if other.stdout.readline().strip() != "up":
                return fail("control: the second listener never came up")
            expect("two listeners", declare("x", "full-app", "--port", str(port.port)), 3,
                   "more than one process listens")
            if port.contacted:
                fail(f"two listeners: the app was asked: {port.contacted}")
        finally:
            other.kill()
            other.wait()


@case
def refuses_a_list_that_does_not_ship_before_anything_else():
    with lane("x"), listener() as port:
        for name in ("board", "files", ""):
            expect(f"list {name!r}", declare("x", name, "--port", str(port.port)), 3,
                   "the one that ships is full-app")
            expect(f"--check {name!r}", declare("x", name, "--check"), 3,
                   "the one that ships is full-app")
        if port.contacted:
            fail(f"a list that does not ship still asked the app: {port.contacted}")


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
    longer = lane_checkout(LONGER)
    code, out, err = declare("x", "full-app", "--check", lane=longer, env=env)
    if code != 0 or f"full-app ships {len(LONGER)} commands ({longer}" not in out:
        fail(f"--check on a lane shipping a longer list: exit {code}\n{out}{err}")


@case
def fails_loud_when_the_save_does_not_hold():
    """A save the real app always holds: only a stand-in can drop the list or stop listening."""
    for mode, needle in (("drops", "did not hold"), ("stops", "stopped listening")):
        with lane("x"), desktop("app.hylla.test.slot1", save=mode) as d:
            expect(f"save {mode}", declare("x", "full-app", "--port", str(d.port)), 1, needle)


@case
def with_no_lane_named_reads_the_jobs_own_worktree_and_refuses_when_it_is_absent():
    """No --lane: the list is read from the job's worktree, never from the checkout running the
    tool. Job x has none here, so it is refused before the app is asked."""
    with lane("x"), listener() as port:
        for argv in (("--port", str(port.port)), ("--check",)):
            expect(f"no lane checkout {argv}", declare("x", "full-app", *argv, lane=None), 3,
                   "no lane checkout", f"{os.sep}wt-x")
        if port.contacted:
            fail(f"no lane checkout: the app was asked anyway: {port.contacted}")


@case
def the_default_lane_checkout_is_the_worktree_the_app_is_built_from():
    """In-process: with no --lane, the checkout is `_lane_path(repo, job)`, where `app` builds."""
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
    global REAL
    only = [n for n in os.environ.get(CASES_VAR, "").split(",") if n]
    # The refused identities are built only for the case that runs them.
    needed = refuses_the_real_desktop_built_as_any_other_app
    extras = REFUSED_BUILDS if not only or needed.__name__ in only else ()
    ended = []
    with real_desktops(extras) as REAL:
        # Each case's failures are its own; what the real tier's build and release add is no
        # case's (lanetest.finish_cases).
        ended = lanetest.run_cases(ran, failures, CASES_VAR)
    return lanetest.finish_cases("lanes_declare", CASES_VAR, ended, failures)


if __name__ == "__main__":
    sys.exit(main())
