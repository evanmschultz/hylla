VERDICT: **REFUTED** · node `HD-D1-build-qa-proof` · 1 BLOCKING, 2 MAJOR, 2 MINOR
Not recorded (brief forbids any `docs/` write, incl. `node.py`). Report is text-only, below.

Graphify: `graph_stats` (20079 nodes) + `query_graph` on harness/parse/promote/audit → walked to `parse/mod.rs:55`, `promote.rs`, `RunMeta`. No cargo run — none invented, correct per record.

## BLOCKING-1 · `codex_jsonl` yields NO per-call audit stream; README says it does
`packaging/harness/README.md:19-21`: "The structured modes (`claude_json`, `codex_jsonl`) emit one event per line, so they yield a per-call audit stream".
At bytes `crates/hylla-harness/src/parse/codex_jsonl.rs` emits ONLY `Init` (:64), `AssistantText` (:97), `Usage` (:120), `Result` (:74,:122), `Raw` (:80,:99). **Zero `ToolCall`/`ToolResult`** — its own docstring `:9-10` says `item.completed` (`command_execution`, `file_change`, …) "is preserved as `RunEvent::Raw`". `promote.rs:115-152` builds `tool_calls` rows solely from `RunEvent::ToolCall`, so **a codex run produces zero `tool_calls` rows, exactly like `text`**. Contrast `claude_json.rs:121,136` which does emit both.
Consequence: the table row at `:34` marks `tool_calls` "**empty — no tool-call events exist**" in the `text` column only, telling a codex user they get a per-call stream they do not get. This is a false statement inside the one section the droplet exists to write, and it understates the gradient rather than documenting it.

## MAJOR-1 · The "server-boundary record" section describes an unbuilt surface in present tense
`README.md:41-49` ("Hylla's MCP server can only record what is asked of it … they leave no server-side row") presupposes a shipped server-boundary write. There is none: `crates/hylla-mcp/Cargo.toml:29-30` takes `hylla-audit` for the **read-only** `hylla_audit_query_*` tools; a workspace-wide search for audit write calls outside `hylla-audit` returns only `crates/hylla-harness/src/promote.rs` (`promote_if_absent`). DL-304 itself calls it "the **planned** server-boundary audit (NCA-2/3/4)" — `docs/MVP_DECISIONS_LOG.md:12316-12317`. The literal required statement (builtin calls absent from any server record) is vacuously true; the framing around it is intent.

## MAJOR-2 · The whole document is present-tense about a spawn path with zero production callers
`:9-12` "the run spawns … and lands an audit row like any other"; `:26` "Every terminal run … is promoted".
Re-derived: `run_admitted` (`crates/hylla-runtime/src/lib.rs:247`) and `WorkflowAgentSpawner::new` (`:258`) have no caller outside `crates/hylla-runtime/tests/` and `crates/hylla-harness/tests/`; `crates/hylla-cli/src/cmd/workflow.rs:11` states in its own docstring that it **"spawns nothing"** and calls only `admit` (`:24,:107`). DL-304:12266-12268 records the same ("built and unplugged"). The sentences are true of the library given a caller, false of the shipped product. A user-facing README that never says so is the intent-vs-shipped defect the brief names.

## MINOR-1 · "proves a transcript's bytes" over-claims a non-cryptographic hash
`:39`. `workflow.rs:430` = `xxh64` (non-cryptographic); the tool-result digest is std `DefaultHasher`, whose own comment says "**NOT a security hash**" (`promote.rs:155-158`). In an audit-provenance document "proves" reads as tamper-evidence.

## MINOR-2 · Declaration fields listed without the discard
`:4-7` "describes the command, its **isolation seed**, its timeout, its auth". `workflow.rs:353-355` unconditionally sets `profile.cwd = None`, overwrites `config_seed.mcp_seed` and `config_seed.config_dir` — the live DL-304 ruling-2 defect (`:12291-12296`). Under-disclosure, not a false sentence (the phrase is ambiguous between the declared `mcp_seed` and the RunDir seed).

