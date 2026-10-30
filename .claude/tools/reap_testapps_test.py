"""`hylla-test-apps` holds one `<id>.app` wrapper and one `<id>.lock` claim per Tauri test. The
folder is never idle, so the sweep judges each wrapper on its own: an idle wrapper whose claim is
free and that no process runs is unregistered from LaunchServices and deleted. A `.lock` is never
deleted: one removed while another run waits on it lets two runs both hold the claim."""
import atexit
import fcntl
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import reap  # noqa: E402

BOX = tempfile.mkdtemp(dir="/private/tmp", prefix="reap-apps-box-")
atexit.register(shutil.rmtree, BOX, True)
os.environ[reap.CONFINE_VAR] = BOX
os.environ[reap.SCRATCH_VAR] = BOX
for _v in (reap.SESSION_ROOT_VAR, reap.REQUIRE_MOUNT_VAR):
    os.environ.pop(_v, None)
reap.init_root(BOX)
NOTHING_HELD = "p1\nf0\nn/dev/null\n"
NOW = time.time()
OLD = NOW - 48 * 3600


def fresh_repo(tmp):
    repo = os.path.join(tmp, "proj")
    os.makedirs(repo)
    for args in (["init", "-q", "-b", "main"], ["config", "user.email", "t@example.invalid"],
                 ["config", "user.name", "t"], ["commit", "-q", "--allow-empty", "-m", "seed"]):
        subprocess.run(["git", "-C", repo, *args], check=True, capture_output=True)
    return repo


class TestApps(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.mkdtemp(dir=BOX, prefix="root-")
        self.apps = os.path.join(self.root, reap.TEST_APPS_DIR)
        os.makedirs(self.apps)
        self.outside = tempfile.mkdtemp(prefix="reap-apps-out-")
        self.addCleanup(shutil.rmtree, self.outside, True)
        self.repo = fresh_repo(self.outside)
        self.registered = []

    def wrapper(self, ident, age=OLD):
        app = os.path.join(self.apps, f"{ident}.app")
        os.makedirs(os.path.join(app, "Contents", "MacOS"))
        lock = os.path.join(self.apps, f"{ident}.lock")
        with open(lock, "w") as fh:
            fh.write("pid 1\n")
        for path in (os.path.join(app, "Contents", "MacOS"), os.path.join(app, "Contents"), app,
                     lock):
            os.utime(path, (age, age))
        return app, lock

    def lsregister(self, code=0):
        def run(argv):
            self.registered.append(argv)
            return code
        return run

    def sweep(self, held=NOTHING_HELD, dry_run=False, code=0):
        return reap.sweep(root=self.root, repo=self.repo, uid=4242, now=NOW, dry_run=dry_run,
                          registry=os.path.join(self.outside, "l.json"), lsof=lambda: held,
                          env={reap.IDLE_VAR: "6"}, lsregister=self.lsregister(code))

    def test_an_idle_free_wrapper_is_unregistered_and_deleted_and_its_lock_kept(self):
        app, lock = self.wrapper("app.hylla.test.bg-old-1")
        plan = self.sweep(dry_run=True)
        self.assertTrue(os.path.isdir(app), "a dry run deletes nothing")
        self.assertIn(app, [d[0] for d in plan["deleted"]])
        self.assertEqual(self.registered, [], "a dry run unregisters nothing")
        rep = self.sweep()
        self.assertFalse(os.path.lexists(app))
        self.assertTrue(os.path.isfile(lock), "a .lock is never deleted")
        self.assertTrue(os.path.isdir(self.apps), "the folder itself is never deleted")
        self.assertEqual(self.registered, [[reap.LSREGISTER, "-u", app]])
        self.assertIn(app, [d[0] for d in rep["deleted"]])

    def test_a_claimed_fresh_or_running_wrapper_is_kept(self):
        claimed, claimed_lock = self.wrapper("app.hylla.test.bg-claimed-1")
        fresh, _ = self.wrapper("app.hylla.test.bg-fresh-1", age=NOW)
        running, _ = self.wrapper("app.hylla.test.bg-running-1")
        with open(claimed_lock, "a") as held_claim:
            fcntl.flock(held_claim, fcntl.LOCK_EX | fcntl.LOCK_NB)
            rep = self.sweep(held=f"p1\nfcwd\nn{os.path.join(running, 'Contents', 'MacOS')}\n")
        kept = dict(rep["kept"])
        for path in (claimed, fresh, running):
            self.assertTrue(os.path.isdir(path), path)
        self.assertIn("claim", kept[claimed])
        self.assertIn("touched", kept[fresh])
        self.assertIn("running process", kept[running])
        self.assertEqual(self.registered, [])

    def test_a_failed_unregister_keeps_the_wrapper(self):
        app, _ = self.wrapper("app.hylla.test.bg-stuck-1")
        rep = self.sweep(code=1)
        self.assertTrue(os.path.isdir(app))
        self.assertIn("lsregister", dict(rep["kept"])[app])

    def test_only_wrappers_are_judged(self):
        self.wrapper("app.hylla.test.bg-old-1")
        odd = os.path.join(self.apps, "notes.txt")
        with open(odd, "w") as fh:
            fh.write("x\n")
        os.utime(odd, (OLD, OLD))
        orphan_lock = os.path.join(self.apps, "app.hylla.test.bg-gone-1.lock")
        with open(orphan_lock, "w") as fh:
            fh.write("x\n")
        os.utime(orphan_lock, (OLD, OLD))
        # A folder that is not a wrapper (a half-written copy, a tool's own state) is not ours.
        partial = os.path.join(self.apps, "app.hylla.test.bg-half-1.partial")
        os.makedirs(partial)
        os.utime(partial, (OLD, OLD))
        self.sweep()
        self.assertTrue(os.path.isfile(odd) and os.path.isfile(orphan_lock))
        self.assertTrue(os.path.isdir(partial))


if __name__ == "__main__":
    unittest.main()
