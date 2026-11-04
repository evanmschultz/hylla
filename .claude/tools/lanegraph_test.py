"""lanegraph.rebuild refuses every way a graph can be missing, empty or unfinished, logs where and
when it ran, and stamps what it built. `real_graphify_cases` runs the real graphify on commits that
change no topology; the landing and hook cases live in land_test.py and lanes_test.py."""

import atexit
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lanegraph  # noqa: E402

BOX = tempfile.mkdtemp(dir="/private/tmp", prefix="lanegraph-test-box-")
atexit.register(shutil.rmtree, BOX, True)
lanegraph.LOG = os.path.join(BOX, "graphify-rebuild.log")

failures = []


def checkout(name):
    path = os.path.join(BOX, name)
    os.makedirs(path)
    subprocess.run(["git", "init", "-q", "-b", "main"], cwd=path, check=True)
    return path


def fake(name, body):
    """A stand-in graphify: a script run as `<it> update .` in the checkout."""
    path = os.path.join(BOX, "fake-" + name)
    with open(path, "w") as fh:
        fh.write("#!/bin/sh\n" + body)
    os.chmod(path, 0o755)
    return path


def refused(argv, where, why, timeout=None):
    try:
        lanegraph.rebuild(where, argv=[argv, "update", "."], timeout=timeout)
    except lanegraph.GraphError as e:
        return str(e)
    failures.append(f"rebuild accepted {why}")
    return None


def wait_registration_cases():
    for name, prepare in (("missing-wait", False), ("plain-wait", True)):
        target = os.path.join(BOX, name)
        if prepare:
            os.mkdir(target)
        before = sorted(os.listdir(BOX))
        try:
            lanegraph.wait(target, timeout=1, argv=[os.path.join(BOX, "absent-builder")])
        except lanegraph.GraphError as error:
            if "registered worktree" not in str(error):
                failures.append(f"{name}: wrong refusal: {error}")
        else:
            failures.append(f"{name}: unregistered checkout accepted")
        if sorted(os.listdir(BOX)) != before or (prepare and os.listdir(target)):
            failures.append(f"{name}: wait wrote before refusing an unregistered worktree")

    co = checkout("registered-wait")
    head = commit(co, "a.txt")
    write_graph(co, head)
    lanegraph.write_stamp(co, head)
    try:
        lanegraph.wait(co, timeout=1)
    except lanegraph.GraphError as error:
        failures.append(f"registered control refused: {error}")
    nested = os.path.join(co, "nested")
    os.mkdir(nested)
    try:
        lanegraph.wait(nested, timeout=1, argv=[os.path.join(BOX, "absent-builder")])
    except lanegraph.GraphError as error:
        if "registered worktree" not in str(error):
            failures.append(f"nested checkout: wrong refusal: {error}")
    else:
        failures.append("nested checkout accepted as a registered worktree")
    if os.listdir(nested):
        failures.append("nested checkout: wait wrote before refusing")


def main():
    wait_registration_cases()
    if sys.argv[1:] == ["--wait-registration"]:
        for failure in failures:
            print(failure)
        print(f"lanegraph registration: 4 cases, {len(failures)} failure(s)")
        return 1 if failures else 0
    co = checkout("empty")
    refused(fake("zero", 'mkdir -p graphify-out; echo \'{"nodes": []}\' > graphify-out/graph.json\n'),
            co, "a run that exited 0 with a graph of zero nodes")
    refused(fake("garbage", "mkdir -p graphify-out; echo not-json > graphify-out/graph.json\n"),
            co, "an unreadable graph.json")
    refused(os.path.join(BOX, "no-such-graphify"), co, "a graphify that is not there")

    # A failed run over a graph that is still readable: only the exit status can refuse it, the way
    # graphify refuses to shrink a graph and leaves the old one in place.
    co = checkout("kept")
    why = refused(fake("fails-over-good", 'mkdir -p graphify-out; echo \'{"nodes": [{"id": "a"}]}\' '
                       "> graphify-out/graph.json; exit 3\n"),
                  co, "a non-zero exit that left a readable graph behind")
    if why and "exit 3" not in why:
        failures.append(f"a failed run's refusal does not name its exit status: {why}")

    # A timeout kills the whole session, extraction workers included, never only the parent.
    co = checkout("slow")
    marker = os.path.join(BOX, "worker.pid")
    slow = fake("slow", f"sleep 60 & echo $! > {marker}\nwait\n")
    t0 = time.monotonic()
    why = refused(slow, co, "a run past its timeout", timeout=1.5)
    if time.monotonic() - t0 > 20:
        failures.append("a timed-out rebuild was waited for well past its timeout")
    if why and "killed" not in why:
        failures.append(f"a timeout did not say it killed the run: {why}")
    try:
        with open(marker) as fh:
            worker = int(fh.read())
        time.sleep(0.3)
        try:
            os.kill(worker, 0)
            failures.append(f"the timed-out run's worker {worker} still lives")
            os.kill(worker, 9)
        except ProcessLookupError:
            pass
    except (OSError, ValueError) as e:
        failures.append(f"control: the slow fake never started its worker ({e})")

    # Positive control: a run that writes a graph with nodes passes, and the log says where/when.
    co = checkout("good")
    good = fake("good", 'mkdir -p graphify-out; echo \'{"nodes": [{"id": "a"}]}\' > graphify-out/graph.json\n')
    try:
        nodes, _ = lanegraph.rebuild(co, argv=[good, "update", "."])
        if nodes != 1:
            failures.append(f"control: a one-node graph counted {nodes}")
    except lanegraph.GraphError as e:
        failures.append(f"control: a good run was refused: {e}")
    with open(lanegraph.LOG) as fh:
        logged = fh.read()
    real = os.path.realpath(co)
    starts = [ln for ln in logged.splitlines() if f"start cwd={real} " in ln]
    ends = [ln for ln in logged.splitlines() if f"end cwd={real} exit=0" in ln]
    if not starts or not ends or not starts[0].startswith("[20"):
        failures.append(f"the log lacks a timestamped start and end naming {real}: {logged[-500:]!r}")

    freshness_cases()
    background_cases()
    real_graphify_cases()

    for f in failures:
        print(f)
    print(f"lanegraph: {len(failures)} failure(s)")
    return 1 if failures else 0


