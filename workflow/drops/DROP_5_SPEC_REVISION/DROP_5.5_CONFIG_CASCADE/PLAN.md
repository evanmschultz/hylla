# DROP_5.5 — Config cascade + MCP config surface

**State:** building (plan accepted 2026-05-14 after plan-QA R5 both pass)
**Blocked by:** 5.4 (closed 2026-05-14 — `file_write_mode` semantics live in §1.1.3 / §3.1.3; 5.5 commits cascade storage for tuple knobs)
**Paths (expected):** `SPEC.md` + `POLYGLOT_GDD_DESIGN_NOTES.md` (worktree root; markdown-only amendments; R3 adds POLYGLOT cross-drop edits)
**Packages (expected):** — (no Go code)
**PLAN.md ref:** `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` → 5.5 row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-14
**Closed:** —

## Scope

Amend `SPEC.md` to land:

- **NEW §3.1.X "Configuration cascade"** — 7-layer L0 compile-time → L6 per-spawn-ephemeral; most-specific wins; TOML-canonical + DGraph-mirror with `version_start/version_end`.
- **NEW §1.1.15** hard invariant — config canonical TOML + git-trackable; DGraph mirror read-only-queryable; SQLite explicitly NOT used (already §1.1.13, but config-specifically restated as an invariant).
- **NEW §5.X MCP config surface** — `hylla.config.show` + `hylla.config.reload` + `shadow.config.isolate`; NO `hylla.config.set` in MVP; future L4.5 runtime-overrides + validation surface scoped as forward-pointer.
- **§3.1.6 graph-registry** confirm `[graphs.<key>]` sections are L3 home (cascade layer pinning).

Source-of-truth inputs:

- `POLYGLOT_GDD_DESIGN_NOTES.md` **Part XIV** — canonical design content for config cascade + MCP config surface.
- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` — 5.5 owns L0-L6 cascade + MCP config surface + §1.1.15 invariant. Cross-cuts: 5.4's `file_write_mode` semantics anchor here; 5.7's concurrency tuple sub-axis (`concurrency_max` only — `dispatch_priority` and `tenant_id` REMOVED per dev decision 2026-05-14) stores here; `models.<algo_id>` keypath family declared here per OWNERSHIP_CONTRACT row 77. No per-tenant scoping in Hylla MVP.
- `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` — DROP_5 container §1.1.X slot table (§1.1.15 reserved for 5.5).

After 5.5, SPEC has formal 7-layer config cascade + canonical-TOML invariant + MCP config surface + `models.<algo_id>` storage commitment + tuple knob storage for 5.4/5.7 additions.

## Planner

Single droplet decomposition, matching 5.1.1/5.2.1/5.3.1/5.7.1/5.4.1 precedent. One builder round touches SPEC.md + POLYGLOT_GDD_DESIGN_NOTES.md at multiple insertion/amendment points. R2 absorbs: CE1 (DROP-ID leak → generic forward-pointer), CE2 (sentinel §14.36 count 1→2), CE3 (§6.11.2 stale bracket → 5th site), mental-model shift to tool-keyed cascade namespace per OWNERSHIP_CONTRACT §6.5. R3 absorbs: comprehensive multi-tenant rip-out across SPEC.md + POLYGLOT + OWNERSHIP_CONTRACT (per dev decision 2026-05-14). Builder executes R3 EDIT MANIFEST (in this PLAN.md Notes section) as Phase 4 action items 6-onwards, after the original 5 SPEC.md insertions.

### Droplet 5.5.1 — SPEC.md amendments: config cascade + §1.1.15 + §5.11 + §3.1.6 confirmation + §6.11.2 bracket closure

| Field | Value |
|---|---|
| State | done |
| Paths | `SPEC.md` + `POLYGLOT_GDD_DESIGN_NOTES.md` (R3 rip-out; both markdown-only) |
| Packages | — (markdown only) |
| Blocked by | — (sole droplet) |

**Builder action sequence (5 insertions/amendments, in order):**

1. **Append §3.1.6 confirmation** — append one sentence to the existing §3.1.6 bullet confirming `[graphs.<key>]` sections are the L3 cascade layer home. Text from SKETCH §4.2.
2. **Insert §3.1.15 new section** — after §3.1.14 bullet, insert `### §3.1.15 Configuration cascade (7-layer, L0-L6)` with the full 7-layer table, bootstrap discipline, `models.<algo_id>` keypath family, DGraph mirror, time-travel, validation forward-pointer, concrete example, and the tool-keyed cascade namespace sub-section. Text from SKETCH §3.2. NOTE: the "Per-tenant config isolation" sub-section that was present in SKETCH R2 is REMOVED — it does not appear in the SKETCH R3 §3.2 verbatim text and MUST NOT appear in SPEC.
3. **Insert §1.1.15 new bullet** — between §1.1.14 and §1.1.16 bullets. Config git-trackable + TOML-canonical + DGraph-mirror-read-only + SQLite-not-used-for-config invariant. Text from SKETCH §5.2.
4. **Insert §5.11 new section** — after §5.10, before the `---` separator. `hylla.config.show` + `hylla.config.reload` + `shadow.config.isolate`; NO `hylla.config.set`; future L4.5 + validation forward-pointer. Text from SKETCH §6.2.
5. **Update §6.11.2 style-lint bullet** — replace the stale "exact keypath TBD by 5.5" bracket with the tool-keyed keypath reference. Replacement text from SKETCH §5.5_5th.2. All other §6.11.2 content (parse-error detection, §6.11.3 responsibility table) is untouched.

