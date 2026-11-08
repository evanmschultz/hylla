"""A lane's test runtime: its data dir, the processes it launched, and its simulators.

    <root>/hylla-lanetest-<job>/          minted here, marker `.hylla-lanetest` naming <job>
        data/                             the lane binary's HYLLA_DATA_DIR
        home/                             the lane app's HOME, ZDOTDIR and XDG dirs (`home_env`)
            workspace/                    the folder the app is launched on
        pids.json                         every process launched for the lane: pid + identity

WHY A HOME OF ITS OWN: a lane app given the developer's HOME roots its file explorer, search and
terminals at his home folder. Its walks opened Desktop, Documents and Downloads, which made macOS
ask him for access to them, and its terminals ran his own login shell, startup files and history.
Under this HOME every one of those lands in throwaway folders; the shell startup files here source
nothing of his. `release` deletes it with the rest of the dir.

WHY PID + IDENTITY, NEVER A NAME MATCH: `pkill -f` kills other sessions. A pid alone is reused by the
OS, so each record also carries the process start time and executable `ps` reported at launch, and a
kill happens only when both still match. A mismatch keeps: a wrong keep costs a stray process, a
wrong kill costs someone's work.

WHY A KEEPER PROCESS FOR SIMULATORS: `devices.py` reaps `cas-sim-<job>-<pid>` once <pid> is gone. The
command that creates a simulator exits at once, so naming the device after it makes the device
reapable before anyone uses it. A detached `sleep <ttl>` owns the device instead: the TTL is how long
the device may outlive everything, and releasing the lane kills the keeper first.

WHY RELEASE ALSO STOPS WHAT NOBODY RECORDED: a lane app starts its terminal-sessions daemon by
re-executing itself; the daemon detaches, outlives the app and holds the data dir. It is stopped
only when its executable is inside this job's own build dirs AND it holds this job's test dir
(`_stop_strays`), by TERM alone.

`release` is the one teardown land.py and `reap.py sweep` both call. It refuses a dir it did not
mint (no marker, wrong job in the marker, a symlink, not a direct child of the root, a protected
name), keeps a dir some process still holds, and touches simulators only for a dir it minted —
and even then keeps any device whose owner pid still lives.

A lane app runs as its lane's slot, `app.hylla.test.slot<k>` (`app_slot`), never as its job.

`orphans` finds the test-app state `release` can never reach: `~/Library` entries for a slot no
test dir holds, or for an identifier of a job (`app.hylla.test.<job>`, from before slots) that has
no registered lane worktree and no test dir; either only while no process holds them. It lists
them; `--execute` deletes exactly those. `io.hylla.*` and every identifier outside the test prefix
are never read.

    python3 -B lanetest.py release <job> [--dry-run] [--keep-sims]
    python3 -B lanetest.py orphans [--execute]
"""

import json
import math
import os
import plistlib
import re
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import reap  # noqa: E402

TESTDIR_PREFIX = reap.TESTDIR_PREFIX
MARKER = ".hylla-lanetest"
IDENTIFIERS = "identifiers.json"
# macOS keys an app's own state by bundle identifier, outside HYLLA_DATA_DIR: WebKit storage,
# caches, logs, preferences, plugin stores. Measured: one 15 s run of a lane app wrote five of
# these. Deleted only for an identifier this lane RECORDED, and only under a test prefix, so
# stable (`app.hylla`) and dev (`app.hylla.dev`) state is out of reach by construction.
HOME_LIBRARY = os.path.expanduser("~/Library")
LIBRARY = HOME_LIBRARY
LIBRARY_DIRS = ("Application Support", "Caches", "Logs", "WebKit", "HTTPStorages")
# macOS keys two more dirs by identifier outside ~/Library: the per-user TEMP dir (WebKit's own
# scratch, `$TMPDIR/<ident>/WebKit`) and the per-user CACHE dir (`<ident>/com.apple.metalfe`).
# Measured: one real desktop launch wrote both. None reads them from `getconf`; a suite sets a list.
USER_DIRS = None
USER_DIR_KEYS = ("DARWIN_USER_TEMP_DIR", "DARWIN_USER_CACHE_DIR")
# Every segment after a test prefix is [a-z0-9-]: a dotted tail such as `app.hylla.test.slot1.extra`
# stays under the prefix that only test builds carry, and no segment can be empty or `..`.
TEST_ID = re.compile(r"^(app\.hylla\.test|io\.hylla\.mobile\.test)(\.[a-z0-9-]+)+$")
# The simctl runner `release` hands devices.py; None is the real one. Test suites set a recorder.
SIM_RUNNER = None
PIDS = "pids.json"
DATA = "data"
HOME = "home"
WORKSPACE = "workspace"
# Relative to the lane HOME. Every variable that names where a shell or tool keeps its own state.
HOME_DIRS = {"ZDOTDIR": "", "XDG_CONFIG_HOME": ".config", "XDG_CACHE_HOME": ".cache",
             "XDG_DATA_HOME": os.path.join(".local", "share"),
             "XDG_STATE_HOME": os.path.join(".local", "state")}
HISTFILE = ".zsh_history"
# What zsh reads from ZDOTDIR. The app's own shell integration sources these as the user's files.
ZSH_FILES = (".zshenv", ".zprofile", ".zshrc", ".zlogin")
ZSH_BODY = ("# A lane test app's shell. It sources none of the developer's startup files.\n"
            "export HISTFILE={histfile}\n")
# SIGTERM, then this long before SIGKILL: a Tauri app flushes its stores on TERM.
TERM_GRACE_S = 10.0
# The system tools the lanes tooling runs, by their own paths: a caller's PATH (a trimmed shell's,
# a hook's) may lack the system admin dirs, and lsof lives in one of them.
PS = "/bin/ps"
LSOF = "/usr/sbin/lsof" if sys.platform == "darwin" else "/usr/bin/lsof"
# The longest one `ps` of one process may take before it is an error.
PS_TIMEOUT_S = 10.0
# The bound on looking through a release's leftover candidates under the run queue's lock: past it
# the pass judges nothing more and signals nothing (`PassBound`, `lanes.end_dead_runs_leftovers`).
LEFTOVER_PASS_S = 30.0
# The file `focus.py open-binary` puts in every bundle it wraps: such a launch is recorded under
# the job that made it, wherever the bundle sits.
WRAPPER_MARK = ".focus-wrap"


class LaneTestError(RuntimeError):
    pass


# Where a real-desktop suite writes how each of its cases ended, when the gate asks: the gate's
# load-flake step (`xtask/src/tool_suites.rs`) re-runs a case alone only from this report.
SUITE_REPORT_VAR = "XTASK_TOOL_SUITE_REPORT"


class BoundExpired(AssertionError):
    """A wait on the machine being slow ran out (an app starting, a window or page appearing, a
    server answering): the one failure the gate may re-run alone (DL-600). Anything a case exists
    to prove is a plain failure, even when it is checked by polling."""


def run_cases(cases, failures, cases_var):
    """Runs `cases` (those `cases_var` names, comma-separated, or all), each failure the suite's
    `fail` adds while one runs counted as that case's. Returns how each ended, for
    `finish_cases`: `timeout` only when its one failure was a raised BoundExpired with no other
    error under it."""
    only = [n for n in os.environ.get(cases_var, "").split(",") if n]
    unknown = sorted(set(only) - {fn.__name__ for fn in cases})
    if unknown:
        failures.append(f"no case {unknown} in this suite ({cases_var})")
    ended = []
    for fn in cases:
        if unknown or (only and fn.__name__ not in only):
            continue
        start = len(failures)
        expired = False
        try:
            fn()
        except BoundExpired as e:
            # A deadline raised while another error was live (a teardown's wait over the case's
            # own failure, or one raised from it) hides that error: only a lone one is a timeout.
            under = e.__cause__ or (None if e.__suppress_context__ else e.__context__)
            expired = under is None
            failures.append(f"{fn.__name__} timed out: {e}" if expired else
                            f"{fn.__name__} failed: {type(under).__name__}: {under}; then: {e}")
        except Exception as e:  # noqa: BLE001 - a crashing case is a failure, never a skip
            failures.append(f"{fn.__name__} crashed: {type(e).__name__}: {e}")
        mine = failures[start:]
        outcome = "passed" if not mine else "timeout" if expired and len(mine) == 1 else "failed"
        ended.append({"case": fn.__name__, "outcome": outcome, "detail": mine,
                      "span": [start, len(failures)]})
    return ended


def finish_cases(suite, cases_var, ended, failures):
    """The suite's exit code once its setup and teardown are done too: every failure no case
    owns is `outside`. With SUITE_REPORT_VAR set, writes the report there, whole or not at all."""
    owned = {i for c in ended for i in range(*c["span"])}
    outside = [f for i, f in enumerate(failures) if i not in owned]
    out = os.environ.get(SUITE_REPORT_VAR)
    if out:
        cases = [{k: v for k, v in c.items() if k != "span"} for c in ended]
        with open(out + ".part", "w") as f:
            json.dump({"suite": suite, "cases_var": cases_var, "cases": cases,
                       "outside": outside, "complete": True}, f)
        os.replace(out + ".part", out)
    for index, failure in enumerate(failures):
        owner = next((case["case"] for case in ended
                      if case["span"][0] <= index < case["span"][1]), "outside")
        print(f"{owner}: {failure}")
    print(f"{suite}: {len(ended)} case(s), {len(failures)} failure(s)")
    return 1 if failures or not ended else 0


# The job names the lane's test dir and build dirs, and release deletes by that name, so the mapping
# must be ONE-TO-ONE: `a.b`, `a_b` and `A-B` would all slug to `a-b`, and one lane's release would
# delete another live lane's dir. Only names carried verbatim pass. `slot<k>` is a slot's identifier
# tail (`app_slot`), so it is never a job: a job of that name would read as the slot.
LANE_JOB = re.compile(r"[a-z0-9]+(?:-[a-z0-9]+)*")
LANE_JOB_MAX = 60
SLOT_TAIL = re.compile(r"slot([1-9][0-9]{0,3})")


# A job's build dirs are its name plus each of these; a job named with one would own another
# job's dir (`foo` + `-rel` is job `foo-rel`'s main one).
BUILD_SUFFIXES = tuple(s for s in reap.LANE_BUILD_SUFFIXES if s)


def valid_job(job):
    return (isinstance(job, str) and len(job) <= LANE_JOB_MAX and bool(LANE_JOB.fullmatch(job))
            and not job.endswith(BUILD_SUFFIXES) and not SLOT_TAIL.fullmatch(job))


def check_job(job):
    if not valid_job(job):
        raise LaneTestError(f"job {job!r} must be lowercase [a-z0-9] words joined by single dashes "
                            f"(at most {LANE_JOB_MAX} chars, not ending {', '.join(BUILD_SUFFIXES)}, "
                            "not slot<n>): its test and build dirs must carry it verbatim")
    reap._check_id("lane", job)
    return job


def check_stored_job(job):
    """`check_job` for a name already stored (a queue entry, a priority), under the rule it was
    stored by: one ending in a build-dir suffix other than -tauri was allowed then, and refusing
    it now would stop every queue read, not only that name."""
    if not (isinstance(job, str) and len(job) <= LANE_JOB_MAX and LANE_JOB.fullmatch(job)
            and not job.endswith(reap.TAURI) and not SLOT_TAIL.fullmatch(job)):
        raise LaneTestError(f"stored job {job!r} is not a job name")
    reap._check_id("lane", job)
    return job