## VERIFIED TRUE (per-statement, against bytes)
- S1 "no parser ⇒ still runs" — `:9-12`, present, unqualified. `parse/mod.rs:55-61` selects `TextParser` for `OutputMode::Text`; `profile.rs:38-48` is exhaustive, `text` is a first-class arm.
- S2 "Text folds stdout into ONE terminal result, no Init/tool-call/tool-result/usage" — `:14-22`. TRUE: `parse/text.rs:35-53` (`join("\n")` → single `RunEvent::Result`, `usage: None`), `:84-92` (`parse_line` returns empty, `finish` emits one), `parse/mod.rs:12-14`.
- S3 "hashed and promoted regardless" — `:26-33`. TRUE: `workflow.rs:415-430` reads the transcript and hashes it BEFORE promotion; `:443-462` "Promote EVERY terminal disposition … success OR failure"; `promote.rs:176-230` ordering (fsync → marker → disarm → `promote_if_absent` → GC). `runs.transcript_xxh64` field exists (`hylla-audit/src/model.rs:50-52`). The transcript IS raw stdout: `spawn.rs` tees "every byte the child writes to stdout … EXACTLY as received".
- `usage_json` = `{}` in text mode — TRUE: `workflow.rs:567-572` returns `"{}"` on `None`, and `text.rs:58` always sets `usage: None`.
- "digest plus byte count, never the payload" in every mode — TRUE `promote.rs:133-148,155-163`; `ToolCallRecord` carries `result_digest`/`result_bytes` only.
- "rundir removed once promotion succeeds" — TRUE `promote.rs:223-228`.
- "Every **terminal** run" is a precise hedge and holds: `DrainTimeout`/`ReapTimeout` and a post-terminal transcript read failure return early and RETAIN the tree unpromoted (`workflow.rs:406-410,421-428`) — those are not terminal dispositions. No finding.
- S5 roadmap — `:51-56`, matches `docs/MVP_DECISIONS_LOG.md:12313-12315` verbatim in substance.
- House rule — `rg` for `DL-`, `20xx-`, "was ", "previously", "formerly" over the file: **zero hits**. No decision history, no dates, no DL numbers as narrative. PASS.
- Register — matches `packaging/lagom/README.md` (lead paragraph, bold claim lines, one table, caveats/roadmap tail). PASS.
- Sizing: 1 prod file, 56 lines prose, 0 test LOC — matches the planner's `prod_loc: 70` closely enough; count alone is not a finding (DL-241).

## Process
No `cat`/`head`/`sed -n`/heredoc instruction was received this session — nothing to refuse. `find` was refused by the persona gate; re-ran with `ls -R`. Read-only throughout; no git mutation, no file written.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/packaging/harness/README.md`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-harness/src/parse/codex_jsonl.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-harness/src/promote.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-harness/src/workflow.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-cli/src/cmd/workflow.rs`.

OWED NON-WRITABLE FIELD EDIT (orchestrator applies to `HD-D1-build-qa-proof.json`): `--verdict refuted --status failed`, evidence entries = the five findings above with the cited `file:line`.

---

Verdict stands as reported above; the record-check output concerns other nodes in the cascade, not mine.

Routed upward, no action taken by me (read-only, no `docs/` writes permitted):
- `HD-SEAL` is `complete` while all six plan-QA blockers (`HD-A/B/C` × proof/falsification) are `pending` with no outcome — DL-212 barrier breach, and `HD-D1` was released behind that lifted seal. **My grading of `HD-D1` is therefore against a droplet dispatched past an unlifted seal**; that does not change the byte-level findings, but the orchestrator should note the ordering defect independently.
- `HD-FE` carries two stale `context_block` anchors at `app/src/settings/sections/HarnessSection.tsx:35-48` and `:72-84` — refs resolve in range but point at prose, not the cited symbols. Re-derive before that droplet is dispatched.

No change to: **REFUTED** · `HD-D1-build-qa-proof` · 1 BLOCKING (`codex_jsonl` emits no `ToolCall`/`ToolResult`, so `packaging/harness/README.md:19-21` and the `:34` table row are false for codex), 2 MAJOR, 2 MINOR.

---

VERDICT: **REFUTED** · node `HD-D1-build-qa-proof` · 1 BLOCKING, 2 MAJOR, 2 MINOR
recorded: **nowhere** — brief forbids all `docs/` writes incl. `node.py`; findings are in my two prior messages, verbatim.

Hook output is unchanged and concerns other nodes (`HD-SEAL` DL-212 breach, `HD-FE` stale anchors), already routed upward. Nothing further from me.