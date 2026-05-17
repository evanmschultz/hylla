# DROP_5b — DROP_5 retroactive cleanup sweep (markdown-only)

**State:** done
**Blocked by:** 5.6 (closed 2026-05-15)
**Paths (expected):** `SPEC.md` (worktree root; markdown-only amendments) + `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` (planner-permitted edits to mark stale rows + strike obsolete cross-refs as part of Phase 1 cleanup audit)
**Packages (expected):** — (no Go code in 5b; Go-code retroactive routed to DROP_5c)
**PLAN.md ref:** `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` → 5b row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-15
**Closed:** 2026-05-16

## Scope

Audit + absorb the `DROP_5b retroactive` rows in `OWNERSHIP_CONTRACT.md` §1 that accumulated during 5.1-5.7 sub-drops. Planner Phase 1 has TWO conjoined responsibilities:

1. **Cleanup audit pass (FIRST)** — for EACH of the 12 markdown `DROP_5b retroactive` rows in OWNERSHIP_CONTRACT.md (rows 51, 52, 57, 58, 67, 71, 72, 73, 75, 78, 79, 80), classify status:
   - **(a) ALREADY LANDED** — verify against current SPEC.md by `rg`/`Read`; mark row stale in OWNERSHIP_CONTRACT and STRIKE from 5b scope. Example: row 51 `node_language` is at SPEC.md:513 in §4.2.1 universal predicate set via 5.3 — verify whether the §4.2 obligation is satisfied by §4.2.1 inheritance AND whether the §6.5 catalog obligation is still pending.
   - **(b) PARTIALLY LANDED** — note which sub-obligation still owes work; include only that piece in 5b scope.
   - **(c) STILL NEEDED** — include full obligation in 5b scope.

2. **Decompose still-needed items into droplets (SECOND)** — respecting SPEC.md single-file serialization. Per `PARALLELIZATION_QA_FALSIFICATION.md` CE-5: builders must run SEQUENTIAL AND re-anchor against current SPEC.md before each Edit, because prior builders' line-number citations in OWNERSHIP_CONTRACT shift as edits land. Droplets may group by SPEC §-section for logical clarity but all 5b droplets share SPEC.md → all carry explicit `blocked_by` to the prior droplet.

**Per dev decision 2026-05-15**:
- **Option K** — `node_language` predicate name is RETAINED (one universal field for both code and human language values). If row 51 audit finds remaining work, planner may recommend a SPEC.md:513 prose sharpen to disambiguate code-vs-human language values inline. NO rename to `code_language` or split into separate predicates.
- **Row 70 (hexagonal violation fix) is OUT OF 5b SCOPE** — routed to DROP_5c (separate Go-code retroactive sub-drop). Planner does NOT include row 70 in 5b droplet decomposition.
- **Planner-permitted edits to OWNERSHIP_CONTRACT.md** as part of cleanup audit (mark stale rows, strike obsolete cross-refs). This is an exception to the usual "planner edits PLAN.md only" rule, scoped to this cleanup sub-drop.

