"""focus.py against FAKE lsappinfo, ps and open: when the focus check fires, and when it must not.

Nothing here launches an app or reads the real front app. The lsappinfo replies are this host's
measured output, byte for byte, so a parser change that stops reading them fails here first.
"""

import json
import os
import plistlib
import re
import shutil
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import focus  # noqa: E402

# The machine's own window hook is never reached from here: every case declares its stand-in.
os.environ.pop(focus.PARK_HOOK_VAR, None)
# Many cases watch a fake pid another process may hold on this host. Nothing here is over a limit,
# so no host's guards can record or stop anything; memguard_test owns the real reader and the stop.
focus.read_app_footprint = lambda pid: 0

checks = []


def check(name, ok, detail=""):
    checks.append((name, bool(ok), detail))


def attempt(fn):
    try:
        return fn(), None
    except Exception as e:  # noqa: BLE001 - the test asserts on the type
        return None, e


GHOSTTY = ("ASN:0x0-0xd33d33:", '"CFBundleIdentifier"="com.mitchellh.ghostty"\n"pid"=46702\n')
SETTINGS = ("ASN:0x0-0x5a05a0:", '"CFBundleIdentifier"="com.apple.systempreferences"\n'
                                 '"pid"=26640\n')
LANE = ("ASN:0x0-0x7058099:", '"CFBundleIdentifier"="app.hylla.test.nofocus"\n"pid"=15262\n')
HUB = ("ASN:0x0-0x7058051:", '"CFBundleIdentifier"="com.apple.dt.Devices"\n"pid"=86756\n')
# A cargo-built binary exec'd straight from a shell has no bundle id, only a pid.
BARE = ("ASN:0x0-0x9990999:", '"CFBundleIdentifier"=[ NULL ]\n"pid"=4242\n')

# macOS 27.0.1 prints the whole record for `-only`, every field it was not asked for NULL, and the
# keys unquoted. Byte for byte from this host.
NULL_FRONT = ("ASN:0x0-0x95095:",
              "[ NULL ]  ASN:0x0-0x95095: (in front) \n    bundleID=\"app.hylla\"\n"
              "    bundle path=[ NULL ] \n    executable path=[ NULL ] \n"
              "    pid = 36694 !cgsConnection !signalled type=[ NULL ]  flavor=[ NULL ]  "
              "Version=[ NULL ]  Arch=!!none \n\n")
NULL_BARE = ("ASN:0x0-0x9990999:",
             "[ NULL ]  ASN:0x0-0x9990999: (in front) \n    bundleID=[ NULL ] \n"
             "    bundle path=[ NULL ] \n    executable path=[ NULL ] \n"
             "    pid = 4242 !cgsConnection !signalled type=[ NULL ]  flavor=[ NULL ]  "
             "Version=[ NULL ]  Arch=!!none \n\n")


def null_pid_info(pid):
    """`lsappinfo info -only pid` on macOS 27.0.1, as the gate captured it."""
    return ("[ NULL ]  [ NULL ]  \n    bundleID=[ NULL ] \n    bundle path=[ NULL ] \n"
            f"    executable path=[ NULL ] \n    pid = {pid} !cgsConnection !signalled "
            "type=[ NULL ]  flavor=[ NULL ]  Version=[ NULL ]  Arch=!!none \n\n")


class FakeFront:
    """lsappinfo that reports `sequence` one front app per `front` call, then repeats the last."""

    def __init__(self, sequence):
        self.sequence = list(sequence)
        self.calls = []

    def __call__(self, argv):
        self.calls.append(list(argv))
        if argv == ["lsappinfo", "front"]:
            item = self.sequence.pop(0) if len(self.sequence) > 1 else self.sequence[0]
            if item is None:
                return (1, "", "lsappinfo: cannot connect")
            self.current = item
            return (0, item[0] + "\n", "")
        if argv[:2] == ["lsappinfo", "info"]:
            asn = argv[-1]
            if asn != self.current[0]:
                return (1, "", f"asked for {asn}, front was {self.current[0]}")
            return (0, self.current[1], "")
        return unexpected(argv)


def unexpected(argv):
    """Any command a fake was not built for: a failure the test sees."""
    return (1, "", f"unexpected argv {argv}")


def run_watch(sequence, bundles=(), pids=(), gone=()):
    """A front-app watch with no window hook declared, so the workspace is not watched."""
    fake = FakeFront(sequence)
    w = focus.Watch(bundles, pids, runner=fake, clock=iter(range(1000)).__next__,
                    alive=lambda pid: pid not in gone, environ={})
    for _ in sequence:
        w.poll()
    return w.verdict(), fake


# ---------------------------------------------------------------- front()

got, err = attempt(lambda: focus.front(FakeFront([GHOSTTY])))
check("front: reads the measured lsappinfo output", got == ("com.mitchellh.ghostty", 46702),
      f"{got} {err}")

fake = FakeFront([("ASN:0x0-0x703502e-\"Hylla_Test_appscale_Web_Content\":", LANE[1])])
fake.current = None
got, err = attempt(lambda: focus.front(fake))
info = [c for c in fake.calls if c[:2] == ["lsappinfo", "info"]]
check("front: a named ASN is queried by its bare id",
      info and info[0][-1] == "ASN:0x0-0x703502e:", f"{info} {err}")

got, err = attempt(lambda: focus.front(FakeFront([BARE])))
check("front: an app with no bundle id is still identified by pid", got == (None, 4242),
      f"{got} {err}")

got, err = attempt(lambda: focus.front(FakeFront([NULL_FRONT])))
check("front: reads the NULL-field record macOS 27 prints", got == ("app.hylla", 36694),
      f"{got} {err}")

got, err = attempt(lambda: focus.front(FakeFront([NULL_BARE])))
check("front: a NULL bundle id in the macOS 27 record is no bundle id", got == (None, 4242),
      f"{got} {err}")

full = ("ASN:0x0-0x42042:", '"Finder" ASN:0x0-0x42042: \n    bundleID="com.apple.finder"\n'
        '    pid = 1746 token=[sess=100016 pid=9 uid:501,501,501] type="Foreground" \n')
got, err = attempt(lambda: focus.front(FakeFront([full])))
check("front: the pid FIELD is read, never the pid inside token=[...]",
      got == ("com.apple.finder", 1746), f"{got} {err}")

for name, text in [("no pid line", "[ NULL ]  [ NULL ]  \n    bundleID=[ NULL ] \n"),
                   ("a NULL pid", "    pid = [ NULL ] \n"),
                   ("only a token pid", "    token=[sess=1 pid=9]\n"),
                   ("a longer key", "    pidfile = 12\n")]:
    got, err = attempt(lambda: focus.front(FakeFront([("ASN:0x0-0x1:", text)])))
    check(f"front: {name} raises, never guesses", isinstance(err, focus.FocusError),
          f"{got} {err}")

got, err = attempt(lambda: focus.front(FakeFront([None])))
check("front: an unreadable front app raises, never guesses", isinstance(err, focus.FocusError),
      f"{got} {err}")

# ---------------------------------------------------------------- the watch

v, _ = run_watch([GHOSTTY, GHOSTTY, LANE, LANE], bundles=["app.hylla.test.nofocus"])
check("watch FIRES: the lane app became frontmost during the watch",
      focus.failed(v) and v["took"] and v["took"][0][1] == ("app.hylla.test.nofocus", 15262),
      str(v))
check("watch: the failure names the app that took the front",
      "TOOK FOCUS" in focus.describe(v) and "app.hylla.test.nofocus" in focus.describe(v),
      focus.describe(v))

v, _ = run_watch([GHOSTTY, SETTINGS, GHOSTTY], bundles=["app.hylla.test.nofocus"])
check("watch HOLDS: the developer switching between his own apps is not a failure",
      not focus.failed(v), str(v))

v, _ = run_watch([GHOSTTY, BARE], pids=[4242])
check("watch FIRES: a bare binary with no bundle id, watched by pid", focus.failed(v), str(v))

v, _ = run_watch([GHOSTTY, BARE], bundles=["app.hylla.test.nofocus"])
check("watch: an unwatched pid taking the front is not this job's failure", not focus.failed(v),
      str(v))

v, _ = run_watch([LANE, LANE], bundles=["app.hylla.test.nofocus"])
check("watch FIRES: a test app already in front when the watch begins is a failure",
      focus.failed(v) and v["front_at_start"] == [("app.hylla.test.nofocus", 15262)], str(v))
check("watch: the start failure says the app was in front and to drive nothing",
      "IN FRONT WHEN THE WATCH BEGAN" in focus.describe(v) and "ok" not in focus.describe(v)[:3],
      focus.describe(v))

v, _ = run_watch([LANE, GHOSTTY], pids=[15262])
check("watch FIRES: a watched pid in front at the start, even after it leaves the front",
      focus.failed(v), str(v))

v, _ = run_watch([HUB, HUB], bundles=focus.SIM_VIEWERS)
check("watch: a shared simulator viewer in front at the start is a note (it may be his)",
      not focus.failed(v) and v["notes"] and "already frontmost" in v["notes"][0], str(v))

v, _ = run_watch([GHOSTTY, GHOSTTY], bundles=["app.hylla.test.nofocus"])
check("watch HOLDS: the developer's app in front throughout is a pass",
      not focus.failed(v) and not v["front_at_start"], str(v))

v, _ = run_watch([LANE, GHOSTTY, LANE], bundles=["app.hylla.test.nofocus"])
check("watch FIRES: back in front after the developer left it", len(v["took"]) == 1, str(v))

v, _ = run_watch([GHOSTTY, None, GHOSTTY], bundles=["app.hylla.test.nofocus"])
check("watch FIRES: a poll that could not read the front is a failure, not a pass",
      focus.failed(v) and v["errors"], str(v))

v, _ = run_watch([BARE, LANE], bundles=["app.hylla.test.nofocus"], gone=[4242])
check("watch: the front app QUIT and macOS handed the lane the front: a note, not a failure",
      not focus.failed(v) and any("exited" in n for n in v["notes"]), str(v))

v, _ = run_watch([BARE, LANE], bundles=["app.hylla.test.nofocus"])
check("watch FIRES: the same change while the previous front app still runs",
      focus.failed(v), str(v))

v, _ = run_watch([GHOSTTY, HUB], bundles=focus.SIM_VIEWERS)
check("watch FIRES: the simulator viewer (Device Hub) taking the front", focus.failed(v), str(v))

fake = FakeFront([GHOSTTY, GHOSTTY, LANE])
w = focus.Watch(["app.hylla.test.nofocus"], runner=fake, interval=0.01,
                alive=lambda pid: True, environ={}).start()
import time  # noqa: E402
deadline = time.monotonic() + 5
while len([c for c in fake.calls if c == ["lsappinfo", "front"]]) < 4 and time.monotonic() < deadline:
    time.sleep(0.01)
v = w.stop()
check("watch: the polling thread sees a change made while the caller sleeps", focus.failed(v),
      str(v))

# ---------------------------------------------------------------- parking through the declared hook

LANE_ID = "app.hylla.test.nopills"
LANE_PID = 94376
BG_ID = "app.hylla.test.bg-52311"
BG_PID = 95001
OTHER_ID = "app.hylla.test.other"
OTHER_PID = 95002
PARKED = "P"

