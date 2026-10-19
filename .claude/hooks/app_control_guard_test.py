"""The guard must keep agents off the app's update socket and token, except through the install
tool, and stay out of the way of everything else, the audit file included. It must be wired in
the tracked settings, for the shell and for every file and search tool.

Paths are judged as the shell and the tools open them, so most cases run against a real data
directory made here: a glob, a symlink or a search root reaches the files with no name in sight.
"""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
# Overridable so the suite can be pointed at another copy of the guard, as when watching an older
# one fail it.
GUARD = Path(os.environ.get("APP_CONTROL_GUARD") or HERE / "app_control_guard.py")
FAIL_CLOSED = HERE / "fail_closed.py"
SETTINGS = HERE.parent / "settings.json"
REPO = HERE.parent.parent
TOOL = REPO / ".claude" / "tools" / "stable_install.py"
# A data directory that need not exist, for the cases judged by name alone.
NAMED_DATA = "/nonexistent/hylla-lanetest-x/data"
FILE_TOOLS = ("Read", "Write", "Edit", "MultiEdit", "NotebookEdit", "Glob", "Grep")


def decide(tool: str, tool_input: dict, cwd: Path = REPO) -> str:
    payload = json.dumps({"tool_name": tool, "tool_input": tool_input, "cwd": str(cwd)})
    out = subprocess.run(
        [sys.executable, "-B", str(GUARD)],
        input=payload,
        capture_output=True,
        text=True,
        check=True,
        cwd=HERE,
    ).stdout
    return "deny" if '"deny"' in out else "allow"


def bash(command: str, cwd: Path = REPO) -> str:
    return decide("Bash", {"command": command}, cwd)


DENIED_BY_NAME = [
    f"cat {NAMED_DATA}/app-control.token",
    f'TOKEN=$(cat "{NAMED_DATA}/app-control.token")',
    f"nc -U {NAMED_DATA}/app-control.sock",
    f"socat - UNIX-CONNECT:{NAMED_DATA}/app-control.sock",
    f"echo '{{\"action\":\"update_now\"}}' | nc -U {NAMED_DATA}/app-control.sock",
    f"python3 -c \"import socket; s=socket.socket(1); s.connect('{NAMED_DATA}/app-control.sock')\"",
    # Quotes and escapes a shell drops before it opens the file.
    f'cat {NAMED_DATA}/"app-control".token',
    f"cat {NAMED_DATA}/app\\-control.token",
    # A case-insensitive volume opens the same file.
    f"cat {NAMED_DATA}/APP-CONTROL.TOKEN",
    # Globs that reach either file.
    f"cat {NAMED_DATA}/app-control.*",
    f"cat {NAMED_DATA}/app-control*",
    f"cat {NAMED_DATA}/app-control?token",
    # A name the same command binds is read as it runs.
    f"F=app-control.token; cat {NAMED_DATA}/$F",
    # The install tool on the same line does not excuse another command.
    f"python3 -B .claude/tools/stable_install.py --app A --new B --data-dir {NAMED_DATA}; "
    f"cat {NAMED_DATA}/app-control.token",
    # Nor does a substitution run inside the tool's own command line.
    f"python3 -B .claude/tools/stable_install.py --app $(cat {NAMED_DATA}/app-control.token)",
]

ALLOWED_BY_NAME = [
    # The install tool itself, as agents are told to run it, relative and absolute.
    f"python3 -B .claude/tools/stable_install.py --app /Applications/Hylla.app "
    f"--new /tmp/b/Hylla.app --data-dir {NAMED_DATA}",
    f"python3 -B {TOOL} --app A --new B --data-dir {NAMED_DATA} --no-launch",
    # Even naming the files in its arguments, which it does not need.
    f"python3 .claude/tools/stable_install.py --note {NAMED_DATA}/app-control.sock",
    # The audit file is where every request is recorded; reading it is the point.
    f"cat {NAMED_DATA}/app-control-audit.jsonl",
    f"rg -n requester {NAMED_DATA}/app-control-audit.jsonl",
    # The bare word, as in a search of the source.
    'rg -n "app-control" app/src-tauri/src',
    "rg -n SOCKET_FILE app/src-tauri/src/update_now.rs",
    f"ls {NAMED_DATA}",
    "cargo nextest run -p hylla-app update_now",
]


