"""Tests for the RunDir gate's write profiles and its shell-write rule.

    python3 -B .claude/skills/cascade/rundir_gate_test.py
"""
import json
import os
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import rundir_gate as g  # noqa: E402

REPO = os.path.realpath(g.REPO)
checks = []


def refusal(rel_or_abs, **env):
    p = rel_or_abs if os.path.isabs(rel_or_abs) else os.path.join(REPO, rel_or_abs)
    return g.file_write_refusal(os.path.realpath(p), environ=env)


with tempfile.TemporaryDirectory() as t:
    copy = os.path.realpath(t)
    outside = os.path.join(copy, "..", "verdict.md")

    # LENS: never the live tree; its own copy and scratch are writable.
    checks.append(("lens may not write production code in the live tree",
                   refusal("crates/hylla-mcp/src/lib.rs", CASCADE_GATE_COPY=copy) is not None))
    checks.append(("lens may write inside its own copy",
                   refusal(os.path.join(copy, "crates", "x.rs"), CASCADE_GATE_COPY=copy) is None))
    checks.append(("lens may write its verdict outside the repository",
                   refusal(os.path.realpath(outside), CASCADE_GATE_COPY=copy) is None))
    checks.append(("lens with no copy issued may not write the tree",
                   "none was issued" in (refusal("crates/x.rs") or "")))

    # BUILDER: code yes; records, tooling and git metadata no.
    checks.append(("builder may write production code", refusal("crates/hylla-mcp/src/lib.rs", CASCADE_GATE_PROFILE="builder") is None))
    checks.append(("builder may not write a cascade record",
                   refusal("docs/cascades/37-x/PG.json", CASCADE_GATE_PROFILE="builder") is not None))
    checks.append(("builder may not write the tooling", refusal(".claude/skills/cascade/node.py", CASCADE_GATE_PROFILE="builder") is not None))
    checks.append(("builder may not write git metadata", refusal(".git", CASCADE_GATE_PROFILE="builder") is not None))
    checks.append(("builder may write other docs", refusal("docs/HANDOFF.md", CASCADE_GATE_PROFILE="builder") is None))
    checks.append(("an unknown profile refuses", refusal("/tmp/x", CASCADE_GATE_PROFILE="root") is not None))


def run_gate(payload, **env):
    e = dict(os.environ, **env)
    r = subprocess.run([sys.executable, "-B", str(HERE / "rundir_gate.py")], input=json.dumps(payload),
                       capture_output=True, text=True, env=e)
    return "deny" in r.stdout


node_py = f"python3 -B {REPO}/.claude/skills/cascade/node.py create {REPO}/docs/cascades/x --objective \"a -> b\""
checks.append(("a quoted arrow in a node.py argument is not a redirect",
               not run_gate({"tool_name": "Bash", "tool_input": {"command": node_py}})))
checks.append(("an unquoted redirect is still refused",
               run_gate({"tool_name": "Bash", "tool_input": {"command": "echo x > crates/a.rs"}})))
checks.append(("mutating git is refused for a builder too",
               run_gate({"tool_name": "Bash", "tool_input": {"command": "git commit -m x"}}, CASCADE_GATE_PROFILE="builder")))
checks.append(("a lens Edit into the live tree is refused end to end",
               run_gate({"tool_name": "Edit", "tool_input": {"file_path": f"{REPO}/crates/a.rs"}})))

for name, ok in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}")
ok = all(o for _, o in checks)
print("RESULT:", "PASS" if ok else "FAIL")
raise SystemExit(0 if ok else 1)
