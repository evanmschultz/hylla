#!/usr/bin/env python3
"""agent_audit.py — subagent tool-call audit hook (TOON output).

Fires on TWO events (wire both in .claude/settings.json):

  PostToolUse (matcher: "Agent")  — audits a direct Agent-tool dispatch.
      NOTE: background agents (the default) return immediately; the audit
      reflects the transcript AT FIRE TIME. SubagentStop is authoritative.
  SubagentStop                    — fires when a subagent the Agent tool
      launched finishes, and audits a COMPLETE stream. It does NOT fire for
      Workflow-spawned ta-* children; those reach the record only through the
      orchestrator's forced sweep() over the durable transcripts.

For each audited agent it walks the subagent JSONL transcript and emits a
TOON-format audit (https://github.com/toon-format/toon):

  - one chronological `calls` table (idx, tool, bucket, err, flags, input)
    — order preserved so the orchestrator can verify claimed sequencing
  - graphify_first verdict — CLAUDE.md HARD RULE: zero graphify calls
    before substantive work (Edit/Write/Bash) = audit finding; binds every
    agent whose stream touches the repository
  - graphify_graphs — which graph each graphify call read (main, lane:<dir>,
    mcp), since a lane agent querying main's graph cannot see its own edits
  - git_mutations table — Bash commands matching history/remote-mutating
    git verbs (read-only-git HARD RULE for all subagents)
  - out_of_scope table — calls outside the persona `tools:` frontmatter
    allowlist (.claude/agents/<agentType>.md)
  - per-bucket + error totals

Delivery: printed via hookSpecificOutput.additionalContext (inline for the
orchestrator) AND written to .claude/agent-audits/agent-<agent_id>.toon so
workflow-agent audits survive even where additionalContext isn't surfaced.
Each render REPLACES that file; nothing is appended, so the bytes on disk are
one render and a reader must not expect earlier ones beneath them.

DECLARED LIMIT OF THE RENDERING, NEVER OF THE TRANSCRIPT: a `calls` row's
input value is cut to 77 characters plus `...` (brief_input), and any TOON
cell — including a digest git_mutations command — is cut to 97 (toon_val). A
reader needing the untruncated command reads the JSONL transcript, which is
never abridged.

DECLARED RESIDUAL OF THE DIGEST: only a ZERO-call render announces itself as a
launch-time snapshot. A PostToolUse render over a stream that has STARTED but
not finished carries the ordinary header over PARTIAL totals, and render_digest
is given the TOON alone, so it cannot tell that apart from a completed stream.
Non-zero totals are therefore a floor, never a count. The audit source is the
.toon written on SubagentStop WHERE THAT EVENT FIRES; it does not fire for
Workflow-spawned children, and there the source is the orchestrator's forced
`sweep` over the durable transcripts (see sweep()).

Fail-safe: any exception logs to .claude/hooks/agent_audit_errors.log and
exits 0. Never blocks the session.
"""

from __future__ import annotations

import json
import os
import re
import sys
import traceback
from pathlib import Path

# --- Buckets ---------------------------------------------------------------

FILE_OPS = frozenset({"Read", "Edit", "Write", "MultiEdit", "Grep", "Glob",
                      "NotebookEdit"})
WEB = frozenset({"WebFetch", "WebSearch"})
TASKS = frozenset({"TaskCreate", "TaskUpdate", "TaskList", "TaskGet",
                   "TaskOutput", "TaskStop"})

BUCKET_ORDER = ["file_ops", "bash", "graphify", "hylla", "context7",
                "playwright", "lsp", "web", "agent", "skill", "task",
                "mcp_other", "other"]


def categorize(name: str) -> str:
    if name in FILE_OPS:
        return "file_ops"
    if name == "Bash":
        return "bash"
    if name in WEB:
        return "web"
    if name in ("LSP", "mcp__ide__getDiagnostics"):
        return "lsp"
    if name == "Agent":
        return "agent"
    if name == "Skill":
        return "skill"
    if name in TASKS:
        return "task"
    if name.startswith("mcp__graphify__"):
        return "graphify"
    # Every Hylla server, whatever it is registered as: `hylla`, `hylla_board`, `hylla_researcher`.
    if name.startswith("mcp__hylla_"):
        return "hylla"
    if name.startswith("mcp__plugin_context7_"):
        return "context7"
    if name.startswith("mcp__plugin_playwright_"):
        return "playwright"
    if name.startswith("mcp__"):
        return "mcp_other"
    return "other"


