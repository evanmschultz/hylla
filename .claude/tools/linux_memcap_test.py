"""Pure external-boundary tests. Real Docker/cgroup/OOM acceptance remains owed."""

import copy
import json
from pathlib import Path
import time
import unittest
from unittest.mock import patch

import linux_memcap_fixture as fixture
import linux_memcap_owner as owner

IMAGE = "example.invalid/python@sha256:" + "a" * 64
CID = "b" * 64
TOKEN = "c" * 32
SOURCE = Path("/fixture-source/linux_memcap_fixture.py")


def item(status="created"):
    return {"Id": CID, "Image": "sha256:" + "d" * 64, "Platform": "linux",
            "Config": {"Labels": {owner.LABEL: TOKEN}, "User": "65534:65534",
                       "Image": IMAGE, "Entrypoint": ["python3"],
                       "Cmd": ["-I", "-B", "/fixture.py", "under"]},
            "HostConfig": {"ReadonlyRootfs": True, "NetworkMode": "none", "Init": True,
                           "PidsLimit": 32, "Memory": 512 * fixture.MIB,
                           "MemorySwap": 512 * fixture.MIB, "CgroupnsMode": "private",
                           "Privileged": False, "AutoRemove": False, "CapDrop": ["ALL"],
                           "SecurityOpt": ["no-new-privileges=true"], "IpcMode": "private"},
            "Mounts": [{"Type": "bind", "Source": str(SOURCE),
                        "Destination": "/fixture.py", "RW": False}],
            "State": {"Status": status, "Running": status == "running",
                      "ExitCode": 0, "OOMKilled": False}}


def image_info():
    return {"Os": "linux", "Architecture": "arm64", "Id": "sha256:" + "d" * 64,
            "RepoDigests": [IMAGE]}


def guest(case="under"):
    effective = {"memory.max": str(owner.CASES[case] * fixture.MIB),
                 "memory.swap.max": "0", "pids.max": "32", "events": {"oom_kill": 0}}
    final = copy.deepcopy(effective)
    over = case in ("over", "aggregate")
    final["events"]["oom_kill"] = int(over)
    rows = [{"event": "initial", "case": case, "effective": effective}]
    if not over:
        rows.append({"event": "barrier", "retained_mib": 256 if case == "under" else 640,
                     "effective": effective})
    rows.append({"event": "result", "case": case, "success": True,
                 "released": not over, "effective": final,
                 "child_statuses": ([9, 0] if case == "aggregate" else [9] if over else [0])})
    return "\n".join(json.dumps(row) for row in rows)


class DockerStub:
    """Only the Docker boundary is replaced, not owner lifecycle logic."""

    def __init__(self, fail_start=False, lost_create=False):
        self.commands = []
        self.state = "created"
        self.fail_start = fail_start
        self.lost_create = lost_create

    def call(self, args, deadline=None):
        self.commands.append(args)
        command = args[0]
        if command == "image":
            out = json.dumps([image_info()])
        elif command == "create":
            if self.lost_create:
                raise owner.OwnerError("lost create response")
            out = CID
        elif command == "inspect":
            out = json.dumps([item(self.state)])
        elif command == "start":
            self.state = "running" if self.fail_start else "exited"
            if self.fail_start:
                raise owner.OwnerError("start client timeout after dispatch")
            out = CID
        elif command == "stop":
            self.state = "exited"
            out = CID
        elif command == "wait":
            out = "0"
        elif command == "logs":
            out = guest()
        elif command == "ps":
            out = CID
        elif command == "rm":
            out = CID
        else:
            raise AssertionError(args)
        return 0, out.encode(), b""


