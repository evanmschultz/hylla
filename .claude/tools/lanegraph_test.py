"""lanegraph.rebuild refuses every way a graph can be missing, empty or unfinished, and logs where
and when it ran. The real-graphify cases live in land_test.py and lanes_test.py."""

import atexit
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


def main():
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

    for f in failures:
        print(f)
    print(f"lanegraph: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
