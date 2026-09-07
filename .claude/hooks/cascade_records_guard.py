#!/usr/bin/env python3
"""Run the cascade record checker at `git commit`, on the records being committed.

WHY: `check_nodes.py` holds 38 rules and had no automated caller, so every rule
in it was optional by construction and three cascades were lost to defects it
would have reported. Binding it to the commit puts its report in front of the
only actor permitted to commit, without anyone remembering to ask.

DENY NARROW, PRINT WIDE. A cascade tree under construction is LEGITIMATELY red:
plan-QA twins are not minted yet, the seal is not yet blocked on all of them. A
guard denying those would fire on nearly every commit and be switched off, so
they are printed and allowed. Denial is reserved for the four conditions that
are wrong at EVERY phase — unreadable JSON, a duplicate id, a blocker naming no
record in the directory, and a blocker naming a `failed` record, which can never
run and so strands its dependant forever.

Same failure posture as `commit_fmt_guard.py`: if the checker cannot be run or
its output cannot be read, ALLOW and print the real error. Denying on a cause
this hook cannot name would hard-stop the only actor permitted to commit while
reporting something that is not the reason.

BEST-EFFORT BY CONSTRUCTION, for the same reason its sibling is: it inspects a
command string, so a shell alias or function wrapping git is invisible to it.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))

# The commit-vs-not discrimination is one adversarially hardened decision, and a
# second copy of it would diverge silently. Import the sibling's, do not restate.
from commit_fmt_guard import _is_commit  # noqa: E402

ERROR_LOG = Path(__file__).with_name("cascade_records_guard_errors.log")
CHECKER = Path(__file__).parents[1] / "skills" / "cascade" / "check_nodes.py"
CASCADE_ROOT = ("docs", "cascades")
ALLOW, DENY = 0, 2

# Matched against a `FAIL:` line the checker printed. Each names a condition no
# cascade phase makes legitimate, paired with the wording a committer needs.
DENY_CLASSES = (
    (re.compile(r"INVALID JSON"), "a record that is not valid JSON"),
    (re.compile(r"^DUPLICATE id "), "a duplicate node id"),
    (re.compile(r"DANGLING blocked_by ->"), "a blocked_by naming no record in the directory"),
    (re.compile(r"which is FAILED and therefore terminal"),
     "a blocked_by naming a failed record, which can never run"),
)


def _log(message: str) -> None:
    try:
        with ERROR_LOG.open("a", encoding="utf-8") as handle:
            handle.write(f"{message}\n")
    except OSError:
        pass


def _staged_paths(project: str) -> list[str]:
    """Repo-relative paths with staged changes, or [] if git cannot say.

    NUL-delimited: git quotes and escapes unusual bytes in its default output,
    and a mangled path would resolve to no cascade directory — a silent miss.
    """
    try:
        result = subprocess.run(
            ["git", "diff", "--cached", "--name-only", "-z"],
            cwd=project, capture_output=True, text=True, timeout=30,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        _log(f"git diff --cached did not run in {project}: {exc}")
        return []
    if result.returncode != 0:
        _log(f"git diff --cached failed in {project}: {result.stderr.strip()[:200]}")
        return []
    return [p for p in result.stdout.split("\0") if p]


def _cascade_dirs(paths: list[str], project: str) -> list[Path]:
    """Distinct cascade directories touched by <paths>.

    A cascade is `docs/cascades/<name>/`; files sitting directly in the root
    (FORMAT.md) belong to no cascade. A directory that no longer exists — the
    whole cascade staged as a deletion — has nothing left to check.
    """
    found: dict[str, Path] = {}
    for raw in paths:
        parts = Path(raw).parts
        if len(parts) < 3 or parts[:2] != CASCADE_ROOT:
            continue
        directory = Path(project) / parts[0] / parts[1] / parts[2]
        if directory.is_dir():
            found[str(directory)] = directory
    return [found[key] for key in sorted(found)]


def _run_checker(directory: Path) -> tuple[list[str], str | None]:
    """(report lines, error). Exactly one is meaningful.

    An error means the checker did not speak — missing file, dead interpreter,
    no RESULT: token — and the caller must allow rather than invent a verdict.
    """
    if not CHECKER.is_file():
        return [], f"checker not found at {CHECKER}"
    try:
        result = subprocess.run(
            [sys.executable, "-B", str(CHECKER), str(directory)],
            capture_output=True, text=True, timeout=120,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        return [], f"{CHECKER.name} did not run on {directory}: {exc}"
    lines = result.stdout.splitlines()
    if not any(line.startswith("RESULT:") for line in lines):
        detail = (result.stderr or result.stdout).strip().splitlines()[:3]
        return [], f"{CHECKER.name} printed no RESULT: for {directory}: {detail}"
    return lines, None


def _reportable(lines: list[str]) -> list[str]:
    """The summary line, every FAIL, and the verdict — never the advisories.

    Advisories are judgement calls the checker deliberately does not gate on,
    and they run to dozens; carrying them here would bury the FAIL lines this
    hook exists to surface. Their COUNT stays visible in the summary line.
    """
    return [line for line in lines
            if line.startswith(("nodes=", "RESULT:")) or line.lstrip().startswith("FAIL:")]


def _denials(lines: list[str]) -> list[tuple[str, str]]:
    """(label, failing line) for every FAIL matching an always-wrong class."""
    out: list[tuple[str, str]] = []
    for line in lines:
        stripped = line.lstrip()
        if not stripped.startswith("FAIL:"):
            continue
        text = stripped[len("FAIL:"):].strip()
        for pattern, label in DENY_CLASSES:
            if pattern.search(text):
                out.append((label, text))
                break
    return out


def evaluate(project: str, staged: list[str]) -> tuple[int, str]:
    """(exit code, text to surface) for a commit staging <staged>.

    Split out from `main` so the decision is exercisable against a throwaway
    cascade directory without touching a real index.
    """
    directories = _cascade_dirs(staged, project)
    if not directories:
        return ALLOW, ""

    report: list[str] = []
    denials: list[tuple[str, str]] = []
    for directory in directories:
        lines, error = _run_checker(directory)
        if error is not None:
            _log(error)
            report.append(f"cascade-records-guard: {error}; allowing the commit.")
            continue
        report.append(f"cascade-records-guard: {directory}")
        report.extend(f"  {line.strip()}" for line in _reportable(lines))
        denials.extend(_denials(lines))

    if not denials:
        report.append(
            "cascade-records-guard: nothing always-wrong; a tree still under "
            "construction reports red here and is allowed.")
        return ALLOW, "\n".join(report)

    report.append("DENIED: these are wrong at every cascade phase, not mid-flight red.")
    for label, text in denials:
        report.append(f"  {label}: {text}")
    return DENY, "\n".join(report)


def main() -> int:
    try:
        payload = json.load(sys.stdin)
    except (json.JSONDecodeError, ValueError) as exc:
        _log(f"unparseable payload: {exc}")
        return ALLOW

    if (payload.get("tool_name") or payload.get("tool")) != "Bash":
        return ALLOW

    command = (payload.get("tool_input") or {}).get("command") or ""
    if not isinstance(command, str) or not _is_commit(command):
        return ALLOW

    project = payload.get("cwd") or os.environ.get("CLAUDE_PROJECT_DIR") or "."
    code, text = evaluate(project, _staged_paths(project))
    if text:
        print(text, file=sys.stderr)
    return code


if __name__ == "__main__":
    sys.exit(main())