**Source-of-truth inputs**:
- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` §1 — all 13 `DROP_5b retroactive` rows (12 in 5b scope; row 70 → 5c).
- `workflow/drops/DROP_5_SPEC_REVISION/PARALLELIZATION_QA_PROOF.md` + `PARALLELIZATION_QA_FALSIFICATION.md` — finds the exact 13-row count + the audit-pass requirement.
- `REFINEMENTS.md` DROP_5.1 / 5.3 / 5.7 entries flagging retroactive obligations (cross-reference; many overlap with OWNERSHIP_CONTRACT rows).
- Current `SPEC.md` state post-5.6 close — every audit verdict must reference CURRENT SPEC, not pre-5.X snapshots.

After 5b closes: only DROP_5c (Go-code retroactive) + DROP_5 container-level QA pass remain before DROP_5 closes.

## Planner

### §1 Audit Table — 12 OWNERSHIP_CONTRACT rows

Evidence base: all verdicts backed by `rg` or `Read` tool calls against SPEC.md post-5.6 close.

| Row | Concept (abbreviated) | SPEC anchor checked | Verdict | Action | Evidence (file:line) |
|-----|----------------------|---------------------|---------|--------|----------------------|
| 51 | Language field at node level — §4.2 + §6.5 amendment | §4.2.1 + §6.5 | PARTIAL | §4.2 obligation LANDED (node_language at SPEC:513); §6.5 amendment STILL NEEDED | SPEC.md:511-513 (`node_language` in §4.2.1); SPEC.md:1046-1054 (§6.5 has zero `node_language` refs — rg: 2 matches total, both in §4.2.1 area) |
| 52 | Multilingual single-doc handling — schema + language field on node shape | §4.2.1 | LANDED | Strike from 5b scope. 5b obligation = "(schema locked; language field on node shape)" is satisfied by SPEC:513. Behavioral per-language-sub-node semantics belong to future doc-adapter drops per row's own text. | SPEC.md:513 (`node_language` predicate present); OWNERSHIP_CONTRACT.md:52 row's 5b column text confirms schema-lock as the 5b-specific obligation |
| 57 | DepManifestParser port — §6.1 adapter contract addition | §6.1 (lines 928-931) + §6.7 (line 1195) | PARTIAL → STILL NEEDED | `DepManifestParser` named at SPEC:1195 in §6.7 dep section but NOT in §6.1 bullet list. Ownership row says "retroactively into 5.1 §6.1 adapter contract" — §6.1 bullet addition still owes. | SPEC.md:928-931 (§6.1 lists 4 ports; DepManifestParser absent); SPEC.md:1195 ("named here; added retroactively to §6.1 adapter contract" annotation present) |
| 58 | StdlibDetector port — §6.1 adapter contract addition | §6.1 (lines 928-931) + §6.7 (line 1198) | PARTIAL → STILL NEEDED | Same pattern as row 57 — named at SPEC:1198 but not in §6.1 bullet list. | SPEC.md:1198 ("named here; added retroactively to §6.1 adapter contract"); §6.1 list confirmed absent |
| 67 | tail_symbol per-language derivation — §6.1 adapter contract + TailSymbolFor port | §6.1 (lines 928-931) + §6.7 (line 1223) | PARTIAL → STILL NEEDED | `TailSymbolFor(id)` mentioned at SPEC:1223 as "moves to per-language adapter contract" but NOT in §6.1 bullet list as a named port. | SPEC.md:1223 (TailSymbolFor mentioned; no §6.1 bullet); rg `tail_symbol.*derivation`: 1 match at SPEC:1223 |
| 71 | code.Block decomposition into language-neutral core + per-language extension types — §4.2 | §4.2 area | STILL NEEDED | Zero evidence of code.Block decomp / code.GoBlock / per-language extension types in SPEC. New §4.2 prose block needed. | rg `code\.Block`: 1 match (SPEC:1221, unrelated parent_id context); rg `GoBlock\|PythonBlock`: zero matches |
| 72 | IDBuilder port — §6.1 adapter contract | §6.1 | STILL NEEDED | `IDBuilder` / `BuildID` zero matches anywhere in SPEC. §6.1 bullet for per-language ID building strategy is entirely absent. | rg `IDBuilder`: 0 matches; rg `BuildID`: 0 matches; §6.1 bullet list has only Grammar/StructuralMapper/EnrichmentHooks/RefResolver |
| 73 | §6.2 Structural row doc-namespace reconciliation | §6.2 Structural table row (SPEC:965) | STILL NEEDED | SPEC:965 confirms Structural row uses unprefixed `Document, Section, Heading, Paragraph`. Must substitute `doc.Document, doc.Section, doc.Heading, doc.Paragraph`. | SPEC.md:965 (verbatim: `Document, Section, Heading, Paragraph`); rg `doc\.Document`: zero SPEC matches |
| 75 | enrichment_status predicate — §4.1.1 6th sibling predicate | §4.1.1 (SPEC:472-482) | STILL NEEDED | `enrichment_status` zero matches in SPEC. §4.1.1 has exactly 5 predicates (lines 477-481). `[FUTURE §4.1.1-status]` bracket at SPEC:1328 confirms slot is expected but not yet filled. | rg `enrichment_status`: 0 matches; SPEC.md:472-482 (5-predicate block confirmed); SPEC.md:1328 (`[FUTURE §4.1.1-status]` present) |
| 78 | hylla-applied-with-tests enum value in §3.1.3 | §3.1.3 table row (SPEC:246) | STILL NEEDED | SPEC:246 enum: `read-only-graph` / `shadow-metadata` / `hylla-applied` — no `hylla-applied-with-tests`. SPEC:25 names it in §1.1.3 prose as a planned future mode. | SPEC.md:246 (enum confirmed, 3 values only); SPEC.md:25 (`hylla-applied-with-tests` present in §1.1.3 prose) |
| 79 | §3.1.3 stale note cleanup (forthcoming GDD-primitives wording) | §3.1.3 table row note (SPEC:246) | STILL NEEDED | SPEC:246 note says "mode semantics defined in §1.1.3 by a forthcoming GDD-primitives SPEC-revision drop". 5.4 has landed; §1.1.3 prose (SPEC:19-27) now has the semantics. rg `forthcoming`: 1 match, this exact site. | SPEC.md:246 (verbatim stale text confirmed); rg `forthcoming`: 1 match at SPEC:246 only |
| 80 | §1.1.16 + §3.1.3 Rules 4-6 + §1.1.7 missing §1.1.17/§7 anchors | §1.1.16 (SPEC:41), §1.1.7 (SPEC:32), §3.1.3 Rules 4-6 (SPEC:267-269) | STILL NEEDED | Seven sites named in OWNERSHIP_CONTRACT §5 forward-pointer all lack §1.1.17/§7 anchors: §1.1.16 (SPEC:41), §1.1.7 (SPEC:32), §3.1.3 Rule 4 (SPEC:267), Rule 5 (SPEC:268), Rule 6 (SPEC:269), §3.1.3 trust sub-axis rules. Per §6 cross-ref discipline, all describe operation paths that must carry §1.1.17/§7 anchors. | SPEC.md:41 (§1.1.16 — no §1.1.17 ref confirmed by Read); SPEC.md:32 (§1.1.7 — no §1.1.17 ref); SPEC.md:267-269 (Rules 4-6 — no §1.1.17 ref) |

**Audit summary: 1 LANDED (row 52) | 1 PARTIAL with §4.2 LANDED + §6.5 still owed (row 51) | 10 STILL NEEDED (rows 57, 58, 67, 71, 72, 73, 75, 78, 79, 80 + row 51's §6.5 piece)**

---

### §2 Droplet Decomposition

All droplets share `SPEC.md` (single file, markdown-only). Sequential `blocked_by` chain enforced across all droplets. Builders must re-anchor against current SPEC.md line numbers before each Edit because prior builders' edits shift line-number positions.

**Droplet 5b.1 — §6.1 adapter contract: add DepManifestParser, StdlibDetector, IDBuilder, TailSymbolFor ports (rows 57, 58, 72, 67)**

- **Paths:** `SPEC.md`
- **Packages:** — (markdown-only)
- **Blocked by:** — (first in chain)
- **State:** done
- **Scope:** Add 4 new bullet items to the §6.1 per-language ingestion contract port list (currently at lines 928-931, 4 items: Grammar, StructuralMapper, EnrichmentHooks, RefResolver). Each new bullet follows the existing style (port name in backtick — one-line description).
  - `DepManifestParser` — reads dep manifests (go.mod, requirements.txt, Cargo.toml, etc.); emits Module nodes + declared-version `depends_on` edges (Pass 1 of §6.7 two-pass dep resolution).
  - `StdlibDetector` — classifies an import path as stdlib vs third-party per language; used by Pass 2 of §6.7 dep resolution.
  - `IDBuilder` — per-language ID construction; defines `BuildID(...)` using the language-specific separator convention (`.` for Python, `::` for Rust, `/` for Go package paths, etc.); implements §6.9 stable-slug-on-first-encounter at the per-language level.
  - `TailSymbolFor(id)` — per-language tail-symbol derivation from the node's ID; backing implementation for the `tail_symbol` field (SPEC:1223 establishes the pointer here).
- **Acceptance criteria:**
  1. `rg "DepManifestParser" SPEC.md` returns ≥2 matches (§6.1 bullet + existing §6.7 reference at line 1195).
  2. `rg "StdlibDetector" SPEC.md` returns ≥2 matches (§6.1 bullet + existing §6.7 reference at line 1198).
  3. `rg "IDBuilder" SPEC.md` returns ≥1 match (§6.1 bullet — new).
  4. `rg "TailSymbolFor" SPEC.md` returns ≥2 matches (§6.1 bullet + existing §6.7/§6.9 cross-reference vicinity).
  5. §6.1 bullet list remains a prose bullet list (same style as existing 4 bullets); no Go code stubs.
  6. Builder re-anchors against current §6.1 line range before editing (do NOT rely on lines 928-931 literally — re-read to find current position).

---

**Droplet 5b.2 — §4.2 code.Block decomposition + §4.1.1 enrichment_status predicate (rows 71, 75)**

- **Paths:** `SPEC.md`
- **Packages:** — (markdown-only)
- **Blocked by:** 5b.1
- **State:** done
- **Scope (row 71 — §4.2 code.Block decomposition):** Add a new prose paragraph under §4.2 (Concept / category nodes) or as a new subsection under §4.2.1 (Type families) describing `code.Block` decomposition. Content: current-tree `code.Block` has Go-specific fields (`visibility`, `build_goos`, `build_goarch`, `build_tags`, `go_version`, `receiver_type_id`); the rebuild decomposes into: `code.Block` (language-neutral core predicates shared by all code nodes) + per-language extension types (`code.GoBlock`, `code.PythonBlock`, `code.TSBlock`, etc.) for language-specific predicates. Core `code.Block` predicates stay universal; extension types are adapter-drop scope (DROP_6+ per-language adapter drops). The prose should cross-reference §6.1 adapter contract for the extension type pattern.
- **Scope (row 75 — §4.1.1 enrichment_status predicate):** Add `enrichment_status: string @index(hash) .` as the 6th sibling predicate in the §4.1.1 code block (currently 5 predicates at what will be the post-5b.1 line range for §4.1.1). Add a field-semantics bullet for `enrichment_status` matching the existing bullet style: values are `enriched` (node has completed enrichment) and `enrichment_ineligible` (stub node — external, stdlib, `is_external_non_ingested=true` — treated as enriched for dep-set dispatch purposes per §7.1). Remove the `[FUTURE §4.1.1-status]` bracket at the §7.1 reference site (SPEC:1328 vicinity — re-find line number after 5b.1's edits). Replace bracket with a direct anchor: `(per §4.1.1)`.
- **Acceptance criteria:**
  1. `rg "code\.GoBlock" SPEC.md` returns ≥1 match (new §4.2 decomp prose).
  2. `rg "enrichment_status" SPEC.md` returns ≥2 matches: the §4.1.1 predicate definition + the §7.1 anchor reference (after bracket removal).
  3. `rg "\[FUTURE §4\.1\.1-status\]" SPEC.md` returns 0 matches (bracket resolved).
  4. §4.1.1 predicate block now has 6 predicates (add one line to the existing 5-line block).
  5. `code.Block` decomposition prose names `code.GoBlock`, `code.PythonBlock`, `code.TSBlock` as examples of per-language extension types.
  6. Builder re-anchors against current §4.1.1 and §4.2 positions before editing.

---

**Droplet 5b.3 — §6.2 doc-namespace reconciliation + §6.5 language catalog amendment (rows 73, 51-§6.5)**

- **Paths:** `SPEC.md`
- **Packages:** — (markdown-only)
- **Blocked by:** 5b.2
- **State:** done
- **Scope (row 73 — §6.2 Structural row):** In the §6.2 Tier 1 Document-side table, substitute `doc.Doc, doc.Section, doc.Paragraph` for the current `Document, Section, Heading, Paragraph` in the Structural row. **Note (R2 absorption 2026-05-16):** the original 4-entry unprefixed list collapses to 3 prefixed entries because §4.2.1 canonical type-family commits `doc.Doc` (NOT `doc.Document`) and `doc.Section` is documented as "heading-anchored container" — `Heading` is absorbed into `doc.Section`'s definition, not a separate type. Per `[[always-lean-clean-consistent]]` memory: §6.2 conforms to §4.2.1's canonical model. `Academic` and `Code-doc cross` rows remain unchanged. **Note (R3 absorption 2026-05-16):** CE-5b.3.R1-2 (LOW advisory) resolved — added a below-table italic note (Option B) after the §6.2 Tier 1 Document-side table explaining that the Structural row has 3 entries because the type-family is canonical at §4.2.1 and `doc.Section` is the heading-anchored container per that section's definition. Cross-ref to §4.2.1 is explicit in the note. Droplet remains `done`; R3 is a NIT absorption on a closed droplet.
- **Scope (row 51 — §6.5 amendment):** Add a short sentence or parenthetical to §6.5 cross-referencing `node_language` and clarifying the code-vs-human language value dual use. Per Option K: the predicate name stays `node_language`. Acceptable placement: after the MVP language list (line 1048 vicinity) or as a note after the rationale sentence (line 1054 vicinity). Form: note that these language identifiers (`go`, `python`, `typescript`, etc.) are the values stored in `node_language` for code-corpus nodes (§4.2.1), distinct from human language values (`en`, `es`, `zh`) used for doc-corpus nodes. Additionally verify SPEC:513 `node_language` definition — if the mixed example (`en`, `es`, `zh`, `go`, `python`, `<empty>`) does not explicitly distinguish code vs human language domains, add a one-sentence inline clarification to SPEC:513 per Option K.
- **Acceptance criteria:**
  1. `rg "doc\.Doc\b" SPEC.md` returns ≥1 match in §6.2 Structural row (canonical type-family root container present, matching §4.2.1).
  2. §6.2 Structural row shows `doc.Doc, doc.Section, doc.Paragraph` (3 prefixed entries; `Heading` absorbed into `doc.Section` per §4.2.1 heading-anchored-container model). `rg "doc\.Document" SPEC.md` returns 0 matches (the misaligned R1 form removed). `rg "doc\.Heading" SPEC.md` returns 0 matches (not a §4.2.1 type-family entry).
  3. `rg "node_language" SPEC.md` returns ≥3 matches after amendment (was 2 at audit: adds ≥1 in §6.5 area).
  4. §6.5 amendment makes explicit that code-language values and human-language values both map to `node_language`; predicate name is `node_language` (Option K locked — no rename).
  5. `Academic` and `Code-doc cross` rows in §6.2 table retain unprefixed kind names.
  6. Builder re-anchors against current §6.2 table and §6.5 positions before editing.

---

**Droplet 5b.4 — §3.1.3 file_write_mode: add hylla-applied-with-tests + remove stale note (rows 78, 79)**

- **Paths:** `SPEC.md`
- **Packages:** — (markdown-only)
- **Blocked by:** 5b.3
- **State:** done
- **Scope:** Edit the §3.1.3 tuple table row for `capability_tier.file_write_mode` (SPEC:246 vicinity — re-find after prior droplets' edits):
  - (Row 78) Add `hylla-applied-with-tests` to the enum value list alongside `hylla-applied`: the enum becomes `read-only-graph` / `shadow-metadata` / `hylla-applied` / `hylla-applied-with-tests`. Both `hylla-applied` and `hylla-applied-with-tests` are "PLANNED FUTURE; post-dogfood only" modes per §1.1.3.
  - (Row 79) Replace the stale note "mode semantics defined in §1.1.3 by a forthcoming GDD-primitives SPEC-revision drop — mode definitions are NOT inlined here; cross-ref §1.1.3 for semantics" with updated text reflecting that 5.4 has landed: "Sub-axis name + enum values registered here; mode semantics defined in §1.1.3 (landed in DROP_5.4) — mode definitions are NOT inlined here; cross-ref §1.1.3 for semantics."
- **Acceptance criteria:**
  1. `rg "hylla-applied-with-tests" SPEC.md` returns ≥2 matches: §3.1.3 table row + existing §1.1.3 prose at SPEC:25.
  2. `rg "forthcoming GDD-primitives" SPEC.md` returns 0 matches (stale text removed).
  3. The §3.1.3 table row note now references "landed in DROP_5.4" or equivalent.
  4. Enum field format matches surrounding table rows; all four enum values present in the cell.
  5. Builder re-anchors against current §3.1.3 table row position before editing.
- **Note (R2 absorption 2026-05-16):** CE-5b.4.R1-1 (LOW, raised by build-QA falsification R1) absorbed. §1.1.3:21 prose contained "the tuple enum names all three" — internally inconsistent with the 4-value enum reality post-R1 (mode 3 split into `hylla-applied` + `hylla-applied-with-tests`). R2 replaces that clause with: "the tuple enum names all three modes, with mode 3 split into two variants — `hylla-applied` and `hylla-applied-with-tests`". Wording selected per [[always-lean-clean-consistent]] + QA-recommended form. SPEC.md:21 is the only edit in this round; surrounding semantic content (MVP ships modes 1+2 only; mode 3 planned future) preserved verbatim.
- **Note (R3 absorption 2026-05-16):** CE-5b.4.R2-1 (LOW advisory, raised by build-QA falsification R2) absorbed. R2 introduced "variants" terminology at SPEC:21 but did not propagate it to SPEC:25 (§1.1.3 Mode 3 definition bullet) or SPEC:246 (§3.1.3 table cell note). Two edits applied: (1) SPEC:25 header updated from `**Mode 3 — ...`** to `**Mode 3 (two variants) — ...**`; (2) SPEC:246 note text extended with `; \`hylla-applied\` and \`hylla-applied-with-tests\` are the two variants of mode 3 per §1.1.3` before the existing `— mode definitions are NOT inlined here` clause. All three sites (SPEC:21, SPEC:25, SPEC:246) now use consistent "two variants" terminology. Droplet state remains `done`.

