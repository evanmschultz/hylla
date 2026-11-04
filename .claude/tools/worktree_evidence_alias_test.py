"""Platform aliases must preserve identity without admitting fixture redirects.

Orch runs these cases because fixture setup writes git state.
"""
import json
import os
from pathlib import Path
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import worktree_evidence_test as fixtures  # noqa: E402

wt = fixtures.wt


class PlatformAliasEvidence(unittest.TestCase):
    git = fixtures.RetirementEvidence.git
    run_dir = fixtures.RetirementEvidence.run_dir
    assert_lane_locked = fixtures.RetirementEvidence.assert_lane_locked

    def setUp(self):
        if sys.platform != "darwin":
            self.skipTest("requires the real macOS /var -> /private/var alias")
        alias, canonical = Path("/var"), Path("/private/var")
        if not alias.is_symlink() or alias.resolve() != canonical or not alias.samefile(canonical):
            self.skipTest("the real macOS /var identity is unavailable")
        temporary_directory = fixtures.tempfile.TemporaryDirectory
        # Use the actual platform prefix, not a test-created replacement for /var.
        with patch.object(fixtures.tempfile, "TemporaryDirectory", side_effect=lambda **kw:
                          temporary_directory(dir=str(canonical / "tmp"), **kw)):
            fixtures.RetirementEvidence.setUp(self)
        self.alias_lane = alias / self.lane.relative_to(canonical)
        self.alias_scratch = alias / self.scratch.relative_to(canonical)
        self.assertNotEqual(self.alias_lane, self.lane)
        self.assertEqual(self.alias_lane.resolve(), self.lane)
        self.assertTrue(self.alias_lane.samefile(self.lane))
        self.assertTrue(self.alias_scratch.samefile(self.scratch))

    def preserve(self, source=None, scratch=None):
        wt.preserve_browser_evidence(str(self.repo), str(source or self.lane), self.job,
                                     str(scratch or self.scratch))

    def verify_transfer(self, run):
        manifest = json.loads((self.destination / "manifest.json").read_text())
        self.assertEqual(manifest["source"], {
            "checkout": str(self.lane), "job": self.job,
            "head": self.head, "card": self.card,
        })
        expected = {str(p.relative_to(self.lane)): p.read_bytes()
                    for p in run.rglob("*") if p.is_file()}
        self.assertEqual({row["path"] for row in manifest["files"]}, set(expected))
        for row in manifest["files"]:
            content = expected[row["path"]]
            self.assertEqual((self.destination / row["path"]).read_bytes(), content)
            self.assertEqual(row["bytes"], len(content))
            self.assertEqual(row["sha256"], wt.hashlib.sha256(content).hexdigest())
        self.assertEqual(wt.reap.evidence_cards(str(self.destination)), [self.card])
        self.assert_lane_locked()

    def test_canonical_no_evidence_control(self):
        self.preserve()
        self.assertFalse(self.destination.exists())
        self.assert_lane_locked()

    def test_platform_alias_no_evidence_accepts_same_identity(self):
        self.preserve(self.alias_lane, self.alias_scratch)
        self.assertFalse(self.destination.exists())
        self.assert_lane_locked()

    def test_canonical_failed_evidence_control(self):
        run = self.run_dir('{"status":"failed","failedTests":["case"]}')
        self.preserve()
        self.verify_transfer(run)

    def test_platform_source_alias_failed_evidence_uses_canonical_manifest(self):
        run = self.run_dir('{"status":"failed","failedTests":["case"]}')
        self.preserve(self.alias_lane)
        self.verify_transfer(run)

    def test_platform_scratch_alias_failed_evidence_uses_same_destination(self):
        run = self.run_dir('{"status":"failed","failedTests":["case"]}')
        self.preserve(scratch=self.alias_scratch)
        self.verify_transfer(run)

    def test_platform_both_aliases_failed_evidence_use_canonical_identity(self):
        run = self.run_dir('{"status":"failed","failedTests":["case"]}')
        self.preserve(self.alias_lane, self.alias_scratch)
        self.verify_transfer(run)
        self.assertEqual(list(self.scratch.glob("hylla-evidence-lane-*")), [self.destination])

    def boundary_case(self, kind, *, fault=True):
        empty = kind == "empty-recheck"
        late = kind.startswith("late-")
        run = None if empty else self.run_dir('{"status":"failed","failedTests":["case"]}')
        source, scratch = self.alias_lane, self.scratch
        operand = self.alias_lane
        if kind == "ancestor":
            operand = Path("/var")
        elif kind == "late-scratch-alias":
            source, scratch = self.lane, self.alias_scratch
            operand = self.alias_scratch
        elif kind in ("late-source-identity", "late-scratch-identity"):
            source = self.lane
            operand = self.lane if kind == "late-source-identity" else self.scratch
        use_lstat = kind.endswith("-identity")
        real_stat, real_lstat = os.stat, os.lstat
        real_fsync, real_fstat = os.fsync, os.fstat
        scratch_stat = self.scratch.stat()
        scratch_identity = (scratch_stat.st_dev, scratch_stat.st_ino)
        counts = {"before": 0, "after": 0, "eligible": 0, "faults": 0, "syncs": 0}
        armed = False

        def snapshot():
            paths = [self.lane, *sorted(self.lane.rglob("*"))]
            return {str(p.relative_to(self.lane)): (
                wt._evidence_stat(p), p.read_bytes() if p.is_file() else None)
                for p in paths}

        before = snapshot()

        def sync(fd):
            nonlocal armed
            result = real_fsync(fd)
            info = real_fstat(fd)
            if (info.st_dev, info.st_ino) == scratch_identity:
                counts["syncs"] += 1
                armed = True
            return result

        def observe(path, *args, **kwargs):
            real = real_lstat if use_lstat else real_stat
            info = real(path, *args, **kwargs)
            if (not isinstance(path, (str, bytes, os.PathLike))
                    or os.fsdecode(path) != str(operand)
                    or args or kwargs.get("dir_fd") is not None
                    or kwargs.get("follow_symlinks", True) is not True):
                return info
            phase = "after" if armed else "before"
            counts[phase] += 1
            selected = armed if late else not armed
            if empty:
                selected = counts["before"] == 2
            elif kind == "late-scratch-identity":
                # The canonical-root walk precedes the independent final root comparison.
                selected = armed and counts["after"] == 2
            if selected:
                counts["eligible"] += 1
                if fault:
                    counts["faults"] += 1
                    # Only this operand's identity changes; the shared OS ancestor stays real.
                    fields = {name: getattr(info, name) for name in dir(info)
                              if name.startswith("st_")}
                    fields["st_ino"] += 1
                    return SimpleNamespace(**fields)
            return info

        boundary = "lstat" if use_lstat else "stat"
        message = ("source changed during transfer" if use_lstat
                   else "platform alias identity mismatch")
        with patch.object(os, boundary, side_effect=observe), \
                patch.object(os, "fsync", side_effect=sync):
            if fault:
                with self.assertRaisesRegex(wt.WorktreeError, message):
                    self.preserve(source, scratch)
            else:
                self.preserve(source, scratch)
        self.assertEqual(snapshot(), before)
        self.assert_lane_locked()
        self.assertGreater(counts["before"], 0, counts)
        self.assertGreater(counts["eligible"], 0, counts)
        self.assertEqual(counts["faults"], 1 if fault else 0, counts)
        self.assertEqual(counts["syncs"], 1 if late or not (fault or empty) else 0, counts)
        if late:
            self.assertGreater(counts["after"], 0, counts)
        elif fault or empty:
            self.assertEqual(counts["after"], 0, counts)
        if kind == "late-scratch-identity":
            self.assertEqual(counts["after"], 2, counts)
        if empty:
            self.assertEqual(counts["before"], 2, counts)
        if late or (not fault and not empty):
            self.verify_transfer(run)
        else:
            self.assertFalse(self.destination.exists())

    def test_ancestor_samefile_false_refuses_before_destination(self):
        self.boundary_case("ancestor")

    def test_original_samefile_false_refuses_before_destination(self):
        self.boundary_case("original")

    def test_initial_stat_boundary_real_transfer_control(self):
        self.boundary_case("original", fault=False)

    def test_ancestor_stat_boundary_real_transfer_control(self):
        self.boundary_case("ancestor", fault=False)

    def test_late_source_alias_samefile_false_refuses(self):
        self.boundary_case("late-source-alias")

    def test_late_scratch_alias_samefile_false_refuses(self):
        self.boundary_case("late-scratch-alias")

    def test_late_source_alias_real_transfer_control(self):
        self.boundary_case("late-source-alias", fault=False)

    def test_late_scratch_alias_real_transfer_control(self):
        self.boundary_case("late-scratch-alias", fault=False)

    def test_late_canonical_source_lstat_change_refuses(self):
        self.boundary_case("late-source-identity")

    def test_late_canonical_scratch_lstat_change_refuses(self):
        self.boundary_case("late-scratch-identity")

    def test_late_canonical_source_real_transfer_control(self):
        self.boundary_case("late-source-identity", fault=False)

    def test_late_canonical_scratch_real_transfer_control(self):
        self.boundary_case("late-scratch-identity", fault=False)

    def test_true_empty_evidence_alias_recheck_false_refuses(self):
        self.boundary_case("empty-recheck")

    def test_true_empty_evidence_alias_recheck_control(self):
        self.boundary_case("empty-recheck", fault=False)

    def test_actual_source_symlink_refuses_even_same_target(self):
        link = self.base / "source-redirect"
        link.symlink_to(self.lane, target_is_directory=True)
        with self.assertRaisesRegex(wt.WorktreeError, "symlink"):
            self.preserve(link)
        self.assertTrue(link.is_symlink())
        self.assert_lane_locked()
        self.assertFalse(self.destination.exists())

    def test_arbitrary_var_named_ancestor_is_not_platform_alias(self):
        link = self.base / "var"
        link.symlink_to(self.lane.parent, target_is_directory=True)
        source = link / self.lane.name
        self.assertTrue(source.samefile(self.lane))
        with self.assertRaisesRegex(wt.WorktreeError, "symlink"):
            self.preserve(source)
        self.assertTrue(link.is_symlink())
        self.assert_lane_locked()
        self.assertFalse(self.destination.exists())

    def test_platform_alias_does_not_admit_evidence_descendant_redirect(self):
        run = self.run_dir(None)
        outside = self.base / "outside-trace"
        outside.write_bytes(b"outside sentinel")
        (run / "case/trace.zip").symlink_to(outside)
        with self.assertRaisesRegex(wt.WorktreeError, "symlink"):
            self.preserve(self.alias_lane, self.alias_scratch)
        self.assertEqual(outside.read_bytes(), b"outside sentinel")
        self.assertTrue((run / "case/trace.zip").is_symlink())
        self.assert_lane_locked()
        self.assertFalse(self.destination.exists())

    def test_canonical_destination_root_redirect_refuses(self):
        run = self.run_dir(None)
        redirect = self.base / "scratch-redirect"
        redirect.symlink_to(self.scratch, target_is_directory=True)
        with self.assertRaises(wt.WorktreeError):
            self.preserve(scratch=redirect)
        self.assertTrue(redirect.is_symlink())
        self.assertTrue(run.is_dir())
        self.assert_lane_locked()
        self.assertFalse(self.destination.exists())

    def test_platform_alias_destination_redirect_refuses(self):
        run = self.run_dir(None)
        outside = self.base / "foreign-evidence"
        outside.mkdir()
        sentinel = outside / "manifest.json"
        sentinel.write_bytes(b"foreign sentinel")
        self.destination.symlink_to(outside, target_is_directory=True)
        with self.assertRaises(wt.WorktreeError):
            self.preserve(self.alias_lane, self.alias_scratch)
        self.assertEqual(list(outside.iterdir()), [sentinel])
        self.assertEqual(sentinel.read_bytes(), b"foreign sentinel")
        self.assertTrue(self.destination.is_symlink())
        self.assertTrue(run.is_dir())
        self.assert_lane_locked()


if __name__ == "__main__":
    unittest.main()
