"""Per-job simulators and act containers: create them owned, release them when the job ends.

`reap.py` reaps build scratch a lane owns. This is the same shape for the two resources it cannot
see — iOS simulators and the containers/volumes `act` leaves behind — and it decides ownership the
same way: A NAME THIS TOOL MINTED, AND NOTHING ELSE. Everything it did not mint is invisible to it.

WHY A NAME AND A PID, NOT A REGISTRY: the case to design for is the KILLED job, which writes no
"finished" record anywhere. A registry entry would outlive its job exactly as the simulator does, so
it could not tell a live job from a dead one. The OWNING PID CAN: `cas-sim-<job>-<pid>` carries its
owner in the only field simctl lets us choose, and `kill(pid, 0)` answers for it after the job is
gone. A stopped workflow's device therefore becomes reapable the moment its agent dies, with nothing
having run at shutdown.

    simulator  cas-sim-<job>-<pid>     created here, deleted when <pid> is gone
    companion  idb_companion --udid X  started by idb; stopped when simulator X no longer exists
    container  act-*                   created by act; act removes its own ONLY on success
    volume     act-*                   created by act; act never removes these

WHY EVERY OTHER NAME IS UNTOUCHABLE, measured and not hypothetical:
- A developer's own simulators are found BOOTED and idle beside agent ones. A rule keyed on "booted
  but idle" would delete them; a list of his device names would be this machine's, and would miss
  the next one he makes. A name this tool did not mint is his, with nothing declared.
- `hylla-lin-target` is a DANGLING docker volume holding 4.07 GiB of Linux cargo output — a cache,
  deliberately kept between runs. `docker volume prune` takes it, because prune's ONLY filter is
  `label` (/docker/cli, "volume prune > Filtering") and act labels nothing. So this NEVER prunes;
  it lists, verifies the `act-` prefix in Python, and removes by name.
- `docker ps --filter name=act-` is a SUBSTRING match (/docker/cli, `docker ps --filter` → "The
  `name` filter matches on all or part of a container's name"), so a container called
  `my-react-app` matches it. The filter is a narrowing convenience; the PREFIX CHECK is the guard.
- `simctl delete unavailable` deletes only "devices that are not supported by the current Xcode SDK"
  (`xcrun simctl help delete`) — devices orphaned by an Xcode upgrade. It does NOT cover a device
  whose runtime is installed, so it never reaches an orphaned agent simulator, and it DOES reach
  devices the developer made. It is reported, never run.

WHY ACT LEAKS AT ALL: act's `--reuse/-r` defaults to false and is documented as "don't remove
container(s) on SUCCESSFULLY COMPLETED workflow(s)" (/nektos/act, `cmd/root.go` flag definitions).
Success is the only case it cleans. A failed run, and every killed one, leaves its container and its
two volumes behind — which is why teardown cannot live in act's own exit path.

WHAT NOTHING CAN DO: a SIGKILLed process runs no handler, in any language. So per-job release is
best-effort and the sweep is the backstop, not the other way round. The sweep is safe to run at any
moment BECAUSE it refuses everything in use.

EVERY UNDECIDABLE CASE KEEPS. An unparseable listing, a missing tool, a failed command, a name that
does not parse: keep, with the reason printed. A keep costs disk; a wrong delete costs the
developer's work.

    python3 -B devices.py sim create <job> --device-type <t> --runtime <r> [--boot]
    python3 -B devices.py sim release <job>          shutdown + delete this job's devices
    python3 -B devices.py sim ls                     every device, with its ownership verdict
    python3 -B devices.py sweep [--dry-run]          both arms: reap what no live job holds
"""

import json
import os
import re
import subprocess
import sys