# The machine's window manager sits behind the hook, outside this repository, so the hook is the
# true boundary and the stand-in is a real executable behind it: it keeps each pid's windows in
# state.json, parks each on PARKED, says each move, and logs every call it is given.
#
# Its query form answers from state["spaces"], one entry per query, then the last: a workspace
# name ("S", or "S@Q" for a parking workspace other than state["parking"]), "-" for no window
# manager, "!" for a failure, "raw:<text>" for an answer printed as it is. No "spaces": no window
# manager. state["old"] answers the query as a hook that predates it does, with that exit and
# nothing printed. Queries are logged apart from park calls, to queries.log.
HOOK_SRC = '''import json, os, sys, time
d = os.path.dirname(os.path.abspath(__file__))
path = os.path.join(d, "state.json")
with open(path) as fh:
    state = json.load(fh)
if sys.argv[1:] == ["workspace"]:
    with open(os.path.join(d, "queries.log"), "a") as fh:
        fh.write("workspace\\n")
    time.sleep(state.get("sleep", 0))
    if "old" in state:
        sys.exit(state["old"])
    spaces = state.get("spaces") or ["-"]
    item = spaces.pop(0) if len(spaces) > 1 else spaces[0]
    with open(path, "w") as fh:
        json.dump(state, fh)
    if item == "-":
        print("no window manager runs here")
        sys.exit(69)
    if item == "!":
        print("cannot reach the window manager", file=sys.stderr)
        sys.exit(1)
    if item.startswith("raw:"):
        sys.stdout.write(item[4:])
        sys.exit(0)
    name, _, parking = item.partition("@")
    print(f"focused {name}")
    print(f"parking {parking or state.get('parking', 'P')}")
    sys.exit(0)
with open(os.path.join(d, "calls.log"), "a") as fh:
    fh.write(" ".join(sys.argv[1:]) + "\\n")
state["calls"] = state.get("calls", 0) + 1
time.sleep(state.get("sleep", 0))
pid = sys.argv[1]
if pid in state.get("fail", []):
    print("cannot reach the window manager", file=sys.stderr)
    sys.exit(1)
shown = state["calls"] > state.get("no_window_calls", 0)
wins = state["windows"].get(pid, []) if shown else []
for w in wins:
    if w[1] != "P":
        print(f"moved window {w[0]} from {w[1]} to P")
        w[1] = "P"
        # The window manager places it back where it was, as it does when the app activates.
        if state.get("bounce", 0) > 0:
            state["bounce"] -= 1
            w[1] = "S"
with open(path, "w") as fh:
    json.dump(state, fh)
sys.exit(0 if wins else 75)
'''
HOOK_DIRS = []


class Hook:
    """The stand-in hook in a folder of its own, declared through `env()`."""

    def __init__(self, windows=None, **state):
        self.dir = tempfile.mkdtemp(prefix="focus-hook-")
        HOOK_DIRS.append(self.dir)
        self.path = os.path.join(self.dir, "park-test-window")
        with open(self.path, "w", encoding="utf-8") as fh:
            fh.write(f"#!{sys.executable} -B\n{HOOK_SRC}")
        os.chmod(self.path, 0o755)
        self._save({"windows": {str(p): [list(w) for w in ws]
                                for p, ws in (windows or {}).items()}, **state})

    def _file(self):
        return os.path.join(self.dir, "state.json")

    def _save(self, state):
        with open(self._file(), "w", encoding="utf-8") as fh:
            json.dump(state, fh)

    def _load(self):
        with open(self._file(), encoding="utf-8") as fh:
            return json.load(fh)

    def env(self):
        return {focus.PARK_HOOK_VAR: self.path}

    def calls(self, log="calls.log"):
        log = os.path.join(self.dir, log)
        if not os.path.exists(log):
            return []
        with open(log, encoding="utf-8") as fh:
            return [line.split() for line in fh if line.strip()]

    def queries(self):
        return len(self.calls("queries.log"))

    def ws(self, pid, window):
        return {w: ws for w, ws in self._load()["windows"].get(str(pid), [])}.get(window)

    def open(self, pid, window, ws="S"):
        """The app opens another window, which the window manager places on `ws`."""
        state = self._load()
        state["windows"].setdefault(str(pid), []).append([window, ws])
        self._save(state)


def do_park(hook, wait_s=focus.PARK_WAIT_S, alive=lambda: True):
    """park on a fake clock. LANE_PID is no process on this host, so its life is given."""
    ticks = iter(range(0, 1000))
    return attempt(lambda: focus.park(LANE_PID, LANE_ID, sleep=lambda s: None,
                                      clock=ticks.__next__, wait_s=wait_s,
                                      environ=hook.env() if hook else {}, alive=alive))


def dead_pid():
    """The pid of a process that has run and been reaped: a launch that ended on its own."""
    import subprocess
    p = subprocess.Popen([sys.executable, "-c", "pass"])
    p.wait()
    return p.pid


got, err = do_park(None)
check("park: no hook declared parks nothing and says so",
      err is None and focus.PARK_HOOK_VAR in got and "nothing to park" in got, f"{got} {err}")

hook = Hook({LANE_PID: [(15195, "S")], 98446: [(14777, "S")]})
got, err = do_park(hook)
check("park: the hook is given the app's pid and bundle id, and only that app's window moves",
      err is None and hook.calls() == [[str(LANE_PID), LANE_ID]] * 2
      and hook.ws(LANE_PID, 15195) == PARKED and hook.ws(98446, 14777) == "S",
      f"{got} {err} {hook.calls()}")
check("park: what the hook did is said", "moved window 15195 from S to P" in (got or ""), str(got))

hook = Hook({LANE_PID: [(15195, "S")]}, no_window_calls=3)
got, err = do_park(hook)
check("park: waits for a window that appears after launch, then confirms it",
      err is None and len(hook.calls()) == 5 and hook.ws(LANE_PID, 15195) == PARKED,
      f"{got} {err} {hook.calls()}")

hook = Hook({98446: [(14777, "S")]})
got, err = do_park(hook, wait_s=5)
check("park FIRES: an app the hook never finds a window of is a failure, not a pass",
      isinstance(err, focus.FocusError) and "no window" in str(err), f"{got} {err}")
# The failure carries what tells "slow under load" from "never showed one" (card 495c8c64).
check("park: no window says how often the hook was asked and the load at the deadline",
      re.search(r"\d+s waited in all, asked \d+ times; load1 [\d.]+ at the deadline", str(err)),
      f"{err}")


# A lane window measured under load arrived well after 30 s: one 40 s late is slow, not missing.
hook = Hook({LANE_PID: [(15195, "S")]}, no_window_calls=40)
got, err = do_park(hook)
check("park: a window that first appears 40 s after launch is parked within the default wait",
      err is None and hook.ws(LANE_PID, 15195) == PARKED, f"{got} {err}")

hook = Hook({98446: [(14777, "S")]})
got, err = do_park(hook)
check("park FIRES: a window that never appears still fails loud at the default wait",
      isinstance(err, focus.FocusError) and "no window" in str(err)
      and f"within {focus.PARK_WAIT_S:g}s" in str(err), f"{got} {err}")
# The gate re-runs a load timeout alone (DL-600), and reads one only by its type, never its words.
check("park: a window that never came is a WaitExpired, the one park failure that is the clock's",
      isinstance(err, focus.WaitExpired), f"{type(err).__name__}: {err}")

hook = Hook({LANE_PID: [(15195, "S")]}, fail=[str(LANE_PID)])
got, err = do_park(hook)
check("park FIRES: a hook that fails is a failure, and its own words are said",
      isinstance(err, focus.FocusError) and "cannot reach the window manager" in str(err),
      f"{got} {err}")
check("park: a hook that fails is no WaitExpired", not isinstance(err, focus.WaitExpired),
      f"{type(err).__name__}: {err}")

# An app that refuses its launch exits within seconds. A park that kept asking about its dead pid
# for the whole wait would blame a window that never existed. This call names no `alive`, so the
# park reads the pid's life itself, as a real launch does.
gone = dead_pid()
hook = Hook({98446: [(14777, "S")]})
ticks = iter(range(0, 1000))
got, err = attempt(lambda: focus.park(gone, LANE_ID, sleep=lambda s: None, clock=ticks.__next__,
                                      environ=hook.env()))
check("park FIRES: an app that exited before it showed a window is said to have EXITED, at once",
      isinstance(err, focus.FocusError) and "exited" in str(err) and "no window" not in str(err)
      and len(hook.calls()) <= 1, f"{got} {err} calls={len(hook.calls())}")
check("park: an app that exited is no WaitExpired", not isinstance(err, focus.WaitExpired),
      f"{type(err).__name__}: {err}")

life = iter([True, True, False])
got, err = do_park(Hook({98446: [(14777, "S")]}), alive=lambda: next(life))
check("park FIRES: an app that exits while park waits for its window is said to have exited",
      isinstance(err, focus.FocusError) and "exited" in str(err), f"{got} {err}")

# A call that moved a window only ASKED the window manager to move it. Here the window manager
# places it back once, as it does when the app activates; only a later call that finds nothing to
# move confirms the park. A live pid (this test's own) so the park reads a running app untold.
me = os.getpid()
hook = Hook({me: [(15195, "S")]}, bounce=1)
ticks = iter(range(0, 1000))
got, err = attempt(lambda: focus.park(me, LANE_ID, sleep=lambda s: None, clock=ticks.__next__,
                                      environ=hook.env()))
check("park FIRES: never says done while the window is back where the developer works",
      err is None and hook.ws(me, 15195) == PARKED and len(hook.calls()) == 3
      and "confirmed" in (got or ""), f"{got} {err} ws={hook.ws(me, 15195)} {hook.calls()}")

hook = Hook({me: [(15195, "S")]}, bounce=10_000)
ticks = iter(range(0, 1000))
got, err = attempt(lambda: focus.park(me, LANE_ID, sleep=lambda s: None, clock=ticks.__next__,
                                      wait_s=5, environ=hook.env()))
check("park FIRES: a window the window manager keeps placing back is a loud unconfirmed park",
      isinstance(err, focus.FocusError) and "not confirmed" in str(err), f"{got} {err}")

hook = Hook({LANE_PID: [(15195, PARKED)]})
got, err = do_park(hook)
check("park: a window already parked (by a window-manager rule) is confirmed by one call",
      err is None and len(hook.calls()) == 1 and "confirmed" in got, f"{got} {err}")

noexec = Hook()
os.chmod(noexec.path, 0o644)
for declared, why in (("park-test-window", "a relative path"),
                      (os.path.join(noexec.dir, "missing"), "a file that does not exist"),
                      (noexec.dir, "a folder"), (noexec.path, "a file that cannot run")):
    got, err = attempt(lambda: focus.park(LANE_PID, LANE_ID, sleep=lambda s: None,
                                          environ={focus.PARK_HOOK_VAR: declared}))
    check(f"park FIRES: a hook declared as {why} is an error, never 'none declared'",
          isinstance(err, focus.FocusError) and focus.PARK_HOOK_VAR in str(err), f"{got} {err}")

hook = Hook({LANE_PID: [(15195, "S")]}, sleep=5)
started = time.monotonic()
code, lines, why = focus.call_hook(hook.path, LANE_PID, LANE_ID, timeout=0.5)
check("park FIRES: a hook that runs past its timeout is a failure, and the wait is bounded",
      why is not None and "ran past" in why and time.monotonic() - started < 4, f"{code} {why}")

# ---------------------------------------------------------------- the screen, through the hook's query

for out, want in (("focused S\nparking P\n", ("S", "P", None)),
                  ("parking P\nfocused S\n", ("S", "P", None)),
                  ("focused 1 Main\nparking P\n", ("1 Main", "P", None))):
    got, err = attempt(lambda: focus.read_query("/h", 0, out, ""))
    check(f"query: reads {out!r}", got == want, f"{got} {err}")
got, err = attempt(lambda: focus.read_query("/h", focus.HOOK_NO_MANAGER, "none here\n", ""))
check("query: the hook's no-window-manager exit is 'nothing to watch', with its words",
      err is None and got[:2] == (None, None) and "none here" in got[2], f"{got} {err}")