def commit(co, name):
    with open(os.path.join(co, name), "w") as fh:
        fh.write(name + "\n")
    for args in (["add", name], ["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "-m",
                                 name]):
        subprocess.run(["git", *args], cwd=co, check=True, capture_output=True)
    return subprocess.run(["git", "rev-parse", "HEAD"], cwd=co, capture_output=True, text=True,
                          check=True).stdout.strip()


# A stand-in that records the commit it built, as graphify writes `built_at_commit` last.
STAMPING = ('mkdir -p graphify-out; h=$(git rev-parse HEAD); '
            'printf \'{"nodes": [{"id": "a"}], "built_at_commit": "%s"}\' "$h" '
            '> graphify-out/graph.json\n')


def write_graph(co, built, pad=0):
    os.makedirs(os.path.join(co, "graphify-out"), exist_ok=True)
    body = '{"nodes": [' + ",".join(['{"id": "n"}'] * pad) + "]"
    if built is not None:
        body += f', "built_at_commit": "{built}"'
    with open(lanegraph.graph_json(co), "w") as fh:
        fh.write(body + "}")


def freshness_cases():
    co = checkout("fresh")
    head = commit(co, "a.txt")
    ok, why = lanegraph.freshness(co)
    if ok or "no graph" not in why:
        failures.append(f"a checkout with no graph read as fresh: {ok} {why}")
    # graph.json's own built_at_commit is never the answer: graphify leaves it on an older commit
    # whenever a commit changes no topology. Only lanegraph's stamp counts.
    write_graph(co, head, pad=40000)
    ok, why = lanegraph.freshness(co)
    if ok or "stamp" not in why:
        failures.append(f"a graph lanegraph never stamped read as fresh from its own "
                        f"built_at_commit: {ok} {why}")
    lanegraph.write_stamp(co, head)
    if lanegraph.stamped_commit(co) != head:
        failures.append(f"stamped_commit misread the stamp: {lanegraph.stamped_commit(co)}")
    ok, why = lanegraph.freshness(co)
    if not ok:
        failures.append(f"a graph stamped at HEAD was refused: {why}")
    # Another writer replaced graph.json after the stamp: the stamp no longer speaks for it.
    write_graph(co, head, pad=3)
    ok, why = lanegraph.freshness(co)
    if ok or "changed" not in why:
        failures.append(f"a graph rewritten after its stamp read as fresh: {ok} {why}")
    lanegraph.write_stamp(co, head)
    moved = commit(co, "b.txt")
    ok, why = lanegraph.freshness(co)
    if ok or head[:12] not in why or moved[:12] not in why:
        failures.append(f"a graph behind HEAD was not refused naming both commits: {ok} {why}")
    with open(lanegraph.stamp_path(co), "w") as fh:
        fh.write("not a stamp\n")
    ok, why = lanegraph.freshness(co)
    if ok or "stamp" not in why:
        failures.append(f"an unreadable stamp was not refused for it: {ok} {why}")
    plain = os.path.join(BOX, "not-git")
    os.makedirs(os.path.join(plain, "graphify-out"))
    write_graph(plain, head)
    lanegraph.write_stamp(plain, head)
    ok, why = lanegraph.freshness(plain)
    if ok:
        failures.append("a graph in a directory with no git HEAD read as fresh")

    # A failed build never moves the stamp: HEAD moved, the build failed, the graph stays stale.
    co = checkout("failstamp")
    first = commit(co, "a.txt")
    write_graph(co, first, pad=1)
    lanegraph.write_stamp(co, first)
    commit(co, "b.txt")
    refused(fake("fails-untouched", "exit 4\n"), co, "a failing build")
    if lanegraph.stamped_commit(co) != first or lanegraph.freshness(co)[0]:
        failures.append(f"a failed build moved the stamp: {lanegraph.stamped_commit(co)}")

    # GRAPHIFY_OUT moves graphify's output; a build that wrote elsewhere must not stamp the old
    # graph.json as current, so the build runs with it unset.
    co = checkout("outvar")
    first = commit(co, "a.txt")
    write_graph(co, first, pad=1)
    commit(co, "b.txt")
    elsewhere = os.path.join(BOX, "elsewhere-out")
    honours = fake("honours-out", 'out="${GRAPHIFY_OUT:-graphify-out}"; mkdir -p "$out"; '
                                  'echo \'{"nodes": [{"id": "a"}, {"id": "b"}]}\' > "$out/graph.json"\n')
    saved = os.environ.get("GRAPHIFY_OUT")
    os.environ["GRAPHIFY_OUT"] = elsewhere
    try:
        lanegraph.rebuild(co, argv=[honours, "update", "."])
    except lanegraph.GraphError as e:
        failures.append(f"control: a build under GRAPHIFY_OUT was refused: {e}")
    finally:
        if saved is None:
            os.environ.pop("GRAPHIFY_OUT")
        else:
            os.environ["GRAPHIFY_OUT"] = saved
    if os.path.exists(elsewhere) or lanegraph.node_count(co) != 2:
        failures.append("a build under GRAPHIFY_OUT wrote its graph outside the checkout's "
                        "graphify-out, and the old graph.json was stamped as current")


