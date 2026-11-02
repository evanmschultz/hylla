"""Declared memory and load guards: admission waits on them, and an over-limit test app stops.

Runs on a real confined queue (its lock, state file and validators) and lanetest's real stop route.
Replaced only at the true boundary: the load argument, the sysctl and footprint readers, `ps` and
lsappinfo, and the identities and signals of pids that do not exist. A signal reaches only a child
this test itself started. The real footprint reader reads this process; the real memory reader reads
both this host and a test-owned sysctl script.

What this suite requires of the code it checks:
    lanes.read_memory_levels() returns (pressure level, free memory percent), or raises.
    lanes.SYSCTL names the sysctl program that reader runs.
    focus.read_app_footprint(pid) returns bytes, or raises.
    Both readers are called through their module's global name on every look or poll.
    focus.quit_with_owner keeps its signature and finds the guards file at the declared root.
    lanes.main takes `memory-watch <job>`; its polls sleep through `time.sleep` found at call time.

Each test's docstring names a wrong fix that would otherwise pass.
"""

import collections.abc
import contextlib
import fcntl
import io
import json
import os
import re
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import types
import unittest
from unittest import mock

import focus
import lanes
import lanetest
import reap


GUARDS = ".hylla-run-guards.json"
DECLARED = {"load1_limit": 123.0, "pressure_max": 3, "free_memory_min_pct": 17,
            "app_memory_limit_bytes": 5000000}
FLAG_OF = {"load1_limit": "--load1-limit", "pressure_max": "--pressure-max",
           "free_memory_min_pct": "--free-memory-min-pct",
           "app_memory_limit_bytes": "--app-memory-limit-bytes"}
EXIT_SEVEN = [sys.executable, "-c", "raise SystemExit(7)"]
MEMORY_STOPPED = 90
LIMIT = DECLARED["app_memory_limit_bytes"]
# Past any pid this host hands out, its counter wrapping under 100000 (seen, not from a header): a
# pid a real child could also hold sends the fake's signal to that child, and reads as a failed stop.
APP, OWNER, FRONT_END, OTHER_APP, CHILD = 900001, 900002, 900003, 900004, 900005
FAKE_PIDS = frozenset((APP, OWNER, FRONT_END, OTHER_APP, CHILD))
BUNDLE = "app.hylla.test.slot9"
IDENTS = {APP: ("Sat Oct 31 09:00:00 2026", "/x/Hylla Test slot9.app/Contents/MacOS/hylla-app"),
          OWNER: ("Sat Oct 31 08:00:00 2026", "/x/claude"),
          FRONT_END: ("Sat Oct 31 09:00:01 2026", "/x/vite"),
          OTHER_APP: ("Sat Oct 31 09:00:02 2026", "/x/Hylla Test slot9.app/Contents/MacOS/other"),
          CHILD: ("Sat Oct 31 09:00:03 2026", "/x/hylla")}
START_OF_WALL = 1800000000.0
# Words a watch may use for trouble with its guards. Not a required phrase: only some word about it.
GUARD_WORDS = r"guard|limit|memory|footprint|scratch"
TIME_SHAPES = r"\d{4}-\d{2}-\d{2}|\b\d{2}:\d{2}:\d{2}\b|\b1[5-9]\d{8}(?:\.\d+)?\b"
REFUSALS = (lanes.LaneError, focus.FocusError, lanetest.LaneTestError, reap.ReapError, SystemExit)


class EnoughLooks(BaseException):
    """The test's bound on a wait that would otherwise last forever. Not an Exception, so a broad
    `except Exception` around a reader cannot hide it."""


class PollsRanOut(BaseException):
    """The test's bound on a watch that would otherwise poll forever."""


class Reached(Exception):
    """A step that must not start was started."""


def noop(*_args, **_kwargs):
    return None


def look(load1=1.0, load5=1.0, pressure=0, free=90, fail=None):
    """One look's readings: clear of DECLARED unless told otherwise."""
    return {"load1": load1, "load5": load5, "pressure": pressure, "free": free, "fail": fail}


def bad_guard_files():
    """(label, raw bytes) for every file that must refuse. pressure_max 0 is absent: it is valid."""
    cases = [("empty", b""), ("not json", b"{"), ("not an object", b"[]")]
    for key in DECLARED:
        short = {k: v for k, v in DECLARED.items() if k != key}
        cases.append((f"{key} absent", json.dumps(short).encode()))
        for label, wrong in (("a string", "7"), ("null", None), ("a list", [7]), ("true", True),
                             ("NaN", float("nan")), ("infinite", float("inf")),
                             ("minus infinite", float("-inf")), ("negative", -1)):
            cases.append((f"{key} {label}", json.dumps({**DECLARED, key: wrong}).encode()))
        if key != "pressure_max":
            cases.append((f"{key} zero", json.dumps({**DECLARED, key: 0}).encode()))
    for label, key, wrong in (("free memory over 100", "free_memory_min_pct", 101),
                              ("fractional app limit", "app_memory_limit_bytes", 5000000.5),
                              ("fractional pressure", "pressure_max", 2.5)):
        cases.append((label, json.dumps({**DECLARED, key: wrong}).encode()))
    cases.append(("an unknown key", json.dumps({**DECLARED, "extra": 1}).encode()))
    return cases


def app_record(n, bundle, pid):
    """One app's record in `lsappinfo list`, as focus_test lays it out from this host's output."""
    return (f' {n}) "{bundle}" ASN:0x0-0x{n:x}0{n:x}: \n    bundleID="{bundle}"\n'
            f'    bundle path="/x/{bundle}.app"\n'
            f'    executable path="/x/{bundle}.app/Contents/MacOS/{bundle}"\n'
            f"    pid = {pid} token=[sess=100016 pid={pid} uid:501,501,501 g:20,20 pV:2266] "
            'type="Foreground" flavor=3 Version="1" fileType="APPL" creator="????" Arch=ARM64 \n')


def attempt(fn):
    """fn() with its output kept: .result, .error (anything raised) and .text (all it said, its
    returned line included, since a watch may say a stop either way)."""
    out = io.StringIO()
    result, error = None, None
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
        try:
            result = fn()
        except BaseException as e:  # noqa: BLE001 - what ended the call is the thing under test
            error = e
    returned = f"\n{result}" if isinstance(result, str) else ""
    return types.SimpleNamespace(result=result, error=error,
                                 text=out.getvalue() + returned
                                 + ("" if error is None else f"\n{error}"))


def exit_code(got):
    if isinstance(got.error, SystemExit):
        return got.error.code
    return f"raised {got.error!r}" if got.error is not None else got.result


def number_pattern(value):
    """`value` as a number of its own: 123 is not the 123 of 1234 or 5.123, and an integer value may
    carry a zero fraction."""
    whole = float(value) == int(value)
    body = f"{int(value)}(?:\\.0+)?" if whole else re.escape(f"{float(value):g}")
    return rf"(?<![\d.]){body}(?![\d.])"


def number_in(text, value):
    return re.search(number_pattern(value), text) is not None


def without_usage(text):
    """`text` less argparse's usage block, which lists every flag and so names none of them."""
    return re.sub(r"^usage:.*(?:\n[ \t]+.*)*\n?", "", text, flags=re.M)


class Confined(unittest.TestCase):
    """A marked scratch root in a private box, with signals fenced off. A child this test started
    may be signalled: `subprocess.run` kills the child it timed out, and that kill is not a stop."""

    def setUp(self):
        # A prefix with no word a loudness check looks for: these paths appear in what is said.
        box = tempfile.TemporaryDirectory(dir="/private/tmp", prefix="mgcase-")
        self.addCleanup(box.cleanup)
        self.box = os.path.realpath(box.name)
        self.root = os.path.join(self.box, "root")
        os.mkdir(self.root)
        env = {**os.environ, reap.CONFINE_VAR: self.box, reap.SCRATCH_VAR: self.root,
               reap.MIN_FREE_VAR: "0"}
        for name in (reap.REQUIRE_MOUNT_VAR, reap.SESSION_ROOT_VAR, "CARGO_TARGET_DIR",
                     *reap.CARGO_DIR_ENV, *lanes._hook("cargo_target_guard").TARGET_VARS,
                     *lanes.BUDGET_VARS, focus.PARK_HOOK_VAR):
            env.pop(name, None)
        self.enterContext(mock.patch.dict(os.environ, env, clear=True))
        self.forbidden = []
        self.children = set()
        self.real_kill = os.kill
        children = self.children

        class TrackedPopen(subprocess.Popen):
            def __init__(self, *args, **kwargs):
                super().__init__(*args, **kwargs)
                children.add(self.pid)
        self.enterContext(mock.patch.object(subprocess, "Popen", TrackedPopen))

        def kill(pid, sig):
            if sig == 0 or (pid in self.children and pid not in FAKE_PIDS):
                return self.real_kill(pid, sig)
            self.forbidden.append((pid, sig))
            raise AssertionError(f"signal {sig} to pid {pid}")

        def killpg(pgid, sig):
            self.forbidden.append((-pgid, sig))
            raise AssertionError(f"group signal {sig} to {pgid}")
        self.enterContext(mock.patch.object(os, "kill", side_effect=kill))
        self.enterContext(mock.patch.object(os, "killpg", side_effect=killpg))
        self.addCleanup(lambda: self.assertEqual(self.forbidden, [], "a signal left the fence"))
        reap.init_root(self.root, repo=os.path.join(self.box, "no-repo"))

    @property
    def guards_path(self):
        return os.path.join(self.root, GUARDS)

    def set_guards(self, value):
        """None removes the file; bytes are written as they are; a dict as JSON."""
        if value is None:
            with contextlib.suppress(FileNotFoundError):
                os.remove(self.guards_path)
            return
        raw = value if isinstance(value, bytes) else json.dumps(value).encode()
        with open(self.guards_path, "wb") as fh:
            fh.write(raw)

    def guards_bytes(self):
        with open(self.guards_path, "rb") as fh:
            return fh.read()

    def state_path(self):
        return os.path.join(self.root, lanes.QUEUE_STATE)

    def state_bytes(self):
        with open(self.state_path(), "rb") as fh:
            return fh.read()

    def state(self):
        return json.loads(self.state_bytes())

    def assertNamesQueueCommand(self, text):
        self.assertIn("lanes.py queue", text)
        for flag in FLAG_OF.values():
            self.assertIn(flag, text)

    def assertRefusal(self, got, label=""):
        """One of the tooling's own refusals, whichever: only that it refused is the rule here."""
        self.assertIsInstance(got.error, REFUSALS, f"{label}: {got.text}")
        if isinstance(got.error, SystemExit):
            self.assertNotIn(got.error.code, (0, None), f"{label}: {got.text}")


class QueueCase(Confined):
    """A real queue with DECLARED guards. Its pids read as one stable identity, so a look never
    turns slow on a loaded machine and the count of looks stays exact."""

    def setUp(self):
        super().setUp()
        self.enterContext(mock.patch.object(lanes, "queue_cwd", return_value=self.root))
        self.enterContext(mock.patch.object(lanetest, "identity",
                                            return_value=("run", "/python")))
        self.enterContext(mock.patch.object(lanetest, "lease_holders", return_value=[]))
        lanes.show_queue(self.root, {"slots": 1, "load_limit": 1000000.0, "poll_s": 0.01},
                         out=noop)
        self.set_guards(DECLARED)

    def run_looks(self, looks, after_sleep=None, on_read=None, procs=None):
        """queued_run over `looks`, one per poll, the last repeating until the bound. The clocks
        move past the once-a-minute waiting line on every sleep, so each look says its line."""
        seen = types.SimpleNamespace(code=None, error=None, sleeps=0, reads=0, loads=0, notes=[])

        def current():
            return looks[min(seen.sleeps, len(looks) - 1)]

        def load():
            seen.loads += 1
            return (current()["load1"], current()["load5"], 0.0)

        def read(*_args, **_kwargs):
            seen.reads += 1
            if on_read is not None:
                on_read()
            now = current()
            if now["fail"] is not None:
                raise now["fail"]
            return (now["pressure"], now["free"])

        def sleep(_seconds):
            seen.sleeps += 1
            if after_sleep is not None:
                after_sleep(seen.sleeps)
            if seen.sleeps >= len(looks):
                raise EnoughLooks(f"no admission after {seen.sleeps} looks")

        with mock.patch.object(lanes, "read_memory_levels", create=True, side_effect=read):
            try:
                seen.code = lanes.queued_run(
                    "memjob", EXIT_SEVEN, root=self.root, load=load, sleep=sleep,
                    clock=lambda: seen.sleeps * 61.0, out=seen.notes.append, main=True, cores=8,
                    procs=procs or (lambda _: 1), sample_s=0.02,
                    wall=lambda: START_OF_WALL + seen.sleeps * 61.0,
                    environ={"PATH": os.environ["PATH"]})
            except BaseException as e:  # noqa: BLE001 - the case judges what ended the wait
                seen.error = e
        return seen

    def assertAdmittedAfter(self, seen, waits, what):
        self.assertEqual((seen.code, seen.sleeps), (7, waits),
                         f"{what}: wanted exit 7 after {waits} wait(s); {seen.reads} memory reads; "
                         f"error {seen.error!r}; said {seen.notes}")

    def waiting_line(self, seen):
        lines = [n for n in seen.notes if "waiting" in n]
        self.assertTrue(lines, f"no waiting line: {seen.notes}")
        return lines[0]

    def assertNames(self, line, word, reading, limit):
        self.assertIn(word, line.lower(), line)
        self.assertTrue(number_in(line, reading), f"reading {reading} not named: {line}")
        self.assertTrue(number_in(line, limit), f"limit {limit} not named: {line}")


class AdmissionWaits(QueueCase):
    def test_load1_over_its_limit_waits_until_it_crosses(self):
        """Catches: a new check reading load5 by mistake, or one made only before the wait."""
        seen = self.run_looks([look(load1=150.25), look(load1=122.5)])
        self.assertAdmittedAfter(seen, 1, "load1 150.25 over its limit 123")
        self.assertEqual(seen.reads, 2, "every look reads memory")
        self.assertNames(self.waiting_line(seen), "load1", 150.25, 123)

    def test_pressure_over_its_maximum_waits_until_it_crosses(self):
        """Catches: reading pressure once and keeping the value for the whole wait."""
        seen = self.run_looks([look(pressure=7), look(pressure=2)])
        self.assertAdmittedAfter(seen, 1, "pressure 7 over its maximum 3")
        self.assertNames(self.waiting_line(seen), "pressure", 7, 3)

    def test_free_memory_under_its_minimum_waits_until_it_crosses(self):
        """Catches: the comparison turned round, so plenty of free memory is what waits."""
        seen = self.run_looks([look(free=9), look(free=40)])
        self.assertAdmittedAfter(seen, 1, "free memory 9 under its minimum 17")
        self.assertNames(self.waiting_line(seen), "free", 9, 17)

    def test_two_failing_readings_are_both_named(self):
        """Catches: a line that stops at the first failing reading and hides the second."""
        seen = self.run_looks([look(pressure=7, free=9), look()])
        self.assertAdmittedAfter(seen, 1, "pressure and free memory both failing")
        line = self.waiting_line(seen)
        self.assertNames(line, "pressure", 7, 3)
        self.assertNames(line, "free", 9, 17)

    def test_clear_readings_admit_on_the_first_look(self):
        """Control beside the waits. Catches: a guard that always waits one poll."""
        seen = self.run_looks([look()])
        self.assertAdmittedAfter(seen, 0, "every reading clear")
        self.assertEqual(seen.reads, 1, "one look reads memory once")

    def test_load1_equal_to_its_limit_waits(self):
        """Equal WAITS: the rule says under, as the load5 check is strict. Catches: `<=`."""
        seen = self.run_looks([look(load1=123.0), look(load1=122.99)])
        self.assertAdmittedAfter(seen, 1, "load1 exactly at its limit")

    def test_pressure_equal_to_its_maximum_admits(self):
        """Equal PASSES: the rule says at most. Catches: `<`. One above it waits, so the check is
        not loosened to pass this case."""
        seen = self.run_looks([look(pressure=4), look(pressure=3)])
        self.assertAdmittedAfter(seen, 1, "pressure one over, then exactly at, its maximum")

    def test_free_memory_equal_to_its_minimum_admits(self):
        """Equal PASSES: the rule says at least. Catches: `>`. One below it waits, so the check is
        not loosened to pass this case."""
        seen = self.run_looks([look(free=16), look(free=17)])
        self.assertAdmittedAfter(seen, 1, "free memory one under, then exactly at, its minimum")

    def test_load5_over_its_limit_still_waits_with_the_new_readings_clear(self):
        """Catches: load1 replacing the load5 check rather than standing beside it."""
        lanes.show_queue(self.root, {"load_limit": 50.0}, out=noop)
        seen = self.run_looks([look(load5=60.0), look(load5=1.0)])
        self.assertAdmittedAfter(seen, 1, "load5 over its limit")
        self.assertGreaterEqual(seen.reads, 1, "the memory guard was never consulted")

    def test_declared_values_decide_not_compiled_ones(self):
        """Each reading waits under one declaration and passes under another. Catches: any limit
        compiled in, including one equal to what the host happens to declare."""
        for override, reading, waits in (
                ({"load1_limit": 100.0}, look(load1=150.0), 1),
                ({"load1_limit": 200.0}, look(load1=150.0), 0),
                ({"pressure_max": 0}, look(pressure=1), 1),
                ({"pressure_max": 5}, look(pressure=4), 0),
                ({"free_memory_min_pct": 50}, look(free=30), 1),
                ({"free_memory_min_pct": 5}, look(free=10), 0)):
            with self.subTest(override=override, waits=waits):
                self.set_guards({**DECLARED, **override})
                seen = self.run_looks([reading, look()])
                self.assertAdmittedAfter(seen, waits, f"{override} over {reading}")
                self.assertEqual(seen.reads, waits + 1, "every look reads memory")

    def test_a_free_minimum_of_100_is_a_good_declaration(self):
        """The edge of the percent range is valid, as one over it is not. Catches: `>= 100`
        refused along with the values past the range."""
        self.set_guards({**DECLARED, "free_memory_min_pct": 100})
        seen = self.run_looks([look(free=99), look(free=100)])
        self.assertAdmittedAfter(seen, 1, "free memory 99, then 100, under a minimum of 100")

    def test_a_waiter_reads_a_changed_declaration_between_looks(self):
        """The queue command may change a guard while jobs wait. Catches: a file read once, before
        the wait, which would make that change do nothing for anyone already waiting."""
        def raise_limit(sleeps):
            if sleeps == 1:
                self.set_guards({**DECLARED, "load1_limit": 200.0})
        seen = self.run_looks([look(load1=150.0), look(load1=150.0)], after_sleep=raise_limit)
        self.assertAdmittedAfter(seen, 1, "load1 limit raised while waiting")


