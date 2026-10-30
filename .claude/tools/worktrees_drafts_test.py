"""A stranded lane (its owner gone, its work dirty or unmerged) is refused by `recover` and was
said only in passing. Now each one gets a card draft the orchestrator turns into a board card:
Python never writes the board. A draft is kept across runs, says what changed, and goes with its
lane."""
import atexit
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import worktrees as wt  # noqa: E402

BOX = tempfile.mkdtemp(dir="/private/tmp", prefix="wt-drafts-box-")
atexit.register(shutil.rmtree, BOX, True)
os.environ[wt.reap.CONFINE_VAR] = BOX
for _v in (wt.reap.SESSION_ROOT_VAR, wt.reap.REQUIRE_MOUNT_VAR):
    os.environ.pop(_v, None)
DEAD = 999991


def git(repo, *args):
    return subprocess.run(["git", "-C", repo, *args], capture_output=True, text=True,
                          check=True).stdout


class Drafts(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.mkdtemp(dir=BOX, prefix="scratch-")
        wt.reap.init_root(self.scratch)
        os.environ[wt.reap.SCRATCH_VAR] = self.scratch
        os.environ[wt.reap.MIN_FREE_VAR] = "0"
        tmp = tempfile.mkdtemp(prefix="wt-drafts-repo-")
        self.addCleanup(shutil.rmtree, tmp, True)
        self.repo = os.path.join(tmp, "proj")
        os.makedirs(self.repo)
        for args in (["init", "-q", "-b", "main"], ["config", "user.email", "t@example.invalid"],
                     ["config", "user.name", "t"], ["commit", "-q", "--allow-empty", "-m", "seed"]):
            git(self.repo, *args)
        self.drafts = os.path.join(self.scratch, wt.reap.RECOVER_DRAFTS_DIR)

    def lane(self, job, pid=DEAD, dirty=(), commit=False):
        path = wt.create(self.repo, job, pid=pid, tmp_root=self.scratch)
        if commit:
            with open(os.path.join(path, "work.rs"), "w") as fh:
                fh.write("fn main() {}\n")
            git(path, "add", "work.rs")
            git(path, "commit", "-q", "-m", "work")
        for name in dirty:
            with open(os.path.join(path, name), "w") as fh:
                fh.write("unsaved\n")
        return path

    def draft(self, job):
        with open(os.path.join(self.drafts, f"{job}.json")) as fh:
            return json.load(fh)

    def test_each_stranded_lane_gets_a_draft_naming_its_work_and_the_output_says_where(self):
        dirty = self.lane("dirtyone", dirty=("unsaved.txt", "notes.md"))
        unmerged = self.lane("unmergedone", commit=True)
        self.lane("liveone", pid=os.getpid(), dirty=("mine.txt",))
        self.lane("cleanone")
        report = wt.recover(self.repo)
        self.assertEqual(sorted(os.listdir(self.drafts)), ["dirtyone.json", "unmergedone.json"])
        d = self.draft("dirtyone")
        self.assertEqual((d["job"], d["lane"], d["state"], d["card"]), ("dirtyone", dirty, "dirty",
                                                                      None))
        self.assertIn("unsaved.txt", d["body"])
        self.assertIn("notes.md", d["body"])
        self.assertIn("dirtyone", d["title"])
        u = self.draft("unmergedone")
        self.assertEqual(u["state"], "unmerged")
        self.assertIn("work", u["body"])
        self.assertIn(unmerged, u["body"])
        text = wt.format_recover(report)
        self.assertIn(self.drafts, text)
        self.assertIn("2 new", text)

    def test_a_carded_draft_is_kept_quiet_until_its_lane_changes(self):
        self.lane("dirtyone", dirty=("unsaved.txt",))
        wt.recover(self.repo)
        # Until it is posted, every run says so again: a missed line must not lose the lane.
        self.assertEqual(wt.recover(self.repo)["drafts"]["new"], ["dirtyone"])
        wt.carded("dirtyone", "card-1", drafts=self.drafts)
        report = wt.recover(self.repo)
        self.assertEqual(self.draft("dirtyone")["card"], "card-1")
        self.assertEqual(report["drafts"]["new"], [])
        self.assertEqual(report["drafts"]["unchanged"], ["dirtyone"])
        with open(os.path.join(wt.lanes_root(self.repo), wt.PREFIX + "dirtyone", "more.txt"),
                  "w") as fh:
            fh.write("more\n")
        report = wt.recover(self.repo)
        self.assertEqual(report["drafts"]["changed"], ["dirtyone"])
        self.assertEqual(self.draft("dirtyone")["card"], "card-1", "a change keeps its card")
        self.assertIn("more.txt", self.draft("dirtyone")["body"])

    def test_a_draft_goes_when_its_lane_is_no_longer_stranded(self):
        path = self.lane("dirtyone", dirty=("unsaved.txt",))
        wt.recover(self.repo)
        os.remove(os.path.join(path, "unsaved.txt"))
        report = wt.recover(self.repo, remove=True)
        self.assertFalse(os.path.exists(path))
        self.assertEqual(report["drafts"]["removed"], ["dirtyone"])
        self.assertEqual(os.listdir(self.drafts), [])

    def test_carded_refuses_a_job_with_no_draft_or_a_bad_card(self):
        self.lane("dirtyone", dirty=("unsaved.txt",))
        wt.recover(self.repo)
        for job, card in (("nodraft", "card-1"), ("dirtyone", "../x"), ("../x", "card-1")):
            with self.assertRaises(wt.WorktreeError):
                wt.carded(job, card, drafts=self.drafts)

    def test_the_sweep_never_takes_the_drafts(self):
        self.lane("dirtyone", dirty=("unsaved.txt",))
        wt.recover(self.repo)
        old = 1_000_000_000
        for path in (self.drafts, os.path.join(self.drafts, "dirtyone.json")):
            os.utime(path, (old, old))
        rep = wt.reap.sweep(root=self.scratch, repo=self.repo, uid=4242,
                            registry=os.path.join(self.scratch, "..", "l.json"),
                            env={wt.reap.IDLE_VAR: "0"}, lsof=lambda: "p1\nf0\nn/dev/null\n")
        self.assertTrue(os.path.isfile(os.path.join(self.drafts, "dirtyone.json")), rep)


if __name__ == "__main__":
    unittest.main()
