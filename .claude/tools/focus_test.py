"""focus.py against FAKE lsappinfo, ps and open: when the focus check fires, and when it must not.

Nothing here launches an app or reads the real front app. The lsappinfo replies are this host's
measured output, byte for byte, so a parser change that stops reading them fails here first.
"""

import os
import plistlib
import shutil
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import focus  # noqa: E402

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
        return (1, "", f"unexpected argv {argv}")


def run_watch(sequence, bundles=(), pids=(), gone=()):
    fake = FakeFront(sequence)
    w = focus.Watch(bundles, pids, runner=fake, clock=iter(range(1000)).__next__,
                    alive=lambda pid: pid not in gone)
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
                alive=lambda pid: True).start()
import time  # noqa: E402
deadline = time.monotonic() + 5
while len([c for c in fake.calls if c == ["lsappinfo", "front"]]) < 4 and time.monotonic() < deadline:
    time.sleep(0.01)
v = w.stop()
check("watch: the polling thread sees a change made while the caller sleeps", focus.failed(v),
      str(v))

# ---------------------------------------------------------------- parking off AeroSpace's workspace


class FakeAero:
    """lsappinfo for AeroSpace's own app, and the `aerospace` CLI over a table of windows."""

    def __init__(self, running=True, windows=None, appear_after=0, move_fails=False,
                 move_noop=False):
        self.running, self.calls = running, []
        self.windows = dict(windows or {})  # id -> [pid, workspace]
        self.appear_after, self.lists = appear_after, 0
        self.move_fails, self.move_noop = move_fails, move_noop

    def __call__(self, argv):
        self.calls.append(list(argv))
        if argv[:2] == ["lsappinfo", "find"]:
            if argv[2] == f"bundleid={focus.AEROSPACE_ID}" and self.running:
                return (0, 'ASN:0x0-0x8c8:-"AeroSpace":\n', "")
            return (0, "", "")
        if argv[:2] == ["lsappinfo", "info"]:
            return (0, '"pid"=2248\n', "")
        if argv[0] == "/x/aerospace" and argv[1] == "list-windows":
            self.lists += 1
            if argv[2:] != ["--all", "--format", "%{window-id}|%{app-pid}|%{workspace}"]:
                return (1, "", f"unexpected {argv}")
            rows = [(w, p, ws) for w, (p, ws) in self.windows.items()
                    if self.lists > self.appear_after or p != 7067]
            return (0, "".join(f"{w}|{p}|{ws}\n" for w, p, ws in rows), "")
        if argv[0] == "/x/aerospace" and argv[1] == "move-node-to-workspace":
            if self.move_fails:
                return (1, "", "Can't connect to AeroSpace server")
            if not self.move_noop:
                self.windows[int(argv[3])][1] = argv[4]
            return (0, "", "")
        return (1, "", f"unexpected {argv}")

    def moves(self):
        return [c for c in self.calls if c[1:2] == ["move-node-to-workspace"]]


def do_park(fake, **kw):
    ticks = iter(range(0, 1000))
    return attempt(lambda: focus.park(7067, runner=fake, cli="/x/aerospace", sleep=lambda s: None,
                                      clock=ticks.__next__, **kw))


DEV_WINDOWS = {14777: [98446, "S"], 15185: [62377, "S"], 15195: [7067, "S"]}

fake = FakeAero(windows={k: list(v) for k, v in DEV_WINDOWS.items()})
got, err = do_park(fake)
check("park: moves the lane's window out of the developer's workspace, and only it",
      err is None and fake.moves() == [["/x/aerospace", "move-node-to-workspace", "--window-id",
                                        "15195", focus.LANE_WORKSPACE]]
      and fake.windows[14777] == [98446, "S"] and fake.windows[15185] == [62377, "S"],
      f"{got} {err} {fake.calls}")
check("park: never moves focus with the window",
      not any("--focus-follows-window" in c for c in fake.calls), str(fake.calls))

fake = FakeAero(windows={k: list(v) for k, v in DEV_WINDOWS.items()}, appear_after=3)
got, err = do_park(fake)
check("park: waits for a window that appears after launch",
      err is None and fake.windows[15195][1] == focus.LANE_WORKSPACE, f"{got} {err}")

fake = FakeAero(running=False, windows={k: list(v) for k, v in DEV_WINDOWS.items()})
got, err = do_park(fake)
check("park: no AeroSpace running moves nothing and says so",
      err is None and "no AeroSpace" in got and not fake.moves(), f"{got} {err}")

fake = FakeAero(windows={14777: [98446, "S"]})
got, err = do_park(fake, wait_s=5)
check("park FIRES: a lane window AeroSpace never shows is a failure, not a pass",
      isinstance(err, focus.FocusError), f"{got} {err}")

fake = FakeAero(windows={k: list(v) for k, v in DEV_WINDOWS.items()}, move_fails=True)
got, err = do_park(fake)
check("park FIRES: a refused move is a failure", isinstance(err, focus.FocusError),
      f"{got} {err}")

