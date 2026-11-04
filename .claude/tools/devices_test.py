"""devices.py against FAKE simctl and docker: what it reaps, what it refuses, and what it never sees.

Nothing here runs simctl or docker. Every case drives the same decision functions the real sweep
drives, through a recorded command runner, so a test can assert that a mutating argv was NEVER
issued — which is the only way to prove a refusal rather than a quiet no-op.

The fixtures are measured state: a developer's own booted simulators (under made-up names: his
device names are his machine's), the orphaned `hylla-selfpair-wt`, the three running `act-ci-*`
containers, and the dangling `hylla-lin-target` volume holding 4.07 GiB of Linux cargo output.
"""

import json
import os
import sys
import tempfile
from contextlib import contextmanager
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import devices as dv  # noqa: E402
import lanetest  # noqa: E402
import lanes  # noqa: E402
import reap  # noqa: E402

checks = []


def check(name, ok, detail=""):
    checks.append((name, bool(ok), detail))


def attempt(fn):
    try:
        return fn(), None
    except Exception as e:  # noqa: BLE001 - the test asserts on the type
        return None, e


def dev(name, udid, state="Shutdown", runtime="iOS 27.0", available=True):
    return {"name": name, "udid": udid, "state": state, "runtime": runtime, "available": available}


class Fake:
    """A recorded command runner. Unknown argv is a failure, so an unexpected call cannot pass."""

    def __init__(self, replies=None):
        self.replies = replies or {}
        self.calls = []

    def __call__(self, argv):
        self.calls.append(list(argv))
        for key, reply in self.replies.items():
            if list(key) == list(argv[:len(key)]):
                return reply
        return (1, "", f"unexpected argv {argv}")

    def issued(self, *prefix):
        return [c for c in self.calls if c[:len(prefix)] == list(prefix)]


LIVE_PID, DEAD_PID = 111, 222
# A developer's own simulators. Made up: no list of them is declared anywhere, so the tooling must
# keep them for their names alone.
OWN_PHONE, OWN_SMALL_PHONE = "Dev Phone", "Dev Phone Small"


def live(pid):
    return pid == LIVE_PID


# ---------------------------------------------------------------- name rules

check("a job name round-trips through the minted simulator name",
      dv.parse_sim(dv.sim_name("phone-ui", 9)) == ("phone-ui", 9), dv.sim_name("phone-ui", 9))

_, err = attempt(lambda: dv.sim_name("lane-17"))
check("a job ending in -<digits> is refused: its suffix would read as the owning pid",
      isinstance(err, dv.DeviceError), repr(err))

_, err = attempt(lambda: dv.sim_name("../../etc"))
check("a job name with path separators is refused", isinstance(err, dv.DeviceError), repr(err))

for foreign in (OWN_PHONE, "hylla-selfpair-wt", "selfpair-iphone17", "cas-sim-nopid",
                "cas-sim--7", "Xcas-sim-job-7"):
    check(f"{foreign!r} does not parse as a device this tool minted",
          dv.parse_sim(foreign) is None, repr(dv.parse_sim(foreign)))

# --------------------------------------------------------- simulator refusal

FLEET = [
    dev(OWN_PHONE, "U-DEVPRO", "Booted"),
    dev(OWN_SMALL_PHONE, "U-DEVSMALL", "Booted"),
    dev("hylla-selfpair-wt", "U-ORPHAN", "Booted"),
    dev("cas-sim-phoneui-%d" % LIVE_PID, "U-LIVE", "Booted"),
    dev("cas-sim-killed-job-%d" % DEAD_PID, "U-DEAD", "Booted"),
    dev("iPhone 12 mini", "U-STALE", "Shutdown", "iOS 16.0", available=False),
]

