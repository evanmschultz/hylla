# DROP_5b — Plan-QA Falsification (Round 1)

**Verdict:** fail
**Round:** 1
**Reviewer:** go-qa-falsification-agent
**Date:** 2026-05-15
**Plan under review:** post-R2 (`PLAN.md` rev 2026-05-15) — 6 droplets 5b.1–5b.6 sequential chain.

---

## §1. Independent rg-verified baselines

Recomputed from current SPEC.md (1752 lines; planner cited 1670+ but file grew during 5.4–5.7 close).

| Pattern | This-review count | Planner Notes §7 count | Verdict |
|---------|-------------------|------------------------|---------|
| `DROP_5b retroactive` in `OWNERSHIP_CONTRACT.md` | 13 | 13 (12 in scope + row 70 routed to 5c) | match |
| `wails` case-insensitive in `SPEC.md` | 14 | 14 | match |
| `Logger` in `SPEC.md` | 1 (SPEC:156) | 2 (SPEC:156 + SPEC:175 adapters list) | NIT — planner counted `observability/logger` adapter at :175 too; that match is `logger` lowercase substring, still consistent |
| `log/slog` in `SPEC.md` | 0 | 0 | match |
| `slog` case-insensitive in `SPEC.md` | 0 | (implied 0) | match |
| `§1.1.17` in `SPEC.md` (literal `§`-form) | 25 | ~25 | match |
| `§1.1.19` in `SPEC.md` | 0 | 0 | match — slot free |
| `§2.6` literal in `SPEC.md` | 0 | 0 | match for cross-ref count; **see CE-1 — does NOT mean header slot is free** |
| `§11.11` literal in `SPEC.md` | 0 | (implied 0 — said "next-available") | match for cross-ref count; **see CE-2 — does NOT mean header slot is free** |
| `### 2.6` header in `SPEC.md` | 1 (SPEC:181 "Error contracts") | NOT audited | **CE-1 surface** |
| `### 11.11` header in `SPEC.md` | 1 (SPEC:1670 "Parallel vs sequential") | NOT audited as a header check | **CE-2 surface (mitigated, see CE-2 below)** |
| `node_language` in `SPEC.md` | 2 (SPEC:511, :513) | 2 | match |
| `code\.GoBlock` in `SPEC.md` | 0 | 0 | match |
| `enrichment_status` in `SPEC.md` | 0 | 0 | match |
| `[FUTURE §4.1.1-status]` in `SPEC.md` | 1 (SPEC:1328 vicinity) | 1 | match |
| `forthcoming GDD-primitives` in `SPEC.md` | 1 (SPEC:246) | 1 | match |
| `hylla-applied-with-tests` in `SPEC.md` | 1 (SPEC:25, §1.1.3 prose) | 1 | match |
| `IDBuilder` / `BuildID` / `TailSymbolFor` in `SPEC.md` | 0 / 0 / 1 (SPEC:1223) | 0 / 0 / 1 | match |
| `DepManifestParser` / `StdlibDetector` in `SPEC.md` | 1 / 1 (both at §6.7) | 1 / 1 | match |

**Findings of rg discipline**: the planner's `rg "§N\.X"` audits all use the `§`-prefix literal-symbol form, which catches CROSS-REFERENCES (e.g. "see §2.6" in prose) but does NOT catch SECTION HEADERS (which use the `### 2.6` form — no `§` symbol in the heading itself). Two slot-availability claims rest on this incomplete sweep — see CE-1 and CE-2.

---

## §2. Counterexamples

### CE-1 — §2.6 slot collision (CONFIRMED, HIGH, unmitigated)

**Claim under attack**: Droplet 5b.6 Part B explicitly directs: *"Builder adds NEW §2.6 'Rebuild Logger port specification' (after existing §2.5 'Public service entrypoints')."* Notes §7 audit table claims: *"§2.6 in SPEC.md = 0 — Next available §2.X slot (§2.5 at SPEC:164 is last §2 subsection)."* AC 4 of 5b.6 reads: *"`rg `§2\.6` SPEC.md` returns ≥1 match — new Logger port specification section exists."*

