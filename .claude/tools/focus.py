"""Background launch, and the check that a lane's app or simulator never takes the front.

    python3 -B focus.py check [--bundle ID]... [--pid P]... [--seconds N]
    python3 -B focus.py open-binary <executable> --bundle-id ID --job J [--name N] [--log F]
                                    [--env K=V]...
    python3 -B focus.py keep-parked --pid P --bundle ID

The developer keeps working while agents run apps. A lane window may be VISIBLE; it must never take
the keyboard or jump in front of what he is using.

WHY `open -g`: measured on this host, a lane `.app` launched with `open -g` stayed behind the active
app for the whole watch, even though tao calls `activateIgnoringOtherApps` at launch: the system's
cooperative activation denies a request from an app launched in the background. Its window lands
directly behind the active window, visible and never in front. A process exec'd straight from a
shell carries no such mark.

WHY A WRAPPER FOR A BARE BINARY: `open` launches bundles only. A cargo-built `hylla-app` is placed
in a minimal `.app` beside itself (hard link, so no bytes are copied) and launched as a bundle.

WHY TRANSITIONS: the check fails when the front CHANGES TO a watched app while it watches, which is
what a launch or a test step does. An unreadable front app is a failure: a check that cannot see is
not a check that passed. When the front app QUITS, macOS hands the front to the next window in
order, which can be a lane window sitting just behind it; that is reported, not counted, because the
lane did nothing.

WHY A TEST APP ALREADY IN FRONT FAILS: an agent runs the check around a step that drives the app.
If the app holds the front when the watch begins, every key the step sends lands in it and every key
the developer types does too, whoever put it there. Measured: a lane app held the front for an hour
and a half after a window manager handed it over, and the check said "ok". A shared simulator
viewer in front at the start is still only reported: it may be the developer's own.

WHY LANE WINDOWS ARE PARKED (`park`): the developer runs AeroSpace, which tiles every new window into
his focused workspace and, when a window there closes, activates another window there. Measured
from WindowServer's log: eleven times in one night a lane app quit and AeroSpace's connection made a
SIBLING lane app frontmost within 60 ms, taking the front from his own app, until that lane was
released. A lane window moved to its own AeroSpace workspace is never a candidate, and moving it
activates nothing.

WHY A WATCHER KEEPS THEM PARKED (`keep-parked`): `park` moves the windows that exist at launch. A
window the app opens later, such as Settings or a dialog, is tiled into the developer's focused
workspace like any other. The watcher listens to AeroSpace's own `window-detected` events for the
app's bundle id and moves every window of the app's pid that is outside LANE_WORKSPACE. It only
ever moves windows of that one pid, and never with focus. It sweeps once on connect, so a window
opened between `park` and the watcher is caught too, and it exits when the app does.

WHY NO ENV VALUE THAT LOOKS SECRET: `open --env` puts the value in argv, which every process can
read.

WHY A TEST APP NEVER GETS THE DEVELOPER'S HOME (`check_app_env`): with his HOME, a lane app rooted
its file explorer, search and terminals at his home folder, its walks opened Desktop, Documents and
Downloads, and macOS asked him for access to them; its terminals ran his own shell startup files
and history. `launch` refuses before anything runs unless HOME, ZDOTDIR, HISTFILE and the XDG dirs
are declared, none is or lies inside the account's real home, and no path in any variable or launch
argument does: in any letter case, through any symlink or the data volume's firmlink, as a file URL
encoded or not, and wherever in the value it sits, such as after `--root=`. A path carrying `~` or
`$`, and a relative launch argument, are refused outright: what they name is decided later, by
whatever expands or resolves them. The real home is the account's, from the password database, never $HOME, which
anything can set.

WHY `open` RUNS WITH A SCRUBBED ENV: open(1) says an opened app inherits the environment of the
shell that ran `open`; the Tauri suites' launcher says it gets launchd's instead. Running `open`
under only the variables below plus the declared ones gives the app the same environment either way,
and never this shell's, which may carry a session's tokens.
"""

import argparse
import json
import os
import plistlib
import pwd
import re
import shutil
import signal
import subprocess
import sys
import threading
import time
import unicodedata
import urllib.parse

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lanetest  # noqa: E402
import reap  # noqa: E402