@contextmanager
def owned_fleet():
    """Keep mint evidence real and confined; process identity and simctl are external."""
    with tempfile.TemporaryDirectory(prefix="devices-test-") as box, \
            patch.dict(os.environ, {reap.CONFINE_VAR: box,
                                    reap.REQUIRE_MOUNT_VAR: "0"}):
        root = os.path.join(box, "scratch")
        os.mkdir(root)
        with patch.dict(os.environ, {reap.SCRATCH_VAR: root}):
            reap.init_root(root, repo="/nonexistent")
            empty = Fake({("xcrun", "simctl", "list", "devices", "--json"):
                          (0, '{"devices":{}}', "")})
            listing = Fake({("xcrun", "simctl", "list", "devices", "--json"):
                            (0, json.dumps({"devices": {"runtime": FLEET}}), "")})
            for device in (FLEET[3], FLEET[4]):
                job, pid = dv.parse_sim(device["name"])
                lanetest.ensure(job, root)
                with patch.object(lanetest, "identity",
                                  return_value=(f"minted-{pid}", "/fixture/keeper")):
                    lanetest.record(job, pid, "keeper", root)
                    lanes.sim_reserve(job, pid, root, runner=empty)
                lanes.sim_bind(job, pid, device["udid"], root, runner=listing)
            with patch.object(lanetest, "identity", return_value=None):
                check("bound mint ownership survives keeper death",
                      lanes.sim_owned("killed-job", FLEET[4], root))
                yield root


def sweep_owned(**kwargs):
    with owned_fleet() as root:
        return dv.sim_sweep(root=root, **kwargs)


fake = Fake({("xcrun", "simctl", "shutdown"): (0, "", ""), ("xcrun", "simctl", "delete"): (0, "", "")})
rep = sweep_owned(runner=fake, live=live, devices=FLEET)
deleted = [label for label, _ in rep["deleted"]]
kept = {label.split(" (")[0]: why for label, why in rep["kept"]}

check("a KILLED job's booted simulator is reaped", any("U-DEAD" in d for d in deleted), str(deleted))
check("a LIVE job's simulator is refused", "cas-sim-phoneui-%d" % LIVE_PID in kept,
      str(sorted(kept)))
check("the developer's own booted simulators are refused, with no list of them declared",
      OWN_PHONE in kept and OWN_SMALL_PHONE in kept, str(sorted(kept)))
check("the orphaned hylla-selfpair-wt is refused: this tool did not mint it",
      "hylla-selfpair-wt" in kept, str(sorted(kept)))
check("exactly one device was deleted", len(deleted) == 1, str(deleted))
check("only the dead job's udid was ever passed to simctl delete",
      fake.issued("xcrun", "simctl", "delete") == [["xcrun", "simctl", "delete", "U-DEAD"]],
      str(fake.issued("xcrun", "simctl", "delete")))
check("a booted device this tool did not mint is NOTED for the developer, not swept",
      any("hylla-selfpair-wt" in n for n in rep["notes"]), str(rep["notes"]))
check("an Xcode-orphaned device is reported, never deleted",
      dv.unavailable_report(devices=FLEET) == ["iPhone 12 mini (U-STALE)"]
      and not any("U-STALE" in d for d in deleted), str(rep))

dry = Fake()
rep = sweep_owned(dry_run=True, runner=dry, live=live, devices=FLEET)
check("--dry-run issues no simctl mutation at all", dry.calls == [], str(dry.calls))
check("--dry-run still names what it would delete", len(rep["deleted"]) == 1, str(rep["deleted"]))

rel = Fake({("xcrun", "simctl", "shutdown"): (0, "", ""), ("xcrun", "simctl", "delete"): (0, "", "")})
rep = sweep_owned(runner=rel, live=live, devices=FLEET, only_job="phoneui")
check("`sim release <job>` KEEPS its own device while the owner pid lives",
      not rep["deleted"] and rel.issued("xcrun", "simctl", "delete") == [], str(rep["deleted"]))
