"""Exercise agent_audit.py's flag tokenizer and its digest header.

Every case asserts a verdict. A case that only prints is not a test — that is
the exact defect docs/cascades/FORMAT.md records about the node checker.
"""
import importlib.util, sys

HOOK = "/Users/evanschultz/Developer/hylla/hylla/main/.claude/hooks/agent_audit.py"

_spec = importlib.util.spec_from_file_location("agent_audit", HOOK)
audit = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(audit)


# --- THE FLAG'S WORD BOUNDARIES -------------------------------------------
# The two glued spellings are EXECUTED history, not hypotheses: both ran past
# subagent_gate.py and both landed in .claude/agent-audits/ carrying no
# git_mut flag. The controls are what stops the fix being "flag everything":
# a detector that cries wolf is one the reader learns to skip.
GIT_CASES = [
    ("case arm, paren glued to git — THE EXECUTED BYPASS",
     "case x in x)git apply --check /dev/null;; esac", True),
    ("subshell, paren glued to git — THE EXECUTED BYPASS",
     "if true;then(git apply --check /dev/null);fi", True),
    ("the spaced spelling of the same command stays flagged",
     "git apply --check /dev/null", True),
    ("a spaced non-git command stays unflagged",
     "rg -n 'git apply' .claude/hooks", False),
    # The pre-existing spaced controls: no existing fixture changes verdict.
    ("spaced git commit stays flagged", "git commit -m x", True),
    ("spaced git push stays flagged", "git push", True),
    ("git commit behind a semicolon stays flagged",
     "cargo check -p hylla-model; git commit -m x", True),
    ("git read stays unflagged", "git status --short", False),
    ("a mutating verb as a PATH is still a read",
     "git diff crates/hylla-gdd/src/restore.rs", False),
    ("git log stays unflagged", "git log --oneline -5", False),
    # The new break characters must not invent a git command out of data.
    ("a redirection target named git is not a git call",
     "printf x > /tmp/git", False),
    ("git branch without a delete flag is a read",
     "git branch --list", False),
    ("git branch -d stays flagged", "git branch -d topic", True),
]


def _toon(calls):
    """One rendered audit over a synthetic stream — no transcript on disk.

    render_toon is the digest's only input, so feeding it directly is what
    makes the empty-stream case expressible at all: an ASYNC launch renders
    over a transcript that has no rows yet.
    """
    return audit.render_toon("PostToolUse", "fixture-agent",
                             {"agentType": "cas_rs_build", "description": "d"},
                             calls, {}, None)


ONE_CALL = [{"id": "t1", "name": "Read", "input": {"file_path": "HYLLA.md"}}]

DIGEST_CASES = [
    # (label, calls, header_expected, tool_uses_total line)
    ("zero calls: the digest declares the empty stream",
     [], True, "  tool_uses_total: 0"),
    ("one call: no empty-stream header, and the count is carried",
     ONE_CALL, False, "  tool_uses_total: 1"),
]

fails = 0

for label, cmd, expected in GIT_CASES:
    got = audit.git_mutates(cmd)
    ok = got == expected
    if not ok:
        fails += 1
    print(f"{'ok  ' if ok else 'FAIL'}  [{str(expected):5}] GIT_MUT: {label}")
    if not ok:
        print(f"        got={got} cmd={cmd}")

for label, calls, header_expected, total_line in DIGEST_CASES:
    digest = audit.render_digest(_toon(calls), "fixture-agent")
    lines = digest.splitlines()
    # The header is the oracle, not merely "some header": the ordinary digest
    # header would satisfy a bare is-not-empty check while saying the opposite.
    has_header = bool(lines) and lines[0] == audit.EMPTY_STREAM_HEADER
    ok = has_header == header_expected and total_line in lines
    if not ok:
        fails += 1
    print(f"{'ok  ' if ok else 'FAIL'}  [{str(header_expected):5}] DIGEST: {label}")
    if not ok:
        print(f"        header={has_header} first_line={lines[:1]}")
        print(f"        want_line={total_line!r} lines={lines}")

total = len(GIT_CASES) + len(DIGEST_CASES)
print(f"\n{total - fails}/{total} passed")
sys.exit(1 if fails else 0)
