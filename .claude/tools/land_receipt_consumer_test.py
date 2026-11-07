"""Consume Rust-published receipts without running a gate or contacting GitHub."""

import importlib.util
import subprocess
import sys
from pathlib import Path
from unittest.mock import patch


def main() -> None:
    tools, repo, plan_path, expected = sys.argv[1:]
    tools, repo = Path(tools), Path(repo)
    spec = importlib.util.spec_from_file_location("land", tools / "land.py")
    if spec is None or spec.loader is None:
        raise RuntimeError(f"cannot load land module from {tools / 'land.py'}")
    land = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(land)
    setattr(land, "REPO", repo)
    real_run = getattr(land, "run")
    calls = []
    plan_command = getattr(land, "PLAN_QUEUE") + getattr(land, "GATE_PLAN") + ["--base", "origin/main"]

    def run(args, cwd, env=None):
        calls.append(args)
        assert Path(cwd) == repo, (args, cwd)
        if args == plan_command:
            # Replay the real Rust planner's output at the external command boundary.
            return subprocess.CompletedProcess(args, 0, Path(plan_path).read_text(), "")
        assert args[:2] == ["git", "rev-parse"], args
        return real_run(args, cwd, env)

    head = real_run(["git", "rev-parse", "HEAD"], repo).stdout.strip()
    with patch.object(land, "run", run), patch.object(land, "scratch_root", return_value=repo):
        refusal = getattr(land, "gate_pass_refusal")(head, "origin/main")
    if expected == "accept":
        assert refusal is None, (expected, refusal, calls)
        assert plan_command in calls, calls
    else:
        assert refusal is not None and expected in refusal, (expected, refusal, calls)
    # Every executed command is checked above; neither gh nor push is permitted.
    print(f"receipt consumer: 1 executed case ({expected})")


if __name__ == "__main__":
    if len(sys.argv) == 1:
        print("SKIP: driven by Rust test published_receipts_round_trip_through_python_land_validation")
    else:
        main()
