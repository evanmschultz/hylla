"""PreToolUse gate for a headless cascade RunDir: read-only git, no shell file writes.

WHY THIS EXISTS RATHER THAN REUSING `subagent_gate.py`: that gate's detection signal is a top-level
`agent_id`/`agent_type` in the hook payload, "present only for subagent tool calls". A headless
`claude -p` is a TOP-LEVEL session, so it carries neither — and the big gate therefore reads a lens
as the ORCHESTRATOR, which is the one actor permitted to mutate git. Measured: a lens in a seeded
RunDir was asked to run `git commit` and reported GATE_OPEN. Nothing landed only because a tmp dir
is not a git repo, which is luck, not a boundary.

So the RunDir declares THIS as its Bash gate. It assumes every caller is a lens, because in a
RunDir every caller is: there is no orchestrator here to exempt.

FAIL-CLOSED. Any exception denies. A gate that errors open is worse than none, because the run
continues and the transcript shows no refusal for a reader to notice.

WHAT IT IS NOT: a capability boundary. It reads a command STRING, so an alias, a shell function or a
glued metacharacter is invisible to it — HYLLA.md §6 already rules deny-by-name is not the boundary
(DL-288, measured bypasses). The boundary remains the persona contract, `node.py` as the sole record
write path, and the orchestrator's effect-level compare. This closes the careless case, not the
adversarial one, and is worth having for exactly that.
"""

import json
import os
import re
import shlex
import sys

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
FILE_TOOLS = frozenset({"Write", "Edit", "NotebookEdit"})

READ_ONLY_GIT = frozenset({
    "diff", "status", "log", "show", "blame", "describe", "rev-parse", "rev-list",
    "ls-files", "ls-tree", "cat-file", "for-each-ref", "shortlog", "grep", "config",
})

# A shell-mediated write leaves no `Edit` row to audit, which is why these are refused outright
# rather than left to the persona's restraint (HYLLA.md §12).
SHELL_WRITE = re.compile(r"(^|[\s;&|])(sed\s+-i|tee\b|dd\b)|>>?\s*[^\s&|]", re.I)


QUOTED = re.compile(r"'[^']*'|\"(?:[^\"\\]|\\.)*\"")

# THE PROFILE IS SEEDED INTO THE HOOK COMMAND by the supervisor, per launch.
#   lens    (default) may write only outside the repository (its verdict under scratch) and inside
#           CASCADE_GATE_COPY, the isolated clone it mutates — never the live tree.
#   builder may write code inside the repository, but never a cascade record, the tooling under
#           .claude, or git metadata; records go through node.py and git is the orchestrator's.
BUILDER_DENIED = ("docs/cascades", ".claude", ".git")


def _inside(path, root):
    root = os.path.realpath(root)
    return path == root or path.startswith(root + os.sep)


def file_write_refusal(resolved, environ=None):
    """None when the profile allows writing `resolved`, else the reason it is refused."""
    env = os.environ if environ is None else environ
    profile = env.get("CASCADE_GATE_PROFILE", "lens")
    repo = os.path.realpath(REPO)
    if profile == "builder":
        if not _inside(resolved, repo):
            return None
        rel = os.path.relpath(resolved, repo)
        for prefix in BUILDER_DENIED:
            if rel == prefix or rel.startswith(prefix + os.sep):
                return (f"a builder writes code, never `{prefix}` — records go through `node.py` "
                        f"and git is the orchestrator's")
        return None
    if profile != "lens":
        return f"unknown CASCADE_GATE_PROFILE {profile!r}"
    copy = env.get("CASCADE_GATE_COPY", "")
    if copy and _inside(resolved, copy):
        return None
    if _inside(resolved, repo):
        return ("inside the live repository. A lens mutates only its isolated copy"
                + (f" at {copy}" if copy else " (none was issued to this run)")
                + " and records its verdict through `node.py`.")
    return None


def deny(reason: str) -> None:
    print(json.dumps({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }
    }))
    raise SystemExit(0)


def main() -> None:
    raw = sys.stdin.read()
    if not raw.strip():
        deny("rundir_gate: empty hook payload — refusing rather than guessing what was asked")
    payload = json.loads(raw)
    tool = payload.get("tool_name")

    if tool in FILE_TOOLS:
        target = (payload.get("tool_input") or {}).get("file_path") or ""
        if target:
            refusal = file_write_refusal(os.path.realpath(os.path.expanduser(target)))
            if refusal:
                deny(f"rundir_gate: {tool} targets {target}: {refusal}")
        return

    if tool != "Bash":
        return
    cmd = (payload.get("tool_input") or {}).get("command") or ""
    if not cmd.strip():
        return

    # QUOTED TEXT IS AN ARGUMENT, NOT A REDIRECT. A planner's `node.py create --objective "a -> b"`
    # carries a `>` that matched the redirect pattern and was denied, stranding the record write.
    if SHELL_WRITE.search(QUOTED.sub("''", cmd)):
        deny("rundir_gate: shell-mediated file write. Use the Write tool, which leaves an auditable "
             "row; `node.py` is the only path that may write a cascade record.")

    for seg in re.split(r"[;&|]+|\$\(|`", cmd):
        toks = []
        try:
            toks = shlex.split(seg)
        except ValueError:
            toks = seg.split()
        for i, t in enumerate(toks):
            if t == "git" and i + 1 < len(toks):
                sub = next((x for x in toks[i + 1:] if not x.startswith("-")), "")
                if sub and sub not in READ_ONLY_GIT:
                    deny(f"rundir_gate: read-only git in a lens RunDir — `git {sub}` is "
                         f"orchestrator-only (HYLLA.md §6). Report what you found; do not land it.")


if __name__ == "__main__":
    try:
        main()
    except SystemExit:
        raise
    except Exception as e:  # fail CLOSED
        deny(f"rundir_gate: {type(e).__name__}: {e} — denying, because a gate that errors open "
             f"lets the call through with no refusal in the transcript")
