# BUILDER_QA_PROOF — DROP_5.5 droplet 5.5.1

**Verdict:** pass

**Droplet:** 5.5.1 R1
**Scope:** SPEC.md + POLYGLOT_GDD_DESIGN_NOTES.md markdown amendments — Stream A (5 SKETCH-spec insertions) + Stream B (9 SPEC + 10 POLYGLOT EDIT MANIFEST edits) + 2 broad-sweep bonus edits.
**Commit verified:** `c1f734d feat(spec): drop 5.5 config cascade + multi-tenant rip-out` (Stat: 211 insertions, 60 deletions across 4 files).
**Mage check from `next/`:** exit 0.

---

## Round 1

### Stream A — 5 SKETCH-spec insertions

| # | Site | Verification | PASS/FAIL |
|---|---|---|---|
| 1 | §3.1.6 append (SPEC.md:281) | One sentence appended verbatim per SKETCH §4.2: "In the configuration cascade (§3.1.15), `[graphs.<key>]` sections and their sub-tables (`[graphs.<key>.<axis>]`) are the L3 per-graph TOML layer — the most-specific TOML layer before the ephemeral L5 shadow and L6 per-spawn tuple." Existing §3.1.6 text preserved. | PASS |
| 2 | §3.1.15 new section (SPEC.md:291-348) | `### §3.1.15 Configuration cascade (7-layer, L0-L6)` present. All 7 layers L0-L6 named with full table (Scope/Lifetime/Store/Examples). Precedence rule "L6 > L5 > L4 > L3 > L2 > L1 > L0" stated. Bootstrap discipline, `models.<algo_id>` keypath family (with fail-loud-at-startup rule), DGraph mirror L4, time-travel, validation reserved-axis, concrete `summary_policy.token_floor` example, and tool-keyed cascade namespace sub-section all present. No `<language>` axis in any cascade keypath. No multi-tenant residue. Cross-refs to §1.1.17 / §7 present in cascade-merge + L4-mirror + tool-keyed paragraphs. | PASS |
| 3 | §1.1.15 new bullet (SPEC.md:40) | Inserted between §1.1.14 (line 39) and §1.1.16 (line 41). Text matches SKETCH §5.2 verbatim: "Config is git-trackable; canonical source is TOML; DGraph mirror is read-only-queryable; SQLite explicitly NOT used for config." All 4 invariants present (TOML canonical, DGraph read-only mirror, git-trackable via L2, SQLite-not-used + cross-ref to §1.1.13). Falsifiable clause names `hylla.config.set` as non-existent in MVP. | PASS |
| 4 | §5.11 new section (SPEC.md:781-791) | `### §5.11 MCP config surface — read-only + reload (MVP)` present after §5.10 (line 772) and before the `---` separator preceding §6 (line 793). Three operations named: `hylla.config.show`, `hylla.config.reload`, `shadow.config.isolate`. All three carry `§1.1.17 and §7` cross-refs. Explicit "NO `hylla.config.set` in MVP" with rationale block. Future forward-pointer to L4.5 + validation surface present. | PASS |
| 5 | §6.11.2 style-lint bracket update (SPEC.md:1182) | Stale "(§3.1.X config cascade; exact keypath TBD by 5.5)" REPLACED with "(§3.1.15 `[tools.lint.<tool-name>]` namespace; per-graph overrides via `[graphs.<key>.tools.lint.<tool-name>]`)". "per-language linter commands" → "linter commands per tool". All other §6.11.2 content (parse-error detection, §6.11.3 table) untouched. | PASS |

### Stream B — R3 EDIT MANIFEST application (SPEC.md S1-S9 + POLYGLOT P1-P10)

#### SPEC.md edits

