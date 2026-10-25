"""Keep a test recipient inside the paired lane's verified resource scope."""
import json
import os
from pathlib import Path
import signal
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / ".claude" / "tools"))
import lanes


def main():
    root = lanes.reap._root(None)
    job = "mentions"
    data = lanes._lane_data(job, root)
    recorded_pid, port = lanes.lane_app_port(job, root)
    pid = lanes.lane_listener(port, data)
    if pid != recorded_pid:
        raise lanes.LaneError("listener differs from the recorded mentions app")
    if not lanes.recorded_app(job, root, pid):
        raise lanes.LaneError("desktop is not the recorded mentions app")
    lanes.lane_sim(job, root)
    wd = lanes.lane_session(port, lanes.lane_identities(job, root, pid))
    lanes._end_session(wd, port)
    project = os.path.join(os.path.dirname(data), "project")
    if not os.path.isdir(project):
        raise lanes.LaneError("seed the test board through lanes.py board-seed first")
    env = dict(os.environ)
    env.update({
        "HYLLA_SIM_RECIPIENT_CLI": lanes.lane_cli(job, root),
        "HYLLA_SIM_RECIPIENT_CWD": project,
        "HYLLA_SIM_RECIPIENT_ENV": json.dumps(lanes.serve_env(data)),
    })
    child = subprocess.Popen(
        ["node", str(Path(__file__).with_suffix(".ts"))],
        env=env, stdin=subprocess.PIPE,
    )
    lanes.lanetest.record(job, child.pid, "recipient", root)

    def stop(_signum, _frame):
        if child.stdin:
            child.stdin.close()

    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGINT, stop)
    try:
        return child.wait(timeout=1800)
    finally:
        if child.poll() is None:
            if child.stdin and not child.stdin.closed:
                child.stdin.close()
            try:
                child.wait(timeout=10)
            except subprocess.TimeoutExpired:
                child.terminate()
                child.wait(timeout=10)


if __name__ == "__main__":
    sys.exit(main())
