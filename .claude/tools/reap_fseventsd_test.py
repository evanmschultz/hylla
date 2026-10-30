"""fseventsd's memory, read without privilege: over the limit, the hourly sweep's log and the status
line say so and name the fix, which is his to run; nothing here ever runs it. Measured: 15-26 GB
after 16 days of uptime, 13.6 MB 40 minutes after a restart."""
import contextlib
import io
import os
import subprocess
import sys
import unittest

sys.path.insert(0, os.path.dirname(__file__))
import lanetest  # noqa: E402
import reap  # noqa: E402


def runner(pids, rss_kb, ps_code=0):
    """A stand-in for `pgrep -x fseventsd` then `ps -o rss= -p <pid>`; records every argv."""
    calls = []

    def run(argv, **_):
        calls.append(argv)
        if argv[0] == "pgrep":
            return subprocess.CompletedProcess(argv, 0 if pids else 1, pids, "")
        return subprocess.CompletedProcess(argv, ps_code, rss_kb, "ps: no such process")
    return run, calls


class Fseventsd(unittest.TestCase):
    def test_its_rss_is_read_by_pid_in_bytes(self):
        run, calls = runner("557\n", "  15728640\n")
        self.assertEqual(reap.fseventsd_rss_bytes(run), 15728640 * 1024)
        self.assertEqual(calls, [["pgrep", "-x", "fseventsd"],
                                 [lanetest.PS, "-o", "rss=", "-p", "557"]])

    def test_not_running_is_none_and_an_unreadable_ps_is_loud(self):
        self.assertIsNone(reap.fseventsd_rss_bytes(runner("", "")[0]))
        with self.assertRaises(reap.ReapError):
            reap.fseventsd_rss_bytes(runner("557\n", "", ps_code=1)[0])
        with self.assertRaises(reap.ReapError):
            reap.fseventsd_rss_bytes(runner("557\n", "lots\n")[0])

    def test_over_two_gib_warns_and_names_his_fix_under_it_is_quiet(self):
        self.assertIsNone(reap.fseventsd_warning(2 * 2**30))
        self.assertIsNone(reap.fseventsd_warning(None))
        text = reap.fseventsd_warning(15 * 2**30)
        for want in ("fseventsd", "15.0 GiB", "sudo killall fseventsd", "his call"):
            self.assertIn(want, text)

    def test_the_sweep_prints_the_warning_on_its_own_line_and_only_reads(self):
        run, calls = runner("557\n", f"{3 * 2**20}\n")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            reap.print_fseventsd(run)
        self.assertTrue(out.getvalue().startswith("WARN fseventsd uses 3.0 GiB"), out.getvalue())
        self.assertEqual([c[0] for c in calls], ["pgrep", lanetest.PS])
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            reap.print_fseventsd(runner("557\n", "13600\n")[0])
        self.assertEqual(out.getvalue(), "")


class SweepCli(unittest.TestCase):
    def sweep(self, fseventsd):
        """`reap.py sweep` with every arm stood in but the fseventsd one; returns (rc, stdout)."""
        from unittest.mock import patch
        out = io.StringIO()
        with patch.object(reap, "sweep", return_value={}), \
                patch.object(reap, "_print_sweep", return_value=0), \
                patch.object(reap, "print_git_trash", return_value=0), \
                patch.object(reap, "print_library_orphans", return_value=0), \
                patch.object(reap, "sweep_devices", return_value=0), \
                patch.object(reap, "print_derived_data", return_value=0), \
                patch.object(reap, "print_fseventsd", side_effect=fseventsd), \
                contextlib.redirect_stdout(out):
            code = reap.main(["sweep", "--trim-standing"])
        return code, out.getvalue()

    def test_the_sweep_reads_fseventsd(self):
        seen = []
        self.assertEqual(self.sweep(lambda: seen.append(True))[0], 0)
        self.assertEqual(seen, [True])

    def test_an_unreadable_fseventsd_fails_the_sweep_loud(self):
        def unreadable():
            raise reap.ReapError("fseventsd memory unreadable: ps exited 1")
        code, out = self.sweep(unreadable)
        self.assertEqual(code, 1)
        self.assertIn("WARN fseventsd memory unreadable", out)


if __name__ == "__main__":
    unittest.main()