# A lane app runs as its lane's SLOT, never its job: macOS keeps a Dock tile and LaunchServices
# record per bundle identifier, so an identifier per job left one dead tile for every job ever run.
# A slot is a small number held by one live lane's test dir (`SLOT` file) and reused once that dir
# is released, so live lanes never share one and the set stays as small as the most lanes ever live
# at once. Taken under `SLOTS_LOCK`, so lanes started together never take the same one.
SLOT = "slot"
SLOTS_LOCK = "hylla-lane-slots.lock"


def slot_identity(slot):
    """(bundle identifier, product name) of slot `slot`. The product keeps the `Hylla Test ` prefix
    the machine's window rules park by."""
    return f"app.hylla.test.slot{slot}", f"Hylla Test slot{slot}"


def _read_slot(path):
    """The slot recorded in test dir `path`, or None when it holds none."""
    try:
        with open(os.path.join(path, SLOT), encoding="utf-8") as fh:
            text = fh.read().strip()
    except FileNotFoundError:
        return None
    except OSError as e:
        raise LaneTestError(f"{path}/{SLOT} unreadable ({e})") from None
    m = SLOT_TAIL.fullmatch("slot" + text)
    if not m:
        raise LaneTestError(f"{path}/{SLOT} holds {text!r}, not a slot number")
    return int(m.group(1))


def held_slots(root):
    """{slot: job} for every test dir this module minted under `root`."""
    held = {}
    for name in sorted(os.listdir(root)):
        job = name[len(TESTDIR_PREFIX):]
        if not name.startswith(TESTDIR_PREFIX) or not valid_job(job):
            continue
        path = os.path.join(root, name)
        if refusal(path, job, root):
            continue
        slot = _read_slot(path)
        if slot is not None:
            held[slot] = job
    return held


def recorded_slot(job, root=None):
    """The slot `job`'s test dir holds, or None: it never takes one."""
    root = reap._root(root)
    path = testdir(job, root)
    if not os.path.lexists(path) or refusal(path, job, root):
        return None
    return _read_slot(path)


def _no_hook(stage):
    """What `app_slot` calls at each SLOT_HOOK stage when no test replaced it: nothing."""


# Called by `app_slot` with "locking" just before it takes SLOTS_LOCK, and "chosen" once it has read
# the held slots and picked one, before writing it. Only a test replaces it, to force the interleaving
# of lanes started together that the lock exists to serialize.
SLOT_HOOK = _no_hook


def app_slot(job, root=None):
    """`job`'s slot: the one its test dir holds, else the lowest no minted test dir holds."""
    import fcntl
    root = reap._root(root)
    path, _ = ensure(job, root)
    lock = os.path.join(root, SLOTS_LOCK)
    reap._confine(lock)
    with open(lock, "a", encoding="utf-8") as fh:
        SLOT_HOOK("locking")
        fcntl.flock(fh, fcntl.LOCK_EX)
        mine = _read_slot(path)
        if mine is not None:
            return mine
        held = held_slots(root)
        slot = 1
        while slot in held:
            slot += 1
        SLOT_HOOK("chosen")
        tmp = os.path.join(path, SLOT + ".tmp")
        with open(tmp, "w", encoding="utf-8") as out:
            out.write(f"{slot}\n")
        os.replace(tmp, os.path.join(path, SLOT))
        return slot


def testdir(job, root):
    check_job(job)
    return os.path.join(root, TESTDIR_PREFIX + job)


def ensure(job, root=None):
    """The job's test dir, minted with its marker when absent. Returns (dir, data dir)."""
    root = reap._root(root)
    path = testdir(job, root)
    if os.path.lexists(path):
        why = refusal(path, job, root)
        if why:
            raise LaneTestError(f"{path}: {why}; refusing")
    else:
        reap._confine(path)
        os.mkdir(path)
        # Minted only here, with the dir, so its absence marks a dir from before lane HOMEs.
        os.mkdir(os.path.join(path, HOME))
        with open(os.path.join(path, MARKER), "x", encoding="utf-8") as fh:
            fh.write(job + "\n")
    data = os.path.join(path, DATA)
    os.makedirs(data, exist_ok=True)
    return path, data


def home_env(job, root=None):
    """The job's lane HOME, made when absent. Returns (env, launch dir).

    `env` holds HOME, ZDOTDIR, HISTFILE and the XDG dirs, every one inside the job's test dir; the
    launch dir is the folder the app opens on. The shell startup files are written every time, so
    one a test or a shell edited never carries into the next launch.

    WHY A DIR WITHOUT ONE IS REFUSED: it was minted before lane apps had a HOME, when they ran
    under the developer's. Its data dir may hold spaces and tabs rooted at his home, which the app
    restores and authorizes on the next launch. Only `release` clears it.
    """
    root = reap._root(root)
    path, _ = ensure(job, root)
    home = os.path.join(path, HOME)
    if not os.path.lexists(home):
        raise LaneTestError(f"{path} was made before lane apps had a HOME of their own; its data "
                            "may reopen folders in the developer's home. Run `python3 -B "
                            f".claude/tools/lanes.py release {job}`, then launch again")
    for d in (home, os.path.join(home, WORKSPACE)):
        if os.path.islink(d):
            raise LaneTestError(f"{d} is a symlink; a lane HOME is never followed elsewhere")
        os.makedirs(d, exist_ok=True)
    env = {"HOME": home}
    for var, rel in HOME_DIRS.items():
        env[var] = os.path.join(home, rel) if rel else home
        if os.path.islink(env[var]):
            raise LaneTestError(f"{env[var]} is a symlink; a lane HOME is never followed elsewhere")
        os.makedirs(env[var], exist_ok=True)
    env["HISTFILE"] = os.path.join(home, HISTFILE)
    body = ZSH_BODY.format(histfile=shlex.quote(env["HISTFILE"]))
    # A symlink here would send the shell's writes wherever it points.
    for name in ZSH_FILES + (HISTFILE,):
        target = os.path.join(home, name)
        if os.path.islink(target):
            os.unlink(target)
        if name == HISTFILE:
            continue
        with open(target, "w", encoding="utf-8") as fh:
            fh.write(body)
    return env, os.path.join(home, WORKSPACE)


def refusal(path, job, root):
    """Why `path` is not `job`'s test dir this module minted, or None."""
    protected = reap.protected_refusal(path)
    if protected:
        return protected
    if os.path.islink(path):
        return "symlink: never followed"
    if os.path.realpath(os.path.dirname(path)) != os.path.realpath(root):
        return f"not a direct child of {root}"
    if os.path.basename(path) != TESTDIR_PREFIX + job:
        return f"name is not {TESTDIR_PREFIX}{job}"
    marker = os.path.join(path, MARKER)
    if not os.path.isdir(path) or os.path.islink(marker) or not os.path.isfile(marker):
        return f"no {MARKER} marker: not minted by lanetest"
    try:
        with open(marker, encoding="utf-8") as fh:
            named = fh.read().strip()
    except OSError as e:
        return f"{MARKER} unreadable ({e})"
    if named != job:
        return f"{MARKER} names {named!r}, not {job!r}"
    return None


class PsTimeout(LaneTestError):
    """`ps` outlasted PS_TIMEOUT_S. A release fails on it; a loop that polls (the owner watch, the
    run queue's wait) asks again at its next poll, since a slow `ps` says nothing of the process."""


def _ps(*args):
    """`ps` with `args`, bounded by PS_TIMEOUT_S: a release can call it under the run queue's lock."""
    try:
        return subprocess.run([PS, *args], capture_output=True, text=True, timeout=PS_TIMEOUT_S)
    except subprocess.TimeoutExpired as e:
        raise PsTimeout(f"cannot read process {args[-1]}: {PS}: {e}") from None
    except OSError as e:
        raise LaneTestError(f"cannot read process {args[-1]}: {PS}: {e}") from None


def identity(pid):
    """(start, executable) `ps` reports for `pid`, or None when no such process, a zombie, or one
    past exit and not yet a zombie (macOS: `<defunct>`, state E). A `ps` that cannot run, or
    outlasts PS_TIMEOUT_S, is a LaneTestError, never a guess."""
    start = _ps("-o", "lstart=", "-p", str(pid))
    comm = _ps("-o", "comm=", "-p", str(pid))
    stat = _ps("-o", "stat=", "-p", str(pid))
    if start.returncode or comm.returncode or not start.stdout.strip():
        return None
    if stat.stdout.strip().startswith(("Z", "E")) or comm.stdout.strip() == "<defunct>":
        return None
    return (start.stdout.strip(), comm.stdout.strip())


def executable(pid):
    """The file `pid` runs, resolved, as `lsof` lists its program text; None when it has none.

    WHY not `ps -o comm=`: that is the name the process gives itself (argv[0]), which any process
    can set to a path inside a build dir, or away from one, and a relative one would resolve
    against our own folder.
    WHY an answer that is not lsof's `-Ffn` record of `pid` (`fn_record_failure`) is a
    LaneTestError naming lsof: a path read out of another pid's record, or out of garbage, inside
    a build dir makes the process a TERM target; and a NUL in a path would raise a ValueError no
    caller keeps."""
    result, why = lsof_run([LSOF, "-a", "-p", str(pid), "-d", "txt", "-Ffn"])
    why = why or lsof_failure(result) or fn_record_failure(result.stdout, pid)
    if why:
        raise LaneTestError(f"cannot read what pid {pid} runs: {LSOF}: {why}")
    # The program comes first among the text rows, before the libraries it maps.
    for line in lsof_lines(result.stdout):
        if line.startswith("n/"):
            return os.path.realpath(line[1:])
    return None


def records(path):
    try:
        with open(os.path.join(path, PIDS), encoding="utf-8") as fh:
            data = json.load(fh)
    except FileNotFoundError:
        return []
    except (OSError, ValueError) as e:
        raise LaneTestError(f"{path}/{PIDS} unreadable ({e}): cannot say which processes are ours")
    if not isinstance(data, list):
        raise LaneTestError(f"{path}/{PIDS} is not a list")
    return data


def record(job, pid, role, root=None, port=None):
    """Record `pid` as launched for `job`. Its identity is read NOW, while it is certainly ours.
    `port` is the WebDriver port the launch gave it, so a verb that drives the app reaches it by
    the record alone, never by a port it is handed."""
    # 0 signals the caller's own process group, 1 is launchd, a negative pid a whole group.
    if isinstance(pid, bool) or not isinstance(pid, int) or pid <= 1:
        raise LaneTestError(f"pid {pid!r} ({role}) is not a single process; refusing to record it")
    if port is not None and (isinstance(port, bool) or not isinstance(port, int)
                             or not 0 < port < 65536):
        raise LaneTestError(f"port {port!r} ({role}) is not a TCP port; refusing to record it")
    root = reap._root(root)
    path, _ = ensure(job, root)
    ident = identity(pid)
    if ident is None:
        raise LaneTestError(f"pid {pid} ({role}) exited before it could be recorded")
    rec = {"pid": pid, "start": ident[0], "comm": ident[1], "role": role}
    if port is not None:
        rec["port"] = port
    recs = records(path) + [rec]
    tmp = os.path.join(path, PIDS + ".tmp")
    with open(tmp, "w", encoding="utf-8") as fh:
        json.dump(recs, fh, indent=1)
    os.replace(tmp, os.path.join(path, PIDS))


def record_identifier(job, ident, root=None):
    """Record a bundle identifier the lane's app runs as, so release can clear its OS state."""
    if not TEST_ID.fullmatch(ident):
        raise LaneTestError(f"{ident!r} is not a lane test identifier; refusing to record it")
    root = reap._root(root)
    path, _ = ensure(job, root)
    ids = sorted(set(identifiers(path)) | {ident})
    with open(os.path.join(path, IDENTIFIERS), "w", encoding="utf-8") as fh:
        json.dump(ids, fh)