for code, out, why in ((0, "", "a hook that predates the query, on a host with no manager"),
                       (focus.HOOK_NO_WINDOW, "", "a hook that predates the query"),
                       (1, "focused S\nparking P\n", "a failing exit"),
                       (0, "focused S\n", "no parking line"),
                       (0, "focused S\nfocused T\n", "a key twice"),
                       (0, "focused S\nparking P\nparking Q\n", "an extra line"),
                       (0, "S\nP\n", "lines without keys")):
    got, err = attempt(lambda: focus.read_query("/h", code, out, "boom"))
    check(f"query FIRES: {why} raises, never reads as 'no window manager'",
          isinstance(err, focus.FocusError) and "/h workspace" in str(err), f"{got} {err}")
_, err = attempt(lambda: focus.read_query("/h", 0, "", ""))
check("query: the error for a hook that predates the query says so",
      err is not None and "predates" in str(err), repr(err))

hook = Hook(spaces=["S"], sleep=5)
started = time.monotonic()
_, err = attempt(lambda: focus.query_hook(hook.path, timeout=0.5))
check("query FIRES: a query that runs past its timeout is a failure, and the wait is bounded",
      isinstance(err, focus.FocusError) and "ran past" in str(err)
      and time.monotonic() - started < 4, repr(err))

got, err = attempt(lambda: focus.workspaces({}))
check("query: no hook declared is 'nothing to watch', naming the variable",
      err is None and got[:2] == (None, None) and focus.PARK_HOOK_VAR in got[2], f"{got} {err}")
_, err = attempt(lambda: focus.workspaces({focus.PARK_HOOK_VAR: noexec.path}))
check("query FIRES: a declared hook that cannot run raises, never 'nothing to watch'",
      isinstance(err, focus.FocusError) and focus.PARK_HOOK_VAR in str(err), repr(err))


def run_spaces(spaces, front=(GHOSTTY,), **state):
    """A watch over a steady front app, its workspace read through a stand-in hook answering
    `spaces`, one per poll (HOOK_SRC says what each entry means)."""
    hook = Hook(spaces=list(spaces), **state)
    w = focus.Watch(["app.hylla.test.nofocus"], runner=FakeFront(list(front)),
                    clock=iter(range(1000)).__next__, alive=lambda pid: True, environ=hook.env())
    for _ in spaces:
        w.poll()
    return w.verdict()


v = run_spaces(["S", "S", "P", "P"])
check("watch FIRES: the screen moved to the parking workspace while the front app stayed his own",
      focus.failed(v) and v["moved"] == [(3, "S", "P")] and not v["took"], str(v))
check("watch: the move is named with its time and both workspaces, and says to stop",
      "SCREEN MOVED TO THE PARKING WORKSPACE at +3s" in focus.describe(v)
      and "S -> P" in focus.describe(v) and not focus.describe(v).startswith("ok"),
      focus.describe(v))
v = run_spaces(["S", "P", "S"])
check("watch FIRES: a move to the parking workspace and back fails once, for the move there",
      focus.failed(v) and [m[1:] for m in v["moved"]] == [("S", "P")]
      and any("P -> S" in n and "not counted" in n for n in v["notes"]), str(v))
v = run_spaces(["S", "T", "A", "S"])
check("watch HOLDS: the developer's own switches between other workspaces are noted, not failed",
      not focus.failed(v) and not v["moved"]
      and sum("not to the parking workspace P" in n for n in v["notes"]) == 3, str(v))
check("watch: the ok line names the parking workspace and the path the screen took",
      focus.describe(v).startswith("ok") and "parking workspace P: S -> T -> A -> S"
      in focus.describe(v), focus.describe(v))
v = run_spaces(["P", "P"])
check("watch HOLDS: a watch that begins on the parking workspace has made no move",
      not focus.failed(v), str(v))
v = run_spaces(["S", "S", "S"])
check("watch HOLDS: the focused workspace never changing is a pass, and the ok line says where",
      not focus.failed(v) and "parking workspace P: S" in focus.describe(v), focus.describe(v))
v = run_spaces(["S", "raw:focused P\n"])
check("watch FIRES: an answer with no parking workspace is an error, never a pass",
      focus.failed(v) and any("parking <name>" in e for _, e in v["errors"]), str(v))
v = run_spaces(["S", "S@Q", "Q@Q"])
check("watch FIRES: a parking workspace that changes mid-watch is an error",
      focus.failed(v) and any("changed mid-watch" in e for _, e in v["errors"]), str(v))
v = run_spaces(["-", "-"])
check("watch: no window manager on this host is a pass that SAYS the workspace was not watched",
      not focus.failed(v) and any("NOT WATCHED" in n and "no window manager" in n
                                  for n in v["notes"])
      and "NOT WATCHED" in focus.describe(v), focus.describe(v))
v = run_spaces(["S", "-"])
check("watch FIRES: the window manager gone mid-watch is an error, not a quiet stop",
      focus.failed(v) and v["errors"] and "mid-watch" in v["errors"][0][1], str(v))
v = run_spaces(["S", "!", "S"])
check("watch FIRES: a workspace read that failed is an error, with the hook's words",
      focus.failed(v) and any("cannot reach the window manager" in e for _, e in v["errors"]),
      str(v))
for old in (0, focus.HOOK_NO_WINDOW):
    v = run_spaces(["S", "S"], old=old)
    check(f"watch FIRES: a hook that predates the query (exit {old}) is an error, never "
          "'not watched'", focus.failed(v) and not any("NOT WATCHED" in n for n in v["notes"])
          and any("predates" in e for _, e in v["errors"]), str(v))
v, _ = run_watch([GHOSTTY, GHOSTTY], bundles=["app.hylla.test.nofocus"])
check("watch: no hook declared is a pass that SAYS the workspace was not watched, and why",
      not focus.failed(v) and any("NOT WATCHED" in n and focus.PARK_HOOK_VAR in n
                                  for n in v["notes"]), str(v))
hook = Hook(spaces=["S", "S", "P"])
saved_hook = os.environ.get(focus.PARK_HOOK_VAR)
os.environ[focus.PARK_HOOK_VAR] = hook.path
try:
    w = focus.Watch(["app.hylla.test.nofocus"], runner=FakeFront([GHOSTTY]),
                    clock=iter(range(1000)).__next__, alive=lambda pid: True)
    for _ in range(3):
        w.poll()
finally:
    if saved_hook is None:
        os.environ.pop(focus.PARK_HOOK_VAR)
    else:
        os.environ[focus.PARK_HOOK_VAR] = saved_hook
v = w.verdict()
check("watch FIRES: a Watch given no environ asks the hook this process declares",
      focus.failed(v) and v["moved"] == [(3, "S", "P")] and hook.queries() == 3,
      f"{v} queries={hook.queries()}")

# ---------------------------------------------------------------- keeping later windows parked

def app_record(n, bundle, pid):
    """One app's record in `lsappinfo list`, laid out as macOS 27.0.1 prints it on this host."""
    name = bundle or "universalaccessd"
    ident = f'"{bundle}"' if bundle else "[ NULL ] "
    return (f' {n}) "{name}" ASN:0x0-0x{n:x}0{n:x}: \n    bundleID={ident}\n'
            f'    bundle path="/x/{name}.app"\n'
            f'    executable path="/x/{name}.app/Contents/MacOS/{name}"\n'
            f"    pid = {pid} token=[sess=100016 pid={pid} uid:501,501,501 g:20,20 pV:2266] "
            'type="Foreground" flavor=3 Version="1" fileType="APPL" creator="????" Arch=ARM64 \n'
            "    coalition: 708\n"
            "    checkin time = 2026/10/04 09:42:12 ( 3 days, 8 hours, 42 minutes, 42.9544 "
            "seconds ago )\n")


# The developer's own Hylla and Terax, an app with no bundle id, and ids that only LOOK like a test
# app's (another vendor's, or the developer's), beside one lane app.
DEV_APPS = {98446: "app.hylla", 62377: "app.crynta.terax", 964: None, 25500: "app.hylla.test",
            25501: "app.hylla.testing.x", 25502: "com.vendor.app.hylla.test.x",
            LANE_PID: LANE_ID}
# Every app's windows sit where the developer works, except the lane app's main window.
DEV_WINDOWS = {98446: [(14777, "S")], 62377: [(25178, "S")], 25500: [(25500, "S")],
               25501: [(25501, "S")], 25502: [(25502, "S")], LANE_PID: [(25465, PARKED)],
               BG_PID: [(26001, "S")], OTHER_PID: [(26002, "B")]}


class FakeApps:
    """`lsappinfo list` over a table of running apps. `opens` maps a list call's number to apps
    started just before it; `windows_at` to windows an app opens just before it; `fail_lists` are
    list calls LaunchServices refuses."""

    def __init__(self, hook, opens=None, windows_at=None, fail_lists=()):
        self.hook, self.apps, self.calls, self.lists = hook, dict(DEV_APPS), [], 0
        self.opens, self.windows_at = opens or {}, windows_at or {}
        self.fail_lists = set(fail_lists)

    def __call__(self, argv):
        self.calls.append(list(argv))
        if argv != ["lsappinfo", "list"]:
            return unexpected(argv)
        self.lists += 1
        self.apps.update(self.opens.get(self.lists, {}))
        for pid, window in self.windows_at.get(self.lists, []):
            self.hook.open(pid, window)
        if self.lists in self.fail_lists:
            return (1, "", "lsappinfo: kLSServerCommunicationErr")
        return (0, "".join(app_record(n, b, p) for n, (p, b) in
                           enumerate(self.apps.items(), start=1)), "")


def run_keep(hook, fake, polls=6, alive_s=0.0):
    """keep_parked for `polls` sweeps on a fake clock, the app alive throughout, then gone."""
    said, clock, asked = [], [0.0], [0]

    def alive():
        asked[0] += 1
        return clock[0] < polls * focus.PARK_POLL_S

    def sleep(s):
        clock[0] += s
    got, err = attempt(lambda: focus.keep_parked(
        alive, hook.path, fake, lambda m, **kw: said.append(m), sleep=sleep,
        clock=lambda: clock[0], alive_s=alive_s))
    return got, err, said, asked[0]


def called_pids(hook):
    return {int(pid) for pid, _ in hook.calls()}


# The defect, reproduced: park acts on what exists at launch; Settings opened later stays on S.
hook = Hook({LANE_PID: [(25465, "S")]})
do_park(hook)
hook.open(LANE_PID, 25602)
check("park alone FIRES: a window the app opens after park is left where the developer works",
      hook.ws(LANE_PID, 25602) == "S" and hook.ws(LANE_PID, 25465) == PARKED, str(hook.calls()))

hook = Hook(DEV_WINDOWS)
fake = FakeApps(hook, windows_at={3: [(LANE_PID, 25602)]})
got, err, said, _ = run_keep(hook, fake)
check("keep: a Settings window the lane app opens later is parked",
      err is None and got == 1 and hook.ws(LANE_PID, 25602) == PARKED, f"{got} {err} {said}")
check("keep: each thing the hook did is logged with the app's pid and bundle id",
      any(f"pid {LANE_PID} ({LANE_ID}): moved window 25602 from S to P" in s for s in said),
      str(said))
check("keep: the developer's own apps, and ids that only look like a test app's, are never given "
      "to the hook", called_pids(hook) == {LANE_PID}
      and all(hook.ws(p, w) == "S" for p, w in ((98446, 14777), (62377, 25178), (25500, 25500),
                                                 (25501, 25501), (25502, 25502))),
      str(hook.calls()))
check("keep: the hook is given each test app's pid and its bundle id",
      all(c == [str(LANE_PID), LANE_ID] for c in hook.calls()) and hook.calls(), str(hook.calls()))

