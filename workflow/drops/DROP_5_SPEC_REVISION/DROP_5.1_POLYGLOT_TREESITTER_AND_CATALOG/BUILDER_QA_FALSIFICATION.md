# DROP_5.1 — Build-QA Falsification

Append a `## Droplet N.M — Round K` section per QA round. See `workflow/drops/WORKFLOW.md` § "Phase 5 — Build-QA" for what each section should contain.

## Droplet 5.1.1 — Round 1

- **Verdict:** `pass-with-mitigations`
- **Reviewer:** `go-qa-falsification-agent` (opus)
- **Started:** 2026-05-12
- **Scope:** falsification attack across 17 enumerated axes against builder's SPEC.md amendments at HEAD (commit `3256d4f feat(spec): drop 5.1 polyglot foundation + 3-tier catalog + lsp + invariants`).
- **Inputs read:** SPEC.md (committed), DROP_5.1 PLAN.md, DROP_5 container PLAN.md, SKETCH.md R3, BUILDER_WORKLOG.md, PLAN_QA_FALSIFICATION.md (C2 absorption context), POLYGLOT_GDD_DESIGN_NOTES.md Part III.1, git diff of SPEC.md vs HEAD~1.

### Counterexamples

#### C1 — `DROP_13` workflow drop-ID leaked into SPEC §6.2 kind-registry clause AND cross-reference factually wrong (CONFIRMED)

**Severity:** medium-high — violates A15 spirit + §6.2 ↔ §10.10 self-contradiction.

**Location:** `SPEC.md:630`.

**Evidence (verbatim from current SPEC text):**

```
The is-a hierarchy lives in a Hylla-internal kind registry. Contract declared here; Go implementation lands at the first kind-emitting adapter drop (DROP_13 per §10.10).
```

This is in the `git diff HEAD~1 -- SPEC.md` additions (confirmed via `rg 'DROP_' /tmp/spec_diff.txt` → exactly 1 match, on the line above).

**Two distinct sub-issues bundled here:**

**C1a — A15 sentinel-vs-prose mismatch (drop-ID leak).**

PLAN.md A15 prose: *"Cross-references from §6.2 / §6.9 / §6.10 to §6.6 (never-use-ta-directly) are present and not orphaned. Forward-references in §1.2.4 use SPEC §-anchors only (e.g. `§3.1.3`, `§3.1.X`); NO workflow drop-IDs (`5.2`, `5.5`, `DROP_5.2`, etc.) appear in SPEC.md additions."*

A15 sentinel: `git diff SPEC.md | grep -E '^\+.*\b(DROP_)?5\.[1-6]\b'` — scoped only to `5.[1-6]`, returns zero (sentinel letter-test PASSES).

But the prose closes with `etc.` and the inline rationale in the PLAN's "(C2 absorption — the SPEC.md artifact must NOT carry workflow drop-IDs like `5.2`/`5.5`/`DROP_5.2`; SPEC is contract doc, drop-IDs are workflow-internal.)" — the C2 absorption rule is *generic to all workflow drop-IDs*, not just 5.x range. `DROP_13` is a workflow drop-ID; SPEC §6.2 is contract doc; therefore the leak violates the C2 absorption rule.

**Authority check:** PLAN_QA_FALSIFICATION.md C2 absorption > PLAN.md sentinel narrow regex. The narrow regex is an implementation check; the C2 prose is the canonical bar.

**Builder's worklog acknowledges** the rule applies to §1.2.4 ("Used §3.1.3 and §3.1.X SPEC-anchors rather than '5.2'/'5.5' drop-IDs … SPEC artifact must not import workflow-layer drop-IDs") but the builder did NOT apply the same discipline to §6.2's kind-registry clause. The DROP_13 reference came from PLAN.md Notes #4 ("deferred to DROP_13") which the builder transcribed verbatim.

**C1b — `per §10.10` cross-reference factually wrong.**

The line claims "DROP_13 per §10.10". Reading SPEC.md §10.10 (line 968-988) — the drop sequence at §10.10 assigns:

