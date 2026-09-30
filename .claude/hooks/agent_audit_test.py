"""Exercise agent_audit.py's flag tokenizer, digest header and graphify verdict.

Every case asserts a verdict. A case that only prints is not a test.
"""
import importlib.util
import sys
from pathlib import Path

# Sibling worktrees run their OWN hook: an absolute path under main/ would make
# every lane grade main's copy instead of the bytes it is changing. Resolved, so
# a link to this suite still grades the hook beside the real file.
SELF = Path(__file__).resolve()
HOOK = SELF.with_name("agent_audit.py")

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
# Keyed on the stream, never on the agent-type name: a name-keyed verdict reads
# N/A for every agent whose name it does not know, and N/A reads as a pass.
# Every agent that touches the repository owes it.
GRAPHIFY_CALL = {"id": "g1", "name": "mcp__graphify__query_graph", "input": {}}
EDIT_CALL = {"id": "e1", "name": "Edit", "input": {"file_path": "x.rs"}}
BASH_CALL = {"id": "b1", "name": "Bash", "input": {"command": "cargo check"}}
READ_CALL = {"id": "r1", "name": "Read", "input": {"file_path": "HYLLA.md"}}
WEB_CALL = {"id": "w1", "name": "WebSearch", "input": {"query": "x"}}
MAIN = "/Users/evanschultz/Developer/hylla/hylla/main"
LANE = "/Users/evanschultz/Developer/hylla/hylla/lanes/wt-x"


def _cli(command, cwd=MAIN):
    return {"id": "c1", "name": "Bash", "input": {"command": command}, "cwd": cwd}


GRAPHIFY_CASES = [
    ("an agent that never reached graphify is a violation",
     [BASH_CALL, EDIT_CALL], "FAIL_NO_GRAPHIFY"),
    ("an agent that grounded first passes", [GRAPHIFY_CALL, EDIT_CALL], "PASS"),
    ("grounding after substantive work is still late",
     [EDIT_CALL, GRAPHIFY_CALL], "LATE_AFTER_SUBSTANTIVE"),
    ("reading the repository without graphify is still a violation",
     [READ_CALL], "FAIL_NO_GRAPHIFY"),
    ("a CLI graphify call counts as grounding",
     [_cli("graphify query \"x\""), EDIT_CALL], "PASS"),
    # The only N/A left, and it is earned by the stream, never by a name.
    ("an agent that never touched the repository owes nothing",
     [WEB_CALL], "N/A_NO_REPO_WORK"),
    ("an agent with no calls owes nothing", [], "N/A_NO_REPO_WORK"),
]

# Which graph each graphify call read. A lane agent that queries from main/ is
# grounded in a graph that cannot see its own edits, so the audit names it.
GRAPH_CASES = [
    ("the MCP server's graph is labelled, not guessed",
     [GRAPHIFY_CALL], ["mcp"]),
    ("a CLI call from main reads main's graph",
     [_cli("graphify query \"x\"")], ["main"]),
    ("a CLI call after cd into a lane reads the lane's graph",
     [_cli(f"cd {LANE} && graphify query \"x\"")], ["lane:wt-x"]),
    ("a CLI call whose record cwd is the lane reads the lane's graph",
     [_cli("graphify explain x", cwd=LANE)], ["lane:wt-x"]),
    ("a cd AFTER the graphify word does not move it",
     [_cli(f"graphify query \"x\" && cd {LANE}")], ["main"]),
    ("both graphs are reported, first use first",
     [_cli(f"cd {LANE} && graphify query x"), GRAPHIFY_CALL,
      _cli("graphify query y")], ["lane:wt-x", "mcp", "main"]),
    ("no graphify call reports none", [EDIT_CALL], []),
]


def _toon(calls):
    """One rendered audit over a synthetic stream — no transcript on disk.

    render_toon is the digest's only input, so feeding it directly is what
    makes the empty-stream case expressible at all: an ASYNC launch renders
    over a transcript that has no rows yet.
    """
    return audit.render_toon("PostToolUse", "fixture-agent",
                             {"agentType": "general-purpose", "description": "d"},
                             calls, {}, None)


