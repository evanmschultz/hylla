"""Background launch, and the check that a lane's app or simulator never takes the front.

    python3 -B focus.py check [--bundle ID]... [--pid P]... [--seconds N]
    python3 -B focus.py open-binary <executable> --bundle-id ID --job J [--name N] [--log F]
                                    [--env K=V]...
    python3 -B focus.py keep-parked (--job J [--root R] | --pid P)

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

WHY LANE WINDOWS ARE PARKED (`park`): a tiling window manager puts every new window into the focused
workspace and, when a window there closes, activates another window there. Measured from
WindowServer's log: eleven times in one night a lane app quit and the window manager made a SIBLING
lane app frontmost within 60 ms, taking the front from the developer's own app, until that lane was
released. A lane window parked where the manager never picks it is never a candidate, and parking
it activates nothing.

WHAT "PARKED" MEANS IS THE MACHINE'S, NOT THIS TOOL'S: the tooling knows no window manager. It runs
the executable named by PARK_HOOK_VAR, untracked and local to the machine. None declared: it parks
nothing and says so; with no tiling manager, a window stays where `open -g` put it, behind the
active one. A declared value that names no executable file is an error, never "none declared".
An environment variable, not a file in one checkout: one declaration reaches every worktree and
every process the tooling starts, the Tauri suites' watcher included.

THE HOOK'S CONTRACT: `<hook> <pid> <bundle id>` parks every window of that app and activates
nothing. Exit 0: done, and each stdout line is logged as something it did (none when there was
nothing to do, which is how `park` confirms that every window of the app is parked). Exit
HOOK_NO_WINDOW: the app has no window yet. Any other exit, or a run past HOOK_TIMEOUT_S: a
failure, said loudly. It is called several times a second, so it must be quick
and idempotent.

THE ONE WINDOW MANAGER THE TOOLING READS IS AEROSPACE, AND IT ONLY READS IT (`focused_workspace`):
AeroSpace moved the developer's screen to the parking workspace while his own app stayed in front,
so every watch also fails when AeroSpace's focused workspace moves TO the parking workspace, read
from the `[[on-window-detected]]` rule in AeroSpace's own config that parks test windows
(`parking_workspace`). Any other change is his own switching: noted, never failed. The parking
watcher logs each change, the move to the parking workspace loudly. Nothing here moves a
workspace. No AeroSpace running: the watch says the workspace was not watched.

WHY A WATCHER KEEPS THEM PARKED (`keep-parked`): `park` acts on the windows that exist at launch. A
window the app opens later, such as Settings or a dialog, is placed like any other, and a
window-manager rule keyed on the app's name did not always catch it. The watcher calls the hook
every PARK_POLL_S for every running lane test app (TEST_APP_ID: lane apps and the Tauri suites'
background launches alike), and logs what the hook did. Polling, not window events: a missed or
early event cannot leave a window behind. A lane runs one, started by its launch and stopped by
`release`; it also exits when no app recorded for the lane runs. A Tauri suite's launch runs one for
its own app pid.

WHY NO ENV VALUE THAT LOOKS SECRET: `open --env` puts the value in argv, which every process can
read. A secret goes through `launch(inherit=...)` instead: the environment of `open`, which the
opened app inherits, and never argv.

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
    whole environment of the command, and a runner is handed it too. A program that is not
    installed is exit 127, as a shell reports it."""
    if runner is not None:
        return runner(argv) if env is None else runner(argv, env)
    try:
        p = subprocess.run(argv, capture_output=True, text=True, env=env)
    except FileNotFoundError as e:
        return 127, "", str(e)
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


# AeroSpace, the tiling window manager on hosts that run one. Its own bundle id, as LaunchServices
# lists the running app.
AEROSPACE_ID = "bobko.aerospace"


