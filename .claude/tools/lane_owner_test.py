"""The hook `.claude/hooks/lane_owner.py`: the jobs an agent launched are released when that agent
stops, and never a job another live agent, or the session itself, also launched. It lives here, in
`.claude/tools/`, so the gate's tool-suites tier runs it.

The hook runs as Claude Code runs it: a subprocess fed one recorded event on stdin. The jobs are
real lanetest jobs under a throwaway scratch root, their processes real `sleep`s recorded as `app`
and `frontend`, so "released" means those processes are gone and the test dir deleted.
"""

import atexit
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

TOOLS = os.path.dirname(os.path.abspath(__file__))
HOOKS = os.path.join(os.path.dirname(TOOLS), "hooks")
HOOK = os.path.join(HOOKS, "lane_owner.py")
sys.path.insert(0, TOOLS)
sys.path.insert(0, HOOKS)
import lanetest  # noqa: E402
import reap  # noqa: E402

BOX = tempfile.mkdtemp(dir="/private/tmp", prefix="lane-owner-test-")
atexit.register(shutil.rmtree, BOX, True)
os.environ[reap.CONFINE_VAR] = BOX
os.environ.pop(reap.REQUIRE_MOUNT_VAR, None)
os.environ.pop(reap.SESSION_ROOT_VAR, None)
ROOT = os.path.join(BOX, "root")
os.mkdir(ROOT)
with open(os.devnull, "w") as null:
    saved, sys.stderr = sys.stderr, null
    try:
        reap.init_root(ROOT, repo="/nonexistent-repo")
    finally:
        sys.stderr = saved
os.environ[reap.SCRATCH_VAR] = ROOT
SCRATCH = os.path.join(BOX, "scratchpad")
os.mkdir(SCRATCH)
TRACE = Path(BOX) / "boundary-trace.jsonl"
BOOTSTRAP = Path(BOX) / "boundary-bootstrap.py"
# Each interpreter needs the same probes: the hook detaches release into a fresh Python process.
BOOTSTRAP.write_text(r'''
import fcntl
import itertools
import json
import os
import runpy
import subprocess
import sys
import time

trace, target_label, target = sys.argv[1:4]
sys.argv = sys.argv[3:]
sys.path[0] = os.path.dirname(os.path.abspath(target))
serial = itertools.count()
known = {
    "lane_owner.py": {"main", "record", "release_agent", "_release_one", "__enter__"},
    "lanetest.py": {"main", "release", "_stop", "_ps", "identity", "executable",
                    "_end_leftovers", "_release_sims", "build_dir_orphans", "lease_leftovers",
                    "_term_all", "_stop_strays", "lsof_run"},
    "lanes.py": {"queue_state", "end_dead_runs_leftovers", "end_leftovers",
                 "sim_reconcile", "_sim_reconcile_locked"},
    "devices.py": {"_run", "list_devices", "sim_sweep", "companion_sweep", "alive"},
    "reap.py": {"lsof_snapshot"},
}


def boundary():
    labels = []
    frame = sys._getframe(1)
    while frame is not None:
        file = os.path.basename(frame.f_code.co_filename)
        name = frame.f_code.co_name
        if name in known.get(file, ()):
            labels.append(file[:-3] + "." + name)
        frame = frame.f_back
    return "/".join(reversed(labels)) or target_label


def emit(event, operation, label, **result):
    row = {"event": event, "operation_id": operation, "boundary": label,
           "pid": os.getpid(), "monotonic": time.monotonic(), **result}
    fd = os.open(trace, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
    try:
        os.write(fd, (json.dumps(row) + "\n").encode("utf-8"))
    finally:
        os.close(fd)


def traced(kind, call, args, kwargs):
    operation = next(serial)
    label = boundary()
    emit(kind + "-start", operation, label)
    try:
        result = call(*args, **kwargs)
    except BaseException as error:
        emit(kind + "-exception", operation, label, exception=type(error).__name__)
        raise
    emit(kind + "-end", operation, label,
         **({"returncode": result.returncode} if kind == "run" else {}))
    return result


real_run = subprocess.run
real_flock = fcntl.flock


def run(*args, **kwargs):
    return traced("run", real_run, args, kwargs)


def flock(*args, **kwargs):
    return traced("flock", real_flock, args, kwargs)


class Popen(subprocess.Popen):
    def __init__(self, args, *positional, **kwargs):
        # Only the hook's exact detached release gets a bootstrap; all I/O and spawn options pass on.
        if (target_label == "hook" and isinstance(args, list) and len(args) == 5
                and args[:2] == [sys.executable, "-B"] and args[3] == "release"
                and args[2] == os.path.join(os.path.dirname(target), "..", "tools", "lanetest.py")
                and sys._getframe(1).f_code.co_name == "_release_one"
                and sys._getframe(1).f_code.co_filename == target):
            args = [*args[:2], __file__, trace, "release", *args[2:]]
        super().__init__(args, *positional, **kwargs)


subprocess.run = run
subprocess.Popen = Popen
fcntl.flock = flock
operation = next(serial)
emit("target-start", operation, target_label)
try:
    runpy.run_path(target, run_name="__main__")
except BaseException as error:
    result = {"exception": type(error).__name__}
    if isinstance(error, SystemExit):
        if error.code is None or isinstance(error.code, int):
            result["exit_code"] = error.code
        else:
            result["exit_code_type"] = type(error.code).__name__
    emit("target-exception", operation, target_label, **result)
    raise
finally:
    emit("target-end", operation, target_label)
''', encoding="utf-8")