SIM_PREFIX = "cas-sim-"
ACT_PREFIX = "act-"
# act re-downloads the runner toolset into this on every run; it is a cache act itself reuses.
ACT_KEEP = frozenset({"act-toolcache"})
# Every refusal that means "this tool has no claim here"; a sweep collapses them to a count.
NOT_OURS = "never this tool's to delete"
_JOB = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,60}$")
# pid is the LAST dash token, so a job name may hold dashes.
_SIM_NAME = re.compile(r"^" + re.escape(SIM_PREFIX) + r"(?P<job>.+)-(?P<pid>\d+)$")
CMD_TIMEOUT = 300


class DeviceError(RuntimeError):
    pass


def _run(argv, runner=None):
    """(returncode, stdout, stderr). A tool that is absent or hangs is a failure, never a silent pass."""
    if runner is not None:
        return runner(argv)
    try:
        p = subprocess.run(argv, capture_output=True, text=True, timeout=CMD_TIMEOUT)
    except (OSError, subprocess.TimeoutExpired) as e:
        return (127, "", str(e))
    return (p.returncode, p.stdout, p.stderr)


def alive(pid):
    """True when a process holds `pid`. PermissionError means someone else's live process.

    Pid reuse can make a dead job look alive. That direction only KEEPS, so it is the safe error.
    """
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except (PermissionError, OverflowError, ValueError):
        return True
    # A zombie answers kill(0) but owns nothing; an unreadable state keeps.
    import lanetest  # lanetest imports this module's callers; read on use
    stat = subprocess.run([lanetest.PS, "-o", "stat=", "-p", str(pid)], capture_output=True,
                          text=True)
    return not stat.stdout.strip().startswith("Z")


def check_job(job):
    if not isinstance(job, str) or not _JOB.fullmatch(job):
        raise DeviceError(f"job name {job!r} is not a safe name component")
    if re.search(r"-\d+$", job):
        raise DeviceError(f"job name {job!r} ends in -<digits>: its own suffix would read as the "
                          "owning pid; refusing")
    return job


def sim_name(job, pid=None):
    return f"{SIM_PREFIX}{check_job(job)}-{os.getpid() if pid is None else pid}"


def parse_sim(name):
    """(job, pid) for a name this tool minted, else None."""
    m = _SIM_NAME.fullmatch(name or "")
    if not m or not _JOB.fullmatch(m.group("job")):
        return None
    return (m.group("job"), int(m.group("pid")))


# ---------------------------------------------------------------- simulators


def list_devices(runner=None):
    """[{name, udid, state, runtime, available, type}] from simctl, `type` its device type
    identifier ("" when simctl gives none); raises when the listing is unusable."""
    code, out, err = _run(["xcrun", "simctl", "list", "devices", "--json"], runner)
    if code != 0:
        raise DeviceError(f"simctl list devices: {(err or out).strip()}")
    try:
        data = json.loads(out)["devices"]
    except (ValueError, KeyError, TypeError) as e:
        raise DeviceError(f"simctl list devices: unparseable JSON ({e})") from None
    if not isinstance(data, dict):
        raise DeviceError("simctl list devices: devices is not an object")
    devices = []
    seen = set()
    for runtime, entries in sorted(data.items()):
        if not isinstance(entries, list):
            raise DeviceError(f"simctl list devices: runtime {runtime!r} is not a list")
        for d in entries:
            if not isinstance(d, dict) or not all(isinstance(d.get(k), str) and d[k]
                                                for k in ("name", "udid", "state")) \
                    or d["udid"] in seen:
                raise DeviceError("simctl list devices: invalid or duplicate device identity/state")
            seen.add(d["udid"])
            devices.append({"name": d.get("name", ""), "udid": d.get("udid", ""),
                            "state": d.get("state", ""), "runtime": runtime,
                            "available": bool(d.get("isAvailable", True)),
                            "type": d.get("deviceTypeIdentifier", "")})
    return devices


def sim_verdict(device, live=alive):
    """(action, why) for one device: "keep" or "reap"."""
    parsed = parse_sim(device["name"])
    if parsed is None:
        return ("keep", f"not a cas-sim-<job>-<pid> device: {NOT_OURS}")
    job, pid = parsed
    if live(pid):
        return ("keep", f"job {job} still runs as pid {pid}")
    return ("reap", f"job {job} owner pid {pid} is gone")