def focused_workspace(runner=None):
    """(name, None) of the workspace AeroSpace has focused, or (None, why) when no AeroSpace runs
    here, so there is no workspace to watch. Raises when AeroSpace runs and its focused workspace
    cannot be read: a check that cannot see is not a check that passed.

    Whether AeroSpace runs is LaunchServices' answer, never the CLI's error text."""
    code, out, err = _run(["aerospace", "list-workspaces", "--focused"], runner)
    lines = [line.strip() for line in (out or "").splitlines() if line.strip()]
    if code == 0 and len(lines) == 1:
        return lines[0], None
    said = (err or out or "").strip() or f"exit {code}, no output"
    found, listed, why = _run(["lsappinfo", "find", f"bundleid={AEROSPACE_ID}"], runner)
    if found:
        raise FocusError(f"aerospace list-workspaces --focused: {said}; and whether AeroSpace "
                         f"runs is unknown (lsappinfo find: {(why or listed).strip()})")
    if not _ASN.search(listed or ""):
        return None, f"AeroSpace ({AEROSPACE_ID}) is not running"
    if code == 0:
        said = f"{len(lines)} lines where one workspace name was expected: {lines}"
    raise FocusError(f"AeroSpace runs, but its focused workspace could not be read: {said}")


# The names AeroSpace sees a test app's windows under: a lane app (`Hylla Test <job>`) and a Tauri
# suite's background launch (`hylla-app`, `tests/background/mod.rs`).
TEST_APP_NAMES = ("Hylla Test lane", "hylla-app")
# `focus.py parking-workspace`'s exit when no AeroSpace runs, so there is nothing parked.
NO_AEROSPACE_EXIT = 3
_MOVE_TO = re.compile(r"^\s*move-node-to-workspace\s+(?:--\S+\s+)*(\S+)\s*$")


