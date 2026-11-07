"""Report local io.hylla.* scheduled failures once, for session recovery.

    python3 -B .claude/tools/scheduled_runs.py [--no-record]

Exit 0: no new failures. Exit 1: named failure/card candidates. Exit 2: NOT READ;
no record advances. Empty discovery is not an all-clear. The record lives at
$HYLLA_SCHEDULED_RUNS_STATE (default ~/.cache/hylla/scheduled-runs.json).

launchctl(1), LEGACY SUBCOMMANDS/list, documents PID, last exit status and label.
The parser requires that three-column contract and its PID/Status/Label header.
Context7: /websites/keith_github_io_xcode-man-pages. Exact Darwin 27.2.0 format
evidence is unavailable; fake-boundary tests do not establish host acceptance.
"""

import datetime
import hashlib
import json
import os
import plistlib
import re
import subprocess
import sys
from xml.parsers.expat import ExpatError

STATE = os.environ.get("HYLLA_SCHEDULED_RUNS_STATE",
                       os.path.expanduser("~/.cache/hylla/scheduled-runs.json"))
TIMEOUT_S = 60
SWEEP_LABEL = "io.hylla.reap-sweep"
SUMMARY = re.compile(
    r"deleted \d+ paths, (?:\d+\.\d+ GiB|\?); cargo cleaned \d+ dirs, "
    r"(?:\d+\.\d+ GiB|\?); kept \d+; failed (\d+); leftover passes failed (\d+); "
    r"unknown \d+ \((?:\d+\.\d+ GiB|\?)\)")


class ReadError(RuntimeError):
    pass


def _load(state):
    try:
        with open(state, encoding="utf-8") as fh:
            data = json.load(fh)
    except FileNotFoundError:
        if os.path.lexists(state):
            raise ReadError(f"cannot read the record at {state}: dangling path") from None
        return set()
    except (OSError, ValueError) as e:
        raise ReadError(f"cannot read the record at {state}: {e}") from None
    checked = data.get("checked_at") if isinstance(data, dict) else None
    reported = data.get("reported") if isinstance(data, dict) else None
    try:
        at = datetime.datetime.fromisoformat(checked) if isinstance(checked, str) else None
    except ValueError:
        at = None
    if at is None or at.tzinfo is None or not isinstance(reported, list) \
            or not all(isinstance(r, str) for r in reported):
        raise ReadError(f"cannot read the record at {state}: want checked_at with a zone "
                        "and reported as a list of identities")
    return set(reported)


def _save(state, now, reported):
    os.makedirs(os.path.dirname(os.path.abspath(state)), exist_ok=True)
    tmp = state + ".tmp"
    with open(tmp, "w", encoding="utf-8") as fh:
        json.dump({"checked_at": now.isoformat(), "reported": sorted(reported)}, fh)
    os.replace(tmp, state)