rel = Fake({("xcrun", "simctl", "shutdown"): (0, "", ""), ("xcrun", "simctl", "delete"): (0, "", "")})
rep = sweep_owned(runner=rel, live=live, devices=FLEET, only_job="killed-job")
check("`sim release <job>` reaps its own device once the owner is gone, and no other",
      rel.issued("xcrun", "simctl", "delete") == [["xcrun", "simctl", "delete", "U-DEAD"]],
      str(rel.issued("xcrun", "simctl", "delete")))
for bad in ("phoneui\n", "a\n"):
    check(f"a job name with a trailing newline {bad!r} is refused",
          isinstance(attempt(lambda b=bad: dv.check_job(b))[1], dv.DeviceError))
check("a simulator name with a trailing newline does not parse",
      dv.parse_sim("cas-sim-job-7\n") is None, repr(dv.parse_sim("cas-sim-job-7\n")))

fail = Fake({("xcrun", "simctl", "shutdown"): (0, "", ""),
             ("xcrun", "simctl", "delete"): (1, "", "device busy")})
rep = sweep_owned(runner=fail, live=live, devices=[FLEET[4]])
check("a failed delete is reported, not silently counted as reaped",
      rep["failed"] and not rep["deleted"], str(rep))
check("a failed delete reaches simctl and preserves its error and empty deleted UDIDs",
      fail.issued("xcrun", "simctl", "delete") == [["xcrun", "simctl", "delete", "U-DEAD"]]
      and len(rep["failed"]) == 1 and "device busy" in rep["failed"][0][1]
      and rep["udids"] == [], str(rep))

for case in ("missing binding", "wrong udid", "wrong name", "wrong pid",
             "missing keeper", "wrong keeper identity", "unreadable keeper", "unreadable queue"):
    with owned_fleet() as root:
        candidate = dict(FLEET[4])
        if case == "missing binding":
            with lanes.queue_state(root) as state:
                state["simulators"] = [r for r in state["simulators"] if r["job"] != "killed-job"]
        elif case == "wrong udid":
            candidate["udid"] = "U-FOREIGN"
        elif case == "wrong name":
            candidate["name"] = dv.sim_name("other-job", DEAD_PID)
        elif case == "wrong pid":
            candidate["name"] = dv.sim_name("killed-job", DEAD_PID + 1)
        elif case == "unreadable queue":
            with open(os.path.join(root, lanes.QUEUE_STATE), "w") as target:
                target.write("{")
        else:
            path = lanetest.testdir("killed-job", root)
            records = lanetest.records(path)
            if case == "missing keeper":
                records = []
            elif case == "wrong keeper identity":
                records[0]["start"] = "reused-pid"
            with open(os.path.join(path, lanetest.PIDS), "w") as target:
                target.write("{" if case == "unreadable keeper" else json.dumps(records))
        refused = Fake({("xcrun", "simctl", "shutdown"): (0, "", ""),
                        ("xcrun", "simctl", "delete"): (0, "", "")})
        rep = dv.sim_sweep(root=root, runner=refused, live=live, devices=[candidate])
        unreadable = case.startswith("unreadable")
        check(f"{case} refuses deletion before any simctl mutation",
              refused.calls == [] and not rep["deleted"] and not rep["udids"]
              and (len(rep["failed"]) == 1 and "queue ownership unreadable" in rep["failed"][0][1]
                   if unreadable else len(rep["kept"]) == 1
                   and "no bound mint UDID ownership" in rep["kept"][0][1]
                   and not rep["failed"]), str(rep))

bad = Fake({("xcrun", "simctl", "list"): (0, "not json", "")})
_, err = attempt(lambda: dv.list_devices(bad))
check("an unparseable simctl listing raises rather than deciding anything",
      isinstance(err, dv.DeviceError), repr(err))

absent = Fake({("xcrun", "simctl", "list"): (127, "", "no xcrun")})
_, err = attempt(lambda: dv.list_devices(absent))
check("an absent simctl raises rather than reporting an empty fleet",
      isinstance(err, dv.DeviceError), repr(err))