def _read_text(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def parking_workspace(runner=None, read=_read_text):
    """(name, None) of the workspace AeroSpace parks test app windows on, or (None, why) when no
    AeroSpace runs here. Raises when AeroSpace runs and its config names no single such workspace.

    Read from the config AeroSpace loaded (`aerospace config --config-path`): every
    `[[on-window-detected]]` rule whose `app-name-regex-substring` matches a TEST_APP_NAMES name,
    and the workspace its `move-node-to-workspace` sends the window to. That rule is what put a
    test window there and the screen after it; the window hook parks on the same workspace."""
    import tomllib
    code, out, err = _run(["aerospace", "config", "--config-path"], runner)
    path = (out or "").strip()
    if code or not path:
        _, absent = focused_workspace(runner)
        if absent:
            return None, absent
        raise FocusError("AeroSpace runs, but `aerospace config --config-path` failed: "
                         f"{(err or out or '').strip() or f'exit {code}'}")
    try:
        rules = tomllib.loads(read(path)).get("on-window-detected", [])
    except (OSError, ValueError) as e:
        raise FocusError(f"AeroSpace's config {path} could not be read: {e}") from e
    found = set()
    for rule in rules if isinstance(rules, list) else []:
        pattern = (rule.get("if") or {}).get("app-name-regex-substring")
        if not isinstance(pattern, str):
            continue
        try:
            matches = any(re.search(pattern, name, re.I) for name in TEST_APP_NAMES)
        except re.error as e:
            raise FocusError(f"AeroSpace's config {path}: rule {pattern!r}: {e}") from e
        if not matches:
            continue
        run = rule.get("run", [])
        for command in [run] if isinstance(run, str) else run:
            moved = _MOVE_TO.match(command) if isinstance(command, str) else None
            if moved:
                found.add(moved.group(1))
    if len(found) != 1:
        raise FocusError(f"AeroSpace's config {path} names {sorted(found) or 'no'} workspace(s) "
                         f"for test windows ({', '.join(TEST_APP_NAMES)}); one was expected")
    return found.pop(), None


class Watch:
    """Polls the frontmost app on a thread and records every change, and, where AeroSpace runs,
    every change of its focused workspace.

    WHY THE WORKSPACE TOO: AeroSpace moved the developer's screen to the workspace test windows are
    parked on while the front app stayed his own, so a watch of the front app alone saw nothing.
    A move TO that parking workspace (`parking_workspace`) fails the watch, whoever caused it: his
    screen landed where only test windows live. Any other change is his own switching between his
    workspaces, so it is noted, never failed."""

    def __init__(self, bundles=(), pids=(), runner=None, interval=POLL_S, clock=time.monotonic,
                 alive=None, workspace=None, parking=None):
        self.bundles, self.pids = set(bundles), set(pids)
        self.runner, self.interval, self.clock = runner, interval, clock
        self.alive = alive or _alive
        self.workspace = workspace or (lambda: focused_workspace(self.runner))
        self.parking_reader = parking or (lambda: parking_workspace(self.runner))
        # The parking workspace, read once AeroSpace is first seen running.
        self.parking = None
        self.seen = []  # [(seconds since start, (bundle, pid))]
        self.spaces = []  # [(seconds since start, focused workspace)]
        # Why the workspace is not watched, once the first read found no AeroSpace.
        self.unwatched = None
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
        self._poll_workspace(t)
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

    def _poll_workspace(self, t):
        """Records the focused workspace when it changes. No AeroSpace at the first read: nothing
        is watched, said once in the verdict. Gone or unreadable later: an error."""
        if self.unwatched is not None:
            return
        try:
            name, absent = self.workspace()
        except FocusError as e:
            self.errors.append((t, f"AeroSpace: {e}"))
            return
        if absent:
            if self.spaces:
                self.errors.append((t, f"AeroSpace stopped answering mid-watch: {absent}"))
            else:
                self.unwatched = absent
            return
        if self.parking is None:
            try:
                self.parking, why = self.parking_reader()
            except FocusError as e:
                self.parking = ""
                self.errors.append((t, f"the parking workspace: {e}"))
            else:
                if why:
                    self.parking = ""
                    self.errors.append((t, f"the parking workspace: {why}"))
        if not self.spaces or self.spaces[-1][1] != name:
            self.spaces.append((t, name))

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
        """{"took", "front_at_start", "moved", "notes", "errors", "seen", "spaces"}. Failed when
        any of took, front_at_start, moved or errors is non-empty."""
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
        moved = []
        for (_, prev), (t, name) in zip(self.spaces, self.spaces[1:]):
            if self.parking and name == self.parking:
                moved.append((t, prev, name))
            else:
                notes.append(f"AeroSpace's focused workspace went {prev} -> {name} at +{t}s, not "
                             f"to the parking workspace {self.parking or '(unread)'}: the "
                             "developer's own switch; not counted")
        if self.unwatched is not None:
            notes.append(f"AeroSpace's focused workspace NOT WATCHED: {self.unwatched}")
        return {"took": took, "front_at_start": at_start, "moved": moved, "notes": notes,
                "errors": list(self.errors), "seen": list(self.seen),
                "spaces": list(self.spaces), "parking": self.parking}


def _alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def failed(verdict):
    return bool(verdict["took"] or verdict.get("front_at_start") or verdict.get("moved")
                or verdict["errors"])


def _label(app):
    bundle, pid = app
    return f"{bundle or '(no bundle id)'} pid {pid}"


def describe(verdict):
    lines = [f"IN FRONT WHEN THE WATCH BEGAN: {_label(app)} — whatever a step sends now lands in "
             "front of the developer; stop, release it, and drive nothing until his own app is "
             "in front" for app in verdict.get("front_at_start", [])]
    lines += [f"TOOK FOCUS at +{t}s: {_label(app)}" for t, app in verdict["took"]]
    lines += [f"SCREEN MOVED TO THE PARKING WORKSPACE at +{t}s: AeroSpace's focused workspace went "
              f"{prev} -> {name} while this watched; the developer's screen landed where test "
              "windows are parked: stop, release the lane, and report it"
              for t, prev, name in verdict.get("moved", [])]
    lines += [f"UNREADABLE at +{t}s: {e}" for t, e in verdict["errors"]]
    lines += [f"note: {n}" for n in verdict["notes"]]
    if not failed(verdict):
        spaces = verdict.get("spaces")
        where = ""
        if spaces:
            where = (f"; AeroSpace's focused workspace never moved to the parking workspace "
                     f"{verdict.get('parking')}: " + " -> ".join(s for _, s in spaces))
        lines.insert(0, "ok front never moved to a watched app: " + " -> ".join(
            _label(app) for _, app in verdict["seen"]) + where)
    return "\n".join(lines)


def watch_for(seconds, bundles=(), pids=(), runner=None, sleep=time.sleep, workspace=None,
              parking=None):
    w = Watch(bundles, pids, runner, workspace=workspace, parking=parking).start()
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
                             "process; refusing a variable that looks like a secret (`lanes.py "
                             f"app --env-from {key}` passes it outside argv)")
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