def identifiers(path):
    try:
        with open(os.path.join(path, IDENTIFIERS), encoding="utf-8") as fh:
            ids = json.load(fh)
    except FileNotFoundError:
        return []
    except (OSError, ValueError) as e:
        raise LaneTestError(f"{path}/{IDENTIFIERS} unreadable ({e})") from None
    if not isinstance(ids, list):
        raise LaneTestError(f"{path}/{IDENTIFIERS} is not a list")
    return ids


def _library_targets(ident):
    """Every path macOS keeps `ident`'s own state at under LIBRARY."""
    return [os.path.join(LIBRARY, d, ident) for d in LIBRARY_DIRS] + [
        os.path.join(LIBRARY, "Preferences", ident + ".plist"),
        os.path.join(LIBRARY, "Saved Application State", ident + ".savedState")]


def user_dirs():
    """The per-user temp and cache dirs macOS keys app state by identifier in.

    WHY ONLY BESIDE THE REAL LIBRARY: a suite that points LIBRARY into its own box and forgets
    USER_DIRS must reach nothing of the developer's, so with LIBRARY redirected and USER_DIRS unset
    there are none. Off macOS there are none. A `getconf` that cannot answer on macOS raises: a
    release must not call state it could not find cleared."""
    if USER_DIRS is not None:
        return list(USER_DIRS)
    if LIBRARY != HOME_LIBRARY or sys.platform != "darwin":
        return []
    dirs = []
    for key in USER_DIR_KEYS:
        p = subprocess.run(["getconf", key], capture_output=True, text=True)
        path = p.stdout.strip()
        if p.returncode or not os.path.isabs(path):
            raise LaneTestError(f"`getconf {key}` gave no absolute dir (exit {p.returncode}): "
                                f"{(p.stderr or p.stdout).strip()!r}")
        dirs.append(path)
    return dirs


def _user_targets(ident):
    """Every path macOS keeps `ident`'s own state at outside LIBRARY."""
    return [os.path.join(d, ident) for d in user_dirs()]


def _remove_library(target, report, dry_run):
    if not os.path.lexists(target):
        return
    if os.path.islink(target):
        report["kept"].append((target, "symlink: never followed"))
        return
    if not dry_run:
        # Under a test confinement, a suite that forgot to point LIBRARY away fails loud here.
        reap._confine(target)
        if os.path.isdir(target):
            shutil.rmtree(target)
        else:
            os.unlink(target)
    report["deleted"].append(target)


def _release_library(path, report, dry_run):
    for ident in identifiers(path):
        if not isinstance(ident, str) or not TEST_ID.fullmatch(ident):
            report["kept"].append((f"identifier {ident!r}", "not a lane test identifier"))
            continue
        for target in _library_targets(ident) + _user_targets(ident):
            _remove_library(target, report, dry_run)


# Only the desktop test prefix: `io.hylla.*` names the developer's own apps, and the mobile test
# identifiers share that prefix, so this never reads it.
ORPHAN_ID = re.compile(r"^app\.hylla\.test\.([a-z0-9-]+)$")
# Leftovers MACHINE.md leaves to the developer's own decision: reported, never deleted.
REPORT_ONLY_JOBS = frozenset({"selfpair"})


def library_ident(path):
    """The bundle identifier a Library entry belongs to: its name less a .plist/.savedState."""
    name = os.path.basename(path)
    for suffix in (".plist", ".savedState"):
        if name.endswith(suffix):
            return name[:-len(suffix)]
    return name


def _library_entries():
    """{identifier: [paths]} for every existing `app.hylla.test.<job or slot>` entry under LIBRARY, at
    exactly the paths `_library_targets` names."""
    found = {}
    for d in LIBRARY_DIRS + ("Preferences", "Saved Application State"):
        base = os.path.join(LIBRARY, d)
        try:
            names = sorted(os.listdir(base))
        except FileNotFoundError:
            continue
        for name in names:
            path = os.path.join(base, name)
            ident = library_ident(name)
            m = ORPHAN_ID.fullmatch(ident)
            tail_ok = m and (valid_job(m.group(1)) or SLOT_TAIL.fullmatch(m.group(1)))
            if tail_ok and path in _library_targets(ident):
                found.setdefault(ident, []).append(path)
    return found


def orphans(root=None, repo=None, lsof=None, execute=False):
    """Test-app state under LIBRARY whose job has no registered lane worktree, no test dir, and no
    running process holding it. Deleted only with `execute`; returns {"deleted", "kept", "failed"}.

    WHY: `release` clears Library state only for a job whose test dir it minted, so state from a
    job whose dir is gone, or was never minted, can never be cleared there. Every undecidable case
    keeps: an unreadable lane listing raises; no lsof snapshot, or one that is not lsof's listing
    (`listing_text_failure`), keeps all. Ownership and the test dir
    are asked again at the delete.
    """
    root = reap._root(root)
    repo = repo or reap.REPO
    lanes = reap._live_lanes(reap._registered_worktrees(repo))
    report = {"deleted": [], "kept": [], "failed": []}
    entries = _library_entries()
    if not entries:
        return report
    text = (lsof or reap.lsof_snapshot)()
    listed = listing_text_failure(text, "n") is None
    for ident, paths in sorted(entries.items()):
        job = ORPHAN_ID.fullmatch(ident).group(1)
        slot = SLOT_TAIL.fullmatch(job)
        if slot:
            # A slot's state belongs to the lane whose test dir holds the slot, never to a job of
            # the tail's name; asked again at the delete, as a job's test dir is.
            holder = held_slots(root).get(int(slot.group(1)))
            if holder is not None:
                why = f"lane {holder}'s test dir holds the slot"
            elif not listed:
                why = "lsof unavailable or failed: in-use undecidable"
            elif any(_holders(text, p) for p in paths):
                why = "a running process holds it"
            elif execute and int(slot.group(1)) in held_slots(root):
                why = "a lane took the slot between the listing and the delete"
            else:
                why = None
        elif job in REPORT_ONLY_JOBS:
            why = "the developer's call (MACHINE.md): reported, never deleted"
        elif reap._owned_by(job, lanes):
            why = "a registered lane worktree owns the job"
        elif os.path.lexists(testdir(job, root)):
            why = "its lane test dir exists: `lanes.py release` clears it"
        elif not listed:
            why = "lsof unavailable or failed: in-use undecidable"
        elif any(_holders(text, p) for p in paths):
            why = "a running process holds it"
        elif execute and (not reap._still_unowned(repo, job) or os.path.lexists(testdir(job, root))):
            why = "a lane or test dir claimed the job between the listing and the delete"
        else:
            why = None
        if why:
            report["kept"].append((ident, why))
            continue
        for path in paths:
            try:
                _remove_library(path, report, dry_run=not execute)
            except OSError as e:
                report["failed"].append((path, str(e)))
    return report


def format_orphans(report, execute=False):
    verb = "deleted" if execute else "would delete"
    lines = [f"{verb} {p}" for p in report["deleted"]]
    lines += [f"kept {label}: {why}" for label, why in report["kept"]]
    lines += [f"FAILED {p}: {why}" for p, why in report["failed"]]
    if report["deleted"] and not execute:
        lines.append("dry run: nothing deleted; rerun with --execute to delete the paths above")
    return "\n".join(lines)


def start(job, argv, role, root=None, env=None, log=None, cwd=None):
    """Launch `argv` detached, in its own session, logging to the job's dir. Returns the Popen,
    not yet recorded."""
    root = reap._root(root)
    path, _ = ensure(job, root)
    out = open(log or os.path.join(path, f"{role}.log"), "ab")
    try:
        return subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=out,
                                stderr=subprocess.STDOUT, start_new_session=True, env=env, cwd=cwd)
    finally:
        out.close()


def spawn(job, argv, role, root=None, env=None, log=None, cwd=None):
    """Launch `argv` detached, in its own session, and record it. Returns the pid."""
    root = reap._root(root)
    proc = start(job, argv, role, root, env=env, log=log, cwd=cwd)
    record(job, proc.pid, role, root)
    return proc.pid


def spawn_keeper(job, ttl_s, root=None):
    """A detached `sleep` whose pid owns the job's simulators for at most `ttl_s` seconds."""
    if not ttl_s or ttl_s <= 0:
        raise LaneTestError("a keeper needs a positive TTL: an unbounded one is a simulator that "
                            "never becomes reapable")
    return spawn(job, ["/bin/sleep", str(int(ttl_s))], "keeper", root)


def _alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def _leaving(now, rec):
    """True when `ps` shows the recorded process on its way out: its arguments freed, so `ps`
    prints only its name in parentheses, with the recorded start time and the recorded executable's
    name. A pid reused since would carry another start time."""
    start, comm = now
    recorded = rec.get("comm")
    return (start == rec.get("start") and isinstance(recorded, str) and comm != recorded
            and comm == f"({os.path.basename(recorded)})")


def _stop(rec, report, dry_run):
    pid = rec.get("pid")
    label = f"pid {pid} ({rec.get('role', '?')})"
    if isinstance(pid, bool) or not isinstance(pid, int) or pid <= 1:
        report["kept"].append((label, "recorded pid is not a usable pid"))
        return
    now = identity(pid)
    if now is None:
        report["gone"].append(label)
        return
    if _leaving(now, rec):
        report["gone"].append(label)
        return
    if now != (rec.get("start"), rec.get("comm")):
        report["kept"].append((label, f"pid reused: now {now}, recorded "
                                      f"{(rec.get('start'), rec.get('comm'))}"))
        return
    if dry_run:
        report["killed"].append(label)
        return
    try:
        os.kill(pid, signal.SIGTERM)
        deadline = time.monotonic() + TERM_GRACE_S
        while _alive(pid) and identity(pid) == now and time.monotonic() < deadline:
            time.sleep(0.1)
        if identity(pid) == now:
            os.kill(pid, signal.SIGKILL)
            deadline = time.monotonic() + TERM_GRACE_S
            while identity(pid) == now and time.monotonic() < deadline:
                time.sleep(0.1)
    except ProcessLookupError:
        pass
    except PermissionError as e:
        report["failed"].append((label, str(e)))
        return
    if identity(pid) == now:
        report["failed"].append((label, "still running after SIGKILL"))
    else:
        report["killed"].append(label)


def stop_role(job, role, root=None):
    """Stop every process recorded for `job` under `role`, each only while it is still the process
    recorded (`_stop`). Returns the release-shaped report; nothing recorded is an empty one."""
    report = {"killed": [], "gone": [], "kept": [], "failed": []}
    root = reap._root(root)
    path = testdir(job, root)
    if not os.path.lexists(path):
        return report
    why = refusal(path, job, root)
    if why:
        report["failed"].append((path, why))
        return report
    for rec in records(path):
        if rec.get("role") == role:
            _stop(rec, report, False)
    return report


def _holders(text, path):
    """The pids an `lsof -Ffn` listing shows holding an open file or cwd at or inside `path`.

    WHY text that is not lsof's listing (`listing_text_failure`) is a LaneTestError, never an
    empty set: read as one, garbage hides a holder, and "no holder" lets a caller delete what is
    in use."""
    why = listing_text_failure(text, "n")
    if why:
        raise LaneTestError(f"not an lsof -Ffn listing of every open file: {why}")
    real = os.path.realpath(path)
    roots = [real] + ([real[len("/private"):]] if real.startswith("/private/") else [])
    pids, pid = set(), None
    for line in lsof_lines(text):
        if line.startswith("p"):
            pid = int(line[1:])
        elif line.startswith("n") and any(line[1:] == r or line[1:].startswith(r + os.sep)
                                          for r in roots):
            pids.add(pid)
    return pids


