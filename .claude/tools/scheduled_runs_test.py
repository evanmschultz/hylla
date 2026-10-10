"""scheduled_runs reports each failed scheduled run once, keeps no record when it could not read
the runs, and refuses a listing that may have been cut short.

The runs are a real `gh run list --event schedule` response, recorded 2026-10-10
(testdata/scheduled_runs). gh itself is a stand-in script printing it, the true boundary.

    python3 -B .claude/tools/scheduled_runs_test.py
"""

import atexit
import datetime
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import scheduled_runs as sr  # noqa: E402

BOX = tempfile.mkdtemp(prefix="scheduled-runs-test-")
atexit.register(shutil.rmtree, BOX, True)
RECORDED = os.path.join(HERE, "testdata", "scheduled_runs", "recorded.json")
NOW = datetime.datetime(2026, 10, 10, 4, 0, tzinfo=datetime.timezone.utc)

failures = []


def check(cond, what):
    if not cond:
        failures.append(what)


def fake_gh(name, body):
    path = os.path.join(BOX, name)
    with open(path, "w") as fh:
        fh.write("#!/bin/sh\n" + body)
    os.chmod(path, 0o755)
    return path


def run(gh, state, now=NOW, record=True, limit=sr.LIMIT, timeout=10):
    lines = []
    code = sr.report(gh=gh, state=state, now=now, record=record, limit=limit, timeout=timeout,
                     out=lines.append)
    return code, "\n".join(lines)


def main():
    argv_log = os.path.join(BOX, "argv.txt")
    gh = fake_gh("gh", f'printf "%s\\n" "$@" > {argv_log}\ncat {RECORDED}\n')
    state = os.path.join(BOX, "state", "checked.json")

    # First check, no record: a week back from NOW. The 2026-10-03 03:18 coverage failure is
    # older than that and the in-progress run has no verdict, so three security failures remain.
    code, text = run(gh, state)
    check(code == 1, f"failures found but exit {code}")
    for run_id in ("37572974379", "37415125455", "37097524079"):
        check(run_id in text, f"failed run {run_id} not reported:\n{text}")
    for run_id in ("37092762940", "38019752488", "37885446072"):
        check(run_id not in text, f"run {run_id} reported though out of window, running or green")
    check(text.count("FAILED") == 3, f"expected 3 failures:\n{text}")
    with open(argv_log) as fh:
        argv = fh.read().split("\n")
    check(argv[:2] == ["run", "list"] and "--event" in argv and "schedule" in argv,
          f"gh was not asked for scheduled runs: {argv}")
    check("--created" in argv and ">=2026-10-03" in argv, f"no lower date bound: {argv}")
    check("--limit" in argv and str(sr.LIMIT) in argv, f"no explicit limit: {argv}")

    # A day later the overlap still covers the 2026-10-07 failure; it was reported, so nothing
    # repeats. The window must reach it, or this proves nothing about the record.
    later = NOW - datetime.timedelta(days=2, hours=21)
    early = os.path.join(BOX, "early.json")
    code, text = run(gh, early, now=later)
    check(code == 1 and "37572974379" in text, f"control: 2026-10-07 not reported at first:\n{text}")
    code, text = run(gh, early, now=later + datetime.timedelta(hours=20))
    check("since 2026-10-06" in text, f"control: the second window does not reach 2026-10-07:\n{text}")
    check(code == 0 and "FAILED" not in text, f"a second check repeated old failures:\n{text}")

    # --no-record leaves the record as it was, so a dry run cannot swallow a failure.
    fresh = os.path.join(BOX, "fresh.json")
    run(gh, fresh, record=False)
    check(not os.path.exists(fresh), "a check with record=False wrote a record")

    # A gh that fails, hangs, or prints no JSON: exit 2 and the record untouched.
    with open(state) as fh:
        before = fh.read()
    for name, body in [("gh-fail", "echo 'HTTP 401' >&2; exit 1\n"), ("gh-junk", "echo '<html>'\n"),
                       ("gh-hang", "sleep 30\n")]:
        t0 = time.monotonic()
        code, text = run(fake_gh(name, body), state, now=NOW + datetime.timedelta(days=2),
                         timeout=1)
        check(code == 2, f"{name}: exit {code}\n{text}")
        check(time.monotonic() - t0 < 15, f"{name}: waited past the timeout")
        with open(state) as fh:
            check(fh.read() == before, f"{name}: the record changed though nothing was read")

    # As many runs as the limit: the listing may be cut, so nothing can be cleared.
    with open(RECORDED) as fh:
        n = len(json.load(fh))
    code, text = run(gh, os.path.join(BOX, "cut.json"), limit=n)
    check(code == 2 and "limit" in text, f"a listing at its limit was trusted:\n{text}")

    corrupt_record(gh)

    for f in failures:
        print(f"FAIL  {f}")
    print(f"scheduled_runs: {len(failures)} failure(s)")
    return 1 if failures else 0