def check_inherited(env, inherit, args=(), real=None):
    """`check_app_env` over `env` plus `inherit`, whose values are never shown: a refusal that
    only an inherited value causes names the variable alone."""
    check_app_env(open_env(env), args, real)
    for name in inherit or {}:
        if name in (env or {}) or name in HOME_VARS or not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*",
                                                                         name):
            raise FocusError(f"inherited variable {name} is not a variable name, or the app is "
                             "already given it; refusing to launch")
        try:
            check_app_env(open_env({**(env or {}), name: inherit[name]}), args, real)
        except FocusError:
            raise FocusError(f"inherited variable {name} holds a value the home guard refuses "
                             "(not shown); refusing to launch") from None


def launch(app, env=None, log=None, runner=None, sleep=time.sleep, wait_s=LAUNCH_WAIT_S,
           clock=time.monotonic, args=(), real=None, inherit=None):
    """`open -g` the bundle and return the pid of the one new app. Refuses, before anything runs,
    a test app without a home of its own (`check_app_env`), and an app whose bundle id already
    runs: which pid is ours would be a guess. `args` are the app's launch arguments.

    `inherit` reaches the app through the environment of `open` alone, never its argv: open(1)
    says an opened app inherits that environment, and an app `open -g -n` launched was measured
    seeing a variable given only there. It is how a value that must not be in argv, such as an
    API key, reaches a test app."""
    check_inherited(env, inherit, list(args) + ([log] if log else []), real)
    ident = bundle_id(app)
    running = app_pids(ident, runner)
    if running:
        raise FocusError(f"{ident} already runs as pid {running}; release it first")
    code, out, err = _run(open_argv(app, env, log, args=args), runner,
                          open_env({**(env or {}), **(inherit or {})}))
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


# The variable naming this machine's window hook (module docstring).
PARK_HOOK_VAR = "PARK_TEST_WINDOW_HOOK"
# sysexits' EX_TEMPFAIL: the hook found no window of the app yet; ask again.
HOOK_NO_WINDOW = 75
# A hook that hangs would stop the watch; a call past this is a failure.
HOOK_TIMEOUT_S = 10.0
# A lane window appears once the page has painted; measured within seconds of launch.
PARK_WAIT_S = 30.0


def park_hook(environ=None):
    """The declared window hook's path, or None when none is declared. A declaration that names
    no executable file by absolute path is an error: a hook that is declared and cannot run must
    never read as "nothing declared"."""
    environ = os.environ if environ is None else environ
    hook = environ.get(PARK_HOOK_VAR, "")
    if not hook:
        return None
    if not os.path.isabs(hook) or not os.path.isfile(hook) or not os.access(hook, os.X_OK):
        raise FocusError(f"{PARK_HOOK_VAR}={hook!r} is not an executable file named by absolute "
                         "path; declare the hook's full path, or unset it to park nothing")
    return hook


def no_hook(what):
    """The one line said when no hook is declared."""
    return (f"no {PARK_HOOK_VAR} declared: nothing to {what}; test windows stay where `open -g` "
            "puts them, behind the active window")


def call_hook(hook, pid, bundle, timeout=HOOK_TIMEOUT_S):
    """(exit code, stdout lines, why) of one hook call; `why` is set only on a failure."""
    try:
        p = subprocess.run([hook, str(pid), bundle], capture_output=True, text=True,
                           timeout=timeout, stdin=subprocess.DEVNULL)
    except subprocess.TimeoutExpired:
        return None, [], f"{hook} ran past {timeout:g}s"
    except OSError as e:
        return None, [], f"{hook} could not run: {e}"
    lines = [line for line in p.stdout.splitlines() if line.strip()]
    if p.returncode in (0, HOOK_NO_WINDOW):
        return p.returncode, lines, None
    said = (p.stderr or p.stdout).strip() or "no output"
    return p.returncode, lines, f"{hook} exited {p.returncode}: {said}"