**Acceptance criteria:**
- All §14.1-§14.44 sentinels in SKETCH.md §8 pass (R3 adds §14.44 zero-residue multi-tenant sweep).
- §3.1.15 section exists with all 7 layers named (L0-L6), precedence rule stated, `models.<algo_id>` keypath family declared, cascade resolution + DGraph mirror writes cross-ref §1.1.17/§7, and tool-keyed cascade namespace sub-section naming `[tools.<category>.<tool-name>]` + `[graphs.<key>.tools.<category>.<tool-name>]` keypath family.
- §1.1.15 bullet exists between §1.1.14 and §1.1.16 with git-trackable + TOML-canonical + no-SQLite-for-config invariant text.
- §5.11 section exists with `hylla.config.show` + `hylla.config.reload` + `shadow.config.isolate` — all three tool dispatch paths cross-ref §1.1.17/§7. No `hylla.config.set`.
- §3.1.6 bullet has L3 cascade home sentence appended.
- §6.11.2 style-lint bullet references `[tools.lint.<tool-name>]` and `[graphs.<key>.tools.lint.<tool-name>]`; no "exact keypath TBD by 5.5" stale text remains.
- No `<language>` axis appears in any cascade keypath in the new SPEC text (sentinel §14.43 passes).
- No existing SPEC.md section renumbered or accidentally deleted.
- `mage check` from `next/` exits 0.

**SKETCH:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.5_CONFIG_CASCADE/SKETCH.md`

## Notes

- Part XIV of `POLYGLOT_GDD_DESIGN_NOTES.md` is the canonical content source; SKETCH §3-§6 + §5.5_5th reproduce the required verbatim SPEC text.
- §3.1.15 uses a `###` header (not a bullet) because it has multi-part table content, matching the §3.1.3 structural precedent.
- Next free slots confirmed by reading SPEC.md directly: §1.1.15 (gap between §1.1.14 line 39 and §1.1.16 line 40), §3.1.15 (after §3.1.14 last bullet), §5.11 (after §5.10 last section).
- Open questions (§9 in SKETCH): §9.1 per-tenant server-wide goroutine cap keypath is MOOT — removed by dev decision 2026-05-14 (no multi-tenant). §9.2 style-lint keypath RESOLVED in R2 via §5.5_5th. No open questions remain.
- R2 adds: tool-keyed cascade namespace sub-section in §3.1.15 verbatim; LOCK §14.11; sentinels §14.40-§14.43; SKETCH §5.5_5th (5th insertion site); broad-sweep of all `<language>` axis keypaths cleared.
- R3 adds: comprehensive multi-tenant rip-out; OWNERSHIP_CONTRACT edited pre-Phase-4 by planner; SKETCH §3.2 "Per-tenant config isolation" sub-section removed; SKETCH §9.1 resolved-moot; LOCK §14.12 (no multi-tenant primitives); sentinel §14.44 (zero-residue sweep). R3 EDIT MANIFEST below governs Phase 4 builder cross-drop edits to SPEC.md + POLYGLOT_GDD_DESIGN_NOTES.md.

### R3 EDIT MANIFEST — Phase 4 builder targets

Builder executes these edits after the original 5 SPEC.md insertions (items 1-5 in the action sequence above). All SPEC.md edits are surgical in-place replacements; no renumbering of §7 sub-sections (§7.4 slot is REPLACED in place, not removed). Verify §14.44 sentinel passes at the end.

