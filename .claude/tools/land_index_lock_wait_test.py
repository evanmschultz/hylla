"""Local merge callers must wait BEFORE Git can write ORIG_HEAD.

Run this focused suite explicitly. land_test supplies its confined real-repository
fixtures and fake GitHub boundary; importing it creates only that fixture sandbox.
No test calls a proposed helper: both land CLI routes must reach the real merge.
"""

import contextlib
from pathlib import Path
import sys
import types
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import land_test as fixture  # noqa: E402

land = fixture.land


class MergeObserved(Exception):
    """Stop after the real merge, before unrelated reaping or graph rebuilding."""


class IndexLockWait(unittest.TestCase):
    def checked(self, *args, cwd=None):
        done = fixture.git(*args, cwd=cwd or self.repo)
        self.assertEqual(done.returncode, 0, (args, done.stdout, done.stderr))
        return done.stdout.strip()

    def git_path(self, name):
        path = Path(self.checked("rev-parse", "--git-path", name))
        return path if path.is_absolute() else self.repo / path

    def snapshot(self):
        # Optional locks are disabled for every fixture read and production call.
        names = ("HEAD", "ORIG_HEAD", "index", "MERGE_HEAD", "MERGE_MSG", "logs/HEAD")
        return {
            "head": self.checked("rev-parse", "HEAD"),
            "source": self.checked("rev-parse", self.source),
            "refs": self.checked("show-ref"),
            "status": self.checked("status", "--porcelain=v1", "--untracked-files=all"),
            "admin": {name: p.read_bytes() if p.exists() else None
                      for name in names for p in [self.git_path(name)]},
            "files": {p.relative_to(self.repo).as_posix(): p.read_bytes()
                      for p in self.repo.rglob("*")
                      if p.is_file() and ".git" not in p.relative_to(self.repo).parts},
        }

    def acquire(self):
        self.assertFalse(self.lock.exists())
        self.lock.write_bytes(b"owned wait-test lock\n")
        stat = self.lock.stat()
        self.lock_identity = stat.st_dev, stat.st_ino

    def release(self):
        stat = self.lock.stat()
        self.assertEqual((stat.st_dev, stat.st_ino), self.lock_identity)
        self.assertEqual(self.lock.read_bytes(), b"owned wait-test lock\n")
        self.lock.unlink()

    def prepare(self, root, mode, conflict):
        self.mode = mode
        if mode == "ff-only":
            self.repo, _, _, self.env = fixture.pr_setup(root, "wait")
            self.source = "refs/remotes/origin/main"
            self.argv = ("pr",)
        else:
            self.repo, _, lane, self.source = fixture.make_lane(root, "wait", merged=False)
            self.checked("add", "-A", cwd=lane)
            self.checked("commit", "-q", "-m", "feat(x): source", cwd=lane)
            # The supported branch-only route avoids rustfmt and process-owner discovery.
            self.checked("worktree", "remove", str(lane))
            self.env = {}
            self.argv = ("wait", "-m", "feat(x): wait for index")
        self.checked("config", "commit.gpgsign", "false")
        if conflict and mode == "no-ff":
            base = self.checked("merge-base", "HEAD", self.source)
            self.checked("checkout", self.source)
            (self.repo / "src/lib.rs").write_text("pub fn source() {}\n")
            self.checked("add", "-A")
            self.checked("commit", "-q", "-m", "feat(x): source edit")
            self.checked("checkout", "main")
            self.assertNotEqual(base, self.checked("rev-parse", self.source))
            (self.repo / "src/lib.rs").write_text("pub fn main_edit() {}\n")
            self.checked("add", "-A")
            self.checked("commit", "-q", "-m", "feat(x): main edit")
        self.lock = self.git_path("index.lock")
        # A deliberately distinct old value detects even a failed merge's write.
        self.checked("update-ref", "ORIG_HEAD", "HEAD~1" if mode == "ff-only" else self.source)

    def exercise(self, mode, scenario):
        with fixture.tempfile.TemporaryDirectory(dir=fixture.BOX) as tmp:
            self.prepare(Path(tmp), mode, scenario == "conflict")
            calls, results, sleeps = [], [], []
            state = {"armed": False, "elapsed": 0.0, "baseline": None, "observed": False}
            real_run, real_readiness = land.run, land.readiness
            real_time = land.time

            def arm():
                self.assertFalse(state["armed"])
                state["armed"] = True
                if scenario not in ("unlocked", "late", "conflict"):
                    self.acquire()
                state["baseline"] = self.snapshot()

            def readiness(name):
                answer = real_readiness(name)
                self.assertFalse(answer[0], answer)
                arm()
                return answer

            def sleep(seconds):
                self.assertGreater(seconds, 0)
                sleeps.append(seconds)
                self.assertLess(len(sleeps), 10000, "lock wait did not terminate")
                state["elapsed"] += seconds
                if len(sleeps) != 1 or scenario == "persistent":
                    return
                if scenario == "head":
                    self.checked("update-ref", "refs/heads/main",
                                 "HEAD~1" if mode == "ff-only" else self.source)
                elif scenario == "source":
                    self.checked("update-ref", self.source, f"{self.source}~1")
                elif scenario == "dirty":
                    (self.repo / "arrived while waiting.txt").write_text("external work\n")
                elif scenario == "in_progress":
                    self.git_path("MERGE_HEAD").write_text(self.checked("rev-parse", "HEAD") + "\n")
                self.release()
                # The waiting caller must preserve the external writer's resulting state.
                state["baseline"] = self.snapshot()

            def run(args, cwd, env=None):
                if args[:2] == ["git", "merge"]:
                    calls.append(tuple(args))
                    self.assertTrue(state["armed"], "merge bypassed its caller preflight")
                    if scenario == "late":
                        # The OS boundary: the lock arrives after the caller's last check.
                        self.acquire()
                    done = real_run(args, cwd, env)
                    results.append(done)
                    if not done.returncode:
                        state["observed"] = True
                        raise MergeObserved
                    state["failed_merge_state"] = self.snapshot()
                    return done
                done = real_run(args, cwd, env)
                if mode == "ff-only" and args[:2] == ["git", "fetch"]:
                    state["fetches"] = state.get("fetches", 0) + 1
                    if state["fetches"] == 2:
                        self.assertEqual(done.returncode, 0, done.stderr)
                        if scenario == "conflict":
                            # A local commit after the PR merge makes ff-only fail normally.
                            (self.repo / "diverged.txt").write_text("local commit\n")
                            self.checked("add", "-A")
                            self.checked("commit", "-q", "-m", "feat(x): diverge")
                        arm()
                return done

            clock = types.SimpleNamespace(monotonic=lambda: 100.0 + state["elapsed"],
                                          sleep=sleep, time=real_time.time)
            env = {**self.env, "GIT_OPTIONAL_LOCKS": "0", "GRAPHIFY_SKIP_HOOK": "1"}
            try:
                with fixture.patched_env(env), contextlib.ExitStack() as stack:
                    stack.enter_context(patch.object(land, "run", run))
                    stack.enter_context(patch.object(land, "time", clock))
                    if mode == "no-ff":
                        stack.enter_context(patch.object(land, "readiness", readiness))
                    try:
                        rc, out, err = fixture.land_capture(*self.argv)
                    except MergeObserved:
                        rc, out, err = 0, "", ""
                    self.assertTrue(state["armed"], "fixture never reached the local merge phase")
                    if scenario in ("release", "unlocked"):
                        self.assertTrue(state["observed"], (rc, out, err))
                        self.assertEqual(len(calls), 1, calls)
                        self.assertEqual(len(results), 1)
                        self.assertEqual(results[0].returncode, 0)
                        self.assertEqual(calls[0][2], f"--{mode}")
                        self.assertEqual((self.repo / "b.txt").read_text(), "two\n")
                        if scenario == "release":
                            self.assertTrue(sleeps, "held lock was not waited for before merge")
                        else:
                            self.assertFalse(sleeps, "unlocked merge waited needlessly")
                        parents = self.checked("rev-list", "--parents", "-n", "1", "HEAD").split()
                        if mode == "no-ff":
                            self.assertEqual(len(parents), 3)
                        else:
                            self.assertEqual(self.checked("rev-parse", "HEAD"),
                                             self.checked("rev-parse", self.source))
                    elif scenario in ("late", "conflict"):
                        self.assertEqual(rc, 1, (out, err))
                        self.assertEqual(len(calls), 1, calls)
                        self.assertEqual(len(results), 1)
                        self.assertNotEqual(results[0].returncode, 0)
                        self.assertIn("FAILED", out + err)
                        self.assertFalse(sleeps, "an original merge failure was replayed/waited")
                        self.assertEqual(self.snapshot(), state["failed_merge_state"],
                                         "caller repaired/reset the original merge failure")
                        self.assertIn(results[0].stderr.strip() or results[0].stdout.strip(), out + err)
                    else:
                        self.assertEqual(calls, [], "Git merge ran before a wait refusal")
                        self.assertEqual(rc, 1, (out, err))
                        self.assertIn("REFUSE", out + err)
                        self.assertTrue(sleeps, "the held-lock wait boundary was not reached")
                        self.assertEqual(self.snapshot(), state["baseline"],
                                         "refusal changed Git or external writer state")
                        if scenario == "persistent":
                            self.assertIn(str(self.lock), out + err)
                            self.assertRegex(out + err, r"(?i)elapsed[^\n]*\d")
                            self.assertRegex(out + err, r"(?i)attempt[^\n]*\d")
                            self.assertGreater(state["elapsed"], 0)
            finally:
                if self.lock.exists():
                    self.release()

    def test_released_lock(self):
        for mode in ("no-ff", "ff-only"):
            with self.subTest(mode=mode):
                self.exercise(mode, "release")

    def test_persistent_lock(self):
        for mode in ("no-ff", "ff-only"):
            with self.subTest(mode=mode):
                self.exercise(mode, "persistent")

    def test_drift_during_wait(self):
        for mode in ("no-ff", "ff-only"):
            for drift in ("head", "source", "dirty", "in_progress"):
                with self.subTest(mode=mode, drift=drift):
                    self.exercise(mode, drift)

    def test_lock_arrives_after_last_check(self):
        for mode in ("no-ff", "ff-only"):
            with self.subTest(mode=mode):
                self.exercise(mode, "late")

    def test_unlocked_control(self):
        for mode in ("no-ff", "ff-only"):
            with self.subTest(mode=mode):
                self.exercise(mode, "unlocked")

    def test_conflict_control(self):
        for mode in ("no-ff", "ff-only"):
            with self.subTest(mode=mode):
                self.exercise(mode, "conflict")


if __name__ == "__main__":
    unittest.main(verbosity=2)
