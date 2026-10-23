"""Run the PreToolUse guards for one tool call in ONE process, so any way one fails DENIES.

    python3 -B fail_closed.py <guard.py> [<guard.py> ...]

Claude Code blocks a PreToolUse call only on exit 2 or a deny decision; any other exit, and a hook
it times out, lets the call RUN. A guard that crashes (an import the interpreter lacks, a syntax
newer than it, an uncaught exception) would allow the very command it exists to stop, so every
outcome here except the guards' own verdicts is a deny.

Each guard is imported and its `main()` run with the hook input on stdin, in order. The first
deny wins and is passed on as the guard gave it: exit 2 with its stderr reason, or exit 0 with its
deny decision on stdout. Every guard allowing (`main()` returns 0, prints nothing) allows. Anything
else denies with a reason naming the guard: an exception, another return value, no `main`, output
that is neither a deny decision nor a rewrite.

A REWRITE is the one output besides a deny: `hookSpecificOutput.updatedInput` with no
`permissionDecision`, which Claude Code applies and then puts through its normal permission
evaluation (`build_nice.py` puts build commands under `nice`). The other guards judged the line as
written, but the shell runs the rewritten one, so every guard judges that too before it is passed
on: a rewrite they refuse denies, as do two rewrites of one call and a rewrite that changes again.

One process, because a process per guard costs a Python start each on every Bash call.

TIMEOUT_S bounds the whole run, well under Claude Code's own hook timeout, because a hook Claude
Code times out lets the call run. A guard still deciding at that point is denied, named, even one
that catches the timeout and returns an allow. A guard
stuck inside one C call never returns to Python, so no handler can run; two seconds later
`faulthandler` prints where every thread stands, which names the guard's file, and exits 1, and the
settings line's `|| exit 2` makes that a deny.

The guards need Python 3.11 (`tomllib`, possessive regex quantifiers). macOS puts 3.9 at
/usr/bin/python3, so under an older interpreter this re-executes itself, in place, under the
newest `python3.N` on PATH that is new enough; with none, the call is denied, naming the version.
This file must itself parse on any Python 3 a PATH lookup can find, since a crash here is the
failure it exists to prevent: no annotations, no match, no walrus, no f-strings. The settings line
adds `|| exit 2` for the case no Python code can catch, an interpreter that does not start.

A timeout deny says where the timer landed: the innermost line, and the guard's own line it was
reached from, since the guard named is only the one running, never proof of what was slow. Every
run appends one JSON line to TIMES_LOG in the declared scratch root (CASCADE_SCRATCH_ROOT, with its
marker): the wall time of the whole run and of each guard, the verdict, load1, and where a timeout
landed. Never the command, which may hold a secret. A lockout under load is then read from the
log, not guessed. The log rolls to one `.1` past TIMES_LOG_MAX_BYTES; a log that cannot be written
changes no verdict and says so on stderr.
"""

import os
import sys
import time

STARTED = time.time()
ALLOW, DENY = 0, 2
GUARD_PYTHON = (3, 11)
TIMEOUT_S = 10
SCRATCH_VAR = "CASCADE_SCRATCH_ROOT"
SCRATCH_MARKER = ".hylla-scratch-root"
TIMES_LOG = "hylla-hook-times.jsonl"
# About 5,000 runs: hours of a busy session, enough to see a lockout and what came before it.
TIMES_LOG_MAX_BYTES = 1 << 20
# Set on the re-executed process, so an interpreter that still reports too old denies instead of
# re-executing forever.
REEXEC_VAR = "FAIL_CLOSED_REEXEC"
HERE = os.path.dirname(os.path.abspath(__file__))


class Timeout(BaseException):
    """Raised into a guard at TIMEOUT_S. A BaseException, so a guard's `except Exception` cannot
    swallow it."""


def _versioned_python(name):
    """The minor version a `python3.N` file name declares, or None."""
    prefix = "python3."
    if name.startswith(prefix) and name[len(prefix):].isdigit():
        return int(name[len(prefix):])
    return None


def guard_interpreter():
    """The newest `python3.N` (N at or above the floor) in the first PATH directory holding one."""
    for directory in os.environ.get("PATH", "").split(os.pathsep):
        try:
            names = os.listdir(directory or ".")
        except OSError:
            continue
        best = None
        for name in names:
            minor = _versioned_python(name)
            path = os.path.join(directory, name)
            if (minor is not None and minor >= GUARD_PYTHON[1]
                    and (best is None or minor > best[0])
                    and os.path.isfile(path) and os.access(path, os.X_OK)):
                best = (minor, path)
        if best:
            return best[1]
    return None


def _deny(guard, why):
    sys.__stderr__.write(
        "DENIED: the {0} hook failed, so this call cannot be shown permitted "
        "(Python {1} at {2}). {3}\n".format(guard, sys.version.split()[0], sys.executable, why))
    return DENY