ONE_CALL = [{"id": "t1", "name": "Read", "input": {"file_path": "HYLLA.md"}}]

DIGEST_CASES = [
    # (label, calls, header_expected, a line the digest must carry)
    ("zero calls: the digest declares the empty stream",
     [], True, "  tool_uses_total: 0"),
    ("one call: no empty-stream header, and the count is carried",
     ONE_CALL, False, "  tool_uses_total: 1"),
    # The verdict rides inline: an ungrounded agent is visible without a Read.
    ("the digest carries the graphify verdict",
     ONE_CALL, False, "  graphify_first: FAIL_NO_GRAPHIFY"),
    ("the digest carries which graph was read",
     [_cli(f"cd {LANE} && graphify query x")], False,
     '  graphify_graphs: "lane:wt-x"'),
]


# --- BUCKETS ----------------------------------------------------------------
# The servers this repository registers are `hylla_board` and `hylla_researcher`,
# so a bucket keyed on `mcp__hylla__` alone counted every Hylla call as mcp_other.
BUCKET_CASES = [
    ("board server", "mcp__hylla_board__hylla_card_get", "hylla"),
    ("researcher server", "mcp__hylla_researcher__hylla_search", "hylla"),
    ("a server named plain hylla", "mcp__hylla__hylla_query", "hylla"),
    ("another server stays mcp_other", "mcp__graphifyish__x", "mcp_other"),
    ("a name that only starts like hylla is not hylla", "mcp__hyllax__y", "mcp_other"),
]

fails = 0

for label, name, expected in BUCKET_CASES:
    got = audit.categorize(name)
    ok = got == expected
    if not ok:
        fails += 1
    print(f"{'ok  ' if ok else 'FAIL'}  [{expected}] BUCKET: {label}")
    if not ok:
        print(f"        got={got} name={name}")

for label, cmd, expected in GIT_CASES:
    got = audit.git_mutates(cmd)
    ok = got == expected
    if not ok:
        fails += 1
    print(f"{'ok  ' if ok else 'FAIL'}  [{str(expected):5}] GIT_MUT: {label}")
    if not ok:
        print(f"        got={got} cmd={cmd}")

for label, calls, header_expected, want_line in DIGEST_CASES:
    digest = audit.render_digest(_toon(calls), "fixture-agent")
    lines = digest.splitlines()
    # The header is the oracle, not merely "some header": the ordinary digest
    # header would satisfy a bare is-not-empty check while saying the opposite.
    has_header = bool(lines) and lines[0] == audit.EMPTY_STREAM_HEADER
    ok = has_header == header_expected and want_line in lines
    if not ok:
        fails += 1
    print(f"{'ok  ' if ok else 'FAIL'}  [{str(header_expected):5}] DIGEST: {label}")
    if not ok:
        print(f"        header={has_header} first_line={lines[:1]}")
        print(f"        want_line={want_line!r} lines={lines}")

for label, fixture in PARSE_MISS_CASES:
    got = audit.render_digest(fixture, "fixture-agent")
    ok = got == fixture
    if not ok:
        fails += 1
    print(f"{'ok  ' if ok else 'FAIL'}  [True ] DIGEST: {label}")
    if not ok:
        print(f"        got={got!r}")

for label, calls, expected in GRAPHIFY_CASES:
    got = audit.graphify_verdict(calls)
    ok = got == expected
    if not ok:
        fails += 1
    print(f"{'ok  ' if ok else 'FAIL'}  [{expected}] GRAPHIFY: {label}")
    if not ok:
        print(f"        got={got}")

for label, calls, expected in GRAPH_CASES:
    got = audit.graphify_graphs(calls)
    ok = got == expected
    if not ok:
        fails += 1
    print(f"{'ok  ' if ok else 'FAIL'}  [{','.join(expected) or 'none'}] GRAPH: {label}")
    if not ok:
        print(f"        got={got}")

total = (len(BUCKET_CASES) + len(GIT_CASES) +len(DIGEST_CASES) + len(PARSE_MISS_CASES)
         + len(GRAPHIFY_CASES) + len(GRAPH_CASES))
print(f"\n{total - fails}/{total} passed")
sys.exit(1 if fails else 0)
