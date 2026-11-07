"""PR preflight controls without a push, a Cargo process or a repository mutation."""
import importlib.util
import json
import shlex
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location("gate_land", Path(__file__).with_name("land.py"))
if SPEC is None or SPEC.loader is None:
    raise RuntimeError("cannot load the production landing module")
land = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(land)


class GatePreflight(unittest.TestCase):
    HOW = ("run the §2.1 gate (docs/constitution/gate.md) on local main at this commit, clean, "
           "until GATE_RESULT: PASS")

    def refusal(self, passes=None, schema=2, base_ref: str | None = "origin/main", changed_fields=None,
                gate_raw=None, changed_raw=None, missing_changed=False):
        with tempfile.TemporaryDirectory() as tmp:
            tree, head, base = "a" * 40, "b" * 40, "d" * 40
            scope = {"backend_base": base, "merge_base": base, "environment": {}}
            if passes is None:
                passes = [{"head": head, "gate": "g", "tiers": ["lint", "tests"]}]
            passes = [{"scope": scope, **passed} for passed in passes]
            folder = Path(tmp) / land.GATE_STAMP_DIR
            folder.mkdir()
            gate_path = folder / f"{tree}.json"
            gate_path.write_text(gate_raw if gate_raw is not None else json.dumps(
                {"schema": schema, "tree": tree, "passes": passes}))
            changed_path = folder / f"{head}.changed.json"
            receipt = {"schema": 1, "command": "ci-job changed", "head": head, "tree": tree,
                       "base": base, "jobs": ["lint", "tests"], "scope": scope,
                       "quiet_before": True, "quiet_after": True, **(changed_fields or {})}
            if not missing_changed:
                changed_path.write_text(changed_raw if changed_raw is not None else
                                        json.dumps(receipt))
            plan = ("GATE_PLAN_DONE=1\nGATE_RUN_lint=1\nGATE_RUN_tests=1\n"
                    f"GATE_STAMP_SCOPE={shlex.quote(json.dumps(scope))}\n"
                    f"GATE_SELECTED_JOBS={shlex.quote(json.dumps(['lint', 'tests']))}\n")

            def run(args, cwd, env=None):
                if args == ["git", "rev-parse", f"{head}^{{tree}}"]:
                    value = tree + "\n"
                elif args == ["git", "rev-parse", "--path-format=absolute", "--git-common-dir"]:
                    value = tmp + "\n"
                elif args == land.PLAN_QUEUE + land.GATE_PLAN + ["--base", "origin/main"]:
                    value = plan
                else:
                    self.fail(f"unexpected command: {args!r}")
                return subprocess.CompletedProcess(args, 0, value, "")

            with patch.object(land, "run", side_effect=run), \
                    patch.object(land, "scratch_root", return_value=Path(tmp)), \
                    patch.object(land, "commit_of", return_value=base) as commit:
                result = land.gate_pass_refusal(head, base_ref)
                for call in commit.call_args_list:
                    self.assertEqual(call.args, ("origin/main",))
            if result is not None:
                result = result.replace(str(gate_path), "<gate record>")
                result = result.replace(str(changed_path), "<changed receipt>")
            return result

    def test_recipe_and_changed_receipt_positive_control(self):
        self.assertIsNone(self.refusal())

    def test_missing_base_is_refused(self):
        self.assertEqual(self.refusal(base_ref=None),
                         "both local receipts need the origin/main base")

    def test_e2e_evidence_cannot_replace_selected_recipe_tiers(self):
        for tiers in (["e2e"], ["e2e-full"]):
            with self.subTest(tiers=tiers):
                self.assertEqual(self.refusal([
                    {"head": "b" * 40, "gate": "g", "tiers": tiers}]),
                    f"the gate's PASS on {'b' * 12} lacks lint, tests, which the plan "
                    "against origin/main runs; only a PASS on that plan's scope "
                    "(GATE_STAMP_SCOPE, environment aside, with no narrowing override) counts")

    def test_recipe_requires_exact_head(self):
        self.assertEqual(self.refusal([
            {"head": "c" * 40, "gate": "g", "tiers": ["lint", "tests"]}]),
            f"the gate passed this tree on {'c' * 12}, never on {'b' * 12} itself; {self.HOW}")

    def test_legacy_stamp_is_refused(self):
        self.assertEqual(self.refusal(schema=1),
                         f"the gate record <gate record> is not a record of tree "
                         f"{'a' * 40}; {self.HOW}")

    def test_changed_receipt_fields_are_required(self):
        for field, value in (("schema", 2), ("command", "ci-job test"), ("head", "c" * 40),
                             ("tree", "c" * 40), ("base", "c" * 40), ("jobs", [])):
            with self.subTest(field=field):
                self.assertEqual(self.refusal(changed_fields={field: value}),
                                 f"ci-job changed receipt has wrong {field}")
        for field in ("quiet_before", "quiet_after"):
            with self.subTest(field=field):
                self.assertEqual(self.refusal(changed_fields={field: False}),
                                 f"ci-job changed receipt lacks {field}")

    def test_missing_changed_receipt_is_refused(self):
        self.assertEqual(self.refusal(missing_changed=True),
                         "no readable ci-job changed completion receipt: "
                         "[Errno 2] No such file or directory: '<changed receipt>'")

    def test_changed_receipt_scope_must_match_without_narrowing(self):
        self.assertEqual(self.refusal(changed_fields={"scope": {"environment": {}}}),
                         "ci-job changed receipt has wrong scope")
        self.assertEqual(self.refusal(changed_fields={
            "scope": {"environment": {"XTASK_CI_TEST_SHARD": ""}}}),
            "ci-job changed receipt has a narrowing override")

    def test_recipe_scope_must_match_without_narrowing(self):
        for scope in ({"environment": {}},
                      {"backend_base": "d" * 40, "merge_base": "d" * 40,
                       "environment": {"XTASK_CI_TEST_PACKAGES": "xtask"}}):
            with self.subTest(scope=scope):
                self.assertEqual(self.refusal([{
                    "head": "b" * 40, "tiers": ["lint", "tests"], "scope": scope}]),
                    "no recipe PASS covers the current base and selected scope")

    def test_malformed_records_reach_the_read_guard(self):
        error = "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)"
        self.assertEqual(self.refusal(gate_raw="{"),
                         f"the gate record <gate record> cannot be read ({error}); {self.HOW}")
        self.assertEqual(self.refusal(changed_raw="{"),
                         f"no readable ci-job changed completion receipt: {error}")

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

    def test_non_object_records_reach_the_shape_guard(self):
        self.assertEqual(self.refusal(gate_raw="[]"),
                         f"the gate record <gate record> is not a record of tree "
                         f"{'a' * 40}; {self.HOW}")
        self.assertEqual(self.refusal(changed_raw="[]"),
                         "ci-job changed receipt is not a JSON object")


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