class GuardsFileDuringAWait(QueueCase):
    BROKEN = (("removed", None), ("not json", b"{"),
              ("a bad value", json.dumps({**DECLARED, "pressure_max": -1}).encode()))

    def test_a_file_gone_bad_never_admits_and_is_said_each_look(self):
        """Readings clear from the second look on, so only the file holds the run back. Catches: a
        copy of the last good values kept for this case, which admits on a declaration nobody
        holds any more; and a failure said once, which reads like a machine that went quiet."""
        for label, raw in self.BROKEN:
            with self.subTest(file=label):
                self.set_guards(DECLARED)

                def go_bad(sleeps, raw=raw):
                    if sleeps == 1:
                        self.set_guards(raw)
                seen = self.run_looks([look(pressure=7), *[look()] * 4], after_sleep=go_bad)
                self.assertIsNone(seen.code, f"{label}: admitted: {seen.notes}")
                self.assertIsInstance(seen.error, EnoughLooks, f"{label}: {seen.notes}")
                said = [n for n in seen.notes if "guard" in n.lower()]
                self.assertGreaterEqual(len(said), 4, f"{label}: {seen.notes}")

    def test_a_file_gone_bad_keeps_waiting_until_the_deadline(self):
        """Catches: a bad file ending the wait at once, which turns one edit of a shared file into
        a failed run for everyone waiting."""
        lanes.show_queue(self.root, {"wait_s": 100.0}, out=noop)

        def go_bad(sleeps):
            if sleeps == 1:
                self.set_guards(b"{")
        seen = self.run_looks([look(pressure=7), *[look()] * 5], after_sleep=go_bad)
        self.assertIsNone(seen.code, f"admitted: {seen.notes}")
        self.assertIsInstance(seen.error, Exception, f"said {seen.notes}")
        self.assertGreaterEqual(seen.sleeps, 2, "it ended before the deadline")

    def test_a_repaired_file_admits_on_the_next_look(self):
        """Catches: treating one bad read as final for the rest of the wait."""
        def go_bad_then_good(sleeps):
            self.set_guards(b"{" if sleeps == 1 else DECLARED)
        seen = self.run_looks([look(pressure=7), look(), look()], after_sleep=go_bad_then_good)
        self.assertAdmittedAfter(seen, 2, "file bad on the second look, good on the third")

    def test_a_lowered_minimum_admits_on_the_next_look(self):
        """Lowering a guard is how a person lets a waiter through, so it must reach the waiter.
        Catches: a value cached before the wait, for this direction of change too."""
        self.set_guards({**DECLARED, "free_memory_min_pct": 50})

        def lower(sleeps):
            if sleeps == 1:
                self.set_guards({**DECLARED, "free_memory_min_pct": 20})
        seen = self.run_looks([look(free=30), look(free=30)], after_sleep=lower)
        self.assertAdmittedAfter(seen, 1, "free memory minimum lowered from 50 to 20 at 30 free")


class MemoryReadFails(QueueCase):
    def test_a_failed_read_waits_says_so_and_the_next_good_read_admits(self):
        """Catches: handling only the timeout, so another failure ends the run; and treating an
        unknown reading as clear, which admits exactly when the machine cannot answer."""
        for failure in (lanes.LaneError("fixture: sysctl failed"),
                        OSError("fixture: sysctl failed"),
                        subprocess.TimeoutExpired(["sysctl"], 2),
                        ValueError("fixture: sysctl printed nothing")):
            with self.subTest(failure=repr(failure)):
                seen = self.run_looks([look(fail=failure), look()])
                self.assertAdmittedAfter(seen, 1, f"memory read raising {failure!r}")
                self.assertEqual(seen.reads, 2)
                self.assertIn("memory", self.waiting_line(seen).lower())

    def test_a_read_that_keeps_failing_keeps_waiting_and_says_so_each_look(self):
        """Catches: a bound on failed reads that turns a slow machine into a failed run."""
        seen = self.run_looks([look(fail=OSError("fixture: sysctl failed"))] * 6)
        self.assertIsNone(seen.code, f"admitted on an unreadable machine: {seen.notes}")
        self.assertIsInstance(seen.error, EnoughLooks, seen.notes)
        lines = [n for n in seen.notes if "waiting" in n and "memory" in n.lower()]
        self.assertEqual(len(lines), 6, seen.notes)
        self.assertEqual(self.state()["waiters"], [], "the ticket left the queue")

    def test_a_failing_read_ends_only_at_the_runs_own_deadline(self):
        """The one thing that ends a wait still ends this one, and memory is named among what it
        says. Catches: a failed read skipping the deadline check, so a finite wait never expires."""
        lanes.show_queue(self.root, {"wait_s": 100.0}, out=noop)
        seen = self.run_looks([look(fail=OSError("fixture: sysctl failed"))] * 5)
        self.assertIsNone(seen.code, f"admitted on an unreadable machine: {seen.notes}")
        self.assertIsInstance(seen.error, Exception, f"said {seen.notes}")
        self.assertIn("memory", " ".join([*seen.notes, str(seen.error)]).lower())

    def test_an_interrupt_during_a_read_ends_the_wait(self):
        """Catches: `except BaseException` round the read, which makes a wait uninterruptible."""
        seen = self.run_looks([look(fail=KeyboardInterrupt())] * 3)
        self.assertIsInstance(seen.error, KeyboardInterrupt,
                              f"exit {seen.code}, reads {seen.reads}, said {seen.notes}")
        self.assertEqual(seen.reads, 1)
        self.assertEqual(self.state()["waiters"], [], "the ticket left the queue")


class ReadsHoldNoLock(QueueCase):
    def lock_is_free(self):
        with open(os.path.join(self.root, lanes.QUEUE_LOCK), "a+") as lock:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                return False
            fcntl.flock(lock, fcntl.LOCK_UN)
            return True

    def test_the_memory_read_holds_no_queue_lock(self):
        """A hung sysctl under the lock would stop every run on the machine. The control proves
        this probe sees a held lock. Catches: reading inside the `with queue_state` block."""
        self.assertTrue(self.lock_is_free())
        with lanes.queue_state(self.root):
            self.assertFalse(self.lock_is_free(), "the probe cannot see a held lock")
        self.assertTrue(self.lock_is_free())
        free_at_read = []
        seen = self.run_looks([look(pressure=7), look()],
                              on_read=lambda: free_at_read.append(self.lock_is_free()))
        self.assertEqual(free_at_read, [True, True],
                         f"exit {seen.code}, one entry per memory read, True when the lock is free")


class GuardsFileRefuses(QueueCase):
    # `lanes.main` takes no sleep, and a queue this suite minted has no deadline, so a wrong refusal
    # or a wrong catch of the reader's failure would wait for ever. Far past one look's work: only a
    # run that was never going to be admitted meets it, and fails at its assertion.
    RUN_DEADLINE_S = 30.0

    def setUp(self):
        super().setUp()
        lanes.show_queue(self.root, {"wait_s": self.RUN_DEADLINE_S}, out=noop)

    def run_cli(self):
        """`lanes.py run` of a command that leaves a mark; the memory reader must not be reached."""
        marker = os.path.join(self.box, "started")
        with contextlib.suppress(FileNotFoundError):
            os.remove(marker)
        with mock.patch.object(lanes, "read_memory_levels", create=True,
                               side_effect=AssertionError("the wait began")) as reader:
            got = attempt(lambda: lanes.main(
                ["run", "--main", "memjob", "--", sys.executable, "-c",
                 f"open({marker!r}, 'w').close()"]))
        return got, os.path.exists(marker), reader.call_count

    def assertRefusedRun(self, label):
        before = self.state_bytes()
        got, started, reads = self.run_cli()
        self.assertFalse(started, f"{label}: the command started, exit {exit_code(got)}")
        self.assertRefusal(got, label)
        self.assertNamesQueueCommand(got.text)
        self.assertIn(GUARDS, got.text)
        self.assertEqual(reads, 0, f"{label}: the wait began")
        self.assertEqual(self.state_bytes(), before, f"{label}: the queue state moved")

    def test_a_missing_file_refuses_run_before_any_wait(self):
        """Catches: a compiled default standing in for an undeclared guard."""
        self.set_guards(None)
        self.assertRefusedRun("no guards file")

    def test_every_bad_file_refuses_run_before_any_wait(self):
        """Catches: a validator that checks only some keys, takes true as 1, lets NaN through where
        every comparison with it is false, or takes a value past its unit: a percent over 100, part
        of a byte or of a pressure level."""
        for label, raw in bad_guard_files():
            with self.subTest(file=label):
                self.set_guards(raw)
                self.assertRefusedRun(label)

    def test_a_missing_file_on_a_new_queue_writes_no_state(self):
        """Catches: a check made after the first `queue_state`, which creates the state file."""
        self.set_guards(None)
        os.remove(self.state_path())
        got, started, _reads = self.run_cli()
        self.assertFalse(started, f"the command started, exit {exit_code(got)}")
        self.assertRefusal(got)
        self.assertFalse(os.path.exists(self.state_path()), "the refusal wrote queue state")

    def test_queued_run_itself_refuses_before_a_ticket_or_a_load_read(self):
        """Catches: a refusal inside the wait loop, whose ticket `finally` then removes, leaving
        the same bytes behind; and a check in `main` alone, which a direct caller walks past."""
        self.set_guards(None)
        with mock.patch.object(lanes, "queue_prune", wraps=lanes.queue_prune) as prune:
            seen = self.run_looks([look()])
        self.assertIsInstance(seen.error, REFUSALS, f"exit {seen.code}: {seen.notes}")
        self.assertNamesQueueCommand(str(seen.error))
        self.assertEqual((seen.loads, seen.reads, seen.sleeps), (0, 0, 0))
        prune.assert_not_called()

    def test_a_good_file_runs_and_zero_is_a_good_pressure_maximum(self):
        """Control beside the refusals. Catches: a validator that refuses pressure_max 0 as it
        rightly refuses the other zeros. The load limit is out of reach: this path reads the host's
        real load."""
        self.set_guards({**DECLARED, "load1_limit": 1000000.0, "pressure_max": 0})
        marker = os.path.join(self.box, "started")
        with mock.patch.object(lanes, "read_memory_levels", create=True,
                               return_value=(0, 90)) as reader:
            got = attempt(lambda: lanes.main(
                ["run", "--main", "memjob", "--", sys.executable, "-c",
                 f"open({marker!r}, 'w').close()"]))
        self.assertEqual(exit_code(got), 0, got.text)
        self.assertTrue(os.path.exists(marker), got.text)
        self.assertGreaterEqual(reader.call_count, 1, "the memory guard was never consulted")

    def launch_app(self):
        calls = []

        def spy(name, value=None):
            def called(*_args, **_kwargs):
                calls.append(name)
                return value
            return called

        class FakeWatch:
            pids = set()

            def start(self):
                calls.append("watch")
                return self

            def stop(self):
                return {}
        got = attempt(lambda: lanes.launch_app(
            "memjob", "/x/App.app", {"identifier": BUNDLE}, "/x/data", root=self.root, watch_s=0,
            launch=spy("launch", os.getpid()), park=spy("park", "parked"), sleep=noop,
            watch=lambda _ids: FakeWatch(), keep=spy("keep"), owner=os.getpid(),
            tie=spy("tie", 4343)))
        return got, calls

    def test_launch_app_launches_with_a_good_file(self):
        """Control: the launch path below is the live one. Passes before and after the guard."""
        got, calls = self.launch_app()
        self.assertIsNone(got.error, got.text)
        self.assertIn("launch", calls)

    def test_a_bad_file_refuses_launch_app_before_anything_starts(self):
        """Catches: a check after the launch, or one that treats only `lanes.py run` as guarded."""
        for label, raw in [("no file", None), *bad_guard_files()[:6]]:
            with self.subTest(file=label):
                self.set_guards(raw)
                got, calls = self.launch_app()
                self.assertEqual(calls, [], f"{label}: {got.text}")
                self.assertRefusal(got, label)
                self.assertNamesQueueCommand(got.text)

    def app_cli(self, *flags, settle=None):
        with mock.patch.object(lanes, "settle_owed", side_effect=settle), \
                mock.patch.object(lanes, "owner_pid", return_value=os.getpid()), \
                mock.patch.object(lanes, "app_backend", return_value=(False, "fixture")), \
                mock.patch.object(lanes, "shared_bundle", side_effect=Reached("shared build")), \
                mock.patch.object(lanes, "build_app", side_effect=Reached("build")):
            return attempt(lambda: lanes.main(["app", "memjob", *flags]))

    def test_the_app_command_refuses_a_bad_file_before_it_settles_or_builds(self):
        """A launch that will refuse should not cost a reseed or minutes of cargo first, as
        `--env-from` is checked before the build. Catches: a check only in `launch_app`, after the
        build, or one between the settle and the build."""
        self.assertIsInstance(self.app_cli().error, Reached, "control: a good file reaches build")
        for label, raw in (("no file", None), ("not json", b"{")):
            with self.subTest(file=label):
                self.set_guards(raw)
                got = self.app_cli(settle=Reached("settle"))
                self.assertNotIsInstance(got.error, Reached, f"{label}: it went on: {got.text}")
                self.assertRefusal(got, label)
                self.assertNamesQueueCommand(got.text)

    def test_the_app_command_says_a_missing_env_key_before_the_guards(self):
        """Both are known at once, and the key is the one a person can only fix in their own shell.
        Catches: the guards read first, which hides the key behind a second failed launch; and the
        key still read after the settle, which leaves the guards behind the settle too."""
        self.set_guards(None)
        key = "MEMGUARD_NO_SUCH_KEY"
        got = self.app_cli("--env-from", key, settle=Reached("settle"))
        self.assertNotIsInstance(got.error, Reached, f"it settled first: {got.text}")
        self.assertRefusal(got)
        self.assertIn(key, got.text)
        self.assertNotIn(GUARDS, got.text)

    def test_the_app_command_with_no_launch_needs_no_file(self):
        """Control. No test app runs, so no guard applies. Catches: a check placed ahead of the
        `--no-launch` branch."""
        self.set_guards(None)
        self.assertIsInstance(self.app_cli("--no-launch").error, Reached,
                              "a build alone was refused")

    def open_binary(self):
        launch = mock.MagicMock(side_effect=Reached("launched"))
        with mock.patch.multiple(focus, lane_env=lambda job, extra: ({}, []),
                                 wrap_binary=mock.MagicMock(return_value="/x/A.app"),
                                 launch=launch, Watch=mock.MagicMock()):
            got = attempt(lambda: focus.main(
                ["open-binary", "/x/hylla-app", "--bundle-id", BUNDLE, "--job", "memjob",
                 "--owner-pid", str(os.getpid())]))
        return got, launch.call_count

    def test_open_binary_refuses_a_bad_file_before_it_launches(self):
        """It starts a test app as `lanes.py app` does, and the same memory limit protects the
        machine from it. Catches: a check on the `lanes.py` route alone. The control shows the route
        reaches the launch with a good file."""
        got, launches = self.open_binary()
        self.assertEqual(launches, 1, f"control: {got.text}")
        for label, raw in (("no file", None), ("not json", b"{")):
            with self.subTest(file=label):
                self.set_guards(raw)
                got, launches = self.open_binary()
                self.assertEqual(launches, 0, f"{label}: it launched: {got.text}")
                self.assertRefusal(got, label)
                self.assertNamesQueueCommand(got.text)

    def test_release_and_queue_never_refuse(self):
        """Both are how a person gets out of the very pressure these guards report. Control.
        Catches: a guard check placed where every command passes it."""
        self.set_guards(None)
        empty = {"killed": [], "gone": [], "sims": [], "deleted": [], "kept": [], "failed": [],
                 "notes": []}
        with mock.patch.object(lanes, "read_memory_levels", create=True, return_value=(99, 1)):
            with mock.patch.object(lanetest, "release", return_value=empty) as release:
                got = attempt(lambda: lanes.main(["release", "memjob"]))
            self.assertEqual(exit_code(got), 0, got.text)
            release.assert_called_once()
            got = attempt(lambda: lanes.main(["queue"]))
            self.assertEqual(exit_code(got), 0, got.text)
            got = attempt(lambda: lanetest.release(
                "memjob", self.root, lsof=lambda: "p1\nfcwd\nn/nowhere\n",
                sim_runner=lambda argv: (0, json.dumps({"devices": {}}), "")))
            self.assertIsNone(got.error, got.text)


