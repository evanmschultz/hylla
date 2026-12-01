"""secret_guard reads nothing but the event on its input, so its suite runs only when one of INPUTS changed.

`cargo xtask ci-job changed` skips `secret_guard_test.py` unless a path in its inputs changed, and
this file is what makes that skip safe: it runs in every lint that reaches a hook input, and in the nightly run. It watches Python's own audit
events while it loads the suite and while the suite judges every correctness case in this process,
the hook's stdin contract included. Loading may open only the files of INPUTS (or their bytecode)
and the pinned interpreter's standard library, whose version the skip also watches; a folder may
be listed only by the import system itself. Judging may open, list, spawn or connect nothing, and
may not read the environment or ask for a file's metadata (`os.stat`, `os.lstat`, `os.access`).
The suite's speed checks are left out: they time the same judging, and the full suite still runs
them whenever an input changed.

What it does not cover: the interpreter's standard library is allowed as a whole folder, so a
rebuild of the same Python version can change it with no change to the pin. The timing cases and
the one child-process launch (malformed input to a real interpreter) do not run under the audit.
Only calls through the `os` module are seen: a name bound before judging (`from os import
environ`) or a call to `posix` directly is not.

A new file here, a new import from outside the standard library, or a read the guard starts
doing turns this red, and the fix is to add that path to INPUTS here and to the list in
`xtask/src/ci_job.rs` (a test there holds the two lists together).
"""

import importlib.util
import io
import os
import subprocess
import sys
import sysconfig
from pathlib import Path

HERE = Path(__file__).resolve().parent
# The hook files the skip watches. Held equal to the `.claude/hooks/` entries of
# SECRET_GUARD_INPUTS in xtask/src/ci_job.rs by a test there.
INPUTS = ("secret_guard_test.py", "secret_guard.py", "shell_words.py")
# Reading any file is an input; listing a folder, a child process or a socket is an input too.
WATCHED = ("open", "os.listdir", "os.scandir", "subprocess.Popen", "os.system", "os.exec",
           "os.posix_spawn", "os.spawn", "os.fork", "socket.connect", "socket.getaddrinfo")

# The frames of the import system; a listing made from one is the import system finding a module.
IMPORT_SYSTEM = ("<frozen importlib._bootstrap>", "<frozen importlib._bootstrap_external>")

seen: list[tuple[str, str, bool]] = []
recording = False


def audit(event: str, args: tuple) -> None:
    if recording and event in WATCHED:
        # Frame 1 is the code that made the call the event is raised for.
        by_import = sys._getframe(1).f_code.co_filename in IMPORT_SYSTEM
        seen.append((event, str(args[0]) if args else "", by_import))


def touched(what: str):
    """A stand-in for `what` while the suite judges: any call is recorded and refused."""

    def refuse(*args, **_):
        seen.append((what, str(args[0]) if args else "", False))
        raise AssertionError(f"judging called {what}")

    return refuse


class NoEnvironment:
    """Stands in for `os.environ` while the suite judges: any use of it is recorded and refused."""

    def __getattr__(self, name):
        return touched(f"os.environ.{name}")

    def __getitem__(self, key):
        return touched("os.environ[]")(key)

    def __contains__(self, key):
        return touched("os.environ in")(key)

    def __iter__(self):
        return touched("os.environ iter")()

    def __len__(self):
        return touched("os.environ len")()


# What judging may not reach, each swapped for its stand-in while the suite judges.
NOT_IN_JUDGING = {"environ": NoEnvironment(), "stat": touched("os.stat"),
                  "lstat": touched("os.lstat"), "access": touched("os.access")}


def judging(run):
    """`run()` with `os`'s environment and metadata calls swapped for their stand-ins."""
    real = {name: getattr(os, name) for name in NOT_IN_JUDGING}
    for name, stand_in in NOT_IN_JUDGING.items():
        setattr(os, name, stand_in)
    try:
        return run()
    finally:
        for name, value in real.items():
            setattr(os, name, value)


def stdlib_dirs() -> list[Path]:
    return sorted({Path(sysconfig.get_paths()[k]).resolve() for k in ("stdlib", "platstdlib")})


