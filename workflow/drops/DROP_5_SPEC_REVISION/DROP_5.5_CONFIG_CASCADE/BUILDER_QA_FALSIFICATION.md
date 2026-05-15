# DROP_5.5 — Builder QA Falsification

## Droplet 5.5.1 — Round 1

- **Reviewer:** `go-qa-falsification-agent`
- **Reviewed:** 2026-05-14
- **Files reviewed:** `SPEC.md`, `POLYGLOT_GDD_DESIGN_NOTES.md`
- **Builder self-report:** 44/44 sentinels PASS; mage check exit 0; zero UNKNOWNs
- **Attack surface:** Stream A (5 SPEC §5.5-local insertions) + Stream B (S1-S9 SPEC + P1-P10 POLYGLOT retroactive edits) + 2 broad-sweep bonus edits (§1.1.13 + §1.2.4 scope fence)

**Verdict:** **pass**

R5-broad-sweep attack mandate honored: every attack vector A1-A15 attempted; CE construction attempted aggressively; one soft observation about R4 §14.44 grammar excluder coverage logged below as Unknown (NOT a CE — text is verbatim from R3 EDIT MANIFEST, grammar artifact not builder defect).

---

### Attack-vector outcomes

#### A1 — §14.44 zero-residue verification → REFUTED (no CE)

`git grep -inE 'multi.tenant|tenant_id|\[tenants\.|per.tenant|tenant.isolation|tenant.scoping|tenant.quota|\btenant\b' SPEC.md POLYGLOT_GDD_DESIGN_NOTES.md` returned 8 hits. Each manually walked against R4 negation-context excluder grammar:

| File:line | Text fragment | Excluder match |
|---|---|---|
| POLYGLOT:1209 | "multi-tenant primitives REMOVED per dev decision" | `REMOVED` |
| POLYGLOT:1259 | "multi-tenant primitives REMOVED; former model retired" | `REMOVED` |
| POLYGLOT:1261 | "namespace separation NOT used; ... REMOVED; per-tenant goroutine quota REMOVED" | `NOT used` + `namespace separation.*NOT` + `REMOVED` |
| POLYGLOT:1265 | "without per-tenant weighting (`dispatch_priority` removed — YAGNI)" | **No literal match** in R4 excluder (em-dash, not "per/by/in"). See Unknowns below. Context is negation-of-feature ("without per-tenant weighting"), so semantically not a residue. |
| POLYGLOT:1267 | "Falsifiable: ... ships `tenant_id` per-spawn axis, OR ..." | `Falsifiable.*tenant` |
| POLYGLOT:1283 | "`dispatch_priority` and `tenant_id` removed per dev decision" | `removed per` |
| SPEC:1258 | "Multi-tenant namespace separation (DGraph Enterprise feature) is NOT used" | `NOT used` + `namespace separation.*NOT` |
| SPEC:1268 | "Falsifiable: ... ships a `tenant_id` per-spawn axis as part of MVP" | `Falsifiable.*tenant` |

All 8 hits are either explicit-removal markers, falsifiable-clause rule-statement preservations, or namespace-separation-NOT-used invariant declarations. Zero positive-use occurrences. §14.44 sentinel PASS.

#### A2 — Stream B edit fidelity (S1-S9 + P1-P10) → REFUTED (no CE)

Walked each cited edit against current file content.

**SPEC.md (S1-S9):**

- **S1** §1.1.17 line 42: "multi-graph/multi-artifact concurrent dispatch" present; "multi-tenant dispatch" absent. PASS.
- **S2** §3.1.3 table lines 230-258: `scope_binding.tenant_id` row absent (table goes `kinds_deny` (243) → `language_allow` (242) → `language_deny` (243) → `capability_tier.level` (244)). PASS.
- **S3** §3.1.3 table: `capability_tier.dispatch_priority` row absent (table progresses through `capability_tier.*` rows to `concurrency_max` (252) directly). PASS.
- **S4** §7 opener line 1199: "multi-graph/multi-artifact concurrent dispatch" replacing "multi-tenant scoping". PASS.
- **S5** §7.2 lines 1219-1236: no "Per-tenant cap (multi-tenant mode)" sub-section; §7.2 proceeds Pool size → Per-algo cap → Back-pressure. PASS.
- **S6** §7.3 line 1250: "global LLM-call rate limit (process-level; configurable per §7.2 per-algo cap)" + "§3.1.15 resolves the model identifier via `models.dm_llm`". PASS.
- **S7** §7.4 lines 1256-1268: REPLACED in place. Section title now "Concurrent multi-graph + multi-artifact dispatch". Multi-form version pinning compatibility paragraph (line 1266) preserved. PASS.
- **S8** §7.5 line 1280: "large pool for concurrent multi-graph multi-user access". PASS.
- **S9** §7.7 lines 1307 + 1314: both §3.1.X → §3.1.15; "storage specified by this drop". PASS.