**Counterexample**: SPEC.md §2 currently has 8 subsections, not 5. Header-form check `rg -n "^### 2\." SPEC.md` returns:
- `SPEC:72  ### 2.1 CLI subcommands + flags + config fields`
- `SPEC:104 ### 2.2 MCP tools`
- `SPEC:131 ### 2.3 TUI screens`
- `SPEC:150 ### 2.4 `internal/ports/*` interfaces`
- `SPEC:164 ### 2.5 Public service entrypoints`
- **`SPEC:181 ### 2.6 Error contracts`** ← OCCUPIED
- **`SPEC:187 ### 2.7 Magefile target surface`** ← OCCUPIED
- **`SPEC:199 ### 2.8 Non-Go contract artifacts`** ← OCCUPIED

The planner's claim that "§2.5 is last §2 subsection" is false. §2.6, §2.7, §2.8 already exist. Builder following the plan as written would either (a) overwrite the existing §2.6 "Error contracts" prose, destroying ~5 lines of error-contract content that §3 cross-references, OR (b) create a duplicate `### 2.6` heading producing two same-numbered subsections (invalid markdown TOC), OR (c) silently renumber existing §2.6/§2.7/§2.8 to §2.7/§2.8/§2.9 plus update all cross-references — large unannounced surface change outside the droplet's declared scope.

**Repro for builder**:
```
rg -n "^### 2\." SPEC.md
```
Returns 8 lines; planner's audit assumes 5. AC 4 (`rg "§2\.6" SPEC.md ≥ 1`) is degenerate — a builder can satisfy it by creating a `### 2.6 Rebuild Logger port specification` heading that COLLIDES with the existing one, producing a structurally-broken SPEC that satisfies the literal AC count.

**Severity**: HIGH. SPEC numbering is load-bearing — §3 cross-references touch §2 sub-sections; renumbering without sweep would orphan refs. Builder needs new placement guidance (e.g. §2.9 as next-truly-available) AND explicit instruction whether to renumber or extend.

**Mitigation routes**: orchestrator routes to planner for R3 revision. Recommended fix: place Logger spec at §2.9 (or as a new §2.X.1 sub-bullet under §2.4, since §2.4 is the existing port inventory); explicit "§2.6/§2.7/§2.8 are OCCUPIED — do NOT touch them" guard in Part B; AC 4 rewritten as `rg -n "Rebuild Logger port specification" SPEC.md ≥ 1` instead of slot-anchored.

---

### CE-2 — §11.11 slot framing-ambiguity (CONFIRMED, MEDIUM, partially mitigated)

**Claim under attack**: Droplet 5b.6 Part A says *"§11.11 (SPEC:1670-1677) names only intra-Track-1 parallel-eligible work"* and *"Builder adds: ... A `Track 2 (Hylla FE, parallel with Track 1)` block in §11.11 listing DROP_6F..."* The Notes §7 audit-table line `§11.11 = 0` is paired with the prose `"§11.10 heading present (SPEC:1649) but not cross-referenced elsewhere"` — implying §11.11 is parallel to that framing.

**Counterexample**: `rg -n "^### 11\." SPEC.md` shows §11.11 IS already occupied at SPEC:1670 — `### 11.11 Parallel vs sequential`. There is also `### 11.12 Forward-only ingest invariant carries through` at SPEC:1679. The audit-table cell `§11.11 = 0` measures literal-`§`-form cross-references (zero anchor sites cite "§11.11"), NOT header-slot availability.

The planner's Part A scope IS consistent with adding content INSIDE existing §11.11 (the existing section is titled "Parallel vs sequential," which is conceptually a fit for the parallel-track addition). AC 1 (`Track 1|Track 2 ≥ 2 matches`) and AC 3 (`DROP_6F|DROP_7F|DROP_8F ≥ 3 matches`) can be satisfied by ADDING text inside §11.11, not by creating a new section.

But the phrasing *"§11.11 names only intra-Track-1 parallel-eligible work"* + *"Track 1 header added alongside the new Track 2 header for symmetry"* suggests the planner thought the existing content would be wrapped under a new "Track 1" heading. That is a non-trivial restructure of an existing section, not a content append. Build-QA falsification will flag if the builder edits restructure rather than append.

**Severity**: MEDIUM. Partially mitigated by §11.11's topic-fit ("Parallel vs sequential" already covers parallel-eligible work), but the planner's framing leaves ambiguity about whether §11.11's existing content gets re-wrapped under a "Track 1" sub-header — restructure vs append matters.

**Mitigation routes**: planner R3 clarifies AC: "Add a `**Track 2 — Hylla FE (parallel with Track 1)**` bold-label block AT THE END of existing §11.11; do NOT restructure existing bullets under a new `Track 1` sub-header — the existing bullets implicitly ARE Track 1." Then re-anchor instruction in AC 9 must explicitly include §11.11 (it already does).

---

### CE-3 — REFINEMENTS.md DROP_5b deferrals 5.3 + 5.7 not absorbed (CONFIRMED, LOW-MEDIUM, unmitigated by current scope)

**Claim under attack**: Planner R2 absorbed `REFINEMENTS.md` DROP_5.1 entry (line 84) into droplet 5b.6, treating it as the complete REFINEMENTS-side absorption. Notes §7 Authority Source quotes REFINEMENTS.md:82-85 verbatim.

**Counterexample**: REFINEMENTS.md contains additional explicit DROP_5b-deferred items the planner did NOT absorb:

1. **REFINEMENTS.md:41** (DROP_5.3 section, *"Post-MVP — Dep-tracking + dead-code + classifier ecosystem"* group, last bullet):
   > **DROP_5b SPEC sentinel pattern improvements** — multiple sentinels in 5.1 / 5.2 SKETCH §13 have known over-breadth issues (A14 `\b5\.[1-9]\b` matches SPEC §-anchors not just drop-IDs; §14.15 `<name>@|semver` matches version_pin row legitimately). **DROP_5b retroactive sweep can tighten these patterns.** Not blocking 5.2/5.3 close.

This is an EXPLICIT "Fix in DROP_5b retroactive" deferral parallel in shape to the DROP_5.1 entry the planner did absorb. The planner's PLAN.md §1 (Scope) names *"REFINEMENTS.md DROP_5.1 / 5.3 / 5.7 entries flagging retroactive obligations (cross-reference; many overlap with OWNERSHIP_CONTRACT rows)"* but the actual droplet 5b.6 scope only covers the DROP_5.1 entry.

2. **REFINEMENTS.md:50** (DROP_5.3 group, "Hexagonal violation fix is DROP_6+ precondition") — this entry says "Lands as DROP_5c new dedicated sub-drop OR DROP_5b retroactive scope — dev decides." Per dev decision recorded in PLAN.md §1 ("Row 70 (hexagonal violation fix) is OUT OF 5b SCOPE — routed to DROP_5c"), this IS resolved as out-of-5b — OK. **No CE here.**

3. **REFINEMENTS.md:53** (Per-language IDBuilder refactor — DROP_5b retroactive) — absorbed via droplet 5b.1. **No CE here.**

4. **REFINEMENTS.md:54** (`code.Block` decomposition — DROP_5b retroactive) — absorbed via droplet 5b.2. **No CE here.**

5. **REFINEMENTS.md:64** (DROP_5.3 group, §6.2 ↔ §4.2.1 doc-namespace reconciliation deferred to DROP_5b retroactive) — absorbed via droplet 5b.3. **No CE here.**

6. **REFINEMENTS.md:71** (DROP_5.7 group, CE-R1.1 root-cause lesson — *"Apply to future renumber-sweep SKETCHes (DROP_5b retroactive + post-DROP_5 SPEC-revision drops)"*). This is a discipline lesson for planning + falsification process, not a SPEC-text deferral. Not a CE if treated as process-only.

7. **REFINEMENTS.md:78** (DROP_5.6 group, OWNERSHIP_CONTRACT staleness discipline — *"DROP_5b retroactive planner absorbs the accumulated cleanup as part of its Phase 1 audit"*) — absorbed via planner's Phase 1 audit table (annotations on rows 51 + 52). **No CE here.**

**Net residual CE**: REFINEMENTS.md:41 (sentinel-pattern-tightening) is an explicit DROP_5b-deferred item the planner R2 missed.

**Severity**: LOW-MEDIUM. The deferral itself is annotated *"Not blocking"* in the source — explicitly NIT-priority. But (a) it IS a 5b-routed item the planner's stated scope SHOULD absorb (PLAN.md §1 source-of-truth list names REFINEMENTS DROP_5.3 entries), and (b) leaving it unrouted means a future SPEC-hygiene drop has to re-discover it, repeating the OWNERSHIP_CONTRACT staleness pattern REFINEMENTS:78 explicitly warns against.

**Mitigation routes**:
- (preferred) planner R3 adds a 5b.7 mini-droplet "Tighten 5.1/5.2 SKETCH §13 sentinel patterns (REFINEMENTS:41)." Estimated scope: low — touches `workflow/drops/DROP_5.1*/SKETCH.md` + `DROP_5.2*/SKETCH.md` sentinel sections only; no SPEC.md edits. Probably 1 builder round, ≤30 LOC of text changes.
- (acceptable) explicit DEFERRAL row in PLAN.md Notes acknowledging REFINEMENTS:41 stays deferred to a post-DROP_5 SPEC-hygiene drop, with rationale "scope creep, sentinel tightening doesn't unblock DROP_6+."
- (NOT acceptable) silently leaving it unrouted — that's exactly the staleness pattern the falsification round is meant to catch.

---

### CE-4 — §1.1.19 placement re-anchor instruction missing from AC 9 (CONFIRMED, LOW, easily mitigated)

**Claim under attack**: Droplet 5b.6 Part B says *"Builder adds NEW §1.1.19 hard invariant: 'Logger backed by stdlib `log/slog`...'"* AC 9 says: *"Builder re-anchors against current §11.10, §11.11, §2.4, §2.5 positions after 5b.5's edits (do NOT rely on pre-5b-5 line numbers 1649, 1670, 150, 164 literally — re-read to find current positions)."*

**Counterexample**: AC 9's re-anchor list names §11.10 / §11.11 / §2.4 / §2.5 — but OMITS §1.1.18 (the anchor for §1.1.19 placement). §1.1.18 lives in SPEC §1.1 hard-invariants list (currently at SPEC.md:43, but droplet 5b.5 may shift line numbers in §1.1.X via its anchor additions to §1.1.7 / §1.1.16). Builder following AC 9 verbatim has no instruction to re-anchor §1.1.18 before appending §1.1.19.

**Severity**: LOW. The omission is a re-anchor-instruction-completeness gap, not a SPEC-correctness gap. A builder with general planner-cascade discipline will re-anchor §1.1.18 anyway. But the AC's defensive-instruction completeness is the falsification baseline.

**Mitigation**: AC 9 amended to read *"...re-anchors against current §1.1.18, §11.10, §11.11, §2.4, §2.5..."* — one-word fix.

---

### CE-5 — Row 52 LANDED verdict scope ambiguity (REFUTED — verdict survives attack)

**Claim under attack**: Planner marks row 52 (Multilingual single-doc handling — per-language sub-nodes) as **LANDED** and strikes from 5b scope, on the rationale that the 5b-specific obligation reads `(schema locked; language field on node shape)` and SPEC:513 satisfies that.

**Attack**: Row 52's broader content describes the RESOLUTION (2026-05-12: structural ingestion emits separate tier-1 nodes per language section; each node has single `language` value; cross-language coherence via 5.6 canonical-ID). Does any SPEC text describe the structural-ingestion-emits-per-language-section behavior? If not, the resolution PATTERN is unspecified in SPEC.

**Evidence search**:
```
rg -in "multilingual|multi-language|per-language sub-node|language section" SPEC.md
```
Returns 0 matches. SPEC has NO text describing per-language sub-node emission from a multilingual single doc.

**Refutation**: Row 52's 5b-specific obligation, IN ITS OWN TEXT, is `(schema locked; language field on node shape)`. The behavioral semantics — *detection sophistication phases — directory heuristic MVP → cheap-LLM post-MVP* — are routed in the same row to "future doc-adapter drops." The planner's annotation on row 52 (LANDED VIA §4.2.1 SPEC.md:513 — schema-lock obligation satisfied; behavioral per-language-sub-node semantics belong to future doc-adapter drops per row's own text) faithfully tracks the row's two-part obligation split. The 5b portion IS schema-lock-only; the behavioral portion IS future-doc-adapter scope. Adding behavioral SPEC prose now would be scope expansion beyond row 52's 5b-stated obligation — the YAGNI ruling in PLAN.md Notes §3 is well-reasoned.

**Verdict**: REFUTED. Row 52 LANDED verdict survives.

---

### CE-6 — Row 51 PARTIAL verdict §6.5 obligation scope (REFUTED — verdict survives attack with one prose-sharpening NIT)

**Claim under attack**: Planner marks row 51 PARTIAL with §4.2 LANDED (via `node_language` at SPEC:513) and §6.5 catalog amendment STILL OWED in droplet 5b.3. AC for 5b.3 (row 51 piece): *"Add a short sentence or parenthetical to §6.5 cross-referencing `node_language` and clarifying the code-vs-human language value dual use."*

**Attack**: §6.5 (SPEC.md:1046-1054) is a programming-language-set section ("12 MVP languages + 8 post-MVP languages"). Adding human-language clarification feels topic-mismatch — §6.5 is structurally about CODE-LANGUAGE adapters (grammars, structural mappers, enrichment hooks, ref resolvers), not human-language ingest.

**Evidence**: Read SPEC.md:1046-1054:
- `§6.5 Language set — 12 MVP languages + 8 post-MVP languages`
- Body: 12 MVP code languages (Go, TS, JS, Python, Rust, Java, C, C++, C#, Swift, Kotlin, Ruby); 8 post-MVP code languages; always-supported markup/data formats (Markdown, HTML, JSON, YAML, TOML, SQL, plain text); MVP rationale.

§6.5 has ZERO content about human languages (`en`, `es`, `zh`) — those are doc-side node attributes per row 51's framing. The planner's AC for 5b.3 routes the human-language note INTO §6.5, which is a programming-language section.

**Refutation**: OWNERSHIP_CONTRACT row 51 explicitly names *"§6.5 amendment"* as the 5b obligation, and the row's framing is *"programming language (`go`, `python`, etc.) for code-corpus nodes + human language (`en`, `es`, `zh`, etc.) for doc-corpus nodes."* The 5b.3 AC (*"clarifying the code-vs-human language value dual use"*) maps to a one-sentence cross-reference inside §6.5 — that IS the row's intent. Topic-mismatch concern is real but the obligation is stated; planner is faithful.

**One prose-sharpening NIT (not a CE)**: AC for 5b.3 row 51 piece allows two placements ("after the MVP language list (line 1048 vicinity) or as a note after the rationale sentence (line 1054 vicinity)"). Either is acceptable. The note should be in a "**Cross-reference**:" prose form to make clear §6.5 stays a code-language section with a clarifying pointer to the cross-corpus dual use, not a renamed-to-include-human-languages section. Builder discretion is fine here; no plan revision needed.

**Verdict**: REFUTED. Row 51 PARTIAL verdict survives.

---

### CE-7 — Cross-droplet line-number drift attack (REFUTED — re-anchor discipline in droplet ACs is uniform)

**Attack**: 5b.1 adds 4 bullets to §6.1 (shifts SPEC line numbers from line 932 onward). 5b.2 adds §4.1.1 predicate + §4.2 prose (shifts §4.2.1+ line numbers). 5b.3 amends §6.2 + §6.5. 5b.4 amends §3.1.3. 5b.5 adds anchors to §1.1.7 / §1.1.16 / §3.1.3 Rules 4-6 / trust-rules. 5b.6 lands §1.1.19 + §2.6 + §11.10/§11.11 amendments. Does cross-droplet line drift break the planner's stated line numbers?

**Refutation**: Every droplet AC includes an explicit re-anchor clause:
- 5b.1 AC 6: *"Builder re-anchors against current §6.1 line range before editing"*
- 5b.2 AC 6: *"Builder re-anchors against current §4.1.1 and §4.2 positions"*
- 5b.3 AC 6: *"Builder re-anchors against current §6.2 table and §6.5 positions"*
- 5b.4 AC 5: *"Builder re-anchors against current §3.1.3 table row position"*
- 5b.5 AC 6: *"Builder re-anchors against current §1.1.7, §1.1.16, §3.1.3 positions"*
- 5b.6 AC 9: *"Builder re-anchors against current §11.10, §11.11, §2.4, §2.5 positions after 5b.5's edits"* (missing §1.1.18 — see CE-4)

The serial `blocked_by` chain (5b.1 → 5b.2 → … → 5b.6) plus uniform re-anchor discipline mitigates line-number drift. The sole gap is CE-4 (§1.1.18 omitted from 5b.6 AC 9 re-anchor list).

**Verdict**: REFUTED for cross-droplet drift broadly; the §1.1.18 omission is captured separately in CE-4.

---

### CE-8 — Wails paraphrase footprint attack (REFUTED — Part C scope correctly verifies and finds no remaining edit surface)

**Attack**: POLYGLOT_GDD_DESIGN_NOTES Part XVI specifies Wails commitments. Does SPEC already contain paraphrased Wails-related content (e.g. "desktop app framework" / "tray/menu integration" / "stil-swift sibling") that 5b.6 Part C's "verify-and-fix pass" would miss?

**Evidence**: `rg -in "wails" SPEC.md` returns 14 matches across §1.3, §1.4, §4.4, §4.5, §9.3, §10, §11.7, §11.8 — every Part XVI.8 SPEC amendment target is already absorbed (with the renumbering noted in CE-9 below). `rg -n "Electron" SPEC.md` returns 4 matches, all in parenthetical "(formerly designated Electron — superseded by Wails)" form (consistent with the planner's Notes §7 audit).

**Verdict**: REFUTED. Part C's verify-pass framing accurately reflects the current state. No standalone Electron mentions remain. The "verify before editing" instruction in AC 8 is sufficient guard.

---

### CE-9 — POLYGLOT Part XVI.8 §8.3/§10 numbering drift not flagged (REFUTED — already absorbed via 5.X close pre-5b)

**Attack**: Part XVI.8 (POLYGLOT_GDD_DESIGN_NOTES.md:1181-1192) lists Wails SPEC amendments naming `§8.3` (Solid/astro Electron + web FE consumer 3) and `§10` (Phase 2 product roadmap). The planner's audit cites §9.3 + §11.8 instead — does this mismatch indicate Part XVI.8 has stale section numbering the planner failed to surface as a 5b cleanup item?

**Evidence**: SPEC currently has:
- §8.3 = "Extensibility" (a quality-bar subsection — `### 8.3 Extensibility` at SPEC:1461)
- §9.3 = "Solid/astro Wails desktop + web (FE consumer 3 — build-order; primary UI architecturally)" at SPEC:1525
- §10 = "Cloud + auth boundary" at SPEC:1562
- §11.8 = "Product-phase split (Apple-native first; lykta styling deferred)" at SPEC:1638

