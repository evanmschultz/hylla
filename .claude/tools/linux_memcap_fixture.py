"""Finite Linux-only allocations; cgroup evidence, not exit 137, attributes OOM.

This fixture is not a host guard. Run only through the separately approved owner.
"""

import argparse
import json
import os
from pathlib import Path
import selectors
import signal
import socket
import sys
import time

MIB = 1024 * 1024
CASES = {"under": (1, 256, 512), "over": (1, 640, 512),
         "reference": (1, 640, 1024), "aggregate": (2, 320, 512)}
CGROUP = Path("/sys/fs/cgroup")
SECONDS = 40
MAX_LINE = 2048


class FixtureError(RuntimeError):
    pass


def snapshot(case):
    if sys.platform != "linux":
        raise FixtureError("Linux required; no platform substitution")
    # A private cgroup namespace makes these files the container's own limits.
    membership = Path("/proc/self/cgroup").read_text()
    if membership.strip() != "0::/":
        raise FixtureError("private unified cgroup root required")
    values = {}
    for name in ("memory.max", "memory.swap.max", "pids.max", "memory.events"):
        with (CGROUP / name).open("r") as stream:
            text = stream.read(4097)
        if len(text) > 4096:
            raise FixtureError("cgroup evidence exceeds budget")
        values[name] = text.strip()
    if values["memory.max"] != str(CASES[case][2] * MIB):
        raise FixtureError("effective memory limit mismatch")
    if values["memory.swap.max"] != "0" or values["pids.max"] != "32":
        raise FixtureError("effective swap/task limit mismatch")
    try:
        events = dict(line.split() for line in values["memory.events"].splitlines())
        values["events"] = {key: int(value) for key, value in events.items()}
        if any(value < 0 for value in values["events"].values()):
            raise ValueError("negative event")
        for key in ("oom", "oom_kill"):
            values["events"][key]
    except (ValueError, KeyError) as exc:
        raise FixtureError("missing/malformed OOM evidence") from exc
    return values


def emit(event, **values):
    print(json.dumps({"event": event, **values}, separators=(",", ":")), flush=True)


def allocate(channel, target_mib, deadline):
    blocks = []
    try:
        for held in range(32, target_mib + 1, 32):
            if time.monotonic() >= deadline:
                raise FixtureError("allocation deadline")
            block = bytearray(32 * MIB)
            for offset in range(0, len(block), 4096):
                block[offset] = 1
            blocks.append(block)
            channel.sendall((json.dumps({"held_mib": held}) + "\n").encode())
        channel.sendall(b'{"retained":true}\n')
        channel.settimeout(max(0.001, deadline - time.monotonic()))
        # Parent EOF releases retained memory even when the supervisor fails.
        command = channel.recv(1)
        if command not in (b"R", b""):
            raise FixtureError("invalid release")
        os._exit(0)
    except BaseException:
        os._exit(70)


def reap(children, deadline):
    for item in children:
        item["socket"].close()
    while any(item["status"] is None for item in children):
        for item in children:
            if item["status"] is None:
                pid, status = os.waitpid(item["pid"], os.WNOHANG)
                if pid:
                    item["status"] = status
        if time.monotonic() >= deadline:
            break
        if any(item["status"] is None for item in children):
            time.sleep(0.01)
    for item in children:
        if item["status"] is None:
            os.kill(item["pid"], signal.SIGKILL)
    while any(item["status"] is None for item in children):
        for item in children:
            if item["status"] is None:
                pid, status = os.waitpid(item["pid"], os.WNOHANG)
                if pid:
                    item["status"] = status
        if time.monotonic() >= deadline + 1:
            raise FixtureError("exact child reap unresolved")
        time.sleep(0.01)


def run(case):
    deadline = time.monotonic() + SECONDS
    initial = snapshot(case)
    emit("initial", case=case, effective=initial)
    children = []
    selector = selectors.DefaultSelector()
    success = False
    released = False
    final = None
    try:
        for _ in range(CASES[case][0]):
            parent, child = socket.socketpair()
            try:
                pid = os.fork()
            except BaseException:
                parent.close()
                child.close()
                raise
            if pid == 0:
                parent.close()
                selector.close()
                for item in children:
                    item["socket"].close()
                child.settimeout(max(0.001, deadline - time.monotonic()))
                allocate(child, CASES[case][1], deadline - 3)
            child.close()
            parent.setblocking(False)
            item = {"pid": pid, "socket": parent, "buffer": b"", "held": 0,
                    "retained": False, "status": None}
            children.append(item)
            selector.register(parent, selectors.EVENT_READ, item)
        while time.monotonic() < deadline - 3:
            for key, _ in selector.select(0.05):
                item = key.data
                chunk = item["socket"].recv(MAX_LINE)
                if not chunk:
                    selector.unregister(item["socket"])
                    continue
                item["buffer"] += chunk
                if len(item["buffer"]) > MAX_LINE:
                    raise FixtureError("child output budget")
                while b"\n" in item["buffer"]:
                    line, item["buffer"] = item["buffer"].split(b"\n", 1)
                    message = json.loads(line)
                    if message == {"retained": True}:
                        if item["held"] != CASES[case][1] or item["retained"]:
                            raise FixtureError("invalid retention barrier")
                        item["retained"] = True
                    elif message == {"held_mib": item["held"] + 32}:
                        item["held"] += 32
                        if item["held"] > CASES[case][1]:
                            raise FixtureError("allocation beyond finite payload")
                    else:
                        raise FixtureError("invalid child progress")
                    emit("checkpoint", pid=item["pid"], progress=message,
                         effective=snapshot(case))
            for item in children:
                if item["status"] is None:
                    pid, status = os.waitpid(item["pid"], os.WNOHANG)
                    if pid:
                        item["status"] = status
            if not released and all(item["retained"] for item in children):
                emit("barrier", retained_mib=sum(item["held"] for item in children),
                     effective=snapshot(case))
                for item in children:
                    item["socket"].sendall(b"R")
                released = True
            if any(item["status"] is not None for item in children):
                if case in ("over", "aggregate"):
                    break
                if all(item["status"] is not None for item in children):
                    break
        else:
            raise FixtureError("fixture deadline")
        final = snapshot(case)
        delta = final["events"]["oom_kill"] - initial["events"]["oom_kill"]
        killed = any(item["status"] is not None and os.WIFSIGNALED(item["status"])
                     and os.WTERMSIG(item["status"]) == signal.SIGKILL for item in children)
        if case in ("over", "aggregate"):
            success = killed and delta > 0 and not released
        else:
            success = released and delta == 0 and all(item["status"] == 0 for item in children)
    finally:
        selector.close()
        reap(children, deadline - 1)
    emit("result", case=case, success=success, released=released, effective=final,
         child_statuses=[item["status"] for item in children])
    return 0 if success else 1


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("case", choices=CASES)
    args = parser.parse_args()
    try:
        sys.exit(run(args.case))
    except Exception as exc:
        emit("error", error=str(exc)[:300])
        sys.exit(1)
