"""Build a checkout's graphify graph: bounded, logged with where and when, failing loud.

    python3 -B lanegraph.py rebuild <checkout>     `graphify update .` in <checkout>
    python3 -B lanegraph.py query-line <checkout>  the line an agent there queries its graph with

EVERY LANE IS A BRANCH WITH ITS OWN GRAPH, AND AN AGENT QUERIES ONLY ITS LANE'S. A graph that is
missing or stale still answers, and answers as if current, so a rebuild that fails must stop the
caller rather than leave a log line nobody reads.

WHY A FULL `update .` AND NEVER A COPY OF MAIN'S GRAPH: a copied graph carries main's nodes into a
branch that may have deleted them, and graphify's shrink guard then refuses the smaller rebuild. A
fresh build of this repository measured 38 s with no cache, so there is nothing to save.

WHY THE LOG CARRIES cwd, HEAD AND A TIMESTAMP: the post-commit hook, land and lanes all append to
one file, and without them a line in it cannot be tied to a checkout, a commit or a moment.
"""

import json
import os
import signal
import subprocess
import sys
import time

GRAPHIFY = "graphify"
# graphify's own hook ceiling. A rebuild of this repository measured 31-38 s.
TIMEOUT_S = float(os.environ.get("LANE_GRAPH_TIMEOUT_S", "600"))
# The file graphify's post-commit hook writes, so every rebuild of every checkout is in one place.
LOG = os.path.expanduser("~/.cache/graphify-rebuild.log")
# graphify defaults to one worker per core; a lane takes a slice, as its cargo does.
WORKERS = "4"
OUT = "graphify-out"


class GraphError(RuntimeError):
    pass


def graph_json(checkout):
    return os.path.join(os.path.realpath(checkout), OUT, "graph.json")


def _now():
    return time.strftime("%Y-%m-%dT%H:%M:%S%z")


def _head(checkout):
    p = subprocess.run(["git", "-C", checkout, "rev-parse", "--short", "HEAD"],
                       capture_output=True, text=True)
    return p.stdout.strip() if p.returncode == 0 else f"<no HEAD: {p.stderr.strip()}>"


def _log(log, text):
    os.makedirs(os.path.dirname(log), exist_ok=True)
    with open(log, "a", encoding="utf-8") as fh:
        fh.write(text if text.endswith("\n") else text + "\n")


def node_count(checkout):
    """Nodes in the checkout's graph.json. Raises when it is absent or unreadable."""
    path = graph_json(checkout)
    try:
        with open(path, encoding="utf-8") as fh:
            return len(json.load(fh).get("nodes", []))
    except (OSError, ValueError) as e:
        raise GraphError(f"{path}: {e}") from None


def rebuild(checkout, timeout=None, log=None, argv=None):
    """`graphify update .` in `checkout`, waited for. Returns (nodes, seconds).

    Raises GraphError on a missing graphify, a non-zero exit (a refused shrink included), the
    timeout, or a run that exits 0 and leaves no graph with nodes in it. The child runs in its own
    session so a timeout kills its extraction workers too, never only their parent.
    """
    timeout = TIMEOUT_S if timeout is None else timeout
    log = LOG if log is None else log
    argv = [GRAPHIFY, "update", "."] if argv is None else argv
    cwd = os.path.realpath(checkout)
    env = {**os.environ, "PYTHONHASHSEED": "0",
           "GRAPHIFY_MAX_WORKERS": os.environ.get("GRAPHIFY_MAX_WORKERS", WORKERS)}
    _log(log, f"[{_now()}] start cwd={cwd} head={_head(cwd)} pid={os.getpid()} "
              f"$ {' '.join(argv)}")
    t0 = time.monotonic()
    try:
        proc = subprocess.Popen(argv, cwd=cwd, env=env, stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, text=True, start_new_session=True)
    except OSError as e:
        _log(log, f"[{_now()}] end cwd={cwd} could not start: {e}")
        raise GraphError(f"`{' '.join(argv)}` could not start in {cwd}: {e}") from None
    try:
        out, _ = proc.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        os.killpg(proc.pid, signal.SIGKILL)
        out, _ = proc.communicate()
        _log(log, (out or "") + f"[{_now()}] end cwd={cwd} TIMEOUT after {timeout:g}s")
        raise GraphError(f"`{' '.join(argv)}` in {cwd} ran past {timeout:g}s; killed") from None
    secs = time.monotonic() - t0
    _log(log, (out or "") + f"[{_now()}] end cwd={cwd} exit={proc.returncode} {secs:.1f}s")
    if proc.returncode:
        tail = "\n".join((out or "").strip().splitlines()[-12:])
        raise GraphError(f"`{' '.join(argv)}` in {cwd} failed (exit {proc.returncode}):\n{tail}")
    nodes = node_count(cwd)
    if nodes == 0:
        raise GraphError(f"`{' '.join(argv)}` in {cwd} exited 0 but {graph_json(cwd)} has no nodes")
    return nodes, secs


def query_line(checkout):
    """What an agent in `checkout` runs to ask its own graph, CLI and MCP."""
    root = os.path.realpath(checkout)
    return (f'graph: graphify query "<question>" --graph {graph_json(root)}  '
            f'(graphify MCP tools: pass project_path="{root}")')


def main(argv):
    if len(argv) != 2 or argv[0] not in ("rebuild", "query-line"):
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        return 2
    if argv[0] == "query-line":
        print(query_line(argv[1]))
        return 0
    try:
        nodes, secs = rebuild(argv[1])
    except GraphError as e:
        print(f"lanegraph: {e}", file=sys.stderr)
        return 1
    print(f"ok graph: {nodes} nodes in {secs:.0f}s -> {graph_json(argv[1])}")
    print(query_line(argv[1]))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
