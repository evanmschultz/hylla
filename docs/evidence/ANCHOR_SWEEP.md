OPUS FALLBACK PLANNER — final report.

## Blocking tooling limit found (read this first)

`node.py anchor` **replaces a block only on an EXACT `ref` string match** (`node.py:317-318`). Because `ref` carries the line number, re-anchoring a drifted block to its true line **ADDS a second block and leaves the stale one in place** — verified empirically on `HG-R2`. I hold no `set`/`replace`, so **I cannot delete the five stale blocks in cascade 46.** They need one orchestrator `node.py replace --field context_blocks` (or a `node.py anchor` enhancement that matches on path).

I did NOT rewrite any `anchor_text` to match whatever sat at the stale line.

## Cascade 46 — `docs/cascades/46-2026-09-09-harness-generation`

**Drifted anchors re-derived: 5/5.** Corrected block written in each case (byte-verified with Read); the stale block persists per the limit above.

| node | stale ref | TRUE line | symbol re-anchored |
|---|---|---|---|
| HG-R2 | `crates/hylla-runtime/src/routes.rs:140` | **143** | `task_text` (`pub task_text: String,`) |
| HG-J2 | `crates/hylla-cli/tests/serve_audit_wired.rs:77` | **80** | `"method": "tools/call"` |
| HG-RC2 | `crates/hylla-cli/tests/serve_audit_wired.rs:120` | **121** | `.get("structuredContent")` |
| HG-PS2 | `app/src-tauri/src/settings_cmds.rs:317` | **323** | `.prompt_upsert(` |
| HG-RS2 | `app/src-tauri/src/settings_cmds.rs:787` | **788** | `.routes_set(&from_wire_route(` |

Three anchor_texts had to be **shortened** (never paraphrased) because `node.py`'s spec grammar splits on `,`/`=`: `.prompt_upsert(group, node_type, action, template)` → `.prompt_upsert(`; `.routes_set(&from_wire_route(wire, donor))` → `.routes_set(&from_wire_route(wire`; `"method": "tools/call",` → `"method": "tools/call"`. All are literal substrings of the true line.

**Unanchored citations newly anchored: 4/4** — `HG-A2` (`crates/hylla-runtime/Cargo.toml:15` → `[dependencies]`), `HG-GT2` (`Cargo.toml:5` → `exclude`; `exclude = ["app/src-tauri"]` contains `=`, so the anchor is the comma/`=`-free substring), `HG-PS2` (`settings_cmds.rs:302-303` → `pub async fn hylla_prompt_list`), `HG-WS2` (`settings_cmds.rs:642-643` → `pub async fn hylla_workflow_upsert`).

**Final: 5 FAIL (was 7). All five are the un-deletable stale blocks.** Owed orchestrator edit: delete those five `ref` entries.

## Cascade 43 — `docs/cascades/43-2026-09-08-fe-reachability`

Zero drifted anchors. **Unanchored citations newly anchored: 7/7 across 5 nodes** — `FR2` and `FR2-KW` (`docs/cascades/36-2026-09-06-space-corpus-binding/SB.json:9` → `EXPLICITLY OUT`), `FR2-DI` (`app/src-tauri/tauri.conf.json:5` → `"identifier": "app.hylla"`), `FR2-RN-ATTRIB` (`app/CLAUDE.md:5`, `app/SECURITY.md:7` → `security@terax.app`), `FR2-RN-CARGO` (`app/src-tauri/Cargo.toml:2` → `terax`; the full line `name = "terax"` carries `=`, `app/src-tauri/tauri.conf.json:3` → `"productName": "Hylla"`).

**Final: 14 FAIL (was 15).** The remaining 14 are outside this task: two seal nodes / seal blocked on FAILED twins, a directory `paths` entry, `capabilities/default.json:5` NO SUCH FILE ×3, and bare `FR.json:9`/`FR.json:46` AMBIGUOUS ×6 (they collide with `app/node_modules/.pnpm/yargs@*/…/FR.json`; fixing needs an objective rewrite, which `anchor` cannot do).

## Cascade 39 — `docs/cascades/39-2026-09-08-harness-declaration`

Zero drifted anchors. **Unanchored citations newly anchored: 5/5 across 2 nodes** — `HD-B1` (`crates/hylla-harness/src/adapters/claude.rs:94` → `base_argv(profile)`; `:188` → `fn argv_appends_only_path_bearing_flags_then_args_then_prompt()`), `HD-B2` (`crates/hylla-workflow/src/audit_agent.rs:1429` → `Spawn(#[from] AgentSpawnError)`; `crates/hylla-workflow/src/engine.rs:358` → `pub enum AgentSpawnError {`; `engine.rs:385` → `fn returned_audit_run_id(res`).

**Final: 56 FAIL (was 57).** Remainder out of scope (DL-212 seal ordering, FAILED-twin blockers, `adapters/*.rs` NO SUCH FILE, bare `workflow.rs`/`routes.rs` AMBIGUOUS, split verdicts, owed field edits).

## Cascade 37 — `docs/cascades/37-2026-09-07-prompt-groups`

**No anchor defects of either kind.** Zero drifted anchors, zero unanchored citations. Its 52 FAILs are seal/DL-212 ordering, same-file concurrency, split verdicts, and 40+ owed non-writable field edits. **No writes made.**

## Unresolvable

None on the re-derivation side — every drifted symbol was found in its own file. The only unresolvable item is **mechanical**: the five stale `context_block` refs in cascade 46 cannot be removed with `anchor`.

## Confirmation

Writes: **`node.py anchor` only**, 13 invocations across cascades 39/43/46. No `set`, `replace`, `create`, `outcome`, `supersede`, `rerun`, `block`, `unblock`. No source file, no doc, no git, no cargo/pnpm, no listening socket. All reads via `Read`; all searches via `rg` (never `grep --no-ignore`). I received no mid-task instruction preferring shell tools over the built-ins.

`VERDICT: PARTIAL · 5 drifted re-derived (writes blocked on delete) · 16 citations anchored · 37 clean`
