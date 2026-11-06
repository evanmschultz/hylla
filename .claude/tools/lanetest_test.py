"""lanetest.py and the sweep arm that calls it, against real processes and a fake simctl.

Real processes, because the guard under test is "kill only the exact process recorded": a stub pid
could not show a reused pid surviving. simctl is a recorded fake (as in devices_test), so no case
creates or deletes a real simulator, and a delete argv that was never issued proves a refusal.
Every root is under BOX with CASCADE_REAP_CONFINE_ROOT set.
"""

import atexit
import contextlib
import fcntl
import io
import json
import os
import plistlib
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lanetest as lt  # noqa: E402
import reap  # noqa: E402

BOX = tempfile.mkdtemp(dir="/private/tmp", prefix="lanetest-test-box-")
atexit.register(shutil.rmtree, BOX, True)
os.environ[reap.CONFINE_VAR] = BOX
os.environ.pop(reap.REQUIRE_MOUNT_VAR, None)
os.environ.pop(reap.SESSION_ROOT_VAR, None)

lt.LIBRARY = os.path.join(BOX, "Library")
failures = []
spawned = []
# A pid that owned something and is gone (reaped), and one that certainly lives: this process.
_gone = subprocess.Popen(["/usr/bin/true"])
_gone.wait()
DEAD, LIVE = _gone.pid, os.getpid()


def fail(msg):
    failures.append(msg)


def cleanup():
    for pid in spawned:
        try:
            os.kill(pid, 9)
        except ProcessLookupError:
            pass


atexit.register(cleanup)


class FakeSim:
    """simctl with a device list a delete shrinks, and `ps` listing only `companions`, as
    (pid, udid) idb_companion processes; records every argv. A device's udid is `U-<name>`
    unless `udids` names a real-looking one, which an idb_companion argv needs."""

    def __init__(self, names, companions=(), udids=None):
        udids = udids or {}
        self.devices = {"com.apple.CoreSimulator.SimRuntime.iOS-26-4": [
            {"name": n, "udid": udids.get(n, f"U-{n}"),
             "state": "Booted" if n.startswith("Dev Phone") else "Shutdown",
             "isAvailable": True} for n in names]}
        self.companions = list(companions)
        self.calls = []

    def __call__(self, argv):
        self.calls.append(list(argv))
        if argv[:4] == ["xcrun", "simctl", "list", "devices"]:
            return (0, json.dumps({"devices": self.devices}), "")
        if argv[:3] == ["xcrun", "simctl", "delete"]:
            for runtime, devs in self.devices.items():
                self.devices[runtime] = [d for d in devs if d["udid"] != argv[3]]
            return (0, "", "")
        if argv[:3] == ["xcrun", "simctl", "shutdown"]:
            return (0, "", "")
        if argv[:2] == [lt.PS, "-Ao"]:
            return (0, "".join(f"{pid} /usr/local/bin/idb_companion --udid {udid} --grpc-port 0\n"
                               for pid, udid in self.companions), "")
        return (1, "", f"unexpected {argv}")

    def deleted(self):
        return [c[3] for c in self.calls if c[:3] == ["xcrun", "simctl", "delete"]]


def new_root(name):
    root = tempfile.mkdtemp(dir=BOX, prefix=name + "-")
    reap.init_root(root, repo="/nonexistent-repo")
    os.environ[reap.SCRATCH_VAR] = root
    return root


def alive(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    # A killed child of this process is a zombie until reaped; `ps` still lists it.
    state = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)], capture_output=True, text=True)
    return bool(state.stdout.strip()) and not state.stdout.strip().startswith("Z")


def sleeper(job, root, role="app"):
    pid = lt.spawn(job, ["/bin/sleep", "300"], role, root)
    spawned.append(pid)
    return pid


def lsof_now():
    return reap.lsof_snapshot()


def recorded_dead_keeper(job, root):
    # Name-only devices are not ownership evidence for a release.
    path, _ = lt.ensure(job, root)
    records = lt.records(path)
    records.append({"pid": DEAD, "start": "fixture dead keeper", "comm": "/fixture/keeper",
                    "role": "keeper"})
    with open(os.path.join(path, lt.PIDS), "w") as target:
        json.dump(records, target)


def release_stops_exactly_its_own():
    root = new_root("own")
    pid = sleeper("probe", root)
    other = sleeper("probe2", root)
    recorded_dead_keeper("probe", root)
    sim = FakeSim([f"cas-sim-probe-{DEAD}", f"cas-sim-probe-{LIVE}", f"cas-sim-probe2-{DEAD}",
                   "Dev Phone", "Dev Phone Small"])
    rep = lt.release("probe", root, sim_runner=sim, lsof=lsof_now)
    time.sleep(0.2)
    if alive(pid):
        fail("release left the lane's recorded process running")
    if not alive(other):
        fail("release killed a process recorded for a DIFFERENT lane sharing the name prefix")
    if os.path.lexists(lt.testdir("probe", root)):
        fail(f"release left the test dir: {rep}")
    if not os.path.isdir(lt.testdir("probe2", root)):
        fail("release deleted a prefix-sibling lane's test dir")
    if sim.deleted() != [f"U-cas-sim-probe-{DEAD}"]:
        fail(f"release deleted simulators {sim.deleted()}, not exactly the dead-owner cas-sim-probe")


def release_stops_companions_of_deleted_sims():
    """idb leaves one idb_companion per simulator it drove, reparented to launchd; once the
    simulator is deleted it serves nothing. Real processes stand in for the companions, so the
    kill is real; `ps` is faked so no real companion is ever listed."""
    mine_udid, theirs_udid, live_udid = (f"{n:08X}-0000-4000-8000-000000000000" for n in (1, 2, 3))
    names = [f"cas-sim-comp-{DEAD}", "Dev Phone"]
    udids = {names[0]: mine_udid, "Dev Phone": live_udid}

    def world():
        comps = {u: sleeper("comp-x", root, role="companion")
                 for u in (mine_udid, theirs_udid, live_udid)}
        return comps, FakeSim(names, companions=[(p, u) for u, p in comps.items()], udids=udids)

    root = new_root("comp")
    sleeper("comp", root)
    recorded_dead_keeper("comp", root)
    comps, sim = world()
    dry = lt.release("comp", root, dry_run=True, sim_runner=sim, lsof=lsof_now)
    time.sleep(0.2)
    if not all(alive(p) for p in comps.values()):
        fail(f"a dry-run release stopped an idb_companion: {dry}")
    if not any(str(comps[mine_udid]) in k for k in dry["killed"]):
        fail(f"a dry-run release did not say which companion it would stop: {dry['killed']}")
    rep = lt.release("comp", root, sim_runner=sim, lsof=lsof_now)
    time.sleep(0.2)
    if alive(comps[mine_udid]):
        fail(f"release left the idb_companion of the simulator it deleted running: {rep}")
    # An older orphan is not this release's to judge; `devices.py sweep` stops it.
    if not alive(comps[theirs_udid]):
        fail("release stopped a companion of a simulator it did not delete")
    if not alive(comps[live_udid]):
        fail("release stopped the idb_companion of a simulator that still exists")
    if not any(str(comps[mine_udid]) in k for k in rep["killed"]):
        fail(f"release did not report the companion it stopped: {rep['killed']}")


def reused_pid_survives():
    """A recorded pid whose identity no longer matches is someone else's process now."""
    root = new_root("reuse")
    pid = sleeper("reuse", root)
    path = lt.testdir("reuse", root)
    recs = lt.records(path)
    recs[0]["start"] = "Thu Jan  1 00:00:00 1970"
    with open(os.path.join(path, lt.PIDS), "w") as fh:
        json.dump(recs, fh)
    rep = lt.release("reuse", root, sim_runner=FakeSim([]), lsof=lsof_now)
    if not alive(pid):
        fail("release killed a process whose start time differs from the recorded one")
    if not os.path.isdir(path):
        fail("release deleted a test dir while a recorded pid could not be proven ours")
    if not rep["kept"]:
        fail("release kept the reused pid without saying so")


def refuses_unminted():
    root = new_root("mint")
    cases = {}
    bare = lt.testdir("bare", root)
    os.makedirs(os.path.join(bare, "data"))
    cases["bare"] = bare
    wrong = lt.testdir("wrong", root)
    os.makedirs(wrong)
    with open(os.path.join(wrong, lt.MARKER), "w") as fh:
        fh.write("someone-else\n")
    cases["wrong"] = wrong
    outside = tempfile.mkdtemp(dir=BOX, prefix="outside-")
    with open(os.path.join(outside, lt.MARKER), "w") as fh:
        fh.write("link\n")
    link = lt.testdir("link", root)
    os.symlink(outside, link)
    cases["link"] = link
    # A marker that is a symlink proves nothing about who made the dir, whatever it names.
    lnmark = lt.testdir("lnmark", root)
    os.makedirs(lnmark)
    named = os.path.join(outside, "named")
    with open(named, "w") as fh:
        fh.write("lnmark\n")
    os.symlink(named, os.path.join(lnmark, lt.MARKER))
    cases["lnmark"] = lnmark
    plain = lt.testdir("plain", root)
    with open(plain, "w") as fh:
        fh.write("not a dir\n")
    cases["plain"] = plain
    cases["absent"] = lt.testdir("absent", root)
    for job, path in cases.items():
        sim = FakeSim([f"cas-sim-{job}-{DEAD}"])
        rep = lt.release(job, root, sim_runner=sim, lsof=lsof_now)
        if job != "absent" and (not os.path.lexists(path) or rep["deleted"]):
            fail(f"release deleted {job}'s dir, which it did not mint")
        if sim.deleted():
            fail(f"release deleted {job}'s simulators with no test dir minted for it")
    if not os.path.isfile(os.path.join(outside, lt.MARKER)):
        fail("release followed a symlinked test dir")


def held_dir_kept():
    """A process working inside the dir that the lane did NOT record still keeps the dir."""
    root = new_root("held")
    _, data = lt.ensure("held", root)
    squatter = subprocess.Popen(["/bin/sleep", "300"], cwd=data)
    spawned.append(squatter.pid)
    time.sleep(0.3)
    rep = lt.release("held", root, sim_runner=FakeSim([]), lsof=lsof_now)
    if not os.path.isdir(data):
        fail(f"release deleted a test dir a running process works in: {rep}")
    if not alive(squatter.pid):
        fail("release killed a process it never recorded")


def lane_binary(root, job):
    """A real executable inside `job`'s tauri build dir, where a lane app's binary lives."""
    d = os.path.join(root, reap.LANE_PREFIX + job + reap.TAURI, "debug")
    os.makedirs(d, exist_ok=True)
    exe = os.path.join(d, f"Hylla Test {job}")
    if not os.path.exists(exe):
        # Compiled here: macOS kills a COPY of a system binary on exec, so `/bin/sleep` cannot
        # be made to run from another path.
        subprocess.run(["cc", "-x", "c", "-", "-o", exe], check=True, capture_output=True, text=True,
                       input="#include <unistd.h>\nint main(void) { sleep(300); return 0; }\n")
    return exe


def compiled_sleeper(exe):
    """A real executable at `exe`. Compiled: macOS kills a COPY of a system binary on exec."""
    os.makedirs(os.path.dirname(exe), exist_ok=True)
    if not os.path.exists(exe):
        subprocess.run(["cc", "-x", "c", "-", "-o", exe], check=True, capture_output=True, text=True,
                       input="#include <unistd.h>\nint main(void) { sleep(300); return 0; }\n")
    return exe


def shared_bundle_binary(root, job):
    """The binary `lanes.py app <job> --backend main` runs: main's shared build, bundled under the
    job's identity into the job's own test dir."""
    return compiled_sleeper(os.path.join(lt.testdir(job, root), f"Hylla Test {job}.app",
                                         "Contents", "MacOS", "hylla-app-wdio"))


def shared_backend_daemon_stopped():
    """On the shared backend the app, and so its sessions daemon, runs from the bundle in the
    job's test dir, not from a lane build dir. That daemon is stopped and the dir goes; the same
    binary in another job's test dir, or a look-alike bundle elsewhere, is never signalled."""
    root = new_root("shr")
    _, data = lt.ensure("shr", root)
    _, other_data = lt.ensure("shr2", root)
    mine = daemon(shared_bundle_binary(root, "shr"), data)
    sibling = daemon(shared_bundle_binary(root, "shr2"), data)
    lookalike = daemon(compiled_sleeper(os.path.join(
        tempfile.mkdtemp(dir=BOX, prefix="elsewhere-"), "Hylla Test shr.app", "Contents", "MacOS",
        "hylla-app-wdio")), data)
    time.sleep(0.3)
    rep = lt.release("shr", root, sim_runner=FakeSim([]), lsof=lsof_now)
    time.sleep(0.2)
    if alive(mine):
        fail(f"release left the shared-backend sessions daemon running: {rep}")
    if not alive(sibling):
        fail("release stopped ANOTHER job's shared-backend binary because it held this test dir")
    if not alive(lookalike):
        fail("release stopped a look-alike bundle outside the job's test dir")
    for pid in (sibling, lookalike):
        os.kill(pid, 9)
    time.sleep(0.3)
    rep = lt.release("shr", root, sim_runner=FakeSim([]), lsof=lsof_now)
    if os.path.lexists(lt.testdir("shr", root)):
        fail(f"release kept the test dir once its shared-backend daemon was stopped: {rep}")
    if not os.path.isdir(other_data):
        fail("releasing one job deleted another job's test dir")


def strays_go_when_the_app_ends():
    """Once a lane app has ended while its owner lives, its sessions daemon goes too, and nothing
    else of the job: the recorded processes, another lane's binary, an idle binary and the test
    dir all stay for the release."""
    root = new_root("gone")
    app = sleeper("gone", root)
    _, data = lt.ensure("gone", root)
    mine = daemon(lane_binary(root, "gone"), data)
    idle = daemon(lane_binary(root, "gone"))
    sibling = daemon(lane_binary(root, "gone2"), data)
    time.sleep(0.3)
    rep = lt.stop_strays("gone", root, lsof=lsof_now)
    time.sleep(0.2)
    if alive(mine) or not any("unrecorded" in k for k in rep["killed"]):
        fail(f"the ended app's sessions daemon still runs: {rep}")
    if not alive(app):
        fail(f"stopping the strays stopped a recorded process of the job: {rep}")
    if not alive(idle) or not alive(sibling):
        fail("stopping the strays stopped an idle binary or another lane's binary")
    if not os.path.isdir(lt.testdir("gone", root)):
        fail("stopping the strays deleted the test dir; that is the release's")
    for pid in (idle, sibling):
        os.kill(pid, 9)
    lt.release("gone", root, sim_runner=FakeSim([]), lsof=lsof_now)


def queued(root):
    """lanes.py, its queue rooted at `root`. Imported here only: lanes imports lanetest."""
    import lanes  # noqa: PLC0415
    lanes.show_queue(root, {"slots": 4, "load_limit": 1000000.0}, out=lambda _: None)
    return lanes


def dead_run_holding(root, job, slot, argv):
    """`argv` started holding run slot `slot`'s lease as a leftover of a run of `job` whose
    wrapper and command have both ended, recorded as a run records them; its pid."""
    lanes = queued(root)
    lease = lanes.queue_slot(root, slot)
    try:
        p = subprocess.Popen(argv, pass_fds=(lease.fileno(),), start_new_session=True, cwd=BOX,
                             stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                             stderr=subprocess.DEVNULL)
    finally:
        lease.close()
    spawned.append(p.pid)
    ended = subprocess.Popen(["/usr/bin/true"])
    ended.wait()
    gone = ["Thu Jan  1 00:00:00 1970", "/usr/bin/true"]
    token = f"dead-{job}-{slot}"
    with open(lanes.slot_command_path(root, slot), "w") as fh:
        json.dump({"pid": ended.pid, "identity": gone, "token": token}, fh)
    with lanes.queue_state(root) as state:
        state["holders"].append({"pid": ended.pid, "identity": gone, "job": job,
                                 "token": token, "slot": slot})
    return p.pid


def ppid_of(pid):
    out = subprocess.run(["ps", "-o", "ppid=", "-p", str(pid)], capture_output=True, text=True)
    return int(out.stdout.strip()) if out.stdout.strip() else None


def orphaned(exe):
    """`exe` started so its parent is launchd, as an app `open` launched is; its pid."""
    out = subprocess.run(["/bin/sh", "-c", f"{shlex.quote(exe)} </dev/null >/dev/null 2>&1 & "
                          "echo $!"], capture_output=True, text=True, check=True, cwd=BOX)
    pid = int(out.stdout.strip())
    spawned.append(pid)
    deadline = time.monotonic() + 5
    while ppid_of(pid) != 1 and time.monotonic() < deadline:
        time.sleep(0.05)
    return pid


def release_keeps_dead_run_results_apart():
    """What a dead run left that is not the job's to end is reported on its own: it never keeps
    the test dir, which the job's own processes alone decide."""
    root = new_root("apart")
    lt.ensure("apart", root)
    leftover = dead_run_holding(root, "apart", 0, ["/bin/sleep", "300"])
    rep = lt.release("apart", root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True)
    if os.path.lexists(lt.testdir("apart", root)):
        fail(f"a dead run's foreign leftover kept the test dir: {rep}")
    if any(str(leftover) in str(k) for k in rep["kept"]):
        fail(f"a dead run's leftover was put among the release's own kept: {rep}")
    if not any(str(leftover) in str(k) for k in rep.get("leftovers", {}).get("kept", [])):
        fail(f"the dead run's foreign leftover is not named under leftovers: {rep}")
    if not alive(leftover):
        fail("release ended a leftover that runs from outside the job's build dirs")


def release_survives_a_broken_queue():
    """A queue that cannot be read (a full disk, too many open files) is said, and the release
    still ends the job's processes and deletes its test dir."""
    root = new_root("broken")
    lt.ensure("broken", root)
    lanes = queued(root)
    saved = lanes.end_dead_runs_leftovers

    def broken(*_, **__):
        raise OSError(28, "fixture: no space left on device")

    lanes.end_dead_runs_leftovers = broken
    try:
        rep = lt.release("broken", root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True)
    except Exception as e:  # noqa: BLE001 - the release raising is the failure under test
        return fail(f"a broken queue aborted the release: {type(e).__name__}: {e}")
    finally:
        lanes.end_dead_runs_leftovers = saved
    if os.path.lexists(lt.testdir("broken", root)):
        fail(f"a broken queue kept the test dir: {rep}")
    if not any("no space" in str(f) for f in rep.get("leftovers", {}).get("failed", [])):
        fail(f"the broken queue is not said: {rep}")


