VERDICT: REFUTED · node `PG-D-plan-qa-proof-r2` · 1 BLOCKING, 3 MAJOR, 3 MINOR
NOT RECORDED (brief forbids any `docs/` write, incl. `node.py`). Findings are text-only — orchestrator owns persistence.
No shell-I/O / heredoc system-reminder was received this session; nothing directed reads via `cat`/`head`/`sed -n` or writes via `sed`/heredoc.

**BLOCKING-1 — PG-D acceptance clause 1 (cross-surface parity) has no instrument anywhere in the tree.**
`PG-D6.json:24` assigns the Tauri half explicitly: *"PG-E obligation to lock with the same shape against the same declaration"*. `rg -l PromptOp docs/cascades/37-2026-09-07-prompt-groups/` returns exactly `PG-D.json`, `PG-D1.json`, `PG-D6.json` — **zero PG-E records**. No PG-E child is `blocked_by` PG-D1 (`PG-E1.json:12-15` = `PG-A2`, `PG-XCARGO`; `PG-E.json:12` empty). PG-E's own "parity" is IPC-vs-HTTP client legs (`PG-E9.json:8`), a different axis. Net: the universal is instrumented only as MCP↔`PromptOp` (RANGES, plus compile-time on the add-to-declaration direction). PG-D's own clause states no coverage limit → ungradable as SUPPORTED.

**MAJOR-2 — PG-D7 FALSIFIER TWO names instruments that cannot see the mutation.** `PG-D7.json:86` claims mutating the `ArtifactType` arm of `refused_vector_filter` reds the wire-tag test. Byte-verified false — none of the three tests clause 2 names traverses `refused_vector_filter` (`search.rs:319-332`):
- `every_refusal_reaches_the_wire_as_a_distinct_tagged_param` `search.rs:1123-1144` constructs `ToolError::VectorModeUnsupported { refusal }` directly (`:1126-1127`).
- `vector_refusal_params_are_real_search_params_properties` `search.rs:942-953` reads only the JsonSchema.
- `description_advertises_every_inventoried_refusal` `search.rs:1247-1252` reads only the description literal.
The only test on that path is `every_inventoried_refusal_reaches_the_caller_as_its_own_variant` `search.rs:1105-1116` via `raise_refusal` `search.rs:1076-1098`. A builder running the stated falsifier sees GREEN and books the mutation as undetected.

**MAJOR-3 — PG-D7 clause 2's mechanism claim is false at bytes.** *"extend to them by construction with no new list"* (`PG-D7.json:23`). `vector_refusal_names_every_refused_input_exactly_once` `search.rs:919-937` asserts against a **hardcoded 7-element literal** at `:926-934`; and `search.rs:1244-1246` states the description is a literal that *"cannot be rendered from the inventory"*. Both require hand edits. They are GUARDS that go red — reported as construction, i.e. a guard sold as an oracle.

**MAJOR-4 — granularity has no delete/unset op.** PG-D objective names *"view, edit, create and delete … for templates, groups and granularity"*. `PG-D5.json:9,23-26` mints only `_set`/`_get`/`_list`. `PG-D5.json:24` makes default-vs-user-choice an asserted observable, yet no operation returns a node type to "no user choice". No child covers it; Tauri side (`PG-E5.json:9`) is read/write/advertise only.

**MINOR-5** — PG-D clause 3 ("returned set changes accordingly") is unsatisfiable in vector mode by design: `PG-D7.json:23` puts both facets into `vector_refusals!` as typed refusals. Correct under NO-SILENT-CAPS and stated at `PG-D7.json:25`, but the parent clause carries no limit.
**MINOR-6** — `PG-D2.json:109` cites `crates/hylla-mcp/src/tools/settings.rs:63-74` for the Sm orch-only reasoning; that text is `registry.rs:63-74` (verified). `tools/settings.rs:55-67` is the `Corrupt` variant. The context block itself cites registry.rs correctly.
**MINOR-7** — no written reviewability argument for `PG-D2` at 210 prod LOC / 5 prod files, past the old DL-143 figures.

**INFORMATIONAL** — `doc_drift_matches_every_registry_entry` closes its reverse direction with `docs.matches('`').count()/2 == REGISTRY.len()` (`view.rs:130-134`). Any new `ToolSpec.summary` containing a backtick reds it spuriously. D2/D3/D4/D5/D8 each assert that test "passes unchanged".

**SUPPORTED, re-derived at HEAD**
- Every `anchor_state:"existing"` resolves: `search.rs:262` `macro_rules! vector_refusals`, `:300-308` invocation, `:319` `refused_vector_filter`, `:369/:373` MANDATORY authority, `:1247`; `registry.rs:63-74` (Sm), `:79-98` (`ToolCategory`), `:132` `REGISTRY`, `:41` `RProjection`; `view.rs:31-63`, `:65-75`, `:116-135`, `:152` `generated_docs_group_settings_tools_under_their_own_heading`; `tools/settings.rs:242`, `:295`; `analytics.rs:153`; `hylla-settings/src/prompt.rs` upsert:48 get:89 delete:123 list:162 (line hints off ~20, `anchor_text` matches); `search_types.rs:58`; `hylla-storage/src/traits.rs:2398`; `MVP_DECISIONS_LOG.md:11983`, `:11989`; `settings_cmds.rs` `hylla_prompt_list:303 upsert:331 get:361 delete:387`.
- Every `anchor_state:"new"` genuinely absent: `crates/hylla-settings/src/prompt_op.rs`, `crates/hylla-mcp/src/tools/prompt.rs`.
- "MCP has no prompt surface today": zero `hylla_prompt_`/`hylla_artifact_` in `registry.rs` ✓.
- Clause 4 (generated docs) SUPPORTED at RANGES tier, both directions, `view.rs:118-135`.
- Clause 2 (mutation observed via subsequent read) SUPPORTED: `PG-D3:23-24`, `PG-D4:23,25`, `PG-D5:23`.
- All `blocked_by` ids resolve to real records; chain D1→D2→…→D8 acyclic, no orphans. Sizing stated per child (prod/test separated) — D1 3/90/60/2 · D2 9/210/170/5 · D3 6/150/150/2 · D4 8/180/170/2 · D5 8/180/170/2 · D6 1/45/70/1 · D7 2/70/130/1 · D8 5/160/150/2.
- Serialization outcome correct (every child runs `-p hylla-mcp` while a sibling mutates it), though the planner's stated warrant in `PG-D.json:46` ("every validation command builds it") is the build-lock reason `CLAUDE.md` §3 explicitly rejects; D7 (`search.rs` only) and D8 collide on no file with D2-D6.

**Round-1 disagreement**: both round-1 verdicts (`PG-D-plan-qa-proof.json:36`, `PG-D-plan-qa-falsification.json:36`) record only counts — findings truncated in transport, unretrievable. Their substance could not be adjudicated; all findings above are independently re-derived.