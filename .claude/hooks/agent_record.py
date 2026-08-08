"""Append-only per-subagent tool-call recorder.

WHY THIS EXISTS, and why it is NOT `agent_audit.py`:
HYLLA.md §5 requires the orchestrator to audit every delegate's full chronological tool-call
stream. `PreToolUse`/`PostToolUse` DO fire inside subagents and carry `agent_id`, but the
settings matchers are `Bash` and `Agent` only, so every OTHER tool a subagent calls (Read, Edit,
Write, Grep, LSP, every MCP tool) is invisible. The stream the audit rule depends on has a hole.

The obvious fix -- widen the matcher to `.*` and point it at `agent_audit.py` -- is WRONG twice
over, which is the whole reason this file is separate:
  1. `agent_audit.py` injects `additionalContext` on every fire. Under a `.*` matcher that
     re-injects a growing transcript summary into the model's context on EVERY tool call: O(n^2)
     token growth over a session.
  2. It resolves and parses the subagent's whole JSONL transcript per fire -- fine once at
     SubagentStop, ruinous per call.

So: this recorder is deliberately dumb. It WRITES and it SHUTS UP.
  - Injects NOTHING. Prints nothing on the success path. It can never grow model context.
  - No-ops unless `agent_id` is present, so main-loop calls pay only interpreter startup.
    Run it with `python3 -S -B` and keep the import list to stdlib essentials -- it is on the
    hot path of every tool call in the session.
  - Never blocks a tool call. Any failure is swallowed to a sidecar error log and exit 0; a
    broken recorder must never wedge the session.

FAIL-CLOSED IS THE READER'S JOB, NOT THIS FILE'S. Silence here means "not recorded", never
"nothing happened". `cas_audit` treats a missing or truncated stream as NO ACCEPTANCE EVIDENCE
(HYLLA.md §5). This file must never be read as proof a subagent behaved -- only as evidence of
what it was observed doing.

RECORD FIDELITY, three properties a reader depends on:
  - `input_role` disambiguates `input`. Pre = REQUESTED, Post = EXECUTED; they are NOT the same
    text (see `_INPUT_ROLE`).
  - `_trim` keeps HEAD AND TAIL. Verdict bytes live at the tail (test summaries, exit lines);
    head-only truncation destroyed exactly the evidence the audit needs.
  - The oversize fallback still carries a trimmed input + `input_sha256`, so an over-ceiling
    call stays auditable instead of degrading to a name-only stub.
"""

import hashlib
import json
import os
import sys
import time

# One dir per session; one JSONL per agent. Sits beside the .toon audits that
# `agent_audit.py` still writes at SubagentStop -- the two are complementary, not
# alternatives: this is the per-call stream, that is the end-of-run summary.
ROOT = os.path.join(
    os.environ.get("CLAUDE_PROJECT_DIR", os.getcwd()),
    ".claude",
    "agent-records",
)


# `tool_input` means DIFFERENT things per event and the difference is not cosmetic: wrapper hooks
# rewrite commands AFTER PreToolUse fires (measured: 23 of 78 matched Bash pairs in one run, e.g.
# `git status` -> `rtk git status`). Pre = what the model ASKED for, Post = what actually RAN. An
# auditor reconciling claimed-vs-actual against unlabeled Pre records reads pre-rewrite text and
# cannot tell. Labeling is the whole fix.
# DO NOT make this hook read back the Pre record to diff the two -- that is a file read on the hot
# path of EVERY tool call. The READER joins Pre/Post by `tool_use_id` offline; the hook only labels.
_INPUT_ROLE = {"PreToolUse": "requested", "PostToolUse": "executed"}


def _agent_id(payload):
    """Subagent marker. Absent => main loop => no-op.

    Checks BOTH top-level spellings AND the nested `tool_response` shape. The nested case
    is not hypothetical: a `PostToolUse` on the Agent tool carries the child's id at
    `tool_response.agentId`, and `agent_audit.py`'s resolver already handles it. An earlier
    version of this file checked only the top level, so the `.sh` prefilter (which greps raw
    text and therefore DID match) invoked Python, which then silently discarded the record --
    a hole in exactly the stream HYLLA.md §5 depends on.
    """
    for key in ("agent_id", "agentId"):
        value = payload.get(key)
        if isinstance(value, str) and value:
            return value
    nested = payload.get("tool_response")
    if isinstance(nested, dict):
        for key in ("agent_id", "agentId"):
            value = nested.get(key)
            if isinstance(value, str) and value:
                return value
    return None


def _safe(component, fallback):
    """Path-segment sanitizer. Ids reach us from hook stdin and are UNTRUSTED.

    An id of `../../x` would otherwise escape the records dir entirely (proven by
    normalization: ROOT + `../../escaped` + `agent-../../agent.jsonl` resolves outside the
    tree). Whitelist rather than blacklist, and never let a sanitized value collapse to empty.

    MUST BE INJECTIVE. A plain strip is not: `a/b` and `ab` both reduce to `ab`, which merged
    two distinct agents into one JSONL and silently falsified the one-file-per-agent premise
    the audit depends on. So whenever the input is not already a clean, short segment, a digest
    of the ORIGINAL is appended -- distinct inputs keep distinct paths.
    """
    raw = str(component)
    cleaned = "".join(c for c in raw if c.isalnum() or c in "-_")
    if cleaned == raw and 0 < len(cleaned) <= 128:
        return cleaned  # already a safe segment; keep it human-readable
    digest = hashlib.sha256(raw.encode("utf-8", "replace")).hexdigest()[:12]
    stem = cleaned[:64]
    return ("%s-%s" % (stem, digest)) if stem else ("%s-%s" % (fallback, digest))