def background_cases():
    stamping = fake("stamping", STAMPING)
    co = checkout("bg")
    commit(co, "a.txt")
    # A rebuild already holds the lock: a second request queues and returns at once.
    with lanegraph.held(co):
        t0 = time.monotonic()
        got = lanegraph.rebuild_loop(co, argv=[stamping, "update", "."])
        if got != "queued" or time.monotonic() - t0 > 5:
            failures.append(f"a rebuild requested while one runs did not queue at once: {got}")
        if not os.path.exists(lanegraph.pending_path(co)):
            failures.append("a queued rebuild left no pending marker for the running one")
    got = lanegraph.rebuild_loop(co, argv=[stamping, "update", "."])
    ok, why = lanegraph.freshness(co)
    if got != "built" or not ok or os.path.exists(lanegraph.pending_path(co)):
        failures.append(f"the loop did not build the pending rebuild to HEAD: {got} {ok} {why}")

    # A commit landing DURING a build, where the build stamps the HEAD it sees at its end: the
    # graph reads fresh but was extracted from the older tree, so the queued request must still
    # build once more.
    count = os.path.join(BOX, "late-builds")
    late = fake("late", f"echo x >> {count}; sleep 2\n" + STAMPING)
    co2 = checkout("late")
    commit(co2, "a.txt")
    runner = subprocess.Popen([sys.executable, "-B", lanegraph.__file__, "rebuild-loop", co2,
                               "--log", lanegraph.LOG, "--argv", json.dumps([late, "update", "."])])
    time.sleep(0.8)
    commit(co2, "b.txt")
    queued = lanegraph.rebuild_loop(co2, argv=[late, "update", "."])
    runner.wait(timeout=60)
    with open(count) as fh:
        builds = len(fh.read().split())
    if queued != "queued" or builds != 2:
        failures.append(f"a request queued mid-build did not get its own build ({queued}, "
                        f"{builds} build(s), want 2)")

    # Detached, as the hooks start it: wait() returns once the graph is at HEAD.
    head = commit(co, "b.txt")
    pid = lanegraph.rebuild_bg(co, argv=[stamping, "update", "."])
    if not isinstance(pid, int) or pid <= 1:
        failures.append(f"rebuild_bg returned no pid: {pid!r}")
    try:
        lanegraph.wait(co, timeout=60, argv=[stamping, "update", "."])
    except lanegraph.GraphError as e:
        failures.append(f"wait did not see the background rebuild finish: {e}")
    if lanegraph.stamped_commit(co) != head:
        failures.append("after wait the graph is not at HEAD")
    # wait with nothing running and a stale graph builds it itself.
    head = commit(co, "c.txt")
    try:
        lanegraph.wait(co, timeout=60, argv=[stamping, "update", "."])
    except lanegraph.GraphError as e:
        failures.append(f"wait did not rebuild a stale graph nobody was rebuilding: {e}")
    if lanegraph.stamped_commit(co) != head:
        failures.append("wait returned with the graph still behind HEAD")
    # A rebuild that never reaches HEAD, because HEAD moves during every build: wait fails loud,
    # bounded.
    moving = fake("moving", STAMPING + 'echo x >> moved.txt; git add moved.txt; '
                                       'git -c user.email=t@t -c user.name=t commit -q -m moved\n')
    commit(co, "d.txt")
    t0 = time.monotonic()
    try:
        lanegraph.wait(co, timeout=3, argv=[moving, "update", "."])
        failures.append("wait accepted a graph that never reached HEAD")
    except lanegraph.GraphError as e:
        if "HEAD" not in str(e):
            failures.append(f"wait's refusal does not say the graph is behind HEAD: {e}")
    if time.monotonic() - t0 > 30:
        failures.append("wait ran far past its timeout")


