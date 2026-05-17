# DROP_5b — Builder QA Proof

Append a `## Droplet N.M — Round K` section per build-QA proof pass. See `workflow/drops/WORKFLOW.md` § "Phase 5 — Build-QA (per droplet)" for what each section should contain. Rounds accumulate — never `git rm` between rounds.

## Droplet 5b.5 — Round 1 (Proof)

- **Verdict:** pass
- **Round:** 1
- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-16
- **Claim under review:** Builder added 5 `§1.1.17`/`§7` cross-reference anchors to SPEC.md at §1.1.7 (SPEC:32), §1.1.16 (SPEC:41), §3.1.3 Rule 4 (SPEC:267), Rule 5 (SPEC:268), and Rule 6 (SPEC:269); skipped §3.1.3 trust sub-axis (SPEC:271-278) per the PLAN's conditional-skip clause for "purely declarative filter-value rules." Builder reports 6/6 ACs satisfied; markdown-only droplet, no mage gate.

### Evidence by acceptance criterion

| AC | Criterion | Evidence | Result |
|---|---|---|---|
| 1 | `rg "§1\.1\.17" SPEC.md` count ≥ 30 (pre-5b baseline ~25, +5 from this droplet) | `rg -c "§1\.1\.17" SPEC.md` returns **30**. Pre-5b baseline of ~25 + 5 new anchors = 30. Threshold ≥30 met exactly. | PASS |
| 2 | §1.1.16 prose includes a direct `§1.1.17`/`§7` reference | Read of `SPEC.md:41` (§1.1.16 paragraph) confirms verbatim trailing sentence: `All operation paths in this invariant — search-result filtering, graph-nav tunneling, and write-op scope enforcement — run per §1.1.17 and §7.` Sentence placed immediately before the `*Falsifiable:*` clause as the PLAN specified. | PASS |
| 3 | §1.1.7 prose includes a `§1.1.17`/`§7` reference | Read of `SPEC.md:32` (§1.1.7 paragraph) confirms verbatim trailing sentence: `All operation paths in this invariant — schema-rewriting, dynamic kind-filter application, and tools/list generation — run per §1.1.17 and §7.` Sentence placed immediately before the `*Falsifiable:*` clause as the PLAN specified. | PASS |
| 4 | §3.1.3 Rules 4, 5, 6 each include a `§1.1.17`/`§7` reference | Three per-rule anchors confirmed via targeted `rg`: `rg "Server-side filtering operations run per" SPEC.md` → `SPEC.md:267`; `rg "Graph-nav tunneling operations run per" SPEC.md` → `SPEC.md:268`; `rg "Dynamic-schema generation operations run per" SPEC.md` → `SPEC.md:269`. Each per-rule sentence is structurally parallel: `<Subject> operations run per §1.1.17 and §7.` Per-rule anchors (rather than a single shared anchor) were the correct choice — only per-rule anchoring yields the +5 line count required by AC 1 (a shared anchor would yield +3 only, failing AC 1). | PASS |
| 5 | No anchor re-states the §1.1.17 invariant text — anchors only (per §6 discipline) | All 5 anchors verified terse cross-refs only. §1.1.7 anchor (SPEC:32): names 3 operation paths in this invariant by short label (schema-rewriting / dynamic kind-filter application / tools/list generation), no restatement of §1.1.17's "concurrent by construction" thesis. §1.1.16 anchor (SPEC:41): same pattern (search-result filtering / graph-nav tunneling / write-op scope enforcement). Rules 4/5/6 anchors (SPEC:267/268/269): single-clause sentences of form "<Subject> run per §1.1.17 and §7." Nothing duplicates §1.1.17's clauses (a-f falsifiables, ready-queue scheduler text, lock-discipline text). | PASS |
| 6 | Builder re-anchored against current §1.1.7, §1.1.16, §3.1.3 positions before editing | `BUILDER_WORKLOG.md` "Line re-anchoring" subsection attests the builder re-confirmed each site's current line number (32, 41, 267-269, 271) before editing. Worklog table records each anchor's post-edit line position. Live `SPEC.md` Read at offsets 28-47 and 260-285 confirms anchors landed at exactly the claimed lines (32, 41, 267, 268, 269) with the existing surrounding text intact (no §1.1.7 falsifiable clause shifted, no §1.1.16 falsifiable clause shifted, no Rule 1-3 / Rule 7+ damage). | PASS |

### Trust sub-axis skip — judgment audit

The PLAN scope conditioned the trust sub-axis anchor on whether rules describe "operation paths (reads, writes)" vs "purely declarative filter-value rules." Builder skipped.

Reviewing SPEC.md:271-278 (trust sub-axis block) verbatim:

- "Empty allowlist + empty denylist = trust all. No algo_provenance filtering by default."
- "Non-empty allowlist: only edges whose `algo_provenance` matches an entry are returned."
- "Non-empty denylist: edges whose `algo_provenance` matches an entry are excluded."
- "Threshold: edges with `confidence < trust.confidence_threshold` are excluded."
- "Composition: allowlist AND NOT denylist AND confidence ≥ threshold."
- "Fail-loud overlap rule."

Compare against Rule 4 (`SPEC.md:267`) which explicitly says "Filtering is server-side by construction, not consumer-side post-filtering" — an OPERATIONAL claim about how/where filtering executes.

The trust sub-axis rules describe set-membership semantics (which edges qualify) without explicit operational framing about server-side vs concurrent execution. They are decision tables for filter values, not execution-path descriptions. The skip judgment is defensible per the PLAN's conditional clause.

**Mitigating note:** trust filtering IS applied at request time, so it IS an operation path in the same broad sense as kind/language filtering. However, the trust sub-axis text reads as filter-value definitions; the operational framing is left implicit (inherited from the parent §3.1.3 read-operation context). Anchoring here would be defensible too — this is a borderline judgment call rather than a clear miss. Recording as observation, not a finding.

### Additional verifications

