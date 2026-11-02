"""The memory guard's watches over a slow `ps`, a hung `lsappinfo` and a failed spawn, and what the
queue says while it waits.

Runs inside memguard_test's fences, by extending its classes: a real confined queue and lanetest's
real stop route, replaced only at the true boundary. Only the cases written here run from this
file (`load_tests`).

Each test's docstring names a wrong fix that would otherwise pass.
"""

import errno
import json
import os
import signal
import subprocess
import unittest
from unittest import mock

import focus
import lanes
import lanetest
import memguard_test as base

APP, OWNER, FRONT_END = base.APP, base.OWNER, base.FRONT_END
LIMIT = base.LIMIT
TRIES = focus.OWNER_PS_TRIES


def load_tests(loader, _standard, _pattern):
    """Only the tests each class here defines. Extending a memguard_test class inherits its tests,
    which that suite already runs."""
    suite = unittest.TestSuite()
    for case in list(globals().values()):
        if isinstance(case, type) and issubclass(case, unittest.TestCase) \
                and case.__module__ == __name__:
            suite.addTests(case(name) for name in loader.getTestCaseNames(case)
                           if name in vars(case))
    return suite


class SlowPs(base.World):
    """A world whose `ps` follows a script: one word per identity read, True for a timeout. Past the
    script it answers, or with `forever` it never does again."""

    def __init__(self, script=(), forever=False, **kw):
        super().__init__(**kw)
        self.script, self.forever = list(script), forever

    def identity(self, pid):
        if self.script.pop(0) if self.script else self.forever:
            raise lanetest.PsTimeout(f"fixture: ps timed out for {pid}")
        return super().identity(pid)


class AppListFails(SlowPs):
    """A world whose nth `lsappinfo` follows `plan(n)`: None answers, an exception is a failed
    spawn, a string is those words on a non-zero exit. Every call must carry a timeout, failing or
    not, so a route with no bound fails here rather than only when a fixture hangs it."""

    def __init__(self, plan, **kw):
        super().__init__(**kw)
        self.plan, self.asked = plan, 0

    def answer(self, argv, timeout=None):
        if os.path.basename(str(argv[0])) != "lsappinfo":
            return super().answer(argv, timeout)
        self.asked += 1
        if timeout is None:
            self.unbounded.append(list(argv))
            raise AssertionError(f"{argv} would hang: it has no timeout")
        failure = self.plan(self.asked)
        if isinstance(failure, BaseException):
            raise failure
        if failure is not None:
            return subprocess.CompletedProcess(argv, 1, "", failure)
        return super().answer(argv, timeout)


def only_call(number, failure):
    return lambda n: failure if n == number else None


def from_call(number, failure, through=None):
    return lambda n: failure if n >= number and (through is None or n <= through) else None


