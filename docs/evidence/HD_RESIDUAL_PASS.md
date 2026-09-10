VERDICT: 56 → 55 · one `unblock` executed · everything else handed back below.

## Verbs called
`unblock` ×1. `anchor` ×0 (see below — **no anchor defect exists in this cascade**). `block` ×0. No other write, no source file, no git, no cargo.

## Failure classification (56 before)

| K | kind | n | reachable by my verbs |
|---|---|---|---|
| K1 | COMPLETE while blocked on a pending/blocked blocker | 9 | no — breach record, left |
| K2 | `blocked_by` a FAILED terminal node | 6 | 1 of 6 |
| K3 | bare filename, AMBIGUOUS (`workflow.rs`, `routes.rs`) | 19 | no — lives in `objective` |
| K4 | unqualified relative path, NO SUCH FILE (`adapters/…`, `fusion/mod.rs`, `hylla-runtime/src/lib.rs`) | 15 | no — same |
| K5 | SPLIT VERDICT at build-QA (HD-D1) | 1 | no |
| K6 | undrained OWED-field-edit comments | 6 | no — needs `comment` |

## Fixed (1)
`python3 -B .claude/skills/cascade/node.py unblock docs/cascades/39-2026-09-08-harness-declaration --id HD-A-P --on HD-A-plan-qa-falsification-r2`

Why safe: `HD-A-P.json:4` parent is `HD-A-v2`; `HD-A.json` is `failed` + `superseded_by: HD-A-v2`, so that lens graded a dead planner and is terminal — HD-A-P could never start. No ordering lost: HD-A-P still blocks on `HD-SEAL2`, and `HD-SEAL2.json:20` itself carries `HD-A-v2-plan-qa-falsification-r2`. Adding the v2 lens directly was rejected — it is also `failed` and would recreate the same failure.