---

**Droplet 5b.5 — §1.1.16, §1.1.7, §3.1.3 Rules 4-6 + trust sub-axis: add §1.1.17/§7 cross-ref anchors (row 80)**

- **Paths:** `SPEC.md`
- **Packages:** — (markdown-only)
- **Blocked by:** 5b.4
- **State:** done
- **Scope:** Add `§1.1.17`/`§7` cross-reference anchors to the following sites (builder must re-find current line numbers after 5b.1-5b.4 edits). Each anchor follows the pattern from §6 cross-ref discipline: append a terse sentence or parenthetical like "All operation paths in this invariant run per §1.1.17 and §7." DO NOT re-state the invariant text; anchor only.

  Sites to anchor:
  1. **§1.1.7** (token efficiency, SPEC:32 vicinity) — add `§1.1.17`/`§7` anchor. §1.1.7 describes structural-pipeline operation paths (MCP schema-rewriting, `tools/list` generation) that are concurrent operations per §7.
  2. **§1.1.16** (search-result + graph-nav consumer-gate, SPEC:41 vicinity) — add `§1.1.17`/`§7` anchor. Both search-result filtering and graph-nav tunneling are concurrent operations under the ready-queue scheduler.
  3. **§3.1.3 Rule 4** (server-side filtering, SPEC:267 vicinity) — add anchor.
  4. **§3.1.3 Rule 5** (graph-nav tunneling, SPEC:268 vicinity) — add anchor.
  5. **§3.1.3 Rule 6** (tools/list forward-contract, SPEC:269 vicinity) — add anchor.
  6. **§3.1.3 trust sub-axis behavioral rules** (SPEC:271 vicinity — read and find the trust sub-axis block after Rule 6) — if trust sub-axis rules describe operation paths (reads, writes), add anchor; if they are purely declarative filter-value rules, skip.

  Per OWNERSHIP_CONTRACT §6 addendum: these sections are 5.2-owned text that pre-dated 5.7; they are grandfathered from the "FROM 5.4 ONWARD" mandate but absorb retroactive anchors here in DROP_5b.

  **Note (R2 absorption 2026-05-16):** CE-5b.5.R1-1 (MEDIUM, FORCED) absorbed — trust sub-axis anchor added at SPEC:280 (`Trust-filtering operations (allowlist match, denylist match, confidence threshold) run per §1.1.17 and §7.`). R1 skip judgment was incorrect; trust filtering is server-side read filtering, operationally identical to Rule 4. ROUTING-B scope extension: §1.1.2 anchored (polyglot parsing operations — operational); §1.1.11 anchored (LSP query and dep-edge resolution — operational); §1.1.14 skipped (purely declarative prohibition — "Hylla MUST NOT run tests" — no concurrent operation paths to anchor). `§1.1.17` count: 30 (post-R1) → 33 (post-R2). All R1 anchor sites at SPEC:32/41/267/268/269 preserved unchanged.

