"""`lanes.py helper-list`: which WebKit helpers belong to a job's test app. It sends no signal.

A helper's name matches stable Hylla's helpers too, and launchd is its parent, so the only tie to one
app is who macOS holds responsible for it. A wrong tie here would aim a later stop at stable.

Runs on a confined real root and real job records. Replaced at the true boundary: `ps`, the process
identities of pids that do not exist, and the responsibility read, whose real form has its own test.
"""

import os
import signal
import subprocess
import time
import unittest
from unittest import mock

import focus
import lanes
import lanetest
from memguard_test import Confined, attempt, exit_code, number_in


APP, GPU, NETWORK, STABLE_APP, STABLE_GPU, NAMESAKE = (900101, 900102, 900103, 900104, 900105,
                                                       900106)
KIT = "/System/Library/Frameworks/WebKit.framework/XPCServices"
GPU_PATH = f"{KIT}/com.apple.WebKit.GPU.xpc/Contents/MacOS/com.apple.WebKit.GPU"
NETWORK_PATH = f"{KIT}/com.apple.WebKit.Networking.xpc/Contents/MacOS/com.apple.WebKit.Networking"
APP_IDENT = ("Sat Oct 31 09:00:00 2026", "/x/Hylla Test slot9.app/Contents/MacOS/hylla-app")


class HelperList(Confined):
    def setUp(self):
        super().setUp()
        self.job = "probejob"
        self.identities = {APP: APP_IDENT,
                           GPU: ("Sat Oct 31 09:00:01 2026", GPU_PATH),
                           NETWORK: ("Sat Oct 31 09:00:02 2026", NETWORK_PATH)}
        self.responsible = {GPU: APP, NETWORK: APP, STABLE_GPU: STABLE_APP}
        self.listing = [(APP, APP_IDENT[1]), (GPU, GPU_PATH), (NETWORK, NETWORK_PATH),
                        (STABLE_APP, "/Applications/Hylla.app/Contents/MacOS/hylla-app"),
                        (STABLE_GPU, GPU_PATH)]
        self.reads = []
        self.enterContext(mock.patch.object(lanetest, "identity",
                                            side_effect=self.identities.get))
        lanetest.ensure(self.job, self.root)
        lanetest.record(self.job, APP, "app", self.root)

    def read_responsible(self, pid):
        self.reads.append(pid)
        got = self.responsible[pid]
        if isinstance(got, Exception):
            raise got
        return got

    def fake_ps(self, *args):
        self.assertEqual(args, ("-axo", "pid=,comm="))
        return subprocess.CompletedProcess(args, 0, "".join(
            f"{pid} {comm}\n" for pid, comm in self.listing), "")

    def run_verb(self, ps=None):
        with mock.patch.object(lanetest, "_ps", side_effect=ps or self.fake_ps), \
                mock.patch.object(focus, "responsible_pid", create=True,
                                  side_effect=self.read_responsible):
            return attempt(lambda: lanes.main(["helper-list", self.job]))

    def assertRefused(self, got):
        self.assertIsInstance(got.error, lanes.LaneError, got.text)
        self.assertEqual(self.forbidden, [], "a signal was sent")

    def test_lists_only_the_helpers_tied_to_the_jobs_app(self):
        """Catches: a match by name alone, which would aim a stop at stable's GPU helper."""
        got = self.run_verb()
        self.assertEqual(exit_code(got), 0, got.text)
        for pid in (GPU, NETWORK):
            self.assertTrue(number_in(got.text, pid), f"{pid} not listed: {got.text}")
        self.assertIn("gpu", got.text)
        self.assertIn("network", got.text)
        self.assertFalse(number_in(got.text, STABLE_GPU), f"stable's helper named: {got.text}")

    def test_a_process_whose_name_only_contains_a_helper_name_is_not_one(self):
        """Catches: a substring match in place of the program's own name."""
        self.listing.append((NAMESAKE, f"/x/not{GPU_PATH.rsplit('/', 1)[1]}.y"))
        self.responsible[NAMESAKE] = APP
        got = self.run_verb()
        self.assertEqual(exit_code(got), 0, got.text)
        self.assertFalse(number_in(got.text, NAMESAKE), got.text)
        self.assertNotIn(NAMESAKE, self.reads, got.text)

    def test_a_job_with_no_recorded_app_is_refused_with_nothing_read(self):
        """Catches: a list with no app to tie it to, read as nothing to worry about."""
        with open(os.path.join(lanetest.testdir(self.job, self.root), lanetest.PIDS), "w") as fh:
            fh.write("[]")
        got = self.run_verb()
        self.assertRefused(got)
        self.assertEqual(self.reads, [], got.text)

    def test_a_recorded_app_that_is_now_another_process_is_refused(self):
        """Catches: a reused pid, whose helpers are a stranger's."""
        self.identities[APP] = ("Sat Oct 31 23:00:00 2026", "/x/stranger")
        got = self.run_verb()
        self.assertRefused(got)
        self.assertEqual(self.reads, [], got.text)

    def test_a_tie_it_cannot_read_is_said_and_the_helper_left_out(self):
        """Catches: an unread tie guessed in, which is the one thing that could name stable."""
        self.responsible[GPU] = OSError("no answer")
        got = self.run_verb()
        self.assertEqual(exit_code(got), 0, got.text)
        self.assertTrue(number_in(got.text, NETWORK), got.text)
        self.assertIn("no answer", got.text)
        self.assertNotRegex(got.text, rf"gpu\D+{GPU}\b")

    def test_a_listing_that_fails_is_refused(self):
        """Catches: a failed `ps` read as no helpers."""
        def failed(*args):
            return subprocess.CompletedProcess(args, 1, "", "ps broke")
        self.assertRefused(self.run_verb(ps=failed))

    def test_a_listing_that_times_out_is_refused(self):
        """Catches: a slow machine read as no helpers, when this is most likely to run."""
        def hung(*_args):
            raise lanetest.PsTimeout("ps never answers")
        self.assertRefused(self.run_verb(ps=hung))

    def test_a_live_app_with_no_helper_found_exits_one_and_says_so(self):
        """An empty list is not success: the probe would stop nothing and read as usable."""
        self.responsible[GPU] = STABLE_APP
        self.responsible[NETWORK] = STABLE_APP
        got = self.run_verb()
        self.assertEqual(exit_code(got), 1, got.text)
        self.assertRegex(got.text.lower(), "no webkit helper")

    def test_it_sends_no_signal(self):
        """The listing is the step before any stop, and must be safe to run on its own."""
        got = self.run_verb()
        self.assertEqual(exit_code(got), 0, got.text)
        self.assertEqual(self.forbidden, [])


