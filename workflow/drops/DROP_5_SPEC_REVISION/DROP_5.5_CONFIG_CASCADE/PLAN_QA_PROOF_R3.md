# DROP_5.5 — Plan-QA PROOF review (Round 3)

**Verdict:** fail

R3 absorption is materially correct on the substantive content (OWNERSHIP_CONTRACT 5 edits clean; SKETCH §3.2 per-tenant sub-section removed; §9.1 moot; LOCK §14.12 well-formed; R3 EDIT MANIFEST S1-S9 + P1-P10 line numbers and `before`-text all match the actual source files exactly; §7.4 replacement preserves concurrent-multi-graph + multi-form-version-pin without smuggling multi-tenant primitives). One critical flaw blocks PASS: **sentinel §14.44 is structurally unsatisfiable as written** — its regex `\btenant\b|multi.tenant|tenant_id|per.tenant|tenant.isolation|tenant.scoping|tenant.quota|\[tenants\.` matches the load-bearing rule-statement negations (`no multi-tenant`, `single-tenant`, `scope_binding.tenant_id were removed`, `Falsifiable: a Hylla rebuild that ships \`tenant_id\``) that the R3 rip-out PRESERVES by design across all five files in the sentinel's scope, including the SKETCH and OWNERSHIP_CONTRACT rule-statements R3 itself authored AND the manifest `before`-text quoted verbatim in PLAN.md. After a clean Phase 4 build executes the manifest perfectly, the sentinel cannot return 0. The sentinel needs either scope reduction (drop SKETCH.md + PLAN.md), a positive-use-vs-rule-statement classifier (manual builder-cert step), or regex refinement (e.g. `[Tt]enant_id\s+\|`, `multi.tenant\s+mode`, `\[tenants\.<` matched as concrete primitives — not as the bare negation token). PLAN.md line 324 currently spells the gate "MUST return 0" — that bar is unreachable.

Two additional findings: SKETCH §2.6 line 31 retains stale positive-list inclusion `multi-tenant scoping` in the OWNERSHIP_CONTRACT §6 operation-paths summary (small micro-edit fix); §14 namespace collision between §10 LOCKs (§14.1-§14.12) and §8 sentinels (§14.1-§14.44) is pre-existing R2 inheritance but R3's added LOCK §14.12 sits squarely inside the colliding range — flag as advisory for a future SKETCH rename pass.

---

## 1. OWNERSHIP_CONTRACT.md 5 edits

| Edit | Spawn-prompt cite | Read evidence | Verdict |
|---|---|---|---|
| Row 34 reframed to "Concurrent multi-graph + multi-artifact dispatch model"; NO multi-tenant | OWNERSHIP_CONTRACT.md:34 | Read confirms: `Concurrent multi-graph + multi-artifact dispatch model (§7.4 sub-section NEW) ¦ **5.7** ¦ 5.5 (config cascade multi-graph separation; graph identity via predicate-field discriminator), 5.6 (algo registry per-artifact scoping)` — no `tenant` token in row | pass |
| Row 36 only has `concurrency_max`; `dispatch_priority` + `tenant_id` removed | OWNERSHIP_CONTRACT.md:36 | Read confirms: `Tuple sub-axis additions: \`capability_tier.concurrency_max\` (per-spawn worker pool cap) ¦ **5.7** ¦ 5.5 (config layer storage for this knob), 5.6 (algo dispatch consults per-spawn limits)` — only `concurrency_max` named | pass |
| §6 operation-paths list (~line 144) no longer has "Multi-tenant scoping" | OWNERSHIP_CONTRACT.md:144 | Read confirms: `- Multi-graph / multi-artifact concurrent dispatch (graph identity via predicate-field discriminator; concurrent ingestion and reads across graphs and artifacts per §7.4).` — the replacement bullet for the old multi-tenant entry; no remaining multi-tenant scoping in the bullet enumeration above (lines 134-144) | pass |
| 5.7 SKETCH directive (line 152) reflects removal | OWNERSHIP_CONTRACT.md:152 | Read confirms: `\`capability_tier.dispatch_priority\` and \`scope_binding.tenant_id\` were removed — NO multi-tenant in Hylla, per dev decision 2026-05-14` — the directive carries the explicit removal note | pass |
| §7 DQL discipline no longer has "Per-tenant DB context" | OWNERSHIP_CONTRACT.md:193 | Read confirms: `- **Remote-service connection pooling** — Hylla remote-service mode requires appropriately-sized connection pools for concurrent multi-graph multi-user access; pool size is configurable per §7.2 and §7.5.` — reframed to multi-user, no per-tenant framing | pass |