def _lane_build_dirs(job, root):
    """The job's own cargo target dirs, resolved; never one `reap.protected_refusal` names."""
    dirs = [os.path.join(root, reap.LANE_PREFIX + job + s) for s in reap.LANE_BUILD_SUFFIXES]
    return [os.path.realpath(d) for d in dirs if not reap.protected_refusal(d)]


def stop_strays(job, root=None, lsof=None, spare=None):
    """Ends what the job's own binaries left holding its test dir, and nothing else of the job.

    WHY: the owner watch calls it when the lane app ends while its owner lives. The app's
    sessions daemon serves only that app, and it would otherwise run until the owner ended or
    someone released the job. The job's recorded processes, its slot and its test dir stay for
    the release. Returns a release-shaped report."""
    root = reap._root(root)
    path = testdir(job, root)
    report = {"killed": [], "gone": [], "sims": [], "deleted": [], "kept": [], "failed": [],
              "notes": []}
    if not os.path.lexists(path):
        report["notes"].append(f"no test dir for {job}; nothing of it can hold one")
        return report
    why = refusal(path, job, root)
    if why:
        report["kept"].append((path, why))
        return report
    try:
        recorded = {r.get("pid") for r in records(path)}
    except LaneTestError as e:
        report["kept"].append((path, str(e)))
        return report
    taken = lsof or reap.lsof_snapshot
    text = taken() if spare is None else _without_pid(taken(), spare)
    _stop_strays(job, path, root, text, report, False, skip=recorded)
    return report


def _stop_strays(job, path, root, text, report, dry_run, skip=()):
    """TERM what the lane's own binaries left holding its test dir. Returns how many it signalled.

    WHY: a lane app starts its terminal-sessions daemon (`hylla-sessions`, beside the app's own
    executable in its bundle or build dir), which detaches and outlives
    the app, so no launcher ever saw its pid to record it. It kept the data dir open and release
    kept the dir for it, forever. Ours only when BOTH hold: its executable is inside one of this
    job's build dirs or this job's own test dir, and it holds a file in this job's test dir. The
    test dir counts because an app on the shared backend (`lanes.py app --backend main`) is bundled
    into it and runs from there. An installed or Dev app runs from none of them, and the protected
    build dir is never in the list.
    WHY TERM ONLY: a pid nobody recorded is proven ours by what `ps` and `lsof` say now, a weaker
    proof than a recorded identity; one that ignores TERM is reported, never forced.
    """
    builds = _lane_build_dirs(job, root) + [os.path.realpath(path)]
    signalled = 0
    if text is None:
        # No snapshot was taken (`reap.lsof_snapshot`): nothing is judged, and the held check
        # that follows keeps the dir.
        return signalled
    try:
        holders = _holders(text, path)
    except LaneTestError as e:
        # A snapshot that is not lsof's proves no holder ours, and fails the pass that read it.
        report["failed"].append((path, f"strays not judged: {e}"))
        return signalled
    for pid in sorted(holders - set(skip)):
        now = identity(pid) if pid > 1 and pid != os.getpid() else None
        if now is None:
            continue
        try:
            exe = executable(pid)
        except LaneTestError as e:
            # Not proven ours; it still holds the dir, which the held check then keeps.
            report["notes"].append(f"pid {pid} holds {path}, its file unreadable: {e}")
            continue
        if exe is None or not any(exe.startswith(d + os.sep) for d in builds):
            continue
        label = f"pid {pid} (unrecorded, {os.path.basename(exe)})"
        if dry_run:
            report["killed"].append(label)
            continue
        signalled += _term(pid, now, label, report)
    return signalled


def _term(pid, now, label, report):
    """`_term_all` for one process; 1 when it was signalled."""
    return _term_all([(pid, now, label)], report)


def _ended_unsignalled(report, label, why):
    """Say a target that ended before its signal: `gone` where the report has it (a release's,
    where `failed` would keep the test dir for a process that is no more), else `failed`, why
    named."""
    if "gone" in report:
        report["gone"].append(label)
    else:
        report["failed"].append((label, f"not signalled: {why}"))


def _term_all(targets, report, bound=None):
    """TERM every `(pid, now, label)` still `now` by identity, then wait ONE grace for them all;
    how many were signalled. Each target is in the report: killed; gone, or failed with why,
    when it ended before its signal (`_ended_unsignalled`); or failed with why. Nothing is raised
    once a signal has gone out.

    WHY one grace: a caller may hold the run queue's lock meanwhile, and a grace per process
    would stall every waiting run. WHY the identity again right before the signal: the pid was
    read a moment ago, and in between it may have ended and been given to another process.
    WHY never forced: the pid is proven ours by what `ps` and `lsof` say now, not by a record.
    WHY a failed read stops the signals: no signal follows a read that failed, and what was
    signalled before it is still waited for and said.
    WHY `bound` (`PassBound`): no signal goes out past it, and every read after the signals
    stops at the grace's end, so the time this takes is the grace plus one read in flight, never
    a read per target."""
    guards = {target[0]: target[3] for target in targets if len(target) == 4}
    targets = [target[:3] for target in targets]
    sent = []
    for i, (pid, now, label) in enumerate(targets):
        if bound is not None and bound.past(f"{len(targets) - i} leftover(s) found but not "
                                            "signalled"):
            report["failed"] += [(rest, "not signalled: past the pass's bound")
                                 for _, _, rest in targets[i:]]
            break
        try:
            current = identity(pid)
        except LaneTestError as e:
            report["failed"] += [(rest, f"not signalled: {e}") for _, _, rest in targets[i:]]
            break
        if current != now:
            _ended_unsignalled(report, label, "it is no longer the process judged (it ended, or "
                                              "its pid now names another process)")
            continue
        if pid in guards:
            try:
                guards[pid]()
                if identity(pid) != now:
                    raise LaneTestError("external child identity changed at signal boundary")
                if bound is not None and bound.past("external child not signalled"):
                    raise LaneTestError("external child not signalled: past the pass's bound")
            except LaneTestError as error:
                report["failed"].append((label, f"not signalled: {error}"))
                continue
        try:
            os.kill(pid, signal.SIGTERM)
        except ProcessLookupError:
            _ended_unsignalled(report, label, "it ended before the signal")
            continue
        except PermissionError as e:
            report["failed"].append((label, str(e)))
            continue
        sent.append((pid, now, label))
    running = {pid: (now, label) for pid, now, label in sent}
    grace = time.monotonic() + TERM_GRACE_S
    while running:
        for pid, (now, label) in list(running.items()):
            if time.monotonic() >= grace:
                break
            try:
                ended = identity(pid) != now
            except LaneTestError as e:
                report["failed"].append((label, f"signalled; its end not read: {e}"))
                del running[pid]
                continue
            if ended:
                report["killed"].append(label)
                del running[pid]
        if not running or time.monotonic() >= grace:
            break
        time.sleep(0.1)
    report["failed"] += [(label, "still running after SIGTERM; not forced")
                         for _, label in running.values()]
    return len(sent)


def lease_holders(lock):
    """The pids holding the run-slot lock file `lock` open, by `lsof -t` (`lsof_pids`).

    WHY a read that cannot say raises LaneTestError, never returns []: [] is "no holder", and a
    live holder read as none is the lease said ended. The orphan pass then judges nothing of
    that slot and names the failure, as it does for a refused claim."""
    result, why = lsof_run([LSOF, "-t", lock])
    if why:
        raise LaneTestError(f"cannot list the holders of {lock}: {LSOF}: {why}")
    pids, why = lsof_pids(result)
    if why:
        raise LaneTestError(f"cannot list the holders of {lock}: {LSOF}: {why}")
    return pids


def stop_lease_leftovers(job, lock, root, report):
    """TERM what still holds the job's run-slot lock `lock` once its run is over, when it runs
    from the job's own build dirs (`lease_leftovers`), waiting one grace; how many it signalled."""
    import lanes
    with lanes._queue_held(root):
        bound = PassBound(job, report)
        targets = lease_leftovers(job, lock, root, report, bound)
        try:
            targets += witnessed_leftovers(job, lock, root, report, bound,
                                           skip={target[0] for target in targets})
        except (LaneTestError, OSError, ValueError, KeyError, TypeError) as error:
            report['kept'].append((lock, f'session scan refused: {error}'))
        return _term_all(targets, report, bound)


def _readable_exe(pid, label, report):
    """`executable(pid)`, or None with why in `report["kept"]` when it cannot be read."""
    try:
        return executable(pid)
    except LaneTestError as e:
        report["kept"].append((label, str(e)))
        return None


class PassBound:
    """The one bound of a leftover pass, LEFTOVER_PASS_S from when it is made: the pass holds the
    run queue's lock, which every admission waits on. Checked before each step that reads a
    process; once passed, every check says so, and only the first puts in `report["failed"]`
    what the pass left, so a bound is said once."""

    def __init__(self, job, report):
        self.job, self.report, self.seconds = job, report, LEFTOVER_PASS_S
        self.deadline = time.monotonic() + self.seconds
        self.passed = False

    def past(self, left):
        """Whether the bound has passed; the first time, says that `left` was not done."""
        if self.passed:
            return True
        if time.monotonic() < self.deadline:
            return False
        self.passed = True
        self.report["failed"].append((f"leftovers of {self.job}",
                                      f"stopped at the {self.seconds:g}s bound: {left}, and the "
                                      "rest of the pass, not done"))
        return True


def bound_run(state, job, slot, token):
    matches = [h for h in (state or {}).get("holders", [])
               if h["job"] == job and h["slot"] == slot and h["token"] == token]
    if len(matches) != 1:
        raise LaneTestError("external child: missing or stale job/token/slot holder")
    return matches[0]


def read_bound_command(root, holder):
    import lanes
    try:
        with open(lanes.slot_command_path(root, holder["slot"])) as fh:
            command = json.load(fh)
    except (OSError, ValueError) as error:
        raise LaneTestError(f"external child: unreadable command sidecar: {error}") from None
    if not isinstance(command, dict) or any(command.get(k) != holder[k]
                                          for k in ("job", "slot", "token")) \
            or type(command.get("pid")) is not int or command["pid"] <= 1 \
            or not isinstance(command.get("identity"), list) \
            or len(command["identity"]) != 2 \
            or not all(isinstance(v, str) and v for v in command["identity"]) \
            or not isinstance(command.get("children"), list):
        raise LaneTestError("external child: malformed or stale command sidecar")
    return command


