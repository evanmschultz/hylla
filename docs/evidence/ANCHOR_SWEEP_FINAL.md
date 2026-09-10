VERDICT: ANCHOR DEBT CLEARED · 0 unanchored citations remain in all four cascades · only `node.py anchor` called (24 invocations, zero other verbs, zero source/doc/git writes)

I received NO mid-session instruction preferring shell tools over the built-ins; nothing to refuse. All reads via Read/rg. No cargo/pnpm/build/socket.

## Cascade 36 — `docs/cascades/36-2026-09-06-space-corpus-binding` → **GREEN, problems=0**

20 citations newly anchored across 8 nodes. All re-derived against real bytes; every cited symbol was still present, nothing unresolvable.

- **SB-A-R3** (had ZERO context_blocks — the vacuum case) — 9 new blocks covering 11 citations: `SB-A-v2.json:10-21`, `SB-A5.json:22`, `SB-A10.json:10`, `SB-A12.json:23`, `SB-A8.json:10`, `SB.json:32`, `SB_A_V2_PLAN_QA_PROOF_R2.md:40` (file is real, at `/Users/evanschultz/Developer/hylla/hylla/main/docs/evidence/` — gitignored, which is why a plain `rg` misses it), `check_nodes.py:622` (`def rule_parent_resolves`), `node.py:49-61` (`SETTABLE`/`NULLABLE`).
- **SB-A13**, **SB-A14** — `SB-A5.json:22`.
- **SB-B-v3** — `app/src-tauri/Cargo.toml:65`. **SB-B13** — `crates/hylla-settings/src/trust.rs:351` (`pub async fn trust_bind`) and `:704` (`pub async fn trust_binding`). **SB-B15** — `app/src-tauri/src/lib.rs:23` (`fn parse_launch_dir`). **SB-B16** — `crates/hylla-config/src/layers.rs:61` (`pub fn from_file`). **SB-B19** — `crates/hylla-config/src/data_dir.rs:182` (`pub fn resolve_data_dirs`).
- Also cleared the SB-A10 advisory: its `app/src/modules/spaces/lib/store.ts:21-27` block carried no `anchor_text`; added `new LazyStore` (literal, line 27). Replaced in place on exact-ref match — no stale twin.

**Owed to you (advisory, prose edit — not an anchor):** `SB-A2` objective cites `app/src-tauri/src/modules/fs/file.rs:99` beside `fs_stat`. Line 99 is `pub enum StatKind {`. **`fs_stat` is now at `app/src-tauri/src/modules/fs/file.rs:442`** (`pub async fn fs_stat(path: String, workspace: Option<WorkspaceEnv>) -> Result<FileStat, String> {`). Replacement: `file.rs:99` → `file.rs:442` in SB-A2's objective, and identically in `SB-A2-build-qa-proof` / `SB-A2-build-qa-falsification` (twins regenerate from the target).

## Cascade 38 — `docs/cascades/38-2026-09-08-dogfood-assembly` → anchor debt 0 (RED persists on 26 unrelated problems: SPLIT VERDICTs + owed field edits)

6 citations, 4 nodes, all newly anchored.

- **DG-2a-ENVSEAM** — `common.rs:515-546` (`fn assert_hermetic_env_unset`; the hermetic inventory at 522 and the no-env-mutation rule at 541 are both in range) and `layers.rs:89-91` (`pub fn from_env`). Both bare basenames are repo-unique: `common.rs` = `crates/hylla-cli/src/cmd/common.rs`, `layers.rs` = `crates/hylla-config/src/layers.rs`.
- **DG-2b** — `crates/hylla-config/src/data_dir.rs:167-172` (`pub fn step_cache`, exactly as the objective claims).
- **DG-2b-EXACT** — `crates/hylla-config/src/data_dir.rs:553-562` (`escaped the resolved root` — the prefix-only assert this droplet replaces).
- **DG-7P** — `crates/hylla-config/src/data_dir.rs:236-268`, anchored on `PathProvenance::PlatformDefault`.

