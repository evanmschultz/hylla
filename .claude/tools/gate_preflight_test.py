"""PR preflight controls without a push, a Cargo process or a repository mutation."""
import importlib.util
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location("gate_land", Path(__file__).with_name("land.py"))
land = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(land)


class GatePreflight(unittest.TestCase):
    def refusal(self, passes, schema=2):
        with tempfile.TemporaryDirectory() as tmp:
            tree, head = "a" * 40, "b" * 40
            folder = Path(tmp) / land.GATE_STAMP_DIR
            folder.mkdir()
            (folder / f"{tree}.json").write_text(json.dumps(
                {"schema": schema, "tree": tree, "passes": passes}))
            def git(args, cwd):
                value = tree if args[1] == "rev-parse" and args[-1].endswith("^{tree}") else tmp
                return subprocess.CompletedProcess(args, 0, value + "\n", "")
            with patch.object(land, "run", side_effect=git):
                return land.gate_pass_refusal(head)

    def test_light_pass_is_not_full_e2e(self):
        self.assertIn("e2e-full", self.refusal([
            {"head": "b" * 40, "gate": "g", "tiers": ["lint", "tests"]}]))

    def test_ordinary_e2e_is_not_full_e2e(self):
        self.assertIn("e2e-full", self.refusal([
            {"head": "b" * 40, "gate": "g", "tiers": ["e2e"]}]))

    def test_full_e2e_requires_exact_head(self):
        self.assertIsNotNone(self.refusal([
            {"head": "c" * 40, "gate": "g", "tiers": ["e2e-full"]}]))

    def test_full_e2e_positive_control(self):
        self.assertIsNone(self.refusal([
            {"head": "b" * 40, "gate": "g", "tiers": ["e2e-full"]}]))

    def test_legacy_stamp_is_refused(self):
        self.assertIsNotNone(self.refusal([
            {"head": "b" * 40, "gate": "g", "tiers": ["e2e-full"]}], schema=1))

    def flakes(self, passes):
        with tempfile.TemporaryDirectory() as tmp:
            tree = "a" * 40
            folder = Path(tmp) / land.GATE_STAMP_DIR
            folder.mkdir()
            (folder / f"{tree}.json").write_text(json.dumps(
                {"schema": 2, "tree": tree, "passes": passes}))
            def git(args, cwd):
                value = tree if args[1] == "rev-parse" and args[-1].endswith("^{tree}") else tmp
                return subprocess.CompletedProcess(args, 0, value + "\n", "")
            with patch.object(land, "run", side_effect=git):
                return land.gate_flakes("b" * 40)

    def test_flakes_come_from_the_exact_head_only(self):
        self.assertEqual(self.flakes([
            {"head": "c" * 40, "tiers": ["e2e-full"], "flakes": ["other head"]},
            {"head": "b" * 40, "tiers": ["e2e-full"], "flakes": ["x", "y"]},
            {"head": "b" * 40, "tiers": ["lint"], "flakes": ["y", "z"]},
            {"head": "b" * 40, "tiers": ["lint"]},
        ]), ["x", "y", "z"])

    def test_a_flake_list_that_cannot_be_read_stops_the_landing(self):
        with self.assertRaises(land.StepFailed):
            self.flakes([{"head": "b" * 40, "flakes": "x"}])
        with self.assertRaises(land.StepFailed):
            self.flakes([{"head": "b" * 40, "flakes": [1]}])

    def test_pr_body_names_every_flake(self):
        plain = land.pr_body(["feat(a): one"], [])
        self.assertEqual(plain, "Landed on local main and checked by the local gate:\n\n"
                                "- feat(a): one")
        body = land.pr_body(["feat(a): one", "fix(b): two"], ["e2e x", "vitest-app y"])
        self.assertTrue(body.startswith(plain))
        self.assertIn("2 load flake(s)", body)
        self.assertIn("- `e2e x`\n- `vitest-app y`", body)

    def test_non_object_record_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp) / land.GATE_STAMP_DIR
            folder.mkdir()
            (folder / f"{'a' * 40}.json").write_text("[]")
            with patch.object(land, "run", side_effect=[
                subprocess.CompletedProcess([], 0, "a" * 40, ""),
                subprocess.CompletedProcess([], 0, tmp, ""),
            ]):
                self.assertIsNotNone(land.gate_pass_refusal("b" * 40))