class ParkedWatch(base.HookRoute):
    """`keep-parked --pid` through `main`, with no real sleep in its parking loop, under a bound. Its
    three identity reads before parking are the app's, the owner's and the guard's arming. Its first
    `lsappinfo` is the guard's arming and its second the first sweep."""

    STARTUP = [False] * 3
    SWEEP = 2

    def parked(self, footprints, polls=400, argv=None):
        argv = argv or ["keep-parked", "--pid", str(APP), "--owner", str(OWNER)]
        reads, reader = self.footprint_reader(footprints)
        real = focus.watch_parked
        slept = []

        def sleep(_seconds):
            slept.append(1)
            if len(slept) >= polls:
                raise base.PollsRanOut(f"still parking after {len(slept)} sleeps")

        def fast(alive, served):
            return real(alive, served, poll_s=0, alive_s=0, sleep=sleep)
        # The watch after parking has its own loop and real sleep, so it takes the bound too.
        with reader, self.fast_polls(polls=polls), \
                mock.patch.object(focus, "watch_parked", side_effect=fast), \
                mock.patch.object(focus, "_own_session"), mock.patch.object(signal, "signal"):
            got = base.attempt(lambda: focus.main(argv))
        got.reads = reads
        return got

    def test_an_unlisted_pid_never_has_its_footprint_read(self):
        """Ruled: a footprint is read only for a pid verified as a test app. On this route the guard
        arms with nothing verified, and its stop's fresh look refuses such a pid anyway, so no
        signal would show the read: only the reader's calls can. The said line shows the guard did
        poll, and the listed control shows the reader is reached. Catches: the footprint read ahead
        of the arming check in `MemoryGuard.poll`; an arming that lets an unlisted pid through."""
        self.declare_hook()
        for bundle in (None, "app.hylla", "app.hylla.dev", "app.hylla.test"):
            with self.subTest(bundle=bundle):
                self.world = base.World(bundle=bundle)
                self.world.owner_checks_left = 3
                got = self.parked([LIMIT + 1])
                self.assertEqual(got.reads, [], got.text)
                self.assertIn("memory limit not checked", got.text)
                self.assertEqual(self.world.signals, [], got.text)

        self.world = base.World()
        self.world.owner_checks_left = 3
        got = self.parked([LIMIT - 1])
        self.assertEqual(set(got.reads), {APP}, got.text)

    def test_a_listing_that_fails_never_has_the_footprint_read(self):
        """A failed listing verifies nothing, so it reads as unlisted here. Catches: the arming
        check's failure taken as a pass, which reads a pid nobody has named."""
        self.declare_hook()
        failure = OSError(errno.EAGAIN, "fixture: lsappinfo did not spawn")
        self.world = AppListFails(lambda _n: failure)
        self.world.owner_checks_left = 3
        got = self.parked([LIMIT + 1])
        self.assertEqual(self.world.unbounded, [], got.text)
        self.assertEqual(got.reads, [], got.text)
        self.assertIn("memory limit not checked", got.text)
        self.assertEqual(self.world.signals, [], got.text)

    def test_a_failed_spawn_in_the_sweep_is_said_the_next_sweep_works_and_the_owner_end_quits(self):
        """Three alive checks: the first sweep fails after the first, the next sweep works after the
        second, the third sees the owner gone. ENOMEM beside EAGAIN since they are different
        OSError classes. Catches: OSError left out of the sweep's catch, which ends the watch and
        lets the app outlive its owner; and a catch of BlockingIOError alone."""
        self.declare_hook()
        for code in (errno.EAGAIN, errno.ENOMEM):
            with self.subTest(code=errno.errorcode[code]):
                failure = OSError(code, "fixture: lsappinfo did not spawn")
                self.world = AppListFails(only_call(self.SWEEP, failure))
                self.world.owner_checks_left = 3
                got = self.parked([LIMIT - 1])
                self.assertEqual(self.world.unbounded, [], got.text)
                self.assertIsNone(got.error, got.text)
                self.assertRegex(got.text, r"NOT PARKED: .*fixture: lsappinfo did not spawn")
                self.assertIn("recovered: every test app parks again", got.text)
                self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)

    def test_a_sweep_with_no_failure_says_nothing_and_a_defect_in_it_stays_loud(self):
        """Controls. Catches: `except Exception` round the sweep, which turns a real defect into a
        NOT PARKED line repeated for ever; and a catch that reads every sweep as failed."""
        self.declare_hook()
        self.world = AppListFails(lambda _n: None)
        self.world.owner_checks_left = 3
        got = self.parked([LIMIT - 1])
        self.assertEqual(self.world.unbounded, [], got.text)
        self.assertIsNone(got.error, got.text)
        self.assertNotIn("NOT PARKED", got.text)
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)

        # The exact type: FocusError is a RuntimeError, and a defect must not pass as one.
        self.world = AppListFails(only_call(self.SWEEP, RuntimeError("fixture: a defect")))
        got = self.parked([LIMIT - 1])
        self.assertIs(type(got.error), RuntimeError, got.text)

    def test_a_memory_stop_whose_app_has_left_the_listing_is_a_stop_that_worked(self):
        """LaunchServices drops an ended app at its own pace, so the watch's next listing may lack
        it. That makes the arming check in `quit_with_owner` a return saying the app already ended
        when the process is gone; the control below keeps its refusal for a process that runs.
        Catches: the arming check left as it is, which turns a good stop into an exit of 1."""
        self.declare_hook()
        world = self.world
        world.before_signal = lambda: setattr(world, "bundle", None)
        got = self.parked([LIMIT + 1])
        self.assertIsNone(got.error, got.text)
        self.assertEqual(got.result, 0, got.text)
        self.assertEqual(world.signals, [(APP, signal.SIGTERM)], got.text)
        self.assertLoud(got.text, LIMIT + 1)
        self.assertNotIn("no running test app", got.text)

    def test_a_memory_stop_with_the_app_still_listed_ends_clean(self):
        """Control: the other order of the same race. Catches: a return made only for an app the
        listing has dropped, leaving this order to fall through to a second stop."""
        self.declare_hook()
        got = self.parked([LIMIT + 1])
        self.assertIsNone(got.error, got.text)
        self.assertEqual(got.result, 0, got.text)
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)

    def test_a_running_pid_never_listed_with_no_stop_still_refuses_at_the_owner_end(self):
        """Control: the developer's own Hylla runs and never lists as a test app. Catches: an
        unlisted pid read as an app that ended, which drops the one check that keeps this watch off
        his app."""
        self.declare_hook()
        for bundle in (None, "app.hylla"):
            with self.subTest(bundle=bundle):
                self.world = base.World(bundle=bundle)
                self.world.owner_checks_left = 3
                got = self.parked([LIMIT + 1])
                self.assertIsInstance(got.error, focus.FocusError, got.text)
                self.assertIn("no running test app", got.text)
                self.assertEqual(self.world.signals, [], got.text)

    def test_a_hung_lsappinfo_in_the_sweep_is_bounded_said_and_the_owner_end_still_quits(self):
        """Two hangs: the guard's arming read takes the first, the sweep the second. The fence fails
        a call with no timeout, which would hang this loop for ever. Catches: a sweep with no bound,
        which stops the memory poll and the owner check together; and a bound whose PsTimeout
        `keep_parked` does not catch, which ends the watch instead of hanging it."""
        self.declare_hook()
        self.world.lsappinfo_hangs = 2
        self.world.owner_checks_left = 3
        got = self.parked([LIMIT - 1])
        self.assertEqual(self.world.unbounded, [], got.text)
        self.assertIsNone(got.error, got.text)
        self.assertIn("NOT PARKED: lsappinfo list ran past", got.text)
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)

    def test_under_the_limit_a_ps_that_never_answers_ends_at_its_bound_and_says_each_poll(self):
        """Catches: True on a timeout with no count, which parks for ever with the owner's end
        unseen and nothing in the log to say why."""
        self.declare_hook()
        self.world = SlowPs(self.STARTUP, forever=True)
        got = self.parked([LIMIT - 1])
        self.assertIsInstance(got.error, focus.FocusError, got.text)
        for poll in (1, TRIES):
            self.assertIn(f"poll {poll} of {TRIES}", got.text)
        self.assertEqual(self.world.signals, [], got.text)

    def test_a_good_answer_resets_the_count_and_a_slow_ps_is_said(self):
        """Two runs just under the bound, more than the bound together, a good poll between them.
        Catches: a count of timeouts over the watch's whole life, which ends a long watch over two
        slow spells that were each fine; and a timeout passed over silently."""
        self.declare_hook()
        self.world = SlowPs([*self.STARTUP, *[True] * (TRIES - 1), False, False,
                             *[True] * (TRIES - 1)])
        self.world.owner_checks_left = 4
        got = self.parked([LIMIT - 1])
        self.assertIsNone(got.error, got.text)
        self.assertEqual(got.text.count(f"poll {TRIES - 1} of {TRIES}"), 2, got.text)
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)

    def test_over_the_limit_it_keeps_trying_past_the_bound_and_says_so(self):
        """Each poll reads `ps` twice while it fails: the stop's look, then the app's. The stop needs
        a good identity, so it fires once `ps` answers. Catches: the bound applied over the limit,
        which gives up when the machine is at its worst; and silence while it keeps trying."""
        self.declare_hook()
        self.world = SlowPs([*self.STARTUP, *[True] * (2 * (TRIES + 3))])
        got = self.parked([LIMIT + 1])
        self.assertIsNone(got.error, got.text)
        self.assertIn(f"poll {TRIES + 1} of {TRIES}", got.text)
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)


