"""devices.py against FAKE simctl and docker: what it reaps, what it refuses, and what it never sees.

Nothing here runs simctl or docker. Every case drives the same decision functions the real sweep
drives, through a recorded command runner, so a test can assert that a mutating argv was NEVER
issued — which is the only way to prove a refusal rather than a quiet no-op.

The fixtures are this host's measured state, names included: the developer's booted `iPhone 17 Pro`,
the orphaned `hylla-selfpair-wt`, the three running `act-ci-*` containers, and the dangling
`hylla-lin-target` volume holding 4.07 GiB of Linux cargo output.
"""

import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import devices as dv  # noqa: E402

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

for foreign in ("iPhone 17 Pro", "hylla-selfpair-wt", "selfpair-iphone17", "cas-sim-nopid",
                "cas-sim--7", "Xcas-sim-job-7"):
    check(f"{foreign!r} does not parse as a device this tool minted",
          dv.parse_sim(foreign) is None, repr(dv.parse_sim(foreign)))

# --------------------------------------------------------- simulator refusal

FLEET = [
    dev("iPhone 17 Pro", "U-DEVPRO", "Booted"),
    dev("iPhone 17e", "U-DEV17E", "Booted"),
    dev("hylla-selfpair-wt", "U-ORPHAN", "Booted"),
    dev("cas-sim-phoneui-%d" % LIVE_PID, "U-LIVE", "Booted"),
    dev("cas-sim-killed-job-%d" % DEAD_PID, "U-DEAD", "Booted"),
    dev("iPhone 12 mini", "U-STALE", "Shutdown", "iOS 16.0", available=False),
]

fake = Fake({("xcrun", "simctl", "shutdown"): (0, "", ""), ("xcrun", "simctl", "delete"): (0, "", "")})
rep = dv.sim_sweep(runner=fake, live=live, devices=FLEET)
deleted = [label for label, _ in rep["deleted"]]
kept = {label.split(" (")[0]: why for label, why in rep["kept"]}

check("a KILLED job's booted simulator is reaped", any("U-DEAD" in d for d in deleted), str(deleted))
check("a LIVE job's simulator is refused", "cas-sim-phoneui-%d" % LIVE_PID in kept,
      str(sorted(kept)))
check("the developer's booted iPhone 17 Pro is refused", "iPhone 17 Pro" in kept, str(sorted(kept)))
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
rep = dv.sim_sweep(dry_run=True, runner=dry, live=live, devices=FLEET)
check("--dry-run issues no simctl mutation at all", dry.calls == [], str(dry.calls))
check("--dry-run still names what it would delete", len(rep["deleted"]) == 1, str(rep["deleted"]))

rel = Fake({("xcrun", "simctl", "shutdown"): (0, "", ""), ("xcrun", "simctl", "delete"): (0, "", "")})
rep = dv.sim_sweep(runner=rel, live=live, devices=FLEET, only_job="phoneui")
check("`sim release <job>` KEEPS its own device while the owner pid lives",
      not rep["deleted"] and rel.issued("xcrun", "simctl", "delete") == [], str(rep["deleted"]))
rel = Fake({("xcrun", "simctl", "shutdown"): (0, "", ""), ("xcrun", "simctl", "delete"): (0, "", "")})
rep = dv.sim_sweep(runner=rel, live=live, devices=FLEET, only_job="killed-job")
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
rep = dv.sim_sweep(runner=fail, live=live, devices=[FLEET[4]])
check("a failed delete is reported, not silently counted as reaped",
      rep["failed"] and not rep["deleted"], str(rep))

bad = Fake({("xcrun", "simctl", "list"): (0, "not json", "")})
_, err = attempt(lambda: dv.list_devices(bad))
check("an unparseable simctl listing raises rather than deciding anything",
      isinstance(err, dv.DeviceError), repr(err))

absent = Fake({("xcrun", "simctl", "list"): (127, "", "no xcrun")})
_, err = attempt(lambda: dv.list_devices(absent))
check("an absent simctl raises rather than reporting an empty fleet",
      isinstance(err, dv.DeviceError), repr(err))

good = Fake({("xcrun", "simctl", "list"): (0, json.dumps(
    {"devices": {"iOS 27.0": [{"name": "A", "udid": "U-A", "state": "Booted", "isAvailable": True}]}}), "")})
check("a well-formed listing is parsed into one device",
      dv.list_devices(good) == [{"name": "A", "udid": "U-A", "state": "Booted",
                                 "runtime": "iOS 27.0", "available": True}], str(dv.list_devices(good)))

mk = Fake({("xcrun", "simctl", "create"): (0, "U-NEW\n", ""),
           ("xcrun", "simctl", "boot"): (1, "", "boot failed")})
_, err = attempt(lambda: dv.sim_create("j", "iPhone 17", "iOS 27.0", boot=True, runner=mk))
check("a device that fails to boot is deleted rather than left behind",
      isinstance(err, dv.DeviceError) and mk.issued("xcrun", "simctl", "delete"),
      f"{err!r} {mk.calls}")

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

for name, ok, detail in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}" + ("" if ok else f"\n        {detail}"))
print("RESULT:", "PASS" if all(ok for _, ok, _ in checks) else "FAIL")
sys.exit(0 if all(ok for _, ok, _ in checks) else 1)
