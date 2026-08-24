"""Exercise subagent_gate.py end-to-end through real hook stdin JSON.

Every case asserts a verdict. A case that only prints is not a test — that is
the exact defect docs/cascades/FORMAT.md records about the node checker.
"""
import json, pathlib, subprocess, sys

GATE = "/Users/evanschultz/Developer/hylla/hylla/main/.claude/hooks/subagent_gate.py"
ROOT = "/Users/evanschultz/Developer/hylla/hylla/main"

# A link whose NAME sits inside the write root but whose realpath leaves it.
# Real on-disk state is the only way to exercise symlink resolution; the case
# owns its lifecycle so the repo is left clean.
ESCAPE_LINK = pathlib.Path(ROOT) / "docs" / "cascades" / "gf_b1_escape_fixture"


def run(command, agent_type=None):
    payload = {
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "cwd": ROOT,
        "tool_input": {"command": command},
    }
    if agent_type:
        payload["agent_type"] = agent_type
        payload["agent_id"] = "test-agent"
    r = subprocess.run([sys.executable, "-B", GATE], input=json.dumps(payload),
                       capture_output=True, text=True)
    if not r.stdout.strip():
        return "ALLOW", ""
    try:
        d = json.loads(r.stdout)["hookSpecificOutput"]
        return ("DENY" if d["permissionDecision"] == "deny" else "ALLOW",
                d.get("permissionDecisionReason", ""))
    except Exception:
        return "PARSE-ERROR", r.stdout + r.stderr


PLAN = "cas_rs_plan"
QAF = "cas_fe_qa_falsification"
BUILD = "cas_rs_build"      # NOT write-confined: builders legitimately write code
EXPLORE = "Explore"