# Simulator.app before Xcode 27; Device Hub from Xcode 27 on.
SIM_VIEWERS = ("com.apple.iphonesimulator", "com.apple.dt.Devices")
POLL_S = 0.2
# How long a launch is watched once it has returned. Measured: the lane app's window appears within
# a few seconds of `open`, and the front never moved in 25 s of watching.
WATCH_S = 10.0
LAUNCH_WAIT_S = 60.0
SECRETISH = re.compile(r"KEY|TOKEN|SECRET|PASSWORD|CREDENTIAL", re.I)
_ASN = re.compile(r"ASN:0x[0-9a-fA-F]+-0x[0-9a-fA-F]+")
# `lsappinfo info -only` has printed both `"pid"=N` and, inside a record of NULL fields, `pid = N`.
# Anchored at a line start: the full record also carries `token=[... pid=N ...]`.
_PID = re.compile(r'^\s*(?:"pid"|pid)\s*=\s*(\d+)', re.M)
_BUNDLE = re.compile(r'^\s*(?:"CFBundleIdentifier"|bundleID)\s*=\s*"([^"]*)"', re.M)


class FocusError(RuntimeError):
    pass


def _run(argv, runner=None, env=None):
    """(code, stdout, stderr). `runner` replaces subprocess in tests; `env`, when given, is the
    whole environment of the command, and a runner is handed it too."""
    if runner is not None:
        return runner(argv) if env is None else runner(argv, env)
    p = subprocess.run(argv, capture_output=True, text=True, env=env)
    return p.returncode, p.stdout, p.stderr


# ------------------------------------------------------------------ the test app's home

# Must each be declared for a test app, and lie inside its HOME.
HOME_VARS = ("HOME", "ZDOTDIR", "HISTFILE", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME",
             "XDG_STATE_HOME")
# The only variables `open` runs with besides the declared ones. PATH is the system's: a PATH from
# a shell carries folders inside the real home.
OPEN_PATH = "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin"
OPEN_KEEP = ("TMPDIR", "LANG", "LC_ALL")


def real_home():
    """The account's home from the password database; $HOME is never asked."""
    return os.path.realpath(pwd.getpwuid(os.getuid()).pw_dir)


def _within(path, base):
    return path == base or path.startswith(base.rstrip(os.sep) + os.sep)


def _fold(path):
    """`path` as a volume that ignores case and Unicode form compares it. macOS volumes do by
    default, so `/USERS/x` there is `/Users/x`; on a volume that keeps case, folding only refuses
    more."""
    return unicodedata.normalize("NFD", path).casefold()


# /usr/share/firmlinks maps /Users, /Volumes and others onto the data volume, and realpath does not
# follow a firmlink, so `/System/Volumes/Data/Users/x` is `/Users/x` under another spelling.
_DATA_VOLUME = "/System/Volumes/Data"


def _off_data_volume(path):
    """`path` without a leading data-volume prefix, in any letter case, or None."""
    n = len(_DATA_VOLUME)
    if _fold(path[:n]) == _fold(_DATA_VOLUME) and path[n:n + 1] in ("", os.sep):
        return path[n:] or os.sep
    return None


def _spellings(path):
    """`path`, plus the same path off the data volume when it is on it."""
    return [p for p in (path, _off_data_volume(path)) if p]


def _in_home(path, real):
    """Whether absolute `path` is a folded `real` or inside it. Judged on the text first, so a path
    inside the home is refused without a single lookup inside it; only a path outside is resolved,
    which catches a symlink that leads in."""
    texts = _spellings(os.path.normpath(path))
    if any(_within(_fold(t), r) for t in texts for r in real):
        return True
    resolved = [s for t in texts for s in _spellings(os.path.realpath(t))]
    return any(_within(_fold(t), r) for t in resolved for r in real)


# What separates the paths one value may carry: `:` lists, `K=V` and `--opt=V`, `,` and `;` lists,
# quotes, a URL's scheme. Whitespace is split separately, because a path may hold a space.
_PATH_SEPS = re.compile(r"[:=,;\"'<>|()]+")
# A file URL's host and path. The host is dropped whatever it is: `localhost` and empty both mean
# this machine, and any other host only refuses more.
_FILE_URL = re.compile(r"file://([^/\s\"'<>|]*)(/[^\s\"'<>|]*)?", re.I)


def _decodings(value):
    """`value` and each percent-decoding of it until nothing changes: whatever reads a URL decodes
    it, and an encoded `%2F` is a slash to it. Each decoding is shorter, so this ends."""
    out = [value]
    while (nxt := urllib.parse.unquote(out[-1])) != out[-1]:
        out.append(nxt)
    return out


