"""Author-only Docker lifecycle proposal; no image is approved by this module.

An explicit digest and platform are required. Results go only to stdout. Retained
containers need a separately approved cleanup action; no prune or implicit removal.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import selectors
import subprocess
import time
import uuid

CASES = {"under": 512, "over": 512, "reference": 1024, "aggregate": 512}
LABEL = "hylla.memcap.owner"
CID = re.compile(r"[0-9a-f]{64}\Z")
IMAGE = re.compile(r"[a-z0-9][a-z0-9._:/-]*@sha256:[0-9a-f]{64}\Z")
PLATFORMS = ("linux/amd64", "linux/arm64")
BUDGET = 128 * 1024
OVERALL = 120


class OwnerError(RuntimeError):
    pass


class Runner:
    """Bound all client pipes incrementally, including failed Docker clients."""

    def __init__(self, deadline):
        self.deadline = deadline
        self.remaining = BUDGET

    def call(self, args, deadline=None):
        end = min(self.deadline, deadline if deadline is not None else self.deadline,
                  time.monotonic() + 12)
        if time.monotonic() >= end or self.remaining <= 0:
            raise OwnerError("client time/output budget exhausted")
        process = subprocess.Popen(["docker", *args], stdin=subprocess.DEVNULL,
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                   close_fds=True)
        output = [bytearray(), bytearray()]
        selector = selectors.DefaultSelector()
        try:
            for index, stream in enumerate((process.stdout, process.stderr)):
                os.set_blocking(stream.fileno(), False)
                selector.register(stream, selectors.EVENT_READ, index)
            while selector.get_map() or process.poll() is None:
                if time.monotonic() >= end:
                    raise OwnerError("Docker client deadline; container outcome unknown")
                for key, _ in selector.select(min(0.05, max(0, end - time.monotonic()))):
                    chunk = os.read(key.fileobj.fileno(), min(4096, self.remaining + 1))
                    if not chunk:
                        selector.unregister(key.fileobj)
                        continue
                    self.remaining -= len(chunk)
                    if self.remaining < 0:
                        raise OwnerError("Docker client incremental output budget exceeded")
                    output[key.data].extend(chunk)
            return process.returncode, bytes(output[0]), bytes(output[1])
        finally:
            selector.close()
            for stream in (process.stdout, process.stderr):
                stream.close()
            if process.poll() is None:
                # Killing the client does not assert that its container stopped.
                process.kill()
            try:
                process.wait(timeout=max(0.001, min(1, self.deadline - time.monotonic())))
            except subprocess.TimeoutExpired as exc:
                raise OwnerError("Docker client reap unresolved") from exc


def checked(runner, args, deadline=None):
    code, out, err = runner.call(args, deadline)
    if code != 0:
        raise OwnerError(f"Docker client {args[0]} exit {code}: {err[:500]!r}")
    return out.decode("utf-8", errors="strict")


def inputs(image, platform, case):
    if not image or not IMAGE.fullmatch(image):
        raise OwnerError("missing approved image: repository@sha256 digest required")
    if platform not in PLATFORMS or case not in CASES:
        raise OwnerError("fixed platform and case required")


def create_args(image, platform, case, fixture, token):
    inputs(image, platform, case)
    if not re.fullmatch(r"[0-9a-f]{32}", token):
        raise OwnerError("invalid ownership token")
    source = str(fixture)
    if any(char in source for char in (",", "\n", "\r")):
        raise OwnerError("fixture path is not representable as a literal mount")
    limit = str(CASES[case] * 1024 * 1024)
    return ["create", "--pull=never", "--platform", platform,
            "--label", f"{LABEL}={token}", "--read-only", "--user", "65534:65534",
            "--cap-drop", "ALL", "--security-opt", "no-new-privileges=true",
            "--network", "none", "--init", "--pids-limit", "32",
            "--memory", limit, "--memory-swap", limit, "--cgroupns", "private",
            "--mount", f"type=bind,source={source},target=/fixture.py,readonly",
            "--entrypoint", "python3", image, "-I", "-B", "/fixture.py", case]


def inspect(runner, cid, token, deadline=None):
    if not CID.fullmatch(cid):
        raise OwnerError("immutable full container ID required")
    data = json.loads(checked(runner, ["inspect", "--type", "container", cid], deadline))
    if not isinstance(data, list) or len(data) != 1:
        raise OwnerError("ambiguous inspect result")
    item = data[0]
    if item.get("Id") != cid or item.get("Config", {}).get("Labels", {}).get(LABEL) != token:
        raise OwnerError("container ID/owner token mismatch")
    return item


def validate(item, image, platform, case, fixture, image_info):
    host, config = item["HostConfig"], item["Config"]
    limit = CASES[case] * 1024 * 1024
    expected = {"ReadonlyRootfs": True, "NetworkMode": "none", "Init": True,
                "PidsLimit": 32, "Memory": limit, "MemorySwap": limit,
                "CgroupnsMode": "private", "Privileged": False, "AutoRemove": False}
    if any(host.get(key) != value for key, value in expected.items()):
        raise OwnerError("effective resource/isolation mismatch")
    if host.get("CapDrop") != ["ALL"] or host.get("CapAdd") not in (None, []):
        raise OwnerError("effective capabilities mismatch")
    if host.get("SecurityOpt") != ["no-new-privileges=true"]:
        raise OwnerError("effective security options mismatch")
    for field in ("Binds", "Tmpfs", "Devices", "DeviceRequests", "VolumesFrom"):
        if host.get(field):
            raise OwnerError("unexpected host attachment")
    if host.get("PidMode") or host.get("IpcMode") not in ("private", ""):
        raise OwnerError("shared process/IPC namespace refused")
    if (config.get("User") != "65534:65534" or config.get("Image") != image
            or config.get("Entrypoint") != ["python3"]
            or config.get("Cmd") != ["-I", "-B", "/fixture.py", case]
            or config.get("Volumes") or config.get("Healthcheck")):
        raise OwnerError("effective command/user/image mismatch or image side effects")
    mounts = item.get("Mounts", [])
    if (len(mounts) != 1 or mounts[0].get("Type") != "bind"
            or mounts[0].get("Source") != str(fixture)
            or mounts[0].get("Destination") != "/fixture.py"
            or mounts[0].get("RW") is not False):
        raise OwnerError("only readonly fixture mount allowed")
    if (item.get("Platform") != "linux" or image_info.get("Os") != "linux"
            or image_info.get("Architecture") != platform.split("/")[1]
            or item.get("Image") != image_info.get("Id")
            or image not in image_info.get("RepoDigests", [])):
        raise OwnerError("resolved image/platform mismatch")
    if item["State"].get("Status") != "created":
        raise OwnerError("container was not inert at validation")


def terminal(state):
    return (state.get("Status") == "exited" and state.get("Running") is False
            and type(state.get("ExitCode")) is int
            and type(state.get("OOMKilled")) is bool)


def evidence(text, case, state):
    if not terminal(state):
        raise OwnerError("terminal container/OOM evidence missing")
    rows = [json.loads(line) for line in text.splitlines()]
    if len(rows) > 100 or not rows or rows[0].get("event") != "initial":
        raise OwnerError("missing/bounded guest evidence")
    results = [row for row in rows if row.get("event") == "result"]
    if len(results) != 1 or rows[-1] != results[0]:
        raise OwnerError("missing unique final guest result")
    first, last = rows[0], results[0]
    if first.get("case") != case or last.get("case") != case or last.get("success") is not True:
        raise OwnerError("guest did not prove fixed case")
    limit = str(CASES[case] * 1024 * 1024)
    for row in rows:
        values = row.get("effective")
        if values is None or (values.get("memory.max"), values.get("memory.swap.max"),
                              values.get("pids.max")) != (limit, "0", "32"):
            raise OwnerError("missing effective checkpoint evidence")
    delta = last["effective"]["events"]["oom_kill"] - first["effective"]["events"]["oom_kill"]
    statuses = last.get("child_statuses")
    if not isinstance(statuses, list) or len(statuses) != (2 if case == "aggregate" else 1):
        raise OwnerError("missing exact child outcomes")
    if state["ExitCode"] != 0:
        raise OwnerError("container failed; client success/137 alone is not OOM attribution")
    if case in ("over", "aggregate"):
        if delta <= 0 or last.get("released") is not False or 9 not in statuses:
            raise OwnerError("guest OOM attribution missing")
    else:
        barriers = [row for row in rows if row.get("event") == "barrier"]
        target = 256 if case == "under" else 640
        if (delta != 0 or state["OOMKilled"] or statuses != [0]
                or last.get("released") is not True or len(barriers) != 1
                or barriers[0].get("retained_mib") != target):
            raise OwnerError("retained control not proven")
    return {"container_exit": state["ExitCode"], "OOMKilled": state["OOMKilled"],
            "guest_oom_kill_delta": delta, "case": case}


def recover(runner, token, deadline):
    text = checked(runner, ["ps", "-aq", "--no-trunc", "--filter", f"label={LABEL}={token}"], deadline)
    ids = text.splitlines()
    if len(ids) != 1 or not CID.fullmatch(ids[0]):
        raise OwnerError("create response lost; exact ownership recovery unresolved")
    inspect(runner, ids[0], token, deadline)
    return ids[0]


def lifecycle(runner, image, platform, case, fixture, token, deadline, cleanup=False):
    report = {"owner_token": token, "cid": None, "success": False,
              "cleanup": "unresolved", "error": None}
    cid = None
    attempted = False
    normal = deadline - 20
    try:
        info = json.loads(checked(runner, ["image", "inspect", image], normal))
        if not isinstance(info, list) or len(info) != 1:
            raise OwnerError("exact local image missing")
        args = create_args(image, platform, case, fixture, token)
        attempted = True
        text = checked(runner, args, normal).strip()
        if not CID.fullmatch(text):
            raise OwnerError("create did not return immutable full CID")
        cid = text
        report["cid"] = cid
        item = inspect(runner, cid, token, normal)
        validate(item, image, platform, case, fixture, info[0])
        report["effective_config"] = {key: item[key] for key in ("Id", "Image", "HostConfig", "Mounts")}
        checked(runner, ["start", cid], normal)
        # Polling keeps each Docker invocation short; no attach with unbounded pipes.
        while time.monotonic() < normal:
            item = inspect(runner, cid, token, normal)
            if terminal(item["State"]):
                break
            if item["State"].get("Status") not in ("running", "created"):
                raise OwnerError("unexpected lifecycle state")
            time.sleep(min(0.1, max(0, normal - time.monotonic())))
        else:
            raise OwnerError("container deadline")
        waited = checked(runner, ["wait", cid], normal).strip()
        if waited != str(item["State"]["ExitCode"]):
            raise OwnerError("Docker wait/container exit mismatch")
        report["terminal"] = item["State"]
        logs = checked(runner, ["logs", cid], normal)
        report["guest_log"] = logs
        report["evidence"] = evidence(logs, case, item["State"])
        report["success"] = True
    except Exception as exc:
        report["error"] = str(exc)[:700]
    finally:
        try:
            if cid is None and attempted:
                cid = recover(runner, token, deadline)
                report["cid"] = cid
            if cid is not None:
                item = inspect(runner, cid, token, deadline)
                if item["State"].get("Running"):
                    checked(runner, ["stop", "--time", "2", cid], deadline)
                    item = inspect(runner, cid, token, deadline)
                report["terminal_after_cleanup"] = item["State"]
                if not terminal(item["State"]) and item["State"].get("Status") != "created":
                    raise OwnerError("owned container not stopped")
                if cleanup:
                    # Recheck the immutable ID and token immediately before removal.
                    inspect(runner, cid, token, deadline)
                    checked(runner, ["rm", cid], deadline)
                    report["cleanup"] = "explicitly removed"
                else:
                    report["cleanup"] = "retained; explicit approved cleanup action required"
            elif not attempted:
                report["cleanup"] = "no create attempted"
        except Exception as exc:
            report["cleanup"] = "unresolved: " + str(exc)[:500]
            report["success"] = False
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("case", choices=CASES)
    parser.add_argument("--approved-image", required=True)
    parser.add_argument("--platform", required=True, choices=PLATFORMS)
    parser.add_argument("--approved-cleanup", action="store_true",
                        help="use only with explicit removal approval for this run")
    args = parser.parse_args()
    inputs(args.approved_image, args.platform, args.case)
    fixture = Path(__file__).resolve().with_name("linux_memcap_fixture.py")
    pins = {name: hashlib.sha256(fixture.with_name(name).read_bytes()).hexdigest()
            for name in ("linux_memcap_fixture.py", "linux_memcap_owner.py", "linux_memcap_test.py")}
    deadline = time.monotonic() + OVERALL
    token = uuid.uuid4().hex
    report = lifecycle(Runner(deadline), args.approved_image, args.platform,
                       args.case, fixture, token, deadline, args.approved_cleanup)
    report["source_sha256"] = pins
    print(json.dumps(report, separators=(",", ":")))
    return 0 if report["success"] else 1


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as exc:
        print(json.dumps({"success": False, "error": str(exc)[:700]}))
        raise SystemExit(1)