class HelperStop(HelperList):
    """`lanes.py helper-stop <job> gpu|network --for S`: SIGSTOP one tied helper, wait, SIGCONT it.
    One foreground command, so nothing outlives it that a record would have to find."""

    def setUp(self):
        super().setUp()
        self.signals = []
        self.waits = []
        self.during_wait = None
        self.enterContext(mock.patch.object(
            os, "kill", side_effect=lambda pid, sig: self.signals.append((pid, sig))))

    def wait(self, seconds):
        self.waits.append((seconds, list(self.signals)))
        if self.during_wait is not None:
            self.during_wait()

    def stop(self, *argv, reader=None):
        with mock.patch.object(lanetest, "_ps", side_effect=self.fake_ps), \
                mock.patch.object(focus, "responsible_pid", create=True,
                                  side_effect=reader or self.read_responsible), \
                mock.patch.object(time, "sleep", side_effect=self.wait):
            return attempt(lambda: lanes.main(
                ["helper-stop", self.job, *(argv or ("gpu", "--for", "5"))]))

    def test_stops_that_helper_waits_then_resumes_it(self):
        """Catches: a stop never undone; a resume before the wait; another helper signalled."""
        got = self.stop()
        self.assertEqual(exit_code(got), 0, got.text)
        self.assertEqual(self.signals, [(GPU, signal.SIGSTOP), (GPU, signal.SIGCONT)], got.text)
        self.assertEqual(self.waits, [(5.0, [(GPU, signal.SIGSTOP)])], got.text)

    def test_network_is_its_own_helper(self):
        """Catches: the kind ignored."""
        got = self.stop("network", "--for", "5")
        self.assertEqual(self.signals, [(NETWORK, signal.SIGSTOP), (NETWORK, signal.SIGCONT)],
                         got.text)

    def test_a_helper_of_another_app_is_refused_with_no_signal(self):
        """The one thing this must never do. Catches: a match by name reaching stable's helper."""
        self.responsible[GPU] = STABLE_APP
        got = self.stop()
        self.assertIsInstance(got.error, lanes.LaneError, got.text)
        self.assertEqual(self.signals, [], got.text)

    def test_a_tie_gone_by_the_time_of_the_signal_sends_none(self):
        """Catches: the signal aimed by the listing alone, with no fresh look."""
        reads = []

        def reader(pid):
            reads.append(pid)
            return APP if pid != GPU or reads.count(GPU) == 1 else STABLE_APP
        got = self.stop(reader=reader)
        self.assertIsInstance(got.error, lanes.LaneError, got.text)
        self.assertEqual(self.signals, [], got.text)

    def test_a_pid_reused_by_the_time_of_the_signal_gets_none(self):
        """Catches: a tie checked with no start identity."""
        looks = []
        real = self.identities.get

        def identity(pid):
            looks.append(pid)
            if pid == GPU and looks.count(GPU) > 1:
                return ("Sat Oct 31 23:00:00 2026", "/x/stranger")
            return real(pid)
        with mock.patch.object(lanetest, "identity", side_effect=identity):
            got = self.stop()
        self.assertIsInstance(got.error, lanes.LaneError, got.text)
        self.assertEqual(self.signals, [], got.text)

    def test_two_helpers_of_that_kind_are_refused(self):
        """Catches: the first of several taken, so the probe says less than it seems to."""
        self.listing.append((NAMESAKE, GPU_PATH))
        self.responsible[NAMESAKE] = APP
        self.identities[NAMESAKE] = ("Sat Oct 31 09:00:03 2026", GPU_PATH)
        got = self.stop()
        self.assertIsInstance(got.error, lanes.LaneError, got.text)
        self.assertEqual(self.signals, [], got.text)

    def test_an_interrupt_during_the_wait_still_resumes(self):
        """A person who ends it wants the app back. Catches: a resume only at the normal end."""
        def interrupted():
            raise KeyboardInterrupt
        self.during_wait = interrupted
        got = self.stop()
        self.assertEqual(self.signals, [(GPU, signal.SIGSTOP), (GPU, signal.SIGCONT)], got.text)

    def test_a_pid_reused_during_the_wait_is_not_resumed(self):
        """A CONT to a stranger is still a signal to a stranger. Catches: a resume with no look."""
        def replaced():
            self.identities[GPU] = ("Sat Oct 31 23:00:00 2026", "/x/stranger")
        self.during_wait = replaced
        got = self.stop()
        self.assertEqual(self.signals, [(GPU, signal.SIGSTOP)], got.text)
        self.assertRegex(got.text.lower(), "not resumed", got.text)

    def test_a_kind_or_time_out_of_bounds_is_refused_with_no_signal(self):
        """Every stop has an end. Catches: no bound, a zero bound and content, of which an app can
        have many."""
        for argv in (("gpu",), ("gpu", "--for", "0"), ("gpu", "--for", "-1"), ("gpu", "--for", "x"),
                     ("content", "--for", "5"), ("other", "--for", "5")):
            with self.subTest(argv=argv):
                got = self.stop(*argv)
                self.assertNotEqual(exit_code(got), 0, got.text)
                self.assertEqual(self.signals, [], got.text)


