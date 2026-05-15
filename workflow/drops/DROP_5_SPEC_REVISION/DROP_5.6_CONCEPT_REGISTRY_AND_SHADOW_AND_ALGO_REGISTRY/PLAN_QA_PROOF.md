# DROP_5.6 — Plan-QA proof review (round 1)

**Verdict:** pass (with three minor advisories)
**Round:** 1
**Reviewer mode:** proof discipline — every claim grounded in current-state evidence; no inference past the SPEC.md / OWNERSHIP_CONTRACT.md / parent PLAN.md text actually present in tree.
**Scope:** single-droplet markdown-only sub-drop; L1 global sweep N/A.

The planner's decomposition is internally consistent and grounded in current SPEC.md state. All 12 acceptance criteria are yes/no-verifiable; every cross-cut claim in Notes §2 resolves to actual prior-drop content; the §1.1.18 and §3.8 numbering slots are genuinely free; the line-273 + line-304 grounding claims for AC 11 + AC 12 are confirmed against SPEC.md. Three minor advisories below — none block plan acceptance.

---

## Grounded checks (each backed by an actual Read)

### A. Numbering-slot freshness

- **§1.1.18 free**: SPEC.md §1.1 currently terminates at `§1.1.17 — Concurrent-by-construction` (SPEC.md:42). No §1.1.18 present. Cross-checked against parent DROP_5/PLAN.md §1.1.X slot reservation table (PLAN.md:104-106) which explicitly reserves `§1.1.18+` for 5.6. OWNERSHIP_CONTRACT.md §2 (OWNERSHIP_CONTRACT.md:98) corroborates. **Pass.**
- **§3.8 free**: SPEC.md §3 sibling structure is `## 3.1` (with sub-clauses §3.1.1 through §3.1.15), `### 3.2` through `### 3.7`. No `### 3.8` present in current SPEC.md. **Pass.** Minor heading-style observation: existing §3.X sibling sections use `### 3.X` (without `§` marker), while §3.1.X sub-clauses use `### §3.1.X` (with `§` marker). The planner's droplet scope item 4 (PLAN.md:73) titles the new section `§3.8 — New section: Shadow-graph implementation strategy` — builder should align heading shape with the existing `### 3.X` pattern (no leading `§` at the section level) OR adopt `### §3.8` and treat as a style choice the builder commits. Captured as Advisory A2 below.

### B. AC 11 grounding — §3.1.15 L5 forward-pointer

SPEC.md:304 shows the L5 row:

> `| **L5 Shadow config (optional)** | One shadow | Shadow lifetime | DGraph node \`kind=ShadowConfig\` in shadow's namespace prefix (§3.X shadow-graph implementation) | Stricter linting for this planning session; different \`summary_policy\` for a one-off shadow |`

The `(§3.X shadow-graph implementation)` forward-pointer is present. AC 11 promises to replace `§3.X` with `§3.8`. Grounded. **Pass.**

### C. AC 12 grounding — §3.1.3 trust sub-axis "forthcoming" note (line 273)

SPEC.md:273 reads:

> "**Non-empty allowlist:** only edges whose `algo_provenance` matches an entry are returned. Entry format is defined in a forthcoming algo-registry SPEC-revision drop; consumers that only trust human-curated edges use `algo_provenance_allowlist=[human-curated]` as a valid value regardless of format finalization."

The "forthcoming algo-registry SPEC-revision drop" wording is present at the cited line. AC 12 promises to replace it with a cross-reference to §4.3's committed format (`<algo-name>@<semver>` or `human-curated`). Grounded. **Pass.**

Note: SPEC.md:255 also carries an equivalent stale-forthcoming note inline in the §3.1.3 sub-axis registry table for `trust.algo_provenance_allowlist`: "*entry format defined in a forthcoming algo-registry SPEC-revision drop*". AC 12 wording specifies "§3.1.3 trust sub-axis behavioral rules note" (matching line 273); the table-row note at line 255 is a SECOND occurrence the builder must also update for consistency. This is captured as Advisory A1 below (mechanical sibling-cleanup; AC 12 is fine as written but builder should sweep both).

### D. §4.3 current 9-line stub state (AC 5 grounding)

SPEC.md:510-518 contains the current §4.3:

```
### §4.3 Algorithm registry — pluggable per dev decision (§8.4 lighter-touch)

The rebuild **does not lock specific algorithms in the SPEC**. The SPEC names the contract (edges + concept nodes + algo_provenance field) and the registry API. Consumers pick algorithms per edge-type:

- A code-research-flow consumer might plug `embedding-cosine@v0.x.y` for code-paper edges.
- A multi-domain research consumer might plug `concept-tag-coverage@v0.x.y` for paper-paper edges.
- A code-aggregation consumer might plug a custom `function-rename-detector` for code-code edges.

The rebuild ships defaults per relation_kind (named in rebuild-drop SKETCHes, NOT in this SPEC) but the registry stays open. Algorithm choice is rebuild-drop scope, not SPEC scope.
```