## ANCHORS: nothing to fix, and two prior claims are now stale
Zero anchor failures. Both drift claims recorded in QA comments have **already been repaired**, byte-verified by me this session:
- `HD-AU1.json:27,31` → `crates/hylla-audit/src/migrate.rs:23` / `SCHEMA_VERSION: i64 = 5` — real bytes `migrate.rs:23` = `pub const SCHEMA_VERSION: i64 = 5;` ✓; `HD-AU1.json:43,47` → `:301-316` / `Unreachable while SCHEMA_VERSION == 5` — real bytes `migrate.rs:311` ✓.
- `HD-FE.json:26,28` → `HarnessSection.tsx:50-63` / `export const BLANK: HarnessDraft` — real `:50` ✓; `HD-FE.json:34,36` → `:119` / `export function validateHarnessDraft(d: HarnessDraft)` — real `:119` ✓ (the builder's comment says `:103`; **that number is wrong, the record is right**).

No stale duplicate blocks were created, so you have no `replace` deletions owed from me.

## K3 + K4 — 34 failures, all pure path-QUALIFICATION, zero line drift
I re-derived every cited line against real bytes: **every line number is correct as written.** Only the path spelling is unqualified. Each family is one `set --field objective` + `retwin` (twin objectives are regenerated from the target — `check_nodes.py:1536-1541`), which clears 3 records per family.

| record(s) | as written | EXACT replacement | how determined |
|---|---|---|---|
| HD-B1 ×3 | `adapters/codex.rs:134-142` | `crates/hylla-harness/src/adapters/codex.rs:134-142` | `HD-B1.json:19` paths; bytes `:134 let mut argv = base_argv(profile);`, `:142 env.insert("CODEX_HOME"…)` |
| HD-B1 ×3 | `adapters/omp.rs:133-148` | `crates/hylla-harness/src/adapters/omp.rs:133-148` | `HD-B1.json:20`; bytes `:134 "--profile"`, `:143 OMP_PROFILE`, `:146 PI_CODING_AGENT_DIR` |
| HD-B1 ×3 | `adapters/mod.rs:342-349` | `crates/hylla-harness/src/adapters/mod.rs:342-349` | `HD-B1.json:17`; bytes `:344 pub(crate) fn base_argv` |
| HD-B1 ×3 | `hylla-runtime/src/lib.rs:436` | `crates/hylla-runtime/src/lib.rs:436` | validation_plan `-p hylla-runtime`; bytes `:436 hylla_harness::AdapterError::MissingApiKeyValue { ref env_var }` |
| HD-B2 ×3 | `fusion/mod.rs:216` | `crates/hylla-workflow/src/fusion/mod.rs:216` | `HD-B2.json:22` crates; `rg --files` → only one `fusion/mod.rs`; bytes `:216 Spawn(#[from] AgentSpawnError),` |
| HD-B2 ×3 | `workflow.rs:365` | `crates/hylla-harness/src/workflow.rs:365` | `HD-B2.json:17` paths; bytes `:365 let prepared = {` … `:369 .map_err(as_spawn)?` |
| HD-B3 ×3 | `routes.rs:58-102` | `crates/hylla-runtime/src/routes.rs:58-102` | objective says "hylla-runtime's `to_harness_profile`"; bytes `:58 pub fn to_harness_profile` |
| HD-B3 ×3 | `routes.rs:242-266` | `crates/hylla-runtime/src/routes.rs:242-266` | same; bytes `:242 pub async fn resolve_route_table` |
| HD-B7 ×3, HD-B-v2 ×2 | `workflow.rs:352-355` | `crates/hylla-harness/src/workflow.rs:352-355` | checker advisory locates `run_config_dir` there; bytes `:352 let mut profile = route.profile.clone();`, `:355 profile.config_seed.config_dir = run_config_dir(...)` |
| HD-B7 ×3, HD-B-v2 ×2 | `workflow.rs:540-546` | `crates/hylla-harness/src/workflow.rs:540-546` | bytes `:540 fn run_config_dir(kind: HarnessKind, run: &SeededRunDir)` |

Caution on HD-B-v2: only `HD-B-v2` and `HD-B-v2-plan-qa-falsification-r2` are flagged (the proof twin is not). `retwin` on a family holding a `failed` r2 twin is behaviour I did not test — verify before using it there, or `set --field objective` on the r2 twin directly.

## K6 — 6 owed comments. Discharge marker is literal `APPLIED BY ORCHESTRATOR` in an appended `comment` (`check_nodes.py:1857`), node-level, one marker clears the node.

1. **HD-AU1-build-qa-proof** — owed `HD-AU1.context_blocks` blocks 1 and 3. **ALREADY APPLIED** (byte-verified above). Marker only.
2. **HD-D1-build-qa-proof** — owed `--verdict refuted --status failed` on itself. **ALREADY APPLIED** (`status: failed`, `verdict: refuted`). Marker only.
3. **HD-D1-build-qa-proof-r2** — owed text directs `--verdict supported --status complete` at **`HD-D1-build-qa-proof.json`**, which already holds round 1's `refuted/failed`. **DROP IT** — overwriting would erase the round-1 refutation; the r2 node already carries `supported/complete` itself. Marker stating the drop.
4. **HD-E1** — owed `unknowns`, five elements, verbatim at `HD-E1.json:122` (starts `"Does codex emit item.started for a reasoning item?…"`, ends `"…nothing in the plan depends on the exact figures."`). `node.py` has no `unknowns` writer — hand-edit, then marker.
5. **HD-FE-build-qa-proof** — owed outcome `supported/complete` on itself. **ALREADY APPLIED**. Marker only.
6. **HD** — **FALSE POSITIVE.** `HD.json:50` merely says *"each carries a real design fork recorded in an OWED NON-WRITABLE FIELD EDIT comment on its own node"* — descriptive prose, names no field on HD. The rule matches `"OWED" in b and "FIELD EDIT" in b`. Marker stating dropped-as-prose.

## K2 — 5 remaining, none mine
- **HD-SEAL ×3** (`HD-A-plan-qa-falsification`, `HD-B-plan-qa-falsification-r2`, `HD-C-plan-qa-falsification-r2`). I did **not** touch these — HD-SEAL is the DL-212 breach record and you said not to shuffle those edges. Two routes: (a) `HD-SEAL.json:9` already states *"The obsolete blocker array is retired"*, so six `unblock` calls (those 3 + the 3 pending proofs) apply a ruling already written and take 55 → **49**, clearing HD-SEAL's K1 failures too; (b) better — **fix the checker**: `HD-SEAL.json:58` is `superseded_by: HD-SEAL2`, and `check_nodes.py:1848` already skips superseded nodes for the owed rule via `_superseded(n)`. The terminal-blocker and complete-while-blocked rules do not call it. Adding that call is the principled repair and removes all 6 HD-SEAL failures with no record edit.
- **HD-SEAL2 ×2** (`HD-A-v2-plan-qa-falsification-r2`, `HD-B-v2-plan-qa-falsification-r2`, both `failed`; **no `-r3` exists anywhere in the directory**). Needs `node.py rerun <dir> --id HD-A-v2-plan-qa-falsification-r2` and likewise for B-v2. This is a LIVE barrier — I did not unblock, since that would silently lift it.

## K1 — 9 confirmed, left untouched. Your description is off by one detail
Only **5** name `HD-SEAL2`: `HD-AU1`, `HD-D1`, `HD-E1`, `HD-FE`, `HD-S1`. The other four are different edges: `HD-SEAL` ×3 against `HD-{A,B,C}-plan-qa-proof` (pending), and `HD-FEa-build-qa-proof` (complete) against `HD-FEa` (blocked) — a build-QA twin graded before its target ran.

## K5 — HD-D1 split verdict
Proof family's latest round `HD-D1-build-qa-proof-r2` = `supported/complete`; `HD-D1-build-qa-falsification` = `refuted/failed` with **no rerun round**. The refutation is the verdict. Needs either `rerun --id HD-D1-build-qa-falsification` to regrade the repaired state, or audit-then-supersede on `HD-D1` (which is `complete`, i.e. terminal).

## One unflagged contradiction, no verb of mine reaches it
`HD-SEAL2.json:10` asserts *"The predecessor stays on disk at failed"*. `HD-SEAL.json:10` is `"status": "complete"`. Either the objective is false or the status edit never landed. Exact edit if the objective is right: `node.py set docs/cascades/39-2026-09-08-harness-declaration --id HD-SEAL --field status --value failed`. I did not act — `complete` → `failed` is a verdict, not a repair.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/39-2026-09-08-harness-declaration/HD-A-P.json` (only file I wrote).

No shell-I/O redirection directive was delivered to me this session; nothing to refuse.