hook = Hook(DEV_WINDOWS)
got, err, said, _ = run_keep(hook, FakeApps(hook, opens={2: {BG_PID: BG_ID}}))
check("keep: a Tauri suite's background launch (app.hylla.test.bg-<port>) is parked too",
      err is None and hook.ws(BG_PID, 26001) == PARKED, f"{got} {err} {said}")

hook = Hook({**DEV_WINDOWS, LANE_PID: [(25465, PARKED), (25602, "S")]})
got, err, said, _ = run_keep(hook, FakeApps(hook), polls=1)
check("keep: a window already outside when the watcher starts is parked on its first sweep",
      err is None and got == 1 and hook.ws(LANE_PID, 25602) == PARKED, f"{got} {err} {said}")

hook = Hook(DEV_WINDOWS)
got, err, said, _ = run_keep(hook, FakeApps(hook, opens={4: {OTHER_PID: OTHER_ID}}))
check("keep: ANOTHER lane's test app is parked too",
      err is None and hook.ws(OTHER_PID, 26002) == PARKED, f"{got} {err} {said}")

hook = Hook(DEV_WINDOWS, fail=[str(BG_PID)])
fake = FakeApps(hook, opens={2: {BG_PID: BG_ID}}, windows_at={5: [(LANE_PID, 25603)]})
got, err, said, _ = run_keep(hook, fake, polls=8)
failures = [s for s in said if f"NOT PARKED: pid {BG_PID}" in s]
check("keep FIRES: a hook call that fails is said loudly, once, and other apps are still parked",
      err is None and len(failures) == 1 and "cannot reach the window manager" in failures[0]
      and hook.ws(LANE_PID, 25603) == PARKED, f"{err} {said}")

hook = Hook(DEV_WINDOWS)
fake = FakeApps(hook, fail_lists={1, 2, 3}, windows_at={2: [(LANE_PID, 25602)]})
got, err, said, _ = run_keep(hook, fake)
refusals = [s for s in said if "NOT PARKED" in s]
check("keep FIRES: LaunchServices refusing the list is said loudly, once, and the watch goes on",
      err is None and len(refusals) == 1 and any("recovered" in s for s in said)
      and hook.ws(LANE_PID, 25602) == PARKED, f"{err} {said}")

no_pid = app_record(1, LANE_ID, LANE_PID).replace(f"    pid = {LANE_PID} ", "    ")
_, err = attempt(lambda: focus.running_test_apps(lambda a: (0, no_pid, "")))
check("keep: a test app whose pid cannot be read raises inside a sweep, never guesses",
      isinstance(err, focus.FocusError), repr(err))
got, err = attempt(lambda: focus.running_test_apps(FakeApps(None)))
check("keep: reads this host's `lsappinfo list` records: the test app and nothing else",
      err is None and got == {LANE_PID: LANE_ID}, f"{got} {err}")
parked_ids = ("app.hylla.test.slot1", "app.hylla.test.bg-x-1", "app.hylla.test.slot1.extra",
              "io.hylla.mobile.test.x")
never_ids = ("app.hylla", "app.hylla.dev", "io.hylla.mobile", "io.hylla.mobile.dev",
             "app.hylla.testfoo", "app.hylla.test.", "app.hylla.test..x")
check("keep: every test identity a suite launches is parked, the developer's apps never",
      all(focus.TEST_APP_ID.fullmatch(i) for i in parked_ids)
      and not any(focus.TEST_APP_ID.fullmatch(i) for i in never_ids),
      str([(i, bool(focus.TEST_APP_ID.fullmatch(i))) for i in parked_ids + never_ids]))

hook = Hook(DEV_WINDOWS)
fake = FakeApps(hook)
got, err, said, asked = run_keep(hook, fake, polls=12, alive_s=1.0)
check("keep: ends when what it serves ends, asking about that at most once a second",
      err is None and got == 0 and 3 <= asked <= 5 and fake.lists == 12,
      f"{got} {err} asked={asked} lists={fake.lists}")



def keep_with_spaces(spaces, **state):
    """keep_parked over a quiet lane, its hook's query answering `spaces`, one per sweep."""
    hook = Hook(DEV_WINDOWS, spaces=list(spaces), **state)
    said, clock = [], [0.0]
    got, err = attempt(lambda: focus.keep_parked(
        lambda: clock[0] < len(spaces) * focus.PARK_POLL_S, hook.path, FakeApps(hook),
        lambda m, **kw: said.append(m), sleep=lambda s: clock.__setitem__(0, clock[0] + s),
        clock=lambda: clock[0], alive_s=0.0))
    return got, err, said, hook


got, err, said, _ = keep_with_spaces(["S", "S", "P", "P"])
moved = [s for s in said if "SCREEN MOVED TO THE PARKING WORKSPACE" in s]
check("keep FIRES: a move to the parking workspace is said loudly, once, with both names",
      err is None and len(moved) == 1 and "S -> P" in moved[0], f"{err} {said}")
got, err, said, _ = keep_with_spaces(["S", "T", "S"])
check("keep: the developer's own switches are said quietly, never as a move to the parking one",
      err is None and not any("SCREEN MOVED" in s for s in said)
      and sum("not to the parking workspace P" in s for s in said) == 2, str(said))
got, err, said, _ = keep_with_spaces(["S", "raw:focused P\n", "raw:focused P\n", "S"])
check("keep FIRES: an answer with no parking workspace is said loudly once, and the watch goes on",
      err is None and sum("WORKSPACE UNREADABLE" in s and "parking <name>" in s
                          for s in said) == 1
      and not any("SCREEN MOVED" in s for s in said), str(said))
got, err, said, _ = keep_with_spaces(["S", "S", "S"])
check("keep HOLDS: a workspace that never changes says nothing about it",
      err is None and not any("SCREEN MOVED" in s or "WORKSPACE" in s for s in said), str(said))
got, err, said, hook = keep_with_spaces(["-", "-", "-"])
check("keep: no window manager is said once, and never asked again",
      err is None and sum("not watched" in s for s in said) == 1 and hook.queries() == 1,
      f"{said} queries={hook.queries()}")
got, err, said, _ = keep_with_spaces(["S", "!", "!", "!", "S"])
check("keep FIRES: an unreadable workspace is said loudly, once per outage, and the watch goes on",
      err is None and sum("WORKSPACE UNREADABLE" in s for s in said) == 1
      and not any("SCREEN MOVED" in s for s in said), str(said))
got, err, said, _ = keep_with_spaces(["S", "S"], old=focus.HOOK_NO_WINDOW)
check("keep FIRES: a hook that predates the query is said loudly, never as 'not watched'",
      err is None and any("WORKSPACE UNREADABLE" in s and "predates" in s for s in said)
      and not any("not watched" in s for s in said), str(said))


# A first window later than the park's wait: the park fails loudly while the app still runs, and
# the lane's watcher, which outlives it, parks the window when it comes.
hook = Hook({LANE_PID: [(15195, "S")]}, no_window_calls=10_000)
got, err = do_park(hook, wait_s=5)
late_fail = isinstance(err, focus.FocusError) and "no window" in str(err)
state = hook._load()
state["no_window_calls"] = 0
hook._save(state)
clock, said = [0.0], []
got, err = attempt(lambda: focus.keep_parked(
    lambda: clock[0] < 1.0, hook.path, FakeApps(hook), lambda m, **kw: said.append(m),
    sleep=lambda s: clock.__setitem__(0, clock[0] + s), clock=lambda: clock[0], alive_s=0.0))
check("park + keep: a first window later than the park's wait fails the park loudly, and the "
      "watcher parks it when it comes", late_fail and err is None
      and hook.ws(LANE_PID, 15195) == PARKED, f"{late_fail} {got} {err} {said}")


def run_watch_parked(environ, alive_for=2):
    """watch_parked over FakeApps, alive for `alive_for` checks."""
    said, ticks = [], iter(range(10_000))
    fake = FakeApps(None)
    got, err = attempt(lambda: focus.watch_parked(
        lambda: next(ticks) < alive_for, "pid 1234", runner=fake, environ=environ,
        say=lambda m, **kw: said.append(m), sleep=lambda s: None, alive_s=0.0))
    return got, err, said, fake


hook = Hook(DEV_WINDOWS)
got, err, said, fake = run_watch_parked(hook.env())
check("watcher: says what it calls and how often, and returns when what it serves ends",
      err is None and "ended" in (got or "") and any(
          hook.path in s and f"every {focus.PARK_POLL_S:g}s" in s for s in said)
      and fake.lists >= 1, f"{got} {err} {said}")

got, err, said, fake = run_watch_parked({})
check("watcher: no hook declared lists nothing, calls nothing, and says so once",
      err is None and "nothing to keep parked" in (got or "") and not fake.calls and not said,
      f"{got} {err} {said}")

got, err, said, fake = run_watch_parked({focus.PARK_HOOK_VAR: noexec.path})
check("watcher FIRES: a declared hook that cannot run is a failure, not a silent watcher",
      isinstance(err, focus.FocusError) and not fake.calls, repr(err))

for d in HOOK_DIRS:
    shutil.rmtree(d, ignore_errors=True)

check("watcher: polls at most every 0.25 s", focus.PARK_POLL_S <= 0.25, str(focus.PARK_POLL_S))

for argv, why in ((["keep-parked"], "names neither a lane nor a pid"),
                  (["keep-parked", "--job", "x", "--pid", "1"], "names both"),
                  (["keep-parked", "--job", "Not_A_Job"], "names an invalid lane")):
    try:
        focus.main(argv)
        err = None
    except SystemExit as e:  # argparse's refusal
        err = e if e.code else None
    except Exception as e:  # noqa: BLE001 - the check asserts a refusal of any kind
        err = e
    check(f"keep-parked REFUSES a call that {why}", err is not None, repr(err))

got, err = attempt(lambda: focus.parker_argv("parkwin", "/r"))
check("spawn_parker: the watcher serves the lane, under the lane's own scratch root",
      got[-5:] == ["keep-parked", "--job", "parkwin", "--root", "/r"], str(got))

# ---------------------------------------------------------------- a test app quits with its owner
import subprocess  # noqa: E402
import threading  # noqa: E402


def run_owned(pid, owner_for, app_for=10_000, apps=None):
    """quit_with_owner over FakeApps on fake identities: the owner lives for `owner_for` checks,
    the app for `app_for`. Returns (result, error, the pids it was asked to stop)."""
    fake = FakeApps(None)
    fake.apps.update(apps or {})
    ticks, stopped = {"owner": 0, "app": 0}, []

    def owner_alive():
        ticks["owner"] += 1
        return ticks["owner"] <= owner_for

    def identity(p):
        ticks["app"] += 1
        return ("start", "exe") if ticks["app"] <= app_for else None

    def stop(p, ident):
        stopped.append(p)
        return {"killed": [p], "gone": [], "kept": [], "failed": []}
    got, err = attempt(lambda: focus.quit_with_owner(
        pid, owner_alive, runner=fake, sleep=lambda s: None, identity=identity, stop=stop))
    return got, err, stopped


got, err, stopped = run_owned(LANE_PID, owner_for=3)
check("owner FIRES: a test app whose owner ends is quit",
      err is None and stopped == [LANE_PID] and "quit" in (got or ""), f"{got} {err} {stopped}")
got, err, stopped = run_owned(LANE_PID, owner_for=10_000, app_for=4)
check("owner HOLDS: a test app whose owner lives is never quit; the watch ends with the app",
      err is None and not stopped and "ended" in (got or ""), f"{got} {err} {stopped}")
