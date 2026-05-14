# 5.3 Research — File Update Tracker

**Purpose**: durable record of EVERY file affected by DROP_5.3 research findings + dev decisions. No lingering stale context.

**Lifecycle**: created 2026-05-13 at TME-audit + plan-QA R1 + dev-directed deep-research phase. Updates appended as each phase lands. Never `git rm`d.

---

## Research streams (all returned)

| Stream | Agent | Model | Status | Output path |
|---|---|---|---|---|
| A — DGraph v25 dep-tracking shape | `go-research-agent` | opus | **completed 2026-05-13** | `RESEARCH/dgraph_v25_dep_shape.md` |
| B — Unstructured doc parsing libraries | `go-research-agent` | opus | **completed 2026-05-13** | `RESEARCH/doc_parsing_libs.md` |
| C — Current Hylla schema/design audit | `go-research-agent` | opus | **completed 2026-05-13** | `RESEARCH/hylla_audit.md` |
| D — ta polyglot requirements + library readiness | `go-research-agent` | opus | **completed 2026-05-13** | `RESEARCH/ta_polyglot_summary.md` (§A body extracted to `POLYGLOT_REQUIREMENTS_FOR_TA.md`) |
| E — ID-gen + parent_id + tail_symbol | `go-research-agent` | opus | **completed 2026-05-13** | `RESEARCH/id_gen_and_pointers.md` |

---

## Major corrections surfaced by research

- **Stream A correction**: prior analysis (mine + plan-QA twins) said "current Hylla has no `@facets`" based on schema-file alone. **WRONG.** Current Hylla uses `@facets` at the storage-adapter layer (`storage.go:515-526, 546-561, 829, 951, 2942-2969`). Facets aren't declared in DGraph schema — they're mutation-time edge attributes. **`@facets(eq(...))` FILTER syntax remains UNKNOWN** — Stream A §6.1.
- **Stream B correction → dev pivot**: original recommendation was goldmark + ta-as-MCP-client composition. Dev rejected ("ta IS the lib path") — ta becomes versioned `go mod` consumable with internal→pkg restructure (Stream D §8). Backport-into-ta REJECTED as massive build. Goldmark used internally as ta's CommonMark parsing engine; not as direct hylla-next dep.
- **Stream C correction**: 13 structural flaws in current Hylla. Flagship: `next/internal/ports/parser.go:5-13` imports `golang.*` — hexagonal violation at port boundary. The "polyglot foundation" claim is structurally false at the port boundary today. Fix is DROP_6+ precondition.
- **Stream D blocker**: cross-repo write to `ta/main/POLYGLOT_REQUIREMENTS.md` blocked by sandbox even with explicit dev authorization. **Workaround applied**: `POLYGLOT_REQUIREMENTS_FOR_TA.md` written at polyglot-foundation root; dev moves to ta/main/ manually.
- **Stream E correction on dev's stated facts**: 
  - dev said "parent_id isn't in old hylla" — **empirically false** (schema line 19 declares it). Direction is CONTAINMENT (child→container), NOT inbound-deps. Dev's concern about "children tracking what uses them" is a DIFFERENT axis (handled by `code.depends_on @reverse`). **KEEP parent_id**.
  - dev assumed "tail_symbol is just last part of dot-notated id, doesn't need another field" — substance correct (`core.TailSymbolForID` IS a pure function), but practical correction: field exists for `@index(term)` fast token-search hot path; separator is `/` (forward slash) not `.`. **KEEP field + move derivation to per-language adapter contract.**
  - dev said code ID-gen is "TRULY deterministic NO MATTER language" — **partial truth**. Algorithm IS pure-deterministic. Input ontology IS Go-shaped (`internal/lang/go/ids.go:14-21` takes Go-specific `Definition`, uses `path.Join`). Per-language `IDBuilder` lands in DROP_5b retroactive.

---

## Files affected by research findings — action list

### Worktree-root authoring files

