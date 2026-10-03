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

The guard runs as its own process, so its imports, `sys.path` and `__main__`
block behave as written. It runs under this interpreter when that is new enough
for the guards, and otherwise under a `python3.N` from PATH that is: macOS puts
its own 3.9 at /usr/bin/python3, and a guard that cannot import there would deny
every call for a reason the call did not give. With no new-enough interpreter on
PATH the call is denied, naming the version needed.

This file must itself parse on any Python 3 a PATH lookup can find, since a
crash here is the failure it exists to prevent: no annotations, no match, no
walrus, no modules newer than 3.6. The settings line adds `|| exit 2` for the
one case no Python code can catch, an interpreter that does not start.
"""

import os
import subprocess
import sys

ALLOW, DENY = 0, 2
# The oldest Python the guards import under: `tomllib`, and the possessive
# quantifiers and atomic groups that keep the secret patterns linear, are 3.11.
GUARD_PYTHON = (3, 11)


def _versioned_python(name):
    """The minor version a `python3.N` file name declares, or None."""
    prefix = "python3."
    if name.startswith(prefix) and name[len(prefix):].isdigit():
        return int(name[len(prefix):])
    return None


def guard_interpreter():
    """This interpreter if the guards import under it, else the newest `python3.N`
    (N at or above the floor) in the first PATH directory that holds one."""
    if sys.version_info[:2] >= GUARD_PYTHON:
        return sys.executable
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
    python = guard_interpreter()
    if python is None:
        return _deny(name, (
            "The guards need Python {0}.{1} or newer, and neither `python3` nor any "
            "`python3.N` on PATH is. Install one and put it on PATH; the call is "
            "not allowed until a guard can judge it."
        ).format(*GUARD_PYTHON))
    try:
        proc = subprocess.Popen(
            [python, "-B", guard], stderr=subprocess.PIPE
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
    if python != sys.executable:
        what += " It ran under {0}.".format(python)
    return _deny(name, what)


def main():
    try:
        return run(sys.argv)
    except BaseException as exc:  # noqa: BLE001 - a crash here must deny too
        return _deny("fail_closed", "{0}: {1}".format(type(exc).__name__, exc))


if __name__ == "__main__":
    sys.exit(main())