class QueueCommand(QueueCase):
    WANTED = {"load1_limit": 44.5, "pressure_max": 2, "free_memory_min_pct": 21,
              "app_memory_limit_bytes": 7000000}

    def queue(self, *flags):
        return attempt(lambda: lanes.main(["queue", *flags]))

    def all_flags(self, values=None):
        return [f"{FLAG_OF[k]}={v}" for k, v in (values or self.WANTED).items()]

    def busy_queue(self):
        """One real holder, its slot lock held, and one waiter."""
        lease = lanes.queue_slot(self.root, 0)
        self.addCleanup(lease.close)
        with lanes.queue_state(self.root) as state:
            state["holders"].append({"pid": os.getpid(), "identity": ["run", "/python"],
                                     "job": "holder", "token": "priority-v1:holder", "slot": 0})
            state["waiters"].append({"pid": os.getpid(), "identity": ["run", "/python"],
                                     "job": "waiter", "token": "priority-v1:waiter"})
        self.enterContext(mock.patch.object(lanes, "queue_holder", return_value="job holder"))

    def assertPrintsEveryValue(self, text, values):
        # Beside its key: a bare 3 would also be found in some other setting.
        for key, value in values.items():
            self.assertRegex(text, rf"{key}\W+{number_pattern(value)}")

    def test_all_four_declare_while_a_holder_and_a_waiter_exist(self):
        """Older readers hold this state open and refuse keys they do not know. Catches: guards
        stored in `settings`, which changes the state's bytes and breaks them; and applying the
        idle-only rule to these flags."""
        self.busy_queue()
        self.set_guards(None)
        before = self.state_bytes()
        got = self.queue(*self.all_flags())
        self.assertEqual(exit_code(got), 0, got.text)
        with open(self.guards_path) as fh:
            self.assertEqual(json.load(fh), self.WANTED)
        self.assertEqual(self.state_bytes(), before, "the queue state moved")
        self.assertPrintsEveryValue(got.text, self.WANTED)
        self.assertEqual(self.state()["holders"][0]["job"], "holder")
        self.assertEqual(self.state()["waiters"][0]["job"], "waiter")
        got = self.queue("--load1-limit=55")
        self.assertEqual(exit_code(got), 0, got.text)
        with open(self.guards_path) as fh:
            self.assertEqual(json.load(fh), {**self.WANTED, "load1_limit": 55})
        self.assertEqual(self.state_bytes(), before, "the queue state moved")

    def test_a_partial_first_declaration_is_refused_naming_what_is_missing(self):
        """The usage block is set aside, since it lists every flag whatever is missing, and a flag
        that was given must not be named as what is owed. Catches: writing what was given, which
        leaves a file every run then refuses; and a refusal that recites all four, which tells the
        reader nothing about the next command."""
        self.set_guards(None)
        before = self.state_bytes()
        keys = list(self.WANTED)
        subsets = [[k] for k in keys] + [[k for k in keys if k != gone] for gone in keys]
        for subset in subsets:
            with self.subTest(given=subset):
                got = self.queue(*self.all_flags({k: self.WANTED[k] for k in subset}))
                self.assertNotEqual(exit_code(got), 0, got.text)
                said = without_usage(got.text)
                for key in set(keys) - set(subset):
                    self.assertTrue(FLAG_OF[key] in said or key in said,
                                    f"the missing {key} is not named: {said}")
                for key in subset:
                    self.assertFalse(FLAG_OF[key] in said or key in said,
                                     f"the given {key} is named as owed: {said}")
                self.assertFalse(os.path.exists(self.guards_path), "a partial file was written")
                self.assertEqual(self.state_bytes(), before)

    def test_a_good_value_lands_and_every_bad_one_leaves_the_files_alone(self):
        """The good value first shows these flags exist, so a refusal below means the value, not
        an unknown flag. Catches: writing before validating, validating one flag of two, and a
        refused guard flag whose `--slots` beside it still lands."""
        got = self.queue("--load1-limit=55")
        self.assertEqual(exit_code(got), 0, got.text)
        self.set_guards(DECLARED)
        guards, state, listing = self.guards_bytes(), self.state_bytes(), set(os.listdir(self.root))
        for flags in (["--load1-limit=nan"], ["--load1-limit=inf"], ["--load1-limit=-inf"],
                      ["--load1-limit=0"], ["--load1-limit=-1"], ["--load1-limit=abc"],
                      ["--pressure-max=-1"], ["--pressure-max=nan"], ["--pressure-max=inf"],
                      ["--pressure-max=abc"], ["--pressure-max=2.5"],
                      ["--free-memory-min-pct=0"], ["--free-memory-min-pct=-1"],
                      ["--free-memory-min-pct=nan"], ["--free-memory-min-pct=abc"],
                      ["--free-memory-min-pct=inf"], ["--free-memory-min-pct=101"],
                      ["--app-memory-limit-bytes=0"], ["--app-memory-limit-bytes=-1"],
                      ["--app-memory-limit-bytes=nan"], ["--app-memory-limit-bytes=abc"],
                      ["--app-memory-limit-bytes=inf"], ["--app-memory-limit-bytes=5000000.5"],
                      ["--load1-limit=55", "--pressure-max=-1"],
                      ["--slots=2", "--load1-limit=-1"]):
            with self.subTest(flags=flags):
                got = self.queue(*flags)
                self.assertNotEqual(exit_code(got), 0, got.text)
                self.assertEqual(self.guards_bytes(), guards, "the guards file moved")
                self.assertEqual(self.state_bytes(), state, "the queue state moved")
                self.assertEqual(set(os.listdir(self.root)), listing, "a temporary file stayed")

    def assertRefusalLeavesBothFiles(self, flags):
        def guards():
            return self.guards_bytes() if os.path.exists(self.guards_path) else None
        before, state, listing = guards(), self.state_bytes(), set(os.listdir(self.root))
        got = self.queue(*flags)
        self.assertNotEqual(exit_code(got), 0, got.text)
        self.assertEqual(guards(), before, "the guards file moved")
        self.assertEqual(self.state_bytes(), state, "the queue state moved")
        self.assertEqual(set(os.listdir(self.root)), listing, "a temporary file stayed")

    def test_good_guard_flags_beside_a_refused_sibling_write_neither_file(self):
        """The refused flag is the sibling here, so the guard values all pass their own check; the
        last step shows those same flags land alone. With no file, all four, since fewer refuse for
        their own reason. Catches: the guards written before a sibling's check, which declares
        limits on a command that said it failed."""
        for declared in (DECLARED, None):
            guard_flags = ([["--load1-limit=55"], self.all_flags()] if declared
                           else [self.all_flags()])
            for flags in guard_flags:
                for sibling in ("--slots=0", "--slots=-1", "--slots=abc", "--load-limit=0",
                                "--wait-s=0", "--poll-s=0", "--simulator-weight=0",
                                "--budget-capacity=0"):
                    with self.subTest(file=declared is not None, flags=flags, sibling=sibling):
                        self.set_guards(declared)
                        self.assertRefusalLeavesBothFiles([*flags, sibling])
        self.set_guards(None)
        got = self.queue(*self.all_flags())
        self.assertEqual(exit_code(got), 0, got.text)
        with open(self.guards_path) as fh:
            self.assertEqual(json.load(fh), self.WANTED)

    def test_good_guard_flags_beside_a_sibling_a_busy_queue_refuses_write_neither_file(self):
        """Each sibling's value is good and only the holder and waiter refuse it, a later check than
        a bad value's. Guards alone may change on a busy queue, and these may not ride along.
        Catches: the guards written between the value checks and the idle checks."""
        self.busy_queue()
        for declared in (DECLARED, None):
            for sibling in ("--wait-s=5", "--poll-s=1", "--budget-capacity=4",
                            "--simulator-weight=2"):
                with self.subTest(file=declared is not None, sibling=sibling):
                    self.set_guards(declared)
                    self.assertRefusalLeavesBothFiles([*self.all_flags(), sibling])

    def test_zero_is_a_good_pressure_maximum_here_too(self):
        """Catches: one positive-number rule applied to all four."""
        got = self.queue("--pressure-max=0")
        self.assertEqual(exit_code(got), 0, got.text)
        with open(self.guards_path) as fh:
            self.assertEqual(json.load(fh), {**DECLARED, "pressure_max": 0})

    def test_100_is_a_good_free_memory_minimum_here_too(self):
        """Catches: the flag refusing the top of the range the file accepts."""
        got = self.queue("--free-memory-min-pct=100")
        self.assertEqual(exit_code(got), 0, got.text)
        with open(self.guards_path) as fh:
            self.assertEqual(json.load(fh), {**DECLARED, "free_memory_min_pct": 100})

    def test_all_four_flags_replace_a_malformed_file(self):
        """The refusal tells the reader to run this command, so it must repair what it complains
        of. Catches: a command that reads the old file first and refuses on it."""
        self.set_guards(b"{")
        got = self.queue("--load1-limit=55")
        self.assertNotEqual(exit_code(got), 0, "one flag cannot complete a malformed file")
        self.assertEqual(self.guards_bytes(), b"{")
        got = self.queue(*self.all_flags())
        self.assertEqual(exit_code(got), 0, got.text)
        with open(self.guards_path) as fh:
            self.assertEqual(json.load(fh), self.WANTED)

    def test_the_plain_command_prints_every_declared_value(self):
        """Catches: printing guards only when a flag changed them."""
        got = self.queue()
        self.assertEqual(exit_code(got), 0, got.text)
        self.assertPrintsEveryValue(got.text, DECLARED)

    def test_the_plain_command_still_works_with_no_file(self):
        """Control: this is how anyone reads a queue before declaring. Catches: the run's refusal
        reused in the path that prints the queue."""
        self.set_guards(None)
        got = self.queue()
        self.assertEqual(exit_code(got), 0, got.text)

    def test_history_shows_every_reading_at_admission_and_the_block(self):
        """A morning's slow queue is read from this line alone. Each value differs from what the
        guards declare, so a printed limit cannot pass for a reading. Catches: readings kept only
        for the waiting line, and a block counted from the wrong start, which would read zero."""
        seen = self.run_looks([look(pressure=7), look(load1=11.5, pressure=2, free=66)])
        self.assertAdmittedAfter(seen, 1, "pressure over, then clear")
        got = self.queue("--history")
        self.assertEqual(exit_code(got), 0, got.text)
        for word, value in (("load1", 11.5), ("free", 66), ("pressure", 2),
                            ("(?:block|wait)", 61)):
            self.assertRegex(got.text, rf"(?i){word}[\w ]*?\W+{number_pattern(value)}",
                             f"{word} {value} is not in the history: {got.text}")


class SwapOnTheLines(QueueCase):
    """Swap is printed for the next freeze's log, and decides nothing: no threshold has been measured."""

    def admitted_line(self, seen):
        lines = [n for n in seen.notes if "admitted" in n]
        self.assertTrue(lines, f"no admitted line: {seen.notes}")
        return lines[0]

    def test_the_waiting_and_admitted_lines_both_name_swap(self):
        """Catches: swap on one line only, and used and total crossed."""
        with mock.patch.object(lanes, "read_swap_usage", create=True, return_value=(300.5, 1024.0)):
            seen = self.run_looks([look(load1=150.25), look(load1=122.5)])
        self.assertAdmittedAfter(seen, 1, "load1 over its limit, then under")
        self.assertIn("swap used 300.5 of 1024 M", self.waiting_line(seen))
        self.assertIn("swap used 300.5 of 1024 M", self.admitted_line(seen))

    def test_full_swap_holds_nothing(self):
        """Catches: the print line growing into a guard no measurement backs."""
        with mock.patch.object(lanes, "read_swap_usage", create=True, return_value=(1024.0, 1024.0)):
            seen = self.run_looks([look()])
        self.assertAdmittedAfter(seen, 0, "swap full, every guard clear")
        self.assertIn("swap used 1024 of 1024 M", self.admitted_line(seen))

    def test_a_failed_swap_read_holds_nothing_and_says_so(self):
        """Catches: a failed read ending the run or holding admission, as a memory read does, and a
        failure printed as a reading."""
        with mock.patch.object(lanes, "read_swap_usage", create=True,
                               side_effect=lanes.LaneError("swap reader broke")):
            seen = self.run_looks([look()])
        self.assertAdmittedAfter(seen, 0, "swap unread, every guard clear")
        line = self.admitted_line(seen)
        self.assertIn("swap unread", line)
        self.assertIn("swap reader broke", line)

    def test_a_sysctl_that_cannot_start_or_hangs_holds_nothing(self):
        """Catches: only a reader's own refusal handled, so a missing tool or a hang ends the look,
        and with it the run."""
        for failure in (FileNotFoundError("no sysctl"),
                        subprocess.TimeoutExpired("sysctl", 10)):
            with self.subTest(failure=repr(failure)):
                with mock.patch.object(lanes, "read_swap_usage", create=True, side_effect=failure):
                    seen = self.run_looks([look()])
                self.assertAdmittedAfter(seen, 0, f"swap read raised {failure!r}")
                self.assertIn("swap unread", self.admitted_line(seen))

    def test_a_failed_memory_read_still_names_swap(self):
        """The look that cannot read memory is the look whose swap reading is most wanted."""
        with mock.patch.object(lanes, "read_swap_usage", create=True, return_value=(300.5, 1024.0)):
            seen = self.run_looks([look(fail=lanes.LaneError("memory read broke")), look()])
        self.assertAdmittedAfter(seen, 1, "memory unread, then read")
        self.assertIn("swap used 300.5 of 1024 M", self.waiting_line(seen))