def corrupt_record(gh):
    """A record that exists and cannot be read: exit 2 naming its path, never exit 1 (which means
    new failures), never gh asked on a guessed window, and the record left as it was."""
    asked = os.path.join(BOX, "asked.txt")
    spy = fake_gh("gh-spy", f"touch {asked}\ncat {RECORDED}\n")
    cases = [("truncated", '{"checked_at": "2026-10-09T04:00:00+00:00", "repor'),
             ("not-json", "\x00\x01garbage"),
             ("a-list", '["37572974379"]'),
             ("no-checked-at", '{"reported": []}'),
             ("bad-time", '{"checked_at": "yesterday", "reported": []}'),
             ("no-zone", '{"checked_at": "2026-10-09T04:00:00", "reported": []}'),
             ("reported-not-list", '{"checked_at": "2026-10-09T04:00:00+00:00", "reported": 5}')]
    for name, body in cases:
        path = os.path.join(BOX, "corrupt", f"{name}.json")
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w") as fh:
            fh.write(body)
        try:
            code, text = run(spy, path)
        except Exception as e:  # a raise here is the defect under test: a traceback exits 1
            code, text = "raised", repr(e)
        check(code == 2, f"corrupt record {name}: exit {code}\n{text}")
        check(f"cannot read the record at {path}" in text, f"corrupt record {name}: {text}")
        check(not os.path.exists(asked), f"corrupt record {name}: gh was asked anyway")
        with open(path) as fh:
            check(fh.read() == body, f"corrupt record {name}: the record was rewritten")
    # A directory where the record should be.
    as_dir = os.path.join(BOX, "corrupt", "is-a-dir")
    os.makedirs(as_dir, exist_ok=True)
    try:
        code, text = run(spy, as_dir)
    except Exception as e:
        code, text = "raised", repr(e)
    check(code == 2 and f"cannot read the record at {as_dir}" in text, f"record is a dir: {text}")

    # The process exit code, which is what a session hook reads: the record path comes from the
    # environment, never the real cache, and a gh that fails sits first on PATH in case the
    # record is ever read past.
    path = os.path.join(BOX, "corrupt", "truncated.json")
    bindir = os.path.join(BOX, "bin")
    os.makedirs(bindir, exist_ok=True)
    os.replace(fake_gh("gh-fail-bin", "exit 1\n"), os.path.join(bindir, "gh"))
    env = dict(os.environ, HYLLA_SCHEDULED_RUNS_STATE=path,
               PATH=bindir + os.pathsep + os.environ.get("PATH", ""))
    p = subprocess.run([sys.executable, "-B", os.path.join(HERE, "scheduled_runs.py")], env=env,
                       capture_output=True, text=True, timeout=30)
    check(p.returncode == 2 and f"cannot read the record at {path}" in p.stdout
          and "Traceback" not in p.stderr,
          f"the script on a corrupt record: exit {p.returncode}\n{p.stdout}\n{p.stderr}")

    # Control: a valid record in the same shape is read, so the cases above fail on the
    # corruption and not on the shape.
    good = os.path.join(BOX, "corrupt", "good.json")
    with open(good, "w") as fh:
        fh.write('{"checked_at": "2026-10-09T04:00:00+00:00", "reported": []}')
    code, text = run(gh, good)
    check(code in (0, 1) and "NOT READ" not in text, f"control: a valid record was refused: {text}")


if __name__ == "__main__":
    sys.exit(main())