Nine lines as the planner claims. AC 5 promises substantial expansion into §4.3.1 + §4.3.2 + §4.3.3 with each sub-section enumerating specific fields. **Pass.**

### E. §4.2 current content (AC 2 + AC 3 + AC 4 grounding)

SPEC.md:461-469 confirms §4.2 carries `concept_id`, `domain`, `aliases`, `provenance` only. NO `slug`. NO `external_refs`. The existing `aliases` line (SPEC.md:468) — "`aliases` — synonym list for matching." — matches the planner's framing in droplet scope item 2 (PLAN.md:52) that `aliases` remains as backward-compat synonym list AND is complemented by the new `kind=ConceptAlias` graph-node pattern. AC 4 verifies the existing `aliases` is NOT removed but extended. **Pass.**

### F. §4.10 sparse text (AC 8 grounding)

SPEC.md:554-558 contains the current §4.10 — five lines describing cross-graph concept joins. AC 8 promises full hybrid canonical-ID mechanism with slug-as-primary-ID, slug generation rule, alias-table graph-node pattern, external_refs map, cross-artifact join semantics, consumer-curatable pattern. The replacement scope is large but the AC is testable (each bullet is yes/no-checkable in SPEC.md text). **Pass.**

### G. §4.1 edge-level vs §4.1.1 node-level distinction (AC 6 grounding)

- **Edge-level** `algo_provenance` is at SPEC.md:430 — "`algo_provenance` — the algorithm that COMPUTED the edge (e.g. `embedding-cosine@v0.3.1`, ..., `human-curated`)." On every cross-artifact edge.
- **Node-level** `enrichment_algo_provenance` is at SPEC.md:442 + 453 — a 5-sibling-predicate family on enriched nodes; `enrichment_algo_provenance` is "string pointer to the algorithm registry entry (per §4.3)".

These are genuinely distinct: different graph elements (edge vs node), different field names (`algo_provenance` vs `enrichment_algo_provenance`), same registry pointer semantics. AC 6's claim that §4.3 must "explicitly distinguish edge-level algo fields from node-level `enrichment_*` predicates — NO conflation" is grounded in real prior-drop content. **Pass.**

### H. `output_mode` + `model_keypath` ownership claims (AC 5, Notes §2 rows 3-4)

- **`output_mode`** — OWNERSHIP_CONTRACT.md:76 explicitly allocates the algo-entry field shape to 5.6 with dispatcher behavior (§7.6) to 5.7. Planner's droplet scope item 3 (PLAN.md:68) correctly limits 5.6 to field shape + cross-ref to §7.6. **Pass.**
- **`model_keypath`** — OWNERSHIP_CONTRACT.md:77 explicitly allocates the algo-entry field shape to 5.6 + storage to 5.5 + resolution semantics to 5.7. Planner's droplet scope item 3 (PLAN.md:69) correctly limits 5.6 to field shape + cross-ref to §7.7. **Pass.**

### I. `models.<algo_id>` cascade keypath family availability (5.5 dependency)

SPEC.md:313-315 — under §3.1.15 — confirms `models.<algo_id>` cascade keypath family is already landed (5.5 closed 2026-05-15 per parent PLAN.md:65). Planner's blocker bullet on `Blocked by: 5.5` (PLAN.md:4) resolves correctly. **Pass.**

### J. Concurrent-by-construction cross-ref discipline (AC 7 + AC 10)

OWNERSHIP_CONTRACT.md:142 + 143 lists "Algorithm registry invocation" and "Shadow create / merge / delete operations" in the mandatory §1.1.17 / §7 cross-ref list. AC 7 + AC 10 enforce both. Planner droplet scope items 3 + 4 inline the cross-refs ("Algorithm registry invocation runs per §1.1.17 and §7" PLAN.md:70; "Shadow create, merge, and delete operations run per §1.1.17 and §7" PLAN.md:74). **Pass.**

### K. Library choice — stdlib only for `internal/algoregistry/` (Notes §6)

Planner commits stdlib Go maps + `sync.RWMutex` for the registry (PLAN.md:139). Behavior contract per §4.3.3 (PLAN.md:63-70):

- Registration via `init()` side-effect — stdlib `init()` guarantee suffices; no library needed.
- Lookup by `(name, semver)` returning entry or `ErrAlgoNotFound` sentinel — plain `map[key]entry` + RWMutex covers this.
- Version lifecycle (immutable history + deprecation flag) — append-only map entries; flag is a struct field. No library needed.
- Replay flag (`replayable: bool`) — struct field; trivially stdlib.

Stdlib is genuinely sufficient for the behavior contract as stated. **Pass.** (Builder remains free to revisit at DROP_8 implementation time if a real need surfaces, per the standing rebuild-drop scope rule.)

### L. Multi-level decomposition discipline

This is a one-droplet sub-drop (5.6.1). No further sub-planning is needed; the drop is already at the leaf granularity. The 4-amendment-site structure within a single droplet matches the 5.X sibling sub-drops' pattern (5.5 similarly bundled cascade-section additions into a single markdown-amendment droplet). Sizing is appropriate for markdown-only work. **Pass.**