| Edit | Location | Verification | PASS/FAIL |
|---|---|---|---|
| S1 | §1.1.17 (SPEC.md:42) | `multi-tenant dispatch` → `multi-graph/multi-artifact concurrent dispatch` in the dispatch-enumeration sentence. Verbatim: "DB writes, doc/paper enrichment, multi-graph/multi-artifact concurrent dispatch, and consumer-tuple-spawned operations". | PASS |
| S2 | §3.1.3 table — `scope_binding.tenant_id` row | Row absent from SPEC.md:233-243 `scope_binding` row block. `git grep scope_binding.tenant_id SPEC.md` returns no positive-use hit. | PASS |
| S3 | §3.1.3 table — `capability_tier.dispatch_priority` row | Row absent from SPEC.md:244-252 `capability_tier` row block. No `dispatch_priority` in SPEC.md outside POLYGLOT cross-doc reference. | PASS |
| S4 | §7 section opener (SPEC.md:1199) | `or multi-tenant scoping` → `or multi-graph/multi-artifact concurrent dispatch`. Verbatim: "shadow create/merge/delete, or multi-graph/multi-artifact concurrent dispatch MUST include a `§-anchor` cross-reference". | PASS |
| S5 | §7.2 — Per-tenant cap sub-section removed | SPEC.md:1219-1236 shows §7.2 body = Pool size / Per-algo cap / Back-pressure / Falsifiable. No "Per-tenant cap" header or "Per-tenant goroutine slot count is set via the config cascade" bullet present. | PASS |
| S6 | §7.3 cost model (SPEC.md:1250) | Replaced verbatim per S6: "DM-LLM dispatch counts against the global LLM-call rate limit (process-level; configurable per §7.2 per-algo cap). DM-LLM uses the model bound to algorithm-registry entry `dm_llm` per §4.3; configuration cascade per §3.1.15 resolves the model identifier via `models.dm_llm` (§7.7)." `§3.1.X` → `§3.1.15` resolved. | PASS |
| S7 | §7.4 full replacement (SPEC.md:1256-1268) | Header replaced: `### §7.4 Concurrent multi-graph + multi-artifact dispatch`. Body matches S7 manifest verbatim: graph-identity by predicate-field discriminator, "single-DB; 'graphs' partition data within the single DGraph instance, NOT across namespaces. Multi-tenant namespace separation (DGraph Enterprise feature) is NOT used." Falsifiable clause names `tenant_id` axis prohibition. §7.5 header at line 1270 intact (boundary preserved). | PASS |
| S8 | §7.5 DGraph adapter note (SPEC.md:1280) | `large pool per tenant` → `large pool for concurrent multi-graph multi-user access`. Verbatim: "CLI mode (small pool, ~10); remote service mode (large pool for concurrent multi-graph multi-user access)". | PASS |
| S9 | §7.7 forward-pointer (SPEC.md:1307, 1314) | Both `(§3.1.X)` references resolved to `(§3.1.15)`. Line 1307: "MAY have a corresponding `models.<algo_id>` key in the config cascade (§3.1.15)." Line 1314: "FAMILY is owned by the config cascade layer (§3.1.15; storage specified by this drop)." | PASS |

#### POLYGLOT_GDD_DESIGN_NOTES.md edits

