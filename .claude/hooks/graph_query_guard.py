"""A graphify query names its checkout's graph, and that graph is built at the checkout's HEAD.

graphify answers from whatever graph it is handed and says nothing about its age. A query that
names no graph gets main's (the MCP server's startup graph, or a bare `graphify query` run from
main, where every agent starts), and a graph a commit, merge or rebase has moved past answers for
code that is no longer there. Either answer reads as current, so neither is let through:

- Bash: every `graphify query|path|explain` on the line carries `--graph <absolute path to
  <checkout>/graphify-out/graph.json>` where graphify itself reads one (`graph_read`: two words,
  after the leading positional words, the last one kept), and every --graph value on it names a
  checkout whose graph is built at its HEAD (`lanegraph.freshness`). A line handing text to a shell
  or xargs beside the word graphify is refused, since what it runs cannot be read here.
- MCP: every `mcp__graphify__*` call carries an absolute `project_path`, whose graph is built at
  its HEAD.
- `graphify hook install` is refused: its current template skips every linked worktree, and in
  this layout main is one, so it would silently stop every rebuild (`lanes.py hooks` owns them).

The orchestrator gets no pass: main's graph goes stale like any lane's. A refusal names the
command that ends it, `lanegraph.py wait <checkout>`. Input that does not parse as a hook event is
refused. This is a convenience, not a boundary.
"""

import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TOOLS = os.path.join(os.path.dirname(HERE), "tools")
for _p in (HERE, TOOLS):
    if _p not in sys.path:
        sys.path.insert(0, _p)
import lanegraph  # noqa: E402
from lane_mint_guard import ASSIGNMENT, feeds_executor, lex, nested_commands, simple_commands  # noqa: E402

MCP_PREFIX = "mcp__graphify__"
QUERIES = {"query", "path", "explain"}
# The words graphify reads by position after the verb, before any flag: the question, path's two
# endpoints, explain's label.
POSITIONALS = {"query": 1, "path": 2, "explain": 1}
LITERAL_PATH = re.compile(r"^/[A-Za-z0-9_./@+:,=-]+$")
WAIT = f"python3 -B {os.path.join(TOOLS, 'lanegraph.py')} wait"


def _stale(checkout):
    ok, why = lanegraph.freshness(checkout)
    if ok:
        return None
    return f"{why}. Run `{WAIT} {checkout}`, then ask again."


def _graph_refusal(value):
    if value is None:
        return ("a graphify query must name its checkout's graph: add `--graph "
                "<absolute path to the checkout>/graphify-out/graph.json` (without it graphify "
                "answers from main's graph, or whatever graph sits where it runs)")
    if not LITERAL_PATH.match(value):
        return (f"--graph {value!r} is not an absolute literal path; name the checkout's "
                "graphify-out/graph.json in full")
    real = os.path.normpath(value)
    if os.path.basename(real) != "graph.json" \
            or os.path.basename(os.path.dirname(real)) != lanegraph.OUT:
        return f"--graph {value} is not a checkout's {lanegraph.OUT}/graph.json"
    return _stale(os.path.dirname(os.path.dirname(real)))


def _command_refusal(command, depth=0):
    if "graphify" not in command:
        return None
    tokens = lex(command)
    if tokens is None:
        return "this command names graphify and cannot be read as words; refusing"
    if depth > 4:
        return "graphify nested past what this guard reads; refusing"
    for nested in nested_commands(tokens):
        if why := _command_refusal(nested, depth + 1):
            return why
    if feeds_executor(tokens) and any("graphify" in t for t in tokens):
        return ("this line hands text to a shell or xargs beside graphify, so what it runs cannot "
                "be read; run the graphify query as its own command")
    for words in simple_commands(tokens):
        for i, word in enumerate(words):
            if ASSIGNMENT.sub("", word, count=1).rsplit("/", 1)[-1] != "graphify":
                continue
            rest = words[i + 1:]
            verb = next((w for w in rest if not w.startswith("-")), None)
            if verb == "hook" and "install" in rest:
                return ("`graphify hook install` is refused: its template skips every linked "
                        "worktree, and main is one here, so every graph would silently stop "
                        "rebuilding. `python3 -B .claude/tools/lanes.py hooks install` owns the hooks")
            if verb not in QUERIES:
                continue
            if any(w.startswith("--graph=") for w in rest):
                return ("graphify reads --graph only as two words (`--graph <path>`); "
                        "`--graph=<path>` is ignored and the query falls back to another graph")
            args = rest[rest.index(verb) + 1:]
            # Every value, whichever graphify keeps, and the one it does keep must exist.
            for j, w in enumerate(args):
                if w == "--graph" and (why := _graph_refusal(args[j + 1] if j + 1 < len(args)
                                                             else "")):
                    return why
            if graph_read(verb, args) is None:
                return _graph_refusal(None) + (
                    f" (a --graph standing in {verb}'s {POSITIONALS[verb]} leading word(s), or "
                    "as the value of another flag, is not read as one)"
                    if "--graph" in args else "")
    return None


def graph_read(verb, args):
    """The --graph value graphify itself keeps for `graphify <verb> <args...>`, or None when it
    keeps none and falls back to its default graph. Mirrors graphify's cli.py: the leading
    positional words come first; `query` steps over the value of --budget, --context and --graph,
    while `path` and `explain` read the word after every --graph; the last one wins."""
    args = args[POSITIONALS[verb]:]
    found = None
    if verb == "query":
        i = 0
        while i < len(args):
            if args[i] in ("--budget", "--context", "--graph") and i + 1 < len(args):
                if args[i] == "--graph":
                    found = args[i + 1]
                i += 2
            else:
                i += 1
        return found
    for i, w in enumerate(args):
        if w == "--graph" and i + 1 < len(args):
            found = args[i + 1]
    return found


def _mcp_refusal(tool_input):
    path = tool_input.get("project_path") if isinstance(tool_input, dict) else None
    if not isinstance(path, str) or not os.path.isabs(path):
        return ("a graphify MCP call must pass project_path=<absolute path to the checkout>: "
                "without it the server answers from main's graph")
    return _stale(os.path.normpath(path))


def decision(event):
    tool = event.get("tool_name") or ""
    if tool.startswith(MCP_PREFIX):
        return _mcp_refusal(event.get("tool_input"))
    if tool == "Bash":
        command = (event.get("tool_input") or {}).get("command", "")
        if not isinstance(command, str):
            return "the Bash command is not text; refusing"
        return _command_refusal(command)
    return None


def main():
    try:
        event = json.load(sys.stdin)
    except ValueError as e:
        reason = f"graph_query_guard could not read the hook input ({e}); refusing."
    else:
        if isinstance(event, dict):
            reason = decision(event)
        else:
            reason = "graph_query_guard got hook input that is not a JSON object; refusing."
    if reason is None:
        return 0
    print(json.dumps({"hookSpecificOutput": {"hookEventName": "PreToolUse",
                                             "permissionDecision": "deny",
                                             "permissionDecisionReason": reason}}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