def _last_line(text):
    lines = [line for line in text.splitlines() if line.strip()]
    return lines[-1].strip() if lines else "no error text"


def _is_deny(text):
    import json
    try:
        decision = json.loads(text)
    except ValueError:
        return False
    if not isinstance(decision, dict):
        return False
    specific = decision.get("hookSpecificOutput")
    return isinstance(specific, dict) and specific.get("permissionDecision") == "deny"


def _rewritten_input(text):
    """The `updatedInput` of a rewrite, or None when `text` is not one.

    A rewrite changes the call's input and decides nothing: Claude Code applies it and then runs
    its normal permission evaluation on it. One that also carries a `permissionDecision` would
    approve or defer the call, which no guard here may do, so it is not a rewrite."""
    import json
    try:
        decision = json.loads(text)
    except ValueError:
        return None
    if not isinstance(decision, dict) or set(decision) != {"hookSpecificOutput"}:
        return None
    specific = decision["hookSpecificOutput"]
    if (not isinstance(specific, dict) or "permissionDecision" in specific
            or specific.get("hookEventName") != "PreToolUse"):
        return None
    updated = specific.get("updatedInput")
    return updated if isinstance(updated, dict) else None


def landed_at(frame, guard_path):
    """Where a timer landed: the innermost line, and the guard file's own line it came from."""
    def place(f):
        return "{0}:{1} in {2}".format(f.f_code.co_filename, f.f_lineno, f.f_code.co_name)
    if frame is None:
        return "no Python frame"
    here = place(frame)
    outer = frame
    while outer is not None and os.path.abspath(outer.f_code.co_filename) != guard_path:
        outer = outer.f_back
    if outer is None or outer is frame:
        return here
    return "{0}, reached from {1}".format(here, place(outer))


def times_log():
    """The timing log's path in the declared scratch root, or None when no root is declared."""
    root = os.environ.get(SCRATCH_VAR, "")
    if not root or not os.path.isfile(os.path.join(root, SCRATCH_MARKER)):
        return None
    return os.path.join(root, TIMES_LOG)


def log_times(raw, verdict, timings, landed):
    """Append this run's line to the timing log, rolling it past TIMES_LOG_MAX_BYTES."""
    import json
    path = times_log()
    if path is None:
        return
    try:
        tool = json.loads(raw.decode("utf-8")).get("tool_name")
    except (ValueError, AttributeError):
        tool = None
    try:
        # Inside the try: `getloadavg` raises OSError when the kernel will not say, and this runs
        # in the runner's `finally`, where an escape would deny the call.
        record = {"at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(STARTED)),
                  "s": round(time.time() - STARTED, 3), "verdict": verdict, "tool": tool,
                  "load1": round(os.getloadavg()[0], 2), "pid": os.getpid(),
                  "guards": [[g, round(s, 3)] for g, s in timings], "timeout": landed}
        try:
            if os.path.getsize(path) >= TIMES_LOG_MAX_BYTES:
                os.replace(path, path + ".1")
        except OSError:
            pass  # no log yet: nothing to roll
        fd = os.open(path, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o644)
        try:
            os.write(fd, (json.dumps(record) + "\n").encode("utf-8"))
        finally:
            os.close(fd)
    except OSError as exc:
        sys.__stderr__.write("fail_closed: the timing log {0} was not written: {1}\n".format(
            path, exc))


def run_guard(path, raw):
    """(exit status, stdout, stderr) of one guard's `main()` given `raw` on stdin. Raises what the
    guard raises."""
    import contextlib
    import importlib.util
    import io
    name = os.path.basename(path)
    spec = importlib.util.spec_from_file_location("_guard_" + name[:-3].replace("-", "_"), path)
    if spec is None or spec.loader is None:
        raise ImportError("cannot load {0}".format(path))
    module = importlib.util.module_from_spec(spec)
    out, err = io.StringIO(), io.StringIO()
    saved = sys.stdin
    sys.stdin = io.TextIOWrapper(io.BytesIO(raw), encoding="utf-8")
    try:
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            spec.loader.exec_module(module)
            main = getattr(module, "main", None)
            if not callable(main):
                raise AttributeError("{0} defines no main()".format(name))
            try:
                code = main()
            except SystemExit as exc:
                code = exc.code
    finally:
        sys.stdin = saved
    return (0 if code is None else code), out.getvalue(), err.getvalue()