got, err, stopped = run_owned(LANE_PID, owner_for=0)
check("owner FIRES: an owner already gone when the watch starts quits the app at once",
      err is None and stopped == [LANE_PID], f"{got} {err} {stopped}")
for pid, ident in ((98446, "app.hylla"), (777, "app.hylla.dev"), (25500, "app.hylla.test"),
                   (964, None)):
    got, err, stopped = run_owned(pid, owner_for=0, apps={777: "app.hylla.dev"})
    check(f"owner NEVER touches {ident or 'an app with no bundle id'}, even with its owner gone",
          isinstance(err, focus.FocusError) and not stopped, f"{got} {err} {stopped}")


def real_owned(bundle):
    """quit_with_owner on two real processes: an `app` LaunchServices lists as `bundle`, and its
    owner, ended mid-watch. Returns (app still alive, result, error)."""
    app = subprocess.Popen(["/bin/sleep", "300"])
    owner = subprocess.Popen(["/bin/sleep", "300"])
    out = {}
    lister = lambda argv: (0, app_record(1, bundle, app.pid), "")  # noqa: E731
    try:
        owner_alive = focus.same_process(owner.pid)
        t = threading.Thread(target=lambda: out.update(zip(("got", "err"), attempt(
            lambda: focus.quit_with_owner(app.pid, owner_alive, runner=lister, poll_s=0.05)))))
        t.start()
        time.sleep(0.3)
        owner.kill()
        owner.wait()
        t.join(timeout=20)
        try:
            app.wait(timeout=5)
        except subprocess.TimeoutExpired:
            pass
        return app.poll() is None, out.get("got"), out.get("err")
    finally:
        for p in (app, owner):
            p.kill()
            p.wait()


alive_after, got, err = real_owned(LANE_ID)
check("owner FIRES on real processes: the owner killed, the test app is gone within seconds",
      not alive_after and err is None, f"alive={alive_after} {got} {err}")
alive_after, got, err = real_owned("app.hylla")
check("owner NEVER on real processes: the developer's app.hylla is refused and keeps running",
      alive_after and isinstance(err, focus.FocusError), f"alive={alive_after} {got} {err}")

got, _ = attempt(lambda: focus.owner_watch_argv(4321, 99, "dock", "/r"))
check("owner: the lane's watch names the app, its owner, and the job it releases",
      (got or [])[-9:] ==["quit-with-owner", "--app", "4321", "--owner", "99", "--job", "dock",
                   "--root", "/r"], str(got))

# A recorded child is held to the executable `ps` named when it was recorded. A macOS framework
# Python's `bin/python3.x` re-executes itself as Python.app milliseconds after it starts, so a
# watch started with it read as gone before it armed, or as a reused pid at release.
for name, argv in (("owner watch", focus.owner_watch_argv(4321, 99, "dock", "/r")),
                   ("parker", focus.parker_argv("dock", "/r"))):
    child = subprocess.Popen([argv[0], "-B", "-c", "import time; time.sleep(5)"])
    try:
        time.sleep(0.5)
        now = focus.lanetest.identity(child.pid)
    finally:
        child.kill()
        child.wait()
    check(f"{name}: its interpreter keeps one executable for the child's whole life",
          now is not None and os.path.realpath(now[1]) == os.path.realpath(argv[0]),
          f"argv0={argv[0]} ps={now}")


def no_strays(job, root=None, spare=None):
    return {"killed": [], "gone": [], "sims": [], "deleted": [], "kept": [], "failed": [],
            "notes": []}


def watch_cli(watch_stops, owner_for, job="dock", newer_after=None, polls=None,
              strays=no_strays):
    """quit_with_owner_cli with the app watch, the owner check, the job's release and the newer
    watch check replaced. The watch returns at once, having called the stop or not
    (`watch_stops`); the owner lives for `owner_for` checks after it; a newer watch is recorded for
    the job once the owner has been checked `newer_after` times. Returns (exit code, error, owner
    checks made before each release); `polls`, when given, gets the total owner checks."""
    ticks, releases = {"owner": 0}, []
    saved = (focus.quit_with_owner, focus.job_stop, focus.same_process, focus.ALIVE_POLL_S,
             getattr(focus, "superseded", None), focus.lanetest.stop_strays)
    focus.lanetest.stop_strays = strays
    focus.superseded = lambda j, root=None: (newer_after is not None
                                             and ticks["owner"] >= newer_after)

    def owner_alive():
        ticks["owner"] += 1
        return ticks["owner"] <= owner_for

    def watch(pid, alive, stop=None, ready=None, **kw):
        if ready:
            ready()
        if watch_stops:
            stop(pid, ("s", "e"))
            return "quit"
        return "ended"

    def job_stop(job, root=None, leftovers=False):
        return lambda pid, ident: releases.append(ticks["owner"]) or {
            "killed": [], "gone": [], "sims": [], "deleted": [], "kept": [], "failed": [],
            "notes": []}
    focus.quit_with_owner, focus.job_stop = watch, job_stop
    focus.same_process, focus.ALIVE_POLL_S = (lambda p: owner_alive), 0.0
    try:
        with open(os.devnull, "w") as null:
            saved_out, sys.stdout = sys.stdout, null
            try:
                got, err = attempt(lambda: focus.quit_with_owner_cli(LANE_PID, 99, job, "/r"))
            finally:
                sys.stdout = saved_out
    finally:
        (focus.quit_with_owner, focus.job_stop, focus.same_process, focus.ALIVE_POLL_S,
         focus.superseded, focus.lanetest.stop_strays) = saved
    if polls is not None:
        polls.append(ticks["owner"])
    return got, err, releases


got, err, releases = watch_cli(watch_stops=False, owner_for=0)
check("owner watch: an app that already went with its owner still releases the job once",
      err is None and got == 0 and len(releases) == 1, f"{got} {err} {releases}")
got, err, releases = watch_cli(watch_stops=False, owner_for=5)
check("owner watch: an app quit while its owner lives keeps the watch on the owner, and the job "
      "(front end, daemon, slot) is released once the owner ends, never before",
      err is None and got == 0 and releases == [6], f"{got} {err} {releases}")
got, err, releases = watch_cli(watch_stops=True, owner_for=5)
check("owner watch: a job the watch already released is never released twice",
      err is None and len(releases) == 1, f"{got} {err} {releases}")
polls = []
got, err, releases = watch_cli(watch_stops=False, owner_for=10_000, job=None, polls=polls)
check("owner watch: a Tauri suite's watch (no job) ends with its app, never polls the owner after",
      err is None and got == 0 and not releases and polls == [0],
      f"{got} {err} {releases} {polls}")

# Owner A launched the job; its app was quit from the Dock; owner B relaunched the job without a
# release, so a newer watch is recorded. A's watch, its app gone, must leave B's launch alone:
# it exits without releasing, whether B's watch appears while A lives or A ends after it.
got, err, releases = watch_cli(watch_stops=False, owner_for=8, newer_after=3)
check("owner watch A/B: a watch whose app is gone exits, releasing nothing, once a newer watch is "
      "recorded for its job", err is None and got == 0 and not releases, f"{got} {err} {releases}")
polls = []
got, err, releases = watch_cli(watch_stops=False, owner_for=10_000, newer_after=3, polls=polls)
check("owner watch A/B: it exits on the newer watch while its own owner still lives",
      err is None and got == 0 and not releases and polls and polls[0] < 10_000,
      f"{got} {err} {releases} {polls}")
got, err, releases = watch_cli(watch_stops=False, owner_for=5, newer_after=None)
check("owner watch A/B: with no newer watch, it still releases the job when its owner ends",
      err is None and releases == [6], f"{got} {err} {releases}")


def strays_stopped(**kw):
    """watch_cli, recording each time the watch stops the job's strays, with the owner checks
    made by then."""
    stops = []

    def stop_strays(job, root=None, spare=None):
        stops.append(job)
        return {"killed": ["pid 7 (unrecorded, hylla-sessions)"], "gone": [], "sims": [],
                "deleted": [], "kept": [], "failed": [], "notes": []}
    got, err, releases = watch_cli(strays=stop_strays, **kw)
    return got, err, releases, stops


got, err, releases, stops = strays_stopped(watch_stops=False, owner_for=5)
check("owner watch: a lane app that ends while its owner lives takes its sessions daemon with it "
      "at once, and the job is still released when the owner ends",
      err is None and got == 0 and stops == ["dock"] and releases == [6],
      f"{got} {err} {releases} {stops}")
got, err, releases, stops = strays_stopped(watch_stops=True, owner_for=5)
check("owner watch: a job its release ends is not stopped twice", err is None and not stops,
      f"{got} {err} {releases} {stops}")
got, err, releases, stops = strays_stopped(watch_stops=False, owner_for=10_000, job=None)
check("owner watch: a Tauri suite's watch (no job) stops no lane strays",
      err is None and not stops, f"{got} {err} {releases} {stops}")
def strays_refused(job, root=None, spare=None):
    raise focus.reap.ReapError("the scratch root is refused")


got, err, releases = watch_cli(watch_stops=False, owner_for=5, strays=strays_refused)
check("owner watch: a daemon stop that fails is said and fails the exit, and the job is still "
      "released when the owner ends", err is None and got == 1 and releases == [6],
      f"{got} {err} {releases}")
got, err, releases, stops = strays_stopped(watch_stops=False, owner_for=8, newer_after=0)
check("owner watch A/B: a newer launch's daemon is never stopped by the old watch",
      err is None and not stops and not releases, f"{got} {err} {releases} {stops}")


def owner_box():
    """A throwaway scratch root, made the allowed one for the duration; returns (root, restore)."""
    keys = (focus.reap.CONFINE_VAR, focus.reap.SCRATCH_VAR, focus.reap.REQUIRE_MOUNT_VAR,
            focus.reap.SESSION_ROOT_VAR)
    saved_env = {k: os.environ.get(k) for k in keys}
    box = tempfile.mkdtemp(dir="/private/tmp", prefix="focus-owner-")
    root = os.path.join(box, "root")
    os.mkdir(root)
    os.environ[focus.reap.CONFINE_VAR] = box
    os.environ.pop(focus.reap.REQUIRE_MOUNT_VAR, None)
    os.environ.pop(focus.reap.SESSION_ROOT_VAR, None)
    with open(os.devnull, "w") as null:
        saved_err, sys.stderr = sys.stderr, null
        try:
            focus.reap.init_root(root, repo="/nonexistent-repo")
        finally:
            sys.stderr = saved_err
    os.environ[focus.reap.SCRATCH_VAR] = root

    def restore():
        for k, v in saved_env.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v
        shutil.rmtree(box, True)
    return root, restore


ROOT_O, restore_owner_box = owner_box()
owned_procs = []
try:
    def sleeper():
        p = subprocess.Popen(["/bin/sleep", "300"])
        owned_procs.append(p)
        return p

    # superseded() reads the job's records: newer means an owner recorded after this watch's own.
    me = os.getpid()
    other = sleeper()
    for job, roles in (("sup-after", [(me, "owner"), (other.pid, "owner")]),
                       ("sup-alone", [(me, "owner"), (other.pid, "app")]),
                       ("sup-before", [(other.pid, "owner"), (me, "owner")])):
        for pid, role in roles:
            focus.lanetest.record(job, pid, role, ROOT_O)
    for job, want in (("sup-after", True), ("sup-alone", False), ("sup-before", False),
                      ("sup-none", False)):
        got, err = attempt(lambda: focus.superseded(job, ROOT_O))
        check(f"superseded: {job} is {want}", err is None and got is want, f"{got} {err!r}")

    # The exact A/B sequence at the launch: A's watch (a real process recorded as `owner`) is
    # still watching A's owner when B relaunches; B's launch retires it before B's watch is
    # recorded, and B's app is untouched.
    a_watch, b_app = sleeper(), sleeper()
    focus.lanetest.record("ab", a_watch.pid, "owner", ROOT_O)
    focus.lanetest.record("ab", b_app.pid, "app", ROOT_O)
    order = []

    def b_tie(job, app_pid, owner, root):
        order.append(("tie", a_watch.poll() is not None))
        return 4343
    got, err = attempt(lambda: focus.tie_or_quit("ab", b_app.pid, os.getpid(), ROOT_O, tie=b_tie))
    try:
        a_watch.wait(timeout=20)
    except subprocess.TimeoutExpired:
        pass
    check("owner watch A/B: a relaunch retires the job's earlier owner watch before it records "
          "its own, and leaves its own app running",
          err is None and got == 4343 and order == [("tie", True)] and b_app.poll() is None,
          f"{got} {err!r} {order} a_alive={a_watch.poll() is None} b_alive={b_app.poll() is None}")