def _trim(value, limit=4096):
    """Bound a single field so one giant Write payload cannot blow up the record.

    Truncation is REPORTED, never silent (HYLLA.md §1.1.22 NO SILENT CAPS): the marker
    carries both the elided count and the original length.

    KEEPS HEAD AND TAIL, never head-only. Command output puts its verdict at the TAIL --
    `cargo nextest`'s `Summary [...] N tests run: N passed` is the last line. Head-only
    truncation ate exactly that, so a builder's claimed pass count could not be confirmed from
    the record and needed an out-of-band re-run. Total stays bounded by `limit`: raising the cap
    was rejected as it inflates every record to fix a tail-only problem.
    """
    if isinstance(value, str) and len(value) > limit:
        head = (limit * 3) // 4  # head skews larger: args/prologue carry the call's identity
        tail = limit - head
        return "%s...[TRUNCATED %d chars of %d]...%s" % (
            value[:head], len(value) - head - tail, len(value), value[-tail:]
        )
    if isinstance(value, dict):
        return {k: _trim(v, limit) for k, v in value.items()}
    if isinstance(value, list):
        return [_trim(v, limit) for v in value[:64]]
    return value


def main():
    try:
        payload = json.load(sys.stdin)
    except Exception:
        return 0

    agent_id = _agent_id(payload)
    if agent_id is None:
        return 0  # main loop: the orchestrator's own stream is already in context

    session = payload.get("session_id") or "unknown-session"
    event = payload.get("hook_event_name")
    record = {
        "ts": time.time(),
        "event": event,
        "agent_id": agent_id,
        "tool": payload.get("tool_name"),
        "tool_use_id": payload.get("tool_use_id"),
        "cwd": payload.get("cwd"),
        # Field name `input` is LOAD-BEARING -- existing jq readers key on it; never rename.
        "input": _trim(payload.get("tool_input")),
        # Unknown event => "unknown", never a guessed role: a wrong label is worse than no label.
        "input_role": _INPUT_ROLE.get(event, "unknown"),
    }

    # PostToolUse carries the result. Record success/failure explicitly -- an ATTEMPTED
    # but denied call is itself audit evidence (HYLLA.md §5: a denied attempt outside the
    # allowlist still fails the dispatch), so a failed call must never go unrecorded.
    if "tool_response" in payload:
        response = payload.get("tool_response")
        record["ok"] = not (
            isinstance(response, dict) and response.get("is_error")
        )
        record["response"] = _trim(response, 2048)

    try:
        directory = os.path.join(ROOT, _safe(session, "unknown-session"))
        os.makedirs(directory, exist_ok=True)
        path = os.path.join(directory, "agent-%s.jsonl" % _safe(agent_id, "unknown-agent"))
        line = json.dumps(record, ensure_ascii=False)
        # Bound the WHOLE record, not just individual fields. `_trim` caps each string but a
        # record with many trimmed fields still exceeded 8 KiB in testing.
        if len(line) > 16384:
            # A name-only stub is UNAUDITABLE, so the fallback still carries the input: hard-trimmed
            # for a bound, plus a digest of the FULL original so a reader can still prove WHICH input
            # this was. Serialized first (`input_serialized` flags the type change) because trimming
            # one string is deterministically bounded, whereas per-field trim of a wide dict is not.
            raw_input = json.dumps(
                payload.get("tool_input"), ensure_ascii=False, sort_keys=True, default=str
            )
            line = json.dumps({
                "ts": record["ts"], "event": record["event"], "agent_id": agent_id,
                "tool": record.get("tool"), "tool_use_id": record.get("tool_use_id"),
                "input_role": record["input_role"],
                "input": _trim(raw_input, 1024), "input_serialized": True,
                "input_sha256": hashlib.sha256(raw_input.encode("utf-8", "replace")).hexdigest(),
                "oversize_record_bytes": len(line),
            }, ensure_ascii=False)
        # O_APPEND + ONE write syscall. NOTE: this is best-effort, NOT a guarantee --
        # POSIX atomicity for concurrent regular-file appends is not specified (PIPE_BUF
        # governs pipes/FIFOs, not files), and there is no lock or fsync here. Concurrent
        # same-agent writers could in principle interleave. Acceptable because each subagent
        # writes its OWN file, but a reader must treat a malformed line as a RECORDING GAP
        # (fail closed, HYLLA.md §5), never as evidence of what the agent did.
        fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
        try:
            os.write(fd, (line + "\n").encode("utf-8"))
        finally:
            os.close(fd)
    except Exception as exc:  # never wedge a tool call over a logging failure
        try:
            with open(
                os.path.join(
                    os.environ.get("CLAUDE_PROJECT_DIR", os.getcwd()),
                    ".claude",
                    "hooks",
                    "agent_record_errors.log",
                ),
                "a",
                encoding="utf-8",
            ) as errlog:
                errlog.write("record_failed agent=%s err=%r\n" % (agent_id, exc))
        except Exception:
            pass
    return 0


if __name__ == "__main__":
    sys.exit(main())
