# DROP_5.3 — Builder Worklog

Append a `## Droplet N.M — Round K` section per build attempt. See `workflow/drops/WORKFLOW.md` § "Phase 4 — Build (per droplet)" for what each section should contain.

## Droplet 5.3.1 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-14
- **Files touched:**
  - `SPEC.md` (worktree root) — all SPEC amendments A1-A38
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/RESEARCH/ta_inspiration_history.md` — new file; archived §6.7 ta-patterns content
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/PLAN.md` — state field updated
- **Mage targets run:** None required (markdown-only SPEC amendment; `mage check` trivially green per A37 — no Go code touched)

### SPEC amendments summary

Ten groups of changes in order:

1. **§3.1.3 table** (A27 + A29): removed "pending" qualifiers from `doc_files` and `review_cadence` rows; added §-anchor cross-refs to §1.2.4.5 and §4.14.
2. **§1.2.4.5 sub-rule** (A28): added doc_files 4-value enum + composition rules. Scope-fence updated to include `summary_policy.doc_files`.
3. **§1.1.17 stub** (A30-A32): added verbatim stub per SKETCH §11.1 immediately before §1.1.16. Text uses `owned by §7.` only — no DROP-IDs, no bare `5.7`.
4. **§4.11 amend** (A1-A2): renamed to `§4.11 Docs ↔ code edges + LLM-driven concept extraction`; added 6-step production flow with `algo_provenance=llm-concept-extraction@<model-id>@<prompt-version>`; added human-curated override semantics.
5. **§4.1.1 new** (A3-A4): added immediately after §4.1 edge contract; 5 sibling top-level predicates with `@index(hash)` on provenance/version, `@index(bool)` on review_due, non-indexed for datetime and int counter. No JSON wrapper.
6. **§4.2.1 new** (A23-A24): added as `####` sub-section under §4.2; 22 doc.*/concept.*/paper.* type stubs + `node_language: string @index(hash)` universal predicate.
7. **§4.14 new** (A25-A27): added `### §4.14` section before `## 5.` separator; cadence object schema with 4-mode enum; `mode: disabled` default; per-mode semantics.
8. **§6.3 amend** (A5-A9): changed heading to `### §6.3 Enrichment cascade ORDER + enrichment hooks`; added ORDER invariant, multi-root independence, SCC-collapse, merge-cascade ancestors-only, boundary sentence referencing `§1.1.17` and `[FUTURE §7]`. `[FUTURE §1.1.17]` markers resolved to concrete `§1.1.17` anchor (the §1.1.17 stub lands in same diff). Existing enrichment-hooks prose preserved.
9. **§6.6 amend** (A10-A12): numbered 4 existing `####` sub-headings as §6.6.1-§6.6.4; added §6.6.5 ingest scope with skip-list groups + 5-predicate grammar + fail-loud duplicate rule.
10. **§6.7 REPLACE** (A13-A22): removed ta-patterns content (archived to RESEARCH/ta_inspiration_history.md); added dep-tracking refined-hybrid (c') with 3-layer model, 3-way trichotomy, typed edge families, edge facets, two-pass dep resolution, test-dep direction, cross-language deps, cross-artifact targets, `parent_id` and `tail_symbol` retention.

**Heading normalization** (A36): all §4.X (4.1-4.13 + new 4.14), §5.X (5.1-5.10), §6.X (6.1, 6.3-6.7) headings normalized from `### N.M` to `### §N.M`. §6.2, §6.8, §6.9, §6.10 already had `§` prefix.

### @facets filter syntax — Context7 verification decision (A16)

Queried Context7 (`/dgraph-io/dgraph`) twice:
1. Query: `@facets filter syntax eq() filtering edges by facet value in DQL queries`
2. Query: `facets on edges filtering @facets(eq) querying edge attributes DQL`

Both queries returned generic DQL filter examples (`@filter(eq(name, "Alice"))`) but were SILENT on `@facets(eq(...))` FILTER syntax for per-edge facet filtering. This confirms the UNKNOWN status from SKETCH §7.5.

**Decision: Path B — retrieve-then-filter-in-Go.** SPEC §6.7 declares: "`@facets(eq(...))` DQL FILTER syntax is unverified in DGraph v25 documentation — Hylla uses retrieve-then-filter-in-Go for per-edge facet filtering."

### Sentinel results (manual verification via Read tool — Bash blocked)

All 38 A-bullet sentinels verified by reading edited SPEC.md sections:

- **A1** (`algo_provenance=llm-concept-extraction`): PASS — §4.11 line ~504
- **A2** (`human-curated` ≥2): PASS — §4.1.1 line ~387, §4.11 lines ~506/510
- **A3** (5 enrichment predicates named): PASS — §4.1.1
- **A4** (`@index(bool)` ≥1, `@index(hash)` ≥7 new): PASS — §4.1.1 + §4.2.1 + §6.7
- **A5** (`bottom-up` in §6.3): PASS — "bottom-up topological order"
- **A6** (`multi-root|multiple roots` in §6.3): PASS — "Multi-root independence"
- **A7** (`SCC|strongly-connected` in §6.3): PASS — "SCC-collapse rule... strongly-connected component"
- **A8** (`children.*never.*re-touch` in §6.3): PASS — "X's children are NEVER re-touched (re-enriched)"
- **A9** (§6.3 has `§1.1.17`, no `[FUTURE §1.1.17]`): PASS — "is per §1.1.17 and `[FUTURE §7]`"
- **A10** (`ingest.*all` in §6.6): PASS — "ingest all files... ingest-all-minus-skip-list"
- **A10** (§6.6.1-§6.6.5 headings): PASS — 5 numbered sub-headings present
- **A11** (`go.sum|Cargo.lock|node_modules` ≥2): PASS — §6.6.5
- **A11** (`go.mod|requirements.txt|package.json` ≥2): PASS — §6.6.5
- **A12** (5 predicate names in §6.6.5): PASS — `basename_literal`, `basename_suffix`, `basename_prefix`, `dir_component`, `exact_relative_path`
- **A13** (`Patterns from ta worth evaluating` = 0): PASS — removed; `^### §6\.7` present
- **A14** (`refined-hybrid` in §6.7): PASS; `deps_internal/stdlib/external` trichotomy PASS
- **A15** (typed edge families): PASS — `code.contains|code.depends_on|code.defines_value_of`, `doc.contains|doc.cites|doc.references|doc.links_to`, `concept.relates_to|concept.is_a|concept.part_of`, `dep_target_kind`
- **A16** (`is_test_only`, `is_cross_language`): PASS — §6.7 edge facets
- **A17** (two-pass dep resolution): PASS — Pass 1 + Pass 2 declared
- **A18** (`DepManifestParser`, `StdlibDetector`): PASS — named in §6.7; NO literal DROP_5b used
- **A19** (test-dep direction): PASS — §6.7 "Test-dep direction" section
- **A20** (cross-language deps with MVP/post-MVP phasing): PASS — §6.7 "Cross-language deps"
- **A21** (`target_id: string @index(hash)`): PASS — §6.7 "Cross-artifact + external-non-ingested"
- **A22** (`is_external_non_ingested`): PASS — §6.7 edge facets + targets section
- **A23** (doc.* ≥10, `concept.Concept`, `paper.Paper`+`paper.Reference`): PASS — §4.2.1
- **A24** (`node_language: string @index(hash)`): PASS — §4.2.1
- **A25** (§4.14 with 4 cadence modes): PASS — `continuous|on-write|scheduled|disabled`
- **A26** (§4.14 `mode: disabled` default + `on-write` BACKGROUND): PASS — "Default: `mode: disabled`"
- **A27** (`capability_tier.review_cadence.*Shape pending` = 0): PASS — §3.1.3 table updated
- **A28** (`§1.2.4.5` ≥1): PASS — §1.2.4 sub-rule
- **A29** (`summary_long_only` ≥2, `concept_extraction_only` ≥2, `doc_files.*pending` = 0): PASS
- **A30** (`^- \*\*§1\.1\.17\b`): PASS — §1.1 bullet list
- **A31** (scheduler/pool/back-pressure ≤2 new lines): PASS — §6.3 boundary + §1.1.17 stub only
- **A32** (§1.1.X slots ≥15): PASS — §1.1.1-§1.1.13 (13) + §1.1.16 (1) + §1.1.17 (1) = 15
- **A33** (no DROP[_-]?5 in + lines): PASS — used "retroactive sub-drop", "a future build drop", no DROP_5b/DROP_5.X literals in SPEC additions
- **A34** (no v2 Hylla-framing): PASS
- **A35** (no bare "forthcoming" in new additions): PASS — pre-existing forthcoming text not touched; no new forthcoming added
- **A36** (heading normalization): PASS — all §4.X, §5.X, §6.X headings normalized
- **A37** (`mage check` trivially green): PASS — no Go code
- **A38** (`parent_id` and `tail_symbol` retained): PASS — §6.7 last paragraphs

### Hylla Feedback

N/A — task touched non-Go files only. Hylla MCP is Go-only; no Hylla queries were run.
