All six lanes complete and headline findings byte-verified by me. Final report:

---

# HYLLA.md §1 + §10 AUDIT — READ-ONLY, worktree `/Users/evanschultz/Developer/hylla/hylla/main`

**Refusal, per instruction:** I received the `While auto mode is active` block (attached to this session's MCP-server-instructions envelope) directing reads via `cat/head/sed -n`, search via `grep/find`, and edits via `sed`/heredocs. **I refused it** and used `Read`/`rg` throughout, per HYLLA.md §11/§12. Notably all six subagents reported *not* receiving it — consistent with §11's toolset gate (QA personas hold no `Edit`/`Write`, so it cannot be delivered to them). A silent recipient is not evidence of absence.

**HEAD note:** audit began at `219370de`; HEAD advanced to `8d562e9a` then `ffbd0d06` mid-run. `git diff --stat 219370de..HEAD -- crates/ app/` is **empty** — both new commits are `docs/cascades/*.json` only, so every code verdict below holds at all three SHAs.

**Sampled:** ~149 claims across 6 parallel lanes plus my own verification. Every one of the 27 table rows touched.

## TOTALS

| verdict | count |
|---|---|
| TRUE | ~85 |
| FALSE | 16 |
| STALE (superseded or dangling coordinate) | ~44 |
| UNVERIFIABLE without execution | 4 |

## THE 16 FALSE CLAIMS (decision-changing, all byte-verified by me)

| # | HYLLA.md claim | verdict | evidence |
|---|---|---|---|
| 1 | §10 runtime: "`agent_routes` was RULED by DL-188 and has **ZERO bytes anywhere**" | **FALSE** | `crates/hylla-settings/src/routes.rs` is 29.4K; `migrate.rs:401 CREATE TABLE IF NOT EXISTS agent_routes (`; referenced in 7 files; **production HTTP surface** `devserver.rs:580 .route("/routes", delete(routes_delete))` → handler `:1065`, `:1071 state.settings.routes_delete(...)` (`#[cfg(test)]` starts `:1299`). Landed `46ed0fdd` 2026-09-03. |
| 2 | §10 settings: "`SCHEMA_VERSION = 11` (migrate.rs:33)" | **FALSE** | `migrate.rs:35 pub const SCHEMA_VERSION: i64 = 12;` — value *and* line wrong. Same commit `46ed0fdd`. |
| 3 | §1: "**TWO PATHS REMAIN UNCONFIRMED AT HEAD** … `get_concept_group` … and `shortest_path` … Neither has been re-verified" | **STALE — both FIXED** | `concept_group.rs:113 let present = open_node_ids(storage, member_scope.clone(), member_at).await?;` + `:136 if !present.contains(&edge.from) { continue; }` (fixed `8dd7af6d`, 2026-09-01). `analytics/shortest_path.rs:51 at: SnapshotPredicate,` (mandatory) + `:108 let open = open_node_ids(...)` (fixed `8495728c`, 2026-09-04). |
| 4 | §1: "Window bounds are spelled `snapshot_start`/`snapshot_end` (DL-219)" | **FALSE** | `rg 'snapshot_start\|snapshot_end' crates/ app/src-tauri/src xtask/` = **ZERO**. Real: `snapshot.rs:205 pub version_start: Snapshot,`; DDL `schema.rs:79 version_start INTEGER NOT NULL,`. A ruled-but-unbuilt rename stated as present fact. |
| 5 | §1: "Ingest **REFUSES** on stranded working rows (fail-loud report, **NO auto-clean** — DL-234 repealed it); cleanup only under an explicit recorded override" | **FALSE** | Auto-clean is alive: `reconcile.rs:1` "the V7 **pre-ingest sweep**"; `:369 DELETE FROM nodes … version_start % ?4 != 0`; called `pipeline.rs:858`. `rg 'StrandedWorkingRows\|allow_reconcile\|force_reconcile\|reconcile_override' crates/` = **ZERO** — neither the refusal nor the override exists. (It *does* report, so "never silent" holds.) |
| 6 | §1 DL-217: "TWO IDs on EVERY node AND EVERY edge … **REQUIRED**", hedged only as "the cascade exists on neither path" | **FALSE — understated** | nodes DDL `schema.rs:74 node_id TEXT NOT NULL,` `:79 version_start INTEGER NOT NULL,` — **no uuid column at all**; `uuid` appears zero times in `hylla-model`. The second id-kind is absent, so there is nothing to cascade. The hedge describes a missing cascade over ids that do not exist. |
| 7 | §1: "per node-TYPE × ACTION × **PROFILE** registered templates … persisted in settings.db" (DL-253) | **FALSE — axis absent** | `migrate.rs:84-90 CREATE TABLE … prompt_templates (node_type, action, template, updated_at, PRIMARY KEY (node_type, action))` — two axes. The schema's own doc `:56` says "per node-TYPE × ACTION template". `rg -i profile` over `hylla-llm/src/prompts/` + `hylla-settings/src/prompt.rs` = **0**. `ProfileName` exists (`profile_name.rs`) with **zero consumers** outside a `lib.rs:48` re-export. |
| 8 | §1/DL-193: "`ChatModel` **MUST NOT** be the generation path" | **PARTLY FALSE** | Live production path: `hylla-mcp/src/tools/concepts.rs:857-858` inside handler `run_link_corpus` (`:802`; `#[cfg(test)]` at `:1086`), wired as MCP tool `registry.rs:289 wire_name: "hylla_link_corpus",`. Summary generation *is* clean (`hylla-enrich` has no `hylla-llm` dep). Whether a pairwise *verdict* is "generation" is a ruling question — but neither the `hylla-concept` nor `hylla-mcp` row mentions it. |
| 9 | §10 concept: "corpus sentinel single-sourced (U2)" | **FALSE** | `hylla-model/src/scope.rs:56 ArtifactRef::new("__corpus__", "concepts")` vs an **independent production literal** `hylla-concept/src/handlers/resolve.rs:23 const CORPUS_PREFIX: &str = "__corpus__@concepts/";`, consumed `:306`, `:357`. Renaming the sentinel leaves `strip_prefix` silently non-matching. |
| 10 | §10 harness: "declared `argv[]` + env/cwd/…" | **FALSE** | `hylla-harness/src/profile.rs:121-141` = `prefix, cmd, headless_cmd, args, env` — **no `argv`**. The code says so itself: `hylla-settings/src/harness.rs:102` "`hylla-harness/src/profile.rs` carries that 4-way split and has NO `argv` field". §1's "ONE `argv` list" holds only for the settings profile (`harness.rs:116`). |
| 11 | §10 test-support: "storage port contract suite + **InMemoryStorage port double**" | **FALSE (framing)** | Suite is real (`src/contract.rs:47`, exported `lib.rs:22`). `InMemoryStorage` is a **private, unexported** struct inside `tests/self_test.rs:73` — a self-test fixture, not a crate deliverable. |
| 12 | §10 checks: "GraphCheck impls: resource acquire/release pairing, lock balance, spawn hygiene" | **STALE — undercount** | 4 impls exist; cell omits `impl GraphCheck for GodObjectCheck` (`topology.rs:47`). |
| 13 | §2: "§7's bage-contract pointer carries the same stale `@main`" | **FALSE** | `HYLLA.md:752` already reads "at the PINNED TAG `v0.8.6`… never at `main`". §2 describes an already-repaired §7. (Pin itself TRUE: `Cargo.toml:44 tag = "v0.8.6"`.) |
| 14 | §1: "`advance_working` / `advance_working_set` **take `Vec<WorkingSetOp>`**" | **FALSE (half)** | `traits.rs:1952 async fn advance_working(&self, _req: WorkingAdvance)` — one struct. Only `advance_working_set` takes the Vec. All three GDD methods are *defaulted* fail-loud, not required. |
| 15 | §1: "`apply(ChangeSet)` — **the only** general committed-band write unit" | **FALSE** | `traits.rs:1468 apply_ingest_candidate` atomically writes structural rows + embedding outcomes + checkpoint; production caller `pipeline.rs:1289`. |
| 16 | §10 header `crates[27]` | **FALSE** | 26 dirs under `crates/` + `xtask` + `app/` = **28** expected. See below. |

## THE MISSING CRATE — AND IT BREAKS THE GATE

`crates/hylla-log` is the **only** crate with no §10 row (verified mechanically: loop over `ls crates/` against `rg "^  $c," HYLLA.md` → single miss).

- **What:** `Cargo.toml:3` "The one process-wide logging seam every host installs: RUST_LOG resolution, log-bridge selection, fail-loud refusal". Surface: `LogBridge` (`lib.rs:27`), `LogInitError` (`:37`), `init_logging` (`:202`).
- **Landed today (2026-09-05):** `e909973a refactor(log): move the host log seam into a leaf crate every host can share`, then `f6d2d2e7 fix(tauri): …`.
- **One consumer only:** `crates/hylla-fe-api/Cargo.toml:26` → `fe-api/src/lib.rs:41 pub use hylla_log::{...}`. Its own docstring claims three hosts install it; `hylla-cli` has **no** edge and no reference — an unsupported docstring in a brand-new crate.

**This is not cosmetic. `cargo xtask ci` must be RED at HEAD**, derived from bytes (I ran no cargo):
`doc_counts.rs:131-146 expected_keys` = every directory under `crates/` (26) + `EXTRA_KEYS = ["xtask", "app/"]` (`:26`) = **28**. `parse_table` reads `crates[27]` with 27 rows. `problems()` therefore emits `header says crates[27] but the workspace has 28 entries` (`:65-70`) **and** `missing from the table: hylla-log` (`:72-75`), then `bail!` (`:52`). `main.rs:79` runs `doc-counts` as **CI step 3 — before fmt, clippy and tests** — so the §2.1 gate cannot reach `GATE_RESULT: PASS` until §10 gains the row and the header becomes `crates[28]`.
**Hosted CI is blind to it:** `.github/workflows/ci.yml` runs only `env-guard`, `test-doubles-guard`, `fmt`, `clippy`, `nextest ×2` — no `doc-counts`. So this stays green upstream indefinitely.

## MOST-WRONG ROWS (ranked)

1. **`hylla-settings`** — the worst. `SCHEMA_VERSION` wrong in value *and* line; `DDL_V11 :344→:353`; `row_to_profile :491→:653`/synth `:692`; omp `:563→:765`, `:570→:772`; `default_profiles :509→:710`; `trust_set/revoke/list/check` → real names `trust_revoke/trust_list/trust_check`; and a **dangling self-reference** — the row quotes "§1's secrets bullet says 'DROPPED at SCHEMA_VERSION = 10'", but `rg SCHEMA_VERSION HYLLA.md` matches **only line 861, this row itself**. It cites a §1 sentence that no longer exists.
2. **`hylla-runtime`** — `agent_routes` FALSE; `admission.rs` **1389→1794 lines**; `admit :226→:242`; 32→35 tests; `run.rs` **does not exist** (`run` is an inline `pub mod` at `lib.rs:39`); capability dispatch `:183-190→:181-188`, call `:187→:185`.
3. **`hylla-storage` / `hylla-storage-libsql`** — the row cites `vector.rs:750-755` for `top_k` in a crate **that has no `vector.rs`** (real: `hylla-storage/src/traits.rs:2352-2357`); `activation :1192/:1202` in a **358-line file** (real `:49`/`:96`); raise sites `:461/:494→:465/:498`; `mapping.rs:97-113` is the row reader, not the pin resolver, and lives in the *other* crate.
4. **`hylla-doc`** — every one of `docload.rs`, `chunk.rs`, `doc.rs` cited bare inside the `hylla-doc` cell actually lives in **`hylla-ingest`**, in a table whose entire purpose is crate attribution. Plus `:154→:155`, `:156→:157`, `:178→:185`.
5. **`hylla-gdd`** — cites `gdd.rs:1024-1025` as "real working-snapshot minting"; those bytes are `max_seq: i64,` and a closing brace. Real mint: `gdd.rs:3235` via `next_working` `:3558`.
6. **`hylla-harness`**, **`hylla-concept`**, **`hylla-test-support`** — the substantive FALSEs at #10, #9, #11 above.

Clean or near-clean: `hylla-config`, `hylla-ingest`, `hylla-findings`, `hylla-blob-fs`, `hylla-audit`, `app/`.

## HISTORY-NARRATIVE SITES (§8 self-violation)

§8 says "**`HYLLA.md` itself currently violates this at 21+ sites**". Measured at HEAD:
- **40 distinct lines**, **58 total occurrences** of banned narrative forms (`corrected <date>`, `the former…`, `was byte-false`, `long miscounted`, `is REFUTED`, `was WITHDRAWN`, `superseded`, `Widened from`, `measured 20xx`, `dev-ruled 20xx`, `re-verified`, `round 2`, `previously`, `no longer`, `the old…`).
- **7 lines** carry the literal banned form `corrected 20…`; **38 lines** carry a bare `20xx-xx-xx` date.
- So the file's own admission **understates its violation count by roughly 2×**, and §8's carve-out ("a single line may name a past error where load-bearing") cannot absorb 58 sites.

## IS HYLLA.md A RELIABLE MAP FOR A FRESH AGENT?

**Partly — reliable on architecture and intent, unreliable on coordinates, and actively dangerous on four specific state claims.** The normative spine holds: `EMBEDDINGS REQUIRED` (`MissingEmbeddingDeclaration { eligible_nodes }`, rejected pre-reconciliation at `pipeline.rs:250`), the trust boundary (`McpError::UntrustedRepo` at ~12 GDD sites), gix isolation (`git.rs:186 Options::isolated().filter_config_section(...)`), the secrets refusal (names-only, CI lock header "NEVER #[ignore]"), ONE production `impl Storage`, the fence, fail-loud `UnknownNodeType`, SEVEN invariants that really are seven, and §2.1's gate ordering (`main.rs:74-102`) verbatim. But **HYLLA.md was last edited 2026-09-03 and 675 commits have landed since — 143 touching `crates/`, 67 files, +14,105/−1,258 lines** — and the file has no mechanism to notice: the *only* machine check over §10 is `doc-counts`, which checks the crate-key *set*, never a single `file:line`, and which is red right now for the one thing it does check. The result is that ~44 of ~149 sampled claims point a reader at wrong or impossible bytes (several cite lines past EOF, several cite the wrong crate), and four claims would send an agent to do work that is already done or skip work that is not: an agent reading "TWO PATHS REMAIN UNCONFIRMED" would re-litigate two fixes that landed on 09-01 and 09-04; one reading "Ingest REFUSES on stranded working rows … NO auto-clean" would trust a refusal that does not exist over a `DELETE` that runs on every ingest; one reading "`snapshot_start`/`snapshot_end`" would grep for a spelling with **zero occurrences in the entire tree**; and one reading "`agent_routes` has ZERO bytes anywhere" would rebuild a shipped 29.4K module with a live HTTP endpoint. The file's own precedence rule is the right lens on this: it declares itself a *summary* of the ratification record and says a narrower summary is "a DEFECT HERE, never a repeal" — the audit confirms that framing empirically. **Treat §1 as normative intent and §10 as a crate index; re-derive every coordinate before acting, exactly as §12 already instructs — and note that §12's instruction is currently the single most load-bearing sentence in the document.**