def _parts(value):
    """Each word of `value` that could name a path, wherever it sits: after `=`, `:` or a space,
    glued to a short option as in `-R/x`, or as a file URL's path. A word with `/` is returned
    from its first `/`, and whole as a path from `/`, which is the working folder of an app
    `open` launches. A word carrying `~` or `$` is returned as it is: whatever expands it decides
    where it points."""
    for form in _decodings(value):
        for host, path in _FILE_URL.findall(form):
            yield os.sep + (host + (path or "")).lstrip("/")
            if path:
                yield os.sep + path.lstrip("/")
        for piece in _PATH_SEPS.split(form):
            for word in [piece] + piece.split():
                if word.startswith("~") or "$" in word:
                    yield word
                elif "/" in word:
                    # `//x` is `/x` to the kernel, but normpath keeps a leading `//`.
                    yield os.sep + word[word.index("/"):].lstrip("/")
                    yield os.sep + word.lstrip("/")


# A launch argument that opens with a URL scheme is a URL, not a relative folder.
_SCHEME = re.compile(r"[A-Za-z][A-Za-z0-9+.-]*:")


def check_app_env(env, args=(), real=None):
    """Raise unless `env` gives a test app a HOME of its own, away from the real one (module
    docstring). `args` are the app's launch arguments and any file it writes to."""
    real_path = real or real_home()
    # The text and the resolved form: either may be what a variable spells.
    real = {_fold(os.path.normpath(real_path)), _fold(os.path.realpath(real_path))}
    shown = os.path.realpath(real_path)
    env = env or {}
    missing = [v for v in HOME_VARS if not env.get(v)]
    if missing:
        raise FocusError(f"a test app must be given {', '.join(missing)}: without them it gets the "
                         f"developer's own ({shown}); refusing to launch")
    for name, value in list(env.items()) + [("launch argument", a) for a in args]:
        for part in _parts(str(value)):
            if part.startswith("~"):
                raise FocusError(f"{name} names {part!r}: `~` is the developer's home to whatever "
                                 "expands it; refusing to launch")
            if "$" in part:
                raise FocusError(f"{name} names {part!r}: whatever expands `$` there decides the "
                                 "folder, and the app is handed the developer's own USER and "
                                 "LOGNAME; refusing to launch")
            if _in_home(part, real):
                raise FocusError(f"{name} names {part}, the developer's home or inside it "
                                 f"({shown}); refusing to launch")
    for a in args:
        if not (a.startswith("-") or os.path.isabs(a) or _SCHEME.match(a)):
            raise FocusError(f"launch argument {a!r} is a relative path, which the app resolves "
                             "against a working folder nobody declared; refusing to launch")
    home = env["HOME"]
    if not os.path.isabs(home) or not os.path.isdir(home):
        raise FocusError(f"HOME {home!r} is not an existing absolute folder; refusing to launch")
    home = os.path.realpath(home)
    if any(_within(r, _fold(h)) for r in real for h in _spellings(home)):
        raise FocusError(f"HOME {home} holds the developer's home ({shown}); refusing to launch")
    for var in HOME_VARS[1:]:
        if not os.path.isabs(env[var]) or not _within(os.path.realpath(env[var]), home):
            raise FocusError(f"{var} {env[var]!r} is not inside the test app's HOME {home}; "
                             "refusing to launch")


def open_env(env):
    """The whole environment `open` runs with: the system PATH, the account's names, a few
    locale and temp variables, then `env` (module docstring)."""
    user = pwd.getpwuid(os.getuid())
    base = {"PATH": OPEN_PATH, "USER": user.pw_name, "LOGNAME": user.pw_name,
            "SHELL": user.pw_shell}
    base.update({k: os.environ[k] for k in OPEN_KEEP if k in os.environ})
    return {**base, **(env or {})}


def front(runner=None):
    """(bundle id or None, pid) of the frontmost app. Raises when it cannot be read."""
    code, out, err = _run(["lsappinfo", "front"], runner)
    m = _ASN.search(out or "")
    if code or not m:
        raise FocusError(f"lsappinfo front: {(err or out or '').strip() or 'no ASN'}")
    code, out, err = _run(["lsappinfo", "info", "-only", "bundleid", "-only", "pid",
                           m.group(0) + ":"], runner)
    pid = _PID.search(out or "")
    if code or not pid:
        raise FocusError(f"lsappinfo info {m.group(0)}: {(err or out or '').strip() or 'no pid'}")
    bundle = _BUNDLE.search(out)
    return (bundle.group(1) if bundle else None, int(pid.group(1)))