def unlisted(opened: list[tuple[str, str, bool]]) -> list[str]:
    """Every watched event of loading that is not a read of INPUTS or of the standard library.

    The import system lists this folder and the standard library's to find a module; a file it
    finds here is then opened, and that read is judged like any other. A listing any other code
    makes is an input."""
    allowed = {HERE / name for name in INPUTS}
    stems = {name.removesuffix(".py") for name in INPUTS}
    out = []
    for event, target, by_import in opened:
        path = Path(target).resolve() if target else Path()
        in_stdlib = any(path.is_relative_to(d) for d in stdlib_dirs())
        if event in ("os.listdir", "os.scandir"):
            if not by_import or (path not in (HERE, HERE / "__pycache__") and not in_stdlib):
                out.append(f"{event} {target}")
        elif event != "open":
            out.append(f"{event} {target}")
        else:
            cached = path.parent == HERE / "__pycache__" and path.name.split(".", 1)[0] in stems
            if path not in allowed and not cached and not in_stdlib:
                out.append(f"open {target}")
    return out


class InProcess:
    """The suite's `subprocess` with `run` serving the guard's own main() in this process, so its
    stdin contract is judged under the audit hook too."""

    CompletedProcess = subprocess.CompletedProcess

    def __init__(self, guard):
        self.guard = guard

    def run(self, args, input=None, check=False, **_):
        # Compared as given: resolving the path would ask for metadata while judging.
        if Path(args[-1]) != HERE / "secret_guard.py":
            raise AssertionError(f"the suite ran something other than the guard: {args}")
        stdin, stdout = sys.stdin, sys.stdout
        sys.stdin, sys.stdout = io.StringIO(input or ""), io.StringIO()
        try:
            code = self.guard.main()
            out = sys.stdout.getvalue()
        finally:
            sys.stdin, sys.stdout = stdin, stdout
        if check and code:
            raise subprocess.CalledProcessError(code, args, out)
        return subprocess.CompletedProcess(args, code, out, "")


def main() -> int:
    global recording
    failures = []
    sys.addaudithook(audit)

    # Positive control: the hook sees a read of a file not on the list, and the list refuses it.
    recording = True
    with open(__file__, "rb"):
        pass
    recording = False
    control = unlisted(seen)
    if not any(Path(__file__).name in line for line in control):
        failures.append(f"CONTROL: a read of this file was not seen or not refused: {seen}")
    seen.clear()

    # Positive control: a listing outside the import system, the environment and a metadata check
    # are each seen and refused.
    recording = True
    os.listdir(HERE)
    recording = False
    if not unlisted(seen):
        failures.append(f"CONTROL: a listing outside the import system was not refused: {seen}")
    seen.clear()
    for probe in (lambda: os.environ.get("HOME"), lambda: "HOME" in os.environ,
                  lambda: os.path.exists(HERE), lambda: os.access(HERE, os.R_OK)):
        try:
            judging(probe)
        except AssertionError:
            pass
        if not seen:
            failures.append("CONTROL: an environment read or a metadata check was not seen")
        seen.clear()

    recording = True
    spec = importlib.util.spec_from_file_location("secret_guard_test", HERE / "secret_guard_test.py")
    suite = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(suite)
    recording = False
    loaded = unlisted(seen)
    failures += [f"loading reads a path not in INPUTS: {line}" for line in loaded]
    if not any(Path(t).name == "shell_words.py" for _, t, _ in seen):
        failures.append("CONTROL: loading the suite was not seen to read shell_words.py")
    seen.clear()

    suite.subprocess = InProcess(suite.g)
    suite.timing_cases = dict
    recording = True
    try:
        verdict = judging(suite.main)
    except AssertionError as refused:
        # A stand-in's refusal ends the suite; the call it refused is in `seen`.
        verdict = None
        failures.append(f"judging stopped: {refused}")
    recording = False
    if verdict not in (0, None):
        failures.append("the suite's correctness cases failed in process; run secret_guard_test.py")
    failures += [f"judging touched {event} {target}" for event, target, _ in seen]

    for line in failures:
        print(line)
    print(f"secret_guard inputs: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
