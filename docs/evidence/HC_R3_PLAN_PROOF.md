VERDICT: **REFUTED** (2 BLOCKING, 6 MAJOR, 2 MINOR) · node `HC-R3-plan-qa-proof` · **not recorded** — brief forbids me writing under `docs/`; orchestrator lands the outcome.

Graphify-first: `graph_stats` (21139 nodes) → `query_graph "CompositeLibrary composite declaration workflow resolve"` → `get_node CompositeLibrary`. Graph put `CompositeLibrary` at `crates/hylla-workflow/src/def.rs:368` w/ `new():380 insert_json():389 shipped():406 declared():415 resolve():432 lower():440 lower_reference():462`; all re-derived against bytes below.

Shell-I/O directive: **none received this session.** No `cat`/`sed`/heredoc used; all reads via `Read`, all searches via `rg`.

---

## BLOCKING

**B1 — HC-R3-9's recogniser cannot match 2 of the 4 lines the clause names, and its primary falsifier therefore cannot go RED.**
Clause: *"lines beginning with a rustdoc marker … that contain the token agent immediately followed by a slash and then judge or fusion … THE RECOGNISER IS THAT SLASH-SEPARATED ALTERNATION AND NOTHING WIDER. It matches engine.rs:28, :172, :394 and :1243 at HEAD."*
Bytes at HEAD (`crates/hylla-workflow/src/engine.rs`):
- `:28` — ``//!   Every `agent`/`judge`/`fusion` leaf resolves to ONE [`AgentSpawner::spawn`]``
- `:394` — ``/// an `agent`/`judge`/`fusion` leaf as ONE call here; the real impl resolves``
- `:172` — `/// agent/judge/fusion leaves (no hook ran). Part of a conditional's cache`
- `:1243` — `/// Execute one leaf (agent/judge/fusion): resolve inputs → cache-check → (on`

`:28` and `:394` spell it `` `agent`/`judge` `` — a **backtick** sits between `agent` and the slash, so "agent immediately followed by a slash" does **not** match them. The recogniser as specified matches `:172` and `:1243` only. Consequences, both fatal: (a) the oracle asserting ZERO matches goes green while the two backticked stale sites survive verbatim; (b) the stated FALSIFIER — *"restore the literal text of engine.rs:28 as it stands at HEAD → goes RED with a match at that line"* — **cannot discriminate**, because restoring `:28` produces no match. Repair: pin the recogniser to tolerate an optional backtick on each side of the slash (`agent`?/`?(judge|fusion)`), re-state which lines it matches, and re-point the first falsifier at `:172` or `:1243` (bare spelling) OR keep `:28` and widen the pattern. Survivors `:304` (`STANDALONE audit/fusion`) and `:366` (`sibling fusion code`) stay unmatched under either spelling — that half of the clause is correct.

**B2 — The scheduling verdict reasons only over HC-R3's own nine leaves and omits every shared-file edge to the six PENDING HC-R2 droplets that own the same four files.** No `blocked_by` exists in either direction. Re-derived from `paths` + `status` in the records:

| file | pending owners | ordering edge |
|---|---|---|
| `crates/hylla-fe-api/src/bin/devserver.rs` | HC-R2-10, HC-R2-11, HC-R3-4, HC-R3-5 | **none** across drops |
| `app/src-tauri/src/settings_cmds.rs` | HC-R2-10, HC-R3-6, HC-R3-7 | **none** |
| `app/src-tauri/src/lib.rs` | HC-R2-12, HC-R3-7 | **none** |
| `crates/hylla-workflow/src/{def,lib,engine}.rs` | HC-R2-4, HC-R2-9F, HC-R3-1, HC-R3-3, HC-R3-9 | **none** across drops |