def hook_command():
    return [sys.executable, "-B", str(BOOTSTRAP), str(TRACE), "hook", HOOK]


TAG = str(os.getpid())
SESSION = "sess-" + TAG
spawned = []
failures = []


def fail(msg):
    failures.append(msg)


@atexit.register
def cleanup():
    for pid in spawned:
        try:
            os.kill(pid, 9)
        except ProcessLookupError:
            pass


def alive(pid):
    state = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)], capture_output=True, text=True)
    return bool(state.stdout.strip()) and not state.stdout.strip().startswith("Z")


def hook(event, env=None):
    """Runs the hook on one event. Returns (exit code, stdout, stderr)."""
    event = {"session_id": SESSION, "cwd": "/x", "scratchpad_dir": SCRATCH, **event}
    p = subprocess.run(hook_command(), input=json.dumps(event), capture_output=True,
                       text=True, timeout=60, env=env)
    return p.returncode, p.stdout, p.stderr


def bash(command, agent=None, event_name="PostToolUse", background=False, interrupted=False):
    """One Bash call as Claude Code reports it. PostToolUse fires only for a call that succeeded;
    a failed one fires PostToolUseFailure with `error` (code.claude.com/docs/en/hooks,
    "PostToolUse input", "PostToolUseFailure input")."""
    tool_input = {"command": command}
    if background:
        tool_input["run_in_background"] = True
    event = {"hook_event_name": event_name, "tool_name": "Bash", "tool_input": tool_input,
             "tool_use_id": "toolu_x"}
    if event_name == "PostToolUse":
        event["tool_response"] = {"stdout": "launched", "stderr": "", "interrupted": interrupted,
                                  "isImage": False}
    elif event_name == "PostToolUseFailure":
        event.update(error="Exit code 1\nlanes.py: refused", is_interrupt=False)
    if agent:
        event.update(agent_id=agent, agent_type="general-purpose")
    return hook(event)


def stop(agent):
    return hook({"hook_event_name": "SubagentStop", "stop_hook_active": False, "agent_id": agent,
                 "agent_type": "general-purpose", "last_assistant_message": "done"})


def job_running(job):
    """The job's test dir with two real recorded processes: its app and its front end."""
    lanetest.ensure(job, ROOT)
    pids = [lanetest.spawn(job, ["/bin/sleep", "300"], role, ROOT) for role in ("app", "frontend")]
    spawned.extend(pids)
    return pids