# Substantive work = the point by which graphify grounding must have happened.
SUBSTANTIVE = frozenset({"Edit", "Write", "MultiEdit", "NotebookEdit", "Bash"})

# Read-only git allowed to subagents; 'checkout'/'switch' flagged for review
# (could be file restore). Flag, don't verdict.
GIT_MUTATING_VERBS = frozenset({
    "commit", "push", "add", "merge", "rebase", "reset", "stash", "restore",
    "cherry-pick", "tag", "rm", "mv", "am", "apply", "checkout", "switch",
})


# `x)git` and `then(git` are one token to a whitespace split and two words to
# the shell, and both EXECUTED past the gate carrying no flag. So a segment
# ends at | ; & ( ) < > or newline as well as at whitespace.
#
# IT DOES NOT BREAK ON QUOTING CHARACTERS, and these spellings execute git
# UNFLAGGED: backtick substitution `git commit`, eval "git commit", a quoted
# verb word "git" commit, an escaped one g\it commit. Variable expansion
# (x=git; $x commit) is unreachable for a tokenizer that does not EVALUATE
# assignments: the verb is produced by the shell, not present in the string.
# The flag narrows the miss; it does not close it (HYLLA.md section 6).
WORD_BREAK_RE = re.compile(r"[|;&()<>\n]+")


def git_mutates(cmd: str) -> bool:
    """True when a segment invokes git with a MUTATING subcommand.

    The subcommand must be the first non-flag token after `git`. A verb
    matched anywhere in the segment flags `git diff crates/…/restore.rs` and
    `rg -n "worktree"` as mutations — measured twice against real research
    streams. A mutation detector that cries wolf is one the reader learns to
    skip, so precision here IS the safety property.
    """
    for seg in WORD_BREAK_RE.split(cmd):
        toks = seg.split()
        for i, tok in enumerate(toks):
            if tok != "git" and not tok.endswith("/git"):
                continue
            for nxt in toks[i + 1:]:
                if nxt.startswith("-"):
                    continue
                if nxt in GIT_MUTATING_VERBS:
                    return True
                if nxt == "branch":
                    return any(f.startswith("-") and set(f[1:]) & set("dDmM")
                               for f in toks[i + 1:])
                break
    return False

SHELL_WRITE_RE = re.compile(
    r"(^|[|;&]\s*)(tee|dd)\b|>{1,2}\s*[^&\s]|\bsed\s+-i\b|\bcp\b|\bmv\b|"
    r"\brm\b|\bmkdir\b|\btouch\b")


# --- Persona allowlist -------------------------------------------------------

def load_persona_allowlist(cwd: str, agent_type: str):
    p = Path(cwd) / ".claude" / "agents" / f"{agent_type}.md"
    if not p.is_file():
        return None
    try:
        text = p.read_text(encoding="utf-8")
    except Exception:
        return None
    m = re.match(r"---\s*\n(.*?)\n---", text, re.DOTALL)
    if not m:
        return None
    tm = re.search(r"^tools:\s*(.+)$", m.group(1), re.MULTILINE)
    if not tm:
        return None
    return {t.strip() for t in tm.group(1).split(",") if t.strip()}


def in_allowlist(name: str, allowlist) -> bool:
    if name in allowlist or "*" in allowlist:
        return True
    for entry in allowlist:
        if entry.endswith("*") and name.startswith(entry[:-1]):
            return True
    return False


# --- Transcript parsing ------------------------------------------------------

PREFERRED_KEYS = ("command", "file_path", "pattern", "query", "prompt",
                  "skill", "url", "path")


def brief_input(inp) -> str:
    if not isinstance(inp, dict) or not inp:
        return ""
    keys = [k for k in PREFERRED_KEYS if k in inp]
    keys += [k for k in inp if k not in keys][: max(0, 3 - len(keys))]
    parts = []
    for k in keys[:3]:
        v = inp[k]
        if isinstance(v, (str, int, float, bool)):
            sv = re.sub(r"\s+", " ", str(v))
            if len(sv) > 80:
                sv = sv[:77] + "..."
            parts.append(f"{k}={sv}")
        else:
            parts.append(f"{k}=<{type(v).__name__}>")
    return " ".join(parts)


