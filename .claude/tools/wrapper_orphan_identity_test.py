"""Keep ambiguous hard-link names safe and explain them through the real release path.

The process-listing boundary supplies both names deterministically. The real-process
survival tier lives in lanetest_test.own_wrapper_orphan_is_reported_not_ended.
"""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest import mock

import focus
import lanetest
import reap


class WrapperOrphanIdentityTest(unittest.TestCase):
    def setUp(self):
        box = tempfile.TemporaryDirectory(dir="/private/tmp", prefix="wrapper-orphan-identity-")
        self.addCleanup(box.cleanup)
        self.box = Path(box.name).resolve()
        self.root = self.box / "root"
        self.root.mkdir()
        env = {**os.environ, reap.CONFINE_VAR: str(self.box),
               reap.SCRATCH_VAR: str(self.root), "HOME": str(self.box / "home")}
        for name in (reap.REQUIRE_MOUNT_VAR, reap.SESSION_ROOT_VAR):
            env.pop(name, None)
        Path(env["HOME"]).mkdir()
        self.enterContext(mock.patch.dict(os.environ, env, clear=True))
        self.enterContext(mock.patch.object(lanetest, "LIBRARY", str(self.box / "Library")))
        reap.init_root(str(self.root), repo=str(self.box / "no-repo"))
        self.job = "wrapper-identity"
        self.bare = self.root / (reap.LANE_PREFIX + self.job) / "debug" / "hylla-app"
        self.bare.parent.mkdir(parents=True)
        # No executable is launched: only the real wrapper's filesystem contract is needed.
        self.bare.write_bytes(b"fixture program text\n")
        self.bare.chmod(0o700)
        bundle = focus.wrap_binary(str(self.bare), "app.hylla.test.slot92")
        self.wrapper = Path(bundle) / "Contents" / "MacOS" / self.bare.name
        self.assertTrue(os.path.samefile(self.bare, self.wrapper))
        self.pid = 2147483000
        self.assertNotEqual(self.pid, os.getpid())

    def release_observing(self, observed):
        calls = []

        def process_listing(argv, **kwargs):
            calls.append(list(argv))
            if argv == [lanetest.PS, "-axo", "pid=,ppid=,comm="]:
                text = f"{self.pid} 1 {self.wrapper}\n"
            elif argv == [lanetest.PS, "-o", "lstart=", "-p", str(self.pid)]:
                text = "Thu Jan  1 00:00:00 1970\n"
            elif argv == [lanetest.PS, "-o", "comm=", "-p", str(self.pid)]:
                # argv[0] must not turn a bare lsof observation into a wrapper claim.
                text = f"{self.wrapper}\n"
            elif argv == [lanetest.PS, "-o", "stat=", "-p", str(self.pid)]:
                text = "S\n"
            elif argv == [lanetest.LSOF, "-a", "-p", str(self.pid), "-d", "txt", "-Ffn"]:
                text = f"p{self.pid}\nftxt\nn{observed}\n"
            elif argv == [lanetest.LSOF, "-a", "-p", str(self.pid), "-Ffn"]:
                text = f"p{self.pid}\nftxt\nn{observed}\n"
            else:
                raise AssertionError(f"unexpected external process query: {argv!r}")
            if not kwargs.get("text"):
                return subprocess.CompletedProcess(argv, 0, text.encode("utf-8"), b"")
            return subprocess.CompletedProcess(argv, 0, text, "")

        # Even a broken ownership guard cannot signal a host process in this fixture.
        with mock.patch.object(subprocess, "run", side_effect=process_listing), \
                mock.patch.object(os, "kill") as signal:
            report = lanetest.release(self.job, str(self.root), sims=False, leftovers=True)
        signal.assert_not_called()
        self.assertEqual(report["failed"], [], report)
        self.assertEqual(report["leftovers"]["failed"], [], report)
        self.assertEqual(report["leftovers"]["killed"], [], report)
        self.assertIn([lanetest.LSOF, "-a", "-p", str(self.pid), "-d", "txt", "-Ffn"], calls)
        kept = [(label, why) for label, why in report["leftovers"]["kept"]
                if label.startswith(f"pid {self.pid} ")]
        self.assertEqual(len(kept), 1, report)
        label, why = kept[0]
        line = f"left over: kept {label}: {why}"
        self.assertIn(line, lanetest.format_release(report).splitlines())
        return why

    def test_wrapper_name_keeps_and_reports_observed_wrapper(self):
        why = self.release_observing(self.wrapper)
        self.assertIn("not ended", why)
        self.assertIn("cannot be proven", why)
        self.assertIn("a `focus.py open-binary` wrapper", why)

    def test_bare_name_keeps_and_reports_unproven_ownership(self):
        why = self.release_observing(self.bare)
        self.assertNotIn("a `focus.py open-binary` wrapper", why,
                         "a bare lsof name does not prove a wrapper was observed")
        self.assertIn("not ended", why)
        self.assertIn("cannot be proven", why)


if __name__ == "__main__":
    unittest.main()