def released_within(job, pids, seconds=60):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if not any(alive(p) for p in pids) and not os.path.lexists(lanetest.testdir(job, ROOT)):
            return True
        time.sleep(0.2)
    # Capture before atexit removes the fixture log and hides detached cleanup errors.
    log = Path(SCRATCH) / "lane_owner.log"
    try:
        release_output = log.read_text(encoding="utf-8", errors="replace")
    except OSError as error:
        release_output = f"{type(error).__name__}: {error}"
    try:
        boundary_trace = TRACE.read_text(encoding="utf-8", errors="replace")
    except OSError as error:
        boundary_trace = type(error).__name__
    live_pids = [pid for pid in pids if alive(pid)]
    testdir = lanetest.testdir(job, ROOT)
    diagnostic = {
        "job": job,
        "live_recorded_pids": live_pids,
        "recorded_processes_ended": not live_pids,
        "testdir": testdir,
        "testdir_exists": os.path.lexists(testdir),
        "detached_release_log": str(log),
        "detached_release_output": release_output,
        "boundary_trace": boundary_trace,
    }
    print("lane_owner detached release diagnostic: " + json.dumps(diagnostic), flush=True)
    return False


def launch(job):
    return f"cd /x && PATH=/a:$PATH python3 -B .claude/tools/lanes.py app {job} --backend main"


# --------------------------------------------------------------------- which commands are read
import lane_owner  # noqa: E402

for command, want in (
    ("python3 -B .claude/tools/lanes.py app dock --backend main", [("launch", "dock")]),
    (launch("dock"), [("launch", "dock")]),
    ("python3 -B /abs/.claude/tools/lanes.py --repo /r sim dock --app a --bundle-id b",
     [("launch", "dock")]),
    ("python3 -B .claude/tools/lanes.py pair dock --port 9", [("launch", "dock")]),
    ("python3 -B .claude/tools/lanes.py declare dock lst --port 9", [("launch", "dock")]),
    ("python3 -B .claude/tools/focus.py open-binary /b --bundle-id x --job dock",
     [("launch", "dock")]),
    ("python3 -B .claude/tools/focus.py open-binary /b --job=dock --bundle-id x",
     [("launch", "dock")]),
    ("python3 -B .claude/tools/lanes.py release dock", [("release", "dock")]),
    ("python3 -B .claude/tools/lanetest.py release dock", [("release", "dock")]),
    ("python3 -B .claude/tools/lanes.py app a && python3 -B .claude/tools/lanes.py release b",
     [("launch", "a"), ("release", "b")]),
    # A launch counts only where the line's success proves it succeeded: everything after it is
    # joined by `&&`. A release always counts, since dropping a claim can only keep a job running.
    ("python3 -B .claude/tools/lanes.py app dock && echo ok", [("launch", "dock")]),
    ("python3 -B .claude/tools/lanes.py app dock || true", []),
    ("python3 -B .claude/tools/lanes.py app dock; echo done", []),
    ("python3 -B .claude/tools/lanes.py app dock | cat", []),
    ("python3 -B .claude/tools/lanes.py app dock &", []),
    ("python3 -B .claude/tools/lanes.py app dock\necho done", []),
    ("python3 -B .claude/tools/lanes.py app dock && false || true", []),
    ("python3 -B .claude/tools/lanes.py release dock || true", [("release", "dock")]),
    ("python3 -B .claude/tools/lanes.py declare dock lst --check", []),
    ("python3 -B .claude/tools/lanes.py new dock --card c", []),
    ("rg 'lanes.py app dock' .claude", []),
    ("echo python3 -B .claude/tools/lanes.py app dock", []),
    ("git log --oneline -1", []),
):
    got = lane_owner.claims(command)
    if got != want:
        fail(f"claims({command!r}) = {got}, want {want}")

# --------------------------------------------------------------------- the agent's own job goes
job = f"lo{TAG}-own"
code, out, err = bash(launch(job), agent="agent-a")
if code != 0 or out.strip():
    fail(f"recording a launch printed or failed: {code} {out!r} {err!r}")
pids = job_running(job)
code, out, err = stop("agent-b")
time.sleep(1)
if not all(alive(p) for p in pids):
    fail("another agent's stop released a job it never launched")
code, out, err = stop("agent-a")
if code != 0:
    fail(f"SubagentStop exited {code}: {err!r}")
if not released_within(job, pids):
    fail(f"the agent stopped and its job still runs: {[p for p in pids if alive(p)]} {err!r}")

