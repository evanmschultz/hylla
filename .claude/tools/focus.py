"""Background launch, and the check that a lane's app or simulator never takes the front.

    python3 -B focus.py check [--bundle ID]... [--pid P]... [--seconds N]
    python3 -B focus.py open-binary <executable> --bundle-id ID --job J [--name N] [--log F]
                                    [--env K=V]... [--owner-pid P]
    python3 -B focus.py keep-parked (--job J [--root R] | --pid P [--owner O])
    python3 -B focus.py quit-with-owner --app P --owner O [--job J --root R]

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

THE HOOK'S QUERY FORM: `<hook> workspace` prints two lines, `focused <name>` (the workspace the
developer's screen shows) and `parking <name>` (where the hook parks test windows), and exits 0.
Exit HOOK_NO_MANAGER: no window manager runs here. Any other answer, or a run past HOOK_TIMEOUT_S,
is a failure (`read_query` says why a hook that predates the query is one). It is read as often as
the front app, so it must be quick and must move nothing.

WHY THE SCREEN IS WATCHED (`workspaces`): a window manager moved the developer's screen to the
parking workspace while his own app stayed in front, so a watch of the front app saw nothing. Every
watch also fails when the focused workspace moves TO the parking workspace. Any other change is his
own switching: noted, never failed. The parking watcher logs each change, the move to the parking
workspace loudly. Nothing here moves a workspace. No hook declared, or no window manager running:
the watch says the workspace was NOT WATCHED, never that it passed.

WHY A WATCHER KEEPS THEM PARKED (`keep-parked`): `park` acts on the windows that exist at launch. A
window the app opens later, such as Settings or a dialog, is placed like any other, and a
window-manager rule keyed on the app's name did not always catch it. The watcher calls the hook
every PARK_POLL_S for every running lane test app (TEST_APP_ID: lane apps and the Tauri suites'
background launches alike), and logs what the hook did. Polling, not window events: a missed or
early event cannot leave a window behind. A lane runs one, started by its launch and stopped by
`release`; it also exits when no app recorded for the lane runs. A Tauri suite's launch runs one for
its own app pid.

OWNER: A TEST APP QUITS WHEN WHAT STARTED IT ENDS (`quit_with_owner`). A test app nobody needs
keeps its Dock tile and its windows, and a lane app left for `release` outlived the agent that
launched it. Every app this tooling launches names an owner process; a watch started with the app
acts the moment that process is gone. A lane app's watch releases its whole job (`job_stop`: app,
front end, watcher, the daemon the app re-executes as, its slot), since the app is not all a job
leaves running, and so it keeps watching the owner when the app ends first (quit from the Dock, a
crash). A Tauri suite's watch ends with its one app, or quits it with its owner, TERM then
KILL after lanetest's grace. Tied to a process, never a timer. A launch reports success only once its
watch has written its armed line (`wait_armed`); a watch that dies or never arms fails the launch
and the app is quit. A lane app's owner is the caller's `--owner-pid`, else the nearest `claude`
process above it; a Tauri suite's (`keep-parked --pid`) is the test process that started the watch,
which leaves the test's process group so the runner's TERM or KILL to that group on a timeout ends
the test and not the watch. launchd (pid 1) is never an owner: it never ends.

Subagents of one session share its `claude` process, so an agent that ends without `release` would
leave its app up until the whole session ends; `.claude/hooks/lane_owner.py` releases the jobs an
agent launched when that agent stops.

MEMORY: A TEST APP OVER ITS DECLARED LIMIT IS STOPPED (`MemoryGuard`). Each poll of the owner watch,
and of the parking loop of `keep-parked --pid`, reads the app's footprint and then
`app_memory_limit_bytes` from the guards file. Over it, a record goes to disk first, since the app
may take the machine down with it; then that one pid is stopped, never its job, whose front end,
daemon and slot stay for the agent. The owner's end still releases the job. A guards file gone bad
stops nothing and is said; a launch refuses on it, a running watch never does.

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
import ctypes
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


class WaitExpired(FocusError):
    """A wait this module owns ran out with nothing wrong seen: an app that did not start, or a
    window that did not come, in time. Its suites read it as a load timeout (DL-600); every other
    FocusError is a real failure."""


def _run(argv, runner=None, env=None, timeout=None):
    """(code, stdout, stderr). `runner` replaces subprocess in tests; `env`, when given, is the
    whole environment of the command, and a runner is handed it too. A program that is not
    installed is exit 127, as a shell reports it. `timeout` raises subprocess.TimeoutExpired."""
    if runner is not None:
        return runner(argv) if env is None else runner(argv, env)
    try:
        p = subprocess.run(argv, capture_output=True, text=True, env=env, timeout=timeout)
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


# The hook's query form (module docstring): `<hook> workspace`.
HOOK_QUERY = "workspace"
# sysexits' EX_UNAVAILABLE: the hook's word that no window manager runs here.
HOOK_NO_MANAGER = 69
# The two lines the query prints, each `<key> <workspace name>`.
QUERY_KEYS = ("focused", "parking")


def read_query(hook, code, out, err):
    """(focused, parking, None) from one answer to `<hook> workspace`, or (None, None, why) when
    the hook says no window manager runs here. Raises on any other answer.

    WHY A HOOK THAT PREDATES THE QUERY RAISES: asked for `workspace`, it reads the word as a pid
    and answers exit 0 with nothing or HOOK_NO_WINDOW. Read as "no window manager", every watch
    would quietly stop watching the screen."""
    said = (err or out or "").strip() or "no output"
    if code == HOOK_NO_MANAGER:
        return None, None, f"{hook} says no window manager runs here: {said}"
    lines = [line.split(None, 1) for line in (out or "").splitlines() if line.strip()]
    got = {line[0]: line[1].strip() for line in lines if len(line) == 2}
    if code == 0 and len(lines) == len(QUERY_KEYS) and set(got) == set(QUERY_KEYS):
        return got["focused"], got["parking"], None
    raise FocusError(f"`{hook} {HOOK_QUERY}` exited {code} without one `focused <name>` and one "
                     f"`parking <name>` line ({said}); a hook that predates the query answers "
                     "like this: give it the query form")


def query_hook(hook, timeout=None):
    """`read_query` over one run of `<hook> workspace`, bounded by `timeout` (HOOK_TIMEOUT_S when
    None)."""
    timeout = HOOK_TIMEOUT_S if timeout is None else timeout
    try:
        p = subprocess.run([hook, HOOK_QUERY], capture_output=True, text=True, timeout=timeout,
                           stdin=subprocess.DEVNULL)
    except subprocess.TimeoutExpired:
        raise FocusError(f"`{hook} {HOOK_QUERY}` ran past {timeout:g}s") from None
    except OSError as e:
        raise FocusError(f"`{hook} {HOOK_QUERY}` could not run: {e}") from None
    return read_query(hook, p.returncode, p.stdout, p.stderr)


def workspaces(environ=None):
    """(focused, parking, None) through the declared hook, or (None, None, why) when there is no
    workspace to watch: no hook declared, or the hook says no window manager runs here. Raises
    when the screen cannot be read: a check that cannot see is not a check that passed."""
    hook = park_hook(environ)
    if hook is None:
        return None, None, f"no {PARK_HOOK_VAR} declared, so no window manager is asked"
    return query_hook(hook)


class Watch:
    """Polls the frontmost app on a thread and records every change, and, through the declared
    hook's query form, every change of the focused workspace.

    WHY THE WORKSPACE TOO (module docstring): a move TO the parking workspace fails the watch,
    whoever caused it: the developer's screen landed where only test windows live. Any other change
    is his own switching between his workspaces, so it is noted, never failed. `environ` is where
    the hook is declared; None is this process's environment."""

    def __init__(self, bundles=(), pids=(), runner=None, interval=POLL_S, clock=time.monotonic,
                 alive=None, environ=None):
        self.bundles, self.pids = set(bundles), set(pids)
        self.runner, self.interval, self.clock = runner, interval, clock
        self.alive = alive or _alive
        self.environ = environ
        # The parking workspace, from the first answer that names one.
        self.parking = None
        self.seen = []  # [(seconds since start, (bundle, pid))]
        self.spaces = []  # [(seconds since start, focused workspace)]
        # Why the workspace is not watched, once the first read found nothing to watch.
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
        """Records the focused workspace when it changes. Nothing to watch at the first read: said
        once in the verdict. Gone or unreadable later, or a parking workspace that changes
        mid-watch: an error."""
        if self.unwatched is not None:
            return
        try:
            name, parking, absent = workspaces(self.environ)
        except FocusError as e:
            self.errors.append((t, f"the workspace: {e}"))
            return
        if absent:
            if self.spaces:
                self.errors.append((t, f"the window manager stopped answering mid-watch: {absent}"))
            else:
                self.unwatched = absent
            return
        if self.parking is None:
            self.parking = parking
        elif parking != self.parking:
            self.errors.append((t, f"the parking workspace changed mid-watch: {self.parking} -> "
                                   f"{parking}; a move to it cannot be judged"))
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
                notes.append(f"the focused workspace went {prev} -> {name} at +{t}s, not "
                             f"to the parking workspace {self.parking}: the "
                             "developer's own switch; not counted")
        if self.unwatched is not None:
            notes.append(f"the focused workspace NOT WATCHED: {self.unwatched}")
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
    lines += [f"SCREEN MOVED TO THE PARKING WORKSPACE at +{t}s: the focused workspace went "
              f"{prev} -> {name} while this watched; the developer's screen landed where test "
              "windows are parked: stop, release the lane, and report it"
              for t, prev, name in verdict.get("moved", [])]
    lines += [f"UNREADABLE at +{t}s: {e}" for t, e in verdict["errors"]]
    lines += [f"note: {n}" for n in verdict["notes"]]
    if not failed(verdict):
        spaces = verdict.get("spaces")
        where = ""
        if spaces:
            where = (f"; the focused workspace never moved to the parking workspace "
                     f"{verdict.get('parking')}: " + " -> ".join(s for _, s in spaces))
        lines.insert(0, "ok front never moved to a watched app: " + " -> ".join(
            _label(app) for _, app in verdict["seen"]) + where)
    return "\n".join(lines)