def extract_calls(jsonl_path: Path):
    """One pass: tool_use entries in order + tool_result error map."""
    calls, errors = [], {}
    try:
        with jsonl_path.open("r", encoding="utf-8") as f:
            for line in f:
                line = line.strip()
                if not line:
                    continue
                try:
                    rec = json.loads(line)
                except json.JSONDecodeError:
                    continue
                content = rec.get("message", {}).get("content", [])
                if not isinstance(content, list):
                    continue
                for c in content:
                    if not isinstance(c, dict):
                        continue
                    if rec.get("type") == "assistant" and \
                            c.get("type") == "tool_use":
                        calls.append({
                            "id": c.get("id", ""),
                            "name": c.get("name", "?"),
                            "input": c.get("input", {}) or {},
                            # A CLI graphify call reads the graph under the
                            # directory it runs in, so the record's cwd is
                            # half of which graph was queried.
                            "cwd": str(rec.get("cwd") or ""),
                        })
                    elif rec.get("type") == "user" and \
                            c.get("type") == "tool_result":
                        errors[c.get("tool_use_id", "")] = \
                            bool(c.get("is_error"))
    except Exception:
        pass
    return calls, errors


# --- Agent transcript discovery ----------------------------------------------

def hook_home() -> Path:
    """`main/.claude` — deterministic regardless of the session's cwd.

    Bare-root and worktree sessions resolve `cwd` differently; anchoring
    audits and the error log to this script's own location keeps ONE
    audit trail instead of silently sharding it per project dir.
    """
    return Path(__file__).resolve().parent.parent


def subagents_dir(cwd: str, session_id: str) -> Path:
    flat = cwd.replace("/", "-")
    return (Path.home() / ".claude" / "projects" / flat / session_id /
            "subagents")


def project_dirs(cwd: str):
    """Project dirs a transcript may live under, most-specific first.

    A bare-root session and its worktree resolve to different project dirs;
    probe both so a cwd mismatch cannot silence the audit.
    """
    seen = []
    for c in (cwd, str(Path(cwd).parent), str(Path(cwd) / "main")):
        d = Path.home() / ".claude" / "projects" / c.replace("/", "-")
        if d not in seen:
            seen.append(d)
    return seen


def candidate_transcripts(cwd: str, session_id: str, agent_id: str):
    """Every layout a subagent transcript may occupy, most-specific first.

    Direct Agent-tool children land at `subagents/agent-<id>.jsonl`;
    Workflow-spawned children land at
    `subagents/workflows/<runId>/agent-<id>.jsonl`.

    SubagentStop reports the SUBAGENT's session id, not the parent's, so a
    session-scoped lookup misses every stop event. The agent id is globally
    unique, so a session-blind sweep of the project dir is the reliable key;
    the session-scoped probe stays first because it is exact when it hits.
    """
    yielded = set()

    def emit(root: Path):
        if not root.is_dir():
            return
        direct = root / f"agent-{agent_id}.jsonl"
        for p in ([direct] if direct.is_file() else []) + \
                 sorted(root.rglob(f"agent-{agent_id}.jsonl")):
            if p.is_file() and p not in yielded:
                yielded.add(p)
                yield p

    roots = []
    if session_id:
        roots = [d / session_id / "subagents" for d in project_dirs(cwd)]
    for root in roots:
        yield from emit(root)
    # Session-blind fallback: any session under any candidate project dir.
    for d in project_dirs(cwd):
        if not d.is_dir():
            continue
        for p in sorted(d.glob(f"*/subagents/**/agent-{agent_id}.jsonl")):
            if p.is_file() and p not in yielded:
                yielded.add(p)
                yield p


