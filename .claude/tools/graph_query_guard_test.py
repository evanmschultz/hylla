"""The graphify query guard, run as Claude Code runs it: through fail_closed.py, with a hook event on
stdin. A graph query must name its checkout's graph, and that graph must be built at the checkout's
HEAD; the orchestrator gets no pass. Lives beside the tools because what it reads (a checkout's
graph and HEAD) is this machine's, so the local gate's `tool-suites` runs it.

An optional argument names another copy of the guard to run the cases against."""

import atexit
import json
import os
import shutil
import subprocess
import sys
import tempfile

TOOLS = os.path.dirname(os.path.abspath(__file__))
HOOKS = os.path.join(os.path.dirname(TOOLS), "hooks")
GUARD = sys.argv[1] if len(sys.argv) > 1 else "graph_query_guard.py"
BOX = tempfile.mkdtemp(dir="/private/tmp", prefix="graph-guard-test-box-")
atexit.register(shutil.rmtree, BOX, True)
sys.path.insert(0, TOOLS)
import lanegraph  # noqa: E402

failures = []


def checkout(name, fresh, stamped=True):
    """A checkout whose graph.json records HEAD itself; lanegraph's stamp says HEAD when `fresh`,
    an older commit when not, and is absent when not `stamped`."""
    co = os.path.join(BOX, name)
    os.makedirs(os.path.join(co, "graphify-out"))
    for args in (["init", "-q", "-b", "main"], ["-c", "user.email=t@t", "-c", "user.name=t",
                                                "commit", "-q", "--allow-empty", "-m", "one"]):
        subprocess.run(["git", *args], cwd=co, check=True, capture_output=True)
    head = subprocess.run(["git", "rev-parse", "HEAD"], cwd=co, capture_output=True, text=True,
                          check=True).stdout.strip()
    with open(os.path.join(co, "graphify-out", "graph.json"), "w") as fh:
        fh.write('{"nodes": [{"id": "a"}], "built_at_commit": "%s"}' % head)
    if stamped:
        lanegraph.write_stamp(co, head if fresh else "1" * 40)
    return co


def decide(event, raw=None):
    """("allow" | "deny", reason text)."""
    p = subprocess.run([sys.executable, "-B", os.path.join(HOOKS, "fail_closed.py"), GUARD],
                       input=raw if raw is not None else json.dumps(event),
                       capture_output=True, text=True)
    if p.returncode == 2:
        return "deny", p.stderr
    if p.returncode == 0 and '"deny"' in p.stdout:
        return "deny", json.loads(p.stdout)["hookSpecificOutput"]["permissionDecisionReason"]
    if p.returncode == 0 and not p.stdout.strip():
        return "allow", ""
    return "deny", f"unexpected exit {p.returncode}: {p.stdout} {p.stderr}"


def bash(command, agent=True):
    event = {"hook_event_name": "PreToolUse", "tool_name": "Bash",
             "tool_input": {"command": command}, "cwd": BOX}
    if agent:
        event["agent_id"] = "a1"
    return decide(event)


def mcp(tool, tool_input, agent=True):
    event = {"hook_event_name": "PreToolUse", "tool_name": "mcp__graphify__" + tool,
             "tool_input": tool_input}
    if agent:
        event["agent_id"] = "a1"
    return decide(event)


def expect(want, got, label):
    verdict, why = got
    if verdict != want:
        failures.append(f"{label}: want {want}, got {verdict} ({why.strip()[:300]})")
    return why


