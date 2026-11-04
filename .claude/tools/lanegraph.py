"""Build a checkout's graphify graph: bounded, logged with where and when, failing loud.

    python3 -B lanegraph.py rebuild <checkout>     `graphify update .` in <checkout>, waited for
    python3 -B lanegraph.py rebuild-bg <checkout>  the same, detached: what the git hooks run
    python3 -B lanegraph.py wait <checkout>        return once the graph is built at HEAD
    python3 -B lanegraph.py fresh <checkout>       exit 0 when the graph is built at HEAD
    python3 -B lanegraph.py query-line <checkout>  the line an agent there queries its graph with

EVERY LANE IS A BRANCH WITH ITS OWN GRAPH, AND AN AGENT QUERIES ONLY ITS LANE'S. A graph that is
missing or stale still answers, and answers as if current, so a rebuild that fails must stop the
caller rather than leave a log line nobody reads, and a query against a graph not built at its
checkout's HEAD is refused (`.claude/hooks/graph_query_guard.py`, through `freshness`).

WHY A FULL `update .` AND NEVER A COPY OF MAIN'S GRAPH: a copied graph carries main's nodes into a
branch that may have deleted them, and graphify's shrink guard then refuses the smaller rebuild. A
fresh build of this repository measured 38 s with no cache, so there is nothing to save. graphify's
own hook rebuilds only the files one commit changed, and main's graph drifted from a fresh build
that way; the hooks `lanes.py hooks install` writes run this full rebuild instead.

WHY THE HOOKS RUN IT DETACHED, ONE AT A TIME: a commit, a merge, a rebase and a branch switch each
move HEAD, and a hook must not hold git for a minute. `rebuild-bg` returns at once; the detached
loop holds `graphify-out/.hylla-rebuild.lock`, and a request that finds it held leaves a pending
marker and exits, so the running loop builds once more when it ends. A burst of commits costs at
most one extra build, never one each.

WHY FRESHNESS IS OUR OWN STAMP AND NEVER graph.json's `built_at_commit`: graphify leaves
graph.json untouched when a commit changes no graph topology (a function body edited in place, a
file it does not index), so its `built_at_commit` stays on an older commit though the graph is
current, and every build after it would read stale. After each successful build lanegraph writes
`graphify-out/.hylla-built-at`: the HEAD the build started at, and graph.json's size, mtime and
inode as the build left it. The HEAD at the START, because a commit landing mid-build is not in the
tree that was read. graph.json's identity, because a graph written since by anything else (graphify
run by hand, a copy) is not the graph the stamp vouches for. A missing, unreadable or mismatched
stamp is "cannot tell", never "fresh".

WHY THE BUILD UNSETS GRAPHIFY_OUT: graphify writes wherever it names, and a build that wrote
elsewhere would stamp the old graph.json as current.

WHY THE BUILD SETS GRAPHIFY_NO_BACKUP: graphify copies a labelled graph to a dated folder in
graphify-out before each overwrite (one folder per day). Nothing reads those copies, and a
full rebuild recreates any graph from the tree.

WHY THE LOG CARRIES cwd, HEAD AND A TIMESTAMP: the hooks, land and lanes all append to one file,
and without them a line in it cannot be tied to a checkout, a commit or a moment.
"""

import contextlib
import fcntl
import json
import os
import re
import signal
import subprocess
import sys
import time

GRAPHIFY = "graphify"
# graphify's own hook ceiling. A rebuild of this repository measured 31-38 s.
TIMEOUT_S = float(os.environ.get("LANE_GRAPH_TIMEOUT_S", "600"))
# One file for every rebuild of every checkout, the one graphify's own hook used. A suite points
# it into its own box, and the hooks' detached rebuilds inherit that.
LOG = os.environ.get("LANE_GRAPH_LOG") or os.path.expanduser("~/.cache/graphify-rebuild.log")
# graphify defaults to one worker per core; a lane takes a slice, as its cargo does.
WORKERS = "4"
OUT = "graphify-out"
LOCK = ".hylla-rebuild.lock"
PENDING = ".hylla-rebuild.pending"
# graphify's own `watch` holds this, with its pid, while it rebuilds.
GRAPHIFY_LOCK = ".rebuild.lock"
# A detached loop builds at most this many times in a row before it leaves the rest to the next
# hook: a checkout committing faster than a build finishes must not keep a process alive forever.
BG_ROUNDS = 5
STAMP = ".hylla-built-at"
_STAMP = re.compile(r"([0-9a-f]{40,64}) (\d+):(\d+):(\d+)")
POLL_S = 0.5


