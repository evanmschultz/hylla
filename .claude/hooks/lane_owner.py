"""Release the lane jobs an agent launched when that agent stops (DL-663).

A lane app quits when its owner process ends (`focus.quit_with_owner`), and the owner is the
nearest `claude` process. Every subagent of a session runs inside that one process, so an agent
that ends without `lanes.py release` left its app, front end and daemon up until the whole session
ended. Claude Code names the agent a hook fires in: `agent_id` is on every hook input inside a
subagent, PreToolUse included, and on SubagentStop (code.claude.com/docs/en/hooks, "Common input
fields" and "SubagentStop input").

    PostToolUse (Bash) a command that launched a lane job (`lanes.py app|sim|pair|declare <job>`,
                       `focus.py open-binary --job <job>`) and SUCCEEDED records the agent as one
                       of the job's holders (`succeeded`, `claims`); `lanes.py release <job>` (or
                       `lanetest.py release <job>`) drops it.
    SubagentStop       drops the agent from every job it holds; a job left with no holder is
                       released (`lanetest.py release`), detached, so the stop never waits on it.

WHY POSTTOOLUSE AND NEVER PRETOOLUSE: PreToolUse fires before permission and before the command
runs. An agent whose launch was then denied, refused or failed would hold a job someone else
started (a script, `bash -c`, the developer, a session before this hook), and its stop would end
that job. A job the hook never saw an agent launch successfully is released by no SubagentStop.

A STOP THAT IS BLOCKED STILL RELEASES. A SubagentStop hook that blocks keeps the agent running,
and `stop_hook_active` is true only on a stop that follows such a block; nothing in the input says
whether some other hook will block this one (code.claude.com/docs/en/hooks, "SubagentStop input",
"Stop input"). So every SubagentStop releases. An agent kept running past it has lost its claim and
reclaims by launching again; its app may be ended under it, which is the cheaper failure than an
app no one ends.

A job another agent also launched keeps running until the last of them stops. A launch from the
session itself (no `agent_id`) holds the job as `session:<id>`, which no SubagentStop removes: the
session's own owner watch and `release` end it. The holders live in the job's own test dir
(`agents.json`), so a released job carries none and a stale claim goes with the dir.

NEVER A BLOCK: this is bookkeeping, not a guard. Exit 2 is never used; a failure exits 1, which
Claude Code shows and does not block on, says why on stderr, and appends it to LOG in the session's
scratchpad. What it cannot read (a launch inside `bash -c '...'` or a script) it does not record:
the owner watch still ends that app with the session.
"""

import fcntl
import json
import os
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
TOOLS = os.path.join(HERE, "..", "tools")
sys.path.insert(0, HERE)
import shell_words as sw  # noqa: E402

LOG = "lane_owner.log"
CLAIMS = "agents.json"
# Verbs of lanes.py that start processes recorded under the job.
LAUNCH_VERBS = frozenset({"app", "sim", "pair", "declare"})
SCRIPTS = frozenset({"lanes.py", "focus.py", "lanetest.py"})
# lanes.py options before its verb that take a value.
LANES_VALUED = frozenset({"--repo"})
PYTHON = ("python", "python3")


def _is_python(word):
    name = os.path.basename(word)
    return name in PYTHON or (name.startswith("python3.") and name[8:].isdigit())


def _script(tokens):
    """(script basename, its arguments) for `python [opts] <script> args`, else None."""
    k = sw._effective_cmd_index(tokens)
    if k is None or not _is_python(tokens[k]):
        return None
    i = k + 1
    while i < len(tokens) and tokens[i].startswith("-"):
        if tokens[i] in ("-c", "-m", "-"):
            return None
        i += 2 if tokens[i] in ("-X", "-W") else 1
    if i >= len(tokens) or os.path.basename(tokens[i]) not in SCRIPTS:
        return None
    return os.path.basename(tokens[i]), tokens[i + 1:]


def _lanes_claim(args):
    i = 0
    while i < len(args) and args[i].startswith("-"):
        i += 2 if args[i] in LANES_VALUED else 1
    if i + 1 >= len(args):
        return None
    verb, job = args[i], args[i + 1]
    if verb == "release":
        return ("release", job)
    if verb in LAUNCH_VERBS and "--check" not in args[i + 2:]:
        return ("launch", job)
    return None