def write_text(co, rel, text):
    path = os.path.join(co, rel)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as fh:
        fh.write(text)


def commit_text(co, rel, text):
    write_text(co, rel, text)
    for args in (["add", rel], ["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "-m",
                                rel]):
        subprocess.run(["git", *args], cwd=co, check=True, capture_output=True)


def builds(co):
    """Builds of `co` the log has started, by its `start cwd=` lines."""
    try:
        with open(lanegraph.LOG) as fh:
            return sum(f"start cwd={os.path.realpath(co)} " in ln for ln in fh)
    except FileNotFoundError:
        return 0


def real_graphify_cases():
    """The real graphify leaves graph.json untouched, its built_at_commit on the older commit, when
    a commit changes no topology: a function body edited in place, or a file it does not index. One
    build must still read fresh, wait must then return without building, and a background loop
    must build once, never BG_ROUNDS times."""
    if shutil.which(lanegraph.GRAPHIFY) is None:
        failures.append(f"real graphify ({lanegraph.GRAPHIFY}) is not on PATH: the cases where it "
                        "leaves graph.json untouched cannot run")
        return
    co = checkout("real")
    write_text(co, ".gitignore", "graphify-out/\n")
    commit_text(co, "pkg/a.py", "def alpha():\n    return beta()\n\n\ndef beta():\n    return 1\n")
    try:
        lanegraph.rebuild(co)
    except lanegraph.GraphError as e:
        failures.append(f"control: real graphify could not build a two-function repo: {e}")
        return
    if not lanegraph.freshness(co)[0]:
        failures.append(f"a first real build is not fresh: {lanegraph.freshness(co)[1]}")
    for label, rel, text in (
            ("a file graphify does not index", "notes.txt", "hello\n"),
            ("a function body edited in place", "pkg/a.py",
             "def alpha():\n    return beta()\n\n\ndef beta():\n    return 2\n")):
        st = os.stat(lanegraph.graph_json(co))
        commit_text(co, rel, text)
        n0 = builds(co)
        got = lanegraph.rebuild_loop(co)
        after = os.stat(lanegraph.graph_json(co))
        if (st.st_mtime_ns, st.st_size, st.st_ino) != (after.st_mtime_ns, after.st_size,
                                                       after.st_ino):
            failures.append(f"control: graphify rewrote graph.json for {label}; this case no "
                            "longer exercises outputs left untouched")
        ok, why = lanegraph.freshness(co)
        if got != "built" or builds(co) - n0 != 1 or not ok:
            failures.append(f"after a commit changing {label}, the background loop returned {got!r} "
                            f"after {builds(co) - n0} build(s), want 'built' after 1; fresh={ok} "
                            f"({why})")
        n0, t0 = builds(co), time.monotonic()
        try:
            lanegraph.wait(co, timeout=30)
        except lanegraph.GraphError as e:
            failures.append(f"wait failed on a graph just built at HEAD ({label}): {e}")
        if builds(co) != n0 or time.monotonic() - t0 > 5:
            failures.append(f"wait did not return at once on a graph just built at HEAD ({label}): "
                            f"{builds(co) - n0} build(s), {time.monotonic() - t0:.1f}s")
    # Stale, nobody building: wait builds once, then returns.
    commit_text(co, "notes.txt", "hello again\n")
    n0 = builds(co)
    try:
        lanegraph.wait(co, timeout=120)
    except lanegraph.GraphError as e:
        failures.append(f"wait never saw a topology-unchanged commit's graph as fresh: {e}")
    if builds(co) - n0 != 1:
        failures.append(f"wait ran {builds(co) - n0} build(s) for one stale commit, want 1")


if __name__ == "__main__":
    sys.exit(main())
