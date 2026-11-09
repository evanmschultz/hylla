"""The guard must fire on the muscle-memory spelling and stay out of the way otherwise."""

import json
import subprocess
import sys
from pathlib import Path

GUARD = Path(__file__).with_name("rg_replace_guard.py")


def decide(command: str, tool: str = "Bash") -> str:
    payload = (
        '{"tool_name": %s, "tool_input": {"command": %s}}'
        % (_json(tool), _json(command))
    )
    out = subprocess.run(
        [sys.executable, "-B", str(GUARD)],
        input=payload,
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    return "deny" if '"deny"' in out else "allow"


def _json(value: str) -> str:
    # A raw newline is not valid JSON, and the guard allows a payload it cannot parse.
    return json.dumps(value)


DENIED = [
    'rg -rn "pattern" src',
    "rg -rl pattern .",
    'rg -rni "x" .',
    'cd /tmp && rg -rn "x" .',
    # rg named through a name the same command binds to it is still rg.
    "R=rg; $R -rn x .",
    'R=/opt/homebrew/bin/rg; "$R" -rl x .',
    # Cutting the line at separators must not hide the cluster that IS rg's.
    'rm -rf /tmp/y; rg -rn "x" .',
    'true;rg -rn x .',
    "echo start\nrg -rn x .",
    "rg -l x | xargs rg -rn y",
    "(rg -rn x .)",
    "rg -n x . & rg -rl y .",
    # A pattern word comes first: the cluster after it is still rg's.
    "rg -e a -rn b .",
    "rg --regexp a -rn b .",
    "rg --regexp=a -rn b .",
]

ALLOWED = [
    'rg -n "pattern" src',
    "rg --no-ignore -n x .",
    'rg -r "replacement" -n x .',  # a real, deliberate replace
    'grep -rn "pattern" src',  # grep's own spelling is correct for grep
    "rg -l pattern .",
    'echo "rg -rn is wrong"',  # naming it is not running it
    "R=rg; $R -n x .",
    # A word after -e/--regexp (and their glued, = and post-- forms) is a
    # PATTERN, never a flag: the muscle-memory cluster shape is a pattern.
    'rg -l -e "-realapp" .',
    "rg --regexp=-r x",
    "rg -e -r x .",
    "rg -e-realapp .",
    "rg -- -r .",
    "rg -- -rn .",  # after --, the first word is the pattern: data, never a flag
    "rg --regexp -realapp .",  # the separate --regexp pattern word
    "rg -e a -r b .",  # a deliberate replace after a pattern
    # Another command's flags on the same line are not rg's.
    "rg -n x .; rm -rf /tmp/y",
    "rg -n x .\nrm -rf /tmp/y",
    "rg -n x . & rm -rf /tmp/y",
    "rg -n x .|rm -rf y",
    "rg -n x . > out.txt; rm -rf y",
    "rg -n x . 2>&1; rm -rf y",
    "rg -n x . && rm -rf /tmp/y",
    "(rg -n x .); rm -rf y",
    'rg -n "a;b" . ; ls -rt',
]


def main() -> int:
    failures = []
    for command in DENIED:
        if decide(command) != "deny":
            failures.append(f"should DENY: {command}")
    for command in ALLOWED:
        if decide(command) != "allow":
            failures.append(f"should ALLOW: {command}")
    if decide('rg -rn "x" .', tool="Read") != "allow":
        failures.append("should ALLOW: non-Bash tool")
    for line in failures:
        print(line)
    print(f"rg_replace_guard: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