fake = FakeAero(windows={k: list(v) for k, v in DEV_WINDOWS.items()}, move_noop=True)
got, err = do_park(fake)
check("park FIRES: a move that reports success but left the window in place is a failure",
      isinstance(err, focus.FocusError), f"{got} {err}")

got, err = attempt(lambda: focus.park(7067, runner=FakeAero(), sleep=lambda s: None,
                                      which=lambda name: None))
check("park FIRES: AeroSpace running with no CLI cannot park, and says so",
      isinstance(err, focus.FocusError) and "CLI" in str(err), f"{got} {err}")

_, err = attempt(lambda: focus._windows("/x/aerospace", lambda a: (0, "garbage line\n", "")))
check("park: an unreadable window list raises, never guesses", isinstance(err, focus.FocusError),
      str(err))

# ---------------------------------------------------------------- keeping later windows parked

LANE_ID = "app.hylla.test.nopills"
LANE_PID = 94376
BG_ID = "app.hylla.test.bg-52311"
# This host's AeroSpace, measured: the developer's own Hylla and Terax on S, a lane app's main
# window parked on D. Ids that only LOOK like a test app's are the developer's or another vendor's.
DEV_ROWS = {14777: ["app.hylla", "S"], 25178: ["app.crynta.terax", "S"],
            25465: [LANE_ID, "D"], 25500: ["app.hylla.test", "S"],
            25501: ["app.hylla.testing.x", "S"], 25502: ["com.vendor.app.hylla.test.x", "S"],
            25503: ["", "S"]}
LIST_ARGV = ["/x/aerospace", "list-windows", "--all", "--format",
             "%{window-id}|%{app-bundle-id}|%{workspace}"]


class FakeAeroRows:
    """The `aerospace` CLI over windows that carry a bundle id. `opens` maps a list call's number
    to the windows the apps open just before it; `fail_lists` are list calls AeroSpace refuses."""

    def __init__(self, rows, move_fails=(), close_on_move=(), opens=None, fail_lists=()):
        self.rows = {w: list(r) for w, r in rows.items()}
        self.calls, self.move_fails, self.close_on_move = [], set(move_fails), set(close_on_move)
        self.opens, self.fail_lists, self.lists = opens or {}, set(fail_lists), 0

    def __call__(self, argv):
        self.calls.append(list(argv))
        if argv[1] == "list-windows":
            self.lists += 1
            self.rows.update({w: list(r) for w, r in self.opens.get(self.lists, {}).items()})
            if argv != LIST_ARGV:
                return (1, "", f"unexpected {argv}")
            if self.lists in self.fail_lists:
                return (1, "", "Can't connect to AeroSpace server")
            return (0, "".join(f"{w}|{b}|{ws}\n" for w, (b, ws) in self.rows.items()), "")
        if argv[1] == "move-node-to-workspace":
            w = int(argv[3])
            if w in self.close_on_move:
                del self.rows[w]
                return (1, "", f"Invalid <window-id> {w}")
            if w in self.move_fails:
                return (1, "", "Can't connect to AeroSpace server")
            self.rows[w][1] = argv[4]
            return (0, "", "")
        return (1, "", f"unexpected {argv}")

    def moves(self):
        return [c[3] for c in self.calls if c[1] == "move-node-to-workspace"]


def run_keep(fake, polls=6, alive_s=0.0):
    """keep_parked for `polls` sweeps on a fake clock, the app alive throughout, then gone."""
    said, clock, asked = [], [0.0], [0]

    def alive():
        asked[0] += 1
        return clock[0] < polls * focus.PARK_POLL_S

    def sleep(s):
        clock[0] += s
    got, err = attempt(lambda: focus.keep_parked(
        alive, "/x/aerospace", fake, lambda m, **kw: said.append(m), sleep=sleep,
        clock=lambda: clock[0], alive_s=alive_s))
    return got, err, said, asked[0]


SETTINGS_WIN = {25602: [LANE_ID, "S"]}

# The defect, reproduced: park moves only what exists at launch; Settings opened later stays on S.
fake = FakeAero(windows={14777: [98446, "S"], 25465: [LANE_PID, "S"]})
_ = attempt(lambda: focus.park(LANE_PID, runner=fake, cli="/x/aerospace", sleep=lambda s: None))
fake.windows[25602] = [LANE_PID, "S"]
check("park alone FIRES: a window the app opens after park is left in the developer's workspace",
      fake.windows[25602][1] == "S" and fake.windows[25465][1] == focus.LANE_WORKSPACE,
      str(fake.windows))

fake = FakeAeroRows(DEV_ROWS, opens={3: SETTINGS_WIN})
got, err, said, _ = run_keep(fake)
check("keep: a Settings window the lane app opens later is moved to the lane workspace",
      err is None and got == 1 and fake.rows[25602][1] == focus.LANE_WORKSPACE, f"{got} {err}")
check("keep: each move is logged with the window, its app and where it was",
      any(f"moved window 25602 of {LANE_ID} from workspace S to {focus.LANE_WORKSPACE}" in s
          for s in said), str(said))