class GraphError(RuntimeError):
    pass


def graph_json(checkout):
    return os.path.join(os.path.realpath(checkout), OUT, "graph.json")


def _out(checkout):
    return os.path.join(os.path.realpath(checkout), OUT)


def lock_path(checkout):
    return os.path.join(_out(checkout), LOCK)


def pending_path(checkout):
    return os.path.join(_out(checkout), PENDING)


def _now():
    return time.strftime("%Y-%m-%dT%H:%M:%S%z")


def _head(checkout):
    p = subprocess.run(["git", "-C", checkout, "rev-parse", "--short", "HEAD"],
                       capture_output=True, text=True)
    return p.stdout.strip() if p.returncode == 0 else f"<no HEAD: {p.stderr.strip()}>"


def full_head(checkout):
    """The checkout's HEAD commit, or None when git cannot name one."""
    try:
        p = subprocess.run(["git", "-C", checkout, "rev-parse", "--verify", "--quiet",
                            "HEAD^{commit}"], capture_output=True, text=True, timeout=10)
    except (OSError, subprocess.TimeoutExpired):
        return None
    head = p.stdout.strip()
    return head if p.returncode == 0 and re.fullmatch(r"[0-9a-f]{40,64}", head) else None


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


def stamp_path(checkout):
    return os.path.join(_out(checkout), STAMP)


def _identity(checkout):
    st = os.stat(graph_json(checkout))
    return (st.st_size, st.st_mtime_ns, st.st_ino)


def write_stamp(checkout, commit):
    """Record that the checkout's graph.json, as it is on disk now, was built from `commit`."""
    size, mtime, ino = _identity(checkout)
    path = stamp_path(checkout)
    tmp = f"{path}.{os.getpid()}"
    with open(tmp, "w", encoding="utf-8") as fh:
        fh.write(f"{commit} {size}:{mtime}:{ino}\n")
    os.replace(tmp, path)


def _read_stamp(checkout):
    """(commit, (size, mtime_ns, inode)) from the checkout's stamp, or None when absent or garbled."""
    try:
        with open(stamp_path(checkout), encoding="utf-8") as fh:
            m = _STAMP.fullmatch(fh.read().strip())
    except (OSError, UnicodeDecodeError):
        return None
    return (m.group(1), tuple(int(g) for g in m.group(2, 3, 4))) if m else None


def stamped_commit(checkout):
    """The commit lanegraph last built the checkout's graph from, or None when no readable stamp
    vouches for the graph.json on disk now."""
    stamp = _read_stamp(checkout)
    try:
        return stamp[0] if stamp and stamp[1] == _identity(checkout) else None
    except OSError:
        return None


def freshness(checkout):
    """(True, why) when lanegraph built the checkout's graph at its HEAD; (False, why) otherwise."""
    real = os.path.realpath(checkout)
    if not os.path.isfile(graph_json(real)):
        return False, f"{real} has no graph ({graph_json(real)} is missing)"
    head = full_head(real)
    if head is None:
        return False, f"{real} has no git HEAD to compare its graph with"
    stamp = _read_stamp(real)
    if stamp is None:
        return False, (f"{real}'s graph carries no readable lanegraph stamp "
                       f"({stamp_path(real)}): lanegraph did not build it")
    built, identity = stamp
    try:
        if identity != _identity(real):
            return False, (f"{graph_json(real)} changed after lanegraph stamped it at "
                           f"{built[:12]}: something else wrote it")
    except OSError as e:
        return False, f"{graph_json(real)} cannot be read: {e}"
    if built != head:
        return False, (f"{real}'s graph was built at {built[:12]}, but HEAD is {head[:12]}: "
                       "it does not hold what the checkout holds now")
    return True, f"{real}'s graph is built at HEAD {head[:12]}"


