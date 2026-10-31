"""Xcode's DerivedData for a lane goes when the lane does: each dir's info.plist names the
workspace it built, and a workspace inside a lane that no longer exists is nobody's."""
import atexit
import os
import plistlib
import shutil
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import reap  # noqa: E402

BOX = tempfile.mkdtemp(dir="/private/tmp", prefix="reap-dd-box-")
atexit.register(shutil.rmtree, BOX, True)
os.environ[reap.CONFINE_VAR] = BOX
NOTHING_HELD = "p1\nf0\nn/dev/null\n"


class DerivedData(unittest.TestCase):
    def setUp(self):
        self.dd = tempfile.mkdtemp(dir=BOX, prefix="dd-")
        self.lanes = tempfile.mkdtemp(dir=BOX, prefix="lanes-")
        os.makedirs(os.path.join(self.lanes, "wt-alive"))

    def built(self, name, workspace, fmt=plistlib.FMT_XML):
        path = os.path.join(self.dd, name)
        os.makedirs(os.path.join(path, "Build"))
        with open(os.path.join(path, "info.plist"), "wb") as fh:
            plistlib.dump({"WorkspacePath": workspace, "LastAccessedDate": 0}, fh, fmt=fmt)
        return path

    def ws(self, lane):
        return os.path.join(self.lanes, lane, "mobile/src-tauri/gen/apple/hylla-mobile.xcodeproj")

    def reap_dd(self, held=NOTHING_HELD, dry_run=False):
        return reap.reap_derived_data(self.lanes, dd_root=self.dd, lsof=lambda: held,
                                      dry_run=dry_run)

    def test_a_gone_lanes_derived_data_is_deleted_and_a_live_lanes_kept(self):
        gone = self.built("hylla-mobile-aaa", self.ws("wt-gone"))
        binary = self.built("hylla-mobile-bbb", self.ws("wt-gone2"), fmt=plistlib.FMT_BINARY)
        alive = self.built("hylla-mobile-ccc", self.ws("wt-alive"))
        plan = self.reap_dd(dry_run=True)
        self.assertTrue(os.path.isdir(gone), "a dry run deletes nothing")
        self.assertEqual(sorted(p for p, _ in plan["deleted"]), sorted([gone, binary]))
        rep = self.reap_dd()
        self.assertFalse(os.path.lexists(gone) or os.path.lexists(binary))
        self.assertTrue(os.path.isdir(alive))
        self.assertIn("still exists", dict(rep["kept"])[alive])

    def test_derived_data_of_anything_outside_the_lanes_is_never_touched(self):
        main = self.built("hylla-mobile-main", os.path.join(BOX, "main", "x.xcodeproj"))
        near = self.built("hylla-mobile-near", self.lanes + "-other/wt-gone/x.xcodeproj")
        cache = os.path.join(self.dd, "CompilationCache.noindex")
        os.makedirs(cache)
        rep = self.reap_dd()
        for path in (main, near, cache):
            self.assertTrue(os.path.isdir(path), path)
            # Not judged at all: never reported as one lane's, kept or deleted.
            self.assertNotIn(path, [p for p, _ in rep["kept"] + rep["deleted"]])

    def test_held_or_unreadable_is_kept(self):
        held = self.built("hylla-mobile-held", self.ws("wt-gone"))
        bad = os.path.join(self.dd, "hylla-mobile-bad")
        os.makedirs(bad)
        with open(os.path.join(bad, "info.plist"), "w") as fh:
            fh.write("not a plist")
        rep = self.reap_dd(held=f"p1\nfcwd\nn{os.path.join(held, 'Build')}\n")
        kept = dict(rep["kept"])
        self.assertTrue(os.path.isdir(held) and os.path.isdir(bad))
        self.assertIn("running process", kept[held])
        self.assertIn("info.plist", kept[bad])

    def test_an_absent_derived_data_folder_is_nothing_to_do(self):
        rep = reap.reap_derived_data(self.lanes, dd_root=os.path.join(BOX, "none"),
                                     lsof=lambda: NOTHING_HELD)
        self.assertEqual((rep["deleted"], rep["kept"]), ([], []))


class Callers(unittest.TestCase):
    def test_the_sweep_cli_runs_the_derived_data_arm_with_its_dry_run_and_fails_loud(self):
        import contextlib
        import io
        from unittest.mock import patch
        seen = []
        for result, want in ((0, 0), (1, 1)):
            with patch.object(reap, "sweep", return_value={}), \
                    patch.object(reap, "_print_sweep", return_value=0), \
                    patch.object(reap, "print_git_trash", return_value=0), \
                    patch.object(reap, "print_library_orphans", return_value=0), \
                    patch.object(reap, "sweep_devices", return_value=0), \
                    patch.object(reap, "print_fseventsd"), \
                    patch.object(reap, "print_derived_data",
                                 side_effect=lambda dry_run, r=result: seen.append(dry_run) or r), \
                    contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(reap.main(["sweep", "--dry-run"]), want)
        self.assertEqual(seen, [True, True])

    def test_a_lane_reap_reaps_derived_data(self):
        import contextlib
        import io
        from pathlib import Path
        from unittest.mock import patch
        import land
        called = []
        lane = Path(BOX) / "lanes-x" / f"{land.PREFIX}gone"
        with patch.object(land, "settle", return_value=[]), \
                patch.object(land, "remove_worktree", return_value=0), \
                patch.object(land, "delete_branch", return_value=0), \
                patch.object(land, "run"), \
                patch.object(land, "forget_disposition", return_value=0), \
                patch.object(land, "scratch_root", return_value=Path(BOX)), \
                patch.object(land, "clean_build_dirs", return_value=0), \
                patch.object(land, "release_test_runtime", return_value=0), \
                patch.object(land.reaptool, "reap_derived_data",
                             side_effect=lambda lanes: called.append(lanes)
                             or {"deleted": [], "kept": []}), \
                contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(land.reap(lane, "work/gone"), 0)
        self.assertEqual(called, [str(land.LANES)])


if __name__ == "__main__":
    unittest.main()