**POLYGLOT (P1-P10):**

- **P1** line 1209: Part XVII title with "multi-tenant primitives REMOVED per dev decision 2026-05-14". PASS.
- **P2** line 1223 area: §XVII.1 invariant updated to "multi-graph/multi-artifact concurrent dispatch". PASS.
- **P3** §XVII.2.2 lines 1242-1246: 3-bullet structure (Pool size + Per-algo cap + Back-pressure); per-tenant cap bullet absent. PASS.
- **P4** §XVII.2.3 line 1255: "global LLM-call rate limit (process-level; configurable per per-algo cap in §XVII.2.2)" + "§3.1.15 resolves the model identifier". PASS.
- **P5** §XVII.2.4 lines 1259-1269: full sub-section replaced; "Concurrent multi-graph + multi-artifact dispatch" + REMOVED markers + single-DB explainer + falsifiable clause. PASS.
- **P6** §XVII.2.5 line 1277: "large pool for concurrent multi-graph multi-user access". PASS.
- **P7** §XVII.3 lines 1281-1289: intro "One new sub-axis" + REMOVED note; table reduced to single `concurrency_max` row. PASS.
- **P8** §XVII.4 line 1293: "XVII.2.4's concurrent multi-graph/multi-artifact model" + "a single spawn's query". PASS.
- **P9** §X.2 line 636: "DGraph 25 designed for this predicate-namespace pattern". PASS.
- **P10** §XVII.7 line 1307: "decision-maker LLM, multi-graph dispatch, DB concurrency". PASS.

19/19 Stream B edits applied cleanly; adjacent-line spot-check shows no spurious neighbor edits.

#### A3 — Stream A insertion-fidelity vs SKETCH source → REFUTED (no CE)

Each of the 5 §5.5-local insertions cross-checked against SKETCH verbatim source:

- **Site 1** §3.1.6 cascade-home append (SPEC line 281) — matches SKETCH §4.2 cascade-anchor text.
- **Site 2** §3.1.15 new section (SPEC lines 291-349) — full 7-layer table + bootstrap + `models.<algo_id>` family + DGraph mirror + time-travel + validation + concrete example + tool-keyed namespace sub-section all present, matching SKETCH §3.2.
- **Site 3** §1.1.15 new bullet (SPEC line 40) — git-trackable + TOML-canonical + DGraph-mirror-read-only + SQLite-not-for-config + `hylla.config.set` does-not-exist clause all present, matching SKETCH §5.2.
- **Site 4** §5.11 new section (SPEC lines 781-791) — all 3 tools (`hylla.config.show`, `hylla.config.reload`, `shadow.config.isolate`); NO `hylla.config.set`; L4.5 forward-pointer + validation forward-pointer; all 3 tool dispatch paths cross-ref §1.1.17/§7, matching SKETCH §6.2.
- **Site 5** §6.11.2 stale-bracket closure (SPEC line 1182) — matches SKETCH §5.5_5th.2 verbatim.

No drift detected.

#### A4 — §7 numbering stability → REFUTED (no CE)

All seven §7 sub-section headers present in expected order:

- §7.1 Ready-queue scheduler (1201)
- §7.2 Goroutine pool sizing + back-pressure (1219)
- §7.3 Decision-maker LLM pattern for non-code corpora (1238)
- §7.4 **Concurrent multi-graph + multi-artifact dispatch** (1256) — reframed, NOT renumbered
- §7.5 DB concurrency contract (1270)
- §7.6 Structured-output dispatch (1287)
- §7.7 `models.<algo_id>` cascade keypath family (1301)

