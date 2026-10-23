"""The automatic sweeps (a lane mint short of disk) also sweep simulators and act containers, as
the CLI's `reap.py sweep` does: the device arm ran only from the CLI."""
import contextlib
import os
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(__file__))
import lanes  # noqa: E402
import reap  # noqa: E402
import worktrees  # noqa: E402

EMPTY = {"deleted": [], "kept": [], "failed": [], "notes": [], "dry_run": False}


class Swept(Exception):
    """Raised by a stand-in sweep, so a case sees which sweep a caller reached."""


class DeviceArm(unittest.TestCase):
    def test_sweep_all_runs_the_device_arm_after_the_scratch_sweep_with_the_same_dry_run(self):
        order = []
        with patch.object(reap, "sweep", side_effect=lambda **kw: order.append(("scratch", kw))
                          or dict(EMPTY)), \
                patch.object(reap, "sweep_devices",
                             side_effect=lambda dry_run: order.append(("devices", dry_run)) or 0):
            report = reap.sweep_all(root="/r", dry_run=True)
        self.assertEqual(order, [("scratch", {"root": "/r", "dry_run": True}), ("devices", True)])
        self.assertEqual(report["notes"], [])

    def test_a_failed_device_arm_is_a_note_in_the_report(self):
        with patch.object(reap, "sweep", return_value=dict(EMPTY, notes=[])), \
                patch.object(reap, "sweep_devices", return_value=1):
            report = reap.sweep_all(root="/r")
        self.assertEqual(len(report["notes"]), 1)
        self.assertIn("devices", report["notes"][0])

    def test_a_short_disk_check_with_no_sweep_given_sweeps_devices_too(self):
        with patch.object(reap, "sweep_all", side_effect=Swept), \
                patch.object(reap, "sweep", side_effect=AssertionError("scratch only")):
            with self.assertRaises(Swept):
                worktrees._ensure_free("/repo", ["/r"], {reap.MIN_FREE_VAR: "5"}, "/r",
                                       lambda p: 0, None)

    def test_a_lane_mint_short_of_disk_sweeps_devices_too(self):
        @contextlib.contextmanager
        def unlocked(_repo):
            yield
        with patch.object(lanes, "check_card"), patch.object(lanes, "refuse_unaccounted"), \
                patch.object(lanes.reap, "_root", return_value="/r"), \
                patch.object(lanes, "owner_pid", return_value=1), \
                patch.object(lanes, "lane_target", return_value="/r/hylla-gate-lane-x"), \
                patch.object(lanes.reap, "protected_refusal", return_value=None), \
                patch.object(lanes, "_lane_path", return_value="/nowhere/wt-x"), \
                patch.object(lanes.reap, "worktrees_lock", unlocked), \
                patch.object(lanes.worktrees, "common_dir", return_value="/repo/.git"), \
                patch.dict(os.environ, {reap.MIN_FREE_VAR: "5"}), \
                patch.object(reap, "sweep_all", side_effect=Swept), \
                patch.object(reap, "sweep", side_effect=AssertionError("scratch only")):
            with self.assertRaises(Swept):
                lanes.new("/repo", "x", ["workspace"], free=lambda p: 0)

    def test_a_foreign_lane_mint_short_of_disk_sweeps_devices_too(self):
        @contextlib.contextmanager
        def unlocked(_repo):
            yield
        with patch.object(lanes, "check_card"), patch.object(lanes, "refuse_unaccounted"), \
                patch.object(lanes.reap, "_root", return_value="/r"), \
                patch.object(lanes, "owner_pid", return_value=1), \
                patch.object(lanes, "foreign_target", return_value="/r/bage-gate-lane-x"), \
                patch.object(lanes, "_check_sets"), \
                patch.object(lanes, "_lane_path", return_value="/nowhere/wt-x"), \
                patch.object(lanes, "_git", return_value="0" * 40), \
                patch.object(lanes.reap, "worktrees_lock", unlocked), \
                patch.object(lanes.worktrees, "common_dir", return_value="/repo/.git"), \
                patch.dict(os.environ, {reap.MIN_FREE_VAR: "5"}), \
                patch.object(reap, "sweep_all", side_effect=Swept), \
                patch.object(reap, "sweep", side_effect=AssertionError("scratch only")):
            with self.assertRaises(Swept):
                lanes.new_foreign("/other", "x", free=lambda p: 0)


if __name__ == "__main__":
    unittest.main()