class LaneWatcher(ParkedWatch):
    """`keep-parked --job`, whose `alive` is `lane_apps_alive` and whose only reads of `ps` are that
    check's: one identity per poll, for the one app recorded. Driven through `main`, so these hold
    wherever the count lives, in that check or in its caller."""

    JOB = "memparked"

    def lane_watch(self, polls=3 * TRIES):
        self.declare_hook()
        path, _data = lanetest.ensure(self.JOB, self.root)
        with open(os.path.join(path, lanetest.PIDS), "w", encoding="utf-8") as fh:
            json.dump([{"pid": APP, "start": base.IDENTS[APP][0], "comm": base.IDENTS[APP][1],
                        "role": "app"}], fh)
        return self.parked([LIMIT - 1], polls=polls,
                           argv=["keep-parked", "--job", self.JOB, "--root", self.root])

    def test_a_ps_that_never_answers_is_said_each_poll_and_ends_at_its_bound(self):
        """Catches: True on every timeout with no count, which parks for ever with nothing in the
        log to say why; and a timeout read as the app's end, which stops parking while his screen
        still needs it, with no word of why."""
        self.world = SlowPs(forever=True)
        got = self.lane_watch()
        self.assertIsInstance(got.error, focus.FocusError, got.text)
        for poll in (1, TRIES):
            self.assertIn(f"poll {poll} of {TRIES}", got.text)
        self.assertNotIn(f"poll {TRIES + 1} of {TRIES}", got.text)
        self.assertEqual(self.world.signals, [], got.text)

    def test_a_good_answer_resets_the_count_and_a_slow_ps_is_said(self):
        """Two runs just under the bound, more than the bound together, a good poll between them;
        then the app's end. Catches: a count over the watcher's whole life, which ends a long
        watcher over two slow spells that were each fine; and a timeout passed over silently."""
        self.world = SlowPs([*[True] * (TRIES - 1), False, *[True] * (TRIES - 1)])
        self.world.app_checks_left = 1
        got = self.lane_watch()
        self.assertIsNone(got.error, got.text)
        self.assertEqual(got.result, 0, got.text)
        self.assertEqual(got.text.count(f"poll {TRIES - 1} of {TRIES}"), 2, got.text)
        self.assertEqual(self.world.signals, [], got.text)

    def test_with_every_answer_good_it_ends_with_the_app_and_says_no_slow_poll(self):
        """Control, past the bound in good polls. Catches: a count of polls, not of slow ones."""
        self.world = SlowPs()
        self.world.app_checks_left = 2 * TRIES
        got = self.lane_watch(polls=4 * TRIES)
        self.assertIsNone(got.error, got.text)
        self.assertEqual(got.result, 0, got.text)
        self.assertNotIn(f"poll 1 of {TRIES}", got.text)
        self.assertEqual(self.world.signals, [], got.text)