- DROP_8: per-language tree-sitter adapters (Go + Python + TypeScript / JavaScript + Rust per §6.5; sub-drops per language; markdown adapter per §6.6 with ta-inspired hand-rolled scanner option per §6.7).
- DROP_13: **TUI rebuild on hex boundary + lykta-styling (§8.1).**

§10.10's DROP_13 is **NOT** "the first kind-emitting adapter drop." Per §10.10's own ordering, the first kind-emitting adapter drop is DROP_8 (per-language tree-sitter adapters). The builder's `per §10.10` cross-reference is **factually incorrect** — it references §10.10 as the source for an assignment that §10.10 contradicts.

The mismatch traces to SKETCH §14.16, which says "DROP_13 (Markdown doc-adapter, first kind-emitting drop per design notes XII.2)." Design notes XII.2 has its OWN drop sequence (Part XII, lines 693-712) where DROP_13 = Markdown doc adapter. So we have TWO conflicting drop sequences:
- SPEC §10.10 (pre-existing, committed since DROP_2): DROP_13 = TUI rebuild.
- Design notes XII.2 (companion design doc): DROP_13 = Markdown doc adapter (first kind-emitting drop).

Builder transcribed the design-notes-XII.2 framing into SPEC text but cited `per §10.10`, creating a SPEC self-contradiction. SPEC §6.2 now claims §10.10 supports a DROP_13 = kind-emitter assignment that §10.10 itself does not support.

**Authority chain:** SPEC §10.10 (existing, in-SPEC) > design notes Part XII.2 (companion doc) > SKETCH §14.16 > PLAN Notes > builder transcription. The builder violated the chain by transcribing the design-notes assignment without checking SPEC §10.10.

**Fix path (single surgical edit at SPEC.md:630):**

Replace:

```
The is-a hierarchy lives in a Hylla-internal kind registry. Contract declared here; Go implementation lands at the first kind-emitting adapter drop (DROP_13 per §10.10).
```

With (option A — pure §-anchored, no drop-ID):

```
The is-a hierarchy lives in a Hylla-internal kind registry. Contract declared here; Go implementation lands at the first kind-emitting adapter drop (per §10.10 drop sequence).
```