class Data:
    """A real data directory holding the two files and the audit file, a link to the token, and
    a file named as the install tool outside this repository."""

    def __init__(self) -> None:
        self.root = Path(tempfile.mkdtemp(prefix="acg"))
        self.dir = self.root / "data"
        self.dir.mkdir()
        for name in ("app-control.sock", "app-control.token", "app-control-audit.jsonl"):
            (self.dir / name).write_text("x\n")
        (self.dir / "logs").mkdir()
        (self.dir / "logs" / "app.log").write_text("x\n")
        self.link = self.root / "innocent.txt"
        self.link.symlink_to(self.dir / "app-control.token")
        self.fake_tool = self.root / ".claude" / "tools" / "stable_install.py"
        self.fake_tool.parent.mkdir(parents=True)
        self.fake_tool.write_text("print('not the install tool')\n")

    def close(self) -> None:
        shutil.rmtree(self.root)


def path_cases(d: Data) -> tuple[list[tuple[str, Path, str]], list[tuple[str, dict, Path, str]]]:
    """(shell commands, tool calls) with the verdict each must get, against `d`."""
    D, R = d.dir, d.root
    shell = [
        # No name in sight: the shell's glob reaches the file.
        (f"cat '{D}'/*.token", REPO, "deny"),
        (f"nc -U '{D}'/*.sock", REPO, "deny"),
        (f"socat - UNIX-CONNECT:'{D}'/*.sock", REPO, "deny"),
        (f'cat "$HOME/../../{D}/"*.token', REPO, "deny"),
        # A link that resolves to the token.
        (f"cat {d.link}", REPO, "deny"),
        (f"cat innocent.txt", R, "deny"),
        # A search of the data directory reads the token, and so does one of its parent.
        (f"rg . {D}", REPO, "deny"),
        (f"rg x {R}", REPO, "deny"),
        (f"grep -r x '{D}'", REPO, "deny"),
        ("rg . data", R, "deny"),
        # A file named as the install tool, outside this repository, is anyone's code.
        (f"python3 -B {d.fake_tool} --note {D}/app-control.token", REPO, "deny"),
        (f"python3 -B .claude/tools/stable_install.py --note {D}/app-control.token", R, "deny"),
        # Any argument that is the data directory or below it: into it, then a relative read.
        (f"cd '{D}' && cat *.token", REPO, "deny"),
        (f"pushd '{D}' && cat *.token", REPO, "deny"),
        (f"(cd '{D}'; cat *.token)", REPO, "deny"),
        (f"cd '{R}' && cd data && cat *.token", REPO, "deny"),
        # A name bound in the same command.
        (f"D='{D}'; cat $D/*.token", REPO, "deny"),
        (f"export D={D} && cat \"$D\"/*", REPO, "deny"),
        # A copy or a git run on the directory itself.
        (f"ditto '{D}' /tmp/acg-copy", REPO, "deny"),
        (f"git -C '{D}' status", REPO, "deny"),
        (f"cp -R data /tmp/acg-copy", R, "deny"),
        # Anything below it, a listing of it included.
        (f"cat '{D}'/logs/app.log", REPO, "deny"),
        (f"ls '{D}'", REPO, "deny"),
        # Still allowed: the audit file, a listing of the parent, the real tool, a search elsewhere.
        (f"cat '{D}'/*.jsonl", REPO, "allow"),
        (f"cat '{D}'/app-control-audit.jsonl", REPO, "allow"),
        (f"tail -n 5 '{D}'/app-control-audit.jsonl", REPO, "allow"),
        (f"ls '{R}'", REPO, "allow"),
        (f"cd '{R}' && ls", REPO, "allow"),
        (f"python3 -B {TOOL} --note {D}/app-control.token", R, "allow"),
        ("rg -n SOCKET_FILE app/src-tauri/src", REPO, "allow"),
        # Documented misses, held here so the docstring's "does not see" list and the guard stay
        # in step: a name bound to the data directory's PARENT and used beside a glob, and `~`
        # after the command rebinds HOME. A guard that starts catching one fails here, and its
        # line comes off the docstring's list as this case turns to "deny".
        (f"P='{R}'; cat $P/data/*.token", REPO, "allow"),
        (f"P='{R}'; cat \"${{P}}\"/data/*.token", REPO, "allow"),
        (f"P='{R}'; cd \"$P/data\" && cat *.token", REPO, "allow"),
        (f"HOME='{R}'; cat ~/data/*.token", REPO, "allow"),
    ]
    tools = [
        ("Grep", {"pattern": "x", "path": str(D)}, REPO, "deny"),
        ("Grep", {"pattern": "x", "path": str(R)}, REPO, "deny"),
        ("Grep", {"pattern": "x"}, R, "deny"),
        ("Glob", {"pattern": "*", "path": str(D)}, REPO, "deny"),
        ("Glob", {"pattern": f"{D}/*"}, REPO, "deny"),
        ("Read", {"file_path": str(d.link)}, REPO, "deny"),
        ("Read", {"file_path": str(D / "app-control-audit.jsonl")}, REPO, "allow"),
        ("Grep", {"pattern": "x", "path": str(REPO / "app" / "src-tauri" / "src")}, REPO, "allow"),
        ("Glob", {"pattern": "app/src-tauri/src/*.rs"}, REPO, "allow"),
    ]
    return shell, tools