def _external_guard(job, lock, root, pid, now, exe, binding=None):
    """Re-read the run and its exact launch evidence before an individual TERM."""
    import lanes
    try:
        with open(os.path.join(root, lanes.QUEUE_STATE)) as fh:
            state = json.load(fh)
        slot_text = os.path.basename(lock).removeprefix(".hylla-run-slot-").removesuffix(".lock")
        slot = int(slot_text)
        if os.path.abspath(lock) != os.path.join(root, f".hylla-run-slot-{slot}.lock"):
            raise ValueError("not a run slot lock")
        holders = [h for h in state["holders"] if h["job"] == job and h["slot"] == slot]
        if len(holders) != 1:
            raise ValueError("missing or ambiguous slot holder")
        holder = bound_run(state, job, slot, holders[0]["token"])
        command = read_bound_command(root, holder)
        expected = {"job": job, "slot": slot, "token": holder["token"],
                    "pid": pid, "identity": list(now), "exe": exe}
        records = [r for r in command["children"] if isinstance(r, dict) and r.get("pid") == pid]
        if records != [expected] or any(type(records[0].get(k)) is not int for k in ("pid", "slot")) \
                or (binding is not None and expected != binding):
            raise ValueError("missing, malformed or stale child binding")
        own_exit = (holder["pid"] == os.getpid()
                    and identity(os.getpid()) == tuple(holder["identity"])
                    and lanes._gone(command["pid"], command["identity"]))
        if not own_exit and not lanes._run_gone(root, holder):
            raise ValueError("wrapper or command is live, or its end is not proven")
        if pid not in lease_holders(lock):
            raise ValueError("child no longer holds its run lease")
        if executable(pid) != exe or identity(pid) != now:
            raise ValueError("child start or verified executable changed")
        return expected
    except (OSError, ValueError, KeyError, TypeError) as error:
        raise LaneTestError(f"external child binding refused: {error}") from None


def _own_witness(job, lock, root):
    """(pid, identity) of the session witness of the run this process holds the slot for, or None
    when this process holds no such slot or no record names one. Only the run's own wrapper can
    vouch for it: it started that witness, which holds the lease until the run is over. A slow `ps`
    raises, since it says nothing either way."""
    import lanes
    match = re.fullmatch(r'\.hylla-run-slot-([0-9]+)\.lock', os.path.basename(lock))
    if match is None:
        return None
    try:
        with open(os.path.join(root, lanes.QUEUE_STATE)) as fh:
            state = json.load(fh)
        holders = [h for h in state['holders'] if h['job'] == job and h['slot'] == int(match[1])]
        if len(holders) != 1 or holders[0]['pid'] != os.getpid():
            return None
        command = read_bound_command(root, holders[0])
        witness = command['witness']
        ours = identity(os.getpid()) == tuple(holders[0]['identity'])
        return (witness['pid'], tuple(witness['identity'])) if ours else None
    except PsTimeout:
        raise
    except (LaneTestError, OSError, ValueError, KeyError, TypeError):
        return None


def lease_leftovers(job, lock, root, report, bound=None):
    """Targets holding the job's lease: its build binaries, or explicitly bound external children.

    External holders need launch evidence from the recorded queued command. A lease
    alone never adopts an external executable. Their fourth target field rechecks that
    evidence before TERM; a closed descriptor excludes even a recorded child.
    """
    builds = _lane_build_dirs(job, root)
    targets = []
    holders = lease_holders(lock)
    own_witness = _own_witness(job, lock, root) if holders else None
    for i, pid in enumerate(holders):
        if bound is not None and bound.past(f"{len(holders) - i} holder(s) of "
                                            f"{os.path.basename(lock)} not judged"):
            break
        if pid <= 1 or pid == os.getpid():
            continue
        now = identity(pid)
        if now is None:
            continue
        if own_witness == (pid, now):
            continue
        label = f"pid {pid} (left holding {os.path.basename(lock)}, {os.path.basename(now[1])})"
        exe = _readable_exe(pid, label, report)
        if exe is None:
            continue
        if not any(exe.startswith(d + os.sep) for d in builds):
            try:
                binding = _external_guard(job, lock, root, pid, now, exe)
            except LaneTestError as error:
                report["kept"].append((label, f"runs from {exe}, outside {job}'s build dirs; {error}"))
                continue
            def guard(pid=pid, now=now, exe=exe, binding=binding):
                return _external_guard(job, lock, root, pid, now, exe, binding)
            targets.append((pid, now, label, guard))
            continue
        targets.append((pid, now, label))
    return targets


def _witness_valid(command):
    witness = command.get('witness')
    if not isinstance(witness, dict) or type(witness.get('pid')) is not int \
            or witness['pid'] <= 1 or witness.get('session') != witness['pid'] \
            or not isinstance(witness.get('identity'), list) or len(witness['identity']) != 2 \
            or not all(isinstance(value, str) and value for value in witness['identity']) \
            or not isinstance(witness.get('exe'), str) or not os.path.isabs(witness['exe']) \
            or command.get('session') != witness['session']:
        raise LaneTestError('missing or malformed live session witness; no signals permitted')
    try:
        if identity(witness['pid']) != tuple(witness['identity']) \
                or executable(witness['pid']) != witness['exe'] \
                or os.getsid(witness['pid']) != witness['session']:
            raise LaneTestError('session witness start/program/session mismatch; no signals permitted')
    except OSError as error:
        raise LaneTestError(f'session witness unavailable; no signals permitted: {error}') from None
    return witness


def _run_stop_protected(exe):
    # Desktop apps and their helpers have a separate release lifecycle, never this stop path.
    parts = exe.split(os.sep)
    return (any(part.endswith('.app') for part in parts)
            or os.path.basename(exe).lower().startswith(('hylla', 'app.hylla', 'io.hylla')))


def witnessed_leftovers(job, lock, root, report, bound, skip=()):
    """Same-session candidates require a continuously live, exact session-leader witness."""
    import lanes
    match = re.fullmatch(r'\.hylla-run-slot-([0-9]+)\.lock', os.path.basename(lock))
    if match is None:
        return []
    slot = int(match[1])
    with open(os.path.join(root, lanes.QUEUE_STATE)) as fh:
        state = json.load(fh)
    holders = [h for h in state['holders'] if h['job'] == job and h['slot'] == slot]
    if len(holders) != 1:
        raise LaneTestError('session scan: missing or ambiguous run holder')
    holder = holders[0]
    command = read_bound_command(root, holder)
    own = holder['pid'] == os.getpid() and identity(os.getpid()) == tuple(holder['identity'])
    if not own:
        report['kept'].append((lock, 'session adoption is own-session only; no historical signals'))
        return []
    witness = command.get('witness', {})
    if not lanes._gone(command['pid'], command['identity']):
        # The sidecar still names the witness, which outlives its command, so the command's end can
        # never be read here, and a quick command reaches this as well as a failed write. Without
        # this line, a leftover in that session would pass with no scan and no word.
        if command['pid'] == witness.get('pid'):
            report['kept'].append((lock, 'session scan not done: the command pid was never '
                                         'recorded, so its end cannot be proven'))
        return []
    session = command.get('session')
    failure = None
    try:
        _witness_valid(command)
    except LaneTestError as error:
        failure = str(error)
        report['failed'].append((f'run slot {slot}', failure))
    if type(session) is not int or session <= 1:
        return []
    if bound.past('session process listing not done'):
        return []
    listed = _ps('-axo', 'pid=')
    if listed.returncode or any(not line.strip().isdecimal() for line in listed.stdout.splitlines()):
        raise LaneTestError('session scan: process listing failed or malformed')
    targets = []
    for line in listed.stdout.splitlines():
        if bound.past('same-session candidates not fully judged'):
            break
        pid = int(line.strip())
        if pid <= 1 or pid in (os.getpid(), witness.get('pid'), command['pid']) or pid in skip:
            continue
        try:
            if os.getsid(pid) != session:
                continue
        except ProcessLookupError:
            continue
        except OSError as error:
            raise LaneTestError(f'session scan pid {pid}: {error}') from None
        now = identity(pid)
        if now is None:
            continue
        label = f'pid {pid} (sameSID {session}, start {now[0]}, program {now[1]})'
        if failure:
            report['kept'].append((label, failure))
            continue
        exe = _readable_exe(pid, label, report)
        if exe is None:
            continue
        if _run_stop_protected(exe):
            report['kept'].append((label, 'protected app/helper: release only'))
            continue
        bindings = [child for child in command['children'] if isinstance(child, dict)
                    and all(child.get(k) == holder[k] for k in ('job', 'slot', 'token'))
                    and child.get('exe') == exe]
        if not bindings:
            report['kept'].append((label, 'no explicit launch binding for this program'))
            continue

        def guard(pid=pid, now=now, exe=exe):
            try:
                with open(os.path.join(root, lanes.QUEUE_STATE)) as fh:
                    current = json.load(fh)
                fresh_holder = bound_run(current, job, slot, holder['token'])
                fresh = read_bound_command(root, fresh_holder)
                if fresh_holder != holder or fresh != command:
                    raise LaneTestError('session command binding changed')
                if identity(os.getpid()) != tuple(fresh_holder['identity']) \
                        or fresh_holder['pid'] != os.getpid() \
                        or not lanes._gone(fresh['pid'], fresh['identity']):
                    raise LaneTestError('wrapper ownership or command end not proven')
                if executable(pid) != exe or identity(pid) != now or os.getsid(pid) != session:
                    raise LaneTestError('session candidate identity/program/session changed')
                _witness_valid(fresh)
            except (OSError, ValueError, KeyError, TypeError) as error:
                raise LaneTestError(f'session signal binding refused: {error}') from None

        targets.append((pid, now, label, guard))
    return targets


TEST_BUNDLE_ID_PREFIX = "app.hylla.test."


def _test_bundle(exe, builds):
    """(bundle, identifier) of the `.app` bundle in one of `builds` whose own program dir holds
    `exe`, when that bundle's Info.plist names a lane test app's identifier; else None. Reads only
    inside `builds`."""
    for d in builds:
        if not exe.startswith(d + os.sep):
            continue
        parts = exe[len(d) + 1:].split(os.sep)
        if len(parts) < 4 or parts[-3:-1] != ["Contents", "MacOS"] or not parts[-4].endswith(".app"):
            return None
        bundle = os.path.join(d, *parts[:-3])
        plist = os.path.join(bundle, "Contents", "Info.plist")
        # A link could point anywhere, a privacy-protected folder included: never followed.
        if os.path.islink(plist):
            return None
        try:
            with open(plist, "rb") as fh:
                ident = plistlib.load(fh).get("CFBundleIdentifier")
        except (OSError, plistlib.InvalidFileException, AttributeError):
            return None
        if isinstance(ident, str) and ident.startswith(TEST_BUNDLE_ID_PREFIX):
            return bundle, ident
        return None
    return None


def _claims_of_other_jobs(job, root):
    """(pids, slots, jobs): every pid another job's test dir records, every slot one holds, and
    every other job that has one. One that cannot be read, that `refusal` refuses, or whose name
    is no job name, raises: what it would name is unknown, and ending a process another job may
    own is the risk.

    WHY a plain file with no job name is passed over: records live in a dir's `pids.json`, so a
    loose `<prefix><name>.log` can name no process."""
    pids, slots, jobs = set(), set(), set()
    for name in sorted(os.listdir(root)):
        other = name[len(TESTDIR_PREFIX):]
        if not name.startswith(TESTDIR_PREFIX) or other == job:
            continue
        path = os.path.join(root, name)
        if not valid_job(other):
            if os.path.isfile(path) and not os.path.islink(path):
                continue
            raise LaneTestError(f"test dir {path} has no valid job name, so the processes it may "
                                "record are unknown; no orphan is judged")
        why = refusal(path, other, root)
        if why:
            raise LaneTestError(f"test dir {path} is refused ({why}), so the processes it may "
                                "record are unknown; no orphan is judged")
        pids |= {r.get("pid") for r in records(path) if isinstance(r, dict)}
        slot = _read_slot(path)
        if slot is not None:
            slots.add(slot)
        jobs.add(other)
    return pids, slots, jobs