**Owed to you (prose, DG-7P) — a real drift I deliberately did NOT paper over.** DG-7P's objective and acceptance clause both say *"the final fallback at `crates/hylla-config/src/data_dir.rs:240` is the platform data dir"*. Line 240 is `if let Some(resolved) = cascade.resolve_optional::<String>(DATA_DIR_KEY)? {` — that is the FIRST branch (explicit key wins), not the fallback. **The platform fallback is `data_dir.rs:262-268`** (`// 3. Platform default dirs::data_dir()/io.hylla.app…` / `let std_base = dirs::data_dir().ok_or(ConfigError::NoPlatformDataDir)?;`), which DG-7P already anchors at `:263`. Replacement: every `data_dir.rs:240` in DG-7P's objective, in acceptance, and in the `unknowns` owed-edit comment → `data_dir.rs:263`. I anchored the whole `236-268` ladder so the citation resolves against bytes that are true either way; the sentence still needs the number fixed. Two further `:240` occurrences ride in the same comment body.

## Cascade 39 — `docs/cascades/39-2026-09-08-harness-declaration` → anchor debt 0 (RED persists on 21 unrelated problems)

9 citations, 4 nodes. All symbols present; nothing unresolvable.

- **HD-B-v2** (had ZERO blocks) — `crates/hylla-harness/src/workflow.rs:352-355` (`profile.config_seed.config_dir`) and `:540-546` (`fn run_config_dir`).
- **HD-B7** — `crates/hylla-harness/src/workflow.rs:352-355`.
- **HD-B1** — `adapters/codex.rs:134-142` and `adapters/omp.rs:133-148` (both `base_argv(profile)`), `adapters/mod.rs:342-349` (`fn base_argv`), `crates/hylla-runtime/src/lib.rs:433-438` (`AdapterError::MissingApiKeyValue`).
- **HD-B2** — `crates/hylla-harness/src/workflow.rs:363-370` (`prepare_with_credentials`) and `crates/hylla-workflow/src/fusion/mod.rs:214-219` (`Spawn(#[from] AgentSpawnError)`).

**No repair owed for the HD-B2 `audit_agent` advisory — it is a false positive of the proximity heuristic.** The sentence is *"…`fusion/mod.rs:216` and `audit_agent.rs:1429` are `#[from]` edges"*; the checker attached the name from the SECOND ref to the FIRST. `fusion/mod.rs:216` genuinely is `Spawn(#[from] AgentSpawnError),`, and `audit_agent` is a live module (`crates/hylla-workflow/src/lib.rs:49`, `pub mod audit_agent;`), already anchored at `audit_agent.rs:1429`. Both citations are correct. Leave it.

## Cascade 40 — `docs/cascades/40-2026-09-08-astra-planning` → 0 unanchored; 12 drifted anchors remain as STALE BLOCKS you must delete

4 citations newly anchored:
- **AP-M2-4** — `.claude/skills/cascade/SKILL.md:39` (`cas_rs_plan`) and `SKILL.md:146-156` (`codex exec -m gpt-5.6-sol`, covering the cited `:148`).
- **AP-M2-5** — `.claude/skills/cascade/SKILL.md:22-23` (`Confirm both lenses are live before any RISKY dispatch`).

Drifted anchors re-derived (symbol → NEW line), each added as a fresh block:

| node | symbol | old ref | NEW ref |
|---|---|---|---|
| AP-P-1 | `if str(_load_kind(d, nid)).startswith("qa"):` | `node.py:496`, `node.py:682` | **`node.py:707`** |
| AP-P2-2 | the qa-kind guard `.startswith("qa")` | `node.py:682` | **`node.py:707`** |
| AP-M-1 | roles table header | `HYLLA.md:615` | **`HYLLA.md:663`** |
| AP-M-1 | the planning row + its fallback row | `HYLLA.md:616` | **`HYLLA.md:664-665`** |

