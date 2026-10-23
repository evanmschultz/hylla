"""Failed scheduled workflow runs since the last check, for the orchestrator's session start.

    python3 -B .claude/tools/scheduled_runs.py [--no-record]

Lists this repository's scheduled runs (`gh run list --event schedule`) and prints each one that
completed without success and was not printed before. Exit 0: none new. Exit 1: new failures,
listed. Exit 2: the runs or the record could not be read, or the listing may have been cut;
nothing is recorded then, so the next check looks again.

WHY: a red scheduled run reaches no one by itself. scheduled-failure.yml opens an issue from
GitHub's side; this is the same check from the session's side, so a failure is seen even when the
notification is not.

WHY A DAY OF OVERLAP: a run still going at one check (coverage takes up to 150 minutes) is
judged at the next. The record keeps the ids already printed, so the overlap repeats nothing.

The record lives outside the repository (`$HYLLA_SCHEDULED_RUNS_STATE`, default
`~/.cache/hylla/scheduled-runs.json`): it is this machine's memory of what it has shown.
"""

import datetime
import json
import os
import subprocess
import sys

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
STATE = os.environ.get("HYLLA_SCHEDULED_RUNS_STATE",
                       os.path.expanduser("~/.cache/hylla/scheduled-runs.json"))
# One daily workflow and four weekly: a week is about 11 runs, so this is never reached in use,
# and reaching it refuses.
LIMIT = 200
TIMEOUT_S = 60
FIRST_LOOKBACK = datetime.timedelta(days=7)
OVERLAP = datetime.timedelta(days=1)
FIELDS = "databaseId,workflowName,status,conclusion,createdAt,url,headSha,event"
PASSING = ("success", "skipped")


class ReadError(RuntimeError):
    pass


def _ts(text):
    return datetime.datetime.fromisoformat(text.replace("Z", "+00:00"))


def _load(state):
    """(checked_at, reported) from the record; (None, set()) when there is none yet.

    A record that exists and cannot be read raises ReadError: guessing a window from a broken one
    could skip a failure, and a traceback would exit 1, which here means "new failures".
    """
    try:
        with open(state, encoding="utf-8") as fh:
            data = json.load(fh)
    except FileNotFoundError:
        return None, set()
    except (OSError, ValueError) as e:
        raise ReadError(f"cannot read the record at {state}: {e}") from None
    checked = data.get("checked_at") if isinstance(data, dict) else None
    reported = data.get("reported", []) if isinstance(data, dict) else None
    try:
        at = _ts(checked) if isinstance(checked, str) else None
    except ValueError:
        at = None
    if at is None or at.tzinfo is None or not isinstance(reported, list) \
            or not all(isinstance(r, str) for r in reported):
        raise ReadError(f"cannot read the record at {state}: want {{\"checked_at\": <ISO time with "
                        "zone>, \"reported\": [<run id>, ...]}")
    return at, set(reported)


def _save(state, now, reported):
    os.makedirs(os.path.dirname(state), exist_ok=True)
    tmp = state + ".tmp"
    with open(tmp, "w", encoding="utf-8") as fh:
        json.dump({"checked_at": now.isoformat(), "reported": sorted(reported)}, fh)
    os.replace(tmp, state)


def list_runs(gh, since, limit, timeout):
    argv = [gh, "run", "list", "--event", "schedule", "--created", f">={since.date().isoformat()}",
            "--limit", str(limit), "--json", FIELDS]
    try:
        p = subprocess.run(argv, cwd=REPO, capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        raise ReadError(f"gh ran past {timeout}s") from None
    except OSError as e:
        raise ReadError(f"gh could not start: {e}") from None
    if p.returncode:
        raise ReadError(f"gh exited {p.returncode}: {p.stderr.strip()[-300:]}")
    try:
        runs = json.loads(p.stdout)
    except ValueError as e:
        raise ReadError(f"gh printed no JSON: {e}") from None
    if not isinstance(runs, list):
        raise ReadError(f"gh printed {type(runs).__name__}, not a list of runs")
    if len(runs) >= limit:
        raise ReadError(f"gh returned {len(runs)} runs, its limit of {limit}; older failures may "
                        "be cut off, so nothing is cleared")
    return runs


def report(gh="gh", state=STATE, now=None, record=True, limit=LIMIT, timeout=TIMEOUT_S,
           out=print):
    now = now or datetime.datetime.now(datetime.timezone.utc)
    try:
        checked_at, reported = _load(state)
    except ReadError as e:
        out(f"scheduled runs: NOT READ: {e}. Repair it, or remove it to look back "
            f"{FIRST_LOOKBACK.days} days again.")
        return 2
    since = (checked_at - OVERLAP) if checked_at else (now - FIRST_LOOKBACK)
    try:
        runs = list_runs(gh, since, limit, timeout)
    except ReadError as e:
        out(f"scheduled runs: NOT READ: {e}")
        return 2
    runs = [r for r in runs if _ts(r["createdAt"]) >= since]
    running = [r for r in runs if r.get("status") != "completed"]
    failed = [r for r in runs if r.get("status") == "completed"
              and r.get("conclusion") not in PASSING]
    new = [r for r in failed if str(r["databaseId"]) not in reported]
    for r in sorted(new, key=lambda r: r["createdAt"]):
        out(f"FAILED  {r['createdAt']}  {r['workflowName']}  {r['conclusion']}  {r['url']}")
    out(f"scheduled runs since {since.isoformat(timespec='minutes')}: {len(runs)} read, "
        f"{len(failed)} failed ({len(new)} new), {len(running)} still running")
    if record:
        listed = {str(r["databaseId"]) for r in runs}
        _save(state, now, (reported & listed) | {str(r["databaseId"]) for r in new})
    return 1 if new else 0


def main(argv):
    if argv not in ([], ["--no-record"]):
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        return 2
    return report(record=not argv)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
