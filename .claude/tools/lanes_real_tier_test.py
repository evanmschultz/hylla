"""A run of the real-desktop tier killed mid-case leaves nothing running, and nothing the next
run cannot end.

SIGKILL runs no handler in the killed run. Its real desktop is launched with the run as its owner
(`lanes.launch_app(owner=...)`), so the owner watch, a process of its own, quits the desktop and
releases its lane when the run dies (DL-663). The run's notes and box are still left, and the next
run clears them (`reclaim_killed_runs`). This runs the declare suite's one real case as a child,
held once its real desktop answers (HOLD_VAR), kills the child with SIGKILL, checks the desktop
is gone within QUIT_S, then runs the same case again: it must pass, say it cleared the killed
run, and leave no box.

The real tier's own SKIP and REQUIRE rules hold here: without a declared scratch root and build
dir it SKIPs, loudly, and the gate's tool-suites step (REQUIRE_VAR) makes that a failure. Nothing
is signalled but the child this suite started and, at the end, a desktop of this checkout's own
build that the child said it launched.

    python3 -B .claude/tools/lanes_real_tier_test.py
"""

import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time

TOOLS = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, TOOLS)
# Read before the declare suite confines this process to its own box: each child is a run of
# its own, as the gate starts one.
ENV = dict(os.environ)
import lanes_declare_test as dt  # noqa: E402
import lanetest  # noqa: E402

# Each child is a run of its own, and the report is this suite's alone.
ENV.pop(lanetest.SUITE_REPORT_VAR, None)
SUITE = os.path.join(TOOLS, "lanes_declare_test.py")
CASES_VAR = "LANES_REAL_TIER_TEST_CASES"
CASE = "declares_on_the_real_desktop_and_only_on_its_own_lane"
# A cold build of the desktop and its front end, on a loaded machine.
START_S = 1800
# The owner watch's poll, then the release's TERM grace and KILL grace (`lanetest.TERM_GRACE_S`),
# with room for a loaded machine.
QUIT_S = 60

failures = []


def fail(msg):
    failures.append(msg)


def child_env(**extra):
    return {**ENV, dt.CASES_VAR: CASE, **extra}


def held(log_path, hold):
    """The child's run of CASE, held once its real desktop answers. Returns (child, what it said
    it launched); the child is still running."""
    log = open(log_path, "w", encoding="utf-8")
    child = subprocess.Popen([sys.executable, "-B", SUITE], stdout=log, stderr=subprocess.STDOUT,
                             env=child_env(**{dt.HOLD_VAR: hold}))
    log.close()
    deadline = time.monotonic() + START_S
    while not os.path.isfile(hold):
        if child.poll() is not None:
            with open(log_path, encoding="utf-8") as fh:
                raise AssertionError(f"the held run exited {child.returncode} before its real "
                                     f"desktop answered:\n{fh.read()[-4000:]}")
        if time.monotonic() >= deadline:
            child.kill()
            child.wait()
            raise lanetest.BoundExpired(f"the held run's real desktop never answered in "
                                        f"{START_S}s")
        time.sleep(1)
    with open(hold, encoding="utf-8") as fh:
        return child, json.load(fh)


def leftover_runs(app):
    """True while the killed run's desktop is a process of the bundle it was launched from."""
    return dt._inside(app["pid"], dt._exe_dir(app["bundle"]))


def quit_within(app, wait_s, running=leftover_runs):
    """Whether the killed run's desktop is gone within `wait_s`: still running is the guarantee
    under test failing, which the case says, never a deadline."""
    deadline = time.monotonic() + wait_s
    while running(app) and time.monotonic() < deadline:
        time.sleep(0.5)
    return not running(app)


def next_run(timeout=START_S):
    """The run after a killed one, the same case again. One that does not end is the tooling's
    own hang, a plain failure."""
    return subprocess.run([sys.executable, "-B", SUITE], capture_output=True, text=True,
                          env=child_env(), timeout=timeout)


def a_lingering_desktop_and_a_hung_next_run_are_plain_failures():
    """A desktop still running after its owner died is the guarantee under test, and the next
    run not ending is this tooling's hang: both are plain failures, never a deadline the gate may
    re-run. No real desktop is needed to see either."""
    got = None
    try:
        got = quit_within({"pid": 0}, 0, running=lambda _: True)
    except Exception as e:  # noqa: BLE001 - only the outcome is checked
        got = e
    if got is not False:
        fail(f"a desktop that never quit gave {got!r}, not False for the case to fail on")
    try:
        next_run(timeout=0.001)
    except lanetest.BoundExpired as e:
        fail(f"a next run that did not end is a deadline: {e}")
    except subprocess.TimeoutExpired:
        pass
    else:
        fail("control: the next run ended within 1 ms")


def a_killed_run_leaves_nothing_the_next_run_cannot_end():
    work = tempfile.mkdtemp(prefix="lanes-real-tier-test-")
    app = None
    try:
        child, app = held(os.path.join(work, "held.log"), os.path.join(work, "held.json"))
        if not leftover_runs(app):
            return fail(f"control: the held run's desktop {app} is not running")
        os.kill(child.pid, signal.SIGKILL)
        child.wait()
        if not quit_within(app, QUIT_S):
            fail(f"the killed run's desktop {app} still runs {QUIT_S}s after its owner died: "
                 "the owner watch did not quit it")
        again = next_run()
        out = again.stdout + again.stderr
        with open(os.path.join(work, "again.log"), "w", encoding="utf-8") as fh:
            fh.write(out)
        if again.returncode != 0:
            fail(f"the run after a killed one failed (exit {again.returncode}):\n{out[-4000:]}")
        if "a killed run's" not in out:
            fail(f"the run after a killed one did not say it ended the killed run's desktop:\n"
                 f"{out[-2000:]}")
        if leftover_runs(app):
            fail(f"the killed run's desktop {app} still runs after the next run")
        if os.path.exists(app["box"]):
            fail(f"the killed run's box {app['box']} was left")
    finally:
        # Whatever a red run left: the killed run's desktop and what it left holding its box,
        # each only while it is a process of that bundle.
        if app is not None and os.path.isdir(app["box"]):
            dt._term_inside({app["pid"]} | dt._holding(app["box"]), dt._exe_dir(app["bundle"]))
        elif app is not None:
            dt._term_inside({app["pid"]}, dt._exe_dir(app["bundle"]))
        if app is not None and os.path.basename(app["box"]).startswith(dt.BOX_PREFIX):
            shutil.rmtree(app["box"], ignore_errors=True)
        shutil.rmtree(work, ignore_errors=True)


def main():
    cases = [a_lingering_desktop_and_a_hung_next_run_are_plain_failures]
    if dt.REAL_ROOT is None or dt.desktops_tauri_target() is None:
        why = "no scratch root declared" if dt.REAL_ROOT is None else "no CARGO_TARGET_DIR"
        if os.environ.get(dt.REQUIRE_VAR):
            fail(f"the killed-run case must run here ({dt.REQUIRE_VAR} is set), but {why}")
        else:
            print(f"SKIP lanes_real_tier: {why}; run it with the gate's CARGO_TARGET_DIR and a "
                  "declared scratch root")
    else:
        cases.append(a_killed_run_leaves_nothing_the_next_run_cannot_end)
    ended = lanetest.run_cases(cases, failures, CASES_VAR)
    return lanetest.finish_cases("lanes_real_tier", CASES_VAR, ended, failures)


if __name__ == "__main__":
    sys.exit(main())