def watch_for(seconds, bundles=(), pids=(), runner=None, sleep=time.sleep, environ=None):
    w = Watch(bundles, pids, runner, environ=environ).start()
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
            # A crash at start shows here too: no pid exists before LaunchServices registers one,
            # and matching by path is refused (the daemon shares it). A crash that repeats fails
            # its re-runs; one that comes and goes is named in the flake ledger.
            raise WaitExpired(f"{app} did not start within {wait_s:g}s" +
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
            raise WaitExpired(f"{app} did not start within {wait_s:g}s")
        sleep(0.25)


# The variable naming this machine's window hook (module docstring).
PARK_HOOK_VAR = "PARK_TEST_WINDOW_HOOK"
# sysexits' EX_TEMPFAIL: the hook found no window of the app yet; ask again.
HOOK_NO_WINDOW = 75
# A hook that hangs would stop the watch; a call past this is a failure.
HOOK_TIMEOUT_S = 10.0
# A lane window appears once the page has painted: within seconds on a quiet machine, but under
# load one came well after 30 s, and that slow window failed its launch. A window that never comes
# still fails loud at this bound.
PARK_WAIT_S = 120.0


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
    moved, found, asked = [], False, 0
    while True:
        if not alive():
            when = "before its park was confirmed" if found else "before it showed a window"
            raise FocusError(f"pid {pid} ({bundle}) exited after {clock() - start:g}s, {when}: "
                             "nothing is left to park; see the app's log for why it ended")
        code, lines, why = call_hook(hook, pid, bundle)
        asked += 1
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
            # What tells a window slow to appear under load from one that never came.
            raise WaitExpired(f"{hook} found no window of pid {pid} within {wait_s:g}s while it "
                             f"ran: it was not parked ({clock() - start:g}s waited in all, asked "
                             f"{asked} times; load1 "
                             f"{os.getloadavg()[0]:.1f} at the deadline)")
        sleep(0.25)


# Every lane test app: a lane slot's (`app.hylla.test.slot<k>`), the Tauri suites' background
# launches (`app.hylla.test.bg-<test>-<hash>-<n>`), and the desktop builds the declare suite runs
# under the identities it must refuse (`io.hylla.mobile.test.x`, `app.hylla.test.slot1.extra`). The
# same identifiers `lanetest.TEST_ID` records; the developer's Hylla and Hylla Dev never match.
TEST_APP_ID = lanetest.TEST_ID
# How often the watcher calls the hook. At 0.25 s a stray window sits where the developer works for
# about a third of a second; each poll is one `lsappinfo list` (measured at 70 ms) and one hook call
# per running test app.
PARK_POLL_S = 0.25
# How often the watcher asks whether what it serves still runs: three `ps` calls per process.
ALIVE_POLL_S = 1.0
# How many polls in a row the owner watch lets `ps` time out, or its listing at the owner's end
# fail, before it stops, loud. Each poll then costs up to two `identity` bounds (60 s), so this is
# about ten minutes of a `ps` that never answers; waiting on past it would hide the hang and still
# quit nothing.
OWNER_PS_TRIES = 10
# How many times the owner watch runs a release that a slow `ps` cut short (`job_stop`).
RELEASE_TRIES = 3
# How long the owner watch lets `lsappinfo list` run. Unbounded, one hang ends every later poll, the
# owner's end included.
LSAPPINFO_TIMEOUT_S = HOOK_TIMEOUT_S
# `lsappinfo list` numbers each app's record: ` 12) "Name" ASN:...`.
_APP_RECORD = re.compile(r"^\s*\d+\) ", re.M)


def running_test_apps(runner=None, timeout=None):
    """{pid: bundle id} of every running lane test app, as LaunchServices lists them. An app of
    any other bundle id is never returned; a test app whose pid cannot be read raises. Past
    `timeout`, a PsTimeout: like a slow `ps`, it says nothing of the app, and the watch that bounds
    this already asks again on that error."""
    try:
        code, out, err = _run(["lsappinfo", "list"], runner, timeout=timeout)
    except subprocess.TimeoutExpired:
        raise lanetest.PsTimeout(f"lsappinfo list ran past {timeout:g}s") from None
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
    for pid, bundle in sorted(running_test_apps(runner, LSAPPINFO_TIMEOUT_S).items()):
        _, lines, why = call_hook(hook, pid, bundle, timeout)
        did += [(pid, bundle, line) for line in lines]
        if why:
            failed.append((pid, bundle, why))
    return did, failed


def keep_parked(alive, hook, runner=None, say=print, sleep=time.sleep, clock=time.monotonic,
                poll_s=PARK_POLL_S, alive_s=ALIVE_POLL_S, timeout=HOOK_TIMEOUT_S):
    """Sweeps every `poll_s` while `alive()`, asked every `alive_s`, says so. Returns how many
    lines of action the hook printed. Says each with a timestamp.

    A failed call, and an app list that cannot be read, are said loudly and the watch goes on:
    stopping would leave every later test window where the developer works. Each failure is said
    once until it changes, so a long outage does not flood the log.

    Every change of the focused workspace, read through the same hook's query form, is said too,
    in the same log as the hook's moves (`Watch` says why): a move to the parking workspace loudly,
    as `SCREEN MOVED TO THE PARKING WORKSPACE`, any other as the developer's own switch. The log
    then shows what moved his screen and when. Saying it never moves the screen back."""
    total, last, check_at, space, unread = 0, set(), clock(), None, None
    while True:
        if clock() >= check_at:
            if not alive():
                return total
            check_at = clock() + alive_s
        try:
            did, failed = sweep(hook, runner, timeout)
            now = {f"pid {pid} ({bundle}): {why}" for pid, bundle, why in failed}
        except (FocusError, lanetest.PsTimeout, OSError) as e:
            # OSError: `lsappinfo` could not spawn, most likely when memory is short. Ending here
            # would lose the owner tie too. An error with no words must still read as a failure.
            did, now = [], {str(e) or repr(e)}
        if space != "":
            space, unread = _note_workspace(lambda: query_hook(hook, timeout), space, unread, say)
        for failure in sorted(now - last):
            say(f"{_stamp()} NOT PARKED: {failure}; retrying every {poll_s:g}s", flush=True)
        if last and not now:
            say(f"{_stamp()} recovered: every test app parks again", flush=True)
        last = now
        total += len(did)
        for pid, bundle, line in did:
            say(f"{_stamp()} pid {pid} ({bundle}): {line}", flush=True)
        sleep(poll_s)


def _note_workspace(read, space, unread, say):
    """One read of the focused workspace for `keep_parked`. `read` is the hook's query; `space` the
    last name read, None before the first, "" once the first read found nothing to watch (never
    read again); `unread` the last failure said, so a long outage is said once. Returns the new
    (space, unread)."""
    try:
        name, parking, absent = read()
    except FocusError as e:
        name, parking, absent, why = None, None, None, str(e)
    else:
        why = (f"the window manager stopped answering: {absent}"
               if absent and space is not None else None)
    if absent and space is None:
        say(f"{_stamp()} the focused workspace not watched: {absent}", flush=True)
        return "", None
    if why:
        if why != unread:
            say(f"{_stamp()} WORKSPACE UNREADABLE: {why}", flush=True)
        return space, why
    if space is not None and name != space:
        if name == parking:
            say(f"{_stamp()} SCREEN MOVED TO THE PARKING WORKSPACE: the focused workspace "
                f"went {space} -> {name}", flush=True)
        else:
            say(f"{_stamp()} workspace changed {space} -> {name}, not to the parking workspace "
                f"{parking}", flush=True)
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
    a released lane, whose records are gone, reads as nothing running. A slow `ps` reads as still
    running, said each poll; OWNER_PS_TRIES of them in a row raise, so the watcher cannot park for
    ever on an answer that never comes."""
    slow = 0

    def alive():
        nonlocal slow
        try:
            recs = lanetest.records(lanetest.testdir(job, reap._root(root)))
        except (lanetest.LaneTestError, reap.ReapError):
            return False
        try:
            running = any(r.get("role") == "app" and isinstance(r.get("pid"), int)
                          and lanetest.identity(r["pid"]) == (r.get("start"), r.get("comm"))
                          for r in recs)
        except lanetest.PsTimeout as e:
            # A slow `ps` says nothing of the app: still served, asked again next poll.
            slow += 1
            print(f"{_stamp()} lane {job}: {e}; poll {slow} of {OWNER_PS_TRIES} in a row",
                  flush=True)
            if slow >= OWNER_PS_TRIES:
                raise FocusError(f"ps timed out on {slow} polls in a row, so the watcher cannot "
                                 f"tell whether an app of lane {job} still runs; it stops, and "
                                 f"test windows are NOT parked: {e}") from e
            return True
        slow = 0
        return running
    return alive


def watch_parked(alive, served, runner=None, say=print, environ=None, **kw):
    """Runs `keep_parked` while `alive()`; `served` names what it serves, for the log. Returns a
    line saying what it did. No hook declared: nothing to do, said once, and nothing is polled."""
    hook = park_hook(environ)
    if hook is None:
        return f"{_stamp()} {no_hook('keep parked')}"
    poll_s = kw.get("poll_s", PARK_POLL_S)
    say(f"{_stamp()} calling {hook} for every test app (app.hylla.test.*, io.hylla.mobile.test.*) "
        f"every {poll_s:g}s while "
        f"{served} runs", flush=True)
    total = keep_parked(alive, hook, runner, say, **kw)
    return f"{_stamp()} {served} ended; the hook reported {total} action(s)"


def interpreter():
    """The Python a recorded child runs as. A macOS framework build's `bin/python3.x` is a
    launcher that re-executes itself as `Resources/Python.app/Contents/MacOS/Python` milliseconds
    after it starts, so a child started with it changes the executable `ps` reports after
    `lanetest.record` may have read it, and then reads as gone or as a reused pid. The app binary
    started directly is one executable for the child's whole life. A virtualenv's own interpreter
    is kept, since the base one would not see its packages."""
    app = os.path.join(sys.base_prefix, "Resources", "Python.app", "Contents", "MacOS", "Python")
    if sys.platform == "darwin" and sys.prefix == sys.base_prefix and os.path.isfile(app):
        return app
    return sys.executable


def parker_argv(job, root):
    return [interpreter(), "-B", os.path.abspath(__file__), "keep-parked", "--job", job,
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


def end_app(pid, ident, role="app"):
    """TERM `pid`, then KILL after lanetest's grace, each only while it is still the process
    `ident` names (`lanetest._stop`). Returns lanetest's release-shaped report."""
    report = {"killed": [], "gone": [], "kept": [], "failed": []}
    lanetest._stop({"pid": pid, "start": ident[0], "comm": ident[1], "role": role}, report,
                   False)
    return report


# proc_pid_rusage's home on macOS; the SDK's usr/lib/libproc.tbd stubs this same install name.
LIBSYSTEM = "/usr/lib/libSystem.B.dylib"
RUSAGE_INFO_V0 = 0


class _RusageInfoV0(ctypes.Structure):
    """`struct rusage_info_v0` as MacOSX.sdk/usr/include/sys/resource.h declares it. Copied whole,
    so ri_phys_footprint's offset is the header's and never a counted guess."""
    _fields_ = [("ri_uuid", ctypes.c_uint8 * 16), ("ri_user_time", ctypes.c_uint64),
                ("ri_system_time", ctypes.c_uint64), ("ri_pkg_idle_wkups", ctypes.c_uint64),
                ("ri_interrupt_wkups", ctypes.c_uint64), ("ri_pageins", ctypes.c_uint64),
                ("ri_wired_size", ctypes.c_uint64), ("ri_resident_size", ctypes.c_uint64),
                ("ri_phys_footprint", ctypes.c_uint64), ("ri_proc_start_abstime", ctypes.c_uint64),
                ("ri_proc_exit_abstime", ctypes.c_uint64)]


def read_app_footprint(pid):
    """The bytes of physical footprint the kernel charges to `pid`, or an OSError. In-process, not
    `ps`, since a poll under load must not spawn: this is the moment spawning is slowest.

    It covers that ONE pid: the WebKit children and the sessions daemon of an app are outside it, so
    an app's whole cost can be well over this figure. Called only for a pid the TEST_APP_ID check
    has verified."""
    call = ctypes.CDLL(LIBSYSTEM, use_errno=True).proc_pid_rusage
    call.argtypes, call.restype = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p], ctypes.c_int
    info = _RusageInfoV0()
    if call(pid, RUSAGE_INFO_V0, ctypes.byref(info)) != 0:
        code = ctypes.get_errno()
        raise OSError(code, f"proc_pid_rusage({pid}): {os.strerror(code)}")
    return info.ri_phys_footprint