All 5 OWNERSHIP_CONTRACT edits are present and correctly framed. Rule-statement-form `tenant` mentions remain at line 152 (the directive's removal note) — that is the intended shape.

## 2. SKETCH R3 deltas

| Item | Read evidence | Verdict |
|---|---|---|
| Header `Status: R3` with rip-out summary | SKETCH.md:3 — `**Status:** R3 — Comprehensive multi-tenant rip-out per dev decision 2026-05-14 (NO multi-tenant in Hylla; single-DB single-tenant by definition; graphs separated by predicate-field discriminator, not namespace isolation)...` | pass |
| §3.2 "Per-tenant config isolation" sub-section GONE | SKETCH.md:49-109 §3.1.15 verbatim text scanned: 7-layer table + bootstrap discipline + models.<algo_id> family + DGraph mirror + time-travel + validation + concrete example + tool-keyed cascade namespace. NO "Per-tenant config isolation" sub-section present | pass |
| §9.1 marked MOOT | SKETCH.md:296 — `**§9.1 Per-tenant server-wide goroutine cap keypath.** MOOT — removed by dev decision 2026-05-14 (no multi-tenant in Hylla). §3.1.15 no longer includes "per-tenant goroutine slot count is cascade-owned"; that sub-section has been removed from §3.2. The per-spawn \`capability_tier.concurrency_max\` remains as the worker-pool size cap (process-level, not per-tenant). No future drop needed for tenant keypath.` | pass |
| LOCK §14.12 present + well-formed | SKETCH.md:316 — `**§14.12** LOCK: NO multi-tenant primitives in Hylla MVP — single-tenant single-DB model. Hylla is single-DB; "graphs" partition data within the single DGraph instance via predicate-field discriminator, NOT across DGraph namespaces (DGraph Enterprise multi-tenancy feature is NOT used). \`scope_binding.tenant_id\` does NOT exist in the tuple sub-axis registry. \`capability_tier.dispatch_priority\` does NOT exist in the tuple sub-axis registry. \`[tenants.<tenant_id>]\` TOML table family does NOT exist in the cascade. Any config keypath containing "tenant" is a bug. Future multi-tenant capability would require a separate post-MVP design decision. OSS-first paradigm: open data shared via single Hylla instance, OR consumers self-host their own Hylla instance — isolation is at the instance level, not within an instance. Per dev decision 2026-05-14.` Rule prohibits all four multi-tenant primitives concretely (`tenant_id` axis, `dispatch_priority` axis, `[tenants.<id>]` TOML table, any keypath containing "tenant"). | pass |
| Sentinel §14.44 grammar covers the stated forms | SKETCH.md:268 — regex `multi.tenant\|tenant_id\|\[tenants\.\|per.tenant\|tenant.isolation\|tenant.scoping\|tenant.quota\|\btenant\b` covers compound forms + bare token. Grammar IS well-formed (no syntax errors). | pass (grammar) / fail (satisfiability — see §6 below) |
| R2 absorptions intact: CE1 verbatim cleanup | SKETCH.md:5 — DROP-ID `5.5` mentioned only in the source-contracts cite, not in SPEC-bound text generated by §3.2 / §5.2 / §6.2 / §5.5_5th.2. Generic forward-pointer present. | pass |
| R2 absorption: CE2 sentinel miscalibration | SKETCH.md:248 — §14.36 sentinel "returns exactly 2 matches" + explanation of allowed occurrences. | pass |
| R2 absorption: CE3 5th insertion site §6.11.2 | SKETCH.md:272-290 §5.5_5th + replacement text at line 282; PLAN.md action sequence step 5 references §5.5_5th.2. | pass |
| R2 absorption: tool-keyed shift LOCK §14.11 | SKETCH.md:315 — LOCK §14.11 present + well-formed. | pass |
| R2 absorption: sentinels §14.40-§14.43 | SKETCH.md:258-264 — all four sentinels present + well-formed. | pass |

## 3. PLAN.md R3 EDIT MANIFEST line-number + before-text verification

Each manifest entry verified by Read against the actual source file at the cited line:

### SPEC.md edits

| Edit | Anchor | Manifest line | Source verified | Verdict |
|---|---|---|---|---|
| S1 — strip "multi-tenant dispatch" from §1.1.17 enumeration | SPEC.md:41 | PLAN.md:79-88 | Line 41 contains `multi-tenant dispatch, and consumer-tuple-spawned operations all run concurrently subject to explicit dependency constraints` — exact match to before-text | pass |
| S2 — remove `scope_binding.tenant_id` row | SPEC.md:243 | PLAN.md:90-96 | Line 243 = `\| \`scope_binding\` \| \`scope_binding.tenant_id\` \| str \| unset \| Multi-tenant isolation key. Required when Hylla runs in remote service mode; unset = single-tenant CLI mode. See §7.4. \|` — exact match | pass |
| S3 — remove `capability_tier.dispatch_priority` row | SPEC.md:253 | PLAN.md:98-104 | Line 253 = `\| \`capability_tier\` \| \`capability_tier.dispatch_priority\` \| int (1–100) \| 50 \| Weighted-round-robin scheduling weight in multi-tenant mode. Higher = more frequent dispatch turns. CLI mode (single-tenant, \`tenant_id\` unset): irrelevant but accepted. See §7.4. \|` — exact match | pass |
| S4 — strip "multi-tenant scoping" from §7 opener | SPEC.md:1128 | PLAN.md:106-115 | Line 1128 contains `..., shadow create/merge/delete, or multi-tenant scoping MUST include a \`§-anchor\` cross-reference to §1.1.17 or §7.` — exact match | pass |
| S5 — remove §7.2 "Per-tenant cap" sub-section | SPEC.md:1156-1158 | PLAN.md:117-125 | Line 1156 = `**Per-tenant cap (multi-tenant mode):**` and line 1158 = `- Per-tenant goroutine slot count is set via the config cascade (§3.1.X); one tenant cannot starve the pool. Default 4 workers per tenant; config-cascade-owned (exact storage in a future config-cascade SPEC-revision drop).` — exact match | pass |
| S6 — reframe §7.3 per-tenant LLM-call quota | SPEC.md:1183 | PLAN.md:127-136 | Line 1183 = `**Cost model:** DM-LLM dispatch counts against the per-tenant LLM-call quota. DM-LLM uses the model bound to algorithm-registry entry \`dm_llm\` per §4.3; configuration cascade per §3.1.X resolves the model identifier via \`models.dm_llm\` (§7.7). No provider-coupled tier names in SPEC — model binding lives in the cascade.` — exact match | pass |
| S7 — replace entire §7.4 in place | SPEC.md:1189-1207 | PLAN.md:138-156 | Line 1189 = `### §7.4 Multi-tenant dispatch model`; §7.4 spans lines 1189-1206; line 1208 = `### §7.5 DB concurrency contract` — the section bounds are exact. §7.4 anchor stays §7.4 (no renumber). Replacement text preserves single-DB graph-discriminator framing + concurrent ingestion across graphs/artifacts + concurrent reads across graphs/artifacts + multi-form version-pinning compatibility + falsifiability against tenant_id axis + DGraph Enterprise namespace; introduces no new multi-tenant primitives. | pass |
| S8 — strip "large pool per tenant" from DGraph adapter | SPEC.md:1218 | PLAN.md:158-167 | Line 1218 = `- The DGraph adapter (DROP_11) is the canonical StoragePort impl. Its connection pool is sized configurable per environment: CLI mode (small pool, ~10); remote service mode (large pool per tenant).` — exact match | pass |
| S9 — update §7.7 forward-pointer `§3.1.X` → `§3.1.15` | SPEC.md:1245, 1252 | PLAN.md:169-187 | Line 1245 = `- Each algorithm \`<algo_id>\` in the registry (e.g. \`dm_llm\`, \`concept_extraction\`, \`summarization\`) MAY have a corresponding \`models.<algo_id>\` key in the config cascade (§3.1.X).`; line 1252 = `- The \`models.<algo_id>\` cascade keypath FAMILY is owned by the config cascade layer (a future config-cascade SPEC-revision drop specifies storage).` — both exact matches | pass |

### POLYGLOT_GDD_DESIGN_NOTES.md edits

| Edit | Anchor | Manifest line | Source verified | Verdict |
|---|---|---|---|---|
| P1 — Part XVII title | POLYGLOT.md:1209 | PLAN.md:191-200 | Line 1209 = `## Part XVII — Concurrent-by-construction invariant + execution model + multi-tenant dispatch (DROP_5.7)` — exact match | pass |
| P2 — §XVII.1 invariant text | POLYGLOT.md:1223 | PLAN.md:202-211 | Line 1223 contains the same multi-tenant-dispatch invariant text as SPEC §1.1.17 line 41 — exact match | pass |
| P3 — §XVII.2.2 per-tenant cap bullet removal | POLYGLOT.md:1245 | PLAN.md:213-229 | Line 1245 = `- **Per-tenant cap** (multi-tenant mode): per-tenant goroutine slot count from L_3 / L_4 config. One tenant cannot starve the pool.` — exact match. Manifest provides two alternative forms (replace-with-per-algo-only OR delete-the-bullet); simpler form is the deletion. | pass |
| P4 — §XVII.2.3 DM-LLM cost model | POLYGLOT.md:1256 | PLAN.md:231-240 | Line 1256 = `- **Cost model**: DM-LLM dispatch counts against the per-tenant LLM-call quota. DM-LLM uses the model bound to algorithm-registry entry \`dm-llm\` per §4.3; configuration cascade per §3.1.X resolves the model identifier. No provider-coupled tier names in SPEC — model binding lives in the cascade.` — exact match | pass |
| P5 — §XVII.2.4 entire sub-section | POLYGLOT.md:1260-1272 | PLAN.md:242-258 | Line 1260 = `#### XVII.2.4 — Multi-tenant dispatch model`; §XVII.2.4 spans lines 1260-1272; line 1274 = `#### XVII.2.5 — DB concurrency contract` — bounds exact. Replacement text preserves graph-identity / artifact-identity / concurrent-ingestion / concurrent-reads / dispatch-fairness-without-priority / falsifiability + adds OSS-first framing. No new multi-tenant primitives. | pass |
| P6 — §XVII.2.5 pool per tenant | POLYGLOT.md:1280 | PLAN.md:260-269 | Line 1280 = `- DGraph adapter (DROP_11) is the canonical StoragePort impl; its connection pool is sized configurable per environment (CLI: small pool, ~10; remote service: large pool per tenant).` — exact match | pass |
| P7 — §XVII.3 tuple sub-axis table | POLYGLOT.md:1291-1292 | PLAN.md:271-287 | Line 1291 = `capability_tier.dispatch_priority` row; line 1292 = `scope_binding.tenant_id` row — exact match. The "Three new sub-axes added" intro is at line 1286 — manifest's "Three new → One new" intro edit also matches. | pass |
| P8 — §XVII.4 reframe | POLYGLOT.md:1298 | PLAN.md:289-298 | Line 1298 = `5.2 landed \`scope_binding.artifact_allow\` (list) + \`version_pin\` (map artifact_ref → opaque version-string) + \`version_range\` (optional map). XVII.2.4's multi-tenant model interacts with these: a single tenant's query can span multiple artifacts (\`artifact_allow=[hylla@HEAD, tillsyn@v2.1, paper-corpus@2026-01]\`); ...` — exact match | pass |
| P9 — §X.2 shadow section | POLYGLOT.md:636 | PLAN.md:300-309 | Line 636 = `- DGraph 25 designed for this multi-tenant pattern.` — exact match | pass |
| P10 — §XVII.7 rationale | POLYGLOT.md:1312 | PLAN.md:311-320 | Line 1312 = `- **Pure-pepper** (concurrency in every sub-drop without canonical invariant) — rejected because no canonical source means drift-prone definitions, no single falsifiability clause, awkward distribution of cross-cutting concepts (decision-maker LLM, multi-tenant, DB concurrency don't naturally distribute).` — exact match | pass |

All 19 EDIT MANIFEST entries (S1-S9 + P1-P10) have accurate line numbers and `before`-text matching the actual source files. §7 sub-section numbering stays stable (§7.4 in place; §7.5, §7.6, §7.7 untouched). §XVII sub-section numbering stays stable (§XVII.2.4 in place; §XVII.2.5, §XVII.3 untouched). `after` text never reintroduces multi-tenant primitives (no `tenant_id` axis declaration, no `[tenants.<id>]` TOML table, no per-tenant goroutine quota, no DGraph namespace separation as design).

## 4. §7.4 replacement quality

The S7 replacement (PLAN.md lines 142-156) is structurally sound:

- **Graph identity** — predicate-field discriminator on nodes (matches existing 5.2 `core.GraphConfig` + `graph_key` pattern). Anchored to "Hylla is single-DB" + "Multi-tenant namespace separation (DGraph Enterprise feature) is NOT used." — rule-statement closes the door on the namespace-isolation interpretation.
- **Artifact identity** — `artifact_ref` + `scope_binding.artifact_allow` cross-ref intact (§6.9 ID-gen + §3.1.3 axis).
- **Concurrent ingestion across graphs/artifacts** — ready-queue framing preserved; worker pool sized per §7.2.
- **Concurrent reads across graphs/artifacts** — connection-pool framing preserved; §7.5 cross-ref intact.
- **Multi-form version pinning compatibility** — fourth paragraph preserves the §3.1.3 `version_pin` / `version_range` interaction story and the §4.10 cross-artifact concept-edge resolution forward-pointer.
- **Falsifiability** — clause forbids "ships a `tenant_id` per-spawn axis" + "requires per-namespace data separation for routine multi-graph operation" — concrete + falsifiable.

No new multi-tenant primitives smuggled. §7.4 anchor stays §7.4 (PLAN.md line 75 explicitly notes "no renumbering of §7 sub-sections"). Downstream cross-refs to §7.4 (Hylla's own §3.1.3 row 251's `review_cadence` cross-ref; OWNERSHIP_CONTRACT row 34's `(§7.4 sub-section NEW)` cite) all remain anchor-valid.

Verdict: **acceptable**.

## 5. SKETCH §2.6 line 31 — stale reference

The spawn prompt flagged: SKETCH §2.6 line 31 reads `All operation paths covered (cascade walking, DGraph mirror reads/writes, MCP config dispatch, **multi-tenant scoping**, shadow config reads/writes).`

Re-read of SKETCH.md:31 confirms verbatim. Re-read of OWNERSHIP_CONTRACT.md:144 confirms the post-rip-out operation path bullet is `- Multi-graph / multi-artifact concurrent dispatch (graph identity via predicate-field discriminator; concurrent ingestion and reads across graphs and artifacts per §7.4).` — "multi-tenant scoping" is no longer an enumerated operation path in OWNERSHIP_CONTRACT §6.

SKETCH §2.6 is asserting (positively) that 5.5 covers all the operation paths in OWNERSHIP_CONTRACT §6 — its enumeration must mirror OWNERSHIP_CONTRACT §6's current set, not the pre-R3 set. **Stale; flag confirmed.**

Suggested micro-edit: SKETCH.md:31 replace `multi-tenant scoping` with `multi-graph/multi-artifact concurrent dispatch`.

This is a small fix but the assertion is load-bearing — SKETCH §2.6 is the explicit boundary-invariant declaring why no new OWNERSHIP_CONTRACT §6 row is needed. Leaving "multi-tenant scoping" in that enumeration falsely claims 5.5 covers a path that has been excised.

Severity: medium (correctness of a stated coverage invariant).

## 6. Zero-residue claim verification — sentinel §14.44

Sentinel §14.44 declares (SKETCH.md:268, PLAN.md:324): the regex `multi.tenant|tenant_id|\[tenants\.|per.tenant|tenant.isolation|tenant.scoping|tenant.quota|\btenant\b` MUST return 0 across `SPEC.md`, `POLYGLOT_GDD_DESIGN_NOTES.md`, `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md`, `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.5_CONFIG_CASCADE/SKETCH.md`, `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.5_CONFIG_CASCADE/PLAN.md` after the Phase 4 builder completes.

Independent ripgrep ran with the same scope as the sentinel returns 104 matches at QA time. That is expected pre-build — SPEC.md and POLYGLOT are pre-rip-out. The question is whether the sentinel can return 0 POST-build (after the 19 manifest edits land cleanly).

**Per-file residue analysis assuming a clean Phase 4 build:**

### SPEC.md post-build (rule-statements introduced BY R3 manifest):

- §7.4 replacement (S7 / PLAN.md:142-156) keeps:
  - "Multi-tenant namespace separation (DGraph Enterprise feature) is NOT used." → matches `multi.tenant`.
  - "Falsifiable: a Hylla rebuild that requires per-namespace data separation (DGraph Enterprise multi-tenancy)..." → matches `multi.tenant`.
  - "OR a Hylla rebuild that ships a `tenant_id` per-spawn axis as part of MVP." → matches `tenant_id`.

All three are rule-statements — they are the affirmative content stating that multi-tenant is excluded. The R3 design REQUIRES these survive.

### POLYGLOT_GDD_DESIGN_NOTES.md post-build (rule-statements introduced BY R3 manifest):

- P1 replacement title: "...multi-graph/multi-artifact dispatch (DROP_5.7; multi-tenant rip-out per dev decision 2026-05-14)" → matches `multi.tenant`.
- P3 replacement: "Per-algo cap (note: no per-tenant cap exists in MVP — multi-tenant dispatch is NOT in Hylla; see dev decision 2026-05-14 and §XIV.12 LOCK)..." → matches `per.tenant`, `multi.tenant`.
- P5 replacement: contains "no `scope_binding.tenant_id`; no per-tenant goroutine quota", "REPLACES former multi-tenant model", "Falsifiable: a Hylla rebuild that ships `tenant_id`..." — multiple rule-statement matches.

All rule-statements. The R3 design REQUIRES these survive.

### OWNERSHIP_CONTRACT.md (not edited by builder; planner already absorbed R3 edits):

- Line 152 (5.7 SKETCH directive) reads: "`scope_binding.tenant_id` were removed — NO multi-tenant in Hylla, per dev decision 2026-05-14" → matches `tenant_id`, `multi.tenant`.

Rule-statement; the R3 design REQUIRES this survive.

### SKETCH.md (not edited by builder Phase 4):

Rule-statement matches at lines 3, 5, 15, 113, 266, 268, 296, 316 (all `\btenant\b` / `multi.tenant` / `per.tenant` / `tenant_id` / `[tenants.` variants in negation/header form). All preserved by design.

PLUS line 31's stale POSITIVE use (per §5 above) — finding-class distinct from the sentinel issue.

### PLAN.md (not edited by builder Phase 4):

All 19 EDIT MANIFEST entries quote the to-be-removed multi-tenant text verbatim as `before`-text. Lines 25, 32, 46, 52, 69, 71, 79, 83, 90, 94, 102, 106, 110, 117, 121, 123, 127, 131, 140, 145, 155, 158, 162, 191, 195 all match the regex. Most are quoted CONTENT inside fenced ```` ``` ```` blocks — they are not rule-statements but quotations of the source text being removed. They cannot be removed from PLAN.md without destroying the manifest's audit trail.

### Classification summary

| Match class | Count (post-clean-build estimate) | Removable? |
|---|---|---|
| Pre-rip-out positive uses in SPEC.md / POLYGLOT | 0 (manifest covers them) | yes — builder removes via S1-S9 + P1-P10 |
| Rule-statement negations introduced by R3 in SPEC/POLYGLOT | ~6 (S7 + P1 + P3 + P5) | NO — load-bearing |
| Rule-statement negations in OWNERSHIP_CONTRACT (line 152) | 1 | NO — load-bearing |
| Rule-statement negations + LOCK §14.12 + sentinel §14.44 grammar in SKETCH | ~10 | NO — load-bearing |
| EDIT MANIFEST `before`-text quotes in PLAN.md | ~25 | NO — audit trail |
| SKETCH line 31 stale positive use | 1 | YES (small micro-edit; see §5) |

**Conclusion: the sentinel as written returns ~40+ matches even after a perfectly executed Phase 4 build.** Builder cannot achieve `MUST return 0` while preserving the load-bearing rule-statements and manifest audit trail.

### Why this matters

The sentinel is the final verification gate before droplet 5.5.1 is marked done (PLAN.md:322-326). With the sentinel unsatisfiable, the builder either:

1. Marks the droplet done while the sentinel returns non-zero (violates the gate).
2. Edits the sentinel to allow rule-statements through (breaks the contract retroactively without dev approval).
3. Returns to orchestrator citing unsatisfiability.

Option 3 is correct but wastes a builder round. The fix belongs in R4 (or a planner micro-revision before Phase 4 starts).

### Recommended sentinel rewrites (planner picks)

**Option A — Scope reduction:** drop `SKETCH.md` and `PLAN.md` from the sentinel's file list. The sentinel becomes a SPEC + POLYGLOT + OWNERSHIP_CONTRACT zero-residue gate for ACTUAL design content. SKETCH/PLAN remain unrestricted (they are coordination artifacts whose role is to describe what was removed).

**Option B — Concrete-primitive regex:** redesign the regex to match only concrete multi-tenant primitives a builder might smuggle back in:
- `\[tenants\.` — TOML table family.
- `scope_binding\.tenant_id\s*[:\|]` — axis declaration in tuple table.
- `capability_tier\.dispatch_priority\s*[:\|]` — axis declaration.
- `per-tenant goroutine` — quota concept.
- `multi-tenant mode` — operating mode declaration.

`\btenant\b` is too broad — it catches every rule-statement preservation.

**Option C — Allow-list comment markers:** require every legitimate rule-statement match to be on a line containing an explicit `<!-- multi-tenant-rule-statement -->` HTML comment. Sentinel ignores commented lines. Requires SKETCH+POLYGLOT+SPEC edits to add the markers but gives a clean zero-residue gate.

**Option D — Builder cert step:** sentinel returns N matches; builder runs the grep, classifies each match as rule-statement-OK or positive-residue-FAIL, certifies in `BUILDER_WORKLOG.md` round 1 entry. Less mechanical but more honest.

Recommend Option A (cheapest, preserves the spirit — the gate is "no concrete multi-tenant in the design docs"). PLAN.md and SKETCH.md are coordination docs, not design docs; their job is to describe what was removed.

### Severity

High. The sentinel is the only verification step that distinguishes "rip-out done" from "rip-out incomplete." With the sentinel unsatisfiable, droplet 5.5.1's done-state cannot be certified mechanically. The substantive design content is correct; the verification step is broken.

## 7. §14 numbering collision (advisory)

§10 LOCKS use §14.1 through §14.12 as identifiers. §8 Sentinel battery uses §14.1 through §14.44 as identifiers. The two namespaces collide — §14.12 LOCK ≠ §14.12 (which would be the next existence sentinel if §8's count continued past §14.11; happens to land elsewhere in §8's enumeration). This is a pre-existing R2 inheritance, not introduced by R3. R3's added LOCK §14.12 sits inside the colliding range, magnifying the confusion.

Severity: low (advisory). Recommend a SKETCH rename pass at a future drop boundary (e.g. renumber LOCKs to §10.1-§10.12 or §11.1-§11.12; renumber sentinels to §13.1-§13.44 or keep §14). Not blocking for R3.

## 8. Summary

- **OWNERSHIP_CONTRACT 5 edits:** all pass.
- **SKETCH R3 deltas:** all pass except SKETCH §2.6 line 31 stale reference (§5 — medium).
- **PLAN.md R3 EDIT MANIFEST:** all 19 edits (S1-S9 + P1-P10) have accurate line numbers and exact `before`-text match; `after`-text introduces no new multi-tenant primitives.
- **§7.4 replacement quality:** acceptable.
- **Zero-residue sentinel §14.44:** structurally unsatisfiable (§6 — high). Blocks PASS.
- **§14 numbering collision:** advisory (§7 — low).

**Verdict: fail.** One high-severity finding (sentinel §14.44) plus one medium-severity finding (SKETCH §2.6 stale enumeration) require R4 absorption before Phase 4 builder dispatch.

The substantive design content (rip-out scope, edits, replacement framings, OWNERSHIP_CONTRACT changes, LOCK §14.12 wording) is correct. The flaw is in the verification gate, not the design.

## Hylla Feedback

N/A — action item touched non-Go files only (SKETCH.md, PLAN.md, OWNERSHIP_CONTRACT.md, SPEC.md, POLYGLOT_GDD_DESIGN_NOTES.md are all markdown). Hylla is Go-only today; no MCP-friction surfaced.
