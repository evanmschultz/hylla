"""Lane retirement must not destroy unresolved browser evidence.

These integration cases mutate only a fresh fixture repository. Orch runs them because
fixture git writes have the same caller authority as other git writes.
"""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import worktrees as wt  # noqa: E402


class RetirementEvidence(unittest.TestCase):
    def setUp(self):
        self.box = tempfile.TemporaryDirectory(prefix="wt-retirement-evidence-")
        self.addCleanup(self.box.cleanup)
        self.base = Path(self.box.name).resolve()
        self.env = patch.dict(os.environ, {
            wt.reap.CONFINE_VAR: str(self.base),
            wt.reap.SCRATCH_VAR: str(self.base / "scratch"),
            wt.reap.REQUIRE_MOUNT_VAR: "0",
        })
        self.env.start()
        self.addCleanup(self.env.stop)
        self.scratch = self.base / "scratch"
        self.scratch.mkdir()
        wt.reap.init_root(str(self.scratch))
        self.repo = self.base / "project"
        self.repo.mkdir()
        for args in (("init", "-q", "-b", "main"),
                     ("config", "user.email", "fixture@example.invalid"),
                     ("config", "user.name", "fixture")):
            self.git(*args)
        (self.repo / ".gitignore").write_text("app/test-results/\n")
        self.git("add", ".gitignore")
        self.git("commit", "-qm", "fixture")
        self.job = "evidence-fixture"
        self.card = "retirement-fixture-card"
        self.lane = Path(wt.create(str(self.repo), self.job,
                                  tmp_root=str(self.scratch),
                                  env={wt.reap.MIN_FREE_VAR: "0"}))
        wt.record_mint(str(self.repo), self.job, self.card)
        self.head = self.git("rev-parse", "HEAD").strip()
        source_key = hashlib.sha256(str(self.lane.resolve()).encode()).hexdigest()[:16]
        self.destination = self.scratch / f"hylla-evidence-lane-{self.job}-{source_key}"

    def git(self, *args):
        return subprocess.run(["git", "-C", str(self.repo), *args], check=True,
                              capture_output=True, text=True).stdout

    def run_dir(self, state):
        run = self.lane / "app/test-results/run-2026-10-30T00-00-00-000Z"
        run.mkdir(parents=True)
        if state is not None:
            (run / ".last-run.json").write_text(state)
        (run / "case").mkdir()
        (run / "case/pw-protocol.log").write_bytes(b"failure\x00bytes\n")
        return run

    def retire(self):
        return wt.remove(str(self.repo), self.job, tmp_root=str(self.scratch))

    def assert_transferred(self, run):
        files = {str(p.relative_to(self.lane)): p.read_bytes()
                 for p in run.rglob("*") if p.is_file()}
        self.retire()
        # Assert the missing behaviour before inspecting the manifest schema.
        self.assertTrue(self.destination.is_dir(), "retirement lost unresolved evidence")
        self.assertFalse(self.lane.exists())
        manifest = json.loads((self.destination / "manifest.json").read_text())
        self.assertEqual(manifest["source"], {
            "checkout": str(self.lane.resolve()), "job": self.job,
            "head": self.head, "card": self.card,
        })
        self.assertEqual(wt.reap.evidence_cards(str(self.destination)), [self.card])
        rows = {row["path"]: row for row in manifest["files"]}
        self.assertEqual(set(rows), set(files))
        for relative, content in files.items():
            self.assertEqual((self.destination / relative).read_bytes(), content)
            self.assertEqual(rows[relative]["sha256"], hashlib.sha256(content).hexdigest())
            self.assertEqual(rows[relative]["bytes"], len(content))

    def test_failed_transfer_before_removal(self):
        self.assert_transferred(self.run_dir('{"status":"failed","failedTests":["case"]}'))

    def test_unfinished_transfer_before_removal(self):
        self.assert_transferred(self.run_dir(None))

    def test_malformed_transfer_before_removal(self):
        self.assert_transferred(self.run_dir("{broken"))

    def test_unreadable_metadata_keeps_lane(self):
        run = self.run_dir(None)
        (run / ".last-run.json").mkdir()
        with self.assertRaises(wt.WorktreeError):
            self.retire()
        self.assertTrue(self.lane.is_dir())
        self.assertTrue((run / "case/pw-protocol.log").is_file())
        self.assertIn("locked", next(w for w in wt.list_lanes(str(self.repo))
                                    if w["worktree"] == str(self.lane)))

    def test_copy_failure_keeps_lane_locked(self):
        run = self.run_dir('{"status":"failed","failedTests":["case"]}')
        # Inject only the external filesystem failure, not Hylla's transfer behaviour.
        with patch("shutil.copy2", side_effect=OSError("fixture disk full")):
            with self.assertRaises(wt.WorktreeError):
                self.retire()
        self.assertTrue(self.lane.is_dir())
        self.assertEqual((run / "case/pw-protocol.log").read_bytes(), b"failure\x00bytes\n")
        self.assertIn("locked", next(w for w in wt.list_lanes(str(self.repo))
                                    if w["worktree"] == str(self.lane)))

    def test_existing_destination_never_overwritten(self):
        run = self.run_dir(None)
        self.destination.mkdir()
        sentinel = self.destination / "manifest.json"
        sentinel.write_bytes(b"existing evidence")
        with self.assertRaises(wt.WorktreeError):
            self.retire()
        self.assertEqual(sentinel.read_bytes(), b"existing evidence")
        self.assertTrue(run.is_dir())

    def assert_lane_locked(self):
        self.assertTrue(self.lane.is_dir())
        self.assertIn("locked", next(w for w in wt.list_lanes(str(self.repo))
                                    if w["worktree"] == str(self.lane)))

    def seed_owned_destination(self, run, *, complete):
        self.destination.mkdir()
        rows = []
        for source in sorted(run.rglob("*")):
            if not source.is_file():
                continue
            relative = source.relative_to(self.lane)
            content = source.read_bytes()
            rows.append({"path": str(relative), "bytes": len(content),
                         "sha256": hashlib.sha256(content).hexdigest()})
            if complete:
                target = self.destination / relative
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(content)
        (self.destination / "manifest.json").write_text(json.dumps({
            "source": {"checkout": str(self.lane.resolve()), "job": self.job,
                       "head": self.head, "card": self.card},
            "files": rows,
        }))
        return {str(p.relative_to(self.destination)): p.read_bytes()
                for p in self.destination.rglob("*") if p.is_file()}

    def assert_destination_unchanged(self, expected):
        self.assertEqual({str(p.relative_to(self.destination)): p.read_bytes()
                          for p in self.destination.rglob("*") if p.is_file()}, expected)

    def test_declared_root_symlink_keeps_lane_locked(self):
        outside = self.base / "outside-browser-results"
        outside.mkdir()
        sentinel = outside / "trace.zip"
        sentinel.write_bytes(b"outside evidence")
        (self.lane / "app").mkdir()
        (self.lane / "app/test-results").symlink_to(outside, target_is_directory=True)
        with self.assertRaises(wt.WorktreeError):
            self.retire()
        self.assert_lane_locked()
        self.assertEqual(sentinel.read_bytes(), b"outside evidence")
        self.assertTrue((self.lane / "app/test-results").is_symlink())
        self.assertFalse(self.destination.exists())

    def test_descendant_directory_symlink_keeps_lane_locked(self):
        run = self.run_dir(None)
        outside = self.base / "outside-case"
        outside.mkdir()
        sentinel = outside / "trace.zip"
        sentinel.write_bytes(b"outside evidence")
        (run / "linked-case").symlink_to(outside, target_is_directory=True)
        with self.assertRaises(wt.WorktreeError):
            self.retire()
        self.assert_lane_locked()
        self.assertTrue((run / "linked-case").is_symlink())
        self.assertEqual(sentinel.read_bytes(), b"outside evidence")
        self.assertTrue((run / "case/pw-protocol.log").is_file())

    def test_descendant_file_symlink_keeps_lane_locked(self):
        run = self.run_dir(None)
        outside = self.base / "outside-trace.zip"
        outside.write_bytes(b"outside evidence")
        (run / "case/trace.zip").symlink_to(outside)
        with self.assertRaises(wt.WorktreeError):
            self.retire()
        self.assert_lane_locked()
        self.assertTrue((run / "case/trace.zip").is_symlink())
        self.assertEqual(outside.read_bytes(), b"outside evidence")

    def test_destination_symlink_never_follows_target(self):
        run = self.run_dir(None)
        outside = self.base / "foreign-evidence"
        outside.mkdir()
        sentinel = outside / "manifest.json"
        sentinel.write_bytes(b"foreign manifest")
        self.destination.symlink_to(outside, target_is_directory=True)
        with self.assertRaises(wt.WorktreeError):
            self.retire()
        self.assert_lane_locked()
        self.assertTrue(run.is_dir())
        self.assertTrue(self.destination.is_symlink())
        self.assertEqual(list(outside.iterdir()), [sentinel])
        self.assertEqual(sentinel.read_bytes(), b"foreign manifest")

    def test_interruption_after_copy_keeps_lane_locked(self):
        run = self.run_dir(None)
        copy = shutil.copy2
        copied = []

        def interrupt_after_copy(source, target, *args, **kwargs):
            result = copy(source, target, *args, **kwargs)
            copied.append(Path(result))
            raise KeyboardInterrupt("fixture interrupted after first copy")

        with patch("shutil.copy2", side_effect=interrupt_after_copy):
            with self.assertRaises(KeyboardInterrupt):
                self.retire()
        self.assertEqual(len(copied), 1, "interruption must reach the copy boundary")
        self.assert_lane_locked()
        self.assertEqual((run / "case/pw-protocol.log").read_bytes(), b"failure\x00bytes\n")

    def test_retry_own_incomplete_manifest_refuses_without_overwrite(self):
        run = self.run_dir(None)
        expected = self.seed_owned_destination(run, complete=False)
        for _ in range(2):
            with self.assertRaises(wt.WorktreeError):
                self.retire()
            self.assert_lane_locked()
            self.assert_destination_unchanged(expected)
            self.assertEqual((run / "case/pw-protocol.log").read_bytes(), b"failure\x00bytes\n")

    def test_retry_own_complete_destination_still_never_overwrites(self):
        run = self.run_dir(None)
        expected = self.seed_owned_destination(run, complete=True)
        with self.assertRaises(wt.WorktreeError):
            self.retire()
        self.assert_lane_locked()
        self.assert_destination_unchanged(expected)
        self.assertTrue(run.is_dir())

    def test_retry_foreign_complete_manifest_keeps_lane_locked(self):
        run = self.run_dir(None)
        self.seed_owned_destination(run, complete=True)
        manifest_path = self.destination / "manifest.json"
        manifest = json.loads(manifest_path.read_text())
        manifest["source"]["checkout"] = str(self.base / "unrelated-lane")
        manifest["source"]["job"] = "unrelated-job"
        manifest["source"]["card"] = "unrelated-card"
        manifest["source"]["head"] = "0" * len(self.head)
        manifest_path.write_text(json.dumps(manifest))
        expected = {str(p.relative_to(self.destination)): p.read_bytes()
                    for p in self.destination.rglob("*") if p.is_file()}
        with self.assertRaises(wt.WorktreeError):
            self.retire()
        self.assert_lane_locked()
        self.assert_destination_unchanged(expected)
        self.assertTrue(run.is_dir())

    def test_retry_owned_manifest_digest_mismatch_keeps_lane_locked(self):
        run = self.run_dir(None)
        self.seed_owned_destination(run, complete=True)
        target = self.destination / (run / "case/pw-protocol.log").relative_to(self.lane)
        target.write_bytes(b"Failure\x00bytes\n")
        expected = {str(p.relative_to(self.destination)): p.read_bytes()
                    for p in self.destination.rglob("*") if p.is_file()}
        with self.assertRaises(wt.WorktreeError):
            self.retire()
        self.assert_lane_locked()
        self.assert_destination_unchanged(expected)
        self.assertEqual((run / "case/pw-protocol.log").read_bytes(), b"failure\x00bytes\n")

    def test_copied_digest_mismatch_keeps_lane_locked(self):
        run = self.run_dir(None)
        copy = shutil.copy2
        corrupted = []

        def corrupt_copy(source, target, *args, **kwargs):
            result = copy(source, target, *args, **kwargs)
            if Path(source).name == "pw-protocol.log":
                Path(result).write_bytes(b"Failure\x00bytes\n")
                corrupted.append(result)
            return result

        with patch("shutil.copy2", side_effect=corrupt_copy):
            with self.assertRaises(wt.WorktreeError):
                self.retire()
        self.assertEqual(len(corrupted), 1, "verification must inspect copied bytes")
        self.assert_lane_locked()
        self.assertEqual((run / "case/pw-protocol.log").read_bytes(), b"failure\x00bytes\n")

    def test_canonical_declared_fe3b_root_transfers(self):
        run = self.lane / ".hylla/fe3b-evidence"
        run.mkdir(parents=True)
        (run / ".last-run.json").write_text('{"status":"failed","failedTests":["case"]}')
        (run / "trace.zip").write_bytes(b"canonical browser evidence")
        self.assert_transferred(run)

    def test_undeclared_evidence_directory_is_not_scanned(self):
        run = self.lane / ".hylla/arbitrary-evidence"
        run.mkdir(parents=True)
        (run / ".last-run.json").write_text('{"status":"failed","failedTests":["case"]}')
        (run / "trace.zip").write_bytes(b"not a declared browser result root")
        self.retire()
        self.assertFalse(self.lane.exists())
        self.assertFalse(self.destination.exists())

    def test_passed_metadata_with_trace_requires_verified_transfer(self):
        run = self.lane / "app/test-results/run-passed-with-trace"
        run.mkdir(parents=True)
        (run / ".last-run.json").write_text('{"status":"passed","failedTests":[]}')
        (run / "case").mkdir()
        (run / "case/trace.zip").write_bytes(b"trace\x00evidence\xff\n")
        self.assert_transferred(run)

    def test_passed_metadata_with_protocol_requires_verified_transfer(self):
        run = self.lane / "app/test-results/run-passed-with-protocol"
        run.mkdir(parents=True)
        (run / ".last-run.json").write_text('{"status":"passed","failedTests":[]}')
        (run / "case").mkdir()
        (run / "case/pw-protocol.log").write_bytes(b"protocol\x00evidence\xff\n")
        self.assert_transferred(run)

    def test_green_control_does_not_archive_all_run_data(self):
        run = self.lane / "app/test-results/run-green"
        run.mkdir(parents=True)
        (run / ".last-run.json").write_text('{"status":"passed","failedTests":[]}')
        (run / "large-passing-output.txt").write_text("passing output")
        self.retire()
        self.assertFalse(self.lane.exists())
        self.assertFalse(self.destination.exists(), "green output is not unresolved evidence")


if __name__ == "__main__":
    unittest.main()