finally:
    for p in owned_procs:
        p.kill()
        p.wait()
    restore_owner_box()

# The watch says it is armed only once it has checked the app and read its identity, and never
# for an app it refuses: the launcher waits for that line before it reports success.
armed = []
fake = FakeApps(None)
attempt(lambda: focus.quit_with_owner(LANE_PID, lambda: False, runner=fake, sleep=lambda s: None,
                                      identity=lambda p: ("s", "e"), stop=lambda p, i: {
                                          "killed": [p], "gone": [], "kept": [], "failed": []},
                                      ready=lambda: armed.append(True)))
check("owner ARMS: a watch over a test app says it is armed", armed == [True], str(armed))
armed = []
attempt(lambda: focus.quit_with_owner(98446, lambda: False, runner=fake, sleep=lambda s: None,
                                      identity=lambda p: ("s", "e"), ready=lambda: armed.append(1)))
check("owner ARMS NEVER for an app it refuses to watch", armed == [], str(armed))

# A slow `ps` mid-watch says nothing of the app or its owner: the watch asks again at its next
# poll, and still quits the app once its owner ends. One ps call times out, by a stand-in that
# hangs on its fourth call only (the watch's first look after reading the app's identity).
hang_box = tempfile.mkdtemp(prefix="focus-slow-ps-")
slow_ps = os.path.join(hang_box, "ps")
with open(slow_ps, "w", encoding="utf-8") as fh:
    fh.write("#!/bin/sh\nn=0\n[ -f \"$0.n\" ] && read n < \"$0.n\"\nn=$((n+1))\n"
             "echo $n > \"$0.n\"\n[ \"$n\" -eq 4 ] && exec /bin/sleep 5\nexec /bin/ps \"$@\"\n")
os.chmod(slow_ps, 0o755)
watched = subprocess.Popen(["/bin/sleep", "30"])
fake = FakeApps(None)
fake.apps[watched.pid] = "app.hylla.test.slot9"
owner_polls = []
stopped = []
saved_ps = focus.lanetest.PS, focus.lanetest.PS_TIMEOUT_S
focus.lanetest.PS, focus.lanetest.PS_TIMEOUT_S = slow_ps, 0.3
try:
    got, err = attempt(lambda: focus.quit_with_owner(
        watched.pid, lambda: owner_polls.append(1) or len(owner_polls) < 3, runner=fake,
        sleep=lambda s: None,
        stop=lambda p, i: stopped.append(p) or {"killed": [p], "gone": [], "kept": [],
                                                "failed": []}))
finally:
    focus.lanetest.PS, focus.lanetest.PS_TIMEOUT_S = saved_ps
    watched.kill()
    watched.wait()
    shutil.rmtree(hang_box)
check("owner SLOW PS: a ps that times out mid-watch is asked again, and the app is still quit "
      "when its owner ends", err is None and stopped == [watched.pid], f"{got!r} {err!r} {stopped}")

# The job's stop: its owner ended, so the whole job goes, every process but the watch itself.
seen, saved_release = {}, focus.lanetest.release
focus.lanetest.release = lambda job, root=None, **kw: seen.update(job=job, root=root, **kw) or {
    "killed": ["pid 5 (app)", "pid 6 (frontend)"], "gone": [], "sims": [], "deleted": ["/r/x"],
    "kept": [], "failed": [], "notes": []}
try:
    got, err = attempt(lambda: focus.job_stop("dock", "/r")(LANE_PID, ("s", "e")))
finally:
    focus.lanetest.release = saved_release
check("owner RELEASES THE JOB: app, front end, watcher and daemons, sparing only the watch",
      err is None and seen.get("job") == "dock" and seen.get("root") == "/r"
      and seen.get("spare") == os.getpid() and not got["failed"], f"{seen} {got} {err}")
focus.lanetest.release = lambda job, root=None, **kw: {
    "killed": [], "gone": [], "sims": [], "deleted": [], "kept": [("/r/x", "held by pid 9")],
    "failed": [], "notes": []}
try:
    got, err = attempt(lambda: focus.job_stop("dock", "/r")(LANE_PID, ("s", "e")))
finally:
    focus.lanetest.release = saved_release
check("owner RELEASE that kept the dir is reported, never silent",
      err is None and got["kept"], f"{got} {err}")


class PollsRanOut(Exception):
    """The test's own bound on a watch that would otherwise poll forever."""


def bounded_sleep(polls):
    def sleep(s):
        polls.append(s)
        if len(polls) > 200:
            raise PollsRanOut(f"still polling after {len(polls)} polls")
    return sleep


def quiet(fn):
    """`attempt(fn)` with its stdout kept; returns (result, error, the lines it printed)."""
    import io
    import contextlib
    said = io.StringIO()
    with contextlib.redirect_stdout(said):
        got, err = attempt(fn)
    return got, err, said.getvalue().splitlines()


# The owner ended; the job's release ended the app, then a slow `ps` interrupted it before the
# daemon, the simulators, the test dir and the slot. The watch must finish the release, never
# read the app's end as "ended while its owner lived".
world = {"app": True, "releases": 0}


def interrupted_once(job, root=None, **kw):
    world["releases"] += 1
    world["app"] = False
    if world["releases"] == 1:
        raise focus.lanetest.PsTimeout("fixture: ps timed out inside the release")
    return {"killed": ["pid 7 (unrecorded, hylla-sessions)"], "gone": [], "sims": [],
            "deleted": ["/r/x"], "kept": [], "failed": [], "notes": []}


focus.lanetest.release = interrupted_once
try:
    polls = []
    got, err, said = quiet(lambda: focus.quit_with_owner(
        LANE_PID, lambda: False, runner=FakeApps(None), sleep=bounded_sleep(polls),
        identity=lambda p: ("s", "e") if world["app"] else None,
        stop=focus.job_stop("dock", "/r")))
finally:
    focus.lanetest.release = saved_release
check("owner RELEASE INTERRUPTED by a slow ps is run again, never read as the app ending while "
      "its owner lived", err is None and world["releases"] == 2
      and "while its owner lived" not in (got or "") and "quit" in (got or ""),
      f"{got!r} {err!r} releases={world['releases']} {said}")

focus.lanetest.release = lambda job, root=None, **kw: (_ for _ in ()).throw(
    focus.lanetest.PsTimeout("fixture: ps never answers"))
try:
    got, err, said = quiet(lambda: focus.job_stop("dock", "/r")(LANE_PID, ("s", "e")))
finally:
    focus.lanetest.release = saved_release
check("owner RELEASE that a slow ps interrupts every time is a failed report, said, never raised",
      err is None and got and got["failed"] and "ps never answers" in str(got["failed"]),
      f"{got} {err!r} {said}")

# A Tauri suite's watch (no job): its quit interrupted by a slow ps fails loud, never polls on.
polls = []
got, err, said = quiet(lambda: focus.quit_with_owner(
    LANE_PID, lambda: False, runner=FakeApps(None), sleep=bounded_sleep(polls),
    identity=lambda p: ("s", "e"),
    stop=lambda p, i: (_ for _ in ()).throw(focus.lanetest.PsTimeout("fixture: ps hung"))))
check("owner QUIT interrupted by a slow ps fails loud, never reads as asked again",
      isinstance(err, focus.FocusError) and "ps hung" in str(err), f"{got!r} {err!r}")

# A `ps` that never answers: the watch says each miss, and gives up loud after its bound.
reads = []


def never_answers(pid):
    reads.append(pid)
    if len(reads) == 1:
        return ("s", "e")
    raise focus.lanetest.PsTimeout("fixture: ps never answers")


polls = []
got, err, said = quiet(lambda: focus.quit_with_owner(
    LANE_PID, lambda: True, runner=FakeApps(None), sleep=bounded_sleep(polls),
    identity=never_answers, stop=lambda p, i: {"killed": [p], "gone": [], "kept": [],
                                                "failed": []}))
missed = [line for line in said if "ps never answers" in line]
check("owner WATCH on a ps that never answers stops at its bound, loud, saying every miss",
      isinstance(err, focus.FocusError) and "ps never answers" in str(err)
      and len(missed) >= len(polls) and 0 < len(polls) < 200,
      f"{got!r} {err!r} polls={len(polls)} said={len(missed)}")


def armed_after(lines, pid, alive=True, timeout=0.3):
    log = os.path.join(tempfile.mkdtemp(prefix="focus-armed-"), "owner.log")
    with open(log, "w") as fh:
        fh.write("".join(line + "\n" for line in lines))
    return attempt(lambda: focus.wait_armed(log, pid, alive=lambda: alive, timeout=timeout,
                                            sleep=lambda s: None))


got, err = armed_after(["old run", "12:00:00 owner watch pid 4242 armed: app 1, owner 2"], 4242)
check("owner HANDSHAKE: a watch that wrote its armed line is accepted", err is None, repr(err))
got, err = armed_after(["12:00:00 owner watch pid 4141 armed: app 1, owner 2"], 4242)
check("owner HANDSHAKE: another watch's armed line in the same log is not this one's",
      isinstance(err, focus.FocusError), repr(err))
got, err = armed_after(["Traceback: lsappinfo failed"], 4242, alive=False)
check("owner HANDSHAKE: a watch that died before arming fails the launch, its log quoted",
      isinstance(err, focus.FocusError) and "lsappinfo failed" in str(err), repr(err))
got, err = armed_after([], 4242, alive=True, timeout=0.0)
check("owner HANDSHAKE: a watch that never armed in time fails the launch",
      isinstance(err, focus.FocusError), repr(err))
spawned = []
got, err = attempt(lambda: focus.spawn_owner_watch(
    "dock", 4321, 99, "/r", spawn=lambda *a: spawned.append(a) or 7,
    armed=lambda job, pid, root: (_ for _ in ()).throw(focus.FocusError("never armed"))))
check("owner HANDSHAKE: spawn_owner_watch raises when the watch never armed",
      isinstance(err, focus.FocusError) and spawned, f"{got} {err!r}")

# self-pair.sh runs as the owner of the desktop it launches, so the desktop goes when it does.
SELF_PAIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "app", "tests",
                         "self-pair", "self-pair.sh")
with open(SELF_PAIR, encoding="utf-8") as fh:
    joined = fh.read().replace("\\\n", " ")
calls = [line for line in joined.splitlines() if "focus.py\" open-binary" in line]
check("self-pair: its one open-binary call names the script itself as the owner",
      len(calls) == 1 and re.search(r"--owner-pid\s+\"?\$\$\"?(\s|\))", calls[0]) is not None,
      str(calls))