The renumbering from Part XVI.8's §8.3 → current §9.3 and §10 (Phase 2 roadmap) → current §11.8 was done during DROP_5.1 / DROP_5.4 closes (when §-numbering shifted as DROP_5 sub-drops added §4.X and §5.X subsections). The current §9.3 title explicitly says "Wails desktop" and §11.8 says "Wails desktop + web rebuild target" — the Wails substitution into the renumbered targets DID land.

**Verdict**: REFUTED. The renumbering happened pre-5b and the Wails substitution is correctly in place. Part XVI.8's section-number references are stale but POLYGLOT_GDD_DESIGN_NOTES is not under 5b's edit scope (planner edits are confined to SPEC.md + OWNERSHIP_CONTRACT.md per PLAN.md §1). Could be flagged for a future hylla-planning doc-update drop, but is out of 5b scope.

---

### CE-10 — OWNERSHIP_CONTRACT row 51/52 annotation regression (REFUTED — annotations preserve row content)

**Attack**: Planner R1 added annotations to OWNERSHIP_CONTRACT rows 51 + 52 (per Notes §2: "Stale-row annotations applied"). Did the annotation regress original row content beyond the annotation? Did it strike rows that should stay for future doc-adapter drops to reference?

**Evidence**: Reading OWNERSHIP_CONTRACT.md rows 51 + 52 verbatim:
- **Row 51**: original text retained verbatim; new italic suffix appended: *(§4.2 obligation LANDED VIA 5.3 at SPEC.md:513 in §4.2.1; §6.5 catalog amendment STILL OWED — absorbs in 5b.3)*.
- **Row 52**: original text retained verbatim; new italic suffix appended: *(LANDED VIA §4.2.1 SPEC.md:513 — schema-lock obligation satisfied; behavioral per-language-sub-node semantics belong to future doc-adapter drops per this row's own text; 5b scope closed for this row)*.

Neither row's original semantic content was struck or destroyed. The annotation is additive italics, the canonical row content is preserved for future doc-adapter drops to consume. The 5b scope-closure language on row 52 ("5b scope closed for this row") is accurate — only the 5b-specific obligation is closed; the future-doc-adapter obligation remains routed as the row's body states.

**Verdict**: REFUTED.

---

### CE-11 — AC vagueness attack: degenerate-builder satisfaction (REFUTED for all rows EXCEPT 5b.6 AC 4 — see CE-1)

**Attack**: Can a degenerate builder satisfy any AC verbatim while missing design intent?

**Sweep**:
- 5b.1 AC 1-4 (rg ≥N counts): require ≥2 / ≥2 / ≥1 / ≥2 matches. Builder could add empty bullets (`- DepManifestParser`) without descriptions and satisfy the rg counts. BUT AC 5 requires *"prose bullet list (same style as existing 4 bullets); no Go code stubs"* — that gates style. Each of the 4 new bullets in the planner's Part-A prose already names what the port DOES. Acceptable.
- 5b.2 AC 1-6: similar pattern, gated by AC 5 (`code.GoBlock`, `code.PythonBlock`, `code.TSBlock` named as examples). Acceptable.
- 5b.3 AC 1-6: gated by AC 4 (predicate name `node_language` — Option K locked). Acceptable.
- 5b.4 AC 1-5: enum addition + note rewrite — terse but unambiguous; AC 3 explicitly requires `"landed in DROP_5.4"` text. Acceptable.
- 5b.5 AC 1-6: count-based + presence-based; AC 5 prohibits invariant-text restatement (per §6 discipline). Acceptable.
- **5b.6 AC 4 (`§2.6 ≥1 match`): DEGENERATE — see CE-1.** A builder can satisfy AC 4 by creating a `### 2.6 Rebuild Logger port specification` heading even though that COLLIDES with existing §2.6 Error contracts, producing structurally-broken SPEC.

**Verdict**: REFUTED for all ACs EXCEPT 5b.6 AC 4, which is the same surface as CE-1.

---

### CE-12 — `_BLOCKERS.toml` schema compliance (REFUTED)

**Attack**: Does the `_BLOCKERS.toml` file match WORKFLOW.md's canonical schema (lines 67-78)? Are all required keys present?

**Evidence**: Read `_BLOCKERS.toml`:
- 5 `[[blockers]]` entries (5b.2, 5b.3, 5b.4, 5b.5, 5b.6).
- Each entry has `node`, `blocked_by`, `reason` keys (matches canonical schema).
- 5b.1 correctly absent (first in chain — no blocker).
- File header matches the canonical comment block.

**Verdict**: REFUTED. Schema-compliant.

---

## §3. Summary

**Verdict: fail.**

Counterexample inventory:
- **CONFIRMED unmitigated**: 2 (CE-1 HIGH, CE-3 LOW-MEDIUM)
- **CONFIRMED partially mitigated by topic-fit**: 1 (CE-2 MEDIUM)
- **CONFIRMED LOW (one-word AC fix)**: 1 (CE-4 LOW)
- **REFUTED**: 8 (CE-5, CE-6, CE-7, CE-8, CE-9, CE-10, CE-11 except 5b.6 AC 4 surface, CE-12)

**Required revisions before plan-QA passes**:
1. **CE-1** (HIGH, blocking): droplet 5b.6 Part B + AC 4 must be re-grounded against actual §2.X header occupancy. Recommended fix: place Logger port at next-truly-available slot (likely §2.9) OR fold Logger detail into existing §2.4 port-inventory entry. Explicit guard against renumbering existing §2.6/§2.7/§2.8. AC 4 rewritten as content-bearing (`rg -n "Rebuild Logger port specification" SPEC.md ≥ 1`) instead of slot-anchored.
2. **CE-2** (MEDIUM, blocking on framing clarity): droplet 5b.6 Part A scope amended to say "ADD a Track-2 block AT THE END of existing §11.11; do NOT restructure existing bullets under a new Track 1 sub-header." AC 1 + AC 3 stay.
3. **CE-3** (LOW-MEDIUM, blocking on absorption-completeness): planner adds either (a) a 5b.7 mini-droplet absorbing REFINEMENTS.md:41 sentinel-pattern improvements, OR (b) an explicit deferral row in PLAN.md Notes naming REFINEMENTS:41 as routed to a post-DROP_5 SPEC-hygiene drop with rationale. Either is acceptable; silent omission is not.
4. **CE-4** (LOW, blocking on AC completeness): droplet 5b.6 AC 9 re-anchor list amended to include §1.1.18.

**Hylla-side workflow note**: every CE in this round is markdown / SPEC-text related; no Go-code path. Hylla MCP not queried (out of scope per CLAUDE.md "Non-Go code" rule).

---

## §4. Hylla Feedback

N/A — this plan-QA round touched non-Go files only (SPEC.md, OWNERSHIP_CONTRACT.md, REFINEMENTS.md, _BLOCKERS.toml, drop-dir PLAN.md). Per project CLAUDE.md "Non-Go code (markdown, TOML, YAML, magefile, SQL, etc.): use Read, Grep, Glob, Bash directly. Hylla doesn't cover non-Go files," Hylla MCP was correctly bypassed and no Hylla-miss feedback applies.

---

## §5. Unknowns routed back to orchestrator

- **U-1**: dev-locked scope for REFINEMENTS.md DROP_5.3 / DROP_5.7 absorption — PLAN.md §1 names "REFINEMENTS.md DROP_5.1 / 5.3 / 5.7 entries" as source-of-truth inputs, but R2 dev decision (PLAN.md Notes §5 + §7 dev decision line) only locked the DROP_5.1 entry. Was the dev intent (a) absorb ALL three sections' DROP_5b-routed entries, or (b) explicitly only DROP_5.1, with 5.3/5.7 DROP_5b-routed entries silently dropped from this drop's scope? CE-3 routes this to orchestrator for clarification before planner R3 dispatches.
- **U-2**: §2.X renumbering policy — if dev confirms Logger MUST live at §2.6 per Part XV pattern (5-method Logger port, parallel structural position to §2.4 port inventory), CE-1 escalates to a full §2.6/§2.7/§2.8 renumber sweep with cross-reference audit. This is a substantially larger scope (~5-10 cross-ref sites). Orchestrator routes the slot-placement decision to dev before planner R3.

---

## §6. Closing certificate

- **Premises**: planner R2 claimed (a) all 12 DROP_5b retroactive rows in OWNERSHIP_CONTRACT.md are audited and routed; (b) §1.1.19 / §2.6 / §11.11 are next-available slots; (c) REFINEMENTS.md DROP_5.1 entry is the complete REFINEMENTS-side absorption; (d) cross-droplet line-number drift is mitigated by uniform re-anchor discipline; (e) Wails footprint is verified-and-stable; (f) row 51 + 52 verdicts are evidence-grounded.
- **Evidence**: independent rg sweeps (this review §1 table) confirm 13/14 planner-stated counts; reveal 2 slot-availability claims rest on incomplete `§`-form sweeps that miss `### N.M` header form; reveal 1 unabsorbed REFINEMENTS.md DROP_5.3 entry.
- **Trace or cases**: 12 attack vectors enumerated as CE-1 through CE-12; 4 CONFIRMED, 8 REFUTED.
- **Conclusion**: FAIL — 4 confirmed counterexamples require planner R3 revision; CE-1 (§2.6 slot collision) is HIGH-severity blocking.
- **Unknowns**: U-1 (REFINEMENTS.md DROP_5.3/5.7 scope intent), U-2 (§2.X renumbering vs alternate-slot policy) routed to orchestrator.
