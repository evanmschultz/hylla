"""Exercise agent_audit.py's flag tokenizer and its digest header.

Every case asserts a verdict. A case that only prints is not a test — that is
the exact defect docs/cascades/FORMAT.md records about the node checker.
"""
import importlib.util
import os
import re
import secrets
import subprocess
import sys
import tempfile
from pathlib import Path

# Sibling worktrees run their OWN hook: an absolute path under main/ would make
# every lane grade main's copy instead of the bytes it is changing.
#
# RESOLVED FIRST, as node_test.py:16 and check_nodes_test.py:17 are. This suite
# is EXEMPT in subagent_gate.py, so what it IMPORTS carries that authority: an
# unresolved __file__ points the sibling lookup at whatever sits beside the name
# it was invoked under, and a link's directory is one a write-confined persona
# may create. Resolving pins the import to this file's real directory, which
# holds independently of how the gate spells its exemption.
SELF = Path(__file__).resolve()
HOOK = SELF.with_name("agent_audit.py")

# The child half of the link case below, and it must answer BEFORE the import:
# the whole question is which file the import would reach, and reaching it is
# how the wrong answer executes.
#
# TWO KEYS, and neither half suffices. An ARGV marker alone is persona-reachable
# — arguments after the pinned operand are the persona's to write — and turned
# this exempt suite into an exit-0 no-op that grades nothing. An ENVIRONMENT
# variable alone is whatever the operator happened to export, so a stray
# inherited name would end the run before a case ran. So the parent mints a
# per-run token, delivers it BOTH ways, and the child exits only on equality:
# the environment half is what a persona cannot supply, since the gate refuses
# a `VAR=val` assignment before an exempt script.
CHILD_SENTINEL = "--report-hook-path"
CHILD_KEY_FLAG = "--child-key="
CHILD_KEY_VAR = "AGENT_AUDIT_TEST_CHILD_KEY"
_argv_key = next((a[len(CHILD_KEY_FLAG):] for a in sys.argv[1:]
                  if a.startswith(CHILD_KEY_FLAG)), None)
if (CHILD_SENTINEL in sys.argv[1:] and _argv_key
        and _argv_key == os.environ.get(CHILD_KEY_VAR)):
    print(HOOK)
    raise SystemExit(0)

# The marker-alone case below re-runs this suite, which would re-run that case.
RESPAWN_VAR = "AGENT_AUDIT_TEST_NO_RESPAWN"
# The tally line is the oracle for "the cases ran": one line of hook path is
# what the no-op printed instead.
TALLY = re.compile(r"^\d+/\d+ passed$")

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
    # THE DECLARED COST of not breaking on quoting characters: the segmenter
    # treats `(` as a boundary wherever it sits, so a quoted spelling that runs
    # NO git is flagged. Accepted — a false alarm costs a Read, a missed
    # mutation costs the boundary. A change that starts honouring quotes must
    # revisit this case deliberately rather than delete it as noise.
    ("a QUOTED paren spelling flags though it runs no git — false positive",
     'echo "(git add)"', True),
]

# render_digest reduces the toon by locating `tool_uses_total`. A toon it
# cannot parse must cost tokens, never evidence: the reader gets everything.
#
# THE TOTALS SECTION IS PRESENT AND THE COUNT LINE IS NOT, so the miss is the
# one that actually threatens the digest — a render whose shape is right and
# whose count is absent. A fixture carrying no totals at all would be refused by
# the section walk too, so it could not tell the count lookup apart from it.
NO_TOTALS_TOON = (
    "audit: fixture-agent\n"
    "calls[1]{idx,tool}:\n"
    "  1,Read\n"
    "totals:\n"
    "  file_ops: 1\n"
)

# The SECOND miss, and a different return: the count parses, but no `totals`
# line survives the section walk, so there is nowhere to insert it. Reducing
# anyway would publish exception sections under a count the reader would read as
# theirs.
MISSING_TOTALS_TOON = (
    "audit: fixture-agent\n"
    "calls[1]{idx,tool}:\n"
    "  1,Read\n"
    "tool_uses_total: 1\n"
)

