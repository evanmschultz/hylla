"""End-of-agent reconciliation pass over `agent_record.py`'s per-call JSONL.

WHY THIS EXISTS: `PostToolUse` DOES NOT FIRE when a tool call is denied, blocked by a hook, or
errors. Measured with three deliberate canaries (nonzero exit, permission-system denial,
`subagent_gate.py` block): ALL produced a `PreToolUse` record and NO `PostToolUse` record --
byte-identical in signature to a genuine recording gap. So `agent_record.py`'s `ok` field only
ever exists on the success path, and HYLLA.md §5's load-bearing rule ("a denied attempt outside
the allowlist still FAILS the dispatch") is UNENFORCEABLE from the record: an auditor can see
that a call was attempted but never what was adjudicated.

The CAUSE is unrecoverable -- the runtime reports it to no hook available here. This file does
NOT guess one. It makes the GAP EXPLICIT and machine-detectable instead of implicit in an
absence: join Pre against Post by `tool_use_id`, and stamp every unjoined `PreToolUse`.

FAIL-CLOSED, AND THE RECORD SAYS SO. `outcome: "UNKNOWN"` + `acceptance_evidence: false` means
NO ACCEPTANCE EVIDENCE (HYLLA.md §5), NEVER "probably just failed" and NEVER "probably fine". A
reader treating an unresolved call as benign is the exact failure this exists to prevent. Note
the deliberate ABSENCE of `ok`: `ok: false` would read as an adjudicated failure, which is a
claim we cannot make. No field is better than a false one.

APPEND ONLY. Existing lines are the audit trail; rewriting/reordering/deleting them destroys it.

IDEMPOTENT. `SubagentStop` may fire more than once per agent. Prior stamps are read back and
their keys skipped, so a second run adds nothing.

Operational discipline mirrors `agent_record.py`: injects nothing, never blocks, swallows every
failure to the sidecar error log, exits 0 always. Runs ONCE per agent at `SubagentStop`, so
unlike the recorder it may afford a full file read.

The path convention and the id sanitizer are IMPORTED from `agent_record.py`, never re-derived:
`_safe` is deliberately INJECTIVE (digest-suffixes anything not already a clean short segment)
and a naive strip would merge two agents' files. One definition, one behavior, no drift.
"""

import json
import os
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from agent_record import ROOT, _agent_id, _safe  # noqa: E402  (path shim must precede)

_STAMP = "ToolCallUnresolved"  # event name of records this file appends


def _resolve_agent(payload):
    """Agent id from the SubagentStop payload, or None to no-op.

    Falls back to the `agent-<id>.jsonl` basename of the runtime transcript path because
    SubagentStop does not reliably carry a top-level `agent_id` -- `agent_audit.py`'s resolver
    already depends on that same fallback.
    """
    direct = _agent_id(payload)
    if direct:
        return direct
    for key in ("agent_transcript_path", "transcript_path"):
        value = payload.get(key)
        if isinstance(value, str) and value:
            name = os.path.basename(value)
            if name.startswith("agent-") and name.endswith(".jsonl"):
                return name[len("agent-"):-len(".jsonl")]
    return None


def _key(record, ordinal):
    """Join/dedupe key. Ordinal-synthesized when `tool_use_id` is absent.

    An unjoinable record must still be stamped (fail-closed), and append-only storage makes the
    line ordinal a stable identity for the dedupe read-back.
    """
    tuid = record.get("tool_use_id")
    return tuid if isinstance(tuid, str) and tuid else "__no_tool_use_id__#%d" % ordinal


def main():
    try:
        payload = json.load(sys.stdin)
    except Exception:
        return 0

    agent_id = _resolve_agent(payload)
    if agent_id is None:
        return 0

    session = payload.get("session_id") or "unknown-session"
    path = os.path.join(
        ROOT,
        _safe(session, "unknown-session"),
        "agent-%s.jsonl" % _safe(agent_id, "unknown-agent"),
    )

    try:
        if not os.path.isfile(path):
            return 0  # nothing recorded for this agent; silence is the reader's gap to handle

        pending, resolved, stamped, malformed = {}, set(), set(), 0
        with open(path, "r", encoding="utf-8") as handle:
            for ordinal, line in enumerate(handle):
                line = line.strip()
                if not line:
                    continue
                try:
                    record = json.loads(line)
                except Exception:
                    malformed += 1  # a malformed line IS a gap; never silently dropped
                    continue
                if not isinstance(record, dict):
                    malformed += 1
                    continue
                event = record.get("event")
                if event == "PreToolUse":
                    pending[_key(record, ordinal)] = record.get("tool")
                elif event == "PostToolUse":
                    resolved.add(_key(record, ordinal))
                elif event == _STAMP:
                    stamped.add(record.get("tool_use_id"))

        now = time.time()
        lines = []
        for key, tool in pending.items():
            if key in resolved or key in stamped:
                continue
            lines.append(json.dumps({
                "ts": now,
                "event": _STAMP,
                "agent_id": agent_id,
                "tool": tool,
                "tool_use_id": key,
                # NO `ok` FIELD, deliberately: the outcome was never observed, so any boolean
                # here would be a fabricated adjudication.
                "outcome": "UNKNOWN",
                "acceptance_evidence": False,
                "reason": "PreToolUse with no matching PostToolUse. PostToolUse does not fire on "
                          "deny/hook-block/error, so cause is unrecoverable and NOT guessed.",
                "audit": "NO_ACCEPTANCE_EVIDENCE (HYLLA.md §5) -- fail closed. This call is NOT "
                         "evidence the agent behaved, and is NOT to be read as benign.",
            }, ensure_ascii=False))
        if malformed and "__malformed_lines__" not in stamped:
            lines.append(json.dumps({
                "ts": now, "event": _STAMP, "agent_id": agent_id, "tool": None,
                "tool_use_id": "__malformed_lines__",
                "outcome": "UNKNOWN", "acceptance_evidence": False,
                "malformed_line_count": malformed,
                "reason": "Unparseable JSONL lines in this stream.",
                "audit": "NO_ACCEPTANCE_EVIDENCE (HYLLA.md §5) -- truncated/interleaved record "
                         "is a RECORDING GAP, never evidence of what the agent did.",
            }, ensure_ascii=False))
        if not lines:
            return 0

        # O_APPEND, one write. Same best-effort caveat as `agent_record.py`: no lock, no fsync.
        fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
        try:
            os.write(fd, ("\n".join(lines) + "\n").encode("utf-8"))
        finally:
            os.close(fd)
    except Exception as exc:  # a broken reconciler must never wedge the session
        try:
            with open(
                os.path.join(
                    os.environ.get("CLAUDE_PROJECT_DIR", os.getcwd()),
                    ".claude", "hooks", "agent_record_errors.log",
                ),
                "a",
                encoding="utf-8",
            ) as errlog:
                errlog.write("reconcile_failed agent=%s err=%r\n" % (agent_id, exc))
        except Exception:
            pass
    return 0


if __name__ == "__main__":
    sys.exit(main())