def list_jobs(launchctl, timeout):
    try:
        p = subprocess.run([launchctl, "list"], capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        raise ReadError(f"launchctl ran past {timeout}s") from None
    except (OSError, UnicodeError) as e:
        raise ReadError(f"launchctl could not be read: {e}") from None
    if p.returncode:
        raise ReadError(f"launchctl exited {p.returncode}: {p.stderr.strip()}")
    if not p.stdout.endswith("\n"):
        raise ReadError("launchctl list: incomplete output")
    lines = p.stdout.splitlines()
    if not lines or lines[0].split() != ["PID", "Status", "Label"]:
        raise ReadError("launchctl list: missing PID Status Label header")
    jobs = {}
    for row in lines[1:]:
        fields = row.split()
        if len(fields) != 3:
            raise ReadError(f"launchctl list: malformed row {row!r}")
        pid, status, label = fields
        if not (pid == "-" or re.fullmatch(r"[1-9][0-9]*", pid)) \
                or not re.fullmatch(r"-?[0-9]+", status):
            raise ReadError(f"launchctl list: malformed row {row!r}")
        if label.startswith("io.hylla."):
            if label in jobs or not re.fullmatch(r"io\.hylla\.[A-Za-z0-9_.-]+", label):
                raise ReadError(f"launchctl list: duplicate or invalid label {label!r}")
            if pid != "-":
                raise ReadError(f"{label}: running; latest result is incomplete")
            jobs[label] = int(status)
    if not jobs:
        raise ReadError("launchctl list: no local io.hylla.* jobs discovered")
    if SWEEP_LABEL not in jobs:
        raise ReadError(f"launchctl list: required local {SWEEP_LABEL} job missing")
    return jobs


def _read_text(path):
    with open(path, encoding="utf-8") as fh:
        before = os.fstat(fh.fileno())
        text = fh.read()
        after = os.fstat(fh.fileno())
    current = os.stat(path)

    def identity(st):
        return st.st_dev, st.st_ino, st.st_size, st.st_mtime_ns

    if identity(before) != identity(after) or identity(after) != identity(current):
        raise ReadError(f"log changed while reading {path}")
    return text


def sweep_result(agents_dir):
    path = os.path.join(agents_dir, SWEEP_LABEL + ".plist")
    try:
        with open(path, "rb") as fh:
            declaration = plistlib.load(fh)
        if not isinstance(declaration, dict) or declaration.get("Label") != SWEEP_LABEL:
            raise ReadError(f"invalid sweep declaration at {path}")
        log = declaration.get("StandardOutPath")
        if not isinstance(log, str) or not os.path.isabs(log):
            raise ReadError(f"invalid StandardOutPath at {path}")
        stderr = declaration.get("StandardErrorPath")
        if stderr != log:
            raise ReadError(f"{path}: sweep stdout and stderr must share a declared log")
        text = _read_text(log)
    except (OSError, ValueError, plistlib.InvalidFileException, ExpatError) as e:
        raise ReadError(f"cannot read sweep declaration/log {path}: {e}") from None
    if not text.endswith("\n") or not text.strip():
        raise ReadError(f"{log}: latest sweep output is empty or incomplete")
    lines = text.splitlines()
    starts = [i for i, row in enumerate(lines) if row.startswith("HYLLA_SWEEP_START ")]
    if starts:
        latest = lines[starts[-1]:]
        if any(row.startswith("HYLLA_SWEEP") for row in latest[1:-1]):
            raise ReadError(f"{log}: malformed or interleaved sweep frame")
        start = re.fullmatch(r"HYLLA_SWEEP_START ([A-Za-z0-9_-]+)", latest[0])
        end = re.fullmatch(r"HYLLA_SWEEP_END ([A-Za-z0-9_-]+) ([0-9]+)", latest[-1])
        if not start or not end or start[1] != end[1]:
            raise ReadError(f"{log}: latest sweep has no matching completion")
        summaries = [SUMMARY.fullmatch(row) for row in latest[1:-1]]
        summaries = [match for match in summaries if match]
        if len(summaries) != 1:
            raise ReadError(f"{log}: latest sweep needs one complete summary")
        counts = tuple(map(int, summaries[0].groups()))
        failed = int(end[2]) != 0 or any(counts) or any(
            row.startswith(("FAILED ", "WARN ")) for row in latest[1:-1])
        return f"run:{start[1]}", failed, f"{log}: exit {end[2]}, failed counters {counts}"
    # A legacy log is usable only when its final line is a complete summary. Any
    # trailing output might belong to a newer run; clearing it would lose that run.
    match = SUMMARY.fullmatch(lines[-1])
    if not match or any(row.startswith("HYLLA_SWEEP") for row in lines):
        raise ReadError(f"{log}: latest output has no complete final sweep summary")
    counts = tuple(map(int, match.groups()))
    digest = hashlib.sha256(text.encode("utf-8")).hexdigest()
    return f"legacy:{digest}", any(counts), f"{log}: failed counters {counts}"


def report(launchctl="launchctl", state=STATE, now=None, record=True, timeout=TIMEOUT_S,
           agents_dir=None, out=print):
    now = now or datetime.datetime.now(datetime.timezone.utc)
    agents_dir = agents_dir or os.path.expanduser("~/Library/LaunchAgents")
    try:
        reported = _load(state)
        jobs = list_jobs(launchctl, timeout)
        failed = {}
        for label, status in sorted(jobs.items()):
            identity = f"{label}:exit:{status}"
            detail = f"last exit {status}"
            unhealthy = status != 0
            if label == SWEEP_LABEL:
                run, log_failed, log_detail = sweep_result(agents_dir)
                identity += ":" + run
                detail += "; " + log_detail
                unhealthy = unhealthy or log_failed
            if unhealthy:
                failed[identity] = f"{label}: {detail}"
        new = failed.keys() - reported
        if record:
            _save(state, now, set(failed))
    except (ReadError, OSError, ValueError) as e:
        out(f"scheduled runs: NOT READ: {e}")
        return 2
    for identity in sorted(new):
        out(f"FAILED  {failed[identity]} — card candidate")
    out(f"local scheduled runs: {len(jobs)} read, {len(failed)} failed ({len(new)} new)")
    return 1 if new else 0


def main(argv):
    if argv not in ([], ["--no-record"]):
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        return 2
    return report(record=not argv)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