def resolve_transcript(hook_input: dict):
    """Return (agent_id, jsonl_path) or (None, None)."""
    cwd = hook_input.get("cwd") or os.getcwd()
    session_id = hook_input.get("session_id", "")

    # 1. Explicit agent transcript path (SubagentStop).
    for key in ("agent_transcript_path", "transcript_path"):
        tp = hook_input.get(key)
        if tp:
            p = Path(tp)
            m = re.match(r"agent-(.+)\.jsonl$", p.name)
            if m and p.is_file():
                return m.group(1), p

    # 2. Explicit agent id.
    agent_id = None
    for key in ("agent_id", "agentId"):
        v = hook_input.get(key)
        if isinstance(v, str) and v:
            agent_id = v
            break
    tr = hook_input.get("tool_response")
    if not agent_id and isinstance(tr, dict):
        for key in ("agentId", "agent_id", "id"):
            v = tr.get(key)
            if isinstance(v, str) and v:
                agent_id = v
                break

    # 3. Fallback: match tool_use_id against subagent meta files. Recursive
    #    so Workflow run subdirectories are covered, not just the top level.
    if not agent_id and hook_input.get("tool_use_id") and session_id:
        sd = subagents_dir(cwd, session_id)
        if sd.is_dir():
            for mf in sd.rglob("agent-*.meta.json"):
                try:
                    meta = json.loads(mf.read_text(encoding="utf-8"))
                except Exception:
                    continue
                if meta.get("toolUseId") == hook_input["tool_use_id"]:
                    agent_id = mf.name[len("agent-"):-len(".meta.json")]
                    break

    if not agent_id:
        return None, None
    for cand in candidate_transcripts(cwd, session_id, agent_id):
        return agent_id, cand
    return agent_id, None


def load_meta(jsonl_path: Path):
    mp = jsonl_path.parent / (jsonl_path.stem + ".meta.json")
    if mp.is_file():
        try:
            return json.loads(mp.read_text(encoding="utf-8"))
        except Exception:
            pass
    return {}


# --- TOON rendering ----------------------------------------------------------

def toon_val(v: str) -> str:
    """Quote a TOON cell per spec if it contains delimiter/structural chars."""
    v = re.sub(r"\s+", " ", str(v)).strip()
    if len(v) > 100:
        v = v[:97] + "..."
    if any(ch in v for ch in ',:"') or v != v.strip():
        return '"' + v.replace('"', '\\"') + '"'
    return v


def is_graphify_call(c) -> bool:
    """Graphify reached via MCP tool OR the `graphify` CLI through Bash.

    Counting only `mcp__graphify__*` produced FAIL_NO_GRAPHIFY for agents
    that correctly grounded via `graphify query|explain|path` (observed
    2026-07-29). A false-negative mandate flag is worse than none: it
    trains the orchestrator to ignore the verdict.
    """
    if categorize(c["name"]) == "graphify":
        return True
    if c["name"] != "Bash":
        return False
    cmd = str(c.get("input", {}).get("command", ""))
    return re.search(r"(^|[|;&]\s*)graphify\s+\w", cmd) is not None


def is_graphify_probe(c) -> bool:
    """Non-substantive availability probe (`which graphify`, `ls graphify-out`).

    Tolerated before grounding; it inspects no repository architecture.
    """
    if c["name"] != "Bash":
        return False
    cmd = str(c.get("input", {}).get("command", ""))
    return bool(re.search(r"which\s+graphify|ls\s+graphify-out", cmd))


# Calls that look at or change this repository. The graphify-first rule binds
# EVERY agent, keyed on what it DID rather than on its type name: a rule keyed
# on names goes silently dead the moment the names change, and an agent whose
# stream touches no repository owes no code-graph grounding.
REPO_WORK = SUBSTANTIVE | frozenset({"Read", "Grep", "Glob", "LSP"})

# `cd <dir>` before the graphify word, in the same command string.
_CD_RE = re.compile(r"(?:^|[|;&(]\s*)cd\s+(\"[^\"]*\"|'[^']*'|[^\s;&|)]+)")


