"""Keep a test recipient inside the paired lane's verified resource scope."""
import argparse
import json
from pathlib import Path
import signal
import stat
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / ".claude" / "tools"))
import lanes

JOB = "mentions"
SAFE_PATH = "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"


def verify(root, udid, keeper):
    """Refuse stale ownership before HOME setup or recipient launch."""
    if not udid or isinstance(keeper, bool) or not isinstance(keeper, int) or keeper <= 0:
        raise lanes.LaneError("name the owned simulator UDID and positive keeper PID")
    data = lanes._lane_data(JOB, root)
    recorded_pid, port = lanes.lane_app_port(JOB, root)
    pid = lanes.lane_listener(port, data)
    if pid != recorded_pid:
        raise lanes.LaneError("listener differs from the recorded mentions app")
    if not lanes.recorded_app(JOB, root, pid):
        raise lanes.LaneError("desktop is not the recorded mentions app")
    sim = lanes.lane_sim(JOB, root, udid=udid)
    if sim["name"] != f"cas-sim-{JOB}-{keeper}":
        raise lanes.LaneError("simulator keeper differs from the requested owner")
    cli = lanes.lane_cli(JOB, root)
    wd = lanes.lane_session(port, lanes.lane_identities(JOB, root, pid))
    lanes._end_session(wd, port)
    return data, cli


def validate_home_paths(root):
    """Refuse unsafe existing components before the helper can write through them."""
    base = Path(lanes.lanetest.testdir(JOB, root)).absolute()
    if base.parent.resolve() != Path(root).resolve():
        raise lanes.LaneError("recipient test dir escapes the owned root")
    home = base / lanes.lanetest.HOME
    directories = [base, base / lanes.lanetest.DATA, home,
                   home / lanes.lanetest.WORKSPACE,
                   *(home / rel for rel in lanes.lanetest.HOME_DIRS.values())]
    files = [base / lanes.lanetest.MARKER,
             *(home / name for name in
               (*lanes.lanetest.ZSH_FILES, lanes.lanetest.HISTFILE))]
    # Checking leaves alone misses ancestors such as HOME/.local.
    for target in directories + files:
        if not target.is_relative_to(base) or not target.resolve().is_relative_to(base):
            raise lanes.LaneError("recipient HOME or workspace escapes the owned test dir")
        for path in [base, *(base / relative for relative in
                      reversed(target.relative_to(base).parents)), target]:
            try:
                mode = path.lstat().st_mode
            except FileNotFoundError:
                continue
            if stat.S_ISLNK(mode):
                raise lanes.LaneError(f"{path}: recipient path is a symlink")
            is_file = path == target and target in files
            if not (stat.S_ISREG(mode) if is_file else stat.S_ISDIR(mode)):
                raise lanes.LaneError(f"{path}: recipient path has the wrong file type")
    if (home / lanes.lanetest.WORKSPACE / ".git").exists():
        raise lanes.LaneError("recipient workspace must not be a repository")


def launch_env(root, data):
    validate_home_paths(root)
    home, workspace = lanes.lanetest.home_env(JOB, root)
    base = Path(lanes.lanetest.testdir(JOB, root)).resolve()
    for path in [workspace, *home.values()]:
        if not Path(path).resolve().is_relative_to(base):
            raise lanes.LaneError("recipient HOME or workspace escapes the owned test dir")
    if Path(workspace, ".git").exists():
        raise lanes.LaneError("recipient workspace must not be a repository")
    env = {"PATH": SAFE_PATH, "LANG": "en_US.UTF-8", **home,
           lanes.DATA_DIR_VAR: data, lanes.NO_REAL_DATA_VAR: "1"}
    return env, workspace


def prepare(root, udid, keeper):
    data, cli = verify(root, udid, keeper)
    env, workspace = launch_env(root, data)
    return {**env, "HYLLA_SIM_RECIPIENT_CLI": cli,
            "HYLLA_SIM_RECIPIENT_CWD": workspace,
            "HYLLA_SIM_RECIPIENT_ENV": json.dumps(env)}


class RecipientParser(argparse.ArgumentParser):
    def error(self, message):
        raise lanes.LaneError(message)


def main():
    parser = RecipientParser(description=__doc__)
    parser.add_argument("--udid", required=True)
    parser.add_argument("--keeper-pid", type=int, required=True)
    args = parser.parse_args()
    root = lanes.reap._root(None)
    env = prepare(root, args.udid, args.keeper_pid)
    # HOME setup must not turn an earlier identity check into a stale launch grant.
    data, cli = verify(root, args.udid, args.keeper_pid)
    if data != env[lanes.DATA_DIR_VAR] or cli != env["HYLLA_SIM_RECIPIENT_CLI"]:
        raise lanes.LaneError("recipient resources changed during setup")
    child = subprocess.Popen(
        ["node", str(Path(__file__).with_suffix(".ts"))],
        env=env, stdin=subprocess.PIPE,
    )
    try:
        lanes.lanetest.record(JOB, child.pid, "recipient", root)

        def stop(_signum, _frame):
            if child.stdin and not child.stdin.closed:
                child.stdin.close()

        signal.signal(signal.SIGTERM, stop)
        signal.signal(signal.SIGINT, stop)
        return child.wait(timeout=1800)
    finally:
        if child.poll() is None:
            if child.stdin and not child.stdin.closed:
                child.stdin.close()
            # This Popen handle owns only the child launched above.
            try:
                child.wait(timeout=10)
            except subprocess.TimeoutExpired:
                child.terminate()
                child.wait(timeout=10)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (lanes.LaneError, lanes.lanetest.LaneTestError, lanes.reap.ReapError,
            OSError, subprocess.TimeoutExpired) as error:
        print(json.dumps({"kind": "recipient-error", "message": str(error)}), flush=True)
        sys.exit(1)