def park(pid, bundle, sleep=time.sleep, clock=time.monotonic, wait_s=PARK_WAIT_S, environ=None,
         alive=None):
    """Parks every window of app `pid` through the declared hook (module docstring), waiting up to
    `wait_s` for its first window, and returns a line saying what it did only once the park is
    CONFIRMED: a hook call that exits 0 and moves nothing, after the last call that moved one.

    WHY A CONFIRMING CALL: a call that moved a window says only that it asked the window manager.
    The window manager may place it again a moment later, as it does when the app activates; a
    call that finds nothing to move is the hook's own word that every window is where it parks
    them.

    WHY THE APP'S LIFE IS WATCHED (`alive`, by default the `ps` identity of `pid` now): an app that
    exits before it shows a window has nothing to park, and asking the hook about it until the
    deadline blamed a window that never existed. That is its own loud failure, said at once.

    No hook declared: nothing to do, and the line says so. A hook that fails, an app that exits,
    no window of `pid` within `wait_s`, or a park not confirmed within `wait_s`: FocusError,
    because a lane window left where the developer works is exactly what hands the front over.
    """
    hook = park_hook(environ)
    if hook is None:
        return no_hook("park")
    if alive is None:
        alive = same_process(pid) or (lambda: False)
    start = clock()
    deadline = start + wait_s
    moved, found = [], False
    while True:
        if not alive():
            when = "before its park was confirmed" if found else "before it showed a window"
            raise FocusError(f"pid {pid} ({bundle}) exited after {clock() - start:g}s, {when}: "
                             "nothing is left to park; see the app's log for why it ended")
        code, lines, why = call_hook(hook, pid, bundle)
        if why:
            raise FocusError(f"parking pid {pid} ({bundle}): {why}")
        if code == 0:
            found = True
            if not lines:
                return f"window of pid {pid} ({bundle}) confirmed parked" + "".join(
                    f"\n  {line}" for line in moved)
            moved += lines
        if clock() >= deadline:
            if found:
                raise FocusError(f"{hook} kept moving windows of pid {pid} for {wait_s:g}s and "
                                 "never found them all parked: the park is not confirmed"
                                 + "".join(f"\n  {line}" for line in moved))
            raise FocusError(f"{hook} found no window of pid {pid} within {wait_s:g}s while it "
                             "ran: it was not parked")
        sleep(0.25)


# Every lane test app: a lane's own (`app.hylla.test.<job>`) and the Tauri suites' background
# launches (`app.hylla.test.bg-<port>`). The developer's Hylla and Hylla Dev never match.
TEST_APP_ID = re.compile(r"^app\.hylla\.test\.[a-z0-9-]+$")
# How often the watcher calls the hook. At 0.25 s a stray window sits where the developer works for
# about a third of a second; each poll is one `lsappinfo list` (measured at 70 ms) and one hook call
# per running test app.
PARK_POLL_S = 0.25
# How often the watcher asks whether what it serves still runs: three `ps` calls per process.
ALIVE_POLL_S = 1.0
# `lsappinfo list` numbers each app's record: ` 12) "Name" ASN:...`.
_APP_RECORD = re.compile(r"^\s*\d+\) ", re.M)


def running_test_apps(runner=None):
    """{pid: bundle id} of every running lane test app, as LaunchServices lists them. An app of
    any other bundle id is never returned; a test app whose pid cannot be read raises."""
    code, out, err = _run(["lsappinfo", "list"], runner)
    if code:
        raise FocusError(f"lsappinfo list: {(err or out).strip()}")
    apps = {}
    for record in _APP_RECORD.split(out or "")[1:]:
        bundle = _BUNDLE.search(record)
        if not bundle or not TEST_APP_ID.fullmatch(bundle.group(1)):
            continue
        pid = _PID.search(record)
        if not pid:
            raise FocusError(f"lsappinfo list shows {bundle.group(1)} with no pid")
        apps[int(pid.group(1))] = bundle.group(1)
    return apps


def sweep(hook, runner=None, timeout=HOOK_TIMEOUT_S):
    """Calls the hook once for every running lane test app.

    Returns (did, failed): (pid, bundle, line) for each line a call printed, and (pid, bundle, why)
    for each call that failed."""
    did, failed = [], []
    for pid, bundle in sorted(running_test_apps(runner).items()):
        _, lines, why = call_hook(hook, pid, bundle, timeout)
        did += [(pid, bundle, line) for line in lines]
        if why:
            failed.append((pid, bundle, why))
    return did, failed