def run(argv):
    guards = argv[1:]
    if not guards:
        return _deny("fail_closed", "usage: fail_closed.py <guard.py> [<guard.py> ...]")
    if sys.version_info[:2] < GUARD_PYTHON:
        python = None if os.environ.get(REEXEC_VAR) else guard_interpreter()
        if python is None:
            return _deny(", ".join(guards), (
                "The guards need Python {0}.{1} or newer, and neither `python3` nor any "
                "`python3.N` on PATH is. Install one and put it on PATH; the call is not allowed "
                "until a guard can judge it.").format(*GUARD_PYTHON))
        os.environ[REEXEC_VAR] = "1"
        os.execv(python, [python, "-B", os.path.abspath(__file__)] + guards)

    import faulthandler
    import signal
    import traceback

    raw = sys.stdin.buffer.read()
    if HERE not in sys.path:
        sys.path.insert(0, HERE)
    current = [guards[0]]
    # Set before the raise, so a guard that catches the Timeout and returns an allow still denies.
    fired = [False]
    # Where the timer landed; each guard's (name, seconds); what the run decided.
    landed = [None]
    timings = []
    said = ["allow"]

    def on_alarm(signum, frame):
        fired[0] = True
        landed[0] = landed_at(frame, os.path.abspath(os.path.join(HERE, current[0])))
        raise Timeout()

    def refuse(guard, why):
        said[0] = "deny"
        return _deny(guard, why)

    def too_slow(guard):
        said[0] = "timeout"
        return _deny(guard, "It did not decide within {0}s; the timer landed at {1}.".format(
            TIMEOUT_S, landed[0]))

    def judge(payload, tag=""):
        """(exit status to return now, or None for every guard allowing; the one rewrite)."""
        rewrite = None
        for guard in guards:
            current[0] = guard
            path = os.path.join(HERE, guard)
            began = time.time()
            try:
                code, out, err = run_guard(path, payload)
            except Timeout:
                timings.append((guard + tag, time.time() - began))
                return too_slow(guard), None
            except BaseException as exc:  # noqa: BLE001 - every failure of a guard denies
                timings.append((guard + tag, time.time() - began))
                said[0] = "crash"
                detail = traceback.format_exception_only(type(exc), exc)
                return _deny(guard, "It raised {0}".format(_last_line("".join(detail)))), None
            timings.append((guard + tag, time.time() - began))
            if fired[0]:
                return too_slow(guard), None
            if err:
                sys.__stderr__.write(err)
            if code == DENY:
                said[0] = "deny"
                return DENY, None
            if code != ALLOW:
                said[0] = "crash"
                return _deny(guard, "It exited {0}: {1}".format(code, _last_line(err))), None
            if out.strip():
                if _is_deny(out):
                    said[0] = "deny"
                    sys.__stdout__.write(out)
                    return ALLOW, None
                updated = _rewritten_input(out)
                if updated is None:
                    return refuse(guard, "It printed output that is neither a deny decision nor "
                                 "a rewrite: {0!r}".format(out.strip()[:200])), None
                # Two rewrites of one call would each be judged without the other.
                if rewrite is not None:
                    return refuse(guard, "A second guard rewrote the call ({0} did first); one "
                                 "rewrite per call.".format(rewrite[0])), None
                rewrite = (guard, updated, out)
        return None, rewrite

    signal.signal(signal.SIGALRM, on_alarm)
    signal.setitimer(signal.ITIMER_REAL, TIMEOUT_S)
    faulthandler.dump_traceback_later(TIMEOUT_S + 2, exit=True, file=sys.__stderr__)
    try:
        import json
        verdict, rewrite = judge(raw)
        if verdict is not None:
            return verdict
        if rewrite is None:
            return ALLOW
        # The rewritten line is what the shell will run, so every guard judges it too; a rewrite
        # the guards would refuse denies, and a rewrite that rewrites again is not settled.
        try:
            event = json.loads(raw.decode("utf-8"))
        except ValueError:
            return refuse(rewrite[0], "It rewrote a call whose input is not JSON.")
        if not isinstance(event, dict):
            return refuse(rewrite[0], "It rewrote a call whose input is not an object.")
        event["tool_input"] = rewrite[1]
        verdict, again = judge(json.dumps(event).encode("utf-8"), " (rewrite)")
        if verdict is not None:
            return verdict
        if again is not None:
            return refuse(again[0], "It rewrote its own rewrite again; a rewrite must be final.")
        said[0] = "rewrite"
        sys.__stdout__.write(rewrite[2])
        return ALLOW
    except Timeout:
        return too_slow(current[0])
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        faulthandler.cancel_dump_traceback_later()
        # After the timer, so a slow disk can never turn into a timeout deny.
        log_times(raw, said[0], timings, landed[0])


def main():
    try:
        return run(sys.argv)
    except BaseException as exc:  # noqa: BLE001 - a crash here must deny too
        return _deny("fail_closed", "{0}: {1}".format(type(exc).__name__, exc))


if __name__ == "__main__":
    sys.exit(main())