def _focus_claim(args):
    if args[:1] != ["open-binary"]:
        return None
    for i, word in enumerate(args):
        if word == "--job" and i + 1 < len(args):
            return ("launch", args[i + 1])
        if word.startswith("--job="):
            return ("launch", word.split("=", 1)[1])
    return None


def claims(command):
    """[(\"launch\" | \"release\", job)] for each lane job command on the line, in order.

    The hook sees only the whole line's success, so a launch counts only when that success proves
    it: every separator after it is `&&`. Behind `;`, `||`, `|`, `&` or a newline the launch may
    have failed while the line succeeded, and a failed launch claimed would make its agent the
    holder of a job someone else started. A release counts wherever it is: dropping a claim can
    only leave a job running, which the owner watch still ends."""
    if not isinstance(command, str) or not any(s in command for s in SCRIPTS):
        return []
    parts = sw._segments_with_separators(command)
    out = []
    for k, (segment, _) in enumerate(parts):
        tokens = sw.split_tokens(segment)
        if not tokens:
            continue
        found = _script(tokens)
        if found is None:
            continue
        name, args = found
        claim = (_lanes_claim(args) if name == "lanes.py" else
                 _focus_claim(args) if name == "focus.py" else
                 ("release", args[1]) if args[:1] == ["release"] and len(args) > 1 else None)
        if claim is None:
            continue
        proven = all(sep in ("&&", "") for _, sep in parts[k:])
        if claim[0] == "release" or proven:
            out.append(claim)
    return out


def succeeded(event):
    """Whether the Bash call this PostToolUse reports ran to completion. PostToolUse fires only for
    a call that succeeded; a non-zero exit fires PostToolUseFailure instead. Bash's
    `tool_response` carries `stdout`, `stderr`, `interrupted` and `isImage`, no exit code
    (code.claude.com/docs/en/hooks, "PostToolUse input", "PostToolUse decision control",
    "PostToolUseFailure input"). A call sent to the background has not finished when it reports,
    so its success is unknown."""
    response = event.get("tool_response")
    tool_input = event.get("tool_input") or {}
    if not isinstance(response, dict) or response.get("interrupted") is not False:
        return False
    return not tool_input.get("run_in_background")


def _tools():
    sys.path.insert(0, TOOLS)
    import lanetest
    import reap
    return lanetest, reap


class _Locked:
    """The job's holder file, read and rewritten under an exclusive lock.

    WHY A SEPARATE LOCK FILE AND A REPLACE: a hook killed mid-write must leave the old map or the
    new one, never half of one, so `save` writes a temp file beside it and renames it over. A
    rename gives the path a new inode, so a lock held on the holder file itself would no longer
    exclude the next writer; the lock lives on a file nothing renames."""

    def __init__(self, path):
        self.path = path

    def __enter__(self):
        self.lock = open(self.path + ".lock", "a", encoding="utf-8")
        try:
            fcntl.flock(self.lock, fcntl.LOCK_EX)
            try:
                with open(self.path, encoding="utf-8") as fh:
                    text = fh.read()
            except FileNotFoundError:
                text = ""
            self.holders = json.loads(text) if text.strip() else {}
            if not isinstance(self.holders, dict):
                raise ValueError(f"{self.path} is not a holder map")
        except BaseException:
            self.lock.close()
            raise
        return self

    def save(self):
        fd, tmp = tempfile.mkstemp(dir=os.path.dirname(self.path),
                                   prefix=os.path.basename(self.path) + ".", suffix=".tmp")
        try:
            with os.fdopen(fd, "w", encoding="utf-8") as fh:
                json.dump(self.holders, fh, indent=1)
                fh.flush()
                os.fsync(fh.fileno())
            os.replace(tmp, self.path)
        except BaseException:
            try:
                os.unlink(tmp)
            except FileNotFoundError:
                pass
            raise

    def __exit__(self, *exc):
        self.lock.close()


def _holder(event):
    agent = event.get("agent_id")
    return agent if isinstance(agent, str) and agent else f"session:{event.get('session_id')}"


