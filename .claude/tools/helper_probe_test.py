"""`lanes.py helper-list`: which WebKit helpers belong to a job's test app. It sends no signal.

A helper's name matches stable Hylla's helpers too, and launchd is its parent, so the only tie to one
app is who macOS holds responsible for it. A wrong tie here would aim a later stop at stable.

Runs on a confined real root and real job records. Replaced at the true boundary: `ps`, the process
identities of pids that do not exist, and the responsibility read, whose real form has its own test.
"""

import os
import subprocess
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


class RealResponsibilityRead(unittest.TestCase):
    def test_it_answers_for_a_live_process_and_raises_for_no_process(self):
        """The call is private API: a release that drops it must fail here. Reads this process."""
        self.assertGreater(focus.responsible_pid(os.getpid()), 1)
        with self.assertRaises(OSError):
            focus.responsible_pid(2 ** 31 - 2)


if __name__ == "__main__":
    unittest.main(verbosity=2)