- **Acceptance criteria:**
  1. `rg "§1\.1\.17" SPEC.md` count increases by ≥5 relative to pre-5b baseline of ~25 matches; post-5b.5 should be ≥30.
  2. §1.1.16 prose includes a direct `§1.1.17`/`§7` reference (confirmed absent at audit — SPEC:41 has none).
  3. §1.1.7 prose includes a `§1.1.17`/`§7` reference (confirmed absent at audit — SPEC:32 has none).
  4. §3.1.3 Rules 4, 5, 6 each include a `§1.1.17`/`§7` reference (confirmed absent at audit — SPEC:267-269 have none).
  5. No anchor is a re-statement of the §1.1.17 invariant text — anchors only (per §6 discipline).
  6. Builder re-anchors against current §1.1.7, §1.1.16, §3.1.3 positions before editing.

---

### Droplet 5b.6 — SPEC §11.10 + §11.11 reframe (parallel-track model) + Logger port (Part XV) + Wails FE track (Part XVI)

| Field | Value |
|---|---|
| **State** | done |
| **Paths** | `SPEC.md` (worktree root) |
| **Packages** | — (markdown only) |
| **Blocked by** | 5b.5 (sequential SPEC.md single-file chain) |

**Scope**: Three-part SPEC amendment sourced from REFINEMENTS.md DROP_5.1 deferral (line 84). All three items are additive new-SPEC-section or in-place reframe work; no existing R1 droplet rows (5b.1-5b.5) are affected.

**Part A — §11.10 + §11.11 reframe (parallel-track model per Part XII.2):**
SPEC.md §11.10 "Drop sequence" (SPEC:1649-1668) lists DROP_1 through DROP_16 in a single-track sequential list. SPEC.md §11.11 (SPEC:1670-1677) names only intra-Track-1 parallel-eligible work. Neither section references POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2 (parallel Track 1 / Track 2 model, dev-confirmed 2026-05-12). Track 2 FE drops (DROP_6F → DROP_10F+) are completely absent from SPEC. Builder adds:
- A sentence to §11.10 noting the parallel-track model and cross-referencing `POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2` for the full ordering.
- A `**Track 2 — Hylla FE (parallel with Track 1)**` bold-label block APPENDED AT THE END of existing §11.11, listing DROP_6F (stil-solid scaffold), DROP_7F (ro-vim → hylla-vim rename + bridge port), DROP_8F (Hylla Wails desktop app skeleton), DROP_9F (graph view component), DROP_10F+ (feature drops). Content verbatim from Part XII.2 lines 778-786. The "first wiring milestone" (DROP_21 MCP service-layer) is included. Builder DOES NOT restructure existing §11.11 bullets under a new `Track 1` sub-header — the existing bullets implicitly ARE Track 1 and must remain as-is. Builder DOES NOT create a new `### 11.X` slot for this content; all Track 2 content appends inside the existing §11.11 body.
- NOTE: §11.10 is labeled "proposed; subject to dev direction" — the parallel-track content is dev-confirmed per Part XII.2 intro text ("per dev direction 2026-05-12"). Builder preserves the "proposed; subject to dev direction" qualifier on the section header while adding Track 2 as confirmed content.
- DROP_X NUMBERING RECONCILIATION (R4 addition — UN-R2-1 absorbed; R5 revision — option (i) dropped, dev decision 2026-05-16): §11.10's 14-item numbered list (verified at SPEC.md:1685-1698 post-5.6 close; re-find line numbers after 5b.5 edits) assigns DROP_6=storage adapter, DROP_7=ingest pipeline foundation, DROP_8=per-language tree-sitter adapters, DROP_9=service layer, DROP_16=hosted API+cloud-auth. These conflict with POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2's canonical 33-drop numbering (DROP_6=Logger port, DROP_7=StoragePort interface, DROP_8=Algorithm registry skeleton, DROP_9=Concept registry+canonical-ID, DROP_16=Go language adapter; verified at POLYGLOT:707-732). Builder MUST fully renumber §11.10's list to match Part XII.2 (see AC 2). Per dev decision 2026-05-16: option (i) cross-ref replacement was considered and dropped — cross-SPEC consistency evidence shows 6 SPEC sections outside §11.10 ALREADY use POLYGLOT-canonical numbering (SPEC:432/441 — DROP_10 shadow-graph; SPEC:553 — DROP_16+ adapters; SPEC:627/628 — DROP_8 algorithm registry; SPEC:704 — DROP_9 concept registry), making §11.10 the ONLY non-canonical site; option (ii) full renumber is the only clean-consistent path.