check("keep: the developer's own windows, and ids that only look like a test app's, never move",
      all(fake.rows[w][1] == "S" for w in (14777, 25178, 25500, 25501, 25502, 25503))
      and fake.moves() == ["25602"], str(fake.moves()))
check("keep: never moves focus with a window",
      not any("--focus-follows-window" in c for c in fake.calls), str(fake.calls))

fake = FakeAeroRows(DEV_ROWS, opens={2: {26001: [BG_ID, "S"]}})
got, err, said, _ = run_keep(fake)
check("keep: a Tauri suite's background launch (app.hylla.test.bg-<port>) is moved too",
      err is None and fake.rows[26001][1] == focus.LANE_WORKSPACE, f"{got} {err} {said}")

fake = FakeAeroRows({**DEV_ROWS, **SETTINGS_WIN})
got, err, said, _ = run_keep(fake, polls=1)
check("keep: a window already outside when the watcher starts is moved on its first sweep",
      err is None and got == 1 and fake.rows[25602][1] == focus.LANE_WORKSPACE, f"{got} {err}")

fake = FakeAeroRows(DEV_ROWS, opens={4: {26002: ["app.hylla.test.other", "B"]}})
got, err, said, _ = run_keep(fake)
check("keep: a window of ANOTHER lane's test app, in any workspace, is moved too",
      err is None and fake.rows[26002][1] == focus.LANE_WORKSPACE, f"{got} {err}")

fake = FakeAeroRows(DEV_ROWS, close_on_move={25602}, opens={2: SETTINGS_WIN})
got, err, said, _ = run_keep(fake)
check("keep: a dialog that closed before it could be moved is said, not a failure",
      err is None and got == 0 and any("closed before" in s for s in said), f"{err} {said}")

fake = FakeAeroRows(DEV_ROWS, move_fails={25602},
                    opens={2: SETTINGS_WIN, 5: {25603: [LANE_ID, "S"]}})
got, err, said, _ = run_keep(fake, polls=8)
check("keep FIRES: a window it cannot move is said loudly, and later windows are still parked",
      err is None and any("NOT PARKED: window 25602" in s for s in said)
      and fake.rows[25603][1] == focus.LANE_WORKSPACE, f"{err} {said} {fake.rows}")

fake = FakeAeroRows(DEV_ROWS, fail_lists={1, 2, 3}, opens={2: SETTINGS_WIN})
got, err, said, _ = run_keep(fake)
refusals = [s for s in said if "NOT WATCHING" in s]
check("keep FIRES: AeroSpace refusing the list is said loudly, once, and the watch goes on",
      err is None and len(refusals) == 1 and any("recovered" in s for s in said)
      and fake.rows[25602][1] == focus.LANE_WORKSPACE, f"{err} {said}")

_, err = attempt(lambda: focus._test_windows("/x/aerospace", lambda a: (0, "garbage\n", "")))
check("keep: an unreadable window list raises inside a sweep, never guesses",
      isinstance(err, focus.FocusError), repr(err))

fake = FakeAeroRows(DEV_ROWS)
got, err, said, asked = run_keep(fake, polls=12, alive_s=1.0)
check("keep: ends when what it serves ends, asking about that at most once a second",
      err is None and got == 0 and 3 <= asked <= 5 and fake.lists == 12,
      f"{got} {err} asked={asked} lists={fake.lists}")


def run_watch_parked(running=True, cli="/x/aerospace", alive_for=2):
    """watch_parked over FakeAeroRows, alive for `alive_for` checks."""
    fake, said, ticks = FakeAeroRows(DEV_ROWS), [], iter(range(10_000))

    def runner(argv):
        if argv[:2] == ["lsappinfo", "find"]:
            return (0, 'ASN:0x0-0x8c8:-"AeroSpace":\n', "") if running else (0, "", "")
        if argv[:2] == ["lsappinfo", "info"]:
            return (0, '"pid"=2248\n', "")
        return fake(argv)
    got, err = attempt(lambda: focus.watch_parked(
        lambda: next(ticks) < alive_for, "pid 1234", runner=runner, which=lambda n: cli,
        say=lambda m, **kw: said.append(m), sleep=lambda s: None, alive_s=0.0))
    return got, err, said, fake


got, err, said, fake = run_watch_parked()
check("watcher: says what it watches and how often, and returns when what it serves ends",
      err is None and "ended" in (got or "") and any(
          f"every {focus.PARK_POLL_S:g}s" in s for s in said) and fake.lists >= 1,
      f"{got} {err} {said}")

got, err, said, fake = run_watch_parked(running=False)
check("watcher: no AeroSpace running lists nothing and says so",
      err is None and "no AeroSpace" in got and not fake.calls, f"{got} {err}")

got, err, said, fake = run_watch_parked(cli=None)
check("watcher FIRES: AeroSpace running with no CLI is a failure, not a silent watcher",
      isinstance(err, focus.FocusError) and "CLI" in str(err), repr(err))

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