class RecipeEvidence(unittest.TestCase):
    def test_unmanaged_prebuilt_cannot_mint_full_e2e(self):
        root = Path(__file__).resolve().parents[2]
        recipe = (root / "docs/constitution/gate.md").read_text()
        block = recipe.split("if runs e2e; then", 1)[1].split("\n# LAST,", 1)[0]
        script = ('HYLLA_E2E_PREBUILT_DIR=/unmanaged; GATE_HEAVY=e2e; '
                  'runs() { true; }; step() { exit 99; }; '
                  'if runs e2e; then' + block)
        done = subprocess.run(["bash", "-c", script], capture_output=True, text=True)
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertIn("unmanaged HYLLA_E2E_PREBUILT_DIR", done.stdout)
        self.assertNotIn("e2e-full", done.stdout)

    def test_reused_server_cannot_mint_full_e2e(self):
        root = Path(__file__).resolve().parents[2]
        recipe = (root / "docs/constitution/gate.md").read_text()
        block = recipe.split("if runs e2e; then", 1)[1].split("\n# LAST,", 1)[0]
        script = ('HYLLA_E2E_REUSE_SERVER=1; HYLLA_E2E_PREBUILT_DIR=; '
                  'GATE_HEAVY=e2e; runs() { true; }; step() { exit 99; }; '
                  'if runs e2e; then' + block)
        done = subprocess.run(["bash", "-c", script], capture_output=True, text=True)
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertIn("unmanaged HYLLA_E2E_REUSE_SERVER", done.stdout)
        self.assertNotIn("e2e-full", done.stdout)

    def test_normal_self_started_e2e_mints_full_evidence(self):
        root = Path(__file__).resolve().parents[2]
        recipe = (root / "docs/constitution/gate.md").read_text()
        block = recipe.split("if runs e2e; then", 1)[1].split("\n# LAST,", 1)[0]
        for reuse in ["", "0", "true", "01"]:
            with self.subTest(reuse=reuse):
                script = (f'HYLLA_E2E_REUSE_SERVER="{reuse}"; HYLLA_E2E_PREBUILT_DIR=; '
                          'GATE_HEAVY=e2e; GATE_BACKEND=lane; GATE_RAN=; GATE_FAILURES=; '
                          'runs() { true; }; step() { printf "TIER:%s\\n" "$1"; }; '
                          'if runs e2e; then' + block + '\nprintf "RAN:%s\\n" "$GATE_RAN"')
                done = subprocess.run(["bash", "-c", script], capture_output=True, text=True)
                self.assertEqual(done.returncode, 0, done.stderr)
                self.assertIn("TIER:e2e\n", done.stdout)
                self.assertIn("RAN:e2e-full\n", done.stdout)

    def test_backend_execution_uses_resolved_commit(self):
        root = Path(__file__).resolve().parents[2]
        recipe = (root / "docs/constitution/gate.md").read_text()
        block = recipe.split('GATE_BACKEND="', 1)[1].split('\n# LAST,', 1)[0]
        self.assertNotIn('${GATE_BASE:-origin/main}', block)
        self.assertEqual(block.count('--base "$GATE_BACKEND_COMMIT"'), 3)

    def test_only_successful_requested_full_execution_mints_evidence(self):
        root = Path(__file__).resolve().parents[2]
        recipe = (root / "docs/constitution/gate.md").read_text()
        block = recipe.split("if runs e2e; then", 1)[1].split("\n# LAST,", 1)[0]
        for requested, selected, failed, full in [
            ("e2e", True, False, True), ("all", True, False, True),
            ("e2e", False, False, False), ("e2e", True, True, False),
            ("", True, False, False),
        ]:
            script = (f'GATE_HEAVY={requested}; GATE_BACKEND=lane; GATE_RAN=e2e; '
                      'GATE_FAILURES=""; '
                      f'runs() {{ {"true" if selected else "false"}; }}; '
                      f'step() {{ {"GATE_FAILURES=failed" if failed else ":"}; }}; '
                      'if runs e2e; then' + block + '\nprintf "%s" "$GATE_RAN"')
            done = subprocess.run(["bash", "-c", script], capture_output=True, text=True)
            self.assertEqual(done.returncode, 0, done.stderr)
            self.assertEqual("e2e-full" in done.stdout, full,
                             (requested, selected, failed, done.stdout))


if __name__ == "__main__":
    unittest.main()