**Two of those need your judgement, because the BYTES changed, not just the line.**
1. `HYLLA.md:615` asserted `roles[7]{role`. HEAD line 663 is `roles[8]{role,model,notes}:` — the table gained a row (DL-306, per AP-M-1's own comment). I anchored on `{role` so the pointer survives without my silently asserting a new count. If you want the count asserted, the honest text is `roles[8]{role`.
2. `HYLLA.md:616` asserted `planning,"opus HIGH thinking AND sol HIGH`. **That text no longer exists anywhere in HYLLA.md.** HEAD 664 is `planning,"gpt-6-astra via codex exec …` and 665 is the new `planning-FALLBACK,"opus HIGH thinking"` row. This is a genuine content change, so I did not re-anchor to the old assertion. I anchored `664-665` on `planning-FALLBACK`, which is the fact AP-M-1's comment says it landed. **Flagging rather than deciding:** if AP-M-1 was meant to assert the pre-DL-306 policy, that premise is dead and the node needs re-scoping, not re-anchoring — and note AP-M-1 already carries `superseded_by: AP-M2-1`.

**Also re-derived, already anchored by a prior sweep, no action:** `check_nodes.py:575` `def rule_blocker_is_not_terminal` → now **`check_nodes.py:582`**, and AP-P-1 already carries that block.

### STALE BLOCKS NEEDING YOUR `replace` — 12 total, in 3 nodes

`node.py anchor` matched on exact `ref` including the line number, so each re-anchor ADDED a block and left the old one. Every one of these 12 is a superseded duplicate whose correct successor is already present in the same record. Delete them all.

`docs/cascades/40-2026-09-08-astra-planning/AP-M-1.json` — 8 blocks, refs:
`HYLLA.md:611` · `HYLLA.md:615` · `HYLLA.md:616` · `HYLLA.md:618` · `HYLLA.md:623` · `HYLLA.md:626` · `HYLLA.md:643` · `HYLLA.md:699`
(successors present: `:659`, `:663`, `:664-665`, `:667`, `:672`, `:675`, `:692`, `:748` — a prior sweep landed six of these and left the originals; I added the two missing.)

`docs/cascades/40-2026-09-08-astra-planning/AP-P-1.json` — 3 blocks, refs:
`.claude/skills/cascade/check_nodes.py:575` · `.claude/skills/cascade/node.py:496` · `.claude/skills/cascade/node.py:682`
(successors present: `check_nodes.py:582`, `node.py:707`.)

`docs/cascades/40-2026-09-08-astra-planning/AP-P2-2.json` — 1 block, ref:
`.claude/skills/cascade/node.py:682`
(successor present: `node.py:707`.)

**Owed to you (advisory, prose):** `AP-P2-3` objective opens *"main() at cascade_records_guard.py:310 feeds evaluate from _staged_paths"*. `def main()` is at **`.claude/hooks/cascade_records_guard.py:295`**; `:310` is `code, text = evaluate(project, _staged_paths(project))`, inside it. Replacement: `main() at cascade_records_guard.py:310` → `main() at .claude/hooks/cascade_records_guard.py:295 feeds evaluate at :310`. Mirrors into the two AP-P2-3 twins.

**No repair owed for the AP-M2-6 advisory** — same proximity false positive as HD-B2: the sentence is *"`cas_rs_plan.md:4` and `cas_fe_plan.md:4` both read `model: opus`"*, and both refs are correct.

## Final counts

| cascade | UNANCHORED citations | anchor-drift FAILs | RESULT | non-anchor problems left |
|---|---|---|---|---|
| 36 space-corpus-binding | **0** (was 20) | 0 | **GREEN** | 0 |
| 38 dogfood-assembly | **0** (was 6) | 0 | RED | 26 — SPLIT VERDICTs (DG, DG-1c, DG-1e ×2), owed non-writable field edits |
| 39 harness-declaration | **0** (was 9) | 0 | RED | 21 |
| 40 astra-planning | **0** (was 4) | 12, all stale-block duplicates listed above | RED | 6 — AP-P-2 / AP-P2-1 / AP-P2-2 / AP-P2-3 not transitively behind `AP-SEAL` (DL-236); SPLIT VERDICT at plan-QA on AP-M and AP-T |

Nothing was unresolvable: every cited symbol in all four cascades was located in real bytes. Every `anchor_text` I wrote is a literal substring of the cited range, read with Read; none paraphrased, none reconstructed from prose, and I rewrote no `anchor_text` to match whatever now sits at a stale line — the two cases where that temptation existed (`roles[7]`, the planning row) are reported above instead.