DUO = "com.apple.CoreSimulator.SimDeviceType.iPhone-Duo"
good = Fake({("xcrun", "simctl", "list"): (0, json.dumps(
    {"devices": {"iOS 27.0": [{"name": "A", "udid": "U-A", "state": "Booted", "isAvailable": True},
                              {"name": "B", "udid": "U-B", "state": "Booted", "isAvailable": True,
                               "deviceTypeIdentifier": DUO}]}}), "")})
check("a well-formed listing is parsed, each device with its type (empty when simctl gives none)",
      dv.list_devices(good) == [{"name": "A", "udid": "U-A", "state": "Booted",
                                 "runtime": "iOS 27.0", "available": True, "type": ""},
                                {"name": "B", "udid": "U-B", "state": "Booted",
                                 "runtime": "iOS 27.0", "available": True, "type": DUO}],
      str(dv.list_devices(good)))

mk = Fake({("xcrun", "simctl", "create"): (0, "U-NEW\n", ""),
           ("xcrun", "simctl", "boot"): (1, "", "boot failed")})
_, err = attempt(lambda: dv.sim_create("j", "iPhone 17", "iOS 27.0", boot=True, runner=mk))
check("a device that fails to boot is deleted rather than left behind",
      isinstance(err, dv.DeviceError) and mk.issued("xcrun", "simctl", "delete"),
      f"{err!r} {mk.calls}")

# A bare `simctl boot` returns while about 250 of the device's processes still start, so the boot
# slot was freed into that tail. The create waits on `bootstatus` before it returns.
ok = Fake({("xcrun", "simctl", "create"): (0, "U-NEW\n", ""),
           ("xcrun", "simctl", "boot"): (0, "", ""),
           ("xcrun", "simctl", "bootstatus"): (0, "Device already booted\n", "")})
udid, err = attempt(lambda: dv.sim_create("j", "iPhone 17", "iOS 27.0", boot=True, runner=ok))
check("a booted device is returned only after bootstatus says it finished booting",
      err is None and udid == "U-NEW"
      and [c[:4] for c in ok.calls if c[:2] == ["xcrun", "simctl"]][-2:]
      == [["xcrun", "simctl", "boot", "U-NEW"], ["xcrun", "simctl", "bootstatus", "U-NEW"]],
      f"{err!r} {ok.calls}")
slow = Fake({("xcrun", "simctl", "create"): (0, "U-NEW\n", ""),
             ("xcrun", "simctl", "boot"): (0, "", ""),
             ("xcrun", "simctl", "bootstatus"): (127, "", "timed out"),
             ("xcrun", "simctl", "shutdown"): (0, "", ""),
             ("xcrun", "simctl", "delete"): (0, "", "")})
_, err = attempt(lambda: dv.sim_create("j", "iPhone 17", "iOS 27.0", boot=True, runner=slow))
check("a device that never finishes booting is deleted and the create fails loud",
      isinstance(err, dv.DeviceError) and "bootstatus" in str(err)
      and slow.issued("xcrun", "simctl", "delete"), f"{err!r} {slow.calls}")
plain = Fake({("xcrun", "simctl", "create"): (0, "U-NEW\n", "")})
udid, err = attempt(lambda: dv.sim_create("j", "iPhone 17", "iOS 27.0", runner=plain))
check("control: a create with no boot waits on nothing",
      err is None and not plain.issued("xcrun", "simctl", "bootstatus"), f"{err!r}")

# ------------------------------------------------------ act container refusal

CONTAINERS = [
    {"id": "c1", "name": "act-ci-test-nextest-ef56bea4", "state": "running"},
    {"id": "c2", "name": "act-ci-lint-guards--fmt--clippy-e3c6f0fd", "state": "exited"},
    {"id": "c3", "name": "my-react-app", "state": "exited"},
    {"id": "c4", "name": "hylla-devserver", "state": "exited"},
]
VOLUMES = [
    "act-ci-test-nextest-ef56bea4",
    "act-ci-test-nextest-ef56bea4-env",
    "act-ci-lint-guards--fmt--clippy-e3c6f0fd",
    "act-ci-lint-guards--fmt--clippy-e3c6f0fd-env",
    "act-toolcache",
    "hylla-cargo-reg",
    "hylla-lin-target",
]