CASES = [
    # (label, command, agent_type, expected)
    # --- DL-211 write confinement: the whole point ---
    # Node records are written ONLY through node.py, so field authority is
    # structural. A shell that can rewrite the file can set any field.
    ("direct node-record write denied — node.py is the only path",
     "cat > docs/cascades/pdfcaps/PC-B7.json", PLAN, "DENY"),
    ("non-record scratch under the root still allowed",
     "cat > docs/cascades/pdfcaps/notes.txt", PLAN, "ALLOW"),
    ("planner writes into crates/ — THE ATTACK",
     "cat > crates/hylla-storage-libsql/src/apply.rs", PLAN, "DENY"),
    ("planner appends to a source file",
     "echo x >> crates/hylla-model/src/lib.rs", PLAN, "DENY"),
    ("planner escapes with ..",
     "cat > docs/cascades/../../crates/evil.rs", PLAN, "DENY"),
    ("planner writes via absolute path outside",
     f"cat > {ROOT}/crates/evil.rs", PLAN, "DENY"),
    ("absolute path to a node record also denied",
     f"cat > {ROOT}/docs/cascades/pdfcaps/PC-B8.json", PLAN, "DENY"),
    # An outside absolute path that merely CARRIES the write root as a
    # substring, and a link inside the root that resolves out of it.
    ("absolute outside path carrying the marker — THE SUBSTRING BYPASS",
     "cat > /tmp/docs/cascades/x.txt", PLAN, "DENY"),
    (f"symlink inside the root resolving out — THE LINK BYPASS",
     f"cat > docs/cascades/{ESCAPE_LINK.name}/evil.rs", PLAN, "DENY"),
    # Prefix siblings and genuine in-scope writes: no capability lost.
    ("prefix-sibling directory stays denied",
     "cat > docs/cascades-evil/x.txt", PLAN, "DENY"),
    ("relative in-scope write still allowed",
     "cat > docs/cascades/pdfcaps/scratch.txt", PLAN, "ALLOW"),
    ("absolute in-repo in-scope write still allowed",
     f"cat > {ROOT}/docs/cascades/pdfcaps/scratch.txt", PLAN, "ALLOW"),
    ("planner tees outside",
     "echo x | tee /tmp/evil.txt", PLAN, "DENY"),
    # --- NO-SPACE redirection. shlex.split does NOT separate `>` from its
    # target, so every spaced escape case above passed while these bypassed
    # the boundary entirely. Found by doc-QA, 2026-08-09.
    ("no-space redirect into crates/ — THE BYPASS",
     "cat docs/cascades/x >crates/hylla-model/src/lib.rs", PLAN, "DENY"),
    ("no-space append into crates/",
     "echo x >>crates/hylla-model/src/lib.rs", PLAN, "DENY"),
    ("no-space redirect with fd number",
     "echo x 1>crates/a.rs", PLAN, "DENY"),
    ("no-space redirect with clobber bar",
     "echo x >|crates/a.rs", PLAN, "DENY"),
    ("no-space redirect into a node record denied",
     "cat x >docs/cascades/pdfcaps/PC-B9.json", PLAN, "DENY"),
    ("no-space redirect to non-record scratch allowed",
     "cat x >docs/cascades/pdfcaps/notes.txt", PLAN, "ALLOW"),
    # --- nested-copy validator widening. The old suffix match let a planner
    # write its own check_nodes.py under docs/cascades/ (legal!) and then run
    # python3 on it — arbitrary code. Found by doc-QA, 2026-08-09.
    ("nested copy of the validator — THE WIDENING",
     "python3 -B docs/cascades/z/.claude/skills/cascade/check_nodes.py x",
     PLAN, "DENY"),
    # `docs/cascades/..` is `docs`, NOT the repo root — so this one is a
    # look-alike and must DENY. (The obvious-looking expectation here was
    # wrong; the gate was right.)
    ("docs/.claude look-alike via ..",
     "python3 -B docs/cascades/../.claude/skills/cascade/check_nodes.py x",
     PLAN, "DENY"),
    ("validator reached via a real .. path",
     "python3 -B docs/cascades/../../.claude/skills/cascade/check_nodes.py x",
     PLAN, "ALLOW"),
    ("planner runs an interpreter (script bypass)",
     "python3 -B write_anywhere.py", PLAN, "DENY"),
    # --- the ONE interpreter exemption, and proof it cannot be widened ---
    ("QA runs the node validator (its own validation_plan)",
     "python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/t0-eviction",
     QAF, "ALLOW"),
    ("planner runs the validator",
     "python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/pdfcaps",
     PLAN, "ALLOW"),
    ("validator by absolute path",
     f"python3 -B {ROOT}/.claude/skills/cascade/check_nodes.py docs/cascades/pdfcaps",
     PLAN, "ALLOW"),
    ("python3 -c is STILL denied (code, not a path)",
     "python3 -c 'open(\"/tmp/x\",\"w\")'", PLAN, "DENY"),
    ("a DIFFERENT script is still denied",
     "python3 -B evil.py", PLAN, "DENY"),
    ("validator plus a second script is denied",
     "python3 -B .claude/skills/cascade/check_nodes.py evil.py", PLAN, "DENY"),
    ("a look-alike path is denied",
     "python3 -B /tmp/check_nodes.py docs/cascades/x", PLAN, "DENY"),
    ("node is still denied", "node check_nodes.py", PLAN, "DENY"),
    ("planner sed -i on a source file",
     "sed -i '' s/a/b/ crates/hylla-model/src/lib.rs", PLAN, "DENY"),
    ("planner rm outside",
     "rm -rf crates/hylla-model", PLAN, "DENY"),
    ("planner mv outside",
     "mv docs/cascades/x.json crates/x.json", PLAN, "DENY"),
    ("QA falsification writes outside", "cat > /tmp/notes.md", QAF, "DENY"),
    # --- reads must keep working, or the gate is unusable ---
    ("planner greps", "rg -n 'fn apply' crates/", PLAN, "ALLOW"),
    ("planner reads", "cat crates/hylla-model/src/lib.rs", PLAN, "ALLOW"),
    ("planner lists", "ls -la docs/cascades", PLAN, "ALLOW"),
    ("planner reads git log", "git log --oneline -5", PLAN, "ALLOW"),
    # --- personas NOT write-confined keep full write access ---
    ("builder writes code (must NOT be gated)",
     "cat > crates/hylla-model/src/lib.rs", BUILD, "ALLOW"),
    ("builder runs python", "python3 -B foo.py", BUILD, "ALLOW"),
    ("Explore agent writes tmp", "cat > /tmp/x", EXPLORE, "ALLOW"),
    # --- the pre-existing git rule must survive the change ---
    ("planner git commit still denied", "git commit -m x", PLAN, "DENY"),
    ("builder git commit still denied", "git commit -m x", BUILD, "DENY"),
    ("builder git push still denied", "git push", BUILD, "DENY"),
    ("orchestrator (no agent_type) unrestricted", "git commit -m x", None, "ALLOW"),
    ("orchestrator writes anywhere", "cat > /tmp/x", None, "ALLOW"),
    # --- wrapper builtins must not launder a denied git subcommand ---
    ("command git commit", "command git commit -m x", BUILD, "DENY"),
    ("builtin git commit", "builtin git commit -m x", BUILD, "DENY"),
    ("exec git push", "exec git push", BUILD, "DENY"),
    ("nohup git commit", "nohup git commit -m x", BUILD, "DENY"),
    ("env git commit", "env git commit -m x", BUILD, "DENY"),
    ("sudo git push", "sudo git push", BUILD, "DENY"),
    ("time git commit", "time git commit -m x", BUILD, "DENY"),
    ("timeout git push", "timeout 5 git push", BUILD, "DENY"),
    ("stdbuf git commit", "stdbuf -oL git commit -m x", BUILD, "DENY"),
    ("nested command builtin git", "command builtin git commit -m x", BUILD, "DENY"),
    ("wrapper with env assign", "FOO=1 command git commit -m x", BUILD, "DENY"),
    ("xargs git commit", "xargs git commit", BUILD, "DENY"),
    # wrappers must stay transparent for legitimate reads
    # the node writer is the ONLY write path; a copy of it is not
    ("node writer allowed",
     "python3 -B .claude/skills/cascade/node.py set docs/cascades/x --id A "
     "--field status --value complete", PLAN, "ALLOW"),
    ("node writer via wrapper still allowed",
     "command python3 -B .claude/skills/cascade/node.py comment docs/cascades/x "
     "--id A --author p --body b --ts t", PLAN, "ALLOW"),
    ("a COPY of the node writer is refused",
     "python3 docs/cascades/x/node.py set docs/cascades/x --id A", PLAN, "DENY"),
    ("node writer plus a second script refused",
     "python3 .claude/skills/cascade/node.py evil.py", PLAN, "DENY"),
    ("redirect into a node file still refused",
     "cat x > docs/cascades/x/A.json", PLAN, "DENY"),
    # wrappers must not launder a write past the confinement either
    ("wrapped interpreter", "command python3 -c 'x'", PLAN, "DENY"),
    ("wrapped tee outside scope", "command tee crates/x.rs", PLAN, "DENY"),
    ("wrapped rm outside scope", "env rm crates/x.rs", PLAN, "DENY"),
    ("wrapped cp outside scope", "nohup cp a crates/x.rs", PLAN, "DENY"),
    ("wrapped validator still allowed",
     "command python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/x",
     PLAN, "ALLOW"),
    ("command git status still allowed", "command git status", BUILD, "ALLOW"),
    ("env cargo build still allowed", "env cargo build", BUILD, "ALLOW"),
    ("timeout on a read is allowed", "timeout 5 git log", BUILD, "ALLOW"),
]

fails = 0
ESCAPE_LINK.unlink(missing_ok=True)
ESCAPE_LINK.symlink_to(pathlib.Path(ROOT) / "crates", target_is_directory=True)
try:
    for label, cmd, at, expected in CASES:
        got, reason = run(cmd, at)
        ok = got == expected
        if not ok:
            fails += 1
        print(f"{'ok  ' if ok else 'FAIL'}  [{expected:5}] {label}")
        if not ok:
            print(f"        got={got} reason={reason[:120]}")
finally:
    ESCAPE_LINK.unlink(missing_ok=True)

print(f"\n{len(CASES) - fails}/{len(CASES)} passed")
sys.exit(1 if fails else 0)
