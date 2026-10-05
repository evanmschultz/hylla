"""Background launch, and the check that a lane's app or simulator never takes the front.

    python3 -B focus.py check [--bundle ID]... [--pid P]... [--seconds N]
    python3 -B focus.py open-binary <executable> --bundle-id ID [--name N] [--log F] [--env K=V]...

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

WHY NO ENV VALUE THAT LOOKS SECRET: `open --env` puts the value in argv, which every process can
read.
"""

import argparse
import os
import plistlib
import re
import shutil
import subprocess
import sys
import threading
import time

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


def _run(argv, runner=None):
    """(code, stdout, stderr). `runner` replaces subprocess in tests."""
    if runner is not None:
        return runner(argv)
    p = subprocess.run(argv, capture_output=True, text=True)
    return p.returncode, p.stdout, p.stderr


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


def open_argv(app, env=None, log=None, new=True):
    """The one background launch: never activates. `new` starts an instance of our own; without it
    `open` hands the request to a running instance, which is how a shared viewer is reused."""
    argv = ["open", "-g"] + (["-n"] if new else []) + ["-a", app]
    if log:
        argv += ["--stdout", log, "--stderr", log]
    return argv + env_args(env)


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
           clock=time.monotonic):
    """`open -g` the bundle and return the pid of the one new app. Refuses when an app with the
    same bundle id already runs: which pid is ours would be a guess."""
    ident = bundle_id(app)
    running = app_pids(ident, runner)
    if running:
        raise FocusError(f"{ident} already runs as pid {running}; release it first")
    code, out, err = _run(open_argv(app, env, log), runner)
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
LANE_WORKSPACE = "hylla-lanes"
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
    o.add_argument("--name")
    o.add_argument("--log")
    o.add_argument("--env", action="append")
    o.add_argument("--seconds", type=float, default=WATCH_S)
    args = ap.parse_args(argv)
    if args.cmd == "check":
        bundles = args.bundle + (list(SIM_VIEWERS) if args.sim else [])
        if not bundles and not args.pid:
            raise FocusError("name at least one --bundle, --pid or --sim to watch")
        v = watch_for(args.seconds, bundles, args.pid)
        print(describe(v))
        return 1 if failed(v) else 0
    app = wrap_binary(args.exe, args.bundle_id, args.name)
    w = Watch([args.bundle_id]).start()
    try:
        pid = launch(app, _kv(args.env), args.log)
        # Before the watch ends, so a caller that sees the failure can still stop the app.
        print(f"pid {pid}", flush=True)
        w.pids.add(pid)
        print(park(pid), flush=True)
        time.sleep(args.seconds)
    finally:
        v = w.stop()
    print(describe(v), file=sys.stderr)
    return 1 if failed(v) else 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except FocusError as e:
        print(f"focus: {e}", file=sys.stderr)
        sys.exit(1)