def main():
    fresh, stale = checkout("fresh", True), checkout("stale", False)
    unstamped = checkout("unstamped", True, stamped=False)
    fg, sg = (os.path.join(c, "graphify-out", "graph.json") for c in (fresh, stale))
    ug = os.path.join(unstamped, "graphify-out", "graph.json")

    # graph.json's own built_at_commit says HEAD here; without lanegraph's stamp it is not trusted.
    expect("deny", bash(f'graphify query "x" --graph {ug}'), "a graph lanegraph never stamped")
    expect("deny", mcp("query_graph", {"question": "x", "project_path": unstamped}),
           "MCP on a graph lanegraph never stamped")
    # graphify keeps the LAST --graph; every one must be fresh, whichever it keeps.
    expect("deny", bash(f'graphify query "x" --graph {fg} --graph {sg}'),
           "a fresh --graph followed by a stale one")
    expect("deny", bash(f'graphify query "x" --graph {sg} --graph {fg}'),
           "a stale --graph followed by a fresh one")
    expect("deny", bash(f"graphify explain X --graph {fg} --graph"),
           "a trailing --graph with no path")
    # graphify reads its positional words first: a --graph standing where the question or a path
    # endpoint goes is a label, and the query falls back to the default graph.
    expect("deny", bash(f"graphify query --graph {fg}"), "--graph in the question's place")
    expect("deny", bash(f"graphify path --graph {fg} B"), "--graph in path's endpoint places")
    expect("deny", bash(f"graphify explain --graph {fg}"), "--graph in explain's label place")
    expect("deny", bash(f'graphify query "x" --context --graph {fg}'),
           "--graph as the value of query's --context")
    expect("allow", bash(f'graphify query "x" --budget 50 --graph {fg} --dfs'),
           "a fresh query with other flags around --graph")
    expect("allow", bash(f'graphify path "A" "B" --graph {fg}'), "a path query, fresh")

    # Bash: names its graph and that graph is at HEAD, or it is refused.
    expect("allow", bash(f'graphify query "who calls x" --graph {fg}'), "a query of a fresh graph")
    expect("allow", bash(f'graphify query "x" --graph {fg}', agent=False),
           "the orchestrator's query of a fresh graph")
    expect("allow", bash(f"graphify path A B --graph {fg}"), "a path query of a fresh graph")
    expect("allow", bash(f'timeout 30 graphify explain X --graph {fg} | head -5'),
           "an explain behind a wrapper, of a fresh graph")
    why = expect("deny", bash(f'graphify query "x" --graph {sg}'), "a query of a stale graph")
    if "lanegraph.py wait" not in why or stale not in why:
        failures.append(f"the stale refusal does not say to wait on that checkout: {why}")
    expect("deny", bash(f'graphify query "x" --graph {sg}', agent=False),
           "the orchestrator's query of a stale graph")
    why = expect("deny", bash('graphify query "x"'), "a query naming no graph")
    if "--graph" not in why:
        failures.append(f"the no-graph refusal does not name --graph: {why}")
    expect("deny", bash(f'cd {fresh} && graphify query "x"'), "a query that only cd's to its checkout")
    expect("deny", bash('graphify query "x" --graph graphify-out/graph.json'), "a relative --graph")
    expect("deny", bash(f'graphify query "x" --graph={fg}'), "--graph=, which graphify does not read")
    expect("deny", bash('graphify query "x" --graph $G'), "a --graph the guard cannot read")
    expect("deny", bash(f'graphify query "x" --graph {fresh}/other.json'),
           "a --graph that is not a checkout's graphify-out/graph.json")
    expect("deny", bash(f'graphify explain X --graph {fg} && graphify path A B --graph {sg}'),
           "two queries on one line, one stale")
    expect("deny", bash(f"bash -c 'graphify query x --graph {sg}'"), "a stale query inside sh -c")
    expect("deny", bash("echo q | xargs graphify query"), "graphify handed to xargs")
    expect("deny", bash("echo 'graphify query x' | sh"), "a graphify query piped into a shell")
    why = expect("deny", bash("graphify hook install"), "graphify hook install")
    if "linked worktree" not in why:
        failures.append(f"the hook-install refusal does not say why: {why}")
    expect("allow", bash("graphify update ."), "a rebuild is not a query")
    expect("allow", bash("graphify --version"), "graphify --version")
    expect("allow", bash("cargo nextest run -p hylla-core"), "a command with no graphify in it")
    expect("allow", bash('rg -n "graphify query" docs'), "a search for the words")

    # MCP: every graphify tool names its checkout as project_path, at HEAD.
    expect("allow", mcp("query_graph", {"question": "x", "project_path": fresh}), "MCP, fresh")
    expect("allow", mcp("graph_stats", {"project_path": fresh}, agent=False),
           "the orchestrator's MCP call, fresh")
    why = expect("deny", mcp("query_graph", {"question": "x"}), "MCP with no project_path")
    if "project_path" not in why:
        failures.append(f"the MCP refusal does not name project_path: {why}")
    expect("deny", mcp("get_node", {"label": "x"}, agent=False),
           "the orchestrator's MCP call with no project_path")
    expect("deny", mcp("query_graph", {"question": "x", "project_path": stale}), "MCP, stale")
    expect("deny", mcp("query_graph", {"question": "x", "project_path": "graphify"}),
           "MCP with a relative project_path")
    expect("deny", mcp("query_graph", {"question": "x", "project_path": ["x"]}),
           "MCP with a project_path that is not a string")
    expect("allow", decide({"hook_event_name": "PreToolUse", "tool_name": "mcp__other__query_graph",
                            "tool_input": {}}), "another MCP server")
    for label, raw in (("empty input", ""), ("not JSON", "{oops"), ("a JSON list", "[1]")):
        expect("deny", decide(None, raw=raw), f"unreadable input: {label}")

    for f in failures:
        print(f)
    print(f"graph_query_guard: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