@contextlib.contextmanager
def held(checkout, timeout=None):
    """The checkout's rebuild lock, held exclusively; waits up to `timeout` (None: forever)."""
    os.makedirs(_out(checkout), exist_ok=True)
    with open(lock_path(checkout), "a") as fh:
        deadline = None if timeout is None else time.monotonic() + timeout
        while True:
            try:
                fcntl.flock(fh, fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except BlockingIOError:
                if deadline is not None and time.monotonic() >= deadline:
                    raise GraphError(f"another rebuild of {checkout} held the graph lock past "
                                     f"{timeout:g}s") from None
                time.sleep(POLL_S)
        try:
            yield
        finally:
            fcntl.flock(fh, fcntl.LOCK_UN)


def busy(checkout):
    """True while a rebuild of the checkout runs: ours (the lock is held) or graphify's `watch`."""
    path = lock_path(checkout)
    if os.path.exists(path):
        with open(path, "a") as fh:
            try:
                fcntl.flock(fh, fcntl.LOCK_EX | fcntl.LOCK_NB)
                fcntl.flock(fh, fcntl.LOCK_UN)
            except BlockingIOError:
                return True
    try:
        with open(os.path.join(_out(checkout), GRAPHIFY_LOCK), encoding="utf-8") as fh:
            pid = int(fh.read().strip() or "0")
    except (OSError, ValueError):
        return False
    if pid <= 1:
        return False
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def _build(cwd, timeout, log, argv):
    env = {**os.environ, "PYTHONHASHSEED": "0", "GRAPHIFY_NO_BACKUP": "1",
           "GRAPHIFY_MAX_WORKERS": os.environ.get("GRAPHIFY_MAX_WORKERS", WORKERS)}
    env.pop("GRAPHIFY_OUT", None)
    head = full_head(cwd)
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
    if head is not None:
        write_stamp(cwd, head)
    return nodes, secs


def rebuild(checkout, timeout=None, log=None, argv=None):
    """`graphify update .` in `checkout`, waited for. Returns (nodes, seconds).

    Raises GraphError on a missing graphify, a non-zero exit (a refused shrink included), the
    timeout, or a run that exits 0 and leaves no graph with nodes in it. The child runs in its own
    session so a timeout kills its extraction workers too, never only their parent. A detached
    rebuild of the same checkout is waited for first, bounded by the same timeout.
    """
    timeout = TIMEOUT_S if timeout is None else timeout
    log = LOG if log is None else log
    argv = [GRAPHIFY, "update", "."] if argv is None else argv
    cwd = os.path.realpath(checkout)
    with held(cwd, timeout):
        return _build(cwd, timeout, log, argv)


def rebuild_loop(checkout, timeout=None, log=None, argv=None):
    """What `rebuild-bg` runs detached. Returns "queued" when another loop holds the lock (it
    builds again when it ends), "built" when the graph reached HEAD, or "left" when HEAD kept
    moving past BG_ROUNDS builds (the next hook carries on)."""
    timeout = TIMEOUT_S if timeout is None else timeout
    log = LOG if log is None else log
    argv = [GRAPHIFY, "update", "."] if argv is None else argv
    cwd = os.path.realpath(checkout)
    os.makedirs(_out(cwd), exist_ok=True)
    with open(pending_path(cwd), "w", encoding="utf-8") as fh:
        fh.write(f"{os.getpid()} {_now()}\n")
    with open(lock_path(cwd), "a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return "queued"
        try:
            for _ in range(BG_ROUNDS):
                if not os.path.exists(pending_path(cwd)) and freshness(cwd)[0]:
                    return "built"
                with contextlib.suppress(FileNotFoundError):
                    os.remove(pending_path(cwd))
                _build(cwd, timeout, log, argv)
            if not os.path.exists(pending_path(cwd)) and freshness(cwd)[0]:
                return "built"
            _log(log, f"[{_now()}] cwd={cwd} still behind HEAD after {BG_ROUNDS} builds; the next "
                      "hook carries on")
            return "left"
        finally:
            fcntl.flock(lock, fcntl.LOCK_UN)


def rebuild_bg(checkout, log=None, argv=None):
    """Start `rebuild_loop` detached, in its own session, logging to the shared log. Returns its
    pid. Its cwd is `/`, so landing a lane waits only on graphify itself working there."""
    log = LOG if log is None else log
    cwd = os.path.realpath(checkout)
    cmd = [sys.executable, "-B", os.path.abspath(__file__), "rebuild-loop", cwd, "--log", log]
    if argv is not None:
        cmd += ["--argv", json.dumps(argv)]
    os.makedirs(os.path.dirname(log), exist_ok=True)
    with open(log, "a", encoding="utf-8") as fh:
        proc = subprocess.Popen(cmd, cwd="/", stdin=subprocess.DEVNULL, stdout=fh,
                                stderr=subprocess.STDOUT, start_new_session=True, close_fds=True)
    return proc.pid


def wait(checkout, timeout=None, log=None, argv=None):
    """Return once the checkout's graph is built at its HEAD and no rebuild of it runs; rebuild it
    here when it is stale and nobody is. Raises GraphError past `timeout`."""
    timeout = TIMEOUT_S if timeout is None else timeout
    cwd = os.path.realpath(checkout)
    try:
        registration = subprocess.run(
            ["git", "-C", cwd, "worktree", "list", "--porcelain", "-z"],
            capture_output=True, timeout=10)
    except (OSError, subprocess.TimeoutExpired) as error:
        raise GraphError(f"{cwd} is not a readable registered worktree: {error}") from None
    records = registration.stdout.split(b"\0\0")
    if registration.returncode or not any(
            record.split(b"\0")[0] == b"worktree " + os.fsencode(cwd)
            and b"bare" not in record.split(b"\0") for record in records):
        raise GraphError(f"{cwd} is not an exact registered worktree root")
    deadline = time.monotonic() + timeout
    why = "never checked"
    while time.monotonic() < deadline:
        ok, why = freshness(cwd)
        if ok and not busy(cwd):
            return why
        if not busy(cwd) and not ok:
            left = max(1.0, deadline - time.monotonic())
            try:
                rebuild(cwd, timeout=left, log=log, argv=argv)
            except GraphError as e:
                raise GraphError(f"rebuild while waiting: {e}") from None
            ok, why = freshness(cwd)
            if ok:
                return why
        time.sleep(POLL_S)
    raise GraphError(f"waited {timeout:g}s and the graph is still not built at HEAD: {why}")


def query_line(checkout):
    """What an agent in `checkout` runs to ask its own graph, CLI and MCP."""
    root = os.path.realpath(checkout)
    return (f'graph: graphify query "<question>" --graph {graph_json(root)}  '
            f'(graphify MCP tools: pass project_path="{root}"); a query is refused until the graph '
            f'is built at HEAD: python3 -B {os.path.abspath(__file__)} wait {root}')


def main(argv):
    verbs = ("rebuild", "rebuild-bg", "rebuild-loop", "wait", "fresh", "query-line")
    if len(argv) < 2 or argv[0] not in verbs:
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        return 2
    verb, checkout, rest = argv[0], argv[1], argv[2:]
    if verb == "rebuild-loop":
        opts = dict(zip(rest[::2], rest[1::2]))
        if len(rest) % 2 or set(opts) - {"--log", "--argv"}:
            print("usage: lanegraph.py rebuild-loop <checkout> [--log L] [--argv JSON]",
                  file=sys.stderr)
            return 2
        argv_override = json.loads(opts["--argv"]) if "--argv" in opts else None
        try:
            print(f"lanegraph rebuild-loop {checkout}: "
                  f"{rebuild_loop(checkout, log=opts.get('--log'), argv=argv_override)}")
        except GraphError as e:
            print(f"lanegraph rebuild-loop {checkout} FAILED: {e}", file=sys.stderr)
            return 1
        return 0
    if rest:
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        return 2
    if verb == "query-line":
        print(query_line(checkout))
        return 0
    if verb == "fresh":
        ok, why = freshness(checkout)
        print(why)
        return 0 if ok else 1
    if verb == "rebuild-bg":
        print(f"lanegraph: rebuilding {os.path.realpath(checkout)} in the background "
              f"(pid {rebuild_bg(checkout)}, log {LOG})")
        return 0
    try:
        if verb == "wait":
            print(f"ok graph: {wait(checkout)}")
            return 0
        nodes, secs = rebuild(checkout)
    except GraphError as e:
        print(f"lanegraph: {e}", file=sys.stderr)
        return 1
    print(f"ok graph: {nodes} nodes in {secs:.0f}s -> {graph_json(checkout)}")
    print(query_line(checkout))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