class OwnerEndAppList(base.WatchCase):
    """The listing `quit_with_owner` asks for at the owner's end: its only look at whether this is
    still a test app before the quit. Its first `lsappinfo` is the arming check; under the limit the
    guard asks nothing, so its second is that listing. `poll 1 of` is the slow `ps` path's wording,
    whose count and bound these share."""

    # A failed spawn, and a non-zero exit that `running_test_apps` raises as a FocusError.
    FAILURES = (OSError(errno.EAGAIN, "fixture: lsappinfo did not spawn"),
                "fixture: lsappinfo exited 1")
    FIRST_LOOK = 2

    def owner_gone(self, footprint=LIMIT - 1, polls=TRIES + 8):
        return self.watch([footprint], owner_alive=lambda: False, polls=polls)

    def test_a_failed_listing_is_said_and_the_next_poll_quits(self):
        """Catches: no catch here, which loses the quit and leaves the app outliving its owner; a
        failed listing read as the app's end, which returns with no signal; and a quit made without
        the listing, which signals on the failed poll and never sleeps."""
        for failure in self.FAILURES:
            with self.subTest(failure=repr(failure)):
                self.world = AppListFails(only_call(self.FIRST_LOOK, failure))
                got = self.owner_gone()
                self.assertEqual(self.world.unbounded, [], got.text)
                self.assertIsNone(got.error, got.text)
                self.assertIn("fixture: lsappinfo", got.text)
                self.assertIn(f"poll 1 of {TRIES}", got.text)
                self.assertEqual(len(got.slept), 1, got.text)
                self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)

    def test_a_listing_that_never_comes_ends_at_its_bound_saying_the_app_is_not_quit(self):
        """Catches: no bound, which polls for ever on a machine that cannot spawn; and a quit at the
        bound with no listing behind it, which could signal a process this watch cannot name."""
        for failure in self.FAILURES:
            with self.subTest(failure=repr(failure)):
                self.world = AppListFails(from_call(self.FIRST_LOOK, failure))
                got = self.owner_gone()
                self.assertEqual(self.world.unbounded, [], got.text)
                self.assertIsInstance(got.error, focus.FocusError, got.text)
                self.assertIn(f"poll {TRIES} of {TRIES}", got.text)
                self.assertNotIn(f"poll {TRIES + 1} of {TRIES}", got.text)
                self.assertIn("NOT quit", got.text)
                self.assertEqual(self.world.signals, [], got.text)

    def test_over_the_limit_a_failed_listing_keeps_trying_past_the_bound(self):
        """As on the slow `ps` path: an app over its limit is the machine at its worst. Over the
        limit each poll asks twice, the stop's fresh look and then the owner's end, so the listing
        fails for TRIES + 2 polls and the stop fires on the next. Catches: the bound applied over
        the limit, which gives up with the over-limit app still running."""
        failure = OSError(errno.EAGAIN, "fixture: lsappinfo did not spawn")
        self.world = AppListFails(from_call(self.FIRST_LOOK, failure,
                                            through=2 * (TRIES + 2) + 1))
        got = self.owner_gone(footprint=LIMIT + 1)
        self.assertEqual(self.world.unbounded, [], got.text)
        self.assertIsNone(got.error, got.text)
        self.assertIn(f"poll {TRIES + 1} of {TRIES}", got.text)
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)

    def test_a_good_listing_quits_at_once_and_a_defect_in_it_stays_loud(self):
        """Controls. Catches: a poll spent before the first look; and `except Exception` round the
        listing, which reads a real defect as a machine short of memory."""
        self.world = AppListFails(lambda _n: None)
        got = self.owner_gone()
        self.assertEqual(self.world.unbounded, [], got.text)
        self.assertIsNone(got.error, got.text)
        self.assertEqual(got.slept, [], got.text)
        self.assertNotIn(f"poll 1 of {TRIES}", got.text)
        self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)

        # The exact type: FocusError is a RuntimeError, and a defect must not pass as one.
        self.world = AppListFails(only_call(self.FIRST_LOOK, RuntimeError("fixture: a defect")))
        got = self.owner_gone()
        self.assertIs(type(got.error), RuntimeError, got.text)
        self.assertEqual(self.world.signals, [], got.text)