def sim_create(job, device_type, runtime, boot=False, runner=None, pid=None):
    """Create `cas-sim-<job>-<pid>` and return its udid. The name IS the lease.

    `pid` defaults to this process. A caller that exits before the device is used passes a
    longer-lived owner (`lanetest.spawn_keeper`), or the next sweep reaps the device under it.
    """
    name = sim_name(job, pid)
    code, out, err = _run(["xcrun", "simctl", "create", name, device_type, runtime], runner)
    if code != 0:
        raise DeviceError(f"simctl create {name}: {(err or out).strip()}")
    udid = out.strip().splitlines()[-1].strip() if out.strip() else ""
    if not udid:
        raise DeviceError(f"simctl create {name}: printed no udid")
    if boot:
        # `boot` returns while about 250 of the device's processes still start; `bootstatus`
        # returns once it has finished, so a caller holding the boot slot holds it through that.
        for argv in (["xcrun", "simctl", "boot", udid], ["xcrun", "simctl", "bootstatus", udid]):
            code, out, err = _run(argv, runner)
            if code != 0:
                _delete_device(udid, runner)
                raise DeviceError(f"simctl {argv[2]} {udid}: {(err or out).strip()}; "
                                  "device deleted")
    return udid


def _delete_device(udid, runner=None):
    """Shutdown then delete. A device already shut down makes shutdown fail; that is not an error."""
    _run(["xcrun", "simctl", "shutdown", udid], runner)
    code, out, err = _run(["xcrun", "simctl", "delete", udid], runner)
    if code != 0:
        raise DeviceError(f"simctl delete {udid}: {(err or out).strip()}")


def sim_delete_owned(device, root=None):
    """Current queues require mint evidence; only legacy queues permit name-only cleanup."""
    import lanes
    import lanetest
    import reap
    try:
        root = reap._root(root)
        with lanes.queue_state(root) as state:
            accounted = "simulators" in state
        parsed = parse_sim(device["name"])
        return not accounted or (parsed is not None and lanes.sim_owned(parsed[0], device, root))
    except (lanes.LaneError, lanetest.LaneTestError, reap.ReapError, OSError) as error:
        raise DeviceError(f"queue ownership unreadable: {error}") from None


def sim_sweep(dry_run=False, runner=None, live=alive, devices=None, only_job=None, root=None):
    """Delete every `cas-sim-*` device whose owning job is gone. Returns a report; its `udids`
    are the devices deleted."""
    report = {"deleted": [], "kept": [], "failed": [], "notes": [], "dry_run": dry_run,
              "udids": []}
    for d in list_devices(runner) if devices is None else devices:
        label = f"{d['name']} ({d['udid']}) [{d['state']}]"
        if only_job is None:
            action, why = sim_verdict(d, live)
        else:
            # A release answers for ITS OWN job and nothing else, and still keeps a device whose
            # owner lives: a job name is reused, and a live owner is the only proof of whose it is.
            parsed = parse_sim(d["name"])
            if not parsed or parsed[0] != only_job:
                action, why = ("keep", f"no device of job {only_job}: {NOT_OURS}")
            elif live(parsed[1]):
                action, why = ("keep", f"job {only_job}'s owner pid {parsed[1]} still runs")
            else:
                action, why = ("reap", f"released by its own job {only_job}")
        if action == "reap":
            try:
                if not sim_delete_owned(d, root):
                    action, why = "keep", "no bound mint UDID ownership; refusing deletion"
            except DeviceError as error:
                report["failed"].append((label, str(error)))
                continue
        if action == "keep":
            if d["state"].lower() == "booted" and parse_sim(d["name"]) is None:
                report["notes"].append(f"booted and not this tool's: {label} — the developer's "
                                       "call, never swept")
            report["kept"].append((label, why))
            continue
        if dry_run:
            report["deleted"].append((label, why))
            report["udids"].append(d["udid"])
            continue
        try:
            _delete_device(d["udid"], runner)
        except DeviceError as e:
            report["failed"].append((label, str(e)))
            continue
        report["deleted"].append((label, why))
        report["udids"].append(d["udid"])
    return report