#### SPEC.md edits

**Edit S1 — §1.1.17 invariant — strip "multi-tenant dispatch" from enumeration (line 41)**

Find in §1.1.17 body:
```
Structural ingestion (parsing, AST extraction, graph building), LLM enrichment (concept extraction, summarization, embedding), DB reads, DB writes, doc/paper enrichment, multi-tenant dispatch, and consumer-tuple-spawned operations all run concurrently
```
Replace with:
```
Structural ingestion (parsing, AST extraction, graph building), LLM enrichment (concept extraction, summarization, embedding), DB reads, DB writes, doc/paper enrichment, multi-graph/multi-artifact concurrent dispatch, and consumer-tuple-spawned operations all run concurrently
```

**Edit S2 — §3.1.3 table — REMOVE `scope_binding.tenant_id` row (line 243)**

Remove entire row:
```
| `scope_binding` | `scope_binding.tenant_id` | str | unset | Multi-tenant isolation key. Required when Hylla runs in remote service mode; unset = single-tenant CLI mode. See §7.4. |
```
No replacement — the row is deleted. The table continues with the `capability_tier` rows.

**Edit S3 — §3.1.3 table — REMOVE `capability_tier.dispatch_priority` row (line 253)**

Remove entire row:
```
| `capability_tier` | `capability_tier.dispatch_priority` | int (1–100) | 50 | Weighted-round-robin scheduling weight in multi-tenant mode. Higher = more frequent dispatch turns. CLI mode (single-tenant, `tenant_id` unset): irrelevant but accepted. See §7.4. |
```
No replacement — the row is deleted.

**Edit S4 — §7 section opener — strip "multi-tenant scoping" from operation paths list (line 1128)**

Find:
```
Per OWNERSHIP_CONTRACT.md §6, any subsequent SPEC text describing reads, writes, LLM dispatch, structural parsing, LSP queries, cascade walking, ingestion pipeline dispatch, doc/paper/non-code enrichment dispatch, algorithm registry invocations, shadow create/merge/delete, or multi-tenant scoping MUST include a `§-anchor` cross-reference to §1.1.17 or §7.
```
Replace with:
```
Per OWNERSHIP_CONTRACT.md §6, any subsequent SPEC text describing reads, writes, LLM dispatch, structural parsing, LSP queries, cascade walking, ingestion pipeline dispatch, doc/paper/non-code enrichment dispatch, algorithm registry invocations, shadow create/merge/delete, or multi-graph/multi-artifact concurrent dispatch MUST include a `§-anchor` cross-reference to §1.1.17 or §7.
```

**Edit S5 — §7.2 — REMOVE "Per-tenant cap (multi-tenant mode)" sub-section (lines 1156-1158)**

Find and remove:
```
**Per-tenant cap (multi-tenant mode):**

- Per-tenant goroutine slot count is set via the config cascade (§3.1.X); one tenant cannot starve the pool. Default 4 workers per tenant; config-cascade-owned (exact storage in a future config-cascade SPEC-revision drop).
```
No replacement — section is deleted. §7.2 proceeds from "Per-algo cap:" directly.

**Edit S6 — §7.3 — reframe "per-tenant LLM-call quota" (line 1183)**

Find:
```
**Cost model:** DM-LLM dispatch counts against the per-tenant LLM-call quota. DM-LLM uses the model bound to algorithm-registry entry `dm_llm` per §4.3; configuration cascade per §3.1.X resolves the model identifier via `models.dm_llm` (§7.7). No provider-coupled tier names in SPEC — model binding lives in the cascade.
```
Replace with:
```
**Cost model:** DM-LLM dispatch counts against the global LLM-call rate limit (process-level; configurable per §7.2 per-algo cap). DM-LLM uses the model bound to algorithm-registry entry `dm_llm` per §4.3; configuration cascade per §3.1.15 resolves the model identifier via `models.dm_llm` (§7.7). No provider-coupled tier names in SPEC — model binding lives in the cascade.
```

**Edit S7 — §7.4 — REPLACE entire sub-section in place**

Replace everything between `### §7.4 Multi-tenant dispatch model` and the start of `### §7.5 DB concurrency contract` with:

```
### §7.4 Concurrent multi-graph + multi-artifact dispatch

**Graph identity**: graphs are organized by predicate-field discriminator on nodes (existing 5.2 `[graphs.<key>]` config + `core.GraphConfig` pattern + `graph_key` node-level field). Hylla is single-DB; "graphs" partition data within the single DGraph instance, NOT across namespaces. Multi-tenant namespace separation (DGraph Enterprise feature) is NOT used.

**Artifact identity**: per-artifact via existing `artifact_ref` (§6.9 ID-gen) + `scope_binding.artifact_allow` (§3.1.3).

**Concurrent ingestion across graphs/artifacts**: each graph or artifact runs its own ready queue; shared worker pool sized per §7.2. Concurrent ingestion runs per §1.1.17 and §7.

**Concurrent reads across graphs/artifacts**: per-query goroutines pull from a shared DB connection pool; concurrent read+write per §7.5 contract. Concurrent reads run per §1.1.17 and §7.

**Multi-form version pinning compatibility**: per-spawn `scope_binding.version_pin` / `version_range` (§3.1.3) interacts with concurrent multi-artifact ingestion — each artifact's version is resolved independently and concurrently against the storage backend. Cross-artifact concept-edge resolution (§4.10; deep semantics in a future algo-registry SPEC-revision drop) traverses concurrently across listed artifacts. No schema change needed — the `artifact_allow.*version_pin` opaque-string shape already supports it.

**Falsifiable**: a Hylla rebuild that requires per-namespace data separation (DGraph Enterprise multi-tenancy) for routine multi-graph operation; OR a Hylla rebuild that ships a `tenant_id` per-spawn axis as part of MVP.
```

**Edit S8 — §7.5 — strip "large pool per tenant" from DGraph adapter note (line 1218)**

Find:
```
The DGraph adapter (DROP_11) is the canonical StoragePort impl. Its connection pool is sized configurable per environment: CLI mode (small pool, ~10); remote service mode (large pool per tenant).
```
Replace with:
```
The DGraph adapter (DROP_11) is the canonical StoragePort impl. Its connection pool is sized configurable per environment: CLI mode (small pool, ~10); remote service mode (large pool for concurrent multi-graph multi-user access).
```

**Edit S9 — §7.7 forward pointer — update "(§3.1.X)" references now resolved**

Find in §7.7:
```
- Each algorithm `<algo_id>` in the registry (e.g. `dm_llm`, `concept_extraction`, `summarization`) MAY have a corresponding `models.<algo_id>` key in the config cascade (§3.1.X).
```
Replace with:
```
- Each algorithm `<algo_id>` in the registry (e.g. `dm_llm`, `concept_extraction`, `summarization`) MAY have a corresponding `models.<algo_id>` key in the config cascade (§3.1.15).
```

Also find:
```
- The `models.<algo_id>` cascade keypath FAMILY is owned by the config cascade layer (a future config-cascade SPEC-revision drop specifies storage).
```
Replace with:
```
- The `models.<algo_id>` cascade keypath FAMILY is owned by the config cascade layer (§3.1.15; storage specified by this drop).
```

#### POLYGLOT_GDD_DESIGN_NOTES.md edits

**Edit P1 — Part XVII title — remove "multi-tenant dispatch" from section title (line 1209)**

Find:
```
## Part XVII — Concurrent-by-construction invariant + execution model + multi-tenant dispatch (DROP_5.7)
```
Replace with:
```
## Part XVII — Concurrent-by-construction invariant + execution model + multi-graph/multi-artifact dispatch (DROP_5.7; multi-tenant primitives REMOVED per dev decision 2026-05-14)
```

**Edit P2 — §XVII.1 invariant text — strip "multi-tenant dispatch" from enumeration (line 1223)**

Find in the quoted invariant text inside §XVII.1:
```
Structural ingestion (parsing, AST extraction, graph building), LLM enrichment (concept extraction, summarization, embedding), DB reads, DB writes, doc/paper enrichment, multi-tenant dispatch, and consumer-tuple-spawned operations all run concurrently
```
Replace with:
```
Structural ingestion (parsing, AST extraction, graph building), LLM enrichment (concept extraction, summarization, embedding), DB reads, DB writes, doc/paper enrichment, multi-graph/multi-artifact concurrent dispatch, and consumer-tuple-spawned operations all run concurrently
```

**Edit P3 — §XVII.2.2 "Per-tenant cap" — remove multi-tenant goroutine cap bullet (line 1245)**