---

## Advisories (non-blocking; recommend builder absorb)

### Advisory A1 (informational) — sibling stale-forthcoming note at SPEC.md:255

AC 12 specifies "§3.1.3 trust sub-axis behavioral rules note" (line 273). SPEC.md:255 carries the SAME stale "forthcoming algo-registry SPEC-revision drop" wording inline in the §3.1.3 sub-axis registry table-row Notes column for `trust.algo_provenance_allowlist`:

> `... entry format defined in a forthcoming algo-registry SPEC-revision drop`

A consistency-conscious builder will sweep both sites in one pass. AC 12 is not under-specified — it correctly names line 273 — but a second AC (or an expansion of AC 12 wording) would catch the table-row cousin. **Recommendation:** broaden AC 12 to "all stale `forthcoming algo-registry SPEC-revision drop` references in §3.1.3 (sub-axis registry table row at line 255 + trust behavioral rules at line 273)" so QA's yes/no check covers both sites.

Severity: minor. Falls under the "no silent drift" principle; not a load-bearing planning gap.

### Advisory A2 (informational) — §3.8 heading-shape convention

The planner's droplet scope item 4 (PLAN.md:73) titles the new section "§3.8 — New section: Shadow-graph implementation strategy". Existing §3.X sibling sections use `### 3.X Title` heading (without `§` prefix at section-level); §3.1.X sub-clauses use `### §3.1.X Title`. Builder should commit a heading style consistent with the existing §3.X siblings (i.e. `### 3.8 Shadow-graph implementation strategy` — no leading `§`).

This is a presentation choice; the planner's specification is unambiguous in CONTENT. **Recommendation:** orchestrator brief to builder explicitly names the heading shape OR builder follows existing §3.2 / §3.3 / ... section-style convention by default. Not an AC adjustment.

Severity: minor. Tidiness only.

### Advisory A3 (informational) — Notes §2 row 7 informational mention has no AC

The pre-flight context (dev acceptance) says "per-artifact algo registry scoping: keep as informational mention in §4.3, defer full mechanics to DROP_8." Notes §2 row 7 (PLAN.md:116) routes this as "Informational — not a blocking obligation." However, AC 5 (PLAN.md:85) does NOT enumerate "per-artifact-scoping informational mention" among the §4.3 expansion items. If the builder skips the informational mention entirely, no AC catches it.

**Recommendation:** orchestrator's discuss-phase brief includes an explicit "include one-sentence informational mention in §4.3 that algorithm registrations may be per-artifact-scoped at L3" instruction OR AC 5 is expanded to add a yes/no checkable bullet for the informational mention. Either path closes the gap.

Severity: minor. The dev's intent is "mention only, mechanics later"; a one-sentence mention is trivial for builder to land but easy to forget without an AC anchor.

---

## Confirmation of pre-flight no-flag directives

- **U1 (§1.1.19 algo replay invariant)** — Notes §1 (PLAN.md:103) hands the pin/no-pin decision to builder with explicit criteria ("If builder judges yes, pin §1.1.19 and add the falsifiable form. If no, §4.3 carries it as plain text."). Criteria are well-specified. **Not flagged.**
- **U2 (§4.11 cross-ref to §4.10 slug semantics)** — Notes §4 (PLAN.md:127) routes to DROP_5b retroactive. **Not flagged.**
- **U3 (per-artifact algo registry scoping)** — Pre-flight directive accepted as informational mention only; full mechanics deferred to DROP_8. Planner's framing in Notes §2 row 7 matches. Captured ONLY as Advisory A3 above (AC anchor gap), not as a scope-depth gap.

---

## Closing certificate

- **Premises:** every AC must be yes/no-verifiable; every cross-cut claim must be backed by an actual prior-drop or OWNERSHIP_CONTRACT entry; numbering slots must be genuinely free; cited line references must resolve.
- **Evidence:** all 12 ACs trace to specific SPEC.md / OWNERSHIP_CONTRACT.md / parent PLAN.md content; §1.1.18 and §3.8 slots confirmed free; SPEC.md:255 + 273 + 304 + 313 + 442 + 468 + 510-518 + 554-558 + 787 all resolve to claimed content.
- **Trace or cases:** every "active verification" task 1-8 from the orchestrator brief executed; all confirmed grounded.
- **Conclusion:** PASS. Three minor advisories (A1 + A2 + A3) recommended for absorption into the builder brief at Phase 3 cleanup but none block plan acceptance.
- **Unknowns:** none routed back. The three advisories are not Unknowns — they are recommendations within current evidence.

## Hylla Feedback

None — Hylla MCP was not used in this review (all evidence came from direct Read of SPEC.md / OWNERSHIP_CONTRACT.md / parent PLAN.md, which is correct for markdown-only verification per project rule "Non-Go code: use Read, Grep, Glob, Bash directly. Hylla doesn't cover non-Go files.").
