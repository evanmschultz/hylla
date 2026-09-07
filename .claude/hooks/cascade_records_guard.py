#!/usr/bin/env python3
"""Run the cascade record checker at `git commit`, on the records being committed.

WHY: `check_nodes.py` holds 38 rules and had no automated caller, so every rule
in it was optional by construction and three cascades were lost to defects it
would have reported. Binding it to the commit puts its report in front of the
only actor permitted to commit, without anyone remembering to ask.

DENY NARROW, PRINT WIDE. A cascade tree under construction is LEGITIMATELY red:
plan-QA twins are not minted yet, the seal is not yet blocked on all of them. A
guard denying those would fire on nearly every commit and be switched off, so
they are printed and allowed. Denial is reserved for conditions that are wrong
at EVERY phase — unreadable JSON, a duplicate id, and a blocker naming no record
in the directory.

A TERMINAL BLOCKER IS NOT UNCONDITIONALLY WRONG, and treating it as such would
deny every commit to a capped cascade. At the DL-237/DL-292 two-round plan-QA
cap there is no round 3, so a seal blocking on terminal `-rN` twins is the
correct state until the cascade is re-cut — exactly the window where audit
findings most need committing. The defect is a MISSED REPOINT: a replacement
exists on disk and the holder still names the dead record. So supersession, not
terminality, decides — replacement present denies, replacement absent prints.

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
# cascade phase makes legitimate, paired with the wording a committer needs and
# with the literal the checker's own source must still carry.
DENY_CLASSES = (
    (re.compile(r"INVALID JSON"), "a record that is not valid JSON", "INVALID JSON"),
    (re.compile(r"^DUPLICATE id "), "a duplicate node id", "DUPLICATE id "),
    (re.compile(r"DANGLING blocked_by ->"), "a blocked_by naming no record in the directory",
     "DANGLING blocked_by -> "),
)

# Conditional, not a deny class: the holder and the dead blocker must both be
# recovered from the line, because whether this denies depends on a third record.
TERMINAL = re.compile(
    r"^(?P<holder>.+?): blocked_by '(?P<dep>[^']+)', which is FAILED and therefore terminal")
TERMINAL_SOURCE = "blocked_by {dep!r}, which is FAILED and therefore terminal"

# One line per class, in the shape the checker emits after its `FAIL: ` prefix.
SAMPLES = (
    "x.json: INVALID JSON — Expecting value: line 1 column 1 (char 0)",
    "DUPLICATE id D1",
    "D1: DANGLING blocked_by -> NOPE",
    "D2: blocked_by 'D1', which is FAILED and therefore terminal — this node can never start. "
    "Block on the replacement rerun, not the failed record",
)

ROUND = re.compile(r"-r(\d+)$")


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


def _record_ids(directory: Path) -> set[str]:
    """Every id declared by a record in <directory>.

    Read from the `id` field rather than the filename: the filename is the
    checker's own separate rule, and a mismatch there must not silently change
    what this hook believes exists. Unreadable records are skipped — the JSON
    deny class already speaks for them.
    """
    ids: set[str] = set()
    for path in directory.glob("*.json"):
        try:
            record = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        if isinstance(record, dict) and isinstance(record.get("id"), str):
            ids.add(record["id"])
    return ids


def _successor(nid: str) -> str:
    """The id a `node.py rerun` of <nid> would mint: `X`->`X-r2`, `X-rN`->`X-r(N+1)`."""
    match = ROUND.search(nid)
    return f"{nid[:match.start()]}-r{int(match.group(1)) + 1}" if match else f"{nid}-r2"


def _pattern_drift() -> list[str]:
    """Warnings for a deny class that has stopped matching the shape it targets.

    The table matches the checker's PROSE, so a reworded message would demote a
    DENY to a print with nothing to notice — fail-open in the direction that
    looks fine. Two directions are checked: each pattern against a sample of the
    shape it was written for, and that shape's literal against the checker's own
    source. Weaker than a structural fix; only machine-readable codes emitted by
    the checker would close it. What this buys is that a dead class no longer
    looks identical to a clean tree.
    """
    warnings: list[str] = []
    for pattern, _label, _literal in DENY_CLASSES:
        if not any(pattern.search(sample) for sample in SAMPLES):
            warnings.append(f"cascade-records-guard: DEAD DENY PATTERN {pattern.pattern!r} — "
                            f"it matches no known message shape and now denies nothing.")
    if not any(TERMINAL.match(sample) for sample in SAMPLES):
        warnings.append(f"cascade-records-guard: DEAD DENY PATTERN {TERMINAL.pattern!r} — "
                        f"terminal blockers can no longer be attributed and never deny.")
    try:
        source = CHECKER.read_text(encoding="utf-8")
    except OSError as exc:
        warnings.append(f"cascade-records-guard: could not read {CHECKER} to confirm the deny "
                        f"table still tracks its wording: {exc}")
        return warnings
    for _pattern, _label, literal in DENY_CLASSES:
        if literal not in source:
            warnings.append(f"cascade-records-guard: {literal!r} is gone from {CHECKER.name} — "
                            f"the deny class built on it may match nothing.")
    if TERMINAL_SOURCE not in source:
        warnings.append(f"cascade-records-guard: {TERMINAL_SOURCE!r} is gone from {CHECKER.name} "
                        f"— terminal-blocker attribution may match nothing.")
    return warnings


def _denials(lines: list[str], ids: set[str]) -> tuple[list[tuple[str, str]], list[str]]:
    """(denials, notes) for the FAIL lines in <lines>, given the directory's <ids>.

    A denial is (label, failing line). A note is a condition surfaced and
    ALLOWED — a terminal blocker nothing supersedes, which is what a cascade
    stopped at the plan-QA cap looks like until it is re-cut.
    """
    out: list[tuple[str, str]] = []
    notes: list[str] = []
    for line in lines:
        stripped = line.lstrip()
        if not stripped.startswith("FAIL:"):
            continue
        text = stripped[len("FAIL:"):].strip()
        matched = False
        for pattern, label, _literal in DENY_CLASSES:
            if pattern.search(text):
                out.append((label, text))
                matched = True
                break
        if matched:
            continue
        terminal = TERMINAL.match(text)
        if terminal is None:
            continue
        holder, dep = terminal.group("holder"), terminal.group("dep")
        replacement = _successor(dep)
        if replacement in ids:
            out.append((f"{holder} still names {dep}, which is terminal and already superseded "
                        f"by {replacement} — the repoint was missed", text))
        else:
            notes.append(f"  terminal blocker allowed: {holder} names {dep}, and nothing "
                         f"supersedes it ({replacement} does not exist) — a capped or "
                         f"undecided cascade, not a missed repoint.")
    return out, notes


def evaluate(project: str, staged: list[str]) -> tuple[int, str]:
    """(exit code, text to surface) for a commit staging <staged>.

    Split out from `main` so the decision is exercisable against a throwaway
    cascade directory without touching a real index.
    """
    directories = _cascade_dirs(staged, project)
    if not directories:
        return ALLOW, ""

    # Only once the hook is speaking anyway: a commit touching no cascade record
    # must stay silent, and drift is a property of this file, not of that commit.
    report: list[str] = _pattern_drift()
    denials: list[tuple[str, str]] = []
    for directory in directories:
        lines, error = _run_checker(directory)
        if error is not None:
            _log(error)
            report.append(f"cascade-records-guard: {error}; allowing the commit.")
            continue
        report.append(f"cascade-records-guard: {directory}")
        report.extend(f"  {line.strip()}" for line in _reportable(lines))
        found, notes = _denials(lines, _record_ids(directory))
        denials.extend(found)
        report.extend(notes)

    if not denials:
        report.append(
            "cascade-records-guard: nothing always-wrong; a tree still under "
            "construction reports red here and is allowed.")
        return ALLOW, "\n".join(report)

    report.append("DENIED: no cascade phase makes these legitimate — not mid-flight red.")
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
