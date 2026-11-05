"""Retirement must retain evidence when external I/O fails.

Orch runs these cases because their fixture creates and removes git worktrees.
Directory-sync observations establish call order, not power-loss survival.
"""
import importlib
import json
import os
from pathlib import Path
import stat
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import worktree_evidence_test as fixtures  # noqa: E402

wt = fixtures.wt


class EvidenceLifecycle(unittest.TestCase):
    # Share fixture construction, not the frozen classifier test selectors.
    setUp = fixtures.RetirementEvidence.setUp
    git = fixtures.RetirementEvidence.git
    run_dir = fixtures.RetirementEvidence.run_dir
    retire = fixtures.RetirementEvidence.retire
    assert_lane_locked = fixtures.RetirementEvidence.assert_lane_locked

    def verified_copy(self):
        manifest = json.loads((self.destination / "manifest.json").read_text())
        self.assertEqual(manifest["source"], {
            "checkout": str(self.lane.resolve()), "job": self.job,
            "head": self.head, "card": self.card,
        })
        for row in manifest["files"]:
            data = (self.destination / row["path"]).read_bytes()
            self.assertEqual(len(data), row["bytes"])
            self.assertEqual(wt.hashlib.sha256(data).hexdigest(), row["sha256"])
        return manifest

    def test_empty_unfinished_run_has_manifest_entry(self):
        run = self.lane / "app/test-results/run-empty-unfinished"
        run.mkdir(parents=True)
        self.retire()
        self.assertTrue(self.destination.is_dir(), "empty unfinished run must be retained")
        manifest = self.verified_copy()
        self.assertEqual(manifest["files"], [])
        self.assertEqual(manifest["empty_runs"], [str(run.relative_to(self.lane))])
        archived_run = self.destination / run.relative_to(self.lane)
        self.assertTrue(archived_run.is_dir(), "manifest alone does not retain an empty run")
        self.assertEqual(list(archived_run.iterdir()), [])
        self.assertFalse(self.lane.exists())

    def test_directory_syncs_follow_manifest_and_precede_unlock(self):
        self.run_dir(None)
        events = []
        fsync, git = os.fsync, wt._git

        def observe_sync(fd):
            info = os.fstat(fd)
            if stat.S_ISDIR(info.st_mode):
                candidates = [self.destination.parent, self.destination]
                if self.destination.exists():
                    candidates += [p for p in self.destination.rglob("*") if p.is_dir()]
                paths = [p for p in candidates if p.exists()
                         and (p.stat().st_dev, p.stat().st_ino) == (info.st_dev, info.st_ino)]
                self.assertEqual(len(paths), 1, "directory fd must name the destination tree or parent")
                events.append(("directory", paths[0]))
            else:
                manifest = self.destination / "manifest.json"
                if manifest.exists() and manifest.stat().st_ino == info.st_ino:
                    events.append(("manifest", manifest))
            return fsync(fd)

        def observe_git(repo, *args, **kwargs):
            if args[:2] == ("worktree", "unlock"):
                events.append(("unlock", self.lane))
                self.verified_copy()
                expected = {self.destination.parent, self.destination}
                expected.update(p for p in self.destination.rglob("*") if p.is_dir())
                synced = {path for kind, path in events if kind == "directory"}
                self.assertEqual(synced, expected, "every created destination dir and its parent needs fsync")
                manifest_index = next(i for i, event in enumerate(events) if event[0] == "manifest")
                self.assertTrue(all(i > manifest_index for i, event in enumerate(events)
                                    if event[0] == "directory"))
            return git(repo, *args, **kwargs)

        with patch.object(os, "fsync", side_effect=observe_sync), \
                patch.object(wt, "_git", side_effect=observe_git):
            self.retire()
        self.assertEqual(sum(kind == "unlock" for kind, _ in events), 1)
        self.assertFalse(self.lane.exists())

    def test_directory_fsync_failure_keeps_lane_locked(self):
        run = self.run_dir(None)
        fsync = os.fsync
        hit = []

        def fail_directory(fd):
            if stat.S_ISDIR(os.fstat(fd).st_mode):
                hit.append(fd)
                raise OSError("fixture directory fsync failure")
            return fsync(fd)

        with patch.object(os, "fsync", side_effect=fail_directory):
            with self.assertRaises(wt.WorktreeError):
                self.retire()
        self.assertEqual(len(hit), 1, "must reach a directory fsync")
        self.assert_lane_locked()
        self.assertEqual((run / "case/pw-protocol.log").read_bytes(), b"failure\x00bytes\n")

    def test_manifest_creation_failure_keeps_lane_locked(self):
        self.run_dir(None)
        original = Path.open
        hit = []

        def fail_manifest(path, *args, **kwargs):
            mode = args[0] if args else kwargs.get("mode", "r")
            if path == self.destination / "manifest.json" and mode == "x":
                hit.append(path)
                raise OSError("fixture manifest creation failure")
            return original(path, *args, **kwargs)

        with patch.object(Path, "open", new=fail_manifest):
            with self.assertRaises(wt.WorktreeError):
                self.retire()
        self.assertEqual(len(hit), 1)
        self.assert_lane_locked()

    def test_file_fsync_failure_keeps_lane_locked(self):
        self.run_dir(None)
        fsync = os.fsync
        hit = []

        def fail_file(fd):
            if stat.S_ISREG(os.fstat(fd).st_mode):
                hit.append(fd)
                raise OSError("fixture file fsync failure")
            return fsync(fd)

        with patch.object(os, "fsync", side_effect=fail_file):
            with self.assertRaises(wt.WorktreeError):
                self.retire()
        self.assertEqual(len(hit), 1)
        self.assert_lane_locked()

    def assert_git_boundary_failure(self, boundary, exception, *, deregister=False):
        self.run_dir(None)
        git = wt._git
        hit = []

        def fail(repo, *args, **kwargs):
            if args[:2] == ("worktree", boundary):
                if boundary == "unlock" or deregister:
                    git(repo, *args, **kwargs)
                hit.append(args)
                raise exception
            return git(repo, *args, **kwargs)

        with patch.object(wt, "_git", side_effect=fail):
            with self.assertRaises(type(exception)):
                self.retire()
        self.assertEqual(len(hit), 1, "must reach the selected git boundary")
        self.verified_copy()
        if deregister:
            self.assertNotIn(str(self.lane), [w["worktree"] for w in wt.list_lanes(str(self.repo))])
        else:
            self.assert_lane_locked()

    def test_preunlock_failure_preserves_primary_without_redundant_relock(self):
        self.run_dir(None)
        reason = self.registered_lock_reason()
        self.assertTrue(reason, "fixture must start with its original lock reason")
        primary = OSError("fixture unlock failed before git ran")
        git = wt._git
        commands = []

        def fail_before_unlock(repo, *args, **kwargs):
            commands.append(args)
            if args[:2] == ("worktree", "unlock"):
                raise primary
            return git(repo, *args, **kwargs)

        with patch.object(wt, "_git", side_effect=fail_before_unlock):
            with self.assertRaises((OSError, wt.WorktreeError)) as caught:
                self.retire()
        self.assertEqual(sum(args[:2] == ("worktree", "unlock")
                             for args in commands), 1, "must reach the pre-unlock failure")
        self.assertIs(caught.exception, primary, "relocking must not mask the primary failure")
        self.assertEqual(str(caught.exception), "fixture unlock failed before git ran")
        self.assertEqual([args for args in commands if args[:2] == ("worktree", "lock")],
                         [], "an identical registered lock needs no lock command")
        self.assertEqual([args for args in commands if args[:2] == ("worktree", "remove")], [])
        self.assertEqual(self.registered_lock_reason(), reason)
        self.assertTrue(self.lane.is_dir())
        self.verified_copy()

    def test_unlock_then_oserror_relocks_registered_lane(self):
        self.assert_git_boundary_failure("unlock", OSError("fixture unlock response lost"))

    def test_unlock_then_interrupt_relocks_registered_lane(self):
        self.assert_git_boundary_failure("unlock", KeyboardInterrupt("fixture unlock interrupted"))

    def test_remove_error_relocks_registered_lane(self):
        self.assert_git_boundary_failure("remove", wt.WorktreeError("fixture remove refused"))

    def test_remove_interrupt_relocks_registered_lane(self):
        self.assert_git_boundary_failure("remove", KeyboardInterrupt("fixture remove interrupted"))

    def test_deregistered_remove_error_retains_verified_copy(self):
        self.assert_git_boundary_failure("remove", wt.WorktreeError("fixture remove response lost"),
                                         deregister=True)

    def test_deregistered_remove_interrupt_retains_verified_copy(self):
        self.assert_git_boundary_failure("remove", KeyboardInterrupt("fixture remove response lost"),
                                         deregister=True)

    def load_land(self):
        # Import-time repository discovery must stay inside the disposable fixture.
        with patch.object(wt, "primary_checkout", return_value=str(self.repo)), \
                patch.object(wt, "lanes_root", return_value=str(self.lane.parent)):
            land = importlib.import_module("land")
        for guard in (patch.object(land, "REPO", self.repo),
                      patch.object(land, "_ancestry", return_value={os.getpid()})):
            guard.start()
            self.addCleanup(guard.stop)
        return land

    def test_land_unlock_interrupt_relocks_registered_lane(self):
        self.run_dir(None)
        land = self.load_land()
        run = land.run
        hit = []

        def interrupt(args, cwd, *rest, **kwargs):
            result = run(args, cwd, *rest, **kwargs)
            if args[:3] == ["git", "worktree", "unlock"]:
                hit.append(args)
                raise KeyboardInterrupt("fixture land unlock response lost")
            return result

        with patch.object(land, "run", side_effect=interrupt):
            with self.assertRaises(KeyboardInterrupt):
                land.remove_worktree(self.lane)
        self.assertEqual(len(hit), 1)
        self.assert_lane_locked()
        self.verified_copy()

    def registered_lock_reason(self):
        entry = next(w for w in wt.list_lanes(str(self.repo))
                     if w["worktree"] == str(self.lane))
        self.assertIn("locked", entry)
        return entry["locked"]

    def test_land_notempty_rmtree_interrupt_restores_exact_lock(self):
        self.run_dir(None)
        land = self.load_land()
        reason = self.registered_lock_reason()
        run, rmtree = land.run, land.shutil.rmtree
        removals, interruptions = [], []

        def refuse_remove(args, cwd, *rest, **kwargs):
            if args[:3] == ["git", "worktree", "remove"]:
                removals.append(args)
                return fixtures.subprocess.CompletedProcess(args, 1, "", "Directory not empty")
            return run(args, cwd, *rest, **kwargs)

        def interrupt_generated(path, *args, **kwargs):
            if path == self.lane / land.GENERATED:
                interruptions.append(path)
                raise KeyboardInterrupt("fixture generated-output cleanup interrupted")
            return rmtree(path, *args, **kwargs)

        with patch.object(land, "run", side_effect=refuse_remove), \
                patch.object(land.shutil, "rmtree", side_effect=interrupt_generated):
            with self.assertRaisesRegex(KeyboardInterrupt, "fixture generated-output"):
                land.remove_worktree(self.lane)
        self.assertEqual(len(removals), 1)
        self.assertEqual(interruptions, [self.lane / land.GENERATED])
        self.verified_copy()
        self.assertEqual(self.registered_lock_reason(), reason)

    def assert_land_registered_notworkingtree(self, recovery=None):
        self.run_dir(None)
        land = self.load_land()
        reason = self.registered_lock_reason()
        run = land.run
        removals, recoveries = [], []

        def refuse_remove(args, cwd, *rest, **kwargs):
            if args[:3] == ["git", "worktree", "remove"]:
                removals.append(args)
                return fixtures.subprocess.CompletedProcess(args, 1, "", "is not a working tree")
            return run(args, cwd, *rest, **kwargs)

        def fail_recovery(lane, ref):
            self.assertEqual((lane, ref), (self.lane, self.head))
            recoveries.append((lane, ref))
            if isinstance(recovery, BaseException):
                raise recovery
            return 1

        with patch.object(land, "run", side_effect=refuse_remove), \
                patch.object(land, "recover_deregistered", side_effect=fail_recovery):
            if isinstance(recovery, BaseException):
                with self.assertRaisesRegex(type(recovery), "fixture recovery"):
                    land.remove_worktree(self.lane, self.head)
            else:
                self.assertEqual(land.remove_worktree(
                    self.lane, self.head if recovery else None), 1)
        self.assertEqual(len(removals), 1)
        self.assertEqual(recoveries, [(self.lane, self.head)] if recovery else [])
        self.verified_copy()
        self.assertEqual(self.registered_lock_reason(), reason)

    def test_land_registered_notworkingtree_earlyreturn_restores_exact_lock(self):
        self.assert_land_registered_notworkingtree()

    def test_land_registered_notworkingtree_recovery_failure_restores_exact_lock(self):
        self.assert_land_registered_notworkingtree(recovery=True)

    def test_land_registered_notworkingtree_recovery_interrupt_restores_exact_lock(self):
        self.assert_land_registered_notworkingtree(
            recovery=KeyboardInterrupt("fixture recovery interrupted"))

    def test_land_actual_deregistration_notworkingtree_control_keeps_verified_copy(self):
        self.run_dir(None)
        land = self.load_land()
        run = land.run
        removals = []

        def lose_remove_response(args, cwd, *rest, **kwargs):
            result = run(args, cwd, *rest, **kwargs)
            if args[:3] == ["git", "worktree", "remove"]:
                self.assertEqual(result.returncode, 0, result.stderr)
                removals.append(args)
                return fixtures.subprocess.CompletedProcess(args, 1, "", "is not a working tree")
            return result

        with patch.object(land, "run", side_effect=lose_remove_response):
            self.assertEqual(land.remove_worktree(self.lane, self.head), 0)
        self.assertEqual(len(removals), 1)
        self.assertNotIn(str(self.lane), [w["worktree"] for w in wt.list_lanes(str(self.repo))])
        self.assertFalse(self.lane.exists())
        self.verified_copy()

    def test_land_live_foreign_owner_refuses_before_inventory(self):
        self.run_dir(None)
        land = self.load_land()
        inventory = wt._evidence_inventory
        visits = []

        def observe(checkout):
            visits.append(checkout)
            return inventory(checkout)

        # The stamped fixture pid remains real; only process visibility changes.
        with patch.object(land, "_ancestry", return_value=set()), \
                patch.object(land, "_alive", return_value=True), \
                patch.object(wt, "_evidence_inventory", side_effect=observe):
            self.assertEqual(land.remove_worktree(self.lane), 1)
        self.assertEqual(visits, [], "owner refusal must precede evidence inventory")
        self.assert_lane_locked()
        self.assertFalse(self.destination.exists())

    def test_quiescence_precedes_inventory_with_settled_control(self):
        self.run_dir(None)
        land = self.load_land()
        events = []
        inventory = wt._evidence_inventory

        def unsettled(lane):
            self.assertEqual(lane, self.lane)
            events.append("unsettled")
            return [123456]

        def settled(lane):
            self.assertEqual(lane, self.lane)
            events.append("settled")
            return []

        def observe(checkout):
            self.assertIn("settled", events, "quiescence must precede inventory")
            events.append("inventory")
            return inventory(checkout)

        with patch.object(land, "settle", side_effect=unsettled), \
                patch.object(wt, "_evidence_inventory", side_effect=observe):
            self.assertEqual(land.reap(self.lane, "unused-fixture-branch"), 1)
        self.assertEqual(events, ["unsettled"])
        self.assert_lane_locked()
        self.assertFalse(self.destination.exists())
        # Stop after worktree removal; this check does not exercise branch/build cleanup.
        with patch.object(land, "settle", side_effect=settled), \
                patch.object(wt, "_evidence_inventory", side_effect=observe), \
                patch.object(land, "delete_branch", return_value=1):
            self.assertEqual(land.reap(self.lane, "unused-fixture-branch"), 1)
        self.assertGreater(events.count("inventory"), 0)
        self.assertLess(events.index("settled"), events.index("inventory"))
        self.assertFalse(self.lane.exists())
        self.verified_copy()

    def test_recover_owner_ended_precondition_precedes_inventory(self):
        self.run_dir(None)
        inventory = wt._evidence_inventory
        events = []

        def alive(pid):
            self.assertEqual(pid, os.getpid())
            events.append("live-owner")
            return True

        def ended(pid):
            self.assertEqual(pid, os.getpid())
            events.append("owner-ended")
            return False

        def observe(checkout):
            self.assertIn("owner-ended", events, "owner check must precede inventory")
            events.append("inventory")
            return inventory(checkout)

        with patch.object(wt, "_alive", side_effect=alive), \
                patch.object(wt, "_evidence_inventory", side_effect=observe):
            report = wt.recover(str(self.repo), remove=True,
                                drafts=str(self.base / "fixture-drafts"))
        self.assertEqual(report["kept_live"], [str(self.lane)])
        self.assertEqual(events, ["live-owner"])
        self.assert_lane_locked()
        with patch.object(wt, "_alive", side_effect=ended), \
                patch.object(wt, "_evidence_inventory", side_effect=observe), \
                patch.object(wt.reap, "reap_lane", return_value={"deleted": [], "refused": []}):
            report = wt.recover(str(self.repo), remove=True,
                                drafts=str(self.base / "fixture-drafts"))
        self.assertIn(str(self.lane), report["removed"])
        self.assertGreater(events.count("inventory"), 0)
        self.assertLess(events.index("owner-ended"), events.index("inventory"))
        self.assertFalse(self.lane.exists())
        self.verified_copy()

    def test_land_success_control_preserves_before_removal(self):
        self.run_dir(None)
        land = self.load_land()
        self.assertEqual(land.remove_worktree(self.lane), 0)
        self.assertFalse(self.lane.exists())
        self.verified_copy()


if __name__ == "__main__":
    unittest.main()