class Watch:
    """Polls the frontmost app on a thread and records every change."""

    def __init__(self, bundles=(), pids=(), runner=None, interval=POLL_S, clock=time.monotonic,
                 alive=None):
        self.bundles, self.pids = set(bundles), set(pids)
        self.runner, self.interval, self.clock = runner, interval, clock
        self.alive = alive or _alive
        self.seen = []  # [(seconds since start, (bundle, pid))]
        self.errors = []
        # Indexes into `seen` where the previous front app had exited: macOS hands the front to
        # the next window in order, which may be a lane's, with nothing the lane did.
        self.handoffs = set()
        self._t0 = None
        self._stop = threading.Event()
        self._thread = None

    def owned(self, app):
        bundle, pid = app
        return bundle in self.bundles or pid in self.pids

    def poll(self):
        if self._t0 is None:
            self._t0 = self.clock()
        t = round(self.clock() - self._t0, 2)
        try:
            app = front(self.runner)
        except FocusError as e:
            self.errors.append((t, str(e)))
            return None
        if not self.seen or self.seen[-1][1] != app:
            if self.seen and not self.alive(self.seen[-1][1][1]):
                self.handoffs.add(len(self.seen))
            self.seen.append((t, app))
        return app

    def start(self):
        self.poll()
        self._thread = threading.Thread(target=self._loop, daemon=True)
        self._thread.start()
        return self

    def _loop(self):
        while not self._stop.wait(self.interval):
            self.poll()

    def stop(self):
        self._stop.set()
        if self._thread:
            self._thread.join()
        self.poll()
        return self.verdict()

    def verdict(self):
        """{"took", "front_at_start", "notes", "errors", "seen"}. Failed when any of took,
        front_at_start or errors is non-empty."""
        took, notes, at_start = [], [], []
        if self.seen and self.owned(self.seen[0][1]):
            first = self.seen[0][1]
            if first[0] in SIM_VIEWERS:
                notes.append(f"{_label(first)} was already frontmost when the watch began: a "
                             "shared viewer may be the developer's own")
            else:
                at_start.append(first)
        for i, ((_, prev), (t, app)) in enumerate(zip(self.seen, self.seen[1:]), start=1):
            if self.owned(app) and not self.owned(prev):
                if i in self.handoffs:
                    notes.append(f"{_label(app)} became frontmost at +{t}s because "
                                 f"{_label(prev)} exited: macOS handed it the front; not counted")
                else:
                    took.append((t, app))
        return {"took": took, "front_at_start": at_start, "notes": notes,
                "errors": list(self.errors), "seen": list(self.seen)}


def _alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def failed(verdict):
    return bool(verdict["took"] or verdict.get("front_at_start") or verdict["errors"])


def _label(app):
    bundle, pid = app
    return f"{bundle or '(no bundle id)'} pid {pid}"


def describe(verdict):
    lines = [f"IN FRONT WHEN THE WATCH BEGAN: {_label(app)} — whatever a step sends now lands in "
             "front of the developer; stop, release it, and drive nothing until his own app is "
             "in front" for app in verdict.get("front_at_start", [])]
    lines += [f"TOOK FOCUS at +{t}s: {_label(app)}" for t, app in verdict["took"]]
    lines += [f"FRONT UNREADABLE at +{t}s: {e}" for t, e in verdict["errors"]]
    lines += [f"note: {n}" for n in verdict["notes"]]
    if not failed(verdict):
        lines.insert(0, "ok front never moved to a watched app: " + " -> ".join(
            _label(app) for _, app in verdict["seen"]))
    return "\n".join(lines)


def watch_for(seconds, bundles=(), pids=(), runner=None, sleep=time.sleep):
    w = Watch(bundles, pids, runner).start()
    sleep(seconds)
    return w.stop()


# ------------------------------------------------------------------ background launch


def env_args(env):
    """`--env K=V` pairs for `open`; refuses a key that looks like it carries a secret."""
    out = []
    for key, value in (env or {}).items():
        if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", key):
            raise FocusError(f"env name {key!r} is not a variable name; refusing")
        if SECRETISH.search(key):
            raise FocusError(f"{key}: `open --env` puts the value in argv, readable by every "
                             "process; refusing a variable that looks like a secret")
        out += ["--env", f"{key}={value}"]
    return out


def open_argv(app, env=None, log=None, new=True, args=()):
    """The one background launch: never activates. `new` starts an instance of our own; without it
    `open` hands the request to a running instance, which is how a shared viewer is reused. `args`
    reach the app's own argv, so they go last."""
    argv = ["open", "-g"] + (["-n"] if new else []) + ["-a", app]
    if log:
        argv += ["--stdout", log, "--stderr", log]
    return argv + env_args(env) + (["--args", *args] if args else [])