class OwnerEndAfterAStop(base.JobWatch):
    """After a good memory stop the watch waits on the owner alone: nothing but that wait still ends
    the job's front end and slot."""

    def slow_after_the_stop(self, script=(), forever=False):
        """A world whose `ps` turns slow once the stop is done and its daemon handled, so the stop
        itself saw a good `ps`."""
        world = SlowPs(named=(APP, FRONT_END))
        self.world = world
        strays = lanetest.stop_strays.return_value

        def go_slow(*_args, **_kwargs):
            world.script, world.forever = list(script), forever
            return strays
        lanetest.stop_strays.side_effect = go_slow
        return world

    def test_a_slow_ps_on_the_owner_is_said_and_its_end_still_releases_the_job(self):
        """Catches: no catch round this loop's `owner_alive`, which ends the watch and leaves the
        front end and slot running with no one to end them."""
        world = self.slow_after_the_stop([True] * 3)
        got = self.job_watch([LIMIT + 1])
        self.assertIsNone(got.error, got.text)
        self.assertStopFired(got)
        self.assertIn(f"poll 3 of {TRIES}", got.text)
        self.released.assert_called_once()
        self.assertIn((FRONT_END, signal.SIGTERM), world.signals, got.text)

    def test_a_ps_that_never_answers_ends_at_its_bound_and_releases_nothing(self):
        """Without an answer the watch cannot tell the owner has ended. Catches: a `ps` timeout read
        as the owner's end, which releases a job an agent is still using; and no bound at all."""
        world = self.slow_after_the_stop(forever=True)
        got = self.job_watch([LIMIT + 1])
        self.assertIsInstance(got.error, focus.FocusError, got.text)
        self.assertIn(f"poll {TRIES} of {TRIES}", got.text)
        self.assertIn("NOT released", got.text)
        self.released.assert_not_called()
        self.assertEqual(world.signals, [(APP, signal.SIGTERM)], got.text)


