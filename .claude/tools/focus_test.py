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
check("watch: already frontmost at start is a note, never a pass or a fail",
      not focus.failed(v) and v["notes"] and "already frontmost" in v["notes"][0], str(v))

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

        def __call__(self, argv):
            self.calls.append(list(argv))
            if argv[0] == "open":
                self.opened = True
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
    pid, err = attempt(lambda: focus.launch(app, {"HYLLA_DATA_DIR": "/d"}, None, runner=fl,
                                            sleep=lambda s: None))
    check("launch: returns the pid of the one app LaunchServices tracks under the bundle id",
          pid == 5150, f"{pid} {err}")
    check("launch: never matches by executable path (the session daemon shares it)",
          not any(c[0] == "ps" for c in fl.calls), str(fl.calls))
    check("launch: went through open -g", any(c[:2] == ["open", "-g"] for c in fl.calls),
          str(fl.calls))

    class FakeLaunchNull(FakeLaunch):
        """The same, answering `info` in the NULL-field record macOS 27.0.1 prints."""

        def __call__(self, argv):
            if argv[:2] == ["lsappinfo", "info"]:
                self.calls.append(list(argv))
                return (0, null_pid_info(int(argv[-1].split("-0x")[1].rstrip(":"), 16)), "")
            return super().__call__(argv)

    got, err = attempt(lambda: focus.app_pids("app.t.a", runner=FakeLaunchNull([4000, 61195], [])))
    check("app_pids: reads every pid from the macOS 27 NULL-field record", got == [4000, 61195],
          f"{got} {err}")
    fl = FakeLaunchNull([], [5150])
    pid, err = attempt(lambda: focus.launch(app, runner=fl, sleep=lambda s: None))
    check("launch: finds the app when lsappinfo prints the macOS 27 record", pid == 5150,
          f"{pid} {err}")

    fl = FakeLaunch([4000], [4000, 5150])
    _, err = attempt(lambda: focus.launch(app, runner=fl, sleep=lambda s: None))
    check("launch: refuses when the bundle id already runs (which pid is ours would be a guess)",
          isinstance(err, focus.FocusError) and not any(c[0] == "open" for c in fl.calls),
          f"{err} {fl.calls}")

    fl = FakeLaunch([], [])
    ticks = iter(range(0, 1000, 10))
    _, err = attempt(lambda: focus.launch(app, runner=fl, sleep=lambda s: None, wait_s=30,
                                          clock=ticks.__next__))
    check("launch: an app that never starts fails loud", isinstance(err, focus.FocusError),
          str(err))

    fl = FakeLaunch([], [1, 2])
    _, err = attempt(lambda: focus.launch(app, runner=fl, sleep=lambda s: None))
    check("launch: two processes after one launch fail loud", isinstance(err, focus.FocusError),
          str(err))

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