def _claimed_elsewhere(pid, bundle, ident, claims):
    """Why the launch `pid` of `bundle` (identifier `ident`) is left running, or None: it may be
    another job's.

    WHY: a job's build dirs can hold another job's launch. self-pair.sh builds into any cargo
    target dir it is given, and `focus.py open-binary` wraps that build (`<name>.bg.app`), names
    it the slot of the job it launches for, and records it under that job; `open` parents it to
    launchd with no lease. So a slot another job holds, or a pid another job records, marks a
    launch whose own job's release ends it.
    WHY EVERY wrapper is left, this job's own included: a wrapper's owner cannot be proven from
    the job alone, since its records may be gone, and a wrong TERM costs more than a leftover.
    The release names each one it leaves on its own line, so it is seen, not ended.
    WHY a per-job identifier (`app.hylla.test.<job>`) counts: it names the job it was built for,
    and while that job's test dir lives, the launch may be that job's."""
    pids, slots, jobs = claims
    if pid in pids:
        return "another job's test dir records this pid"
    named = ident[len(TEST_BUNDLE_ID_PREFIX):]
    tail = SLOT_TAIL.fullmatch(named)
    if tail and int(tail.group(1)) in slots:
        return f"its identifier {ident} is a slot another job's test dir holds"
    if named in jobs:
        return f"its identifier {ident} names job {named}, whose test dir lives"
    if os.path.lexists(os.path.join(bundle, "Contents", WRAPPER_MARK)):
        return ("a `focus.py open-binary` wrapper, left running, not ended: its owner cannot be "
                "proven from this job alone, and a wrong TERM costs more than a leftover")
    return None


def build_dir_orphans(job, root, report, bound=None):
    """The `(pid, identity, label)` of every process parented to launchd that runs from a lane
    test app's bundle in the job's own build dirs (`_test_bundle`) and holds no run slot's lease:
    the app, and the sessions daemon it starts beside its own program. A launch that may be
    another job's, and every `focus.py open-binary` wrapper, is left running and named in
    `report["kept"]` (`_claimed_elsewhere`). One whose lease check fails is left running and
    named in `report["failed"]`.

    WHY: a lane app `open` launched from a lane's build dirs is parented to launchd and inherits
    no lease, so an app whose job's records are gone, or a run stopped under it, leaves it, and
    its daemon, running with nothing that names them. Holding a lease means a run still owns it, or the dead-run pass
    does. WHY a test bundle only: anything else run from the build dirs (a builder's backgrounded
    `hylla serve`, a test's daemon) may be in use, and only a bundle `open` launched is known to
    be a launch that outlived its run. The Tauri suites' apps run from the shared
    `hylla-test-apps` dir, never a lane's build dirs, so this pass never covers them.
    WHY the raw name is matched first: resolving every process's name would touch paths in
    privacy-protected folders, and a stale mount can hang; only a name already inside the
    scratch root is read further."""
    builds = _lane_build_dirs(job, root)
    raw = [os.path.join(root, reap.LANE_PREFIX + job + s) for s in reap.LANE_BUILD_SUFFIXES]
    named = tuple(d + os.sep for d in builds + raw)
    try:
        listed = subprocess.run([PS, "-axo", "pid=,ppid=,comm="], capture_output=True, text=True,
                                timeout=PS_TIMEOUT_S)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise LaneTestError(f"cannot list processes: {PS}: {e}") from None
    if listed.returncode:
        raise LaneTestError(f"cannot list processes: {listed.stderr.strip()}")
    targets, candidates = [], []
    for line in listed.stdout.splitlines():
        parts = line.split(None, 2)
        if len(parts) != 3 or not parts[0].isdecimal() or parts[1] != "1":
            continue
        # The name narrows the list cheaply; the file it runs is what decides.
        if int(parts[0]) != os.getpid() and parts[2].startswith(named):
            candidates.append(int(parts[0]))
    if not candidates:
        return targets
    claims = _claims_of_other_jobs(job, root)
    for i, pid in enumerate(candidates):
        if bound is not None and bound.past(f"{len(candidates) - i} build-dir orphan(s) not "
                                            "judged"):
            break
        now = identity(pid)
        if now is None:
            continue
        label = f"pid {pid} (orphan of {job}'s build dirs, {os.path.basename(now[1])})"
        exe = _readable_exe(pid, label, report)
        if exe is None or not any(exe.startswith(d + os.sep) for d in builds):
            continue
        found = _test_bundle(exe, builds)
        if found is None:
            report["kept"].append((label, "not ended: lane test-app ownership cannot be proven; "
                                   f"runs from {exe}, not a lane test app's bundle"))
            continue
        why = _claimed_elsewhere(pid, *found, claims)
        if why:
            report["kept"].append((label, why))
            continue
        try:
            if _holds_a_lease(pid):
                continue
        except LaneTestError as e:
            # A failed read, not a judgement: kept, and it fails the pass, so no caller reads
            # the pass as clean.
            report["failed"].append((label, str(e)))
            continue
        targets.append((pid, now, label))
    return targets


def _holds_a_lease(pid):
    """Whether `pid` holds any run slot's lock file open. An `lsof` that cannot say, or whose
    answer is not one `-Ffn` record of `pid` (`fn_record_failure`), is a LaneTestError naming
    lsof, never a guess either way."""
    result, why = lsof_run([LSOF, "-a", "-p", str(pid), "-Ffn"])
    if why:
        raise LaneTestError(f"cannot list the files of pid {pid}: {LSOF}: {why}")
    why = lsof_failure(result)
    if why:
        raise LaneTestError(f"cannot list the files of pid {pid}: {LSOF}: {why}")
    why = fn_record_failure(result.stdout, pid)
    if why:
        raise LaneTestError(f"cannot list the files of pid {pid}: {LSOF}: {why}")
    return any(line.startswith("n") and "/.hylla-run-slot-" in line
               for line in lsof_lines(result.stdout))


def fn_record_failure(text, pid):
    """Why `text` is not the `lsof -a -p <pid> -Ffn` answer for `pid`, or None. Empty is lsof's
    "nothing listed" (exit 1, no stderr; `lsof_failure` refuses it under exit 0).

    WHY the whole record is checked: a reader that only looks for a lease line reads garbage, a
    `-t` pid list or another process's record as "holds no lease", and that makes the process a
    TERM target; and a lease line after garbage is not lsof's word either."""
    lines = lsof_lines(text)
    if not lines:
        return None
    if lines[0] != f"p{pid}":
        return f"output is not an -Ffn record of pid {pid}: {text.strip()[:120]!r}"
    second = next((ln for ln in lines[1:] if ln[:1] == "p"), None)
    if second is not None:
        return f"output is not an -Ffn record of pid {pid}: a second process {second[:60]!r}"
    why = records_failure(text, "n")
    if why:
        return f"output is not an -Ffn record of pid {pid}: {why}"
    return None


def lsof_run(argv, timeout=10):
    """(result, None) from a finished `lsof` run, or (None, why) when it could not start, did not
    end within `timeout`, or wrote bytes that are not UTF-8. Every lsof reader runs through it,
    so each one turns all three into its own fail-loud error.

    WHY bytes that do not decode are a failed read: lsof prints a byte it cannot show as an
    escape, so they are not its answer; and a UnicodeDecodeError is no LaneTestError, so a
    reader's caller would lose its whole pass to it, not one read. WHY UTF-8 named, not the
    locale's: the same answer must read the same in every shell.
    WHY bytes decoded here, never text mode: text mode turns every "\\r" and "\\r\\n" into
    "\\n", so a raw CR, which lsof never writes (it escapes one in a name), would end a line
    before any reader's rule could see it, and a name ending in "<CR>p<pid>" would forge a
    process line."""
    try:
        done = subprocess.run(argv, capture_output=True, timeout=timeout)
    except (OSError, subprocess.TimeoutExpired) as e:
        return None, str(e)
    try:
        stdout, stderr = done.stdout.decode("utf-8"), done.stderr.decode("utf-8")
    except UnicodeDecodeError as e:
        return None, f"output is not UTF-8: {e}"
    return subprocess.CompletedProcess(done.args, done.returncode, stdout, stderr), None


def lsof_failure(result):
    """Why a finished `lsof` run failed, or None. Every lsof reader uses it, then refuses an
    answer not of the form it asked for: `_holds_a_lease` and `lanes.held_settings` through
    `fn_record_failure`; `lease_holders`, `lanes.queue_holder` and `lanes.port_listener` through
    `lsof_pids`; `land.lane_processes` through its whole-listing check. So no two of them
    disagree on whether a holder is known, and none takes a garbled answer for one.

    WHY exit 1 with stderr fails: exit 1 with nothing on stderr is lsof's "nothing listed";
    with a message, lsof could not look, and "nothing listed" would be a guess.
    WHY exit 0 with nothing listed fails: lsof exits 0 only when it lists something, so an
    empty answer is not lsof's."""
    if result.returncode not in (0, 1) or (result.returncode == 1 and result.stderr.strip()):
        return f"exit {result.returncode}: {result.stderr.strip() or '(no stderr)'}"
    if result.returncode == 0 and not result.stdout.split():
        return "exited 0 but listed nothing"
    return None


PID_WORD = re.compile(r"[1-9][0-9]*")


def lsof_lines(text):
    """lsof's answer as its lines: `text` split at each "\\n" and nowhere else; the "\\n" that
    ends the last line starts no line of its own. Every lsof reader splits through it.

    WHY "\\n" alone, never str.splitlines: lsof ends a line only with "\\n", and prints U+2028
    and U+2029 raw inside a file name. A reader that also breaks there reads the rest of such a
    name as a line of its own, so a file named "x<U+2028>p<pid>" forges a process line and hides
    a holder or a writer."""
    lines = text.split("\n")
    if lines[-1] == "":
        lines.pop()
    return lines


def cut_failure(text):
    """Why `text`, lsof's answer, was cut short, or None. WHY a missing final "\\n" fails: lsof
    ends every line it writes with one, so an answer without it is not whole."""
    if text and not text.endswith("\n"):
        return f"its last line {lsof_lines(text)[-1][:60]!r} has no newline: the answer was cut"
    return None


# lsof's access-mode field (`-Fa`): ' ' (neither read nor write), r, w or u (both); lsof(8),
# OUTPUT FOR OTHER PROGRAMS, and every file of a real whole-system `-Fpfan` listing.
ACCESS_MODES = frozenset(" rwu")

# The `-F` flag each reader asks lsof with, by the file fields that flag gives: so a refusal
# names the answer it was asked for.
# WHY every flag names `f`: the rule below wants an `f` line before each file, and lsof 4.93.2
# and later (Linux runners) write `f` only when asked; lsof(8), OUTPUT FOR OTHER PROGRAMS.
FIELD_FLAGS = {"an": "-Fpfan", "n": "-Ffn"}