def unavailable_report(runner=None, devices=None):
    """Devices an Xcode upgrade orphaned. REPORTED, never deleted: they can be the developer's."""
    return [f"{d['name']} ({d['udid']})"
            for d in (list_devices(runner) if devices is None else devices) if not d["available"]]


# ----------------------------------------------------------- idb companions

# idb starts one `idb_companion --udid <udid> ...` per simulator it drives and reparents it to
# launchd, so it outlives both the agent and the simulator. The udid is the only ownership it has:
# a companion whose device no longer exists serves nothing and can be claimed by nobody.
_COMPANION = "idb_companion"
_UDID_ARG = re.compile(r"--udid[ =](?P<udid>[0-9A-Fa-f-]{8,})")


def list_companions(runner=None):
    """[{pid, udid}] for every live idb_companion; udid is "" when its argv names none."""
    import lanetest  # lanetest imports this module's callers; read on use
    code, out, err = _run([lanetest.PS, "-Ao", "pid=,args="], runner)
    if code != 0:
        raise DeviceError(f"ps: {(err or out).strip()}")
    found = []
    for line in out.splitlines():
        parts = line.split(None, 1)
        if len(parts) != 2 or not parts[0].isdigit():
            continue
        argv = parts[1].split()
        if not argv or os.path.basename(argv[0]) != _COMPANION:
            continue
        m = _UDID_ARG.search(parts[1])
        found.append({"pid": int(parts[0]), "udid": m.group("udid") if m else ""})
    return found


def companion_verdict(companion, udids):
    """(action, why). Only a companion whose simulator is gone is reaped."""
    if not companion["udid"]:
        return ("keep", f"names no simulator: {NOT_OURS}")
    if companion["udid"] in udids:
        return ("keep", "its simulator still exists")
    return ("reap", "its simulator no longer exists")


def _terminate(pid):
    """Plain TERM. A process already gone is the outcome wanted, not an error."""
    try:
        os.kill(pid, 15)
    except ProcessLookupError:
        return
    except PermissionError as e:
        raise DeviceError(f"kill {pid}: {e}") from None


def companion_sweep(dry_run=False, runner=None, companions=None, devices=None, kill=_terminate,
                    only_udids=None):
    """Stop every idb_companion bound to a simulator that no longer exists. Returns a report.

    `only_udids` limits it to those simulators' companions: a release answers for the devices it
    deleted, and a dry run counts them gone though they still exist.

    The device list is read AFTER the process list: a simulator created in between then reads as
    existing, so the race keeps a companion and never reaps a live one.
    """
    report = {"deleted": [], "kept": [], "failed": [], "notes": [], "dry_run": dry_run}
    found = list_companions(runner) if companions is None else companions
    if only_udids is not None:
        found = [c for c in found if c["udid"] in only_udids]
        if not found:
            return report
    udids = {d["udid"] for d in (list_devices(runner) if devices is None else devices)}
    if only_udids is not None and dry_run:
        udids -= set(only_udids)
    for c in found:
        label = f"{_COMPANION} pid {c['pid']} ({c['udid'] or 'no udid'})"
        action, why = companion_verdict(c, udids)
        if action == "keep":
            report["kept"].append((label, why))
            continue
        if not dry_run:
            try:
                kill(c["pid"])
            except DeviceError as e:
                report["failed"].append((label, str(e)))
                continue
        report["deleted"].append((label, why))
    return report


# ------------------------------------------------------------ act containers