class ProtocolTests(unittest.TestCase):
    def test_fixed_payloads_and_tasks(self):
        self.assertEqual(fixture.CASES, {"under": (1, 256, 512), "over": (1, 640, 512),
                                      "reference": (1, 640, 1024), "aggregate": (2, 320, 512)})
        for workers, payload, _ in fixture.CASES.values():
            self.assertLessEqual(workers, 2)
            self.assertEqual(payload % 32, 0)

    def test_no_missing_or_tag_image_fallback(self):
        for image in ("", "python:latest", "python:3.14", "x@sha256:bad"):
            with self.assertRaises(owner.OwnerError):
                owner.inputs(image, "linux/arm64", "under")
        owner.inputs(IMAGE, "linux/arm64", "under")
        with self.assertRaises(owner.OwnerError):
            owner.inputs(IMAGE, "darwin/arm64", "under")

    def test_literal_create_template(self):
        args = owner.create_args(IMAGE, "linux/arm64", "aggregate", SOURCE, TOKEN)
        self.assertIn("--pull=never", args)
        self.assertNotIn("--rm", args)
        self.assertEqual(args[args.index("--memory") + 1], str(512 * fixture.MIB))
        self.assertEqual(args[args.index("--memory-swap") + 1], str(512 * fixture.MIB))
        self.assertEqual(args[args.index("--pids-limit") + 1], "32")
        self.assertEqual(args[-5:], [IMAGE, "-I", "-B", "/fixture.py", "aggregate"])

    def test_effective_validation_control_and_mutants(self):
        owner.validate(item(), IMAGE, "linux/arm64", "under", SOURCE, image_info())
        for key, value in (("ReadonlyRootfs", False), ("MemorySwap", -1),
                           ("PidsLimit", 0), ("NetworkMode", "host"),
                           ("Privileged", True), ("Tmpfs", {"/tmp": "rw"})):
            mutant = item()
            mutant["HostConfig"][key] = value
            with self.subTest(key=key), self.assertRaises(owner.OwnerError):
                owner.validate(mutant, IMAGE, "linux/arm64", "under", SOURCE, image_info())
        mutant = item()
        mutant["Mounts"][0]["RW"] = True
        with self.assertRaises(owner.OwnerError):
            owner.validate(mutant, IMAGE, "linux/arm64", "under", SOURCE, image_info())

    def test_oom_is_not_exit_137(self):
        for case in owner.CASES:
            owner.evidence(guest(case), case, item("exited")["State"])
        state = item("exited")["State"]
        state.update(ExitCode=137, OOMKilled=False)
        with self.assertRaises(owner.OwnerError):
            owner.evidence(guest("over"), "over", state)
        rows = [json.loads(line) for line in guest("over").splitlines()]
        rows[-1]["effective"]["events"]["oom_kill"] = 0
        with self.assertRaises(owner.OwnerError):
            owner.evidence("\n".join(map(json.dumps, rows)), "over", item("exited")["State"])

    def test_missing_cgroup_and_retention_fail_closed(self):
        rows = [json.loads(line) for line in guest().splitlines()]
        rows[1]["retained_mib"] = 255
        with self.assertRaises(owner.OwnerError):
            owner.evidence("\n".join(map(json.dumps, rows)), "under", item("exited")["State"])
        with patch.object(fixture.sys, "platform", "darwin"):
            with self.assertRaises(fixture.FixtureError):
                fixture.snapshot("under")

    def run_owner(self, stub, cleanup=False):
        return owner.lifecycle(stub, IMAGE, "linux/arm64", "under", SOURCE, TOKEN,
                               time.monotonic() + 120, cleanup)

    def test_retained_by_default_and_explicit_cleanup(self):
        stub = DockerStub()
        report = self.run_owner(stub)
        self.assertTrue(report["success"])
        self.assertIn("retained", report["cleanup"])
        self.assertFalse(any(args[0] == "rm" for args in stub.commands))
        stub = DockerStub()
        self.assertEqual(self.run_owner(stub, True)["cleanup"], "explicitly removed")
        index = next(i for i, args in enumerate(stub.commands) if args[0] == "rm")
        self.assertEqual(stub.commands[index - 1], ["inspect", "--type", "container", CID])

    def test_start_timeout_stops_only_exact_owned_container(self):
        stub = DockerStub(fail_start=True)
        report = self.run_owner(stub)
        self.assertFalse(report["success"])
        self.assertIn(["stop", "--time", "2", CID], stub.commands)
        self.assertFalse(any(args[0] == "rm" for args in stub.commands))

    def test_lost_create_recovers_by_unique_token_then_full_id(self):
        stub = DockerStub(lost_create=True)
        report = self.run_owner(stub)
        self.assertEqual(report["cid"], CID)
        self.assertIn(["ps", "-aq", "--no-trunc", "--filter", f"label={owner.LABEL}={TOKEN}"],
                      stub.commands)

    def test_wrong_token_never_stops_or_removes(self):
        stub = DockerStub()
        original = stub.call

        def changed(args, deadline=None):
            code, out, err = original(args, deadline)
            if args[0] == "inspect":
                data = json.loads(out)
                data[0]["Config"]["Labels"][owner.LABEL] = "not-owned"
                out = json.dumps(data).encode()
            return code, out, err

        stub.call = changed
        report = self.run_owner(stub, True)
        self.assertFalse(report["success"])
        self.assertIn("unresolved", report["cleanup"])
        self.assertFalse(any(args[0] in ("stop", "rm") for args in stub.commands))

    def test_expired_client_deadline_does_not_spawn(self):
        runner = owner.Runner(time.monotonic() - 1)
        with patch.object(owner.subprocess, "Popen") as spawn:
            with self.assertRaises(owner.OwnerError):
                runner.call(["inspect", CID])
            spawn.assert_not_called()


if __name__ == "__main__":
    unittest.main()