class SimBootWaitsOnTheGuards(QueueCase):
    """A direct `lanes.py sim` boot takes the queue's look at the machine, since a boot spikes load
    and memory like any run. One boot slot, the real guards file, a stand-in memory read."""

    BOOT_LIMIT = 76.0

    def setUp(self):
        super().setUp()
        lanes.write_sim_boot_limit(self.root, self.BOOT_LIMIT)

    def boot(self, looks, wait_s=3):
        seen = types.SimpleNamespace(entered=False, error=None, sleeps=0, said="")

        def current():
            return looks[min(seen.sleeps, len(looks) - 1)]

        def load():
            return (current()["load1"], current()["load5"], 0.0)

        def read(*_args, **_kwargs):
            if current()["fail"] is not None:
                raise current()["fail"]
            return (current()["pressure"], current()["free"])

        def sleep(_seconds):
            seen.sleeps += 1

        out = io.StringIO()
        with mock.patch.object(lanes, "read_memory_levels", create=True, side_effect=read), \
                contextlib.redirect_stdout(out):
            try:
                with lanes.sim_boot_slot("memjob", self.root, load=load, wait_s=wait_s, poll_s=1,
                                         sleep=sleep, clock=lambda: float(seen.sleeps)):
                    seen.entered = True
            except lanes.LaneError as e:
                seen.error = e
        seen.said = out.getvalue()
        return seen

    def assertBootedAfter(self, seen, waits, what):
        self.assertEqual((seen.entered, seen.sleeps, seen.error), (True, waits, None),
                         f"{what}: {seen.said}")

    def test_a_clear_machine_boots_at_once(self):
        """The control: every hold below is the guards', not this harness's."""
        self.assertBootedAfter(self.boot([look()]), 0, "all clear")

    def test_load1_over_its_limit_holds_a_boot(self):
        over = DECLARED["load1_limit"] + 1
        seen = self.boot([look(load1=over), look()])
        self.assertBootedAfter(seen, 1, "load1 over, then under")
        self.assertIn("load1", seen.said)

    def test_the_boot_limit_holds_under_what_a_run_is_admitted_at(self):
        """Two boots at once took load1 to about 700, so a boot holds lower than a run. Catches: a
        boot judged by `load1_limit` alone."""
        between = (self.BOOT_LIMIT + DECLARED["load1_limit"]) / 2
        seen = self.boot([look(load1=between), look(load1=self.BOOT_LIMIT), look()])
        self.assertBootedAfter(seen, 2, "over the boot limit, at it, then under")
        self.assertIn("boot limit 76", seen.said)

    def test_a_changed_boot_limit_counts_on_the_next_look(self):
        """It may be raised while a boot waits, as the run guards may."""
        calls = []

        def declared_during_the_wait():
            calls.append(1)
            return (100.0, 0.0, 0.0)
        with mock.patch.object(lanes, "read_memory_levels", create=True, return_value=(0, 90)), \
                contextlib.redirect_stdout(io.StringIO()):
            with lanes.sim_boot_slot(
                    "memjob", self.root, load=declared_during_the_wait, wait_s=3, poll_s=1,
                    sleep=lambda _s: lanes.write_sim_boot_limit(self.root, 110.0),
                    clock=lambda: float(len(calls))):
                pass
        self.assertEqual(len(calls), 2)

    def test_load1_alone_is_compared_so_load5_holds_nothing(self):
        """The queue's `load_limit` is a 5-minute figure, and this was its 1-minute comparison.
        Catches: that limit still holding a boot, in either spelling."""
        lanes.show_queue(self.root, {"load_limit": 1.0}, out=noop)
        self.assertBootedAfter(self.boot([look(load1=50.0, load5=9999.0)]), 0, "load5 and load_limit")

    def test_no_declared_boot_limit_boots_nothing_and_says_how(self):
        """No value is compiled in. Catches: a missing or bad file read as no limit."""
        path = os.path.join(self.root, lanetest.SIM_BOOT_FILE)
        for label, body in (("missing", None), ("not json", "x"), ("other key", '{"a": 1}'),
                            ("an extra key", '{"sim_boot_load1_limit": 76, "a": 1}'),
                            ("no object", "5"),
                            ("zero", '{"sim_boot_load1_limit": 0}'),
                            ("a bool", '{"sim_boot_load1_limit": true}'),
                            ("text", '{"sim_boot_load1_limit": "76"}')):
            with self.subTest(case=label):
                with contextlib.suppress(FileNotFoundError):
                    os.remove(path)
                if body is not None:
                    with open(path, "w", encoding="utf-8") as fh:
                        fh.write(body)
                seen = self.boot([look()])
                self.assertFalse(seen.entered, seen.said)
                self.assertIn("boot limit unreadable", str(seen.error))
        os.remove(path)
        self.assertIn("--sim-boot-load1-limit", str(self.boot([look()]).error))
        # A raw error here would end the boot's wait with no words of its own.
        os.mkdir(path)
        seen = self.boot([look()])
        self.assertFalse(seen.entered, seen.said)
        self.assertIn("boot limit unreadable", str(seen.error))
        os.rmdir(path)

    def test_the_slot_is_held_through_the_boot(self):
        """Two boots at once took load1 to about 700, which is this slot's whole reason. Catches:
        the lock let go before the body runs."""
        with mock.patch.object(lanes, "read_memory_levels", create=True, return_value=(0, 90)):
            with lanes.sim_boot_slot("memjob", self.root, load=lambda: (1.0, 1.0, 0.0), wait_s=0):
                with open(os.path.join(self.root, lanes.SIM_BOOT_LOCK), "a+") as other:
                    with self.assertRaises(BlockingIOError):
                        fcntl.flock(other, fcntl.LOCK_EX | fcntl.LOCK_NB)
            with open(os.path.join(self.root, lanes.SIM_BOOT_LOCK), "a+") as other:
                fcntl.flock(other, fcntl.LOCK_EX | fcntl.LOCK_NB)

    def queue_verb(self, *flags):
        return subprocess.run([sys.executable, "-B", lanes.__file__, "queue", *flags],
                              capture_output=True, text=True, timeout=60, env=os.environ)

    def test_a_refused_flag_beside_the_limit_leaves_every_file_as_it_was(self):
        """Catches: a limit written before the queue's own refusal, either way round."""
        guards = self.guards_bytes()
        bad = self.queue_verb("--load1-limit=0", "--sim-boot-load1-limit=64")
        self.assertNotEqual(bad.returncode, 0, bad.stdout)
        self.assertEqual(lanetest.read_sim_boot_limit(self.root), self.BOOT_LIMIT)
        bad = self.queue_verb("--load1-limit=55", "--sim-boot-load1-limit=0")
        self.assertNotEqual(bad.returncode, 0, bad.stdout)
        self.assertEqual(self.guards_bytes(), guards)
        self.assertEqual(lanetest.read_sim_boot_limit(self.root), self.BOOT_LIMIT)

    def test_a_plain_queue_shows_the_limit_or_why_there_is_none(self):
        """Catches: a limit no one can read, and a missing one that looks like none is needed."""
        shown = self.queue_verb()
        self.assertEqual(shown.returncode, 0, shown.stdout + shown.stderr)
        self.assertIn("queue sim boot: load1 limit 76", shown.stdout)
        os.remove(os.path.join(self.root, lanetest.SIM_BOOT_FILE))
        shown = self.queue_verb()
        self.assertEqual(shown.returncode, 0, shown.stdout + shown.stderr)
        self.assertIn("queue sim boot: none in force", shown.stdout)

    def test_the_queue_verb_declares_the_boot_limit(self):
        """The refusal names this command, so it must work. Catches: a limit no one can set."""
        done = subprocess.run([sys.executable, "-B", lanes.__file__, "queue",
                               "--sim-boot-load1-limit=64"], capture_output=True, text=True,
                              timeout=60, env=os.environ)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual(lanetest.read_sim_boot_limit(self.root), 64.0)
        self.assertIn("queue sim boot: load1 limit 64", done.stdout)
        bad = self.queue_verb("--sim-boot-load1-limit=0")
        self.assertNotEqual(bad.returncode, 0, bad.stdout)
        self.assertEqual(lanetest.read_sim_boot_limit(self.root), 64.0)
        fraction = self.queue_verb("--sim-boot-load1-limit=76.5")
        self.assertEqual(fraction.returncode, 0, fraction.stdout + fraction.stderr)
        self.assertEqual(lanetest.read_sim_boot_limit(self.root), 76.5)

    def test_pressure_over_its_maximum_holds_a_boot(self):
        seen = self.boot([look(pressure=DECLARED["pressure_max"] + 1), look()])
        self.assertBootedAfter(seen, 1, "pressure over, then at")
        self.assertIn("pressure", seen.said)

    def test_free_memory_under_its_minimum_holds_a_boot(self):
        seen = self.boot([look(free=DECLARED["free_memory_min_pct"] - 1), look()])
        self.assertBootedAfter(seen, 1, "free under, then over")
        self.assertIn("free memory", seen.said)

    def test_a_failed_memory_read_means_no_boot_on_that_look(self):
        """Catches: a read that cannot answer taken as a healthy machine."""
        seen = self.boot([look(fail=lanes.LaneError("sysctl broke")), look()])
        self.assertBootedAfter(seen, 1, "memory unread, then read")
        self.assertIn("sysctl broke", seen.said)

    def test_a_bad_guards_file_boots_nothing_and_says_so(self):
        """It ends as the wait's own refusal, so `devices.main` reports it like any other, with no
        raw error from the guards reader."""
        self.set_guards(b"not json")
        seen = self.boot([look()])
        self.assertFalse(seen.entered, seen.said)
        self.assertIsInstance(seen.error, lanes.LaneError)
        self.assertRegex(str(seen.error), "guards")

    def test_a_wait_that_runs_out_names_the_reading_and_frees_the_slot(self):
        seen = self.boot([look(free=1)])
        self.assertFalse(seen.entered, seen.said)
        self.assertRegex(str(seen.error), "free memory 1%")
        self.assertBootedAfter(self.boot([look()]), 0, "the next boot, after a refusal")


class OlderStateShape(QueueCase):
    def test_the_state_keeps_exactly_its_keys_through_a_guarded_admission(self):
        """A running older reader refuses any key it does not know. Read during the hold, when an
        admission's writes are on disk. Catches: recording the readings on the holder or in
        `settings`, and a validator widened to accept them."""
        during = []

        def procs(_pid):
            during.append(self.state())
            return 1
        seen = self.run_looks([look()], procs=procs)
        self.assertEqual(seen.code, 7, seen.error)
        self.assertTrue(during, "the state was never read during the hold")
        for state in (during[0], self.state()):
            self.assertEqual(set(state), {"settings", "holders", "waiters"})
            self.assertEqual(set(state["settings"]), set(lanes.QUEUE_DEFAULTS))
            lanes.validate_queue_state(state, self.state_path())
        self.assertEqual([h["job"] for h in during[0]["holders"]], ["memjob"])
        self.assertEqual(set(during[0]["holders"][0]), {"pid", "identity", "job", "token", "slot"})
        self.assertGreaterEqual(seen.reads, 1, "the admission was not guarded")


class World:
    """The processes a watch sees: pids that do not exist, read through LaunchServices and `ps`
    stand-ins. TERM ends a named pid here; any other signal target is rejected and recorded."""

    def __init__(self, pid=APP, bundle: str | None = BUNDLE, named=(APP,)):
        self.pid, self.bundle, self.named = pid, bundle, set(named)
        self.ident = dict(IDENTS)
        self.signals, self.rejected, self.answered = [], [], []
        self.unbounded, self.signalled_while_ps_hung = [], []
        self.app_checks_left: int | None = None
        self.owner_checks_left: int | None = None
        self.on_owner_gone: collections.abc.Callable[[], None] | None = None
        self.before_signal: collections.abc.Callable[[], None] | None = None
        self.undying = set()
        self.ps_hung = False
        self.lsappinfo_hangs = 0

    def identity(self, pid):
        # Ends a process on its own after a number of looks, so a watch that never stops it still
        # finishes and fails its assertion, rather than polling for ever.
        if self.ps_hung:
            raise lanetest.PsTimeout(f"fixture: ps never answers for {pid}")
        if pid == APP and self.app_checks_left is not None:
            if self.app_checks_left <= 0:
                self.ident.pop(APP, None)
            self.app_checks_left -= 1
        if pid == OWNER and self.owner_checks_left is not None:
            if self.owner_checks_left <= 0:
                if self.on_owner_gone is not None:
                    ended, self.on_owner_gone = self.on_owner_gone, None
                    ended()
                self.ident.pop(OWNER, None)
            self.owner_checks_left -= 1
        return self.ident.get(pid)

    def answer(self, argv, timeout=None):
        """What `ps` or `lsappinfo` prints here. Anything else about them is outside this world."""
        self.answered.append(list(argv))
        if os.path.basename(str(argv[0])) == "lsappinfo":
            if list(argv[1:]) != ["list"]:
                raise AssertionError(f"unexpected command {argv}")
            if self.lsappinfo_hangs > 0:
                self.lsappinfo_hangs -= 1
                if timeout is None:
                    self.unbounded.append(list(argv))
                    raise AssertionError(f"{argv} would hang: it has no timeout")
                raise subprocess.TimeoutExpired(argv, timeout)
            printed = app_record(1, self.bundle, self.pid) if self.bundle else ""
            return subprocess.CompletedProcess(argv, 0, printed, "")
        if self.ps_hung:
            raise subprocess.TimeoutExpired(argv, timeout or 0)
        try:
            field, pid = argv[argv.index("-o") + 1], int(argv[argv.index("-p") + 1])
            ident = self.ident.get(pid)
            if ident is None:
                return subprocess.CompletedProcess(argv, 1, "", "")
            printed = {"lstart=": ident[0], "comm=": ident[1], "stat=": "S"}[field]
        except (ValueError, IndexError, KeyError) as e:
            raise AssertionError(f"unexpected command {argv}") from e
        return subprocess.CompletedProcess(argv, 0, printed + "\n", "")

    def kill(self, pid, sig):
        if sig == 0:
            if pid in self.ident:
                return
            raise ProcessLookupError(pid)
        if pid not in self.named:
            self.rejected.append((pid, sig))
            raise AssertionError(f"signal {sig} to unnamed pid {pid}")
        if self.before_signal is not None:
            self.before_signal()
        self.signals.append((pid, sig))
        if self.ps_hung:
            self.signalled_while_ps_hung.append((pid, sig))
        if pid not in self.undying:
            self.ident.pop(pid, None)


