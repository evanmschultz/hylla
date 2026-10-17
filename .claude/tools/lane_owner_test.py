"""The hook `.claude/hooks/lane_owner.py`: the jobs an agent launched are released when that agent
stops, and never a job another live agent, or the session itself, also launched. It lives here, as
`build_nice_test.py` does, so the gate's tool-suites tier runs it.

The hook runs as Claude Code runs it: a subprocess fed one recorded event on stdin. The jobs are
real lanetest jobs under a throwaway scratch root, their processes real `sleep`s recorded as `app`
and `frontend`, so "released" means those processes are gone and the test dir deleted.
"""

import atexit
import json
import os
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
    p = subprocess.run([sys.executable, "-B", HOOK], input=json.dumps(event), capture_output=True,
                       text=True, timeout=60, env=env)
    return p.returncode, p.stdout, p.stderr


def bash(command, agent=None):
    event = {"hook_event_name": "PreToolUse", "tool_name": "Bash",
             "tool_input": {"command": command}, "tool_use_id": "toolu_x"}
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

# --------------------------------------------------------------------- never blocks, always loud
env = {k: v for k, v in os.environ.items() if k != reap.SCRATCH_VAR}
event = {"hook_event_name": "PreToolUse", "tool_name": "Bash", "agent_id": "agent-a",
         "tool_input": {"command": launch(f"lo{TAG}-noroot")}}
code, out, err = hook(event, env=env)
if code in (0, 2) or "deny" in out or "lane_owner" not in err:
    fail(f"a hook that could not record must exit non-blocking and say so: {code} {out!r} {err!r}")
code, out, err = hook({"hook_event_name": "PreToolUse", "tool_name": "Bash",
                       "tool_input": {"command": "ls"}}, env=env)
if code != 0 or out or err:
    fail(f"a command that launches nothing did any work: {code} {out!r} {err!r}")
p = subprocess.run([sys.executable, "-B", HOOK], input="{not json", capture_output=True, text=True)
if p.returncode in (0, 2) or not p.stderr:
    fail(f"unreadable hook input must be loud and non-blocking: {p.returncode} {p.stderr!r}")
try:
    with open(os.path.join(SCRATCH, lane_owner.LOG)) as fh:
        logged = fh.read()
except OSError as e:
    logged = str(e)
if "released" not in logged or "could not record" not in logged:
    fail(f"the hook's log does not say what it released and what it failed: {logged!r}")

for f in failures:
    print("FAIL", f)
print(f"lane_owner: {len(failures)} failure(s)")
sys.exit(1 if failures else 0)
