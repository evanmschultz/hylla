VERDICT: SUPPORTED · node HD-E1 · 1 droplet minted · detail in HD-E1.json comments

`/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/39-2026-09-08-harness-declaration/HD-E1.json`

**Decisions (full text in HD-E1 comment ts=…00Z):**
1. **name** = codex item `type` verbatim (`command_execution`/`file_change`). `hylla-audit` `classify_tool_call` (`crates/hylla-audit/src/lib.rs:1016-1033`) keys only on digest/bytes/is_error — `tool_name` is opaque, so no taxonomy invented, and the mapping stays generic over future kinds.
2. **payloads** = whole `item` object verbatim both halves. **NO truncation**, deliberately: those bytes are already retained today as `Raw` (byte-neutral change), `promote.rs:140-148` stores only digest+len, and a cap here would be silent AND would corrupt the digest. Any bound belongs at the audit boundary with a reported `truncated_bytes`.
3. **ordering** = structural, not conventional: `ToolCall` on `item.started`; `ToolResult` emitted ONLY for an id in the open-call table → `OutcomeError::DanglingToolResult` unconstructible from this parser.
4. **file_change** = ONE `ToolCall` per item id. Splitting would mint ids codex never issued, and `tool_calls_from_events` indexes results by id in a HashMap so duplicate ids double-attribute one result. Paths stay verbatim in `input.changes[]`.
5. **degraded** untouched: garbled→Raw, missing `turn.completed`→Success, unstarted `item.completed`→Raw. Same code path serves the tolerance and the unconstructibility guard. All six existing `parse::codex_jsonl` tests stay green unmodified.

**Fixture**: copy `docs/evidence/CODEX_JSONL/probe.jsonl` byte-for-byte to `crates/hylla-harness/tests/fixtures/codex_jsonl_tools.jsonl` + a fifth PROVENANCE.md row (codex-cli 0.153.4). `include_str!` reaching into `docs/evidence` would couple the crate to repo layout.

**Oracle** lives at the promote layer: expected record count **computed by scanning the fixture for `item.started`**, never a literal, never a kind list — ranges over both kinds and any future one.

**Collision**: check_nodes caught a real one — **HD-AU2 also builds `promote.rs`**; `blocked_by` = `HD-SEAL` + `HD-AU2`. HD-B/HD-C reach only `adapters/`, `workflow.rs`, `lib.rs`, `placeholder.rs`, `defaults.rs`, `tests/workflow_spawn_live.rs` — no file collision, but shared `-p hylla-harness` suite ⇒ not co-schedulable.

**Owed edit** (node.py cannot write `unknowns`): 5 elements verbatim in HD-E1 comment ts=…01Z. Headline unknowns: does `reasoning` emit `item.started` (fail direction = spurious *named* row, never a loss); does non-zero exit report `status:failed` or `completed`+exit_code (rule reads both); `mcp_tool_call` unobserved in all 9 captures.

**Two flags for orch, not mine to fix:**
- `check_nodes.py` reports **HD-SEAL is COMPLETE while 6 blockers (HD-A/B/C plan-QA twins) are pending with no outcome** — the brief says the seal passed; the record does not support that.
- Pre-existing FAILs untouched: HD-D1 missing build-qa-falsification twin; HD-FE-build-qa-falsification not blocked_by HD-FE; two HD-AU1 anchor_text drifts in `crates/hylla-audit/src/migrate.rs`.

**No shell-I/O redirection instruction was received this session** — nothing directed `cat`/`head`/`sed -n` reads or `sed`/heredoc edits, so there is no refusal to report. One self-inflicted denial: a stray `python3 -B -c` in an early Bash call was refused by the gate; re-run with `rg`.

---

VERDICT: SUPPORTED · node HD-E1 · 1 droplet minted

Post-hook check confirms: **zero FAILs attributable to HD-E1** (problems dropped 12→11 after I added the `blocked_by HD-AU2` edge — that 12th was mine and is closed). The 11 remaining are all pre-existing and were flagged in my report: HD-D1 missing twin, HD-FE-build-qa-falsification edge, 6× HD-SEAL (seal complete over 6 pending blockers), 2× HD-AU1 anchor_text drift in `crates/hylla-audit/src/migrate.rs`.

Record: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/39-2026-09-08-harness-declaration/HD-E1.json`
- 8 acceptance clauses (1 oracle, 1 pairing half on the same observable, 1 stated coverage limit, 3 guards, 2 doc-truth)
- 7 validation_plan entries incl. 2 run-and-RED falsifiers + the co-scheduling constraint
- 8 context_blocks, all `anchor_state` set, all `existing` verified at bytes
- 3 comments: the five design decisions · the owed `unknowns` replacement text (node.py cannot write that field) · scheduling + advisory resolution + re-derived line numbers

Owed to orch: apply the `unknowns` array from HD-E1 comment `ts=2026-09-08T00:00:01Z`; rule on HD-SEAL, which the records say did **not** pass.

---

VERDICT: SUPPORTED · node HD-E1 · complete, no further action from me

Hook output unchanged from the previous run (problems=11, all pre-existing, none on HD-E1). Nothing new to act on; work is finished and persisted.

Record: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/39-2026-09-08-harness-declaration/HD-E1.json`

Two items owed to the orchestrator, both already written into HD-E1 comments:
1. Apply the `unknowns` array — verbatim text in comment `ts=2026-09-08T00:00:01Z` (`node.py replace` refuses that field).
2. Rule on HD-SEAL: the brief stated the seal passed; the records say it is `complete` over 6 pending plan-QA blockers. HD-E1 is `blocked_by` HD-SEAL + HD-AU2, so it does not dispatch until that is resolved either way.