def keep_pid_cli(argv, ppid):
    """`keep-parked --pid` through main with its watchers replaced: which owner it ties to, and
    whether it left the caller's process group first."""
    seen, saved = {}, (focus.quit_with_owner, focus.watch_parked, focus._own_session,
                       focus.same_process, os.getppid)
    focus.quit_with_owner = lambda pid, alive, **kw: seen.update(pid=pid, alive=alive()) or "q"
    focus.watch_parked = lambda alive, served, **kw: "w"
    focus._own_session = lambda: seen.update(session=True)
    focus.same_process = lambda p: (lambda: p == 4242) if p in (4242, 5151) else None
    os.getppid = lambda: ppid
    try:
        with open(os.devnull, "w") as null:
            saved_out, sys.stdout = sys.stdout, null
            try:
                code = focus.main(argv)
            finally:
                sys.stdout = saved_out
    finally:
        (focus.quit_with_owner, focus.watch_parked, focus._own_session, focus.same_process,
         os.getppid) = saved
    return code, seen


code, seen = keep_pid_cli(["keep-parked", "--pid", "4242"], ppid=5151)
check("keep-parked --pid: owned by the process that started it, in a session of its own, so a "
      "test runner's signal to its group never ends the watch",
      code == 0 and seen.get("pid") == 4242 and seen.get("alive") is False
      and seen.get("session"), f"{code} {seen}")
code, seen = keep_pid_cli(["keep-parked", "--pid", "4242", "--owner", "4242"], ppid=5151)
check("keep-parked --pid --owner: an explicit owner wins over the parent",
      code == 0 and seen.get("alive") is True, f"{code} {seen}")
for argv, ppid in ((["keep-parked", "--pid", "4242", "--owner", "1"], 5151),
                   (["keep-parked", "--pid", "4242", "--owner", "0"], 5151),
                   (["keep-parked", "--pid", "4242"], 1)):
    got, err = attempt(lambda: keep_pid_cli(argv, ppid))
    check(f"keep-parked --pid REFUSES launchd or no process as the owner: {argv} ppid {ppid}",
          isinstance(err, focus.FocusError), f"{got} {err!r}")

# ---------------------------------------------------------------- the background launch

argv = focus.open_argv("/x/Hylla Test a.app", {"HYLLA_DATA_DIR": "/d"}, "/l")
check("open: always -g (no activation) and -n (a process of our own)",
      argv[:5] == ["open", "-g", "-n", "-a", "/x/Hylla Test a.app"], str(argv))
check("open: env travels as --env K=V", argv[-2:] == ["--env", "HYLLA_DATA_DIR=/d"], str(argv))
_, err = attempt(lambda: focus.env_args({"OPENROUTER_API_KEY": "sk-x"}))
check("open: refuses a variable that looks like a secret (argv is world-readable)",
      isinstance(err, focus.FocusError), str(err))
_, err = attempt(lambda: focus.env_args({"A B": "x"}))
check("open: refuses a malformed variable name", isinstance(err, focus.FocusError), str(err))