def app_pids(bundle_id, runner=None):
    """Pids of the running APPS LaunchServices knows by `bundle_id`.

    Never matched by executable path: the Hylla app starts its terminal-session daemon from its own
    executable, the daemon outlives the app by design, and it is no app LaunchServices tracks.
    """
    code, out, err = _run(["lsappinfo", "find", f"bundleid={bundle_id}"], runner)
    if code:
        raise FocusError(f"lsappinfo find {bundle_id}: {(err or out).strip()}")
    pids = []
    for asn in _ASN.findall(out or ""):
        code, info, err = _run(["lsappinfo", "info", "-only", "pid", asn + ":"], runner)
        m = _PID.search(info or "")
        if code or not m:
            raise FocusError(f"lsappinfo info {asn}: {(err or info or '').strip() or 'no pid'}")
        pids.append(int(m.group(1)))
    return pids


def bundle_id(app):
    """CFBundleIdentifier of an `.app`, from its Info.plist."""
    try:
        with open(os.path.join(app, "Contents", "Info.plist"), "rb") as fh:
            ident = plistlib.load(fh)["CFBundleIdentifier"]
    except (OSError, KeyError, plistlib.InvalidFileException) as e:
        raise FocusError(f"{app}: no readable CFBundleIdentifier ({e})") from None
    if not isinstance(ident, str) or not ident:
        raise FocusError(f"{app}: CFBundleIdentifier {ident!r} is not a name")
    return ident


def launch(app, env=None, log=None, runner=None, sleep=time.sleep, wait_s=LAUNCH_WAIT_S,
           clock=time.monotonic, args=(), real=None):
    """`open -g` the bundle and return the pid of the one new app. Refuses, before anything runs,
    a test app without a home of its own (`check_app_env`), and an app whose bundle id already
    runs: which pid is ours would be a guess. `args` are the app's launch arguments."""
    check_app_env(open_env(env), list(args) + ([log] if log else []), real)
    ident = bundle_id(app)
    running = app_pids(ident, runner)
    if running:
        raise FocusError(f"{ident} already runs as pid {running}; release it first")
    code, out, err = _run(open_argv(app, env, log, args=args), runner, open_env(env))
    if code:
        raise FocusError(f"open -g {app}: {(err or out).strip()}")
    deadline = clock() + wait_s
    while True:
        pids = app_pids(ident, runner)
        if len(pids) == 1:
            return pids[0]
        if len(pids) > 1:
            raise FocusError(f"{len(pids)} apps run as {ident} after one launch: {pids}")
        if clock() >= deadline:
            raise FocusError(f"{app} did not start within {wait_s:g}s" +
                             (f"; see {log}" if log else ""))
        sleep(0.25)


def open_shared(app, runner=None, sleep=time.sleep, wait_s=LAUNCH_WAIT_S, clock=time.monotonic):
    """One instance of a shared app, such as the simulator viewer, in the background.

    Returns (pid, opened). A running instance is reused and nothing is opened: `-n` here started a
    new Device Hub per call, and nothing closed them. `opened` says whether this call started it,
    so the caller closes only what it started.
    """
    ident = bundle_id(app)
    running = app_pids(ident, runner)
    if running:
        return running[0], False
    code, out, err = _run(open_argv(app, new=False), runner)
    if code:
        raise FocusError(f"open -g {app}: {(err or out).strip()}")
    deadline = clock() + wait_s
    while True:
        pids = app_pids(ident, runner)
        if len(pids) == 1:
            return pids[0], True
        if len(pids) > 1:
            # Someone else opened one at the same moment: none of them is provably ours.
            return pids[0], False
        if clock() >= deadline:
            raise FocusError(f"{app} did not start within {wait_s:g}s")
        sleep(0.25)


AEROSPACE_ID = "bobko.aerospace"
# The developer's AeroSpace workspace D: test windows stay in reach there and never sit in the
# workspace he is working in (DL-537).
LANE_WORKSPACE = "D"
# A lane window appears once the page has painted; measured within seconds of launch.
PARK_WAIT_S = 30.0
_WINDOW_ROW = re.compile(r"^\s*(\d+)\|(\d+)\|(.*?)\s*$")


def _windows(cli, runner):
    """{window id: (pid, workspace)} of every window AeroSpace manages."""
    code, out, err = _run([cli, "list-windows", "--all", "--format",
                           "%{window-id}|%{app-pid}|%{workspace}"], runner)
    if code:
        raise FocusError(f"aerospace list-windows: {(err or out).strip()}")
    rows = {}
    for line in (out or "").splitlines():
        m = _WINDOW_ROW.match(line)
        if not m:
            raise FocusError(f"aerospace list-windows printed {line!r}, not id|pid|workspace")
        rows[int(m.group(1))] = (int(m.group(2)), m.group(3))
    return rows