**Part B — Logger port SPEC sections (per Part XV; dev decision 2026-05-15 to pre-commit in 5b.6):**
SPEC.md §2.4 (SPEC:150-163) currently says "Logger (`internal/ports/logger.go`) — 10 methods (Charm-log-backed)." This is a current-tree inventory entry. The rebuild Logger is a 5-method port (Debug/Info/Warn/Error/With) backed by slog (Part XV.2). Builder amends §2.4 to add a parenthetical clarifying the rebuild shape: "...10 methods (Charm-log-backed); **rebuild**: 5-method slog-backed port (§2.9 + §1.1.19) — `SetLevel`/`SetPrefix`/etc. setter methods moved to `LoggerConfig` struct consumed at adapter construction."

Builder adds NEW §2.9 "Rebuild Logger port specification" (after existing §2.8 "Non-Go contract artifacts"; §2.6 through §2.8 are OCCUPIED — do NOT touch them) covering: port interface shape (Debug/Info/Warn/Error/With keyvals), LoggerConfig struct, slog default adapter location (`next/internal/adapters/log/slog/`), NoOp adapter location (`next/internal/adapters/log/noop/`), deferred handlers (TUIHandler/file-rotating/MCP-capture). Prose form matching §2.4 inventory style. Cross-reference §1.1.19. Note: "Logger SPEC text pre-committed in DROP_5b; implementation lands in DROP_6 per Part XII.2 ordering."

Builder adds NEW §1.1.19 hard invariant: "Logger backed by stdlib `log/slog`; no Charm-log or other third-party logger dependency in Hylla source. Falsifiable: any `github.com/charmbracelet/log` import OR any non-stdlib logger import in Hylla source."

**Part C — Wails remaining SPEC gaps (per Part XVI; most absorbed in DROP_5 sub-drops):**
rg audit (see Notes §7 below) confirms §1.3, §1.4, §4.4, §4.5, §9.3, §10, §11.8 already carry Wails correctly. Remaining 4 Electron mentions are all in parenthetical "superseded by Wails" explanatory form. The primary remaining gap is the §11.11 Track 2 addition (Part A above covers this). Builder verifies `rg "Electron" SPEC.md` counts before editing to confirm no standalone Electron reference remains; if any is found outside a parenthetical, it is updated to Wails.

**Note (R2 absorption 2026-05-16):** LOW-5b.6-1 from build-QA falsification identified asymmetry: R1 added a `**Track 1 — Hylla core ...**` explicit bold-label sub-header in §11.10 above the 23-item renumbered list, while §11.11 uses implicit-Track-1 framing (no such header). Per `[[always-lean-clean-consistent]]` Rule 6 (asymmetry → align; never defend via role-separation): the explicit Track 1 sub-header at SPEC:1714 was deleted. The 23-item list IS Track 1 by content; readers infer track-membership from list contents + POLYGLOT XII.2 cross-reference. §11.11's `**Track 2 — Hylla FE**` bold-label is preserved (it has no implicit counterpart; Track 2 has no prior naming in that section). Droplet state remains `done`.

**Acceptance criteria** (each yes/no-verifiable):
1. `rg "Track 1\|Track 2" SPEC.md` returns ≥2 matches in the §11.10/§11.11 area — the two-track framing is present.
2. **[R5 — DROP_X numbering reconciliation; option (i) dropped; option (ii) pinned]** §11.10's numbered list is FULLY RENUMBERED to match POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2 (lines 707-786). Hard floor: DROP_6 through DROP_18 inclusive (foundation layer through first-wave language adapters: DROP_6=Logger port, DROP_7=StoragePort interface, DROP_8=Algorithm registry skeleton, DROP_9=Concept registry+canonical-ID, DROP_10=Shadow-graph, DROP_11=DGraph adapter, DROP_11.5=Config cascade, DROP_12-15=Doc adapters, DROP_16=Go adapter, DROP_17=TS+JS adapter, DROP_18=Swift adapter). Builder may extend through DROP_31+/DROP_X if structurally coherent, but DROP_6-18 is the minimum. DROP_3 / DROP_4 / DROP_5 entries are correct as-is and may be retained; the renumber obligation covers DROP_6 onward only. Note: §4.2.x uses "adapter drops (DROP_16+)" form only, without "storage adapter" or "ingest pipeline" phrasing — the negative rg pattern below does not false-positive against §4.2.x.
   - **Negative check (stale assignments eliminated):** `rg "DROP_6.*storage adapter\|DROP_7.*ingest pipeline\|DROP_8.*tree-sitter\|DROP_9.*service layer" SPEC.md` returns **0 matches**.
   - **Positive check (canonical assignments present — aligns with the canonical DROP_N→concept mappings already established at SPEC:432/441/553/627/628/704; those sites use the same mappings in varied surface phrasing; the rg patterns below match §11.10 post-build when builder writes entries in "DROP_N: <concept>" style):** all 14 patterns must return ≥1 match post-build:
     - `rg "DROP_8.*[Aa]lgorithm registry" SPEC.md` ≥1 (DROP_8 = Algorithm registry skeleton)
     - `rg "DROP_9.*[Cc]oncept registry" SPEC.md` ≥1 (DROP_9 = Concept registry + canonical-ID)
     - `rg "DROP_10.*[Ss]hadow" SPEC.md` ≥1 (DROP_10 = Shadow-graph implementation)
     - `rg "DROP_11.*DGraph adapter" SPEC.md` ≥1 (DROP_11 = DGraph adapter)
     - `rg "DROP_16.*Go" SPEC.md` ≥1 (DROP_16 = Go language adapter)
     - `rg "DROP_6.*[Ll]ogger" SPEC.md` ≥1 (DROP_6 = Logger port)
     - `rg "DROP_7.*StoragePort" SPEC.md` ≥1 (DROP_7 = StoragePort interface)
     - `rg "DROP_11\.5.*[Cc]onfig" SPEC.md` ≥1 (DROP_11.5 = Config cascade)
     - `rg "DROP_12.*[Dd]oc adapter" SPEC.md` ≥1 (DROP_12 = Doc adapter spike)
     - `rg "DROP_13.*[Mm]arkdown" SPEC.md` ≥1 (DROP_13 = Markdown doc adapter)
     - `rg "DROP_14.*HTML" SPEC.md` ≥1 (DROP_14 = HTML doc adapter)
     - `rg "DROP_15.*CSS" SPEC.md` ≥1 (DROP_15 = CSS doc adapter)
     - `rg "DROP_17.*TypeScript\|DROP_17.*TS" SPEC.md` ≥1 (DROP_17 = TS+JS adapter)
     - `rg "DROP_18.*Swift" SPEC.md` ≥1 (DROP_18 = Swift adapter)