OR (option B — explicit cross-reference but with the right drop ID per §10.10's existing assignment):

```
The is-a hierarchy lives in a Hylla-internal kind registry. Contract declared here; Go implementation lands at the first kind-emitting adapter drop (DROP_8 per §10.10).
```

Recommend Option A — strictly preserves A15 / C2 discipline (no workflow drop-IDs in SPEC) and avoids re-litigating which numbered drop emits kinds first (design notes XII.2 and SPEC §10.10 disagree; option A elides the question entirely until the broader drop sequence reconciliation lands in a later container drop). Option B fixes the factual error but still leaves a drop-ID in SPEC.

Whichever option lands, the SPEC drop-ID sequence reconciliation (design notes XII.2 vs §10.10) is a SEPARATE concern that does NOT block 5.1 — that's container-level coherence work or downstream sub-drop work, not 5.1's scope.

### Findings

#### F1 — `### §6.x` vs `### 6.x` heading-prefix inconsistency (NOTE, not a counterexample)

**Severity:** low — stylistic polish gap, not a SPEC-correctness violation.

**Evidence:** `rg '^### [§]?6' SPEC.md` returns 10 matches:

- `### 6.1 Per-language ingestion contract`
- `### §6.2 3-tier hierarchical kind catalog` ← `§` prefix
- `### 6.3 Enrichment hooks language-agnostic`
- `### 6.4 MCP search shape across all ingested languages`
- `### 6.5 Language set — 12 MVP languages + 8 post-MVP languages`
- `### 6.6 Doc-format adapters + ta-inspiration discipline`
- `### 6.7 Patterns from ta worth evaluating (inspiration, not integration)`
- `### §6.8 LSP shipping strategy — 3-tier (Hylla-distribution-bundled by default)` ← `§` prefix
- `### §6.9 Hierarchical-ID generation — ta-inspired (NOT ta-using)` ← `§` prefix
- `### §6.10 Token-count-aware splitting cascade` ← `§` prefix

§6.1/6.3/6.4/6.5/6.6/6.7 use bare `6.x`; §6.2/6.8/6.9/6.10 use `§6.x`. Builder worklog line 30 explicitly notes the §6.2 prefix change as deliberate ("All use `### §N.X` shape") — but §6.5 / §6.6 were also re-titled by this droplet and did NOT receive the `§` prefix.

Builder applied the prefix to:
- §6.2 (rewritten body)
- §6.8 / §6.9 / §6.10 (sentinel-required: `^### §6\.8`, `^### §6\.9`, `^### §6\.10`)

Builder did NOT apply the prefix to §6.5 / §6.6 (also rewritten/retitled).

**Impact:** zero functional impact on sentinels; cosmetic only.

**Recommendation:** either strip the `§` prefix from §6.2 / §6.8 / §6.9 / §6.10 (and update sentinels) OR add `§` to all 10 §6.x H3 headings. NOT a 5.1 blocker — punt to a future "SPEC style sweep" drop or fix opportunistically when SPEC § anchors get standardized project-wide.

### Attack-axis walk (all 17, plus PLAN_QA_FALSIFICATION C-series spot-check)

#### Axis 1 — §6.6 `###` heading rename (`Markdown ingestion + the ta-inspiration source` → `Doc-format adapters + ta-inspiration discipline`)

**REFUTED.** A13 sentinel `^-## ` only catches H2 deletions; renames at H3 don't trigger it. SKETCH §13.13 explicitly says "the existing §6 structure expands, not contracts." The §6.6 rename keeps the section number (6.6), preserves the markdown-specific content (line 681 retains "Markdown ingestion is load-bearing for research-paper artifacts ..."), and broadens the title scope to match the broadened content scope (markdown-only → all doc formats). Net: section title scope expanded, body content expanded, no removal of pre-existing prose. New title is descriptive of the new (broader) content. PASS A13 spirit.

#### Axis 2 — §1.2.4 amendment scope (original 1-line metric prose preserved)

**REFUTED.** SPEC.md:36 retains verbatim: `rebuild MCP must measurably beat raw Grep on the library-name-lookup axis where Hylla currently loses (see tillsyn/main/HYLLA_REFINEMENTS.md:30 — quantitative net-cost finding from droplet 2.3)`. Original prose intact at the front of the §1.2.4 bullet; new content appended after via "Three composable rules govern …". PASS.

#### Axis 3 — §1.1.X numbering integrity (§1.1.11/12/13 added without gaps or duplicates)

**REFUTED.** `rg '^- \*\*§1\.1\.[0-9]+' SPEC.md` returns 13 matches (lines 17-29), sequential §1.1.1 through §1.1.13, no gaps, no duplicates. Matches the pre-reserved slots in DROP_5 container PLAN.md (§87-§93). PASS.

#### Axis 4 — Verbatim-phrase exactness (8 sentinels)

**REFUTED on all 8.** Walked each:

- `SQLite explicitly NOT used` → line 29, in §1.1.13 (CORRECT section per PLAN A11 — sentinel §13.8 requires §1.1.13). PASS.
- `12 MVP languages` → line 647 (§6.5). PASS.
- `LSP-required-from-day-one` → lines 27 (§1.1.11), 555 (§6.1). PASS.
- `NEVER USE ta DIRECTLY` → line 677 (§6.6). PASS.
- `Method is-a Function` → line 622 (§6.2). PASS.
- `MatchArm is-a Pattern` → line 623 (§6.2). PASS.
- `Trait is-a Abstraction` → line 624 (§6.2). PASS.
- Sentinel §13.9 regex `parent's.{0,30}content.{0,30}INCLUDES` → matches line 616 in §6.2 content-duplication-invariant subsection. PASS.

#### Axis 5 — Drop-IDs in SPEC additions sentinel (`^\+.*\b(DROP_)?5\.[1-6]\b`)

**REFUTED for sentinel letter-test; see C1 for prose-test failure on a different drop-ID.**

`git diff HEAD~1 -- SPEC.md | rg '^\+.*\b(DROP_)?5\.[1-6]\b'` returns ZERO matches. Sentinel passes. PASS for the explicit A15 sentinel.

Broader drop-ID scan `git diff HEAD~1 -- SPEC.md | rg 'DROP_'` returns ONE match: `(DROP_13 per §10.10)` at SPEC.md:630 — see C1.

#### Axis 6 — §6.2 content-duplication invariant prose ambiguity

**REFUTED.** Line 616: *"Every tier-1 parent's `content` field INCLUDES the full text of its tier-2 and tier-3 children. A `Function`'s `content` = its entire `{ … }` body INCLUDING embedded docstrings, comments, loop bodies, allocation sites, resource acquisitions, function calls …"* — direction unambiguous: parent INCLUDES child. Multiple reinforcements ("Same text, two places", "Intentional redundancy for queryability", "loop's text appears in both the parent `Function`'s content AND the `LoopStatement` tier-2 child's content"). A SPEC reader cannot reasonably interpret this as "parent's content excludes child text." PASS.

#### Axis 7 — Kind-registry §3.5 sub-clause completeness (a/b/c)

**REFUTED.** PLAN A1 references "§3.5 kind-registry clause" but SKETCH §3 (which decomposes SPEC §6.2) is the actual source — PLAN's "§3.5" is a confused cross-reference (SPEC's own §3.5 is "Per-config-field migration", unrelated). The kind-registry content lives in SPEC §6.2 at lines 628-635, with all three required sub-clauses:

