"""A program fed to an interpreter on the command line is refused, and a heredoc that is only data is
not. The real hook in its own process, with the payload Claude Code sends."""

import json
import subprocess
import sys
from pathlib import Path

GUARD = Path(__file__).with_name("interpreter_heredoc_guard.py")
SETTINGS = Path(__file__).parents[1] / "settings.json"


def answer(command, tool="Bash"):
    payload = json.dumps({"tool_name": tool, "tool_input": {"command": command}})
    done = subprocess.run([sys.executable, "-B", str(GUARD)], input=payload, capture_output=True,
                          text=True, check=True)
    return json.loads(done.stdout) if done.stdout.strip() else None


def decide(command, tool="Bash"):
    said = answer(command, tool)
    return said["hookSpecificOutput"]["permissionDecision"] if said else "allow"


BODY = "\nimport pathlib\npathlib.Path('x').write_text('y')\nPY\n"

DENIED = [
    # The form this guard exists for: a whole file rewritten through the shell.
    "python3 -B - <<'PY'" + BODY,
    "python3 - <<'PY'" + BODY,
    "python3 <<'PY'" + BODY,
    'python3 - <<"PY"' + BODY,
    "python3 - <<PY" + BODY,
    "python3 - <<-PY" + BODY,
    "python3.14 - <<'PY'" + BODY,
    "/opt/homebrew/bin/python3.14 -B - <<'PY'" + BODY,
    "python - <<'PY'" + BODY,
    "node <<'PY'" + BODY,
    "node - <<'PY'" + BODY,
    "ruby <<'PY'" + BODY,
    "perl <<'PY'" + BODY,
    "bash <<'PY'" + BODY,
    "sh <<'PY'" + BODY,
    "zsh <<'PY'" + BODY,
    "bash -s <<'PY'" + BODY,
    "/bin/sh -s <<'PY'" + BODY,
    # A here-string is the same program on one line.
    "python3 - <<< 'print(1)'",
    "bash <<< 'ls'",
    # Where it sits on the line must not hide it.
    "cd /tmp && python3 - <<'PY'" + BODY,
    "true; python3 - <<'PY'" + BODY,
    "(python3 - <<'PY'" + BODY + ")",
    "nice -n 5 python3 - <<'PY'" + BODY,
    "env X=1 python3 - <<'PY'" + BODY,
    "X=1 python3 - <<'PY'" + BODY,
    # A substitution runs its commands too.
    "x=$(python3 - <<'PY'" + BODY + ")",
    # A shell's -e is errexit, so stdin is still the program; python's -B is no program either.
    "bash -e <<'PY'" + BODY,
    # `--` ends the options, and `-` or nothing after it is still stdin.
    "python3 -- - <<'PY'" + BODY,
    "python3 -- <<'PY'" + BODY,
    # A later line that cannot be read must not excuse the one that can.
    "python3 - <<'PY'" + BODY + "echo 'never closed",
    # Through a pipe it is still a program on the line.
    "cat <<'PY' | python3 -" + BODY,
    "cat <<'PY' | sh" + BODY,
]

ALLOWED = [
    # The commit message form every session uses.
    "git commit -m \"$(cat <<'EOF'\nfix: a thing\nEOF\n)\"",
    "cat <<'EOF'\nhi\nEOF\n",
    "rg x <<< 'some text'",
    "wc -l <<'EOF'\na\nEOF\n",
    # The route the refusal names, and other named programs: a heredoc here is only their data.
    "python3 -B tool.py",
    "python3 -B tool.py <<'EOF'\ndata\nEOF\n",
    "bash script.sh <<'EOF'\ndata\nEOF\n",
    "node tool.js <<< data",
    "python3 -c 'print(1)' <<'EOF'\ndata\nEOF\n",
    "node --eval 'x' <<< data",
    "node --eval=x <<< data",
    "python3 -- tool.py <<'EOF'\ndata\nEOF\n",
    # With no pipe, `sh` reads nothing of the heredoc.
    "cat <<'E'; sh\ndata\nE\n",
    # A line that cannot be read and holds no heredoc is not this guard's to judge.
    "echo 'never closed",
    # Naming it is not running it.
    "echo \"python3 - <<'PY'\"",
    "rg -n \"python3 - <<\" .claude",
    # A pipe from a heredoc into something that is no interpreter.
    "cat <<'EOF' | wc -l\na\nEOF\n",
    # A shell line that holds no heredoc at all.
    "python3 -B -c 'print(1)' > out.log 2>&1",
    "lanes.py run x -- python3 -B y.py > out.log 2>&1",
]


def main():
    failures = []
    if not GUARD.exists():
        print(f"interpreter_heredoc_guard: {GUARD.name} does not exist")
        return 1
    for command in DENIED:
        if decide(command) != "deny":
            failures.append(f"should DENY: {command!r}")
    for command in ALLOWED:
        if decide(command) != "allow":
            failures.append(f"should ALLOW: {command!r}")
    if decide("python3 - <<'PY'" + BODY, tool="Read") != "allow":
        failures.append("should ALLOW: a tool that is not Bash")
    reason = answer("python3 - <<'PY'" + BODY)["hookSpecificOutput"]["permissionDecisionReason"]
    for word in ("python3 -B", "Write"):
        if word not in reason:
            failures.append(f"the refusal does not name {word!r}: {reason}")
    wiring = SETTINGS.read_text(encoding="utf-8")
    if GUARD.name not in wiring:
        failures.append(f"{SETTINGS} does not run {GUARD.name}: a guard no hook runs is no guard")
    for line in failures:
        print(line)
    print(f"interpreter_heredoc_guard: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