def responsible_pid(pid):
    """The pid macOS holds responsible for `pid`, or an OSError. launchd is a WebKit helper's parent,
    so this is the only tie from a helper to its app. Private API, read by name on each call, so a
    macOS that drops it fails here rather than naming the wrong app."""
    call = ctypes.CDLL(LIBSYSTEM, use_errno=True).responsibility_get_pid_responsible_for_pid
    call.argtypes, call.restype = [ctypes.c_int], ctypes.c_int
    got = call(pid)
    if got <= 0:
        raise OSError(f"no responsible process for pid {pid}")
    return got


class MemoryGuard:
    """One test app's memory limit, polled by whichever loop serves it, so there is one stop path.

    `bundle` and `ident` are what the arming checks found. Left out (`keep-parked --pid`, which
    starts before its app may be listed), the first poll that finds a listed test app takes them.
    `footprint`, `limit` and `stop` replace the reader, the limit read and the stop of one pid."""

    def __init__(self, pid, bundle=None, ident=None, runner=None, identity=None, footprint=None,
                 limit=None, stop=end_app, job=None, root=None):
        self.pid, self.bundle, self.ident, self.runner = pid, bundle, ident, runner
        self.identity, self.footprint, self.limit, self.stop = identity, footprint, limit, stop
        self.job, self.root = job, root
        self.said, self.record_name = None, None

    def _say_once(self, why):
        """A poll a second through a long outage must not bury the log: said again only on change."""
        if why != self.said:
            print(f"{_stamp()} pid {self.pid} ({self.bundle}): {why}", flush=True)
        self.said = why

    def _armed(self):
        if self.bundle is not None:
            return True
        try:
            bundle = running_test_apps(self.runner, LSAPPINFO_TIMEOUT_S).get(self.pid)
            ident = (self.identity or lanetest.identity)(self.pid) if bundle else None
        except (FocusError, lanetest.LaneTestError, OSError) as e:
            # OSError: the spawn itself failed (EAGAIN, ENOMEM, EMFILE), most likely when memory is
            # exhausted, which is when an app most needs its tie to its owner.
            self._say_once(f"memory limit not checked, the app could not be read: {e}")
            return False
        if ident is None:
            self._say_once("memory limit not checked: not listed as a running test app")
            return False
        self.bundle, self.ident = bundle, ident
        return True

    def _write(self, record, outcome):
        record["outcome"] = outcome
        try:
            root = reap._root(self.root)
            # Read at the write: a release may have repeated this record since the last poll, and
            # clearing its mark would make a later release report the same stop as news.
            record["told"] = lanetest.stop_told(root, self.record_name)
            lanetest.write_stop(root, self.record_name, record)
        except (OSError, reap.ReapError) as e:
            print(f"{_stamp()} MEMORY: pid {self.pid}: the stop record was NOT written: {e}",
                  flush=True)

    def _record(self, used, cap):
        tie = None
        try:
            if self.job is not None:
                tie = lanetest.dir_tie(lanetest.testdir(self.job, reap._root(self.root)))
        except (OSError, lanetest.LaneTestError, reap.ReapError):
            pass  # A dir gone with its job: nothing later can inherit the stop, so no tie is owed.
        return {"job": self.job, "pid": self.pid, "bundle": self.bundle, "footprint_bytes": used,
                "limit_bytes": cap, "at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                "testdir": tie, "told": False}

    def _changed(self):
        """Why the pid is no longer the process this guard armed on, or None."""
        listed = running_test_apps(self.runner, LSAPPINFO_TIMEOUT_S).get(self.pid)
        now = (self.identity or lanetest.identity)(self.pid)
        if listed != self.bundle:
            return f"LaunchServices now lists it as {listed}"
        if now != self.ident:
            return f"it is now another process: {now}"
        return None

    def _over(self, used, cap):
        """The record first, then a fresh look, then the stop of that exact pid. A stop that did not
        end the app is the case the record exists for: said, recorded, tried again next poll."""
        self.record_name = self.record_name or (
            f"{self.job or 'app'}-{self.pid}-{time.time_ns()}.json")
        record = self._record(used, cap)
        self._write(record, "over its limit; the stop has not finished")
        print(f"{_stamp()} MEMORY: pid {self.pid} ({self.bundle}) footprint {used} bytes is over "
              f"its limit {cap} bytes; stopping that pid", flush=True)
        try:
            why = self._changed()
            if not why:
                report = self.stop(self.pid, self.ident)
                why = report["failed"] or report["kept"]
        except (FocusError, lanetest.LaneTestError, OSError) as e:
            # An error with no words must still read as a failed stop, never as a finished one.
            why = str(e) or repr(e)
        if why:
            self._write(record, f"NOT stopped: {why}")
            print(f"{_stamp()} MEMORY: pid {self.pid} ({self.bundle}) footprint {used} bytes over "
                  f"limit {cap} bytes was NOT stopped: {why}; still watching", flush=True)
            return "over"
        self._write(record, f"stopped: {report['killed'] or report['gone']}")
        print(f"{_stamp()} MEMORY: stopped pid {self.pid} ({self.bundle}), footprint {used} bytes "
              f"over limit {cap} bytes", flush=True)
        return "stopped"

    def poll(self):
        """One look, the footprint first since it needs no `ps`. "stopped", "over" while an app over
        its limit still runs, or None. Nothing read here ever ends the watch: an app must keep its
        tie to its owner over a reading that could not stop it anyway."""
        if not self._armed():
            return None
        try:
            used = (self.footprint or read_app_footprint)(self.pid)
        except (FocusError, OSError, ValueError) as e:
            self._say_once(f"memory footprint unreadable, nothing stopped, still watching: {e}")
            return None
        try:
            cap = (self.limit() if self.limit else
                   lanetest.run_guards(self.root)["app_memory_limit_bytes"])
        except (lanetest.LaneTestError, reap.ReapError, OSError, ValueError) as e:
            self._say_once(f"memory limit unreadable, nothing stopped, still watching: {e}")
            return None
        self.said = None
        return self._over(used, cap) if used > cap else None


class RecordedGuard(MemoryGuard):
    """A process recorded under a job, which LaunchServices never lists. The record and its start
    identity are what make it ours, so no test-app check applies, and stable Hylla never matches."""

    def _changed(self):
        now = (self.identity or lanetest.identity)(self.pid)
        return None if now == self.ident else f"it is now another process: {now}"


# A number of its own, so a runner can tell this stop from a command that failed: 1 is what commands
# commonly exit with, and 3 is a refusal.
MEMORY_STOPPED_EXIT = 90


def exit_as_a_shell_says(returncode):
    """`returncode` as a runner reads it: a signal N is 128 + N, never a negative number."""
    return 128 - returncode if returncode < 0 else returncode


def watch_recorded(pid, ident, role, job, root=None, child=None, sleep=None, poll_s=ALIVE_POLL_S):
    """Polls one recorded process until it ends or is stopped over its memory limit. Returns
    MEMORY_STOPPED_EXIT when stopped. When it ended by itself, the exit of `child`, its Popen; with
    none, 0, saying so, since only the process that started it can read how it ended. A failed stop
    stays loud and is tried again.

    WHY `child` TRUSTS ITS PID: a Popen not yet reaped keeps its pid from being reused, which is the
    only thing the identity check guards against. A program that re-execs keeps its pid and start
    and changes its path, as Homebrew's python launcher does, so for a child a changed identity is
    the same process: the guard and the record follow it, or the limit would lapse and `release`,
    which ends only what its record matches, would leave it running."""
    guard = RecordedGuard(pid, f"recorded {role}", ident, job=job, root=root,
                          stop=lambda p, i: end_app(p, i, role))
    on_record = ident
    while True:
        try:
            if child is not None:
                ended = child.poll()
                if ended is not None:
                    code = exit_as_a_shell_says(ended)
                    print(f"{_stamp()} pid {pid} (recorded {role}) ended by itself, exit {code}",
                          flush=True)
                    return code
                now = lanetest.identity(pid)
                if now is not None and now != on_record:
                    print(f"{_stamp()} pid {pid} (recorded {role}) re-executed: now {now}",
                          flush=True)
                    guard.ident = now
                    # A record that fails is tried again on the next look.
                    lanetest.record(job, pid, role, root)
                    on_record = now
            elif lanetest.identity(pid) != ident:
                print(f"{_stamp()} pid {pid} (recorded {role}) is no longer that process, exit "
                      "unknown: this watch did not start it", flush=True)
                return 0
        except (lanetest.LaneTestError, reap.ReapError, OSError) as e:
            # A slow `ps` says nothing of the process, and the footprint read needs no spawn, so the
            # limit still holds while `ps` cannot answer.
            print(f"{_stamp()} pid {pid} (recorded {role}): cannot tell if it runs: {e}", flush=True)
        if guard.poll() == "stopped":
            return MEMORY_STOPPED_EXIT
        (sleep or time.sleep)(poll_s)


def quit_with_owner(app_pid, owner_alive, runner=None, sleep=time.sleep, poll_s=ALIVE_POLL_S,
                    identity=None, stop=end_app, ready=None, footprint=None, limit=None,
                    memory_stop=end_app, job=None, root=None):
    """Quits test app `app_pid` once `owner_alive()` is false; returns, saying which, when the
    app ends first, once it is quit, or once it is stopped over its memory limit (module docstring,
    OWNER, MEMORY).

    Only a running TEST app is ever quit: one LaunchServices lists under TEST_APP_ID, asked when
    the watch starts and again at the quit, and still the process `ps` named at the start. Any
    other running pid raises before anything is signalled: the developer's own Hylla never matches.
    `ready()` is called once both checks pass, so the launcher knows the watch is armed."""
    identity = identity or lanetest.identity
    # `ps` first: LaunchServices drops an ended app at its own pace, so its listing cannot tell an
    # app that ended from a process that was never a test app. Nothing is signalled on this return.
    ident = identity(app_pid)
    if ident is None:
        return f"{_stamp()} pid {app_pid} had already ended"
    bundle = running_test_apps(runner, LSAPPINFO_TIMEOUT_S).get(app_pid)
    if bundle is None:
        raise FocusError(f"pid {app_pid} is no running test app ({TEST_APP_ID.pattern}); only a "
                         "test app is ever quit, so nothing watches it")
    if ready is not None:
        ready()
    guard = MemoryGuard(app_pid, bundle, ident, runner, identity, footprint, limit, memory_stop,
                        job, root)
    slow = 0
    while True:
        memory = guard.poll()
        if memory == "stopped":
            # The app's end like any other, so the caller's path for it applies: with a job, the
            # daemon goes now through `stop_strays` and the rest at the owner's end. Until then the
            # daemon and the WebKit children, outside this footprint, are bounded only by that
            # path; with no job no one else ends them.
            return (f"{_stamp()} pid {app_pid} ({bundle}) was stopped over its memory limit while "
                    "its owner lived")
        try:
            if identity(app_pid) != ident:
                return f"{_stamp()} pid {app_pid} ({bundle}) ended while its owner lived"
            owner_ended = not owner_alive()
            if owner_ended and (
                    running_test_apps(runner, LSAPPINFO_TIMEOUT_S).get(app_pid) != bundle
                    or identity(app_pid) != ident):
                return f"{_stamp()} pid {app_pid} ({bundle}) ended as its owner did"
        except (lanetest.PsTimeout, FocusError, OSError) as e:
            # A slow `ps` says nothing of the app or its owner, and a listing that failed at the
            # owner's end (`lsappinfo` not spawned, or a non-zero exit) says nothing of the app;
            # ending the watch on either would leave the app to outlive its owner, and quitting
            # without the listing could signal a process this watch cannot name. The next poll
            # asks again, up to the bound. Over its memory limit there is no bound: that is the
            # machine at its worst, when an app left unwatched costs most, and the footprint needs
            # neither tool. Named exactly: a defect, a plain RuntimeError, stays loud.
            slow += 1
            why = str(e) or repr(e)
            print(f"{_stamp()} pid {app_pid} ({bundle}): {why}; poll {slow} of {OWNER_PS_TRIES} "
                  "in a row", flush=True)
            if slow >= OWNER_PS_TRIES and memory != "over":
                raise FocusError(f"ps or lsappinfo failed on {slow} polls in a row, so the watch "
                                 f"cannot tell whether pid {app_pid} ({bundle}) or its owner "
                                 f"still runs; it stops, and the app is NOT quit: {why}") from e
            sleep(poll_s)
            continue
        slow = 0
        if owner_ended:
            # Outside the poll's catch: a stop that a slow `ps` interrupted may have ended part
            # of what it stops, so the next poll would misread that end as the app's own.
            try:
                report = stop(app_pid, ident)
            except lanetest.PsTimeout as e:
                raise FocusError(f"its owner ended, and quitting pid {app_pid} ({bundle}) was cut "
                                 f"short by a slow ps: {e}") from e
            if report["failed"] or report["kept"]:
                raise FocusError(f"its owner ended, and pid {app_pid} ({bundle}) could not "
                                 f"be quit: {report['failed'] or report['kept']}")
            return f"{_stamp()} its owner ended; quit pid {app_pid} ({bundle})"
        sleep(poll_s)


def job_stop(job, root=None, leftovers=False):
    """The owner watch's stop for a lane job: its owner ended, so nothing needs any of the job, and
    the whole job is released (`lanetest.release`): app, front end, watcher, the daemons its
    binaries left, its slot. The watch runs the release and is itself a record of the job, so it is
    spared. Returns the release's report; a refusal there is in `kept` or `failed`. `leftovers`
    is `lanetest.release`'s: only the watch command asks for it.

    WHY a release a slow `ps` cut short is run again: it may have ended the app and stopped before
    the daemon, the simulators, the test dir and the slot. A release ends only what is still the
    process recorded, so a second one finishes the first. Each cut is said; RELEASE_TRIES cuts are
    a failed report, never raised."""
    def stop(app_pid, ident):
        for attempt in range(1, RELEASE_TRIES + 1):
            try:
                return lanetest.release(job, root, spare=os.getpid(), leftovers=leftovers)
            except lanetest.PsTimeout as e:
                cut = e
                print(f"{_stamp()} release of job {job} cut short by a slow ps (try {attempt} of "
                      f"{RELEASE_TRIES}): {e}", flush=True)
        return {"killed": [], "gone": [], "sims": [], "deleted": [], "kept": [],
                "failed": [(f"job {job}", f"its release was cut short by a slow ps "
                                          f"{RELEASE_TRIES} times: {cut}")],
                "notes": []}
    return stop


# The line a watch writes once armed, which the launcher waits for: its own pid in it, since one
# job's log carries every watch the job ever started.
ARMED = "owner watch pid {pid} armed"
# How long a launcher waits for that line: one `lsappinfo list` and three `ps` calls, with room for
# a loaded machine.
ARM_WAIT_S = 20.0


def armed_line(app_pid, owner):
    return f"{_stamp()} {ARMED.format(pid=os.getpid())}: app {app_pid}, owner {owner}"


def wait_armed(log, pid, alive, timeout=ARM_WAIT_S, sleep=time.sleep, clock=time.monotonic):
    """Returns once watch `pid` has written its armed line to `log`. Raises, quoting the log's
    end, when it exits first or does not arm within `timeout`: an app no watch serves would
    outlive everything that needed it."""
    want = ARMED.format(pid=pid)
    deadline = clock() + timeout
    while True:
        try:
            with open(log, encoding="utf-8", errors="replace") as fh:
                text = fh.read()
        except FileNotFoundError:
            text = ""
        if any(want in line for line in text.splitlines()):
            return
        if not alive():
            raise FocusError(f"owner watch pid {pid} exited before it armed; {log} ends:\n"
                             + "\n".join(text.splitlines()[-8:]))
        if clock() >= deadline:
            raise FocusError(f"owner watch pid {pid} did not arm within {timeout:g}s; {log} ends:\n"
                             + "\n".join(text.splitlines()[-8:]))
        sleep(0.1)


def _wait_job_watch(job, pid, root):
    path = lanetest.testdir(job, reap._root(root))
    check = same_process(pid) or (lambda: False)
    wait_armed(os.path.join(path, "owner.log"), pid, check)


def owner_watch_argv(app_pid, owner, job, root):
    return [interpreter(), "-B", os.path.abspath(__file__), "quit-with-owner", "--app",
            str(app_pid), "--owner", str(owner), "--job", job, "--root", root]


def spawn_owner_watch(job, app_pid, owner, root=None, spawn=None, armed=None):
    """Starts the watch that releases lane job `job` when `owner` ends (`job_stop`), detached in a
    session of its own and recorded under `job`, so `release` stops it. Returns its pid once the
    watch says it is armed (`wait_armed`); raises otherwise."""
    if isinstance(owner, bool) or not isinstance(owner, int) or owner <= 1:
        raise FocusError(f"owner {owner!r} is not a single process; a test app needs one")
    root = reap._root(root) if spawn is None else root
    pid = (spawn or lanetest.spawn)(job, owner_watch_argv(app_pid, owner, job, root), "owner",
                                    root)
    (armed or _wait_job_watch)(job, pid, root)
    return pid


def quit_launched(pid):
    """Quits app `pid` this run just launched, while it is still the process `ps` names now.
    Returns lanetest's release-shaped report."""
    ident = lanetest.identity(pid)
    if ident is None:
        return {"killed": [], "gone": [f"pid {pid} (app)"], "kept": [], "failed": []}
    return end_app(pid, ident)


def superseded(job, root=None):
    """Whether an owner watch was recorded for `job` after this process's own record: a newer
    launch of the job, which now lives as long as that watch's owner. Unreadable records say no,
    so the watch keeps the job it was given."""
    try:
        recs = lanetest.records(lanetest.testdir(job, reap._root(root)))
    except (lanetest.LaneTestError, reap.ReapError):
        return False
    me = os.getpid()
    mine = [k for k, r in enumerate(recs) if r.get("role") == "owner" and r.get("pid") == me]
    return bool(mine) and any(r.get("role") == "owner" for r in recs[mine[-1] + 1:])


def retire_owner_watches(job, root=None):
    """Stops the job's earlier owner watches (`lanetest.stop_role`). A relaunch without `release`
    hands the job to a new owner; an old watch left on the old owner would release the new launch
    when that owner ends."""
    return lanetest.stop_role(job, "owner", root)


def tie_or_quit(job, app_pid, owner, root=None, tie=None, quit=None, retire=None):
    """Retires the job's earlier owner watch, then starts the owner watch for app `app_pid`; when
    it cannot be started or never arms, quits the app and raises, so no launch reports success
    with an app nothing will quit. A watch that could not be retired is said on stderr: it exits
    once its app is gone and the newer watch is recorded (`superseded`)."""
    try:
        retired = (retire or retire_owner_watches)(job, root)
    except (lanetest.LaneTestError, reap.ReapError, OSError) as e:
        retired = {"failed": [(f"owner watches of {job}", str(e))]}
    if retired.get("failed"):
        print(f"focus: earlier owner watch of {job} not stopped: {retired['failed']}",
              file=sys.stderr)
    try:
        return (tie or spawn_owner_watch)(job, app_pid, owner, root)
    except (FocusError, lanetest.LaneTestError, reap.ReapError, OSError) as e:
        report = (quit or quit_launched)(app_pid)
        raise FocusError(f"the owner watch failed, so pid {app_pid} was quit "
                         f"({report}): {e}") from e


def default_owner():
    """The nearest `claude` process above this one, as a new lane is stamped (`lanes.owner_pid`)."""
    import lanes
    try:
        return lanes.owner_pid()
    except lanes.LaneError as e:
        raise FocusError(f"{e} (here: --owner-pid)") from None


def _own_session():
    """Leaves the caller's process group: a test runner ends a test by signalling its whole group
    (nextest: TERM, then KILL), and the watch that must outlive the test to quit its app would go
    with it."""
    try:
        os.setsid()
    except PermissionError:
        pass  # already a group leader: nothing signals it with its parent's group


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
        if os.path.islink(app) or not os.path.isfile(os.path.join(app, "Contents",
                                                                  lanetest.WRAPPER_MARK)):
            raise FocusError(f"{app} exists and is not a wrapper this tool made; refusing")
        shutil.rmtree(app)
    macos = os.path.join(app, "Contents", "MacOS")
    os.makedirs(macos)
    with open(os.path.join(app, "Contents", lanetest.WRAPPER_MARK), "w", encoding="utf-8") as fh:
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


def quit_with_owner_cli(app_pid, owner, job=None, root=None, leftovers=False):
    """The detached watch. Prints its armed line, then waits. With `job`, the owner's end releases
    the whole job (`job_stop`), also when the app had already gone: quit from the Dock or crashed
    while the owner lived, the app takes its sessions daemon with it (`lanetest.stop_strays`) and
    nothing else of the job; its front end and slot would outlive the owner, so the watch stays
    on the owner until it ends. With
    no `job` (a Tauri suite's one app) an app that ends while its owner lives ends the watch. A
    release that kept or failed anything exits 1."""
    owner_alive = same_process(owner) or (lambda: False)
    ready = lambda: print(armed_line(app_pid, owner), flush=True)  # noqa: E731
    if job is None:
        print(quit_with_owner(app_pid, owner_alive, ready=ready, root=root), flush=True)
        return 0
    lanetest.check_job(job)
    reports, release = [], job_stop(job, root, leftovers=leftovers)

    def stop(pid, ident):
        reports.append(release(pid, ident))
        return reports[-1]
    print(quit_with_owner(app_pid, owner_alive, stop=stop, ready=ready, job=job, root=root),
          flush=True)
    stray_failed = False
    if not reports and not superseded(job, root):
        # The app ended while its owner lives: its sessions daemon serves nobody now. A stop that
        # fails is said and fails the watch's exit, and the job is still released at the owner's
        # end.
        try:
            strays = lanetest.stop_strays(job, root, spare=os.getpid())
        except (lanetest.LaneTestError, reap.ReapError, OSError) as e:
            strays = {"killed": [], "gone": [], "sims": [], "deleted": [], "kept": [],
                      "failed": [(f"the sessions daemon of job {job}", str(e))], "notes": []}
        stray_failed = bool(strays["failed"] or strays["kept"])
        print(f"{_stamp()} app {app_pid} ended before its owner; its daemon goes with it:\n"
              f"{lanetest.format_release(strays) or 'nothing of it ran'}",
              file=sys.stderr if stray_failed else sys.stdout, flush=True)
    if not reports:
        # A newer launch of the job recorded its own watch: the job is that watch's to release.
        slow = 0
        while True:
            try:
                if not owner_alive() or superseded(job, root):
                    break
            except lanetest.PsTimeout as e:
                # A slow `ps` says nothing of the owner, and ending here would leave the job to
                # outlive it. The next poll asks again, up to the bound; the app has already ended,
                # so no memory limit overrides that bound here.
                slow += 1
                print(f"{_stamp()} owner pid {owner} of job {job}: {e}; poll {slow} of "
                      f"{OWNER_PS_TRIES} in a row", flush=True)
                if slow >= OWNER_PS_TRIES:
                    raise FocusError(f"ps timed out on {slow} polls in a row, so the watch cannot "
                                     f"tell whether owner pid {owner} still runs; it stops, and "
                                     f"job {job} is NOT released: {e}") from e
            else:
                slow = 0
            time.sleep(ALIVE_POLL_S)
        if superseded(job, root):
            print(f"{_stamp()} a newer owner watch is recorded for job {job}; this one exits "
                  "releasing nothing", flush=True)
            return 1 if stray_failed else 0
        print(f"{_stamp()} owner pid {owner} ended after its app", flush=True)
        stop(app_pid, None)
    for report in reports:
        print(f"{_stamp()} released job {job}:\n{lanetest.format_release(report)}", flush=True)
    return 1 if stray_failed or any(r["failed"] or r["kept"] for r in reports) else 0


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
    k = sub.add_parser("keep-parked", help=f"park every test app (app.hylla.test.*, "
                                           f"io.hylla.mobile.test.*) through "
                                           f"${PARK_HOOK_VAR} while a lane's apps, or one app, run")
    serves = k.add_mutually_exclusive_group(required=True)
    serves.add_argument("--job", help="serve while any app recorded for this lane runs")
    serves.add_argument("--pid", type=int, help="serve while this one app runs")
    k.add_argument("--root", help="the scratch root the lane's records live under")
    k.add_argument("--owner", type=int,
                   help="with --pid: quit the app when this process ends; default the process "
                        "that started the watch")
    q = sub.add_parser("quit-with-owner", help="quit a test app when the process that owns it "
                                               "ends")
    q.add_argument("--app", type=int, required=True)
    q.add_argument("--owner", type=int, required=True)
    q.add_argument("--job", help="release this lane job, not only the app, when the owner ends")
    q.add_argument("--root", help="the scratch root the job's records live under")
    o.add_argument("--owner-pid", type=int,
                   help="the process the app lives as long as; default the nearest `claude` "
                        "process above this one")
    args = ap.parse_args(argv)
    if args.cmd == "quit-with-owner":
        return quit_with_owner_cli(args.app, args.owner, args.job, args.root, leftovers=True)
    if args.cmd == "keep-parked":
        # `release` stops the watcher with SIGTERM; it holds nothing that needs closing.
        def stop(signum, frame):
            raise SystemExit(0)
        if args.job:
            lanetest.check_job(args.job)
            alive, served = lane_apps_alive(args.job, args.root), f"an app of lane {args.job}"
            signal.signal(signal.SIGTERM, stop)
            print(watch_parked(alive, served), flush=True)
            return 0
        # Read before anything else: once the starter is gone, the parent is launchd.
        owner = args.owner if args.owner is not None else os.getppid()
        if owner <= 1:
            raise FocusError(f"owner {owner} is launchd or no process: the app would never be "
                             "quit; name a live --owner")
        _own_session()
        app = same_process(args.pid)
        if app is None:
            print(f"pid {args.pid} is not running: nothing to keep parked", flush=True)
            return 0
        owner_alive = same_process(owner) or (lambda: False)
        signal.signal(signal.SIGTERM, stop)
        guard = MemoryGuard(args.pid, root=args.root)
        slow = 0

        def alive():
            # Parking lasts as long as the app, so the limit is polled here too, not after it:
            # `keep_parked` asks this every ALIVE_POLL_S. A stop then holds up parking for up to
            # lanetest's grace, the one cost of no second thread. A slow `ps` says nothing of the
            # app or its owner, so the next poll asks again, bounded as in `quit_with_owner` and
            # for its reason: over the limit there is no bound.
            nonlocal slow
            memory = guard.poll()
            try:
                running = app() and owner_alive()
            except lanetest.PsTimeout as e:
                slow += 1
                print(f"{_stamp()} pid {args.pid}: {e}; poll {slow} of {OWNER_PS_TRIES} in a row",
                      flush=True)
                if slow >= OWNER_PS_TRIES and memory != "over":
                    raise FocusError(f"ps timed out on {slow} polls in a row, so the watch cannot "
                                     f"tell whether pid {args.pid} or its owner still runs; it "
                                     f"stops, and the app is NOT quit: {e}") from e
                return True
            slow = 0
            return running
        print(watch_parked(alive, f"pid {args.pid}"), flush=True)
        print(quit_with_owner(args.pid, owner_alive, root=args.root), flush=True)
        return 0
    if args.cmd == "check":
        bundles = args.bundle + (list(SIM_VIEWERS) if args.sim else [])
        if not bundles and not args.pid:
            raise FocusError("name at least one --bundle, --pid or --sim to watch")
        v = watch_for(args.seconds, bundles, args.pid)
        print(describe(v))
        return 1 if failed(v) else 0
    # It starts a test app as `lanes.py app` does, and the same memory limit guards the machine.
    lanetest.run_guards()
    env, launch_args = lane_env(args.job, _kv(args.env))
    owner = args.owner_pid if args.owner_pid is not None else default_owner()
    if owner <= 1 or not _alive(owner):
        raise FocusError(f"--owner-pid {owner} is not a running process; refusing")
    app = wrap_binary(args.exe, args.bundle_id, args.name)
    w = Watch([args.bundle_id]).start()
    try:
        pid = launch(app, env, args.log, args=launch_args)
        # Before the watch ends, so a caller that sees the failure can still stop the app.
        print(f"pid {pid}", flush=True)
        # Recorded so the lane's watcher serves it and `release` stops it.
        lanetest.record(args.job, pid, "app")
        w.pids.add(pid)
        print(f"owner pid {owner}; watch pid {tie_or_quit(args.job, pid, owner)} armed",
              flush=True)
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