def graphify_graph(c) -> str:
    """Which graph one graphify call read: `main`, `lane:<dir>`, `mcp`, or a path.

    The CLI reads `graphify-out/graph.json` under the directory it runs in
    (graphify SKILL.md, "Fast path — existing graph"), so a lane agent that
    queries from `main/` grounds itself in a graph without its own edits. The
    MCP server reads whatever graph it was started on, which the stream does
    not show, so it is labelled `mcp` rather than guessed.
    """
    if categorize(c["name"]) == "graphify":
        return "mcp"
    cmd = str(c.get("input", {}).get("command", ""))
    at = re.search(r"(^|[|;&]\s*)graphify\s+\w", cmd)
    base = str(c.get("cwd") or "")
    for m in _CD_RE.finditer(cmd[:at.start() if at else len(cmd)]):
        d = m.group(1).strip("'\"")
        base = d if os.path.isabs(d) or not base else os.path.join(base, d)
    if not base:
        return "unknown"
    base = os.path.normpath(base)
    name = os.path.basename(base)
    if name == "main":
        return "main"
    if os.path.basename(os.path.dirname(base)) == "lanes":
        return f"lane:{name}"
    return base


def graphify_graphs(calls) -> list[str]:
    """Every distinct graph the agent's graphify calls read, first use first."""
    seen = []
    for c in calls:
        if is_graphify_call(c):
            g = graphify_graph(c)
            if g not in seen:
                seen.append(g)
    return seen


def graphify_verdict(calls) -> str:
    """CLAUDE.md's graphify-first HARD RULE, asked of every agent."""
    first_graphify = next((i for i, c in enumerate(calls)
                           if is_graphify_call(c)), None)
    if first_graphify is None and not any(c["name"] in REPO_WORK
                                          or categorize(c["name"]) == "lsp"
                                          for c in calls):
        return "N/A_NO_REPO_WORK"
    first_substantive = next((i for i, c in enumerate(calls)
                              if c["name"] in SUBSTANTIVE
                              and not is_graphify_call(c)
                              and not is_graphify_probe(c)), None)
    if first_graphify is None:
        return "FAIL_NO_GRAPHIFY"
    if first_substantive is not None and first_graphify > first_substantive:
        return "LATE_AFTER_SUBSTANTIVE"
    return "PASS"


def render_toon(event: str, agent_id: str, meta: dict, calls, errors,
                allowlist) -> str:
    agent_type = meta.get("agentType", "unknown")
    desc = meta.get("description", "")
    rows, oos, git_muts = [], [], []
    counts = {b: 0 for b in BUCKET_ORDER}
    err_total = 0

    for idx, c in enumerate(calls, 1):
        name = c["name"]
        bucket = categorize(name)
        counts[bucket] += 1
        is_err = errors.get(c["id"], False)
        err_total += is_err
        flags = []
        if allowlist is not None and not in_allowlist(name, allowlist):
            flags.append("oos")
            oos.append((idx, name))
        if name == "Bash":
            cmd = str(c["input"].get("command", ""))
            if git_mutates(cmd):
                flags.append("git_mut")
                git_muts.append((idx, cmd))
        rows.append((idx, name, bucket, "ERR" if is_err else "",
                     "+".join(flags), brief_input(c["input"])))

    lines = ["agent_audit:",
             f"  event: {event}",
             f"  agent_id: {toon_val(agent_id)}",
             f"  agent_type: {toon_val(agent_type)}",
             f"  description: {toon_val(desc)}",
             f"  tool_uses_total: {len(calls)}",
             f"  errors_total: {err_total}",
             f"  graphify_first: {graphify_verdict(calls)}",
             f"  graphify_graphs: {toon_val(','.join(graphify_graphs(calls)) or 'none')}",
             ""]

    if not calls:
        lines.append("calls[0]:")
    else:
        lines.append(f"calls[{len(calls)}]{{idx,tool,bucket,err,flags,input}}:")
        for r in rows:
            lines.append("  " + ",".join(toon_val(x) if x != "" else ""
                                         for x in r))
    lines.append("")

    if git_muts:
        lines.append(f"git_mutations[{len(git_muts)}]{{idx,command}}:")
        for idx, cmd in git_muts:
            lines.append(f"  {idx},{toon_val(cmd)}")
    else:
        lines.append("git_mutations[0]:")
    lines.append("")

    if oos:
        lines.append(f"out_of_scope[{len(oos)}]{{idx,tool}}:")
        for idx, name in oos:
            lines.append(f"  {idx},{toon_val(name)}")
    else:
        lines.append("out_of_scope[0]:")
        if allowlist is None:
            lines.append("  # persona allowlist not found; scope unchecked")
    lines.append("")

    lines.append("totals:")
    for b in BUCKET_ORDER:
        if counts[b]:
            lines.append(f"  {b}: {counts[b]}")
    lines.append(f"  errors: {err_total}")
    lines.append(f"  git_mutations: {len(git_muts)}")
    lines.append(f"  out_of_scope: {len(oos)}")
    return "\n".join(lines)