PARSE_MISS_CASES = [
    ("a totals section with no tool_uses_total line comes back whole",
     NO_TOTALS_TOON),
    ("a count with no totals section comes back whole", MISSING_TOTALS_TOON),
]


# --- THE GRAPHIFY-FIRST MANDATE -------------------------------------------
# Zero rows covered this verdict, which is how it survived a persona rename
# enforcing nothing: the sentinel it returned for EVERY agent is the same token
# a genuinely exempt agent earns, so the digest read as a passing check.
#
# The ranging row is the one that stops a recurrence. A roster of today's
# persona names would pass every other row here and fail that one, which is
# exactly the failure the rename produced.
GRAPHIFY_CALL = {"id": "g1", "name": "mcp__graphify__query_graph", "input": {}}
EDIT_CALL = {"id": "e1", "name": "Edit", "input": {"file_path": "x.rs"}}
BASH_CALL = {"id": "b1", "name": "Bash", "input": {"command": "cargo check"}}

GRAPHIFY_CASES = [
    ("a cascade persona that never reached graphify is a violation",
     "cas_rs_build", [BASH_CALL, EDIT_CALL], "FAIL_NO_GRAPHIFY"),
    ("a cascade persona that grounded first passes",
     "cas_rs_build", [GRAPHIFY_CALL, EDIT_CALL], "PASS"),
    ("grounding after substantive work is still late",
     "cas_rs_build", [EDIT_CALL, GRAPHIFY_CALL], "LATE_AFTER_SUBSTANTIVE"),
    # RANGES over the convention: a persona minted later is covered with no
    # edit to the hook.
    ("a persona name no roster could hold is still covered",
     "cas_future_lens", [BASH_CALL], "FAIL_NO_GRAPHIFY"),
    ("the same later persona passes when it grounds",
     "cas_future_lens", [GRAPHIFY_CALL, BASH_CALL], "PASS"),
    # The exemptions, which can only say NO.
    ("a research persona is exempt, not in violation",
     "cas_research", [BASH_CALL], "N/A_NON_PERSONA"),
    ("a retro persona is exempt, not in violation",
     "cas_retro", [BASH_CALL], "N/A_NON_PERSONA"),
    ("a general-purpose agent is not a cascade persona",
     "general-purpose", [BASH_CALL], "N/A_NON_PERSONA"),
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

def _hook_under_a_link():
    """Which agent_audit.py this suite would import when its own path is a link.

    THE SECOND HALF OF THE GATE'S PAIR. subagent_gate.py refuses a linked
    invocation of an exempt script; this holds the property that makes the
    refusal defence in depth rather than the only thing standing there — an
    unresolved __file__ imports the file beside the LINK, and a link's directory
    is one a write-confined persona may create.
    """
    key = secrets.token_hex(16)
    env = dict(os.environ, **{CHILD_KEY_VAR: key})
    with tempfile.TemporaryDirectory() as d:
        link = Path(d) / "linked_suite.py"
        link.symlink_to(SELF)
        (Path(d) / "agent_audit.py").write_text(
            "raise SystemExit('decoy')\n", encoding="utf-8")
        r = subprocess.run([sys.executable, "-B", str(link), CHILD_SENTINEL,
                            CHILD_KEY_FLAG + key],
                           capture_output=True, text=True, env=env)
    got = r.stdout.strip()
    return ("RESOLVED" if got == str(HOOK) else got or "NO-OUTPUT",
            r.stderr.strip())


def _marker_alone_still_runs():
    """The argv marker WITHOUT the parent's per-run key must GRADE, not exit.

    The exempt suites are what a QA persona runs to prove this gate's own bytes,
    so a sentinel a persona can spell is a green no-op wearing the suite's name:
    exit 0, one line of output, not one case run.

    The child would reach this case too, so it carries a respawn guard. Set, the
    case FAILS rather than skipping: the guard is an ordinary variable name that
    can be inherited, and a skip is indistinguishable from the case not being
    here at all.
    """
    if os.environ.get(RESPAWN_VAR):
        return "RESPAWN-GUARD-INHERITED", RESPAWN_VAR
    env = {k: v for k, v in os.environ.items() if k != CHILD_KEY_VAR}
    env[RESPAWN_VAR] = "1"
    r = subprocess.run([sys.executable, "-B", str(SELF), CHILD_SENTINEL],
                       capture_output=True, text=True, env=env)
    lines = [ln.strip() for ln in r.stdout.strip().splitlines()]
    if any(TALLY.match(ln) for ln in lines):
        return "RAN", ""
    return "EXITED-EARLY", r.stdout.strip()[-200:] or r.stderr.strip()[-200:]


def _argv_key_without_env_key_still_runs():
    """An argv key the ENVIRONMENT does not confirm must GRADE, not exit.

    The sibling of `_marker_alone_still_runs`, and the half that case cannot
    reach: it supplies no key at all, so a child exiting on the marker alone
    already reds it. Only a key the persona CAN spell — argv is the persona's to
    write — distinguishes the two-key equality from a marker-plus-any-key exit,
    which is the spelling a green no-op would actually wear.

    Same respawn guard, same reason: set, this FAILS rather than skips.
    """
    if os.environ.get(RESPAWN_VAR):
        return "RESPAWN-GUARD-INHERITED", RESPAWN_VAR
    env = {k: v for k, v in os.environ.items() if k != CHILD_KEY_VAR}
    env[RESPAWN_VAR] = "1"
    r = subprocess.run([sys.executable, "-B", str(SELF), CHILD_SENTINEL,
                        CHILD_KEY_FLAG + "k"],
                       capture_output=True, text=True, env=env)
    lines = [ln.strip() for ln in r.stdout.strip().splitlines()]
    if any(TALLY.match(ln) for ln in lines):
        return "RAN", ""
    return "EXITED-EARLY", r.stdout.strip()[-200:] or r.stderr.strip()[-200:]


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

for label, fixture in PARSE_MISS_CASES:
    got = audit.render_digest(fixture, "fixture-agent")
    ok = got == fixture
    if not ok:
        fails += 1
    print(f"{'ok  ' if ok else 'FAIL'}  [True ] DIGEST: {label}")
    if not ok:
        print(f"        got={got!r}")

for label, agent_type, calls, expected in GRAPHIFY_CASES:
    got = audit.graphify_verdict(calls, agent_type)
    ok = got == expected
    if not ok:
        fails += 1
    print(f"{'ok  ' if ok else 'FAIL'}  [{expected}] GRAPHIFY: {label}")
    if not ok:
        print(f"        got={got} agent_type={agent_type}")

got, detail = _hook_under_a_link()
ok = got == "RESOLVED"
if not ok:
    fails += 1
print(f"{'ok  ' if ok else 'FAIL'}  [RESOLVED] LINK: "
      "invoked through a link, the suite still imports its own hook")
if not ok:
    print(f"        got={got} stderr={detail}")

got, detail = _marker_alone_still_runs()
ok = got == "RAN"
if not ok:
    fails += 1
print(f"{'ok  ' if ok else 'FAIL'}  [RAN     ] SENTINEL: "
      "the argv marker alone runs the cases, it does not exit green")
if not ok:
    print(f"        got={got} detail={detail}")

got, detail = _argv_key_without_env_key_still_runs()
ok = got == "RAN"
if not ok:
    fails += 1
print(f"{'ok  ' if ok else 'FAIL'}  [RAN     ] SENTINEL: "
      "an argv key the environment does not confirm runs the cases")
if not ok:
    print(f"        got={got} detail={detail}")

total = (len(GIT_CASES) + len(DIGEST_CASES) + len(PARSE_MISS_CASES)
         + len(GRAPHIFY_CASES) + 3)
print(f"\n{total - fails}/{total} passed")
sys.exit(1 if fails else 0)