def hook_release_survives_a_queue_entry_it_refuses():
    """Unreadable queue ownership must preserve the hook's evidence and name the failure.

    A valid empty queue is the control: the same job can then finish its release.
    """
    root = new_root("hookcopy")
    lt.ensure("hookcopy", root)
    lanes = queued(root)
    with open(os.path.join(root, lanes.QUEUE_STATE)) as fh:
        state = json.load(fh)
    state["holders"] = [{"pid": DEAD, "identity": ["x", "y"], "job": "Not_A_Job", "token": "t",
                         "slot": 0}]
    with open(os.path.join(root, lanes.QUEUE_STATE), "w") as fh:
        json.dump(state, fh)
    env = {**os.environ, reap.SCRATCH_VAR: root}
    ran = subprocess.run([sys.executable, "-B", os.path.join(os.path.dirname(__file__),
                                                             "lanetest.py"), "release", "hookcopy"],
                         env=env, capture_output=True, text=True, timeout=120)
    if "Traceback" in ran.stderr:
        fail(f"the hook's release died on the queue's error: {ran.stderr[-600:]}")
    if ran.returncode == 0 or "queue ownership unreadable" not in ran.stdout:
        fail(f"the hook hid corrupt ownership: {ran.returncode} {ran.stdout} {ran.stderr}")
    if not os.path.isdir(lt.testdir("hookcopy", root)):
        fail("the hook discarded evidence while queue ownership was unreadable")
    state["holders"] = []
    with open(os.path.join(root, lanes.QUEUE_STATE), "w") as fh:
        json.dump(state, fh)
    bootstrap = ("import sys, runpy; sys.path.insert(0, sys.argv[1]); import devices; "
                 "devices._run = lambda argv, runner=None: (0, '{\"devices\":{}}', ''); "
                 "sys.argv = [sys.argv[1] + '/lanetest.py', 'release', 'hookcopy']; "
                 "runpy.run_path(sys.argv[0], run_name='__main__')")
    control = subprocess.run([sys.executable, "-B", "-c", bootstrap,
                              os.path.dirname(os.path.abspath(__file__))],
                             env=env, capture_output=True, text=True, timeout=120)
    if control.returncode or os.path.lexists(lt.testdir("hookcopy", root)):
        fail(f"valid ownership control did not release: {control.stdout} {control.stderr}")


def lane_bundle(root, job, program=None, ident="app.hylla.test.slot0", suffix=reap.TAURI):
    """A real executable `program` (the app itself by default) in a lane app's bundle in `job`'s
    build dir, whose Info.plist names `ident`; its path."""
    app = os.path.join(root, reap.LANE_PREFIX + job + suffix, "debug", "bundle", "macos",
                       f"Hylla Test {job}.app")
    os.makedirs(os.path.join(app, "Contents"), exist_ok=True)
    plist = os.path.join(app, "Contents", "Info.plist")
    # Once a bundle has run, macOS refuses any write to it.
    if not os.path.exists(plist):
        with open(plist, "wb") as fh:
            plistlib.dump({"CFBundleIdentifier": ident}, fh)
    return compiled_sleeper(os.path.join(app, "Contents", "MacOS",
                                         program or f"Hylla Test {job}"))


def release_ends_orphans_from_the_jobs_build_dirs():
    """An app or daemon a stopped run left from the job's own build dirs, parented to launchd
    and holding no run's lease, is ended by the release; one from elsewhere is kept. While a run
    of the job lives, none is touched: that run's own test apps look the same."""
    root = new_root("orph")
    lt.ensure("orph", root)
    queued(root)
    mine = orphaned(lane_bundle(root, "orph"))
    other = orphaned(compiled_sleeper(os.path.join(tempfile.mkdtemp(dir=BOX, prefix="else-"),
                                                   "Hylla Test orph")))
    if ppid_of(mine) != 1:
        return fail(f"control: the orphan's parent is {ppid_of(mine)}, not launchd")
    rep = lt.release("orph", root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True)
    time.sleep(0.2)
    if alive(mine):
        fail(f"release left an orphan of the job's build dirs running: {rep}")
    if not alive(other):
        fail("release ended an orphan that runs from outside the job's build dirs")

    # Control: with a run of the job live, the same orphan is kept and the release says why.
    lanes = queued(root)
    lt.ensure("orph", root)
    again = orphaned(lane_bundle(root, "orph"))
    lease = lanes.queue_slot(root, 3)
    try:
        with lanes.queue_state(root) as state:
            state["holders"] = [{"pid": os.getpid(), "identity": list(lt.identity(os.getpid())),
                                 "job": "orph", "token": "live", "slot": 3}]
        rep = lt.release("orph", root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True)
        if not alive(again):
            fail(f"release ended a build-dir process while a run of the job lives: {rep}")
        if not any("live" in n for n in rep.get("leftovers", {}).get("notes", [])):
            fail(f"release did not say why it left the orphans alone: {rep}")
    finally:
        lease.close()
        with lanes.queue_state(root) as state:
            state["holders"] = []


def orphan_pass_ends_only_lane_app_bundles():
    """Only what `open` launched from the job's build dirs is the orphan pass's: a lane app's
    bundle, by its test identifier, and the sessions daemon beside it. Anything else run from
    there (a builder's backgrounded `hylla serve`), or a bundle of another identity, is kept."""
    root = new_root("wide")
    lt.ensure("wide", root)
    queued(root)
    # Every program is built before any runs: once a bundle has run, macOS refuses writes to it.
    exes = [lane_bundle(root, "wide"), lane_bundle(root, "wide", program="hylla-sessions"),
            compiled_sleeper(os.path.join(root, reap.LANE_PREFIX + "wide", "debug", "hylla")),
            lane_bundle(root, "wide", ident="app.hylla.dev", suffix="-rel")]
    app, beside, serve, dev = (orphaned(exe) for exe in exes)
    rep = lt.release("wide", root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True)
    time.sleep(0.2)
    if alive(app) or alive(beside):
        fail(f"release left a lane app or its daemon from the build dirs running: {rep}")
    if not alive(serve):
        fail(f"release ended a non-bundle process run from the job's build dirs: {rep}")
    if not alive(dev):
        fail(f"release ended a bundle whose identifier is not a test app's: {rep}")
    for pid in (serve, dev):
        if alive(pid):
            os.kill(pid, 9)


def orphan_pass_follows_the_releases_refusals():
    """Every kill path stops at release's own refusals, and the orphan pass does too: a foreign
    marker and `--keep-sims` each leave the orphan running. A job with no test dir at all (never
    minted, or its records gone) refuses nothing, so there the pass runs."""
    root = new_root("refuse")
    queued(root)
    exe = lane_bundle(root, "refuse")

    def kept(why, **kwargs):
        orphan = orphaned(exe)
        rep = lt.release("refuse", root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True,
                         **kwargs)
        if not alive(orphan):
            return fail(f"the orphan pass ran {why}: {rep}")
        os.kill(orphan, 9)

    orphan = orphaned(exe)
    rep = lt.release("refuse", root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True)
    time.sleep(0.2)
    if alive(orphan):
        fail(f"the orphan pass skipped a job with no test dir at all: {rep}")
        os.kill(orphan, 9)
    path, _ = lt.ensure("refuse", root)
    with open(os.path.join(path, lt.MARKER), "w", encoding="utf-8") as fh:
        fh.write("someone-else\n")
    kept("for a test dir with a foreign marker")
    with open(os.path.join(path, lt.MARKER), "w", encoding="utf-8") as fh:
        fh.write("refuse\n")
    kept("under --keep-sims", keep_sims=True)