def record(event, say):
    found = claims((event.get("tool_input") or {}).get("command"))
    if not found:
        return
    lanetest, reap = _tools()
    holder = _holder(event)
    ran = succeeded(event)
    for kind, job in found:
        lanetest.check_job(job)
        if kind == "launch" and not ran:
            say(f"not claimed {job} for {holder}: the call was interrupted, backgrounded or "
                "reported no result, so the launch is not known to have succeeded")
            continue
        if kind == "release":
            path = lanetest.testdir(job, reap._root(None))
            if not os.path.isdir(path):
                continue
        else:
            path, _ = lanetest.ensure(job)
        with _Locked(os.path.join(path, CLAIMS)) as held:
            if kind == "launch":
                held.holders[holder] = {"at": time.strftime("%Y-%m-%dT%H:%M:%S")}
            else:
                held.holders.pop(holder, None)
            held.save()
        say(f"{kind} {job} by {holder}")


def _held_jobs(lanetest, reap):
    root = reap._root(None)
    for name in sorted(os.listdir(root)):
        if not name.startswith(lanetest.TESTDIR_PREFIX):
            continue
        claims_path = os.path.join(root, name, CLAIMS)
        if os.path.isfile(claims_path):
            yield name[len(lanetest.TESTDIR_PREFIX):], claims_path


def release_agent(event, say, log_path):
    agent = event.get("agent_id")
    if not isinstance(agent, str) or not agent:
        return
    lanetest, reap = _tools()
    failed = []
    # One job's failure is that job's: the others this agent holds are still released.
    for job, path in _held_jobs(lanetest, reap):
        try:
            _release_one(job, path, agent, say, log_path)
        except Exception as e:  # noqa: BLE001 - logged, named below, and the exit says so
            say(f"could not release {job} for agent {agent}: {type(e).__name__}: {e}")
            failed.append(job)
    if failed:
        raise ValueError(f"jobs not released for agent {agent}: {', '.join(failed)}")


def _release_one(job, path, agent, say, log_path):
    with _Locked(path) as held:
        if agent not in held.holders:
            return
        held.holders.pop(agent)
        held.save()
        others = sorted(held.holders)
    if others:
        say(f"kept {job}: agent {agent} stopped, still held by {', '.join(others)}")
        return
    with open(log_path, "ab") as out:
        subprocess.Popen([sys.executable, "-B", os.path.join(TOOLS, "lanetest.py"), "release",
                          job], stdin=subprocess.DEVNULL, stdout=out,
                         stderr=subprocess.STDOUT, start_new_session=True)
    say(f"release started {job}: agent {agent} stopped and nothing else holds it")


def main():
    raw = sys.stdin.read()
    log_path = os.path.join(tempfile.gettempdir(), LOG)
    try:
        event = json.loads(raw)
        if not isinstance(event, dict):
            raise ValueError("not a JSON object")
        scratch = event.get("scratchpad_dir")
        if isinstance(scratch, str) and os.path.isdir(scratch):
            log_path = os.path.join(scratch, LOG)
    except ValueError as e:
        event, why = None, f"unreadable hook input ({e})"
    lines = []

    def say(line):
        lines.append(f"{time.strftime('%H:%M:%S')} {line}")
    code = 0
    try:
        if event is None:
            raise ValueError(why)
        name = event.get("hook_event_name")
        if name == "PostToolUse" and event.get("tool_name") == "Bash":
            record(event, say)
        elif name == "SubagentStop":
            release_agent(event, say, log_path)
    except Exception as e:  # noqa: BLE001 - bookkeeping must never block the call it watches
        say(f"could not record lane ownership: {type(e).__name__}: {e}")
        print(f"lane_owner: {lines[-1]} (logged to {log_path}); the call goes ahead, and an "
              "app this agent launched lives until its session ends or `lanes.py release`",
              file=sys.stderr)
        code = 1
    if lines:
        try:
            with open(log_path, "a", encoding="utf-8") as fh:
                fh.write("".join(line + "\n" for line in lines))
        except OSError as e:
            print(f"lane_owner: cannot write {log_path}: {e}", file=sys.stderr)
            code = 1
    return code


if __name__ == "__main__":
    sys.exit(main())