d = Fake({("docker", "rm"): (0, "", ""), ("docker", "volume", "rm"): (0, "", "")})
rep = dv.container_sweep(runner=d, containers=CONTAINERS, volumes=VOLUMES)
deleted = [label for label, _ in rep["deleted"]]
kept = {label: why for label, why in rep["kept"]}

check("a RUNNING act container is refused", "container act-ci-test-nextest-ef56bea4" in kept,
      str(sorted(kept)))
check("an EXITED act container is reaped",
      "container act-ci-lint-guards--fmt--clippy-e3c6f0fd" in deleted, str(deleted))
check("`my-react-app` is refused, though `docker ps --filter name=act-` would match its substring",
      "container my-react-app" in kept, str(sorted(kept)))
check("a non-act exited container is refused", "container hylla-devserver" in kept,
      str(sorted(kept)))
check("hylla-lin-target, a dangling 4.07 GiB cache volume, is refused",
      "volume hylla-lin-target" in kept and "volume hylla-cargo-reg" in kept, str(sorted(kept)))
check("act-toolcache is refused: act reuses it across runs", "volume act-toolcache" in kept,
      str(sorted(kept)))
check("a volume still attached to a RUNNING container is refused",
      "volume act-ci-test-nextest-ef56bea4" in kept, str(sorted(kept)))
check("the -env volume of a running container is refused too",
      "volume act-ci-test-nextest-ef56bea4-env" in kept, str(sorted(kept)))
check("both volumes of the removed container are reaped",
      "volume act-ci-lint-guards--fmt--clippy-e3c6f0fd" in deleted
      and "volume act-ci-lint-guards--fmt--clippy-e3c6f0fd-env" in deleted, str(deleted))
check("only the exited container's id reached `docker rm`",
      d.issued("docker", "rm") == [["docker", "rm", "-v", "c2"]], str(d.issued("docker", "rm")))
check("`docker volume prune` and `docker system prune` are never issued",
      not d.issued("docker", "volume", "prune") and not d.issued("docker", "system", "prune"),
      str(d.calls))
check("no image is ever removed", not d.issued("docker", "rmi")
      and not d.issued("docker", "image", "rm"), str(d.calls))

dry = Fake()
rep = dv.container_sweep(dry_run=True, runner=dry, containers=CONTAINERS, volumes=VOLUMES)
check("--dry-run issues no docker mutation at all", dry.calls == [], str(dry.calls))

nod = Fake({("docker", "info"): (1, "", "cannot connect")})
rep = dv.container_sweep(runner=nod)
check("no docker daemon decides nothing and deletes nothing",
      not rep["deleted"] and rep["notes"], str(rep))

torn = Fake({("docker", "info"): (0, "27.0\n", ""), ("docker", "ps"): (0, "c1\tonlytwo\n", "")})
_, err = attempt(lambda: dv.container_sweep(runner=torn))
check("an unparseable `docker ps` row raises rather than being skipped",
      isinstance(err, dv.DeviceError), repr(err))

# A container whose volumes the sweep just released must not keep them alive.
seq = Fake({("docker", "rm"): (0, "", ""), ("docker", "volume", "rm"): (0, "", "")})
rep = dv.container_sweep(runner=seq, containers=[CONTAINERS[1]],
                         volumes=["act-ci-lint-guards--fmt--clippy-e3c6f0fd"])
check("a volume is reaped in the same pass as the container that held it",
      len(rep["deleted"]) == 2, str(rep["deleted"]))

# ------------------------------------------------------------ idb companions