# --- Plumbing ----------------------------------------------------------------

def log_error(_cwd: str, msg: str) -> None:
    try:
        lp = hook_home() / "hooks" / "agent_audit_errors.log"
        lp.parent.mkdir(parents=True, exist_ok=True)
        with lp.open("a", encoding="utf-8") as f:
            f.write(msg.rstrip() + "\n")
    except Exception:
        pass


def persist_audit(_cwd: str, agent_id: str, toon: str) -> None:
    try:
        d = hook_home() / "agent-audits"
        d.mkdir(parents=True, exist_ok=True)
        (d / f"agent-{agent_id}.toon").write_text(toon + "\n",
                                                  encoding="utf-8")
    except Exception:
        pass


DIGEST_HEADER = (
    "AGENT AUDIT DIGEST — exceptions only. Full call-by-call stream:")

# A PostToolUse digest for an ASYNC launch renders while the child transcript
# is still empty, so every total is 0 BY CONSTRUCTION rather than by conduct.
# Read as a result, that zero is the strongest possible acceptance evidence
# for exactly the streams nobody has audited, so the header has to say what it
# is and send the reader to the toon SubagentStop persists afterwards.
EMPTY_STREAM_HEADER = (
    "AGENT AUDIT DIGEST — LAUNCH-TIME SNAPSHOT OVER AN EMPTY STREAM. Zero "
    "tool calls were recorded when this rendered, so every total below is 0 "
    "BY CONSTRUCTION and supplies NO ACCEPTANCE EVIDENCE. The audit source is "
    "the post-completion .toon, written on SubagentStop:")


def render_digest(toon: str, agent_id: str) -> str:
    """The exceptions plus a pointer, not the whole call table.

    The full TOON is ~1.2k tokens and every finished agent injected one into the parent, so a
    30-agent wave spent ~37k tokens on audits that were already on disk and permanently resident
    thereafter. What a verdict actually turns on is narrow: did anything run outside the persona
    allowlist, did anything mutate git, did calls error. Those ride inline; the call-by-call table
    is one Read away and is only ever needed once something above is non-zero.

    Falls back to the full TOON if the expected sections are absent — a parse miss must cost
    tokens, never evidence.
    """
    path = hook_home() / "agent-audits" / f"agent-{agent_id}.toon"
    try:
        m = re.search(r"^\s*tool_uses_total:\s*(\d+)\s*$", toon, re.MULTILINE)
        if m is None:
            return toon
        tool_uses_total = int(m.group(1))
        keep, section = [], None
        for line in toon.splitlines():
            head = line.split("[", 1)[0].split(":", 1)[0]
            if head in ("git_mutations", "out_of_scope", "totals"):
                section = head
                empty = line.rstrip().endswith("[0]:")
                if section == "totals" or not empty:
                    keep.append(line)
                else:
                    section = None
                continue
            if section and line.startswith(("  ", "\t")) and line.strip():
                keep.append(line)
            elif not line.strip():
                section = None
        totals_at = next((i for i, ln in enumerate(keep)
                          if ln.startswith("totals")), None)
        if totals_at is None:
            return toon
        # Without it the reader cannot tell totals earned over a real stream
        # from totals ranging over none at all.
        keep.insert(totals_at + 1, f"  tool_uses_total: {tool_uses_total}")
        # Inline, because a verdict that binds every agent is only acted on
        # where the parent reads it.
        at = totals_at + 2
        for key in ("graphify_first", "graphify_graphs"):
            g = re.search(rf"^\s*{key}:.*$", toon, re.MULTILINE)
            if g:
                keep.insert(at, "  " + g.group(0).strip())
                at += 1
        if tool_uses_total == 0:
            return (EMPTY_STREAM_HEADER + f"\n  {path}\n" + "\n".join(keep))
        return (DIGEST_HEADER + f"\n  {path}\n"
                "Read it before accepting any result whose totals below are non-zero, and "
                "whenever the agent's own account of what it did is load-bearing.\n"
                + "\n".join(keep))
    except Exception:
        return toon


