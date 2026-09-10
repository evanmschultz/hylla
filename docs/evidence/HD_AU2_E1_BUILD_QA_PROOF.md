VERDICT (HD-AU2-build-qa-proof): **SUPPORTED** — 0 BLOCKING, 0 MAJOR, 1 MINOR + sizing drift
VERDICT (HD-E1-build-qa-proof): **REFUTED** — 1 BLOCKING, 2 MAJOR, 2 MINOR (defect is in the ACCEPTANCE CLAUSES, not the code)

Graphify: `graph_stats` (20965 nodes), `query_graph` ×2, `get_neighbors CodexJsonlParser`. Graph is pre-change stale on both targets (no `applied_deny_json`, no `push_item_started`); all coordinates below re-derived from bytes.

---

## HD-AU2 — SUPPORTED

Diff read: `git show 4335874c` (5 files, +94/−3). Landed in `main`, tree clean.

Per clause:
1. ORACLE (empty vs absent) — `crates/hylla-audit/src/lib.rs:2083-2110` `empty_deny_declaration_reads_back_distinct_from_no_declaration`, file-backed tempdir `audit.db`, promotes two rows through the real `promote` → `insert_run_atomic` (`:1196-1225`, `?13` bound via `opt_text`) and reads back through `RUN_SELECT` (`:963-965`, column 12) → `run_from_row` (`:1367`). Asserts `Some("[]")`, `None`, and `assert_ne!` of the two. Real libsql file, real durable boundary. SUPPORTED.
2. GUARD (byte identity) — `:2118-2131`, declared value `r#"{ "ref":"packaging/lagom/deny/enricher.toml" ,  "tools":["Bash","Edit"] }"#` with deliberate odd spacing; `assert_eq!(read.applied_deny_json.as_deref(), Some(declared))`. Any re-serializing impl fails it. Guard can only say NO. SUPPORTED.

Coverage limit tested by exceeding it. Claim = "the store preserves the distinction". I enumerated every runs write/read path: `promote` (`:459`), idempotent promote (`:580`), `run` (`:595`), `runs_for_workflow` (`:625`), `runs_for_agent` (`:642`), `run_in_tx` (`:1122`) — all share the one `RUN_SELECT` const and the one `insert_run_atomic`, so the read side ranges by construction rather than by sample. `start_live_run` (`:174-191`) uses an explicit column list omitting the new one → NULL by design; `UPDATE runs` (`:394-398`) sets only `ended_ms/outcome/usage_json/transcript_xxh64`, so a live-run finish cannot clobber it. Found no path inside the claimed coverage the instrument misses.

**What would have made me say REFUTED and did not appear:** (a) a second runs INSERT or a positional `INSERT ... VALUES` that would silently shift columns — none exists; (b) an `UPDATE runs` that rewrites the row wholesale — the only UPDATE is 4-column; (c) a read path building `RunMeta` from a SELECT other than `RUN_SELECT` — none; (d) an oracle satisfied by a re-serializing or a collapsing impl — clause 2's odd-spacing literal kills the first, clause 1's `assert_ne!` kills the second, and the pair discriminates in opposite directions; (e) an in-memory db standing in for durable storage — the test explicitly uses a file and says why (`:2079-2081`).

- `MINOR | crates/hylla-audit/src/lib.rs:2092 | declared_empty.applied_deny_json = Some("[]".to_owned()); | The empty-case fixture is a bare JSON array while the non-empty fixture at :2126 is an object carrying `ref` + `tools`; the node objective names the value as "the reference plus the tool list", so `"[]"` is a shape the eventual producer (HD-A-AUD) would never emit — harmless to this opaque-store oracle, but the two tests model two different producers.`

Sizing re-derived from `git show --numstat 4335874c`, splitting `#[cfg(test)]` from prod: prod_loc ≈ 33 (lib.rs ~11, model.rs 12, workflow.rs 4, mcp/tools/audit.rs 6), test_loc ≈ 61, prod_files = 4, prod_symbols ≈ 8. Planner recorded 2 / 40 / 70 / 2. Drift reported only (DL-241); Sol's independently-derived figures (8 / 35 / 59 / 4) agree within counting convention.

