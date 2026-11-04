"""Release progress must reach its caller before an external boundary can block."""

import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

TOOLS = Path(__file__).resolve().parent
sys.path.insert(0, str(TOOLS))
import lanetest  # noqa: E402
import reap  # noqa: E402

# Only OS calls are substituted. Release, queue ownership, listing validation and
# deletion remain production code, including the CLI's normal output buffering.
BOOTSTRAP = r'''
import fcntl
import os
from pathlib import Path
import runpy
import subprocess
import sys
import time

box, boundary, outcome, target, job = sys.argv[1:]
box = Path(box)
real_flock = fcntl.flock
blocked = False


def barrier(name):
    global blocked
    if name != boundary or blocked:
        return
    blocked = True
    (box / "entered").write_text(name, encoding="utf-8")
    deadline = time.monotonic() + 5
    while not (box / "continue").exists():
        if time.monotonic() >= deadline:
            raise RuntimeError("fixture boundary was not unblocked")
        time.sleep(0.01)


def flock(file, mode):
    if (Path(file.name).name == ".hylla-run-queue.lock"
            and mode & fcntl.LOCK_EX):
        barrier("queue")
    return real_flock(file, mode)


def run(argv, *args, **kwargs):
    if argv == ["xcrun", "simctl", "list", "devices", "--json"]:
        barrier("simulators")
        code, out, err = ((1, "", "fixture simulator listing unavailable")
                          if outcome == "unavailable" and boundary == "simulators"
                          else (0, '{"devices": {}}', ""))
    elif argv == ["/bin/ps", "-axo", "pid=,ppid=,comm="]:
        code, out, err = 0, f"{os.getpid()} {os.getppid()} {sys.executable}\n", ""
    elif Path(argv[0]).name == "lsof" and argv[1:] == ["-n", "-P", "-w", "-Ffn"]:
        barrier("lsof")
        code, out, err = ((1, "", "fixture lsof listing unavailable")
                          if outcome == "unavailable" and boundary == "lsof"
                          else (0, f"p{os.getpid()}\nf1\nn{box / 'output'}\n", ""))
    else:
        raise AssertionError("unexpected external command in release fixture")
    if not kwargs.get("text"):
        out, err = out.encode("utf-8"), err.encode("utf-8")
    return subprocess.CompletedProcess(argv, code, out, err)


fcntl.flock = flock
subprocess.run = run
sys.path[0] = str(Path(target).parent)
sys.argv = [target, "release", job]
runpy.run_path(target, run_name="__main__")
'''


class ReleaseProgressTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir="/private/tmp", prefix="release-progress-")
        self.addCleanup(self.temp.cleanup)
        self.box = Path(self.temp.name).resolve()
        self.root = self.box / "root"
        self.root.mkdir()
        self.env = {**os.environ, reap.CONFINE_VAR: str(self.box),
                    reap.SCRATCH_VAR: str(self.root), "HOME": str(self.box / "home")}
        for name in (reap.REQUIRE_MOUNT_VAR, reap.SESSION_ROOT_VAR, "PYTHONUNBUFFERED"):
            self.env.pop(name, None)
        self.env["HOME"] = str(self.box / "home")
        Path(self.env["HOME"]).mkdir()
        self.job = "release-progress"
        with mock.patch.dict(os.environ, self.env, clear=True):
            with contextlib.redirect_stderr(io.StringIO()):
                reap.init_root(str(self.root), repo=str(self.box / "no-repo"))
            path, _ = lanetest.ensure(self.job)
        self.path = Path(path)
        self.bootstrap = self.box / "bootstrap.py"
        self.bootstrap.write_text(BOOTSTRAP, encoding="utf-8")

    def release_at(self, boundary, outcome="success"):
        output = self.box / "output"
        with output.open("wb") as stream:
            child = subprocess.Popen(
                [sys.executable, "-B", str(self.bootstrap), str(self.box), boundary,
                 outcome, str(TOOLS / "lanetest.py"), self.job],
                stdin=subprocess.DEVNULL, stdout=stream, stderr=subprocess.STDOUT,
                env=self.env, cwd=TOOLS.parents[1])
            try:
                deadline = time.monotonic() + 3
                while not (self.box / "entered").exists():
                    if child.poll() is not None or time.monotonic() >= deadline:
                        self.fail("release did not reach the external boundary: "
                                  + output.read_text(encoding="utf-8"))
                    time.sleep(0.01)
                self.assertEqual((self.box / "entered").read_text(encoding="utf-8"), boundary)
                self.assertIsNone(child.poll(), "release must still be blocked")
                self.assertTrue(self.path.is_dir(), "fixture was deleted before the boundary")
                before = output.read_text(encoding="utf-8")
            finally:
                (self.box / "continue").touch()
                try:
                    child.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()
                    self.fail("fixture release did not finish after its boundary was unblocked")
        return before, output.read_text(encoding="utf-8"), child.returncode

    def assert_phase(self, before, boundary):
        lines = [line for line in before.splitlines() if line.strip()]
        self.assertTrue(lines, f"release emitted no phase before blocking on {boundary}")
        phase = lines[-1].lower()
        words = {"queue": ("queue", "leftover"),
                 "simulators": ("simulator", "simctl"),
                 "lsof": ("lsof", "open file")}[boundary]
        self.assertTrue(any(word in phase for word in words),
                        f"last visible phase does not name {boundary}: {lines[-1]!r}")
        self.assertIn(self.job, lines[-1], "phase must identify the job")
        self.assertNotIn(f"ok delete {self.path}", before,
                         "completion was claimed while release was blocked")

    def assert_success(self, boundary):
        before, after, code = self.release_at(boundary)
        self.assertEqual(code, 0, after)
        self.assertFalse(self.path.exists(), after)
        self.assertIn(f"ok delete {self.path}", after)
        self.assertNotIn("FAILED", after)
        self.assert_phase(before, boundary)

    def test_queue_phase_precedes_block_and_real_release_completes(self):
        self.assert_success("queue")

    def test_simulator_phase_precedes_block_and_real_release_completes(self):
        self.assert_success("simulators")

    def test_lsof_phase_precedes_block_and_real_release_completes(self):
        self.assert_success("lsof")

    def test_unavailable_simulator_listing_retains_dir_and_reports_reason(self):
        before, after, code = self.release_at("simulators", "unavailable")
        self.assertEqual(code, 1, after)
        self.assertTrue(self.path.is_dir(), after)
        self.assertIn("fixture simulator listing unavailable", after)
        self.assertIn("FAILED", after)
        self.assertNotIn(f"ok delete {self.path}", after)
        self.assert_phase(before, "simulators")

    def test_unavailable_lsof_listing_retains_dir_and_reports_reason(self):
        before, after, code = self.release_at("lsof", "unavailable")
        self.assertEqual(code, 0, after)  # A kept dir is a reported refusal, not a failed signal.
        self.assertTrue(self.path.is_dir(), after)
        self.assertIn(f"kept {self.path}", after)
        self.assertIn("lsof", after.lower())
        self.assertTrue("unavailable" in after.lower() or "undecidable" in after.lower(), after)
        self.assertNotIn(f"ok delete {self.path}", after)
        self.assert_phase(before, "lsof")

    def test_detached_hook_reports_started_not_completed(self):
        hooks = TOOLS.parent / "hooks"
        with mock.patch.object(sys, "path", [str(hooks), *sys.path]):
            spec = importlib.util.spec_from_file_location("release_progress_owner", hooks / "lane_owner.py")
            if spec is None or spec.loader is None:
                self.fail("could not load the fixture hook module")
            owner = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(owner)
        claims = self.path / owner.CLAIMS
        claims.write_text(json.dumps({"fixture-agent": {"at": "fixture"}}), encoding="utf-8")
        lines = []
        with mock.patch.dict(os.environ, self.env, clear=True):
            with mock.patch.object(owner.subprocess, "Popen") as spawn:
                owner._release_one(self.job, str(claims), "fixture-agent", lines.append,
                                   str(self.box / "owner.log"))
        spawn.assert_called_once()
        self.assertTrue(spawn.call_args.kwargs["start_new_session"])
        self.assertEqual(json.loads(claims.read_text(encoding="utf-8")), {})
        self.assertTrue(self.path.is_dir(), "spawn alone cannot prove deletion")
        self.assertTrue(any(f"release started {self.job}" in line for line in lines), lines)
        self.assertFalse(any(f"released {self.job}" in line for line in lines), lines)


if __name__ == "__main__":
    unittest.main()
