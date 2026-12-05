"""Run the PreToolUse guards for one tool call in ONE process, so any way one fails DENIES.

    python3 -B fail_closed.py <guard.py> [<guard.py> ...]

Claude Code blocks a PreToolUse call only on exit 2 or a deny decision; without `onFailure: block`,
any other exit, and a hook it times out, lets the call RUN. A guard that crashes (an import the
interpreter lacks, a syntax newer than it, an uncaught exception) would allow the very command it
exists to stop, so every outcome here except the guards' own verdicts is a deny. The settings lines
set `onFailure: block` for what this file cannot see: a stall before its timer is armed.

Each guard is imported and its `main()` run with the hook input on stdin, in order. The first
deny wins. Every guard allowing (`main()` returns 0, prints nothing) allows. Anything else denies
with a reason naming the guard: an exception, another return value, no `main`, output that is not a
deny decision.

Every deny this file decides leaves as exit 0 with a deny decision on stdout, because Claude Code
reads stdout JSON only on exit 0, and only JSON can carry the alert. A guard's exit-2 deny becomes
a decision with its stderr text as the reason. A guard's own deny decision keeps all its fields.
With HYLLA_TERMINAL set, the decision also holds `terminalSequence`, the same OSC 777 attention
marker the Notification hook sends, so the developer sees a refusal too. Under tmux (TMUX and
TMUX_PANE set) the marker is written, wrapped for passthrough, to the pane's tty instead, since
`terminalSequence` rejects the wrapped form; that write runs after the decision, within
TMUX_TIMEOUT_S. A failure to alert changes no verdict. Every deny decision's reason is also written
to stderr, a guard's own included, so if the decision cannot be written the deny falls back to
exit 2 with the reason there. Never the command, which may hold a secret.

The timer and the backstop below are stopped before any decision is written, so neither can add
to it or follow it. One run writes at most one decision: a second attempt exits 2 at once, since
two JSON objects on stdout are no deny.

One process, because a process per guard costs a Python start each on every Bash call.

TIMEOUT_S bounds the whole run, well under Claude Code's own hook timeout, because that timeout
blocks the call only after its long limit, and names no guard. A guard still deciding at that point
is denied, named, even one that catches the timeout and returns an allow. A guard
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
log, not guessed. The log rolls to one `.1` past TIMES_LOG_MAX_BYTES, so a timeout or crash line
also goes to FAILURES_LOG, which never rolls. A log that cannot be written changes no verdict and
says so on stderr. Two denies leave no line in either: the wrong-Python deny and a guard stuck in
one C call, which ends through `faulthandler`.
"""

import os
import sys
import time

STARTED = time.time()
ALLOW, DENY = 0, 2
GUARD_PYTHON = (3, 11)
# Long enough that a machine stalled by load still gets a verdict rather than a lockout from the
# shell, including the commands that would show the load. Far under Claude Code's own limit (600 s
# by default), so the guards decide before that limit does. Spending it only delays a call; every
# guard still decides, and running out still denies.
TIMEOUT_S = 30
SCRATCH_VAR = "CASCADE_SCRATCH_ROOT"
SCRATCH_MARKER = ".hylla-scratch-root"
TIMES_LOG = "hylla-hook-times.jsonl"
# About 5,000 runs: an hour or more of a busy session, enough to see what came before a lockout.
TIMES_LOG_MAX_BYTES = 1 << 20
# Never rolled, since an overnight lockout must still be readable the next day. Only a failed run
# writes it, about 450 to 600 bytes a line as measured through the whole Bash chain, so a million
# failed calls take about 450 to 600 MiB: a crashing guard denies every call, which stops the work
# that would add more. The leading dot keeps it out of the scratch sweep's prefixes.
FAILURES_LOG = ".hylla-hook-failures.jsonl"
FAILURE_VERDICTS = ("timeout", "crash")
# Set on the re-executed process, so an interpreter that still reports too old denies instead of
# re-executing forever.
REEXEC_VAR = "FAIL_CLOSED_REEXEC"
# The alert is the Notification hook's attention marker (app/src-tauri/src/modules/agent.rs).
ALERT_VAR = "HYLLA_TERMINAL"
ALERT_SEQUENCE = "\x1b]777;notify;Hylla;attention\x07"
TMUX_ALERT = "\x1bPtmux;\x1b\x1b]777;notify;Hylla;attention\x07\x1b\\"
# Short: the alert runs after the decision, and only delays the call.
TMUX_TIMEOUT_S = 1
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