class WatchCase(Confined):
    """No command runs here but a stub `ps` and `lsappinfo`, answered by the world, and any program
    a case names. So a stop aimed by name, through pkill or killall, cannot execute: it fails, and
    the cleanup says so even when the code under test swallowed the failure."""

    def setUp(self):
        super().setUp()
        self.worlds = []
        self.refused_commands = []
        self.allowed_programs = set()
        self.set_guards(DECLARED)
        self.world = World()
        self.enterContext(mock.patch.object(lanetest, "identity",
                                            side_effect=lambda pid: self.world.identity(pid)))
        self.enterContext(mock.patch.object(
            os, "kill", side_effect=lambda p, s: (
                self.real_kill(p, s) if p in self.children and p not in FAKE_PIDS
                else self.world.kill(p, s))))
        tracked, real_run = subprocess.Popen, subprocess.run

        def refuse(command):
            self.refused_commands.append(command)
            raise AssertionError(f"a watch ran a command outside the fence: {command}")

        def fenced_popen(argv, *args, **kwargs):
            if not isinstance(argv, (list, tuple)) or str(argv[0]) not in self.allowed_programs:
                refuse(argv)
            return tracked(argv, *args, **kwargs)

        def fenced_run(argv, *args, **kwargs):
            if isinstance(argv, (list, tuple)) \
                    and os.path.basename(str(argv[0])) in ("ps", "lsappinfo"):
                return self.world.answer(argv, kwargs.get("timeout"))
            # On through `fenced_popen`, which `run` calls and which refuses all but a named program.
            return real_run(argv, *args, **kwargs)
        self.enterContext(mock.patch.object(subprocess, "Popen", fenced_popen))
        self.enterContext(mock.patch.object(subprocess, "run", fenced_run))
        self.enterContext(mock.patch.object(os, "system", side_effect=refuse))
        self.addCleanup(lambda: self.assertEqual(
            [r for w in self.worlds for r in w.rejected], [], "a signal to a pid no case named"))
        self.addCleanup(lambda: self.assertEqual(self.refused_commands, [],
                                                 "a command outside the fence"))

    @property
    def world(self):
        return self.worlds[-1]

    @world.setter
    def world(self, world):
        # Every world stays listed: a rejected signal in one a case replaced still fails the case.
        self.worlds.append(world)

    def footprint_reader(self, values, on_read=None):
        """focus.read_app_footprint over `values`, the last repeating; an exception in them is
        raised."""
        reads = []
        values = list(values)

        def read(pid, *_args, **_kwargs):
            reads.append(pid)
            value = values.pop(0) if len(values) > 1 else values[0]
            if on_read is not None:
                on_read()
            if isinstance(value, BaseException):
                raise value
            return value
        return reads, mock.patch.object(focus, "read_app_footprint", create=True, side_effect=read)

    def watch(self, footprints, owner_alive=None, stop=None, polls=6, on_read=None, on_sleep=None,
              on_armed=None):
        """quit_with_owner with the footprint readings `footprints`, bounded at `polls` sleeps."""
        reads, reader = self.footprint_reader(footprints, on_read)
        armed, slept = [], []

        def sleep(seconds):
            slept.append(seconds)
            if on_sleep is not None:
                on_sleep(len(slept))
            if len(slept) >= polls:
                raise PollsRanOut(f"still polling after {len(slept)} sleeps")

        def ready():
            armed.append(True)
            if on_armed is not None:
                on_armed()
        extra = {} if stop is None else {"stop": stop}
        with reader:
            got = attempt(lambda: focus.quit_with_owner(
                self.world.pid, owner_alive or (lambda: True), sleep=sleep, ready=ready, **extra))
        got.reads, got.armed, got.slept = reads, armed, slept
        return got

    def fast_polls(self, polls=200):
        """The watch command, whose polls take the real default of a second, at no real sleep and
        under a bound."""
        real = focus.quit_with_owner
        slept = []

        def sleep(_seconds):
            slept.append(1)
            if len(slept) >= polls:
                raise PollsRanOut(f"still polling after {len(slept)} sleeps")

        def bounded(pid, alive, **kw):
            return real(pid, alive, **{**kw, "sleep": sleep, "poll_s": 0})
        return mock.patch.object(focus, "quit_with_owner", side_effect=bounded)

    def owner_for(self, checks):
        """An owner that lives for `checks` checks, and what had been signalled when it ended."""
        seen = types.SimpleNamespace(count=0, signals_at_end=None)

        def alive():
            seen.count += 1
            if seen.count > checks and seen.signals_at_end is None:
                seen.signals_at_end = list(self.world.signals)
            return seen.count <= checks
        return alive, seen

    def records_naming(self, *numbers):
        """Files under the root, outside every test dir, holding all of `numbers`: the record,
        whatever its name. Outside, since a release deletes the test dir."""
        found = []
        inside = os.path.join(self.root, reap.TESTDIR_PREFIX)
        for folder, _dirs, files in os.walk(self.root):
            if folder.startswith(inside):
                continue
            for name in files:
                path = os.path.join(folder, name)
                with contextlib.suppress(OSError), open(path, errors="replace") as fh:
                    text = fh.read()
                    if all(number_in(text, n) for n in numbers):
                        found.append(path)
        return found

    def record_text(self, *numbers):
        """All the records' text holding `numbers`; fails when there is none."""
        paths = self.records_naming(*numbers)
        self.assertTrue(paths, f"no record on disk holds {numbers}")
        texts = []
        for path in paths:
            with open(path, errors="replace") as fh:
                texts.append(fh.read())
        return "\n".join(texts)

    def assertLoud(self, text, footprint):
        self.assertRegex(text.lower(), "footprint|memory", text)
        for number in (self.world.pid, footprint, LIMIT):
            self.assertTrue(number_in(text, number), f"{number} not said: {text}")

    def assertSaysGuardTrouble(self, text):
        self.assertRegex(text.lower(), GUARD_WORDS, f"silent about its guards: {text}")


class AppOverItsLimit(WatchCase):
    def test_over_the_limit_stops_exactly_that_pid_loud_with_a_record(self):
        """Catches: stopping on memory without a record; a stop that TERMs the process group; a
        read of some other pid; polling on after the stop."""
        got = self.watch([LIMIT + 1])
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)],
                         f"footprint {LIMIT + 1} over {LIMIT}, {len(got.reads)} reads: {got.text}")
        self.assertEqual(set(got.reads), {APP})
        self.assertNotIsInstance(got.error, PollsRanOut, "the watch polled on after its stop")
        self.assertLoud(got.text, LIMIT + 1)
        self.assertTrue(self.records_naming(APP, LIMIT + 1), "no record of the stop on disk")

    def test_the_owner_stop_is_never_the_over_limit_stop(self):
        """An over-limit stop ends the one pid. The `stop` a job's watch passes releases the whole
        job, so using it here would take the front end and the slot too. Catches: the over-limit
        branch calling `stop`."""
        asked = []

        def stop(pid, ident):
            asked.append(pid)
            return {"killed": [pid], "gone": [], "kept": [], "failed": []}
        got = self.watch([LIMIT + 1], stop=stop)
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)
        self.assertEqual(asked, [], got.text)

    def test_the_record_is_on_disk_before_the_signal(self):
        """The app may take this machine down with it. Catches: a record written after the stop,
        which is lost exactly when the stop mattered most."""
        on_disk = []
        self.world.before_signal = lambda: on_disk.append(bool(self.records_naming(APP, LIMIT + 1)))
        got = self.watch([LIMIT + 1])
        self.assertEqual(on_disk[:1], [True], f"signals {self.world.signals}: {got.text}")

    def test_the_record_holds_pid_footprint_limit_and_time(self):
        """Read after the event, with nothing else to explain it. Catches: a record of the pid
        alone, which says neither how far over it went nor when."""
        got = self.watch([LIMIT + 1])
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)
        text = self.record_text(APP, LIMIT + 1)
        self.assertTrue(number_in(text, LIMIT), f"no limit in the record: {text}")
        self.assertRegex(text, TIME_SHAPES, "no time in the record")

    def test_a_watch_with_no_job_keeps_each_apps_own_record(self):
        """A Tauri suite's watch has no job, so its app is the key. Catches: one shared record that
        a second stop overwrites."""
        got = self.watch([LIMIT + 1])
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)
        self.world = World(pid=OTHER_APP, named=(OTHER_APP,))
        got = self.watch([LIMIT + 2])
        self.assertEqual(self.world.signals, [(OTHER_APP, signal.SIGTERM)], got.text)
        self.assertTrue(self.records_naming(APP, LIMIT + 1), "the first app's record is gone")
        self.assertTrue(self.records_naming(OTHER_APP, LIMIT + 2), "no record of the second app")

    def test_the_queue_command_prints_a_stop(self):
        """That command is where a person looks when a run is gone. Catches: a record no surface
        ever shows."""
        got = self.watch([LIMIT + 1])
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)
        got = attempt(lambda: lanes.main(["queue"]))
        self.assertEqual(exit_code(got), 0, got.text)
        for number in (APP, LIMIT + 1, LIMIT):
            self.assertTrue(number_in(got.text, number), f"{number} not printed: {got.text}")

    def test_the_watch_command_stops_and_says_so(self):
        """The real entry point a launcher starts. Catches: a footprint check wired only into the
        library call, and a stop said nowhere the watch's log can keep."""
        self.world.app_checks_left = 8
        reads, reader = self.footprint_reader([LIMIT + 1])
        with reader, self.fast_polls(polls=8):
            got = attempt(lambda: focus.main(["quit-with-owner", "--app", str(APP), "--owner",
                                              str(OWNER), "--root", self.root]))
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)],
                         f"exit {exit_code(got)}, {len(reads)} reads: {got.text}")
        self.assertLoud(got.text, LIMIT + 1)

    def test_at_the_limit_no_stop_and_the_next_poll_over_it_stops(self):
        """At the limit is within it. Catches: `>=`, and a read made only once at arming."""
        got = self.watch([LIMIT, LIMIT, LIMIT], polls=3)
        self.assertGreaterEqual(len(got.reads), 3, "every poll reads the footprint")
        self.assertEqual(self.world.signals, [], got.text)
        self.assertIsInstance(got.error, PollsRanOut, got.text)
        self.world = World()
        got = self.watch([LIMIT, LIMIT + 1])
        self.assertEqual(len(got.slept), 1, got.text)
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)

    def test_the_declared_limit_decides_not_a_compiled_one(self):
        """The same reading fires under one declaration and not another. Catches: a compiled limit,
        and the limit's bytes being read as some other unit."""
        self.set_guards({**DECLARED, "app_memory_limit_bytes": 20})
        got = self.watch([15], polls=2)
        self.assertEqual(self.world.signals, [], got.text)
        self.assertGreaterEqual(len(got.reads), 2)
        self.world = World()
        self.set_guards({**DECLARED, "app_memory_limit_bytes": 10})
        got = self.watch([15])
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)

    def test_the_limit_is_read_each_poll(self):
        """Lowering the limit is how a person reins in an app already running. Catches: a limit read
        once at arming, which makes that change reach only the next launch."""
        self.set_guards({**DECLARED, "app_memory_limit_bytes": 10000000})

        def lower(sleeps):
            if sleeps == 1:
                self.set_guards({**DECLARED, "app_memory_limit_bytes": 5000000})
        got = self.watch([6000000], on_sleep=lower)
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)
        self.assertEqual(len(got.slept), 1, f"the stop came late: {got.text}")

    def test_a_pid_outside_the_test_apps_is_never_read_or_stopped(self):
        """The developer's stable Hylla never matches, and its footprint is none of this watch's
        business. Passes before and after the guard: it holds the refusal in place. Catches: moving
        the identity check to the stop, and reading the footprint before anything is verified."""
        for bundle in ("app.hylla", "app.hylla.dev", "app.hylla.test", None):
            with self.subTest(bundle=bundle):
                self.world = World(bundle=bundle)
                got = self.watch([LIMIT + 1])
                self.assertIsInstance(got.error, focus.FocusError, got.text)
                self.assertEqual((got.armed, got.reads, self.world.signals), ([], [], []))

    def assertNoStopAfterChange(self, change):
        got = self.watch([LIMIT + 1], polls=3, on_read=change)
        self.assertGreaterEqual(len(got.reads), 1, "the footprint was never read")
        self.assertEqual(self.world.signals, [], f"a changed process was signalled: {got.text}")

    def test_a_bundle_changed_between_poll_and_stop_stops_nothing(self):
        """Catches: trusting the bundle read at arming, or one read before the footprint read."""
        for bundle in ("app.hylla", None):
            with self.subTest(now=bundle):
                self.world = World()
                world = self.world
                self.assertNoStopAfterChange(lambda w=world, b=bundle: setattr(w, "bundle", b))

    def test_an_identity_changed_between_poll_and_stop_stops_nothing(self):
        """A stop aimed by pid alone could hit a reused pid. Catches: signalling the pid the poll
        read, with no look at what it is now."""
        world = self.world
        self.assertNoStopAfterChange(
            lambda: world.ident.__setitem__(APP, ("Sat Oct 31 10:00:00 2026", "/x/other")))

    def test_a_failed_read_is_said_no_stop_and_the_next_poll_goes_on(self):
        """Catches: a read failure ending the watch, which leaves the app unwatched; and silence,
        which hides that memory is not being checked."""
        for failure in (focus.FocusError("fixture: footprint"), OSError("fixture: footprint")):
            with self.subTest(failure=repr(failure)):
                self.world = World()
                got = self.watch([failure, LIMIT - 1], polls=2)
                self.assertGreaterEqual(len(got.reads), 2, f"each poll reads: {got.text}")
                self.assertEqual(self.world.signals, [], got.text)
                self.assertRegex(got.text.lower(), "footprint|memory")
                self.assertTrue(number_in(got.text, APP), got.text)
                self.assertIsInstance(got.error, PollsRanOut, got.text)
                self.world = World()
                got = self.watch([failure, LIMIT + 1])
                self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)

    def test_many_failed_reads_in_a_row_never_end_the_watch(self):
        """Catches: sharing the slow-`ps` counter, whose bound ends the watch and would leave the
        app to outlive its owner over a reading that cannot stop it anyway."""
        alive, _seen = self.owner_for(15)
        got = self.watch([OSError("fixture: footprint")], owner_alive=alive, polls=40)
        self.assertGreaterEqual(len(got.reads), 15, got.text)
        self.assertIsNone(got.error, got.text)
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)
        self.assertIn("quit", got.result)

    def test_the_owner_ending_still_quits_the_app_with_no_memory_said(self):
        """Control, passing before and after the guard. Catches: a footprint branch that swallows
        the owner check or reports every quit as a memory stop."""
        alive, _seen = self.owner_for(2)
        got = self.watch([LIMIT - 1], owner_alive=alive)
        self.assertIsNone(got.error, got.text)
        self.assertEqual(got.armed, [True])
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)
        self.assertIn("quit", got.result)
        self.assertNotRegex(got.text.lower(), "memory|footprint")

    def test_a_clean_owner_end_writes_no_record(self):
        """Control. A record is how a person learns an app was stopped for memory, so one written
        for every quit would make them all look alike. Catches: a record written on every stop."""
        alive, _seen = self.owner_for(2)
        got = self.watch([LIMIT - 1], owner_alive=alive)
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)
        self.assertEqual(self.records_naming(APP), [])


class RealFootprintReader(WatchCase):
    def test_it_reads_this_process_in_bytes_and_raises_for_a_dead_pid(self):
        """The one real read, of ri_phys_footprint. 1 MiB is a line a KiB count mistaken for bytes
        never crosses, and this process always does. The answered list holds any `ps` the reader
        ran, since the fence lets that through. Catches: the missing conversion, a reader that
        spawns a process on every poll under load, and 0 for a pid that has gone."""
        me = focus.read_app_footprint(os.getpid())
        self.assertIs(type(me), int, repr(me))
        self.assertGreater(me, 2 ** 20)
        self.allowed_programs.add("/usr/bin/true")
        child = subprocess.Popen(["/usr/bin/true"])
        child.wait()
        self.allowed_programs.clear()
        with self.assertRaises(Exception):
            focus.read_app_footprint(child.pid)
        self.assertEqual((self.refused_commands, self.world.answered), ([], []))

    def test_the_watch_reads_it_for_real(self):
        """The real reader inside the real watch, on this process. The world holds its signals, so
        this process is never signalled. Catches: a watch that calls the reader in another unit, or
        by a name no module holds."""
        me = os.getpid()

        def run(limit):
            self.set_guards({**DECLARED, "app_memory_limit_bytes": limit})
            self.world = World(pid=me, named=(me,))
            self.world.ident[me] = ("run", "/python")
            slept = []

            def sleep(seconds):
                slept.append(seconds)
                if len(slept) >= 3:
                    raise PollsRanOut("still polling")
            return attempt(lambda: focus.quit_with_owner(me, lambda: True, sleep=sleep))
        got = run(2 ** 40)
        self.assertEqual(self.world.signals, [], f"control: under 1 TiB: {got.text}")
        got = run(2 ** 20)
        self.assertEqual(self.world.signals, [(me, signal.SIGTERM)],
                         f"this process over 1 MiB: {got.text}")


class StopFails(WatchCase):
    """A stop that did not end the app is the case the record exists for: the app is still using
    the memory, and only the record and the log say so."""

    def assertFailedStopStaysLoud(self, got, reason):
        self.assertIsInstance(got.error, PollsRanOut, f"the watch ended: {got.text}")
        self.assertIn(reason, got.text, "the failure was not said")
        self.assertIn(reason, self.record_text(APP, LIMIT + 1), "the record does not say so")

    def test_a_kept_stop_stays_loud_and_keeps_polling(self):
        """Catches: treating `kept` as stopped, because no signal failed."""
        tried = []

        def kept(rec, report, _dry_run):
            tried.append(rec["pid"])
            report["kept"].append((f"pid {rec['pid']}", "fixture: kept by the test"))
        with mock.patch.object(lanetest, "_stop", side_effect=kept):
            got = self.watch([LIMIT + 1], polls=4)
        self.assertIn(APP, tried, f"no stop was tried: {got.text}")
        self.assertFailedStopStaysLoud(got, "fixture: kept by the test")

    def test_a_stop_cut_by_a_slow_ps_stays_loud_and_keeps_polling(self):
        """Today's owner path raises here, which is right when the owner has gone. Over the limit
        the owner lives and still needs its app watched. Catches: reusing that raise."""
        tried = []

        def cut(rec, _report, _dry_run):
            tried.append(rec["pid"])
            raise lanetest.PsTimeout("fixture: cut by the test")
        with mock.patch.object(lanetest, "_stop", side_effect=cut):
            got = self.watch([LIMIT + 1], polls=4)
        self.assertIn(APP, tried, f"no stop was tried: {got.text}")
        self.assertFailedStopStaysLoud(got, "fixture: cut by the test")

    def test_an_app_that_outlives_its_kill_stays_loud_and_keeps_polling(self):
        """lanetest's real stop reports `failed`, with no stand-in for it. Catches: reading only the
        exception route, and a report taken as done because a signal went out."""
        self.world.undying.add(APP)
        with mock.patch.object(lanetest, "TERM_GRACE_S", 0):
            got = self.watch([LIMIT + 1], polls=4)
        self.assertIn((APP, signal.SIGKILL), self.world.signals, got.text)
        self.assertFailedStopStaysLoud(got, "still running after SIGKILL")