class SpawnFails(base.WatchCase):
    """A machine out of memory is where spawning `lsappinfo` fails, and where the owner tie and the
    guard matter most."""

    def test_a_failed_spawn_while_arming_is_said_and_stops_nothing(self):
        """The control beside it raises through: an error nobody foresaw must stay loud. Catches:
        OSError left out of the catch; and `except Exception`, which hides a real defect."""
        for code in (errno.EAGAIN, errno.ENOMEM, errno.EMFILE):
            with self.subTest(code=errno.errorcode[code]):
                def failed(_argv, code=code):
                    raise OSError(code, "fixture: lsappinfo did not spawn")
                guard = focus.MemoryGuard(APP, runner=failed, footprint=lambda _: LIMIT + 1)
                got = base.attempt(guard.poll)
                self.assertIsNone(got.error, got.text)
                self.assertIsNone(got.result, got.text)
                self.assertIn("fixture: lsappinfo did not spawn", got.text)
                self.assertEqual(self.world.signals, [], got.text)

        def defect(_argv):
            raise RuntimeError("fixture: a defect")
        got = base.attempt(focus.MemoryGuard(APP, runner=defect).poll)
        self.assertIsInstance(got.error, RuntimeError, got.text)

    def test_a_failed_spawn_at_the_stop_keeps_watching_and_the_next_poll_stops(self):
        """The fresh look before a stop. An error with no words is a case too, since a failed stop
        is told from a finished one by its words. Catches: OSError ending the watch and with it the
        owner tie; and `str(e)` alone, whose empty text reads as no failure at all."""
        listing = (0, base.app_record(1, base.BUNDLE, APP), "")
        for failure in (BlockingIOError(errno.EAGAIN, "fixture: lsappinfo did not spawn"),
                        OSError()):
            with self.subTest(failure=repr(failure)):
                self.world = base.World()
                calls, slept = [], []

                def runner(_argv, failure=failure):
                    calls.append(1)
                    if len(calls) == 2:  # After the arming read: the first poll's fresh look.
                        raise failure
                    return listing

                # Counts sleeps, not listings: a watch that stops asking lists nothing more, and
                # would spin here for ever under a count of listings.
                def sleep(_seconds):
                    slept.append(1)
                    if len(slept) >= 20:
                        raise base.PollsRanOut("still polling")
                got = base.attempt(lambda: focus.quit_with_owner(
                    APP, lambda: True, runner=runner, sleep=sleep,
                    footprint=lambda _: LIMIT + 1))
                self.assertIsNone(got.error, got.text)
                self.assertIn("NOT stopped", got.text)
                self.assertEqual(self.world.signals, [(APP, signal.SIGTERM)], got.text)


class ToldStaysTold(base.WatchCase):
    def test_a_failed_stop_repeated_once_is_not_repeated_by_a_later_release(self):
        """A failed stop is rewritten on every poll. Catches: each rewrite clearing the mark, which
        reports an old stop as news at every release while the app stays over its limit."""
        job = "memwatch"
        path, _data = lanetest.ensure(job, self.root)

        def kept(_pid, _ident):
            return {"killed": [], "gone": [], "kept": [("pid", "fixture: kept")], "failed": []}
        guard = focus.MemoryGuard(APP, base.BUNDLE, base.IDENTS[APP], stop=kept, job=job,
                                  root=self.root, footprint=lambda _: LIMIT + 1)

        def repeated():
            report = {"notes": []}
            lanetest._repeat_stops(job, path, self.root, report, False)
            return report["notes"]
        self.assertEqual(base.attempt(guard.poll).result, "over")
        first = repeated()
        self.assertEqual(len(first), 1, first)
        self.assertTrue(base.number_in(first[0], LIMIT + 1), first)
        self.assertEqual(base.attempt(guard.poll).result, "over")
        self.assertEqual(repeated(), [])
        (_name, record), = lanetest.read_stops(self.root)[0]
        self.assertIs(record["told"], True, json.dumps(record))
        self.assertIn("fixture: kept", record["outcome"])