def park(pid, runner=None, cli=None, sleep=time.sleep, clock=time.monotonic, wait_s=PARK_WAIT_S,
         which=shutil.which):
    """Moves every window of app `pid` out of the developer's AeroSpace workspace into
    LANE_WORKSPACE (module docstring). Returns a line saying what it did.

    AeroSpace not running: nothing tiles or refocuses, so nothing to do. Running but its CLI
    missing or failing, or no window of `pid` within `wait_s`: FocusError, because a lane window
    left in his workspace is exactly what hands the front over.
    """
    if not app_pids(AEROSPACE_ID, runner):
        return "no AeroSpace running: nothing to park"
    cli = cli or which("aerospace")
    if not cli:
        raise FocusError("AeroSpace runs but its `aerospace` CLI is not on PATH: cannot move the "
                         "lane window out of the developer's workspace")
    deadline = clock() + wait_s
    while True:
        mine = sorted(w for w, (p, _) in _windows(cli, runner).items() if p == pid)
        if mine:
            break
        if clock() >= deadline:
            raise FocusError(f"AeroSpace shows no window of pid {pid} within {wait_s:g}s: it was "
                             "not moved out of the developer's workspace")
        sleep(0.25)
    for window in mine:
        code, out, err = _run([cli, "move-node-to-workspace", "--window-id", str(window),
                               LANE_WORKSPACE], runner)
        if code:
            raise FocusError(f"aerospace move-node-to-workspace {window}: {(err or out).strip()}")
    rows = _windows(cli, runner)
    left = [w for w in mine if rows.get(w, (pid, LANE_WORKSPACE))[1] != LANE_WORKSPACE]
    if left:
        raise FocusError(f"windows {left} of pid {pid} are still outside {LANE_WORKSPACE}")
    return f"parked {len(mine)} window(s) of pid {pid} in AeroSpace workspace {LANE_WORKSPACE}"


# `subscribe` sends the current mode the moment it connects, while `window-detected` sends nothing
# until a window appears: the first line is the proof that the watcher is listening.
SUBSCRIBE_EVENTS = ("window-detected", "mode-changed")
ALIVE_POLL_S = 1.0
_APP_WINDOW_ROW = re.compile(r"^\s*(\d+)\|(\d+)\|([^|]*)\|(.*?)\s*$")


def _app_windows(cli, pid, bundle, runner):
    """{window id: workspace} of the windows AeroSpace shows for `pid` running as `bundle`.

    AeroSpace filters on both, and every row is checked again here: a window of any other app,
    including one that reused the pid, is never returned."""
    code, out, err = _run([cli, "list-windows", "--monitor", "all", "--pid", str(pid),
                           "--app-bundle-id", bundle, "--format",
                           "%{window-id}|%{app-pid}|%{app-bundle-id}|%{workspace}"], runner)
    if code:
        raise FocusError(f"aerospace list-windows --pid {pid}: {(err or out).strip()}")
    rows = {}
    for line in (out or "").splitlines():
        m = _APP_WINDOW_ROW.match(line)
        if not m:
            raise FocusError(f"aerospace list-windows printed {line!r}, not "
                             "id|pid|bundle|workspace")
        if int(m.group(2)) == pid and m.group(3) == bundle:
            rows[int(m.group(1))] = m.group(4)
    return rows


def sweep(pid, bundle, cli, runner=None):
    """Moves every window of `pid` running as `bundle` that is outside LANE_WORKSPACE into it,
    never with focus. Returns (moved, gone, left): windows now parked, windows that closed before
    they could be moved, and (window, why) for each still outside."""
    strays = sorted(w for w, ws in _app_windows(cli, pid, bundle, runner).items()
                    if ws != LANE_WORKSPACE)
    if not strays:
        return [], [], []
    refused = {}
    for window in strays:
        code, out, err = _run([cli, "move-node-to-workspace", "--window-id", str(window),
                               LANE_WORKSPACE], runner)
        if code:
            refused[window] = (err or out).strip()
    rows = _app_windows(cli, pid, bundle, runner)
    gone = [w for w in strays if w not in rows]
    moved = [w for w in strays if rows.get(w) == LANE_WORKSPACE]
    left = [(w, refused.get(w, "the move reported success")) for w in strays
            if w in rows and rows[w] != LANE_WORKSPACE]
    return moved, gone, left