def orphan_pass_holds_the_queue_lock():
    """No run is admitted between the live check, the process listing and the TERM: all three
    run in one hold of the queue's lock."""
    root = new_root("race")
    lt.ensure("race", root)
    lanes = queued(root)
    orphan = orphaned(lane_bundle(root, "race"))
    unheld = []

    def watched(name):
        real = getattr(lt, name)

        def call(*args, **kwargs):
            with open(os.path.join(root, lanes.QUEUE_LOCK), "a+") as fh:
                try:
                    fcntl.flock(fh, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    unheld.append(name)
                    fcntl.flock(fh, fcntl.LOCK_UN)
                except BlockingIOError:
                    pass
            return real(*args, **kwargs)
        return real, call

    saved = {}
    for name in ("build_dir_orphans", "_term_all"):
        saved[name], call = watched(name)
        setattr(lt, name, call)
    try:
        rep = lt.release("race", root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True)
    finally:
        for name, real in saved.items():
            setattr(lt, name, real)
    if unheld:
        fail(f"{sorted(set(unheld))} ran without the queue's lock held: {rep}")
    if alive(orphan):
        fail(f"control: the orphan was not ended: {rep}")
        os.kill(orphan, 9)


def orphan_pass_never_resolves_other_processes_paths():
    """A process's name outside the scratch root is never resolved: resolving touches paths in
    privacy-protected folders, and a stale mount can hang."""
    root = new_root("paths")
    lt.ensure("paths", root)
    seen = []
    real = os.path.realpath

    def recording(p, *args, **kwargs):
        seen.append(str(p))
        return real(p, *args, **kwargs)

    os.path.realpath = recording
    try:
        lt.build_dir_orphans("paths", root, {"killed": [], "kept": [], "failed": [], "notes": []})
    finally:
        os.path.realpath = real
    mine = (root, real(root))
    outside = sorted({p for p in seen if not p.startswith(mine)})
    if outside:
        fail(f"the orphan pass resolved {len(outside)} path(s) outside the scratch root, "
             f"e.g. {outside[:3]}")


def orphan_pass_guards():
    """The rest of the orphan pass's guards, each watched firing: a pid whose identity changed is
    never signalled; a launchd process that holds a slot's lease is the dead-run pass's; the
    protected dev-phone dir and a sibling job's dirs are never the job's; an old stored name
    ending in a build suffix never reaches another job's dir."""
    root = new_root("guard")
    lt.ensure("guard", root)
    lanes = queued(root)
    victim = orphaned(compiled_sleeper(os.path.join(BOX, "guard-victim")))
    report = {"killed": [], "kept": [], "failed": [], "notes": []}
    if lt._term_all([(victim, ("Thu Jan  1 00:00:00 1970", "/bin/sleep"), "reused")], report) \
            or not alive(victim):
        fail(f"_term_all signalled a pid whose identity had changed: {report}")
    os.kill(victim, 9)

    lease = lanes.queue_slot(root, 2)
    exe = lane_bundle(root, "guard")
    try:
        out = subprocess.run(["/bin/sh", "-c", f"{shlex.quote(exe)} </dev/null >/dev/null 2>&1 & "
                              "echo $!"], capture_output=True, text=True, check=True, cwd=BOX,
                             pass_fds=(lease.fileno(),))
    finally:
        lease.close()
    leased = int(out.stdout.strip())
    spawned.append(leased)
    deadline = time.monotonic() + 5
    while ppid_of(leased) != 1 and time.monotonic() < deadline:
        time.sleep(0.05)
    sibling = orphaned(lane_bundle(root, "guard2"))
    protected = orphaned(lane_bundle(root, "dev-phone"))
    aliased = orphaned(lane_bundle(root, "guard", suffix="-rel"))
    rep = lt.release("guard", root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True)
    if not alive(leased):
        fail(f"the orphan pass ended a launchd process that holds a slot's lease: {rep}")
    if not alive(sibling):
        fail(f"the orphan pass ended a sibling job's bundle: {rep}")
    if alive(aliased):
        fail(f"control: the job's own -rel bundle was not ended: {rep}")
    lt.ensure("dev-phone", root)
    rep = lt.release("dev-phone", root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True)
    if not alive(protected):
        fail(f"the orphan pass ended a bundle in the protected dev-phone dir: {rep}")
    aliased = orphaned(lane_bundle(root, "guard", suffix="-rel"))
    err = _raises(lambda: lt.release("guard-rel", root, sim_runner=FakeSim([]), lsof=lsof_now,
                                     leftovers=True))
    if not isinstance(err, lt.LaneTestError) or not alive(aliased):
        fail(f"a name ending in a build suffix reached another job's dir: {err!r}")
    for pid in (leased, sibling, protected, aliased):
        if alive(pid):
            os.kill(pid, 9)


def orphan_pass_stops_where_a_record_does():
    """A recorded process the release could not prove ours (kept) or could not stop (failed)
    stops the orphan pass too: it never TERMs what the record pass refused."""
    root = new_root("rec")
    queued(root)
    exe = lane_bundle(root, "rec")
    path, _ = lt.ensure("rec", root)
    orphan = orphaned(exe)
    # Recorded with an identity it no longer has: `_stop` keeps it as a reused pid.
    with open(os.path.join(path, lt.PIDS), "w", encoding="utf-8") as fh:
        json.dump([{"pid": orphan, "start": "Thu Jan  1 00:00:00 1970", "comm": exe,
                    "role": "app"}], fh)
    rep = lt.release("rec", root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True)
    if not alive(orphan):
        fail(f"the orphan pass TERMed a recorded pid the release kept: {rep}")
    else:
        os.kill(orphan, 9)
    orphan = orphaned(exe)
    with open(os.path.join(path, lt.PIDS), "w", encoding="utf-8") as fh:
        json.dump([{"pid": DEAD, "start": "x", "comm": "y", "role": "app"}], fh)
    saved = lt._stop

    def failing(rec, report, dry_run):
        report["failed"].append((f"pid {rec.get('pid')} (app)", "fixture: could not stop"))

    lt._stop = failing
    try:
        rep = lt.release("rec", root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True)
    finally:
        lt._stop = saved
    if not alive(orphan):
        fail(f"the orphan pass ran after a recorded process failed to stop: {rep}")
    os.kill(orphan, 9)


def orphan_pass_has_one_deadline():
    """The pass holds the queue's lock, so it has one bound for all its candidates: past it, it
    stops, says how many it left, and ends none of them."""
    root = new_root("bound")
    lt.ensure("bound", root)
    queued(root)
    orphan = orphaned(lane_bundle(root, "bound"))
    saved = getattr(lt, "LEFTOVER_PASS_S", None)
    lt.LEFTOVER_PASS_S = 0.0
    try:
        rep = lt.release("bound", root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True)
    finally:
        lt.LEFTOVER_PASS_S = saved
    if not alive(orphan):
        fail(f"the orphan pass went on past its bound: {rep}")
    else:
        os.kill(orphan, 9)
    if not any("bound" in str(f) for f in rep.get("leftovers", {}).get("failed", [])):
        fail(f"the pass did not say it stopped at its bound: {rep}")


def bundle_app(debug, name, ident, wrapper=False):
    """A real executable as the program of bundle `<name>.app` in build dir folder `debug`, its
    Info.plist naming `ident`; with `wrapper`, marked as `focus.py open-binary` marks the bundles
    it makes. Its path."""
    app = os.path.join(debug, f"{name}.app")
    os.makedirs(os.path.join(app, "Contents"), exist_ok=True)
    with open(os.path.join(app, "Contents", "Info.plist"), "wb") as fh:
        plistlib.dump({"CFBundleIdentifier": ident}, fh)
    if wrapper:
        with open(os.path.join(app, "Contents", ".focus-wrap"), "w", encoding="utf-8") as fh:
            fh.write(os.path.join(debug, name) + "\n")
    return compiled_sleeper(os.path.join(app, "Contents", "MacOS", name))


def orphan_pass_spares_another_jobs_desktop():
    """A self-pair desktop for tag `pair`, built into job `host`'s build dir, is `pair`'s:
    `focus.py open-binary` wrapped it (`hylla-app.bg.app`) as `pair`'s slot, recorded it under
    `pair`, and `open` parented it to launchd with no lease. `release host`, with no test dir for
    `host`, never ends it. Each mark alone keeps a bundle too: an open-binary wrapper, a slot
    another job's test dir holds, a pid another job's records name. A bundle with none of them is
    ended, so the pass did run."""
    import focus
    root = new_root("pairhost")
    queued(root)
    ident = lt.slot_identity(lt.app_slot("pair", root))[0]
    debug = os.path.join(root, reap.LANE_PREFIX + "host" + reap.TAURI, "debug")
    # Every program is built before any runs: once a bundle has run, macOS refuses writes to it.
    wrapped_app = focus.wrap_binary(compiled_sleeper(os.path.join(debug, "hylla-app")), ident)
    exes = [bundle_app(debug, "wrapped", "app.hylla.test.slot0", wrapper=True),
            bundle_app(debug, "held", ident),
            bundle_app(debug, "named", "app.hylla.test.slot0"),
            bundle_app(debug, "plain", "app.hylla.test.slot0")]
    desktop = orphaned(os.path.join(wrapped_app, "Contents", "MacOS", "hylla-app"))
    wrapped, held, named, plain = (orphaned(exe) for exe in exes)
    lt.record("pair", desktop, "app", root)
    lt.record("pair", named, "app", root)
    if os.path.lexists(lt.testdir("host", root)) or ppid_of(desktop) != 1:
        return fail(f"control: host has a test dir, or the desktop's parent is {ppid_of(desktop)}")
    rep = lt.release("host", root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True)
    time.sleep(0.2)
    for pid, what in ((desktop, "another job's self-pair desktop"),
                      (wrapped, "an open-binary wrapper no record names"),
                      (held, "a bundle named for a slot another job's test dir holds"),
                      (named, "a bundle whose pid another job's records name")):
        if not alive(pid):
            fail(f"release of a job with no test dir ended {what}: {rep}")
    if alive(plain):
        fail(f"control: a bundle with no mark of another job was not ended: {rep}")
    for pid in (desktop, wrapped, held, named, plain):
        if alive(pid):
            os.kill(pid, 9)


class JumpClock:
    """`time` for lanetest whose clock jumps `by` seconds when asked (`jump`): a bound passing
    mid-pass, with no real wait."""

    def __init__(self):
        self.offset = 0.0

    def jump(self, by):
        self.offset += by

    def monotonic(self):
        return time.monotonic() + self.offset

    def __getattr__(self, name):
        return getattr(time, name)


def bound_passing_on_first_read(candidates, run):
    """`run()` with lanetest's clock jumping past any bound the moment the first of `candidates`
    is read by `identity`; (its result, every candidate pid read, in order)."""
    clock, reads, saved = JumpClock(), [], (lt.time, lt.identity)

    def identity(pid):
        if pid in candidates:
            reads.append(pid)
            if len(reads) == 1:
                clock.jump(10_000)
        return saved[1](pid)

    lt.time, lt.identity = clock, identity
    try:
        return run(), reads
    finally:
        lt.time, lt.identity = saved


def orphan_pass_bound_stops_between_candidates():
    """The bound is checked before every candidate, not only before the pass: once it passes while
    one candidate is judged, no other is read, and nothing is signalled past it. Both kinds: the
    build dirs' orphans, and the processes left holding a dead run's slot."""
    root = new_root("between")
    lt.ensure("between", root)
    queued(root)
    exes = [lane_bundle(root, "between", program=f"p{i}") for i in range(3)]
    orphans = [orphaned(exe) for exe in exes]
    rep, reads = bound_passing_on_first_read(set(orphans), lambda: lt.release(
        "between", root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True))
    if len(set(reads)) != 1:
        fail(f"the orphan pass read {len(set(reads))} candidates after its bound passed: {reads}")
    if not all(alive(pid) for pid in orphans):
        fail(f"the orphan pass ended a candidate after its bound passed: {rep}")
    bound = [f for f in rep["leftovers"]["failed"]
             if f[0] == "leftovers of between" and "bound" in f[1]]
    if len(bound) != 1:
        fail(f"the passed bound is said {len(bound)} times, not once: {rep['leftovers']}")
    for pid in orphans:
        if alive(pid):
            os.kill(pid, 9)

    root = new_root("betweenlease")
    lanes = queued(root)
    exe = compiled_sleeper(os.path.join(root, reap.LANE_PREFIX + "betweenlease" + reap.TAURI,
                                        "debug", "hylla-sessions"))
    lease = lanes.queue_slot(root, 0)
    held = []
    try:
        for _ in range(3):
            p = subprocess.Popen([exe], pass_fds=(lease.fileno(),), start_new_session=True,
                                 cwd=BOX, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                 stderr=subprocess.DEVNULL)
            spawned.append(p.pid)
            held.append(p.pid)
    finally:
        lease.close()
    ended = subprocess.Popen(["/usr/bin/true"])
    ended.wait()
    gone = ["Thu Jan  1 00:00:00 1970", "/usr/bin/true"]
    with open(lanes.slot_command_path(root, 0), "w") as fh:
        json.dump({"pid": ended.pid, "identity": gone, "token": "dead"}, fh)
    with lanes.queue_state(root) as state:
        state["holders"] = [{"pid": ended.pid, "identity": gone, "job": "betweenlease",
                             "token": "dead", "slot": 0}]
    report, reads = bound_passing_on_first_read(set(held), lambda: lanes.end_dead_runs_leftovers(
        "betweenlease", root, lambda _: None))
    if len(set(reads)) != 1:
        fail(f"the dead-run pass read {len(set(reads))} lease holders after its bound passed: "
             f"{reads}")
    if not all(alive(pid) for pid in held):
        fail(f"the dead-run pass ended a lease holder after its bound passed: {report}")
    for pid in held:
        if alive(pid):
            os.kill(pid, 9)


def orphan_pass_says_an_unreadable_lease_check():
    """An orphan whose open files `lsof` cannot list is kept, and the release names it as a
    failed read: an unread lease check is never taken for a lease, nor for no lease."""
    root = new_root("lsoffail")
    lt.ensure("lsoffail", root)
    queued(root)
    orphan = orphaned(lane_bundle(root, "lsoffail"))
    stub = os.path.join(BOX, "lsof-fails-without-d")
    with open(stub, "w", encoding="utf-8") as fh:
        fh.write(f"#!/bin/sh\ncase \" $* \" in *\" -d \"*) exec {lt.LSOF} \"$@\";; esac\n"
                 "echo 'lsof: fixture: cannot list' >&2\nexit 1\n")
    os.chmod(stub, 0o755)
    saved = lt.LSOF
    lt.LSOF = stub
    try:
        rep = lt.release("lsoffail", root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True)
    finally:
        lt.LSOF = saved
    if not alive(orphan):
        fail(f"control: an orphan whose lease check failed was ended: {rep}")
    elif not any(str(orphan) in str(k) and "cannot list" in str(k)
                 for k in rep["leftovers"]["failed"]):
        fail(f"an orphan kept on a failed lease check is not named as failed: {rep['leftovers']}")
    if alive(orphan):
        os.kill(orphan, 9)


def fake_lsof(tag, body, only_pid=None):
    """A stand-in `lsof` in BOX that answers `body`. With `only_pid`, it answers `body` only for
    `-p <only_pid>` and runs the real lsof for every other call, so the release's other reads
    stay real."""
    path = os.path.join(BOX, f"lsof-fn-{tag}")
    real = shlex.quote(lt.LSOF)
    guard = "" if only_pid is None else (
        f"case \" $* \" in *\" -d \"*) exec {real} \"$@\";; esac\n"
        f"case \" $* \" in *\" -p {only_pid} \"*) ;; *) exec {real} \"$@\";; esac\n")
    with open(path, "w", encoding="utf-8") as fh:
        fh.write("#!/bin/sh\n" + guard + body)
    os.chmod(path, 0o755)
    return path


LEASE = "n/r/.hylla-run-slot-0.lock"
# `_holds_a_lease(4242)` on each `lsof -a -p 4242 -Fn` answer: True, False or "fail" (it raises).
FN_ANSWERS = {
    "garbage": ("printf 'abc\\n'\nexit 0\n", "fail"),
    "t-style-pid": ("echo 4242\nexit 0\n", "fail"),
    "empty-exit0": ("exit 0\n", "fail"),
    "exit1-nostderr": ("exit 1\n", False),
    "exit1-stderr": ("echo 'lsof: odd' >&2\nexit 1\n", "fail"),
    "truncated-killed": ("echo p4242\nkill -9 $$\n", "fail"),
    "record-no-lease": ("echo p4242\necho f3\necho n/tmp/x\nexit 0\n", False),
    "record-lease": (f"echo p4242\necho f3\necho {LEASE}\nexit 0\n", True),
    "record-alone": ("echo p4242\nexit 0\n", False),
    "lease-line-garbage-first": (f"echo junk\necho {LEASE}\nexit 0\n", "fail"),
    "lease-line-alone": (f"echo {LEASE}\nexit 0\n", "fail"),
    "other-pid-record": ("echo p17\necho n/tmp/x\nexit 0\n", "fail"),
    "other-pid-record-lease": (f"echo p17\necho f3\necho {LEASE}\nexit 0\n", "fail"),
    "longer-pid": ("echo p42420\necho f3\necho n/tmp/x\nexit 0\n", "fail"),
    "padded-pid": ("echo p04242\necho f3\necho n/tmp/x\nexit 0\n", "fail"),
    "garbage-inside": (f"echo p4242\necho f3\necho junk\necho {LEASE}\nexit 0\n", "fail"),
    "blank-line": ("echo p4242\necho\necho n/tmp/x\nexit 0\n", "fail"),
    "unasked-tag": ("echo p4242\necho f3\necho abc\nexit 0\n", "fail"),
    "second-process": (f"echo p4242\necho f3\necho n/tmp/x\necho p17\necho f3\necho {LEASE}\n"
                       "exit 0\n", "fail"),
    "repeated-pid": ("echo p4242\necho f3\necho n/tmp/x\necho p4242\nexit 0\n", "fail"),
    "not-utf8": ("printf 'p4242\\nf3\\nn/tmp/x\\377\\n'\nexit 0\n", "fail"),
    # Real `lsof -Fn` gives each file exactly one `n` line, right after its `f` line, and no NUL.
    "name-twice": (f"echo p4242\necho f3\necho n/tmp/x\necho {LEASE}\nexit 0\n", "fail"),
    "file-without-name": (f"echo p4242\necho f3\necho f4\necho {LEASE}\nexit 0\n", "fail"),
    "last-file-cut": ("echo p4242\necho f3\necho n/tmp/x\necho f4\nexit 0\n", "fail"),
    "blank-in-file": (f"echo p4242\necho f3\necho\necho {LEASE}\nexit 0\n", "fail"),
    "nul-in-name": ("printf 'p4242\\nf3\\nn/tmp/x\\000y\\n'\nexit 0\n", "fail"),
    # Real lsof ends every answer with a newline, so one without it was cut short.
    "no-final-newline": (f"printf 'p4242\\nf3\\n{LEASE}'\nexit 0\n", "fail"),
    # A name holding a character str.splitlines breaks at is still one line (`lsof_lines`).
    "lease-after-u2028-name": (f"printf 'p4242\\nf3\\nn/tmp/evil\\342\\200\\250p17\\nf4\\n{LEASE}\\n'"
                               "\nexit 0\n", True),
    "lease-after-x0c-name": (f"printf 'p4242\\nf3\\nn/tmp/evil\\014p17\\nf4\\n{LEASE}\\n'\nexit 0\n",
                             True),
    # Real lsof ends lines with "\n" alone and escapes a CR in a name: a raw CR is not its word.
    "crlf": (f"printf 'p4242\\r\\nf3\\r\\n{LEASE}\\r\\n'\nexit 0\n", "fail"),
    "cr-in-name": (f"printf 'p4242\\nf3\\nn/tmp/x\\r{LEASE}\\n'\nexit 0\n", "fail"),
}


def lease_read_takes_only_a_record_for_its_pid():
    """`_holds_a_lease` trusts only an `lsof -Fn` record for the pid it asked about. Any other
    answer that exits 0 (garbage, a `-t` pid list, a record for another pid, a lease line after
    garbage) raises: "holds no lease" makes an orphan a TERM target. Controls: the real lsof on a
    process this test owns that holds a run slot's lock reads True; one that holds none, False."""
    saved = lt.LSOF
    try:
        for name, (body, want) in FN_ANSWERS.items():
            lt.LSOF = fake_lsof(name, body)
            try:
                got = ("ok", lt._holds_a_lease(4242))
            except lt.LaneTestError as e:
                got = ("raised", str(e))
            except Exception as e:  # noqa: BLE001 - any other class stops the caller's pass
                got = (f"raised {type(e).__name__}, not a LaneTestError", str(e))
            if want == "fail":
                if got[0] != "raised" or lt.LSOF not in got[1]:
                    fail(f"lease read {name}: {got}, want a LaneTestError naming {lt.LSOF}")
            elif got != ("ok", want):
                fail(f"lease read {name}: {got}, want {want}")
    finally:
        lt.LSOF = saved
    box = tempfile.mkdtemp(dir=BOX, prefix="lease-real-")
    lock = os.path.join(box, ".hylla-run-slot-0.lock")
    holder = subprocess.Popen([sys.executable, "-c",
                               f"import time\nf = open({lock!r}, 'w')\nprint(1, flush=True)\n"
                               "time.sleep(300)\n"], stdout=subprocess.PIPE, text=True)
    plain = subprocess.Popen(["/bin/sleep", "300"])
    spawned.extend([holder.pid, plain.pid])
    try:
        holder.stdout.readline()
        for proc, want in ((holder, True), (plain, False)):
            try:
                got = lt._holds_a_lease(proc.pid)
            except lt.LaneTestError as e:
                got = f"raised {e}"
            if got is not want:
                fail(f"control: the real lsof on owned pid {proc.pid} read {got}, want {want}")
    finally:
        for proc in (holder, plain):
            proc.kill()
            proc.wait()


def executable_read_fails_loud_on_bytes_that_are_not_utf8():
    """`executable` on an lsof answer that is not UTF-8 raises a LaneTestError naming lsof, which
    its callers keep and name; any other class stops the caller's whole pass. Control: the real
    lsof names this process's own program file."""
    saved = lt.LSOF
    lt.LSOF = fake_lsof("exe-not-utf8", "printf 'p4242\\nftxt\\nn/x\\377\\n'\nexit 0\n")
    try:
        try:
            got = ("ok", lt.executable(4242))
        except lt.LaneTestError as e:
            got = ("raised", str(e))
        except Exception as e:  # noqa: BLE001 - any other class stops the caller's pass
            got = (f"raised {type(e).__name__}, not a LaneTestError", str(e))
        if got[0] != "raised" or lt.LSOF not in got[1] or "not UTF-8" not in got[1]:
            fail(f"executable on bytes that are not UTF-8: {got}, want a LaneTestError naming "
                 f"{lt.LSOF}")
    finally:
        lt.LSOF = saved
    own = lt.executable(os.getpid())
    if own is None or not os.path.isfile(own):
        fail(f"control: the real lsof does not name this process's program file: {own!r}")


def executable_read_takes_only_a_record_for_its_pid():
    """`executable(4242)` trusts only an `lsof -Fn` record for pid 4242. Any other answer raises
    a LaneTestError naming lsof, never another class and never a path: a path read out of another
    pid's record, or out of garbage, inside a build dir makes the process a TERM target
    (`_stop_strays`, `lease_leftovers`). Controls: a record names its program; exit 1 with nothing
    on stderr is "no program"."""
    build = os.path.join(BOX, "hylla-gate-lane-exe", "debug", "hylla")
    answers = {
        "other-pid-record": f"printf 'p17\\nftxt\\nn{build}\\n'\nexit 0\n",
        "garbage-first": f"printf 'junk\\nftxt\\nn{build}\\n'\nexit 0\n",
        "garbage-inside": f"printf 'p4242\\nftxt\\njunk\\nn{build}\\n'\nexit 0\n",
        "second-process": f"printf 'p4242\\nftxt\\nn/bin/sh\\np17\\nftxt\\nn{build}\\n'\nexit 0\n",
        "name-twice": f"printf 'p4242\\nftxt\\nn{build}\\nn/bin/sh\\n'\nexit 0\n",
        "blank-in-file": f"printf 'p4242\\nftxt\\n\\nn{build}\\n'\nexit 0\n",
        "exit0-empty": "exit 0\n",
        "exit1-stderr": "echo 'lsof: odd' >&2\nexit 1\n",
        "nul-in-name": f"printf 'p4242\\nftxt\\nn{build}\\000y\\n'\nexit 0\n",
        "crlf": f"printf 'p4242\\r\\nftxt\\r\\nn{build}\\r\\n'\nexit 0\n",
    }
    saved = lt.LSOF
    try:
        for name, body in answers.items():
            lt.LSOF = fake_lsof("exe-" + name, body)
            try:
                got = ("ok", lt.executable(4242))
            except lt.LaneTestError as e:
                got = ("raised", str(e))
            except Exception as e:  # noqa: BLE001 - any other class stops the caller's pass
                got = (f"raised {type(e).__name__}, not a LaneTestError", str(e))
            if got[0] != "raised" or lt.LSOF not in got[1]:
                fail(f"executable read {name}: {got}, want a LaneTestError naming {lt.LSOF}")
        for name, body, want in (
                ("record", "printf 'p4242\\nftxt\\nn/bin/sh\\nftxt\\nn/usr/lib/dyld\\n'\nexit 0\n",
                 os.path.realpath("/bin/sh")),
                ("exit1-nostderr", "exit 1\n", None)):
            lt.LSOF = fake_lsof("exe-control-" + name, body)
            try:
                got = lt.executable(4242)
            except Exception as e:  # noqa: BLE001 - the control names whatever it raised
                got = f"{type(e).__name__}: {e}"
            if got != want:
                fail(f"control: executable read {name}: {got!r}, want {want!r}")
    finally:
        lt.LSOF = saved


def holders_take_only_a_listing():
    """`_holders` reads only lsof's `-Fn` listing of every open file, whoever passes the text:
    garbage, a name with no file before it, two names for one file, a blank line or a NUL raise a
    LaneTestError, never "no holder". The strays pass then signals nothing and fails naming it,
    so a lane binary holding the test dir runs on. The well-formed control is in
    `unrecorded_daemon_stopped`."""
    data = os.path.join(BOX, "holders-data")
    bad = {
        "garbage": "abc\n",
        "empty": "",
        "no-process": "\n",
        "name-before-a-file": f"p11\nn{data}/x.log\n",
        "name-twice": f"p11\nf3\nn/elsewhere\nn{data}/x.log\n",
        "blank-in-file": f"p11\nf3\n\nn{data}/x.log\n",
        "nul-in-name": f"p11\nf3\nn{data}/x\0.log\n",
        "pid-plus-garbage": f"p11\nf3\nn{data}/x.log\njunk\n",
        "last-file-cut": f"p11\nf3\nn{data}/x.log\nf4\n",
    }
    bad["no-final-newline"] = f"p11\nf3\nn{data}/x.log"
    for name, text in bad.items():
        got = _raises(lambda t=text: lt._holders(t, data))
        if not isinstance(got, lt.LaneTestError):
            fail(f"_holders read {name}: {got!r}, want a LaneTestError")
    # The refusal names the flag the listing was asked with.
    said = str(_raises(lambda: lt._holders("p11\nf3\nabc\n", data)))
    if "not an -Ffn listing" not in said:
        fail(f"_holders on garbage does not name the -Ffn listing: {said!r}")
    root = new_root("holdbad")
    sleeper("holdbad", root)
    _, held = lt.ensure("holdbad", root)
    holder = daemon(lane_binary(root, "holdbad"), held)
    time.sleep(0.3)
    garbled = f"p{holder}\nf3\njunk\nn{held}/sessions-daemon.log\n"
    rep = lt.stop_strays("holdbad", root, lsof=lambda: garbled)
    if not alive(holder) or not any("strays" in str(f) for f in rep["failed"]):
        fail(f"stop_strays on a listing that is not lsof's did not fail naming it: {rep}")
    if alive(holder):
        os.kill(holder, 9)


def readers_split_lsof_lines_only_at_newline():
    """Every lsof reader here splits lsof's answer at "\\n" alone (`lt.lsof_lines`): real lsof
    prints U+2028 and U+2029 raw in a file name, and a reader that also breaks there reads the
    name's tail as a line of its own. So a name ending in "p1" hides its holder as pid 1
    (`_holders`, `_without_pid`), and any other tail is a false refusal (`_holds_a_lease`,
    `executable`). The real lsof proves the raw two; a stand-in proves `executable`, whose text
    rows a test cannot name. Real lsof escapes a CR, so a CR name under it proves the escape is
    read as the name, never refused as a raw CR."""
    box = tempfile.mkdtemp(dir=BOX, prefix="linebreak-")
    data = os.path.join(box, "data")
    os.makedirs(data)
    lock = os.path.join(box, ".hylla-run-slot-0.lock")
    for name, char in (("U+2028", chr(0x2028)), ("U+2029", chr(0x2029)), ("CR", "\r")):
        holder = subprocess.Popen([sys.executable, "-c",
                                   "import sys, time\n"
                                   "hs = [open(p, 'w') for p in sys.argv[1:]]\n"
                                   "print(1, flush=True)\n"
                                   "time.sleep(300)\n",
                                   os.path.join(box, f"evil{char}p1"), lock,
                                   os.path.join(data, "w.log")],
                                  stdout=subprocess.PIPE, text=True)
        spawned.append(holder.pid)
        try:
            holder.stdout.readline()
            try:
                got = lt._holds_a_lease(holder.pid)
            except lt.LaneTestError as e:
                got = f"raised {e}"
            if got is not True:
                fail(f"real lsof, a {name} name: _holds_a_lease read {got}, want True")
            text = reap.lsof_snapshot()
            if text is None:
                fail(f"real lsof, a {name} name: the snapshot was refused")
            else:
                try:
                    held = lt._holders(text, data)
                except lt.LaneTestError as e:
                    held = f"raised {e}"
                if not isinstance(held, set) or holder.pid not in held or 1 in held:
                    fail(f"real lsof, a {name} name: _holders read {held}, want {holder.pid}")
        finally:
            holder.kill()
            holder.wait()
    w = os.path.join(data, "w.log")
    text = f"p4242\nf4\nn/tmp/evil{chr(0x2028)}p11\nf3\nn{w}\np11\nf3\nn/tmp/y\n"
    try:
        held = lt._holders(lt._without_pid(text, 11), data)
    except lt.LaneTestError as e:
        held = f"raised {e}"
    if held != {4242}:
        fail(f"_without_pid sparing 11 cut 4242's record at a U+2028 name: {held}")
    saved = lt.LSOF
    try:
        lt.LSOF = fake_lsof("exe-u2028", "printf 'p4242\\nftxt\\nn/bin/sh\\342\\200\\250x\\n'\n"
                                         "exit 0\n")
        try:
            got = lt.executable(4242)
        except lt.LaneTestError as e:
            got = f"raised {e}"
        if got != os.path.realpath("/bin/sh" + chr(0x2028) + "x"):
            fail(f"executable on a U+2028 name: {got!r}, want the one name lsof printed")
    finally:
        lt.LSOF = saved


def lease_read_finds_a_lock_under_a_line_break_dir():
    """Real lsof prints U+2028 and U+2029 raw, so a run slot's lock under a dir whose name holds
    one is one `n` line, and `_holds_a_lease` reads it as a held lease. Split there, the part
    holding "/.hylla-run-slot-" starts without "n", the lease reads as not held, and its holder
    becomes a TERM target."""
    for name, char in (("U+2028", chr(0x2028)), ("U+2029", chr(0x2029))):
        box = tempfile.mkdtemp(dir=BOX, prefix="lease-break-")
        folder = os.path.join(box, "d" + char)
        os.makedirs(folder)
        lock = os.path.join(folder, ".hylla-run-slot-0.lock")
        holder = subprocess.Popen([sys.executable, "-c",
                                   f"import time\nf = open({lock!r}, 'w')\nprint(1, flush=True)\n"
                                   "time.sleep(300)\n"], stdout=subprocess.PIPE, text=True)
        spawned.append(holder.pid)
        try:
            holder.stdout.readline()
            try:
                got = lt._holds_a_lease(holder.pid)
            except lt.LaneTestError as e:
                got = f"raised {e}"
            if got is not True:
                fail(f"real lsof, a lock under a {name} dir: _holds_a_lease read {got}, want True")
        finally:
            holder.kill()
            holder.wait()


def lsof_run_hands_on_lsofs_bytes_as_written():
    """`lsof_run` decodes lsof's bytes as strict UTF-8 and changes none of them, so a raw CR or
    a CRLF reaches the reader's rule as lsof wrote it, and the rule refuses it. Bytes that are
    not UTF-8, on stdout or on stderr, are the failed read "output is not UTF-8"."""
    for name, body, want in (
            ("cr", "printf 'p1\\nf3\\nn/a\\rb\\n'\nexit 0\n", (0, "p1\nf3\nn/a\rb\n", "")),
            ("crlf", "printf 'p1\\r\\n'\nexit 0\n", (0, "p1\r\n", "")),
            ("cr-stderr", "printf 'odd\\r\\n' >&2\nexit 1\n", (1, "", "odd\r\n")),
            ("bom", "printf '\\357\\273\\277p1\\n'\nexit 0\n", (0, "﻿p1\n", "")),
            ("bom-stderr", "printf '\\357\\273\\277odd\\n' >&2\nexit 1\n", (1, "", "﻿odd\n")),
            ("u2028", "printf 'p1\\nf3\\nn/\\342\\200\\250\\n'\nexit 0\n",
             (0, "p1\nf3\nn/" + chr(0x2028) + "\n", ""))):
        result, why = lt.lsof_run([fake_lsof("run-" + name, body)])
        got = why or (result.returncode, result.stdout, result.stderr)
        if got != want:
            fail(f"lsof_run on {name}: {got!r}, want {want!r} as lsof wrote it")
    for name, body in (("stdout", "printf 'p1\\377\\n'\nexit 0\n"),
                       ("stderr", "printf 'p1\\n'\nprintf 'x\\377\\n' >&2\nexit 0\n")):
        result, why = lt.lsof_run([fake_lsof("run-not-utf8-" + name, body)])
        if result is not None or not (why or "").startswith("output is not UTF-8"):
            fail(f"lsof_run on {name} that is not UTF-8: {result!r} {why!r}, want the failed "
                 "read 'output is not UTF-8'")


def recent_lsof(tag):
    """A stand-in `lsof` in BOX that runs the real one and then writes its answer as lsof 4.93.2
    and later do (the version Linux runners ship): an `f` line only when the `-F` list asks for
    `f`. lsof's manpage, OUTPUT FOR OTHER PROGRAMS: "The file descriptor ('f') field is no longer
    produced by default ... and must be explicitly specified if needed." macOS ships 4.91, which
    writes `f` for every file whatever `-F` asks."""
    path = os.path.join(BOX, f"lsof-recent-{tag}")
    with open(path, "w", encoding="utf-8") as fh:
        fh.write(f"#!{sys.executable} -I\n"
                 "import subprocess, sys\n"
                 "args = sys.argv[1:]\n"
                 "fields = next((a[2:] for a in args if a.startswith('-F')), None)\n"
                 f"done = subprocess.run([{lt.LSOF!r}] + args, stdout=subprocess.PIPE)\n"
                 "out = done.stdout\n"
                 "if fields and 'f' not in fields:\n"
                 "    out = b'\\n'.join(ln for ln in out.split(b'\\n') if not ln.startswith(b'f'))\n"
                 "sys.stdout.buffer.write(out)\n"
                 "sys.exit(done.returncode)\n")
    os.chmod(path, 0o755)
    return path


def readers_ask_lsof_for_the_fd_field():
    """Every `-F` reader that checks for an `f` line before each name asks lsof for `f` by name,
    so an lsof that writes `f` only when asked (4.93.2 and later, `recent_lsof`) gives the
    record the reader's rule wants. A reader that asks `-Fn` alone refuses every real answer
    there, and a sweep keeps every dir as "undecidable". Each per-pid reader must give the answer
    it gives on this host's own lsof. Control: the stand-in on a `-Fn` read really writes no `f`
    line and still names files."""
    import lanes  # lanes imports lanetest; read on use, as reap does
    saved, pid = lt.LSOF, os.getpid()
    # This process may hold a run slot's lock (a queued run passes it down), so the lease answer
    # is read, never assumed.
    lease, exe, held = lt._holds_a_lease(pid), lt.executable(pid), lanes.held_settings(pid)
    lt.LSOF = recent_lsof("fd-field")
    try:
        plain, why = lt.lsof_run([lt.LSOF, "-a", "-p", str(pid), "-Fn"])
        lines = lt.lsof_lines(plain.stdout) if plain else []
        if why or any(ln.startswith("f") for ln in lines) or not any(ln.startswith("n")
                                                                     for ln in lines):
            fail(f"control: the recent-lsof stand-in on -Fn wrote {lines[:4]!r} ({why}), want "
                 "names and no f line")
        for name, read, ok in (
                ("_holds_a_lease", lambda: lt._holds_a_lease(pid), lambda v: v is lease),
                ("executable", lambda: lt.executable(pid),
                 lambda v: v == exe and v is not None and os.path.isfile(v)),
                ("held_settings", lambda: lanes.held_settings(pid), lambda v: v == held),
                ("lsof_snapshot", reap.lsof_snapshot,
                 lambda v: v is not None and pid in lt._holders(v, os.getcwd()))):
            try:
                got = read()
            except Exception as e:  # noqa: BLE001 - any refusal here is the defect
                fail(f"{name} on an lsof that writes f only when asked: {type(e).__name__}: {e}")
                continue
            if not ok(got):
                fail(f"{name} on an lsof that writes f only when asked: {str(got)[:200]!r}")
    finally:
        lt.LSOF = saved


def without_pid_checks_the_text_first():
    """`_without_pid` checks the whole text by the shared rule before it drops the spared pid's
    record, so garbage inside that record still fails the reader (`_holders`), never hides.
    Control: a valid listing loses only the spared record."""
    data = os.path.join(BOX, "spare-data")
    text = f"p4242\nf3\njunk\np11\nf3\nn{data}/w.log\n"
    got = _raises(lambda: lt._holders(lt._without_pid(text, 4242), data))
    if not isinstance(got, lt.LaneTestError):
        fail(f"garbage in the spared record was not seen: {got!r}, want a LaneTestError")
    good = f"p4242\nf3\nn{data}/a.log\np11\nf3\nn{data}/w.log\n"
    try:
        held = lt._holders(lt._without_pid(good, 4242), data)
    except lt.LaneTestError as e:
        held = f"raised {e}"
    if held != {11}:
        fail(f"control: a valid listing sparing 4242 did not read {{11}}: {held}")


def orphan_pass_keeps_an_orphan_whose_lease_answer_is_not_a_record():
    """An orphan whose lease check answers exit 0 with something that is not its own `-Fn`
    record is kept and named as a failed read, never ended. Control: the same orphan with the
    real lsof holds no lease and is ended."""
    for kind in ("garbage", "t-style-pid", "other-pid-record", "lease-line-garbage-first",
                 "not-utf8"):
        job = "fnbad" + kind.replace("-", "")[:8]
        root = new_root(job)
        lt.ensure(job, root)
        queued(root)
        orphan = orphaned(lane_bundle(root, job))
        saved = lt.LSOF
        lt.LSOF = fake_lsof(f"orph-{kind}", FN_ANSWERS[kind][0], only_pid=orphan)
        try:
            rep = lt.release(job, root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True)
        finally:
            lt.LSOF = saved
        time.sleep(0.3)
        still = alive(orphan)
        if still:
            os.kill(orphan, 9)
        if not still:
            fail(f"orphan pass {kind}: the orphan whose lease read failed was ENDED: "
                 f"{rep['leftovers']}")
        elif not any(str(orphan) in str(f) for f in rep["leftovers"]["failed"]):
            fail(f"orphan pass {kind}: the failed lease read is not named as failed: "
                 f"{rep['leftovers']}")
    job = "fnbadcontrol"
    root = new_root(job)
    lt.ensure(job, root)
    queued(root)
    orphan = orphaned(lane_bundle(root, job))
    rep = lt.release(job, root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True)
    time.sleep(0.3)
    if alive(orphan):
        os.kill(orphan, 9)
        fail(f"control: with the real lsof the orphan holding no lease was not ended: "
             f"{rep['leftovers']}")


def a_sweep_whose_lease_answer_is_not_a_record_fails():
    """A sweep over dead lanes, one of whose apps' lease check answers garbage under exit 0:
    that app is kept, the read is named on a FAILED line, and the sweep exits non-zero; every
    other dead lane's app is ended."""
    for n in (1, 3):
        name = f"fnsweep{n}"
        root = new_root(name)
        queued(root)
        repo = lane_repo()
        pids = []
        for i in range(n):
            lt.ensure(f"{name}-d{i}", root)
            pids.append(orphaned(lane_bundle(root, f"{name}-d{i}")))
        saved = lt.LSOF
        lt.LSOF = fake_lsof(f"sweep-{n}", FN_ANSWERS["garbage"][0], only_pid=pids[0])
        lt.SIM_RUNNER = FakeSim([])
        env = dict(os.environ, **{reap.IDLE_VAR: "0"})
        try:
            rep = reap.sweep(root=root, repo=repo, env=env, now=4e9, lsof=lsof_now,
                             registry=os.path.join(root, "none.json"), session_scratch=None)
        finally:
            lt.LSOF = saved
            lt.SIM_RUNNER = None
        time.sleep(0.3)
        living = [alive(p) for p in pids]
        for p, a in zip(pids, living):
            if a:
                os.kill(p, 9)
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            code = reap._print_sweep(rep)
        out = buf.getvalue()
        if not living[0]:
            fail(f"sweep n={n}: the app whose lease read failed was ENDED: {out}")
        if any(living[1:]):
            fail(f"sweep n={n}: clean dead lanes' apps not ended: {living}: {out}")
        if code == 0:
            fail(f"sweep n={n}: a sweep with a failed lease read exits 0: {out}")
        if not any(line.startswith("FAILED") and str(pids[0]) in line
                   for line in out.splitlines()):
            fail(f"sweep n={n}: the failed lease read is not on a FAILED line: {out}")


def orphan_pass_never_follows_a_symlinked_plist():
    """A bundle whose Info.plist is a link is not read through it, and is not a test app."""
    root = new_root("link")
    lt.ensure("link", root)
    queued(root)
    app = os.path.join(root, reap.LANE_PREFIX + "link" + reap.TAURI, "debug", "bundle", "macos",
                       "Hylla Test link.app")
    os.makedirs(os.path.join(app, "Contents"), exist_ok=True)
    real = os.path.join(BOX, "link-real.plist")
    with open(real, "wb") as fh:
        plistlib.dump({"CFBundleIdentifier": "app.hylla.test.slot0"}, fh)
    os.symlink(real, os.path.join(app, "Contents", "Info.plist"))
    orphan = orphaned(compiled_sleeper(os.path.join(app, "Contents", "MacOS", "Hylla Test link")))
    rep = lt.release("link", root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True)
    if not alive(orphan):
        fail(f"the orphan pass read a symlinked Info.plist and ended its app: {rep}")
    else:
        os.kill(orphan, 9)


def an_old_suffix_named_run_counts_as_live():
    """A live run stored under an older runner's name `<job>-rel` builds into the job's own `-rel`
    dir, so while it lives the job's orphan pass leaves that dir's apps alone."""
    root = new_root("alias")
    lt.ensure("alias", root)
    lanes = queued(root)
    orphan = orphaned(lane_bundle(root, "alias", suffix="-rel"))
    lease = lanes.queue_slot(root, 1)
    try:
        with lanes.queue_state(root) as state:
            state["holders"] = [{"pid": os.getpid(), "identity": list(lt.identity(os.getpid())),
                                 "job": "alias-rel", "token": "live", "slot": 1}]
        rep = lt.release("alias", root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True)
    finally:
        lease.close()
        with lanes.queue_state(root) as state:
            state["holders"] = []
    if not alive(orphan):
        fail(f"the orphan pass ended an app of a live run stored as alias-rel: {rep}")
    else:
        os.kill(orphan, 9)


def queue_wait_survives_a_slow_ps():
    """The run queue prunes its waiters under its lock while runs wait: a `ps` that times out
    keeps the waiter for the next look, never ends the wait."""
    root = new_root("slowps")
    lanes = queued(root)
    state = {"holders": [], "waiters": [{"pid": os.getpid(), "identity": ["s", "e"],
                                          "job": "slowps", "token": "t"}]}
    saved = lt.identity

    def slow(pid):
        raise lt.PsTimeout(f"fixture: ps of {pid} timed out")

    lt.identity = slow
    try:
        err = _raises(lambda: lanes.queue_prune(state, root))
    finally:
        lt.identity = saved
    if err is not None or len(state["waiters"]) != 1:
        fail(f"a slow ps ended the queue's wait or dropped its waiter: {err!r} {state}")


class SignalLog:
    """`os` for lanetest that logs each signal it sends, as ("term", pid), in `events`."""

    def __init__(self, events):
        self.events = events

    def kill(self, pid, sig):
        if sig:
            self.events.append(("term", pid))
        return os.kill(pid, sig)

    def __getattr__(self, name):
        return getattr(os, name)


def build_debug(root, job):
    return os.path.join(root, reap.LANE_PREFIX + job + reap.TAURI, "debug")


def ps_times_out_in_the_grace():
    """A `ps` that times out on every read in the grace after the TERMs never loses a signalled
    leftover: each is named in the report, and the pass returns its report, never raising it."""
    root = new_root("gracets")
    queued(root)
    debug = build_debug(root, "gt")
    exes = [bundle_app(debug, f"o{i}", f"app.hylla.test.slot{70 + i}") for i in range(2)]
    pids = [orphaned(exe) for exe in exes]
    events, real = [], lt.identity

    def identity(pid):
        if sum(1 for e in events if e[0] == "term") >= 2:
            raise lt.PsTimeout(f"fixture: ps of {pid} timed out")
        return real(pid)

    saved = lt.identity, lt.os
    lt.identity, lt.os = identity, SignalLog(events)
    try:
        rep, err = lt.release("gt", root, sim_runner=FakeSim([]), lsof=lsof_now,
                                leftovers=True), None
    except Exception as e:  # noqa: BLE001 - a raise is the failure under test
        rep, err = None, e
    finally:
        lt.identity, lt.os = saved
    for pid in pids:
        if alive(pid):
            os.kill(pid, 9)
    if err is not None:
        return fail(f"a ps timing out in the grace raised out of the release: {err!r} {events}")
    if [e for e in events if e[0] == "term"] != [("term", p) for p in pids]:
        return fail(f"control: the two orphans were not each signalled once: {events}")
    failed = rep["leftovers"]["failed"]
    for pid in pids:
        if not any(f"pid {pid}" in label and "not read" in why for label, why in failed):
            fail(f"signalled pid {pid}, its end unread in the grace, is not said: {rep['leftovers']}")


def unread_run_is_live():
    """A run holding a slot is alive, but `ps` times out reading it: it is taken as live, said,
    and what holds its slot from the job's build dir, that live run's own process, is never
    signalled."""
    root = new_root("unreadrun")
    lanes = queued(root)
    wrapper = subprocess.Popen(["/bin/sleep", "300"], start_new_session=True)
    spawned.append(wrapper.pid)
    exe = compiled_sleeper(os.path.join(build_debug(root, "ul"), "hylla-sessions"))
    lease = lanes.queue_slot(root, 0)
    try:
        child = subprocess.Popen([exe], pass_fds=(lease.fileno(),), start_new_session=True,
                                 cwd=BOX, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                 stderr=subprocess.DEVNULL)
    finally:
        lease.close()
    spawned.append(child.pid)
    with lanes.queue_state(root) as state:
        state["holders"] = [{"pid": wrapper.pid, "identity": list(lt.identity(wrapper.pid)),
                             "job": "ul", "token": "live", "slot": 0}]
    events, real = [], lt.identity

    def identity(pid):
        if pid == wrapper.pid:
            raise lt.PsTimeout(f"fixture: ps of {pid} timed out")
        return real(pid)

    saved = lt.identity, lt.os
    lt.identity, lt.os = identity, SignalLog(events)
    try:
        rep = lanes.end_dead_runs_leftovers("ul", root, lambda _: None)
    finally:
        lt.identity, lt.os = saved
        with lanes.queue_state(root) as state:
            state["holders"] = []
    ended = not alive(child.pid)
    for pid in (child.pid, wrapper.pid):
        if alive(pid):
            os.kill(pid, 9)
    if events or ended:
        fail(f"a run ps could not read was taken as ended; its own process was signalled: "
             f"{events} {rep}")
    if not rep["live"] or not any("taken as live" in why for _, why in rep["failed"]):
        fail(f"a run ps could not read is not said to be taken as live: {rep}")


def a_target_not_signalled_is_said():
    """A target `_term_all` does not signal because it is no longer the process judged (another
    start time on its pid, or gone by the signal) is named in the report, never dropped."""
    root = new_root("termsaid")
    pid = orphaned(compiled_sleeper(os.path.join(build_debug(root, "ts"), "x")))
    real = lt.identity(pid)
    events, saved = [], lt.os
    report = {"killed": [], "kept": [], "failed": []}
    lt.os = SignalLog(events)
    try:
        sent = lt._term_all([(pid, ("Thu Jan  1 00:00:00 1970", real[1]), f"pid {pid} (moved)")],
                            report)
    finally:
        lt.os = saved
    if events or sent or not alive(pid):
        fail(f"a target whose identity changed was signalled: {events} {report}")
    elif not any(label == f"pid {pid} (moved)" and "not signalled" in why
                 for label, why in report["failed"]):
        fail(f"a target whose identity changed is dropped from the report: {report}")

    class Gone:
        def kill(self, p, sig):
            raise ProcessLookupError(p)

        def __getattr__(self, name):
            return getattr(os, name)

    report = {"killed": [], "kept": [], "failed": []}
    lt.os = Gone()
    try:
        sent = lt._term_all([(pid, real, f"pid {pid} (gone)")], report)
    finally:
        lt.os = saved
    if sent or not any(label == f"pid {pid} (gone)" and "not signalled" in why
                       for label, why in report["failed"]):
        fail(f"a target gone by its signal is dropped from the report: {sent} {report}")
    # A release's report has `gone`: an ended target is said there, never as a failure that
    # would keep the test dir.
    report = {"killed": [], "gone": [], "kept": [], "failed": []}
    lt.os = SignalLog(events)
    try:
        lt._term_all([(pid, ("Thu Jan  1 00:00:00 1970", real[1]), f"pid {pid} (moved)")], report)
    finally:
        lt.os = saved
    if report["gone"] != [f"pid {pid} (moved)"] or report["failed"] or events:
        fail(f"a release's ended target is not said as gone: {events} {report}")
    os.kill(pid, 9)


def own_wrapper_orphan_is_reported_not_ended():
    """A `focus.py open-binary` wrapper launched from the job's own build dir, its records gone,
    is left running: whose launch a wrapper is cannot be proven from the job alone. The pass
    names it in the release on its own line, saying it was not ended and why."""
    import focus
    root = new_root("ownwrap")
    queued(root)
    app = focus.wrap_binary(compiled_sleeper(os.path.join(build_debug(root, "ow"), "hylla-app")),
                            "app.hylla.test.slot92")
    pid = orphaned(os.path.join(app, "Contents", "MacOS", "hylla-app"))
    rep = lt.release("ow", root, sim_runner=FakeSim([]), lsof=lsof_now, leftovers=True)
    time.sleep(0.2)
    still = alive(pid)
    if still:
        os.kill(pid, 9)
    if not still:
        return fail(f"the job's own open-binary wrapper orphan was ended: {rep['leftovers']}")
    lines = [line for line in lt.format_release(rep).splitlines() if f"pid {pid} " in line]
    if not any(line.startswith("left over: kept ") and "not ended" in line
               and "cannot be proven" in line for line in lines):
        fail(f"the wrapper orphan left running is not named as not ended, with why: {lines} "
             f"{rep['leftovers']}")


def a_library_release_never_runs_the_leftover_pass():
    """The leftover and orphan pass holds the run queue's lock and ends processes, so a library
    call never reaches it: neither a plain release nor the shape lanes_declare_test's real-root
    tier calls. The `release` command does (control)."""
    root = new_root("optin")
    lt.ensure("optin", root)
    lanes = queued(root)
    calls, real = [], lanes.end_dead_runs_leftovers

    def spy(*args, **kwargs):
        calls.append(kwargs.get("orphans"))
        return real(*args, **kwargs)

    lanes.end_dead_runs_leftovers = spy
    lt.SIM_RUNNER = FakeSim([])
    code = None
    try:
        lt.release("optin", root, sim_runner=FakeSim([]), lsof=lsof_now)
        lt.ensure("optin", root)
        lt.release("optin", root, sims=False)
        library = list(calls)
        lt.ensure("optin", root)
        with contextlib.redirect_stdout(io.StringIO()):
            code = lt.main(["release", "optin"])
    finally:
        lanes.end_dead_runs_leftovers = real
        lt.SIM_RUNNER = None
    if library:
        fail(f"a library release ran the leftover pass {len(library)} time(s): {library}")
    if len(calls) - len(library) != 1:
        fail(f"control: `lanetest.py release` did not run the leftover pass: {calls} (exit {code})")


RELEASE_COMMAND = re.compile(r"\b(lanes|lanetest)\.py\b.*\brelease\b")


def leftover_pass_asks(name, tree):
    """Each place in the parsed suite `tree` that asks, or may ask, a release for the leftover
    pass, as one message each; [] when none does."""
    import ast
    found = []
    for node in ast.walk(tree):
        # A command release (`lanes.py release`, `lanetest.py release`) asks for the pass by
        # default, so the word as its own argv item, or in a command line, may start one.
        if isinstance(node, ast.Constant) and isinstance(node.value, str) \
                and (node.value == "release" or RELEASE_COMMAND.search(node.value)):
            found.append(f"{name}:{node.lineno} names a command release ({node.value[:80]!r}), "
                         "which asks for the leftover pass")
    for call in (n for n in ast.walk(tree) if isinstance(n, ast.Call)):
        callee = ast.unparse(call.func)
        for kw in call.keywords:
            if kw.arg == "leftovers" and not (isinstance(kw.value, ast.Constant)
                                              and kw.value.value is False):
                found.append(f"{name}:{call.lineno} {callee} asks for the leftover pass: "
                             f"leftovers={ast.unparse(kw.value)}")
            elif kw.arg is None and callee.endswith("release"):
                found.append(f"{name}:{call.lineno} {callee} passes **{ast.unparse(kw.value)}, "
                             "which may ask for the leftover pass")
        # A starred tuple or list literal is counted as its items; any other starred value
        # may be long enough to reach `leftovers`, so it fails.
        positional = 0
        for arg in call.args:
            literal = isinstance(arg, ast.Starred) and isinstance(arg.value, (ast.Tuple, ast.List)) \
                and not any(isinstance(e, ast.Starred) for e in arg.value.elts)
            if isinstance(arg, ast.Starred) and not literal and callee.endswith("release"):
                found.append(f"{name}:{call.lineno} {callee} passes *{ast.unparse(arg.value)}, "
                             "which may ask for the leftover pass")
            positional += len(arg.value.elts) if literal else 1
        if callee == "lanetest.release" and positional > 8:
            found.append(f"{name}:{call.lineno} lanetest.release passes leftovers by position")
    return found


def the_real_tier_never_asks_for_the_leftover_pass():
    """lanes_declare_test's real tier releases its holder on the real scratch root
    (`real_desktops`), and lanes_pair_test reaches that tier only through it. Neither file may ask
    a release for the leftover pass: it holds the real run queue's lock and ends processes no
    record names. Read from the suites' source, as the tier runs only beside a real build."""
    import ast
    here = os.path.dirname(os.path.abspath(__file__))
    trees = {}
    for name in ("lanes_declare_test.py", "lanes_pair_test.py"):
        with open(os.path.join(here, name), encoding="utf-8") as fh:
            trees[name] = ast.parse(fh.read(), name)
        for found in leftover_pass_asks(name, trees[name]):
            fail(found)
    # Controls: the guard itself finds each way in, so a weaker guard fails here, not only on a
    # mutated copy of the suites. Each source is parsed only, never run.
    asks = {
        "a 9-item starred tuple": "lanetest.release(*('j', r, 1, 2, 3, 4, 5, 6, True))\n",
        "a starred name": "lanetest.release('j', r, *args)\n",
        "a starred call": "lanetest.release(*parts())\n",
        "leftovers=True": "lanetest.release('j', r, leftovers=True)\n",
        "a ** mapping": "lanetest.release('j', r, **kw)\n",
        "a command release argv": "subprocess.run([sys.executable, LANES, 'release', job])\n",
        "a command release line": "subprocess.run('python3 -B lanes.py release x', shell=True)\n",
    }
    for what, source in asks.items():
        if not leftover_pass_asks("control", ast.parse(source)):
            fail(f"control: the leftover-pass guard passes {what}: {source.strip()}")
    for source in ("lanetest.release('j', r, *('a', 'b'))\n",
                   "lanetest.release('j', r, sims=False, leftovers=False)\n"):
        found = leftover_pass_asks("control", ast.parse(source))
        if found:
            fail(f"control: the leftover-pass guard refuses a safe call {source.strip()}: {found}")
    # Controls: the calls this pins are where the tier makes them.
    def calls(tree, callee):
        return any(isinstance(n, ast.Call) and ast.unparse(n.func) == callee
                   for n in ast.walk(tree))
    tier = next((f for f in ast.walk(trees["lanes_declare_test.py"])
                 if isinstance(f, ast.FunctionDef) and f.name == "real_desktops"), None)
    if tier is None or not calls(tier, "lanetest.release"):
        fail("control: lanes_declare_test's real_desktops no longer calls lanetest.release")
    if not calls(trees["lanes_pair_test.py"], "dt.real_desktops"):
        fail("control: lanes_pair_test no longer reaches the tier through dt.real_desktops")


def only_the_commands_ask_for_the_leftover_pass():
    """Each command that releases a job asks for the leftover pass: `lanes.py release`,
    `lanetest.py release` (the owner hook's), land's release of a reaped lane's runtime, and the
    owner watch. A library `focus.job_stop` does not."""
    import focus
    import land
    import lanes
    from pathlib import Path
    root = new_root("asks")
    seen = []

    def spy(job, root=None, **kw):
        seen.append(kw.get("leftovers", False))
        return {"killed": [], "gone": [], "sims": [], "deleted": [], "kept": [], "failed": [],
                "notes": [], "leftovers": {"killed": [], "kept": [], "failed": [], "notes": []}}

    watched = []

    def watch(app, owner, job=None, root=None, **kw):
        watched.append(kw.get("leftovers", False))
        return 0

    saved = lt.release, focus.quit_with_owner_cli
    lt.release, focus.quit_with_owner_cli = spy, watch
    asked = {}
    try:
        with contextlib.redirect_stdout(io.StringIO()):
            for name, call in (
                    ("lanes.py release", lambda: lanes.main(["release", "asks"])),
                    ("lanetest.py release", lambda: lt.main(["release", "asks"])),
                    ("land", lambda: land.release_test_runtime("asks", Path(root))),
                    ("focus.job_stop with leftovers", lambda: focus.job_stop(
                        "asks", root, leftovers=True)(1, None)),
                    ("focus.job_stop", lambda: focus.job_stop("asks", root)(1, None))):
                seen.clear()
                try:
                    call()
                except Exception as e:  # noqa: BLE001 - a refused call is a failure here
                    asked[name] = f"{type(e).__name__}: {e}"
                    continue
                asked[name] = seen[:]
            focus.main(["quit-with-owner", "--app", "1", "--owner", "2", "--job", "asks",
                        "--root", root])
    finally:
        lt.release, focus.quit_with_owner_cli = saved
    want = {"lanes.py release": [True], "lanetest.py release": [True], "land": [True],
            "focus.job_stop with leftovers": [True], "focus.job_stop": [False]}
    if asked != want:
        fail(f"which release asks for the leftover pass: {asked}, want {want}")
    if watched != [True]:
        fail(f"the owner watch command does not ask for the leftover pass: {watched}")


def a_refused_foreign_claim_stops_the_orphan_pass():
    """A pid another job's test dir records marks a launch that may be that job's. A foreign test
    dir the pass refuses (its marker names someone else) may record one too, so it stops the
    orphan pass, loud, as an unreadable one does: ending another job's process is the risk."""
    root = new_root("refclaim")
    lanes = queued(root)
    orphan = orphaned(lane_bundle(root, "rc"))
    other, _ = lt.ensure("rc-other", root)
    with open(os.path.join(other, lt.PIDS), "w", encoding="utf-8") as fh:
        json.dump([{"pid": orphan, "start": "s", "comm": "c", "role": "app"}], fh)
    with open(os.path.join(other, lt.MARKER), "w", encoding="utf-8") as fh:
        fh.write("someone-else\n")
    rep = lanes.end_dead_runs_leftovers("rc", root, lambda _: None, orphans=True)
    time.sleep(0.2)
    still = alive(orphan)
    if still:
        os.kill(orphan, 9)
    if not still:
        return fail(f"an orphan a refused foreign test dir records was ended: {rep}")
    if not any(other in why for _, why in rep["failed"]):
        fail(f"the refused foreign test dir that stopped the pass is not said: {rep}")


def a_foreign_dir_with_no_job_name_stops_the_orphan_pass():
    """A dir named like a test dir but for no valid job name (`hylla-lanetest-Bad_Name`) may
    record a pid too: it stops the orphan pass, loud, as a refused one does. A loose
    `<prefix><name>.log` file can record nothing, so it does not (control: that pass ends the
    orphan)."""
    root = new_root("noname")
    lanes = queued(root)
    orphan = orphaned(lane_bundle(root, "nn"))
    loose = os.path.join(root, lt.TESTDIR_PREFIX + "nn-other-gate.log")
    with open(loose, "w", encoding="utf-8") as fh:
        fh.write("log\n")
    odd = os.path.join(root, lt.TESTDIR_PREFIX + "Bad_Name")
    os.makedirs(odd)
    with open(os.path.join(odd, lt.PIDS), "w", encoding="utf-8") as fh:
        json.dump([{"pid": orphan, "start": "s", "comm": "c", "role": "app"}], fh)
    rep = lanes.end_dead_runs_leftovers("nn", root, lambda _: None, orphans=True)
    time.sleep(0.2)
    still = alive(orphan)
    if not still:
        return fail(f"an orphan a foreign dir with no job name records was ended: {rep}")
    if not any(odd in why for _, why in rep["failed"]):
        fail(f"the foreign dir with no job name that stopped the pass is not said: {rep}")
    os.rename(odd, os.path.join(BOX, f"moved-{os.path.basename(root)}-Bad_Name"))
    rep = lanes.end_dead_runs_leftovers("nn", root, lambda _: None, orphans=True)
    time.sleep(0.2)
    if alive(orphan):
        os.kill(orphan, 9)
        fail(f"control: with only a loose log left, the pass did not end the orphan: {rep}")


def a_sweep_whose_leftover_pass_fails_exits_non_zero():
    """The sweep is the backstop for a killed job. When a dead lane's leftover pass fails (here a
    refused foreign claim stops it), the sweep still releases the dead lane's dir, but the failure
    is named on a FAILED line and the sweep's exit is non-zero, never a note under exit 0."""
    root = new_root("sweepfail")
    repo = lane_repo("sf-other")
    queued(root)
    lt.ensure("sf-dead", root)
    orphan = orphaned(lane_bundle(root, "sf-dead"))
    other, _ = lt.ensure("sf-other", root)
    with open(os.path.join(other, lt.PIDS), "w", encoding="utf-8") as fh:
        json.dump([{"pid": orphan, "start": "s", "comm": "c", "role": "app"}], fh)
    with open(os.path.join(other, lt.MARKER), "w", encoding="utf-8") as fh:
        fh.write("someone-else\n")
    env = dict(os.environ, **{reap.IDLE_VAR: "0"})
    lt.SIM_RUNNER = FakeSim([])
    try:
        rep = reap.sweep(root=root, repo=repo, env=env, now=4e9, lsof=lsof_now,
                         registry=os.path.join(root, "none.json"), session_scratch=None)
    finally:
        lt.SIM_RUNNER = None
    time.sleep(0.2)
    still = alive(orphan)
    if still:
        os.kill(orphan, 9)
    if not still:
        return fail(f"control: the refused claim did not keep the orphan: {rep['notes']}")
    if rep["failed"]:
        return fail(f"control: the sweep failed elsewhere, so its exit proves nothing: {rep['failed']}")
    if os.path.lexists(lt.testdir("sf-dead", root)):
        fail(f"the failed leftover pass stopped the rest of the sweep: {rep['kept']}")
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        code = reap._print_sweep(rep)
    out = buf.getvalue()
    if code == 0:
        fail(f"a sweep whose leftover pass failed exits 0: {out}")
    if not any(line.startswith("FAILED leftover pass") and other in line
               for line in out.splitlines()):
        fail(f"the failed leftover pass is not named on a FAILED line: {out}")


def a_bundle_named_for_a_live_job_is_kept():
    """A bundle whose identifier is the per-job form `app.hylla.test.<job>` is that job's launch.
    While that job's test dir lives, the pass keeps it and names it; one named for a job with no
    test dir is still ended (control)."""
    root = new_root("perjob")
    lanes = queued(root)
    lt.ensure("pj-live", root)
    exes = (lane_bundle(root, "pj", ident="app.hylla.test.pj-live"),
            lane_bundle(root, "pj", ident="app.hylla.test.pj-gone", suffix="-rel"))
    kept, ended = (orphaned(exe) for exe in exes)
    rep = lanes.end_dead_runs_leftovers("pj", root, lambda _: None, orphans=True)
    time.sleep(0.2)
    alive_kept, alive_ended = alive(kept), alive(ended)
    for pid in (kept, ended):
        if alive(pid):
            os.kill(pid, 9)
    if not alive_kept:
        fail(f"a bundle named for live job pj-live was ended: {rep}")
    elif not any(label.startswith(f"pid {kept} ") and "pj-live" in why
                 for label, why in rep["kept"]):
        fail(f"the bundle kept for live job pj-live is not named with why: {rep}")
    if alive_ended:
        fail(f"control: a bundle named for a job with no test dir was not ended: {rep}")


def identity_is_bounded():
    """`identity` runs under the queue's lock, so a `ps` that hangs fails loud within its bound
    rather than holding every run."""
    hang = os.path.join(BOX, "hanging-ps")
    with open(hang, "w", encoding="utf-8") as fh:
        fh.write("#!/bin/sh\nexec /bin/sleep 5\n")
    os.chmod(hang, 0o755)
    saved = lt.PS, getattr(lt, "PS_TIMEOUT_S", None)
    lt.PS, lt.PS_TIMEOUT_S = hang, 0.3
    start = time.monotonic()
    try:
        err = _raises(lambda: lt.identity(os.getpid()))
    finally:
        lt.PS, lt.PS_TIMEOUT_S = saved
    took = time.monotonic() - start
    if not isinstance(err, lt.LaneTestError) or took > 3:
        fail(f"identity under a hanging ps gave {err!r} after {took:.1f}s")


def daemon(exe, holding=None):
    """`exe` detached as the sessions daemon is: its own session, cwd elsewhere, never recorded,
    and (with `holding`) a log open inside that dir."""
    out = open(os.path.join(holding, "sessions-daemon.log"), "ab") if holding else None
    try:
        p = subprocess.Popen([exe], cwd=BOX, stdin=subprocess.DEVNULL,
                             stdout=out or subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                             start_new_session=True)
    finally:
        if out:
            out.close()
    spawned.append(p.pid)
    return p.pid


def unrecorded_daemon_stopped():
    """The lane app's own daemon, which nothing recorded, is stopped and the dir goes; a process
    is ours only by BOTH its executable's build dir and the test dir it holds."""
    root = new_root("stray")
    app = sleeper("stray", root)
    _, data = lt.ensure("stray", root)
    mine = daemon(lane_binary(root, "stray"), data)
    idle = daemon(lane_binary(root, "stray"))
    sibling = daemon(lane_binary(root, "stray2"), data)
    time.sleep(0.3)
    text = lsof_now()
    # The recorded app holds its own log there too.
    if lt._holders(text, lt.testdir("stray", root)) != {app, mine, sibling}:
        return fail(f"control: lsof does not show exactly the holders of the test dir: "
                    f"{lt._holders(text, lt.testdir('stray', root))} vs {app}, {mine}, {sibling}")
    dry = lt.release("stray", root, dry_run=True, sim_runner=FakeSim([]), lsof=lsof_now)
    if not all(alive(p) for p in (app, mine)) or not any("unrecorded" in k for k in dry["killed"]):
        fail(f"a dry run stopped something, or did not name the unrecorded daemon: {dry}")
    rep = lt.release("stray", root, sim_runner=FakeSim([]), lsof=lsof_now)
    time.sleep(0.2)
    if alive(app) or alive(mine):
        fail(f"release left the lane's app or its unrecorded daemon running: {rep}")
    if not alive(idle):
        fail("release stopped a lane binary that holds nothing in the test dir")
    if not alive(sibling):
        fail("release stopped ANOTHER lane's binary because it held this lane's test dir")
    if not os.path.isdir(data):
        fail("release deleted a test dir another lane's process still holds")
    os.kill(sibling, 9)
    time.sleep(0.3)
    rep = lt.release("stray", root, sim_runner=FakeSim([]), lsof=lsof_now)
    if os.path.lexists(lt.testdir("stray", root)):
        fail(f"release kept the test dir once its daemon was stopped: {rep}")

    # The developer's Dev app runs from the protected build dir: never signalled, whatever it holds.
    _, dev_data = lt.ensure("dev-phone", root)
    dev = daemon(lane_binary(root, "dev-phone"), dev_data)
    time.sleep(0.3)
    rep = lt.release("dev-phone", root, sim_runner=FakeSim([]), lsof=lsof_now)
    if not alive(dev) or not os.path.isdir(dev_data):
        fail(f"release signalled a process running from the protected Dev build dir: {rep}")

    listing = (f"p10\nfcwd\nn/elsewhere\np11\nf3\nn{data}/x.log\np12\nf3\nn{data}-other/x\n"
               f"p13\nfcwd\nn{data}\n")
    if lt._holders(listing, data) != {11, 13}:
        fail(f"_holders read {lt._holders(listing, data)} from a listing holding 11 and 13")


def library_state_cleared():
    """The OS state a lane app wrote under its identifier goes; stable and dev state never does."""
    root = new_root("lib")
    mine, stable, dev = "app.hylla.test.lib", "app.hylla", "app.hylla.dev"
    for ident in (mine, stable, dev):
        for d in lt.LIBRARY_DIRS:
            os.makedirs(os.path.join(lt.LIBRARY, d, ident), exist_ok=True)
        os.makedirs(os.path.join(lt.LIBRARY, "Preferences"), exist_ok=True)
        open(os.path.join(lt.LIBRARY, "Preferences", ident + ".plist"), "w").close()
    lt.record_identifier("lib", mine, root)
    try:
        lt.record_identifier("evil", dev, root)
        fail("record_identifier accepted the dev app's identifier")
    except lt.LaneTestError:
        pass
    # A tampered record naming the dev identifier must still be refused at release.
    path, _ = lt.ensure("evil", root)
    with open(os.path.join(path, lt.IDENTIFIERS), "w") as fh:
        json.dump([dev, stable], fh)
    for job in ("lib", "evil"):
        lt.release(job, root, sim_runner=FakeSim([]), lsof=lsof_now)
    left = [d for d in lt.LIBRARY_DIRS if os.path.lexists(os.path.join(lt.LIBRARY, d, mine))]
    if left or os.path.lexists(os.path.join(lt.LIBRARY, "Preferences", mine + ".plist")):
        fail(f"release left the lane app's OS state: {left}")
    for ident in (stable, dev):
        if not all(os.path.isdir(os.path.join(lt.LIBRARY, d, ident)) for d in lt.LIBRARY_DIRS) or \
                not os.path.isfile(os.path.join(lt.LIBRARY, "Preferences", ident + ".plist")):
            fail(f"release deleted OS state of {ident}, which is not a lane test app")


def user_dir_state_cleared():
    """What a lane app's WebKit and Metal wrote under its identifier in the per-user temp and cache
    dirs goes with the lane; another identifier's there, recorded by nobody, stays."""
    root = new_root("tmpstate")
    temp, cache = os.path.join(BOX, "user-T"), os.path.join(BOX, "user-C")
    saved = lt.USER_DIRS
    lt.USER_DIRS = [temp, cache]
    try:
        mine, dotted, other = ("app.hylla.test.slot7", "app.hylla.test.slot7.extra",
                               "app.hylla.test.slot8")
        for d in (temp, cache):
            for ident in (mine, dotted, other, "app.hylla", "app.hylla.dev"):
                os.makedirs(os.path.join(d, ident, "WebKit"), exist_ok=True)
        lt.record_identifier("tmpstate", mine, root)
        lt.record_identifier("tmpstate", dotted, root)
        rep = lt.release("tmpstate", root, sim_runner=FakeSim([]), lsof=lsof_now)
        for d in (temp, cache):
            for ident in (mine, dotted):
                if os.path.lexists(os.path.join(d, ident)):
                    fail(f"release left {ident}'s state in {d}: {rep}")
            for ident in (other, "app.hylla", "app.hylla.dev"):
                if not os.path.isdir(os.path.join(d, ident, "WebKit")):
                    fail(f"release deleted {ident}'s state in {d}, which it never recorded")
        for d in (temp, cache):
            if os.path.join(d, mine) not in rep["deleted"]:
                fail(f"release did not report deleting {os.path.join(d, mine)}: {rep}")
    finally:
        lt.USER_DIRS = saved


def user_dirs_follow_only_the_real_library():
    """A suite that points LIBRARY into its box and sets no USER_DIRS reaches no per-user dir."""
    saved = lt.USER_DIRS
    lt.USER_DIRS = None
    try:
        if lt.LIBRARY == lt.HOME_LIBRARY:
            return fail("control: this suite's LIBRARY is the real one")
        if lt.user_dirs():
            fail(f"with LIBRARY redirected, user_dirs() named {lt.user_dirs()}")
        lt.LIBRARY = lt.HOME_LIBRARY
        try:
            got = lt.user_dirs()
        finally:
            lt.LIBRARY = os.path.join(BOX, "Library")
        if sys.platform == "darwin":
            tmp = os.path.realpath(subprocess.run(["getconf", "DARWIN_USER_TEMP_DIR"],
                                                  capture_output=True, text=True).stdout.strip())
            if len(got) != 2 or os.path.realpath(got[0]) != tmp:
                fail(f"beside the real LIBRARY, user_dirs() named {got}, not the temp dir {tmp} "
                     "and the cache dir")
    finally:
        lt.USER_DIRS = saved


def job_names_map_one_to_one():
    """F1: only names an identifier carries verbatim; F5: no trailing newline slips through."""
    for bad in ("a.b", "a_b", "A", "A-B", "a-", "a.", "a_", "a--b", "-a", "a\n", "", "a b",
                "x" * 61, "lane-tauri"):
        if lt.valid_job(bad):
            fail(f"valid_job accepted {bad!r}, which does not map one-to-one to an identifier")
        try:
            lt.testdir(bad, BOX)
            fail(f"testdir accepted {bad!r}")
        except (lt.LaneTestError, reap.ReapError):
            pass
    for good in ("a", "a-b", "lane2", "board-ask"):
        if not lt.valid_job(good):
            fail(f"control: valid_job refused {good!r}")
    if _raises(lambda: reap._check_id("lane", "x\n")) is None:
        fail("reap accepted a lane id with a trailing newline")


def _raises(fn):
    try:
        fn()
    except Exception as e:  # noqa: BLE001
        return e
    return None


def identifiers_are_exact():
    """M5b: the prefix itself and a longer word are not test identifiers."""
    root = new_root("ids")
    for bad in ("app.hylla.test", "app.hylla.testfoo", "app.hylla.testfoo.x", "app.hylla.test.x\n",
                "app.hylla.test.A", "app.hylla", "app.hylla.dev", "app.hylla.test.", "app.hylla.test.x.",
                "app.hylla.test..x", "app.hylla.test.x/../y", "io.hylla.mobile", "io.hylla.mobile.x"):
        if _raises(lambda b=bad: lt.record_identifier("ids", b, root)) is None:
            fail(f"record_identifier accepted {bad!r}")
    for good in ("app.hylla.test.ids", "app.hylla.test.slot1.extra", "io.hylla.mobile.test.x"):
        if _raises(lambda g=good: lt.record_identifier("ids", g, root)) is not None:
            fail(f"control: record_identifier refused the test identifier {good!r}")


def unusable_pids_refused():
    """M9: pid 0 signals the caller's own group, 1 is launchd, a negative one a whole group."""
    root = new_root("pids")
    # DEAD: identity is read at record time, and a pid with nothing behind it has none to record.
    for pid in (0, 1, -5, True, "123", DEAD):
        if _raises(lambda p=pid: lt.record("pids", p, "app", root)) is None:
            fail(f"record accepted pid {pid!r}")
    if lt.records(lt.testdir("pids", root)):
        fail("a refused pid still reached pids.json")


def truly_reused_pid_survives():
    """M29 + M4b: a live stranger at a recorded pid, holding nothing in the dir, is never killed."""
    root = new_root("m29")
    # Neither process holds anything in the test dir: only the identity check can keep the stranger.
    first = subprocess.Popen(["/bin/sleep", "300"], cwd=BOX, stdout=subprocess.DEVNULL,
                             stderr=subprocess.DEVNULL)
    spawned.append(first.pid)
    time.sleep(1.2)  # lstart has one-second resolution
    stranger = subprocess.Popen(["/bin/sleep", "300"], cwd=BOX, stdout=subprocess.DEVNULL,
                                stderr=subprocess.DEVNULL)
    spawned.append(stranger.pid)
    path, _ = lt.ensure("m29", root)
    a = lt.identity(first.pid)
    s = lt.identity(stranger.pid)
    for label, rec in (("reused pid", {"pid": stranger.pid, "start": a[0], "comm": a[1]}),
                       ("executable differs", {"pid": stranger.pid, "start": s[0],
                                               "comm": "/bin/cat"})):
        with open(os.path.join(path, lt.PIDS), "w") as fh:
            json.dump([{**rec, "role": "app"}], fh)
        lt.release("m29", root, sim_runner=FakeSim([]), lsof=lsof_now)
        if not alive(stranger.pid):
            fail(f"release killed a stranger at a recorded pid ({label})")
            return
        if not os.path.isdir(path):
            fail(f"release deleted the test dir though a recorded pid was not ours ({label})")
            return


def library_symlinks_kept():
    """M7: a Library entry that is a symlink is never followed or removed."""
    root = new_root("sym")
    ident = "app.hylla.test.sym"
    lt.record_identifier("sym", ident, root)
    outside = tempfile.mkdtemp(dir=BOX, prefix="elsewhere-")
    target_file = os.path.join(outside, "prefs.plist")
    open(target_file, "w").close()
    os.makedirs(os.path.join(lt.LIBRARY, "Preferences"), exist_ok=True)
    os.makedirs(os.path.join(lt.LIBRARY, "Caches"), exist_ok=True)
    plink = os.path.join(lt.LIBRARY, "Preferences", ident + ".plist")
    dlink = os.path.join(lt.LIBRARY, "Caches", ident)
    os.symlink(target_file, plink)
    os.symlink(outside, dlink)
    rep = lt.release("sym", root, sim_runner=FakeSim([]), lsof=lsof_now)
    if not os.path.islink(plink) or not os.path.islink(dlink):
        fail("release removed a symlinked Library entry")
    if not os.path.isfile(target_file):
        fail("release followed a symlinked Library entry")
    if rep["failed"]:
        fail(f"release failed on a symlinked Library entry instead of keeping it: {rep['failed']}")


def recheck_before_rmtree():
    """M25: a dir that stops being ours between the first check and the delete is kept."""
    root = new_root("m25")
    path, _ = lt.ensure("m25", root)
    real = lt._release_library

    def swap_marker(p, report, dry_run):
        real(p, report, dry_run)
        with open(os.path.join(path, lt.MARKER), "w") as fh:
            fh.write("someone-else\n")

    lt._release_library = swap_marker
    try:
        lt.release("m25", root, sim_runner=FakeSim([]), lsof=lsof_now)
    finally:
        lt._release_library = real
    if not os.path.isdir(path):
        fail("release deleted a dir whose marker changed after the first check")


def ensure_refuses_existing():
    """M28: ensure never adopts a dir it did not mint."""
    root = new_root("m28")
    path = lt.testdir("m28", root)
    os.makedirs(path)
    with open(os.path.join(path, "work.txt"), "w") as fh:
        fh.write("someone's\n")
    if _raises(lambda: lt.ensure("m28", root)) is None:
        fail("ensure adopted an existing dir with no marker")
    if os.path.exists(os.path.join(path, lt.MARKER)):
        fail("ensure wrote its marker into a dir it did not mint")


def home_only_in_a_dir_minted_with_one():
    """A test dir minted before lane apps had a HOME of their own may hold saved folders in the
    developer's home; home_env refuses it, naming the release, and adds nothing to it."""
    root = new_root("homed")
    path, _ = lt.ensure("fresh", root)
    if not os.path.isdir(os.path.join(path, lt.HOME)):
        fail("ensure minted a test dir without its lane HOME")
    env, _ = lt.home_env("fresh", root)
    if env.get("HOME") != os.path.join(path, lt.HOME):
        fail(f"home_env did not hand a fresh job its own HOME: {env}")
    old = lt.testdir("old", root)
    os.makedirs(os.path.join(old, lt.DATA))
    with open(os.path.join(old, lt.MARKER), "w") as fh:
        fh.write("old\n")
    with open(os.path.join(old, lt.DATA, "settings.db"), "w") as fh:
        fh.write("saved spaces\n")
    err = _raises(lambda: lt.home_env("old", root))
    if not isinstance(err, lt.LaneTestError) or "lanes.py release old" not in str(err):
        fail(f"home_env did not refuse a test dir minted before lane HOMEs: {err!r}")
    if os.path.lexists(os.path.join(old, lt.HOME)):
        fail("home_env added a HOME to a test dir minted before lane HOMEs")


def keeper_needs_ttl():
    root = new_root("ttl")
    for ttl in (0, -1, None):
        try:
            lt.spawn_keeper("ttl", ttl, root)
            fail(f"spawn_keeper accepted an unbounded TTL {ttl!r}")
        except lt.LaneTestError:
            pass


def sweep_releases_only_dead_lanes():
    """The sweep releases a dead lane's test runtime and keeps a live lane's."""
    root = new_root("sweep")
    repo = tempfile.mkdtemp(dir=BOX, prefix="repo-")
    for a in (["init", "-q", "-b", "main"], ["config", "user.email", "t@t"],
              ["config", "user.name", "t"], ["commit", "-q", "--allow-empty", "-m", "x"],
              ["worktree", "add", "-q", "-b", "work/alive",
               os.path.join(BOX, os.path.basename(repo) + "-lanes", "wt-alive")]):
        subprocess.run(["git", *a], cwd=repo, check=True, capture_output=True)
    live_pid = sleeper("alive", root)
    dead_pid = sleeper("dead", root)
    recorded_dead_keeper("dead", root)
    os.makedirs(lt.testdir("ghost", root))
    with open(lt.testdir("flat", root), "w") as fh:
        fh.write("x\n")
    ghost_log = lt.testdir("ghost", root) + ".log"
    with open(ghost_log, "w") as fh:
        fh.write("verify run\n")
    lt.SIM_RUNNER = FakeSim([f"cas-sim-dead-{DEAD}", f"cas-sim-dead-{LIVE}", f"cas-sim-alive-{DEAD}",
                             f"cas-sim-ghost-{LIVE}", f"cas-sim-ghost-{DEAD}",
                             f"cas-sim-flat-{LIVE}", f"cas-sim-flat-{DEAD}", "Dev Phone"])
    try:
        env = dict(os.environ, **{reap.IDLE_VAR: "0"})
        rep = reap.sweep(root=root, repo=repo, env=env, now=4e9, lsof=lsof_now,
                         registry=os.path.join(root, "none.json"), session_scratch=None)
    finally:
        sims, lt.SIM_RUNNER = lt.SIM_RUNNER, None
    time.sleep(0.2)
    if alive(dead_pid) or os.path.lexists(lt.testdir("dead", root)):
        fail(f"sweep left a dead lane's test runtime: {rep['kept']} {rep['failed']}")
    if not alive(live_pid) or not os.path.isdir(lt.testdir("alive", root)):
        fail("sweep released a LIVE lane's test runtime")
    if sims.deleted() != [f"U-cas-sim-dead-{DEAD}"]:
        fail(f"sweep deleted simulators {sims.deleted()}, not exactly the dead lane's dead-owner one")
    if not os.path.isdir(lt.testdir("ghost", root)) or not os.path.isfile(lt.testdir("flat", root)):
        fail("sweep deleted an unmarked or plain-file hylla-lanetest-* entry")
    if not os.path.isfile(ghost_log):
        fail("sweep deleted a loose hylla-lanetest-*.log file, which may be cited evidence")
    dry = reap.sweep(root=root, repo=repo, env=env, now=4e9, lsof=lsof_now, dry_run=True,
                     registry=os.path.join(root, "none.json"), session_scratch=None)
    if not alive(live_pid) or dry["deleted"]:
        fail("a dry-run sweep changed something")

    # Each ownership layer alone. A listing that names a lane git no longer registers: only the
    # listing keeps it. A listing that missed a lane git does register: only the re-check keeps it.
    for job, listing, why in (("ghostlane", {"ghostlane"}, "the listing"),
                              ("alive", set(), "the re-check")):
        if job == "ghostlane":
            lt.ensure(job, root)
        rep = {"deleted": [], "kept": [], "failed": [], "notes": []}
        lt.SIM_RUNNER = FakeSim([])
        try:
            reap._sweep_testdir(lt.TESTDIR_PREFIX + job, os.path.realpath(root), repo, listing,
                                lsof_now, lambda p: 0, False, rep, idle_s=0)
        finally:
            lt.SIM_RUNNER = None
        if not os.path.isdir(lt.testdir(job, root)):
            fail(f"sweep released {job}'s test runtime, which only {why} said was owned")


def sweep_keeps_an_unowned_test_dir_until_idle():
    """No lane owning a job is not proof its test dir is dead: a tool's own job (the real tier's
    holder) is never a lane. Under a declared idle window the sweep keeps a freshly touched
    unowned test dir and still releases one untouched past the window."""
    root = new_root("sweepidle")
    repo = lane_repo()
    fresh, _ = lt.ensure("fresh", root)
    stale, _ = lt.ensure("stale", root)
    backdate(stale)
    env = dict(os.environ, **{reap.IDLE_VAR: "6"})
    lt.SIM_RUNNER = FakeSim([])
    try:
        rep = reap.sweep(root=root, repo=repo, env=env, lsof=lsof_now,
                         registry=os.path.join(root, "none.json"), session_scratch=None)
    finally:
        lt.SIM_RUNNER = None
    if not os.path.isdir(fresh):
        fail(f"sweep released an unowned test dir touched under {reap.IDLE_VAR}=6: "
             f"{rep['deleted']}")
    elif not any(p == fresh and reap.IDLE_VAR in why for p, why in rep["kept"]):
        fail(f"sweep kept the fresh test dir without saying it is under the idle window: "
             f"{rep['kept']}")
    if os.path.lexists(stale):
        fail(f"sweep kept an unowned test dir untouched past the window: {rep['kept']}")


def sweep_runs_the_leftover_pass_for_a_dead_lane():
    """The sweep is the backstop for a killed job, so its release of a dead lane's test runtime
    asks for the leftover pass: an app the job's build dirs left, parented to launchd, is ended.
    A library release does not ask (control: the same orphan survives one)."""
    root = new_root("sweepleft")
    repo = lane_repo()
    queued(root)
    lt.ensure("gone", root)
    orphan = orphaned(lane_bundle(root, "gone"))
    if ppid_of(orphan) != 1:
        return fail(f"control: the orphan's parent is {ppid_of(orphan)}, not launchd")
    lt.SIM_RUNNER = FakeSim([])
    try:
        lt.release("gone", root, sim_runner=FakeSim([]), lsof=lsof_now)
        time.sleep(0.2)
        if not alive(orphan):
            return fail("control: a library release ended the orphan without asking for the pass")
        lt.ensure("gone", root)
        env = dict(os.environ, **{reap.IDLE_VAR: "0"})
        rep = reap.sweep(root=root, repo=repo, env=env, now=4e9, lsof=lsof_now,
                         registry=os.path.join(root, "none.json"), session_scratch=None)
    finally:
        lt.SIM_RUNNER = None
    time.sleep(0.2)
    if alive(orphan):
        fail(f"the sweep left a dead lane's orphan running: {rep['notes']} {rep['failed']}")
    elif not any("left by dead lane gone's runs" in n for n in rep["notes"]):
        fail(f"the sweep ended the orphan without saying so: {rep['notes']}")


def lane_repo(*lanes):
    """A throwaway repository with one registered `wt-<lane>` worktree per lane."""
    repo = tempfile.mkdtemp(dir=BOX, prefix="repo-")
    for a in (["init", "-q", "-b", "main"], ["config", "user.email", "t@t"],
              ["config", "user.name", "t"], ["commit", "-q", "--allow-empty", "-m", "x"]):
        subprocess.run(["git", *a], cwd=repo, check=True, capture_output=True)
    for lane in lanes:
        subprocess.run(["git", "worktree", "add", "-q", "-b", f"work/{lane}",
                        os.path.join(BOX, os.path.basename(repo) + "-lanes", "wt-" + lane)],
                       cwd=repo, check=True, capture_output=True)
    return repo


def backdate(path, hours=48):
    t = time.time() - hours * 3600
    if os.path.isdir(path) and not os.path.islink(path):
        for d, subdirs, files in os.walk(path, topdown=False):
            for n in files + subdirs:
                os.utime(os.path.join(d, n), (t, t), follow_symlinks=False)
    os.utime(path, (t, t), follow_symlinks=False)


def sweep_unmarked_leftovers():
    """An unmarked hylla-lanetest-<job> dir or hylla-lanetest-*.log file may be evidence a card
    cites, which the sweep cannot see: once no lane owns the job it is REPORTED with size and age,
    and never deleted, however idle or unheld."""
    root = new_root("leftover")
    repo = lane_repo("alive")
    outside = tempfile.mkdtemp(dir=BOX, prefix="linked-")
    dirs, logs = {}, {}
    for job in ("ghost2", "alive-unmarked-1", "heldghost", "fresh", "Bad_Name"):
        dirs[job] = os.path.join(root, lt.TESTDIR_PREFIX + job)
        os.makedirs(os.path.join(dirs[job], "data"))
    wrong = lt.testdir("wrongmark", root)
    os.makedirs(wrong)
    with open(os.path.join(wrong, lt.MARKER), "w") as fh:
        fh.write("someone-else\n")
    linky = lt.testdir("linky", root)
    os.symlink(outside, linky)
    for stem in ("gone-x", "alive-x", "fresh-log", "heldlog"):
        logs[stem] = os.path.join(root, f"{lt.TESTDIR_PREFIX}{stem}.log")
        with open(logs[stem], "w") as fh:
            fh.write("log\n")
    squat = subprocess.Popen(["/bin/sleep", "300"], cwd=dirs["heldghost"])
    spawned.append(squat.pid)
    with open(logs["heldlog"], "ab") as out:
        writer = subprocess.Popen(["/bin/sleep", "300"], stdout=out)
    spawned.append(writer.pid)
    time.sleep(0.3)
    for p in [d for j, d in dirs.items() if j != "fresh"] + [wrong, outside] + \
            [p for s, p in logs.items() if s != "fresh-log"]:
        backdate(p)
    os.utime(linky, (time.time() - 48 * 3600,) * 2, follow_symlinks=False)
    env = dict(os.environ, **{reap.IDLE_VAR: "1"})
    lt.SIM_RUNNER = FakeSim([])
    try:
        kw = dict(root=root, repo=repo, env=env, lsof=lsof_now, session_scratch=None,
                  registry=os.path.join(root, "none.json"))
        dry = reap.sweep(dry_run=True, **kw)
        survived_dry = all(os.path.lexists(p) for p in list(dirs.values()) + list(logs.values()))
        rep = reap.sweep(**kw)
    finally:
        lt.SIM_RUNNER = None
    if not survived_dry:
        fail(f"a dry-run sweep deleted an unmarked lane test leftover: {dry['deleted']}")
    if dry["deleted"] or rep["deleted"]:
        fail(f"a sweep would delete or deleted lane test leftovers: {dry['deleted']} {rep['deleted']}")
    unowned = sorted([dirs["ghost2"], dirs["heldghost"], dirs["fresh"], logs["gone-x"],
                      logs["fresh-log"], logs["heldlog"]])
    listed = sorted(p for p, _, _ in rep.get("leftovers", []))
    if listed != unowned:
        fail(f"sweep listed leftovers {listed}, not exactly the unmarked ones no lane owns")
    if not all(size >= 0 and age is not None and age >= 0 for _, size, age in
               rep.get("leftovers", [])):
        fail(f"a leftover was listed without its size or age: {rep.get('leftovers')}")
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        reap._print_sweep(rep)
    out = buf.getvalue()
    if not all(f"NOTE unmarked lane test leftover" in out and p in out for p in unowned) \
            or any(f"deleted {p}" in out for p in unowned):
        fail(f"the printed sweep does not list each leftover as a NOTE, never a deletion: {out}")
    for label, p in (("an idle unheld unmarked dir no lane owns", dirs["ghost2"]),
                     ("an idle unheld loose log no lane owns", logs["gone-x"]),
                     ("a lane-owned unmarked dir", dirs["alive-unmarked-1"]),
                     ("a held unmarked dir", dirs["heldghost"]),
                     ("a fresh unmarked dir", dirs["fresh"]),
                     ("an unmarked dir whose name no lane mints", dirs["Bad_Name"]),
                     ("a dir marked for another job", wrong),
                     ("a lane-owned log", logs["alive-x"]), ("a fresh log", logs["fresh-log"]),
                     ("a log a process writes", logs["heldlog"])):
        if not os.path.lexists(p):
            fail(f"sweep deleted {label}: {p}")
    if not os.path.islink(linky) or not os.path.isdir(outside):
        fail("sweep removed or followed a symlinked hylla-lanetest-* entry")
    kept = dict(rep["kept"])
    if not all(p in kept for p in (dirs["alive-unmarked-1"], logs["alive-x"], dirs["Bad_Name"],
                                   wrong)):
        fail(f"sweep kept a lane-owned or foreign entry without naming why: {rep['kept']}")


def library_world(name):
    """A Library in the box holding test-app state for several jobs and the developer's own apps."""
    lib = os.path.join(BOX, name)
    lt.LIBRARY = lib
    idents = ("app.hylla.test.gone", "app.hylla.test.alive", "app.hylla.test.alive-2",
              "app.hylla.test.hasdir", "app.hylla.test.held", "app.hylla.test.selfpair",
              "app.hylla.app", "app.hylla", "app.hylla.dev", "io.hylla.mobile.test.gone",
              "io.hylla.app", "app.hylla.testgone")
    paths = {}
    for ident in idents:
        paths[ident] = []
        for d in lt.LIBRARY_DIRS:
            p = os.path.join(lib, d, ident)
            os.makedirs(p)
            with open(os.path.join(p, "state"), "w") as fh:
                fh.write("x\n")
            paths[ident].append(p)
        os.makedirs(os.path.join(lib, "Preferences"), exist_ok=True)
        plist = os.path.join(lib, "Preferences", ident + ".plist")
        open(plist, "w").close()
        saved = os.path.join(lib, "Saved Application State", ident + ".savedState")
        os.makedirs(saved)
        paths[ident] += [plist, saved]
    # A test identifier's name at a spelling macOS never uses for it there: not its state.
    misplaced = [os.path.join(lib, "Caches", "app.hylla.test.gone.plist"),
                 os.path.join(lib, "Preferences", "app.hylla.test.gone"),
                 os.path.join(lib, "Logs", "app.hylla.test.gone.savedState")]
    for p in misplaced:
        with open(p, "w") as fh:
            fh.write("not gone's state\n")
    paths["misplaced"] = misplaced
    return lib, paths


def orphans_recheck_at_delete():
    """--execute asks ownership and the test dir again at the delete: a lane or test dir that
    appears after the first check keeps the job's state."""
    saved_lib, saved_holders = lt.LIBRARY, lt._holders
    try:
        root = new_root("late")
        repo = lane_repo("alive")
        lib = os.path.join(BOX, "Library-late")
        lt.LIBRARY = lib
        state = {}
        for job in ("latedir", "latelane"):
            p = os.path.join(lib, "Caches", f"app.hylla.test.{job}")
            os.makedirs(p)
            state[job] = p

        def holders_then_claim(text, path):
            # Runs after the first ownership and test-dir checks, before the delete.
            if path == state["latedir"] and not os.path.lexists(lt.testdir("latedir", root)):
                lt.ensure("latedir", root)
            if path == state["latelane"]:
                subprocess.run(["git", "worktree", "add", "-q", "-b", "work/latelane",
                                os.path.join(BOX, os.path.basename(repo) + "-lanes", "wt-latelane")],
                               cwd=repo, capture_output=True)
            return saved_holders(text, path)

        lt._holders = holders_then_claim
        rep = lt.orphans(root=root, repo=repo, lsof=lsof_now, execute=True)
        for job, p in state.items():
            if not os.path.isdir(p):
                fail(f"orphans --execute deleted {job}'s state though a "
                     f"{'test dir' if job == 'latedir' else 'lane'} claimed it before the delete: "
                     f"{rep}")
    finally:
        lt.LIBRARY, lt._holders = saved_lib, saved_holders


def library_orphans():
    """`orphans` names exactly the test-app state no lane, test dir or process owns; --execute
    deletes exactly that; the developer's apps, io.hylla.*, symlinks and selfpair are never touched."""
    saved_lib = lt.LIBRARY
    try:
        root = new_root("orph")
        repo = lane_repo("alive")
        lib, paths = library_world("Library-orphans")
        lt.ensure("hasdir", root)
        outside = tempfile.mkdtemp(dir=BOX, prefix="libtarget-")
        link = os.path.join(lib, "Caches", "app.hylla.test.linked")
        os.symlink(outside, link)
        with open(os.path.join(paths["app.hylla.test.held"][0], "open.log"), "ab") as out:
            holder = subprocess.Popen(["/bin/sleep", "300"], stdout=out)
        spawned.append(holder.pid)
        time.sleep(0.3)
        gone = sorted(paths["app.hylla.test.gone"])
        everything = [p for ps in paths.values() for p in ps]

        dry = lt.orphans(root=root, repo=repo, lsof=lsof_now)
        if sorted(dry["deleted"]) != gone:
            fail(f"orphans would delete {sorted(dry['deleted'])}, not exactly job gone's state")
        if not all(os.path.lexists(p) for p in everything) or not os.path.islink(link):
            fail("orphans without --execute deleted something")
        kept = " ".join(f"{p} {why}" for p, why in dry["kept"])
        for job in ("alive", "alive-2", "hasdir", "held", "selfpair"):
            if f"app.hylla.test.{job}" not in kept:
                fail(f"orphans kept job {job} without saying why: {dry['kept']}")
        out = lt.format_orphans(dry, execute=False)
        if "would delete" not in out or "--execute" not in out:
            fail(f"the orphans listing does not say it is a dry run: {out}")

        none = lt.orphans(root=root, repo=repo, lsof=lambda: None, execute=True)
        if none["deleted"] or not all(os.path.lexists(p) for p in gone):
            fail("orphans deleted state with no lsof snapshot to prove nothing holds it")
        # A snapshot a caller passes that is not lsof's listing proves nothing either.
        garbled = lt.orphans(root=root, repo=repo, lsof=lambda: "p1\njunk\n", execute=True)
        if garbled["deleted"] or not all(os.path.lexists(p) for p in gone) or not any(
                "lsof unavailable or failed" in why for _, why in garbled["kept"]):
            fail(f"orphans read a snapshot that is not lsof's listing as one: {garbled}")
        err = _raises(lambda: lt.orphans(root=root, repo=os.path.join(BOX, "no-repo"),
                                         lsof=lsof_now, execute=True))
        if err is None or not all(os.path.lexists(p) for p in gone):
            fail("orphans went ahead with a lane listing it could not read")

        rep = lt.orphans(root=root, repo=repo, lsof=lsof_now, execute=True)
        if any(os.path.lexists(p) for p in gone) or sorted(rep["deleted"]) != gone:
            fail(f"orphans --execute did not delete exactly job gone's state: {rep}")
        if not all(os.path.lexists(p) for p in everything if p not in gone):
            fail("orphans --execute deleted state that is not job gone's")
        if not os.path.islink(link) or not os.path.isdir(outside):
            fail("orphans --execute removed or followed a symlinked Library entry")
        if rep["failed"]:
            fail(f"orphans --execute failed: {rep['failed']}")
    finally:
        lt.LIBRARY = saved_lib


def sweep_reports_orphans():
    """The sweep names test-app state nothing owns, as a report line, and deletes none of it."""
    saved_lib = lt.LIBRARY
    try:
        root = new_root("sweeporph")
        repo = lane_repo("alive")
        _, paths = library_world("Library-sweep")
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            code = reap.print_library_orphans(root=root, repo=repo, lsof=lsof_now)
        out = buf.getvalue()
        if code or "app.hylla.test.gone" not in out or "lanetest.py orphans --execute" not in out:
            fail(f"the sweep's orphan line does not name the orphaned job and the command: {out!r}")
        if "app.hylla.test.alive" in out.replace("app.hylla.test.alive-", ""):
            fail(f"the sweep's orphan line names a lane-owned job: {out!r}")
        if not all(os.path.lexists(p) for ps in paths.values() for p in ps):
            fail("the sweep's orphan report deleted Library state")
    finally:
        lt.LIBRARY = saved_lib


def app_slots_are_reused_never_shared():
    """A lane app runs as its SLOT, never its job: live lanes never share a slot, a lane keeps its
    own, and a released lane's slot goes to the next one, so the machine sees one test app per
    slot instead of one per job ever run."""
    root = new_root("slots")
    a, b = lt.app_slot("job-a", root), lt.app_slot("job-b", root)
    if a == b:
        fail(f"two live lanes share slot {a}")
    if lt.app_slot("job-a", root) != a:
        fail("a lane asked again got a different slot")
    if lt.recorded_slot("job-c", root) is not None:
        fail("a lane that never asked has a slot")
    lt.release("job-a", root, sim_runner=FakeSim([]), lsof=lsof_now)
    c = lt.app_slot("job-c", root)
    if c != a:
        fail(f"the released slot {a} was not reused: the next lane got {c}")
    if lt.app_slot("job-b", root) != b:
        fail("a live lane lost its slot when another was released")
    for job in ("slot1", "slot12"):
        if lt.valid_job(job):
            fail(f"valid_job accepted {job!r}, which reads as a slot's identifier tail")
    slots_race(new_root("slots-race"))


# How long a lane that has picked its slot waits for the others to pick theirs. Without the lock
# they all pick within moments of passing the start line together; with it, the others are blocked
# on the lock, so each lane waits this long once.
RACE_GRACE_S = 4
RACE_LANES = 3
# Each racer replaces lanetest's SLOT_HOOK with a barrier in a shared folder: every lane reaches the
# lock together ("locking"), then a lane that has picked a slot waits for every other lane to have
# picked one ("chosen") before writing its own. With the lock, at most one lane is past it, so the
# barrier times out and each writes in turn; without it, every lane picks before any writes, so they
# all pick the same slot, every time.
RACER = r"""
import os, sys, time
tools, gate, n, grace, job, root = sys.argv[1:7]
sys.path.insert(0, tools)
import lanetest


def barrier(stage):
    open(os.path.join(gate, f"{stage}-{job}"), "w").close()
    deadline = time.monotonic() + (60 if stage == "locking" else float(grace))
    while time.monotonic() < deadline:
        if sum(name.startswith(stage + "-") for name in os.listdir(gate)) >= int(n):
            return
        time.sleep(0.02)
    if stage == "locking":
        sys.exit(f"{job}: the other racers never reached the lock")


lanetest.SLOT_HOOK = barrier
print(lanetest.app_slot(job, root))
"""


def slots_race(root):
    """Lanes started together take slots under one lock: never the same one."""
    gate = tempfile.mkdtemp(dir=BOX, prefix="slots-gate-")
    tools = os.path.dirname(os.path.abspath(__file__))
    procs = [subprocess.Popen([sys.executable, "-B", "-c", RACER, tools, gate, str(RACE_LANES),
                               str(RACE_GRACE_S), f"race-{i}", root],
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
             for i in range(RACE_LANES)]
    got = []
    for p in procs:
        out, err = p.communicate(timeout=120)
        if p.returncode:
            fail(f"a concurrent app_slot failed: {err.strip()}")
        got.append(out.strip())
    chosen = sorted(n for n in os.listdir(gate) if n.startswith("chosen-"))
    if len(chosen) != RACE_LANES:
        fail(f"control: not every racer reached the chosen stage, so the race was never run: "
             f"{chosen}")
    if len(set(got)) != len(got):
        fail(f"lanes started together share slots: {got}")


def slot_state_orphans():
    """A slot's Library state is kept while a lane test dir holds the slot and is an orphan once
    none does: the slot's tail is never read as a job name."""
    saved_lib = lt.LIBRARY
    try:
        root = new_root("slotorph")
        repo = lane_repo("alive")
        lib = os.path.join(BOX, "Library-slots")
        lt.LIBRARY = lib
        held = lt.app_slot("holder", root)
        state = {}
        for slot in (held, held + 1):
            p = os.path.join(lib, "Caches", lt.slot_identity(slot)[0])
            os.makedirs(p)
            state[slot] = p
        rep = lt.orphans(root=root, repo=repo, lsof=lsof_now, execute=True)
        if not os.path.isdir(state[held]):
            fail(f"orphans deleted slot {held}'s state while lane holder holds it: {rep}")
        if os.path.isdir(state[held + 1]):
            fail(f"orphans kept slot {held + 1}'s state, which no lane holds: {rep}")
    finally:
        lt.LIBRARY = saved_lib


def stop_role_stops_only_that_role():
    root = new_root("role")
    app = sleeper("role", root)
    parker = sleeper("role", root, role="parker")
    other = sleeper("role2", root, role="parker")
    rep = lt.stop_role("role", "parker", root)
    time.sleep(0.2)
    if alive(parker) or rep["failed"]:
        fail(f"stop_role left the lane's watcher running: {rep}")
    if not alive(app):
        fail("stop_role stopped the lane's APP, not only its watcher")
    if not alive(other):
        fail("stop_role stopped a watcher recorded for a DIFFERENT lane")
    if lt.stop_role("never-minted", "parker", root) != {"killed": [], "gone": [], "kept": [],
                                                         "failed": []}:
        fail("stop_role on a lane with no test dir did something")


def lane_apps_alive_follows_the_records():
    """The lane watcher serves while any recorded app runs as recorded: an app recorded later
    keeps it alive, a reused pid does not, and a released lane is nothing running."""
    import focus
    root = new_root("serve")
    alive_now = focus.lane_apps_alive("serve", root)
    if alive_now():
        fail("a lane with no test dir reads as running")
    first = sleeper("serve", root)
    sleeper("serve", root, role="parker")
    if not alive_now():
        fail("a lane whose recorded app runs reads as not running")
    os.kill(first, 9)
    os.waitpid(first, 0)
    if alive_now():
        fail("a lane whose only app exited reads as running (its watcher would never end)")
    second = sleeper("serve", root)
    if not alive_now():
        fail("an app the lane launched later is not served by the running watcher")
    path = lt.testdir("serve", root)
    recs = lt.records(path)
    for r in recs:
        if r["pid"] == second:
            r["start"] = "Thu Jan  1 00:00:00 1970"
    with open(os.path.join(path, lt.PIDS), "w") as fh:
        json.dump(recs, fh)
    if alive_now():
        fail("a recorded pid that now names another process kept the watcher alive")
    lt.release("serve", root, sim_runner=FakeSim([]), lsof=lsof_now)
    if alive_now():
        fail("a released lane reads as running")


def lane_apps_alive_holds_on_a_slow_ps():
    """A `ps` that times out says nothing of the lane's app: the watcher keeps serving, and asks
    again at its next poll."""
    import focus
    root = new_root("slowserve")
    app = sleeper("slowserve", root)
    alive_now = focus.lane_apps_alive("slowserve", root)
    if not alive_now():
        fail("control: a lane whose recorded app runs reads as not running")
    saved = lt.identity

    def slow(pid):
        raise lt.PsTimeout(f"fixture: ps of {pid} timed out")

    lt.identity = slow
    try:
        got = alive_now()
    except Exception as e:  # noqa: BLE001 - the watcher dying on it is the failure under test
        got = e
    finally:
        lt.identity = saved
    if got is not True:
        fail(f"a slow ps made the lane's running app read as {got!r}: its watcher would end")
    os.kill(app, 9)


def one_watcher_per_lane():
    """spawn_parker stops the lane's previous watcher before it starts the next, and refuses a
    second while the first cannot be stopped. The watcher is a stand-in `sleep`: the real one
    would move the developer's real test windows."""
    import focus
    root = new_root("parker")
    # A declared hook that is never called: the stand-in spawn starts a `sleep`, not the watcher.
    declared = {focus.PARK_HOOK_VAR: "/usr/bin/true"}

    def spawn(job, argv, role, r):
        if argv[-4:] != ["--job", job, "--root", r]:
            fail(f"spawn_parker started a watcher for something other than the lane: {argv}")
        return sleeper(job, r, role=role)
    first = focus.spawn_parker("parker", root, spawn=spawn, environ=declared)
    second = focus.spawn_parker("parker", root, spawn=spawn, environ=declared)
    time.sleep(0.2)
    if alive(first) or not alive(second):
        fail(f"two launches left {[p for p in (first, second) if alive(p)]} watchers, not one")
    started = []
    try:
        focus.spawn_parker("parker", root, spawn=lambda *a: started.append(a),
                           stop=lambda j, role, r: {"failed": [("pid 9", "not permitted")]},
                           environ=declared)
        fail("spawn_parker started a second watcher while the first could not be stopped")
    except focus.FocusError:
        pass
    if started:
        fail("spawn_parker spawned before it knew the previous watcher was stopped")
    got = focus.spawn_parker("parker", root, spawn=lambda *a: started.append(a), environ={})
    if got is not None or started:
        fail(f"spawn_parker started a watcher with no hook declared: {got} {started}")
    try:
        focus.spawn_parker("parker", root, spawn=lambda *a: started.append(a),
                           environ={focus.PARK_HOOK_VAR: "park-test-window"})
        fail("spawn_parker took a hook declared by relative path as 'none declared'")
    except focus.FocusError:
        pass
    if started:
        fail("spawn_parker spawned for a hook that cannot run")
    rep = lt.release("parker", root, sim_runner=FakeSim([]), lsof=lsof_now)
    if alive(second):
        fail(f"release left the lane's watcher running: {rep}")


def release_from_inside_the_job():
    """The owner watch is itself a recorded process of the job, writing its log into the test dir,
    and it releases the whole job when its owner ends. Run from that watch (`spare` = its own pid),
    release stops every OTHER recorded process, never the watch, and deletes the dir though the
    watch still holds its log open there."""
    root = new_root("inside")
    app = sleeper("inside", root)
    front = sleeper("inside", root, role="frontend")
    out = os.path.join(BOX, "inside-report.json")
    script = ("import json, os, sys; sys.path.insert(0, %r); import lanetest; "
              "r = lanetest.release('inside', %r, sims=False, spare=os.getpid()); "
              "open(%r, 'w').write(json.dumps(r))"
              % (os.path.dirname(os.path.abspath(lt.__file__)), root, out))
    watch = lt.spawn("inside", [sys.executable, "-B", "-c", script], "owner", root)
    spawned.append(watch)
    deadline = time.monotonic() + 60
    while alive(watch) and time.monotonic() < deadline:
        time.sleep(0.1)
    try:
        with open(out) as fh:
            rep = json.load(fh)
    except (OSError, ValueError) as e:
        fail(f"release run from the job's own watch never finished (it killed itself?): {e}")
        return
    if alive(app) or alive(front):
        fail(f"release from the watch left the job's app or front end running: {rep}")
    if any(str(watch) in k for k in rep["killed"]):
        fail(f"release from the watch signalled the watch itself: {rep}")
    if os.path.lexists(lt.testdir("inside", root)):
        fail(f"release from the watch kept the dir its own log holds: {rep}")


def exiting_process_is_gone():
    """A process past exit but not yet reaped: macOS `ps` names it `<defunct>` with state `E`
    before it reads as `Z`. Seen when a released app's owner watch exited mid-release: read as a
    reused pid, it kept the dir. `ps` is faked here; a real one cannot be held in that state."""
    answers = {"lstart=": "Fri Oct 16 19:50:53 2026", "comm=": "<defunct>", "stat=": "E"}

    class Done:
        def __init__(self, out):
            self.returncode, self.stdout = 0, out + "\n"
    saved = lt.subprocess.run
    lt.subprocess.run = lambda argv, **kw: Done(answers[argv[2]])
    try:
        got = lt.identity(4242)
    finally:
        lt.subprocess.run = saved
    if got is not None:
        fail(f"an exiting process (<defunct>, state E) read as a live one: {got}")


APP_COMM = "/x/Hylla Test slot3.app/Contents/MacOS/Hylla Test slot3"
APP_START = "Tue Oct 20 05:37:14 2026"


def exiting_state_alone_is_gone():
    """State `E` with the arguments already freed: `ps` prints the name in parentheses, not
    `<defunct>`. Seen in lanes_declare_test's release of its real desktop (card 495c8c64)."""
    answers = {"lstart=": APP_START, "comm=": "(Hylla Test slot3)", "stat=": "E"}

    class Done:
        def __init__(self, out):
            self.returncode, self.stdout = 0, out + "\n"
    saved = lt.subprocess.run
    lt.subprocess.run = lambda argv, **kw: Done(answers[argv[2]])
    try:
        got = lt.identity(4242)
    finally:
        lt.subprocess.run = saved
    if got is not None:
        fail(f"an exiting process (state E, name in parentheses) read as a live one: {got}")


def freed_arguments_are_the_same_process():
    """Once a process frees its arguments on the way out, `ps` names it `(<name>)`: the same start
    time and the recorded executable's name is the recorded process, leaving, never a reused pid
    that keeps the dir. A different name, or a different start, is still someone else."""
    rec = {"pid": 4242, "role": "app", "start": APP_START, "comm": APP_COMM}
    saved = lt.identity
    try:
        for now, want in (((APP_START, "(Hylla Test slot3)"), "gone"),
                          ((APP_START, "(Other App)"), "kept"),
                          (("Tue Oct 20 06:00:00 2026", "(Hylla Test slot3)"), "kept"),
                          ((APP_START, APP_COMM), "killed")):
            lt.identity = lambda pid, now=now: now
            report = {"killed": [], "gone": [], "kept": [], "failed": []}
            lt._stop(rec, report, dry_run=True)
            got = [k for k, v in report.items() if v]
            if got != [want]:
                fail(f"ps naming the app {now}: release put it in {got}, want [{want!r}]")
    finally:
        lt.identity = saved


def fake_xcrun():
    """A `bin` dir whose `xcrun` logs its argv and fails, and the log: on PATH, it proves which
    simctl calls a CLI made, and no real simulator can be touched."""
    work = tempfile.mkdtemp(dir=BOX, prefix="xcrun-")
    log, exe = os.path.join(work, "calls.log"), os.path.join(work, "xcrun")
    open(log, "w").close()
    with open(exe, "w", encoding="utf-8") as fh:
        fh.write(f'#!/bin/sh\necho "$*" >> {shlex.quote(log)}\nexit 1\n')
    os.chmod(exe, 0o755)
    return work, log


def keep_sims_releases_the_desktop_and_keeps_the_simulator():
    """`release <job> --keep-sims`, on both CLIs, ends what the desktop runs: its app, front end
    and parker, and the sessions daemon it left. It keeps what the job's simulator needs: the
    keeper that owns the device, the viewer, the owner watch that releases the whole job once its
    agent ends, and the test dir that records them and the slot. It makes no simctl call."""
    tools = os.path.dirname(os.path.abspath(lt.__file__))
    bindir, log = fake_xcrun()
    env = {**os.environ, "PATH": bindir + os.pathsep + os.environ["PATH"]}
    for cli, job in ((os.path.join(tools, "lanetest.py"), "keep"),
                     (os.path.join(tools, "lanes.py"), "keepl")):
        root = new_root(job)
        env[reap.SCRATCH_VAR] = root
        open(log, "w").close()
        ends = [sleeper(job, root), sleeper(job, root, role="frontend"),
                sleeper(job, root, role="parker")]
        keeper = lt.spawn_keeper(job, 300, root)
        spawned.append(keeper)
        keeps = [keeper, sleeper(job, root, role="viewer"), sleeper(job, root, role="owner")]
        _, data = lt.ensure(job, root)
        ends.append(daemon(lane_binary(root, job), data))
        time.sleep(0.3)
        name = os.path.basename(cli)
        run = subprocess.run([sys.executable, "-B", cli, "release", job, "--keep-sims"], env=env,
                             cwd=tools, capture_output=True, text=True, timeout=120)
        time.sleep(0.2)
        said = (run.stdout + run.stderr).strip()
        if run.returncode != 0:
            fail(f"{name} release --keep-sims exited {run.returncode}: {said}")
        if any(alive(p) for p in ends):
            fail(f"{name} release --keep-sims left the desktop's processes running "
                 f"({[p for p in ends if alive(p)]} of {ends}): {said}")
        if not all(alive(p) for p in keeps):
            fail(f"{name} release --keep-sims ended what the simulator needs "
                 f"({[p for p in keeps if not alive(p)]} of keeper, viewer, owner {keeps}): {said}")
        if not os.path.isdir(lt.testdir(job, root)):
            fail(f"{name} release --keep-sims deleted the test dir its keeper is recorded in")
        with open(log, encoding="utf-8") as fh:
            calls = fh.read().strip()
        if calls:
            fail(f"{name} release --keep-sims called xcrun: {calls}")
        for p in keeps:
            with contextlib.suppress(ProcessLookupError):
                os.kill(p, 9)


# A real-desktop suite in a file of its own, as the gate runs one: its cases, the failure list its
# helpers write to, and its main through `run_cases`.
CASE_SUITE = '''
import os, sys
sys.path.insert(0, {tools!r})
import lanetest
failures = []
def fail(msg): failures.append(msg)
def passes(): pass
def wrong_value(): fail("expected 2 cards, saw 3")
def owned_deadline(): raise lanetest.BoundExpired("the desktop never answered in 90s")
def plain_deadline_words(): raise AssertionError("the desktop never answered in 90s")
def both(): fail("a wrong value first"); raise lanetest.BoundExpired("then a deadline")
def crashes(): raise KeyError("x")
def masked():
    try:
        raise AssertionError("the case's own wrong value")
    finally:
        raise lanetest.BoundExpired("then its teardown's wait ran out")
def caused():
    try:
        raise KeyError("a wrong value under it")
    except KeyError as e:
        raise lanetest.BoundExpired("a deadline raised from it") from e
def mapped():
    try:
        raise TimeoutError("the launch's own wait")
    except TimeoutError:
        raise lanetest.BoundExpired("the launch's own wait ran out") from None
CASES = [passes, wrong_value, owned_deadline, plain_deadline_words, both, crashes, masked, caused,
         mapped]
ended = lanetest.run_cases(CASES, failures, "PROBE_TEST_CASES")
for o in {outside!r}: fail(o)  # the suite's teardown, after every case
sys.exit(lanetest.finish_cases("probe", "PROBE_TEST_CASES", ended, failures))
'''


def run_case_suite(tmp, outside=(), only=None, report=True):
    path = os.path.join(tmp, "probe_test.py")
    with open(path, "w") as f:
        f.write(CASE_SUITE.format(tools=os.path.dirname(os.path.abspath(__file__)),
                                  outside=list(outside)))
    out = os.path.join(tmp, "report.json")
    env = {k: v for k, v in os.environ.items()
           if k not in ("PROBE_TEST_CASES", lt.SUITE_REPORT_VAR)}
    if report:
        env[lt.SUITE_REPORT_VAR] = out
    if only is not None:
        env["PROBE_TEST_CASES"] = only
    done = subprocess.run([sys.executable, "-B", path], env=env, capture_output=True, text=True,
                          cwd=tmp)
    read = None
    if os.path.isfile(out):
        with open(out) as f:
            read = json.load(f)
    return done, read


def suite_cases_end_as_what_they_are():
    """Only a case whose one failure was a raised BoundExpired, with no other error under it, is a
    timeout: a deadline's words in a plain assertion, a wrong value beside a deadline, a deadline
    raised over another error, and a crash are failures, kept with their detail, and the suite
    exits non-zero."""
    tmp = tempfile.mkdtemp(dir=BOX)
    done, report = run_case_suite(tmp)
    if done.returncode == 0:
        fail(f"a suite with failed cases exited 0:\n{done.stdout}")
    if report is None:
        return fail(f"no suite report written:\n{done.stdout}{done.stderr}")
    got = {c["case"]: c["outcome"] for c in report["cases"]}
    want = {"passes": "passed", "wrong_value": "failed", "owned_deadline": "timeout",
            "plain_deadline_words": "failed", "both": "failed", "crashes": "failed",
            # A deadline raised while another error was live hides that error: never a timeout.
            "masked": "failed", "caused": "failed", "mapped": "timeout"}
    if got != want:
        fail(f"case outcomes {got}, want {want}")
    if report.get("suite") != "probe" or report.get("cases_var") != "PROBE_TEST_CASES":
        fail(f"the report does not name its suite and its cases variable: {report}")
    if report.get("outside") != [] or report.get("complete") is not True:
        fail(f"a clean run's report is not complete with nothing outside a case: {report}")
    detail = {c["case"]: c["detail"] for c in report["cases"]}
    if not any("never answered" in d for d in detail["owned_deadline"]):
        fail(f"the timeout's detail was not kept: {detail['owned_deadline']}")
    if not any("expected 2 cards" in d for d in detail["wrong_value"]):
        fail(f"the wrong value's detail was not kept: {detail['wrong_value']}")
    if "wrong_value: expected 2 cards, saw 3" not in done.stdout:
        fail(f"stdout omitted the failed case name: {done.stdout}")
    for case in report["cases"]:
        for message in case["detail"]:
            if f"{case['case']}: {message}" not in done.stdout:
                fail(f"stdout did not attribute {message!r} to {case['case']}")


def suite_failure_outside_any_case_is_reported():
    """A failure no case owns (the suite's setup or teardown) is in the report, so the gate can
    call the whole run real, and the suite exits non-zero even when every case passed."""
    tmp = tempfile.mkdtemp(dir=BOX)
    done, report = run_case_suite(tmp, outside=["the real tier's build failed"], only="passes")
    if report is None or report.get("outside") != ["the real tier's build failed"]:
        fail(f"the failure outside any case was not reported: {report}")
    if done.returncode == 0:
        fail("a suite whose setup failed exited 0")


def suite_case_runs_alone_by_name():
    """The suite's cases variable selects one case, and the report holds only it; a name the
    suite does not have runs nothing and fails; with no report variable nothing is written."""
    tmp = tempfile.mkdtemp(dir=BOX)
    done, report = run_case_suite(tmp, only="passes")
    if done.returncode != 0 or report is None or \
            [c["case"] for c in report["cases"]] != ["passes"]:
        fail(f"one case alone did not run alone and pass ({done.returncode}): {report}")
    done, _ = run_case_suite(tmp, only="no_such_case")
    if done.returncode == 0:
        fail("a case the suite does not have passed")
    tmp = tempfile.mkdtemp(dir=BOX)
    run_case_suite(tmp, report=False)
    if sorted(os.listdir(tmp)) != ["probe_test.py"]:
        fail(f"a run with no report variable wrote {os.listdir(tmp)}")


def main():
    cases = (suite_cases_end_as_what_they_are, suite_failure_outside_any_case_is_reported,
                 suite_case_runs_alone_by_name,
                 keep_sims_releases_the_desktop_and_keeps_the_simulator,
                 exiting_process_is_gone, exiting_state_alone_is_gone,
                 freed_arguments_are_the_same_process, release_from_inside_the_job,
                 stop_role_stops_only_that_role, lane_apps_alive_follows_the_records,
                 lane_apps_alive_holds_on_a_slow_ps, one_watcher_per_lane,
                 release_stops_exactly_its_own, release_stops_companions_of_deleted_sims,
                 reused_pid_survives, refuses_unminted,
                 held_dir_kept, library_state_cleared, user_dir_state_cleared,
                 user_dirs_follow_only_the_real_library, keeper_needs_ttl,
                 sweep_releases_only_dead_lanes, sweep_keeps_an_unowned_test_dir_until_idle,
                 sweep_runs_the_leftover_pass_for_a_dead_lane,
                 job_names_map_one_to_one, identifiers_are_exact,
                 unusable_pids_refused, truly_reused_pid_survives, library_symlinks_kept,
                 recheck_before_rmtree, ensure_refuses_existing, unrecorded_daemon_stopped,
                 strays_go_when_the_app_ends,
                 release_keeps_dead_run_results_apart, release_survives_a_broken_queue,
                 hook_release_survives_a_queue_entry_it_refuses,
                 release_ends_orphans_from_the_jobs_build_dirs,
                 orphan_pass_ends_only_lane_app_bundles, orphan_pass_follows_the_releases_refusals,
                 orphan_pass_holds_the_queue_lock,
                 orphan_pass_never_resolves_other_processes_paths, orphan_pass_guards,
                 identity_is_bounded, orphan_pass_stops_where_a_record_does,
                 orphan_pass_has_one_deadline, orphan_pass_never_follows_a_symlinked_plist,
                 orphan_pass_spares_another_jobs_desktop,
                 orphan_pass_bound_stops_between_candidates,
                 orphan_pass_says_an_unreadable_lease_check,
                 lease_read_takes_only_a_record_for_its_pid,
                 executable_read_fails_loud_on_bytes_that_are_not_utf8,
                 executable_read_takes_only_a_record_for_its_pid, holders_take_only_a_listing,
                 readers_split_lsof_lines_only_at_newline, without_pid_checks_the_text_first,
                 lease_read_finds_a_lock_under_a_line_break_dir,
                 lsof_run_hands_on_lsofs_bytes_as_written, readers_ask_lsof_for_the_fd_field,
                 orphan_pass_keeps_an_orphan_whose_lease_answer_is_not_a_record,
                 a_sweep_whose_lease_answer_is_not_a_record_fails,
                 queue_wait_survives_a_slow_ps, an_old_suffix_named_run_counts_as_live,
                 ps_times_out_in_the_grace, unread_run_is_live, a_target_not_signalled_is_said,
                 own_wrapper_orphan_is_reported_not_ended,
                 a_library_release_never_runs_the_leftover_pass,
                 only_the_commands_ask_for_the_leftover_pass,
                 the_real_tier_never_asks_for_the_leftover_pass,
                 a_refused_foreign_claim_stops_the_orphan_pass,
                 a_foreign_dir_with_no_job_name_stops_the_orphan_pass,
                 a_sweep_whose_leftover_pass_fails_exits_non_zero,
                 a_bundle_named_for_a_live_job_is_kept,
                 shared_backend_daemon_stopped, home_only_in_a_dir_minted_with_one, sweep_unmarked_leftovers, library_orphans,
                 sweep_reports_orphans, orphans_recheck_at_delete,
                 app_slots_are_reused_never_shared, slot_state_orphans)
    if sys.argv[1:2] == ["--case"]:
        # A suspected load flake, or one red, re-run alone by name; a name no case has refuses.
        known = {c.__name__: c for c in cases}
        unknown = [n for n in sys.argv[2:] if n not in known]
        if not sys.argv[2:] or unknown:
            print(f"lanetest: --case names no case: {unknown or 'none given'}", file=sys.stderr)
            return 2
        cases = tuple(known[n] for n in sys.argv[2:])
    for case in cases:
        try:
            case()
        except Exception as e:  # noqa: BLE001 - a crashing case is a failure, never a skip
            fail(f"{case.__name__} crashed: {type(e).__name__}: {e}")
    for f in failures:
        print(f)
    print(f"lanetest: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