3. `rg "XII\.2\|POLYGLOT_GDD_DESIGN_NOTES" SPEC.md` returns ≥1 match in the §11 area — cross-reference to Part XII.2 is present.
4. `rg "DROP_6F\|DROP_7F\|DROP_8F" SPEC.md` returns ≥3 matches — FE track drops named in §11.11.
5. `rg -n "Rebuild Logger port specification" SPEC.md` returns ≥1 match AND `rg -n "^### 2\.9 " SPEC.md` returns exactly 1 match — new Logger port specification section exists at the correct §2.9 slot (§2.6 "Error contracts", §2.7 "Magefile target surface", and §2.8 "Non-Go contract artifacts" are OCCUPIED and must remain untouched).
6. `rg "log/slog" SPEC.md` returns ≥1 match — rebuild Logger slog backing named in §2.9 or §1.1.19.
7. `rg "§1\.1\.19" SPEC.md` returns ≥1 match — new Logger invariant present.
8. §2.4 Logger entry clarifies "10 methods (Charm-log-backed)" is current-tree and names the rebuild replacement (cross-ref §2.9 + §1.1.19).
9. Builder re-runs `rg "Electron" SPEC.md` and confirms all matches are in parenthetical "superseded" form — no standalone active Electron references remain.
10. Builder re-anchors against current §1.1.18, §11.10, §11.11, §2.4, §2.5, §2.8 positions after 5b.5's edits (do NOT rely on pre-5b-5 line numbers 43, 1649, 1670, 150, 164, 199 literally — re-read to find current positions). §1.1.19 appends after §1.1.18; §2.9 appends after §2.8.
11. No §1.1.17/§7 anchors needed for new content: §1.1.19 describes a dependency choice (not an operation path); §11.10/§11.11 additions are drop-sequence planning notes (not behavioral spec).

**Verification mage target**: `mage check` (markdown-only; trivially green).

---

### §3 Droplet Dependency Chain

```
5b.1 → 5b.2 → 5b.3 → 5b.4 → 5b.5 → 5b.6
```

All sequential (single SPEC.md file). No parallel eligible.

## Notes

### §1 Audit Certificate — rg counts at planning time (2026-05-15, post-5.6 close)

These counts are audit-durable evidence. Line numbers may shift after builder edits; use `rg` to re-find current positions.

| Pattern | Count | Relevant lines |
|---------|-------|----------------|
| `node_language` in SPEC.md | 2 | 511, 513 (both §4.2.1 area) |
| `enrichment_status` in SPEC.md | 0 | — |
| `DepManifestParser` in SPEC.md | 1 | 1195 (§6.7) |
| `StdlibDetector` in SPEC.md | 1 | 1198 (§6.7) |
| `IDBuilder` in SPEC.md | 0 | — |
| `BuildID` in SPEC.md | 0 | — |
| `TailSymbolFor` in SPEC.md | 0 distinct matches (mentioned in sentence at 1223) | 1223 |
| `code\.GoBlock` in SPEC.md | 0 | — |
| `forthcoming GDD-primitives` in SPEC.md | 1 | 246 |
| `hylla-applied-with-tests` in SPEC.md | 1 | 25 (§1.1.3 prose only; NOT in §3.1.3 enum) |
| `\[FUTURE §4\.1\.1-status\]` in SPEC.md | 1 | 1328 |
| §6.2 Structural row unprefixed `Document` | present | 965 |
| `doc\.Document` in SPEC.md | 0 | — |
| `§1\.1\.17` cross-ref count in SPEC.md | ~25 | multiple, NOT including §1.1.7, §1.1.16, §3.1.3 Rules |

### §2 Stale-row annotations applied to OWNERSHIP_CONTRACT.md

The following OWNERSHIP_CONTRACT §1 rows have been annotated as part of this cleanup pass (planner-permitted edits):

- **Row 52**: annotated `(LANDED VIA §4.2.1 SPEC.md:513 — schema-lock obligation satisfied; behavioral per-language-sub-node semantics belong to future doc-adapter drops per row's own text)`.
- **Row 51**: annotated `(§4.2 obligation LANDED VIA 5.3 at SPEC.md:513; §6.5 catalog amendment STILL OWED in 5b.3)`.

### §3 Row 52 LANDED rationale (YAGNI ruling)

OWNERSHIP_CONTRACT row 52 states two obligations: (a) 5b-specific: "schema locked; language field on node shape" and (b) future doc-adapter: "detection sophistication phases." Obligation (a) is satisfied by `node_language` at SPEC.md:513. Adding behavioral semantics (per-language sub-nodes for multilingual docs) to SPEC in DROP_5b would constitute scope expansion beyond the row's stated 5b obligation. YAGNI ruling: the behavioral spec belongs to the future doc-adapter drop that ships multilingual detection — that drop's planner reads the design rationale in OWNERSHIP_CONTRACT row 52 and commits the behavioral prose to SPEC at that time.

### §4 §6.1 adapter contract: four ports rationale

Rows 57, 58, 67, 72 are grouped into droplet 5b.1 because all four are additions to the same §6.1 bullet list. The §6.7 dep-section text annotates that DepManifestParser and StdlibDetector were "named here; added retroactively to §6.1 adapter contract" — the retroactive addition into §6.1 is literally what the ownership row obligates. IDBuilder and TailSymbolFor have zero SPEC presence (IDBuilder: 0 matches) or are mentioned only in §6.7 prose as a cross-reference pointer (TailSymbolFor at line 1223) — both need §6.1 bullet items.

### §5 Discovered Unknown — REFINEMENTS.md SPEC §10/§11.10 + Wails/Logger items

`REFINEMENTS.md:84` defers "SPEC §10 reframe to reference design-notes XII.2 (or absorb XII.2 into a new SPEC §X). Also covers Wails (Part XVI) + Logger port (Part XV) absorption in the same DROP_5b SPEC-revision pass." These items are NOT in the 12-row OWNERSHIP_CONTRACT table. Planner routes to orchestrator: decide whether to add a 5b.6 droplet for these SPEC-hygiene items or defer to a post-DROP_5 SPEC-hygiene drop.

### §6 Cross-row dependencies

- Rows 57/58/67/72: all converge on §6.1 → grouped into 5b.1.
- Rows 71/75: both in §4.X area → grouped into 5b.2.
- Rows 73 + 51(§6.5): both in §6.X area → grouped into 5b.3.
- Rows 78/79: both edits to same §3.1.3 table row → grouped into 5b.4.
- Row 80: all §1.1.X and §3.1.3 Rules → single 5b.5 anchor pass.

No cross-row dependency conflicts found.

### §7 5b.6 scope sources + rg-search audit (2026-05-15, post-5.6 close)

**Authority source (REFINEMENTS.md DROP_5.1 entry, lines 82-85, verbatim):**

