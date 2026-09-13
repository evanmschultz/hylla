"""Tests for the supervisor's crate-conflict admission — CLAUDE.md §3's named serializer.

The NEGATIVE controls carry the weight here. A guard that defers everything satisfies the rule
and destroys the wide parallelism the same constitution demands, so "disjoint crates run wide"
and "two mutators not serialized" are what keep this honest.

    python3 -B .claude/skills/cascade/supervise_test.py
"""
import pathlib, sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from supervise import suite_crates, mutated_crates, crate_conflict, ALL_CRATES, Job  # noqa: E402


class FakeProc:
    def poll(self):
        return None


def job(node, mutates=(), runs=()):
    return Job("x", node, "sol", FakeProc(), None, None, mutates=mutates, runs=runs)


builder = {"kind": "build", "crates": ["hylla-model"],
           "validation_plan": ["cargo nextest run -p hylla-model"]}
lens_target = {"kind": "build", "crates": ["hylla-model"],
               "validation_plan": ["cargo nextest run -p hylla-model"]}
other = {"kind": "build", "crates": ["hylla-search"],
         "validation_plan": ["cargo nextest run -p hylla-search"]}
ws = {"kind": "build", "crates": ["hylla-cli"],
      "validation_plan": ["cargo xtask ci"]}

checks = []

# Parsing
checks.append(("suite_crates -p", suite_crates(builder) == {"hylla-model"}))
checks.append(("suite_crates workspace", suite_crates(ws) == {ALL_CRATES}))
checks.append(("mutated build", mutated_crates(builder) == {"hylla-model"}))
checks.append(("mutated non-build", mutated_crates({"kind": "plan", "crates": ["x"]}) == set()))

# NEGATIVE CONTROL: different crates must NOT be serialized.
checks.append(("disjoint crates run wide",
               crate_conflict({"hylla-model"}, suite_crates(builder),
                              [job("B", runs=suite_crates(other))]) is None))

# FIRING: a builder mutating hylla-model while a lens RUNS hylla-model's suite.
hit = crate_conflict(mutated_crates(builder), suite_crates(builder),
                     [job("LENS", runs=suite_crates(lens_target))])
checks.append(("builder vs running suite DEFERS", hit is not None and hit.node == "LENS"))

# FIRING, other direction: a lens wanting to run while a builder mutates that crate.
hit2 = crate_conflict(set(), suite_crates(lens_target),
                      [job("BUILDER", mutates={"hylla-model"})])
checks.append(("lens vs mutating builder DEFERS", hit2 is not None and hit2.node == "BUILDER"))

# Workspace run conflicts with ANY mutator.
hit3 = crate_conflict(set(), {ALL_CRATES}, [job("BUILDER", mutates={"hylla-search"})])
checks.append(("workspace run vs any mutator DEFERS", hit3 is not None))

# Two MUTATORS on one crate are left alone — the seal's file rule owns that.
checks.append(("two mutators not serialized",
               crate_conflict({"hylla-model"}, set(), [job("B", mutates={"hylla-model"})]) is None))

for name, ok in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}")
ok = all(o for _, o in checks)
print("RESULT:", "PASS" if ok else "FAIL")
# EXIT NON-ZERO ON FAIL. A suite that prints FAIL and exits 0 reads as green to every runner.
raise SystemExit(0 if ok else 1)
