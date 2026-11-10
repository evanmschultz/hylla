"""A pipe into head or tail is refused, and the honest forms around it are not. The real
hook in its own process, with the payload Claude Code sends."""

import json
import subprocess
import sys
from pathlib import Path

GUARD = Path(__file__).with_name("pipe_head_tail_guard.py")
SETTINGS = Path(__file__).parents[1] / "settings.json"


def answer(command, tool="Bash"):
    payload = json.dumps({"tool_name": tool, "tool_input": {"command": command}})
    done = subprocess.run([sys.executable, "-B", str(GUARD)], input=payload, capture_output=True,
                          text=True, check=True)
    return json.loads(done.stdout) if done.stdout.strip() else None


def decide(command, tool="Bash"):
    said = answer(command, tool)
    return said["hookSpecificOutput"]["permissionDecision"] if said else "allow"


DENIED = [
    # The three from the card.
    "rg x | head",
    "git log | tail -5",
    "a && b | head -n 3",
    # The cut is the fault, whatever feeds it.
    "cat f | tail -n 2",
    "rg -c x | head",
    "rg x |& head",
    "cat f 2>&1 | head",
    "true | head; echo done",
    "rg x | head &",
    # Spaces and routes around the pipe change nothing.
    "cat f |  head",
    "cat f | env head",
    "cat f | nice -n 5 tail",
    "cat f | /usr/bin/head",
    "cat f | x=1 head",
    "rg x | command head",
    # A substitution runs its own commands.
    "x=$(cat f | head)",
    "x=`cat f | head`",
    # A bound name is expanded and judged.
    "H=head; cat f | $H",
    "H=head; cat f | $H -n 3",
    # A heredoc's body is cut; the pipe on its operator line stays.
    "cat <<'EOF' | head\nbody\nEOF\n",
    # Process substitution: a `>` or `>>` redirection into `>(` is bash's other
    # pipe, and cuts the stream the same way.
    "rg x > >(head)",
    "git log > >(tail -5)",
    "rg x >> >(env head)",
    "cmd 2> >(head)",
    "x=$(echo > >(head))",
    # The glued spelling: `>>(...)` is the same redirection, one token.
    "rg x >>(head)",
    # Both-streams operators feed the same SUBST target.
    "rg x &> >(head)",
    "rg x &>> >(head)",
    # Two substitutions on one line: the fed body is the SECOND one, so a
    # reader that never advances its ordinal feeds `echo x` instead of `head`.
    "rg $(echo x) > >(head)",
]

ALLOWED = [
    # The routes the refusal names.
    "rg -c x",
    "rg -l x docs/",
    "git log -n 5",
    "git log --oneline -1",
    # Data, not a pipe.
    "echo '| head'",
    "echo \"| tail\"",
    "git log --format='%h head'",
    "rg -n 'a | tail' f",
    # No pipe at all.
    "head -5 f",
    "tail -n 2 f",
    "python3 -B tool.py > out.log 2>&1",
    "cat f >> g",
    # A pipe into something that is not head or tail.
    "cat f | wc -l",
    "cat f | jq .",
    "head <f | wc -l",
    "cat <<'EOF' | wc -l\na\nEOF\n",
    # A heredoc body is data; its mention of the pipe never runs.
    "cat <<'EOF'\n| head\nEOF\n",
    # A payload handed to another shell is that shell's line, not this one's.
    "sh -c 'rg x | head'",
    # A saved script is one opaque token; the hook's limits say so.
    "bash gate.sh",
    # `&&`, `||` and `;` end a command, but no pipe feeds the next one.
    "true && head -5 f",
    "a; tail -n 2 f",
    "a || head f",
    # A command word no reader can name: sudo runs under another identity.
    "rg x | sudo head",
    # A `>(` word no redirection targets runs its command on an empty pipe;
    # `<(` reads a stream as a file; `$(...)` names a redirection target.
    # None of them cuts a stream.
    "echo >(head)",
    "diff <(sort a) b",
    "cp src $(head -1 targets)",
]


def main():
    failures = []
    if not GUARD.exists():
        print(f"pipe_head_tail_guard: {GUARD.name} does not exist")
        return 1
    for command in DENIED:
        if decide(command) != "deny":
            failures.append(f"should DENY: {command!r}")
    for command in ALLOWED:
        if decide(command) != "allow":
            failures.append(f"should ALLOW: {command!r}")
    if decide("rg x | head", tool="Read") != "allow":
        failures.append("should ALLOW: a tool that is not Bash")
    # `.get` chains, not indexing: a mutated guard that false-allows must surface as
    # "should DENY" failures, never as a harness crash that buries them.
    reason = (answer("rg x | head") or {}).get("hookSpecificOutput", {}).get(
        "permissionDecisionReason", "")
    for word in ("rg -c", "git log -n", "N of M"):
        if word not in reason:
            failures.append(f"the refusal does not name {word!r}: {reason}")
    wiring = SETTINGS.read_text(encoding="utf-8")
    if GUARD.name not in wiring:
        failures.append(f"{SETTINGS} does not run {GUARD.name}: a guard no hook runs is no guard")
    for line in failures:
        print(line)
    print(f"pipe_head_tail_guard: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())