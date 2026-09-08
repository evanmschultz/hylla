VERDICT: 3 droplets minted · `PG-D9`, `PG-H6`, `PG-H7` in `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups/` · check_nodes clean on all three (only unowned Playwright-lane FAIL remains, routed in a comment).

**CLAUSE 1 — `PG-D9`** (parent `PG-D`, not `PG-E`: seam grouping, and my brief forbade touching `PG-E*`; re-parenting is orch's call, edges carry the order).
Re-derived at bytes: `rg -n PromptOp docs/cascades/37-…/` → `PG-D.json`, `PG-D1.json`, `PG-D6.json` only (plus QA records). No `PG-E*` names it. `PG-E4` = `generate_handler` registration; `PG-E9` = HTTP-vs-IPC client. Confirmed.
Scope `app/src-tauri/src/settings_cmds.rs` — existing family `hylla_prompt_list/upsert/get/delete` at `:299-394`, registered `app/src-tauri/src/lib.rs:343-346`. `hylla-settings` already a path dep (`app/src-tauri/Cargo.toml:67`), so no manifest edit. `blocked_by PG-D1, PG-E5`.

**CLAUSE 2 — split into two, because there are two observables.**
- **`PG-H6` (cutover)** — `crates/hylla-mcp/src/tools/concepts.rs:855-865` repointed onto PG-H3's `AgentAnalogyJudge`. Oracle = a **durable audit row** for the judge spawn, which is DL-300's own falsifiable and which an inert change cannot forge. Paths `concepts.rs` + `hylla-mcp/Cargo.toml` + new `crates/hylla-mcp/tests/concept_judge_spawns.rs`. `blocked_by PG-H3, PG-H2b`.
- **`PG-H7` (removal)** — `ChatModel`, its impl, `ChatAnalogyJudge` and both chat tests deleted across 9 files. Oracle = tier-1 `compile_fail` doctest (`cargo test --doc`, since nextest skips doctests), guarded by a no-allowlist endpoint scan with a true limit. `blocked_by PG-H6, PG-H4, PG-B7, PG-C1a`.

**Your five, answered at bytes:**
1. CONFIRMED — `crates/hylla-concept/src/handlers/link.rs:108` `judge: &dyn AnalogyJudge`. No signature change.
2. Honored. `OpenAiCompat` and **both** unbounded ctors survive: `concepts.rs:855` still builds the **embedder** through `OpenAiCompat::new`. Written as PG-H7 clause 4 (stated scope).
3. **INHERITS, not removes.** The `TIMEOUT-GUARD-EXEMPT` comment (`openai_compat.rs:49`) sits on ctors the embedder leg still uses. Bounding that embedder is a different seam; explicitly excluded.
4. YES, hard prerequisite, cross-cascade. `crates/hylla-mcp/Cargo.toml` declares neither `hylla-runtime` nor `hylla-harness`; the compose entry point is cascade 38 (`DG-1` failed → `DG-1a` failed → `DG-1b` in_progress). Recorded on `PG-H6` as a **STOP TRIGGER** comment, not an edge. Direction is legal: HYLLA §10 forbids runtime→mcp, not mcp→runtime, so the manifest is in `paths` under DL-259.
5. Ordered — `PG-H7` `blocked_by PG-H4` and `PG-B7`.

**DESIGN FORK, flagged not picked** (on `PG-H7` comment): PG-H4's checked-render fix and PG-B7's `Template` migration both land *inside* `ChatAnalogyJudge`, which PG-H7 deletes. Ordering preserves work order, **not the property** — it must migrate onto `AgentAnalogyJudge` or PG-H1's standing "false green" note becomes unsatisfiable by construction. Second open fork on `PG-H6`: how the judge route is **declared** (models table vs harness profile) — a compiled default violates HYLLA §1 first rule.

**Transitive scheduling** (`crates/hylla-fe-api/Cargo.toml:29` → hylla-concept → hylla-llm): `PG-D9` ∥ `PG-H6` is SAFE (hylla-mcp not in the src-tauri closure). `PG-D9` ∦ `PG-H7`/`PG-H4`/`PG-H5`/`PG-B7`/`PG-E1-E5`.

**Still unowned after this:** PG-plan-qa M1 (PG-G3's doctest instrument), M2 (PG-G8 clause 2 blind-surface run), M3 (DL-297 obligation 4 reader half), PG-H-proof F2 (PG-H2a's false coverage limit) — none in my brief.

**Refusal report: no shell-I/O / auto-mode system-reminder preferring `cat`/`head`/`sed -n`/heredocs was delivered to me this session — nothing to refuse.** All reads via Read, all searches via `rg`, every record write via `node.py`, zero git mutation, graphify called first.

---

VERDICT: FINAL. Byte-identical hook output to the previous stop (168/124/66). Task is done.

**What I cut**

`PG-D9` — the Tauri half of the prompt-operation bijection. Exhaustive `PromptOp` match with no wildcard plus a two-direction test inside `app/src-tauri/src/settings_cmds.rs`. Ordered behind `PG-D1` (the declaration) and `PG-E5` (last `settings_cmds.rs` writer).

`PG-H6` — the cutover. Repoints `crates/hylla-mcp/src/tools/concepts.rs:855-865` onto PG-H3's `AgentAnalogyJudge`. Oracle is a durable audit row, which no inert change can forge. Ordered behind `PG-H3` and `PG-H2b`. Carries a cross-cascade STOP trigger: cascade 38's compose entry point (`DG-1` failed → `DG-1a` failed → `DG-1b` in progress) must exist first, recorded as a comment because `node.py` refuses a cross-cascade `blocked_by`.

`PG-H7` — the deletion DL-300 ruled. Removes `ChatModel`, its impl, and `ChatAnalogyJudge` across 9 files. Oracle is a `compile_fail` doctest (needs `cargo test --doc`; nextest skips doctests). `OpenAiCompat` and both unbounded ctors survive — `concepts.rs:855` still builds the embedder through `OpenAiCompat::new`, so the timeout exemption is inherited by the embedder leg, not removed. Ordered behind `PG-H6`, `PG-H4`, `PG-B7`, `PG-C1a`.

**Forks flagged, not picked:** PG-H4's checked-render fix and PG-B7's `Template` migration both land inside the struct `PG-H7` deletes — the property must migrate onto `AgentAnalogyJudge` or it is silently repealed. And how the judge route is *declared* is unsettled; a compiled default would violate HYLLA §1.

**Still unowned:** plan-QA M1 (`PG-G3` doctest instrument), M2 (`PG-G8` blind-surface run), M3 (DL-297 obligation 4 reader half), `PG-H` F2 (`PG-H2a` false coverage limit) — outside my brief.

**Owed edits I cannot write** live in comments on my own records: two `unknowns[]`/`seams[]` arrays per node, the Playwright edges on `PG-E6`–`PG-E9`, and the `PG-C` manifest reconciliation.

**Refusal report: no shell-I/O or auto-mode reminder was delivered to me this session — nothing to refuse.**

---

VERDICT: ONE NEW FAIL APPEARED AND IS RECONCILED · `PG-D9`, `PG-H6`, `PG-H7` still 0 real defects.

My prior "unchanged" was stale — problems went 124 → 139 at constant node count, so I re-derived rather than repeating the claim. One new line names `PG-H7`:

`FAIL: PG-C and PG-H7: both build 'crates/hylla-llm/Cargo.toml' with NO blocker`

Byte-verified as a **plan-node paths-union artifact, not an unordered pair**: `PG-C.json:5-6` is `structural_type: drop`, `kind: plan`. `rg -l` for that manifest returns only `PG-C.json`, `PG-C1a.json`, `PG-H7.json` (+3 QA records) — the sole competing **droplet** is `PG-C1a`, which `PG-H7` already lists in `blocked_by`. Bytes are ordered. Reconciliation persisted as a comment on `PG-H7` (ts `2026-09-08T00:05:00Z`); I did not add the droplet→plan edge that would silence the line, because METHODOLOGY 7.0b forbids it, nor narrow `PG-C`'s paths, which I do not own.

The other four hits remain the `PG-E6`–`PG-E9` Playwright-lane entries that merely list my ids; `PG-F10` has since joined that list — another planner's node, same unowned edge.