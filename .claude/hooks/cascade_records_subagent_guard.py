#!/usr/bin/env python3
"""Run the cascade record checker when a subagent finishes, on the records it touched.

WHY HERE AND NOT ONLY AT COMMIT: this fires the moment a planner stops writing
records and BEFORE the orchestrator reads its report and decides whether to
accept. That decision point is where the defects entered — a report that read
fine, records that did not. The commit hook catches the same records later, by
which time the acceptance has already been made and acted on.

PRINTS ONLY. `SubagentStop` fires after the work is done; there is nothing left
to deny and this hook never pretends otherwise. Its output reaches the deciding
actor through `hookSpecificOutput.additionalContext`, so the report is in
context at the moment of the decision rather than in a log nobody opens.

WHICH RECORDS: the finishing subagent's own transcript carries the FULL input of
every tool call it made, so a `docs/cascades/<name>/` path is recoverable from
an `Edit`, a `Write`, or a `node.py` invocation alike. When the transcript
cannot be resolved or names nothing, the working tree is asked instead. The
strategy that fired is always stated: a fallback that silently substitutes a
different question is worse than no answer.

FAILURE POSTURE, same as its commit-time sibling: an unrunnable checker prints
the real error and the harness carries on. This hook cannot make anything worse
by staying quiet, and it can make things worse by hard-stopping an agent for a
reason it cannot name.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))

# The checker invocation, the report filter, the record inventory and the
# always-wrong classification are one adversarially hardened body of decisions.
# A second copy would drift out of agreement with the commit hook silently, and
# then the two layers would disagree about the same directory.
from cascade_records_guard import (  # noqa: E402
    _cascade_dirs,
    _denials,
    _pattern_drift,
    _record_ids,
    _reportable,
    _run_checker,
)

ERROR_LOG = Path(__file__).with_name("cascade_records_subagent_guard_errors.log")
OK = 0

# `docs/cascades/<name>/` anywhere in a string. Cascade directory names carry no
# whitespace or quoting, so a strict class keeps a shell command's surrounding
# syntax out of the captured name instead of inventing a directory that cannot
# exist.
CASCADE_PATH = re.compile(r"docs/cascades/([^/\s\"'\\;:,)\]}]+)/")

STRATEGY_TRANSCRIPT = "the finishing subagent's own tool calls"
STRATEGY_WORKTREE = "cascade directories modified in the working tree"


def _log(message: str) -> None:
    try:
        with ERROR_LOG.open("a", encoding="utf-8") as handle:
            handle.write(f"{message}\n")
    except OSError:
        pass


def _names(text: str) -> set[str]:
    """Cascade directory names mentioned by <text>."""
    return set(CASCADE_PATH.findall(text))


def _walk(value: object, out: set[str]) -> None:
    """Collect cascade names from every string reachable in a tool-call input.

    Recursive because the path can arrive as an `Edit` file_path, an element of
    a list argument, or buried in a `Bash` command line; a shape-specific reader
    would miss the shape it was not written for and look identical to a clean
    subagent.
    """
    if isinstance(value, str):
        out |= _names(value)
    elif isinstance(value, dict):
        for item in value.values():
            _walk(item, out)
    elif isinstance(value, (list, tuple)):
        for item in value:
            _walk(item, out)


def _transcript_names(transcript: Path) -> set[str]:
    """Cascade names named by any tool call in <transcript>.

    A malformed line is skipped rather than fatal: the transcript is written
    concurrently with this hook's read, so a torn final line is expected and is
    not evidence about the records.
    """
    out: set[str] = set()
    try:
        with transcript.open("r", encoding="utf-8") as handle:
            for line in handle:
                line = line.strip()
                if not line:
                    continue
                try:
                    record = json.loads(line)
                except ValueError:
                    continue
                content = record.get("message", {}).get("content", [])
                if not isinstance(content, list):
                    continue
                for block in content:
                    if isinstance(block, dict) and block.get("type") == "tool_use":
                        _walk(block.get("input") or {}, out)
    except OSError as exc:
        _log(f"could not read {transcript}: {exc}")
    return out


def _worktree_names(project: str) -> set[str]:
    """Cascade names with uncommitted changes in <project>, or empty if git cannot say.

    Read-only. Applied to the raw porcelain text rather than parsed per entry so
    that status codes, renames and git's own path quoting all fall out of one
    extraction instead of three readers that can disagree.
    """
    try:
        result = subprocess.run(
            ["git", "status", "--porcelain"],
            cwd=project, capture_output=True, text=True, timeout=30,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        _log(f"git status did not run in {project}: {exc}")
        return set()
    if result.returncode != 0:
        _log(f"git status failed in {project}: {result.stderr.strip()[:200]}")
        return set()
    return _names(result.stdout)


def _resolve_transcript(payload: dict) -> Path | None:
    for key in ("agent_transcript_path", "transcript_path"):
        raw = payload.get(key)
        if isinstance(raw, str) and raw:
            path = Path(raw).expanduser()
            if path.is_file():
                return path
    return None


def evaluate(project: str, transcript: Path | None) -> str:
    """Report text for a subagent that finished in <project>, or "" for silence.

    Split out from `main` so the whole decision is exercisable against a
    throwaway cascade tree and a throwaway transcript.
    """
    strategy = STRATEGY_TRANSCRIPT
    names = _transcript_names(transcript) if transcript is not None else set()
    if not names:
        strategy = STRATEGY_WORKTREE
        names = _worktree_names(project)

    directories = _cascade_dirs(
        [f"docs/cascades/{name}/." for name in sorted(names)], project)
    if not directories:
        return ""

    report = [f"cascade-records-check: {len(directories)} cascade "
              f"director{'y' if len(directories) == 1 else 'ies'} touched, found via "
              f"{strategy}. THIS LAYER REPORTS ONLY — the subagent has already "
              f"finished and nothing here was blocked."]
    report.extend(_pattern_drift())

    always_wrong: list[tuple[str, str]] = []
    for directory in directories:
        lines, error = _run_checker(directory)
        if error is not None:
            _log(error)
            report.append(f"  {error}")
            continue
        report.append(f"  {directory}")
        report.extend(f"    {line.strip()}" for line in _reportable(lines))
        found, notes = _denials(lines, _record_ids(directory))
        always_wrong.extend(found)
        report.extend(f"  {note.strip()}" for note in notes)

    if always_wrong:
        report.append("ALWAYS-WRONG — no cascade phase makes these legitimate, and a "
                      "commit carrying them will be DENIED by the commit-time guard:")
        for label, text in always_wrong:
            report.append(f"  {label}: {text}")
    else:
        report.append("cascade-records-check: nothing always-wrong; a tree still under "
                      "construction reports red here and that is expected.")
    return "\n".join(report)


def main() -> int:
    try:
        payload = json.load(sys.stdin)
    except (json.JSONDecodeError, ValueError) as exc:
        _log(f"unparseable payload: {exc}")
        return OK
    if not isinstance(payload, dict):
        return OK
    # additionalContext at SubagentStop RESUMES the subagent, which stops again and re-fires this
    # hook with the same report — measured at eight identical deliveries per lens. One delivery is
    # the report; every later one is a loop.
    if payload.get("stop_hook_active"):
        return OK

    project = payload.get("cwd") or os.environ.get("CLAUDE_PROJECT_DIR") or "."
    try:
        text = evaluate(project, _resolve_transcript(payload))
    except Exception as exc:  # never let a reporting layer end a session
        _log(f"evaluate raised: {exc!r}")
        return OK
    if not text:
        return OK

    print(json.dumps({
        "hookSpecificOutput": {
            "hookEventName": "SubagentStop",
            "additionalContext": text,
        },
        "systemMessage": text,
    }))
    return OK


if __name__ == "__main__":
    sys.exit(main())