def wired_guards(matcher_has: str) -> list[str] | None:
    """The guards the tracked settings run under fail_closed.py for a matcher naming
    `matcher_has`, or None when no entry does."""
    settings = json.loads(SETTINGS.read_text())
    for entry in settings.get("hooks", {}).get("PreToolUse", []):
        if matcher_has in entry.get("matcher", "").split("|"):
            for hook in entry.get("hooks", []):
                line = hook.get("command", "")
                if "fail_closed.py" in line:
                    return re.findall(r"\b(\w+\.py)\b", line.split("fail_closed.py", 1)[1])
    return None


def through_fail_closed(event: dict, guards: list[str]) -> str:
    run = subprocess.run([sys.executable, "-B", str(FAIL_CLOSED), *guards],
                         input=json.dumps(event), capture_output=True, text=True, timeout=60)
    if run.returncode == 2 or (run.returncode == 0 and '"deny"' in run.stdout):
        return "deny"
    if run.returncode == 0 and not run.stdout.strip():
        return "allow"
    return f"other ({run.returncode}: {run.stdout.strip()[:200]} {run.stderr.strip()[-200:]})"


def wiring_cases(d: Data, failures: list[str]) -> None:
    """Wired as its siblings are: in the Bash chain, and for every file and search tool."""
    for tool in ["Bash", *FILE_TOOLS]:
        guards = wired_guards(tool)
        if guards is None or "app_control_guard.py" not in guards:
            failures.append(f"settings.json does not run app_control_guard.py for {tool}: {guards}")
            continue
        if tool == "Bash":
            event = {"tool_name": "Bash", "tool_input": {"command": f"cat '{d.dir}'/*.token"}}
        elif tool in ("Grep", "Glob"):
            event = {"tool_name": tool, "tool_input": {"pattern": "*", "path": str(d.dir)}}
        elif tool == "NotebookEdit":
            event = {"tool_name": tool, "tool_input": {"notebook_path": str(d.link)}}
        else:
            event = {"tool_name": tool, "tool_input": {"file_path": str(d.link)}}
        event["cwd"] = str(REPO)
        got = through_fail_closed(event, guards)
        if got != "deny":
            failures.append(f"the wired chain for {tool} {guards} should DENY -> {got}")


def main() -> int:
    failures: list[str] = []
    for command in DENIED_BY_NAME:
        if bash(command) != "deny":
            failures.append(f"should DENY: {command}")
    for command in ALLOWED_BY_NAME:
        if bash(command) != "allow":
            failures.append(f"should ALLOW: {command}")
    for tool, tool_input, want in [
        ("Read", {"file_path": f"{NAMED_DATA}/app-control.token"}, "deny"),
        ("Write", {"file_path": f"{NAMED_DATA}/app-control.sock", "content": "x"}, "deny"),
        ("Edit", {"file_path": f"{NAMED_DATA}/app-control.token"}, "deny"),
        ("Glob", {"pattern": "**/app-control.*"}, "deny"),
        ("Grep", {"pattern": "x", "path": f"{NAMED_DATA}/app-control.token"}, "deny"),
        ("Read", {"file_path": f"{NAMED_DATA}/app-control-audit.jsonl"}, "allow"),
        ("Read", {"file_path": "/repo/app/src-tauri/src/update_now.rs"}, "allow"),
        # A content search for the names reads no file of the app's.
        ("Grep", {"pattern": "app-control.sock", "path": "app/src-tauri"}, "allow"),
    ]:
        if decide(tool, tool_input) != want:
            failures.append(f"should {want.upper()}: {tool} {tool_input}")
    # A call the guard cannot judge is refused, not waved through.
    for raw in ("not json", "[1]"):
        out = subprocess.run([sys.executable, "-B", str(GUARD)], input=raw, capture_output=True,
                             text=True, cwd=HERE).stdout
        if '"deny"' not in out:
            failures.append(f"should DENY input it cannot judge: {raw!r}")
    d = Data()
    try:
        shell, tools = path_cases(d)
        for command, cwd, want in shell:
            if bash(command, cwd) != want:
                failures.append(f"should {want.upper()} (cwd {cwd}): {command}")
        for tool, tool_input, cwd, want in tools:
            if decide(tool, tool_input, cwd) != want:
                failures.append(f"should {want.upper()} (cwd {cwd}): {tool} {tool_input}")
        wiring_cases(d, failures)
    finally:
        d.close()
    for line in failures:
        print(line)
    print(f"app_control_guard: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