| Edit | Location | Verification | PASS/FAIL |
|---|---|---|---|
| P1 | Part XVII title (POLYGLOT:1209) | Replaced verbatim: "## Part XVII — Concurrent-by-construction invariant + execution model + multi-graph/multi-artifact dispatch (DROP_5.7; multi-tenant primitives REMOVED per dev decision 2026-05-14)". | PASS |
| P2 | §XVII.1 invariant text (POLYGLOT:1223) | Inside quoted §1.1.17 text: `multi-tenant dispatch` → `multi-graph/multi-artifact concurrent dispatch`. Matches the SPEC.md:42 paired edit S1. | PASS |
| P3 | §XVII.2.2 Per-tenant cap bullet removed (POLYGLOT:1242-1246) | Body now = Pool size / Per-algo cap / Back-pressure — three bullets only. No "Per-tenant cap (multi-tenant mode)" bullet. | PASS |
| P4 | §XVII.2.3 cost model (POLYGLOT:1255) | Replaced verbatim: "DM-LLM dispatch counts against the global LLM-call rate limit (process-level; configurable per per-algo cap in §XVII.2.2)... configuration cascade per §3.1.15 resolves the model identifier." `§3.1.X` → `§3.1.15` resolved. | PASS |
| P5 | §XVII.2.4 full replacement (POLYGLOT:1259-1269) | Header replaced: "#### XVII.2.4 — Concurrent multi-graph + multi-artifact dispatch (multi-tenant primitives REMOVED; former model retired per dev decision 2026-05-14)". Body matches P5 manifest verbatim — single-DB framing, predicate-field discriminator, `scope_binding.tenant_id REMOVED`, dispatch fairness "without per-tenant weighting (`dispatch_priority` removed — YAGNI)", Falsifiable clause naming `tenant_id` per-spawn axis. OSS-first paragraph present. | PASS |
| P6 | §XVII.2.5 (POLYGLOT:1277) | `large pool per tenant` → `large pool for concurrent multi-graph multi-user access`. Matches SPEC.md S8 paired edit. | PASS |
| P7 | §XVII.3 table + intro (POLYGLOT:1283-1289) | Intro reads "One new sub-axis added... (5.2 graduated the registry to open; 5.7 ADDS rows per §3.3's open-additionality; `dispatch_priority` and `tenant_id` removed per dev decision 2026-05-14 — no multi-tenant in Hylla MVP)". Table reduced from 3 rows to 1 (`capability_tier.concurrency_max` only). `dispatch_priority` + `tenant_id` rows removed. | PASS |
| P8 | §XVII.4 reframe (POLYGLOT:1293) | Replaced verbatim: "XVII.2.4's concurrent multi-graph/multi-artifact model interacts with these: a single spawn's query can span multiple artifacts...". "XVII.2.4's multi-tenant model" → "XVII.2.4's concurrent multi-graph/multi-artifact model". "a single tenant's query" → "a single spawn's query". | PASS |
| P9 | §X.2 (POLYGLOT:636) | `DGraph 25 designed for this multi-tenant pattern.` → `DGraph 25 designed for this predicate-namespace pattern.` | PASS |
| P10 | §XVII.7 (POLYGLOT:1307) | `decision-maker LLM, multi-tenant, DB concurrency` → `decision-maker LLM, multi-graph dispatch, DB concurrency`. | PASS |

### Broad-sweep bonus edits

| # | Location | Verification | PASS/FAIL |
|---|---|---|---|
| B1 | §1.1.13 (SPEC.md:38) | Existing reference reads "The config cascade (§3.1.15) uses TOML as canonical source..." — §3.1.X → §3.1.15 swept. | PASS |
| B2 | §1.2.4 Scope fence (SPEC.md:55) | Reads "Config storage for these values is defined in §3.1.15 (configuration cascade)." — §3.1.X → §3.1.15 swept. | PASS |

### Sentinel battery results

**§14.44 (R4 multi-tenant zero-residue):** PASS. `git grep -iE '<positive-use grammar>' SPEC.md POLYGLOT_GDD_DESIGN_NOTES.md` returns 8 raw lines; ALL 8 are filtered by the negation-context exclusion (`REMOVED` / `removed (per|by|in)` case-insensitive / `Falsifiable.*tenant` / `Multi-tenant.*NOT` / `NOT used`). Final output empty. Notable: line 4 (POLYGLOT:1265 "Concurrent ingestion... without per-tenant weighting (`dispatch_priority` removed — YAGNI)") is correctly excluded because `-iE REMOVED` matches lowercase "removed" anywhere on the line.

**§14.1-§14.43 spot-check (10 sentinels):**

| Sentinel | Pattern | Result | PASS/FAIL |
|---|---|---|---|
| §14.1 | `^### §3\.1\.15` | 1 | PASS |
| §14.6 | `L4.*DGraph mirror\|kind=ProjectConfig` | 6 | PASS |
| §14.9 | `most-specific wins\|L6.*>.*L5.*>.*L4\|most.specific.*layer.*wins` | 4 | PASS |
| §14.10 | `models\.<algo_id>\|models\.dm_llm` | 10 | PASS |
| §14.12 | `time-travel.*config\|config.*time-travel\|config.*version_start` | 5 | PASS |
| §14.17 | `^### §5\.11` | 1 | PASS |
| §14.20 | `shadow\.config\.isolate` | 1 | PASS |
| §14.36 | `hylla\.config\.set` count exact 2 | 2 | PASS |
| §14.40 | `exact keypath TBD by 5\.5` count 0 | 0 | PASS |
| §14.42 | `tools\.<category>\.<tool-name>\|graphs\.<key>\.tools\.` ≥1 | 3 | PASS |
| §14.43 | `\.<language>\]\|lint\.<language>\|format\.<language>` count 0 | 0 | PASS |