# --------------------------------------------------------------------- a job two agents launched
job = f"lo{TAG}-shared"
bash(launch(job), agent="agent-a")
bash(launch(job), agent="agent-c")
pids = job_running(job)
stop("agent-a")
time.sleep(1)
if not all(alive(p) for p in pids):
    fail("one agent's stop released a job another live agent also launched")
stop("agent-c")
if not released_within(job, pids):
    fail("the last agent of a shared job stopped and the job still runs")

# --------------------------------------------------------------------- the session launched it too
job = f"lo{TAG}-session"
bash(launch(job))
bash(launch(job), agent="agent-a")
pids = job_running(job)
stop("agent-a")
time.sleep(1)
if not all(alive(p) for p in pids):
    fail("an agent's stop released a job the session itself launched")
lanetest.release(job, ROOT, sims=False)

# --------------------------------------------------------------------- released, then relaunched
job = f"lo{TAG}-handed"
bash(launch(job), agent="agent-a")
bash(f"python3 -B .claude/tools/lanes.py release {job}", agent="agent-a")
bash(launch(job), agent="agent-d")
pids = job_running(job)
stop("agent-a")
time.sleep(1)
if not all(alive(p) for p in pids):
    fail("an agent that released its job, stopping, released the next agent's launch of it")
lanetest.release(job, ROOT, sims=False)

# ------------------------------------------- a launch the hook never saw succeed claims nothing
# A job started where the hook cannot see it (a script, `bash -c`, the developer, before the hook
# was wired), then an agent's launch of the same job that was denied, refused, failed,
# interrupted, sent to the background, or whose exit a later command hides: that agent's stop must
# leave the job alone, since it never held it.
for why, run in (
        ("asked before permission (PreToolUse)", lambda j: bash(launch(j), "agent-x", "PreToolUse")),
        ("failed (PostToolUseFailure)", lambda j: bash(launch(j), "agent-x", "PostToolUseFailure")),
        ("interrupted", lambda j: bash(launch(j), "agent-x", interrupted=True)),
        ("in the background", lambda j: bash(launch(j), "agent-x", background=True)),
        ("hidden by `|| true`", lambda j: bash(launch(j) + " || true", "agent-x")),
):
    job = f"lo{TAG}-unseen{abs(hash(why)) % 10_000}"
    pids = job_running(job)
    run(job)
    code, out, err = stop("agent-x")
    time.sleep(1)
    if not all(alive(p) for p in pids) or not os.path.isdir(lanetest.testdir(job, ROOT)):
        fail(f"an agent whose launch was {why} released a job it never held")
    if code != 0:
        fail(f"SubagentStop exited {code} over a job it never held ({why}): {err!r}")
    lanetest.release(job, ROOT, sims=False)

# ------------------------------------- a response that does not say "not interrupted" claims none
# Bash's `tool_response` carries `interrupted`; one without it proves nothing ran to completion.
for response in ({"stdout": "launched", "stderr": "", "isImage": False}, {}, None):
    event = {"hook_event_name": "PostToolUse", "tool_name": "Bash",
             "tool_input": {"command": launch("x")}, "tool_response": response}
    if lane_owner.succeeded(event):
        fail(f"a tool_response without interrupted=False counted as success: {response!r}")

# ------------------------------------------------- PreToolUse never claims, whatever it carries
# Gated on the event name itself, never only on `succeeded()`: a PreToolUse shaped like a success
# still fires before permission and before the command runs.
job = f"lo{TAG}-pretool"
pids = job_running(job)
hook({"hook_event_name": "PreToolUse", "tool_name": "Bash", "agent_id": "agent-p",
      "agent_type": "general-purpose", "tool_input": {"command": launch(job)},
      "tool_response": {"stdout": "", "stderr": "", "interrupted": False, "isImage": False}})
if os.path.exists(os.path.join(lanetest.testdir(job, ROOT), lane_owner.CLAIMS)):
    fail("a PreToolUse event recorded a claim")
stop("agent-p")
time.sleep(1)
if not all(alive(p) for p in pids):
    fail("an agent whose launch was only seen at PreToolUse released the job at its stop")
lanetest.release(job, ROOT, sims=False)