def wakes(event, bundle):
    """Whether an AeroSpace event is a new window of the app running as `bundle`."""
    return event.get("_event") == "window-detected" and event.get("appBundleId") == bundle


def keep_parked(pid, bundle, lines, cli, runner=None, say=print):
    """Sweeps `pid`'s windows once `lines`, AeroSpace's event stream, shows it is listening, and
    again on every new window of `bundle`. Returns how many windows it moved.

    A window that stays outside is said loudly and the watch goes on: stopping would leave every
    later window of the app in the developer's workspace. An event it cannot read raises."""
    listening, total = False, 0
    for line in lines:
        line = line.strip()
        if not line:
            continue
        try:
            event = json.loads(line)
        except ValueError:
            raise FocusError(f"aerospace subscribe printed {line!r}, not a JSON event") from None
        if not isinstance(event, dict):
            raise FocusError(f"aerospace subscribe printed {line!r}, not a JSON event")
        if listening and not wakes(event, bundle):
            continue
        listening = True
        moved, gone, left = sweep(pid, bundle, cli, runner)
        total += len(moved)
        for w in moved:
            say(f"parked window {w} of pid {pid} in AeroSpace workspace {LANE_WORKSPACE}",
                flush=True)
        for w in gone:
            say(f"window {w} of pid {pid} closed before it could be parked", flush=True)
        for w, why in left:
            say(f"NOT PARKED: window {w} of pid {pid} is still outside {LANE_WORKSPACE}: {why}",
                flush=True)
    return total