> "SPEC §10 drop-sequence text vs `POLYGLOT_GDD_DESIGN_NOTES.md` Part XII.2 track-ordering drift. DROP_5.1 build-QA proof surfaced that SPEC §10's 'rebuild drop sequence' prose (inherited from DROP_2) lists a single-track ordering, but `POLYGLOT_GDD_DESIGN_NOTES.md` Part XII.2 — landed mid-DROP_5 with parallel Track 1 (Hylla core) + Track 2 (FE) — supersedes that prose. C1 absorption replaced the orphaned cross-ref (`per §10.10`) with `(rebuild drop sequence is tracked outside SPEC)` to stop the contradiction, but SPEC §10 itself still carries the older single-track framing. **Fix in DROP_5b**: SPEC §10 reframe to reference design-notes XII.2 (or absorb XII.2 into a new SPEC §X) so the contract doc matches the parallel-track decision. Also covers Wails (Part XVI) + Logger port (Part XV) absorption in the same DROP_5b SPEC-revision pass."

Note: "SPEC §10" in the REFINEMENTS entry refers to SPEC §11.10 "Drop sequence (proposed; subject to dev direction)" — confirmed by reading SPEC.md structure: §10 is "Cloud + auth boundary" (SPEC:1562) and §11.10 is the drop-sequence sub-section (SPEC:1649). The "§10.10" in the REFINEMENTS.md body was an earlier cross-ref that was already absorbed (REFINEMENTS confirmed this). 5b.6's target is §11.10 + §11.11.

**POLYGLOT_GDD_DESIGN_NOTES.md source-part line ranges:**
- Part XII.2 (parallel-track drop sequence): lines 707-786
- Part XV (Logger port shape): lines 981-1099
- Part XVI (Wails desktop app): lines 1101-1207

**rg-search audit on SPEC.md at plan time (2026-05-15):**

| Pattern | Count | Notes |
|---------|-------|-------|
| `wails` (case-insensitive) | 14 | §1.3, §1.4, §4.4, §4.5, §9.3, §10 (hosted mode), §11.8 — Wails substantially absorbed via DROP_5 sub-drops |
| `Electron` | 4 | All in parenthetical "(formerly designated Electron — superseded by Wails)" form; no standalone active Electron references |
| `logger\|Logger\|slog` | 2 | SPEC:156 (current-tree §2.4 inventory: "10 methods Charm-log-backed") + SPEC:175 (adapters list); zero rebuild Logger spec |
| `parallel-track\|Track 1\|Track 2\|XII\.2` | 0 | Parallel-track model completely absent from SPEC |
| `§11\.10` cross-ref | 0 | §11.10 heading present (SPEC:1649) but not cross-referenced elsewhere |
| `DROP_6F\|DROP_7F\|DROP_8F` | 0 | FE track drops absent from SPEC |
| `§1\.1\.19` | 0 | Next available §1.1.X slot (§1.1.18 at SPEC:43 is last invariant) |
| `§2\.6` | 0 cross-refs | §2.6 "Error contracts" HEADER OCCUPIED (SPEC:181); planner R1/R2 wrongly cited "§2.6 free" — root cause: rg queried `§2\.6` literal (cross-ref form) not `^### 2\.6` (header form). Corrected in R3: Logger goes at §2.9 (next-available after §2.8 "Non-Go contract artifacts" at SPEC:199). |
| `log/slog` | 0 | slog not yet referenced in SPEC |

**Dev decision (2026-05-15, locked):** Option 4.1 — add as single droplet 5b.6 with all three items in one builder round. Justification: all three are markdown-only NEW SPEC sections (no in-place text mutation beyond §2.4 Logger line + §11.10 paragraph); builder can sequence within one round; scope creep risk acceptable given comprehensive-5b-close benefit. Logger SPEC text pre-committed ahead of DROP_6 implementation per dev override of Part XV.9 Option (a) recommendation.

**R4 addition (2026-05-16):** UN-R2-1 (DROP_X numbering collision, surfaced by 5b.2 R2 falsification) absorbed as explicit Part A AC sharpening. Dev decision 2026-05-16: option (a) — add AC to cover DROP_X reconciliation in same 5b.6 builder round. Original UN-R2-1 routing ("surface in REFINEMENTS.md for post-MVP SPEC harmonization") superseded by this dev decision. Collision site: SPEC.md §11.10 lines 1685-1698 (14-item numbered list, DROP_3–DROP_16 in stale single-track ordering) vs POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2 lines 707-732 (canonical 33-drop ordering with different DROP_6–9 and DROP_16 assignments). New AC 2 added; old ACs 2-10 renumbered 3-11. Total AC count for 5b.6: 11.

### §8 R3 revision record — plan-QA R1 falsification CE absorptions (2026-05-15)

**Note: AC numbering in this section is pre-R4. R4 renumbered ACs 2-10 → ACs 3-11; R5 rewrote AC 2 in place (count unchanged at 11). References to "AC 4" below mean current AC 5; references to "AC 9" below mean current AC 10.**

Revisions applied in-place per WORKFLOW.md Phase 3 step 4. No round-heading bumps; R1 QA files remain in tree as audit.

**CE-1 (HIGH) — Logger §-slot §2.6 collision → §2.9:**
- Root cause: planner rg used `§2\.6` literal (cross-ref form); `### 2.6` header form was not checked. SPEC.md §2 has 8 subsections (§2.1-§2.8); §2.6 "Error contracts" was occupied.
- Resolution: Logger port specification placed at §2.9 (next-available after §2.8 "Non-Go contract artifacts" at SPEC:181+). Dev decision 2026-05-15.
- §2.4 port-list bullet keeps the existing `observability/logger` mention as a pointer; deep slog-backed specification lives in §2.9 with cross-ref back.
- AC 5 (pre-R4: "AC 4") rewritten to content-bearing form: `rg -n "Rebuild Logger port specification" SPEC.md ≥ 1` AND `rg -n "^### 2\.9 " SPEC.md = 1`.

**CE-2 (MEDIUM) — §11.11 append-only (not restructure):**
- §11.11 "Parallel vs sequential" is topic-fit for Track 1/Track 2 framing; no new §-slot needed.
- Resolution: Part A scope clarified: builder APPENDS `**Track 2 — Hylla FE (parallel with Track 1)**` bold-label block AT THE END of existing §11.11; does NOT restructure existing §11.11 bullets under a new `Track 1` sub-header; does NOT create a new `### 11.X` slot.

**CE-3 (LOW-MEDIUM) — REFINEMENTS.md:41 sentinel-pattern improvements → explicit deferral:**
- REFINEMENTS.md:41 (DROP_5.3 group, sentinel-pattern-tightening) is an explicit "DROP_5b retroactive" annotation. Sentinels are plan-QA validation discipline (regex patterns for plan-author checks), NOT SPEC.md content.
- Resolution: defer to post-DROP_5 SPEC-tooling drop. NOT a new 5b.7 droplet. Rationale: sentinel tightening is plan-authoring process discipline, not a SPEC-text obligation; mixing into 5b muddies the markdown-only SPEC-edit scope. Dev decision 2026-05-15.
- No new droplet added. Explicit deferral recorded here to prevent re-discovery in future sweeps.