Not claimed and not tested, stated because it ships: `crates/hylla-mcp/src/tools/audit.rs:90` puts the field on the wire DTO and no stdio integration test asserts it there. Outside this node's store-scoped acceptance — SUSPECTED gap for whoever owns the audit tool contract, not a finding here.

Command (AU2), verbatim, `CARGO_TARGET_DIR=/private/tmp/hylla-gate`:
`cargo nextest run -p hylla-audit -E 'test(deny_declaration)'` — **selection 4, 4 passed, 38 skipped**, exit 0 (PIPESTATUS did not survive the pipe on the first invocation; the summary line is the verdict):
```
        PASS [   0.022s] (1/4) hylla-audit migrate::tests::staged_v4_run_row_survives_and_its_deny_declaration_reads_null
        PASS [   0.023s] (2/4) hylla-audit migrate::tests::deny_declaration_column_is_nullable_with_no_default
        PASS [   0.024s] (3/4) hylla-audit tests::non_empty_deny_declaration_round_trips_byte_identical
        PASS [   0.024s] (4/4) hylla-audit tests::empty_deny_declaration_reads_back_distinct_from_no_declaration
     Summary [   0.025s] 4 tests run: 4 passed, 38 skipped
```

---

## HD-E1 — REFUTED

Diff read: `git show 17576a58` (4 files, +210/−8). The **code is right** — `push_item_started` takes `name` = item `type` verbatim and `input` = the whole item (`crates/hylla-harness/src/parse/codex_jsonl.rs:112-131`); `ToolResult` is emitted only through `open_calls.remove` (`:156-163`), which structurally forces call-before-result. **The acceptance is what fails: two clauses are satisfied by an implementation that destroys the objective.**

- `BLOCKING | crates/hylla-harness/src/promote.rs:481 | assert_eq!(rows.len(), expected, "one audit row per item.started"); | The ORACLE and its pairing half assert COUNT, non-empty digest, non-zero bytes and !is_error and NOTHING about identity — a parser emitting both calls under one constant id, an empty `name` and `null` input produces two rows that pass every assertion at :481-498, so the clause cannot distinguish the shipped parser from one that loses exactly the "WHICH forbidden tool was attempted" fact the objective invokes HYLLA.md §5 for.`
  Independently confirmed by exhaustion: `rg -n "tool_name|args_json" crates/hylla-harness/src crates/hylla-harness/tests` returns tool_name assertions ONLY for the claude path (`tests/workflow_spawn_live.rs:340-341`, `promote.rs:576`) and a sentinel-absence check (`tests/workflow_spawner_live_binary.rs:285`); `rg -n "ToolCall" crates/hylla-harness/src/parse/codex_jsonl.rs` returns only `:7` (docstring) and `:127` (the emit) — **no test anywhere asserts a codex ToolCall's id, name or input.** Repair: ACCEPTANCE — add per-row assertions binding `tool_name` to the fixture item `type` and `args_json` to the item object.