- (a) Package named: line 632 `Registry package: internal/core/kindregistry/`.
- (b) Adapter `init()` registration contract: line 633 `Adapter init() registers its emitted kinds + family memberships at registration time.`
- (c) `IsA()` queryability: line 635 `Registry queryable via kindregistry.IsA(Method, Function) → true.`

All three present. Sentinel §13.15 (`kindregistry|kind.registry|kind registry`) returns 3 matches. PASS.

#### Axis 8 — MVP is-a relationships completeness (all 3 verbatim)

**REFUTED.** Already verified in Axis 4. Lines 622-624 contain all three: `Method is-a Function`, `MatchArm is-a Pattern`, `Trait is-a Abstraction`. PASS.

#### Axis 9 — Tier-2 catalog completeness (8 MVP kinds)

**REFUTED.** Lines 597-600 table contains:

- `Allocation`, `ResourceAcquisition`, `ResourceRelease` (Memory/resource)
- `EarlyReturn`, `Panic`/`Throw`, `Defer`/`Finally` (Control-flow significant)
- `FunctionCall` (Calls — selective)
- `Spawn` (Async)

8 distinct kinds matching the planner's expected MVP set. Also referenced in §1.2.4.4 (line 40) and §6.1 tier-2 emission contract (line 557). PASS.

#### Axis 10 — Code-side + doc-side catalog separation (both labeled)

**REFUTED.** §6.2 explicitly labels:

- Line 567: `**Code-side, Tier 1** (per design notes Part I.3.1):`
- Line 581: `**Document-side, Tier 1** (per design notes Part II):`
- Line 593: `**Code-side, Tier 2 — MVP set** (per design notes Part I.3.2):`
- Line 602: `**Document-side, Tier 2** (per design notes Part I.3.3):`
- Line 612: `**Document-side, Tier 3**: `

Both axes separately labeled with explicit headers. PASS.

#### Axis 11 — LSP Tier-A list completeness

**REFUTED.** §6.8 Tier-A table (lines 704-711) contains:

- gopls (Go) ✓
- sourcekit-lsp (Swift) ✓
- typescript-language-server (TypeScript / JavaScript) ✓
- html-language-server (HTML) ✓
- css-language-server (CSS) ✓
- ruff (Python) ✓
- rust-analyzer (Rust) — flagged "subject to per-arch distribution-size budget" ✓
- clangd (C / C++) — flagged "subject to per-arch distribution-size budget" ✓

All 6 baseline + 2 size-borderline present, with correct flagging. PASS.