# --------------------------------------- one unreadable holder file never strands the other jobs
# A hook killed mid-write may leave a holder file that is no map; the jobs after it in the sweep
# are still released, and the bad one is named.
bad = f"lo{TAG}-aa-bad"
good = f"lo{TAG}-zz-good"
bad_pids = job_running(bad)
with open(os.path.join(lanetest.testdir(bad, ROOT), lane_owner.CLAIMS), "w") as fh:
    fh.write("[1, 2]")
bash(launch(good), agent="agent-m")
good_pids = job_running(good)
code, out, err = stop("agent-m")
if not released_within(good, good_pids):
    fail(f"a malformed holder file sorting first stranded a later job: {code} {err!r}")
if code in (0, 2) or bad not in err:
    fail(f"a malformed holder file was not reported, non-blocking: {code} {err!r}")
if not all(alive(p) for p in bad_pids):
    fail("the job with the malformed holder file was released")
lanetest.release(bad, ROOT, sims=False)

# ------------------------------------------- a holder file is replaced whole, never half-written
job = f"lo{TAG}-atomic"
path, _ = lanetest.ensure(job, ROOT)
claims_path = os.path.join(path, lane_owner.CLAIMS)
with open(claims_path, "w") as fh:
    json.dump({"agent-old": {"at": "t"}}, fh)
saved_dump = lane_owner.json.dump


def torn_dump(obj, fh, **kw):
    fh.write('{"agent-new": {"a')
    fh.flush()
    raise OSError("killed mid-write")


lane_owner.json.dump = torn_dump
try:
    with lane_owner._Locked(claims_path) as held:
        held.holders["agent-new"] = {"at": "t"}
        try:
            held.save()
        except OSError:
            pass
finally:
    lane_owner.json.dump = saved_dump
with open(claims_path) as fh:
    text = fh.read()
try:
    after = json.loads(text)
except ValueError:
    after = None
if after != {"agent-old": {"at": "t"}}:
    fail(f"a write killed midway left the holder file torn: {text!r}")
lanetest.release(job, ROOT, sims=False)

# ------------------------------------------------- a job whose holder file holds no one is kept
# A release that failed leaves the dir and an empty holder map; no stop may take that for its own.
job = f"lo{TAG}-empty"
pids = job_running(job)
with open(os.path.join(lanetest.testdir(job, ROOT), lane_owner.CLAIMS), "w") as fh:
    fh.write("{}")
code, out, err = stop("agent-a")
time.sleep(1)
if code != 0 or not all(alive(p) for p in pids):
    fail(f"a stop released, or failed on, a job with an empty holder map: {code} {err!r}")
lanetest.release(job, ROOT, sims=False)

# --------------------------------------------------------------------- never blocks, always loud
env = {k: v for k, v in os.environ.items() if k != reap.SCRATCH_VAR}
event = {"hook_event_name": "PostToolUse", "tool_name": "Bash", "agent_id": "agent-a",
         "tool_input": {"command": launch(f"lo{TAG}-noroot")},
         "tool_response": {"stdout": "", "stderr": "", "interrupted": False, "isImage": False}}
code, out, err = hook(event, env=env)
if code in (0, 2) or "deny" in out or "lane_owner" not in err:
    fail(f"a hook that could not record must exit non-blocking and say so: {code} {out!r} {err!r}")
code, out, err = hook({"hook_event_name": "PostToolUse", "tool_name": "Bash",
                       "tool_input": {"command": "ls"}, "tool_response": {}}, env=env)
if code != 0 or out or err:
    fail(f"a command that launches nothing did any work: {code} {out!r} {err!r}")
p = subprocess.run(hook_command(), input="{not json", capture_output=True, text=True)
if p.returncode in (0, 2) or not p.stderr:
    fail(f"unreadable hook input must be loud and non-blocking: {p.returncode} {p.stderr!r}")
try:
    with open(os.path.join(SCRATCH, lane_owner.LOG)) as fh:
        logged = fh.read()
except OSError as e:
    logged = str(e)
if "release started" not in logged or "could not record" not in logged:
    fail(f"the hook's log does not say what release it started and what it failed: {logged!r}")

for f in failures:
    print("FAIL", f)
print(f"lane_owner: {len(failures)} failure(s)")
sys.exit(1 if failures else 0)