def _docker_ok(runner=None):
    return _run(["docker", "info", "--format", "{{.ServerVersion}}"], runner)[0] == 0


def list_containers(runner=None):
    """[{id, name, state}] for every container, running or not."""
    code, out, err = _run(
        ["docker", "ps", "-a", "--no-trunc", "--format", "{{.ID}}\t{{.Names}}\t{{.State}}"], runner)
    if code != 0:
        raise DeviceError(f"docker ps: {(err or out).strip()}")
    rows = []
    for line in out.splitlines():
        parts = line.split("\t")
        if len(parts) != 3:
            raise DeviceError(f"docker ps: unparseable row {line!r}")
        rows.append({"id": parts[0], "name": parts[1], "state": parts[2]})
    return rows


def list_volumes(runner=None):
    code, out, err = _run(["docker", "volume", "ls", "--format", "{{.Name}}"], runner)
    if code != 0:
        raise DeviceError(f"docker volume ls: {(err or out).strip()}")
    return [ln.strip() for ln in out.splitlines() if ln.strip()]


def container_verdict(c):
    if not c["name"].startswith(ACT_PREFIX):
        return ("keep", f"not an {ACT_PREFIX}* container: {NOT_OURS}")
    if c["state"].lower() in ("running", "restarting", "paused", "removing"):
        return ("keep", f"state={c['state']}: a job is using it")
    return ("reap", f"act container, state={c['state']}, no run holds it")


def volume_verdict(name, containers):
    """A volume goes only when it is ours by prefix and NO container at all still references it.

    Referenced by an EXITED container too: that container's own removal releases it, and an
    ordering assumption between the two arms is not worth a wrong delete. act names a job's volumes
    after the container itself — `<container>` for the workdir and `<container>-env` for the env —
    so the container name is a PREFIX of its volume names, never the other way round.
    """
    if not name.startswith(ACT_PREFIX):
        return ("keep", f"not an {ACT_PREFIX}* volume: {NOT_OURS}")
    if name in ACT_KEEP:
        return ("keep", "act's own reused tool cache")
    holders = [c["name"] for c in containers
               if name == c["name"] or name.startswith(c["name"] + "-")]
    if holders:
        return ("keep", f"still attached to {holders[0]}")
    return ("reap", "act run volume with no container left")


def container_sweep(dry_run=False, runner=None, containers=None, volumes=None):
    report = {"deleted": [], "kept": [], "failed": [], "notes": [], "dry_run": dry_run}
    if containers is None and not _docker_ok(runner):
        report["notes"].append("no docker daemon answers: nothing swept, nothing decided")
        return report
    cs = list_containers(runner) if containers is None else containers
    vs = list_volumes(runner) if volumes is None else volumes
    for c in cs:
        action, why = container_verdict(c)
        label = f"container {c['name']}"
        if action == "keep":
            report["kept"].append((label, why))
        elif dry_run:
            report["deleted"].append((label, why))
        else:
            code, out, err = _run(["docker", "rm", "-v", c["id"]], runner)
            if code != 0:
                report["failed"].append((label, (err or out).strip()))
            else:
                report["deleted"].append((label, why))
    # Re-read: a container removed above no longer holds its volumes.
    remaining = [c for c in cs if not any(d[0] == f"container {c['name']}"
                                          for d in report["deleted"])] if not dry_run else cs
    for v in vs:
        action, why = volume_verdict(v, remaining)
        label = f"volume {v}"
        if action == "keep":
            report["kept"].append((label, why))
        elif dry_run:
            report["deleted"].append((label, why))
        else:
            code, out, err = _run(["docker", "volume", "rm", v], runner)
            if code != 0:
                report["failed"].append((label, (err or out).strip()))
            else:
                report["deleted"].append((label, why))
    return report


# ------------------------------------------------------------------ printing


