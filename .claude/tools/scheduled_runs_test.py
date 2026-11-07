"""Local recovery checks use fake launchctl at the external process boundary.

No real scheduler, process inventory, user cache or log is read. The launchctl fixture
contract is PID / signed last exit status / label, as documented by launchctl(1).
"""

import contextlib
import datetime
import io
import json
import os
import plistlib
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import scheduled_runs as sr  # noqa: E402
import reap  # noqa: E402

NOW = datetime.datetime(2026, 11, 7, tzinfo=datetime.timezone.utc)
LABEL = "io.hylla.reap-sweep"


def summary(failed=0, leftover=0):
    output = io.StringIO()
    with contextlib.redirect_stdout(output):
        reap._print_sweep({"dry_run": False, "notes": [], "deleted": [], "kept": [],
                           "failed": [("fixture", "fixture error")] * failed,
                           "leftover_failed": [("fixture", "fixture error")] * leftover})
    return output.getvalue()


def framed(text, ident="fixture-run", code=0):
    return f"HYLLA_SWEEP_START {ident}\n{text}HYLLA_SWEEP_END {ident} {code}\n"


class LocalChecks(unittest.TestCase):
    def setUp(self):
        self.box = tempfile.TemporaryDirectory(prefix="scheduled-runs-test-")
        self.addCleanup(self.box.cleanup)
        self.home = self.box.name
        self.agents = os.path.join(self.home, "Library", "LaunchAgents")
        self.bin = os.path.join(self.home, "bin")
        os.makedirs(self.agents)
        os.makedirs(self.bin)
        self.state = os.path.join(self.home, "state", "checked.json")
        self.calls = os.path.join(self.home, "calls.jsonl")
        self.log = os.path.join(self.home, "sweep.log")
        self.write(self.log, summary())
        self.plist(LABEL)
        self.launchctl()
        self.command("gh", stdout="[]\n")

    def write(self, path, text):
        with open(path, "w", encoding="utf-8") as fh:
            fh.write(text)

    def read(self, path):
        with open(path, encoding="utf-8") as fh:
            return fh.read()

    def command(self, name, stdout="", stderr="", code=0, delay=0):
        path = os.path.join(self.bin, name)
        self.write(path, f"#!{sys.executable}\nimport json, sys, time\n"
                   f"with open({self.calls!r}, 'a', encoding='utf-8') as log:\n"
                   "    log.write(json.dumps(sys.argv) + '\\n')\n"
                   f"time.sleep({delay!r})\nsys.stdout.write({stdout!r})\n"
                   f"sys.stderr.write({stderr!r})\nsys.exit({code!r})\n")
        os.chmod(path, 0o755)
        return path

    def launchctl(self, rows=None, **kwargs):
        rows = rows if rows is not None else f"-\t0\t{LABEL}\n"
        return self.command("launchctl", stdout="PID\tStatus\tLabel\n" + rows, **kwargs)

    def plist(self, label, **changes):
        import_env = {reap.SCRATCH_VAR: self.home, reap.IDLE_VAR: "24"}
        data = reap.schedule_plist(import_env)
        data.update(Label=label, StandardOutPath=self.log, StandardErrorPath=self.log)
        data.update(changes)
        path = os.path.join(self.agents, label + ".plist")
        with open(path, "wb") as fh:
            plistlib.dump(data, fh)
        return path

    def env(self):
        return dict(os.environ, HOME=self.home, HYLLA_SCHEDULED_RUNS_STATE=self.state,
                    PATH=self.bin + os.pathsep + os.environ.get("PATH", ""))

    def cli(self, record=True):
        argv = [sys.executable, "-B", os.path.join(HERE, "scheduled_runs.py")]
        if not record:
            argv.append("--no-record")
        p = subprocess.run(argv, env=self.env(), capture_output=True, text=True, timeout=15)
        self.assertNotIn("Traceback", p.stderr)
        return p.returncode, p.stdout

    def report(self, **kwargs):
        lines = []
        code = sr.report(launchctl=os.path.join(self.bin, "launchctl"), state=self.state,
                         agents_dir=self.agents, now=NOW, out=lines.append, **kwargs)
        return code, "\n".join(lines)

    def assert_not_read(self):
        before = self.read(self.state) if os.path.exists(self.state) else None
        code, text = self.cli()
        self.assertEqual(code, 2, text)
        self.assertIn("NOT READ", text)
        if before is None:
            self.assertFalse(os.path.exists(self.state))
        else:
            self.assertEqual(self.read(self.state), before)

    def test_plist_declared_log_is_used_not_scratch_environment(self):
        declared = os.path.join(self.home, "declared.log")
        self.write(declared, summary(leftover=1))
        self.plist(LABEL, StandardOutPath=declared, StandardErrorPath=declared)
        code, text = self.cli(record=False)
        self.assertEqual(code, 1, text)
        self.assertIn(declared, text)

    def test_two_failed_jobs_do_not_share_report_identity(self):
        self.launchctl(f"-\t1\tio.hylla.alpha\n-\t1\t{LABEL}\n-\t1\tio.hylla.beta\n")
        code, text = self.cli()
        self.assertEqual(code, 1, text)
        self.assertEqual(text.count("FAILED"), 3)
        self.assertEqual(self.cli()[0], 0)
        self.launchctl(f"-\t1\tio.hylla.alpha\n-\t0\t{LABEL}\n-\t2\tio.hylla.beta\n")
        code, text = self.cli()
        self.assertEqual(code, 1, text)
        self.assertEqual(text.count("FAILED"), 1)
        self.assertIn("io.hylla.beta", text)

    def test_local_launchctl_job_failure(self):
        self.launchctl(f"-\t1\t{LABEL}\n")
        code, text = self.cli(record=False)
        print(f"local failed job check: exit {code}\n{text}", flush=True)
        self.assertEqual(code, 1,
                         f"launchctl last exit 1 must return named FAILED/exit 1; got exit {code}")
        self.assertIn("FAILED", text)
        self.assertIn(LABEL, text)

    def test_local_launchctl_read_failure(self):
        self.command("launchctl", code=1, stderr="fixture: launchd status unavailable\n")
        self.assert_not_read()
        calls = [json.loads(row) for row in self.read(self.calls).splitlines()]
        self.assertEqual([os.path.basename(row[0]) for row in calls], ["launchctl"])

    def test_healthy_control_and_only_local_source(self):
        code, text = self.cli()
        self.assertEqual(code, 0, text)
        self.assertNotIn("FAILED", text)
        self.assertIn("1 read", text)
        calls = [json.loads(row) for row in self.read(self.calls).splitlines()]
        self.assertEqual([row[1:] for row in calls], [["list"]])
        self.assertEqual(json.loads(self.read(self.state))["reported"], [])

    def test_report_once_no_record_and_recovered_episode(self):
        self.launchctl(f"-\t-15\t{LABEL}\n")
        self.assertEqual(self.cli(record=False)[0], 1)
        self.assertFalse(os.path.exists(self.state))
        self.assertEqual(self.cli()[0], 1)
        before = self.read(self.state)
        self.assertEqual(self.cli(record=False)[0], 0)
        self.assertEqual(self.read(self.state), before)
        self.assertEqual(self.cli()[0], 0)
        self.launchctl()
        self.assertEqual(self.cli()[0], 0)
        self.launchctl(f"-\t-15\t{LABEL}\n")
        self.assertEqual(self.cli()[0], 1)

    def test_status_failure_does_not_advance_existing_record(self):
        self.assertEqual(self.cli()[0], 0)
        self.command("launchctl", code=9, stderr="fixture refusal")
        self.assert_not_read()

    def test_empty_malformed_duplicate_and_running_listing(self):
        for rows in ("", "-\t0\tother.job\n", f"-\tbad\t{LABEL}\n",
                     f"?\t0\t{LABEL}\n", f"-\t0\t{LABEL}\textra\n",
                     f"-\t0\t{LABEL}\n-\t0\t{LABEL}\n", f"123\t0\t{LABEL}\n",
                     f"-\t0\t{LABEL}\nmalformed\n", "-\t0\tio.hylla.other\n",
                     f"-\t0\t{LABEL}"):
            with self.subTest(rows=rows):
                self.launchctl(rows)
                self.assert_not_read()
        self.command("launchctl", stdout=f"{LABEL}\n")
        self.assert_not_read()

    def test_timeout_and_missing_command(self):
        self.command("launchctl", delay=1)
        code, text = self.report(timeout=0.01)
        self.assertEqual(code, 2, text)
        self.assertFalse(os.path.exists(self.state))
        lines = []
        code = sr.report(launchctl=os.path.join(self.bin, "missing"), state=self.state,
                         agents_dir=self.agents, out=lines.append)
        self.assertEqual(code, 2, lines)

    def test_corrupt_record_is_not_overwritten(self):
        os.makedirs(os.path.dirname(self.state))
        cases = ("{", "[]", '{"reported": []}',
                 '{"checked_at": "yesterday", "reported": []}',
                 '{"checked_at": "2026-11-07T00:00:00", "reported": []}',
                 '{"checked_at": "2026-11-07T00:00:00+00:00", "reported": 5}',
                 '{"checked_at": "2026-11-07T00:00:00+00:00", "reported": [1]}')
        for text in cases:
            with self.subTest(text=text):
                self.write(self.state, text)
                self.assert_not_read()
        self.assertFalse(os.path.exists(self.calls))

    def test_dangling_record_is_not_absent(self):
        os.makedirs(os.path.dirname(self.state))
        os.symlink(os.path.join(self.home, "missing-record"), self.state)
        code, text = self.cli()
        self.assertEqual(code, 2, text)
        self.assertIn("NOT READ", text)
        self.assertTrue(os.path.islink(self.state))
        self.assertFalse(os.path.exists(self.calls))

    def test_invalid_scheduler_encoding_is_not_read(self):
        self.command("launchctl", stdout="")
        path = os.path.join(self.bin, "launchctl")
        self.write(path, f"#!{sys.executable}\nimport sys\nsys.stdout.buffer.write(b'\\xff')\n")
        self.assert_not_read()

    def test_save_failure_is_not_read(self):
        os.makedirs(os.path.dirname(self.state))
        os.mkdir(self.state + ".tmp")
        code, text = self.cli()
        self.assertEqual(code, 2, text)
        self.assertIn("NOT READ", text)
        self.assertFalse(os.path.exists(self.state))
        self.write(self.state, json.dumps({"checked_at": NOW.isoformat(), "reported": []}))
        self.assert_not_read()

    def test_record_directory_or_invalid_encoding_is_not_read(self):
        os.makedirs(self.state)
        code, text = self.cli()
        self.assertEqual(code, 2, text)
        self.assertIn("NOT READ", text)
        self.assertFalse(os.path.exists(self.calls))
        path = os.path.join(self.home, "invalid-record.json")
        with open(path, "wb") as fh:
            fh.write(b"\xff")
        lines = []
        code = sr.report(state=path, out=lines.append)
        self.assertEqual(code, 2, lines)
        self.assertFalse(os.path.exists(self.calls))

    def test_unreadable_or_malformed_plist_and_log(self):
        path = os.path.join(self.agents, LABEL + ".plist")
        for body in ("junk", "<plist><dict>"):
            self.write(path, body)
            self.assert_not_read()
        for changes in ({"Label": "wrong"}, {"StandardOutPath": "relative"},
                        {"StandardOutPath": os.path.join(self.home, "missing")},
                        {"StandardOutPath": self.home}):
            with self.subTest(changes=changes):
                self.plist(LABEL, **changes)
                self.assert_not_read()
        self.plist(LABEL)
        with open(self.log, "wb") as fh:
            fh.write(b"\xff")
        self.assert_not_read()

    def test_latest_legacy_summary_not_old_verdict(self):
        self.write(self.log, summary() + summary(failed=2))
        code, text = self.cli(record=False)
        self.assertEqual(code, 1, text)
        self.assertIn(LABEL, text)
        self.write(self.log, summary(failed=2) + summary())
        self.assertEqual(self.cli(record=False)[0], 0)
        self.write(self.log, summary(leftover=1))
        self.assertEqual(self.cli(record=False)[0], 1)

    def test_incomplete_latest_log_refuses_instead_of_using_old_summary(self):
        for text in ("", "junk\n", summary() + "NOTE latest run started\n",
                     summary() + "deleted 0 paths,", summary().rstrip("\n"),
                     framed(summary()) + "HYLLA_SWEEP_START next\nNOTE pending\n",
                     framed(summary()).replace("END fixture-run", "END wrong")):
            with self.subTest(text=text):
                self.write(self.log, text)
                self.assert_not_read()

    def test_stdout_stderr_declaration_and_malformed_frame(self):
        for changes in ({"StandardOutPath": 1}, {"StandardErrorPath": "relative"}):
            self.plist(LABEL, **changes)
            self.assert_not_read()
        self.plist(LABEL)
        for text in (framed("no summary\n"), framed(summary() + summary()),
                     framed(summary()).replace("END fixture-run 0", "END fixture-run bad"),
                     framed(summary()) + "garbage\n",
                     "HYLLA_SWEEP_START\n" + summary()):
            with self.subTest(text=text):
                self.write(self.log, text)
                self.assert_not_read()

    def test_producer_completion_frames_the_real_summary(self):
        from unittest.mock import patch
        report = {"dry_run": False, "notes": [], "deleted": [], "kept": [], "failed": []}
        arms = ("print_git_trash", "print_library_orphans", "sweep_devices",
                "print_derived_data", "print_fseventsd")
        output = io.StringIO()
        with contextlib.ExitStack() as stack:
            stack.enter_context(patch.object(reap, "sweep", return_value=report))
            for arm in arms:
                stack.enter_context(patch.object(reap, arm, return_value=0))
            stack.enter_context(contextlib.redirect_stdout(output))
            self.assertEqual(reap.main(["sweep"]), 0)
        self.write(self.log, output.getvalue())
        self.assertEqual(self.cli(record=False)[0], 0)
        self.assertTrue(output.getvalue().startswith("HYLLA_SWEEP_START "))
        self.assertIn("HYLLA_SWEEP_END ", output.getvalue())

    def test_framed_latest_result_and_new_run_identity(self):
        self.write(self.log, framed(summary(), "old") + framed(summary(failed=1), "new", 1))
        self.assertEqual(self.cli()[0], 1)
        self.assertEqual(self.cli()[0], 0)
        self.write(self.log, self.read(self.log) + framed(summary(failed=1), "newer", 1))
        self.assertEqual(self.cli()[0], 1)
        self.write(self.log, self.read(self.log) + framed(summary(), "healthy"))
        self.assertEqual(self.cli()[0], 0)

    def test_framed_tail_failures_cannot_hide_behind_core_summary(self):
        for tail in ("FAILED [sim] fixture\n", "WARN fixture read failed\n"):
            self.write(self.log, framed(summary() + tail, code=1))
            code, text = self.cli(record=False)
            self.assertEqual(code, 1, text)
        self.write(self.log, framed(summary(failed=1), code=0))
        self.assertEqual(self.cli(record=False)[0], 1)

    def test_multiple_jobs_all_read_before_record_and_no_silent_cap(self):
        rows = f"-\t0\t{LABEL}\n" + "".join(f"-\t1\tio.hylla.job-{i}\n" for i in range(205))
        self.launchctl(rows)
        code, text = self.cli()
        self.assertEqual(code, 1, text)
        self.assertEqual(text.count("FAILED"), 205)
        self.assertIn("io.hylla.job-204", text)
        self.assertEqual(self.cli()[0], 0)
        self.write(self.log, "incomplete")
        self.assert_not_read()


if __name__ == "__main__":
    if sys.argv[1:] == ["--local-job-regression"]:
        unittest.main(argv=[sys.argv[0], "LocalChecks.test_local_launchctl_job_failure"])
    elif sys.argv[1:] == ["--local-read-regression"]:
        unittest.main(argv=[sys.argv[0], "LocalChecks.test_local_launchctl_read_failure"])
    else:
        unittest.main()