class SlowTools(WatchCase):
    def test_ps_timing_out_over_the_limit_never_gives_up_and_the_next_good_read_stops(self):
        """Past OWNER_PS_TRIES on purpose: an over-limit app under a hung `ps` is the machine at its
        worst, when giving up costs most. The footprint needs no `ps`, so it must be read first, or
        no poll knows it is over the limit. Catches: the owner bound applied here, an identity read
        ahead of the footprint, and a signal sent with no good identity behind it."""
        hung_polls = focus.OWNER_PS_TRIES + 3
        reads = []

        def on_read():
            reads.append(1)
            if len(reads) > hung_polls:
                self.world.ps_hung = False
        got = self.watch([LIMIT + 1], polls=hung_polls + 5, on_read=on_read,
                         on_armed=lambda: setattr(self.world, "ps_hung", True))
        self.assertNotIsInstance(got.error, focus.FocusError, f"it gave up: {got.text}")
        self.assertGreater(len(reads), hung_polls, got.text)
        self.assertEqual(self.world.signalled_while_ps_hung, [], got.text)
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)

    def test_ps_timing_out_under_the_limit_still_ends_at_its_bound(self):
        """Control. The override is for the over-limit path only. Catches: dropping the owner bound
        for every watch, which hides a `ps` that never answers."""
        got = self.watch([LIMIT - 1], polls=focus.OWNER_PS_TRIES + 5,
                         on_armed=lambda: setattr(self.world, "ps_hung", True))
        self.assertIsInstance(got.error, focus.FocusError, got.text)
        self.assertEqual(self.world.signals, [], got.text)

    def test_lsappinfo_hanging_is_bounded_signals_nothing_and_the_next_poll_tries(self):
        """The check that this is still a test app comes before the signal, and a hung check says
        nothing of what the pid is. The fence fails a call with no timeout, which would hang the
        watch for ever. Catches: `_run`'s unbounded default on this path, and a stop made on the
        bundle read at arming because the fresh read did not answer."""
        world = self.world
        reads = []

        def hang_on_the_first_poll():
            reads.append(1)
            if len(reads) == 1:
                world.lsappinfo_hangs = 1
        got = self.watch([LIMIT + 1], on_read=hang_on_the_first_poll)
        self.assertEqual(world.unbounded, [], got.text)
        self.assertEqual(world.signals, [(APP, signal.SIGTERM)], got.text)
        self.assertEqual(world.lsappinfo_hangs, 0, f"lsappinfo was never asked: {got.text}")
        self.assertGreaterEqual(len(got.slept), 1, f"no later poll made the stop: {got.text}")


class UnreadableGuardsAtTheWatch(WatchCase):
    @staticmethod
    def broken_files():
        absent = {k: v for k, v in DECLARED.items() if k != "app_memory_limit_bytes"}
        return (("no file", None), ("not json", b"{"),
                ("limit absent", json.dumps(absent).encode()),
                ("limit a string",
                 json.dumps({**DECLARED, "app_memory_limit_bytes": "7"}).encode()),
                ("limit fractional",
                 json.dumps({**DECLARED, "app_memory_limit_bytes": 5000000.5}).encode()),
                ("limit infinite",
                 json.dumps({**DECLARED, "app_memory_limit_bytes": float("inf")}).encode()))

    def test_a_bad_file_is_loud_stops_nothing_and_the_owner_end_still_quits(self):
        """A file gone bad is no reason to leave an app without an owner, and a failed arming would
        cut that tie. Catches: failing the arming, a compiled limit standing in, an unreadable limit
        read as zero so every app stops, and silence."""
        for label, raw in self.broken_files():
            with self.subTest(file=label):
                self.world = World()
                self.set_guards(raw)
                alive, seen = self.owner_for(3)
                got = self.watch([LIMIT + 1], owner_alive=alive)
                self.assertEqual(got.armed, [True], f"{label}: {got.text}")
                self.assertEqual(seen.signals_at_end, [], f"{label}: stopped: {got.text}")
                self.assertIsNone(got.error, f"{label}: {got.text}")
                self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)
                self.assertSaysGuardTrouble(got.text)

    def test_no_declared_root_is_loud_stops_nothing_and_the_owner_end_still_quits(self):
        """A Tauri suite's watch may start in a shell that declares no root. Catches: the root's
        error ending the watch, since it is raised from a read the old watch never made."""
        alive, seen = self.owner_for(3)
        with mock.patch.dict(os.environ):
            os.environ.pop(reap.SCRATCH_VAR)
            got = self.watch([LIMIT + 1], owner_alive=alive)
        self.assertEqual(got.armed, [True], got.text)
        self.assertEqual(seen.signals_at_end, [], f"stopped: {got.text}")
        self.assertIsNone(got.error, got.text)
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)
        self.assertSaysGuardTrouble(got.text)

    def test_a_repaired_file_stops_on_the_next_poll(self):
        """Keeps watching means the guard comes back. Catches: a watch that gives up on memory for
        good after one bad read."""
        self.set_guards(None)

        def repair(sleeps):
            if sleeps == 1:
                self.set_guards(DECLARED)
        got = self.watch([LIMIT + 1], on_sleep=repair)
        self.assertEqual(got.armed, [True], got.text)
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)
        self.assertEqual(len(got.slept), 1, f"the stop came late: {got.text}")

    def test_the_watch_command_with_no_file_still_writes_its_armed_line(self):
        """Control. A launcher waits for that line, and quits the app when it never comes, so a
        check made before it fails every launch on a bad file. Catches: refusing at arming."""
        self.set_guards(None)
        self.world.app_checks_left = 3
        reads, reader = self.footprint_reader([LIMIT + 1])
        with reader, self.fast_polls(polls=8):
            got = attempt(lambda: focus.main(["quit-with-owner", "--app", str(APP), "--owner",
                                              str(OWNER), "--root", self.root]))
        self.assertIn(focus.ARMED.format(pid=os.getpid()), got.text)
        self.assertNotIsInstance(got.error, focus.FocusError, got.text)
        self.assertEqual(self.world.signals, [], f"{len(reads)} reads: {got.text}")


class HookRoute(WatchCase):
    """`keep-parked --pid` parks first and only then watches the owner. Driven through `main` as
    focus_test drives it. Its polls run at their real pace, since nothing else bounds a parking
    loop's reads: this class alone spends seconds of real time. The sleeps are counted, so a loop
    whose owner check or stop never comes fails at the case's assertion and never hangs the gate."""

    def keep_parked(self, footprints, owner_polls, polls=200):
        reads, reader = self.footprint_reader(footprints)
        parking_over = [False]
        stops = []
        world = self.world
        world.owner_checks_left = owner_polls
        world.before_signal = lambda: stops.append((not parking_over[0], OWNER in world.ident))
        real = focus.watch_parked
        slept = []

        def paced(seconds):
            slept.append(seconds)
            if len(slept) >= polls:
                raise PollsRanOut(f"still parking after {len(slept)} sleeps")
            time.sleep(seconds)

        def parked(*args, **kwargs):
            try:
                return real(*args, **{**kwargs, "sleep": paced})
            finally:
                parking_over[0] = True
        with reader, self.fast_polls(polls=polls), \
                mock.patch.object(focus, "watch_parked", side_effect=parked), \
                mock.patch.object(focus, "_own_session"), mock.patch.object(signal, "signal"):
            got = attempt(lambda: focus.main(["keep-parked", "--pid", str(APP), "--owner",
                                              str(OWNER)]))
        got.reads, got.stops = reads, stops
        return got

    def declare_hook(self):
        """A hook that parks nothing and reports no window manager. It runs for real, as the one
        program the fence lets through."""
        hook = os.path.join(self.box, "park-test-window")
        with open(hook, "w", encoding="utf-8") as fh:
            fh.write(f'#!/bin/sh\n[ "$1" = {focus.HOOK_QUERY} ] && exit {focus.HOOK_NO_MANAGER}\n'
                     "exit 0\n")
        os.chmod(hook, 0o755)
        self.allowed_programs.add(hook)
        self.enterContext(mock.patch.dict(os.environ, {focus.PARK_HOOK_VAR: hook}))

    def test_with_a_hook_the_stop_fires_while_parking_goes_on(self):
        """Parking lasts as long as the app, so a guard that waits behind it never runs for the app
        it guards. The first read is under the limit, so one look before parking does not pass.
        Catches: the check placed in `quit_with_owner` alone, which this route reaches only after
        the owner has gone."""
        self.declare_hook()
        got = self.keep_parked([LIMIT - 1, LIMIT + 1], owner_polls=6)
        self.assertEqual(got.stops, [(True, True)],
                         f"(parking still on, owner alive) at each signal; {len(got.reads)} reads: "
                         f"{got.text}")
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)
        self.assertLoud(got.text, LIMIT + 1)

    def test_with_no_hook_the_stop_fires_while_the_owner_lives(self):
        """No hook declared is the other half of the route: parking returns at once. Catches: a
        guard wired into the parking loop alone."""
        got = self.keep_parked([LIMIT + 1], owner_polls=4)
        self.assertGreaterEqual(len(got.reads), 1, got.text)
        self.assertEqual([alive for _parking, alive in got.stops], [True], got.text)
        self.assertLoud(got.text, LIMIT + 1)


class RealMemoryReader(Confined):
    def sysctl(self, pressure="2", free="40"):
        """A test-owned sysctl that answers as the real one does, for the two keys, in the form the
        reader asks for. None leaves that key out of its answer."""
        answers = ""
        if pressure is not None:
            answers += f"  kern.memorystatus_vm_pressure_level) value={shlex.quote(pressure)} ;;\n"
        if free is not None:
            answers += f"  kern.memorystatus_level) value={shlex.quote(free)} ;;\n"
        return self.script(
            '#!/bin/sh\nbare=no\nfor word in "$@"; do [ "$word" = -n ] && bare=yes; done\n'
            'for word in "$@"; do\n  case "$word" in\n' + answers + "  *) continue ;;\n  esac\n"
            '  if [ "$bare" = yes ]; then echo "$value"; else echo "$word: $value"; fi\ndone\n')

    def script(self, body):
        path = os.path.join(self.box, "sysctl-stub")
        with open(path, "w", encoding="utf-8") as fh:
            fh.write(body)
        os.chmod(path, 0o755)
        return path

    def read_with(self, path):
        with mock.patch.object(lanes, "SYSCTL", path, create=True):
            return attempt(lanes.read_memory_levels)

    def assertHealthyReadWorks(self):
        """Run first: a missing reader raises too, and would pass for the failures below."""
        got = self.read_with(self.sysctl(pressure="2", free="40"))
        self.assertIsNone(got.error, got.text)
        self.assertEqual(tuple(float(v) for v in got.result), (2.0, 40.0), got.text)

    def assertReaderRaises(self, path, label):
        got = self.read_with(path)
        self.assertIsInstance(got.error, Exception, f"{label}: returned {got.result!r}")
        self.assertNotIsInstance(got.error, AssertionError, f"{label}: {got.text}")

    def test_it_returns_what_the_sysctl_says_in_its_order(self):
        """Catches: pressure and free memory crossed, which the real read below sees only when the
        host's two values differ."""
        self.assertHealthyReadWorks()
        for pressure, free in (("1", "100"), ("4", "1")):
            with self.subTest(pressure=pressure, free=free):
                got = self.read_with(self.sysctl(pressure=pressure, free=free))
                self.assertEqual(tuple(float(v) for v in got.result),
                                 (float(pressure), float(free)), got.text)

    def test_a_bad_value_raises_and_never_reads_as_healthy(self):
        """A reader that swallows these says the machine is fine exactly when it cannot tell, and
        admits. Catches: range checks missing from either value, `int()` on garbage caught and
        turned into a default, and one key's absence read as zero."""
        self.assertHealthyReadWorks()
        for label, pressure, free in (("pressure 999", "999", "40"), ("pressure -1", "-1", "40"),
                                      ("pressure garbage", "garbage", "40"),
                                      ("pressure empty", "", "40"), ("pressure absent", None, "40"),
                                      ("free 999", "2", "999"), ("free -1", "2", "-1"),
                                      ("free garbage", "2", "garbage"), ("free empty", "2", ""),
                                      ("free absent", "2", None)):
            with self.subTest(case=label):
                self.assertReaderRaises(self.sysctl(pressure=pressure, free=free), label)

    def test_a_non_zero_exit_raises_whatever_it_printed(self):
        """Catches: reading stdout without the exit, when the output looks healthy."""
        self.assertHealthyReadWorks()
        path = self.script("#!/bin/sh\n"
                           'echo "kern.memorystatus_vm_pressure_level: 1"\n'
                           'echo "kern.memorystatus_level: 90"\n'
                           "echo 1\necho 90\nexit 3\n")
        self.assertReaderRaises(path, "exit 3")

    def test_a_sysctl_that_hangs_raises_within_its_bound(self):
        """A read with no timeout hangs a whole look. The bound here is generous, since the reader
        owns the real one. Catches: no timeout, and a timeout caught and read as healthy. The kill
        of the timed-out child goes through the fence as a child this test started."""
        self.assertHealthyReadWorks()
        path = self.script("#!/bin/sh\nexec /bin/sleep 60\n")
        began = time.monotonic()
        self.assertReaderRaises(path, "hung")
        self.assertLess(time.monotonic() - began, 45, "the read outlasted any sensible timeout")

    def test_the_real_reader_reads_both_sysctls_each_bounded(self):
        """The one read of this host, and it changes nothing. The values are compared with the
        commands' own output, so a swap is seen. Catches: pressure and free memory crossed, and a
        sysctl with no timeout, which could hang a look for ever."""
        real_run = subprocess.run
        calls = []

        def spy(argv, *args, **kwargs):
            done = real_run(argv, *args, **kwargs)
            calls.append((argv, kwargs, done))
            return done
        with mock.patch.object(subprocess, "run", side_effect=spy):
            pressure, free = lanes.read_memory_levels()
        printed = {}
        for argv, kwargs, done in calls:
            keys = [word for word in argv if str(word).startswith("kern.memorystatus")]
            if not keys:
                continue
            self.assertIsNotNone(kwargs.get("timeout"), f"{argv} has no timeout")
            text = done.stdout.decode() if isinstance(done.stdout, bytes) else done.stdout
            printed.update(zip(keys, (line.split()[-1] for line in text.splitlines())))
        self.assertEqual(float(printed["kern.memorystatus_vm_pressure_level"]), float(pressure))
        self.assertEqual(float(printed["kern.memorystatus_level"]), float(free))
        self.assertGreaterEqual(pressure, 0)
        self.assertTrue(0 <= free <= 100, free)