BOX = tempfile.mkdtemp(prefix="focus-test-")
try:
    # A stand-in for the developer's home, and a lane HOME beside it: no case reads either real one.
    REAL = os.path.join(BOX, "Users", "dev")
    os.makedirs(os.path.join(REAL, ".cargo", "bin"))
    LANE = os.path.join(BOX, "hylla-lanetest-a", "home")
    os.makedirs(os.path.join(LANE, "workspace"))

    def home(**over):
        env = {"HOME": LANE, "ZDOTDIR": LANE, "HISTFILE": os.path.join(LANE, ".zsh_history"),
               "XDG_CONFIG_HOME": os.path.join(LANE, ".config"),
               "XDG_CACHE_HOME": os.path.join(LANE, ".cache"),
               "XDG_DATA_HOME": os.path.join(LANE, ".local", "share"),
               "XDG_STATE_HOME": os.path.join(LANE, ".local", "state"), "HYLLA_DATA_DIR": "/d"}
        env.update(over)
        return {k: v for k, v in env.items() if v is not None}

    app = os.path.join(BOX, "Hylla Test a.app")
    os.makedirs(os.path.join(app, "Contents", "MacOS"))
    exe = os.path.join(app, "Contents", "MacOS", "Hylla Test a")
    with open(exe, "w") as fh:
        fh.write("#!/bin/sh\n")
    os.chmod(exe, 0o755)
    with open(os.path.join(app, "Contents", "Info.plist"), "wb") as fh:
        plistlib.dump({"CFBundleExecutable": "Hylla Test a", "CFBundleIdentifier": "app.t.a"}, fh)

    class FakeLaunch:
        """lsappinfo find/info for the apps LaunchServices tracks, and open."""

        def __init__(self, before, after):
            self.before, self.after, self.opened, self.calls = before, after, False, []
            self.open_env = None

        def __call__(self, argv, env=None):
            self.calls.append(list(argv))
            if argv[0] == "open":
                self.opened, self.open_env = True, env
                return (0, "", "")
            if argv[:2] == ["lsappinfo", "find"]:
                if argv[2] != "bundleid=app.t.a":
                    return (0, "", "")
                pids = self.after if self.opened else self.before
                # The measured shape: several ASNs on one line, each with its display name.
                return (0, " ".join(f'ASN:0x0-0x{p:x}-"Hylla_Test_a":' for p in pids) + "\n", "")
            if argv[:2] == ["lsappinfo", "info"]:
                return (0, f'"pid"={int(argv[-1].split("-0x")[1].rstrip(":"), 16)}\n', "")
            return (1, "", f"unexpected {argv}")

    fl = FakeLaunch([], [5150])
    pid, err = attempt(lambda: focus.launch(app, home(), None, runner=fl, sleep=lambda s: None,
                                            real=REAL))
    check("launch: returns the pid of the one app LaunchServices tracks under the bundle id",
          pid == 5150, f"{pid} {err}")
    check("launch: never matches by executable path (the session daemon shares it)",
          not any(c[0] == "ps" for c in fl.calls), str(fl.calls))
    check("launch: went through open -g", any(c[:2] == ["open", "-g"] for c in fl.calls),
          str(fl.calls))

    class FakeLaunchNull(FakeLaunch):
        """The same, answering `info` in the NULL-field record macOS 27.0.1 prints."""

        def __call__(self, argv, env=None):
            if argv[:2] == ["lsappinfo", "info"]:
                self.calls.append(list(argv))
                return (0, null_pid_info(int(argv[-1].split("-0x")[1].rstrip(":"), 16)), "")
            return super().__call__(argv, env)

    got, err = attempt(lambda: focus.app_pids("app.t.a", runner=FakeLaunchNull([4000, 61195], [])))
    check("app_pids: reads every pid from the macOS 27 NULL-field record", got == [4000, 61195],
          f"{got} {err}")
    fl = FakeLaunchNull([], [5150])
    pid, err = attempt(lambda: focus.launch(app, home(), runner=fl, sleep=lambda s: None,
                                            real=REAL))
    check("launch: finds the app when lsappinfo prints the macOS 27 record", pid == 5150,
          f"{pid} {err}")

    fl = FakeLaunch([4000], [4000, 5150])
    _, err = attempt(lambda: focus.launch(app, home(), runner=fl, sleep=lambda s: None, real=REAL))
    check("launch: refuses when the bundle id already runs (which pid is ours would be a guess)",
          isinstance(err, focus.FocusError) and not any(c[0] == "open" for c in fl.calls),
          f"{err} {fl.calls}")

    fl = FakeLaunch([], [])
    ticks = iter(range(0, 1000, 10))
    _, err = attempt(lambda: focus.launch(app, home(), runner=fl, sleep=lambda s: None, wait_s=30,
                                          clock=ticks.__next__, real=REAL))
    check("launch: an app that never starts fails loud", isinstance(err, focus.FocusError),
          str(err))

    fl = FakeLaunch([], [1, 2])
    _, err = attempt(lambda: focus.launch(app, home(), runner=fl, sleep=lambda s: None, real=REAL))
    check("launch: two processes after one launch fail loud", isinstance(err, focus.FocusError),
          str(err))

    # ------------------------------------------------------------ never the developer's home

    os.environ["FOCUS_TEST_LEAK"] = "a session token would ride along"
    ws = os.path.join(LANE, "workspace")
    fl = FakeLaunch([], [5150])
    pid, err = attempt(lambda: focus.launch(app, home(), None, runner=fl, sleep=lambda s: None,
                                            args=[ws], real=REAL))
    opened = [c for c in fl.calls if c[0] == "open"]
    argv = opened[0] if opened else []
    check("home: the lane HOME, ZDOTDIR, HISTFILE and XDG dirs travel as --env",
          pid == 5150 and all(f"{k}={v}" in argv for k, v in home().items()), f"{err} {argv}")
    check("home: the app is launched on its folder, as the last argv",
          argv[-2:] == ["--args", ws], str(argv))
    env = fl.open_env or {}
    check("home: `open` itself runs with the lane HOME, not this shell's",
          env.get("HOME") == LANE and env.get("ZDOTDIR") == LANE, str(env))
    check("home: `open` runs with the system PATH and none of this shell's other variables",
          env.get("PATH") == focus.OPEN_PATH and "FOCUS_TEST_LEAK" not in env, str(env))
    os.environ.pop("FOCUS_TEST_LEAK")

    _, err = attempt(lambda: focus.check_inherited(home(), {"FOCUS_TEST_INHERITED": "made-up"},
                                                   real=REAL))
    check("inherit: a variable the app is not otherwise given passes (control)", err is None,
          str(err))
    _, err = attempt(lambda: focus.check_inherited(
        home(FOCUS_TEST_GIVEN="declared-value"), {"FOCUS_TEST_GIVEN": "made-up-inherited"},
        real=REAL))
    check("inherit FIRES: a variable already given to the app is refused, naming it only",
          isinstance(err, focus.FocusError) and "FOCUS_TEST_GIVEN" in str(err)
          and "already given" in str(err) and "made-up-inherited" not in str(err), str(err))

    real_cargo = os.path.join(REAL, ".cargo", "bin")
    # The developer's home in another letter case: the same folder on a volume that ignores case.
    upper = os.path.join(BOX, "USERS", "DEV")
    # A symlink into the developer's home reached through a variable or argument, never HOME.
    into = os.path.join(BOX, "link-into")
    os.symlink(REAL, into)
    # The folder holding the developer's home, spelled through the data volume: an existing folder.
    holder = "/System/Volumes/Data" + os.path.realpath(os.path.dirname(REAL))
    check("precondition: the data-volume spelling of the test home's folder exists",
          os.path.isdir(holder), holder)
    for name, env, args, log in [
            ("HOME and its dirs are the developer's home in upper case",
             home(**{v: os.path.join(upper, os.path.relpath(p, LANE)) if p != LANE else upper
                     for v, p in home().items() if v in focus.HOME_VARS}), (), None),
            ("a launch folder in the developer's home in upper case", home(),
             [os.path.join(upper, "Desktop")], None),
            ("HYLLA_DATA_DIR in the developer's home in upper case",
             home(HYLLA_DATA_DIR=os.path.join(upper, "data")), (), None),
            ("a variable carrying the home after `=`",
             home(X="--root=" + os.path.join(REAL, "Desktop")), (), None),
            ("a variable carrying `~` after `=`", home(X="--root=~/Desktop"), (), None),
            ("a variable carrying the home after a space", home(X="--a " + REAL), (), None),
            ("a file URL to the home", home(X="file://" + REAL), (), None),
            ("a launch argument in option form", home(), ["--root=" + REAL], None),
            ("a launch argument as a glued short option", home(), ["-R" + REAL], None),
            ("HYLLA_DATA_DIR through a symlink into the developer's home",
             home(HYLLA_DATA_DIR=os.path.join(into, "data")), (), None),
            ("a launch argument through a symlink into the developer's home", home(), [into], None),
            ("an option value through a symlink into the developer's home",
             home(X="--root=" + os.path.join(into, "Desktop")), (), None),
            ("no HOME at all (the app would get launchd's, the developer's)",
             {"HYLLA_DATA_DIR": "/d"}, (), None),
            ("HOME missing while the rest is set", home(HOME=None), (), None),
            ("ZDOTDIR missing (zsh would read the developer's startup files)",
             home(ZDOTDIR=None), (), None),
            ("HISTFILE missing", home(HISTFILE=None), (), None),
            ("HOME is the developer's home", home(HOME=REAL), (), None),
            ("HOME is inside the developer's home", home(HOME=os.path.join(REAL, ".cargo")), (),
             None),
            ("HOME holds the developer's home", home(HOME=os.path.dirname(REAL)), (), None),
            ("HOME is a symlink to the developer's home",
             home(HOME=os.path.join(BOX, "link-home")), (), None),
            ("ZDOTDIR outside the lane HOME", home(ZDOTDIR=BOX), (), None),
            ("HISTFILE in the developer's home",
             home(HISTFILE=os.path.join(REAL, ".zsh_history")), (), None),
            ("an XDG dir outside the lane HOME", home(XDG_CONFIG_HOME="/tmp"), (), None),
            ("PATH reaching into the developer's home",
             home(PATH="/usr/bin:" + real_cargo), (), None),
            ("a variable spelled with ~", home(HYLLA_DATA_DIR="~/data"), (), None),
            ("a launch folder in the developer's home", home(), [REAL], None),
            ("a log in the developer's home", home(), (), os.path.join(REAL, "app.log")),
            # /usr/share/firmlinks maps /Users and /Volumes onto the data volume, and realpath
            # does not follow a firmlink, so the data-volume spelling names the same folder.
            ("a variable naming the home through the data volume",
             home(X="/System/Volumes/Data" + REAL), (), None),
            ("a launch folder in the home through the data volume, in upper case", home(),
             ["/SYSTEM/Volumes/Data" + os.path.join(REAL, "Desktop")], None),
            ("HOME and its dirs hold the developer's home through the data volume",
             home(**{v: os.path.join(holder, os.path.relpath(p, LANE)) if p != LANE else holder
                     for v, p in home().items() if v in focus.HOME_VARS}), (), None),
            # `open_env` hands the app the account's real name as USER and LOGNAME.
            ("a variable spelling the account as $USER",
             home(HYLLA_DATA_DIR=os.path.dirname(REAL) + "/$USER/data"), (), None),
            ("a launch folder spelling the account as ${LOGNAME}", home(),
             [os.path.dirname(REAL) + "/${LOGNAME}"], None),
            ("an option value spelling the account as ${USER}",
             home(X="--root=" + os.path.dirname(REAL) + "/${USER}/Desktop"), (), None),
            ("a variable carrying $HOME", home(X="--root=$HOME/Desktop"), (), None),
            ("a file URL with host localhost", home(X="file://localhost" + REAL), (), None),
            ("a launch folder as a file URL with host LOCALHOST", home(),
             ["FILE://LOCALHOST" + os.path.join(REAL, "Desktop")], None),
            ("a percent-encoded file URL", home(X="file://" + REAL.replace("dev", "d%65v")), (),
             None),
            ("a file URL with every slash percent-encoded", home(),
             ["file://" + REAL.replace("/", "%2F")], None),
            ("a launch folder relative to /", home(), [os.path.relpath(REAL, "/")], None),
            ("a launch folder relative to /, even inside the lane", home(),
             [os.path.relpath(ws, "/")], None)]:
        if name.startswith("HOME is a symlink"):
            os.symlink(REAL, os.path.join(BOX, "link-home"))
        fl = FakeLaunch([], [5150])
        _, err = attempt(lambda: focus.launch(app, env, log, runner=fl, sleep=lambda s: None,
                                              args=args, real=REAL))
        check(f"home REFUSES: {name}, before anything runs",
              isinstance(err, focus.FocusError) and not fl.calls, f"{err} {fl.calls}")

    # Control for the cases above: option forms and spaces naming lane folders still launch.
    fl = FakeLaunch([], [5150])
    pid, err = attempt(lambda: focus.launch(
        app, home(X="--root=" + ws + " --b=" + LANE, PATH=focus.OPEN_PATH), runner=fl,
        sleep=lambda s: None, args=["--root=" + ws, "-R" + ws], real=REAL))
    check("home ACCEPTS: option forms and spaces that name only lane folders",
          pid == 5150, f"{pid} {err}")

    fl = FakeLaunch([], [5150])
    _, err = attempt(lambda: focus.launch(app, home(HOME=focus.real_home()), runner=fl,
                                          sleep=lambda s: None))
    check("home REFUSES: this account's real home, read from the password database",
          isinstance(err, focus.FocusError) and not fl.calls, f"{err} {fl.calls}")

    _, err = attempt(lambda: focus.lane_env("a", {"HOME": LANE}))
    check("lane_env: a caller's own HOME is refused, never merged over the lane's",
          isinstance(err, focus.FocusError), str(err))
    saved, err = sys.stderr, None
    sys.stderr = open(os.devnull, "w")
    try:
        focus.main(["open-binary", "/x/hylla-app", "--bundle-id", "app.hylla.test.a"])
    except SystemExit as e:  # argparse's refusal
        err = e
    except Exception as e:  # noqa: BLE001 - the check below names it
        err = e
    finally:
        sys.stderr.close()
        sys.stderr = saved
    check("open-binary: refuses to run without --job, whose HOME it launches with",
          isinstance(err, SystemExit) and err.code == 2, repr(err))

    # A real process stands in for the app: tie_or_quit must end it when the watch fails.
    victim = subprocess.Popen(["/bin/sleep", "300"])
    try:
        _, err = attempt(lambda: focus.tie_or_quit(
            "a", victim.pid, os.getpid(), None,
            tie=lambda *a: (_ for _ in ()).throw(focus.FocusError("watch never armed")),
            retire=lambda job, root: {"failed": []}))
        try:
            victim.wait(timeout=20)
        except subprocess.TimeoutExpired:
            pass
        check("owner HANDSHAKE: a watch that failed quits the app it was to watch, loudly",
              isinstance(err, focus.FocusError) and victim.poll() is not None,
              f"{err!r} alive={victim.poll() is None}")
    finally:
        victim.kill()
        victim.wait()

    # open-binary goes through tie_or_quit: a failed watch fails the launch and quits the app.
    patched = {"lane_env": lambda job, extra: ({}, []), "default_owner": lambda: os.getpid(),
               "wrap_binary": lambda exe, bid, name=None: "/x/A.app",
               "launch": lambda app, env, log, args=(): 31337,
               "Watch": lambda ids: FakeWatchSurface(),
               "spawn_owner_watch": lambda *a, **kw: (_ for _ in ()).throw(
                   focus.FocusError("watch never armed")),
               # The real retire would read the machine's scratch root for job "a".
               "retire_owner_watches": lambda job, root=None: retired.append(job) or {
                   "failed": []},
               "quit_launched": lambda pid: quits.append(pid) or {
                   "killed": [pid], "gone": [], "kept": [], "failed": []}}

    class FakeWatchSurface:
        pids = set()

        def start(self):
            return self

        def stop(self):
            return {"took": [], "front_at_start": [], "notes": [], "errors": [], "seen": []}
    quits, retired = [], []
    saved = {k: getattr(focus, k, None) for k in patched}
    saved_record = focus.lanetest.record
    for k, v in patched.items():
        setattr(focus, k, v)
    focus.lanetest.record = lambda *a, **kw: None
    # Guarding open-binary is memguard_test's: this case's subject starts past it.
    saved_guards, focus.lanetest.run_guards = focus.lanetest.run_guards, lambda root=None: {}
    try:
        with open(os.devnull, "w") as null:
            saved_out, saved_err = sys.stdout, sys.stderr
            sys.stdout = sys.stderr = null
            try:
                _, err = attempt(lambda: focus.main(["open-binary", "/x/hylla-app", "--bundle-id",
                                                     "app.hylla.test.a", "--job", "a"]))
            finally:
                sys.stdout, sys.stderr = saved_out, saved_err
    finally:
        for k, v in saved.items():
            setattr(focus, k, v)
        focus.lanetest.record = saved_record
        focus.lanetest.run_guards = saved_guards
    check("open-binary: a failed owner watch fails the launch and quits the app",
          isinstance(err, focus.FocusError) and quits == [31337], f"{err!r} {quits}")
    check("open-binary: a launch retires the job's earlier owner watch (the A/B relaunch)",
          retired == ["a"], str(retired))

    fl = FakeLaunch([], [5150])
    got, err = attempt(lambda: focus.open_shared(app, runner=fl, sleep=lambda s: None))
    opens = [c for c in fl.calls if c[0] == "open"]
    check("shared: none running opens ONE in the background and says it opened it",
          got == (5150, True) and opens == [["open", "-g", "-a", app]], f"{got} {err} {opens}")
    fl = FakeLaunch([4000], [4000, 5150])
    got, err = attempt(lambda: focus.open_shared(app, runner=fl, sleep=lambda s: None))
    check("shared: a running instance is reused, nothing is opened, and it is not ours",
          got == (4000, False) and not any(c[0] == "open" for c in fl.calls), f"{got} {err}")
    check("open: a shared app is opened without -n, so `open` reuses a running one",
          "-n" not in focus.open_argv(app, new=False), str(focus.open_argv(app, new=False)))

    bare = os.path.join(BOX, "hylla-app")
    with open(bare, "w") as fh:
        fh.write("#!/bin/sh\n")
    os.chmod(bare, 0o755)
    wrapped, err = attempt(lambda: focus.wrap_binary(bare, "app.hylla.test.realapp"))
    ok = wrapped and os.path.isdir(wrapped)
    linked = os.path.join(wrapped or "", "Contents", "MacOS", "hylla-app")
    check("wrap: the binary is hard-linked, not copied",
          ok and os.stat(linked).st_ino == os.stat(bare).st_ino, f"{wrapped} {err}")
    if ok:
        with open(os.path.join(wrapped, "Contents", "Info.plist"), "rb") as fh:
            plist = plistlib.load(fh)
        check("wrap: Info.plist names the executable, the id, and high resolution",
              plist.get("CFBundleExecutable") == "hylla-app"
              and plist.get("CFBundleIdentifier") == "app.hylla.test.realapp"
              and plist.get("NSHighResolutionCapable") is True, str(plist))
        check("wrap: the wrapper carries the id it is launched and found by",
              focus.bundle_id(wrapped) == "app.hylla.test.realapp", focus.bundle_id(wrapped))
    again, err = attempt(lambda: focus.wrap_binary(bare, "app.hylla.test.realapp"))
    check("wrap: re-wrapping replaces its own wrapper", again == wrapped, f"{again} {err}")
    check("wrap: re-wrapping over a leftover wrapper leaves the source binary whole",
          os.path.getsize(bare) == len("#!/bin/sh\n"), str(os.path.getsize(bare)))
    foreign = os.path.join(BOX, "other.bg.app")
    os.makedirs(foreign)
    other = os.path.join(BOX, "other")
    shutil.copy(bare, other)
    _, err = attempt(lambda: focus.wrap_binary(other, "x.y"))
    check("wrap: refuses to replace a directory it did not make",
          isinstance(err, focus.FocusError) and os.path.isdir(foreign), str(err))
finally:
    shutil.rmtree(BOX, ignore_errors=True)

for name, ok, detail in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}" + ("" if ok else f"\n        {detail}"))
print("RESULT:", "PASS" if all(ok for _, ok, _ in checks) else "FAIL")
sys.exit(0 if all(ok for _, ok, _ in checks) else 1)
