"""Evidence expires with its card (DL-540): an evidence dir names the cards that cite it, the
orchestrator marks a card done when it moves it to Done or Archive, and the sweep deletes the dir
only when every card it names is marked. Anything undecidable is kept."""
import atexit
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import reap  # noqa: E402

BOX = tempfile.mkdtemp(dir="/private/tmp", prefix="reap-evidence-box-")
atexit.register(shutil.rmtree, BOX, True)
os.environ[reap.CONFINE_VAR] = BOX
os.environ[reap.SCRATCH_VAR] = BOX
for _v in (reap.SESSION_ROOT_VAR, reap.REQUIRE_MOUNT_VAR):
    os.environ.pop(_v, None)
reap.init_root(BOX)
NOTHING_HELD = "p1\nf0\nn/dev/null\n"
NOW = time.time()


def fresh_repo(tmp):
    repo = os.path.join(tmp, "proj")
    os.makedirs(repo)
    for args in (["init", "-q", "-b", "main"], ["config", "user.email", "t@example.invalid"],
                 ["config", "user.name", "t"], ["commit", "-q", "--allow-empty", "-m", "seed"]):
        subprocess.run(["git", "-C", repo, *args], check=True, capture_output=True)
    return repo


class Evidence(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.mkdtemp(dir=BOX, prefix="root-")
        self.outside = tempfile.mkdtemp(prefix="reap-evidence-out-")
        self.addCleanup(shutil.rmtree, self.outside, True)
        self.repo = fresh_repo(self.outside)

    def sweep(self, held=NOTHING_HELD, dry_run=False):
        return reap.sweep(root=self.root, repo=self.repo, uid=4242, now=NOW, dry_run=dry_run,
                          registry=os.path.join(self.outside, "l.json"),
                          env={reap.IDLE_VAR: "0"}, lsof=lambda: held)

    def ev(self, name, *cards):
        path = reap.evidence(name, list(cards), root=self.root)
        with open(os.path.join(path, "rows.txt"), "w") as fh:
            fh.write("row dump\n")
        return path

    def test_evidence_makes_the_dir_and_records_each_citing_card(self):
        path = self.ev("x", "card-a")
        self.assertEqual(os.path.basename(path), "hylla-evidence-x")
        reap.evidence("x", ["card-b"], root=self.root)
        self.assertEqual(reap.evidence_cards(path), ["card-a", "card-b"])

    def test_a_bad_card_key_or_name_is_refused_before_anything_is_made(self):
        for name, cards in (("x", ["../up"]), ("x", ["a/b"]), ("x", []), ("../x", ["c"]),
                            ("x/y", ["c"])):
            with self.assertRaises(reap.ReapError):
                reap.evidence(name, cards, root=self.root)
        with self.assertRaises(reap.ReapError):
            reap.evidence_done("a/b", root=self.root)
        self.assertEqual([n for n in os.listdir(self.root) if not n.startswith(".")], [])

    def test_the_sweep_deletes_evidence_once_every_citing_card_is_done(self):
        done = self.ev("done", "card-a", "card-b")
        half = self.ev("half", "card-a", "card-c")
        live = self.ev("live", "card-d")
        reap.evidence_done("card-a", root=self.root)
        reap.evidence_done("card-b", root=self.root)
        plan = self.sweep(dry_run=True)
        self.assertTrue(os.path.isdir(done), "a dry run deletes nothing")
        self.assertIn(done, [d[0] for d in plan["deleted"]])
        rep = self.sweep()
        self.assertFalse(os.path.lexists(done))
        self.assertIn(done, [d[0] for d in rep["deleted"]])
        kept = dict(rep["kept"])
        self.assertTrue(os.path.isdir(half))
        self.assertIn("card-c", kept[half])
        self.assertTrue(os.path.isdir(live))
        self.assertIn("card-d", kept[live])

    def test_evidence_with_no_card_file_is_kept_and_said(self):
        bare = os.path.join(self.root, "hylla-evidence-old")
        os.makedirs(bare)
        loose = os.path.join(self.root, "hylla-evidence-y.log")
        with open(loose, "w") as fh:
            fh.write("log\n")
        kept = dict(self.sweep()["kept"])
        self.assertTrue(os.path.isdir(bare) and os.path.isfile(loose))
        self.assertIn("no citing card", kept[bare])
        self.assertIn("evidence", kept[loose])

    def test_held_or_unreadable_done_evidence_is_kept(self):
        held = self.ev("held", "card-a")
        bad = self.ev("bad", "card-a")
        with open(os.path.join(bad, reap.EVIDENCE_CARD_FILE), "w") as fh:
            fh.write("not a key/\n")
        reap.evidence_done("card-a", root=self.root)
        rep = self.sweep(held=f"p1\nf3\nn{os.path.join(held, 'rows.txt')}\n")
        kept = dict(rep["kept"])
        self.assertTrue(os.path.isdir(held) and os.path.isdir(bad))
        self.assertIn("running process", kept[held])
        self.assertIn("card file", kept[bad])

    def test_the_done_markers_are_never_swept(self):
        marker = reap.evidence_done("card-a", root=self.root)
        old = NOW - 48 * 3600
        for path in (marker, os.path.dirname(marker)):
            os.utime(path, (old, old))
        # Control: an idle dir of the same prefix beside it is swept, so the arm is live.
        idle = os.path.join(self.root, "hylla-idle-x")
        os.makedirs(idle)
        os.utime(idle, (old, old))
        rep = self.sweep()
        self.assertFalse(os.path.lexists(idle), rep)
        self.assertTrue(reap.card_done("card-a", root=self.root), rep)

    def test_a_data_dir_copy_in_evidence_is_flagged_and_kept(self):
        heavy = self.ev("heavy", "card-z")
        os.makedirs(os.path.join(heavy, "run1", "data", "lsp-workspaces"))
        with open(os.path.join(heavy, "run1", "data", "hylla.db"), "w") as fh:
            fh.write("db\n")
        rep = self.sweep()
        self.assertTrue(os.path.isdir(heavy))
        flagged = [n for n in rep["notes"] if heavy in n]
        self.assertEqual(len(flagged), 1, rep["notes"])
        self.assertIn("hylla.db", flagged[0])
        self.assertIn("lsp-workspaces", flagged[0])

    def test_the_cli_records_cards_and_marks_one_done(self):
        import contextlib
        import io
        from unittest.mock import patch
        reap.init_root(self.root)
        with patch.dict(os.environ, {reap.SCRATCH_VAR: self.root}):
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(reap.main(["evidence", "cli", "--card", "card-a",
                                            "--card", "card-b"]), 0)
                self.assertEqual(reap.main(["evidence-done", "card-a"]), 0)
            with contextlib.redirect_stdout(io.StringIO()), \
                    contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(reap.main(["evidence", "cli2", "card-a"]), 2)
            self.assertTrue(reap.card_done("card-a") and not reap.card_done("card-b"))
        path = os.path.join(self.root, "hylla-evidence-cli")
        self.assertEqual(reap.evidence_cards(path), ["card-a", "card-b"])
        self.assertFalse(os.path.lexists(os.path.join(self.root, "hylla-evidence-cli2")))

    def test_the_delete_guard_rechecks_the_cards_itself(self):
        # A card can lose its mark between the listing and the delete; the guard reads it again.
        path = self.ev("racy", "card-a")
        self.assertIsNotNone(reap._sweep_guard(path, self.root, self.root, done_evidence=True))
        reap.evidence_done("card-a", root=self.root)
        self.assertIsNone(reap._sweep_guard(path, self.root, self.root, done_evidence=True))
        self.assertIsNotNone(reap._sweep_guard(path, self.root, self.root))

    def test_a_lease_cannot_mint_the_done_markers(self):
        with self.assertRaises(reap.ReapError):
            reap.lease(reap.CARDS_DONE_DIR, root=self.root, owner=os.getpid())

    def test_every_other_deleting_path_still_refuses_evidence(self):
        path = self.ev("done", "card-a")
        reap.evidence_done("card-a", root=self.root)
        self.assertIn("evidence", reap.protected_refusal(path) or "")


if __name__ == "__main__":
    unittest.main()