def records_failure(text, file_tags):
    """Why `text` is not a run of lsof `-F` process records, or None (no lines is None). Each
    record is a `p<pid>` line, then its files: an `f` line followed by exactly one line of each
    tag in `file_tags`, in that order (`-Fpfan` gives "an", `-Ffn` gives "n"). An `a` line holds
    one of ACCESS_MODES. Lines are split by `lsof_lines`, and a cut answer fails (`cut_failure`).

    WHY each field exactly once, in order: lsof writes them so for every file it lists, so a
    missing, repeated, moved or blank field is not its answer; a reader that keeps the last mode
    or name it saw would read a garbled file as "not a writer" or a second name as the file's.
    WHY a NUL fails: lsof prints a byte it cannot show as an escape, and no path holds one.
    WHY a raw CR fails: lsof escapes a CR in a name and ends each line with "\\n" alone, so a raw
    one is not its word, and a reader that took it for a line end would read a forged line."""
    shape = FIELD_FLAGS[file_tags]
    if "\0" in text:
        return f"output is not an {shape} listing: it holds a NUL byte"
    if "\r" in text:
        return f"output is not an {shape} listing: it holds a raw CR"
    why = cut_failure(text)
    if why:
        return f"output is not an {shape} listing: {why}"
    in_process, owed = False, ""
    for line in lsof_lines(text):
        tag, value = line[:1], line[1:]
        if owed:
            if tag != owed[0] or (tag == "a" and value not in ACCESS_MODES):
                return (f"output is not an {shape} listing: line {line[:60]!r} where its file "
                        f"owes a valid {owed[0]} line")
            owed = owed[1:]
        elif tag == "p" and PID_WORD.fullmatch(value):
            in_process = True
        elif tag == "f" and in_process:
            owed = file_tags
        else:
            return f"output is not an {shape} listing: line {line[:60]!r}"
    if owed:
        return f"output is not an {shape} listing: its last file has no {owed[0]} line"
    return None


def listing_text_failure(text, file_tags):
    """Why `text`, passed in as lsof's listing of every open file, is not one, or None: no text
    or no process record (lsof always lists at least itself), or `records_failure`. The readers
    of a snapshot a caller passes in (`_holders`, `orphans`, `reap._held_paths`) apply it, so a
    caller's text meets the rule lsof's own answer meets in `listing_failure`."""
    if not text or not any(line.startswith("p") for line in lsof_lines(text)):
        return "no process listed: lsof's listing of every open file lists at least lsof"
    return records_failure(text, file_tags)


def listing_failure(result, file_tags):
    """Why `result` is not lsof's `-F` listing of every open file, or None: lsof's exit, then
    `records_failure` (`land.lane_processes` asks `-Fpfan`, so "an"; `reap.lsof_snapshot` asks
    `-Ffn`, so "n").

    WHY lsof's exit is read by `lsof_failure` and then any exit but 0 fails: with no search term
    lsof always lists at least itself, so exit 1 is an error it met, never "nothing listed".
    WHY every line is checked: a reader that skips lines it does not know reads garbage as
    "nothing open there", and its caller then deletes or deregisters what is still in use."""
    why = lsof_failure(result)
    if why:
        return why
    if result.returncode != 0:
        return f"exit {result.returncode} listing every open file: an error lsof did not explain"
    return records_failure(result.stdout, file_tags)


def lsof_pids(result):
    """(pids, None) from a finished `lsof -t` run, sorted, or (None, why) when it failed
    (`lsof_failure`) or its output is not a pid list. Exit 1 with no stderr is ([], None): no
    holder.

    WHY every line must be one positive pid: `-t` prints only pids, one a line, so anything
    else, a 0 or two pids on one line included, means the output is not lsof's answer. Reading
    only the words that look like pids would turn garbage into "no holder", or a pid plus
    garbage into that pid alone."""
    why = lsof_failure(result)
    if why:
        return None, why
    lines = lsof_lines(result.stdout)
    if not all(PID_WORD.fullmatch(w) for w in lines):
        return None, f"output is not a pid list: {result.stdout.strip()[:120]!r}"
    why = cut_failure(result.stdout)
    if why:
        return None, f"output is not a pid list: {why}"
    return sorted({int(w) for w in lines}), None


def _end_leftovers(job, root, report, dry_run, orphans):
    """What the job's ended runs left behind, ended into `report["leftovers"]`: what still holds
    a dead run's slot, then, when `orphans` and no run of the job lives, every orphan of its
    build dirs (`build_dir_orphans`), all in one hold of the queue's lock
    (`lanes.end_dead_runs_leftovers`). Run only for a release that asks (`release`'s
    `leftovers`).

    WHY its own section: these processes are not the job's recorded ones, so they never decide
    whether the release keeps the test dir or fails. WHY every Exception is caught, by no class:
    run as a program (the owner hook) this module is `__main__` and `lanes` loads its own copy
    of it, so a class named here is not the one raised; and a full disk or too many open files
    must not stop the release of everything else."""
    left = report["leftovers"]
    if dry_run:
        left["notes"].append(f"leftovers of {job}'s ended runs not checked in a dry run")
        return
    try:
        import lanes  # noqa: PLC0415 - lanes imports this module, so only once it is loaded
        done = lanes.end_dead_runs_leftovers(job, root, lambda _: None, orphans=orphans)
        for key in ("killed", "kept", "failed"):
            left[key] += done[key]
        if not orphans:
            left["notes"].append(f"orphans of {job}'s build dirs not checked: its test dir is "
                                 "foreign or refused, a recorded process was not stopped or "
                                 "proven ours, or the simulators are kept")
        elif done["live"]:
            left["notes"].append(f"a run of {job} is live: its build dirs' orphans left to it")
    except Exception as e:  # noqa: BLE001 - see the docstring
        left["failed"].append((f"leftovers of {job}", f"{type(e).__name__}: {e}"))


def _release_sims(job, report, dry_run, sim_runner, root=None):
    try:
        import devices
        devices.check_job(job)
    except ImportError as e:
        report["notes"].append(f"simulators not checked: {e}")
        return
    except devices.DeviceError as e:
        report["notes"].append(f"simulators not checked: {e}")
        return
    try:
        import lanes
        try:
            with lanes.queue_state(root) as state:
                accounted = "simulators" in state
        except (lanes.LaneError, lanes.lanetest.LaneTestError, OSError) as e:
            report["failed"].append((f"simulators of {job}",
                                      f"queue ownership unreadable: {e}"))
            return
        if accounted:
            listed = devices.list_devices(sim_runner or SIM_RUNNER)
            listed = [d for d in listed if lanes.sim_owned(job, d, root)]
        else:
            listed = [d for d in devices.list_devices(sim_runner or SIM_RUNNER)
                      if devices.parse_sim(d["name"]) is not None
                      and devices.parse_sim(d["name"])[0] == job
                      and lanes.legacy_sim_owned(d, root)]
        sims = devices.sim_sweep(dry_run=dry_run, runner=sim_runner or SIM_RUNNER,
                                 only_job=job, devices=listed, root=root)
        if accounted and not dry_run:
            lanes.sim_reconcile(root, sim_runner or SIM_RUNNER, job=job)
            with lanes.queue_state(root) as state:
                pending = [s for s in state["simulators"] if s["job"] == job]
            if pending and not sims["failed"]:
                report["failed"].append((f"simulators of {job}",
                                          "ownership record remains; cleanup not confirmed"))
    except (devices.DeviceError, lanes.LaneError, LaneTestError,
            lanes.lanetest.LaneTestError, OSError) as e:
        report["failed"].append((f"simulators of {job}", str(e)))
        return
    report["sims"] += [label for label, _ in sims["deleted"]]
    report["failed"] += sims["failed"]
    # idb leaves a companion per simulator it drove, reparented to launchd, so it outlives the
    # device just deleted, and serves nothing. Only those devices' companions: others' are the
    # sweep's to judge.
    if not sims["udids"]:
        return
    try:
        comps = devices.companion_sweep(dry_run=dry_run, runner=sim_runner or SIM_RUNNER,
                                        only_udids=sims["udids"])
    except devices.DeviceError as e:
        report["failed"].append(("idb companions", str(e)))
        return
    report["killed"] += [label for label, _ in comps["deleted"]]
    report["failed"] += comps["failed"]


def _without_pid(text, pid):
    """An `lsof -Ffn` listing with every line of process `pid` left out. Text that is not a
    listing (`listing_text_failure`) is returned whole, so the reader it goes to refuses it.

    WHY the whole text is checked before a record is dropped: garbage inside the dropped record
    would otherwise never reach a check, and garbage is no listing wherever it sits."""
    if text is None or listing_text_failure(text, "n"):
        return text
    out, skip = [], False
    for line in lsof_lines(text):
        if line.startswith("p"):
            skip = line[1:] == str(pid)
        if not skip:
            out.append(line)
    return "\n".join(out) + "\n"


# What a job's simulator needs, which `release --keep-sims` leaves running: the keeper that owns
# the device (`devices.py` reaps it once the keeper is gone), the viewer showing it, and the owner
# watch, which still releases the whole job, device included, once the agent ends.
SIM_ROLES = ("keeper", "viewer", "owner")

# The machine's memory and load limits. Here because `lanes` and `focus` both read them and `lanes`
# imports `focus`. A file of their own: older queue readers refuse any state key they do not know,
# and a limit must change while jobs hold and wait. No value is compiled in: an absent guard refuses.
GUARDS_FILE = ".hylla-run-guards.json"
GUARD_FLAGS = {"load1_limit": "--load1-limit", "pressure_max": "--pressure-max",
               "free_memory_min_pct": "--free-memory-min-pct",
               "app_memory_limit_bytes": "--app-memory-limit-bytes"}
GUARDS_COMMAND = "lanes.py queue " + " ".join(f"{flag} N" for flag in GUARD_FLAGS.values())
SIM_BOOT_FILE = ".hylla-sim-boot-guard.json"
SIM_BOOT_KEY = "sim_boot_load1_limit"
SIM_BOOT_FLAG = "--sim-boot-load1-limit"
# One file per stop, so a stop needs no lock: a machine out of memory must not wait on one to record
# or end an app. Outside every test dir, since a release deletes the dir and the record is still
# what a person reads hours later.
STOPS_DIR = ".hylla-app-stops"


def guard_problem(key, value):
    """Why `value` cannot stand for guard `key`, or None. Only `pressure_max` may be 0: pressure
    levels start at 0, and a limit of 0 on any other guard admits or keeps nothing."""
    whole = key in ("pressure_max", "app_memory_limit_bytes")
    if type(value) is not int and (whole or type(value) is not float or not math.isfinite(value)):
        return f"{key} must be a {'whole' if whole else 'finite'} number, not {value!r}"
    if value < 0 or (value == 0 and key != "pressure_max"):
        return f"{key} must be {'0 or more' if key == 'pressure_max' else 'over 0'}, not {value!r}"
    if key == "free_memory_min_pct" and value > 100:
        return f"{key} is a percent, so at most 100, not {value!r}"
    return None


def read_guards(root):
    """The guards declared at `root`, whole and valid; a LaneTestError says why not."""
    path = os.path.join(root, GUARDS_FILE)
    try:
        with open(path, encoding="utf-8") as fh:
            guards = json.load(fh)
    except FileNotFoundError:
        raise LaneTestError(f"{path} is missing, so no guard is declared") from None
    except (OSError, ValueError) as e:
        raise LaneTestError(f"{path} cannot be read: {e}") from None
    if not isinstance(guards, dict) or set(guards) != set(GUARD_FLAGS):
        raise LaneTestError(f"{path} must declare exactly {', '.join(GUARD_FLAGS)}")
    for key, value in guards.items():
        problem = guard_problem(key, value)
        if problem:
            raise LaneTestError(f"{path}: {problem}")
    return guards


