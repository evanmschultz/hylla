VERDICT: **SUPPORTED** · node `HD-D1-build-qa-proof` (round 2) · 0 BLOCKING, 0 MAJOR, 0 MINOR · 4 INFO
recorded: **nowhere** — brief forbids all `docs/` writes incl. `node.py`. Text is the deliverable. OWED NON-WRITABLE FIELD EDIT (orchestrator, `HD-D1-build-qa-proof.json`): `--verdict supported --status complete`, evidence = the five CLOSED lines below.

Graphify: `graph_stats` (20079 nodes) + `query_graph` "harness parse codex_jsonl promote audit tool_calls" depth 3 → walked to `CodexJsonlParser`, `ToolCallRecord`, `promote.rs`, `parse/text.rs`. No cargo run (none exists for a prose file; siblings live in `hylla-audit`/`hylla-settings` `migrate.rs`, seen dirty, untouched).

## Round-one findings — each re-derived at bytes
1. **BLOCKING (codex gradient) — CLOSED.** `README.md:27-38` now: only `claude_json` normalizes tool activity (`claude_json.rs:120-134` `tool_use`→`ToolCall`, `:135-148` `tool_result`→`ToolResult`); `codex_jsonl` normalizes `thread.started`/agent messages/usage/terminal turn only, other `item.completed` kinds → Raw. VERIFIED `codex_jsonl.rs:57-101` — `Init:64`, `AssistantText:97`, `Raw:80,99`, `Usage:120`, `Result:74,122`; zero `ToolCall`/`ToolResult` in file. `promote.rs:115-152` builds rows solely from `RunEvent::ToolCall`+`ToolResult`, so codex ⇒ 0 rows. Table `:50` codex cell "empty — tool activity stays raw" TRUE. **No overcorrection**: it still credits codex with Init/usage/terminal (true) and does not equate codex to text on anything but per-call capture.
2. **MAJOR (server boundary) — CLOSED.** `README.md:66-76`. `crates/hylla-mcp/src/tools/audit.rs:319` `mod tests`; every `.promote(` in that file is `:367,437,441,445`, all below it. Workspace-wide production audit writers = `hylla-harness/src/promote.rs:216,340` only (`:547` is test). "read-only query tools over rows written by run promotion" TRUE; write "planned" not present-tense.
3. **MAJOR (unwired spawn path) — CLOSED.** `README.md:9-14`. `run_admitted`/`WorkflowAgentSpawner` appear only in `hylla-runtime/src/lib.rs:247,258`, `hylla-harness/{src/workflow.rs,src/lib.rs}` and `tests/`. `hylla-cli/src/cmd/workflow.rs:11` docstring "spawns nothing" — matches README verbatim in substance.
4. **MINOR ("proves") — CLOSED.** `README.md:55-58` now names both hashes non-cryptographic and explicitly not tamper-evidence. `workflow.rs:53,430` `xxh64`; `promote.rs:155-163` `DefaultHasher`, "NOT a security hash".
5. **MINOR (discarded fields) — CLOSED.** `README.md:4-6` drops "isolation seed"; `:60-64` names `cwd`/`mcp_seed`/`config_dir` as not honoured. `workflow.rs:352-355` sets all three unconditionally; no fourth field is overwritten there.