def _tmux_alert():
    """Write the wrapped marker to the tmux pane's tty. Never changes a verdict."""
    try:
        import subprocess
        shown = subprocess.run(
            ["tmux", "display", "-p", "-t", os.environ["TMUX_PANE"], "#{pane_tty}"],
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=TMUX_TIMEOUT_S)
        tty = shown.stdout.decode("utf-8", "replace").strip()
        if tty:
            # Non-blocking: a pane whose output is stopped must not hold the call.
            fd = os.open(tty, os.O_WRONLY | os.O_NOCTTY | os.O_NONBLOCK)
            try:
                os.write(fd, TMUX_ALERT.encode("utf-8"))
            finally:
                os.close(fd)
    except BaseException:  # noqa: BLE001 - an alert that fails changes no verdict
        pass


def _under_tmux():
    return bool(os.environ.get("TMUX") and os.environ.get("TMUX_PANE"))


def _disarm():
    """Stop the timer and the faulthandler backstop, so neither can fire into or after a decision."""
    try:
        import signal
        signal.setitimer(signal.ITIMER_REAL, 0)
        # A SIGALRM already delivered runs its Python handler later; ignoring it drops that too.
        signal.signal(signal.SIGALRM, signal.SIG_IGN)
    except BaseException:  # noqa: BLE001 - a second decision still exits 2 below
        pass
    try:
        import faulthandler
        faulthandler.cancel_dump_traceback_later()
    except BaseException:  # noqa: BLE001 - a backstop that fires still ends in exit 2
        pass


# Set once a decision is written: a second would make stdout two JSON objects, which is no deny.
_DECIDED = [False]


def _emit(decision, text):
    """Leave as a deny: exit 0 with `decision`, plus the alert. `text` is the guard's own decision
    text, written as it gave it when no alert is added. The reason also goes to stderr. When the
    decision cannot be written, exit 2. A second decision exits 2 at once."""
    _disarm()
    specific = decision.get("hookSpecificOutput")
    reason = specific.get("permissionDecisionReason") if isinstance(specific, dict) else None
    if not isinstance(reason, str) or not reason:
        reason = "A guard refused this call and gave no reason."
    try:
        sys.__stderr__.write(reason + "\n")
        sys.__stderr__.flush()
    except BaseException:  # noqa: BLE001 - stderr is lost; the decision still goes out
        pass
    if _DECIDED[0]:
        try:
            sys.__stderr__.write("fail_closed: a second decision was attempted, so this call is "
                                 "denied by exit 2.\n")
            sys.__stderr__.flush()
        finally:
            os._exit(DENY)
    _DECIDED[0] = True
    alert = bool(os.environ.get(ALERT_VAR))
    try:
        if alert and not _under_tmux():
            import json
            try:
                text = json.dumps(dict(decision, terminalSequence=ALERT_SEQUENCE))
            except BaseException:  # noqa: BLE001 - the guard's own deny stands as it gave it
                pass
        sys.__stdout__.write(text)
        sys.__stdout__.flush()
    except BaseException:  # noqa: BLE001 - every failure of the decision still denies
        # At once: the unwritten bytes would fail again at interpreter exit, which exits 120.
        os._exit(DENY)
    # After the decision and with the timer stopped, so the alert can neither delay nor change it.
    if alert and _under_tmux():
        _tmux_alert()
    return ALLOW


def _refuse(reason):
    """Leave as a deny decision carrying `reason`."""
    try:
        import json
        decision = {"hookSpecificOutput": {
            "hookEventName": "PreToolUse", "permissionDecision": "deny",
            "permissionDecisionReason": reason}}
        text = json.dumps(decision)
    except BaseException:  # noqa: BLE001 - every failure of the decision still denies
        _disarm()
        sys.__stderr__.write(reason + "\n")
        return DENY
    return _emit(decision, text)


def _deny(guard, why):
    reason = ("DENIED: the {0} hook failed, so this call cannot be shown permitted "
              "(Python {1} at {2}). {3}").format(guard, sys.version.split()[0], sys.executable, why)
    return _refuse(reason)