#### Axis 12 — §6.9 hierarchical-ID format spec verbatim

**REFUTED.** Line 731: `**Format**: <artifact_ref>/<file-path>/<section-slug-chain>/<paragraph-index>` — verbatim from acceptance criterion. Example at line 733. Slug-derivation rules at line 735. Stable-slug-on-first-encounter at line 737. Same-title disambiguation at line 739. Format-agnostic at line 741. PASS.

#### Axis 13 — §6.10 splitting cascade order (NO word-boundary fallback per R3 C15)

**REFUTED.** Lines 751-754:

1. Sentence boundary (`. ` / `? ` / `! ` followed by whitespace).
2. Clause boundary (`, ` / `; `).
3. If still too large → KEEP THE PARAGRAPH INTACT + set `metadata.split_exhausted=true` + `metadata.split_token_count=<N>`.

NO word-boundary fallback step. Word boundary is only mentioned in the "Rationale" subsection (line 760) explaining WHY it was rejected: *"word-boundary splits would destroy semantic units (mid-word breaks, broken qualified identifiers, truncated code spans)."* This matches R3 C15 absorption (PLAN A7 + SKETCH §9 + §14 lock). PLAN.md line 23 scope-prose says "cascade sentence-boundary → clause-boundary → word-boundary fallback" but that's informal scope summary; the binding acceptance criterion A7 explicitly says "no new kind created — R3 C15 absorption" with the keep-intact + flag-on-Paragraph step in its place. SPEC text matches A7 binding criterion, not PLAN scope summary. PASS.

#### Axis 14 — Forward-references in §1.2.4 use SPEC §-anchors not drop-IDs

**REFUTED.** §1.2.4 (lines 36-41) cross-refs:

- Line 36: `EnrichmentMode (§3.1.5)` — §-anchored.
- Line 41 "Scope fence": `future §3.1.3 expansion (tuple sub-axes)` + `future §3.1.X config-cascade section` — both §-anchored.

NO drop-IDs in §1.2.4. PASS. (See C1 for the §6.2-localized drop-ID leak, which is OUTSIDE §1.2.4 and a separate issue.)

#### Axis 15 — Deferrals not leaked (4 items remain deferred)

**REFUTED on all 4.**

- **hylla-project.md SQLite hedge cleanup**: PLAN Notes mark as "DONE in hylla-planning repo during R3 (SKETCH §14.13). No action in this droplet." The SPEC text in §1.1.13 (line 29) carries the general SQLite-NOT-used invariant without re-citing the hylla-project.md cleanup. Cleanup happened in a sibling repo, not in this droplet's SPEC text. PASS.
- **LSP Tier-A specific bundle manifest**: SPEC §6.8 line 713 explicitly says *"specific Tier-A vs Tier-B partition for size-borderline LSPs (rust-analyzer, clangd) is finalized at the LSP-shipping rebuild drop — that drop commits the specific bundle manifest. The 3-tier strategy is LOCKED here; membership for size-borderline entries is deferred."* Strategy LOCKED; specific membership DEFERRED. PASS.
- **never-use-ta import-grep sentinel**: SPEC §6.6 line 679 explicitly says *"Mechanical enforcement of this sentinel (import-grep against `ta/` paths) is deferred to the first language-adapter drop where Go imports actually land — the current sub-drop (5.1) has no Go code, so the sentinel has nothing to check. The discipline LOCK is recorded here; sentinel enforcement arrives with the first import-bearing rebuild drop."* Discipline LOCKED; sentinel DEFERRED. PASS.
- **Kind-registry Go package implementation**: SPEC §6.2 line 628 explicitly says *"declared contract, implementation in later drop"* and line 630 *"Go implementation lands at the first kind-emitting adapter drop"*. Contract declared; Go code DEFERRED. PASS on the deferral itself; the specific cross-reference `(DROP_13 per §10.10)` is C1.

#### Axis 16 — Acceptance-bullet vs SPEC-text random spot-check (3 picked)

**REFUTED on all 3.**

