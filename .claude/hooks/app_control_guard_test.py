"""The guard must keep agents off the app's update socket and token, except through the install
tool, and stay out of the way of everything else, the audit file included."""

import json
import subprocess
import sys
from pathlib import Path

GUARD = Path(__file__).with_name("app_control_guard.py")
DATA = "/Volumes/HyllaBuild/hylla-lanetest-x/data"


def decide(tool: str, tool_input: dict) -> str:
    payload = json.dumps({"tool_name": tool, "tool_input": tool_input})
    out = subprocess.run(
        [sys.executable, "-B", str(GUARD)],
        input=payload,
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    return "deny" if '"deny"' in out else "allow"


def bash(command: str) -> str:
    return decide("Bash", {"command": command})


DENIED_BASH = [
    f"cat {DATA}/app-control.token",
    f'TOKEN=$(cat "{DATA}/app-control.token")',
    f"nc -U {DATA}/app-control.sock",
    f"socat - UNIX-CONNECT:{DATA}/app-control.sock",
    f"echo '{{\"action\":\"update_now\"}}' | nc -U {DATA}/app-control.sock",
    f"python3 -c \"import socket; s=socket.socket(1); s.connect('{DATA}/app-control.sock')\"",
    # Quotes and escapes a shell drops before it opens the file.
    f'cat {DATA}/"app-control".token',
    f"cat {DATA}/app\\-control.token",
    # A case-insensitive volume opens the same file.
    f"cat {DATA}/APP-CONTROL.TOKEN",
    # Globs that reach either file.
    f"cat {DATA}/app-control.*",
    f"cat {DATA}/app-control*",
    f"cat {DATA}/app-control?token",
    # A name the same command binds is read as it runs.
    f"F=app-control.token; cat {DATA}/$F",
    # The install tool on the same line does not excuse another command.
    f"python3 -B .claude/tools/stable_install.py --app A --new B --data-dir {DATA}; "
    f"cat {DATA}/app-control.token",
    # Nor does a substitution run inside the tool's own command line.
    f"python3 -B .claude/tools/stable_install.py --app $(cat {DATA}/app-control.token)",
]

ALLOWED_BASH = [
    # The install tool itself, as agents are told to run it.
    f"python3 -B .claude/tools/stable_install.py --app /Applications/Hylla.app "
    f"--new /tmp/b/Hylla.app --data-dir {DATA}",
    "python3 -B /Users/x/hylla/main/.claude/tools/stable_install.py --app A --new B "
    f"--data-dir {DATA} --no-launch",
    # Even naming the files in its arguments, which it does not need.
    f"python3 .claude/tools/stable_install.py --note {DATA}/app-control.sock",
    # The audit file is where every request is recorded; reading it is the point.
    f"cat {DATA}/app-control-audit.jsonl",
    f"rg -n requester {DATA}/app-control-audit.jsonl",
    # The bare word, as in a search of the source.
    'rg -n "app-control" app/src-tauri/src',
    "rg -n SOCKET_FILE app/src-tauri/src/update_now.rs",
    f"ls {DATA}",
    "cargo nextest run -p hylla-app update_now",
]


def main() -> int:
    failures = []
    for command in DENIED_BASH:
        if bash(command) != "deny":
            failures.append(f"should DENY: {command}")
    for command in ALLOWED_BASH:
        if bash(command) != "allow":
            failures.append(f"should ALLOW: {command}")
    for tool, tool_input, want in [
        ("Read", {"file_path": f"{DATA}/app-control.token"}, "deny"),
        ("Write", {"file_path": f"{DATA}/app-control.sock", "content": "x"}, "deny"),
        ("Edit", {"file_path": f"{DATA}/app-control.token"}, "deny"),
        ("Glob", {"pattern": "**/app-control.*"}, "deny"),
        ("Grep", {"pattern": "x", "path": f"{DATA}/app-control.token"}, "deny"),
        ("Read", {"file_path": f"{DATA}/app-control-audit.jsonl"}, "allow"),
        ("Read", {"file_path": "/repo/app/src-tauri/src/update_now.rs"}, "allow"),
        # A content search for the names reads no file of the app's.
        ("Grep", {"pattern": "app-control.sock", "path": "app/src-tauri"}, "allow"),
    ]:
        if decide(tool, tool_input) != want:
            failures.append(f"should {want.upper()}: {tool} {tool_input}")
    for line in failures:
        print(line)
    print(f"app_control_guard: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