class RealSwapReader(Confined):
    def script(self, body):
        path = os.path.join(self.box, "fake-sysctl")
        with open(path, "w", encoding="utf-8") as fh:
            fh.write(body)
        os.chmod(path, 0o755)
        return path

    def read_with(self, body):
        with mock.patch.object(lanes, "SYSCTL", self.script(body)):
            return attempt(lanes.read_swap_usage)

    def test_it_reads_used_and_total_from_the_sysctl_form(self):
        """The form this Mac prints. Catches: used and total crossed, free taken for either."""
        got = self.read_with('#!/bin/sh\necho "vm.swapusage: total = 2048.00M  used = 414.69M  '
                             'free = 1633.31M  (encrypted)"\n')
        self.assertIsNone(got.error, got.text)
        self.assertEqual(got.result, (414.69, 2048.0), got.text)

    def test_a_bad_reading_raises_and_never_reads_as_a_number(self):
        """Catches: a parse failure turned into zero swap used, which would read as a calm machine
        in the very log this line exists for."""
        for label, body in (("no such key", "#!/bin/sh\necho 'other: 1'\n"),
                            ("no used", '#!/bin/sh\necho "vm.swapusage: total = 2048.00M"\n'),
                            ("exit 3", '#!/bin/sh\necho "vm.swapusage: total = 2.00M  used = 1.00M"'
                                       "\nexit 3\n")):
            with self.subTest(case=label):
                got = self.read_with(body)
                self.assertIsInstance(got.error, lanes.LaneError, f"{label}: {got.result!r}")

    def test_a_real_hang_ends_as_swap_unread_within_its_bound(self):
        """A read with no timeout would hang every look of every run. Catches: the bound dropped.
        The kill of the timed-out child goes through the fence as a child this test started."""
        with mock.patch.object(lanes, "SYSCTL", self.script("#!/bin/sh\nexec /bin/sleep 60\n")):
            began = time.monotonic()
            said = lanes.swap_words()
        self.assertLess(time.monotonic() - began, 45, "the read outlasted any sensible timeout")
        self.assertIn("swap unread", said)

    def test_a_real_failed_spawn_ends_as_swap_unread(self):
        """Catches: OSError left out, so a missing tool ends the look and the run with it."""
        with mock.patch.object(lanes, "SYSCTL", os.path.join(self.box, "no-such-sysctl")):
            said = lanes.swap_words()
        self.assertIn("swap unread", said)

    def test_the_real_read_names_a_reading_within_its_total(self):
        """The one read of this host, which changes nothing."""
        used, total = lanes.read_swap_usage()
        self.assertGreaterEqual(used, 0)
        self.assertLessEqual(used, total)


class JobWatch(WatchCase):
    """Chosen: an over-limit stop ends the app's pid and nothing else, with or without a job. An app
    over its limit may still leave a job worth reading: its front end, daemon and slot stay for the
    agent that owns them. The watch then goes on as it does for any app that ended while its owner
    lives, so the owner's end still releases the whole job. The fence below names the pids a release
    ends, and only that release may signal the front end."""

    def setUp(self):
        super().setUp()
        self.world = World(named=(APP, FRONT_END))
        self.job = "memwatch"
        self.path = self.mint_job(self.job)
        self.enterContext(mock.patch.object(lanetest, "LIBRARY", os.path.join(self.box, "Library")))
        real_release = lanetest.release

        def release(job, root=None, **kw):
            # Device and open-file listings are outside this boundary; the release itself is real.
            return real_release(job, root, lsof=lambda: "p1\nfcwd\nn/nowhere\n",
                                sim_runner=lambda argv: (0, json.dumps({"devices": {}}), ""), **kw)
        self.released = self.enterContext(mock.patch.object(lanetest, "release",
                                                            side_effect=release))
        self.enterContext(mock.patch.object(lanetest, "stop_strays", return_value={
            "killed": [], "gone": [], "sims": [], "deleted": [], "kept": [], "failed": [],
            "notes": []}))
        self.enterContext(mock.patch.object(focus, "ALIVE_POLL_S", 0))

    def mint_job(self, job):
        """A job's test dir as a launch leaves it: its app, front end, watch and slot recorded."""
        path, _data = lanetest.ensure(job, self.root)
        with open(os.path.join(path, lanetest.PIDS), "w") as fh:
            json.dump([{"pid": APP, "start": IDENTS[APP][0], "comm": IDENTS[APP][1], "role": "app"},
                       {"pid": FRONT_END, "start": IDENTS[FRONT_END][0],
                        "comm": IDENTS[FRONT_END][1], "role": "frontend"},
                       {"pid": os.getpid(), "start": "s", "comm": "c", "role": "owner"}], fh)
        with open(os.path.join(path, lanetest.SLOT), "w") as fh:
            fh.write("7\n")
        return path

    def job_watch(self, footprints, owner_polls=8, at_owner_end=None, polls=200):
        """The watch command for this job with the footprint readings `footprints`. Its owner lives
        for `owner_polls` looks. At its end, before the watch can release anything, `got.at_end`
        takes what had happened and `at_owner_end` runs, standing in for the agent."""
        reads, reader = self.footprint_reader(footprints)
        at_end = {}
        world = self.world

        def owner_gone():
            at_end.update(signals=list(world.signals), releases=self.released.call_count,
                          dir=os.path.exists(self.path),
                          slot=lanetest.recorded_slot(self.job, self.root))
            if at_owner_end is not None:
                at_owner_end()
        world.owner_checks_left, world.on_owner_gone = owner_polls, owner_gone
        with reader, self.fast_polls(polls=polls):
            got = attempt(lambda: focus.quit_with_owner_cli(APP, OWNER, self.job, self.root))
        got.reads, got.at_end = reads, at_end
        return got

    def agent_release(self):
        return lanetest.format_release(lanetest.release(self.job, self.root))

    def assertStopFired(self, got):
        self.assertEqual(got.at_end.get("signals"), [(APP, signal.SIGTERM)],
                         f"signals when the owner ended; {len(got.reads)} reads: {got.text}")

    def test_over_the_limit_ends_the_app_and_every_sibling_survives(self):
        """A job's front end, daemon and slot are worth more than the app that went over. Catches:
        the release this watch runs at the owner's end used for the stop too; a stop by process
        group; and a test dir or slot cleaned early."""
        got = self.job_watch([LIMIT + 1])
        self.assertStopFired(got)
        self.assertEqual(got.at_end.get("releases"), 0, "the stop released the job")
        self.assertTrue(got.at_end.get("dir"), "the test dir went with the stop")
        self.assertEqual(got.at_end.get("slot"), 7, "the slot went with the stop")
        self.assertLoud(got.text, LIMIT + 1)

    def test_the_owner_ending_after_a_stop_still_releases_the_job(self):
        """Nothing else ends the front end once the agent has gone. Catches: a stop that also ends
        the watch, which leaves the rest of the job running for ever."""
        got = self.job_watch([LIMIT + 1])
        self.assertStopFired(got)
        self.released.assert_called_once()
        self.assertEqual(self.released.call_args.args[0], self.job)
        self.assertEqual(self.released.call_args.kwargs.get("spare"), os.getpid())
        self.assertIn((FRONT_END, signal.SIGTERM), self.world.signals, got.text)
        self.assertFalse(os.path.exists(self.path), "the release left the test dir")

    def test_a_later_release_repeats_the_stop_once(self):
        """The agent next running `lanes.py release` asks what happened. Once, or every later
        release of that name reports an old stop as if it were news. The footprint and the limit
        are what is looked for, since a release says the app's pid anyway. Catches: a record kept
        in the test dir, gone with it; and one repeated for ever."""
        said = {}

        def agent():
            said["first"] = self.agent_release()
            said["second"] = self.agent_release()
        got = self.job_watch([LIMIT + 1], at_owner_end=agent)
        self.assertStopFired(got)
        for number in (LIMIT + 1, LIMIT):
            self.assertTrue(number_in(said["first"], number),
                            f"{number} not repeated: {said['first']}")
        self.assertFalse(number_in(said["second"], LIMIT + 1),
                         f"repeated twice: {said['second']}")

    def test_a_dry_run_release_leaves_the_stop_for_the_real_release_to_repeat(self):
        """A dry run asks what a release would do and changes nothing, so it says the stop and the
        real release says it again. Catches: the told mark written on a dry run too, which spends
        the one repeat on a command that did nothing."""
        said = {}

        def agent():
            report = lanetest.release(self.job, self.root, dry_run=True)
            said["dry"] = lanetest.format_release(report, dry_run=True)
            said["told"] = [record.get("told") for _name, record
                            in lanetest.read_stops(self.root)[0]]
            said["real"] = self.agent_release()
        got = self.job_watch([LIMIT + 1], at_owner_end=agent)
        self.assertStopFired(got)
        self.assertTrue(number_in(said["dry"], LIMIT + 1), f"not said: {said['dry']}")
        self.assertEqual(said["told"], [False], "a dry run marked the stop told")
        self.assertTrue(number_in(said["real"], LIMIT + 1), f"not repeated: {said['real']}")

    def test_the_record_survives_the_release_that_deleted_the_test_dir(self):
        """Hours later the queue command is still where a person asks. Catches: a record removed
        when a release has repeated it, which confuses told with kept."""
        got = self.job_watch([LIMIT + 1])
        self.assertStopFired(got)
        self.assertFalse(os.path.exists(self.path), "control: the release took the dir")
        self.assertTrue(self.records_naming(APP, LIMIT + 1), "the record went with the release")
        got = attempt(lambda: lanes.main(["queue"]))
        self.assertEqual(exit_code(got), 0, got.text)
        for number in (APP, LIMIT + 1, LIMIT):
            self.assertTrue(number_in(got.text, number), f"{number} not printed: {got.text}")
        self.assertIn(self.job, got.text)

    def test_a_new_job_after_a_release_does_not_inherit_the_stop(self):
        """Job names are reused all day. Catches: a one-time flag cleared only by the release that
        ran before the name was minted again."""
        said = {}

        def agent():
            self.agent_release()
            self.mint_job(self.job)
            said["new"] = self.agent_release()
        got = self.job_watch([LIMIT + 1], at_owner_end=agent)
        self.assertStopFired(got)
        self.assertFalse(number_in(said["new"], LIMIT + 1), said["new"])

    def test_a_new_job_after_the_owners_release_does_not_inherit_the_stop(self):
        """The watch's own release is one nobody reads as the agent has gone. Catches: only an
        agent's release clearing the stop, which leaves it for the name's next user."""
        got = self.job_watch([LIMIT + 1])
        self.assertStopFired(got)
        self.mint_job(self.job)
        again = self.agent_release()
        self.assertFalse(number_in(again, LIMIT + 1), again)

    def test_a_new_job_after_its_dir_went_another_way_does_not_inherit_the_stop(self):
        """A sweep may take a test dir with no release at all. Catches: a record keyed by the job's
        name alone with nothing tying it to the dir it was written for."""
        said = {}

        def sweep_then_new_job():
            shutil.rmtree(self.path)
            self.mint_job(self.job)
            said["new"] = self.agent_release()
        got = self.job_watch([LIMIT + 1], at_owner_end=sweep_then_new_job)
        self.assertStopFired(got)
        self.assertFalse(number_in(said["new"], LIMIT + 1), said["new"])

    def test_each_job_keeps_its_own_record(self):
        """Catches: one shared record, so a second job's stop hides the first."""
        got = self.job_watch([LIMIT + 1])
        self.assertStopFired(got)
        self.world = World(named=(APP, FRONT_END))
        self.job = "memwatch-b"
        self.path = self.mint_job(self.job)
        got = self.job_watch([LIMIT + 2])
        self.assertStopFired(got)
        self.assertTrue(self.records_naming(APP, LIMIT + 1), "the first job's record is gone")
        self.assertTrue(self.records_naming(APP, LIMIT + 2), "no record of the second job")

    def test_history_shows_a_stop(self):
        """History is read to explain a day, after the queue has moved on. Called alone, as the
        queue command prints the record too and would otherwise pass for it. Catches: a stop on
        the plain listing only."""
        got = self.job_watch([LIMIT + 1])
        self.assertStopFired(got)
        said = []
        lanes.show_history(self.root, out=said.append)
        text = "\n".join(said)
        for number in (APP, LIMIT + 1):
            self.assertTrue(number_in(text, number), f"{number} not in the history: {text}")

    def test_a_failed_stop_keeps_watching_and_the_owner_end_still_releases(self):
        """A job's watch has more to lose than a lone app's by ending early. Catches: a raise from
        the stop's failure that skips the owner's release."""
        tried = []
        tried_at_end = []

        def kept(rec, report, _dry_run):
            tried.append(rec["pid"])
            report["kept"].append((f"pid {rec['pid']}", "fixture: kept by the test"))
        with mock.patch.object(lanetest, "_stop", side_effect=kept):
            got = self.job_watch([LIMIT + 1], at_owner_end=lambda: tried_at_end.extend(tried))
        self.assertIn(APP, tried_at_end, f"no stop was tried while the owner lived: {got.text}")
        self.assertEqual(got.at_end.get("releases"), 0, got.text)
        self.released.assert_called_once()

    def test_unreadable_guards_never_cut_the_owner_tie(self):
        """The job's whole cleanup hangs on this watch. Catches: a bad guards file ending or failing
        the watch, which leaves the front end and the slot behind for good."""
        self.set_guards(b"{")
        got = self.job_watch([LIMIT + 1])
        self.assertIn(focus.ARMED.format(pid=os.getpid()), got.text)
        self.assertEqual(got.at_end.get("signals"), [], f"stopped: {got.text}")
        self.released.assert_called_once()
        self.assertSaysGuardTrouble(got.text)

    def test_the_owner_ending_still_releases_the_job_with_exit_zero(self):
        """Control, passing before and after the guard. Catches: every release now exiting non-zero
        or naming memory."""
        got = self.job_watch([LIMIT - 1], owner_polls=2)
        self.assertEqual(exit_code(got), 0, got.text)
        self.assertEqual(set(self.world.signals),
                         {(APP, signal.SIGTERM), (FRONT_END, signal.SIGTERM)}, got.text)
        self.released.assert_called_once()
        self.assertNotRegex(got.text.lower(), "memory|footprint")

    def test_a_clean_owner_end_writes_no_record(self):
        """Control. Catches: a job's every release recorded as if memory had ended it."""
        got = self.job_watch([LIMIT - 1], owner_polls=2)
        self.released.assert_called_once()
        self.assertEqual(self.records_naming(APP), [], got.text)