def _last_line(text):
    lines = [line for line in text.splitlines() if line.strip()]
    return lines[-1].strip() if lines else "no error text"


def _deny_decision(text):
    """`text` parsed when it is one deny decision, else None."""
    import json
    try:
        decision = json.loads(text)
    except ValueError:
        return None
    if not isinstance(decision, dict):
        return None
    specific = decision.get("hookSpecificOutput")
    if isinstance(specific, dict) and specific.get("permissionDecision") == "deny":
        return decision
    return None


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


def _append_line(path, record):
    import json
    fd = os.open(path, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o644)
    try:
        os.write(fd, (json.dumps(record) + "\n").encode("utf-8"))
    finally:
        os.close(fd)


def log_failure(root, record, load1):
    """Keep a timeout or crash line where no roll reaches it. Separate from the timing log's write,
    so a loss of either file, or of the load reading, keeps the other. The runner's verdict is
    already fixed when this runs, and nothing here may escape into its `finally`."""
    path = os.path.join(root, FAILURES_LOG)
    try:
        _append_line(path, dict(record, load1=load1))
    except (OSError, ValueError, TypeError) as exc:
        sys.__stderr__.write("fail_closed: the failure log {0} was not written: {1}\n".format(
            path, exc))


def log_times(raw, verdict, timings, landed):
    """Append this run's line to the timing log, rolling it past TIMES_LOG_MAX_BYTES, and a failed
    run's line to the failure log too."""
    import json
    path = times_log()
    if path is None:
        return
    try:
        tool = json.loads(raw.decode("utf-8")).get("tool_name")
    except (ValueError, AttributeError):
        tool = None
    record = {"at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(STARTED)),
              "s": round(time.time() - STARTED, 3), "verdict": verdict, "tool": tool,
              "pid": os.getpid(), "guards": [[g, round(s, 3)] for g, s in timings],
              "timeout": landed}
    load1 = None
    try:
        # Inside the try: `getloadavg` raises OSError when the kernel will not say, and this runs
        # in the runner's `finally`, where an escape would deny the call.
        load1 = round(os.getloadavg()[0], 2)
        try:
            if os.path.getsize(path) >= TIMES_LOG_MAX_BYTES:
                os.replace(path, path + ".1")
        except OSError:
            pass  # no log yet: nothing to roll
        _append_line(path, dict(record, load1=load1))
    except OSError as exc:
        sys.__stderr__.write("fail_closed: the timing log {0} was not written: {1}\n".format(
            path, exc))
    if verdict in FAILURE_VERDICTS:
        log_failure(os.path.dirname(path), record, load1)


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

    signal.signal(signal.SIGALRM, on_alarm)
    signal.setitimer(signal.ITIMER_REAL, TIMEOUT_S)
    faulthandler.dump_traceback_later(TIMEOUT_S + 2, exit=True, file=sys.__stderr__)
    try:
        for guard in guards:
            current[0] = guard
            path = os.path.join(HERE, guard)
            began = time.time()
            try:
                code, out, err = run_guard(path, raw)
            except Timeout:
                timings.append((guard, time.time() - began))
                return too_slow(guard)
            except BaseException as exc:  # noqa: BLE001 - every failure of a guard denies
                timings.append((guard, time.time() - began))
                said[0] = "crash"
                detail = traceback.format_exception_only(type(exc), exc)
                return _deny(guard, "It raised {0}".format(_last_line("".join(detail))))
            timings.append((guard, time.time() - began))
            if fired[0]:
                return too_slow(guard)
            if code == DENY:
                said[0] = "deny"
                # The reason is the guard's stderr; _refuse writes it there once.
                return _refuse(err.strip() or "A guard refused this call and gave no reason.")
            if err:
                sys.__stderr__.write(err)
            if code != ALLOW:
                said[0] = "crash"
                return _deny(guard, "It exited {0}: {1}".format(code, _last_line(err)))
            if out.strip():
                decision = _deny_decision(out)
                if decision is not None:
                    said[0] = "deny"
                    return _emit(decision, out)
                return refuse(guard, "It printed output that is not a deny decision: {0!r}".format(
                    out.strip()[:200]))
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