- `MAJOR | crates/hylla-harness/src/promote.rs:117 | let mut results: HashMap<&str, (&serde_json::Value, bool)> = HashMap::new(); | tool_calls_from_events indexes EVERY ToolResult in a first pass over the whole slice (:118-127) before walking calls, so a result emitted BEFORE its call still yields non-empty digest/bytes — clause 2's "witnesses that … was ordered AFTER its call in the event vector" is an inference the instrument structurally cannot make.` The ordering property is nonetheless TRUE in the code (`open_calls` is populated only by `push_item_started`, `:126`), so this is an ACCEPTANCE over-claim, not a code defect. Repair: assert event order per id in the parser test, or delete the ordering sub-clause.
- `MAJOR | crates/hylla-harness/tests/fixtures/PROVENANCE.md:11 | `codex exec --skip-git-repo-check --json <prompt: count the lines of probe.txt, then append a line to it>` — captured 2026-09-08 in a scratch dir; the prompt WORDING was not recorded | Clause 8 requires the row to name "the exact capture command" under a column literally headed "exact capture command", and the shipped row names a paraphrase while disclosing that the exact command is unrecoverable — the clause is unsatisfiable as written, and its prescribed instrument (`rg for codex_jsonl_tools`) would pass a filename-only mention.` Mitigation, verified: `cmp crates/hylla-harness/tests/fixtures/codex_jsonl_tools.jsonl docs/evidence/CODEX_JSONL/probe.jsonl` exits 0 — BYTE IDENTICAL, so provenance is anchored to a retained artifact even though the command is not. Repair: re-capture with the prompt recorded, or amend the clause to require the source artifact.
- `MINOR | docs/cascades/39-2026-09-08-harness-declaration/HD-E1.json:26 | so a capture that later gains a new codex tool kind is covered by construction | The expected count ranges over a FROZEN 9-line literal copy of the production stream, not over the production stream, so "by construction" holds only if someone re-captures the fixture — a new codex kind in the wild is covered by nobody.` Tier: the derivation is RANGES over the fixture, ENUMERATES (2 items, 2 kinds) with respect to codex. Clause 3's stated limit discloses the kind axis but not this one.
- `MINOR | docs/cascades/39-2026-09-08-harness-declaration/HD-E1.json:32 | Instrument: rg over crates/hylla-harness/src/parse/codex_jsonl.rs finds no docstring line pairing command_execution or file_change with Raw | An absence-only instrument proves deletion, never the positive mapping the clause's first sentence requires.` Substance nonetheless holds on bytes: `codex_jsonl.rs:7-13` states the new `item.started → ToolCall` mapping and `:20-28` states what remains Raw; `rg -n "Raw"` shows no surviving pairing of either tool kind with Raw.

Clauses that DO hold, verified: 4 (guard `unstarted_item_completed_emits_no_tool_result`, `codex_jsonl.rs:325-341`, asserts Raw and no ToolResult — reddens under the plan's Falsifier-2 mutation); 5 (the six pre-existing `parse::codex_jsonl` tests are unmodified in the diff and all green); 6 (`completed_item_is_error`, `:216-224`, reads both `status` and numeric `exit_code`; test `:344-370` asserts `vec![true, true]`); 7 substance as above.

Command (E1), verbatim, `CARGO_TARGET_DIR=/private/tmp/hylla-gate`:
`cargo nextest run -p hylla-harness -E 'test(parse::codex_jsonl) + test(promote::)'` — **selection 16, 16 passed, 204 skipped, exit 0** (matches the planner's pre-executed 13 + 3 new; `+` union form used, never the literal-bar `(a|b)` trap). Both new tests appear by name: `promote::tests::codex_tool_items_promote_one_paired_row_per_item_started`, `parse::codex_jsonl::tests::unstarted_item_completed_emits_no_tool_result`, `parse::codex_jsonl::tests::completed_item_error_attribution_reads_status_and_exit_code`. No cargo command was re-run; no clippy/fmt/coverage run (orchestrator's `xtask ci` row).

Sizing re-derived (`git show --numstat 17576a58`): prod_loc ≈ 84 added / 7 removed (all in `codex_jsonl.rs`), test_loc ≈ 113 (`codex_jsonl.rs` ~50 + `promote.rs` 63), prod_files = 1, prod_symbols ≈ 4 (`push_item_started`, `completed_item_is_error`, the `open_calls` field, the `push_line` arm). Planner recorded 3 / 60 / 95 / 1. Modest drift, reported only.

Independence note: I graded each clause against bytes before reading either Sol file. My BLOCKING and my ordering MAJOR coincide with `docs/evidence/HD_SOL_HD-E1-build-qa-falsification.txt:3,5`; I did not adopt Sol's fourth finding (parent-composition) — HD-A-AUD exists in the cascade and its objective (`HD-A-AUD.json:10`) explicitly consumes HD-AU2's field, so the leaf chain composes on bytes. AU2's SUPPORTED half of the pair was not treated as clearance for anything on E1.

Wrote nothing. No `node.py`, no `status`, no file under `docs/`. One attempted scratchpad redirect was refused by the permission layer before creating anything; I did not retry it. `git status --short` shows only the pre-existing untracked `docs/evidence/SB_B_SUPERSESSION_MAP.md`, unchanged from session start. I received NO instruction this session preferring shell I/O over Read/Grep/Glob — reporting its absence as required.