- **A6 (§6.9 title literal phrase "ta-inspired (NOT ta-using)")**: SPEC line 727 — `### §6.9 Hierarchical-ID generation — ta-inspired (NOT ta-using)`. Literal phrase present in title. PASS.
- **A11 (§1.1.13 verbatim "SQLite explicitly NOT used")**: SPEC line 29 — `**§1.1.13 Hylla does NOT use SQLite under any condition. SQLite explicitly NOT used.**`. Verbatim phrase present in invariant heading text. PASS.
- **A8 (§1.2.4 cross-refs use §-anchors)**: lines 36-41 — `§3.1.5`, `§3.1.3 expansion`, `§3.1.X config-cascade section`. All §-anchored. PASS for §1.2.4. (C1 is a separate §6.2 issue, not an A8 §1.2.4 issue.)

#### Axis 17 — 12 MVP language list precision against design notes Part III.1

**REFUTED.** SPEC line 649: `Go, TypeScript, JavaScript, Python, Rust, Java, C, C++, C#, Swift, Kotlin, Ruby` — 12 distinct names, no duplicates, no extras. Cross-checked against design notes line 168: `Go, TypeScript, JavaScript, Python, Rust, Java, C, C++, C#, Swift, Kotlin, Ruby` — **identical**. PASS.

### Hylla Feedback

N/A — droplet 5.1.1 touched only `SPEC.md` (worktree-root markdown). Hylla is Go-only today; no Hylla MCP queries were relevant for falsification. All evidence-gathering used `rg` over markdown + `Read` of SPEC.md and supporting docs + `git diff HEAD~1 -- SPEC.md`. No Hylla-tool fallback misses to record.

### Summary

- **17 attack axes walked.** 16 axes REFUTED with concrete evidence. 1 axis (Axis 5, drop-IDs-in-SPEC) PASSES on the narrow sentinel letter-test but uncovered a broader drop-ID leak surface that the planner's sentinel regex didn't cover — see C1.
- **1 CONFIRMED counterexample (C1)**: SPEC.md:630 `(DROP_13 per §10.10)` violates A15's C2-absorption spirit (no workflow drop-IDs in SPEC additions) AND contains a factual cross-reference error (§10.10's DROP_13 = TUI rebuild, NOT first kind-emitting drop).
- **1 minor finding (F1)**: `§` prefix inconsistency across §6.x H3 headings (§6.2 / §6.8 / §6.9 / §6.10 have `§` prefix; §6.5 / §6.6 do not, despite being newly-retitled in this droplet). Cosmetic only.
- **Verdict: `pass-with-mitigations`.** C1 is a real violation but the SPEC text can be re-anchored with a single surgical edit at line 630 (no renumbering, no other-section impact). F1 is cosmetic and not 5.1-blocking. Recommend routing C1 back to builder for a single-line fix (Option A from C1 fix-path section); F1 can be punted to a future SPEC-style-sweep drop or fixed opportunistically.

### TL;DR

- T1: SPEC.md:630 leaks `DROP_13` workflow drop-ID into a SPEC §6.2 cross-reference, violating A15's C2-absorption spirit despite the narrow A15 sentinel regex (`5.[1-6]`) passing on letter-test.
- T2: The `per §10.10` clause in the same line is factually wrong — §10.10's DROP_13 is "TUI rebuild on hex boundary + lykta-styling", NOT "first kind-emitting adapter drop"; the kind-emission drop per §10.10 is DROP_8.
- T3: Recommend Option A surgical fix: rewrite line 630 to `(per §10.10 drop sequence)` — strips the drop-ID entirely while preserving the §-anchored deferral framing.
- T4: All other 16 falsification axes REFUTED — 8 verbatim sentinels pass, 13 §1.1.x invariants sequential without gaps, tier-2 8-kind set complete, LSP Tier-A 8-LSP list complete, code-side + doc-side catalogs separately labeled, splitting cascade correctly omits word-boundary fallback, §1.2.4 cross-refs §-anchored, all 4 deferrals preserved.
- T5: Minor cosmetic finding F1 — `§` prefix inconsistency across §6.x H3 headings; not 5.1-blocking, punt to future style sweep.