Find:
```
- **Per-tenant cap** (multi-tenant mode): per-tenant goroutine slot count from L_3 / L_4 config. One tenant cannot starve the pool.
```
Replace with:
```
- **Per-algo cap** (note: no per-tenant cap exists in MVP — multi-tenant dispatch is NOT in Hylla; see dev decision 2026-05-14 and §XIV.12 LOCK): some algorithms are CPU-bound (embeddings, tree-walks); others are LLM-call-bound (summarization, concept-extraction). Per-algo concurrency cap prevents LLM-call flood from saturating outbound rate limits. Default values + override via algo registry config (5.6 + 5.5).
```
Note: "Per-algo cap" was already a separate bullet; the per-tenant bullet is the one being REMOVED. The replacement is the deletion of the per-tenant bullet only — keep the per-algo bullet as-is.

Simpler: remove ONLY the per-tenant bullet line:
```
- **Per-tenant cap** (multi-tenant mode): per-tenant goroutine slot count from L_3 / L_4 config. One tenant cannot starve the pool.
```
(no replacement text — delete the bullet)

**Edit P4 — §XVII.2.3 DM-LLM cost model — strip "per-tenant LLM-call quota" (line 1256)**

Find:
```
- **Cost model**: DM-LLM dispatch counts against the per-tenant LLM-call quota. DM-LLM uses the model bound to algorithm-registry entry `dm-llm` per §4.3; configuration cascade per §3.1.X resolves the model identifier. No provider-coupled tier names in SPEC — model binding lives in the cascade.
```
Replace with:
```
- **Cost model**: DM-LLM dispatch counts against the global LLM-call rate limit (process-level; configurable per per-algo cap in §XVII.2.2). DM-LLM uses the model bound to algorithm-registry entry `dm-llm` per §4.3; configuration cascade per §3.1.15 resolves the model identifier. No provider-coupled tier names in SPEC — model binding lives in the cascade.
```

**Edit P5 — §XVII.2.4 "Multi-tenant dispatch model" — REPLACE entire sub-section (lines 1260-1272)**

Replace from `#### XVII.2.4 — Multi-tenant dispatch model` through the end of the sub-section (up to `#### XVII.2.5`) with:

```
#### XVII.2.4 — Concurrent multi-graph + multi-artifact dispatch (multi-tenant primitives REMOVED; former model retired per dev decision 2026-05-14)

Single-DB model. Hylla uses one DGraph instance. "Graphs" partition data via predicate-field discriminator (`graph_key` on nodes; `[graphs.<key>]` config sections per §XIV.1 L3). DGraph namespace separation NOT used; `scope_binding.tenant_id` REMOVED; per-tenant goroutine quota REMOVED.

- **Graph identity**: predicate-field discriminator on nodes (existing 5.2 `core.GraphConfig` pattern + `graph_key` node-level field).
- **Artifact identity**: per-artifact via `artifact_ref` + `scope_binding.artifact_allow`.
- **Concurrent ingestion across graphs/artifacts**: each graph or artifact runs its own ready queue; shared worker pool from XVII.2.2. Dispatch fairness: process-level round-robin without per-tenant weighting (`dispatch_priority` removed — YAGNI).
- **Concurrent reads across graphs/artifacts**: per-query goroutines pull from a shared DB connection pool. DGraph adapter (DROP_11) MUST support concurrent read AND write per §1.1.17 (d).
- **Falsifiable**: a Hylla rebuild that ships `tenant_id` per-spawn axis, OR uses DGraph Enterprise namespace isolation for routine multi-graph operation.

OSS-first: open data shared via single Hylla instance, OR consumers self-host. Closed-source teams self-host their own Hylla instance — isolation is at the instance level, not within an instance.
```

**Edit P6 — §XVII.2.5 — strip "large pool per tenant" (line 1280)**

Find:
```
- DGraph adapter (DROP_11) is the canonical StoragePort impl; its connection pool is sized configurable per environment (CLI: small pool, ~10; remote service: large pool per tenant).
```
Replace with:
```
- DGraph adapter (DROP_11) is the canonical StoragePort impl; its connection pool is sized configurable per environment (CLI: small pool, ~10; remote service: large pool for concurrent multi-graph multi-user access).
```

**Edit P7 — §XVII.3 tuple sub-axis table — REMOVE dispatch_priority and tenant_id rows (lines 1291-1292)**