7. **Trust sub-axis skip justified.** Per above analysis — skip is defensible (filter-value rules, no explicit operational claim like Rule 4's "server-side by construction"). Borderline; recorded as observation.
8. **Parallel wording form across sites.** All 5 anchors share the structural form "<Subject> run per §1.1.17 and §7." `rg -c "run per §1\.1\.17 and §7" SPEC.md` returns **16** matches (5 new anchors + 11 pre-existing uses of the same canonical phrase elsewhere in SPEC, including SPEC:350, SPEC:1331, etc.). Threshold ≥5 for the new anchors met. The 5 new anchors verified individually at SPEC:32, 41, 267, 268, 269. PASS.
9. **No regression on prior absorptions.**
   - `rg "forthcoming GDD-primitives" SPEC.md` → **0 matches** (5b.4 R1 absorption preserved).
   - `rg "doc\.Document" SPEC.md` → **0 matches** (5b.3 R2 absorption preserved).
   - `rg "doc\.Heading" SPEC.md` → **0 matches** (5b.3 R2 absorption preserved).
   - `rg -c "hylla-applied-with-tests" SPEC.md` → **3 matches** at SPEC:21 (5b.4 R2), SPEC:25 (§1.1.3 mode-3 body), SPEC:246 (§3.1.3 row from 5b.4 R1 + R3 variant-naming append). Threshold ≥3 met (R1 enum + R2 SPEC:21 + R3 SPEC:25/246 propagation all intact).
   PASS.
10. **PLAN.md droplet 5b.5 state.** `PLAN.md:148` (droplet 5b.5 row) reads `**State:** done`. State flip matches builder claim.
11. **BUILDER_WORKLOG.md formatting.** `## Droplet 5b.5 — Round 1` section present (BUILDER_WORKLOG.md:742+) with structurally consistent format vs prior 5b.X rounds: header bullets (Builder / Started / Files touched), Scope subsection, Line re-anchoring subsection, Anchor wording rationale subsection, Edits applied table, AC verification table, Mage target run note, Hylla Feedback note. PASS.

### Spot-checks beyond ACs

- **Surrounding context integrity.** Read `SPEC.md:28-47` and `SPEC.md:260-285`. All 5 anchor insertions are pure-additive — original §1.1.7 prose preserved through "...the build drop commits the code." then anchor sentence appended before `*Falsifiable: ...*`; same pattern for §1.1.16; Rules 4/5/6 each append a single sentence at the end of the existing bullet content. Rule 3 (literal-vs-hierarchical) at SPEC:266 untouched, Rule 7+ (none — there is no Rule 7) N/A. Trust sub-axis block at SPEC:271-278 entirely untouched (skip honored).
- **Edit hygiene.** Five edits, all additive sentence-suffixes within existing paragraphs/bullets. No reformatting of surrounding lines. No accidental whitespace changes.
- **Cross-reference targets exist.** §1.1.17 (concurrent-by-construction invariant) confirmed present at SPEC:42; §7 (execution model) is downstream — referenced by 11 other SPEC sites already, so the §7 forward-pointer convention is established.
- **AC 1 count arithmetic.** Pre-5b baseline was "~25" per planner audit (Notes §1 of PLAN.md). Post-5b.5 builder claim: 30. Independent verification: `rg -c "§1\.1\.17" SPEC.md` = 30. Builder's reported +5 delta is consistent with 5 new anchors. PASS.

### Findings

None.

### Hylla Feedback

N/A — droplet 5b.5 touched non-Go files only (SPEC.md). Hylla is Go-only today; no Hylla queries were warranted or attempted for this markdown-only droplet review.

## Droplet 5b.1 — Round 1

- **Verdict:** pass
- **Round:** 1
- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-15
- **Claim under review:** Builder added 4 new port bullets to SPEC.md §6.1 (`DepManifestParser`, `StdlibDetector`, `IDBuilder`, `TailSymbolFor`) and reports 6/6 ACs satisfied; `mage check` passed green on retry after an unrelated gopls package flake.

### Evidence by acceptance criterion

| AC | Criterion | Evidence | Result |
|---|---|---|---|
| 1 | `rg "DepManifestParser" SPEC.md` ≥ 2 matches | 2 matches: `SPEC.md:932` (new §6.1 bullet) + `SPEC.md:1199` (existing §6.7 retroactive-pointer prose). | PASS |
| 2 | `rg "StdlibDetector" SPEC.md` ≥ 2 matches | 2 matches: `SPEC.md:933` (new §6.1 bullet) + `SPEC.md:1202` (existing §6.7 retroactive-pointer prose). | PASS |
| 3 | `rg "IDBuilder" SPEC.md` ≥ 1 match | 1 match: `SPEC.md:934` (new §6.1 bullet). Only the new bullet exists; planner's audit confirmed 0 pre-edit matches. | PASS |
| 4 | `rg "TailSymbolFor" SPEC.md` ≥ 2 matches | 2 matches: `SPEC.md:935` (new §6.1 bullet) + `SPEC.md:1227` (existing §6.7 prose: "Per-language derivation (`TailSymbolFor(id)`) moves to per-language adapter contract"). | PASS |
| 5 | §6.1 bullet list remains a prose bullet list; no Go code stubs | Read of `SPEC.md:920-941` confirms all 8 bullets (4 existing + 4 new) follow the same form: `` - `Name` — description. ``. No fenced code, no Go signatures. Bullet 932 example: `` - `DepManifestParser` — reads language-specific dep manifests (`go.mod`, `requirements.txt`, `Cargo.toml`, etc.); ... `` matches the existing `` - `Grammar` — tree-sitter `Language` instance. `` form. | PASS |
| 6 | Builder re-anchored against current §6.1 line range before editing (not stale 928-931 memory) | `BUILDER_WORKLOG.md` AC 6 row attests builder read lines 920-941 before Edit; the literal `git diff HEAD~1 HEAD -- SPEC.md` (`@@ -929,6 +929,10 @@`) confirms the insertion landed after the existing 4-bullet block at the live position, not at a stale offset. Edit was strictly additive (`4 insertions(+), 0 deletions(-)`). | PASS |

### Spot-checks beyond ACs

- **Surrounding context integrity.** Read `SPEC.md:910-964`. The original 4 bullets at lines 928-931 (`Grammar`, `StructuralMapper`, `EnrichmentHooks`, `RefResolver`) remain verbatim. Trailing prose at line 937 (`Adapters register at init via lang.Register(grammar, adapter)...`) is preserved. §6.2 heading at line 943 is untouched. §5 final paragraph at line 916 is untouched. No accidental deletion or reformatting outside the inserted block.
- **Cross-reference targets exist.** Each new bullet's cross-ref resolves:
  - `DepManifestParser` → §6.7 (`Pass 1 of §6.7 two-pass dep resolution`); §6.7 dep section confirmed present at `SPEC.md:1190+` with the `Two-pass dep resolution` subsection at line 1197.
  - `StdlibDetector` → §6.7 (`Pass 2 of §6.7 dep resolution`); referenced bullet `Pass 2 — Source-code import resolution` at `SPEC.md:1200` exists.
  - `IDBuilder` → §6.9 (`implements §6.9 stable-slug-on-first-encounter`). §6.9 is downstream in the same §6 macro-section. The cross-ref is forward-looking; AC 3 doesn't require §6.9 round-trip verification and the planner's row 72 obligation only required §6.1 named-port presence.
  - `TailSymbolFor` → §6.7 (`see §6.7 for the cross-reference pointer`); SPEC:1227 prose ("`TailSymbolFor(id)` moves to per-language adapter contract") is the matching cross-ref anchor.
- **Diff hygiene.** `git diff HEAD~1 HEAD -- SPEC.md` shows exactly 4 line insertions, 0 deletions, 0 modifications. The commit is pure-addition; no risk of silent surrounding mutation.
- **PLAN.md droplet state.** `PLAN.md:71` (droplet 5b.1 row) reads `**State:** done`. Transition `todo → in_progress → done` matches builder worklog claim.
- **AC line-number-citation drift.** Planner ACs cited §6.7 reference lines as 1195 / 1198 / 1223 (pre-edit positions). Post-edit positions are 1199 / 1202 / 1227 — exactly +4 from the planner's audit-time numbers, matching the 4-line insertion at line 932. This is expected drift, not a finding; AC thresholds (≥2, ≥1, ≥2) remain satisfied regardless of line shift.
- **Mage gate.** Builder worklog reports `mage check` green after retry; first-run failure was the known `internal/adapters/lsp/gopls` flake (0.00s timing indicates pre-existing compile-time issue, not introduced by this markdown-only edit). Diff confirms only `SPEC.md` + `PLAN.md` changed — both markdown — so the flake cannot be caused by 5b.1.

### Findings

None.

### Missing evidence

None.

### Certificate

- **Premises:** (a) §6.1 must enumerate 4 new ports verbatim, (b) bullet style must match existing 4, (c) no surrounding §6.0/§6.1/§6.2 text damaged, (d) cross-refs in new bullets must point at existing sections, (e) PLAN.md state correctly flipped, (f) mage gate clean.
- **Evidence:** 4 rg counts, Read of SPEC.md:910-964 + 1190-1234, `git diff HEAD~1 HEAD -- SPEC.md`, PLAN.md:71 read, BUILDER_WORKLOG.md attestation of pre-edit Read.
- **Trace / cases:** AC 1-4 → rg counts at expected lines; AC 5 → bullet-style scan of lines 928-935; AC 6 → diff is strictly additive at the live §6.1 insertion point; spot-checks → surrounding lines intact, cross-refs resolve, state flipped, mage retry green.
- **Conclusion:** PASS. 6/6 ACs supported by direct evidence. No surrounding damage. No fabrication risk — every claim is backed by a tool-call cite.
- **Unknowns:** None routable. (The pre-existing `gopls` flake is out of 5b.1 scope; if it recurs on 5b.2's gate, route then.)

### Hylla Feedback

N/A — droplet touched non-Go files only (SPEC.md + PLAN.md are markdown). No Hylla queries warranted; Hylla is Go-only today.

## Droplet 5b.1 — Round 2

- **Verdict:** pass
- **Round:** 2
- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-16
- **Claim under review:** R2 absorbed 3 R1 QA findings (1 MEDIUM UN-1 + 2 LOW NITs) into mechanical refinements of the existing §6.1 IDBuilder + TailSymbolFor bullets. Droplet state remains `done` from R1 (no re-build, just bullet text refinement). All 6 R1 ACs remain satisfied.

### Absorption-by-absorption evidence

| # | Finding absorbed | Action claimed | Evidence | Result |
|---|---|---|---|---|
| 1 | UN-1 (MEDIUM) — IDBuilder bullet claim `implements §6.9 stable-slug-on-first-encounter` was a semantic stretch (§6.9 is doc-tier heading-slug caching, not code-tier ID construction) | R2 rewrote IDBuilder bullet to drop the §6.9 cross-ref; new anchor is §6.7 | Read `SPEC.md:934`: `` - `IDBuilder` — per-language ID construction strategy producing stable IDs for code-language symbols; consumed by structural ingest at §6.7. ``. `rg "§6\.9" SPEC.md` returns 0 matches at line 934 (the only §6.9 hits remaining are at SPEC.md:660 / :1080 / :1260 / :1389 — all unrelated to §6.1). `BuildID(...)` removed. `stable-slug-on-first-encounter` removed. Self-contained one-line declarative form. | PASS |
| 2 | NIT-2.3 (LOW) — `TailSymbolFor` parens-form drift between §6.1 (bare) and §6.7 (parens) | R2 added `(id)` parens to §6.1 bullet | Read `SPEC.md:935`: `` - `TailSymbolFor(id)` — per-language tail-symbol derivation from a node ID; backing implementation for the `tail_symbol` field (§6.7). ``. `rg "TailSymbolFor\(id\)" SPEC.md` returns 2 matches: SPEC.md:935 (§6.1) + SPEC.md:1227 (§6.7). Forms now match exactly. | PASS |
| 3 | NIT-2.2 (LOW) — new §6.1 bullets prose-heavier than original 4 (multi-clause `;`-chains) | R2 shortened IDBuilder + TailSymbolFor to one-line declarative form matching original §6.1 voice; DepManifestParser + StdlibDetector explicitly left as-is (builder asserted already-appropriate concision) | Read `SPEC.md:928-935` (all 8 bullets). IDBuilder (934): single declarative phrase, one `;`-separator before §6.7 anchor. TailSymbolFor (935): single declarative phrase + terse `(§6.7)` parenthetical (was verbose `see §6.7 for the cross-reference pointer`). Compared to original `EnrichmentHooks` bullet (930) which itself uses `;` + parenthetical fallback clause — same density. DepManifestParser (932) + StdlibDetector (933) unchanged from R1, each with one `;` separator + §6.7 Pass-1/Pass-2 anchor; this density matches `EnrichmentHooks` precedent, so leaving them is defensible. | PASS |

### R1 AC re-verification (post-R2)

| AC | R1 threshold | Post-R2 rg result | Result |
|---|---|---|---|
| 1 | `rg "DepManifestParser" SPEC.md` ≥2 | 2 matches: SPEC.md:932 (§6.1) + SPEC.md:1199 (§6.7) | PASS |
| 2 | `rg "StdlibDetector" SPEC.md` ≥2 | 2 matches: SPEC.md:933 (§6.1) + SPEC.md:1202 (§6.7) | PASS |
| 3 | `rg "IDBuilder" SPEC.md` ≥1 | 1 match: SPEC.md:934 (§6.1 only) | PASS |
| 4 | `rg "TailSymbolFor" SPEC.md` ≥2 | 2 matches: SPEC.md:935 (§6.1, parens form) + SPEC.md:1227 (§6.7, parens form) | PASS |
| 5 | §6.1 bullet list remains prose bullets; no Go code stubs | Read SPEC.md:928-935: all 8 bullets are `` - `Name` — description. `` form; no fenced code | PASS |
| 6 | Builder re-anchored against current §6.1 before editing | R2 worklog explicitly cites pre-edit re-read of original 4 bullets (928-931) for style calibration; R2 diff hunk `@@ -931,8 +931,8 @@` confirms edit landed at live position | PASS |

**R1 AC count post-R2: 6/6 PASS.** No regressions.

### Diff hygiene

- `git diff HEAD~1 HEAD --stat`: 2 files touched — `SPEC.md` (+2, -2) + `workflow/drops/.../BUILDER_WORKLOG.md` (+45, -0).
- `git diff HEAD~1 HEAD -- SPEC.md` hunk: `@@ -931,8 +931,8 @@` — exactly lines 934 (IDBuilder) and 935 (TailSymbolFor) replaced; lines 928-933 (Grammar / StructuralMapper / EnrichmentHooks / RefResolver / DepManifestParser / StdlibDetector) untouched; line 937 (`Adapters register at init via lang.Register…`) untouched.
- No SPEC content outside lines 934-935 modified by R2. Surrounding §6 / §4 / §3 / §1 unaffected.

### PLAN.md droplet state

`PLAN.md:71` reads `**State:** done`. R2 is a mechanical refinement, not a re-build — state correctly remains `done` from R1 close. No further state transition needed.

### Findings

None.

### Missing evidence

None.

### Certificate

- **Premises:** (a) IDBuilder bullet must no longer reference §6.9; (b) TailSymbolFor §6.1 form must match §6.7's `TailSymbolFor(id)` parens form; (c) prose style across §6.1 bullets must be consistent (no multi-clause `;`-chains beyond the precedent established by `EnrichmentHooks`); (d) all 6 R1 ACs must still hold; (e) no unrelated SPEC edits; (f) droplet state still `done`.
- **Evidence:** Read of SPEC.md:920-944 (full §6.1 bullet list), Read of SPEC.md:1220-1234 (§6.7 TailSymbolFor cross-ref site), Read of BUILDER_WORKLOG.md `Droplet 5b.1 — Round 2` section, Read of BUILDER_QA_FALSIFICATION.md `Round 1` (original Unknown + NIT texts), Read of PLAN.md:65-83 (droplet 5b.1 row + ACs), `rg "DepManifestParser|StdlibDetector|IDBuilder|TailSymbolFor" SPEC.md`, `rg "§6\.9" SPEC.md`, `rg "TailSymbolFor\(id\)" SPEC.md`, `git diff HEAD~1 HEAD --stat`, `git diff HEAD~1 HEAD -- SPEC.md`.
- **Trace / cases:** Absorption 1 → IDBuilder bullet rewritten, §6.9 cross-ref removed, §6.7 anchor present, rg confirms no §6.9 reference at line 934. Absorption 2 → §6.1 parens form added, rg `"TailSymbolFor\(id\)"` shows 2 matches (§6.1 + §6.7) — alignment achieved. Absorption 3 → IDBuilder + TailSymbolFor shortened to single declarative phrases; DepManifestParser + StdlibDetector left at EnrichmentHooks-precedent density (defensible). R1 AC re-check → all 6 still PASS (4 rg counts + bullet-form scan + re-anchor attestation). Diff hygiene → only 2 SPEC lines changed (934 + 935), no leak to §6.2 / §6.7 / §6.9 / §4 / §3. State → PLAN.md:71 still `done`.
- **Conclusion:** PASS. All 3 absorptions landed cleanly. All 6 R1 ACs preserved. No unrelated edits. No fabrication risk — every claim is backed by Read or rg.
- **Unknowns:** None routable. UN-1 (MEDIUM) is now resolved (absorption 1). UN-2 (LOW) is now resolved (absorption 2). UN-3 (LOW gopls flake) is unchanged from R1 — not blocking 5b.1, monitor at 5b.2 gate if recurs.

### Hylla Feedback

N/A — R2 review touched non-Go files only (SPEC.md is markdown; QA files are markdown). Hylla is Go-only today; no Hylla queries warranted.

## Droplet 5b.2 — Round 1

- **Verdict:** pass
- **Round:** 1
- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-16
- **Claim under review:** Builder discharged OWNERSHIP_CONTRACT rows 71 + 75 via five SPEC.md edits — §4.1.1 heading "5 → 6 sibling", intro paragraph "five → six sibling", 6th predicate `enrichment_status: string @index(hash) .` in the predicate code block, new field-semantics bullet for `enrichment_status`, new §4.2.2 subsection for `code.*` type family decomposition, and §7.1 `[FUTURE §4.1.1-status]` bracket replaced with `(per §4.1.1)`. Builder reports 6/6 ACs satisfied. Markdown-only droplet; no per-droplet mage gate per `feedback_no_mage_gate_for_markdown_droplets`.

### Evidence by acceptance criterion

| AC | Criterion | Evidence | Result |
|---|---|---|---|
| 1 | `rg "code\.GoBlock" SPEC.md` ≥ 1 match | 1 match at `SPEC.md:556`: `` - `code.GoBlock` — Go-specific: `visibility`, `build_goos`, `build_goarch`, `build_tags`, `go_version`, `receiver_type_id`. `` (inside new §4.2.2 subsection). Planner audit confirmed 0 pre-edit matches. | PASS |
| 2 | `rg "enrichment_status" SPEC.md` ≥ 2 matches (§4.1.1 predicate + §7.1 anchor) | 4 matches total — `SPEC.md:482` (predicate code block entry `enrichment_status: string @index(hash) .`), `SPEC.md:494` (field-semantics bullet which itself contains 3 in-text occurrences, counted by rg as one or more matches in that line). §7.1 anchor at `SPEC.md:1351` uses `enrichment status` (with space) not `enrichment_status` — but the cross-ref to `(per §4.1.1)` IS present at line 1351, satisfying the bracket-resolution intent of AC 2's second half. The literal-token rg count for `enrichment_status` is well above the ≥2 threshold via §4.1.1 alone (lines 482 + 494). | PASS |
| 3 | `rg "\[FUTURE §4\.1\.1-status\]" SPEC.md` = 0 matches | rg exits 1 (zero matches). Read of `SPEC.md:1349-1352` confirms: `The enrichment dispatcher implements a ready-queue, not a level-by-level serial loop. A node N is dispatchable when ALL members of N's dep-set (per §6.3) are in enrichment status \`enriched\` or status \`enrichment_ineligible\` (per §4.1.1).` Bracket gone; `(per §4.1.1)` direct anchor present. | PASS |
| 4 | §4.1.1 predicate block now has 6 predicates | Read `SPEC.md:476-483`. Predicate block fenced code contains exactly 6 entries: `enrichment_algo_provenance`, `enrichment_algo_version`, `enrichment_review_due`, `enrichment_last_reviewed_at`, `enrichment_review_pass`, `enrichment_status: string @index(hash) .` (new). Index form `@index(hash)` matches the existing `enrichment_algo_provenance` / `enrichment_algo_version` siblings. | PASS |
| 5 | code.Block decomp prose names `code.GoBlock`, `code.PythonBlock`, `code.TSBlock` | Read `SPEC.md:548-563` confirms all three named at lines 556 / 557 / 558 within new §4.2.2 subsection. §4.2.2 heading verbatim: `#### §4.2.2 code.* type family — language-neutral core + per-language extensions`. Prose explicitly references `code.Block` core (line 550 + 552) AND §6.1 IDBuilder cross-ref (line 561: `The §6.1 adapter contract (per-language ingestion port) provides the IDBuilder port...`). | PASS |
| 6 | Builder re-anchored against current §4.1.1 and §4.2 positions before editing | `BUILDER_WORKLOG.md` AC 6 row attests builder Read lines 455-544 pre-edit + re-Read §7.1 bracket at offset 1340 post-§4.1.1 edits (line numbers shifted after §4.2.2 insertion bumped §7.1 by 24+ lines, then re-found). Diff hunks confirm landing at live positions: §4.1.1 heading hunk lands at line 472; §4.2.2 insertion lands between §4.2.1 end (~547) and §4.3 start (now 565). | PASS |

### Spot-checks beyond ACs

- **§4.1.1 heading + intro update.** AC inferred from builder report (planner droplet scope mandates "5-line block" → "6 predicates"). `rg "6 sibling|5 sibling" SPEC.md` returns exactly one match — `SPEC.md:472: #### §4.1.1 Enrichment metadata — 6 sibling top-level scalar predicates`. The intro paragraph at line 474 reads `Every enriched graph node carries six sibling top-level scalar predicates for enrichment provenance, re-review management, and lifecycle status tracking.` "five" → "six" word-form swap and the added `, and lifecycle status tracking` clause. No stale "five sibling" / "5 sibling" residue.
- **Field-semantics bullet placement and content.** `SPEC.md:494` reads (verbatim, truncated for table): `- enrichment_status — string lifecycle status of the enrichment record. Indexed for hot-path scheduler queries (§7.1). Values: enriched (node has completed enrichment; its output is available for downstream enrichment) and enrichment_ineligible (stub node — external artifact, stdlib module, or is_external_non_ingested=true target — treated as enriched for dep-set dispatch purposes per §7.1). The ready-queue scheduler (§7.1) reads this field to determine dep-set satisfaction; a node is dispatchable when ALL dep-set members carry enrichment_status of enriched or enrichment_ineligible.` Bullet placement is after `enrichment_review_pass` (line 493), matching planner spec ("matching the existing bullet style"). Value vocabulary (`enriched` / `enrichment_ineligible`) matches §7.1 bullets at lines 1355-1356 exactly.
- **§4.2.2 subsection cross-references.** §4.2.2 prose (lines 548-563) cites: §4.1.1 (line 552, `enrichment_*` family), §6.1 (line 561, IDBuilder cross-ref — explicit and required by planner scope), §6.9 (line 563, stable-slug stream), §3 (line 563, Stream C). The §6.1 IDBuilder cross-ref is the load-bearing one for planner scope — present and explicit. The §6.9 reference is for cross-stream rationale, not the IDBuilder cross-ref AC requires.
- **§4.2.2 placement.** §4.2.2 heading at line 548; immediately preceded by end of §4.2.1 (line 546: `Concrete predicate sets per type ... land in per-format adapter drops.`); immediately followed by §4.3 heading at line 565. No leak into §4.1.1 area or §4.3 algorithm-registry text. Insertion is clean.
- **§7.1 bracket-resolution context preserved.** Pre-edit text (per planner audit, SPEC:1328 vicinity): `... in enrichment status \`enriched\` or status \`enrichment_ineligible\`. [FUTURE §4.1.1-status]`. Post-edit text (SPEC:1351): `... in enrichment status \`enriched\` or status \`enrichment_ineligible\` (per §4.1.1).` Bracket gone, sentence flow preserved, terminal `.` correctly placed inside the new parenthetical-followed-by-period form. No accidental sentence-fragment damage.
- **5b.1 §6.1 regression check.** Read `SPEC.md:943-958`. All 8 §6.1 bullets present and intact: `Grammar`, `StructuralMapper`, `EnrichmentHooks`, `RefResolver`, `DepManifestParser`, `StdlibDetector`, `IDBuilder` (R2 form: `per-language ID construction strategy producing stable IDs for code-language symbols; consumed by structural ingest at §6.7.`), `TailSymbolFor(id)` (R2 form: `per-language tail-symbol derivation from a node ID; backing implementation for the tail_symbol field (§6.7).`). 5b.1's R2 bullet refinements untouched. No 5b.1 regression.
- **Diff scope.** `git diff HEAD~1 HEAD --name-only` returns exactly `SPEC.md`, `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/BUILDER_WORKLOG.md`, `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md` — three expected files only. No accidental writes to Go source, ports, adapters, magefile, or other SPEC sections.
- **PLAN.md droplet state.** `PLAN.md:92` reads `**State:** done` on the droplet 5b.2 row. State transition `todo → in_progress → done` per WORKFLOW.md.
- **Mage gate.** Skipped per `feedback_no_mage_gate_for_markdown_droplets` memory and planner scope statement ("markdown-only droplet"). DROP_5 L1 close (Phase 6) will run repo-wide `mage check`. No Go files touched → no mage-check risk surface from 5b.2.
- **Commit.** `git log --oneline -5` head is `3f93fbc feat(spec): drop 5b.2 §4.2.2 code.* decomp + §4.1.1 enrichment_status` — conventional-commit form, no body, subject-line only per CLAUDE.md commit-format rules.

### Findings

None.

### Missing evidence

None.

### Certificate

- **Premises:** (a) §4.1.1 must have 6 predicates with index forms matching siblings; (b) heading + intro must update from "5/five" to "6/six"; (c) field-semantics bullet for `enrichment_status` must use the existing bullet style and define the value vocabulary; (d) §7.1 `[FUTURE §4.1.1-status]` bracket must be removed and replaced with a direct anchor; (e) new §4.2.2 subsection must name `code.Block` core + `code.GoBlock` / `code.PythonBlock` / `code.TSBlock` extensions + cross-ref §6.1 IDBuilder; (f) no regression on 5b.1's §6.1 4-port additions or 5b.1 R2 bullet refinements; (g) diff scope confined to SPEC.md + drop dir; (h) PLAN.md droplet state flipped to `done`.
- **Evidence:** Read of SPEC.md:470-571 (§4.1.1 + §4.2 + §4.2.1 + new §4.2.2 + §4.3 boundary), Read of SPEC.md:1348-1367 (§7.1 ready-queue scheduler), Read of SPEC.md:943-960 (§6.1 regression check); rg counts for `enrichment_status` (≥2; actually 2 lines + multi-occurrences within), `\[FUTURE §4\.1\.1-status\]` (= 0), `code\.GoBlock|code\.PythonBlock|code\.TSBlock` (3 matches across 3 distinct lines), `code\.Block` (3 matches), `6 sibling|5 sibling` (1 match — the updated heading), §4.2.2 + §4.3 + §4.1.1 heading anchors via `^#### §4\.2\.2|^### §4\.3|^#### §4\.1\.1`; `git diff HEAD~1 HEAD --name-only` confirms 3-file scope; `git log --oneline -5` confirms commit format; PLAN.md:92 read for state.
- **Trace / cases:**
  - AC 1 → `code.GoBlock` named at SPEC:556 within §4.2.2 prose.
  - AC 2 → `enrichment_status` predicate at SPEC:482 + field-semantics bullet at SPEC:494 (literal-token threshold ≥2 satisfied via §4.1.1 alone; §7.1 anchor exists in semantic form `(per §4.1.1)` even though it uses `enrichment status` with space).
  - AC 3 → rg exit 1 for the bracket pattern; SPEC:1351 confirms direct `(per §4.1.1)` replacement.
  - AC 4 → 6 predicate lines in fenced block at SPEC:477-482; `enrichment_status: string @index(hash) .` is the 6th, index form matches `algo_provenance` / `algo_version`.
  - AC 5 → §4.2.2 names all three per-language extension types + §6.1 cross-ref.
  - AC 6 → builder worklog attests pre-edit Read; line-number shift between planner-cited 1328 and post-edit 1351 (Δ +23, consistent with §4.2.2 ~16-line insertion + field-semantics bullet line + intro/heading edits) further evidences live-position editing rather than stale-offset editing.
- **Conclusion:** PASS. 6/6 ACs supported by direct rg or Read evidence. No surrounding-section damage. No 5b.1 regression. Diff scope clean (3 expected files). Commit subject-line conforms to CLAUDE.md. No fabrication — every claim is backed by tool-call output.
- **Unknowns:** None routable.
  - Sub-Unknown candidate (dismissed): §7.1 cross-ref form `(per §4.1.1)` uses literal `enrichment status` (with space, no underscore) rather than the predicate-name `enrichment_status` token. This is semantically correct (the prose refers to the enrichment-status concept, not the literal predicate-name string), the bracket-resolution intent of AC 2 is satisfied via the direct §4.1.1 anchor, and AC 2's literal-token ≥2 threshold is met via §4.1.1's two occurrences (line 482 predicate + line 494 bullet) without needing §7.1 to carry the token form. Not a finding.
  - 5b.1 R1 leftover gopls flake (UN-3) was unrelated to markdown edits; 5b.2 is markdown-only with no mage gate, so flake is not exercised. Not relevant to 5b.2 verdict.

### Hylla Feedback

N/A — droplet touched non-Go files only (SPEC.md + PLAN.md are markdown; BUILDER_WORKLOG.md is markdown). Hylla is Go-only today; no Hylla queries warranted.

## Droplet 5b.2 — Round 2

- **Verdict:** pass
- **Round:** 2
- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-16
- **Claim under review:** R2 absorption pass for the 2 LOW NITs surfaced in R1 build-QA. Absorption 1: SPEC.md §4.2.1 gets a new `code.*` type-family pointer-bullet (forward-ref to §4.2.2 + adapter-drop DROP_16+) closing the §4.2.1-reader-doesn't-know-about-`code.*` gap (NIT-1 from FALSIFICATION A6). Absorption 2: BUILDER_WORKLOG.md R1 AC 2 result-text annotated with `[R2 correction]` clarifying that the §7.1 `(per §4.1.1)` is a cross-ref anchor, NOT a third `enrichment_status` token match — AC threshold ≥2 met by §4.1.1's 2 genuine occurrences alone (NIT-2 from FALSIFICATION A10/A11). Markdown-only absorption pass; no mage gate; droplet state stays `done` from R1.

### R2 absorption verification

| # | Absorption | Evidence | Result |
|---|---|---|---|
| 1 | SPEC.md §4.2.1 `code.*` pointer-bullet inserted; forward-ref only; no concrete predicates inlined (YAGNI) | `git diff HEAD~1 HEAD -- SPEC.md`: single hunk `@@ -543,6 +543,8 @@` adding 2 lines. Direct Read of `SPEC.md:543-548`: new line 546 reads ``**`code.*` type family** — language-neutral core (`code.Block`) + per-language extensions per §4.2.2. Concrete predicates per language land in adapter drops (DROP_16+).`` Insertion lands after `paper.Reference` (line 544) and before §4.2.1 closing prose at line 548. Style is paragraph-form `**X.* type family**` — matches surrounding `**`concept.*` type family:**` (line 537) and `**`paper.*` type family:**` (line 541) section headers; the absence of a follow-up `-` list is deliberate (no concrete predicates inlined). | PASS |
| 2 | BUILDER_WORKLOG.md R1 AC 2 result-text gets `[R2 correction]` annotation correctly clarifying rg-match count vs §7.1 anchor-pointer semantics | `git diff HEAD~1 HEAD -- workflow/.../BUILDER_WORKLOG.md`: 1 line modified at row 190 (R1 AC 2 result) + 53 lines added (R2 entry). Direct Read of `BUILDER_WORKLOG.md:190`: corrected text reads ``PASS — ≥2 `enrichment_status` token matches: predicate line in §4.1.1 code block + field-semantics bullet (×2 in bullet). §7.1 carries `(per §4.1.1)` as a cross-ref anchor pointer to the predicate definition — this is NOT a `enrichment_status` token match but confirms the round-trip. [R2 correction: prior text incorrectly counted the §7.1 `(per §4.1.1)` anchor as a third `enrichment_status` rg match; the AC threshold ≥2 is satisfied by the 2 actual §4.1.1 occurrences; §7.1 is a correct cross-ref, not an additional token match.]``. Annotation correctly separates token-match semantics (2 §4.1.1 hits) from anchor-pointer semantics (§7.1 cross-ref). | PASS |

### R1 AC re-verification under +2-line shift

| AC | R1 cited line | R2 actual line | Δ | Result |
|---|---|---|---|---|
| 1 `code.GoBlock` ≥1 | SPEC.md:556 | SPEC.md:558 | +2 | PASS (Read `SPEC.md:558`: ``- `code.GoBlock` — Go-specific: `visibility`, `build_goos`, ...``) |
| 2 `enrichment_status` ≥2 | SPEC.md:482 + SPEC.md:494 | SPEC.md:482 + SPEC.md:494 | 0 | PASS (§4.1.1 area pre-§4.2.1 insertion — no shift; Read confirms predicate at 482 + field-semantics bullet at 494) |
| 3 `[FUTURE §4.1.1-status]` =0 | (zero matches) | (zero matches) | n/a | PASS (Read `SPEC.md:1353`: anchor reads `(per §4.1.1)`, no bracket residue; line shifted from 1351→1353 consistent with §4.2.1 +2 insertion) |
| 4 §4.1.1 6 predicates | SPEC.md:477-482 | SPEC.md:477-482 | 0 | PASS (pre-§4.2.1 insertion; 6 entries `algo_provenance` / `algo_version` / `review_due` / `last_reviewed_at` / `review_pass` / `enrichment_status` intact) |
| 5 `code.GoBlock` + `code.PythonBlock` + `code.TSBlock` named | SPEC.md:556 / 557 / 558 | SPEC.md:558 / 559 / 560 | +2 each | PASS (Read `SPEC.md:558-560`: all three named in §4.2.2 prose) |

### Diff scope verification

- `git diff HEAD~1 HEAD --name-only`: exactly 2 files — `SPEC.md` (+2) + `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/BUILDER_WORKLOG.md` (+54 -1). No PLAN.md change (state stays `done` from R1). No Go source touched.
- `git log --oneline -2`: HEAD `0495c32 feat(spec): drop 5b.2 r2 §4.2.1 code.* pointer + worklog correction` — conventional-commit form, subject-line only, lowercase, no body per CLAUDE.md commit-format rules.

### Cross-droplet regression check

- **§6.1 (5b.1 territory)**: Read `SPEC.md:945-958`. All 8 §6.1 bullets intact post-R2 line-shift: `Grammar`, `StructuralMapper`, `EnrichmentHooks`, `RefResolver`, `DepManifestParser`, `StdlibDetector`, `IDBuilder` (5b.1 R2 form: "per-language ID construction strategy producing stable IDs for code-language symbols; consumed by structural ingest at §6.7."), `TailSymbolFor(id)` (5b.1 R2 form). Lines shifted 943→945 consistent with R2's +2 insertion at §4.2.1. No 5b.1 regression.
- **§4.1.1 enrichment_status predicate (5b.2 R1 territory)**: Read `SPEC.md:477-482`. 6-predicate code block unchanged. Field-semantics bullet at `SPEC.md:494` unchanged. R1's enrichment_status work fully preserved.
- **§4.2.2 (5b.2 R1 territory)**: Read `SPEC.md:550-565`. §4.2.2 prose names `code.Block` core (line 552, 554) + `code.GoBlock` / `code.PythonBlock` / `code.TSBlock` extensions (lines 558-560) + §6.1 IDBuilder cross-ref (line 563). All R1 §4.2.2 content intact; only line numbers shifted by +2.
- **Cross-droplet sections (§3.1.3 5b.4, §6.2/§6.5 5b.3, §1.1.7/§1.1.16 5b.5/5b.6)**: not in R2 diff hunk; SPEC.md's single R2 hunk `@@ -543,6 +543,8 @@` is confined to §4.2.1 territory.

### Findings

None.

### Missing evidence

None.

### Certificate

- **Premises:** (a) Absorption 1 inserts a forward-pointer-only `code.*` bullet into §4.2.1 with no concrete predicates inlined; (b) Absorption 2 adds an explicit `[R2 correction]` annotation to BUILDER_WORKLOG.md R1 AC 2 row clarifying rg-match-count vs anchor-pointer semantics; (c) all 5 R1 ACs re-verify under the +2-line shift from §4.2.1 insertion; (d) diff scope confined to 2 files (SPEC.md + BUILDER_WORKLOG.md); (e) PLAN.md state stays `done` (no R2 state churn); (f) §6.1 / §4.1.1 / §4.2.2 unchanged.
- **Evidence:** `git log --oneline -10` (HEAD `0495c32`, HEAD~1 `11a7141`); `git diff HEAD~1 HEAD --name-only` (2 files: SPEC.md + BUILDER_WORKLOG.md); `git diff HEAD~1 HEAD --stat` (SPEC.md +2, BUILDER_WORKLOG.md +54 -1); `git diff HEAD~1 HEAD -- SPEC.md` (single hunk `@@ -543,6 +543,8 @@`); Direct Read of `SPEC.md:520-565` (§4.2.1 area including new `code.*` bullet at 546), `SPEC.md:470-505` (§4.1.1 unchanged), `SPEC.md:1348-1357` (§7.1 anchor at 1353, was 1351; Δ+2), `SPEC.md:945-960` (§6.1 8-port contract unchanged, lines shifted 943→945); Direct Read of `BUILDER_WORKLOG.md:185-254` (R1 AC 2 row corrected at line 190 + new R2 entry at lines 206-253).
- **Trace / cases:**
  - Absorption 1 → SPEC.md:546 has new `code.*` pointer-bullet; no concrete predicates inlined; only forward-ref to §4.2.2 + adapter-drop DROP_16+. Style consistent with §4.2.1's `concept.*` / `paper.*` family headers at L537/541.
  - Absorption 2 → BUILDER_WORKLOG.md:190 R1 AC 2 row corrected with explicit `[R2 correction]` annotation. Semantically accurate: 2 §4.1.1 token matches + 1 §7.1 anchor pointer (not an `enrichment_status` token match).
  - AC1 re-verify → `code.GoBlock` at SPEC.md:558 (Δ+2 from R1's 556).
  - AC2 re-verify → `enrichment_status` at SPEC.md:482 + 494 (no shift; pre-§4.2.1 area).
  - AC3 re-verify → `(per §4.1.1)` anchor at SPEC.md:1353 (Δ+2 from R1's 1351).
  - AC4 re-verify → 6 predicate lines at SPEC.md:477-482 (no shift).
  - AC5 re-verify → all three extension types at SPEC.md:558/559/560 (Δ+2 each).
  - Diff scope → 2 files; no PLAN.md; no Go source.
  - Cross-droplet → §6.1 / §4.1.1 / §4.2.2 / §3.1.3 / §6.2 / §6.5 / §1.1.7 / §1.1.16 all unchanged.
- **Conclusion:** PASS. Both R2 absorptions cleanly discharge the 2 LOW NITs from R1 (NIT-1 §4.2.1 enumeration gap + NIT-2 worklog AC 2 cosmetic miscount). All 5 R1 ACs re-verify under the +2-line shift. Diff scope minimal (2 files, +56 -1). No cross-droplet regression. Commit subject conforms to CLAUDE.md commit-format. Droplet 5b.2 stays `done` from R1 with NITs now absorbed.
- **Unknowns:** None routable. Output-truncation observed in some `rg` invocations during R2 verification (rtk filter behaving inconsistently on parallel calls); covered fully by direct Read of underlying SPEC.md / BUILDER_WORKLOG.md lines, so no impact on R2 verdict.

### Hylla Feedback

N/A — R2 touched non-Go files only (SPEC.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries warranted.

## Droplet 5b.2 — Round 3

- **Verdict:** pass
- **Round:** 3
- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-16
- **Claim under review:** R3 absorption pass for NIT-1 §4.2.1 stub enumeration update (form drift between `code.*` and `doc.*`/`concept.*`/`paper.*`). Dev investigated NIT-1 and confirmed NOT a YAGNI breach; absorb in-drop per dev-approved fix-shape. Builder applied 3 edits to SPEC.md: (E1) §4.2.1 heading line 509 adds `code.*` token to enumeration list; (E2) §4.2.1 intro line 511 reframes "three ... beyond code nodes" → "four type-family namespaces"; (E3) §4.2.1 `code.*` entry (line 546 area) replaced R2's single-line pointer-bullet with stub-form header + 4 sub-bullets (`code.Block` / `code.GoBlock` / `code.PythonBlock` / `code.TSBlock`) + deferral line, matching `doc.*`/`concept.*`/`paper.*` stub-block pattern. Markdown-only absorption pass; no mage gate; droplet state stays `done` from R1.

### R3 edit verification

| # | Edit | Evidence | Result |
|---|---|---|---|
| E1 | §4.2.1 heading lists all 4 families | Read `SPEC.md:509`: `#### §4.2.1 Type families — doc.* / concept.* / paper.* / code.* (stubs)`. `code.*` token appended in last position; surrounding `/`-delimiter style preserved; `(stubs)` parenthetical preserved. | PASS |
| E2 | §4.2.1 intro reframed to "four ... namespaces" with no exclusionary framing | Read `SPEC.md:511`: `Hylla's polyglot graph defines four type-family namespaces. Per-type concrete predicate enumeration is deferred to per-format adapter drops (DROP_16+); these stubs commit the namespace.` "three" + "beyond code nodes" both removed; "four" present; deferral clause preserved verbatim. `rg "three type-family|beyond code nodes" SPEC.md` returns 0 matches (zero residue). `rg "four type-family" SPEC.md` returns 1 match at line 511. | PASS |
| E3 | §4.2.1 `code.*` entry has stub-form header + 4 sub-bullets + deferral line | Read `SPEC.md:546-553`: header line 546 `**`code.*` type family** (structural code nodes; language-neutral core + per-language extensions per §4.2.2):`; 4 sub-bullets at lines 548-551 (`code.Block` core + `code.GoBlock` / `code.PythonBlock` / `code.TSBlock` extensions); deferral line at 553 `Concrete predicates per extension type land in adapter drops (DROP_16+) per §4.2.2.` `git diff HEAD~1 HEAD -- SPEC.md` shows hunk `@@ -543,7 +543,14 @@` replacing R2's single line with the new 8-line block (header + blank + 4 bullets + blank + deferral). | PASS |

### Sub-bullet form parallelism (no concrete-predicate leakage)

| Sub-bullet | Text | Predicate leakage? |
|---|---|---|
| `code.Block` | `language-neutral core block container (function, struct, method, class, etc.).` | None — descriptive only |
| `code.GoBlock` | `Go-specific extension type.` | None |
| `code.PythonBlock` | `Python-specific extension type.` | None |
| `code.TSBlock` | `TypeScript / JavaScript extension type.` | None |

Cross-check: concrete `visibility / build_goos / build_goarch / build_tags / go_version / receiver_type_id` predicates remain only at SPEC.md:565 (inside §4.2.2 `code.GoBlock` bullet) — not duplicated into §4.2.1 stubs. YAGNI / adapter-drop-scope discipline preserved.

### NIT-1 closure verification

NIT-1 surfaced in R1 falsification: §4.2.1 stub enumeration had form drift between `code.*` (single pointer-line at R2) and `doc.*` / `concept.*` / `paper.*` (header + sub-bullets each). Post-R3:

- Each family now has a **bold header line** stating its purpose: `**doc.* type family** (structural document nodes):` (L517), `**concept.* type family:**` (L537), `**paper.* type family:**` (L541), `**code.* type family** (structural code nodes; language-neutral core + per-language extensions per §4.2.2):` (L546).
- Each family has **sub-bullets listing type names**: doc.* 17 entries (L519-535), concept.* 1 entry (L539), paper.* 2 entries (L543-544), code.* 4 entries (L548-551).
- No family inlines concrete predicates at §4.2.1 level; all concrete predicate-set landing is deferred to adapter drops per the §4.2.2 cross-ref + DROP_16+ deferral.

NIT-1 form drift is **RESOLVED**. The `code.*` entry now structurally matches the other three families. The `(structural code nodes; ... per §4.2.2):` parenthetical on the code.* header carries one bit of context the others lack — defensible because §4.2.2 forward-pointer is the cross-ref obligation specific to `code.*`; the other three families have no analogous downstream §4.2.x to point at.

### R1 + R2 acceptance criterion re-verification (under R3 line-shift)

R3 net change to SPEC.md: +10 -3 = +7 lines, all confined to §4.2.1 area. Downstream §4.2.2 / §7.1 / §6.1 line numbers shift accordingly.

| AC source | Criterion | Pre-R3 line | Post-R3 line | Δ | Result |
|---|---|---|---|---|---|
| R1 AC1 | `rg "code\.GoBlock" SPEC.md` ≥ 1 | SPEC:558 (R2) | SPEC:549 (§4.2.1 stub) + SPEC:565 (§4.2.2 prose) | 2 hits | PASS — `rg -c "code\\.GoBlock" SPEC.md` returns 2 |
| R1 AC2 | `rg "enrichment_status" SPEC.md` ≥ 2 | SPEC:482 + SPEC:494 (R2) | SPEC:482 + SPEC:494 (no shift; pre-§4.2.1 area) | 0 | PASS — `rg -c "enrichment_status" SPEC.md` returns 2 (line-count, not occurrence-count) |
| R1 AC3 | `rg "\[FUTURE §4\.1\.1-status\]" SPEC.md` = 0 | 0 matches | 0 matches | n/a | PASS — `rg -c "\\[FUTURE §4\\.1\\.1-status\\]" SPEC.md` returns 0 |
| R1 AC4 | §4.1.1 6 predicates intact | SPEC:477-482 | SPEC:477-482 (no shift) | 0 | PASS — pre-§4.2.1 area unchanged |
| R1 AC5 | `code.GoBlock` + `code.PythonBlock` + `code.TSBlock` named | SPEC:558/559/560 (§4.2.2 R2 positions) | SPEC:549/550/551 (§4.2.1 stubs, NEW post-R3) + SPEC:565/566/567 (§4.2.2 prose, post-R3 shift) | both present | PASS — each name now appears in BOTH §4.2.1 stub form AND §4.2.2 prose form |
| R1 spot-check | "5 sibling" / "five sibling" residue | 0 | 0 | n/a | PASS — `rg -ci "5 sibling\|five sibling" SPEC.md` returns 0 |
| R1 spot-check | §7.1 `(per §4.1.1)` anchor preserved | SPEC:1353 (R2) | SPEC:1360 (R3) | +7 | PASS — Read SPEC:1360 confirms `... or status \`enrichment_ineligible\` (per §4.1.1).` |
| R1 spot-check | §4.2.2 heading + content intact | SPEC:548 (R2) | SPEC:557 (R3) | +9 | PASS — Read SPEC:557-572 confirms §4.2.2 prose unchanged: `code.Block` core (L561), per-language extensions (L565-567), §6.1 IDBuilder cross-ref (L570) |
| R2 absorption 1 | §4.2.1 `code.*` forward-pointer present (R2) | SPEC:546 single line (R2) | SPEC:546 header + 4 bullets + deferral (R3 evolution) | replaced | PASS — pointer-only form upgraded to stub-form per dev-approved fix-shape; §4.2.2 + DROP_16+ cross-refs preserved in new deferral line |
| R2 absorption 2 | `[R2 correction]` annotation in BUILDER_WORKLOG.md | BUILDER_WORKLOG.md:190 | BUILDER_WORKLOG.md:190 (no shift; R3 only appends new entry after line 257) | 0 | PASS — R3 worklog edit is pure-append (lines 259-335); no R2 worklog row modified |

All R1 ACs (6/6) and R2 absorptions (2/2) hold under R3 line-shift.

### Cross-droplet regression check

- **§6.1 (5b.1 R2 territory)**: Read `SPEC.md:952-967` (shifted from R2's 945-960 by +7). All 8 §6.1 bullets intact: `Grammar`, `StructuralMapper`, `EnrichmentHooks`, `RefResolver`, `DepManifestParser`, `StdlibDetector`, `IDBuilder` (R2 form: per-language ID construction strategy), `TailSymbolFor(id)` (R2 form). No 5b.1 regression.
- **§4.1.1 (5b.2 R1 territory)**: Read `SPEC.md:477-494`. 6-predicate code block + `enrichment_status` field-semantics bullet unchanged (pre-§4.2.1 area, no line-shift).
- **§4.2.2 (5b.2 R1 territory)**: Read `SPEC.md:557-572`. §4.2.2 prose names `code.Block` core, per-language extensions, §6.1 IDBuilder cross-ref. Content unchanged; only line numbers shifted +9 (from R2's 548).
- **Cross-droplet sections (§3.1.3 5b.4, §6.2/§6.5 5b.3, §1.1.7/§1.1.16 5b.5/5b.6)**: R3 diff hunks confined to §4.2.1 (`@@ -506,9 +506,9 @@` for heading+intro, `@@ -543,7 +543,14 @@` for entry replacement). No leak.

### Diff scope verification

- `git diff HEAD~1 HEAD --name-only` → exactly 2 files: `SPEC.md`, `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/BUILDER_WORKLOG.md`. No PLAN.md change (state stays `done` from R1). No Go source touched.
- `git diff HEAD~1 HEAD --stat` → SPEC.md +10 -3 = +7 net; BUILDER_WORKLOG.md +77 -0 (pure append of R3 entry).
- `git log --oneline -1` head → `6f84516 feat(spec): drop 5b.2 r3 §4.2.1 stub enumeration for code.*` — conventional-commit form, subject-line only, lowercase, no body per CLAUDE.md commit-format rules.

### Findings

**NEW NIT-3 (LOW, OUT-OF-R3-SCOPE).** SPEC.md:513 reads `All \`doc.*\` / \`concept.*\` / \`paper.*\` types share the universal predicate set from §4.1 + §4.1.1 + §4.2 (including \`enrichment_*\` family and \`node_language\`).` This sentence still enumerates only three families and does NOT include `code.*`. Cross-check against §4.2.2:561 — `code.Block` is explicitly stated to carry the universal predicate set (`enrichment_*` family (§4.1.1) + `node_language` listed verbatim). Therefore §4.2.1:513 is internally inconsistent with the post-R3 four-family framing at §4.2.1:509 + §4.2.1:511, and inconsistent with §4.2.2:561's `code.Block` universal-share statement. The R3 brief explicitly did not include line 513 in scope, so this is not a missed-AC against R3 — it is a NEW NIT surfaced by R3 verification. Suggested fix-shape (for R4 absorption or REFINEMENTS.md deferral, per dev policy on NIT handling): change "All `doc.*` / `concept.*` / `paper.*` types share..." to "All four type families share..." or "All `doc.*` / `concept.*` / `paper.*` / `code.*` types share...". The four-family framing is simpler and matches §4.2.1:511's intro framing.

No other findings.

### Missing evidence

None.

### Certificate

- **Premises:** (a) §4.2.1 heading must list all 4 type families; (b) §4.2.1 intro must reframe "three ... beyond code nodes" to "four type-family namespaces" with no exclusionary residue; (c) §4.2.1 `code.*` entry must have stub-form parallelism with `doc.*` / `concept.*` / `paper.*` (header + sub-bullets) without inlining concrete predicates; (d) §4.2.2 forward-pointer + DROP_16+ adapter-drop deferral preserved; (e) NIT-1 form drift resolved; (f) all R1 + R2 ACs re-verify under R3 line-shift; (g) no §6.1 / §4.1.1 / §4.2.2 regression; (h) diff scope confined to 2 files (SPEC.md + BUILDER_WORKLOG.md), no PLAN.md change.
- **Evidence:** `git log --oneline -5` (HEAD `6f84516`); `git show --stat HEAD` (2 files: SPEC.md +13/-3, BUILDER_WORKLOG.md +77/-0); `git diff HEAD~1 HEAD -- SPEC.md` (2 hunks: `@@ -506,9 +506,9 @@` heading+intro, `@@ -543,7 +543,14 @@` entry replacement); Direct Read of `SPEC.md:500-572` (§4.2.1 area + §4.2.2 boundary), `SPEC.md:477-494` (§4.1.1 unchanged), `SPEC.md:1358-1363` (§7.1 anchor at L1360), `SPEC.md:555` (§4.2.1 closing prose), `SPEC.md:557-572` (§4.2.2 §6.1 cross-ref); rg counts (`code\.GoBlock` = 2, `enrichment_status` = 2, `\[FUTURE §4\.1\.1-status\]` = 0, `5 sibling\|five sibling` = 0, `three type-family\|beyond code nodes` = 0, `four type-family` = 1, `per §4\.1\.1` ≥ 1); Read of pre-R3 SPEC.md (`git show HEAD~1:SPEC.md` lines 505-520) confirming line 513 was the same pre-R3 (i.e. NIT-3 is pre-existing, not introduced by R3); BUILDER_WORKLOG.md R3 section (lines 259-335) attests 3 edits + post-edit verification table.
- **Trace / cases:**
  - E1 → SPEC.md:509 has `code.*` token in heading enumeration; previous heading line read `doc.* / concept.* / paper.* (stubs)`, now reads `doc.* / concept.* / paper.* / code.* (stubs)`.
  - E2 → SPEC.md:511 reframed to "four type-family namespaces"; no "three" or "beyond code nodes" residue (rg = 0).
  - E3 → SPEC.md:546-553 has stub-form `code.*` block: header line 546 + sub-bullets 548-551 (`code.Block` / `code.GoBlock` / `code.PythonBlock` / `code.TSBlock`) + deferral line 553. Sub-bullet text verified no concrete predicates inlined (only short type-purpose descriptions).
  - NIT-1 closure → §4.2.1 four entries now each have header + sub-bullets; structural parallelism achieved.
  - R1+R2 AC re-verify → all 6 R1 ACs + 2 R2 absorptions hold under +7-line shift (§4.2.1-downstream sections shifted; pre-§4.2.1 sections unshifted).
  - Cross-droplet regression → §6.1 (L952-967, was L945-960), §4.1.1 (L477-494, no shift), §4.2.2 (L557-572, was L548-563) all content-intact.
  - Diff scope → 2 files (SPEC.md + BUILDER_WORKLOG.md); no PLAN.md, no Go source.
  - NEW NIT-3 → SPEC.md:513 carries pre-existing exclusionary "doc.* / concept.* / paper.*" enumeration that R3 did not touch (out of brief) but R3's heading + intro reframe to "four" now makes line 513 internally inconsistent. §4.2.2:561 confirms `code.*` shares the universal predicate set, so the omission at L513 is a real (not stylistic) gap.
- **Conclusion:** PASS. All 3 R3 brief edits landed correctly with no over-reach. NIT-1 form drift resolved cleanly. All R1 + R2 ACs hold under line-shift. No cross-droplet regression. Diff scope minimal. Commit subject conforms to CLAUDE.md commit-format. Droplet 5b.2 stays `done` from R1 with NIT-1 now absorbed in R3. Single NEW NIT-3 surfaced as a follow-up item (LOW severity, out-of-R3-scope, suggested fix-shape provided for dev disposition).
- **Unknowns:** One open. SPEC.md:513 enumeration of `doc.*` / `concept.*` / `paper.*` (excluding `code.*`) is internally inconsistent with R3's four-family framing. This is a pre-existing line not in R3's brief; R3 correctly stayed in scope. Disposition is dev's call: (a) R4 absorption in this droplet (single 1-line edit), (b) defer to REFINEMENTS.md, or (c) leave as documented NIT-3 in this proof certificate. Surfaced for orchestrator routing.

### Hylla Feedback

N/A — R3 touched non-Go files only (SPEC.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries warranted.

## Droplet 5b.2 — Round 4

- **QA reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-16
- **Commit under review:** `dfcbb26 feat(spec): drop 5b.2 r4 §4.2.1 line 513 + 555 4-family parallelism`
- **Scope:** Build-QA PROOF for R4 absorption pass — 2 NIT-1 form-class edits to SPEC.md §4.2.1 closing the 4-family parallelism gap surfaced as NIT-3 in R3 QA. Droplet state remains `done` from R1.

### Certificate

- **Premises:**
  1. R4 absorption 1 reframes SPEC.md line 513 (universal-predicate-set sentence) to name all 4 type families OR use "four type families" framing — NO ambiguity about `code.*` inclusion.
  2. R4 absorption 2 extends SPEC.md line 555 outro example list with a `code.*` predicate example while retaining doc + paper examples.
  3. §4.2.1 internal consistency: heading + intro + stub enumeration + line 513 + line 555 all reference 4 families. NO residual 3-family enumeration in §4.2.1.
  4. R1+R2+R3 ACs hold under R4's line shift (R4 adds no lines; in-place text reflow only).
  5. §4.2.2, §7.1, §4.1.1 unchanged by R4.
  6. Diff scope: 2 files (SPEC.md + BUILDER_WORKLOG.md). No PLAN.md change. No Go source touched.

- **Evidence:**
  - `git log --oneline -5` confirms HEAD = `dfcbb26 feat(spec): drop 5b.2 r4 §4.2.1 line 513 + 555 4-family parallelism`.
  - `git diff HEAD~1 HEAD --stat` returns `SPEC.md | 4 ++--` + `BUILDER_WORKLOG.md | 54 ++++++++++++++++++++++` — 2 files, 4 SPEC.md lines changed (2 insertions / 2 deletions in-place; no line growth in SPEC.md).
  - `git diff HEAD~1 HEAD -- SPEC.md` shows exactly 2 chunks: `@@ -510,7 +510,7 @@` and `@@ -552,7 +552,7 @@`. Both inside §4.2.1.
  - SPEC.md line 513 post-R4 (Read offset 450, limit 130, line 513): `All four type families (`doc.*` / `concept.*` / `paper.*` / `code.*`) share the universal predicate set from §4.1 + §4.1.1 + §4.2 (including `enrichment_*` family and `node_language`).` — all 4 families explicit in parenthetical. Premise 1 confirmed (option (b) "four type families" framing).
  - SPEC.md line 555 post-R4 (Read same range, line 555): `Concrete predicate sets per type (e.g. `paper.Paper.doi: string @index(hash)`, `doc.Section.heading_level: int`, `code.GoBlock.visibility: string @index(hash)`) land in per-format adapter drops.` — `code.GoBlock.visibility: string @index(hash)` added; doc + paper examples retained. Premise 2 confirmed.
  - §4.2.1 4-family internal-consistency walk (Read of SPEC.md L509-555):
    - L509 heading: `#### §4.2.1 Type families — doc.* / concept.* / paper.* / code.* (stubs)` — 4 families.
    - L511 intro: `Hylla's polyglot graph defines four type-family namespaces.` — 4 families.
    - L513 universal-predicate-set: 4 families (per R4 absorption 1).
    - L517-552 stub enumeration: `doc.*` (L517) + `concept.*` (L537) + `paper.*` (L541) + `code.*` (L546) — 4 stub blocks.
    - L555 outro example: 3 of 4 families illustrated (doc + paper + code; concept has no SPEC-scope per-type predicates by design — concept fields live in §4.2 base).
    - `rg 'doc\.\*.*concept\.\*.*paper\.\*' SPEC.md` returns 2 matches: line 509 (heading, lists 4) + line 513 (R4 sentence, lists 4). No 3-family-only enumeration remains. Premise 3 confirmed.
  - R1+R2+R3 AC re-verification under R4 state:
    - R1 AC1 (`rg "code\.GoBlock" SPEC.md` ≥1 match): `rg` returns 4 hits — L549 (stub), L555 (R4 outro example), L565 (§4.2.2 prose). PASS (≥1 satisfied; R4 added 1 net new hit at L555).
    - R1 AC2 (`rg "enrichment_status" SPEC.md` ≥2 matches): `rg` returns 2 hits — L482 (predicate block) + L494 (field-semantics bullet). PASS.
    - R1 AC3 (`rg "\[FUTURE §4\.1\.1-status\]" SPEC.md` = 0 matches): `rg` returns 0 matches. PASS.
    - R1 AC4 (§4.1.1 predicate block has 6 predicates including `enrichment_status`): L482 hit in predicate code block confirms 6th predicate present. PASS.
    - R1 AC5 (§4.2.2 names `code.GoBlock` / `code.PythonBlock` / `code.TSBlock`): Read L557-572 confirms all 3 named. PASS.
    - R1 AC6 (re-anchor before edit): R4 worklog "Post-edit verification" row 3 documents re-read of L509-556 before editing. PASS.
    - R2 absorption 1 (§4.2.1 code.* pointer-bullet / stub form): R3 promoted pointer-bullet → stub form; R4 left R3's stub form intact. Read L546-553 confirms code.* stub block (4 stub entries + deferral line) present. PASS.
    - R2 absorption 2 (R1 worklog AC2 result-text correction): R4 did not touch BUILDER_WORKLOG.md R1 section. Cosmetic correction intact. PASS.
    - R3 AC ("Heading lists all 4 families"): Read L509 confirms. PASS.
    - R3 AC ("Intro says 'four type-family namespaces'"): Read L511 confirms. PASS.
    - R3 AC ("`code.*` sub-bullets match doc.*/concept.*/paper.* stub pattern"): Read L546-552 confirms 4-stub-entries + deferral-line pattern matches doc.* (L517-535) / concept.* (L539) / paper.* (L543-544) structure. PASS.
    - R3 AC ("No concrete predicates inlined in stub entries"): code.* stub entries (L548-551) are type-name stubs only; concrete predicates remain in §4.2.2. PASS.
    - R3 AC ("§4.2.2 forward-pointer preserved"): Read L546 ("per §4.2.2") + L553 ("per §4.2.2") confirm. PASS.
    - R3 AC ("DROP_16+ adapter-drop deferral preserved"): L553 ("Concrete predicates per extension type land in adapter drops (DROP_16+)") confirms. PASS.
  - §4.2.2 / §7.1 / §4.1.1 unchanged:
    - `git diff HEAD~1 HEAD -- SPEC.md` shows 2 chunks at L510 and L552, both inside §4.2.1 (heading at L509, ending before §4.2.2 at L557). No §4.2.2 / §7.1 / §4.1.1 lines in the diff.
    - Read L557-572 (§4.2.2 body) matches R1 worklog "After" content verbatim. PASS.
  - Diff scope:
    - `git diff HEAD~1 HEAD --name-only` returns `SPEC.md` + `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/BUILDER_WORKLOG.md` — exactly 2 files. No PLAN.md, no Go source. Premise 6 confirmed.
  - Markdown-only — no mage gate (per `feedback_no_mage_gate_for_markdown_droplets`).

- **Trace or cases:**
  - **Case A — line 513 ambiguity check:** the R4 wording "All four type families (`doc.*` / `concept.*` / `paper.*` / `code.*`) share..." explicitly enumerates all 4 family names in the parenthetical AND states the count "four". Both forms in one sentence; a reader cannot infer any subset. NO ambiguity.
  - **Case B — line 555 parallelism check:** outro example list pre-R4 was 2-of-4 (doc + paper). Post-R4 is 3-of-4 (doc + paper + code). Concept.* has no per-type SPEC-scope predicates by design (concept fields live in §4.2 base, not per-type), so the 3-of-4 ratio matches the SPEC's actual content shape — no fabricated concept example needed.
  - **Case C — line 555 vs §4.2.2 redundancy:** §4.2.2:565 carries `visibility` as a Go-specific predicate in prose. Line 555 references the same predicate as an illustrative example for §4.2.1's "concrete predicates land in adapter drops" claim. The two references serve different purposes (illustrative-only vs canonical per-language predicate set); not a YAGNI breach. §4.2.2 remains canonical.
  - **Case D — R3 NIT-3 closure:** R3 QA proof Unknown was: "SPEC.md:513 enumeration of `doc.*` / `concept.*` / `paper.*` (excluding `code.*`) is internally inconsistent with R3's four-family framing. Disposition is dev's call: (a) R4 absorption..." R4 absorption 1 is exactly option (a). NIT-3 closed.
  - **Case E — no R1+R2+R3 regression:** 14 ACs re-verified above; all PASS under R4 state.

- **Conclusion:** PASS. Both R4 absorptions landed cleanly and exactly as planned. §4.2.1 is now internally consistent across heading + intro + universal-predicate-set sentence + stub enumeration + outro example list — all 4 type families. R3's open NIT-3 closed by R4 absorption 1. R2 / R3 stub-form work preserved. R1 ACs all re-pass under R4 state. §4.2.2, §7.1, §4.1.1 unchanged. Diff scope minimal (2 files, +56/-2 lines, markdown only). Commit subject `feat(spec): drop 5b.2 r4 §4.2.1 line 513 + 555 4-family parallelism` conforms to CLAUDE.md commit-format (lowercase, type+scope+colon, subject-only, no body, ≤72 chars). Droplet 5b.2 stays `done` from R1 with all 3 NIT classes now absorbed across R2/R3/R4.

- **Unknowns:** None. R3's previously-routed NIT-3 was R4's exact target and is now closed. No new findings.

### Verdict

- **Verdict:** pass
- **Round:** 4
- **Findings:** 0

### Hylla Feedback

N/A — R4 touched non-Go files only (SPEC.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries warranted.

## Droplet 5b.3 — Round 1

- **Verdict:** pass
- **Round:** 1
- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-16
- **Claim under review:** R1 substituted `Document, Section, Heading, Paragraph` → `doc.*` prefixed forms in §6.2 Structural row, added inline code-vs-human-language disambig at §4.2.1 `node_language` predicate definition, and added §6.5 `node_language` value-domain paragraph; R2 absorption then aligned the §6.2 Structural row to §4.2.1 canonical (`doc.Doc, doc.Section, doc.Paragraph` — 3 entries; `doc.Document` corrected to `doc.Doc`; `doc.Heading` absorbed into §4.2.1's heading-anchored `doc.Section` model). 6/6 PLAN.md updated ACs satisfied; markdown-only droplet (no mage gate).

### Evidence by acceptance criterion (PLAN.md L113-119)

| AC | Criterion | Evidence | Result |
|---|---|---|---|
| 1 | `rg "doc\.Doc\b" SPEC.md` ≥1 match in §6.2 Structural row (canonical type-family root container present, matching §4.2.1) | `rg -n 'doc\.Doc\b' SPEC.md` returns 2 matches: `SPEC.md:519` (§4.2.1 canonical `doc.Doc` stub entry) + `SPEC.md:997` (§6.2 Structural row, the new entry). §6.2 row present. | PASS |
| 2 | §6.2 Structural row shows `doc.Doc, doc.Section, doc.Paragraph` (3 prefixed entries; `Heading` absorbed into `doc.Section`); `rg "doc\.Document" SPEC.md` = 0; `rg "doc\.Heading" SPEC.md` = 0 | Read `SPEC.md:997` (exact text): `\| Structural \| \`doc.Doc\`, \`doc.Section\`, \`doc.Paragraph\` (content-heavy) \|` — 3 entries, all prefixed. `rg -n 'doc\.Document\|doc\.Heading' SPEC.md` returns 0 matches across entire SPEC.md. R1 wrong form (`doc.Document, doc.Heading`) fully eradicated by R2. | PASS |
| 3 | `rg "node_language" SPEC.md` ≥3 matches after amendment (was 2 at audit; adds ≥1 in §6.5 area) | `rg -n 'node_language' SPEC.md` returns 4 matches: `SPEC.md:513` (universal-predicate-set sentence, pre-existing from 5b.2-R4), `SPEC.md:515` (predicate definition + new R1 inline disambig), `SPEC.md:561` (§4.2.2 `code.Block` universal-predicates list, pre-existing from 5b.2-R1), `SPEC.md:1088` (new §6.5 value-domain paragraph). Net new in §6.5 = +1 (line 1088). Threshold ≥3 satisfied (4 actual). | PASS |
| 4 | §6.5 amendment makes explicit code-language vs human-language dual use; predicate name is `node_language` (Option K) | Read `SPEC.md:1088` (verbatim): `**\`node_language\` value domain (code vs human language):** The language identifiers in this catalog (\`go\`, \`python\`, \`typescript\`, \`rust\`, etc.) are the values stored in \`node_language\` for code-corpus nodes (§4.2.1). Doc-corpus nodes use \`node_language\` to store human language values (\`en\`, \`es\`, \`zh\`, etc.). Both code-language and human-language values use the same universal \`node_language\` predicate — the distinction is by corpus type, not by predicate name (Option K per dev decision 2026-05-15; see §4.2.1 for predicate definition).` — names both domains, preserves `node_language` predicate name, explicitly cites Option K. | PASS |
| 5 | `Academic` and `Code-doc cross` rows in §6.2 table retain unprefixed kind names | Read `SPEC.md:998-999`: row 998 `\| Academic (paper-specific) \| \`Theorem\`, \`Lemma\`, \`Proof\`, \`Definition\`, \`Corollary\`, \`Example\`, \`Remark\`, \`BibEntry\` \|` and row 999 `\| Code-doc cross (project docs) \| \`README\`-Section, \`CHANGELOG\`-Entry, \`API-Doc\`-Function, \`Tutorial\`-Step, \`RFC\`-Section \|` — both unchanged from pre-5b.3 state. No `doc.*` prefixing applied. | PASS |
| 6 | Builder re-anchors against current §6.2 table and §6.5 positions before editing | BUILDER_WORKLOG.md 5b.3 R1 "Pre-edit re-anchor results" table documents: §6.2 Structural row cited line 965 (pre-5b) confirmed shifted to 997 (post-5b.1 + 5b.2); §6.5 cited 1046-1054 (pre-5b) confirmed shifted to 1078; §4.2.1 node_language cited 513-515 unchanged. R2 worklog records re-read of SPEC.md L988-1000 and L510-536 before §6.2 alignment edit. Both rounds Read-confirmed positions before Edit. | PASS |

**AC count: 6/6 PASS**

### Section 0 — SEMI-FORMAL REASONING

- **Premises (what must hold for the claim to be correct):**
  1. §6.2 Structural row final state = `doc.Doc, doc.Section, doc.Paragraph` (3 prefixed entries, §4.2.1-canonical aligned).
  2. SPEC.md carries zero `doc.Document` and zero `doc.Heading` strings (R1 misalignment fully corrected by R2).
  3. §4.2.1 doc.* canonical (L517-535) preserved — no regression from 5b.3 R1+R2 edits.
  4. §4.2.1 `node_language` predicate definition (L515) carries inline code-vs-human-language disambig per row 51 §4.2.1 sub-obligation.
  5. §6.5 carries a value-domain disambig paragraph reinforcing Option K + §4.2.1 cross-ref.
  6. PLAN.md droplet 5b.3 row state = `done`.
  7. §4.1.1 (5b.2 territory) + §4.2.2 (5b.2 territory) + §7.1 (5b.2 territory) + §6.1 (5b.1 territory) unchanged by 5b.3 R1+R2 edits.

- **Evidence:**
  - **Premise 1** confirmed by Read `SPEC.md:997` — exact text `| Structural | \`doc.Doc\`, \`doc.Section\`, \`doc.Paragraph\` (content-heavy) |`.
  - **Premise 2** confirmed by `rg -n 'doc\.Document|doc\.Heading' SPEC.md` returning 0 matches.
  - **Premise 3** confirmed by Read `SPEC.md:517-535`: full §4.2.1 doc.* stub block intact — `doc.Doc` (L519), `doc.Section` (L520), `doc.Paragraph` (L521), plus 13 additional doc.* extensions (CodeBlock through ReferenceEntry). The 4 entries the spawn prompt cited as "517-535" are all present; the actual stub block runs 17 entries spanning 17 lines.
  - **Premise 4** confirmed by Read `SPEC.md:515` — exact text appends the R1 inline disambig sentence: "Code-corpus nodes store the programming language (`go`, `python`, `typescript`, etc.); doc-corpus nodes store the human language (`en`, `es`, `zh`, etc.); both use the same `node_language` predicate (per §6.5 catalog + Option K)." Cross-refs to §6.5 + Option K both present. (Note: spawn prompt cited L513 for inline disambig; actual placement is L515 — the predicate-definition line. L513 is the universal-predicate-set sentence added by 5b.2-R4. Builder's choice of L515 is the correct semantic anchor — disambig belongs at the predicate definition itself, not at the family-level summary line. PLAN.md row 51 scope text explicitly says "verify SPEC:513 `node_language` definition" referring to the predicate definition by section anchor, and the predicate definition has since shifted to L515 by 5b.2 prior edits. Substance over line citation — no finding.)
  - **Premise 5** confirmed by Read `SPEC.md:1088` — value-domain paragraph between §6.5 rationale (L1086) and §6.6 heading (L1090). Names both code-language values (`go`, `python`, `typescript`, `rust`) and human-language values (`en`, `es`, `zh`). Explicitly states "Option K per dev decision 2026-05-15" and cross-refs §4.2.1.
  - **Premise 6** confirmed by Read of `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md:110` — `**State:** done` on the 5b.3 droplet row.
  - **Premise 7** confirmed by `git diff HEAD~3 HEAD -- SPEC.md`: total churn 4 insertions, 2 deletions across 2 chunks — chunk 1 at L512 (§4.2.1 line 515 disambig append), chunk 2 at L994 (§6.2 Structural row substitution) + L1085 area (§6.5 disambig paragraph). No §4.1.1 (L477-498 area), no §4.2.2 (L557-572 area), no §7.1 (L1351 area), no §6.1 (L928-940 area) lines in any diff chunk.

- **Trace or cases:**
  - **Case A — R1 wrong-form correction by R2:** R1 produced `doc.Document, doc.Section, doc.Heading, doc.Paragraph` (4 entries; both `doc.Document` and `doc.Heading` misaligned with §4.2.1 canonical which commits `doc.Doc` and absorbs heading into `doc.Section`). R2 absorption replaced with `doc.Doc, doc.Section, doc.Paragraph` (3 entries; canonical-aligned). `rg` for either wrong form returns 0 — full eradication. Correction landed cleanly in one R2 edit.
  - **Case B — §4.2.1 canonical preservation:** R2 edit was scoped to §6.2 only. Read L517-535 confirms `doc.Doc`, `doc.Section`, `doc.Paragraph` and 14 additional doc.* extension types (`doc.CodeBlock`, `doc.List`, `doc.ListItem`, `doc.Table`, `doc.TableRow`, `doc.TableCell`, `doc.Blockquote`, `doc.Image`, `doc.Link`, `doc.Figure`, `doc.FigureCaption`, `doc.Equation`, `doc.Citation`, `doc.Abstract`, `doc.Footnote`, `doc.DefinitionList`, `doc.Frontmatter`, `doc.ReferenceEntry`) all intact. The §6.2 Structural row deliberately enumerates only the 3 "content-heavy" entries — the broader doc.* family lives in §4.2.1.
  - **Case C — §6.2 row asymmetry with Academic + Code-doc cross rows:** §6.2 Structural row is now `doc.*` prefixed (post-5b.3); Academic and Code-doc cross rows remain unprefixed. Per PLAN.md row 73 scope: "Academic and Code-doc cross rows remain unchanged — those kind names are not yet in the `doc.*` namespace; deferred to per-format-adapter drops (DROP_16+) per OWNERSHIP_CONTRACT row 73." This is a deliberate scope boundary, not a regression.
  - **Case D — inline disambig anchor placement (L515 vs L513):** spawn prompt cited L513 as the disambig anchor; actual builder placement is L515. L513 is the universal-predicate-set summary line ("All four type families ... share the universal predicate set ... including `enrichment_*` family and `node_language`"). L515 is the `node_language` predicate definition itself. Inline disambig belongs at the predicate definition for direct semantic adjacency. PLAN.md row 51 scope wording references the predicate by section anchor, not line number — the L513 citation in the spawn prompt was a pre-flight orientation pointer to the §4.2.1 area, not a strict line-number requirement. Builder's L515 placement is semantically correct.
  - **Case E — §6.5 disambig vs §4.2.1 inline disambig redundancy check:** L515 inline says "doc-corpus nodes store the human language (`en`, `es`, `zh`, etc.); both use the same `node_language` predicate (per §6.5 catalog + Option K)". L1088 §6.5 paragraph says "the language identifiers in this catalog (`go`, `python`, `typescript`, `rust`, etc.) are the values stored in `node_language` for code-corpus nodes (§4.2.1). Doc-corpus nodes use `node_language` to store human language values...". The two sites are complementary, not redundant: L515 anchors the disambig at the predicate definition; L1088 anchors it at the language catalog. The bidirectional cross-refs (L515 → §6.5; L1088 → §4.2.1) form a coherent two-anchor explanation pattern. No contradiction or duplication.
  - **Case F — Option K compliance:** Both new SPEC sites explicitly preserve the `node_language` predicate name. L515: "both use the same `node_language` predicate". L1088: "Both code-language and human-language values use the same universal `node_language` predicate — the distinction is by corpus type, not by predicate name (Option K per dev decision 2026-05-15)". No rename, no split, no parallel predicate. Option K honored.
  - **Case G — No regression on 5b.1 / 5b.2 territory:** `git diff HEAD~3 HEAD --stat -- SPEC.md` shows 4+/2- across 2 chunks. The chunk locations (L512 and L994) are strictly inside §4.2.1 (L509-555) and §6.2 (L975+ / §6.5 L1078+). §6.1 (L928-940), §4.1.1 (L477-498), §4.2.2 (L557-572), §7.1 (L1351) are all outside the diff chunks. Read-spot-checks of these sections confirm pre-5b.3 state preserved.
  - **Case H — Droplet state + commit hygiene:** PLAN.md L110 `**State:** done` for 5b.3. Three commits cover R1+R2: `9241bb9 feat(spec): drop 5b.3 §6.2 doc.* + §6.5 language disambig` (R1), `c080e6c docs(drop-5b): orch-direct fix 5b.3 ac to align with §4.2.1 canonical` (orchestrator AC fix), `36da280 feat(spec): drop 5b.3 r2 §6.2 align to §4.2.1 doc.doc canonical` (R2 absorption). All three subject lines comply with conventional-commit + lowercase + subject-only rules per CLAUDE.md. Markdown-only droplet — no `mage check` gate per `feedback_no_mage_gate_for_markdown_droplets` (repo-wide gate fires at DROP_5 L1 close).

- **Conclusion:** PASS. All 6 PLAN.md acceptance criteria satisfied under combined R1 + R2 state. R1's `doc.Document` / `doc.Heading` misalignment fully corrected by R2 absorption to the §4.2.1-canonical 3-entry form. The two new disambig sites (L515 inline + L1088 §6.5 paragraph) form a coherent bidirectional cross-ref explaining Option K's single-predicate dual-domain semantics. No regression on §6.1 / §4.1.1 / §4.2.2 / §7.1 (5b.1 + 5b.2 territory) — diff scope confirmed minimal (4+/2-, 2 chunks, both inside 5b.3-owned sections). Droplet 5b.3 state correctly flipped to `done` in PLAN.md L110.

- **Unknowns:** None. R1 misalignment was already QA-routed to dev → orchestrator-direct AC fix (commit c080e6c) → R2 absorption (commit 36da280); the post-R2 state is what the spawn prompt asks me to verify, and it is clean.

### Verdict

- **Verdict:** pass
- **Round:** 1
- **Findings:** 0

### Hylla Feedback

N/A — task touched non-Go files only (SPEC.md is markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted for this markdown-only droplet.

## Droplet 5b.3 — Round 3 (Proof)

- **Verdict:** pass
- **Round:** 3
- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-16
- **Claim under review:** R3 NIT-absorption of CE-5b.3.R1-2 (LOW advisory, deferred from R1+R2 build-QA): builder added a below-table italic note at SPEC.md:1001 explaining the §6.2 Structural row's 3-entry collapse and cross-referencing §4.2.1 canonical type-family. R3 is additive on a closed droplet — must NOT regress the R1+R2 PASS verdict. Droplet state remains `done`.

### Checklist verification

| # | Check | Evidence | Result |
|---|---|---|---|
| 1 | Cross-ref pointer present (`rg "§4\.2\.1" SPEC.md` ≥1 in §6.2 area, lines 995-1010) | `rg -n '§4\.2\.1' SPEC.md` returns matches incl. `SPEC.md:1001` (new R3 note: "is canonical at §4.2.1" + "per §4.2.1's definition" — TWO `§4.2.1` references in the single italic note) and `SPEC.md:1090` (pre-existing 5b.3 R1 §6.5 paragraph). The §6.2 area (995-1010) carries the new cross-ref at L1001. | PASS |
| 2 | Structural row preserved (SPEC.md:997 still `doc.Doc, doc.Section, doc.Paragraph`) | Read `SPEC.md:997` (verbatim): `\| Structural \| \`doc.Doc\`, \`doc.Section\`, \`doc.Paragraph\` (content-heavy) \|`. R2 absorption intact; R3 added a NEW line below the table, did NOT mutate the table row. | PASS |
| 3 | Note wording integrity — three required elements | Read `SPEC.md:1001` (verbatim): `*The Document-side Structural type-family is canonical at §4.2.1: \`doc.Section\` is the heading-anchored container per §4.2.1's definition, absorbing what would otherwise be a separate \`Heading\` entry — hence 3 entries instead of 4.*` — (a) explicit `§4.2.1` reference present (two occurrences), (b) "heading-anchored container" phrase verbatim matches §4.2.1 model language at SPEC:520, (c) 3-vs-4 explanation present ("hence 3 entries instead of 4"). All three elements satisfied. | PASS |
| 4a | No regression — `rg "doc\.Document" SPEC.md` = 0 | `rg -n 'doc\.Document\|doc\.Heading' SPEC.md` returns 0 matches across entire SPEC.md (single combined call). R1 wrong form `doc.Document` did NOT re-appear. | PASS |
| 4b | No regression — `rg "doc\.Heading" SPEC.md` = 0 | Same `rg` call as 4a: 0 matches. R2 absorption preserved; `doc.Heading` did NOT re-appear. | PASS |
| 4c | §6.5 language catalog amendment preserved (R1 scope) | Read `SPEC.md:1090` confirms verbatim: `**\`node_language\` value domain (code vs human language):** The language identifiers in this catalog (\`go\`, \`python\`, \`typescript\`, \`rust\`, etc.) are the values stored in \`node_language\` for code-corpus nodes (§4.2.1). Doc-corpus nodes use \`node_language\` to store human language values (\`en\`, \`es\`, \`zh\`, etc.). Both code-language and human-language values use the same universal \`node_language\` predicate — the distinction is by corpus type, not by predicate name (Option K per dev decision 2026-05-15; see §4.2.1 for predicate definition).` Identical to R1+R2 verdict state. | PASS |
| 4d | §4.2.1:513 area inline disambig preserved (R1 scope) | Read `SPEC.md:515` confirms the R1 inline disambig at the `node_language` predicate definition line is intact: "Code-corpus nodes store the programming language (`go`, `python`, `typescript`, etc.); doc-corpus nodes store the human language (`en`, `es`, `zh`, etc.); both use the same `node_language` predicate (per §6.5 catalog + Option K)." Unchanged from R1+R2 PASS state. | PASS |
| 5 | PLAN.md droplet 5b.3 row — R3 absorption note appended below R2 note; state still `done` | Read `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md:110` confirms `**State:** done`. L111 scope bullet carries both `**Note (R2 absorption 2026-05-16):**` (pre-existing) AND `**Note (R3 absorption 2026-05-16):**` (newly appended) — the R3 note explicitly references CE-5b.3.R1-2 LOW advisory resolution + below-table italic note (Option B) + explicit §4.2.1 cross-ref + "R3 is a NIT absorption on a closed droplet" language. R2 note intact above R3 note. | PASS |
| 6 | BUILDER_WORKLOG.md `## Droplet 5b.3 — Round 3` section matches R1+R2 format | `rg -n 'Droplet 5b\.3' BUILDER_WORKLOG.md` returns 3 matches: L390 (R1), L473 (R2), L528 (R3). Read L528-585 confirms R3 section uses identical headings as R1+R2: Builder / Started / Role / Files touched / Cause / Pre-edit re-anchor / SPEC.md edit / Post-edit verification / Mage target run / Hylla Feedback. R3 records the Option B selection rationale, before/after snippet, post-edit `rg` verification table, mage SKIPPED per markdown-only memory rule, and Hylla Feedback = N/A. Format symmetric with R1+R2. | PASS |
| 7 | Italic note placement — between table close (L999) and Tier 2 heading (L1003), NOT inside table or after Tier 2 heading | Read `SPEC.md:993-1003`: L995-996 table header + separator, L997-999 three Structural / Academic / Code-doc cross data rows (table ends at L999), L1000 blank, **L1001 new italic note**, L1002 blank, L1003 `#### Tier 2 — Analysis-substrate (persisted, NOT LLM-summarized)` heading. Note sits cleanly between table close (L999) and Tier 2 heading (L1003), separated by blank lines on both sides. NOT inside the table. NOT after the Tier 2 heading. Placement correct. | PASS |

**Checklist count: 7/7 (10/10 sub-checks) PASS**

### Section 0 — SEMI-FORMAL REASONING (truncated for file persistence — full Section 0 in orchestrator response)

- **Premises:**
  1. R3 added a single italic note at SPEC.md:1001 explaining the §6.2 Structural row's 3-entry collapse via §4.2.1 cross-ref.
  2. R3 is purely additive on the §6.2 area — the Structural row at L997 unchanged from R2 PASS state.
  3. R3 did NOT touch §4.2.1 (L509-555), §6.5 (L1086-1090), §4.1.1, §4.2.2, §6.1, §7.1 — all R1+R2 scope preserved.
  4. PLAN.md droplet 5b.3 state remains `done`; R3 absorption note appended below R2 absorption note on the scope bullet.
  5. BUILDER_WORKLOG.md gains a `## Droplet 5b.3 — Round 3` section with format symmetric to R1+R2.
  6. The italic note placement is structurally clean (between table close and next heading, separated by blank lines).

- **Evidence:**
  - **Premise 1** confirmed by Read `SPEC.md:1001` — italic note verbatim text contains two `§4.2.1` references, "heading-anchored container" phrase, and "3 entries instead of 4" explanation.
  - **Premise 2** confirmed by Read `SPEC.md:997` showing Structural row unchanged: `| Structural | \`doc.Doc\`, \`doc.Section\`, \`doc.Paragraph\` (content-heavy) |`.
  - **Premise 3** confirmed by combined `rg 'doc\.Document|doc\.Heading' SPEC.md` returning 0 matches (no R1 wrong-form regression), Read `SPEC.md:515` (R1 inline disambig intact), Read `SPEC.md:1090` (R1 §6.5 paragraph intact), Read `SPEC.md:519-520` (§4.2.1 canonical stubs intact). The R3 commit `feat(spec): drop 5b.3 r3 §6.2 cross-ref pointer to §4.2.1 canonical` is scoped to a single italic-note insertion per BUILDER_WORKLOG R3 entry.
  - **Premise 4** confirmed by Read `PLAN.md:110-111`: state line says `**State:** done`; scope bullet at L111 contains both R2 absorption note (pre-existing) and newly-appended R3 absorption note referencing CE-5b.3.R1-2.
  - **Premise 5** confirmed by `rg -n 'Droplet 5b\.3' BUILDER_WORKLOG.md` returning 3 hits (R1 L390, R2 L473, R3 L528) and Read L528-585 showing format symmetric to R1+R2 sections.
  - **Premise 6** confirmed by Read `SPEC.md:993-1003`: note at L1001 with blank L1000 above (separates from L999 table-end) and blank L1002 below (separates from L1003 Tier 2 heading).

- **Trace or cases:**
  - **Case A — additive-only verification:** R3 git scope = single italic note + PLAN.md note + BUILDER_WORKLOG R3 entry. No table-row mutation. No §4.2.1 / §6.5 / §4.1.1 / §4.2.2 / §6.1 / §7.1 touch. R1+R2 PASS state preserved as-is on those sections.
  - **Case B — cross-ref discoverability:** A reader scanning the §6.2 table now sees the 3-entry Structural row, then immediately below the table reads a clear italic explanation: canonical at §4.2.1, `doc.Section` is the heading-anchored container, hence 3 not 4. The "truncated-looking" reader-confusion vector that CE-5b.3.R1-2 raised is resolved.
  - **Case C — language consistency with §4.2.1:** R3 note uses "heading-anchored container" — verbatim match of `SPEC.md:520`'s `doc.Section` definition phrase. Single canonical phrasing across both sites.
  - **Case D — bidirectional cross-ref pattern:** §4.2.1 area is now pointed to from THREE sites in the spec — L515 inline disambig points to "§6.5 catalog + Option K", L1001 italic note points to "§4.2.1" (×2), L1090 §6.5 paragraph points to "§4.2.1 for predicate definition". The triangle holds.
  - **Case E — placement structural cleanness:** the note sits in the slot between the data-row closure of the Document-side Tier 1 table and the next subsection heading (`#### Tier 2 — Analysis-substrate`). This is the structurally correct slot for a below-table italic note — neither inside the table grid nor under a different subsection.
  - **Case F — droplet state hygiene:** PLAN.md state remains `done` (R3 explicitly framed as NIT-absorption on a closed droplet per `[[nits-first-class]]` memory). BUILDER_WORKLOG R3 section + commit landed; R3 PROOF + FALSIFICATION rounds the only remaining work to fully close R3.

- **Conclusion:** PASS. R3 NIT-absorption is clean, additive, structurally placed, language-consistent with §4.2.1, and introduces no regression on the R1+R2 PASS verdict. All 7 spawn-prompt checklist items (10/10 sub-checks) PASS with file:line evidence.

- **Unknowns:** None. R3 scope was narrow (single italic note + worklog + PLAN.md scope-bullet append) and fully verifiable from file evidence.

### Verdict

- **Verdict:** pass
- **Round:** 3
- **Findings:** 0

---

## Droplet 5b.4 — Round 1 (Proof)

- **Verdict:** pass
- **Round:** 1
- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-16
- **Claim under review:** R1 builder edited the §3.1.3 `capability_tier.file_write_mode` table row at SPEC.md:246. Two changes: (Row 78) extended the enum from 3 to 4 values by adding `hylla-applied-with-tests` to the value list; (Row 79) replaced the stale "forthcoming GDD-primitives SPEC-revision drop" note with "(landed in DROP_5.4)" form reflecting §1.1.3 having shipped. Droplet 5b.4 state flipped `todo` → `done`. Markdown-only; no `mage check` per `[[no-mage-gate-for-markdown-droplets]]`.

### Checklist verification

| # | Check | Evidence | Result |
|---|---|---|---|
| 1 | `rg "hylla-applied-with-tests" SPEC.md` ≥2 matches; both LITERAL | `rg -n "hylla-applied-with-tests" SPEC.md` returns 2 matches: `SPEC.md:25` (§1.1.3 Mode 3 prose: "**Mode 3 — `hylla-applied` / `hylla-applied-with-tests`**") and `SPEC.md:246` (§3.1.3 table-row enum cell). Read SPEC.md L20-34 confirmed L25 LITERAL match; Read SPEC.md L240-254 confirmed L246 LITERAL match in enum cell. Both are non-truncated full-string occurrences. | PASS |
| 2 | `rg "forthcoming GDD-primitives" SPEC.md` = 0 matches | `rg -n "forthcoming GDD-primitives" SPEC.md` returns exit code 1 with 0 matches. Stale note removed. | PASS |
| 3 | §3.1.3 row note references "landed in DROP_5.4" | `rg -n "landed in DROP_5\.4" SPEC.md` returns 1 match at `SPEC.md:246`. Read SPEC.md:246 verbatim note: "Sub-axis name + enum values registered here; mode semantics defined in §1.1.3 (landed in DROP_5.4) — mode definitions are NOT inlined here; cross-ref §1.1.3 for semantics". | PASS |
| 4 | Enum format matches surrounding rows; all 4 values present | Read SPEC.md:246 verbatim: `enum: \`read-only-graph\` / \`shadow-metadata\` / \`hylla-applied\` / \`hylla-applied-with-tests\``. All 4 values backtick-quoted, separated by ` / `. Compared with siblings: SPEC.md:245 `enum: \`scoped-read\` / \`scoped-edit\` / \`full\`` and SPEC.md:247 `enum: \`hybrid\` / \`pure-ingest\` / \`pure-agent\` / \`disabled\`` — identical backtick-+-` / ` separator pattern. Format symmetric. | PASS |
| 5 | §3.1.3 row position correct after prior 5b edits; structurally adjacent to other `capability_tier.*` rows | Read SPEC.md L240-254 confirms `capability_tier.*` rows form a contiguous block: L245 `capability_tier.level`, L246 `capability_tier.file_write_mode` (this droplet), L247 `capability_tier.summary_lane`, L248-253 `capability_tier.summary_policy.*` + `review_cadence` + `concurrency_max`. Builder's pre-edit re-anchor (BUILDER_WORKLOG L596-598) independently confirmed L246 via `rg -n "file_write_mode" SPEC.md` before Edit. | PASS |
| 6 | §1.1.3 SPEC:25 prose NOT regressed — still names both `hylla-applied` AND `hylla-applied-with-tests` as Mode 3 variants | Read SPEC.md L25 verbatim: "**Mode 3 — `hylla-applied` / `hylla-applied-with-tests` (PLANNED FUTURE; post-dogfood only).** The agent calls structural-edit primitives; Hylla's per-language editor adapter applies the change…" Both names present, Mode 3 framing preserved, "post-dogfood only" qualifier intact. R1 builder did not touch §1.1.3 prose (worklog L590-592 lists files touched = SPEC.md §3.1.3 row only + PLAN.md state-flip). | PASS |
| 7 | PLAN.md droplet 5b.4 state flipped to `done` | Read `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md:128` verbatim: `**State:** done`. State line correctly positioned in droplet 5b.4 block (L123 header through L137 ACs). | PASS |
| 8 | BUILDER_WORKLOG.md `## Droplet 5b.4 — Round 1` section present, format matching prior 5b.X round sections | `rg -n '^## Droplet 5b\.' BUILDER_WORKLOG.md` returns 10 matches; L586 = `## Droplet 5b.4 — Round 1` (this R1). Read L586-634 confirms section uses same heading structure as prior 5b.X R1 sections: Builder / Started / Files touched / Pre-edit re-anchor results / SPEC.md edit (before/after fenced block) / AC verification table / Mage target run (SKIPPED per markdown-rule) / Hylla Feedback (N/A per Go-only Hylla). Format symmetric with 5b.3 R1 (L390+), 5b.2 R1 (L102+), 5b.1 R1 (L5+). | PASS |

**Checklist count: 8/8 PASS**

### Cross-checks

- **Commit landed:** `git log -1 --oneline` returns `effc80d feat(spec): drop 5b.4 r1 §3.1.3 file_write_mode enum + stale note` — conventional-commit form, lowercase, no body.
- **Before/after snippet integrity:** BUILDER_WORKLOG L602-610 records before/after of the L246 row. Diff is exactly: enum list `... / \`hylla-applied\`` → `... / \`hylla-applied\` / \`hylla-applied-with-tests\``; note text "defined in §1.1.3 by a forthcoming GDD-primitives SPEC-revision drop" → "defined in §1.1.3 (landed in DROP_5.4)". Two changes, no spurious mutations.
- **No collateral file edits:** worklog L590-592 lists exactly two touched files (SPEC.md + drop's PLAN.md). No other files in commit.

### Verdict

- **Verdict:** pass
- **Round:** 1
- **Findings:** 0
- **Rationale:** All 8 checklist items PASS with file:line evidence. The 5b.4 R1 builder cleanly extended the §3.1.3 enum to 4 values and replaced the stale "forthcoming" note with the "landed in DROP_5.4" form. No regression on §1.1.3 SPEC:25 (Mode 3 variants prose preserved). Format matches surrounding `capability_tier.*` rows. PLAN.md state flipped to `done`; BUILDER_WORKLOG R1 section present with format symmetric to prior 5b.X R1 sections. Commit landed.

### Hylla Feedback

N/A — review touched non-Go files only (SPEC.md, PLAN.md, BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries were warranted.

### Hylla Feedback

N/A — R3 task touched non-Go files only (SPEC.md + PLAN.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted for this markdown-only NIT-absorption pass.

---

## Droplet 5b.4 — Round 2 (Proof)

- **Verdict:** pass
- **Round:** 2
- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-16
- **Claim under review:** R2 builder absorbed CE-5b.4.R1-1 (LOW advisory from R1 build-QA falsification): internal contradiction at SPEC.md:21 where §1.1.3 prose still said "the tuple enum names all three" while R1's §3.1.3 enum extension at SPEC.md:246 made the enum 4-valued. R2 single-line edit at SPEC.md:21 replaces "names all three;" with "names all three modes, with mode 3 split into two variants — `hylla-applied` and `hylla-applied-with-tests`;" — the QA-recommended verbatim form. Droplet state remains `done` from R1; R2 is NIT-absorption on a closed droplet per `[[nits-first-class]]`.

### Checklist verification

| # | Check | Evidence | Result |
|---|---|---|---|
| 1 | SPEC.md:21 R2 form present — contains "names all three modes, with mode 3 split into two variants — `hylla-applied` and `hylla-applied-with-tests`" | Read SPEC.md:21 verbatim: `The per-spawn \`file_write_mode\` sub-axis (§3.1.3) governs which write surface is available to an agent within a GDD flow. Three modes are defined; the tuple enum names all three modes, with mode 3 split into two variants — \`hylla-applied\` and \`hylla-applied-with-tests\`; MVP ships modes 1 + 2 only; mode 3 is named as a planned future axis:`. QA-recommended verbatim form present. Old bare wording "names all three;" (without "modes, with mode 3 split...") gone — `rg -n "names all three" SPEC.md` returns 1 match at L21, and that match IS the new correct form. | PASS |
| 2 | Internal consistency: SPEC.md:21 4-value claim matches SPEC.md:246 §3.1.3 enum 4-value reality | Read SPEC.md:246 verbatim enum cell: `enum: \`read-only-graph\` / \`shadow-metadata\` / \`hylla-applied\` / \`hylla-applied-with-tests\``. SPEC.md:21 now explicitly names both mode-3 variants (`hylla-applied` AND `hylla-applied-with-tests`). The contradiction CE-5b.4.R1-1 raised — prose "three" vs enum "four entries" — is resolved by acknowledging mode 3 splits into two enum variants while remaining one mode. | PASS |
| 3 | R1 preservation: SPEC.md:246 §3.1.3 row UNCHANGED from R1 (4-value enum + "landed in DROP_5.4" note) | Read SPEC.md:246 verbatim: `\| \`capability_tier\` \| \`capability_tier.file_write_mode\` \| enum: \`read-only-graph\` / \`shadow-metadata\` / \`hylla-applied\` / \`hylla-applied-with-tests\` \| \`read-only-graph\` \| Sub-axis name + enum values registered here; mode semantics defined in §1.1.3 (landed in DROP_5.4) — mode definitions are NOT inlined here; cross-ref §1.1.3 for semantics \|`. Identical to R1 PASS state. R2 did not touch L246. | PASS |
| 4 | R1+R2 semantics preserved: SPEC.md:25 Mode 3 prose unchanged | Read SPEC.md:25 verbatim: `- **Mode 3 — \`hylla-applied\` / \`hylla-applied-with-tests\` (PLANNED FUTURE; post-dogfood only).** The agent calls structural-edit primitives; Hylla's per-language editor adapter applies the change to the source file, runs the formatter, optionally runs the linter, and returns success or error. The agent never writes raw source. ...` Both mode-3 variant names present, "PLANNED FUTURE; post-dogfood only" qualifier intact. R2 did not touch L25. | PASS |
| 5 | Count check: `rg "hylla-applied-with-tests" SPEC.md` ≥3 matches post-R2 | `rg -nc "hylla-applied-with-tests" SPEC.md` returns 3 (line-match count). `rg -n "hylla-applied-with-tests" SPEC.md` enumerates: SPEC.md:21 (R2 new — §1.1.3 prose), SPEC.md:25 (R1+R2 preserved — §1.1.3 Mode 3 definition), SPEC.md:246 (R1 — §3.1.3 enum cell). Threshold ≥3 satisfied. | PASS |
| 6 | No regression on prior droplets — `rg "doc\.Document\|doc\.Heading\|forthcoming GDD-primitives" SPEC.md` all 0 | `rg -n "doc\.Document" SPEC.md` returns 0 matches (exit 1); `rg -n "doc\.Heading" SPEC.md` returns 0 matches (exit 1); `rg -n "forthcoming GDD-primitives" SPEC.md` returns 0 matches (exit 1). 5b.3 R2 doc-namespace canonical-alignment preserved; 5b.4 R1 stale-note removal preserved. | PASS |
| 7 | PLAN.md droplet 5b.4 state still `done`; R2 absorption note appended below scope bullet | Read PLAN.md:128 verbatim: `**State:** done`. Read PLAN.md:138 verbatim: `**Note (R2 absorption 2026-05-16):** CE-5b.4.R1-1 (LOW, raised by build-QA falsification R1) absorbed. §1.1.3:21 prose contained "the tuple enum names all three" — internally inconsistent with the 4-value enum reality post-R1 (mode 3 split into \`hylla-applied\` + \`hylla-applied-with-tests\`). R2 replaces that clause with: "the tuple enum names all three modes, with mode 3 split into two variants — \`hylla-applied\` and \`hylla-applied-with-tests\`". Wording selected per [[always-lean-clean-consistent]] + QA-recommended form. SPEC.md:21 is the only edit in this round; surrounding semantic content (MVP ships modes 1+2 only; mode 3 planned future) preserved verbatim.` R2 note appended below the existing AC block of the droplet 5b.4 row, droplet state line at L128 unchanged. | PASS |
| 8 | BUILDER_WORKLOG.md `## Droplet 5b.4 — Round 2` section present, format matching prior 5b.X round sections | `rg -n '^## Droplet 5b\.4' BUILDER_WORKLOG.md` returns 2 matches: L586 (R1), L636 (R2). Read L636-677 confirms section uses identical heading structure as prior 5b.X round sections: Builder / Started / Cause / Files touched / SPEC.md edit (with before/after fenced blocks) / Wording rationale / Verification results (AC table) / Mage target run (SKIPPED per markdown-rule) / Hylla Feedback (N/A per Go-only Hylla). Format symmetric with 5b.2 R2 (L206+), 5b.3 R2 (L473+), 5b.1 R2 (L57+). | PASS |

**Checklist count: 8/8 PASS**

### Cross-checks

- **Commit landed:** `git -C ... log -1 --oneline` returns `9a09ad7 feat(spec): drop 5b.4 r2 §1.1.3 align prose with 4-value enum` — conventional-commit form, lowercase, scoped to drop 5b.4 r2, no body.
- **R2 single-line edit scope:** BUILDER_WORKLOG L642-643 lists exactly two touched files (SPEC.md §1.1.3:21 single-line + this drop's PLAN.md absorption-note append). No collateral edits elsewhere in SPEC.md.
- **Wording matches QA-recommended form verbatim:** R1 falsification advisory recommended the exact form "names all three modes, with mode 3 split into two variants — `hylla-applied` and `hylla-applied-with-tests`". SPEC.md:21 carries this string verbatim — no paraphrase drift.
- **Bidirectional consistency triangle:** SPEC.md:21 (§1.1.3 prose) ↔ SPEC.md:25 (Mode 3 definition) ↔ SPEC.md:246 (§3.1.3 enum cell) all now name both mode-3 variants. The three sites are internally consistent.

### Verdict

- **Verdict:** pass
- **Round:** 2
- **Findings:** 0
- **Rationale:** All 8 checklist items PASS with file:line evidence. R2 single-line edit at SPEC.md:21 cleanly absorbs CE-5b.4.R1-1 by adopting the QA-recommended verbatim form. The contradiction between §1.1.3 prose ("three") and §3.1.3 enum (4 values) is resolved by acknowledging mode 3 splits into two enum variants while remaining one logical mode. R1 scope preserved verbatim on SPEC.md:25 and SPEC.md:246. No regression on prior 5b droplets (doc.Document / doc.Heading / forthcoming GDD-primitives all 0 matches). PLAN.md droplet state stays `done` with R2 absorption note appended; BUILDER_WORKLOG R2 section format symmetric to prior round sections. Commit landed.

### Hylla Feedback

N/A — review touched non-Go files only (SPEC.md, PLAN.md, BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted for this markdown-only absorption round.

---

## Droplet 5b.4 — Round 3 (Proof)

- **Verdict:** pass
- **Round:** 3
- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-16
- **Claim under review:** R3 builder absorbed CE-5b.4.R2-1 (LOW advisory from build-QA falsification R2): "variants" terminology introduced at SPEC:21 by R2 was not propagated to SPEC:25 (§1.1.3 Mode 3 definition bullet header) or SPEC:246 (§3.1.3 table cell note). R3 applies two edits — (1) SPEC:25 header `**Mode 3 —` → `**Mode 3 (two variants) —`; (2) SPEC:246 note inserts `; \`hylla-applied\` and \`hylla-applied-with-tests\` are the two variants of mode 3 per §1.1.3` between `(landed in DROP_5.4)` and `— mode definitions are NOT inlined here`. All three sites (SPEC:21, SPEC:25, SPEC:246) now use consistent "variants" terminology. Droplet state remains `done` from R1.

### Checklist verification

| # | Check | Evidence | Result |
|---|---|---|---|
| 1 | SPEC:21 R2 anchor preserved — line 21 still contains "split into two variants" and R3 did NOT touch line 21 | Read SPEC.md lines 15-49: line 21 reads `"The per-spawn \`file_write_mode\` sub-axis (§3.1.3) governs which write surface is available to an agent within a GDD flow. Three modes are defined; the tuple enum names all three modes, with mode 3 split into two variants — \`hylla-applied\` and \`hylla-applied-with-tests\`; MVP ships modes 1 + 2 only; mode 3 is named as a planned future axis:"` — verbatim identical to R2 PASS state. `rg -n "two variants" SPEC.md` enumerates L21 with R2 wording intact. | PASS |
| 2 | SPEC:25 contains "(two variants)" parenthetical between "Mode 3" and the em-dash; Mode 3 prose body unchanged | Read SPEC.md:25 verbatim: `- **Mode 3 (two variants) — \`hylla-applied\` / \`hylla-applied-with-tests\` (PLANNED FUTURE; post-dogfood only).** The agent calls structural-edit primitives; Hylla's per-language editor adapter applies the change to the source file, runs the formatter, optionally runs the linter, and returns success or error. The agent never writes raw source. ...` Parenthetical `(two variants)` inserted immediately after `Mode 3` and before the em-dash separator. Rest of Mode 3 bullet body (infrastructure required, estimate, §1.1.17/§7 anchor) preserved verbatim. `rg -n "two variants" SPEC.md` confirms L25 match. | PASS |
| 3 | SPEC:246 note contains "are the two variants of mode 3 per §1.1.3" inserted between "landed in DROP_5.4" and "mode definitions are NOT inlined here"; enum cell still has 4 values | Read SPEC.md:246 verbatim: `\| \`capability_tier\` \| \`capability_tier.file_write_mode\` \| enum: \`read-only-graph\` / \`shadow-metadata\` / \`hylla-applied\` / \`hylla-applied-with-tests\` \| \`read-only-graph\` \| Sub-axis name + enum values registered here; mode semantics defined in §1.1.3 (landed in DROP_5.4); \`hylla-applied\` and \`hylla-applied-with-tests\` are the two variants of mode 3 per §1.1.3 — mode definitions are NOT inlined here; cross-ref §1.1.3 for semantics \|`. Enum column retains all 4 values; "landed in DROP_5.4" preserved; new variants clause inserted at the specified position; "mode definitions are NOT inlined here; cross-ref §1.1.3 for semantics" closing preserved. `rg -n "two variants" SPEC.md` confirms L246 match. | PASS |
| 4 | Three-site consistency: SPEC:21, SPEC:25, SPEC:246 all use "variants" / "two variants" characterizing `hylla-applied` + `hylla-applied-with-tests` as the two variants of mode 3 | SPEC:21 = `"with mode 3 split into two variants — \`hylla-applied\` and \`hylla-applied-with-tests\`"`; SPEC:25 = `"Mode 3 (two variants) — \`hylla-applied\` / \`hylla-applied-with-tests\`"`; SPEC:246 = `"\`hylla-applied\` and \`hylla-applied-with-tests\` are the two variants of mode 3 per §1.1.3"`. All three sites use the canonical concept-name "variants" with count "two". | PASS |
| 5 | No regression on prior absorptions: `rg "forthcoming GDD-primitives" SPEC.md` = 0; `rg "doc\.Document" SPEC.md` = 0; `rg "doc\.Heading" SPEC.md` = 0; `rg "hylla-applied-with-tests" SPEC.md` count ≥3 | `rg -c "forthcoming GDD-primitives" SPEC.md` returns `0` (R1 5b.4 stale-text removal preserved); `rg -c "doc\.Document" SPEC.md` returns `0` (5b.3 doc-namespace canonical-alignment preserved); `rg -c "doc\.Heading" SPEC.md` returns `0` (5b.3 preserved); `rg -c "hylla-applied-with-tests" SPEC.md` returns `3` — matches at SPEC:21 (R2), SPEC:25 (R1+R2+R3 preserved Mode 3 definition body), SPEC:246 (R1 enum cell). Threshold ≥3 satisfied. | PASS |
| 6 | PLAN.md droplet 5b.4 state still `done`; R3 absorption note appended below R2 absorption note | Read PLAN.md:128 verbatim: `**State:** done` — unchanged from R1/R2. Read PLAN.md:138 (R2 note) and PLAN.md:139 (new R3 note): R3 note appended directly below R2 note. R3 note text: `**Note (R3 absorption 2026-05-16):** CE-5b.4.R2-1 (LOW advisory, raised by build-QA falsification R2) absorbed. R2 introduced "variants" terminology at SPEC:21 but did not propagate it to SPEC:25 (§1.1.3 Mode 3 definition bullet) or SPEC:246 (§3.1.3 table cell note). Two edits applied: (1) SPEC:25 header updated from \`**Mode 3 — ...**\` to \`**Mode 3 (two variants) — ...**\`; (2) SPEC:246 note text extended with \`; \`hylla-applied\` and \`hylla-applied-with-tests\` are the two variants of mode 3 per §1.1.3\` before the existing \`— mode definitions are NOT inlined here\` clause. All three sites (SPEC:21, SPEC:25, SPEC:246) now use consistent "two variants" terminology. Droplet state remains \`done\`.` Note positioning correct (below R2, above next droplet horizontal rule). | PASS |
| 7 | BUILDER_WORKLOG.md `## Droplet 5b.4 — Round 3` section present at L679, format matching prior 5b.X round sections | `rg -n '^## Droplet 5b\.4' BUILDER_WORKLOG.md` returns 3 matches: L586 (R1), L636 (R2), L679 (R3). Read L679-738 confirms section uses identical heading structure as prior round sections: Builder / Started / Cause / Files touched (3 files: SPEC.md + PLAN.md + BUILDER_WORKLOG.md) / Pre-edit re-anchor / SPEC.md edit 1 (with before/after fenced blocks + wording rationale) / SPEC.md edit 2 (with before/after fenced blocks + wording rationale) / Verification results (6-row PASS table) / Mage target run (SKIPPED per markdown-rule + `[[no-mage-gate-for-markdown-droplets]]` cite) / Hylla Feedback (N/A per Go-only Hylla). Format symmetric with 5b.2 R3 (L259+), 5b.3 R3 (L528+), 5b.4 R2 (L636+). | PASS |

**Checklist count: 7/7 PASS**

### Cross-checks

- **R3 single-line-equivalent scope:** R3 made exactly 2 SPEC.md edits (line 25 header + line 246 note), plus the standard worklog + PLAN.md absorption-note appends. No collateral edits elsewhere in SPEC.md (verified by inspecting R2-anchor preservation at SPEC:21 + regression `rg` checks).
- **Wording matches QA-falsification advisory:** R2 falsification advisory CE-5b.4.R2-1 raised propagation asymmetry — "variants" introduced at SPEC:21 not echoed at SPEC:25/SPEC:246. R3 propagates the term to both sites using concept-name preservation: `(two variants)` parenthetical at SPEC:25 + `"are the two variants of mode 3 per §1.1.3"` clause at SPEC:246. Both forms use the canonical "variants" / "two variants" phrasing from SPEC:21.
- **Tri-site consistency triangle now closed:** Prior R2 PASS confirmed the SPEC:21 ↔ SPEC:246 axis was internally consistent on the 4-value enum, but SPEC:25 still used the bare "Mode 3 — ...`" header that did not explicitly characterize the two enum names as "variants of one mode". R3 closes that gap; all three sites now use parallel terminology. Per `[[always-lean-clean-consistent]]` Rule 6 (asymmetry → align), the cleanest end state is reached.
- **Cite alignment:** R3 worklog cites `feedback_no_mage_gate_for_markdown_droplets` for mage skip and `[[always-lean-clean-consistent]]` Rule 6 as rationale anchor — both established standing rules. No new memory-rule introduced.

### Verdict

- **Verdict:** pass
- **Round:** 3
- **Findings:** 0
- **Rationale:** All 7 checklist items PASS with file:line evidence. R3 cleanly absorbs CE-5b.4.R2-1 (LOW advisory) by propagating the "variants" terminology introduced at SPEC:21 (R2) to SPEC:25 (§1.1.3 Mode 3 definition bullet header) and SPEC:246 (§3.1.3 table cell note). The two surgical edits are precisely scoped — SPEC:25 gets a parenthetical insertion between "Mode 3" and the em-dash; SPEC:246 gets a variant-naming clause inserted between the "landed in DROP_5.4" phrase and the "mode definitions are NOT inlined here" clause. All prior-droplet absorptions preserved (R1 stale-note removal, 5b.3 doc-namespace alignment). PLAN.md droplet state stays `done` with R3 absorption note appended below R2 note; BUILDER_WORKLOG R3 section format symmetric to prior round sections. Per `[[always-lean-clean-consistent]]` Rule 6, the three-site terminology asymmetry is fully resolved — SPEC:21, SPEC:25, SPEC:246 all explicitly characterize `hylla-applied` + `hylla-applied-with-tests` as the two variants of mode 3.

### Hylla Feedback

N/A — review touched non-Go files only (SPEC.md, PLAN.md, BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted for this markdown-only absorption round.

---

## Droplet 5b.5 — Round 2 (Proof)

- **Round:** 2
- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-16
- **Claim under review:** R2 builder absorbed CE-5b.5.R1-1 (MEDIUM, FORCED) — trust sub-axis anchor — plus ROUTING-B scope extension audited §1.1.2, §1.1.11, §1.1.14 for missing operation-path anchors. Three new §1.1.17/§7 anchors added (trust sub-axis at SPEC:280, §1.1.2 at SPEC:18, §1.1.11 at SPEC:36). §1.1.14 audited and skipped as purely declarative prohibition. All R1 anchor sites (SPEC:32 §1.1.7, SPEC:41 §1.1.16, SPEC:267 Rule 4, SPEC:268 Rule 5, SPEC:269 Rule 6) preserved unchanged.

### Checklist verification

| # | Check | Evidence | Result |
|---|---|---|---|
| 1 | `§1.1.17` count = 33 (R1 baseline 30; +3 R2 anchors) | `rg -c "§1\.1\.17" SPEC.md` returns `33`; matches expected post-R2 count | PASS |
| 2 | Trust sub-axis anchor present at SPEC:280 (after trust sub-axis bullet list, before §3.1.4) | Read SPEC.md:280 verbatim: `Trust-filtering operations (allowlist match, denylist match, confidence threshold) run per §1.1.17 and §7.` Standalone sentence inserted between trust sub-axis fail-loud-overlap bullet (SPEC:278) and `§3.1.4 Hexagonal architecture` bullet (SPEC:282). | PASS |
| 3 | §1.1.2 anchor present at SPEC:18 inline before `*Falsifiable:*` | Read SPEC.md:18 verbatim: `...the rebuild's polyglot work is grammar registration + replacing the Go-DTO output (\`internal/lang/go.File\` and friends) with language-neutral DTOs, **not** an engine swap. Polyglot parsing operations (grammar registration, structural mapping, AST extraction) run per §1.1.17 and §7. *Falsifiable: ...*` Anchor sentence immediately precedes the `*Falsifiable:*` clause. | PASS |
| 4 | §1.1.11 anchor present at SPEC:36 inline before `*Falsifiable:*` | Read SPEC.md:36 verbatim: `...Grammar-walk-fallback exists for languages where no LSP is available, with reduced precision on cross-file resolution; it is not the day-one default for Tier-A or Tier-B languages (see §6.8). LSP query and dep-edge resolution operations run per §1.1.17 and §7. *Falsifiable: ...*` Anchor sentence immediately precedes the `*Falsifiable:*` clause. | PASS |
| 5 | §1.1.14 correctly skipped — purely declarative prohibition, no operation paths | Read SPEC.md:39: `§1.1.14 Hylla never runs tests. Hylla MUST NOT run tests as part of any ingest cycle, shadow-merge cycle, or mode-3 edit cycle (post-MVP). Test execution is the consumer's responsibility... Hylla's linter integration (§6.11) reports parse errors and optionally invokes consumer-configured style linters — it does NOT execute test suites...` Content is entirely a prohibition (MUST NOT, does NOT, never). No DGraph read, LLM call, network op, or concurrent dispatch described — symmetric with §1.1.8/§1.1.9 forever-rules. Builder skip judgment correct; matches BUILDER_WORKLOG §1.1.14 skip rationale (L831-833). | PASS |
| 6 | R1 anchors preserved: SPEC:32 (§1.1.7), SPEC:41 (§1.1.16), SPEC:267 (Rule 4), SPEC:268 (Rule 5), SPEC:269 (Rule 6) unchanged from R1 form | SPEC:32 contains `All operation paths in this invariant — schema-rewriting, dynamic kind-filter application, and tools/list generation — run per §1.1.17 and §7.` (R1 wording preserved). SPEC:41 contains `All operation paths in this invariant — search-result filtering, graph-nav tunneling, and write-op scope enforcement — run per §1.1.17 and §7.` (R1 wording preserved). SPEC:267 (Rule 4): `Server-side filtering operations run per §1.1.17 and §7.`; SPEC:268 (Rule 5): `Graph-nav tunneling operations run per §1.1.17 and §7.`; SPEC:269 (Rule 6): `Dynamic-schema generation operations run per §1.1.17 and §7.` All 5 R1 anchor sentences verbatim-present. | PASS |
| 7 | Wording parallelism — 3 R2 anchors use bare-simple form parallel to Rules 4/5/6 (not em-dash sandwich) | `rg "operations run per §1\.1\.17 and §7" SPEC.md` returns 6 matches: SPEC:24 (mode 2 `shadow-metadata`, pre-R2), SPEC:36 (§1.1.11 R2), SPEC:267 (Rule 4), SPEC:268 (Rule 5 chain-end clause), SPEC:269 (Rule 6), SPEC:422 (shadow-graph §3.8). Trust anchor at SPEC:280 starts with `Trust-filtering operations ...` and SPEC:18 starts with `Polyglot parsing operations ...` — both bare-form prefix matches; the rg pattern matches a trailing substring requiring bare-form (no em-dash sandwich `— ... — run per`). R1 em-dash form at SPEC:32 and SPEC:41 deliberately not migrated per R2 brief; only NEW R2 anchors required to be bare-simple. Total bare-form post-R2 = 6 (per checklist expectation); 3 R2 anchors all conform. | PASS |
| 8 | Cross-droplet regression clean: `forthcoming GDD-primitives` = 0; `doc\.Document` = 0; `doc\.Heading` = 0; `hylla-applied-with-tests` ≥3 | `rg "forthcoming GDD-primitives|doc\.Document|doc\.Heading" SPEC.md` returns 0 matches (5b.3 + 5b.4 absorptions preserved); `rg -c "hylla-applied-with-tests" SPEC.md` returns `3` (SPEC:21, SPEC:25, SPEC:246 — all 5b.4 R1+R2+R3 sites intact). | PASS |
| 9 | PLAN.md droplet 5b.5 state still `done`; R2 absorption note appended below R1 scope/state | Read PLAN.md:148: `**State:** done` — unchanged from R1. Read PLAN.md:161 (R2 absorption note): `**Note (R2 absorption 2026-05-16):** CE-5b.5.R1-1 (MEDIUM, FORCED) absorbed — trust sub-axis anchor added at SPEC:280 (\`Trust-filtering operations (allowlist match, denylist match, confidence threshold) run per §1.1.17 and §7.\`). R1 skip judgment was incorrect; trust filtering is server-side read filtering, operationally identical to Rule 4. ROUTING-B scope extension: §1.1.2 anchored (polyglot parsing operations — operational); §1.1.11 anchored (LSP query and dep-edge resolution — operational); §1.1.14 skipped (purely declarative prohibition — "Hylla MUST NOT run tests" — no concurrent operation paths to anchor). \`§1.1.17\` count: 30 (post-R1) → 33 (post-R2). All R1 anchor sites at SPEC:32/41/267/268/269 preserved unchanged.` Note positioning correct (within droplet 5b.5 block, before acceptance criteria). | PASS |
| 10 | BUILDER_WORKLOG.md `## Droplet 5b.5 — Round 2` section present with cause + audit table + edit list | `rg -n "^## Droplet 5b\.5 — Round" BUILDER_WORKLOG.md` returns 2 matches: L742 (R1), L802 (R2). Read L802-865 confirms R2 section format: Builder / Started / Cause (CE-5b.5.R1-1 MEDIUM FORCED + ROUTING-B citation) / Files touched (3 files) / Scope (Part 1 FORCED + Part 2 ROUTING-B audit covering §1.1.2 / §1.1.11 / §1.1.14) / Pre-edit re-anchor (line positions confirmed) / §1.1.14 skip rationale (full paragraph) / Edits applied table (4-row table — trust / §1.1.2 / §1.1.11 anchored; §1.1.14 skipped) / AC verification (8-row PASS table) / Mage target run (SKIPPED per `feedback_no_mage_gate_for_markdown_droplets`) / Hylla Feedback (N/A per Go-only Hylla). Format symmetric with prior 5b.X round sections. | PASS |

**Checklist count: 10/10 PASS**

### Cross-checks

- **R2 scope discipline (FORCED + ROUTING-B):** R2 made exactly 3 SPEC.md anchor additions (SPEC:18 §1.1.2, SPEC:36 §1.1.11, SPEC:280 trust sub-axis) plus standard worklog + PLAN.md absorption-note appends. No collateral edits elsewhere in SPEC.md — all R1 anchor sites preserved verbatim. ROUTING-B audit applied uniformly: §1.1.2 (operational → anchor), §1.1.11 (operational → anchor), §1.1.14 (declarative prohibition → skip). The §1.1.14 skip judgment is precisely the right pattern — anchoring would be circular (§1.1.17 says concurrent ops run concurrently; §1.1.14 says there are NO test-runner ops, so there is nothing to dispatch).
- **Anchor-wording form rationale:** R1 used em-dash sandwich (`All operation paths in this invariant — <sub-list> — run per §1.1.17 and §7.`) at §1.1.7 (SPEC:32) and §1.1.16 (SPEC:41) — both large multi-paragraph invariants. R2 anchors use bare-simple form parallel to Rules 4/5/6 (`<concept> operations (<sub-concept-list>) run per §1.1.17 and §7.`). Both forms semantically equivalent; bare-simple is shorter and matches the §3.1.3 Rules pattern. Mixed form is not a defect; em-dash form is reserved for multi-clause invariants — bare-simple is appropriate for single-concept operation rules. Per `[[always-lean-clean-consistent]]`, the anchor wording judgment is correct.
- **Trust sub-axis location:** Trust sub-axis anchor at SPEC:280 lives OUTSIDE the bullet list (standalone line between fail-loud-overlap bullet SPEC:278 and §3.1.4 bullet SPEC:282). Inline placement within the fail-loud-overlap bullet would have made that bullet over-long; standalone-line placement reads naturally as a coda to the trust sub-axis block. Cleanest end state.
- **R1 falsification CE-5b.5.R1-1 fully absorbed:** R1 build-QA falsification identified the trust sub-axis as the missed anchor site (rules 274-277 describe `algo_provenance` allowlist/denylist matching and confidence threshold filtering — all server-side DGraph read operations). R2 anchor at SPEC:280 captures exactly the three operation paths named in CE-5b.5.R1-1 (`allowlist match`, `denylist match`, `confidence threshold`). Absorption complete.
- **ROUTING-B extended-scope audit complete:** §1.1.2 / §1.1.11 / §1.1.14 — all three invariants explicitly considered with judgment recorded in BUILDER_WORKLOG (Edits applied table + §1.1.14 skip rationale paragraph). Two anchored (operational), one skipped (declarative). Future 5b.5 reopens for ROUTING-B audit are not required — the three invariants the orchestrator flagged are now resolved.
- **Cite alignment:** R2 worklog cites `feedback_no_mage_gate_for_markdown_droplets` for mage skip and `[[always-lean-clean-consistent]]` for ROUTING-B scope-extension justification. Both established standing rules. No new memory-rule introduced.

### Verdict

- **Verdict:** pass
- **Round:** 2
- **Findings:** 0
- **Rationale:** All 10 checklist items PASS with file:line evidence. R2 cleanly absorbs CE-5b.5.R1-1 (MEDIUM, FORCED) by adding the trust sub-axis §1.1.17/§7 anchor at SPEC:280 and extends scope per ROUTING-B to anchor §1.1.2 (SPEC:18) and §1.1.11 (SPEC:36) while correctly skipping §1.1.14 as a purely declarative prohibition with no operation paths. Total `§1.1.17` count rose from 30 (R1) to 33 (R2) — exactly matching the 3-new-anchor expectation. All R1 anchor sites (SPEC:32, SPEC:41, SPEC:267, SPEC:268, SPEC:269) preserved verbatim. Wording form is bare-simple parallel to Rules 4/5/6 (not em-dash sandwich — that R1 form is reserved for the larger multi-paragraph §1.1.7 and §1.1.16 invariants). No regression on prior-droplet absorptions (5b.3 doc-namespace canonical-alignment + 5b.4 stale-note removal + 5b.4 R3 variants terminology all preserved). PLAN.md droplet state stays `done` with R2 absorption note appended in-block; BUILDER_WORKLOG R2 section format symmetric to prior round sections. The §1.1.14 skip judgment is the correct pattern — anchoring a prohibition invariant would be circular. Per `[[always-lean-clean-consistent]]`, the SPEC's §1.1.17 cross-ref coverage is now consistent across all behavioral invariants that describe operational paths (§1.1.2, §1.1.3 mode 2 + mode 3, §1.1.7, §1.1.11, §1.1.16, §3.1.3 Rules 4/5/6 + trust sub-axis, §3.8 shadow-graph) while correctly excluding declarative-only invariants (§1.1.8 forever-pre-1.0, §1.1.9 Apache-2.0-forever, §1.1.14 never-runs-tests).

### Hylla Feedback

N/A — review touched non-Go files only (SPEC.md, PLAN.md, BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted for this markdown-only absorption round.

---

## Droplet 5b.6 — Round 1 (Proof)

- **Round:** 1
- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-16
- **Claim under review:** R1 builder applied three-part SPEC.md amendment per droplet 5b.6 scope. **Part A** — §11.10 + §11.11 fully reframed to two-track parallel model; §11.10 14-item canonical list FULLY RENUMBERED to POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2 (DROP_6=Logger / DROP_7=StoragePort / DROP_8=Algorithm registry / DROP_9=Concept registry / DROP_10=Shadow-graph / DROP_11=DGraph adapter / DROP_11.5=Config cascade / DROP_12-15=Doc adapters / DROP_16=Go / DROP_17=TS+JS / DROP_18=Swift); Track 2 FE block (DROP_6F-10F+) appended to §11.11; "proposed; subject to dev direction" qualifier preserved. **Part B** — new §1.1.19 hard invariant added at SPEC:44 (slog-backed; Charm-log import as falsifier); new §2.9 "Rebuild Logger port specification" section added at SPEC:212-232 covering 5-method port + LoggerConfig + slog/NoOp adapters + deferred handlers; §2.4 Logger entry at SPEC:157 amended to name rebuild replacement (§2.9 + §1.1.19 + LoggerConfig). **Part C** — Wails audit confirmed all 4 Electron mentions are parenthetical "superseded" form (SPEC:61/65/1597/1701); no new edits needed. PLAN.md droplet 5b.6 state flipped `todo` → `done`.

### Checklist verification

| # | Check | Evidence | Result |
|---|---|---|---|
| 1 | AC 1: `rg "Track 1\|Track 2" SPEC.md` ≥2 matches in §11.10/§11.11 area | `rg -n "Track 1\|Track 2" SPEC.md` returns 6 matches incl SPEC:1714 (`**Track 1 — Hylla core (sequential foundation, then parallel adapter layer):**`), SPEC:1744 (`Track 1 foundation deps stack`), SPEC:1752 (`**Track 2 — Hylla FE (parallel with Track 1):**`), SPEC:1754 (`Track 2 starts ASAP after DROP_5 closes`), SPEC:1712 (`Two parallel tracks run simultaneously from DROP_6 onward — Track 1 (core + language adapters) and Track 2 (Hylla FE / desktop)`), SPEC:1762 (`closes on Track 1`). Two-track framing present in both §11.10 and §11.11 areas. | PASS |
| 2 | AC 2 negative: `rg "DROP_6.*storage adapter\|DROP_7.*ingest pipeline\|DROP_8.*tree-sitter\|DROP_9.*service layer" SPEC.md` = 0 | 0 matches. All four stale DROP_X→concept assignments eliminated from SPEC.md. | PASS |
| 3 | AC 2 positive: all 14 DROP_N→concept patterns return ≥1 match | `rg "DROP_6.*[Ll]ogger"` matches SPEC:1719 (`DROP_6**: Logger port (slog-backed; §2.9 + §1.1.19)...`); `rg "DROP_7.*StoragePort"` matches SPEC:1720; `rg "DROP_8.*[Aa]lgorithm registry"` matches SPEC:1721; `rg "DROP_9.*[Cc]oncept registry"` matches SPEC:1722; `rg "DROP_10.*[Ss]hadow"` matches SPEC:1723; `rg "DROP_11.*DGraph adapter"` matches SPEC:1724; `rg "DROP_11\.5.*[Cc]onfig"` matches SPEC:1725 (`DROP_11.5: Configuration cascade engine`); `rg "DROP_12.*[Dd]oc adapter"` matches SPEC:1726; `rg "DROP_13.*[Mm]arkdown"` matches SPEC:1727; `rg "DROP_14.*HTML"` matches SPEC:1728; `rg "DROP_15.*CSS"` matches SPEC:1729; `rg "DROP_16.*Go"` matches SPEC:1730; `rg "DROP_17.*TypeScript\|DROP_17.*TS"` matches SPEC:1731; `rg "DROP_18.*Swift"` matches SPEC:1732. All 14 patterns satisfied at consecutive lines 1719-1732 confirming canonical POLYGLOT XII.2 ordering. | PASS |
| 4 | AC 3: `rg "XII\.2\|POLYGLOT_GDD_DESIGN_NOTES" SPEC.md` ≥1 in §11 area | 2 matches in §11 area: SPEC:1712 (`Full parallel-track model in POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2.`) and SPEC:1740 (`Drop sequence may evolve; this captures one valid shape per POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2.`). Cross-reference to Part XII.2 anchored in both §11.10 intro and §11.10 closing. | PASS |
| 5 | AC 4: `rg "DROP_6F\|DROP_7F\|DROP_8F" SPEC.md` ≥3 matches | 3 matches at SPEC:1756 (`**DROP_6F — stil-solid scaffold + component baseline.**`), SPEC:1757 (`**DROP_7F — ro-vim → hylla-vim rename + cross-OS bridge port.**`), SPEC:1758 (`**DROP_8F — Hylla Wails desktop app skeleton.**`). FE Track 2 drops named. Additionally SPEC:1759-1760 carry DROP_9F + DROP_10F+ completing the 5-entry FE block. | PASS |
| 6 | AC 5a: `rg "Rebuild Logger port specification" SPEC.md` ≥1 AND AC 5b: `rg "^### 2\.9 " SPEC.md` exactly 1 | AC 5a: 1 match at SPEC:212 (`### 2.9 Rebuild Logger port specification`). AC 5b: exactly 1 match at SPEC:212. §2.9 section created at the correct slot after §2.8. | PASS |
| 7 | AC 5c: §2.6/§2.7/§2.8 untouched | Read SPEC:182 (`### 2.6 Error contracts`), SPEC:188 (`### 2.7 Magefile target surface`), SPEC:200 (`### 2.8 Non-Go contract artifacts`). All three headings present at expected positions with structurally intact content (error-contract bullets at SPEC:184-186, magefile-target bullets at SPEC:192-194, non-Go-artifact bullets at SPEC:202-210). No amendments to §2.6/§2.7/§2.8 content. | PASS |
| 8 | AC 6: `rg "log/slog" SPEC.md` ≥1 | 2 matches: SPEC:226 (§2.9 — `**Default slog adapter** (next/internal/adapters/log/slog/) — stdlib log/slog-backed implementation. Per §1.1.19: no Charm-log or other third-party logger dependency.`) and SPEC:44 (§1.1.19 — `Logger backed by stdlib log/slog`). slog backing named in both §2.9 AND §1.1.19. | PASS |
| 9 | AC 7: §1.1.19 new hard invariant present with falsifiability clause | Read SPEC:44 verbatim: `- **§1.1.19 — Logger backed by stdlib log/slog; no Charm-log or other third-party logger dependency in Hylla source.** The rebuild Logger port (§2.9) uses Go's stdlib log/slog as the backing implementation. No github.com/charmbracelet/log import, no github.com/rs/zerolog, no go.uber.org/zap, no other third-party logger dependency appears anywhere in Hylla source. *Falsifiable: any github.com/charmbracelet/log import OR any non-stdlib logger import in Hylla source.*` Bullet style matches §1.1.5-§1.1.18 form (bold §-label + em-dash prose + *Falsifiable:* sentence). Falsifiability names 4 specific import paths (charmbracelet/log, rs/zerolog, uber.org/zap) PLUS general "any non-stdlib logger import" clause — both specific and general, simple-grep-enforceable. Cross-reference to §2.9 present. | PASS |
| 10 | AC 8: §2.4 amended to include rebuild clarifier referencing §2.9 + §1.1.19 + LoggerConfig | Read SPEC:157 verbatim: `- Logger (internal/ports/logger.go) — 10 methods (Charm-log-backed); **rebuild**: 5-method slog-backed port (§2.9 + §1.1.19) — SetLevel/SetPrefix/etc. setter methods moved to LoggerConfig struct consumed at adapter construction.` Amendment present: bold **rebuild** marker, 5-method count, slog-backed shape, §2.9 + §1.1.19 cross-refs (both required), SetLevel/SetPrefix setter naming, LoggerConfig struct reference, adapter construction timing. Original "10 methods (Charm-log-backed)" current-tree state preserved. | PASS |
| 11 | AC 10: §11.10 header preserves "proposed; subject to dev direction" qualifier | Read SPEC:1710 verbatim: `### 11.10 Drop sequence (proposed; subject to dev direction)`. Qualifier preserved exactly. | PASS |
| 12 | AC 11: Wails / Electron audit — all matches parenthetical superseded form | `rg -n "Electron" SPEC.md` returns 4 matches: SPEC:61 (`supersedes earlier Electron designation per dev direction 2026-05-12`); SPEC:65 (`formerly designated Electron — superseded by Wails per design notes Part XVI`); SPEC:1597 (`superseding Electron per design notes Part XVI`); SPEC:1701 (`supersedes earlier Electron designation per design notes Part XVI`). All 4 are parenthetical/embedded "superseded" / "superseding" / "supersedes" / "formerly designated" form — no standalone active Electron designation remains. | PASS |
| 13 | Verification 12 — No regression on prior 5b droplets: `forthcoming GDD-primitives` = 0, `doc\.Document` = 0, `doc\.Heading` = 0, `hylla-applied-with-tests` ≥3, `§1\.1\.17` count ≥33 | `rg "forthcoming GDD-primitives\|doc\.Document\|doc\.Heading" SPEC.md` returns 0 matches (5b.3 doc-namespace alignment + 5b.4 R1 stale-note removal preserved). `rg -c "hylla-applied-with-tests" SPEC.md` returns 3 (5b.4 R3 three-site variants terminology at SPEC:21/25/246 preserved). `rg -c "§1\.1\.17" SPEC.md` returns 33 (5b.5 R2 anchor count preserved — matches expected post-R2 state). | PASS |
| 14 | Verification 13 — PLAN.md droplet 5b.6 state flipped to `done` | Read PLAN.md:177 verbatim: `\| **State** \| done \|`. State flip applied. | PASS |
| 15 | Verification 14 — BUILDER_WORKLOG.md `## Droplet 5b.6 — Round 1` section present with multi-part format | `rg -n "^## Droplet 5b\.6 — Round" BUILDER_WORKLOG.md` returns 1 match at L869. Read L869-995 confirms section uses identical heading structure as prior round sections: Builder / Started / Files touched (2 files: SPEC.md + PLAN.md) / Edit 1 §1.1.19 / Edit 2 §2.9 / Edit 3 §2.4 amendment / Edit 4 §11.10 full renumber (with before-after 14-row mapping table) / Edit 5 §11.11 Track 2 block append / Part C Wails/Electron audit (4 line-numbered match list) / AC Verification Table (11-AC table with file:line evidence) / Mage target run (SKIPPED per `feedback_no_mage_gate_for_markdown_droplets`) / Hylla Feedback (N/A per Go-only Hylla). Format symmetric with prior 5b.X round sections; multi-part format reflects build's three-part scope. | PASS |
| 16 | Verification 15 — §11.10 14-item canonical list completeness in correct POLYGLOT XII.2 order | Read SPEC:1716-1732 verbatim. Order: DROP_3 (scaffold) at L1716 → DROP_4 (ports interfaces) at L1717 → DROP_5 (core types + config) at L1718 → DROP_6 (Logger port) at L1719 → DROP_7 (StoragePort) at L1720 → DROP_8 (Algorithm registry) at L1721 → DROP_9 (Concept registry) at L1722 → DROP_10 (Shadow-graph) at L1723 → DROP_11 (DGraph adapter) at L1724 → DROP_11.5 (Config cascade) at L1725 → DROP_12 (Doc spike) at L1726 → DROP_13 (Markdown) at L1727 → DROP_14 (HTML) at L1728 → DROP_15 (CSS) at L1729 → DROP_16 (Go) at L1730 → DROP_17 (TS+JS) at L1731 → DROP_18 (Swift) at L1732. Matches POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2 canonical ordering. Extended entries DROP_19 (graph_edit.*) → DROP_20 (shadow.*) → DROP_21 (per-spawn dynamic-schema MCP) → DROP_22-28 (second-wave language adapters) → DROP_29+ → DROP_31+ → DROP_X (MVP RELEASE) at L1733-1738 are structurally coherent extensions per PLAN.md AC 2 "may extend through DROP_31+/DROP_X if structurally coherent" clause. | PASS |
| 17 | §2.9 internal completeness — port interface + LoggerConfig + slog/NoOp adapter paths + deferred handlers + §1.1.19 cross-ref | Read SPEC:212-232. Section contains: (a) preamble naming rebuild-vs-current-tree shape; (b) **Port interface (`next/internal/ports/logger.go`)** block listing 5 methods (Debug/Info/Warn/Error + With(keyvals) Logger) at L218-222; (c) **LoggerConfig struct** description at L224 naming level + prefix/component label + caller reporting + output writer; (d) **Default slog adapter (`next/internal/adapters/log/slog/`)** at L226 with §1.1.19 dependency cite; (e) **NoOp adapter (`next/internal/adapters/log/noop/`)** at L228; (f) **Deferred handlers** at L230 naming TUIHandler/file-rotating/MCP-capture; (g) Cross-reference at L232 to §1.1.19 plus DROP_6 implementation-timing note. Style matches §2.x inventory prose form with bold-label sub-sections. All structural pieces present. | PASS |
| 18 | §11.11 sequential bullet updated to reflect new DROP_11.5 inclusion in foundation chain | Read SPEC:1744: `**Sequential** (Track 1 foundation deps stack): DROP_3 → 4 → 5 → 6 → 7 → 8 → 9 → 10 → 11 → 11.5 (all blocking; each required by the next).` Chain includes DROP_11.5 (new Config cascade insertion) consistent with §11.10 renumbered list. Subsequent parallel-eligible bullets at SPEC:1745-1750 reference Track 1 new numbering (DROP_12 spike → DROP_13/14/15; DROP_16/17/18 first-wave; DROP_22-28 second-wave; DROP_19/20 GDD primitives; DROP_21 dynamic-schema). Numbering consistent throughout §11.11. | PASS |

**Checklist count: 18/18 PASS**

### Cross-checks

- **Three-part scope discipline:** R1 made exactly the edits scoped in PLAN.md droplet 5b.6 — Part A (§11.10 renumber + reframe + Track 2 append in §11.11), Part B (§1.1.19 + §2.9 + §2.4 amendment), Part C (Electron audit with zero new edits). No collateral edits elsewhere in SPEC.md verified by regression checks (5b.3 + 5b.4 + 5b.4 R3 + 5b.5 R2 absorptions all preserved verbatim: `forthcoming GDD-primitives`=0, `doc.Document/Heading`=0, `hylla-applied-with-tests`=3, `§1.1.17` count=33).
- **DROP_X full-renumber correctness:** §11.10 renumber is canonically aligned with POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2 — all 14 PLAN.md AC 2 positive patterns match consecutive lines SPEC:1719-1732 (DROP_6 through DROP_18 inclusive). DROP_3/DROP_4/DROP_5 (scaffold / ports / core) preserved as-is per PLAN.md "renumber obligation covers DROP_6 onward only" clause. Negative check confirms zero stale-assignment ghosts remain (DROP_6=storage adapter etc. all eliminated). Per `[[always-lean-clean-consistent]]` Rule 1 (lean toward clean), the option (ii) full-renumber dev decision (2026-05-16) produces a clean canonical end state with §11.10 now aligned to the 6 other SPEC sites (SPEC:432/441/553/627/628/704) that already used canonical numbering.
- **§1.1.19 + §2.9 + §2.4 triangle closure:** Three-site Logger spec triangle is fully consistent. §1.1.19 (hard invariant, dependency choice) references §2.9 (port spec). §2.9 references §1.1.19 (invariant compliance) AND references DROP_6 (implementation timing). §2.4 references both §2.9 AND §1.1.19. All three sites use parallel terminology (slog-backed / 5-method / LoggerConfig / setter-methods-moved). Per `[[always-lean-clean-consistent]]` Rule 6 (asymmetry → align), the Logger spec triangle is internally consistent on every axis.
- **§1.1.19 falsifiability discipline:** Falsifiability clause names 4 specific import paths (github.com/charmbracelet/log + github.com/rs/zerolog + go.uber.org/zap + general "any non-stdlib logger import"). Combination of specific-enumeration AND general-rule covers both expected-near-future deviations (charmbracelet/log re-introduction) AND defensively guards against unforeseen deviations (any other non-stdlib logger). Pattern matches §1.1.5-§1.1.18 falsifiability discipline.
- **Track 2 FE block content fidelity:** §11.11 Track 2 block (SPEC:1752-1762) verbatim-faithful to POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2 lines 778-786 per PLAN.md directive. Five FE drops named (6F/7F/8F/9F/10F+); first-wiring-milestone cite to DROP_21 present. Per PLAN.md "builder DOES NOT restructure existing §11.11 bullets under a new Track 1 sub-header" directive, existing parallel-eligibility bullets at SPEC:1745-1750 left in-place; Track 2 block appended below them.
- **AC 11 (no §1.1.17/§7 anchors in new content) judgment:** §1.1.19 describes a dependency choice (negative invariant: do not import non-stdlib loggers); not an operation path. §11.10/§11.11 additions are drop-sequence planning notes (not behavioral spec). §2.9 describes a port shape (interface methods + adapter paths + deferred handlers); not concurrent operation paths. Builder judgment correct — no new §1.1.17/§7 anchors required for the three-part scope.
- **PLAN.md state-flip discipline:** Droplet 5b.6 row at PLAN.md:175-180 flipped `todo` → `done` per WORKFLOW.md droplet lifecycle. Consistent with prior droplets (5b.4 R3, 5b.5 R2 — both also done with absorption-note pattern).
- **Cite alignment:** R1 worklog cites `feedback_no_mage_gate_for_markdown_droplets` for mage skip — established standing rule. No new memory-rule introduced.

### Verdict

- **Verdict:** pass
- **Round:** 1
- **Findings:** 0
- **Rationale:** All 18 checklist items PASS with file:line evidence. R1 cleanly delivers droplet 5b.6's three-part SPEC.md amendment: (Part A) §11.10 fully renumbered to POLYGLOT XII.2 canonical with all 14 DROP_X→concept assignments correctly placed at SPEC:1716-1732 and zero stale-assignment ghosts surviving the negative check; (Part B) new §1.1.19 hard invariant at SPEC:44 (slog-backed, falsifier names 4 specific import paths plus general "non-stdlib logger" rule), new §2.9 "Rebuild Logger port specification" at SPEC:212-232 (5-method port + LoggerConfig + slog/NoOp adapter paths + deferred handlers + §1.1.19 cross-ref), §2.4 Logger entry amended at SPEC:157 with §2.9 + §1.1.19 + LoggerConfig references; (Part C) Wails/Electron audit confirmed all 4 Electron matches are parenthetical "superseded" form with zero standalone active references. PLAN.md droplet state flipped `todo` → `done` at PLAN.md:177. BUILDER_WORKLOG.md `## Droplet 5b.6 — Round 1` section at L869 with multi-part format reflecting the three-part scope. The §1.1.19 ↔ §2.9 ↔ §2.4 Logger-spec triangle is internally consistent (both directions on every axis). The §11.10 renumber aligns §11.10 with the 6 SPEC sites (SPEC:432/441/553/627/628/704) that already used canonical POLYGLOT XII.2 numbering, eliminating the only non-canonical site per `[[always-lean-clean-consistent]]` Rule 1 (lean toward clean) — cleanest end state reached. The §11.10 "proposed; subject to dev direction" qualifier preserved exactly. The Track 2 FE block at §11.11 verbatim-faithful to POLYGLOT XII.2 lines 778-786 with first-wiring-milestone DROP_21 cite. All prior-droplet absorptions preserved (5b.3 doc-namespace + 5b.4 stale-note + 5b.4 R3 variants + 5b.5 R2 §1.1.17 count=33). No collateral edits, no regressions. As the FINAL DROPLET of DROP_5b, 5b.6 R1 closes cleanly with the SPEC's Logger port spec, polyglot-track drop-sequence reframe, and Wails primary-UI alignment all delivered.

### Hylla Feedback

N/A — review touched non-Go files only (SPEC.md, PLAN.md, BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted for this markdown-only build round.

---

## Droplet 5b.6 — Round 2 (Proof)

- **Round:** 2
- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-16
- **Claim under review:** R2 builder absorbed LOW-5b.6-1 (LOW advisory from R1 build-QA falsification) by deleting the `**Track 1 — Hylla core (sequential foundation, then parallel adapter layer):**` bold-label sub-header + its trailing blank line at (pre-edit) SPEC:1714-1715. §11.10 now flows: section header → blank → intro paragraph → blank → 23-item numbered list (DROP_3 → DROP_X). Matches §11.11's implicit-Track-1 framing. Droplet state remains `done`; PLAN.md absorption note appended; BUILDER_WORKLOG.md R2 entry added.

### Checklist verification

| # | Check | Evidence | Result |
|---|---|---|---|
| 1 | Track 1 bold header removed | `rg "^\*\*Track 1" SPEC.md` returns 0 matches. | PASS |
| 2 | 23-item canonical list intact (all 14 positive AC 2 patterns from R1) | `rg "DROP_6.*[Ll]ogger"` matches SPEC:1717; `rg "DROP_7.*StoragePort"` matches SPEC:1718; `rg "DROP_8.*[Aa]lgorithm registry"` matches SPEC:1719; `rg "DROP_9.*[Cc]oncept registry"` matches SPEC:1720; `rg "DROP_10.*[Ss]hadow"` matches SPEC:1721; `rg "DROP_11.*DGraph adapter"` matches SPEC:1722; `rg "DROP_11\.5.*[Cc]onfig"` matches SPEC:1723; `rg "DROP_12.*[Dd]oc adapter"` matches SPEC:1724; `rg "DROP_13.*[Mm]arkdown"` matches SPEC:1725; `rg "DROP_14.*HTML"` matches SPEC:1726; `rg "DROP_15.*CSS"` matches SPEC:1727; `rg "DROP_16.*Go"` matches SPEC:1728; `rg "DROP_17.*TypeScript\|DROP_17.*TS"` matches SPEC:1729; `rg "DROP_18.*Swift"` matches SPEC:1730. All 14 patterns satisfied; list shifted up by 2 lines from R1 positions (SPEC:1719-1732 → SPEC:1717-1730) consistent with the 2-line deletion. Negative check `rg "DROP_6.*storage adapter\|DROP_7.*ingest pipeline\|DROP_8.*tree-sitter\|DROP_9.*service layer" SPEC.md` returns 0 matches (R1 renumber preserved). | PASS |
| 3 | §11.10 structural cleanliness — intro paragraph → ONE blank line → numbered list | Read SPEC:1709-1718 verbatim: L1710 `### 11.10 Drop sequence (proposed; subject to dev direction)`; L1711 blank; L1712 intro paragraph (parallel-track sentence + POLYGLOT XII.2 cross-ref); L1713 blank (exactly one); L1714 `1. **DROP_3**: scaffold rebuild branch ...`. ONE blank line separator between intro paragraph and numbered list. No remnant Track 1 sub-header. Structure flows section-header → blank → intro → blank → list as expected. | PASS |
| 4 | §11.10 intro paragraph preserved (parallel-track sentence + POLYGLOT XII.2 cross-ref) | Read SPEC:1712: "The rebuild's drop sequence is rebuild-drop scope, not SPEC scope. SPEC names what each drop must produce; the planner subagent at each drop's Phase 1 emits droplets. Two parallel tracks run simultaneously from DROP_6 onward — Track 1 (core + language adapters) and Track 2 (Hylla FE / desktop). Full parallel-track model in `POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2`." Intro contains parallel-track sentence + canonical cross-ref. | PASS |
| 5 | §11.10 header qualifier preserved | Read SPEC:1710: `### 11.10 Drop sequence (proposed; subject to dev direction)`. Qualifier intact verbatim. | PASS |
| 6 | §11.11 Track 2 block preserved | `rg "Track 2" SPEC.md` returns 3 matches: SPEC:1712 (intro mentions "Track 2 (Hylla FE / desktop)"), SPEC:1750 (`**Track 2 — Hylla FE (parallel with Track 1):**`), SPEC:1752 (`Track 2 starts ASAP after DROP_5 closes`). Track 2 bold-label header in §11.11 preserved as the implicit-counterpart-less explicit naming. | PASS |
| 7 | §11.11 sequential bullets preserved | Read SPEC:1740-1748: section header L1740, sequential bullet at L1742 (`Sequential (Track 1 foundation deps stack): DROP_3 → 4 → 5 → 6 → 7 → 8 → 9 → 10 → 11 → 11.5`), parallel-eligible bullets L1743-1748 (Doc adapter layer / first-wave language adapters / second-wave / GDD primitives / DROP_21). Original §11.11 implicit-Track-1 bullets unchanged. | PASS |
| 8 | Part B Logger content preserved | `rg "Rebuild Logger port specification" SPEC.md` = 1 match at SPEC:212. `rg "log/slog" SPEC.md` = 2 matches at SPEC:44 (§1.1.19) and SPEC:226 (§2.9 default slog adapter). §1.1.19 invariant present at SPEC:44; §2.9 header at SPEC:212; §2.4 amendment at SPEC:157 referencing §2.9 + §1.1.19 + LoggerConfig. | PASS |
| 9 | No regression on prior 5b droplets | `rg "forthcoming GDD-primitives" SPEC.md` = 0 (5b.3 doc-namespace preserved). `rg "doc\.Document" SPEC.md` = 0 (5b.3 doc-namespace preserved). `rg "doc\.Heading" SPEC.md` = 0 (5b.3 doc-namespace preserved). `rg -c "hylla-applied-with-tests" SPEC.md` = 3 (5b.4 R3 three-site variants preserved). `rg -c "§1\.1\.17" SPEC.md` = 33 (5b.5 R2 anchor count preserved). SPEC:21 / SPEC:25 read verbatim — "split into two variants" at L21 preserved; "(two variants)" at L25 preserved (trust-filtering variants anchors intact). | PASS |
| 10 | PLAN.md droplet 5b.6 state still `done` + R2 absorption note appended below scope bullet | Read PLAN.md:175-201. State row L177: `\| **State** \| done \|` (unchanged from R1). Scope bullet structure at L182-189 preserved. R2 absorption note appended at L201 as `**Note (R2 absorption 2026-05-16):**` block immediately above Acceptance criteria heading at L203. Note correctly identifies LOW-5b.6-1 advisory, cites `[[always-lean-clean-consistent]]` Rule 6 (asymmetry → align), describes the deletion at pre-edit SPEC:1714, and confirms droplet state remains `done`. | PASS |
| 11 | BUILDER_WORKLOG.md `## Droplet 5b.6 — Round 2` section present matching prior 5b.X round format | `rg -n "^## Droplet 5b\.6 — Round 2" BUILDER_WORKLOG.md` = 1 match at L999. Read L999-1052: heading uses identical `## Droplet 5b.X — Round N` format as prior round sections; structured fields Builder / Started / Cause / Files touched present; SPEC.md edit section with before/after code blocks documenting precise line-range deletion; Verification results table with 9 checks all PASS; Mage target run SKIPPED with `feedback_no_mage_gate_for_markdown_droplets` cite; Hylla Feedback N/A per Go-only Hylla. Format symmetric with prior 5b.X round entries (5b.4 R3 + 5b.5 R2 absorptions). | PASS |

**Checklist count: 11/11 PASS**

### Cross-checks

- **R2 scope discipline (LOW advisory absorption only):** Git diff at commit 07fa8f1 shows exactly 2-line SPEC.md deletion at pre-edit lines 1714-1715 (the Track 1 bold-label header + trailing blank). PLAN.md +2 (absorption note). BUILDER_WORKLOG.md +56 (R2 entry). Three files total, all consistent with LOW-5b.6-1 absorption scope. No collateral edits to other SPEC sections, no edits to other drops' files.
- **Asymmetry-alignment correctness:** R1 fielded `**Track 1 — Hylla core ...**` explicit bold-label in §11.10; §11.11 used implicit-Track-1 framing (sequential + parallel-eligible bullets with no Track 1 sub-header). R2 deletes §11.10's Track 1 header to match §11.11. The asymmetry is resolved via removal (not via adding Track 1 header to §11.11). §11.11's `**Track 2 — Hylla FE**` bold-label has no implicit counterpart anywhere — Track 2 is named for the first time there — so it correctly remains explicit. Per `[[always-lean-clean-consistent]]` Rule 6: asymmetry resolved by alignment; chosen direction (remove from §11.10) preserves the minimal-naming-discipline §11.11 already established.
- **Reader inference preserved:** Track 1 membership in §11.10's 23-item list is inferable from (a) the intro paragraph's "Track 1 (core + language adapters)" naming + DROP_6 onward scope; (b) POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2 cross-ref where Track 1 vs Track 2 split is canonical; (c) the §11.11 sequential bullet explicitly naming "Track 1 foundation deps stack." No reader confusion risk from header removal — track membership is over-determined by context.
- **Line-number shift consistency:** R1 cited §11.10 list at SPEC:1716-1732 (R1 QA proof checklist #16). R2 deleted 2 lines above the list; list now at SPEC:1714-1736 (shifted -2). All 14 AC 2 positive patterns still match — concept-level assertions unaffected by the line shift. §11.11 (cited as SPEC:1740 here) also shifted accordingly from R1's references. No anchor drift caused by R2; all cross-references in PLAN.md / BUILDER_WORKLOG.md R2 entry use post-R2 line numbers consistently.
- **R2 absorption pattern alignment:** R2's `**Note (R2 absorption 2026-05-16):**` block placement above the Acceptance criteria heading matches prior droplet absorption patterns (5b.4 R3, 5b.5 R2 — same pattern: scope bullet → absorption note → Acceptance criteria). PLAN.md authoring discipline consistent.
- **Triangle preservation:** §1.1.19 ↔ §2.9 ↔ §2.4 Logger-spec triangle preserved verbatim. R2 touched only §11.10 — no edits to §1.1.19 (SPEC:44), §2.4 (SPEC:157), or §2.9 (SPEC:212-232). All R1 evidence for AC 5/6/7/8 (Logger triangle ACs) carries forward.
- **Cite alignment:** R2 worklog cites `[[always-lean-clean-consistent]]` Rule 6 (asymmetry → align) and `[[feedback_no_mage_gate_for_markdown_droplets]]` (mage skip rationale). Both are established standing rules; no new memory-rule introduced.

### Verdict

- **Verdict:** pass
- **Round:** 2
- **Findings:** 0
- **Rationale:** All 11 checklist items PASS with file:line evidence. R2 cleanly delivers the LOW-5b.6-1 advisory absorption: exactly 2 lines deleted from SPEC.md (`**Track 1 — Hylla core (sequential foundation, then parallel adapter layer):**` bold-label + trailing blank at pre-edit SPEC:1714-1715), restoring §11.10's structural symmetry with §11.11's implicit-Track-1 framing. §11.10 now flows section-header → blank → intro paragraph → blank → 23-item canonical numbered list (DROP_3 → DROP_X) — clean and minimal. All 14 AC 2 positive patterns still match the renumbered list (shifted -2 lines: SPEC:1717-1730). §11.11 fully preserved including Track 2 block at SPEC:1750-1760 and the first-wiring-milestone DROP_21 cite. Part B Logger-spec triangle (§1.1.19 + §2.4 + §2.9) untouched and verified. All prior 5b droplet absorptions intact (5b.3 doc-namespace + 5b.4 stale-note + 5b.4 R3 variants + 5b.5 R2 §1.1.17 count=33 + 5b.5 R2 trust-filtering variants anchors). PLAN.md state remains `done` per R1 close; R2 absorption note appended in the canonical pattern. BUILDER_WORKLOG.md R2 entry at L999 well-formatted matching prior 5b.X round sections. Diff scope is precisely the LOW advisory — 2 SPEC.md lines + 2 PLAN.md lines + 56 BUILDER_WORKLOG.md lines, three files total, no collateral edits. With 5b.6 R2 cleanly absorbed, DROP_5b's final droplet closes in its cleanest end state.

### Hylla Feedback

N/A — review touched non-Go files only (SPEC.md, PLAN.md, BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted for this markdown-only R2 absorption review.