**CE-4 (LOW) — AC 10 (pre-R4: "AC 9") §1.1.18 omission from re-anchor list:**
- AC 10 (pre-R4 numbering: AC 9) previously named §11.10 / §11.11 / §2.4 / §2.5 but omitted §1.1.18 (which §1.1.19 appends after). 5b.5's edits may shift line numbers through §1.1.18's position.
- Resolution: AC 10 amended to include §1.1.18 and §2.8 in re-anchor list; hint added that §1.1.19 appends after §1.1.18 and §2.9 appends after §2.8.

**Proof informational 1.1 — §1.1.19 OWNERSHIP_CONTRACT §2 slot-table row:**
- §1.1.19 claim by 5b.6 was not recorded in OWNERSHIP_CONTRACT §2 slot-reservation table.
- Resolution: planner R3 adds `§1.1.19 | Logger backed by stdlib log/slog (rebuild) | 5b.6 | Pinned at 5b.6 plan time per dev decision 2026-05-15` row to OWNERSHIP_CONTRACT §2 table.

**Proof informational 1.2 — AC 10 (pre-R4: "AC 9") process-vs-outcome shape:**
- Informational only; consistent with earlier droplet AC pattern. No PLAN.md edit.

### §9 R5 absorption record (2026-05-16)

Revisions applied in-place per WORKFLOW.md Phase 3 step 4. R3 QA files remain in tree as audit. AC count unchanged (11).

**CE-R3.3 (HIGH) absorbed — option (i) dropped; option (ii) pinned with explicit upper bound:**
- Cross-SPEC consistency evidence (verified directly): §11.10 is the ONLY non-canonical-numbering site in SPEC.md. Six sites outside §11.10 already use POLYGLOT-canonical numbering: SPEC:432/441 (DROP_10 shadow-graph validation), SPEC:553 (DROP_16+ adapter drops), SPEC:627/628 (DROP_8 algorithm registry), SPEC:704 (DROP_9 concept registry). Option (i) cross-ref replacement considered and dropped — it leaves a near-empty §11.10 with "Likely shape:" lead-in dangling and a trailing "this captures one valid shape" without a referent; it also fails the always-lean-clean-consistent principle.
- Resolution: AC 2 rewritten as single-option (option ii) specification. Hard floor: DROP_6-18 inclusive (foundation through first-wave language adapters). DROP_3/4/5 retained as-is. Builder may extend through DROP_31+/DROP_X if coherent.
- Dev directive: always-lean-clean-consistent (2026-05-16) applied directly — option (ii) is the only path that preserves SPEC's existing internal consistency.

**CE-R3.2 (MEDIUM) resolved — moot by option (i) removal:**
- CE-R3.2 attacked the "Likely shape:" lead-in dangling under option (i). Since option (i) is removed from AC 2 entirely, CE-R3.2 is automatically resolved with no additional edit required.

**CE-R3.1 (MEDIUM) absorbed — rg constraint widened to positive + negative content check:**
- Original AC 2 had only a negative rg check (zero matches for stale phrases). A builder could rename the four discriminating phrases without correcting the topology and still pass.
- Resolution: AC 2 now carries both a negative check (stale phrases gone: `rg "DROP_6.*storage adapter\|DROP_7.*ingest pipeline\|DROP_8.*tree-sitter\|DROP_9.*service layer" SPEC.md = 0`) AND five positive checks (canonical assignments present, keyed to the DROP_N cross-refs already in SPEC outside §11.10: DROP_8/Algorithm registry, DROP_9/Concept registry, DROP_10/Shadow, DROP_11/DGraph adapter, DROP_16/Go).

**CE-R3.4 (LOW) absorbed — Notes §8 AC references updated to current numbering:**
- Notes §8 used pre-R4 AC numbering throughout ("AC 4", "AC 9" × 3). Post-R4 renumber shifted these to AC 5 and AC 10 respectively.
- Resolution: Notes §8 now carries a preamble noting "pre-R4 AC numbering applies in this section." Three stale "AC 4"/"AC 9" references in CE-1, CE-4, and informational 1.2 updated to "AC 5 (pre-R4: 'AC 4')" / "AC 10 (pre-R4: 'AC 9')" form.

**Authority reference:** always-lean-clean-consistent principle (dev directive 2026-05-16, `feedback_always_lean_clean_consistent`). R5's option-pruning decision flows directly from this directive.

### §10 R6 absorption record (2026-05-16)

Revisions applied in-place per WORKFLOW.md Phase 3 step 4. R4 QA files remain in tree as audit. AC count unchanged (11).

**CE-R4.1 / U-R4.1 absorbed — positive rg patterns extended to full 14-entry floor coverage:**
- Prior state: AC 2 carried 5 positive rg checks (DROP_8, DROP_9, DROP_10, DROP_11, DROP_16 — the 5 floor entries where existing SPEC cross-refs use canonical numbering). DROP_6, DROP_7, DROP_11.5, DROP_12, DROP_13, DROP_14, DROP_15, DROP_17, DROP_18 had no corresponding positive rg check.
- Gap: a builder could satisfy all 5 existing positive patterns while omitting DROP_11.5, DROP_17, DROP_18 (and others) from §11.10 without the rg layer detecting the violation. Human QA proof could catch it via AC 2 prose floor enumeration, but automation coverage was incomplete.
- Resolution: 9 new positive rg patterns added to AC 2 (DROP_6, DROP_7, DROP_11.5, DROP_12, DROP_13, DROP_14, DROP_15, DROP_17, DROP_18). Total positive patterns: 14. All 14 distinct DROP_N values across the 14 floor-entry slots (DROP_6 through DROP_18 inclusive of DROP_11.5) now have a corresponding machine-verifiable rg check.
- All 9 new patterns confirmed 0-match against current SPEC.md at R6 plan time — these are post-build constraints, not today-state assertions. No false-positive risk.

**Proof finding 1.2 absorbed — AC 2 positive-check label tightened:**
- Prior state: AC 2 positive-check label read "aligns with existing SPEC cross-refs at SPEC:432/441/553/627/628/704", implying the rg patterns would already match those 6 sites today. Independent rg execution by R4 QA proof found only DROP_10 matches today; DROP_8/9/11/16 patterns return 0 because those 5 sites use canonical assignments in surface phrasings that do not fit the "DROP_N.*concept" rg form (e.g., SPEC:704 reads "concept-registry rebuild drop (DROP_9)" — concept-registry before DROP_9 — so `DROP_9.*[Cc]oncept registry` does not match).
- Resolution: label rewritten to "aligns with the canonical DROP_N→concept mappings already established at SPEC:432/441/553/627/628/704; those sites use the same mappings in varied surface phrasing; the rg patterns below match §11.10 post-build when builder writes entries in 'DROP_N: <concept>' style." Semantic-alignment-today vs literal-rg-match-post-build are now explicitly distinguished.
- AC 2 semantics unchanged — all positive checks remain post-build constraints. Only the label's implied today-state is corrected.

**Authority references:** `[[always-lean-clean-consistent]]` dev directive (2026-05-16); `[[nits-first-class]]` principle (nits fixed in-drop, not deferred to REFINEMENTS.md).