Not merely a collision risk — two pairs are *structurally* contradictory:
- **HC-R2-11 vs HC-R3-5**: R2-11 extracts the router statement at `devserver.rs:631-667` into a constructor and its acceptance states *"ONE of the twenty route registrations in the statement at devserver.rs:631-667"*. HC-R3-5 adds `POST/GET /composite` to that same table (verified: `devserver.rs:665-667` currently registers `/workflow`, `/workflow_def`, `/workflow_events`). Whichever lands second makes the other's STATED COVERAGE LIMIT false and its cited span stale.
- **HC-R2-12 vs HC-R3-7**: R2-12 extracts `generate_handler![…]` at `app/src-tauri/src/lib.rs:246-356` and pins *"one hundred nine entries at :247-355 whose last is settings_cmds::hylla_routes_list at :355"*; HC-R3-7 adds two entries to that exact list (verified `lib.rs:246` `generate_handler![`, `:351` `settings_cmds::hylla_workflow_upsert`). Same anchor-drift/collision.

Repair: add the missing intra-cascade `blocked_by` edges (my read of the safer direction: HC-R2-11 → HC-R3-5, HC-R2-12 → HC-R3-7, HC-R2-10 → HC-R3-4 and → HC-R3-6, HC-R2-4/HC-R2-9F → HC-R3-1) or explicitly re-scope the R2 anchors. Note the tangle already present: **HC-R3-2 (`status: complete`) declares `blocked_by: ["HC-R2-12"]`, and HC-R2-12 is still `pending`** — it built through an unsatisfied blocker.

---

## Ordering damage assessment (the scheduling question you asked me to determine)

`HC-SEAL.json` is `status: complete`, `outcome.ts 2026-09-10T14:59:35Z`, and its `blocked_by` lists `HC-R3-plan-qa-proof` + `HC-R3-plan-qa-falsification`, both currently `"status": "pending"`. The HC-R3 records were `created 2026-09-10T16:07:00Z` — **after** the seal closed. So the seal is complete over two blockers that did not exist when it closed and are still ungraded: a DL-212 barrier breach, and HC-R3-2 built behind it.

**Code damage: none found.** HC-R3-2's shipped work re-derives clean against bytes:
- `crates/hylla-settings/src/migrate.rs:46` `pub const SCHEMA_VERSION: i64 = 17`
- `migrate.rs:620-627` `DDL_V17` → `workflow_composites(name TEXT PRIMARY KEY NOT NULL, body TEXT NOT NULL CHECK(json_valid(body)), created_at, updated_at)` — **no CHECK over `name`, no SQL DEFAULT**, exactly as its guard claims
- `migrate.rs:1187` `tx.execute_batch(DDL_V17)` in the step chain; `lib.rs:30 mod composite;`, `lib.rs:182` names the table in the migration test
- `composite.rs:63/97/120/140` `composite_upsert/get/delete/list`; `:135-148` drains with `limit: Option<usize>`, `:267-281` asserts `truncated` — mirrors `workflow.rs:127` `workflow_list` exactly as cited

So the breach is a **process** defect (MAJOR), not a code defect. It does mean HC-R3-2 shipped with zero plan-QA on the contract it implements, and B2 shows the un-QA'd graph it sits in is under-ordered.

---

## Claims re-derived — all resolve

| record claim | verified |
|---|---|
| `def.rs:106` `deny_unknown_fields` on `Node` | ✓ `#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]` |
| `def.rs:103` false-guarantee docstring | ✓ *"a new composite needs an edit, never a recompile"* |
| `def.rs:373` `include_str` shipped set | ✓ `const SHIPPED_COMPOSITES: [&str; 2]` at `:373-376` |
| `def.rs:406` `shipped()`; `:391` schema refusal; `:380` `new()`; `:432` `resolve()` | ✓ all four |
| `def.rs:30` `pub const DEFINITION_SCHEMA_VERSION: i64 = 2` | ✓ |
| `devserver.rs:1655` typed `from_value::<WorkflowDefinition>` | ✓ |
| `devserver.rs:1684` `WorkflowDefinition::load` | ✓ |
| `devserver.rs:1615-1616` inert `WorkflowPersistError::Composite` → `Bad` | ✓ (`workflow_http_error` at `:1607`); inert confirmed — `persist` at `lib.rs:160` never resolves |
| `settings_cmds.rs:632` typed deserialize, `:685` `load`, `:618` `other => other.to_string()` wildcard | ✓ all three exact |
| `lib.rs:160` `persist`, `:216` `load_declared`, `:233-245` envelope gate | ✓ |
| `hylla-cli/src/cmd/workflow.rs:198` `CompositeLibrary::shipped()`, `:199` `load_declared` | ✓ |
| MCP scope exclusion — no `hylla_workflow` tool | ✓ `rg --count-matches 'hylla_workflow' crates/hylla-mcp/src` → `rc=1` (zero matches) |
| dep edges: `hylla-workflow/Cargo.toml:21 hylla-settings`; `hylla-settings` → `hylla-config` only; `app/src-tauri:65-74` has fe-api/model/settings/workflow/storage/search/config and **no hylla-cli**; root `Cargo.toml:5 exclude = ["app/src-tauri"]` | ✓ all — the HC-R3-8 ∥ HC-R3-6/7 parallel pair is genuinely sound |
| `SettingsDb::workflow_get` (HC-R3-1 oracle instrument) | ✓ `workflow.rs:90` |