#### A5 — Forward-pointer brackets resolved → REFUTED (no CE)

- §7.7 forward-pointer §3.1.X → §3.1.15: applied at lines 1307 and 1314.
- §7.4 stripped of multi-tenant brackets: confirmed at §7.4 replacement text.
- §6.11.2 "TBD by 5.5" eliminated: confirmed at line 1182.
- §1.1.13 stale §3.1.X → §3.1.15 (broad-sweep bonus): line 38 says "The config cascade (§3.1.15)".
- §1.2.4 scope fence stale §3.1.X → §3.1.15 (broad-sweep bonus): line 55 says "Config storage for these values is defined in §3.1.15 (configuration cascade)".

All forward-pointer brackets resolved.

#### A6 — 5.7-LANDED text retroactive-edit integrity → REFUTED (no CE)

5.7 design (concurrent-by-construction + ready-queue + ceiling fail-loud + DB concurrency contract) verified intact:

- **Concurrent-by-construction §1.1.17** (line 42): present, falsifiability clauses (a)-(f) untouched, locks-must-be-SHORT-AND-FINE-GRAINED rule preserved.
- **Ready-queue scheduler §7.1** (lines 1201-1217): `enriched`/`enrichment_ineligible` semantics preserved; per-worker-pool-size-K rule preserved.
- **Ceiling fail-loud §7.2** (line 1225): "process ceiling is `min(NumCPU * 4, 64)` (hard maximum; never configurable above this)" + WARNING-log invariant preserved.
- **DB concurrency contract §7.5** (lines 1270-1285): `StoragePort` MUST support concurrent reads AND writes; falsifiable clause preserved.

The retroactive edits (line 42 §1.1.17 enumeration substitution; §3.1.3 row removals; §7 opener + §7.4 reframe) all REINFORCE 5.7's design rather than contradict it.

#### A7 — Multi-form version pinning compatibility preserved in §7.4 → REFUTED (no CE)

§7.4 replacement (line 1266) contains the dedicated paragraph: "Multi-form version pinning compatibility: per-spawn `scope_binding.version_pin` / `version_range` (§3.1.3) interacts with concurrent multi-artifact ingestion — each artifact's version is resolved independently and concurrently against the storage backend." Cross-ref §4.10 + algo-registry forward-pointer also preserved.

#### A8 — Cross-ref discipline → REFUTED (no CE)

§3.1.15 cascade resolution + DGraph mirror writes + §5.11 MCP tool dispatch paths all cross-ref §1.1.17 / §7:

- §3.1.15 Precedence paragraph (307): "Config merge and L4 mirror reads run per §1.1.17 and §7."
- §3.1.15 DGraph mirror sub-section (319): "L4 mirror reads and writes run per §1.1.17 and §7."
- §3.1.15 tool-keyed cascade namespace (349): "Config reads and writes in the tool-keyed namespace run per §1.1.17 and §7."
- §5.11 hylla.config.show (785): "Dispatch runs per §1.1.17 and §7."
- §5.11 hylla.config.reload (786): "TOML reads and DGraph mirror writes run per §1.1.17 and §7."
- §5.11 shadow.config.isolate (787): "Shadow config reads and writes run per §1.1.17 and §7."

#### A9 — Tool-keyed namespace mandate compliance → REFUTED (no CE)

`git grep -nE '\[(tools|graphs)\.[a-z_]+\.<language>|\.<language>\.' SPEC.md` returned ZERO hits. No `<language>` axis pollution in §3.1.15 / §5.11 / §6.11.2. Tool-keyed namespace is the only grouping axis. §3.1.15 tool-keyed cascade namespace sub-section (line 340) explicitly states: "The cascade is keyed by TOOL, not by language. Language is a node-attribute query axis (`language_allow/deny` in §3.1.3); it is NOT a tool-config grouping axis."

#### A10 — §1.1.15 slot reservation → REFUTED (no CE)

§1.1.14 at line 39 ("Hylla never runs tests"); §1.1.15 at line 40 (new bullet); §1.1.16 at line 41 ("Search-result + graph-nav consumer-gate"). No accidental renumbering of §1.1.X siblings.