def read_sim_boot_limit(root):
    """The load1 a simulator boot holds at, declared at `root`; a LaneTestError says why not.

    WHY A FILE OF ITS OWN: `read_guards` refuses a file with a key it does not know, and every lane
    and running watch reads that file with its own copy of this code, so one more key there would
    stop them all until each had merged. And a boot's limit stands apart from `load1_limit`: two
    boots at once took load1 to about 700, so a boot holds far lower than a run is admitted."""
    path = os.path.join(root, SIM_BOOT_FILE)
    try:
        with open(path, encoding="utf-8") as fh:
            value = json.load(fh)
    except FileNotFoundError:
        raise LaneTestError(f"{path} is missing, so no boot limit is declared; declare it with: "
                            f"lanes.py queue {SIM_BOOT_FLAG} N") from None
    except (OSError, ValueError) as e:
        raise LaneTestError(f"{path} cannot be read: {e}") from None
    if not isinstance(value, dict) or set(value) != {SIM_BOOT_KEY}:
        raise LaneTestError(f"{path} must declare exactly {SIM_BOOT_KEY}")
    problem = guard_problem(SIM_BOOT_KEY, value[SIM_BOOT_KEY])
    if problem:
        raise LaneTestError(f"{path}: {problem}")
    return value[SIM_BOOT_KEY]


def run_guards(root=None):
    """The guards every heavy run and test app needs; the refusal says how to declare them."""
    root = reap._root(root)
    try:
        return read_guards(root)
    except LaneTestError as e:
        raise LaneTestError(f"{e}; declare them with: {GUARDS_COMMAND}") from None


def check_guard_changes(changes):
    for key, value in changes.items():
        problem = guard_problem(key, value)
        if problem:
            raise LaneTestError(f"{GUARD_FLAGS[key]}: {problem}")


def merged_guards(root, changes):
    """The whole declaration `changes` leaves. All four replace whatever is there, so a malformed
    file can be repaired by the command its refusal names; fewer need a good file to complete."""
    if set(changes) == set(GUARD_FLAGS):
        return dict(changes)
    try:
        return {**read_guards(root), **changes}
    except LaneTestError:
        missing = ", ".join(flag for key, flag in GUARD_FLAGS.items() if key not in changes)
        raise LaneTestError(f"{GUARDS_FILE} is missing or malformed, so a first declaration needs "
                            f"every value; still missing: {missing}") from None


def dir_tie(path):
    """Which minting of a test dir this is. Job names are reused all day, and a sweep may take a
    dir with no release, so the name alone would hand an old stop to a new job."""
    st = os.stat(path)
    return [st.st_ino, getattr(st, "st_birthtime", None)]


def write_stop(root, name, record):
    folder = os.path.join(root, STOPS_DIR)
    os.makedirs(folder, exist_ok=True)
    with tempfile.NamedTemporaryFile(mode="w", dir=folder, prefix=".stop-", delete=False) as fh:
        json.dump(record, fh)
        temporary = fh.name
    os.replace(temporary, os.path.join(folder, name))


def stop_told(root, name):
    """Whether a release has already repeated the stop record `name`. One absent or unreadable has
    not: a repeat said twice costs a line, and a stop never said costs the only word of it."""
    try:
        with open(os.path.join(root, STOPS_DIR, name), encoding="utf-8") as fh:
            record = json.load(fh)
    except (OSError, ValueError):
        return False
    return isinstance(record, dict) and record.get("told") is True


def read_stops(root):
    """([(file name, record)] oldest first, [a line for each file that cannot be read])."""
    folder = os.path.join(root, STOPS_DIR)
    try:
        names = os.listdir(folder)
    except FileNotFoundError:
        return [], []
    stops, unread = [], []
    for name in names:
        if name.startswith("."):
            continue
        try:
            with open(os.path.join(folder, name), encoding="utf-8") as fh:
                record = json.load(fh)
            if not isinstance(record, dict):
                raise ValueError("not an object")
            stops.append((name, record))
        except (OSError, ValueError) as e:
            unread.append(f"{os.path.join(folder, name)}: {e}")
    stops.sort(key=lambda item: str(item[1].get("at")))
    return stops, unread


def stop_line(record):
    return (f"memory stop of pid {record.get('pid')} ({record.get('bundle')}), job "
            f"{record.get('job') or 'none'}: footprint {record.get('footprint_bytes')} bytes over "
            f"limit {record.get('limit_bytes')} bytes at {record.get('at')}: "
            f"{record.get('outcome')}")


def _repeat_stops(job, path, root, report, dry_run):
    """Says each stop written for this very dir, once. A failure is a note: a release never refuses
    over its report."""
    try:
        tie = dir_tie(path)
        stops, _ = read_stops(root)
        for name, record in stops:
            if record.get("job") == job and record.get("testdir") == tie \
                    and not record.get("told"):
                report["notes"].append(stop_line(record))
                if not dry_run:
                    write_stop(root, name, {**record, "told": True})
    except OSError as e:
        report["notes"].append(f"memory stops of {job} not read: {e}")


def release(job, root=None, dry_run=False, sim_runner=None, sims=True, lsof=None, spare=None,
            keep_sims=False, leftovers=False, progress=None):
    """Kill the job's recorded processes, delete its simulators, stop what its own binaries left
    holding the test dir (`_stop_strays`), then delete the dir.

    `leftovers` also ends what the job's ended runs left, and its build dirs' orphans
    (`_end_leftovers`). WHY opt-in, set only by the commands that release a job (`lanes.py
    release`, `lanetest.py release`, land, the owner watch, `reap.py sweep`): that pass holds
    the run queue's lock and ends processes no record names, so no library call, a test's
    included, reaches it by default.

    `keep_sims` ends only the desktop: every recorded process outside SIM_ROLES, and the strays.
    The simulators, the SIM_ROLES processes and the test dir that records them stay, so the device
    can pair with the next desktop the job launches.

    `spare` is the pid of the job's own process that runs this release: its owner watch, which
    releases the job when its owner ends. It is never signalled, and the log it holds open in the
    dir does not keep the dir; it exits once the release returns.

    `progress`, when supplied, receives job-labelled phase starts, never completion claims.
    Library calls stay quiet unless their caller requests progress.

    Returns {"killed", "gone", "sims", "deleted", "kept", "failed", "notes"}. Every refusal keeps.
    """
    root = reap._root(root)
    path = testdir(job, root)
    report = {"killed": [], "gone": [], "sims": [], "deleted": [], "kept": [], "failed": [],
              "notes": [], "leftovers": {"killed": [], "kept": [], "failed": [], "notes": []}}
    minted = False
    if os.path.lexists(path):
        why = refusal(path, job, root)
        if why:
            report["kept"].append((path, why))
        else:
            minted = True
            _repeat_stops(job, path, root, report, dry_run)
            try:
                for rec in records(path):
                    if spare is not None and rec.get("pid") == spare:
                        report["notes"].append(f"pid {spare} ({rec.get('role', '?')}) runs this "
                                               "release; it exits when the release returns")
                        continue
                    if keep_sims and rec.get("role") in SIM_ROLES:
                        report["notes"].append(f"pid {rec.get('pid')} ({rec.get('role')}) kept "
                                               "for the simulator")
                        continue
                    _stop(rec, report, dry_run)
            except LaneTestError as e:
                report["kept"].append((path, str(e)))
                minted = False
    # After the recorded processes, which a record proves more strongly than this pass can. The
    # orphan pass stops where every other kill path here does: a test dir that is foreign or
    # refused, a recorded process that did not stop or could not be proven ours (that same pid
    # may be the orphan it would find), or a release that keeps the simulators. A job with no
    # test dir at all refuses nothing: an app whose job's records are gone is what it is for.
    # Another job's launch built into these dirs is still never this job's, and no open-binary
    # wrapper is ended: each is left running and named (`_claimed_elsewhere`).
    absent = not os.path.lexists(path)
    unproven = any(label.startswith("pid ") for label, _ in report["kept"])
    if leftovers:
        if progress is not None and not dry_run:
            progress(f"release {job}: starting leftovers queue check")
        _end_leftovers(job, root, report, dry_run,
                       orphans=(minted or absent) and not report["failed"] and not unproven
                       and not keep_sims)
    taken = lsof or reap.lsof_snapshot

    def snapshot():
        if progress is not None:
            progress(f"release {job}: starting lsof open-file snapshot")
        text = taken()
        return text if spare is None else _without_pid(text, spare)

    if keep_sims:
        if minted and not report["failed"]:
            _stop_strays(job, path, root, snapshot(), report, dry_run)
            report["notes"].append(f"simulators of {job} and {path} kept (keep-sims)")
        return report
    # Simulators only for a dir this module minted for this job: an absent, foreign or unreadable
    # dir says nothing about whose `cas-sim-<job>-*` devices exist, and a job name can be reused.
    if sims and minted:
        if progress is not None:
            progress(f"release {job}: starting simulator cleanup and listing")
        _release_sims(job, report, dry_run, sim_runner, root)
    elif sims:
        report["notes"].append(f"simulators of {job} not touched: no test dir minted for it")
    if not minted or report["failed"] or any(p == path for p, _ in report["kept"]):
        return report
    if any(label for label, why in report["kept"] if label.startswith("pid ")):
        report["kept"].append((path, "a recorded process could not be proven ours; dir kept"))
        return report
    root_real = os.path.realpath(root)
    text = snapshot()
    if _stop_strays(job, path, root, text, report, dry_run):
        # What the first listing showed held is stale once a holder is gone.
        text = snapshot()
    if report["failed"]:
        return report
    held = reap.held_refusal(path, root_real, reap._held_paths(text, root_real))
    if held:
        report["kept"].append((path, held))
        return report
    try:
        _release_library(path, report, dry_run)
    except (LaneTestError, OSError) as e:
        report["failed"].append((path, f"app state outside the data dir: {e}"))
        return report
    if not dry_run:
        why = refusal(path, job, root)
        if why:
            report["kept"].append((path, why))
            return report
        reap._confine(path)
        shutil.rmtree(path)
    report["deleted"].append(path)
    return report


def format_release(report, dry_run=False):
    verb = "would" if dry_run else ""
    lines = [f"{verb or 'ok'} kill {x}" for x in report["killed"]]
    lines += [f"gone {x}" for x in report["gone"]]
    lines += [f"{verb or 'ok'} delete simulator {x}" for x in report["sims"]]
    lines += [f"{verb or 'ok'} delete {x}" for x in report["deleted"]]
    lines += [f"kept {p}: {why}" for p, why in report["kept"]]
    lines += [f"FAILED {p}: {why}" for p, why in report["failed"]]
    lines += [f"NOTE {n}" for n in report["notes"]]
    left = report.get("leftovers", {})
    lines += [f"left over: {verb or 'ok'} kill {x}" for x in left.get("killed", [])]
    lines += [f"left over: kept {p}: {why}" for p, why in left.get("kept", [])]
    lines += [f"left over: FAILED {p}: {why}" for p, why in left.get("failed", [])]
    lines += [f"left over: NOTE {n}" for n in left.get("notes", [])]
    return "\n".join(lines)


def main(argv):
    if len(argv) >= 2 and argv[0] == "release":
        unknown = [a for a in argv[2:] if a not in ("--dry-run", "--keep-sims")]
        if unknown:
            print(f"lanetest: release takes --dry-run and --keep-sims, not {unknown}",
                  file=sys.stderr)
            return 2
        dry = "--dry-run" in argv[2:]
        report = release(argv[1], dry_run=dry, keep_sims="--keep-sims" in argv[2:],
                         leftovers=True, progress=lambda line: print(line, flush=True))
        print(format_release(report, dry) or f"nothing recorded for {argv[1]}")
        return 1 if report["failed"] else 0
    if argv[:1] == ["orphans"] and argv[1:] in ([], ["--execute"]):
        execute = argv[1:] == ["--execute"]
        report = orphans(execute=execute)
        print(format_orphans(report, execute) or "no lane test app state under " + LIBRARY)
        return 1 if report["failed"] else 0
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except (reap.ReapError, LaneTestError) as e:
        print(f"lanetest: {e}", file=sys.stderr)
        sys.exit(1)