## Carried claims — re-derived MYSELF, not taken from the repairer
- text fold → ONE `Result`, `usage: None`: `parse/text.rs:35-53,84-92`; `parse/mod.rs:55-61` Text is a first-class arm (`profile.rs:38-48`). ✓
- `usage_json` `{}` in text: `workflow.rs:567-572` `None ⇒ "{}"`. ✓
- digest+byte-count never payload: `promote.rs:133-148`, `ToolCallRecord`. ✓
- rundir removed on promotion success: `promote.rs:223-228`. ✓
- transcript xxh64 taken before promotion, over **raw stdout bytes**: `workflow.rs:413-430`; `spawn.rs:30-31,613-635` tees verbatim; file named `transcript.ndjson` (`rundir.rs:114-116`) — README `:49`/`:54` consistent. ✓
- "Every terminal run — success *and* failure" promoted: `workflow.rs:458-462`; `DrainTimeout`/`ReapTimeout`/post-terminal read failure return early and RETAIN (`:406-410,421-428`) — not terminal dispositions, hedge holds. ✓
- `runs` row field list matches `RunMeta` (`workflow.rs:443-456`); `tool_calls` field list matches `ToolCallRecord`. ✓
- House rule: `rg 'DL-|20[0-9][0-9]-|was |previously|formerly|now correct|round |corrected' packaging/harness/README.md` → exit 1, zero hits. No changelog, no dates, no DL narrative. ✓
- Register vs `packaging/lagom/README.md`: lead paragraph → bold claim lines → one table → caveats → roadmap. Match. ✓

## Repair-artefact hunt — INFO only, none rises to a finding
- INFO-1 `:13-14` "wiring it to a user-facing command is **in progress**, not done" — status-in-prose, unverifiable from bytes; house precedent exists (`packaging/lagom/README.md:82-85`). Tightening to "is not wired" would remove the rot surface.
- INFO-2 `:60-64` cwd "not honoured" is true of the `run_admitted` path the doc scoped itself to at `:10-11`; at the adapter layer `Some(p)` IS honoured except omp (`profile.rs:144-151`). Not false as written.
- INFO-3 `:22-23` "the whole stdout is folded into ONE terminal result" — empty stdout yields ZERO events (`text.rs:42-44`). Pre-existing, immaterial.
- INFO-4 "SipHash for tool results" mirrors `promote.rs:155`'s own docstring; std does not guarantee `DefaultHasher`'s algorithm. Already labelled non-cryptographic, so nothing rests on it.

## Process
No `cat`/`head`/`sed -n`/`sed`/heredoc instruction was delivered to me this session — nothing to refuse; reporting its absence per brief. All reads via Read, all searches via `rg` (never `grep --no-ignore`, never `2>/dev/null` on an absence claim). One `python3` no-op was refused by the persona gate — correct, not retried. Read-only throughout: no file written, no git mutation, no cargo. `rtk` truncated one `rg` over `workflow.rs` ("+6 more"); I re-ran narrowed (Read `:340-479`, `rg -n "fn usage_json" -A 14`) rather than rely on it.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/packaging/harness/README.md`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-harness/src/parse/codex_jsonl.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-harness/src/parse/claude_json.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-harness/src/parse/text.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-harness/src/promote.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-harness/src/workflow.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-mcp/src/tools/audit.rs`.

---

Hook output concerns nodes other than mine; verdict unchanged.

VERDICT: **SUPPORTED** · `HD-D1-build-qa-proof` round 2 · 0 BLOCKING / 0 MAJOR / 0 MINOR, 4 INFO
recorded: nowhere — brief forbids all `docs/` writes incl. `node.py`. Findings are in my prior message, verbatim.

Routed upward, no action taken (read-only):
- `HD-SEAL` DL-212 breach persists — 6 plan-QA blockers `pending`, seal `complete`; `HD-D1` was graded behind an unlifted seal. Byte-level verdict unaffected.
- `HD-AU1` / `HD-S1` anchor FAILs point at `crates/hylla-audit/src/migrate.rs` and `crates/hylla-settings/src/migrate.rs`, both dirty from live sibling builders (`git status --short`). Expected in-flight drift, not a defect of those records to fix now — re-derive after those builders land.

---

VERDICT: **SUPPORTED** · `HD-D1-build-qa-proof` round 2 · 0 BLOCKING / 0 MAJOR / 0 MINOR, 4 INFO
recorded: nowhere — brief forbids all `docs/` writes incl. `node.py`; evidence is my report two messages above.

Hook output is identical for the third time and concerns other nodes (`HD-SEAL` DL-212 breach, `HD-AU1`/`HD-S1` anchors over builder-dirty `migrate.rs`), already routed. Nothing further.