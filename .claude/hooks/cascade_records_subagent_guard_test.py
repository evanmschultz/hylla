#!/usr/bin/env python3
"""Tests for the SubagentStop cascade-record reporter.

Two properties carry this layer. It must SPEAK when a subagent touched cascade
records — silence there is exactly the failure the layer exists to remove — and
it must never end an agent, whatever it finds, because the work is already done
and a hard stop would cost the orchestrator its report. Every fixture is built
in a throwaway directory; nothing here reads a live record or a real transcript.
"""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))

import cascade_records_subagent_guard as guard  # noqa: E402
from cascade_records_guard_test import DROPLET, _cascade  # noqa: E402

HOOK = Path(__file__).with_name("cascade_records_subagent_guard.py")


def _node(**overrides: object) -> dict:
    return {**DROPLET, **overrides}


def _transcript(root: Path, name: str, calls: list[tuple[str, dict]]) -> Path:
    """A subagent transcript whose assistant turns made <calls>."""
    path = root / f"agent-{name}.jsonl"
    lines = []
    for tool, tool_input in calls:
        lines.append(json.dumps({
            "type": "assistant",
            "message": {"content": [
                {"type": "tool_use", "id": "t1", "name": tool, "input": tool_input}]},
        }))
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return path


def main() -> int:
    failures: list[str] = []
    checks = 0

    def want(label: str, condition: bool, detail: str = "") -> None:
        nonlocal checks
        checks += 1
        if not condition:
            failures.append(f"{label}\n{detail}")

    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        _cascade(root, "midflight", {"D1": _node(id="D1")})
        _cascade(root, "dup", {"D1": _node(id="D1"), "D2": _node(id="D1")})

        # An Edit is the plainest way a record gets written.
        edited = _transcript(root, "edit", [
            ("Edit", {"file_path": str(root / "docs/cascades/midflight/D1.json"),
                      "old_string": "a", "new_string": "b"})])
        text = guard.evaluate(str(root), edited)
        want("an edited cascade record must be reported",
             "RESULT:" in text and "midflight" in text, text)
        want("the report must name the strategy that found it",
             guard.STRATEGY_TRANSCRIPT in text, text)
        want("the report must not claim it blocked anything",
             "REPORTS ONLY" in text and "DENIED" not in text, text)

        # Records are more often written by RUNNING node.py than by editing.
        bashed = _transcript(root, "bash", [
            ("Bash", {"command": "python3 -B .claude/skills/cascade/node.py comment "
                                 "docs/cascades/midflight/D1.json --body-file /tmp/x"})])
        text = guard.evaluate(str(root), bashed)
        want("a node.py invocation must be reported",
             "RESULT:" in text and "midflight" in text, text)

        # A path buried in a list argument is the shape a field-specific reader
        # would miss while looking identical to a clean subagent.
        nested = _transcript(root, "nested", [
            ("Grep", {"paths": [["docs/cascades/midflight/"], "crates/"]})])
        want("a nested path must still be found",
             "midflight" in guard.evaluate(str(root), nested), "")

        # THE POINT OF THE LAYER: an always-wrong record is named before the
        # orchestrator decides whether to accept the subagent's report.
        broken = _transcript(root, "dup", [
            ("Write", {"file_path": "docs/cascades/dup/D2.json", "content": "{}"})])
        text = guard.evaluate(str(root), broken)
        want("a duplicate id must be called always-wrong",
             "ALWAYS-WRONG" in text and "DUPLICATE id D1" in text, text)

        # A subagent that touched no record pays nothing and says nothing. The
        # tmp root is not a git repo, so the worktree fallback also finds none.
        quiet = _transcript(root, "quiet", [
            ("Read", {"file_path": "crates/hylla-model/src/edge.rs"})])
        want("a subagent touching no record must be silent",
             guard.evaluate(str(root), quiet) == "", guard.evaluate(str(root), quiet))
        want("no transcript and no worktree change must be silent",
             guard.evaluate(str(root), None) == "", "")

        # A torn final line is expected — the transcript is written while this
        # reads it — and must not be mistaken for evidence about the records.
        torn = root / "agent-torn.jsonl"
        torn.write_text('{"type":"assistant","message":{"content":[{"type":"tool_use",'
                        '"input":{"file_path":"docs/cascades/midflight/D1.json"}}]}}\n'
                        '{"type":"assist', encoding="utf-8")
        want("a torn transcript still reports what it could read",
             "midflight" in guard.evaluate(str(root), torn), "")

        # The fallback must be reachable and must SAY it fired, or a different
        # question gets answered under the first strategy's name.
        real_worktree = guard._worktree_names
        guard._worktree_names = lambda project: {"midflight"}
        try:
            text = guard.evaluate(str(root), quiet)
            want("the worktree fallback must fire when the transcript names nothing",
                 "RESULT:" in text, text)
            want("the fallback must name itself", guard.STRATEGY_WORKTREE in text, text)
        finally:
            guard._worktree_names = real_worktree

        # An unrunnable checker prints the real error and never ends the agent.
        real_checker = guard._run_checker.__globals__["CHECKER"]
        guard._run_checker.__globals__["CHECKER"] = root / "no" / "such" / "checker.py"
        try:
            text = guard.evaluate(str(root), edited)
            want("a missing checker must be named, not swallowed",
                 "checker not found" in text, text)
        finally:
            guard._run_checker.__globals__["CHECKER"] = real_checker

        # The wire contract, end to end: real payload in, exit 0 and one JSON
        # object out carrying the report where the deciding actor will read it.
        payload = json.dumps({"hook_event_name": "SubagentStop", "cwd": str(root),
                              "agent_transcript_path": str(broken)})
        run = subprocess.run([sys.executable, "-B", str(HOOK)], input=payload,
                             capture_output=True, text=True, timeout=120)
        want("the hook must never end the agent", run.returncode == 0,
             f"exit {run.returncode}\n{run.stderr}")
        try:
            emitted = json.loads(run.stdout)
        except ValueError as exc:
            emitted = {}
            want("stdout must be one JSON object", False, f"{exc}\n{run.stdout}")
        else:
            want("stdout must be one JSON object", True)
        want("the report must reach the model as additionalContext",
             "DUPLICATE id D1" in (emitted.get("hookSpecificOutput") or {})
             .get("additionalContext", ""), run.stdout)

        # The same payload on the stop-hook RE-ENTRY must be silent, or every report resumes the
        # subagent and the hook re-fires on its next stop, indefinitely.
        reentry = json.dumps({"hook_event_name": "SubagentStop", "cwd": str(root),
                              "agent_transcript_path": str(broken), "stop_hook_active": True})
        run = subprocess.run([sys.executable, "-B", str(HOOK)], input=reentry,
                             capture_output=True, text=True, timeout=120)
        want("a stop-hook re-entry must emit nothing, or the report loops",
             run.returncode == 0 and run.stdout.strip() == "",
             f"exit {run.returncode}\n{run.stdout}")

        # A subagent that touched nothing must not even produce output to parse.
        payload = json.dumps({"hook_event_name": "SubagentStop", "cwd": str(root),
                              "agent_transcript_path": str(quiet)})
        run = subprocess.run([sys.executable, "-B", str(HOOK)], input=payload,
                             capture_output=True, text=True, timeout=120)
        want("silence must be literal silence on the wire",
             run.returncode == 0 and run.stdout.strip() == "",
             f"exit {run.returncode}\n{run.stdout}")

        # A garbage payload is not a reason to end an agent.
        run = subprocess.run([sys.executable, "-B", str(HOOK)], input="not json",
                             capture_output=True, text=True, timeout=120)
        want("an unparseable payload must still exit 0", run.returncode == 0,
             f"exit {run.returncode}\n{run.stderr}")

    if failures:
        for line in failures:
            print(line)
        print(f"FAIL {len(failures)}/{checks}")
        return 1
    print(f"PASS {checks}/{checks}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