### §7 numbering stability

All seven §7 sub-sections present and ordered:

- §7.1 Ready-queue scheduler (line 1201)
- §7.2 Goroutine pool sizing + back-pressure (1219)
- §7.3 Decision-maker LLM pattern for non-code corpora (1238)
- §7.4 Concurrent multi-graph + multi-artifact dispatch (1256) — REPLACED in place per S7
- §7.5 DB concurrency contract (1270)
- §7.6 Structured-output dispatch (1287)
- §7.7 `models.<algo_id>` cascade keypath family (1301)

No §7.X removed; no §7.X renumbered.

### Prohibited content sentinels (added-line-only diff scope)

| Sentinel | Check on diff scope | Result | PASS/FAIL |
|---|---|---|---|
| §14.31 | `git diff HEAD~1 SPEC.md \| grep -ciE '^\+.*DROP_[0-9]+(\.[0-9]+)?'` | 0 | PASS |
| §14.32 | `git diff HEAD~1 SPEC.md \| grep -cE '^\+.*Hylla v2'` (new v2 framing only) | 0 | PASS |
| §14.37 | `git diff HEAD~1 SPEC.md \| grep -cE '^\+.*(ObjectCall\|ObjectMode\|ObjectResult\|NewAgentTool\|fantasy)'` | 0 | PASS |
| §14.38 | `git diff HEAD~1 SPEC.md \| grep -ciE '^\+.*sqlite'` (new positive-use SQLite refs) | 0 | PASS |

Note: §14.32 against the FULL `SPEC.md` content matches the pre-existing dev-authored disclaimer that intentionally names "Hylla v2" as forbidden framing; that text was NOT added in this drop's diff. §14.37's full-file scan returns one hit for the existing `internal/adapters/.../enrich/fantasy` directory path reference (also pre-existing, not added by this drop). Both sentinels are intent-satisfied by the diff-scope filter.

### Findings

**F1 [severity: medium]** — Stale `§3.1.X` forward-pointer at SPEC.md:1153 inside §6.10.2 Paragraph default note: "Configurable per consumer (future §3.1.X config cascade)." Builder's broad-sweep bonus updated §1.1.13 and §1.2.4 but missed this third site. Not in the R3 EDIT MANIFEST scope (S9 only targets §7.7); not blocking PASS. Recommend orchestrator route as a 5.6 / closeout-time cleanup nit, or batch into the next SPEC-touch drop.

**F2 [severity: low]** — Sentinel §14.32 grammar (`grep -cE '\bHylla v2\b|...' SPEC.md` returns 0) is structurally unsatisfiable against the full file because pre-existing dev-authored disclaimer text deliberately names "Hylla v2" as forbidden framing. Intent (no NEW v2 framing introduced by this drop) is satisfied via diff-scope; same R3-class issue that §14.44 R4 fixed for the tenant grammar. Recommend the sentinel be rewritten in a future SKETCH to scope to `git diff HEAD~1 SPEC.md | grep -cE '^\+.*Hylla v2'` pattern, mirroring §14.31's add-only discipline. Not blocking PASS.

### Verdict synopsis

All 5 Stream A insertions verified verbatim against SKETCH. All S1-S9 SPEC.md edits and P1-P10 POLYGLOT edits applied surgical in-place per R3 EDIT MANIFEST. Both broad-sweep bonus edits verified. §14.44 multi-tenant zero-residue sentinel returns empty after negation-context filter. All spot-checked sentinels (§14.1, §14.6, §14.9, §14.10, §14.12, §14.17, §14.20, §14.36, §14.40, §14.42, §14.43) pass. §7 sub-section numbering stable. No DROP-ID / v2-framing / fantasy-type / SQLite-positive-use leaks in the added-line diff. `mage check` from `next/` exit 0. PASS.

## Hylla Feedback

N/A — droplet touched only non-Go files (SPEC.md, POLYGLOT_GDD_DESIGN_NOTES.md). Hylla is Go-only today; no MCP friction to record.