Intra-HC-R3 blocker graph is acyclic and shared-file-correct: `4→5` (devserver.rs), `6→7` (settings_cmds.rs), `1→3` (hylla-workflow), `9` behind `7`+`8`.

## MAJOR

- **M1.** `sizing` is `{0,0,0,0}` on **HC-R3 and all nine leaves**. Each carries a prose `BASIS FOR SIZING` but no counts — labelled, not stated. HC-R3-2's already-landed drift row measures `7 sym / 216 prod / 164 test / 3 files` against recorded zeros; expect comparable drift on every leaf.
- **M2.** HC-SEAL closed over two blockers that did not exist at its close ts and are still `pending` (detail above).
- **M3.** HC-R3-2 (`complete`) built through `blocked_by: ["HC-R2-12"]`, still `pending`.
- **M4.** `unknowns: []` on HC-R3 and all nine leaves, while HC-R3-9's objective asserts *"the residual is named in unknowns rather than promised away."* The residual is in fact stated inline in the guard clause — the record contradicts itself.
- **M5.** HC-R3 `paths: []`, `crates: []`. Leaf coverage is complete, so this is shape only.
- **M6.** Parent clause says *"the engine resolves and **runs** the lowered graph."* HC-R3-8's oracle stops at *"resolves to a RunSpec whose step keys carry that composite's body"* — the seam **before** execution. No leaf observes an actual run, and no leaf tests "ZERO rebuild" literally (it is proven structurally by HC-R3-3's stored-wins precedence). The composition is close and the observables are real; state the limit in the parent clause rather than implying execution coverage.

## MINOR

- HC-R3-8 sizing basis says the docstring at `workflow.rs:135` *"currently describes resolution through the shipped set."* `:135-143` describes resolution through `load_declared`; "shipped" appears nowhere in that block.
- HC-R3-5 acceptance clause 2 begins `"GUard, not an oracle"` (typo).

## What is genuinely strong

Every leaf carries one named observable plus guards with explicit STATED COVERAGE LIMITs. The falsifiers are mutation-of-production, not loosened assertions, and HC-R3-4/6 correctly identify the discriminating direction (mutate the READ, not the WRITE, so the red is detection and not a dead precondition). HC-R3-5 and HC-R3-7 use a control-then-transition oracle (`400→204` / `Err→Ok` with the body held byte-identical) that no inert change satisfies. HC-R3-6 correctly refuses to let a devserver test stand for the IPC leg and owes its own `--manifest-path app/src-tauri` check plus suite. HC-R3-4's mandatory `--all-features` is right and non-decorative. HC-R3-7 names its registration guard as source-level and states it cannot observe runtime registration rather than papering over it.

## Owed non-writable field edits

1. `HC-R3-9.acceptance[0]` — replace the recogniser spec per B1 and re-point `validation_plan` falsifier 1 off `engine.rs:28`.
2. `blocked_by` edges per B2 (five edges named above).
3. `sizing` on HC-R3 + all nine leaves per M1.
4. `unknowns` on HC-R3-9 per M4.