Current table has 3 rows. Remove the two rows for `dispatch_priority` and `tenant_id`:
```
| `capability_tier.dispatch_priority` | int (1-100) | 50 | Weighted-round-robin scheduling weight in multi-tenant mode. Higher = more frequent dispatch turns. CLI mode (single-tenant): irrelevant. |
| `scope_binding.tenant_id` | str | unset (single-tenant) | Multi-tenant isolation key. Required when Hylla is running in remote service mode; unset means single-tenant CLI mode. |
```
Keep only the `concurrency_max` row. Update the section intro to match: replace "Three new sub-axes added" with "One new sub-axis added":

Find:
```
Three new sub-axes added to the §3.1.3 tuple registry (5.2 graduated the registry to open; 5.7 ADDS rows per §3.3's open-additionality):
```
Replace with:
```
One new sub-axis added to the §3.1.3 tuple registry (5.2 graduated the registry to open; 5.7 ADDS rows per §3.3's open-additionality; `dispatch_priority` and `tenant_id` removed per dev decision 2026-05-14 — no multi-tenant in Hylla MVP):
```

**Edit P8 — §XVII.4 — reframe "XVII.2.4's multi-tenant model" + "a single tenant's query" (line 1298)**

Find:
```
5.2 landed `scope_binding.artifact_allow` (list) + `version_pin` (map artifact_ref → opaque version-string) + `version_range` (optional map). XVII.2.4's multi-tenant model interacts with these: a single tenant's query can span multiple artifacts (`artifact_allow=[hylla@HEAD, tillsyn@v2.1, paper-corpus@2026-01]`); the concurrent-ingestion model means each artifact's version-pin is resolved independently and concurrently against the storage backend. Cross-artifact concept-edge resolution (5.6's concept canonical-ID) traverses concurrently across listed artifacts.
```
Replace with:
```
5.2 landed `scope_binding.artifact_allow` (list) + `version_pin` (map artifact_ref → opaque version-string) + `version_range` (optional map). XVII.2.4's concurrent multi-graph/multi-artifact model interacts with these: a single spawn's query can span multiple artifacts (`artifact_allow=[hylla@HEAD, tillsyn@v2.1, paper-corpus@2026-01]`); the concurrent-ingestion model means each artifact's version-pin is resolved independently and concurrently against the storage backend. Cross-artifact concept-edge resolution (5.6's concept canonical-ID) traverses concurrently across listed artifacts.
```

**Edit P9 — §X.2 shadow section — strip "multi-tenant pattern" from DGraph 25 justification (line 636)**

Find:
```
- DGraph 25 designed for this multi-tenant pattern.
```
Replace with:
```
- DGraph 25 designed for this predicate-namespace pattern.
```

**Edit P10 — §XVII.7 rationale — strip "multi-tenant" from the pure-pepper rationale (line 1312 area)**

Find:
```
- **Pure-pepper** (concurrency in every sub-drop without canonical invariant) — rejected because no canonical source means drift-prone definitions, no single falsifiability clause, awkward distribution of cross-cutting concepts (decision-maker LLM, multi-tenant, DB concurrency don't naturally distribute).
```
Replace with:
```
- **Pure-pepper** (concurrency in every sub-drop without canonical invariant) — rejected because no canonical source means drift-prone definitions, no single falsifiability clause, awkward distribution of cross-cutting concepts (decision-maker LLM, multi-graph dispatch, DB concurrency don't naturally distribute).
```

#### Post-edit verification (builder runs in order)

1. Run sentinel §14.44 (R4-rewritten — narrow scope + negation-context exclusion): `git grep -iE 'multi.tenant|tenant_id|\[tenants\.|per.tenant|tenant.isolation|tenant.scoping|tenant.quota|\btenant\b' SPEC.md POLYGLOT_GDD_DESIGN_NOTES.md | grep -ivE 'NOT used|does NOT (exist|use)|REMOVED|removed (per|by|in)|Falsifiable.*tenant|Multi-tenant.*NOT|namespace separation.*NOT|\bsingle.tenant\b|namespace 0|guest namespace|no multi.tenant|NO multi.tenant'` — MUST produce empty output. Coordination docs (OWNERSHIP_CONTRACT.md / SKETCH.md / PLAN.md) are out of sentinel scope per R4 dev decision; negation-context lines (REMOVED, NOT used, Falsifiable-tenant clauses) are excluded as load-bearing rule-statement preservations.
2. Run existing sentinels §14.1-§14.43 (from SKETCH §8).
3. `mage check` from `next/` exits 0.