def watch_parked(pid, bundle, runner=None, which=shutil.which, popen=subprocess.Popen,
                 same=None, poll_s=ALIVE_POLL_S, say=print):
    """Runs `keep_parked` over a live `aerospace subscribe` until app `pid` exits. Returns a line
    saying what it did. AeroSpace not running: nothing tiles, nothing to do. The subscription
    ending while the app still runs raises: every later window would land in his workspace.

    `same()` says whether `pid` is still the app it was at start; by default its `ps` identity,
    so a reused pid ends the watch instead of being served."""
    if not app_pids(AEROSPACE_ID, runner):
        return "no AeroSpace running: nothing to keep parked"
    cli = which("aerospace")
    if not cli:
        raise FocusError("AeroSpace runs but its `aerospace` CLI is not on PATH: later windows of "
                         f"pid {pid} cannot be kept out of the developer's workspace")
    if same is None:
        start = lanetest.identity(pid)
        if start is None:
            return f"pid {pid} is not running: nothing to keep parked"

        def same():
            return lanetest.identity(pid) == start
    proc = popen(subscribe_argv(cli), stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    done = threading.Event()

    def end_with_the_app():
        while not done.wait(poll_s) and same():
            pass
        if proc.poll() is None:
            proc.terminate()
    threading.Thread(target=end_with_the_app, daemon=True).start()
    try:
        total = keep_parked(pid, bundle, proc.stdout, cli, runner, say)
    finally:
        done.set()
        if proc.poll() is None:
            proc.terminate()
        proc.wait()
    if same():
        err = (proc.stderr.read() if proc.stderr else "").strip()
        raise FocusError(f"aerospace subscribe ended (exit {proc.returncode}) while pid {pid} "
                         f"still runs: its later windows are not parked{': ' + err if err else ''}")
    return f"pid {pid} exited; {total} later window(s) parked in workspace {LANE_WORKSPACE}"


def subscribe_argv(cli):
    return [cli, "subscribe", *SUBSCRIBE_EVENTS]


def spawn_parker(job, pid, bundle, root=None):
    """Starts `keep-parked` for app `pid`, detached and recorded under `job`, so `release` stops it
    with the app. Returns the watcher's pid."""
    return lanetest.spawn(job, [sys.executable, "-B", os.path.abspath(__file__), "keep-parked",
                                "--pid", str(pid), "--bundle", bundle], "parker", root)


def wrap_binary(exe, bundle_id, name=None, dest_dir=None):
    """A minimal `.app` around a bare executable, so `open -g` can launch it. Returns its path.

    The executable is hard-linked, so it shares bytes and must sit on the same volume.
    """
    exe = os.path.realpath(exe)
    if not os.path.isfile(exe) or not os.access(exe, os.X_OK):
        raise FocusError(f"no executable at {exe}")
    name = name or os.path.basename(exe)
    app = os.path.join(dest_dir or os.path.dirname(exe), f"{name}.bg.app")
    if os.path.lexists(app):
        if os.path.islink(app) or not os.path.isfile(os.path.join(app, "Contents", ".focus-wrap")):
            raise FocusError(f"{app} exists and is not a wrapper this tool made; refusing")
        shutil.rmtree(app)
    macos = os.path.join(app, "Contents", "MacOS")
    os.makedirs(macos)
    with open(os.path.join(app, "Contents", ".focus-wrap"), "w", encoding="utf-8") as fh:
        fh.write(exe + "\n")
    os.link(exe, os.path.join(macos, name))
    with open(os.path.join(app, "Contents", "Info.plist"), "wb") as fh:
        plistlib.dump({"CFBundleExecutable": name, "CFBundleIdentifier": bundle_id,
                       "CFBundleName": name, "CFBundlePackageType": "APPL",
                       # Without it the window renders at 1x and every screenshot is blurred.
                       "NSHighResolutionCapable": True}, fh)
    return app


def _kv(pairs):
    env = {}
    for pair in pairs or []:
        key, sep, value = pair.partition("=")
        if not sep:
            raise FocusError(f"--env {pair!r} is not K=V")
        env[key] = value
    return env


def lane_env(job, extra=None, root=None):
    """(env, launch args) for job's lane test app: `extra` plus the job's lane HOME
    (`lanetest.home_env`), launched on the folder made for it. A caller's own HOME, ZDOTDIR,
    HISTFILE or XDG dir is refused, never merged: the lane's is the one the guard was built for."""
    clash = sorted(set(extra or {}) & set(HOME_VARS))
    if clash:
        raise FocusError(f"--env {', '.join(clash)}: the lane sets these to its own HOME; refusing")
    home, workspace = lanetest.home_env(job, root)
    return {**(extra or {}), **home}, [workspace]


def main(argv):
    ap = argparse.ArgumentParser(prog="focus.py", description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    c = sub.add_parser("check")
    c.add_argument("--bundle", action="append", default=[])
    c.add_argument("--pid", action="append", type=int, default=[])
    c.add_argument("--sim", action="store_true", help="also watch the simulator viewer")
    c.add_argument("--seconds", type=float, default=WATCH_S)
    o = sub.add_parser("open-binary")
    o.add_argument("exe")
    o.add_argument("--bundle-id", required=True)
    o.add_argument("--job", required=True,
                   help="the lane test job: the app runs with that job's own HOME")
    o.add_argument("--name")
    o.add_argument("--log")
    o.add_argument("--env", action="append")
    o.add_argument("--seconds", type=float, default=WATCH_S)
    k = sub.add_parser("keep-parked", help="move every later window of an app into "
                                           f"workspace {LANE_WORKSPACE} until it exits")
    k.add_argument("--pid", type=int, required=True)
    k.add_argument("--bundle", required=True)
    args = ap.parse_args(argv)
    if args.cmd == "keep-parked":
        if not lanetest.TEST_ID.fullmatch(args.bundle):
            raise FocusError(f"{args.bundle!r} is not a lane test identifier: only a test app's "
                             "windows are ever moved")

        # `release` stops the watcher with SIGTERM; exiting through `finally` ends its subscription.
        def stop(signum, frame):
            raise SystemExit(0)
        signal.signal(signal.SIGTERM, stop)
        print(watch_parked(args.pid, args.bundle), flush=True)
        return 0
    if args.cmd == "check":
        bundles = args.bundle + (list(SIM_VIEWERS) if args.sim else [])
        if not bundles and not args.pid:
            raise FocusError("name at least one --bundle, --pid or --sim to watch")
        v = watch_for(args.seconds, bundles, args.pid)
        print(describe(v))
        return 1 if failed(v) else 0
    env, launch_args = lane_env(args.job, _kv(args.env))
    app = wrap_binary(args.exe, args.bundle_id, args.name)
    w = Watch([args.bundle_id]).start()
    try:
        pid = launch(app, env, args.log, args=launch_args)
        # Before the watch ends, so a caller that sees the failure can still stop the app.
        print(f"pid {pid}", flush=True)
        w.pids.add(pid)
        print(park(pid), flush=True)
        print(f"keep-parked pid {spawn_parker(args.job, pid, args.bundle_id)}", flush=True)
        time.sleep(args.seconds)
    finally:
        v = w.stop()
    print(describe(v), file=sys.stderr)
    return 1 if failed(v) else 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except (FocusError, lanetest.LaneTestError, reap.ReapError) as e:
        print(f"focus: {e}", file=sys.stderr)
        sys.exit(1)