def _print(kind, report):
    """One line per decision, except the wall of resources this tool never had a claim on.

    Those collapse to a count: a reader scanning a sweep needs the deletions, the refusals that were
    CLOSE CALLS, and nothing else. `ls` still prints every row.
    """
    verb = "would delete" if report["dry_run"] else "deleted"
    for note in report["notes"]:
        print(f"NOTE [{kind}] {note}")
    for label, why in report["deleted"]:
        print(f"{verb} [{kind}] {label}: {why}")
    foreign = 0
    for label, why in report["kept"]:
        if why.endswith(NOT_OURS):
            foreign += 1
            continue
        print(f"keep [{kind}] {label}: {why}")
    if foreign:
        print(f"keep [{kind}] {foreign} more: {NOT_OURS}")
    for label, err in report["failed"]:
        print(f"FAILED [{kind}] {label}: {err}")
    print(f"[{kind}] {verb} {len(report['deleted'])}; kept {len(report['kept'])}; "
          f"failed {len(report['failed'])}")
    return 1 if report["failed"] else 0


def sweep(dry_run=False):
    """Both arms. A failure in one still runs the other: one stuck resource must not strand the rest."""
    code = 0
    try:
        code = max(code, _print("sim", sim_sweep(dry_run=dry_run)))
        stale = unavailable_report()
        if stale:
            print(f"NOTE [sim] {len(stale)} device(s) an Xcode upgrade orphaned; "
                  "`xcrun simctl delete unavailable` removes them, and it is the developer's call:")
            for s in stale:
                print(f"  {s}")
    except DeviceError as e:
        print(f"FAILED [sim] {e}")
        code = 1
    # After the simulator arm: a device it just deleted leaves its companion reapable in this run.
    try:
        code = max(code, _print("idb", companion_sweep(dry_run=dry_run)))
    except DeviceError as e:
        print(f"FAILED [idb] {e}")
        code = 1
    try:
        code = max(code, _print("act", container_sweep(dry_run=dry_run)))
    except DeviceError as e:
        print(f"FAILED [act] {e}")
        code = 1
    return code


def main(argv):
    if argv[:2] == ["sim", "create"] and len(argv) >= 3:
        job, opts, kw = argv[2], list(argv[3:]), {}
        while opts:
            flag = opts.pop(0)
            if flag == "--device-type" and opts:
                kw["device_type"] = opts.pop(0)
            elif flag == "--runtime" and opts:
                kw["runtime"] = opts.pop(0)
            elif flag == "--boot":
                kw["boot"] = True
            else:
                print(__doc__, file=sys.stderr)
                return 2
        if "device_type" not in kw or "runtime" not in kw:
            raise DeviceError("sim create needs --device-type and --runtime; refusing")
        if not kw.get("boot"):
            print(sim_create(job, **kw))
            return 0
        # One simulator boots at a time on this host (`lanes.sim_boot_slot`); a second waits and
        # says so.
        import lanes
        try:
            with lanes.sim_boot_slot(check_job(job), wait_s=lanes.SIM_BOOT_WAIT_S,
                                     poll_s=lanes.SIM_BOOT_POLL_S):
                print(sim_create(job, **kw))
        except lanes.LaneError as e:
            raise DeviceError(str(e)) from None
        return 0
    if argv[:2] == ["sim", "release"] and len(argv) == 3:
        code = _print("sim", sim_sweep(only_job=check_job(argv[2])))
        # The released devices are gone now, so their companions are reapable at once.
        return max(code, _print("idb", companion_sweep()))
    if argv == ["sim", "ls"]:
        for d in list_devices():
            action, why = sim_verdict(d)
            print(f"{action:<5} {d['name']} ({d['udid']}) [{d['state']}]: {why}")
        return 0
    if argv and argv[0] == "sweep":
        rest = argv[1:]
        if rest not in ([], ["--dry-run"]):
            print(__doc__, file=sys.stderr)
            return 2
        return sweep(dry_run=bool(rest))
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except DeviceError as e:
        print(f"devices: {e}", file=sys.stderr)
        sys.exit(1)