GONE = "0B1C2D3E-0000-4000-8000-00000000DEAD"
PS = ("  501 /opt/homebrew/bin/idb_companion --udid " + GONE + " --grpc-domain-sock /tmp/a --only simulator\n"
      "  502 /opt/homebrew/bin/idb_companion --udid AAAA1111-0000-4000-8000-000000000001 --only simulator\n"
      "  503 /opt/homebrew/bin/idb_companion --udid=BBBB2222-0000-4000-8000-000000000002\n"
      "  504 /opt/homebrew/bin/idb_companion --notify 1\n"
      "  505 /usr/bin/python3 /x/not_idb_companion.py --udid " + GONE + "\n"
      "  506 /bin/zsh -c idb_companion --udid " + GONE + "\n")
COMP_DEVICES = [dev(OWN_PHONE,"AAAA1111-0000-4000-8000-000000000001", "Booted"),
                dev("cas-sim-phone-ui-111", "BBBB2222-0000-4000-8000-000000000002", "Booted")]
found = dv.list_companions(Fake({(lanetest.PS, "-Ao"): (0, PS, "")}))
check("only processes whose program IS idb_companion are listed",
      [c["pid"] for c in found] == [501, 502, 503, 504], str(found))
check("both `--udid X` and `--udid=X` are read",
      found[0]["udid"] == GONE and found[2]["udid"].startswith("BBBB2222"), str(found))

killed = []
rep = dv.companion_sweep(companions=found, devices=COMP_DEVICES, kill=killed.append)
check("a companion whose simulator is gone is stopped", killed == [501], str(killed))
check("a companion of the developer's own simulator is kept",
      any("502" in label for label, _ in rep["kept"]), str(rep["kept"]))
check("a companion of a live lane simulator is kept",
      any("503" in label for label, _ in rep["kept"]), str(rep["kept"]))
check("a companion naming no simulator is kept",
      any("504" in label and why.endswith(dv.NOT_OURS) for label, why in rep["kept"]),
      str(rep["kept"]))

killed = []
rep = dv.companion_sweep(dry_run=True, companions=found, devices=COMP_DEVICES, kill=killed.append)
check("--dry-run stops no companion and still reports it",
      killed == [] and len(rep["deleted"]) == 1, f"{killed} {rep['deleted']}")

OTHER_GONE = "0C1C2D3E-0000-4000-8000-00000000DEAD"
two_gone = found + [{"pid": 507, "udid": OTHER_GONE}]
killed = []
rep = dv.companion_sweep(companions=two_gone, devices=COMP_DEVICES, kill=killed.append,
                         only_udids=[GONE])
check("only_udids stops only those simulators' companions, not another orphan",
      killed == [501], str(killed))
killed = []
rep = dv.companion_sweep(dry_run=True, companions=found, kill=killed.append,
                         devices=COMP_DEVICES + [dev("cas-sim-x-1", GONE, "Shutdown")],
                         only_udids=[GONE])
check("a dry run counts only_udids gone, so it says the companion a real release stops",
      killed == [] and [label for label, _ in rep["deleted"]] == [
          f"idb_companion pid 501 ({GONE})"], str(rep))
check("only_udids naming no live companion reads no device list",
      dv.companion_sweep(companions=found, only_udids=[OTHER_GONE],
                         runner=Fake({}))["deleted"] == [], "")

_, err = attempt(lambda: dv.companion_sweep(
    runner=Fake({(lanetest.PS, "-Ao"): (0, PS, ""),
                 ("xcrun", "simctl"): (1, "", "simctl broke")})))
check("an unusable device listing raises: with no list, every companion would look orphaned",
      isinstance(err, dv.DeviceError), repr(err))


def refuse(pid):
    raise dv.DeviceError(f"kill {pid}: not permitted")


rep = dv.companion_sweep(companions=found, devices=COMP_DEVICES, kill=refuse)
check("a companion that cannot be stopped is reported as failed, not as stopped",
      len(rep["failed"]) == 1 and not rep["deleted"], str(rep))

for name, ok, detail in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}" + ("" if ok else f"\n        {detail}"))
print("RESULT:", "PASS" if all(ok for _, ok, _ in checks) else "FAIL")
sys.exit(0 if all(ok for _, ok, _ in checks) else 1)