#### A11 — Broad-sweep bonus edits → REFUTED (no CE)

Two §3.1.X → §3.1.15 broad-sweep bonus edits beyond R3 EDIT MANIFEST applied:

- §1.1.13 line 38: "The config cascade (§3.1.15) uses TOML as canonical source with DGraph-mirror" — applied.
- §1.2.4 scope-fence line 55: "Config storage for these values is defined in §3.1.15 (configuration cascade)" — applied.

Both stale forward-pointers now resolved.

#### A12 — Stale-concept axis general sweep → REFUTED (no CE)

`git grep -nE '\bv2\b|Hylla 2\b|hylla-2\b' SPEC.md` returned ZERO hits. R5 R2 absorptions (no `v2` naming; no Anthropic-tier names; no fantasy library types in normative SPEC content) hold post-builder. Spot-checked §3.1.15 + §5.11 + §7.4 replacement + §6.11.2 for ObjectCall / ObjectMode / etc. — none found.

#### A13 — `dispatch_priority` + `tenant_id` zero positive-use → REFUTED (no CE)

`git grep -nE 'dispatch_priority' SPEC.md POLYGLOT_GDD_DESIGN_NOTES.md` returned 2 hits in POLYGLOT, both in REMOVED-context preservations (lines 1265 "removed — YAGNI" and 1283 "removed per dev decision"). Zero positive use in SPEC.md.

`tenant_id` survives only inside `Falsifiable.*tenant_id` clauses (SPEC line 1268, POLYGLOT line 1267) and `REMOVED` declarations (POLYGLOT line 1261) — all rule-statement preservations, none positive-use.

#### A14 — §3.1.3 row deletions verified → REFUTED (no CE)

§3.1.3 tuple sub-axis registry table (SPEC.md lines 226-258) walked row-by-row:

- Both removal targets confirmed ABSENT: no `scope_binding.tenant_id` row, no `capability_tier.dispatch_priority` row.
- `capability_tier.concurrency_max` row PRESENT at line 252 with correct shape (int 1-256; default `min(NumCPU * 2, 16)`; cross-ref §7.2).
- No accidental row deletions: `capability_tier.level` (244), `file_write_mode` (245), `summary_lane` (246), `summary_policy.*` (247-250), `review_cadence` (251), `concurrency_max` (252) all present.

#### A15 — POLYGLOT P1-P10 application → REFUTED (no CE)

Covered under A2 (Stream B edit fidelity walk above). All 10 POLYGLOT edits applied with `before`-text removed and `after`-text in place.

---

### §14.44 zero-residue confirmation

`git grep` sentinel grammar produced 8 raw hits; 7 match R4 negation-context excluder literally; 1 (POLYGLOT:1265 "removed — YAGNI") is verbatim from R3 EDIT MANIFEST and is semantically negation-context ("without per-tenant weighting") but does not match the literal R4 excluder grammar because the em-dash separator is not in the `(per|by|in)` clause. Documented as Unknown below (planner-grammar artifact, not builder defect). Zero positive-use multi-tenant residue. **§14.44 PASS.**

---

### Unknowns

- **R4 §14.44 grammar excluder coverage for "removed — YAGNI" idiom.** The sentinel grammar's `removed (per|by|in)` clause does not literally match POLYGLOT:1265's "dispatch_priority removed — YAGNI" (em-dash + YAGNI rationale). The line IS negation-context (the surrounding clause "without per-tenant weighting" makes the negation semantic), and the text is verbatim from R3 EDIT MANIFEST §XVII.2.4 replacement. Recommend the planner extend §14.44 grammar in a future drop to add `removed.*YAGNI` to the excluder clause, OR rewrite the offending line during a later POLYGLOT sweep. **NOT a CE** — builder applied the R3 manifest verbatim; the gap is a planner-side grammar artifact, not a builder defect. Routed to orchestrator for awareness.

---

### Hylla Feedback

N/A — review touched non-Go files only (SPEC.md + POLYGLOT_GDD_DESIGN_NOTES.md are markdown; Hylla indexes Go files only). Evidence path was `git grep` + `Read`, no Hylla query needed and no fallback miss to log.