def audit_file(path: Path, event: str = "sweep") -> str:
    """Render + persist one transcript's audit. Returns the TOON."""
    agent_id = re.sub(r"^agent-|\.jsonl$", "", path.name)
    meta = load_meta(path)
    allowlist = load_persona_allowlist(str(hook_home().parent),
                                       meta.get("agentType", "unknown"))
    calls, errors = extract_calls(path)
    toon = render_toon(event, agent_id, meta, calls, errors, allowlist)
    persist_audit(str(hook_home().parent), agent_id, toon)
    return toon


def sweep(target: Path) -> int:
    """Orchestrator-forced audit of a run dir or a single transcript.

    The SubagentStop hook does not fire for Workflow-spawned children
    (observed 2026-07-29), so hook delivery alone cannot satisfy the
    complete-tool-call-audit invariant. This mode is the fail-closed
    backstop: it reads the durable transcripts directly. Exit 1 when a
    target yields no transcript, so a silent miss cannot read as success.
    """
    if target.is_file():
        print(audit_file(target))
        return 0
    found = sorted(target.rglob("agent-*.jsonl"))
    if not found:
        print(f"AUDIT-FAIL no transcripts under {target}", file=sys.stderr)
        return 1
    for p in found:
        print(audit_file(p))
        print()
    return 0


def audit_agent(agent_id: str) -> int:
    """Audit one agent by id — the orchestrator's pre-acceptance step.

    Resolving from the id alone is what makes the audit routinely runnable:
    the id is what the Agent tool hands back, and it is stable across the
    session-id mismatch that SubagentStop reports. Exit 1 on no transcript,
    so an unauditable delegate cannot read as an accepted one.
    """
    for p in candidate_transcripts(os.getcwd(), "", agent_id):
        print(audit_file(p, event="pre-acceptance"))
        return 0
    print(f"AUDIT-FAIL no transcript for agent {agent_id} — FAILS CLOSED, "
          f"the verdict supplies no acceptance evidence", file=sys.stderr)
    return 1


def main() -> int:
    if len(sys.argv) > 2 and sys.argv[1] == "--sweep":
        return sweep(Path(sys.argv[2]).expanduser())
    if len(sys.argv) > 2 and sys.argv[1] == "--agent":
        return audit_agent(sys.argv[2])

    cwd = os.getcwd()
    try:
        raw = sys.stdin.read()
        if not raw.strip():
            return 0
        hook_input = json.loads(raw)
        event = hook_input.get("hook_event_name", "")
        cwd = hook_input.get("cwd") or cwd

        if event == "PostToolUse" and hook_input.get("tool_name") != "Agent":
            return 0

        agent_id, jsonl_path = resolve_transcript(hook_input)
        if not agent_id or jsonl_path is None:
            log_error(cwd, f"transcript_unresolved event={event} "
                           f"agent_id={agent_id} "
                           f"tool_use_id={hook_input.get('tool_use_id')}")
            return 0

        meta = load_meta(jsonl_path)
        allowlist = load_persona_allowlist(cwd,
                                           meta.get("agentType", "unknown"))
        calls, errors = extract_calls(jsonl_path)
        toon = render_toon(event, agent_id, meta, calls, errors, allowlist)

        persist_audit(cwd, agent_id, toon)
        # additionalContext ONLY on PostToolUse (parent-side). On SubagentStop
        # it is delivered into the FINISHED SUBAGENT as a new turn, which
        # clobbers the agent's final report (observed 2026-07-10, 3/3 agents
        # derailed). SubagentStop audits persist to .claude/agent-audits/ and
        # the orchestrator reads them on demand.
        if event == "PostToolUse":
            print(json.dumps({"hookSpecificOutput": {
                "hookEventName": event,
                "additionalContext": render_digest(toon, agent_id),
            }}))
        return 0
    except Exception:
        log_error(cwd, traceback.format_exc())
        return 0


if __name__ == "__main__":
    sys.exit(main())
