"""Run one PreToolUse guard so that any way it fails DENIES the tool call.

Claude Code blocks a PreToolUse call only on exit 2 or a deny decision; every
other exit status is a non-blocking error and the call RUNS. A guard that
crashes (an import the interpreter lacks, a syntax newer than it, an uncaught
exception) exits 1 and so allows the very command it exists to stop. This
wrapper turns every outcome except the guard's own two verdicts into a deny.

The guard's verdicts pass through untouched: exit 0 with its stdout (empty, or
a deny/ask decision in JSON) and exit 2 with its stderr reason. Anything else
(another status, a signal, a guard that cannot be started) exits 2 with a reason
naming the guard, the interpreter and the error.

The guard runs as its own process under this interpreter, exactly as it ran
before, so its imports, `sys.path` and `__main__` block behave as written.

This file must itself parse on any Python 3 a PATH lookup can find, since a
crash here is the failure it exists to prevent: no annotations, no match, no
walrus, no modules newer than 3.6. The settings line adds `|| exit 2` for the
one case no Python code can catch, an interpreter that does not start.
"""

import os
import subprocess
import sys

ALLOW, DENY = 0, 2


def _deny(guard, why):
    sys.stderr.write(
        "DENIED: the {0} hook failed, so this call cannot be shown permitted "
        "(Python {1} at {2}). {3}\n".format(
            guard, sys.version.split()[0], sys.executable, why
        )
    )
    return DENY


def _last_line(text):
    lines = [line for line in text.splitlines() if line.strip()]
    return lines[-1].strip() if lines else "no error text"


def run(argv):
    if len(argv) != 2:
        return _deny("fail_closed", "usage: fail_closed.py <guard.py>, got {0!r}".format(argv[1:]))
    guard = os.path.join(os.path.dirname(os.path.abspath(__file__)), argv[1])
    name = os.path.basename(guard)
    try:
        proc = subprocess.Popen(
            [sys.executable, "-B", guard], stderr=subprocess.PIPE
        )
        _, err = proc.communicate()
    except BaseException as exc:  # noqa: BLE001 - every failure to run the guard denies
        return _deny(name, "It could not be started: {0}: {1}".format(type(exc).__name__, exc))
    err = err.decode("utf-8", "replace")
    if err:
        sys.stderr.write(err)
    if proc.returncode in (ALLOW, DENY):
        return proc.returncode
    if proc.returncode < 0:
        what = "It was killed by signal {0}.".format(-proc.returncode)
    else:
        what = "It exited {0}: {1}".format(proc.returncode, _last_line(err))
    return _deny(name, what)


def main():
    try:
        return run(sys.argv)
    except BaseException as exc:  # noqa: BLE001 - a crash here must deny too
        return _deny("fail_closed", "{0}: {1}".format(type(exc).__name__, exc))


if __name__ == "__main__":
    sys.exit(main())