def keep_parked(alive, hook, runner=None, say=print, sleep=time.sleep, clock=time.monotonic,
                poll_s=PARK_POLL_S, alive_s=ALIVE_POLL_S, timeout=HOOK_TIMEOUT_S, workspace=None,
                parking=None):
    """Sweeps every `poll_s` while `alive()`, asked every `alive_s`, says so. Returns how many
    lines of action the hook printed. Says each with a timestamp.

    A failed call, and an app list that cannot be read, are said loudly and the watch goes on:
    stopping would leave every later test window where the developer works. Each failure is said
    once until it changes, so a long outage does not flood the log.

    Where AeroSpace runs, every change of its focused workspace is said too, in the same log as the
    hook's moves (`Watch` says why): a move to the parking workspace loudly, as `SCREEN MOVED TO
    THE PARKING WORKSPACE`, any other as the developer's own switch. The log then shows what moved
    his screen and when. Saying it never moves the screen back."""
    workspace = workspace or (lambda: focused_workspace(runner))
    park = {"name": None, "read": parking or (lambda: parking_workspace(runner))}
    total, last, check_at, space, unread = 0, set(), clock(), None, None
    while True:
        if clock() >= check_at:
            if not alive():
                return total
            check_at = clock() + alive_s
        try:
            did, failed = sweep(hook, runner, timeout)
            now = {f"pid {pid} ({bundle}): {why}" for pid, bundle, why in failed}
        except FocusError as e:
            did, now = [], {str(e)}
        if space != "":
            space, unread = _note_workspace(workspace, space, unread, say, park)
        for failure in sorted(now - last):
            say(f"{_stamp()} NOT PARKED: {failure}; retrying every {poll_s:g}s", flush=True)
        if last and not now:
            say(f"{_stamp()} recovered: every test app parks again", flush=True)
        last = now
        total += len(did)
        for pid, bundle, line in did:
            say(f"{_stamp()} pid {pid} ({bundle}): {line}", flush=True)
        sleep(poll_s)


def _note_workspace(workspace, space, unread, say, park):
    """One read of AeroSpace's focused workspace for `keep_parked`. `space` is the last name read,
    None before the first, "" once the first read found no AeroSpace (never read again); `unread`
    the last failure said, so a long outage is said once; `park` holds the parking workspace's
    reader and, once read, its name ("" when it could not be read, said once). Returns the new
    (space, unread)."""
    try:
        name, absent = workspace()
    except FocusError as e:
        name, absent, why = None, None, str(e)
    else:
        why = f"AeroSpace stopped answering: {absent}" if absent and space is not None else None
    if absent and space is None:
        say(f"{_stamp()} AeroSpace's focused workspace not watched: {absent}", flush=True)
        return "", None
    if why:
        if why != unread:
            say(f"{_stamp()} WORKSPACE UNREADABLE: {why}", flush=True)
        return space, why
    if park["name"] is None:
        try:
            park["name"], missing = park["read"]()
        except FocusError as e:
            park["name"], missing = "", str(e)
        if missing:
            park["name"] = ""
            say(f"{_stamp()} PARKING WORKSPACE UNREADABLE: {missing}; a move to it cannot be told "
                "from any other", flush=True)
    if space is not None and name != space:
        if park["name"] and name == park["name"]:
            say(f"{_stamp()} SCREEN MOVED TO THE PARKING WORKSPACE: AeroSpace's focused workspace "
                f"went {space} -> {name}", flush=True)
        else:
            say(f"{_stamp()} workspace changed {space} -> {name}, not to the parking workspace "
                f"{park['name'] or '(unread)'}", flush=True)
    return name, None


def _stamp():
    return time.strftime("%H:%M:%S")


def same_process(pid):
    """A check that `pid` is still the process it is now, by its `ps` identity, so a reused pid
    reads as gone; None when `pid` is not running."""
    start = lanetest.identity(pid)
    if start is None:
        return None
    return lambda: lanetest.identity(pid) == start


