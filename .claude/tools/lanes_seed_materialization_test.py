"""Seed publication runs real orchestration; only external build tools are substituted."""

import os
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import patch

TOOLS = Path(__file__).resolve().parent
sys.path.insert(0, str(TOOLS))
import lanes_test as fixture  # noqa: E402

lanes = fixture.lanes


class SeedMaterialization(unittest.TestCase):
    def setUp(self):
        self.calls = []
        self.failure = None
        self.mutate = None
        self.real_run = subprocess.run
        self.tools = patch.object(subprocess, "run", side_effect=self.external_tool)
        self.tools.start()
        self.addCleanup(self.tools.stop)
        self.steps = patch.object(lanes, "STEPS", fixture.DECLARED_STEPS)
        self.steps.start()
        self.addCleanup(self.steps.stop)
        self.repo, self.root = fixture.make_case("seed-materialization")
        self.calls.clear()

    def external_tool(self, argv, *args, **kwargs):
        tool = os.path.basename(os.fspath(argv[0]))
        if tool not in {"cargo", "rustc", "pnpm"}:
            return self.real_run(argv, *args, **kwargs)
        cwd = Path(kwargs["cwd"])
        self.calls.append(list(argv))
        if tool == "rustc":
            return subprocess.CompletedProcess(argv, 0, "rustc seed-fixture\nhost: fixture\n", "")
        if argv[1:2] == ["generate-lockfile"]:
            (cwd / "Cargo.lock").write_text("version = 4\n", encoding="utf-8")
            return subprocess.CompletedProcess(argv, 0, "", "")
        lint = "clippy" in argv or "lint" in argv
        if lint:
            return subprocess.CompletedProcess(argv, 87, "", "seed lint poison control")
        if self.failure:
            return subprocess.CompletedProcess(argv, 86, "", "seed compile failure control")
        if self.mutate:
            mutation, self.mutate = self.mutate, None
            path = cwd / mutation
            path.write_text(path.read_text(encoding="utf-8") + "\n# changed by compiler\n",
                            encoding="utf-8")
        target = Path(kwargs["env"]["CARGO_TARGET_DIR"])
        (target / "compiled-control").write_text("compiled\n", encoding="utf-8")
        return subprocess.CompletedProcess(argv, 0, "", "")

    def publish_control(self):
        # A compile-only subset establishes a complete previous generation even before the fix.
        lanes.refresh(self.repo, ["workspace"], self.root, steps={"cli"})
        seed = Path(lanes.seed_path(self.root, "workspace"))
        self.assertTrue(lanes._valid_generation(lanes.read_stamp(seed)))
        self.assertEqual(lanes.seed_status(self.root, "workspace", self.repo)[0], "fresh")
        return seed

    def snapshot(self, seed):
        return {str(path.relative_to(seed)): path.read_bytes()
                for path in seed.rglob("*") if path.is_file()}

    def assert_previous_preserved(self, seed, before):
        self.assertEqual(self.snapshot(seed), before)
        self.assertEqual(lanes.seed_status(self.root, "workspace", self.repo)[0], "fresh")
        leftovers = [p.name for p in seed.parent.iterdir()
                     if p.name.startswith(("build-", "old-", "src-"))]
        self.assertEqual(leftovers, [])
        self.assertNotIn("src-", fixture.git("worktree", "list", cwd=self.repo))

    def test_default_materialization_publishes_without_lint(self):
        seed = self.publish_control()
        (seed / "previous-only").write_text("old generation\n", encoding="utf-8")
        self.calls.clear()
        lanes.refresh(self.repo, ["workspace"], self.root)
        self.assertFalse((seed / "previous-only").exists())
        self.assertTrue((seed / "compiled-control").is_file())
        self.assertEqual(lanes.seed_status(self.root, "workspace", self.repo)[0], "fresh")
        self.assertTrue(any(a[1:2] == ["build"] for a in self.calls), self.calls)
        self.assertFalse(any("clippy" in a or "lint" in a for a in self.calls), self.calls)
        stamp = lanes.read_stamp(seed)
        self.assertNotIn("clippy", stamp["steps"])
        self.assertEqual(set(stamp["step_inputs_sha256"]), set(stamp["steps"]))
        for name, argv in lanes.STEPS["workspace"]:
            if name in stamp["steps"]:
                self.assertEqual(stamp["step_inputs_sha256"][name],
                                 lanes.step_input_shas("workspace", argv))

    def test_compile_failure_preserves_previous_seed(self):
        seed = self.publish_control()
        before = self.snapshot(seed)
        self.calls.clear()
        self.failure = True
        with self.assertRaisesRegex(lanes.LaneError, "seed compile failure control"):
            lanes.refresh(self.repo, ["workspace"], self.root)
        self.assertTrue(any(a[1:2] == ["build"] for a in self.calls), self.calls)
        self.assert_previous_preserved(seed, before)

    def test_changed_materialized_input_refuses_publication(self):
        for relative in ("util/src/lib.rs", "Cargo.lock"):
            with self.subTest(relative=relative):
                seed = self.publish_control()
                before = self.snapshot(seed)
                self.calls.clear()
                self.mutate = relative
                # Avoid lint poison so the failure must name the changed input, not clippy.
                with self.assertRaises(lanes.LaneError) as caught:
                    lanes.refresh(self.repo, ["workspace"], self.root, steps={"cli"})
                self.assertIn(relative, str(caught.exception))
                self.assertTrue(any(a[1:2] == ["build"] for a in self.calls), self.calls)
                self.assert_previous_preserved(seed, before)

    def test_lane_gate_still_requires_clippy(self):
        argv = fixture.gate_step_argv("clippy")
        self.assertIsNotNone(argv)
        self.assertEqual(argv[:2], ["cargo", "clippy"])
        for flag in ("--workspace", "--all-targets", "--all-features"):
            self.assertIn(flag, argv)
        self.assertEqual(argv[argv.index("--"):], ["--", "-D", "warnings"])

    def test_seed_check_matches_gate_lint_compile_selection(self):
        workspace_lint = fixture.gate_step_argv("clippy")
        self.assertIsNotNone(workspace_lint)
        workspace_check = ["cargo", "check", "--locked", *workspace_lint[2:workspace_lint.index("--")]]
        for set_name, expected in (
                ("workspace", workspace_check),
                ("tauri", ["cargo", "check", "--locked", "--all-targets"]),
                ("mobile", ["cargo", "check", "--locked", "--all-targets"])):
            with self.subTest(set_name=set_name):
                self.assertIn(expected, [argv for _, argv in fixture.DECLARED_STEPS[set_name]])

    def test_all_declared_seed_sets_exclude_lint(self):
        for set_name, steps in fixture.DECLARED_STEPS.items():
            with self.subTest(set_name=set_name):
                self.assertTrue(steps)
                self.assertFalse([(name, argv) for name, argv in steps
                                  if name in {"clippy", "lint"}
                                  or "clippy" in argv or "lint" in argv])


if __name__ == "__main__":
    unittest.main()