class RecordedProcessWatch(WatchCase):
    """`lanes.py memory-watch`: a process recorded under a job, held to the same limit by the same
    stop, with no test-app check, since LaunchServices lists no such process."""

    def setUp(self):
        super().setUp()
        self.world = World(pid=CHILD, bundle=None, named=(CHILD,))
        self.job = "childjob"
        self.path, _data = lanetest.ensure(self.job, self.root)
        lanetest.record(self.job, CHILD, "ingest", self.root)

    def run_verb(self, footprints, *argv, pid=CHILD, job=None, on_read=None, on_sleep=None, polls=8):
        """The verb with these footprint readings, its sleeps counted and bounded."""
        reads, reader = self.footprint_reader(footprints, on_read)
        slept = []

        def sleep(_seconds):
            slept.append(1)
            if on_sleep is not None:
                on_sleep(len(slept))
            if len(slept) >= polls:
                raise PollsRanOut(f"still polling after {len(slept)} sleeps")
        command = ["memory-watch", job or self.job, *(argv or ("--pid", str(pid)))]
        with reader, mock.patch.object(time, "sleep", side_effect=sleep):
            got = attempt(lambda: lanes.main(command))
        got.reads, got.slept = reads, slept
        return got

    def ends_at(self, sleep_number):
        def on_sleep(n):
            if n >= sleep_number:
                self.world.ident.pop(CHILD, None)
        return on_sleep

    def assertRefusedUntouched(self, got):
        self.assertIsInstance(got.error, lanes.LaneError, got.text)
        self.assertEqual(self.world.signals, [], got.text)
        self.assertEqual(got.reads, [], got.text)

    def test_over_the_limit_stops_exactly_that_pid_loud_with_a_record(self):
        """Catches: a verb that only reports; a stop by group or name; polling on after the stop."""
        got = self.run_verb([LIMIT + 1])
        self.assertEqual(self.world.signals, [(CHILD, signal.SIGTERM)], got.text)
        self.assertEqual(set(got.reads), {CHILD})
        self.assertEqual(exit_code(got), MEMORY_STOPPED, got.text)
        self.assertLoud(got.text, LIMIT + 1)
        self.assertTrue(self.records_naming(CHILD, LIMIT + 1), "no record of the stop on disk")
        # Read later with nothing else to explain it. Catches: the stop calling a child an app.
        self.assertIn("ingest", self.record_text(CHILD, LIMIT + 1))
        self.assertNotIn("(app)", self.record_text(CHILD, LIMIT + 1))

    def test_the_record_is_on_disk_before_the_signal(self):
        """Catches: a record lost exactly when the stop mattered."""
        on_disk = []
        self.world.before_signal = lambda: on_disk.append(
            bool(self.records_naming(CHILD, LIMIT + 1)))
        got = self.run_verb([LIMIT + 1])
        self.assertEqual(on_disk[:1], [True], got.text)

    def test_at_the_limit_there_is_no_stop_and_its_own_end_exits_zero(self):
        """Catches: `>=` for `>`, and an ordinary end reported as a stop."""
        got = self.run_verb([LIMIT], on_sleep=self.ends_at(2))
        self.assertEqual(self.world.signals, [], got.text)
        self.assertEqual(exit_code(got), 0, got.text)
        self.assertEqual(self.records_naming(CHILD), [], got.text)
        # This watch did not start it, so a 0 here cannot say it succeeded, and must say so.
        self.assertIn("exit unknown", got.text)

    def test_a_role_the_tooling_reads_is_refused_with_nothing_started(self):
        """A release, an owner watch and the simulator verbs read these names, so a child under one
        changes what they do. Catches: the check after the start, and any name left off the list."""
        for role in ("app", "owner", "keeper", "parker", "frontend", "viewer"):
            with self.subTest(role), mock.patch.object(lanetest, "start", create=True) as start, \
                    mock.patch.object(lanetest, "record") as record:
                got = self.run_verb([LIMIT + 1], "--role", role, "--", "/bin/echo")
                start.assert_not_called()
                record.assert_not_called()
                self.assertRefusedUntouched(got)

    def test_launchservices_is_never_asked(self):
        """It lists apps, so asking it would call every recorded child gone and never stop one.
        Catches: the app route's listing check left on this route."""
        got = self.run_verb([LIMIT + 1])
        self.assertEqual(self.world.signals, [(CHILD, signal.SIGTERM)], got.text)
        asked = [a for a in self.world.answered if os.path.basename(str(a[0])) == "lsappinfo"]
        self.assertEqual(asked, [], got.text)

    def test_a_pid_not_recorded_under_this_job_is_refused(self):
        """The record is what keeps stable Hylla out. Catches: any live pid accepted."""
        got = self.run_verb([LIMIT + 1], pid=OTHER_APP)
        self.assertRefusedUntouched(got)

    def test_a_pid_recorded_under_another_job_is_refused(self):
        """Catches: records searched across jobs."""
        lanetest.ensure("otherjob", self.root)
        lanetest.record("otherjob", OTHER_APP, "ingest", self.root)
        got = self.run_verb([LIMIT + 1], pid=OTHER_APP)
        self.assertRefusedUntouched(got)

    def test_a_reused_pid_is_refused(self):
        """Catches: a pid matched with no start identity, which signals a stranger."""
        self.world.ident[CHILD] = ("Sat Oct 31 23:00:00 2026", "/x/stranger")
        got = self.run_verb([LIMIT + 1])
        self.assertRefusedUntouched(got)

    def test_a_recorded_app_is_refused(self):
        """It has its owner watch, whose stop is the whole app's. Catches: two stops on one app."""
        lanetest.record(self.job, APP, "app", self.root)
        got = self.run_verb([LIMIT + 1], pid=APP)
        self.assertRefusedUntouched(got)

    def test_unreadable_guards_refuse_before_anything_starts(self):
        """Catches: a watch with no limit, reporting that it holds one."""
        for label, value in (("absent", None), ("broken", b"{")):
            with self.subTest(label):
                self.set_guards(value)
                got = self.run_verb([LIMIT + 1])
                self.assertRefusedUntouched(got)
                self.assertSaysGuardTrouble(got.text)

    def test_a_footprint_it_cannot_read_is_said_and_the_watch_goes_on(self):
        """Catches: a read failure taken as under the limit for good, or ending the watch."""
        got = self.run_verb([OSError("no such reading"), LIMIT + 1])
        self.assertEqual(self.world.signals, [(CHILD, signal.SIGTERM)], got.text)
        self.assertRegex(got.text.lower(), "footprint", got.text)

    def test_a_limit_gone_bad_mid_watch_is_said_and_the_watch_goes_on(self):
        """Catches: the guards read only at the start, or a bad file ending the watch."""
        self.first = True

        def breaks():
            if self.first:
                self.first = False
                self.set_guards(b"{")

        def repairs(_n):
            self.set_guards(DECLARED)
        got = self.run_verb([LIMIT + 1], on_read=breaks, on_sleep=repairs)
        self.assertEqual(self.world.signals, [(CHILD, signal.SIGTERM)], got.text)
        self.assertSaysGuardTrouble(got.text)

    def test_a_stop_that_fails_is_loud_recorded_and_tried_again(self):
        """Catches: a failed stop reported as finished, and a single try."""
        self.world.undying.add(CHILD)
        with mock.patch.object(lanetest, "TERM_GRACE_S", 0):
            got = self.run_verb([LIMIT + 1], on_sleep=self.ends_at(2))
        self.assertGreater(self.world.signals.count((CHILD, signal.SIGTERM)), 1, got.text)
        self.assertIn("NOT stopped", got.text)
        self.assertIn("NOT stopped", self.record_text(CHILD, LIMIT + 1))

    def test_a_pid_reused_after_the_reading_gets_no_signal(self):
        """Catches: a stop aimed by the identity read at the start, with no fresh look."""
        def replaced():
            self.world.ident[CHILD] = ("Sat Oct 31 23:00:00 2026", "/x/stranger")
        got = self.run_verb([LIMIT + 1], on_read=replaced)
        self.assertEqual(self.world.signals, [], got.text)

    def test_a_hung_ps_sends_no_signal_and_a_later_answer_stops_it(self):
        """A slow `ps` says nothing of the process. Catches: a signal with no fresh identity, and a
        watch that gives up while the footprint still reads over."""
        self.first = True

        def hangs():
            if self.first:
                self.first = False
                self.world.ps_hung = True

        def answers(n):
            if n >= 2:
                self.world.ps_hung = False
        got = self.run_verb([LIMIT + 1], on_read=hangs, on_sleep=answers)
        self.assertEqual(self.world.signalled_while_ps_hung, [], got.text)
        self.assertEqual(self.world.signals, [(CHILD, signal.SIGTERM)], got.text)
        self.assertIn("ps never answers", got.text)

    def test_the_start_form_records_before_the_first_reading(self):
        """Catches: a child watched before a release could find and end it."""
        recorded_at_read = []
        started = []
        with open(os.path.join(self.path, lanetest.PIDS), "w") as fh:
            json.dump([], fh)

        def start(job, argv, role, root=None):
            started.append((job, list(argv), role))
            return types.SimpleNamespace(pid=CHILD, returncode=None, poll=lambda: None,
                                         wait=lambda timeout=None: -signal.SIGTERM)

        def read_records():
            recorded_at_read.append([r["pid"] for r in lanetest.records(self.path)])
        with mock.patch.object(lanetest, "start", create=True, side_effect=start):
            got = self.run_verb([LIMIT + 1], "--role", "ingest", "--", "/bin/echo", "hi",
                                on_read=read_records)
        self.assertEqual(started, [(self.job, ["/bin/echo", "hi"], "ingest")], got.text)
        self.assertEqual(recorded_at_read[:1], [[CHILD]], got.text)
        self.assertEqual(self.world.signals, [(CHILD, signal.SIGTERM)], got.text)

    def test_the_two_forms_never_mix_and_each_is_whole(self):
        """Catches: a command silently dropped beside --pid, and a start with no role, whose log and
        record would have no name."""
        for label, argv in (("both", ("--pid", str(CHILD), "--role", "r", "--", "/bin/echo")),
                            ("a role and no command", ("--role", "r")),
                            ("a command and no role", ("--", "/bin/echo")),
                            ("neither", ("--neither",)),
                            ("a role that is a path", ("--role", "../r", "--", "/bin/echo"))):
            with self.subTest(label), mock.patch.object(lanetest, "start", create=True) as start:
                got = self.run_verb([LIMIT + 1], *argv)
                start.assert_not_called()
                self.assertNotEqual(exit_code(got), 0, got.text)
                self.assertEqual(self.world.signals, [], got.text)
                self.assertEqual(got.reads, [], got.text)


class WatchFollowsItsChild(unittest.TestCase):
    """The moves a real re-exec cannot be timed to make: a process gone at the look, and a record
    that fails. Stand-ins for the guard and `ps`, since the subject is this loop's own choice."""

    def run_watch(self, identity, record, polls):
        guards = []

        class Guard:
            def __init__(self, _pid, _label, ident, **_kwargs):
                self.ident = ident
                guards.append(self)

            def poll(self):
                return None

        child = mock.Mock()
        child.poll.side_effect = polls
        with mock.patch.object(focus, "RecordedGuard", Guard), \
                mock.patch.object(lanetest, "identity", side_effect=identity), \
                mock.patch.object(lanetest, "record", side_effect=record) as recorded:
            code = focus.watch_recorded(4242, ("start", "/bin/sh"), "r", "job", child=child,
                                        sleep=lambda _s: None)
        return code, guards[0].ident, recorded.call_count

    def test_a_process_gone_at_the_look_is_no_reexec(self):
        """`ps` says nothing of a process between its end and the reap. Catches: `None` taken for a
        new identity, then recorded."""
        code, ident, records = self.run_watch(lambda _pid: None, None, [None, 5])
        self.assertEqual((code, ident, records), (5, ("start", "/bin/sh"), 0))

    def test_a_failed_record_is_tried_again_and_ends_nothing(self):
        """A record that stays old leaves a stray after `release`, and a watch that ends leaves the
        limit unheld. Catches: either failure ending the watch, the record not tried again, and the
        guard not following until the record lands."""
        moved = ("start", "/usr/bin/python")
        for failure in (reap.ReapError("root"), lanetest.LaneTestError("gone"), OSError("disk")):
            with self.subTest(failure=repr(failure)):
                code, ident, records = self.run_watch(lambda _pid: moved, [failure, None],
                                                      [None, None, None, 0])
                self.assertEqual((code, ident, records), (0, moved, 2))


class RealChildOverItsLimit(Confined):
    """The real reader, the real signal and a real process growing past a declared limit."""

    JOB = "realchild"

    def setUp(self):
        super().setUp()
        self.set_guards({**DECLARED, "app_memory_limit_bytes": 50_000_000})
        lanetest.ensure(self.JOB, self.root)

    def verb(self, *argv):
        """The real command in its own process, so its exit is what a runner reads."""
        return subprocess.run([sys.executable, "-B", lanes.__file__, "memory-watch", self.JOB, *argv],
                              capture_output=True, text=True, timeout=120, env=os.environ)

    def watch_python(self, code):
        return self.verb("--role", "eater", "--", sys.executable, "-B", "-c", code)

    def reexec(self, code, after=1.0):
        """A child whose program changes under the same pid and start time, as Homebrew's python
        launcher does: `ps` reads `/bin/sh`, then python."""
        return ["/bin/sh", "-c",
                f"sleep {after:g}; exec {shlex.quote(sys.executable)} -B -c {shlex.quote(code)}"]

    def test_a_child_that_reexecs_under_the_watch_is_still_stopped_over_its_limit(self):
        """This watch holds the child unreaped, so its pid cannot be another process's. Catches: the
        limit lapsing once the path changes, with the stop refused as "another process"."""
        done = self.verb("--role", "eater", "--",
                         *self.reexec("import time; held = b'x' * 200_000_000; time.sleep(15)"))
        self.assertEqual(done.returncode, MEMORY_STOPPED, done.stdout + done.stderr)

    def test_a_child_that_reexecs_under_the_watch_passes_its_exit_on(self):
        """Catches: a fix that reads the path change as the child's end."""
        done = self.verb("--role", "quick", "--", *self.reexec("import time, sys; time.sleep(2); "
                                                               "sys.exit(7)"))
        self.assertEqual(done.returncode, 7, done.stdout + done.stderr)

    def test_a_child_that_reexecs_between_its_record_and_the_check_is_not_refused(self):
        """Seen once as `memory-watch refused: pid … is not the process recorded`. The delay makes
        that order certain. Catches: a good run refused, and a record left naming the old program,
        which `release` would then not end."""
        real_record = lanetest.record

        def slow_record(*args, **kwargs):
            got = real_record(*args, **kwargs)
            time.sleep(1.5)
            return got
        with mock.patch.object(lanetest, "record", side_effect=slow_record):
            code = lanes.memory_watch(
                self.JOB, role="quick", root=self.root,
                command=self.reexec("import time, sys; time.sleep(2); sys.exit(7)", after=0.3))
        self.assertEqual(code, 7)
        last = lanetest.records(lanetest.testdir(self.JOB, self.root))[-1]
        self.assertNotEqual(os.path.basename(last["comm"]), "sh", last)

    def test_a_child_that_reexecs_under_the_watch_is_recorded_as_it_now_is(self):
        """`release` ends a process only when its record still matches, so an old record leaves a
        stray that outlives its lane. Catches: the record left at the program it started as."""
        watch = subprocess.Popen([sys.executable, "-B", lanes.__file__, "memory-watch", self.JOB,
                                  "--role", "sleeper", "--",
                                  *self.reexec("import time; time.sleep(25)")],
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=os.environ)
        self.addCleanup(watch.wait)
        self.addCleanup(watch.terminate)
        path = lanetest.testdir(self.JOB, self.root)
        deadline, pid, now = time.monotonic() + 20, None, None
        while time.monotonic() < deadline:
            recs = lanetest.records(path)
            pid = recs[-1]["pid"] if recs else None
            now = lanetest.identity(pid) if pid else None
            if now and os.path.basename(now[1]) != "sh" and any(
                    r["pid"] == pid and (r["start"], r["comm"]) == now for r in recs):
                break
            time.sleep(0.2)
        else:
            self.fail(f"no record names pid {pid} as it now is, {now}: {lanetest.records(path)}")
        self.addCleanup(self.real_kill, pid, signal.SIGKILL)

    def test_the_child_is_stopped_and_a_sibling_lives(self):
        """Catches: a route that passes only on stand-ins, and a stop that reaches past its pid."""
        sibling = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"])
        self.addCleanup(sibling.wait)
        self.addCleanup(sibling.kill)
        done = self.watch_python("import time; held = b'x' * 200_000_000; time.sleep(60)")
        self.assertEqual(done.returncode, MEMORY_STOPPED, done.stdout + done.stderr)
        self.assertIsNone(sibling.poll(), done.stdout)
        self.assertRegex(done.stdout.lower(), "footprint", done.stdout)

    def test_a_child_failing_later_passes_its_exit_on(self):
        """A runner reads this exit. Catches: a failed ingest reading as 0 in the queue's history."""
        done = self.watch_python("import sys, time; time.sleep(3); sys.exit(7)")
        self.assertEqual(done.returncode, 7, done.stdout + done.stderr)

    def test_a_child_failing_at_once_passes_its_exit_on(self):
        """Catches: a command that ran read as a refusal, which says nothing started."""
        done = self.watch_python("raise SystemExit(7)")
        self.assertEqual(done.returncode, 7, done.stdout + done.stderr)

    def test_a_child_succeeding_at_once_exits_zero(self):
        """Catches: every quick command read as a refusal."""
        done = self.verb("--role", "quick", "--", "/usr/bin/true")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)

    def test_a_child_killed_by_a_signal_exits_as_a_shell_says(self):
        """Catches: a negative code, which a runner reads as some other number."""
        done = self.watch_python("import os, signal; os.kill(os.getpid(), signal.SIGKILL)")
        self.assertEqual(done.returncode, 128 + signal.SIGKILL, done.stdout + done.stderr)

    def test_a_refusal_exits_three_with_nothing_started(self):
        """A runner reads the exit. Catches: a refusal the wrapper turns into a pass."""
        marker = os.path.join(self.box, "ran")
        done = self.verb("--role", "app", "--", "/usr/bin/touch", marker)
        self.assertEqual(done.returncode, 3, done.stdout + done.stderr)
        self.assertFalse(os.path.exists(marker), "a refused command ran")
        self.assertEqual(lanetest.records(lanetest.testdir(self.JOB, self.root)), [])

    def test_a_child_it_cannot_record_is_ended_and_refused(self):
        """A release finds what it ends by record, so an unrecorded child outlives everyone.
        Catches: a refusal leaving it running, while its words say nothing started."""
        real = lanetest.start if hasattr(lanetest, "start") else None
        kept = []

        def start(*args, **kwargs):
            kept.append(real(*args, **kwargs))
            return kept[-1]
        failing = lanetest.LaneTestError("cannot record it")
        with mock.patch.object(lanetest, "start", create=True, side_effect=start), \
                mock.patch.object(lanetest, "record", side_effect=failing):
            got = attempt(lambda: lanes.main(["memory-watch", self.JOB, "--role", "eater", "--",
                                              sys.executable, "-c",
                                              "import time; time.sleep(60)"]))
        self.assertIsInstance(got.error, lanes.LaneError, got.text)
        self.assertEqual(len(kept), 1, got.text)
        self.addCleanup(kept[0].wait)
        self.assertIsNotNone(kept[0].poll(), f"still running: {got.text}")


if __name__ == "__main__":
    unittest.main(verbosity=2)