def lane_apps_alive(job, root=None):
    """A check that any app recorded for `job` (`lanetest.record`, role "app") still runs as the
    process recorded. Read afresh each time, so an app the lane launches later is served too, and
    a released lane, whose records are gone, reads as nothing running."""
    def alive():
        try:
            recs = lanetest.records(lanetest.testdir(job, reap._root(root)))
        except (lanetest.LaneTestError, reap.ReapError):
            return False
        return any(r.get("role") == "app" and isinstance(r.get("pid"), int)
                   and lanetest.identity(r["pid"]) == (r.get("start"), r.get("comm"))
                   for r in recs)
    return alive


def watch_parked(alive, served, runner=None, say=print, environ=None, **kw):
    """Runs `keep_parked` while `alive()`; `served` names what it serves, for the log. Returns a
    line saying what it did. No hook declared: nothing to do, said once, and nothing is polled."""
    hook = park_hook(environ)
    if hook is None:
        return f"{_stamp()} {no_hook('keep parked')}"
    poll_s = kw.get("poll_s", PARK_POLL_S)
    say(f"{_stamp()} calling {hook} for every app.hylla.test.* app every {poll_s:g}s while "
        f"{served} runs", flush=True)
    total = keep_parked(alive, hook, runner, say, **kw)
    return f"{_stamp()} {served} ended; the hook reported {total} action(s)"


def parker_argv(job, root):
    return [sys.executable, "-B", os.path.abspath(__file__), "keep-parked", "--job", job,
            "--root", root]


def spawn_parker(job, root=None, spawn=None, stop=None, environ=None):
    """Starts the lane's one watcher (`keep-parked --job`), detached and recorded under `job`, so
    `release` stops it. A watcher the lane already runs is stopped first: two would race each
    other, and one that is about to exit could be mistaken for a live one. Returns its pid.

    No hook declared: starts nothing and returns None. Such a watcher would exit at once, and one
    that exits before it is recorded fails the launch it was started for; `park` says the one
    line that nothing is parked."""
    hook = park_hook(environ)
    root = reap._root(root)
    report = (stop or lanetest.stop_role)(job, "parker", root)
    if report["failed"]:
        raise FocusError(f"the lane's previous watcher could not be stopped: {report['failed']}")
    if hook is None:
        return None
    return (spawn or lanetest.spawn)(job, parker_argv(job, root), "parker", root)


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
    k = sub.add_parser("keep-parked", help=f"park every app.hylla.test.* app through "
                                           f"${PARK_HOOK_VAR} while a lane's apps, or one app, run")
    serves = k.add_mutually_exclusive_group(required=True)
    serves.add_argument("--job", help="serve while any app recorded for this lane runs")
    serves.add_argument("--pid", type=int, help="serve while this one app runs")
    k.add_argument("--root", help="the scratch root the lane's records live under")
    sub.add_parser("parking-workspace", help="print the workspace AeroSpace parks test windows "
                                             f"on; exit {NO_AEROSPACE_EXIT} when none runs")
    args = ap.parse_args(argv)
    if args.cmd == "parking-workspace":
        name, absent = parking_workspace()
        print(name or absent)
        return NO_AEROSPACE_EXIT if absent else 0
    if args.cmd == "keep-parked":
        if args.job:
            lanetest.check_job(args.job)
            alive, served = lane_apps_alive(args.job, args.root), f"an app of lane {args.job}"
        else:
            alive, served = same_process(args.pid), f"pid {args.pid}"
            if alive is None:
                print(f"pid {args.pid} is not running: nothing to keep parked", flush=True)
                return 0

        # `release` stops the watcher with SIGTERM; it holds nothing that needs closing.
        def stop(signum, frame):
            raise SystemExit(0)
        signal.signal(signal.SIGTERM, stop)
        print(watch_parked(alive, served), flush=True)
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
        # Recorded so the lane's watcher serves it and `release` stops it.
        lanetest.record(args.job, pid, "app")
        w.pids.add(pid)
        # Before the park, so a window that appears after a park gave up is still moved.
        parker = spawn_parker(args.job)
        if parker is not None:
            print(f"keep-parked pid {parker}", flush=True)
        print(park(pid, args.bundle_id), flush=True)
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