class RealHelperStop(Confined):
    """Real signals on a real process carrying a helper's name, the real `ps` and real identities.
    Only the tie is stood in for: no WebKit app runs here."""

    def test_the_process_is_stopped_for_the_wait_then_runs_on(self):
        """Catches: a route that passes only on stand-ins."""
        job = "realhelper"
        lanetest.ensure(job, self.root)
        named = os.path.join(self.box, "com.apple.WebKit.GPU")
        # Compiled, not a copy of a system program: macOS may kill a copied platform binary at once.
        subprocess.run(["cc", "-x", "c", "-", "-o", named], check=True, capture_output=True,
                       text=True, input="#include <unistd.h>\nint main(void){sleep(60);return 0;}\n")
        helper = subprocess.Popen([named])
        self.addCleanup(helper.wait)
        self.addCleanup(helper.kill)
        app = subprocess.Popen(["/bin/sleep", "60"])
        self.addCleanup(app.wait)
        self.addCleanup(app.kill)
        for _ in range(100):
            if lanetest.identity(helper.pid) and lanetest.identity(app.pid):
                break
            time.sleep(0.02)
        lanetest.record(job, app.pid, "app", self.root)

        def state():
            return subprocess.run(["/bin/ps", "-o", "stat=", "-p", str(helper.pid)],
                                  capture_output=True, text=True, check=True).stdout.strip()
        during = []
        with mock.patch.object(focus, "responsible_pid", create=True,
                               side_effect=lambda pid: app.pid if pid == helper.pid else 1), \
                mock.patch.object(time, "sleep", side_effect=lambda _s: during.append(state())):
            got = attempt(lambda: lanes.main(["helper-stop", job, "gpu", "--for", "1"]))
        self.assertEqual(exit_code(got), 0, got.text)
        self.assertTrue(during and during[0].startswith("T"), f"{during}: {got.text}")
        self.assertFalse(state().startswith("T"), got.text)
        self.assertIsNone(helper.poll(), got.text)


class RealResponsibilityRead(unittest.TestCase):
    def test_it_answers_for_a_live_process_and_raises_for_no_process(self):
        """The call is private API: a release that drops it must fail here. Reads this process."""
        self.assertGreater(focus.responsible_pid(os.getpid()), 1)
        with self.assertRaises(OSError):
            focus.responsible_pid(2 ** 31 - 2)


if __name__ == "__main__":
    unittest.main(verbosity=2)