class StopsFolderUnlistable(base.QueueCase):
    def test_the_queue_says_the_failure_and_a_release_still_notes_it(self):
        """A file where the folder belongs fails the listing with something other than
        FileNotFoundError. The queue command is how a person gets out of the pressure these guards
        report. Catches: a listing error raised through it; and a `read_stops` that swallows the
        error, which leaves a release silent about stops it could not read."""
        with open(os.path.join(self.root, lanetest.STOPS_DIR), "w", encoding="utf-8") as fh:
            fh.write("not a folder")
        got = base.attempt(lambda: lanes.main(["queue"]))
        self.assertEqual(base.exit_code(got), 0, got.text)
        self.assertIn(lanetest.STOPS_DIR, got.text)
        report = {"notes": []}
        lanetest._repeat_stops("memjob", self.box, self.root, report, False)
        self.assertEqual(len(report["notes"]), 1, report)
        self.assertIn("not read", report["notes"][0])


class StopRecordsCorrupt(base.QueueCase):
    def test_a_bad_record_is_said_and_the_queue_command_still_exits_zero(self):
        """The queue command is how a person gets out of the pressure these guards report, and
        `stop_lines` catches only OSError, so `read_stops` must take a bad file on itself. The good
        record beside it is still printed. Catches: `read_stops`' catch per file narrowed, which
        lets a ValueError end the command; a JSON non-object reaching `record.get`; and a bad record
        dropped in silence."""
        lanetest.write_stop(self.root, "good.json", {
            "job": "memjob", "pid": APP, "bundle": base.BUNDLE, "footprint_bytes": LIMIT + 1,
            "limit_bytes": LIMIT, "at": "2026-10-31T09:00:00Z", "outcome": "fixture: stopped",
            "testdir": None, "told": False})
        path = os.path.join(self.root, lanetest.STOPS_DIR, "broken.json")
        for label, raw in (("not json", b"{"), ("a JSON non-object", b"[1, 2]"),
                           ("not utf-8", b"\xff\xfe")):
            with self.subTest(file=label):
                with open(path, "wb") as fh:
                    fh.write(raw)
                got = base.attempt(lambda: lanes.main(["queue"]))
                self.assertEqual(base.exit_code(got), 0, got.text)
                self.assertIn(path, got.text)
                self.assertIn("unreadable", got.text)
                self.assertTrue(base.number_in(got.text, LIMIT + 1), got.text)


class HolderLookups(base.QueueCase):
    def test_a_failed_read_is_said_each_look_and_the_holders_once_a_minute(self):
        """A look every 20 s, the read failing on five of them: minutes 0 and 1 name the holders.
        Catches: lsof per holder on every look of a machine already short of memory; and the notice
        tied to the minute with the holders, which reads like a machine gone quiet."""
        lanes.show_queue(self.root, {"slots": 2}, out=base.noop)
        lease = lanes.queue_slot(self.root, 0)
        self.addCleanup(lease.close)
        with lanes.queue_state(self.root) as state:
            state["holders"].append({"pid": os.getpid(), "identity": ["run", "/python"],
                                     "job": "holder", "token": "priority-v1:holder", "slot": 0})
        self.enterContext(mock.patch.object(lanes, "queue_holder", return_value="job holder"))
        looks, notes = [0], []

        def read():
            if looks[0] < 5:
                raise OSError("fixture: sysctl failed")
            return (0, 90)

        # This queue has no deadline and this sleep takes no time, so an admission that never comes
        # would spin for ever without the bound.
        def sleep(_seconds):
            looks[0] += 1
            if looks[0] >= 50:
                raise base.EnoughLooks(f"no admission after {looks[0]} looks: {notes}")
        with mock.patch.object(lanes, "read_memory_levels", side_effect=read), \
                mock.patch.object(lanes, "_holder_said", wraps=lanes._holder_said) as said:
            code = lanes.queued_run(
                "memjob", base.EXIT_SEVEN, root=self.root, load=lambda: (1.0, 1.0, 0.0),
                sleep=sleep, clock=lambda: looks[0] * 20.0, out=notes.append, main=True, cores=8,
                procs=lambda _: 1, sample_s=0.02,
                wall=lambda: base.START_OF_WALL + looks[0] * 20.0,
                environ={"PATH": os.environ["PATH"]})
        self.assertEqual(code, 7, notes)
        self.assertEqual(said.call_count, 2, notes)
        waiting = [n for n in notes if "waiting" in n and "memory read failed" in n]
        self.assertEqual(len(waiting), 5, notes)
        self.assertEqual(sum("holders:" in n for n in waiting), 2, notes)


if __name__ == "__main__":
    unittest.main(verbosity=2)