| File | Affected by | Status | Notes |
|---|---|---|---|
| `SPEC.md` | All 5 streams | **PENDING 5.3 BUILDER** | Builder edits SPEC.md during Phase 4. Not orch-direct. PLAN R2 A-bullets define gates. |
| `POLYGLOT_GDD_DESIGN_NOTES.md` | All 5 streams | **UPDATED 2026-05-13 (orch-direct)** | Part XIX REVISED with XIX.0 banner block (refined-hybrid c' + 3 polyglot corrections; @facets RETRIEVAL not FILTER; target_id no scheme registry; enrichment_metadata flat predicates). Part XX NEW (7 sub-sections; doc-side 3-layer architecture; ta-as-library composition; format defer set; per-format adapter mapping; determinism guarantees). |
| `REFINEMENTS.md` | All 5 streams | **UPDATED 2026-05-13 (orch-direct)** | NEW DROP_5.3 research findings section with 12 post-MVP items: ta restructure tracking, academic-PDF gap, format defer set, hexagonal violation fix (DROP_5c/5b), CLI monolith decomp, code.Comment first-class, per-language IDBuilder, code.Block decomp, library license verifications, @facets filter syntax verification, tree-sitter grammar dispatch abstraction, cross-repo authoring sandbox gap. |
| `POLYGLOT_REQUIREMENTS_FOR_TA.md` | Stream D | **landed 2026-05-13** at polyglot-foundation root | Dev moves to `/Users/evanschultz/Documents/Code/hylla/ta/main/POLYGLOT_REQUIREMENTS.md` manually. |

### DROP_5.3 sub-drop files

| File | Affected by | Status | Notes |
|---|---|---|---|
| `DROP_5.3_.../SKETCH.md` | All 5 streams | **R3 LANDED 2026-05-13** | Clean rewrite; supersedes R2 in full. 16 sections + 50 sentinels + 25 LOCKS. R2 in git history. |
| `DROP_5.3_.../PLAN.md` | All 5 streams | **R2 LANDED 2026-05-13** | Planner subagent (sonnet) clean rewrite — A1-A38 acceptance bullets all sentinel-grounded against SKETCH R3 §13.1-§13.50. Absorbed 12 plan-QA R1 confirmed counterexamples (F1-F10, F14, F15). 3 build-time unknowns routed to Notes (§4.X slot, @facets filter syntax, §6.6 sub-heading numbering). |
| `DROP_5.3_.../OWNERSHIP_CONTRACT.md` (container) | All 5 streams | **UPDATED 2026-05-13 (orch-direct)** | §1 table: revised enrichment_* row (5 sibling top-level predicates); revised dep model row (refined-hybrid c' with 3 polyglot corrections); revised dep_kind trichotomy row (3-way universal); revised target_id row (no scheme registry); ADDED rows for doc.* type families, node_language, parent_id, tail_symbol, ta-as-library, doc-side 3-layer architecture, hexagonal violation fix scope, code.Block decomp, per-language IDBuilder. §2 invariant slot table: §1.1.17 status updated (5.3 stub + 5.7 full clauses). |
| `DROP_5.3_.../RESEARCH/ta_inspiration_history.md` | Per dev §6.7 supersede | **PENDING orch-direct** | Archive of existing SPEC §6.7 ta-patterns content before builder removes from SPEC. Surgical update next turn or as part of build phase. |

### Sibling sub-drops (retroactive via DROP_5b OR new DROP_5c)

| File | Affected by | Status |
|---|---|---|
| `DROP_5.1_.../SKETCH.md` + `PLAN.md` | Streams A, B, C, D, E | Tracked for DROP_5b retroactive: doc-side adapter ports (md via ta-pkg/backend/md + record; pdf via pdfcpu wrap; docx via nguyenthenguyen/docx pending license; txt via stdlib); per-language `DepManifestParser` + `StdlibDetector` ports; per-language `IDBuilder` port; `code.Block` decomp into language-neutral core + per-language extension types. |
| `DROP_5.4` / `5.5` / `5.6` / `5.7` (not yet scaffolded) | Pending scaffold | 5.7 absorbs §1.1.17 full clauses + §7 execution model integration. 5.6 owns concept canonical-ID + algo registry. 5.5 owns config cascade. 5.4 owns GDD primitives + file_write_mode. |
| `DROP_5b` retroactive | All streams | Scope expanded: doc-side ports, IDBuilder ports, code.Block decomp, hexagonal violation fix, `[FUTURE §X]` marker resolution. |
| `DROP_5c` (NEW; possible) | Stream C flagship | Dedicated sub-drop for hexagonal violation fix IF DROP_5b retroactive doesn't absorb it. Dev decides. |
| `DROP_6+` | All streams | First real Go code drop (Logger slog port per existing plan). Polyglot precondition: hexagonal violation must be fixed first. |
| `DROP_16+` per-format adapter drops | Stream B, D | Per-format adapters consume ta `pkg/` packages: `internal/lang/md/`, `internal/lang/pdf/`, `internal/lang/docx/`, `internal/lang/txt/`. Doc-side concrete predicate enumeration for `doc.*` / `concept.*` / `paper.*` types. |

### Cross-org files (org-controlled, READ-ONLY for hylla-next research)

| File | Affected by | Status |
|---|---|---|
| ta repo at `/Users/evanschultz/Documents/Code/hylla/ta/main/` | Stream D | ta-as-library path requires §8 internal→pkg restructure. Documented in `POLYGLOT_REQUIREMENTS_FOR_TA.md` §8. ta-owner decides scope/timing. Dev moves the requirements doc to ta/main/POLYGLOT_REQUIREMENTS.md manually. |

### Cross-format library license verifications

| Library | Affected by | Status |
|---|---|---|
| `pdfcpu` | Stream B + D | Pending license verify (likely Apache 2.0). DROP_16+ owner verifies before adoption. |
| `nguyenthenguyen/docx` | Stream B + D | Pending license verify. DROP_16+ owner verifies. |
| `yuin/goldmark` (indirect via ta) | Stream B + D | Pending license verify (high confidence MIT). |
| `unioffice` | Stream B + D | REJECTED — commercial metered-key per Context7 quote. Not adopted. |
| `evanmschultz/laslig` (ta dep) | Stream D | Pending license verify (also evanmschultz-owned). |
| `odvcencio/gotreesitter` (ta dep) | Stream D | Pending license verify. |

### Research artifacts (durable, never `git rm`d)

| File | Status |
|---|---|
| `RESEARCH/FILE_UPDATE_TRACKER.md` | THIS file — updated 2026-05-13 (R3 SKETCH landed phase) |
| `RESEARCH/dgraph_v25_dep_shape.md` | committed |
| `RESEARCH/doc_parsing_libs.md` | committed |
| `RESEARCH/hylla_audit.md` | committed |
| `RESEARCH/ta_polyglot_summary.md` | committed |
| `RESEARCH/id_gen_and_pointers.md` | committed |
| `RESEARCH/ta_inspiration_history.md` | **pending archive** — current SPEC §6.7 ta-patterns content moves here when builder rewrites §6.7 during Phase 4 |

---

## Phase status (2026-05-13)

- ✅ Research streams A-E completed.
- ✅ SKETCH R3 clean rewrite landed.
- ✅ `POLYGLOT_REQUIREMENTS_FOR_TA.md` landed at polyglot-foundation root (dev moves manually).
- ✅ PLAN R2 — planner subagent clean rewrite landed (A1-A38).
- ✅ Surgical updates to POLYGLOT_GDD_DESIGN_NOTES (Part XIX REVISED + Part XX NEW).
- ✅ Surgical updates to REFINEMENTS (12 post-MVP items added).
- ✅ Surgical updates to OWNERSHIP_CONTRACT (table rows revised + new rows added; §1.1.17 status updated).
- ✅ QA twins R2 completed — proof PASS (2 nits); falsification FAIL (4 confirmed + 2 low).
- ✅ R2 fix-pass 2026-05-13: 8 sub-findings absorbed orch-direct:
  - F-R2-1 (HIGH) — SKETCH §13.6 sentinel rewritten to use `git diff` form (SPEC.md has zero existing @index; schema decorations live in dgraph_v25.dql).
  - F-R2-2 (HIGH) — SKETCH §11.1 block-quote text fixed (`owned by §7.`; removed `(5.7 scope)`). §11.2 consolidated; R3-correction paragraph dropped.
  - F-R2-3 (MEDIUM) — PLAN A10 expanded with explicit §6.6.1-§6.6.5 heading-text guidance.
  - F-R2-4 (LOW) — Design notes XII.3 row 798 split into edge-level + node-level rows (algo_metadata stays JSON for edges; enrichment_* flat predicates for nodes per LOCK §14.3).
  - F-R2-6 (LOW) — PLAN A33 sentinel §13.47.b added (catches bare `5.7`-style workflow-version tokens).
  - F-R2-7 (LOW) — PLAN A36 scope extended to §5.X headings.
  - Proof 1.1 (low) — Design notes Part XVIII.2 OS-junk group expanded with `basename_prefix` predicate + Mac `._*` resource forks + 5-predicate grammar summary.
  - Proof 1.2 (low) — Design notes Part XIX REVISED line 1428 typo `Part XX(?)` fixed to `SKETCH R3 §14.3 LOCK`.
- ✅ QA twins R3 completed — proof PASS (8/8 R2 fixes verified verbatim; 15 no-regression spot-checks clear); falsification FAIL (1 HIGH coverage gap + 1 LOW wording imprecision).
- ✅ R3 fix-pass 2026-05-14: 2 sub-findings absorbed orch-direct:
  - F-R3-1 (HIGH) — OWNERSHIP_CONTRACT §7 line 157 stale references fixed: `enrichment_metadata.review_due` JSON-wrapper sub-field replaced with `enrichment_review_due: bool @index(bool)` flat predicate per LOCK §14.3; `visibility` classifier reference removed (DROPPED from MVP per dev simplification 2026-05-12; SKETCH §15.13). Root cause: F-R2-4 fix-pass sweep was scoped to design-notes Part XII.3 row 798 but didn't sweep all canonical docs for the same stale conflation.
  - F-R3-2 (LOW) — Wording precision fix in OWNERSHIP_CONTRACT row 38 + POLYGLOT_GDD_DESIGN_NOTES line 799: "5 sibling top-level @index'd predicates" → "5 sibling top-level scalar predicates (3 with @index on hot query paths; 2 non-indexed)". Only 3 of 5 (algo_provenance, algo_version, review_due) carry @index; last_reviewed_at (datetime) + review_pass (int) are non-indexed per SKETCH §4.2.
- ✅ QA twins R4 completed — proof FAIL (1 HIGH F-R4-1 same-pattern-as-F-R3-1 coverage gap); falsification FAIL (3 findings: F-R4-1 dup + F-R4-2 MEDIUM `algo_metadata` mis-citation + F-R4-3 LOW imprecise wording in 3 more sites). Both twins flagged RECURRING NARROW-SCOPE-FIX-PASS PATTERN — fix-pass kept fixing named targets, missing same-concept instances elsewhere.
- ✅ R4 fix-pass 2026-05-14: 4 distinct edits across 4 files absorbed orch-direct:
  - F-R4-1 (HIGH/MEDIUM) — OWNERSHIP_CONTRACT line 144 5.7-SKETCH-author prompt directive: dropped "+ 2 visibility" reference; changed "5 tuple sub-axis additions" → "3 concurrency tuple sub-axis additions" + explicit cite to design notes Part XVIII.6 + SKETCH §15.13 (visibility classifier DROPPED per dev simplification 2026-05-12).
  - F-R4-2 (MEDIUM) — OWNERSHIP_CONTRACT line 47 algo registry row: `algo_metadata` (wrong field) replaced with `enrichment_algo_provenance` (node-level scalar predicate per LOCK §14.3; distinct from edge-level `algo_metadata` per Part IX.4).
  - F-R4-3 (LOW) — wording precision fix at 3 additional sites: SKETCH line 17 (also fixed `enrichment_metadata` framing → `enrichment_*` family), PLAN line 21, design notes line 1432. All now read "5 sibling top-level scalar predicates (3 with @index on hot query paths; 2 non-indexed)".
- ✅ Stream F (LLM API library research) completed 2026-05-14 — deliverable at `RESEARCH/llm_api_lib.md`. Recommendation: stay on fantasy under environment-permission uncertainty (WebSearch/WebFetch denied; live-internet axes unverified). Follow-up routed to REFINEMENTS.md.
- ✅ Exhaustive doc-wide sweep — R5 proof's full-Read sweep across 12 stale-token patterns returned ZERO stale-canonical residue. Pattern declared BROKEN.
- ✅ QA twins R5 completed 2026-05-14 — proof PASS (all R4 fixes verified verbatim; 12-pattern sweep clean); falsification FAIL (3 LOW findings on DIFFERENT axis — sentinel-precision / cross-ref-typo within PLAN+SKETCH internal coordination). Falsification's own pattern-break verdict: BROKEN on stale-concept axis.
- ✅ R5 fix-pass 2026-05-14: 3 trivial mechanical edits absorbed orch-direct:
  - F-R5-1 (LOW) — PLAN A29: added parallel negative-sentinel `grep -cE 'summary_policy\.doc_files.*pending' SPEC.md returns 0` (matches A27's pattern).
  - F-R5-2 (LOW) — SKETCH §11.4 typo: `§13.49` → `§13.44` (1-char fix; cited correct scheduler-content sentinel ID).
  - F-R5-3 (LOW) — SKETCH §13 list: added §13.47.b entry that PLAN A33 references (back-propagated R2 F-R2-6 absorption from PLAN-only to SKETCH list).
- ⏳ Archive existing SPEC §6.7 ta-patterns to `RESEARCH/ta_inspiration_history.md` — builder does this during Phase 4 per PLAN R2 A13.
- ⏳ SPEC.md amendments — Phase 4 builder work; AFTER plan-QA R4 absorption commit lands (THIS commit).

---

## Update protocol

After each phase lands:

1. Orch reviews changes.
2. Orch updates "Status" columns above per file edit.
3. Orch identifies any NEW files surfaced and adds rows.
4. After all phases close: this tracker carries the audit trail; never `git rm`d.
