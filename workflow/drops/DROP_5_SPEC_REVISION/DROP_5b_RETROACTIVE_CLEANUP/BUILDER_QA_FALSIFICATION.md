# DROP_5b — Builder QA Falsification

Append a `## Droplet N.M — Round K` section per build-QA falsification pass. See `workflow/drops/WORKFLOW.md` § "Phase 5 — Build-QA (per droplet)" for what each section should contain. Rounds accumulate — never `git rm` between rounds.

## Droplet 5b.1 — Round 1

- **Verdict:** pass
- **Round:** 1
- **Reviewer:** `go-qa-falsification-agent`
- **Reviewed:** 2026-05-16
- **Claim under attack:** Builder added 4 new port bullets (`DepManifestParser`, `StdlibDetector`, `IDBuilder`, `TailSymbolFor`) to SPEC.md §6.1 per droplet 5b.1 scope; all 6 ACs satisfied; PLAN.md state flipped `todo → done`; mage gate green after one transient gopls flake.

### Attack table

| # | Attack | Verdict | Severity | Evidence |
|---|---|---|---|---|
| 1 | AC degenerate-satisfaction — ports added in prose paragraph or side comment rather than as real §6.1 bullets | REFUTED | — | Read `SPEC.md:928-935`: every new port is a column-0 `- ` list item directly extending the existing 4-bullet block (Grammar / StructuralMapper / EnrichmentHooks / RefResolver). `git diff HEAD~1 HEAD -- SPEC.md` hunk header `@@ -929,6 +929,10 @@` confirms a strict 4-insertion bullet append. No prose-paragraph hiding. |
| 2 | §6.1 cross-ref target validity — planner's audit cited §6.7 lines :1195/:1198/:1223; post-insertion the +4 line drift may break the cross-refs | REFUTED | — | The bullets cross-ref by section number (§6.7, §6.9), not by line. Live `rg` confirms the §6.7 retroactive-pointer prose for `DepManifestParser` is now at `SPEC.md:1199` (was 1195, +4), `StdlibDetector` at `SPEC.md:1202` (was 1198, +4), `TailSymbolFor(id)` at `SPEC.md:1227` (was 1223, +4). All three +4 shifts equal the 4-line insertion at line 932 — clean drift, AC `≥2` / `≥1` thresholds still satisfied. |
| 3 | Bullet style drift — new bullets diverge from the existing 4 in punctuation, capitalization, em-dash form, or sentence-ending mark | REFUTED (NIT logged) | LOW | All 8 bullets follow `` - `Name` — description. `` with em-dash + trailing period. New bullets carry multi-clause `;`-separated descriptions (e.g. `DepManifestParser`: `reads … manifests …; emits Module nodes … (Pass 1 of §6.7 …)`); the existing `EnrichmentHooks` bullet also has multiple sentences, so multi-clause is not a violation. NIT: new bullets are stylistically heavier than the original 4 — readability nit only, not a CE. |
| 4 | IDBuilder zero-pre-history — AC 3 only requires ≥1 match; the IDBuilder cross-ref to §6.9 is one-way (§6.9 does not name IDBuilder back). The semantic claim "implements §6.9 stable-slug-on-first-encounter at the per-language level" is questionable because §6.9 describes document-tier hierarchical IDs (heading-slug-chain), not code-language ID construction with separator conventions | UNKNOWN (planner-authored, not builder bug) | MEDIUM | Read `SPEC.md:1260-1276`: §6.9 format is `<artifact_ref>/<file-path>/<section-slug-chain>/<paragraph-index>` for document-tier Sections + Paragraphs; "stable-slug-on-first-encounter" at line 1270 is a heading-title-rename cache mechanism. The IDBuilder bullet's separator-convention examples (`.` Python, `::` Rust, `/` Go) are code-tier ID construction — a different conceptual surface. The phrase "stable-slug-on-first-encounter at the per-language level" stretches §6.9's mechanism beyond its documented scope. **Routing**: this wording came from `PLAN.md:75` verbatim — planner-authored, builder followed PLAN.md correctly. Orchestrator decides whether to (a) accept the §6.9 forward-cross-ref as planner-intent and defer §6.9 reverse-text to a later droplet, (b) sharpen the bullet to drop the §6.9 claim, or (c) extend §6.9 to cover per-language code-ID stability. Not a CE against the 6/6 AC claim because AC 3 is rg-count-satisfied, but the semantic-strain is a real Unknown. |
| 5 | TailSymbolFor signature drift — existing §6.7 site uses `TailSymbolFor(id)` with parens; the new §6.1 bullet emits bare `TailSymbolFor` without parens. PLAN.md:76 scope-text also uses `TailSymbolFor(id)`. The new bullet drops the parens form, creating an inconsistency between §6.1 and §6.7 | REFUTED (NIT logged) | LOW | `SPEC.md:935` bullet: `` - `TailSymbolFor` — per-language tail-symbol … `` (no parens). `SPEC.md:1227` cross-ref: `` Per-language derivation (`TailSymbolFor(id)`) moves to per-language adapter contract. `` (parens). PLAN.md:76 mandate uses parens form `TailSymbolFor(id)`. The bullet matches AC 4's `rg "TailSymbolFor"` pattern regardless. NIT: stylistic inconsistency between §6.1 and §6.7 — readability nit only. Bullet-readers may interpret the bare `TailSymbolFor` as a different artifact name from `TailSymbolFor(id)`. Not a CE — AC 4 is satisfied. |
| 6 | State toggle integrity — droplet 5b.1 PLAN.md row may still be `in_progress` or `todo` if builder failed step 7 | REFUTED | — | `PLAN.md:71` reads `- **State:** done`. `git diff HEAD~1 HEAD -- workflow/drops/.../PLAN.md`: single-line replacement `todo → done` exactly at the 5b.1 row. State flip clean. |
| 7 | BUILDER_WORKLOG.md completeness — worklog may describe before/after edits without actual quotes | REFUTED | — | Worklog `## Droplet 5b.1 — Round 1` carries (a) ``Before`` fenced block with all 4 existing bullets verbatim, (b) ``After`` fenced block with all 8 bullets (existing + 4 new) verbatim, (c) AC verification table mapping each AC to its rg result + cited line number, (d) mage target run summary with PKG FAIL explanation. Before/after quotes are real, not descriptive paraphrases. |
| 8 | Cross-droplet leak — builder may have accidentally edited content outside §6.1 that 5b.2 needs (e.g., §4.2 code.Block area) | REFUTED | — | `git diff --stat HEAD~1 HEAD`: 3 files touched — `SPEC.md` (+4, -0), `workflow/.../PLAN.md` (+1, -1), `workflow/.../BUILDER_WORKLOG.md` (+54, -8). `git diff HEAD~1 HEAD -- SPEC.md` shows exactly one hunk `@@ -929,6 +929,10 @@` — only §6.1 lines 929-935 touched. §4.2 area (5b.2 scope) untouched. §4.1.1 area (5b.2 scope) untouched. §3.1.3 area (5b.4 scope) untouched. No leak. |
| 9 | Mage flake follow-through — first run had `gopls` PKG FAIL; if re-run still fails OR if the failing test name changes between runs, that's real instability | EXHAUSTED (no recurrence on this run) | — | Re-ran `mage check`: exit 0, coverage 71.6% (above 70.0% floor), no PKG FAIL, no FAIL test names. `[WARNING] Tests passed with skips` is the only non-success line — 6 skipped tests across 31 packages, all listed (`TestTUIVHS_UpdateCoverage`, `TestDefaultHomeConfigTemplate_MatchesLocalConfig`, etc.) are pre-existing intentional skips, not flake. No counterexample produced this run. **NOTE**: builder's first-run flake at `github.com/evanmschultz/hylla/internal/adapters/lsp/gopls (0.00s)` is real but transient — falsification-QA captures one re-run sample showing green, which is not a stable-instability proof. If flake recurs on 5b.2's gate, route then. |
| 10 | AC count integrity — builder claimed 6/6 but may have addressed only 5 while reporting 6 | REFUTED | — | Builder worklog AC table enumerates ACs 1-6 by number with criterion + result columns, all PASS. Cross-checked against `PLAN.md:77-83` (the actual 6-bullet AC list). Each AC has a rg match or read evidence. AC 5 (bullet-style preservation) and AC 6 (re-anchor discipline) — the two non-rg ACs — are both backed by direct file inspection citations. No skipped AC. |

### rg counts (independent verification)

| Pattern | Count | Lines |
|---|---|---|
| `DepManifestParser` | 2 | SPEC.md:932 (new §6.1 bullet); SPEC.md:1199 (§6.7 retroactive-pointer prose) |
| `StdlibDetector` | 2 | SPEC.md:933 (new §6.1 bullet); SPEC.md:1202 (§6.7 retroactive-pointer prose) |
| `IDBuilder` | 1 | SPEC.md:934 (new §6.1 bullet only; §6.9 does not reverse-reference) |
| `TailSymbolFor` | 2 | SPEC.md:935 (new §6.1 bullet, no parens form); SPEC.md:1227 (§6.7 prose, parens form) |

All match builder's worklog claims. AC thresholds (`≥2`, `≥2`, `≥1`, `≥2`) all satisfied.

### Mage check re-run

- Target: `mage check`
- Result: exit 0
- Coverage: 71.6% (above 70.0% floor)
- PKG FAIL: 0
- Skips: 6 (pre-existing intentional skips)
- The builder-reported `gopls` PKG FAIL flake did **not** recur on this run. Instability is one-shot, not stable — does not block 5b.1 close.

### Counterexamples

None CONFIRMED. Two LOW-severity nits logged (attack 3: heavier bullet prose style; attack 5: parens-form drift between §6.1 and §6.7 for `TailSymbolFor`). One MEDIUM-severity Unknown logged (attack 4: §6.9 cross-ref semantic strain; planner-authored wording, not builder bug).

### Unknowns

- **UN-1 (MEDIUM, planner-routed)** — IDBuilder bullet's claim "implements §6.9 stable-slug-on-first-encounter at the per-language level" stretches §6.9's documented mechanism (heading-title-rename cache for document-tier IDs) to cover code-language ID construction. PLAN.md:75 mandated this wording; builder followed PLAN.md correctly. Decision routes to orchestrator: accept as planner-intent, sharpen the bullet, or extend §6.9.
- **UN-2 (LOW)** — `TailSymbolFor` parens-form inconsistency between §6.1 (bare) and §6.7 (parens). Stylistic readability nit. Possible R2 absorb in this droplet, or roll into a later style-sweep.
- **UN-3 (LOW)** — `mage check` flake on `internal/adapters/lsp/gopls` is real but one-shot on this re-run sample. If it recurs on 5b.2's gate, escalate. Not blocking for 5b.1.

### Certificate

- **Premises:** (a) all 4 new port bullets are real §6.1 list items, not prose mentions, (b) each AC threshold satisfied with current line numbers, (c) bullet style matches existing form, (d) no surrounding §6 / §4 / §3 text damaged, (e) PLAN.md state flipped, (f) mage gate green on re-run, (g) no planner-vs-builder content drift.
- **Evidence:** 4 independent `rg` counts (DepManifestParser=2, StdlibDetector=2, IDBuilder=1, TailSymbolFor=2); Read of `SPEC.md:925-944`, `SPEC.md:1190-1234`, `SPEC.md:1260-1276`, `PLAN.md:1-330`, `BUILDER_WORKLOG.md`; `git diff HEAD~1 HEAD -- SPEC.md` + `--stat`; `mage check` exit 0 with coverage 71.6%.
- **Trace / cases:** Attack 1 (bullet vs prose) → bullet confirmed. Attack 2 (line-drift) → cross-refs by section number, immune. Attack 3 (style) → matched form. Attack 4 (IDBuilder §6.9) → planner-text Unknown, not builder CE. Attack 5 (parens) → AC satisfied, NIT logged. Attack 6 (state) → done. Attack 7 (worklog) → quotes verbatim. Attack 8 (leak) → only §6.1 lines touched. Attack 9 (flake) → no recurrence on this run. Attack 10 (count) → all 6 ACs addressed.
- **Conclusion:** PASS. No CONFIRMED counterexamples against the 6/6 AC claim. Builder's work satisfies droplet 5b.1 scope verbatim per PLAN.md. Two LOW nits + one MEDIUM Unknown logged for routing.
- **Unknowns:** UN-1 (IDBuilder/§6.9 semantic strain — planner-authored), UN-2 (TailSymbolFor parens drift — style nit), UN-3 (gopls flake — transient, monitor).

### Hylla Feedback

N/A — droplet touched non-Go files only (SPEC.md + PLAN.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries warranted.

## Droplet 5b.1 — Round 2

- **Verdict:** pass
- **Round:** 2
- **Reviewer:** `go-qa-falsification-agent`
- **Reviewed:** 2026-05-16
- **Claim under attack:** R2 absorption pass landed 3 R1 findings (UN-1 §6.9 stretch removed; NIT-2.3 `TailSymbolFor` parens added; NIT-2.2 prose style sweep on §6.1 IDBuilder + TailSymbolFor bullets). Markdown-only droplet — LLM falsification only, no mage gate. Droplet state remains `done` from R1; PLAN.md untouched in R2; OWNERSHIP_CONTRACT.md untouched in R2.

### Attack table

| # | Attack | Verdict | Severity | Evidence |
|---|---|---|---|---|
| 1 | §6.9 cross-ref residue — R2 dropped the §6.9 ref from IDBuilder, but the prose-style sweep may have accidentally re-introduced §6.9 elsewhere in §6.1 | REFUTED | — | `rg -n "§6\.9" SPEC.md`: 3 matches at lines 660 (different §), 1080 (different §), 1260 (§6.9 own heading). Zero §6.9 hits inside §6.1 (lines 924-941). R2 cleanly removed the IDBuilder stretch claim. |
| 2 | TailSymbolFor signature consistency — R2 added `(id)` to the §6.1 form; verify §6.7 uses the identical signature | REFUTED | — | `SPEC.md:935` (§6.1, R2): `` `TailSymbolFor(id)` ``. `SPEC.md:1227` (§6.7): `` Per-language derivation (`TailSymbolFor(id)`) moves to per-language adapter contract. `` Signatures identical. NIT-2.3 absorbed cleanly. |
| 3 | Prose style over-correction — R2's sweep may have dropped required semantic content while simplifying multi-clause `;`-chains | REFUTED | — | Cross-checked each new bullet against its OWNERSHIP_CONTRACT motivator row: (row 57) DepManifestParser `parses dep manifests; emits Module nodes + declared-version depends_on edges` → §6.1:932 preserves "reads … manifests; emits Module nodes + declared-version `depends_on` edges (Pass 1 of §6.7 …)". (row 58) StdlibDetector `classifies an import path as stdlib vs third-party` → §6.1:933 preserves "classifies an import path as stdlib vs third-party per language; used by Pass 2 of §6.7 …". (row 67) TailSymbolFor `per-language adapter contract … derivation; tail_symbol field for fast token-search` → §6.1:935 preserves "per-language tail-symbol derivation from a node ID; backing implementation for the `tail_symbol` field (§6.7)". (row 72) IDBuilder `Per-language IDBuilder defines BuildID(...) per language` → §6.1:934 preserves the per-language-port contract via "per-language ID construction strategy producing stable IDs for code-language symbols; consumed by structural ingest at §6.7". `BuildID(...)` method-name detail dropped from §6.1 — but that detail was implementation-internal (not in any AC) and the port-contract surface (per-language ID construction) is preserved. Dev-approved option B wording adopted per R1 UN-1 routing. R2 worklog line 79 confirms. No required content lost. |
| 4 | §6.7 cross-ref preservation — each new §6.1 bullet should still cross-ref §6.7 after R2's prose sweep | REFUTED | — | Inspected all 4 new bullets at §6.1 (lines 932-935): DepManifestParser cites "Pass 1 of §6.7 two-pass dep resolution" (line 932); StdlibDetector cites "Pass 2 of §6.7 dep resolution" (line 933); IDBuilder cites "consumed by structural ingest at §6.7" (line 934); TailSymbolFor cites "(§6.7)" (line 935). All 4 cross-refs present + targeting §6.7. |
| 5 | R1 AC count regression — R2 rewrites must preserve R1's 6 ACs (rg-count gates ≥2/≥2/≥1/≥2 + bullet-form + re-anchor) | REFUTED | — | Live rg counts post-R2: `DepManifestParser` = 2 (≥2 ✓; §6.1:932 + §6.7:1199); `StdlibDetector` = 2 (≥2 ✓; §6.1:933 + §6.7:1202); `IDBuilder` = 1 (≥1 ✓; §6.1:934 only — §6.7 does not reverse-reference, consistent with R1); `TailSymbolFor` = 2 (≥2 ✓; §6.1:935 + §6.7:1227). All AC thresholds still met. |
| 6 | Heading-style drift — the prose sweep may have accidentally changed a bullet to a numbered list, sub-header, or different format | REFUTED | — | Read SPEC.md:925-936. All 8 bullets at §6.1 follow `` - `Name[(args)]` — description. `` form. R2 lines 934-935 preserve column-0 `- ` list-item form with backtick name + em-dash + period-terminated single-line description. No format drift. |
| 7 | §6.1 surrounding prose untouched — R2's bullet edits may have accidentally bled into the §6.1 intro paragraph or the LSP-required / Tier-2 emission paragraphs that follow | REFUTED | — | `git diff HEAD~1 HEAD -- SPEC.md` shows a single hunk `@@ -931,8 +931,8 @@` — exactly 2 lines deleted, exactly 2 lines added, both inside the bullet list at lines 934-935. Lines 924-933 (§6.1 heading + intro + first 6 bullets) untouched. Lines 936-941 (Adapters-register sentence + LSP-required paragraph + Tier-2 emission paragraph) untouched. Edit is surgical. |
| 8 | PLAN.md immutability — R2 should NOT have edited PLAN.md (state stays `done`, no AC change) | REFUTED | — | `git diff HEAD~1 HEAD --name-only` returns exactly 2 paths: `SPEC.md` and `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/BUILDER_WORKLOG.md`. PLAN.md not in the diff. State and ACs preserved. |
| 9 | OWNERSHIP_CONTRACT.md immutability — R2 should NOT have edited the contract | REFUTED | — | `git diff HEAD~1 HEAD --name-only` does not include `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md`. Contract preserved (rows 57, 58, 67, 72 intact + read for attack 3 cross-check). |
| 10 | Diff scope leak — files outside SPEC.md + BUILDER_WORKLOG.md in the R2 commit would indicate accidental cross-droplet edits | REFUTED | — | `git diff HEAD~1 HEAD --name-only` returns exactly: `SPEC.md`, `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/BUILDER_WORKLOG.md`. Commit `96b9df7 feat(spec): drop 5b.1 r2 absorbs 3 §6.1 bullet refinements`. Two-file scope clean. No 5b.2 / 5b.3 / 5b.4 territory touched. |

### rg counts (independent verification, post-R2)

| Pattern | Count | Lines | AC threshold |
|---|---|---|---|
| `DepManifestParser` | 2 | SPEC.md:932 (§6.1 bullet); SPEC.md:1199 (§6.7 retroactive-pointer prose) | ≥ 2 ✓ |
| `StdlibDetector` | 2 | SPEC.md:933 (§6.1 bullet); SPEC.md:1202 (§6.7 retroactive-pointer prose) | ≥ 2 ✓ |
| `IDBuilder` | 1 | SPEC.md:934 (§6.1 bullet only; §6.9 no longer cross-referenced) | ≥ 1 ✓ |
| `TailSymbolFor` | 2 | SPEC.md:935 (§6.1 bullet, `(id)` form); SPEC.md:1227 (§6.7 prose, `(id)` form) | ≥ 2 ✓ |
| `§6.9` inside §6.1 (lines 924-941) | 0 | n/a | UN-1 absorb gate: must be 0 ✓ |
| `§6.7` inside R2's 2 edited bullets (lines 934-935) | 2 | line 934 (IDBuilder); line 935 (TailSymbolFor) | A4 ✓ |

### R1 finding absorption status (post-R2)

| R1 Finding | Severity | R2 Action | Verified absorbed? |
|---|---|---|---|
| UN-1 (IDBuilder §6.9 stretch — planner-routed) | MEDIUM | Dropped `; implements §6.9 stable-slug-on-first-encounter at the per-language level` clause; replaced with "consumed by structural ingest at §6.7". Dev option B. | YES — zero §6.9 hits inside §6.1; port-contract surface preserved |
| NIT-2.3 (TailSymbolFor parens drift §6.1 vs §6.7) | LOW | Added `(id)` parens to §6.1 form. | YES — §6.1:935 + §6.7:1227 both `TailSymbolFor(id)` |
| NIT-2.2 (prose style heavier than original 4 bullets) | LOW | Shortened IDBuilder + TailSymbolFor to single declarative phrases. DepManifestParser + StdlibDetector left as-is (already concise per builder judgment). | YES — single declarative form. Note: DepManifestParser + StdlibDetector retain multi-clause `;`-form because the additional clauses (Pass 1 / Pass 2 of §6.7) carry load-bearing semantic content (cross-ref routing) — not a stylistic stretch. R1 attack 3 already noted EnrichmentHooks also uses multi-clause form, so this is within §6.1 convention. |
| UN-3 (gopls flake) | LOW | R2 mage run shows green (worklog line 96). Transient instability did not recur. | YES — pre-existing flake resolved out-of-band |

### Counterexamples

None CONFIRMED. All 10 R2-delta attacks REFUTED with live evidence. No new nits surfaced. No new Unknowns.

### Unknowns

None. R1 carried UN-1 (MEDIUM), UN-2 (LOW), UN-3 (LOW); R2 absorbed UN-1 and UN-2 cleanly; UN-3 resolved out-of-band. R2 introduces zero new Unknowns.

### Certificate

- **Premises:** (a) R2's 2-line SPEC.md delta absorbs 3 R1 findings without regressing any R1 AC, (b) R2 leaves PLAN.md + OWNERSHIP_CONTRACT.md unmodified, (c) R2 scope is exactly SPEC.md + BUILDER_WORKLOG.md, (d) §6.7 cross-refs preserved in all 4 new bullets, (e) bullet-form style preserved, (f) §6.9 cleanly removed from §6.1, (g) `TailSymbolFor(id)` signature matches §6.7, (h) no surrounding §6.1 prose touched, (i) no semantic content from OWNERSHIP_CONTRACT motivator rows lost.
- **Evidence:** `git diff HEAD~1 HEAD --name-only` (2-file scope); `git diff HEAD~1 HEAD -- SPEC.md` (single hunk `@@ -931,8 +931,8 @@`); live `rg` counts for 4 ports + §6.9 + §6.7; Read of SPEC.md:915-964 + 1220-1230; Read of OWNERSHIP_CONTRACT.md:50-79 (rows 57/58/67/72); Read of BUILDER_WORKLOG.md R2 section + BUILDER_QA_FALSIFICATION.md R1 section for routing trail.
- **Trace / cases:** A1 (§6.9 residue) → 0 hits in §6.1, refuted. A2 (signature) → identical `TailSymbolFor(id)` both sites, refuted. A3 (content loss) → all 4 motivator rows' core semantics preserved; `BuildID(...)` token drop is implementation-internal not port-contract, refuted. A4 (§6.7 preservation) → all 4 bullets carry §6.7 cross-refs, refuted. A5 (AC regression) → all 6 R1 ACs satisfied, refuted. A6 (format drift) → all 8 bullets in canonical form, refuted. A7 (surrounding prose) → diff hunk is exactly 2 lines at 934-935, refuted. A8 (PLAN.md) → not in diff, refuted. A9 (OWNERSHIP_CONTRACT) → not in diff, refuted. A10 (scope leak) → diff is exactly 2 files, refuted.
- **Conclusion:** PASS. No CONFIRMED counterexamples against R2's 3-absorption claim. R2 cleanly closes R1's UN-1 + NIT-2.3 + NIT-2.2 without regressing R1's 6 ACs and without touching out-of-scope artifacts.
- **Unknowns:** None new. R1 UN-1 absorbed; R1 UN-2 absorbed; R1 UN-3 resolved out-of-band.

### Hylla Feedback

N/A — R2 touched non-Go files only (SPEC.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries warranted.

## Droplet 5b.2 — Round 1

- **Verdict:** pass
- **Round:** 1
- **Reviewer:** `go-qa-falsification-agent`
- **Reviewed:** 2026-05-16
- **Claim under attack:** Builder added `enrichment_status` as the 6th predicate to §4.1.1 (heading + intro + code block + field-semantics bullet), inserted a NEW §4.2.2 `code.* type family` subsection between §4.2.1 and §4.3 naming `code.Block` + `code.GoBlock` + `code.PythonBlock` + `code.TSBlock`, and removed the `[FUTURE §4.1.1-status]` bracket at §7.1 line 1351 replacing it with `(per §4.1.1)`. All 6 ACs claimed PASS; PLAN.md state flipped `todo → done`; markdown-only droplet so no mage gate.

### Attack table

| # | Attack | Verdict | Severity | Evidence |
|---|---|---|---|---|
| 1 | §4.1.1 5→6 predicate count regression — builder may have replaced an existing predicate instead of appending the 6th, leaving the block at 5 with `enrichment_status` substituted in | REFUTED | — | Read `SPEC.md:476-483`: code block has 6 predicate lines in exact order — `enrichment_algo_provenance` (line 477), `enrichment_algo_version` (478), `enrichment_review_due` (479), `enrichment_last_reviewed_at` (480), `enrichment_review_pass` (481), `enrichment_status` (482). All 5 originals intact; `enrichment_status` appended at the end as the 6th. `git diff HEAD~1 HEAD -- SPEC.md` hunk `@@ -479,6 +479,7 @@` shows single-line insertion at line 482, no deletions. AC 4 satisfied. |
| 2 | `enrichment_status` schema-form mismatch — values are named (`enriched`, `enrichment_ineligible`) which read as enum, but builder used `string @index(hash) .`. Other 5 predicates use varied forms (string/bool/datetime/int). Should it have been a bool or constrained-enum? | REFUTED | — | DGraph v25 has no native enum predicate type — closed-value-sets are modeled as `string @index(hash)` with consumer-side validation. The other string predicates in the block (`enrichment_algo_provenance`, `enrichment_algo_version`) also use `string @index(hash)` for indexed string lookup. The named values `enriched` / `enrichment_ineligible` are documented in the field-semantics bullet at line 494 and in §7.1 at lines 1355-1356; consumers do the value-set validation. PLAN.md:94 row-75 scope explicitly mandates `enrichment_status: string @index(hash) .` form — builder followed planner-named schema. Not a regression. |
| 3 | §4.2.2 placement leak — §4.2.2 was supposed to land between §4.2.1 end + §4.3 start; may have accidentally landed inside §4.2.1 or after §4.3 due to line-drift after 5b.1 | REFUTED | — | Read `SPEC.md:540-565`: §4.2.1 ends at line 546 (`The full 22-entry shape-enum is per POLYGLOT_REQUIREMENTS_FOR_TA.md §4.1. ...`), blank line 547, `#### §4.2.2` heading at line 548, §4.2.2 body lines 548-563, blank line 564, `### §4.3` heading at line 565. Clean sibling insertion at `####` level (§4.2.1 + §4.2.2 are both `####` — peers under `### §4.2`). No `####` nesting bug; §4.2.2 does NOT live inside §4.2.1 nor after §4.3. |
| 4 | §4.2.2 cross-ref to §6.1 IDBuilder — post-5b.1-R2 the §6.1 IDBuilder bullet was sharpened (dropped §6.9 stretch + adopted option B wording). Does §4.2.2's §6.1 cross-ref correctly point at the current §6.1 IDBuilder form? | REFUTED | — | §4.2.2 line 561: "The §6.1 adapter contract (per-language ingestion port) provides the `IDBuilder` port that each extension type's adapter must implement for consistent ID construction across languages." Cross-checked against `SPEC.md:953` (post-5b.1-R2 form): "`IDBuilder` — per-language ID construction strategy producing stable IDs for code-language symbols; consumed by structural ingest at §6.7." Both descriptions converge on "per-language ID construction" — §4.2.2's cross-ref accurately describes the current §6.1 bullet. No drift. |
| 5 | `[FUTURE]` bracket residue beyond `[FUTURE §4.1.1-status]` — `rg "\[FUTURE" SPEC.md` may surface other bracket-markers that 5b.2 should ALSO resolve | REFUTED (out-of-scope) | — | `rg "\[FUTURE" SPEC.md` returns 2 remaining matches: line 721 `[FUTURE §1.1.17]` / `[FUTURE §7]` (§4.14 re-review trigger timing) and line 785 `[FUTURE §1.1.17]` / `[FUTURE §7]` (§4.18-vicinity scheduling + pool sizing). Both reference `§1.1.17` and `§7`, NOT `§4.1.1-status`. They are §1.1.17/§7 anchor-points owned by 5b.5 (row 80 scope: "Add §1.1.17/§7 cross-reference anchors to ... operation paths"), not 5b.2 territory. PLAN.md:94 row-75 scope mandates only `[FUTURE §4.1.1-status]` removal — builder addressed exactly the planner-named bracket. Out-of-scope brackets are 5b.5 obligation, not a 5b.2 leak. |
| 6 | §4.2.1 type-family asymmetry — §4.2.1 header says "doc.* / concept.* / paper.* (stubs)" but does NOT name code.*. With §4.2.2 introducing code.*, the §4.2.1 header reads as if code.* is excluded from "type families" | REFUTED (NIT logged) | LOW | §4.2.1 (line 509) header explicitly enumerates `doc.* / concept.* / paper.* (stubs)`. §4.2.2 (line 548) header is `code.* type family — language-neutral core + per-language extensions` (singular). Structural reading: §4.2.1 is the "Type families" stub-deferral subsection for the 3 deferred-to-DROP_16+ families; §4.2.2 is the IMMEDIATE-DECOMPOSITION subsection for code.* (which has Go-shaped fields TO decompose RIGHT NOW). They are deliberately split because the code.* family carries a different obligation than the stub-deferral families. PLAN.md:93 row-71 scope explicitly allowed "new subsection under §4.2.1" — builder chose sibling-§4.2.2 path. §4.2.1 header doesn't claim exhaustiveness ("(stubs)" qualifier scopes it). NIT-only: a reader scanning §4.2.1 alone won't know code.* is a type family until §4.2.2. Not a CE; not in PLAN row-71 scope to fix. |
| 7 | `code.Block` core predicates vagueness — §4.2.2 names "language-neutral core" but may not commit WHICH predicates move to extension types vs stay core; OWNERSHIP_CONTRACT row 71 names `visibility, build_goos, build_goarch, build_tags, go_version, receiver_type_id` as Go-shaped — does §4.2.2 prose commit these to `code.GoBlock` explicitly? | REFUTED | — | §4.2.2 line 556: "`code.GoBlock` — Go-specific: `visibility`, `build_goos`, `build_goarch`, `build_tags`, `go_version`, `receiver_type_id`." All 6 OWNERSHIP_CONTRACT row 71 Go-shaped predicates are explicitly enumerated under `code.GoBlock`. Core predicates listed at line 552: "`summary`, `docstring`, `tail_symbol`, `node_language`, `parent_id`, `enrichment_*` family (§4.1.1)" + structural edges `code.contains @reverse`, `code.depends_on`, `code.depends_on_package`. Core vs extension split is concrete, not vague. Row 71 obligation: met. |
| 8 | Diff scope leak — `git diff HEAD~1 HEAD --name-only` should be 3 files; any 4th file is leak | REFUTED | — | `git diff HEAD~1 HEAD --name-only`: exactly 3 files — `SPEC.md`, `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/BUILDER_WORKLOG.md`, `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md`. No 4th file. SPEC.md hunks: 3 hunks (`@@ -469,9 +469,9 @@` §4.1.1 heading + intro, `@@ -479,6 +479,7 @@` predicate code block + bullet, `@@ -543,6 +545,23 @@` §4.2.2 insertion + §4.2.1 closing context, `@@ -1329,7 +1348,7 @@` §7.1 bracket replacement). Total `+22 -3` lines. Clean scope. |
| 9 | Cross-droplet territory leak — 5b.2 must not touch §6.1 (5b.1's territory) or other future-droplet sections (§6.2/§6.5 for 5b.3, §3.1.3 for 5b.4, etc.) | REFUTED | — | `git diff HEAD~1 HEAD -- SPEC.md` hunk-headers: `@@ -469,9 ... §4.1.1 ...`, `@@ -479,6 ... predicate block ...`, `@@ -543,6 ... §4.2 area ...`, `@@ -1329,7 ... §7.1 area ...`. §6.1 area (lines 945-958) untouched. §6.2 area (lines 962+) untouched. §6.5 area (lines 1048-1054 vicinity) untouched. §3.1.3 area (lines 246-271 vicinity) untouched. §1.1.7 / §1.1.16 (lines 32 / 41 vicinity) untouched. No cross-droplet leak. |
| 10 | AC count integrity — builder claimed 6/6 ACs PASS in worklog table but may have skipped one while reporting 6 | REFUTED (with one cosmetic correction) | LOW | Builder worklog AC table at BUILDER_WORKLOG.md:188-194 enumerates ACs 1-6 by number. Cross-checked against PLAN.md:96-101 (the actual 6-bullet AC list). AC 1 (`rg "code\.GoBlock" SPEC.md` ≥1): satisfied at SPEC:556 = 1+ match. AC 2 (`rg "enrichment_status" SPEC.md` ≥2): satisfied at SPEC:482 + SPEC:494 (line 494 has 2 occurrences within one line) = 2+ matches. **Cosmetic correction**: builder's AC 2 result text claims "(per §4.1.1) anchor in §7.1" as a third match — that's incorrect because `(per §4.1.1)` is the anchor string, not `enrichment_status` itself; literal AC threshold still met by the 2 §4.1.1 matches. AC 3 (`rg "\[FUTURE §4\.1\.1-status\]"` = 0): satisfied — 0 matches confirmed. AC 4 (6 predicates): satisfied at SPEC:477-482. AC 5 (code.GoBlock + code.PythonBlock + code.TSBlock named): satisfied at SPEC:556-558. AC 6 (re-anchor discipline): builder worklog shows "Read lines 455-544 before any Edit; §7.1 bracket re-found by Read at offset 1340 after prior edits shifted line numbers" — concrete re-anchor evidence. No skipped AC. |
| 11 (bonus) | `enrichment_status` literal absent from §7.1 — AC 2 text says "≥2 matches: the §4.1.1 predicate definition + the §7.1 anchor reference", but §7.1 line 1351 uses prose `enrichment status enriched` (space-separated, not the literal predicate name) so `rg "enrichment_status"` finds no §7.1 hit | REFUTED (NIT-on-AC-text only) | LOW | Re-reading PLAN.md:97 AC 2 text: "≥2 matches: the §4.1.1 predicate definition + the §7.1 anchor reference (after bracket removal)". The literal `rg` threshold is "≥2 matches" and the planner's parenthetical describes intent ("§4.1.1 predicate definition + §7.1 anchor reference"). Actual §7.1 line 1351 reads "...status `enriched` or status `enrichment_ineligible` (per §4.1.1)" — the anchor is `(per §4.1.1)`, NOT the predicate name `enrichment_status` repeated. The §7.1 reference is structural (anchor-back-to-§4.1.1) not literal-string-match. The AC text's parenthetical was loose; the literal AC ("≥2 matches") is met by the 2 §4.1.1 occurrences. This is a planner-intent-vs-AC-text drift, not a builder bug. NIT only. |

### rg counts (independent verification)

| Pattern | Count | Lines |
|---|---|---|
| `code\.GoBlock` | 1 | SPEC:556 |
| `code\.PythonBlock` | 1 | SPEC:557 |
| `code\.TSBlock` | 1 | SPEC:558 |
| `enrichment_status` (line-matches) | 2 | SPEC:482, SPEC:494 |
| `\[FUTURE §4\.1\.1-status\]` | 0 | — |
| `\[FUTURE` (remaining) | 2 | SPEC:721, SPEC:785 (both `§1.1.17`/`§7` anchors — 5b.5 scope, not 5b.2) |
| `IDBuilder` | 2 | SPEC:561 (§4.2.2 cross-ref), SPEC:953 (§6.1 bullet from 5b.1-R2) |

### Diff scope verification

- `git diff HEAD~1 HEAD --name-only`: 3 files — `SPEC.md`, `BUILDER_WORKLOG.md`, `PLAN.md`. No 4th file.
- `git diff HEAD~1 HEAD -- SPEC.md`: `+22 -3` across 4 hunks (§4.1.1 heading, §4.1.1 predicate-block + bullet, §4.2.2 insertion, §7.1 bracket).
- §6.1, §6.2, §6.5, §3.1.3, §1.1.7, §1.1.16 areas untouched. No cross-droplet territory leak.

### State toggle verification

- `PLAN.md:92` reads `- **State:** done` for droplet 5b.2 row.
- `git diff HEAD~1 HEAD -- workflow/.../PLAN.md`: single-line replacement on the 5b.2 row, `todo → done` (or `in_progress → done` per builder's two-step flip). State flip clean.

### Closing certificate

- **Premises:** Builder claim is 6/6 ACs PASS on droplet 5b.2 R1 (markdown-only droplet, no mage gate). 5 edit sites: §4.1.1 heading 5→6, intro text 5→6, predicate code block append, field-semantics bullet append, §4.2.2 new subsection (lines 548-563), §7.1 bracket-resolution (line 1351).
- **Evidence:** Direct Read of `SPEC.md:465-575` + `SPEC.md:1340-1360`; `git diff HEAD~1 HEAD --name-only` (3 files); `git diff HEAD~1 HEAD -- SPEC.md` (4 hunks, +22 -3); `rg "\[FUTURE" SPEC.md` (2 remaining, both §1.1.17/§7 = 5b.5 scope); `rg "code\.GoBlock|code\.PythonBlock|code\.TSBlock" SPEC.md` (3 matches all in §4.2.2); BUILDER_WORKLOG.md `## Droplet 5b.2 — Round 1` section with AC table. Cross-ref to §6.1 IDBuilder at SPEC:953 verified post-5b.1-R2 form.
- **Trace / cases:** A1 (5→6 count) → all 5 originals intact + 6th appended, refuted. A2 (schema form) → `string @index(hash)` matches DGraph v25 enum-modeling pattern + planner-named, refuted. A3 (§4.2.2 placement) → clean `#### §4.2.2` sibling under `### §4.2`, between §4.2.1 (line 509) end and §4.3 (line 565) start, refuted. A4 (§6.1 cross-ref drift) → §4.2.2 line 561 cross-ref converges with §6.1 SPEC:953 post-5b.1-R2 wording, refuted. A5 (`[FUTURE]` residue) → 2 remaining matches are §1.1.17/§7 anchors = 5b.5 scope, refuted. A6 (§4.2.1 asymmetry) → §4.2.1 header carries "(stubs)" qualifier scoping it; §4.2.2 sibling-split is deliberate (decomp obligation vs stub deferral), NIT only. A7 (core/extension vagueness) → all 6 OWNERSHIP_CONTRACT row 71 Go-shaped predicates explicitly enumerated under `code.GoBlock`, refuted. A8 (diff scope) → 3 files exactly, refuted. A9 (cross-droplet leak) → §6.1/§6.2/§6.5/§3.1.3/§1.1.7/§1.1.16 untouched, refuted. A10 (AC count) → 6 ACs cross-checked PASS, NIT on builder's AC 2 result-text wording (claimed `(per §4.1.1)` as a third `enrichment_status` match; cosmetic-only, literal AC threshold met). A11 (`enrichment_status` literal absent from §7.1) → planner-intent-vs-AC-text loose drift, literal AC ≥2 satisfied by §4.1.1 occurrences, NIT only.
- **Conclusion:** PASS. No CONFIRMED counterexamples against builder's 6/6 AC claim. 2 LOW NITs logged (A6 §4.2.1 header asymmetry — out-of-scope to fix in 5b.2; A10/A11 builder worklog AC 2 result-text described `(per §4.1.1)` as a third `enrichment_status` match — cosmetic worklog inaccuracy, literal AC threshold still met). All planner-named obligations (OWNERSHIP_CONTRACT row 71 `code.Block` decomposition + row 75 `enrichment_status` predicate + §7.1 bracket-resolution) cleanly discharged.
- **Unknowns:** None. All attacks landed concrete file:line evidence.

### Hylla Feedback

N/A — task touched non-Go files only (SPEC.md + BUILDER_WORKLOG.md + PLAN.md are markdown). Hylla is Go-only today; no Hylla queries warranted for this markdown-only droplet.

## Droplet 5b.2 — Round 2

- **Verdict:** pass
- **Round:** 2
- **Reviewer:** `go-qa-falsification-agent`
- **Reviewed:** 2026-05-16
- **Claim under attack:** R2 absorption pass landed 2 R1 LOW findings (NIT-1 = R1 A6 §4.2.1 type-family asymmetry — add `code.*` pointer-bullet; NIT-2 = R1 A10/A11 worklog AC 2 cosmetic correction — `(per §4.1.1)` is anchor, not `enrichment_status` token match). Markdown-only droplet — LLM falsification only, no mage gate. Droplet state remains `done` from R1; PLAN.md untouched in R2.

### Attack table

| # | Attack | Verdict | Severity | Evidence |
|---|---|---|---|---|
| 1 | YAGNI scope leak — new §4.2.1 `code.*` bullet may slip in concrete predicates (visibility / build_goos / etc.) beyond pointer-only scope | REFUTED | — | Read `SPEC.md:546`: new bullet text is `**code.* type family** — language-neutral core (code.Block) + per-language extensions per §4.2.2. Concrete predicates per language land in adapter drops (DROP_16+).` Names ONLY (a) the anchor type `code.Block`, (b) the §4.2.2 forward-pointer, (c) the DROP_16+ adapter-drop deferral. Zero predicate-level commitments: no `visibility`, `build_goos`, `build_goorch`, `build_tags`, `go_version`, `receiver_type_id`, or any other concrete predicate name leaked into the §4.2.1 bullet. Pointer-only discipline held. |
| 2 | §4.2.1 bullet form drift — new code.* entry diverges from existing `doc.*` / `concept.*` / `paper.*` pattern (header line + colon + blank + bullets per concrete type) | REFUTED (NIT logged) | LOW | Existing pattern at SPEC.md:518 / SPEC.md:537 / SPEC.md:541: `**X.* type family:**` (trailing colon header) + blank line + `- **X.Y** — description.` bullets per concrete type. New entry at SPEC.md:546 uses a DIFFERENT single-line form: `**code.* type family** — language-neutral core (code.Block) + per-language extensions per §4.2.2. Concrete predicates per language land in adapter drops (DROP_16+).` — no trailing colon, no bullet enumeration, single inline pointer. Form-drift IS real but DELIBERATE per R2 builder rationale at BUILDER_WORKLOG.md:235 ("pointer-bullet closes the enumeration gap without inlining concrete predicates (adapter-drop scope per YAGNI)"). The other 3 families enumerate concrete types because their concrete types ARE in §4.2.1; code.* defers all concrete types to §4.2.2 + adapter drops so enumeration would itself be a YAGNI violation. Form-drift is the correct trade-off for the pointer-only constraint. NIT-only: a style sweep could later reconcile by making the other 3 families' bullets match the new pointer form, or by giving code.* a `**code.* type family:**` header (with empty body + §4.2.2 pointer). Not a CE; cosmetic. |
| 3 | §4.2.2 forward-pointer consistency — new bullet's "per §4.2.2" must match actual heading section number, not §4.2.1.1 or §4.X | REFUTED | — | Read `SPEC.md:550`: heading is `#### §4.2.2 code.* type family — language-neutral core + per-language extensions`. Section number `§4.2.2` matches the pointer in the new bullet exactly. No drift. |
| 4 | DROP_16+ adapter forward-pointer accuracy — root PLAN.md may not have DROP_16; if the 33-drop roadmap names a different drop ID for adapter delivery, the cite is wrong | REFUTED (pre-existing SPEC.md tension surfaced, NOT R2-introduced) | — | Two distinct DROP_16 numbering schemes in play: (a) `POLYGLOT_GDD_DESIGN_NOTES.md:732` 33-drop roadmap defines `DROP_16 — Go language adapter`, (b) `SPEC.md:1691` §11.10 16-drop internal roadmap defines `DROP_16: hosted API + cloud-auth`. The new R2 bullet's "adapter drops (DROP_16+)" uses the POLYGLOT 33-drop convention. Critically: **R2 inherits existing SPEC.md usage** — pre-R2 SPEC.md already says "adapter drops (DROP_16+)" at lines 511, 559, 560, 563 (all from R1 droplet 5b.2 + earlier work). R2's new bullet is *consistent with prior SPEC.md convention*, not a new claim. Pre-existing SPEC-internal ambiguity (SPEC §11.10 16-drop vs POLYGLOT 33-drop) is surfaced as an informational Unknown for routing to REFINEMENTS.md but is NOT a fresh R2 counterexample. |
| 5 | Worklog correction integrity — R2's `[R2 correction]` annotation may muddy the §4.1.1 `enrichment_status` token rg matches vs §7.1 `(per §4.1.1)` anchor distinction | REFUTED (very-LOW residual ambiguity logged) | LOW | Read `BUILDER_WORKLOG.md:240-246` (R2-corrected AC 2 row). The corrected text correctly distinguishes: "≥2 `enrichment_status` token matches: predicate line in §4.1.1 code block + field-semantics bullet (×2 in bullet). §7.1 carries `(per §4.1.1)` as a cross-ref anchor pointer to the predicate definition — this is NOT a `enrichment_status` token match but confirms the round-trip." The distinction (token-match vs cross-ref anchor) lands clearly. **Residual ambiguity**: the bracketed `[R2 correction: ...]` says "the AC threshold ≥2 is satisfied by the 2 actual §4.1.1 occurrences" — but the same row enumerated `1 predicate-line + 2-in-bullet = 3` token occurrences. The "2 actual occurrences" reads as "2 line-matches" (default rg) which is consistent with the AC threshold check, but the prose juxtaposition is loose. Very-LOW NIT: phrasing inconsistency in a correction-annotation. Not blocking; not worth re-rounding. |
| 6 | R1 AC 2 threshold preservation — after R2 correction, rg `enrichment_status` SPEC.md must still meet ≥2 threshold | REFUTED | — | Manual Read verification of SPEC.md `enrichment_status` occurrences: SPEC.md:482 (predicate definition line in §4.1.1 code block) — 1 token. SPEC.md:494 (field-semantics bullet) — 2 tokens within one line ("`enrichment_status` — string lifecycle status..." + "...ALL dep-set members carry `enrichment_status` of..."). Default `rg` counts line-matches: 2 lines = ≥2 ✓. `rg --count-matches` counts token-matches: 3 instances = ≥2 ✓. AC threshold preserved under both interpretation conventions. |
| 7 | No SPEC.md damage outside §4.2.1 — R2 diff should show 1 hunk in §4.2.1 area only | REFUTED | — | `git show 0495c32 -- SPEC.md` returns exactly 1 hunk: `@@ -543,6 +543,8 @@` adding 2 lines (the new pointer-bullet + 1 surrounding blank line) immediately after the `paper.Reference` bullet at line 544. No other SPEC.md changes. §4.1.1 / §4.2.2 / §6.1 / §7.1 / §11.10 areas untouched. Pre-existing line-drift inside §4.2.2 from `code.GoBlock` SPEC:556 → SPEC:558 is the natural +2 shift from the new insertion; existing cross-refs (R1's rg counts at 556/557/558) remain satisfied by `rg` regardless of exact line numbers. Surgical edit. |
| 8 | PLAN.md immutability — droplet 5b.2 state must stay `done`; no AC re-tagging | REFUTED | — | `git show 0495c32 -- workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md` returns empty (no diff). PLAN.md not in R2 commit (commit-stat: `SPEC.md` + `BUILDER_WORKLOG.md` only). Droplet 5b.2 row state preserved from R1. ACs preserved. |

### Independent verification

| Check | Result |
|---|---|
| `git show 0495c32 --stat` file count | 2 (SPEC.md, BUILDER_WORKLOG.md) — matches R2 builder scope claim |
| SPEC.md diff hunks | 1 hunk at `@@ -543,6 +543,8 @@`, +2 lines |
| `code.*` predicate leakage in §4.2.1 | 0 — new bullet names only `code.Block` (anchor type) and `§4.2.2`/`DROP_16+` pointers |
| `§4.2.2` heading match | SPEC.md:550 — exact section number match for the new pointer |
| `enrichment_status` line-matches | 2 (SPEC.md:482 + SPEC.md:494) — ≥2 AC threshold satisfied |
| PLAN.md changes | 0 |
| BUILDER_WORKLOG.md changes | R2 section appended + R1 AC 2 row inline-corrected per absorption-2 scope |
| Cross-droplet leak (§3.x / §6.x / §7.x) | 0 — no edits outside §4.2.1 area |

### Counterexamples

None CONFIRMED. Two LOW NITs logged (Attack 2: §4.2.1 bullet form drift — deliberate-by-design pointer-only form; Attack 5: residual phrasing ambiguity in `[R2 correction]` bracket — "2 actual occurrences" reads loose given the 3-token enumeration in the same row). Both NITs are sub-blocking cosmetic.

### Unknowns

- **UN-R2-1 (INFORMATIONAL, pre-existing, NOT R2-introduced)** — SPEC.md carries two distinct DROP_16 numbering schemes: SPEC.md §11.10 internal roadmap names DROP_16 = "hosted API + cloud-auth" (SPEC.md:1691); POLYGLOT_GDD_DESIGN_NOTES.md 33-drop roadmap names DROP_16 = "Go language adapter" (POLYGLOT_GDD_DESIGN_NOTES.md:732). All SPEC.md "adapter drops (DROP_16+)" cites (lines 511, 546, 559, 560, 563) use the POLYGLOT 33-drop convention. The internal §11.10 roadmap collision predates 5b.2 R1, predates 5b.2 R2; R2 inherits the existing convention. Route: surface in REFINEMENTS.md for post-MVP SPEC harmonization (either renumber §11.10 to disambiguate, or add a "(per POLYGLOT 33-drop roadmap)" clarifier to the §4.2.x cites). NOT blocking for 5b.2 R2.

### Certificate

- **Premises:** (a) R2's 2-line SPEC.md delta absorbs R1's 2 LOW NITs (A6 §4.2.1 type-family asymmetry, A10/A11 worklog AC 2 cosmetic correction) without regressing any R1 AC, (b) R2 §4.2.1 code.* bullet stays pointer-only (no predicate-level commitments), (c) §4.2.2 forward-pointer matches actual section heading, (d) `enrichment_status` AC threshold preserved post-correction, (e) PLAN.md untouched, (f) R2 commit scope = exactly SPEC.md + BUILDER_WORKLOG.md, (g) no cross-droplet leak.
- **Evidence:** `git show 0495c32 --stat` (2-file scope); `git show 0495c32 -- SPEC.md` (1 hunk, +2 lines at line 543-546); Read of `SPEC.md:540-565` (new bullet at 546 + §4.2.2 heading at 550); Read of `SPEC.md:472-498` (§4.1.1 `enrichment_status` site verification — 2 line-matches / 3 token-matches); Read of `BUILDER_WORKLOG.md:206-257` (R2 section with both absorption rationales); Read of `BUILDER_WORKLOG.md:240-246` (R2-corrected AC 2 row); Read of `BUILDER_QA_FALSIFICATION.md:133-191` (R1 5b.2 context for NIT mapping); Read of `PLAN.md:34-43` (root drop tree DROP_1-5 verification); Read of `POLYGLOT_GDD_DESIGN_NOTES.md:732` + `SPEC.md:1691` (DROP_16 collision surfacing).
- **Trace / cases:** A1 (YAGNI scope leak) → new bullet names only anchor type + pointers, no predicates, refuted. A2 (bullet form drift) → form-drift real but deliberate per pointer-only constraint, NIT only. A3 (§4.2.2 pointer) → SPEC.md:550 heading matches `§4.2.2`, refuted. A4 (DROP_16+ accuracy) → pre-existing SPEC.md convention from earlier work, R2 inherits; SPEC §11.10 vs POLYGLOT 33-drop collision is informational pre-existing issue, refuted as a fresh R2 CE. A5 (correction integrity) → token-match vs anchor distinction lands clearly, residual phrasing loose but AC-safe, NIT only. A6 (AC threshold) → 2 line-matches OR 3 token-matches both ≥2, refuted. A7 (no SPEC damage outside §4.2.1) → 1 hunk at line 543 exactly, refuted. A8 (PLAN.md immutability) → PLAN.md not in R2 commit, state preserved, refuted.
- **Conclusion:** PASS. No CONFIRMED counterexamples against R2's 2-absorption claim. 2 LOW NITs logged (A2 deliberate-pointer-form bullet drift; A5 cosmetic phrasing in `[R2 correction]` bracket). 1 informational Unknown surfaced (UN-R2-1 SPEC.md DROP_16 collision — pre-existing, route to REFINEMENTS.md, NOT blocking).
- **Unknowns:** UN-R2-1 (SPEC.md DROP_16 collision — pre-existing, informational, route to REFINEMENTS.md).

### Hylla Feedback

N/A — R2 touched non-Go files only (SPEC.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries warranted for this markdown-only absorption pass.

## Droplet 5b.2 — Round 3

- **Verdict:** fail
- **Round:** 3
- **Reviewer:** `go-qa-falsification-agent`
- **Reviewed:** 2026-05-16
- **Claim under attack:** R3 absorbs NIT-1 (LOW, §4.2.1 code.* form asymmetry) via 3 SPEC.md edits — heading (line 509), intro (line 511), code.* entry expanded from pointer-only to stub enumeration (lines 546-553). R3 surfaced an OPEN Unknown about line 513's universal-predicate-set claim still naming only 3 families. Droplet state remains `done` from R1.

### Attack table

| # | Attack | Verdict | Severity | Evidence |
|---|---|---|---|---|
| 1 | **LOAD-BEARING** — SPEC.md:513 universal-predicate-set asymmetry. R3 added `code.*` to heading + intro + stub enumeration. Line 513 still says *"All `doc.*` / `concept.*` / `paper.*` types share the universal predicate set from §4.1 + §4.1.1 + §4.2 (including `enrichment_*` family and `node_language`)."* — listing only 3 families. After R3, §4.2.1 heading enumerates 4 families but line 513 commits the universal-predicate-set claim to only 3. Same NIT class as NIT-1 (form asymmetry between `code.*` and the other 3 families within §4.2.1), residual 4th surface R3 missed. | **CONFIRMED** | **LOW (cosmetic, same class as NIT-1)** | **Determination: code.* DOES share the universal predicate set.** Evidence: (a) §4.1.1 line 474 uses universal scope: *"Every enriched graph node carries six sibling top-level scalar predicates for enrichment provenance..."* — not restricted to doc/concept/paper. (b) §4.2.2 line 561 explicitly states `code.Block` carries *"`node_language`, `parent_id`, `enrichment_*` family (§4.1.1)"* — confirming code.* nodes structurally carry the universal set. (c) §4.2 line 515 defines `node_language` as *"language identifier carried by every node"* — universal. The "universal predicate set" referenced by line 513 = §4.1 base + §4.1.1 enrichment family + §4.2's `node_language`; all three apply structurally to code.* per §4.2.2:561. Line 513's three-family enumeration is now internally inconsistent with R3's new heading + intro + stub-enumeration commitments. **UNMITIGATED** — R3 did not touch line 513. Recommend R4 absorption: change line 513 to *"All `doc.*` / `concept.*` / `paper.*` / `code.*` types share the universal predicate set from §4.1 + §4.1.1 + §4.2 (including `enrichment_*` family and `node_language`)."* — one-line edit. |
| 2 | R3 edit form integrity — heading should list 4 families; intro should be reframed without contradiction; 4 sub-bullets should be TYPE-NAME stubs only (no concrete predicates leaked); §4.2.2 forward-pointer + DROP_16+ deferral should be preserved | REFUTED | — | Read SPEC.md:509-553: (a) heading line 509: `#### §4.2.1 Type families — doc.* / concept.* / paper.* / code.* (stubs)` — 4 families enumerated. (b) intro line 511: *"Hylla's polyglot graph defines four type-family namespaces. Per-type concrete predicate enumeration is deferred to per-format adapter drops (DROP_16+); these stubs commit the namespace."* — "beyond code nodes" removed, count = 4. (c) sub-bullets lines 548-551: `code.Block`, `code.GoBlock`, `code.PythonBlock`, `code.TSBlock` — all TYPE-NAME-only descriptors; no `visibility: string` / `build_goos: string` / etc. leaked. (d) §4.2.2 forward-pointer preserved twice: header line 546 *"per §4.2.2"* + deferral line 553 *"per §4.2.2"*. (e) DROP_16+ deferral preserved line 553. All 5 form checks PASS. |
| 3 | Sub-bullet style match — compare new `code.*` sub-bullets to existing `doc.*` / `concept.*` / `paper.*` sub-bullets for bullet form, em-dash style, sentence-ending punctuation | REFUTED | — | Read SPEC.md:517-553. All families use `` - **`Family.Type`** — description. `` em-dash + trailing-period form. Examples: `doc.Doc`: `- **`doc.Doc`** — root container for a document...`; `concept.Concept`: `- **`concept.Concept`** — extracted concept node. Carries...`; `paper.Paper`: `- **`paper.Paper`** — academic paper container.`; `code.Block`: `- **`code.Block`** — language-neutral core block container (function, struct, method, class, etc.).`. Form matches across all 4 families. Header descriptor pattern has minor pre-existing variation (`doc.*` and `code.*` carry parenthetical descriptors like *"(structural document nodes)"* / *"(structural code nodes; ...)"*; `concept.*` and `paper.*` carry none) — this asymmetry pre-existed R3 and is acceptable; `code.*`'s pattern matches `doc.*`. PASS. |
| 4 | Diff scope — `git diff HEAD~1 HEAD --name-only` should be exactly 2 files (SPEC.md + BUILDER_WORKLOG.md). Any other file is a leak. | REFUTED | — | `git diff HEAD~1 HEAD --name-only` returns exactly `SPEC.md` and `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/BUILDER_WORKLOG.md`. 2 files. Diff stat: SPEC.md +10/-3 (heading replace + intro reframe + 8-line stub block replacing 1-line pointer); BUILDER_WORKLOG.md append-only (R3 section). No leak. |
| 5 | No regression on R1+R2 absorbed content — R1 ACs still hold; R2 §4.2.2 unchanged; R2 worklog correction stays | REFUTED | — | (a) R1 AC1 (`rg "code\.GoBlock" SPEC.md` ≥1): now 2 matches (§4.2.1:549 from R3 + §4.2.2:565 from R1) — improved, threshold still met. (b) R1 AC2 (`rg "enrichment_status" SPEC.md` ≥2): 2 line-matches preserved. (c) R1 AC3 (`rg "\[FUTURE §4\.1\.1-status\]" SPEC.md` =0): 0 matches preserved. (d) R2 §4.2.2 (SPEC.md:557-572): unchanged — R3 touched only §4.2.1. (e) R2 worklog correction (BUILDER_WORKLOG.md:190 + 246): intact, both still carry the canonical "2 line-matches" wording + `[Worklog corrections 2026-05-16]` annotation. No regression. |
| 6 | §4.2.1 outro consistency — line 555 closing prose gives 2 examples (`paper.Paper.doi`, `doc.Section.heading_level`). Does it also need a `code.GoBlock.<predicate>` example to maintain 4-family parallelism? | REFUTED (mild gap noted) | — | Read SPEC.md:555: *"The full 22-entry shape-enum is per `POLYGLOT_REQUIREMENTS_FOR_TA.md` §4.1. Concrete predicate sets per type (e.g. `paper.Paper.doi: string @index(hash)`, `doc.Section.heading_level: int`) land in per-format adapter drops."* — uses *"e.g."* (= "for example," non-exhaustive). Logically defensible: an illustrative list doesn't require one example per family. Style consistency NIT-class worth noting (adding `code.GoBlock.visibility: string @index(hash)` as a 3rd example would mirror the 4-family commitment in the heading), but not a strict CE because *"e.g."* softens to "for example" not "exhaustive enumeration." Distinct from attack #1 (line 513 uses universal-quantifier *"All ... share"* with no *"e.g."* softener). |
| 7 | NIT-2 cosmetic stability — R2 BUILDER_WORKLOG.md worklog correction text at line 190 (R1 AC 2 row) + line 246 (R2 example block) should remain consistent post-R3 | REFUTED | — | Read BUILDER_WORKLOG.md:190 + 246: (a) line 190 R1 AC 2 row preserves *"PASS — `rg "enrichment_status" SPEC.md` returns 2 line-matches ... [Worklog corrections 2026-05-16: ...]"* canonical text. (b) line 246 R2 example block preserves the same canonical text in the `**After**` quoted code block. R3 only appended `## Droplet 5b.2 — Round 3` section after the R2 section; no R1/R2 content modified. PASS. |

### Open-Unknown resolution

**R3 builder surfaced**: *"Open Unknown: does line 513's universal-predicate-set claim still listing only 3 families create internal inconsistency with the new 4-family heading and intro?"*

**Falsification-QA determination**: **YES, INTERNAL INCONSISTENCY CONFIRMED.** Evidence chain:

1. SPEC.md:474 (§4.1.1): *"Every enriched graph node carries six sibling top-level scalar predicates..."* — universal quantifier over enriched nodes, not restricted by family.
2. SPEC.md:515 (§4.2.1): *"`node_language: string @index(hash) .` — language identifier carried by every node..."* — universal quantifier over all nodes.
3. SPEC.md:561 (§4.2.2): *"Language-neutral core (`code.Block`): Predicates universal to all code-corpus nodes regardless of language — `summary`, `docstring`, `tail_symbol`, `node_language`, `parent_id`, `enrichment_*` family (§4.1.1)..."* — explicit confirmation that `code.Block` carries the universal predicate-set members named in line 513.
4. SPEC.md:513 (§4.2.1): *"All `doc.*` / `concept.*` / `paper.*` types share the universal predicate set from §4.1 + §4.1.1 + §4.2 (including `enrichment_*` family and `node_language`)."* — exhaustive 3-family enumeration.

Lines (1) + (2) + (3) prove `code.*` shares the universal predicate set structurally. Line (4) commits the universal-predicate-set claim to only 3 families. Reader of §4.2.1 alone sees the heading commit 4 families, the intro commit 4 namespaces, the stub-enumeration commit 4 family blocks, BUT the universal-predicate-set claim commit only 3 — same form asymmetry NIT class that drove R3, residual 4th surface within §4.2.1 that R3 missed.

**Recommendation**: R4 absorption pass, one targeted edit to line 513:

```
All `doc.*` / `concept.*` / `paper.*` / `code.*` types share the universal predicate set from §4.1 + §4.1.1 + §4.2 (including `enrichment_*` family and `node_language`).
```

(Cross-reference for orchestrator: this surface was open at R3 close; R3 builder explicitly flagged it. R4 = single-line `code.*` insertion at line 513. No other §4.2.1 surface left.)

### Mild surface gap (not CE, log only)

**§4.2.1 outro (line 555) example list**: gives `paper.Paper.doi` and `doc.Section.heading_level` as examples but omits `code.GoBlock.<predicate>`. The *"e.g."* softens this from strict CE to style-NIT — illustrative example lists don't require one-per-family coverage. If R4 absorbs the line 513 fix, the orchestrator may want to also extend line 555's example list with a `code.GoBlock.visibility: string` entry for 4-family parallelism within the same R4 commit. NOT blocking.

### Certificate

- **Premises:** (a) R3's 3 SPEC.md edits absorb NIT-1 (LOW, §4.2.1 code.* form asymmetry) at heading + intro + stub enumeration surfaces, (b) no R1/R2 regression, (c) commit scope = 2 files (SPEC.md + BUILDER_WORKLOG.md), (d) PLAN.md untouched, (e) §4.2.2 + DROP_16+ deferrals preserved, (f) open Unknown about line 513 universal-predicate-set claim must be resolved by evidence from §4.1 + §4.1.1 + §4.2 + §4.2.2.
- **Evidence:** `git log --oneline -10` (R3 commit 6f84516 head); `git diff HEAD~1 HEAD --name-only` (2 files); `git diff HEAD~1 HEAD -- SPEC.md` (+10/-3, §4.2.1 changes only); Read SPEC.md:490-575 (full §4.1.1 + §4.2 + §4.2.1 + §4.2.2 + outro context); Read BUILDER_WORKLOG.md:175-334 (R1/R2/R3 sections + R2 worklog corrections); `rg -c` counts for `code.GoBlock` (2), `enrichment_status` (2), `[FUTURE §4.1.1-status]` (0) — all R1 ACs preserved.
- **Trace / cases:** 7 attacks attempted. Attack 1 (line 513 asymmetry, load-bearing) → CONFIRMED unmitigated counterexample, severity LOW, same class as NIT-1; code.* DOES share the universal predicate set per §4.2.2:561 + §4.1.1:474 + §4.2:515 evidence chain. Attack 2 (R3 edit form integrity) → REFUTED, all 5 form checks pass. Attack 3 (sub-bullet style match) → REFUTED, em-dash + period form matches; minor pre-existing parenthetical-descriptor variance acceptable. Attack 4 (diff scope) → REFUTED, exactly 2 files. Attack 5 (R1/R2 regression) → REFUTED, all prior ACs hold; R1 AC1 improved to 2 matches. Attack 6 (line 555 outro consistency) → REFUTED as strict CE due to *"e.g."* softener, mild style-NIT only. Attack 7 (NIT-2 cosmetic stability) → REFUTED, BUILDER_WORKLOG.md:190 + 246 intact.
- **Conclusion:** **FAIL** — 1 CONFIRMED unmitigated counterexample (attack #1, line 513 three-family enumeration vs four-family commitment elsewhere in §4.2.1). Severity LOW (same NIT-1 class). Recommend R4 absorption pass with single-line edit to line 513. Optionally extend line 555 outro example list within same R4 commit for 4-family parallelism (NOT blocking).
- **Unknowns:** None new. R3 builder's explicit OPEN Unknown about line 513 is RESOLVED affirmatively in attack #1 above — code.* shares the universal predicate set; line 513 needs the 4th family.

### Hylla Feedback

N/A — R3 review touched non-Go files only (SPEC.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries warranted for this markdown-only absorption pass review.

## Droplet 5b.2 — Round 4

- **Reviewer:** `go-qa-falsification-agent` (build-QA falsification absorption review)
- **Started:** 2026-05-16
- **Role:** Attack R4's 2 same-NIT-1-class absorption edits (line 513 universal-predicate-set 4-family completion + line 555 outro example 4-family parallelism). CRITICAL: exhaustive §4.2.1 scan for any REMAINING form-asymmetry surface — the R1→R3→R4 stale-pointer cycle precedent demands the 5th-surface hunt be load-bearing, not perfunctory.
- **Files inspected:** `SPEC.md` §4.1.1 + §4.2 + §4.2.1 + §4.2.2 (lines 472-570 full read); `BUILDER_WORKLOG.md` lines 336-389 (R4 section); `BUILDER_QA_PROOF.md` + `BUILDER_QA_FALSIFICATION.md` R1+R2+R3 history (lines 1-301 reviewed for context); `git diff dfcbb26~1..dfcbb26 -- SPEC.md` (R4 SPEC delta); `git show dfcbb26 --stat` (commit scope); `PLAN.md` lines 87-101 (droplet 5b.2 ACs + state).

### Attack 1 — EXHAUSTIVE §4.2.1 5th-surface scan (LOAD-BEARING)

**Claim under attack:** R4 caught the last remaining surface; no 6th surface remains in §4.2.1 enumerating only 3 type families.

**Method:**
- `rg -n "doc\.\*"` SPEC.md → 2 hits (lines 509, 513) — both in §4.2.1, both correctly 4-family enumeration.
- `rg -n "concept\.\*"` SPEC.md → 2 hits (lines 509, 513) — same.
- `rg -n "paper\.\*"` SPEC.md → 2 hits (lines 509, 513) — same.
- `rg -n "code\.\*"` SPEC.md → 5 hits (lines 509, 513, 546, 557; one outside §4.2 unrelated) — all consistent.
- `rg -ni "\bthree\b"` SPEC.md → 0 hits within §4.2.1 (matches at lines 21, 50, 266, 277, 586, 650, 686, 865, 896, 936, 1032, 1036, 1147, 1149, 1522, 1764 — all unrelated: file_write_mode, summary-policy rules, kinds_allow examples, is-a relationships, three-tier model, etc.).
- `rg -n "type families|type-family"` SPEC.md → 3 hits (lines 509, 511, 557); 509 heading enumerates 4, 511 says "four type-family namespaces", 557 scoped to code.* family only. Consistent.
- Read SPEC.md lines 509-555 in full prose: every sentence + every list section + outro example enumerates 4 families or scopes to a single family.

**Trace:**
- Line 509 (heading): "doc.* / concept.* / paper.* / code.* (stubs)" — 4 families.
- Line 511 (intro): "four type-family namespaces" — 4 families.
- Line 513 (universal-predicate-set, R4 edit): "All four type families (`doc.*` / `concept.*` / `paper.*` / `code.*`)" — 4 families.
- Lines 517-535 (doc.* sub-bullets): scoped to doc.* only.
- Lines 537-539 (concept.* sub-bullets): scoped to concept.* only.
- Lines 541-544 (paper.* sub-bullets): scoped to paper.* only.
- Lines 546-553 (code.* sub-bullets + stub paragraph): scoped to code.* only.
- Line 555 (outro example, R4 edit): includes paper.Paper.doi + doc.Section.heading_level + code.GoBlock.visibility — 3-of-4 examples by design (concept.* nodes carry only the universal set, no concept-specific predicate to exemplify here per the line 539 stub).

**Verdict:** REFUTED, no 5th surface exists. The form-asymmetry pattern (R1→R3→R4 stale-pointer cycle) is genuinely broken in §4.2.1. Exhaustive scan returns ZERO remaining 3-family enumerations.

### Attack 2 — Line 513 wording quality

**Claim under attack:** Option (b) "four type families (`doc.*` / `concept.*` / `paper.*` / `code.*`)" parses cleanly.

**Method:** Read line 513 in full. Subject-verb agreement check ("four type families ... share" — plural subject, plural verb). Parenthetical enumeration preserves all 4 names for grep/cross-reference robustness. Scope phrase ("share the universal predicate set from §4.1 + §4.1.1 + §4.2") matches §4.1.1:474 + §4.2.2:561 evidence chain established by R3.

**Verdict:** REFUTED, line 513 parses cleanly. No stray phrasing issue.

### Attack 3 — Line 555 example list balance + parity

**Claim under attack:** `code.GoBlock.visibility: string @index(hash)` matches example-list style.

**Method:**
- paper.Paper.doi: `string @index(hash)` — DGraph predicate with hash index.
- doc.Section.heading_level: `int` — DGraph predicate without index (pre-existing R4-untouched).
- code.GoBlock.visibility: `string @index(hash)` — DGraph predicate with hash index.

The R4 addition mirrors `paper.Paper.doi`'s decoration shape. The example list is intrinsically heterogeneous (heading_level is `int` without index; doi + visibility are `string @index(hash)`); R4 did not introduce new asymmetry. `visibility` is the FIRST predicate listed in §4.2.2:565 for `code.GoBlock` — canonical Go-specific predicate, load-bearing. `string @index(hash)` is appropriate for small-cardinality enum values (public/private/internal). Decoration choice aligns with §4.2.1:515 (`node_language: string @index(hash)`) and §4.1.1:482 (`enrichment_status: string @index(hash)`) precedent.

**Verdict:** REFUTED, line 555 example shape is plausible + consistent + canonical.

### Attack 4 — Cross-droplet leak

**Claim under attack:** R4 touched only §4.2.1.

**Method:**
- `git diff dfcbb26~1..dfcbb26 -- SPEC.md` shows TWO hunks: @@ line 510-513 (§4.2.1 universal-predicate-set sentence) + @@ line 552-555 (§4.2.1 outro example).
- §6.1 (line 952), §7.1 (line 1306+ vicinity), §4.1.1 (line 472), §4.2.2 (line 557) all UNTOUCHED by R4.
- §6.1 + §4.1.1 + §4.2.2 + §7.1 are the §5b.1 + §5b.2-R1 surfaces; R4 did not regress them.

**Verdict:** REFUTED, zero cross-droplet leak. R4 changes contained strictly to §4.2.1.

### Attack 5 — R1+R2+R3 AC re-verification

**Claim under attack:** All 6 R1 acceptance criteria + R2 + R3 absorption results still hold.

**Method:**
- AC1 `rg "code\.GoBlock" SPEC.md` → 3 matches (R1 ≥1). PASS.
- AC2 `rg "enrichment_status" SPEC.md` → 2 matches (R1 ≥2 = §4.1.1 def + §7.1 anchor). PASS.
- AC3 `rg "\[FUTURE §4\.1\.1-status\]" SPEC.md` → 0 matches. PASS.
- AC4 §4.1.1 predicate block lines 477-483 — 6 predicates (enrichment_algo_provenance, enrichment_algo_version, enrichment_review_due, enrichment_last_reviewed_at, enrichment_review_pass, enrichment_status). PASS.
- AC5 §4.2.1 lines 549-551 — code.GoBlock + code.PythonBlock + code.TSBlock named. PASS.
- AC6 builder re-anchor — BUILDER_WORKLOG.md R4 section line 379 "re-read lines 509-556 before editing" confirms re-anchor. PASS.
- R2 absorption (line 543-553 code.* stub block from R3) intact at lines 546-553. R3 heading + intro + stub edits intact at lines 509-553.

**Verdict:** REFUTED, all R1+R2+R3 artifacts preserved.

### Attack 6 — Diff scope

**Claim under attack:** R4 commit = exactly 2 files.

**Method:** `git show dfcbb26 --stat` shows SPEC.md (4 lines, +2/-2) + BUILDER_WORKLOG.md (54 lines, +54). Two files. No other file in the commit.

**Verdict:** REFUTED, diff scope clean.

### Attack 7 — PLAN.md immutability

**Claim under attack:** Droplet 5b.2 PLAN.md row remains `state: done`; no AC modifications.

**Method:** Read DROP_5b PLAN.md lines 87-101. Row reads "State: done"; ACs 1-6 identical to R1 version. R4 commit dfcbb26 did not touch PLAN.md.

**Verdict:** REFUTED, PLAN.md immutability holds.

### Attack 8 — Cross-section type-family enumeration sweep (OUTSIDE §4.2.1)

**Claim under attack:** No other section of SPEC.md references the type families in a 3-family form that R4 (scoped to §4.2.1) would have missed.

**Method:**
- `rg -n "type families|type-family|type famil"` SPEC.md → 3 hits, all within §4.2.1 + §4.2.2.
- `rg -n "kind=doc\.|kind=concept\.|kind=paper\.|kind=code\."` SPEC.md → 1 hit (`kind=doc.Section` at line ~55 in summary-policy context, scoped to single family — not an enumeration).
- `rg -n "code\.Block|code\.GoBlock|code\.PythonBlock|code\.TSBlock|doc\.Section|doc\.Doc|paper\.Paper|concept\.Concept"` SPEC.md → all hits within §4.2.1 + §4.2.2 + line 555 example + 1 ConceptAlias historical reference (line 506 §4.2 prose — scoped to single family).
- §6.1 (line 952 "Per-language ingestion contract"), §6.10 (line 1306), §6.11 (line 1323-1329) — adapter/formatter sections — do not enumerate type families.

**Verdict:** REFUTED, no cross-section 3-family enumeration leak. The form-asymmetry surface is exclusively confined to §4.2.1, and §4.2.1 is now fully 4-family-consistent.

### Verdict

- **Verdict: pass**
- **Round: 4**
- **Counterexamples: 0**
- **Unmitigated: 0**
- **Form-asymmetry pattern status:** GENUINELY BROKEN. Exhaustive §4.2.1 scan (attack #1) plus cross-section sweep (attack #8) confirm zero remaining 3-family enumerations in SPEC.md.

### Certificate

- **Premises:** (a) R4 absorbed 2 NIT-1-class edits at SPEC.md line 513 (universal-predicate-set 4-family completion) + line 555 (outro example 4-family parallelism), (b) no R1/R2/R3 regression, (c) commit scope = 2 files (SPEC.md + BUILDER_WORKLOG.md), (d) PLAN.md untouched + droplet state remains `done`, (e) exhaustive §4.2.1 5th-surface scan returns zero remaining 3-family enumerations, (f) cross-section sweep confirms no leak outside §4.2.1.
- **Evidence:** `git show dfcbb26 --stat` (2 files, +56/-2); `git diff dfcbb26~1..dfcbb26 -- SPEC.md` (2 hunks @@ line 510 + @@ line 552, §4.2.1 only); Read SPEC.md lines 472-570 (full §4.1.1 + §4.2 + §4.2.1 + §4.2.2 context); Read BUILDER_WORKLOG.md lines 336-389 (R4 section); `rg -c` counts: `code.GoBlock` → 3, `enrichment_status` → 2, `[FUTURE §4.1.1-status]` → 0; `rg "doc\.\*|concept\.\*|paper\.\*|code\.\*"` → all enumeration occurrences at line 509 + 513, both 4-family; `rg "\bthree\b"` in §4.2.1 → 0 matches; PLAN.md lines 87-101 (droplet 5b.2 state `done`, ACs unchanged).
- **Trace / cases:** 8 attacks attempted. Attack 1 (EXHAUSTIVE 5th-surface scan, LOAD-BEARING) → REFUTED, form-asymmetry genuinely broken. Attack 2 (line 513 wording) → REFUTED. Attack 3 (line 555 parity) → REFUTED. Attack 4 (cross-droplet leak) → REFUTED. Attack 5 (R1+R2+R3 AC re-verify) → REFUTED, all preserved. Attack 6 (diff scope) → REFUTED. Attack 7 (PLAN.md immutability) → REFUTED. Attack 8 (cross-section sweep outside §4.2.1) → REFUTED.
- **Conclusion:** **PASS** — zero counterexamples, zero unmitigated findings. R4 absorbed the last 2 surfaces caught by R3 falsification's CE attack #1; §4.2.1 form-asymmetry pattern is now genuinely broken. The R1→R3→R4 stale-pointer cycle terminates at R4 — no R5 needed.
- **Unknowns:** None.

### Hylla Feedback

N/A — R4 review touched non-Go files only (SPEC.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries warranted for this markdown-only absorption pass review.

## Droplet 5b.3 — Round 1

- **Verdict:** pass
- **Round:** 1
- **Reviewer:** `go-qa-falsification-agent`
- **Reviewed at:** 2026-05-16
- **Scope:** Combined R1 + R2 build state for droplet 5b.3. R1 landed §6.2 doc-namespace prefix (4 entries, R1's literal-AC interpretation), §4.2.1:515 inline disambig, §6.5 `node_language` value-domain paragraph. R2 absorbed the §6.2 row into §4.2.1's canonical 3-entry form (`doc.Doc, doc.Section, doc.Paragraph`) per dev resolution 2026-05-16. Final delivered state attacked here.

### Attack execution

Nine attack vectors attempted. Two yield LOW-severity advisory counterexamples; seven REFUTED or EXHAUSTED with no counterexample found.

| # | Attack | Result |
|---|---|---|
| 1 | §6.2 collapse 4→3 entries — does any downstream content assume `Heading` is a separate structural kind? | EXHAUSTED — `rg -in "heading"` over SPEC.md returns 5 matches: SPEC.md:520 (`doc.Section` = heading-anchored container, attribute), SPEC.md:555 (`doc.Section.heading_level: int` predicate — heading as Section attribute), SPEC.md:1298, SPEC.md:1300 (heading title → slug derivation, markdown construct not graph kind), SPEC.md:1403 ("section-heading regex" as input). Zero references to `Heading` as an independent graph kind. R2 collapse semantically clean. |
| 2 | §6.2 Academic + Code-doc cross rows still unprefixed — cross-row consistency | REFUTED — AC #5 explicitly requires unprefixed retention (deferred to DROP_16+ per OWNERSHIP_CONTRACT row 73 + row 64); intentional, not a bug. |
| 3 | §4.2.1:515 inline disambig over-commits Option K | REFUTED — line 515 wording "both use the same `node_language` predicate (per §6.5 catalog + Option K)" matches Option K = universal predicate exactly. |
| 4 | §6.5 amendment completeness — both code-lang + human-lang mapped to `node_language` | REFUTED — SPEC.md:1088 explicit: "Both code-language and human-language values use the same universal `node_language` predicate". |
| 5 | OWNERSHIP_CONTRACT row 73 stale post-R2 absorption | **CE-5b.3.R1-1 (LOW, advisory)** — see below. |
| 6 | R2 absorbed Heading→`doc.Section` implicitly without inline §6.2 explanation | **CE-5b.3.R1-2 (LOW, advisory)** — see below. |
| 7 | §6.2 lacks cross-ref pointer to §4.2.1 | Merged into CE-5b.3.R1-2 (same root cause: no in-SPEC pointer from §6.2 row to §4.2.1 canonical). |
| 8 | Diff scope outside SPEC.md + PLAN.md + BUILDER_WORKLOG.md | REFUTED — `git diff HEAD~3 HEAD --stat`: only those three files, totals +146/-6. Clean. |
| 9 | R1's §4.2.1:515 disambig + §6.5 amendment survived R2 unchanged | REFUTED — read SPEC.md:515 + SPEC.md:1088 verbatim; both R1 contributions intact. R2 hunk confined to `@@ -994,7 +994,7 @@` SPEC.md:997 only (Structural row). |

### Counterexamples

**CE-5b.3.R1-1 (LOW severity, advisory, unmitigated but non-blocking)** — OWNERSHIP_CONTRACT row 73 prescription stale.

- **Where:** `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` row 73.
- **What:** Row 73 still prescribes "Fix scope: §6.2 `Structural` row only — substitute `doc.Document, doc.Section, doc.Heading, doc.Paragraph`." Delivered §6.2 actually substitutes `doc.Doc, doc.Section, doc.Paragraph` (3 entries, not 4; `doc.Doc` not `doc.Document`).
- **Why this is real:** Row 73 is the canonical reconciliation-obligation ledger for DROP_5b retroactive scope. A future reader cross-checking "what did 5b.3 ship vs what did OWNERSHIP_CONTRACT promise" will see divergence. Row 64 already commits the 3-entry root-container model, so the contract is internally inconsistent (row 64 vs row 73).
- **Why LOW / non-blocking:** Droplet 5b.3's `Paths:` declares `SPEC.md` only — OWNERSHIP_CONTRACT.md is out-of-scope per the droplet's path manifest. PLAN.md row 5b.3 carries the R2 absorption note explicitly, so the audit trail is intact (PLAN.md is the more-canonical document for in-flight droplet rationale). ACs 1-6 all pass against delivered SPEC content.
- **Suggested follow-up:** A future cleanup droplet (could fold into 5b.4 or a new 5b.X) should rewrite OWNERSHIP_CONTRACT row 73 to reflect: "substitute `doc.Doc, doc.Section, doc.Paragraph` (3 entries; `Heading` absorbed into `doc.Section` per §4.2.1 heading-anchored-container model)". Out of scope for 5b.3 itself.

**CE-5b.3.R1-2 (LOW severity, advisory, unmitigated but non-blocking)** — §6.2 Structural row lacks in-SPEC cross-ref to §4.2.1 canonical.

- **Where:** SPEC.md:997 (the §6.2 Document-side Tier 1 Structural row).
- **What:** Final delivered row reads `| Structural | \`doc.Doc\`, \`doc.Section\`, \`doc.Paragraph\` (content-heavy) |`. Adjacent rows (Academic at SPEC.md:998 has 8 entries; Code-doc cross at SPEC.md:999 has 5 entries) make the 3-entry Structural row look truncated. A future SPEC reader has no in-SPEC signal that "Heading absorbed into `doc.Section`" is the explanation — they'd need to either (a) navigate to §4.2.1:520 and notice "heading-anchored container", or (b) read PLAN.md row 5b.3 which isn't part of the SPEC artifact.
- **Why this is real:** SPEC.md is the canonical artifact for cascade consumers; PLAN.md is a workflow artifact. Clarity-of-canonical-form is at stake.
- **Why LOW / non-blocking:** AC #2 specifies the exact 3-entry form (`doc.Doc, doc.Section, doc.Paragraph`) and is satisfied. ACs do not require a `(per §4.2.1)` pointer. No semantic break; readability/discoverability issue only.
- **Suggested follow-up:** Trivial addition to §6.2 (could absorb into 5b.4 or a future cleanup droplet): change the row to `| Structural | \`doc.Doc\`, \`doc.Section\`, \`doc.Paragraph\` (content-heavy; canonical type-family per §4.2.1) |`, OR add a one-line note above the Document-side Tier 1 table referencing §4.2.1 as the canonical source for `doc.*` kinds.

### AC re-verification

| AC | Criterion | Result |
|---|---|---|
| 1 | `rg "doc\.Doc\b" SPEC.md` ≥1 match in §6.2 Structural row | PASS — `rg "doc\.Doc\b"` returns 2 matches: SPEC.md:519 (§4.2.1 canonical defn) + SPEC.md:997 (§6.2 Structural row). |
| 2 | §6.2 Structural row = `doc.Doc, doc.Section, doc.Paragraph` (3 entries); `rg "doc\.Document" SPEC.md` = 0; `rg "doc\.Heading" SPEC.md` = 0 | PASS — verified SPEC.md:997 verbatim; `rg "Heading\|doc\.Heading\|doc\.Document"` returns 0 matches SPEC-wide. |
| 3 | `rg "node_language" SPEC.md` ≥3 matches | PASS — `rg -c "node_language"` returns 4. |
| 4 | §6.5 amendment makes code-lang + human-lang both → `node_language` explicit; Option K (no rename) | PASS — SPEC.md:1088 paragraph names both value domains, preserves predicate name, cites "Option K per dev decision 2026-05-15". |
| 5 | Academic + Code-doc cross rows retain unprefixed names | PASS — SPEC.md:998-999 unchanged (`Theorem, Lemma, ...` + `README-Section, ...`). |
| 6 | Builder re-anchored before edits | PASS — BUILDER_WORKLOG.md:398-404 documents R1 re-anchor table (line 997 Structural row, 1078 §6.5 start, 513-515 §4.2.1); BUILDER_WORKLOG.md:482-484 documents R2 re-anchor (re-read 988-1000 + 510-536). |

**AC count: 6/6 PASS.**

### 5-field certificate

- **Premises:** (a) Combined R1+R2 final state delivers §6.2 Structural row at SPEC.md:997 as 3 entries (`doc.Doc, doc.Section, doc.Paragraph`); (b) §4.2.1:515 carries R1 inline disambig + §6.5:1088 carries R1 value-domain paragraph, both intact post-R2; (c) `Heading` removed SPEC-wide as graph kind, preserved as `doc.Section`'s heading-anchored-container attribute (§4.2.1:520) and `doc.Section.heading_level` predicate (SPEC.md:555); (d) diff scope = SPEC.md + PLAN.md + BUILDER_WORKLOG.md only; (e) PLAN.md state = `done`; (f) ACs 1-6 satisfied.
- **Evidence:** `git diff HEAD~3 HEAD --stat` (3 files, +146/-6); `git diff HEAD~3 HEAD -- SPEC.md` (3 hunks at lines 512, 994, 1085); Read SPEC.md:505-540 (§4.2.1 canonical + §4.2.1:515 disambig), SPEC.md:980-1000 (§6.2 Document-side Tier 1 table), SPEC.md:1075-1100 (§6.5 amendment), SPEC.md:555 (`doc.Section.heading_level`); `rg "Heading\|doc\.Heading\|doc\.Document" SPEC.md` returns 0; `rg -c "node_language" SPEC.md` returns 4; `rg "doc\.Doc\b" SPEC.md` returns 2; `rg -in "heading" SPEC.md` returns 5 (all attribute / markdown-construct contexts, zero graph-kind references); BUILDER_WORKLOG.md:390-526 (R1 + R2 sections); PLAN.md:105-119 (droplet row, R2 absorption note); OWNERSHIP_CONTRACT.md:64 + :73 (row 64 already commits 3-entry root-container model; row 73 retains stale 4-entry prescription).
- **Trace or cases:** 9 attacks attempted (table above). 7 REFUTED/EXHAUSTED, 2 yield LOW-severity advisory CEs (CE-5b.3.R1-1 OWNERSHIP_CONTRACT row 73 stale prescription, CE-5b.3.R1-2 §6.2-to-§4.2.1 cross-ref absent). Both CEs are out-of-scope per droplet `Paths: SPEC.md` declaration / AC list; neither blocks droplet completion.
- **Conclusion:** **PASS** — droplet 5b.3 meets all 6 ACs against final delivered state. R2 absorption resolved R1's prior Unknown (4-entry-vs-§4.2.1 tension) cleanly. Two LOW-severity advisory CEs noted as follow-up candidates for 5b.4 or future cleanup; neither blocks droplet close.
- **Unknowns:** None.

### Hylla Feedback

N/A — review touched non-Go files only (SPEC.md + PLAN.md + BUILDER_WORKLOG.md + OWNERSHIP_CONTRACT.md are markdown). Hylla is Go-only today; no Hylla queries warranted for this markdown-only droplet review.

## Droplet 5b.3 — Round 3 (Falsification)

- **Verdict:** pass
- **Round:** 3
- **Reviewer:** `go-qa-falsification-agent`
- **Reviewed at:** 2026-05-16
- **Scope:** R3 NIT absorption of CE-5b.3.R1-2 (LOW advisory from R1 falsification). Builder added a 1-line italic note + blank line at SPEC.md:1001 between the §6.2 Document-side Tier 1 table and the §6.2 Tier 2 heading. Note text: *"The Document-side Structural type-family is canonical at §4.2.1: `doc.Section` is the heading-anchored container per §4.2.1's definition, absorbing what would otherwise be a separate `Heading` entry — hence 3 entries instead of 4."* Droplet state remains `done` from R1; R3 is an absorption pass on a closed droplet.

### Attack execution

Nine attack vectors attempted. All NINE REFUTED — no CE landed.

| # | Attack | Result |
|---|---|---|
| 1 | "§4.2.1 actually canonical?" — does §4.2.1 enumerate `doc.Doc`, `doc.Section`, `doc.Paragraph` as Document-side Structural type-family root entries? | REFUTED — SPEC.md:517-521 reads: `**doc.* type family** (structural document nodes):` followed by `**doc.Doc** — root container for a document`, `**doc.Section** — heading-anchored container`, `**doc.Paragraph** — leaf prose block`. §4.2.1 IS the canonical source; R3 note's claim is true. |
| 2 | "Heading-anchored container" verbatim or close cognate in §4.2.1? | REFUTED — SPEC.md:520 verbatim: `**doc.Section** — heading-anchored container.` Note's "per §4.2.1's definition" attribution is accurate; phrase quoted with attribution, not unmoored. |
| 3 | Cross-droplet regression — does the R3 note inadvertently undo §6.5 catalog amendment (R1) or §4.2.1:513 inline disambig (R1)? | REFUTED — §6.5 catalog at SPEC.md:1086-1090 intact (Option K + `node_language` value-domain paragraph unchanged); §4.2.1 area at SPEC.md:513-515 intact (`node_language` predicate definition + Option K cross-ref unchanged). Diff scope confirms: `git show 5df8c09 -- SPEC.md` = 2 insertions only, at the §6.2 area, nowhere else. |
| 4 | Form-asymmetry recurrence — does R3 create a new "only Document-side has the cross-ref note" inconsistency relative to Code-side Tier 1 (SPEC.md:981-991)? | REFUTED — Code-side Tier 1 table uses UNPREFIXED kind names (`Function`, `Module`, `Class`, ...) while §4.2.2 enumerates prefixed names (`code.Block`, `code.GoBlock`, ...). The Code-side §6.2 row is intentionally a SUMMARY/working-set view, not a canonical-type-family mirror — this asymmetry is pre-existing per the design notes Part I.3 source attribution and is intentional (deferred to DROP_16+ adapter drops per OWNERSHIP_CONTRACT row 64). The R3 note documents the Document-side canonical alignment explicitly because Document-side actually mirrors §4.2.1 root containers (3 of 17 `doc.*` entries selected for content-heavy tier 1); Code-side does not mirror §4.2.2 root types and would not benefit from the same cross-ref. No new asymmetry introduced. |
| 5 | "Hence 3 entries instead of 4" — is the wording over-specific to R1's pre-collapse historical form? | REFUTED — the note also says "absorbing what would otherwise be a separate `Heading` entry", making "4" self-derivable as `3 explicit + 1 absorbed = 4`. A reader without R1/R2 git-blame context still derives the count from the absorbed-Heading logic on the same line. The wording is mathematically motivated, not absorption-history-coupled. |
| 6 | YAGNI / over-explanation — is Option B (below-table italic note) over-engineered vs. Option A (inline parenthetical like `(canonical per §4.2.1)`)? | REFUTED — per `[[always-lean-clean-consistent]]` memory, the dev's standing preference is the option that produces the cleanest, most-complete end state. Option A would carry WHERE the canonical authority lives but NOT WHY 3 entries (the `Heading`-absorbed-into-`doc.Section` logic). Option B carries WHERE + WHY in one place; an inline parenthetical would leave the next reader scanning §4.2.1:520 to derive the 3-vs-4 explanation themselves. Option B is correctly proportioned for the dev's preference, not over-explained. |
| 7 | Negative checks — R1+R2 absorptions preserved post-R3? | REFUTED — `rg -c "doc\.Document" SPEC.md` = 0 (R1 absorption intact); `rg -c "doc\.Heading" SPEC.md` = 0 (R2 absorption intact); `rg -c "node_language" SPEC.md` = 4 (R1 §6.5 amendment intact; ≥3 required). All three negative checks PASS. |
| 8 | PLAN.md ↔ BUILDER_WORKLOG.md ↔ SPEC.md trace coherence — does the R3 PLAN.md note match the R3 SPEC.md edit? Does BUILDER_WORKLOG.md correctly attribute the cause to CE-5b.3.R1-2? | REFUTED — PLAN.md:111 R3 absorption note reads: "CE-5b.3.R1-2 (LOW advisory) resolved — added a below-table italic note (Option B) after the §6.2 Tier 1 Document-side table explaining that the Structural row has 3 entries because the type-family is canonical at §4.2.1 and `doc.Section` is the heading-anchored container per that section's definition." BUILDER_WORKLOG.md:528-585 names CE-5b.3.R1-2 explicitly as cause, documents the pre-edit re-anchor (SPEC.md:994-1001 + SPEC.md:517-521), and shows the exact before/after diff. SPEC.md:1001 carries exactly the note quoted in WORKLOG. All three artifacts coherent. |
| 9 | Plagiarism / unattributed verbatim quote — does the R3 note copy text from §4.2.1 without quote marks or attribution? | REFUTED — note quotes the phrase "heading-anchored container" but immediately attributes it via "per §4.2.1's definition". Explicit attribution; not plagiarism. The phrase is also functional terminology rather than creative prose — verbatim re-use is correct cross-reference discipline, not copy-paste violation. |

### Counterexamples

None. All 9 attacks REFUTED with evidence.

### Acceptance criteria re-verification (R3 absorption only — droplet ACs 1-6 already verified PASS in R1 falsification)

R3 has no new ACs (absorption on a closed droplet). The R3 edit is constrained to be additive — must not regress AC #2 (Structural row remains `doc.Doc, doc.Section, doc.Paragraph`) or AC #3 (`node_language` ≥3 matches) or any other.

| AC | Criterion | R3 Result |
|---|---|---|
| 1 | `rg "doc\.Doc\b" SPEC.md` ≥1 in §6.2 Structural row | PASS — SPEC.md:997 unchanged; canonical defn at SPEC.md:519 unchanged. |
| 2 | §6.2 Structural row = `doc.Doc, doc.Section, doc.Paragraph` (3 entries); `doc.Document` = 0; `doc.Heading` = 0 | PASS — Read SPEC.md:997 verbatim; `rg -c "doc\.Document\|doc\.Heading"` SPEC-wide = 0. |
| 3 | `rg "node_language" SPEC.md` ≥3 | PASS — count = 4 (unchanged from R1). |
| 4 | §6.5 amendment makes code-lang + human-lang both → `node_language` explicit; Option K | PASS — SPEC.md:1090 paragraph unchanged. |
| 5 | Academic + Code-doc cross rows retain unprefixed names | PASS — SPEC.md:998-999 unchanged. |
| 6 | Builder re-anchored before edits | PASS — BUILDER_WORKLOG.md:544-545 documents re-anchor (SPEC.md:994-1001 + SPEC.md:517-521 verified pre-edit). |

**AC count: 6/6 PASS (zero regressions from R3).**

### 5-field certificate

- **Premises:** (a) R3 edit is a 2-line insertion at SPEC.md:1001 (italic note + blank line) between the §6.2 Document-side Tier 1 table close and the §6.2 Tier 2 heading; (b) note text matches the wording quoted in BUILDER_WORKLOG.md:562 and PLAN.md:111; (c) §4.2.1 IS the canonical type-family for `doc.*` and uses "heading-anchored container" verbatim for `doc.Section`; (d) R1+R2 absorptions (no `doc.Document`, no `doc.Heading`, `node_language` ≥3) preserved; (e) diff scope confined to SPEC.md + PLAN.md + BUILDER_WORKLOG.md (commit 5df8c09 stat: 3 files, +61/-1); (f) all 6 droplet ACs satisfied with zero regressions from R3.
- **Evidence:** `git show 5df8c09 --stat` (3 files, +61/-1); `git show 5df8c09 -- SPEC.md` (2 insertions at SPEC.md:999-1001 only); Read SPEC.md:509-572 (§4.2.1 + §4.2.2 canonical type families — `doc.Section` "heading-anchored container" verbatim at line 520); Read SPEC.md:971-1090 (§6.2 catalog + §6.5 amendment — Document-side Tier 1 table at lines 995-999, R3 note at line 1001, §6.5 value-domain paragraph at line 1090); Read BUILDER_WORKLOG.md:528-585 (R3 entry with pre-edit re-anchor, before/after diff, post-edit verification); Read PLAN.md:105-119 (droplet 5b.3 row with R3 absorption note); `rg -c "doc\.Document"` = 0; `rg -c "doc\.Heading"` = 0; `rg -c "node_language"` = 4; `rg "type.family|type-family"` confirms "type-family" terminology consistent with §4.2.1's "type-family namespaces" usage.
- **Trace or cases:** 9 attacks attempted (table above). All NINE REFUTED with cited evidence. No CONFIRMED counterexample. No LOW-severity advisory CEs introduced.
- **Conclusion:** **PASS** — R3 cross-ref pointer addition is structurally sound, semantically accurate, cross-droplet-regression-clean, mathematically self-derivable (3+1 absorbed = 4), correctly proportioned per `[[always-lean-clean-consistent]]`, and fully trace-coherent across SPEC.md + PLAN.md + BUILDER_WORKLOG.md. CE-5b.3.R1-2 is now formally absorbed; nothing remains open from the R1 falsification's LOW advisory queue for this droplet. Droplet 5b.3 stays `done`; 5b.3 is fully closed across R1+R2+R3.
- **Unknowns:** None.

### Hylla Feedback

N/A — R3 review touched non-Go files only (SPEC.md + PLAN.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today.

## Droplet 5b.4 — Round 1 (Falsification)

- **Verdict:** pass (1 LOW-advisory CE rolled to orchestrator; no MED/HIGH unmitigated)
- **Round:** 1
- **Reviewer:** `go-qa-falsification-agent`
- **Reviewed at:** 2026-05-16
- **Scope:** R1 absorption of OWNERSHIP_CONTRACT rows 78 + 79 — extend §3.1.3 `capability_tier.file_write_mode` enum from 3 → 4 values (add `hylla-applied-with-tests`) and replace stale "forthcoming GDD-primitives SPEC-revision drop" note with "landed in DROP_5.4" form. Single SPEC.md table-row edit at line 246. Commit: `effc80d`.

### Attack execution

Eight attack vectors attempted. SEVEN REFUTED + ONE LOW-advisory CE (CE-5b.4.R1-1).

| # | Attack | Result |
|---|---|---|
| 1 | Default value semantics — enum extended 3 → 4; is `read-only-graph` still the safest default with `hylla-applied-with-tests` added as a "PLANNED FUTURE; post-dogfood only" value? | REFUTED — §1.1.3 line 23 explicitly tags Mode 1 (`read-only-graph`) as `DEFAULT; MVP` and Mode 2 (`shadow-metadata`) as `MVP`; Mode 3 variants (`hylla-applied` AND `hylla-applied-with-tests`) are both tagged `PLANNED FUTURE; post-dogfood only` per line 25. Default MUST remain Mode 1 — Mode 3 variants cannot be defaulted because their infrastructure (per-language editor adapter + formatter + linter + multi-edit atomicity) is post-dogfood scope. §3.1.3 row 246 default cell `read-only-graph` unchanged by R1; correctly preserved. |
| 2 | Mode 3 vs Mode 4 modeling confusion — §1.1.3 line 25 names BOTH `hylla-applied` AND `hylla-applied-with-tests` under a single "Mode 3" label with two variants. §3.1.3 enum now lists them as separate enum VALUES. Is there a contradiction between "one mode with two variants" (§1.1.3) and "two distinct enum tokens" (§3.1.3)? | LOW-ADVISORY CE — see CE-5b.4.R1-1 below. Pre-existing §1.1.3 line 21 wording "Three modes are defined; the tuple enum names all three" was authored before 5b.4 and matched a 3-value enum; 5b.4's 4-value enum exposes that line 21's "names all three" count-claim is now ambiguous (naturally reads as "3-value enum" but new enum has 4 values). 5b.4 correctly mirrored §1.1.3 line 25's existing variant-labeling — the exposure is on line 21's count-claim wording, not on the 5b.4 enum change itself. Out-of-scope for 5b.4 to fix (line 21 is §1.1.3 prose; 5b.4's OWNERSHIP_CONTRACT scope is rows 78 + 79 in §3.1.3 only). Severity LOW because: (a) 5b.4 cleanly executed its scoped task, (b) §1.1.3 line 25's label "`hylla-applied` / `hylla-applied-with-tests`" was pre-existing, (c) fix path is one-line wording revision in §1.1.3 line 21 in a follow-up droplet or REFINEMENTS entry. |
| 3 | "landed in DROP_5.4" claim — did DROP_5.4 actually land BOTH variants (`hylla-applied` AND `hylla-applied-with-tests`) in §1.1.3 prose, or only one of them? | REFUTED — Read SPEC.md:25 verbatim: `**Mode 3 — `hylla-applied` / `hylla-applied-with-tests` (PLANNED FUTURE; post-dogfood only).**` followed by full mode-3 semantics (structural-edit primitives, per-language editor adapter, formatter/linter integration, multi-edit atomicity, post-dogfood deferred-plan scope). BOTH variants are explicitly named in §1.1.3's Mode 3 entry. PLAN.md §1 audit ledger (line 255, dated 2026-05-15 post-5.6 close) independently confirms `hylla-applied-with-tests` was already at SPEC:25 BEFORE 5b started, meaning DROP_5.4 is the correct historical attribution for landing §1.1.3 Mode 3 prose. "landed in DROP_5.4" cross-ref is accurate. |
| 4 | Cross-droplet regression — did R1 edit accidentally touch §3.1.3 rows ABOVE/BELOW (`level` at SPEC:245, `summary_lane` at SPEC:247) or §1.1.3 line 25 area? | REFUTED — `git show effc80d -- SPEC.md` = exactly 1 insertion + 1 deletion at line 246 only (full diff: `-| ... `enum: `read-only-graph` / `shadow-metadata` / `hylla-applied` ` ... ` / +| ... `enum: ... / `hylla-applied-with-tests` ` ... `landed in DROP_5.4`...`). Read SPEC.md:245 (level row) and SPEC.md:247 (summary_lane row) confirms both adjacent rows present and content-identical to pre-5b.4 form. §1.1.3 line 25 untouched (Read confirms verbatim match with PLAN.md audit ledger's pre-5b expectation). No collateral edits. |
| 5 | AC-1 false positive — builder reported 2 `rg "hylla-applied-with-tests"` matches at SPEC:25 + SPEC:246. Does SPEC:25 ACTUALLY contain the literal `hylla-applied-with-tests` string (not just `hylla-applied` truncated by rg display width)? | REFUTED — Read SPEC.md:25 single-line shows the FULL line. The line contains the literal substring `hylla-applied-with-tests` (between backticks: `` `hylla-applied-with-tests` ``) as part of the Mode 3 label `` `hylla-applied` / `hylla-applied-with-tests` ``. `rg -n 'hylla-applied-with-tests' SPEC.md` returns 2 distinct line matches (line 25 + line 246). AC-1's ≥2 matches threshold is satisfied with literal substring presence at both lines. AC-1 PASS verified. |
| 6 | Missed cleanup — does §3.1.3 (or elsewhere in SPEC.md) contain OTHER stale "forthcoming X drop" notes with the same pattern that 5b.4's scope SHOULD have covered? | EXHAUSTED — no counterexample. `rg -n 'forthcoming' SPEC.md` returns 0 matches SPEC-wide. The R1 edit removed the only "forthcoming" stale note in SPEC.md. No adjacent §3.1.3 rows carry similar deferred-drop language; AC-2 (`rg "forthcoming GDD-primitives" SPEC.md` = 0) is satisfied AND extends to all "forthcoming" patterns in SPEC.md. 5b.4 scope was correctly bounded; no missed cleanup adjacent. |
| 7 | Format asymmetry / table column-count discipline — does the R1 edit at line 246 break the `\| col1 \| col2 \| col3 \| col4 \| col5 \|` 5-column Markdown table structure (6 pipes expected)? | REFUTED — Read SPEC.md:246 verbatim: `\| `capability_tier` \| `capability_tier.file_write_mode` \| enum: ... \| `read-only-graph` \| Sub-axis ... \|`. Pipe count = 6 (correct 5-column boundary). Cell 3 (Type) contains enum value list with internal ` / ` separators (4 backticked values), not internal pipes — no column-boundary corruption. Cell 4 (Default) = `read-only-graph` single value. Cell 5 (Notes) = full descriptive sentence with no internal pipes. Adjacent rows 245 (`level`) and 247 (`summary_lane`) follow identical 5-column form; R1's row 246 maintains structural parity. Table integrity intact. |
| 8 | PLAN.md state-flip premature — builder flipped 5b.4 to `done` BEFORE build-QA twins ran. Is this premature relative to established 5b.1/5b.2/5b.3 pattern? | REFUTED — Pre-5b.4 droplets (5b.1 / 5b.2 / 5b.3) follow same pattern: builder marks droplet `done` in PLAN.md after AC verification during the build pass; build-QA twins verify post-commit; build-QA can re-open the droplet by appending a `FAIL` verdict round that demands a R2 absorption. 5b.4 mirrors this established cascade discipline correctly. Per WORKFLOW.md Phase 5: build-QA pair attacks the just-committed droplet; on FAIL the droplet state is reverted to `building` for next round. 5b.4's pre-QA `done` flip is not premature — it is the canonical close-signal that build-QA twins gate AFTER commit, matching prior 3 droplets exactly. |

### Counterexamples

**CE-5b.4.R1-1 (LOW advisory) — §1.1.3 line 21 count-claim wording ambiguity after enum extension**

- **Severity:** LOW (does NOT cause R1 FAIL; rolled to orchestrator for follow-up routing — either REFINEMENTS entry or new droplet in DROP_5c / a future 5b.4-absorption-pass).
- **Where:** SPEC.md line 21: `"Three modes are defined; the tuple enum names all three; MVP ships modes 1 + 2 only; mode 3 is named as a planned future axis"`.
- **What:** Before 5b.4, §3.1.3 enum had 3 values (`read-only-graph` / `shadow-metadata` / `hylla-applied`) and §1.1.3 line 21's "names all three" count-claim was unambiguous (3 modes ↔ 3 enum tokens). After 5b.4, §3.1.3 enum has 4 values but line 21 still says "names all three". The natural English read of "the tuple enum names all three" → "the enum has 3 string values"; the elastic read → "the enum names all three MODES (with mode 3 having two enum-token variants)". Reading (a) now contradicts §3.1.3; reading (b) requires more interpretive work than the line was originally drafted to demand.
- **Why this is NOT 5b.4's fault:** §1.1.3 line 25's Mode 3 label `` `hylla-applied` / `hylla-applied-with-tests` `` was authored by DROP_5.4 PRE-5b. 5b.4 correctly mirrored line 25's label into the §3.1.3 enum per OWNERSHIP_CONTRACT row 78. The wording-ambiguity exposure is on line 21's count-claim, not on the 5b.4 enum extension. Line 21 is out of OWNERSHIP_CONTRACT row 78/79 scope (rows 78/79 are §3.1.3-only).
- **Suggested fix path (orchestrator follow-up):** revise §1.1.3 line 21 to either: (a) "Three modes are defined (mode 3 has two named variants); the tuple enum names all four — three modes plus mode 3's tested-variant", OR (b) "Three modes are defined; the tuple enum names all three modes, with mode 3 split into two variants — `hylla-applied` and `hylla-applied-with-tests`". Both wordings resolve the ambiguity. Recommend (b) for minimal-edit-footprint preservation of line 21's "Three modes" framing.
- **Routing:** orchestrator should add this to REFINEMENTS.md as a DROP_5b.4-discovered §1.1.3 wording cleanup, OR add it as a new OWNERSHIP_CONTRACT row in DROP_5c (if a 5c is planned for further SPEC cleanup), OR absorb as a 5b.4-R2 if 5b.4 scope can be expanded with dev approval.

### Acceptance criteria re-verification

| AC | Criterion | R1 Result |
|---|---|---|
| 1 | `rg "hylla-applied-with-tests" SPEC.md` ≥2 matches | PASS — `rg -n 'hylla-applied-with-tests' SPEC.md` returns 2 distinct line matches: line 25 (§1.1.3 Mode 3 label) + line 246 (§3.1.3 enum). Both lines confirmed via direct Read to contain literal substring. |
| 2 | `rg "forthcoming GDD-primitives" SPEC.md` = 0 matches | PASS — `rg -n 'forthcoming' SPEC.md` returns 0 matches SPEC-wide (broader than AC's "GDD-primitives" qualifier; satisfies AC by superset). Stale text removed. |
| 3 | §3.1.3 table row note now references "landed in DROP_5.4" | PASS — Read SPEC.md:246 verbatim contains `"mode semantics defined in §1.1.3 (landed in DROP_5.4)"`. Cross-ref correctly attributes DROP_5.4 as the source drop for §1.1.3 Mode 3 prose. |
| 4 | Enum field format matches surrounding rows; all 4 enum values present | PASS — Read SPEC.md:246 confirmed `` enum: `read-only-graph` / `shadow-metadata` / `hylla-applied` / `hylla-applied-with-tests` `` with all 4 values backticked + ` / `-separated, matching SPEC.md:245 (`level` row: `` enum: `scoped-read` / `scoped-edit` / `full` ``) and SPEC.md:247 (`summary_lane` row: `` enum: `hybrid` / `pure-ingest` / `pure-agent` / `disabled` ``) formatting discipline. Table column count = 5 (6 pipes); structural parity intact. |
| 5 | Builder re-anchored against current §3.1.3 table row position before editing | PASS — BUILDER_WORKLOG.md "Pre-edit re-anchor results" table documents `rg -n "file_write_mode" SPEC.md` → `SPEC.md:246` + Read at offset 238 confirmed table row at line 246 before Edit. Builder cited line 246 in the post-edit "Before"/"After" diff as well, matching `git show effc80d -- SPEC.md` ground-truth diff scope. |

**AC count: 5/5 PASS.**

### 5-field certificate

- **Premises:** (a) 5b.4 R1 single-commit (`effc80d`) edit to SPEC.md:246 only — `git diff -stat` confirms +1/-1 on SPEC.md; (b) §3.1.3 `capability_tier.file_write_mode` row enum extended 3 → 4 values with `hylla-applied-with-tests` appended; (c) row note replaced "forthcoming GDD-primitives" form with "landed in DROP_5.4" form; (d) §1.1.3 line 25 (Mode 3 label `` `hylla-applied` / `hylla-applied-with-tests` ``) untouched and pre-existing per PLAN.md §1 audit ledger; (e) AC 1-5 all satisfied (verified via direct Read + rg counts + git show); (f) one pre-existing §1.1.3 line 21 count-claim wording ambiguity is now load-bearing post-5b.4 enum extension — recorded as CE-5b.4.R1-1 (LOW advisory; out-of-5b.4-scope; routed to orchestrator).
- **Evidence:** `git show effc80d --stat` (3 files, +52/-2; SPEC.md = +1/-1); `git show effc80d -- SPEC.md` (single line 246 diff verbatim); Read SPEC.md:19-28 (§1.1.3 Mode 1/2/3 prose with both Mode 3 variant labels at line 25); Read SPEC.md:230-269 (§3.1.3 full sub-axis registry table including R1-edited row 246 + adjacent rows 245/247 unchanged + Rules 1-6); `rg -n 'hylla-applied-with-tests' SPEC.md` (2 matches: lines 25 + 246); `rg -n 'forthcoming' SPEC.md` (0 matches SPEC-wide); `rg -n 'OWNERSHIP_CONTRACT|5b.4|file_write_mode|hylla-applied' PLAN.md` (locates 5b.4 row at PLAN.md:123-138 with full ACs); Read BUILDER_WORKLOG.md (5b.4 entry with pre-edit re-anchor table, before/after diff, AC verification 5/5 PASS, mage skip rationale, N/A Hylla Feedback per markdown-only rule).
- **Trace or cases:** 8 attacks attempted (table above). 7 REFUTED with cited evidence. 1 LOW-advisory CE (CE-5b.4.R1-1) on §1.1.3 line 21 count-claim wording exposed by 5b.4's enum extension — pre-existing wording, out-of-5b.4-scope, severity LOW per non-blocking rules. No MED/HIGH unmitigated CE.
- **Conclusion:** **PASS** — R1 cleanly executes OWNERSHIP_CONTRACT rows 78 + 79 within scoped boundaries. Enum extension is structurally correct (5-column table parity preserved, 6-pipe count verified, backtick + ` / `-separator format matches adjacent rows); cross-ref attribution to DROP_5.4 is accurate (DROP_5.4 landed §1.1.3 Mode 3 prose per PLAN.md audit ledger); AC 1-5 satisfied with direct evidence; no cross-droplet regression (git diff confined to SPEC.md:246 only); state-flip pre-QA matches established 5b.1/5b.2/5b.3 cascade pattern. CE-5b.4.R1-1 is a LOW advisory exposing pre-existing §1.1.3 line 21 wording — does not FAIL 5b.4; rolled to orchestrator for follow-up routing (REFINEMENTS entry or future-droplet absorption). Droplet 5b.4 stays `done`.
- **Unknowns:** None. (CE-5b.4.R1-1 is a known advisory with clear fix-path and routing recommendation; not an unknown.)

### Hylla Feedback

N/A — R1 review touched non-Go files only (SPEC.md + PLAN.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries were warranted for this markdown-only droplet review.

## Droplet 5b.4 — Round 2 (Falsification)

- **Verdict:** PASS (no MED/HIGH unmitigated CEs; 1 LOW advisory rolled to orchestrator)
- **Round:** 2
- **Reviewer:** `go-qa-falsification-agent`
- **Reviewed at:** 2026-05-16
- **Scope:** R2 absorption of CE-5b.4.R1-1 (LOW from R1 falsification). Single-line edit to SPEC.md:21 replacing "the tuple enum names all three" with "the tuple enum names all three modes, with mode 3 split into two variants — `hylla-applied` and `hylla-applied-with-tests`". Commit: `9a09ad7`. Diff scope confirmed `+1/-1` on SPEC.md only.

### Attack execution

Eight attack vectors attempted. SEVEN REFUTED or EXHAUSTED + ONE LOW-advisory CE (CE-5b.4.R2-1).

| # | Attack | Result |
|---|---|---|
| 1 | Wording-introduced new inconsistency — R2 introduces the word "variants" at line 21. Does line 25 (Mode 3 entry) or §3.1.3:246 (enum row) use a different / contradictory term for the `hylla-applied` ↔ `hylla-applied-with-tests` relationship? | LOW-ADVISORY CE — see CE-5b.4.R2-1 below. Line 25 uses bare `/` separator: ``**Mode 3 — `hylla-applied` / `hylla-applied-with-tests` (PLANNED FUTURE; post-dogfood only).**`` with no "variants" terminology. §3.1.3:246 lists them as 4 distinct enum tokens with ` / ` separator: ``enum: `read-only-graph` / `shadow-metadata` / `hylla-applied` / `hylla-applied-with-tests` ``. No section uses "variants" as a typed/defined term. `rg -n "variant" SPEC.md` finds the R2 introduction at line 21 (and an unrelated "ADT Variant/Constructor/Pattern" at line 988). R2 line 21 is the SOLE site introducing "variants" terminology for mode 3. This is not a contradiction — line 25's `/` and §3.1.3's enum separator are consistent with "two variants" — but the new term is anchorless: nowhere else in §1.1.3 nor §3.1.3 echoes "variants" as the typed relationship. LOW severity because the term is self-explanatory inline and the absence elsewhere does not produce contradictory readings, only an unanchored term. |
| 2 | "all three modes" still ambiguous — Pedantic reader could argue R2 still slightly off: enum names 4 VALUES that map to 3 MODES. Does the new wording cleanly distinguish "modes" (count = 3) from "enum values" (count = 4)? | REFUTED — Read SPEC.md:21 verbatim: "Three modes are defined; the tuple enum names all three modes, with mode 3 split into two variants — `hylla-applied` and `hylla-applied-with-tests`". The phrase "all three modes" is now explicitly mode-count (3), and "mode 3 split into two variants — `hylla-applied` and `hylla-applied-with-tests`" enumerates the two value-level tokens under mode 3. A correct count-arithmetic falls out: 3 modes total, but mode-3 contributes 2 enum values, yielding 4 enum tokens (= the §3.1.3:246 enum cardinality). The old R1 wording ("names all three") was ambiguous because "three" had no qualifier — modes or enum values? R2 disambiguates by appending "modes" + the mode-3 split clause. Both readings now resolve to the same arithmetic. No residual ambiguity. |
| 3 | MVP scope claim — "MVP ships modes 1 + 2 only". Does anywhere else in SPEC claim MVP ships any part of mode 3? If yes, contradiction. | REFUTED — `rg -n "MVP ships" SPEC.md` returns 1 match (line 21, the R2 line itself). `rg -n "mode.*ship\|ships modes" SPEC.md` returns matches at lines 21 (R2 line), 25 ("Mode 3 is named in this invariant and registered in §3.1.3 so the tuple's API does not change when mode 3 ships" — describes the API-stability rationale, NOT an MVP ship claim), and 27 (extended falsifiable: "a rebuild that ships mode 2 but lacks the shadow-graph engine"). None of these claim MVP ships any part of mode 3. Line 25 explicitly tags Mode 3 as "PLANNED FUTURE; post-dogfood only". §3.1.3:246 default = `read-only-graph` (Mode 1). Mode 3 (both variants) consistently post-dogfood throughout. No contradiction. |
| 4 | R1 preservation — SPEC.md:246 §3.1.3 row unchanged from R1 form. | REFUTED — `git show 9a09ad7 -- SPEC.md` confirms diff is `@@ -18,7 +18,7 @@` exactly 1 insertion + 1 deletion at line 21 only. SPEC.md:246 (§3.1.3 row) not touched by R2. Re-read SPEC.md:246 verbatim: ``\| `capability_tier` \| `capability_tier.file_write_mode` \| enum: `read-only-graph` / `shadow-metadata` / `hylla-applied` / `hylla-applied-with-tests` \| `read-only-graph` \| Sub-axis name + enum values registered here; mode semantics defined in §1.1.3 (landed in DROP_5.4) — mode definitions are NOT inlined here; cross-ref §1.1.3 for semantics \|`` — identical to R1 post-commit form (`effc80d`). R1 enum extension preserved verbatim. |
| 5 | R2 word-count bloat — New wording longer than old. Could be shorter while preserving correctness? Per `[[always-lean-clean-consistent]]`: pick wording that produces cleanest end state. Is QA-recommended verbatim form genuinely cleanest? | REFUTED — Compared R2 wording against the QA R1 falsification's suggested-fix options. R1 CE-5b.4.R1-1 offered TWO option wordings: (a) "Three modes are defined (mode 3 has two named variants); the tuple enum names all four — three modes plus mode 3's tested-variant", OR (b) "Three modes are defined; the tuple enum names all three modes, with mode 3 split into two variants — `hylla-applied` and `hylla-applied-with-tests`". R1 explicitly recommended (b) for minimal-edit-footprint preservation of line 21's "Three modes" framing. R2 adopted (b) verbatim. Option (a) introduces "names all four" framing which contradicts line 21's opening "Three modes" → forces a count-flip mid-sentence; option (b) preserves the count framing and elaborates the mode-3 split inline. An even-shorter form like "Three modes are defined (mode 3 splits into 2 enum variants); MVP ships modes 1 + 2 only..." would drop the explicit value names; pre-naming the variants inline at this anchor matches §1.1.3 style for hard invariants. R2 form is at or near the minimum word count consistent with the falsifiability + naming standards of surrounding §1.1.X invariants. No shorter form found that materially improves clarity. |
| 6 | Cross-droplet regression — `rg "doc\.Document" SPEC.md` = 0; `rg "doc\.Heading" SPEC.md` = 0; `rg "forthcoming GDD-primitives" SPEC.md` = 0 — all R1+R2 absorptions across 5b.1-5b.4 preserved. | REFUTED — `rg -n "doc\.Document\|doc\.Heading\|forthcoming GDD-primitives" SPEC.md` returns 0 matches (exit code 1). All three prior absorption invariants intact: 5b.3 R2 absorption (`doc.Document` → `doc.Doc`; `doc.Heading` dropped) preserved; 5b.4 R1 absorption ("forthcoming GDD-primitives" removed) preserved. No cross-droplet regression. R2 diff (1 line) cannot mechanically affect line 246 or §6.2 area; verified via `git show 9a09ad7 -- SPEC.md` showing only line 21 modified. |
| 7 | Trace coherence — PLAN.md R2 absorption note ↔ BUILDER_WORKLOG.md R2 section ↔ SPEC.md:21 edit all coherent. | REFUTED — Three-way cross-check: (a) PLAN.md:138 "Note (R2 absorption 2026-05-16)" cites SPEC.md:21 as the only edit, names CE-5b.4.R1-1 as the absorption cause, names `[[always-lean-clean-consistent]]` as the wording-selection authority, and quotes the new wording verbatim. (b) BUILDER_WORKLOG.md "Droplet 5b.4 — Round 2" section cites SPEC.md:21 with before/after diff matching `git show 9a09ad7 -- SPEC.md` exactly, references CE-5b.4.R1-1 as cause, and confirms 5/5 ACs. (c) SPEC.md:21 contains the verbatim R2 wording as quoted in PLAN.md and BUILDER_WORKLOG.md. All three artifacts coherent. No drift between plan-citation, builder-citation, and SPEC ground truth. |
| 8 | YAGNI / over-explanation — Variant-naming inline at §1.1.3:21 redundant given §1.1.3:25 already inlines ``Mode 3 — `hylla-applied` / `hylla-applied-with-tests` ``? Or necessary aid for prose flow at that point in the §1.1.3 read? | REFUTED — Line 21 is the count-claim sentence (3 modes vs 4 enum tokens) — without naming the two mode-3 variants inline, a reader at line 21 has no way to know whether "two variants" means two configurations / two states / two enum tokens. The inline naming at line 21 (a) makes the count arithmetic checkable at the count-claim site, (b) matches the falsifiability discipline of surrounding §1.1.X invariants (each falsifiable claim is self-contained at its anchor), (c) does NOT replace the line 25 Mode 3 entry which carries the full semantics (infrastructure, deferred-plan scope, falsifiable extension). The repetition is intentional anchor-completeness, not YAGNI bloat. Line 21 ↔ line 25 form a count-then-semantics pair where both sites independently name the variants. Per §1.1.X invariant style (e.g. §1.1.3 itself bullets out Modes 1/2/3 with re-naming after the introductory paragraph), inline naming at the anchor point is the established convention. Not over-explanation. |

### Counterexamples

**CE-5b.4.R2-1 (LOW advisory) — "variants" terminology introduced at line 21 has no echo elsewhere in §1.1.3 or §3.1.3**

- **Severity:** LOW (does NOT cause R2 FAIL; rolled to orchestrator for follow-up routing — either REFINEMENTS entry or absorption in a future §1.1.3 / §3.1.3 hygiene pass).
- **Where:** SPEC.md:21 — R2 wording introduces "mode 3 split into two variants — `hylla-applied` and `hylla-applied-with-tests`". This is the FIRST and ONLY use of "variants" as a typed relationship between the two mode-3 enum tokens. `rg -n "variant" SPEC.md` returns 2 hits: line 21 (R2 introduction) + line 988 (unrelated: "ADT | `Variant`, `Constructor` (ADT case), `Pattern`" — a different SPEC concept).
- **What:** Line 25 (Mode 3 entry) uses bare ` / ` separator: ``**Mode 3 — `hylla-applied` / `hylla-applied-with-tests` (PLANNED FUTURE; post-dogfood only).**`` — no "variants" terminology. §3.1.3:246 uses ` / ` separator: ``enum: `read-only-graph` / `shadow-metadata` / `hylla-applied` / `hylla-applied-with-tests` `` — no "variants" terminology. The R2 anchor introduces "variants" as the conceptual framing for the `hylla-applied` ↔ `hylla-applied-with-tests` pair, but the framing is not echoed at either of the two natural follow-up sites (line 25 Mode 3 entry, §3.1.3:246 enum row). A reader scanning §1.1.3 sees "two variants" at line 21 and then sees no further use of the term — they must infer from context that "variants" refers to the `/` -separated pair at line 25. This is mild discoverability friction, not a contradiction.
- **Why this is LOW, not MED:** (a) "variants" is self-explanatory inline (the named pair is given on the same line as the term); (b) `/` separator at lines 25 + 246 is naturally read as "alternation between two named tokens", consistent with "variants"; (c) no reader-arithmetic produces a wrong count given the R2 wording; (d) the unanchored term does not produce contradictory readings. The friction is style consistency, not correctness.
- **Why this is NOT 5b.4's fault to fix in scope:** CE-5b.4.R1-1 specifically asked R2 to absorb the count-claim ambiguity at SPEC.md:21 only. Adding "variants" to line 25 and/or §3.1.3:246 would be scope expansion. Per `[[always-lean-clean-consistent]]`: a future hygiene pass either (a) propagates "variants" terminology to line 25 + §3.1.3 row notes, OR (b) revises line 21 to drop "variants" in favor of the existing bare `/` separator convention. Either choice is consistent; R2 cannot pre-empt that decision unilaterally.
- **Suggested fix path (orchestrator follow-up):** options for the future pass:
  - **(a) Propagate**: revise line 25's Mode 3 header to ``**Mode 3 — `hylla-applied` / `hylla-applied-with-tests` variants (PLANNED FUTURE; post-dogfood only).**`` and revise §3.1.3:246 row note to add "(`hylla-applied` and `hylla-applied-with-tests` are mode-3 variants per §1.1.3)".
  - **(b) De-name at line 21**: revise line 21 to drop "variants" — e.g. "Three modes are defined; the tuple enum names all three modes, with mode 3 represented by two enum values (`hylla-applied` and `hylla-applied-with-tests`); MVP ships modes 1 + 2 only..."
  - Recommend (a) for terminology alignment — "variants" carries the right semantic ("alternative forms of a single concept") and is clearer than "two enum values"; the small propagation footprint at line 25 + §3.1.3:246 closes the discoverability gap.
- **Routing:** orchestrator should add to REFINEMENTS.md as a DROP_5b.4-R2-discovered §1.1.3 / §3.1.3 terminology-propagation cleanup, OR queue for a 5c hygiene droplet if 5c covers SPEC consistency, OR defer to a future SPEC-rationalization drop.

### Acceptance criteria re-verification

R2 has no new ACs of its own — it absorbs a LOW advisory from R1. R1 ACs 1-5 must still hold post-R2 (R2 cannot break R1 invariants).

| AC | Criterion | R2 Result |
|---|---|---|
| 1 | `rg "hylla-applied-with-tests" SPEC.md` ≥2 matches | PASS — `rg -n 'hylla-applied-with-tests' SPEC.md` now returns 3 distinct line matches: line 21 (R2 addition), line 25 (§1.1.3 Mode 3 header — pre-existing), line 246 (§3.1.3 enum — from R1). Threshold ≥2 over-satisfied with margin. |
| 2 | `rg "forthcoming GDD-primitives" SPEC.md` = 0 matches | PASS — `rg -n 'forthcoming' SPEC.md` returns 0 matches SPEC-wide. R1 cleanup of stale text preserved through R2. |
| 3 | §3.1.3 table row note references "landed in DROP_5.4" | PASS — Read SPEC.md:246 verbatim contains `"mode semantics defined in §1.1.3 (landed in DROP_5.4)"`. R1 note text preserved through R2 (line 246 not touched by R2). |
| 4 | Enum field format matches surrounding rows; all 4 values present | PASS — Read SPEC.md:246 confirmed ``enum: `read-only-graph` / `shadow-metadata` / `hylla-applied` / `hylla-applied-with-tests` `` with all 4 values backticked + ` / `-separated. 5-column table structure (6 pipes) intact. R2 did not touch §3.1.3. |
| 5 | Builder re-anchored against current §3.1.3 table row position before editing | PASS (R2 vacuously — R2 did not edit §3.1.3; R2 edited §1.1.3:21 and BUILDER_WORKLOG.md documents the pre-edit Read of lines 20-22 around §1.1.3:21 to confirm anchor). |

**AC count: 5/5 PASS (R1 ACs preserved through R2).**

### 5-field certificate

- **Premises:** (a) R2 single-commit (`9a09ad7`) edit to SPEC.md:21 only — `git diff --stat` confirms +1/-1 on SPEC.md; (b) §1.1.3:21 count-claim wording updated from "names all three" → "names all three modes, with mode 3 split into two variants — `hylla-applied` and `hylla-applied-with-tests`"; (c) §1.1.3:25 Mode 3 header and §3.1.3:246 enum row untouched by R2; (d) R1 ACs 1-5 all preserved; (e) R2 absorbs CE-5b.4.R1-1 (LOW from R1 falsification) with QA-recommended option (b) verbatim; (f) one new LOW advisory exposed (CE-5b.4.R2-1) on "variants" terminology being introduced anchorlessly — out-of-R2-scope to propagate; routed to orchestrator.
- **Evidence:** `git show 9a09ad7 --stat` (3 files, +45/-1; SPEC.md = +1/-1); `git show 9a09ad7 -- SPEC.md` (single line 21 diff verbatim showing pre/post wording); Read SPEC.md:20-28 (§1.1.3 lines 21/23/24/25/27 with R2 wording at line 21 + untouched Mode 3 header at line 25); Read SPEC.md:240-249 (§3.1.3 enum row at 246 unchanged from R1 form); `rg -n 'hylla-applied-with-tests' SPEC.md` (3 matches: lines 21 + 25 + 246); `rg -n 'forthcoming' SPEC.md` (0 matches); `rg -n 'variant' SPEC.md` (2 matches: line 21 R2 + line 988 unrelated ADT context); `rg -n 'doc\.Document\|doc\.Heading\|forthcoming GDD-primitives' SPEC.md` (0 matches; cross-droplet regression check clean); Read PLAN.md:122-140 (5b.4 row with R2 absorption note quoting the verbatim new wording); Read BUILDER_WORKLOG.md (5b.4 R2 entry with cause = CE-5b.4.R1-1, before/after diff matching git ground truth, AC verification 5/5 PASS, mage skip rationale, N/A Hylla Feedback).
- **Trace or cases:** 8 attacks attempted (table above). 7 REFUTED with cited evidence. 1 LOW-advisory CE (CE-5b.4.R2-1) on "variants" terminology being introduced at line 21 without echo at lines 25 or 246 — out-of-R2-scope (R2 absorbed CE-5b.4.R1-1 specifically; terminology propagation is a separate hygiene scope). No MED/HIGH unmitigated CE.
- **Conclusion:** **PASS** — R2 cleanly absorbs CE-5b.4.R1-1 with the QA-recommended option (b) wording verbatim. The new wording resolves R1's count-claim ambiguity (3 modes vs 4 enum values) by explicitly naming the mode-3 split inline at the count-claim site. No collateral edits to §3.1.3, §1.1.3:25, or any prior-droplet text; cross-droplet regression checks clean. The new LOW advisory (CE-5b.4.R2-1) is a terminology-propagation friction, not a correctness issue — "variants" is self-explanatory inline and the `/` separator at lines 25 and 246 is naturally read as the alternation the term describes. Droplet 5b.4 R2 closes cleanly; the droplet stays `done`.
- **Unknowns:** None. (CE-5b.4.R2-1 is a known LOW advisory with clear fix-path options and routing recommendation; not an unknown.)

### Hylla Feedback

N/A — R2 review touched non-Go files only (SPEC.md + PLAN.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries were warranted for this markdown-only droplet review.

## Droplet 5b.4 — Round 3 (Falsification)

- **Verdict:** PASS (no unmitigated HIGH/MED CEs; zero LOW advisories)
- **Round:** 3
- **Reviewer:** `go-qa-falsification-agent`
- **Reviewed at:** 2026-05-16
- **Scope:** R3 absorption of CE-5b.4.R2-1 (LOW advisory raised by build-QA falsification R2). Two SPEC edits propagating "variants" terminology: (1) SPEC:25 header gains `(two variants)` parenthetical between `Mode 3` and the em-dash; (2) SPEC:246 §3.1.3 note text extended with clause "`hylla-applied` and `hylla-applied-with-tests` are the two variants of mode 3 per §1.1.3". Commit: `ac60317`. SPEC:21 R2 anchor preserved unchanged.

### Attack execution

Eight attack vectors attempted. EIGHT REFUTED or EXHAUSTED. ZERO counterexamples (HIGH/MED/LOW).

| # | Attack | Result |
|---|---|---|
| 1 | Terminology echo completeness — three sites now use "variants" word, but do they use it CONSISTENTLY enough that a reader parses the same relationship at each site? | REFUTED — Three sites compared verbatim: (a) SPEC:21 "with mode 3 split into two variants — `hylla-applied` and `hylla-applied-with-tests`"; (b) SPEC:25 "Mode 3 (two variants) — `hylla-applied` / `hylla-applied-with-tests`"; (c) SPEC:246 "`hylla-applied` and `hylla-applied-with-tests` are the two variants of mode 3 per §1.1.3". All three use the noun phrase "two variants" (not "variants", not "two variant forms", not "alternatives") — the count + concept-name pair is identical across sites. All three sites name BOTH enum tokens explicitly alongside the term. A reader scanning any of the three sites reaches the same relationship parse: `hylla-applied` and `hylla-applied-with-tests` are the two named members of mode 3's variant set. No consistency gap that produces a different relationship reading. Per `[[always-lean-clean-consistent]]` Rule 6 invoked in the spawn prompt — no role-separation defense needed; the sites genuinely use the same form. |
| 2 | Other sites missed — did R3 propagation miss any OTHER SPEC site that names `hylla-applied` / `hylla-applied-with-tests` or speaks about mode-3 variants without variant-anchoring? | EXHAUSTED — `rg "hylla-applied" SPEC.md` returns exactly 3 matches: lines 21, 25, 246. No fourth site naming the enum tokens exists. `rg "mode 3\|Mode 3" SPEC.md` returns 5 lines: 21, 25, 27 (extended falsifiable: "a rebuild that ships mode 2 but lacks the shadow-graph engine + `graph_edit.*` MCP tools; OR a rebuild that ships mode 3 without a per-language editor adapter" — mode 3 as umbrella concept; does NOT name either variant token), 1329 (§6.11 "This section applies to mode-3 (§1.1.3) edit flows (post-MVP); the formatter and style-linter boundaries apply regardless of whether mode 3 has shipped"; umbrella concept again, no variant-naming), 1342 (§6.11.2 parse-error invariant "This invariant applies in mode 3 only (mode 1 and mode 2 do not touch source files)"; umbrella concept). Lines 27, 1329, 1342 legitimately treat mode 3 as a single umbrella concept (the variants are not distinguished — both apply or neither applies in the operational context); these sites do NOT name the enum tokens and therefore do NOT need variant-anchoring. No missed propagation. |
| 3 | SPEC:25 "(two variants)" implicit-of-mode-3 ambiguous reading — does the parenthetical leave ambiguous WHAT they are variants OF (compared to SPEC:21 "mode 3 split into two variants" / SPEC:246 "two variants of mode 3")? | REFUTED — Read SPEC:25 verbatim: `- **Mode 3 (two variants) — \`hylla-applied\` / \`hylla-applied-with-tests\` (PLANNED FUTURE; post-dogfood only).**`. The parenthetical `(two variants)` is positioned IMMEDIATELY between `Mode 3` and the em-dash separator that introduces the two named enum tokens. Read order forces the binding: `Mode 3` → `(two variants)` → `—` → `\`hylla-applied\`` / `\`hylla-applied-with-tests\``. The two variants are named ONE em-dash away from the parenthetical. There is no syntactic possibility for a reader to bind the parenthetical to anything other than `Mode 3`. The bare parenthetical form is concise without sacrificing the relationship clarity that SPEC:21 + SPEC:246 articulate at greater length. The parenthetical also matches the §1.1.X invariant style of compact tag-then-elaboration headers. No ambiguity. |
| 4 | R2 anchor unchanged — SPEC:21 must be untouched by R3; canonical anchor wording preserved verbatim. | REFUTED — `git show ac60317 --stat` shows SPEC.md = +2/-2 (two single-line replacements at lines 25 + 246; line 21 not in diff). Read SPEC:21 verbatim: `The per-spawn \`file_write_mode\` sub-axis (§3.1.3) governs which write surface is available to an agent within a GDD flow. Three modes are defined; the tuple enum names all three modes, with mode 3 split into two variants — \`hylla-applied\` and \`hylla-applied-with-tests\`; MVP ships modes 1 + 2 only; mode 3 is named as a planned future axis:` — identical to R2 post-commit form (`9a09ad7`). Anchor preserved. |
| 5 | Table cell note bloat — SPEC:246 note column grew; could the same clean-consistent end state be reached with tighter wording (e.g. compact parenthetical inline with the enum cell)? | EXHAUSTED — Tighter alternatives considered: (a) compact inline parenthetical on the enum cell `(hylla-applied/-with-tests are mode-3 variants per §1.1.3)` — saves ~10 chars but breaks `[[always-lean-clean-consistent]]` parallelism (SPEC:21 uses full noun phrase "two variants"; SPEC:25 uses "(two variants)"; squeezing SPEC:246 into a different shape would re-introduce form-asymmetry). (b) Drop the explicit token names in SPEC:246 note ("the two variants of mode 3 per §1.1.3" instead of naming the tokens) — saves more chars but loses the per-site self-containment property (each site independently names the tokens; that property mirrors §1.1.X invariant style where each anchor is self-checkable). The R3-chosen form preserves both terminology parallelism and per-site self-containment. No bloat severe enough to surface as CE. Note column already varies in length across §3.1.3 rows (e.g. SPEC:242 `kinds_deny` note ~280 chars; SPEC:247 `summary_lane` note ~210 chars) — the R3-extended SPEC:246 note is well within the established range. |
| 6 | Cross-droplet regression — R3 must not undo prior absorptions: 5b.4 R1 (`forthcoming GDD-primitives` removed), 5b.3 (`doc.Document` / `doc.Heading` purged), 5b.2 R1+R4 §4.2.1 type families. | REFUTED — `rg "forthcoming GDD-primitives" SPEC.md` = 0 matches (exit code 1); `rg "doc\.Document" SPEC.md` = 0 matches; `rg "doc\.Heading" SPEC.md` = 0 matches. All three prior absorption invariants intact. `git show ac60317 -- SPEC.md` confirms diff confined to lines 25 + 246 only — no edits to §4.2.1 (lines 509-572), §6.2 (lines 995-1001), §3.1.3 rows other than 246, or §1.1.3 lines other than 25. SPEC:25's full Mode 3 prose body (after the variants parenthetical) preserved verbatim from R1+R2 state — Read SPEC:25 confirms the body content `(PLANNED FUTURE; post-dogfood only).** The agent calls structural-edit primitives; Hylla's per-language editor adapter applies the change to the source file, runs the formatter, optionally runs the linter, and returns success or error. The agent never writes raw source. ...` is identical to pre-R3 form. No cross-droplet regression. |
| 7 | Trace coherence — PLAN.md R3 absorption note ↔ BUILDER_WORKLOG.md R3 section ↔ SPEC.md edits all coherent. | REFUTED — Three-way cross-check: (a) PLAN.md:139 "Note (R3 absorption 2026-05-16)" cites SPEC:25 + SPEC:246 as the two edits, names CE-5b.4.R2-1 as the absorption cause, quotes both edits verbatim (SPEC:25 header transformation + SPEC:246 clause insertion). (b) BUILDER_WORKLOG.md "Droplet 5b.4 — Round 3" section cites SPEC:25 + SPEC:246 with before/after diffs that match the PLAN.md citation and `git show ac60317 -- SPEC.md` ground truth exactly; references CE-5b.4.R2-1 as cause; documents pre-edit re-anchor + 6 verification checks all PASS. (c) SPEC.md:25 contains the new `(two variants)` parenthetical and SPEC.md:246 contains the new variant-naming clause as quoted in PLAN.md and BUILDER_WORKLOG.md. All three artifacts coherent. No drift. |
| 8 | Recursive-CE risk — could R3 itself introduce a new asymmetry-creating term that demands R4 propagation? | REFUTED — R3 uses the exact noun phrase "two variants" at both new sites (SPEC:25 `(two variants)`, SPEC:246 `the two variants of mode 3`). The same phrase is the R2 anchor at SPEC:21 (`split into two variants`). No new term introduced. No new concept-name floated. Both R3 edits are echoes-of-anchor, not introductions-of-new-vocabulary. The propagation loop closes at R3 because all three sites now share the same anchoring noun phrase, and no further sites name the enum tokens (per attack 2). The recursive-CE risk is empirically zero — there is no remaining `hylla-applied` / `hylla-applied-with-tests` naming site to propagate to, and the term "two variants" is the canonical phrase already established at the R2 anchor. |

### Counterexamples

None. Eight attack vectors attempted; all eight REFUTED or EXHAUSTED with cited evidence. Zero LOW / MED / HIGH counterexamples to roll to orchestrator.

### Acceptance criteria re-verification

R3 has no new ACs of its own — it absorbs a LOW advisory from R2. R1 ACs 1-5 must still hold post-R3 (R3 cannot break R1 invariants).

| AC | Criterion | R3 Result |
|---|---|---|
| 1 | `rg "hylla-applied-with-tests" SPEC.md` ≥2 matches | PASS — `rg -n 'hylla-applied-with-tests' SPEC.md` returns 3 distinct line matches: line 21 (R2 anchor), line 25 (§1.1.3 Mode 3 header — pre-existing token list, R3 added `(two variants)` parenthetical to surrounding header text but the token names themselves at line 25 unchanged), line 246 (§3.1.3 enum + R3-added variant-naming clause in note column). Threshold ≥2 over-satisfied with margin. |
| 2 | `rg "forthcoming GDD-primitives" SPEC.md` = 0 matches | PASS — `rg -n 'forthcoming' SPEC.md` returns 0 matches SPEC-wide. R1 stale-text removal preserved through R2 + R3. |
| 3 | §3.1.3 table row note references "landed in DROP_5.4" | PASS — Read SPEC.md:246 verbatim contains `"mode semantics defined in §1.1.3 (landed in DROP_5.4)"`. R1 note phrase preserved through R3; R3 inserted variant-naming clause AFTER "landed in DROP_5.4" and BEFORE the existing "mode definitions are NOT inlined here" clause, without disturbing the "landed in DROP_5.4" phrase. |
| 4 | Enum field format matches surrounding rows; all 4 values present | PASS — Read SPEC.md:246 confirmed ``enum: `read-only-graph` / `shadow-metadata` / `hylla-applied` / `hylla-applied-with-tests` `` with all 4 values backticked + ` / `-separated. 5-column table structure (6 pipes) intact. R3 only modified Cell 5 (Notes) content — enum cell (Cell 3) and default cell (Cell 4) untouched. |
| 5 | Builder re-anchored against current §3.1.3 table row + §1.1.3 line 25 position before editing | PASS — BUILDER_WORKLOG.md R3 "Pre-edit re-anchor" section documents Read SPEC.md lines 18-27 (SPEC:21 anchor + SPEC:25 mode-3 bullet) and Read SPEC.md lines 240-250 (SPEC:246 table row); both targets confirmed at expected line numbers before Edit. Builder cited correct line numbers in both before/after diff blocks, matching `git show ac60317 -- SPEC.md` ground truth. |

**AC count: 5/5 PASS (R1 ACs preserved through R3).**

### 5-field certificate

- **Premises:** (a) R3 single-commit (`ac60317`) edits two SPEC.md lines — `git show ac60317 --stat` confirms SPEC.md = +2/-2 (lines 25 + 246 only); (b) SPEC:25 header gains `(two variants)` parenthetical between `Mode 3` and the em-dash; SPEC:246 note text gains variant-naming clause inserted between `landed in DROP_5.4` and `mode definitions are NOT inlined here`; (c) SPEC:21 R2 anchor untouched; (d) R1 ACs 1-5 all preserved; (e) R3 absorbs CE-5b.4.R2-1 (LOW from R2 falsification) with terminology propagation across all three sites; (f) zero new counterexamples surfaced; the variant-relationship terminology is now consistent across SPEC:21 + SPEC:25 + SPEC:246, all using the noun phrase "two variants" and all naming both enum tokens.
- **Evidence:** `git log --oneline -10 -- SPEC.md` shows R3 commit `ac60317 feat(spec): drop 5b.4 r3 propagate variants terminology to §1.1.3 + §3.1.3`; `git show ac60317 --stat` (3 files; SPEC.md = +2/-2); `git show ac60317 -- SPEC.md` (two single-line replacements at lines 25 + 246 verbatim); Read SPEC.md:18-30 (verifying SPEC:21 unchanged, SPEC:25 new `(two variants)` parenthetical present + Mode 3 body unchanged, SPEC:27 falsifiable line unchanged); Read SPEC.md:240-254 (verifying SPEC:246 note clause inserted at correct position; adjacent rows 245 + 247 + 248-253 unchanged); `rg -n 'hylla-applied' SPEC.md` (3 matches: lines 21 + 25 + 246 only — no fourth site exists); `rg -n 'mode 3\|Mode 3' SPEC.md` (5 lines: 21, 25, 27, 1329, 1342; lines 27 + 1329 + 1342 verified as umbrella-concept uses that don't name enum tokens); `rg -n 'forthcoming GDD-primitives\|doc\.Document\|doc\.Heading' SPEC.md` (0 matches; cross-droplet regression check clean); Read PLAN.md:138-140 (R3 absorption note quoting both edits verbatim, naming CE-5b.4.R2-1 as cause); Read BUILDER_WORKLOG.md:679-738 (R3 section with pre-edit re-anchor, before/after diffs matching git ground truth, 6 verification checks all PASS, mage skip rationale, N/A Hylla Feedback).
- **Trace or cases:** 8 attacks attempted (table above). 7 REFUTED + 1 EXHAUSTED (attack 5 — tighter wording alternatives considered, no improvement found that preserves both terminology parallelism and per-site self-containment). Zero LOW / MED / HIGH counterexamples. No new asymmetry-creating terminology introduced (attack 8); recursive-CE risk closed.
- **Conclusion:** **PASS** — R3 cleanly absorbs CE-5b.4.R2-1 by propagating the canonical "two variants" noun phrase from SPEC:21 (R2 anchor) to both natural follow-up sites (SPEC:25 Mode 3 header parenthetical + SPEC:246 §3.1.3 note clause). All three sites now use the same anchoring terminology, name both enum tokens, and resolve to the same relationship parse. R2 anchor preserved verbatim; no collateral edits; cross-droplet regression checks clean; trace coherence verified across PLAN.md + BUILDER_WORKLOG.md + SPEC.md. The CE-rolling-chain (R1 → CE-5b.4.R1-1 → R2 → CE-5b.4.R2-1 → R3) closes at R3 because no further `hylla-applied` / `hylla-applied-with-tests` naming sites exist in SPEC.md and no new terminology was introduced. Droplet 5b.4 R3 closes cleanly; the droplet stays `done`; 5b.4 is fully closed across R1+R2+R3.
- **Unknowns:** None.

### Hylla Feedback

N/A — R3 review touched non-Go files only (SPEC.md + PLAN.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries were warranted for this markdown-only droplet review.

## Droplet 5b.5 — Round 1 (Falsification)

- **Verdict:** FAIL (one MED CE confirmed)
- **Round:** 1
- **Reviewer:** `go-qa-falsification-agent`
- **Reviewed at:** 2026-05-16
- **Scope:** R1 builder added 5 `§1.1.17`/`§7` anchor sentences at SPEC:32 (§1.1.7), SPEC:41 (§1.1.16), SPEC:267 (§3.1.3 Rule 4), SPEC:268 (Rule 5), SPEC:269 (Rule 6). SPEC:271 trust sub-axis SKIPPED per "purely declarative filter-value rules" judgment. PLAN.md droplet 5b.5 row flipped `todo → done`. Commit `1dfeccd`.

### Attack execution

Ten attack vectors attempted: 7 REFUTED, 2 EXHAUSTED, 1 CONFIRMED (MED).

| # | Attack | Result |
|---|---|---|
| 1 | Wording asymmetry — §1.1.7 + §1.1.16 use em-dash sandwich form ("All operation paths in this invariant — X, Y, Z — run per §1.1.17 and §7."); Rules 4/5/6 use bare form ("<Subject> operations run per §1.1.17 and §7."). Should all 5 sites use identical wording form? | REFUTED (NIT logged, LOW) — Pre-existing canonical anchors in SPEC.md use MULTIPLE forms: SPEC:23 simple ("Hylla MCP reads and the reingest pipeline run per §1.1.17 and §7."); SPEC:24 comma-list ("Structural parsing, LSP queries, and shadow write operations run per §1.1.17 and §7."); SPEC:25 em-dash sandwich ("All operation paths in this mode — per-language adapter dispatch, formatter and linter runs, multi-edit atomicity — run per §1.1.17 and §7."); SPEC:308/320/350/420/584/1331 various simple / parenthetical / em-dash-elaboration forms. The SPEC has NO single canonical anchor form — each anchor uses the form that best fits its host paragraph. R1's choice is form-by-fit: invariants describing multi-step operation umbrellas use SPEC:25 sandwich form; single-operation rules use simple form. Per `[[always-lean-clean-consistent]]` Rule 6 — this is NOT a role-separation defense (invariant-vs-rule); the SPEC's PRE-EXISTING anchors already establish that BOTH forms are canonical in different contexts, and R1's choice mirrors the SPEC:25 precedent for sandwich form and the SPEC:308/320/350/420/584 precedent for simple form. Form-by-fit IS the established SPEC convention. LOW NIT logged: a future hygiene pass could harmonize to one form SPEC-wide, but that's a SPEC-wide refactor scope, not a 5b.5 CE. |
| 2 | Terminology drift — §1.1.7 anchor names "schema-rewriting, dynamic kind-filter application, and tools/list generation"; Rule 6 anchor names "Dynamic-schema generation". Are these aliases for the same operation, or different operations? | REFUTED — Both anchors describe the SAME underlying mechanism: the dynamic-schema machinery that strips bound parameters and applies kinds_allow/kinds_deny when generating advertised tool schemas. §1.1.7 decomposes the umbrella into 3 sub-operations (schema-rewriting = DROP_1 §8.5 bound-parameter strip; dynamic kind-filter application = kinds_allow/kinds_deny on schema; tools/list generation = the response surface). Rule 6 uses the umbrella term "Dynamic-schema generation" because Rule 6 sits inside §3.1.3 scope_binding rules where the umbrella IS the operation in context (Rule 6 specifically focuses on the kind-filter application aspect). Neither form invents a new concept — both terms appear in §1.1.7 prose ("dynamic-schema machinery"). A reader cross-checking the two anchors arrives at the same operation via different decomposition depth. No terminology drift; consistent vocabulary at different granularities. |
| 3 | Trust sub-axis skip — Builder skipped SPEC:271 trust sub-axis per "purely declarative filter-value rules" judgment. Read the trust sub-axis block carefully. Are there ANY operation-path descriptions in trust sub-axis rules (reads, writes, validation passes)? | **CONFIRMED — MEDIUM CE (CE-5b.5.R1-1).** Three independent pieces of evidence make the skip judgment unsupportable: (1) **OWNERSHIP_CONTRACT §5 forward-pointer (line 124) explicitly enumerates the trust sub-axis as one of the 7 sites needing anchors**: "*Specific 5.2-build-QA absorption candidates needing §1.1.17 / §7 anchors: §1.1.7 amendment body (structural pipeline), §1.1.16 search-result contract, §1.1.16 graph-nav tunneling contract, §3.1.3 Rule 4 server-side filtering, §3.1.3 Rule 5 graph-nav tunneling, §3.1.3 Rule 6 tools/list forward-contract, §3.1.3 trust sub-axis behavioral rules.*" — the contract identifies 7 sites; builder anchored only 5 of the 7 named ones (Rule 4 + Rule 5 + Rule 6 + §1.1.7 + §1.1.16 = 5; trust sub-axis = 6th un-anchored; the "§1.1.16 graph-nav tunneling contract" is sub-bullet within §1.1.16 anchor so it counts as part of the §1.1.16 anchor). (2) **OWNERSHIP_CONTRACT §6 line 135 mandate** explicitly enumerates "Reads from DGraph or any storage backend" as one of the operation paths that REQUIRES the anchor. The trust sub-axis composition rule (SPEC:277) states "Composition: allowlist AND NOT denylist AND confidence ≥ threshold — all three filters compose." This is a READ-FILTERING operation on edges from DGraph — same operational pattern as Rule 4's "Disallowed kinds and disallowed languages never appear in MCP read results." Rule 4 got the anchor; the trust sub-axis composition rule describes the same kind of server-side read filter at a different axis (algo_provenance / confidence instead of kinds / language) and was skipped. (3) **PLAN.md AC 6 latitude allowed the skip ONLY IF "purely declarative"** ("if trust sub-axis rules describe operation paths (reads, writes), add anchor; if they are purely declarative filter-value rules, skip") — but the composition rule at SPEC:277 is operationally identical to Rule 4 which is anchored, so the "purely declarative" judgment is internally inconsistent (Rule 4 is equally declarative by the same logic, yet anchored). Per `[[always-lean-clean-consistent]]` Rule 6: I am NOT defending the skip via role-separation; the OWNERSHIP_CONTRACT explicitly names the trust sub-axis as in-scope and the SPEC §6 mandate explicitly names "Reads from DGraph" as an obligated path. **Severity rationale: MEDIUM (not HIGH)** — the gap is 1 missed anchor of 7 named sites (14% incomplete coverage); the trust sub-axis filter operations DO mechanically run per §1.1.17 + §7 same as Rule 4, so the unanchored state is a documentation gap not a behavioral defect. **Recommended fix:** R2 adds one anchor sentence at the trust sub-axis block, terse form following Rule 4's pattern, e.g. append to SPEC:277 Composition bullet: "Trust-filtering operations (allowlist match, denylist match, confidence threshold) run per §1.1.17 and §7." OR insert after the bullet list at SPEC:278: "All operation paths in this sub-axis — allowlist filtering, denylist filtering, confidence-threshold filtering — run per §1.1.17 and §7." Per `[[nits-first-class]]`: absorb in 5b.5 R2 (not deferred to REFINEMENTS.md). |
| 4 | AC 1 count over-/under-count — AC 1 expects ≥30 (pre-5b ~25 + 5 anchors). Verify pre-5b baseline. | REFUTED — `rg -c "§1\.1\.17" SPEC.md` returns exactly 30 (verified via fresh rg). Pre-5b baseline of "~25" not directly re-verifiable without git checkout, but R1 builder's +5 delta is confirmed by inspecting `git show 1dfeccd -- SPEC.md`: each of the 5 anchored sites adds exactly one `§1.1.17` mention. Post-R1 count = pre-5b count + 5 = 30. Pre-5b count was 25 (or whatever baseline existed; the delta is the verifiable part). AC 1 PASS regardless of exact baseline value. |
| 5 | Anchor at WRONG site — §3.1.3 has Rules 1-6 + trust sub-axis. Builder anchored only Rules 4/5/6. Are Rules 1, 2, 3 missing anchors that they should have? | REFUTED — Rules 1, 2, 3 describe semantic SET-MEMBERSHIP rules (allow/deny semantics, hierarchical vs literal). Rule 1: "Empty allow + empty deny = unrestricted" (open-world default semantic). Rule 2: "Allow restricts the universe; deny excludes... literal-name overlap is a CONFIG-ERROR" (set-membership semantics + fail-loud validation). Rule 3: "Allow is HIERARCHICAL... deny is LITERAL" (set-propagation semantics). None of these describe operational dispatch — no concurrent path, no LLM/DB call, no multi-stage pipeline. They are CONFIGURATION-VALIDATION rules, not OPERATION paths. OWNERSHIP_CONTRACT §6 line 134-145 mandate enumerates 11 operation-path categories (reads, writes, LLM dispatch, structural parsing, LSP query, cascade walking, ingest pipeline, doc enrichment, algorithm registry, shadow ops, multi-graph dispatch); none apply to Rules 1-3. Rule 4 ("server-side filtering operations"), Rule 5 ("graph-nav tunneling"), Rule 6 ("Dynamic-schema generation operations") ARE operation paths. Builder correctly identified the 3 operation-path rules and anchored them; Rules 1-3 legitimately don't need anchors. Per `[[always-lean-clean-consistent]]` Rule 6 — this is NOT a role-separation defense; the OWNERSHIP_CONTRACT §6 mandate explicitly enumerates the obligated paths and Rules 1-3 don't fit any category. |
| 6 | AC 5 anchor-only discipline — Each anchor must NOT re-state §1.1.17 invariant text. Check each anchor. Are the inline operation lists in §1.1.7 / §1.1.16 anchors effectively re-stating §1.1.17's enumeration? | REFUTED — §1.1.17 enumerates: "Structural ingestion (parsing, AST extraction, graph building), LLM enrichment (concept extraction, summarization, embedding), DB reads, DB writes, doc/paper enrichment, multi-graph/multi-artifact concurrent dispatch, and consumer-tuple-spawned operations." The new §1.1.7 anchor enumerates: "schema-rewriting, dynamic kind-filter application, and tools/list generation" — these are CONSUMER-FACING MCP operations, NOT in §1.1.17's enumeration. The new §1.1.16 anchor enumerates: "search-result filtering, graph-nav tunneling, and write-op scope enforcement" — also consumer-facing MCP operations not in §1.1.17's list. The anchors NAME the operations local to their host invariant; they do NOT re-state §1.1.17's enumeration of structural/LLM/DB operations. AC 5 satisfied. Rules 4/5/6 simple-form anchors similarly name only their host rule's operation, no §1.1.17 text echoed. |
| 7 | Cross-droplet regression — verify prior absorptions intact post-R1. | REFUTED — `rg "forthcoming GDD-primitives" SPEC.md` = 0 matches (5b.4 R1 absorption preserved). `rg "doc\.Document" SPEC.md` = 0 matches (5b.3 absorption preserved). `rg "doc\.Heading" SPEC.md` = 0 matches (5b.3 absorption preserved). `rg "hylla-applied-with-tests" SPEC.md` = 3 matches at SPEC:21 + SPEC:25 + SPEC:246 (5b.4 R1+R2+R3 absorptions preserved). `rg "split into two variants" SPEC.md` = 1 match at SPEC:21 (R2 anchor preserved). `rg "two variants" SPEC.md` = 3 matches at SPEC:21 + SPEC:25 + SPEC:246 (R3 propagation preserved). All cross-droplet invariants intact. `git show 1dfeccd --stat` confirms R1 only modified SPEC.md (+5/-5 confined to the 5 anchor sites). |
| 8 | Trace coherence — PLAN.md droplet 5b.5 row state-flip ↔ BUILDER_WORKLOG.md R1 section ↔ SPEC.md anchor edits all coherent. | REFUTED — Three-way cross-check: (a) PLAN.md droplet 5b.5 row state: `done` (per Read PLAN.md:148 "State: done"); (b) BUILDER_WORKLOG.md "Droplet 5b.5 — Round 1" section cites the 5 anchor edits at SPEC:32 + 41 + 267-269 with line-by-line edit table matching `git show 1dfeccd -- SPEC.md` ground truth exactly; cites Trust sub-axis SKIP with rationale; 6/6 AC verification table; (c) SPEC.md:32 + 41 + 267-269 contain the exact anchor wording quoted in BUILDER_WORKLOG.md. Three artifacts coherent. |
| 9 | §7 vs §1.1.17 reference order — All 5 anchors use "§1.1.17 and §7" form. Is there a SPEC convention for which order to cite when both? | REFUTED — `rg -n "§1\.1\.17 and §7\|§7 and §1\.1\.17" SPEC.md` returns ZERO matches for "§7 and §1.1.17" order; ALL pre-existing anchors (SPEC:23, 24, 25, 308, 320, 350, 420, 584, 1331) use "§1.1.17 and §7" order. R1's 5 new anchors all follow the established "§1.1.17 and §7" order. Convention preserved. |
| 10 | Other SPEC-wide sites that should have anchors but don't — beyond row 80's enumerated 7 sites, are there other §1.1.X invariants describing operation paths but lacking anchors? | EXHAUSTED — Row 80 scope is the explicit boundary of 5b.5 (per OWNERSHIP_CONTRACT §5 forward-pointer + planner PLAN.md droplet 5b.5 scope). 5b.5 is NOT a SPEC-wide anchor sweep; it's a retroactive absorption of the specific 7 sites named by OWNERSHIP_CONTRACT. A SPEC-wide audit for missing anchors elsewhere would be scope creep beyond row 80. Quick survey of remaining §1.1.X invariants confirms most are EITHER (a) configuration / contract declarations that don't describe operation paths (§1.1.1 transport, §1.1.4 primitives, §1.1.5 hex arch, §1.1.6 consumer-gating, §1.1.8 semver, §1.1.9 license, §1.1.10 clean-slate, §1.1.12 binary shape, §1.1.13 SQLite-never, §1.1.15 config-cascade, §1.1.18 slug-stability), OR (b) DO describe operation paths and ARE candidates for a future SPEC-wide anchor sweep (§1.1.2 polyglot parsing — could anchor "parsing runs per §1.1.17"; §1.1.11 LSP-required — could anchor "LSP cross-file resolution runs per §1.1.17"; §1.1.14 never-runs-tests — describes operation paths). Those are outside 5b.5 scope per OWNERSHIP_CONTRACT row 80 explicit-7-site enumeration; orchestrator may queue a post-DROP_5 SPEC-wide anchor sweep but 5b.5 is not the right scope. Logged as ROUTING ITEM (no CE; orchestrator decides whether to spawn a post-5 hygiene drop). |

### Counterexamples

**One CONFIRMED MEDIUM CE; one LOW NIT logged; one ROUTING ITEM logged. Zero HIGH unmitigated CEs.**

- **CE-5b.5.R1-1 (MEDIUM)** — Trust sub-axis (SPEC:271-278) is missing the §1.1.17/§7 anchor that OWNERSHIP_CONTRACT §5 (line 124) explicitly enumerates as in-scope for 5b.5. The R1 skip judgment "purely declarative filter-value rules" is internally inconsistent: OWNERSHIP_CONTRACT §6 (line 135) explicitly enumerates "Reads from DGraph" as an obligated anchor path, and the trust sub-axis composition rule at SPEC:277 ("allowlist AND NOT denylist AND confidence ≥ threshold — all three filters compose") describes server-side READ filtering on edges from DGraph — operationally identical to Rule 4 ("Disallowed kinds and disallowed languages never appear in MCP read results") which IS anchored. Same operational pattern at a different filter axis; same anchor obligation. Recommended R2 absorption: append one anchor sentence at SPEC:277 or after the bullet list at SPEC:278, terse form. Per `[[nits-first-class]]`: absorb in 5b.5 R2, not REFINEMENTS.md.
- **NIT-5b.5.R1-A (LOW)** — Anchor wording form is mixed across the 5 R1 sites (em-dash sandwich at §1.1.7/§1.1.16; simple at Rules 4/5/6). SPEC has NO single canonical anchor form (pre-existing anchors use simple + comma-list + em-dash-sandwich + parenthetical forms). R1's form-by-fit IS the established SPEC convention. Logged as LOW advisory: a SPEC-wide harmonization pass (out of 5b.5 scope) could pick one canonical form.
- **ROUTING ITEM 5b.5.R1-B** — §1.1.2 (polyglot parsing), §1.1.11 (LSP-required), §1.1.14 (never-runs-tests) describe operation paths but lack §1.1.17/§7 anchors. OWNERSHIP_CONTRACT row 80 scope is the explicit 7-site list; SPEC-wide audit is out of 5b.5 scope. Orchestrator decides whether to queue a post-DROP_5 SPEC-wide anchor sweep.

### Acceptance criteria re-verification

| AC | Criterion | R1 Result |
|---|---|---|
| 1 | `rg "§1\.1\.17" SPEC.md` count ≥ 30 (pre-5b ~25 + 5 anchors) | PASS — Fresh `rg -c "§1\.1\.17" SPEC.md` returns 30. Builder's +5 delta confirmed via `git show 1dfeccd -- SPEC.md` (each of 5 sites adds one new mention). |
| 2 | §1.1.16 prose includes `§1.1.17`/`§7` reference | PASS — Read SPEC:41 confirms `All operation paths in this invariant — search-result filtering, graph-nav tunneling, and write-op scope enforcement — run per §1.1.17 and §7.` present in the §1.1.16 invariant prose. |
| 3 | §1.1.7 prose includes `§1.1.17`/`§7` reference | PASS — Read SPEC:32 confirms `All operation paths in this invariant — schema-rewriting, dynamic kind-filter application, and tools/list generation — run per §1.1.17 and §7.` present in the §1.1.7 invariant prose. |
| 4 | §3.1.3 Rules 4, 5, 6 each include `§1.1.17`/`§7` reference | PASS — Read SPEC:267-269 confirms each rule has its own appended anchor (Rule 4: `Server-side filtering operations run per §1.1.17 and §7.`; Rule 5: `Graph-nav tunneling operations run per §1.1.17 and §7.`; Rule 6: `Dynamic-schema generation operations run per §1.1.17 and §7.`). |
| 5 | No anchor re-states §1.1.17 invariant text | PASS — Per attack 6 analysis: the inline operation lists in §1.1.7/§1.1.16 anchors enumerate CONSUMER-FACING MCP operations (schema-rewriting, graph-nav tunneling, etc.), not §1.1.17's STRUCTURAL/LLM/DB operations. Simple-form anchors at Rules 4/5/6 name only the host rule's operation. No restatement. |
| 6 | Builder re-anchored against current positions before editing | PASS — BUILDER_WORKLOG.md "Line re-anchoring" section documents re-found line positions (§1.1.7=32, §1.1.16=41, Rules 4/5/6=267/268/269, Trust=271). Cited line numbers in edits match `git show 1dfeccd -- SPEC.md` ground truth. |

**AC count: 6/6 PASS for the 5 anchored sites.** AC coverage on the trust sub-axis SKIP decision is the locus of CE-5b.5.R1-1 — the SKIP was permitted by PLAN.md scope text but the judgment ("purely declarative") is contradicted by OWNERSHIP_CONTRACT §5 + §6 mandate. The ACs themselves don't explicitly enumerate the trust sub-axis as a required site; the gap is at the planner-vs-OWNERSHIP_CONTRACT layer, propagated through to the build.

### 5-field certificate

- **Premises:** (a) R1 builder edits cleanly add 5 anchor sentences at 5 distinct SPEC sites per planner PLAN.md scope; (b) all 6 ACs verifiable PASS for the 5 anchored sites; (c) the SKIP decision on SPEC:271 trust sub-axis is permitted by PLAN.md AC 6 latitude ("if purely declarative filter-value rules, skip") BUT contradicted by OWNERSHIP_CONTRACT §5 line 124 explicit-7-site enumeration AND §6 line 135 "Reads from DGraph" mandate; (d) no cross-droplet regression; (e) trace coherence verified; (f) §7 vs §1.1.17 ordering convention preserved.
- **Evidence:** `git show 1dfeccd --stat` (SPEC.md = +5/-5; BUILDER_WORKLOG.md = +62/-0; PLAN.md = +1/-1); `git show 1dfeccd -- SPEC.md` (5 single-line replacements at SPEC:32, 41, 267, 268, 269 verbatim); Read SPEC.md:15-43 (§1.1.X invariants 1-18 surveyed for operation-path obligation); Read SPEC.md:255-280 (§3.1.3 Rules 1-6 + trust sub-axis blocks); Read SPEC.md:23-25 (Mode 1/2/3 anchor wording precedent); Read SPEC.md:308/320/350/420/584/1331 (other pre-existing anchor wording precedents); `rg -c "§1\.1\.17" SPEC.md` (30); `rg "§7 and §1\.1\.17\|§1\.1\.17 and §7" SPEC.md` (10 matches all in "§1.1.17 and §7" order; 0 in reverse order); `rg "forthcoming GDD-primitives\|doc\.Document\|doc\.Heading" SPEC.md` (0 matches; cross-droplet regression clean); `rg "hylla-applied-with-tests\|two variants" SPEC.md` (3 each; 5b.4 invariants preserved); Read OWNERSHIP_CONTRACT.md:115-150 (§5 forward-pointer + §6 cross-ref discipline mandate); Read PLAN.md:143-167 (droplet 5b.5 scope text + ACs); Read BUILDER_WORKLOG.md:742-798 (R1 builder section).
- **Trace or cases:** 10 attacks attempted. 7 REFUTED with cited evidence (attacks 1, 2, 4, 5, 6, 7, 8, 9 — wait, 8 listed; recount: 1 NIT-logged, 2 REFUTED, 4 REFUTED, 5 REFUTED, 6 REFUTED, 7 REFUTED, 8 REFUTED, 9 REFUTED = 8 REFUTED). 1 EXHAUSTED with routing item logged (attack 10). 1 CONFIRMED MEDIUM CE (attack 3 — trust sub-axis skip judgment contradicted by OWNERSHIP_CONTRACT §5+§6 mandate). One LOW NIT logged (attack 1 — wording form mixed but each form has SPEC precedent).
- **Conclusion:** **FAIL** — CE-5b.5.R1-1 (MEDIUM, trust sub-axis missing required anchor) is a confirmed counterexample against the implicit claim that 5b.5 completes the OWNERSHIP_CONTRACT row 80 obligation. The 5 anchored sites are correctly anchored; the 6th obligated site (trust sub-axis) is unanchored despite OWNERSHIP_CONTRACT §5 explicit enumeration AND §6 "Reads from DGraph" mandate. Builder followed PLAN.md latitude correctly, but PLAN.md AC 6 "if purely declarative, skip" was a contradictory escape hatch given the OWNERSHIP_CONTRACT mandate; the judgment "purely declarative" doesn't survive scrutiny when Rule 4 (anchored) is operationally identical. **Recommended R2 fix:** absorb one additional anchor sentence at SPEC:277 Composition bullet or after SPEC:278, terse form following Rule 4 / Rule 5 / Rule 6 pattern. Per `[[nits-first-class]]` — absorb in 5b.5 R2; do NOT defer to REFINEMENTS.md.
- **Unknowns:** None. (CE-5b.5.R1-1 is a confirmed counterexample with clear evidence chain; NIT-5b.5.R1-A is LOW advisory with no actionable fix in 5b.5 scope; ROUTING ITEM 5b.5.R1-B is explicit orchestrator routing for post-5 SPEC-wide audit decision.)

### Hylla Feedback

N/A — R1 review touched non-Go files only (SPEC.md + PLAN.md + BUILDER_WORKLOG.md + OWNERSHIP_CONTRACT.md are markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted for this markdown-only droplet review.

## Droplet 5b.5 — Round 2 (Falsification)

- **Verdict:** PASS (zero HIGH/MED CEs; 3 LOW advisories logged for orchestrator routing)
- **Round:** 2
- **Reviewer:** `go-qa-falsification-agent`
- **Reviewed at:** 2026-05-16
- **Scope:** R2 builder absorbed CE-5b.5.R1-1 (MEDIUM, FORCED) by anchoring trust sub-axis at SPEC:280; ROUTING-B extension anchored §1.1.2 at SPEC:18 and §1.1.11 at SPEC:36; §1.1.14 audited and skipped per "purely declarative prohibition" judgment. R1 anchor sites at SPEC:32/41/267/268/269 preserved unchanged. Commit `27007af`.

### Attack execution

Ten attack vectors attempted per orchestrator spawn-prompt enumeration: 6 REFUTED, 1 EXHAUSTED, 3 LOW-ADVISORY (no CONFIRMED HIGH/MED CEs).

| # | Attack | Result |
|---|---|---|
| 1 | §1.1.14 skip judgment — Builder skipped §1.1.14 per "purely declarative prohibition" judgment. Verify: does §1.1.14 ONLY describe what Hylla MUST NOT do, or does the linter integration sentence ("Hylla's linter integration (§6.11) reports parse errors and optionally invokes consumer-configured style linters") describe an operation path that should be anchored? | LOW ADVISORY — §1.1.14 IS primarily prohibition ("Hylla MUST NOT run tests"). The linter-integration sentence is a cross-reference to §6.11 (NOT a new operation introduced at §1.1.14). §6.11 is the canonical home for linter dispatch operations AND has 3 anchors at SPEC:1333, 1344, 1356 ("All formatting and linting operations that shell out to external tools or make LSP queries run per §1.1.17 and §7"; "Parse-error detection uses the same concurrent structural parsing path per §1.1.17 and §7"; "formatter dispatch + linter dispatch + parse-error structural parsing all run per §1.1.17 (Concurrent-by-construction) and §7 (Execution Model)"). The §1.1.14 skip judgment is DEFENSIBLE under the established "anchor at the operation's canonical home, not at every cross-reference" SPEC pattern (compare §1.1.3 which anchors the mode-1/2/3 file-write operations inline because §3.1.3 sub-axis registry doesn't carry them; vs §1.1.14 which references §6.11 where the linter operation IS canonical and IS anchored). Per `[[always-lean-clean-consistent]]` Rule 6: NOT defending via role-separation; the linter operation lives at §6.11 and is anchored there — adding a parallel anchor at §1.1.14 would be redundant cross-citation. **However**: a strict reading of OWNERSHIP_CONTRACT §6 "Reads from DGraph or any storage backend... linter dispatch... formatter dispatch" mandate enumeration could argue every cross-reference site needs its own anchor. **LOW ADVISORY (5b.5.R2-A)**: orchestrator may queue a post-DROP_5 hygiene pass to harmonize anchor-at-cross-ref-site vs anchor-at-canonical-home policy. Not a 5b.5 R2 CE — the §6.11 canonical anchor covers the linter operation. |
| 2 | OTHER §1.1.X invariants missed — R1 falsification flagged §1.1.2/§1.1.11/§1.1.14 explicitly; R2 anchored 2 of 3. Walk §1.1.1 through §1.1.19 systematically; are there OTHER §1.1.X invariants outside R1/R2 scope that describe operation paths and lack anchors? | LOW ADVISORY — Systematic walk of §1.1.1 through §1.1.18 (note: §1.1.19 not yet present; pinned for 5b.6): §1.1.1 (stdio transport — declaration, not op), §1.1.2 (anchored R2), §1.1.3 (Mode 1/2/3 anchors at SPEC:23/24/25; inv body itself is declarative), §1.1.4 (primitives-not-policy, code-branch prohibition — not op), §1.1.5 (hexagonal arch structure — not op), §1.1.6 (consumer-choice declaration — not op), §1.1.7 (anchored R1), §1.1.8 (semver — not op), §1.1.9 (license — not op), §1.1.10 (clean-slate process — not op), §1.1.11 (anchored R2), §1.1.12 (packaging — not op), §1.1.13 (SQLite-never prohibition — not op), §1.1.14 (test-prohibition; linter cross-ref → §6.11 anchored — see attack 1), §1.1.15 (TOML canonical config; describes "Writing config requires editing TOML files + running `hylla.config.reload` (§5.11)" — IS operational; anchored at §3.1.15 cross-ref via SPEC:310/322/352 but NOT at §1.1.15 itself), §1.1.16 (anchored R1), §1.1.17 (THE anchor target), §1.1.18 (slug stability — VALUE-invariant: "slug is NEVER re-assigned"; cross-ref to §6.9 names operational mechanism but §6.9 does NOT have an anchor — slug derivation is operational but unanchored). **Findings**: (a) §1.1.15 + §1.1.18 both describe operation paths in cross-ref form to §3.1.15 and §6.9 respectively; §3.1.15 anchors, §6.9 does NOT; (b) by the same anchor-at-canonical-home logic that defends §1.1.14's skip, §1.1.15 is defensible (§3.1.15 anchors); §1.1.18's slug-derivation operation at §6.9 is genuinely unanchored. **LOW ADVISORY (5b.5.R2-B)**: §6.9 slug-derivation operation path (deterministic derivation, cached-slug lookup, alias-edge emission on rename) lacks §1.1.17/§7 anchor. NOT in 5b.5 row 80 scope NOR ROUTING-B scope (row 80 explicitly enumerates only §1.1.7/§1.1.16/§3.1.3 Rules 4-6/trust; ROUTING-B explicitly enumerates only §1.1.2/§1.1.11/§1.1.14). Orchestrator may queue a post-DROP_5 SPEC-wide anchor sweep. Not a 5b.5 R2 CE. |
| 3 | Trust sub-axis anchor placement — anchor sentence at SPEC:280 sits AFTER the trust sub-axis bullet list (ends 278), BEFORE the §3.1.4 heading (begins 282). Verify structural soundness — could it be misread as belonging to §3.1.4? | REFUTED — Read SPEC.md:269-282 confirms layout: SPEC:278 = last trust bullet (`Fail-loud overlap rule`); SPEC:279 = blank line; SPEC:280 = anchor paragraph (`Trust-filtering operations (allowlist match, denylist match, confidence threshold) run per §1.1.17 and §7.`); SPEC:281 = blank line; SPEC:282 = §3.1.4 bullet (`- **§3.1.4 Hexagonal architecture, interface-first ports.** ...`). The anchor sits at column 0 (paragraph form), distinct from the bullet form of §3.1.4. Topical content ("Trust-filtering operations") visually associates with the `#### trust sub-axis behavioral rules` heading at SPEC:271. A reader scanning §3.1.4 (Hexagonal architecture port-decoupling — unrelated topic) would not misattribute the trust-filtering anchor to §3.1.4. Placement is structurally sound. |
| 4 | §1.1.2 / §1.1.11 anchor wording specificity — §1.1.2 names "grammar registration, structural mapping, AST extraction"; §1.1.11 names "LSP query and dep-edge resolution". Are these enumerations complete relative to the invariants' actual operational coverage? | LOW ADVISORY — §1.1.2 anchor lists 3 operations that comprehensively cover the §1.1.2 invariant body ("tree-sitter grammar registry... per-language structural mapper... language-neutral DTOs" → grammar registration / structural mapping / AST extraction). Complete coverage. §1.1.11 anchor names "LSP query and dep-edge resolution" but §1.1.11 body also describes "Grammar-walk-fallback exists for languages where no LSP is available, with reduced precision on cross-file resolution" — grammar-walk-fallback IS an operation when LSP is absent. The anchor does NOT enumerate grammar-walk-fallback. **Note**: grammar-walk is the same parser operation already anchored at §1.1.2 (`structural mapping, AST extraction`); fallback is a routing decision, not a separate operation class. The omission is defensible — anchoring twice would be cross-citation redundancy. **LOW ADVISORY (5b.5.R2-C)**: a maximally-strict enumeration would name "LSP query, dep-edge resolution, and grammar-walk fallback" — but this overlaps with §1.1.2's anchor. Form-by-fit acceptable. Orchestrator decides whether harmonization pass is warranted. |
| 5 | R1 anchor preservation — SPEC:32/41/267/268/269 anchor sentences UNCHANGED by R2. Verify each is byte-identical to R1 form. | REFUTED — `git show 27007af -- SPEC.md` confirms R2 diff touched ONLY lines 18 (§1.1.2), 36 (§1.1.11), and added new line at 280 (trust sub-axis insert). Independent rg verification: `rg -n "All operation paths in this invariant — schema-rewriting"` matches at SPEC:32; `rg -n "All operation paths in this invariant — search-result filtering"` matches at SPEC:41; `rg -n "Server-side filtering operations run per"` matches at SPEC:267; `rg -n "Graph-nav tunneling operations run per"` matches at SPEC:268; `rg -n "Dynamic-schema generation operations run per"` matches at SPEC:269. All 5 R1 anchor sentences present at their R1 line numbers (unchanged because R2's edits were inline insertions in different sections). Byte-identity confirmed. |
| 6 | Cross-droplet regression — `rg "forthcoming GDD-primitives"` = 0; `rg "doc\.Document"` = 0; `rg "doc\.Heading"` = 0; `rg "hylla-applied-with-tests"` count ≥ 3; SPEC:21 "split into two variants" preserved; SPEC:25 "(two variants)" preserved. | REFUTED — All checks PASS via fresh rg: `rg -n "forthcoming GDD-primitives" SPEC.md` = 0 matches (5b.4 R1 absorption preserved); `rg -n "doc\.Document" SPEC.md` = 0 matches (5b.3 absorption preserved); `rg -n "doc\.Heading" SPEC.md` = 0 matches (5b.3 absorption preserved); `rg -c "hylla-applied-with-tests" SPEC.md` = 3 (SPEC:21 + SPEC:25 + SPEC:246 — 5b.4 R1+R2+R3 preserved); `rg -n "split into two variants" SPEC.md` = 1 match at SPEC:21 (5b.4 R2 preserved); `rg -n "two variants" SPEC.md` = 3 matches at SPEC:21 + SPEC:25 + SPEC:246 (5b.4 R3 propagation preserved). All cross-droplet invariants intact. |
| 7 | Wording form parallelism — R2 anchors use bare simple form; R1 added 2 em-dash sandwich + 3 bare simple. Post-R2 totals: 2 em-dash sandwich (§1.1.7, §1.1.16) vs 6 bare simple (§1.1.2, §1.1.11, Rule 4, Rule 5, Rule 6, trust sub-axis). Asymmetry is now MORE skewed than R1's 2 vs 3. Surface as CE for orchestrator's harmonization decision per orchestrator's spawn-prompt directive. | LOW ADVISORY — Orchestrator directive REQUIRED surfacing this. Post-R2 wording-form distribution: 2 em-dash sandwich + 6 bare simple within 5b.5 R1+R2 scope; broader SPEC-wide anchor inventory (per R1 falsification attack 1 evidence) uses MULTIPLE forms: SPEC:23 simple, SPEC:24 comma-list, SPEC:25 em-dash sandwich, SPEC:308 simple, SPEC:310 simple, SPEC:320 simple, SPEC:322 simple, SPEC:350 simple, SPEC:352 simple, SPEC:420 simple, SPEC:584 simple, SPEC:586 simple, SPEC:1331 simple, SPEC:1333 simple, SPEC:1344 simple, SPEC:1356 elaborate-with-parentheticals. The SPEC's PRE-EXISTING convention IS form-mixed; bare simple is the dominant existing form. R2's bare-simple choices ALIGN with the dominant pre-existing convention. The em-dash sandwich at §1.1.7/§1.1.16 (R1) is the outlier — it follows SPEC:25's precedent (Mode 3 invariant prose) for invariants with multi-step operation umbrellas. Per `[[always-lean-clean-consistent]]` Rule 6: NOT defending via "invariant-vs-rule" role-separation; the SPEC convention IS form-mixed by design and the bare-simple form is dominant SPEC-wide. **LOW ADVISORY (5b.5.R2-D)**: a SPEC-wide harmonization pass could pick one canonical form (likely bare simple since it's dominant), but this is a SPEC-wide refactor scope NOT a 5b.5 CE. Orchestrator decides routing — REFINEMENTS.md entry for post-DROP_5 SPEC-hygiene pass OR accept as-is. Not blocking 5b.5 R2 close. |
| 8 | Trace coherence — PLAN.md R2 absorption note ↔ BUILDER_WORKLOG.md R2 section ↔ SPEC.md R2 edits all coherent. Audit table in BUILDER_WORKLOG.md correctly documents §1.1.2 = anchored, §1.1.11 = anchored, §1.1.14 = skipped. | REFUTED — Three-way cross-check: (a) PLAN.md droplet 5b.5 scope block at line 161 reads "Note (R2 absorption 2026-05-16): CE-5b.5.R1-1 (MEDIUM, FORCED) absorbed — trust sub-axis anchor added at SPEC:280 (`Trust-filtering operations (allowlist match, denylist match, confidence threshold) run per §1.1.17 and §7.`). R1 skip judgment was incorrect; trust filtering is server-side read filtering, operationally identical to Rule 4. ROUTING-B scope extension: §1.1.2 anchored... §1.1.11 anchored... §1.1.14 skipped (purely declarative prohibition...)." Coherent. (b) BUILDER_WORKLOG.md `## Droplet 5b.5 — Round 2` section (line 802) cites cause CE-5b.5.R1-1, files touched (SPEC.md + PLAN.md + BUILDER_WORKLOG.md), 4-row edit table at lines 837-842 documenting trust sub-axis = ANCHORED (FORCED), §1.1.2 = ANCHORED (ROUTING-B), §1.1.11 = ANCHORED (ROUTING-B), §1.1.14 = SKIPPED (ROUTING-B), 8-row AC verification table at lines 848-857 all PASS, §1.1.14 skip rationale paragraph at line 833 explicit. Coherent. (c) SPEC.md ground truth: `git show 27007af -- SPEC.md` confirms exact 3 edits — line 18 (§1.1.2) gets new sentence inserted before `*Falsifiable:*`, line 36 (§1.1.11) gets new sentence inserted before `*Falsifiable:*`, line 280 inserts new anchor paragraph after blank line 279. Three artifacts coherent. |
| 9 | Trust sub-axis composition rule completeness — builder's anchor enumerates "allowlist match, denylist match, confidence threshold" as the three operations. Read trust sub-axis SPEC content (SPEC:273-278). Are those the actual three trust filter operations, or did the anchor miss/add operations? | REFUTED — Trust sub-axis bullets at SPEC:273-278: Empty allowlist + empty denylist = trust all (DEFAULT semantic, not a runtime operation — open-world default applies); Non-empty allowlist (allowlist match operation ✓); Non-empty denylist (denylist match operation ✓); Threshold (confidence threshold filter operation ✓); Composition (AND of the three filters — composition is the application of all three, not a 4th operation); Fail-loud overlap rule (config-error at tuple-validate time — config-VALIDATE-time op, not read-time op; §3.1.15 "no validation rules run in MVP" means there are no runtime validation operations in MVP scope). Anchor's 3-operation enumeration covers the 3 read-time filter operations completely. Composition is the umbrella, not a 4th op. Fail-loud is config-time, not read-time (and not implemented in MVP). Anchor complete for read-time operations. |
| 10 | Recursive-CE chain — R2 introduces 3 new anchors. Each could itself be the subject of a future CE if incomplete or asymmetric. Look for any R2-introduced asymmetry that would force R3. | EXHAUSTED — Three potential R3-triggering surfaces identified, all logged as LOW ADVISORY (none rise to CONFIRMED CE level): (1) attack 1 — §1.1.14 skip vs canonical-home anchor policy (5b.5.R2-A); (2) attack 4 — §1.1.11 anchor doesn't enumerate grammar-walk-fallback (5b.5.R2-C); (3) attack 7 — bare-simple-form dominance vs em-dash-sandwich outlier (5b.5.R2-D). All three are SPEC-wide hygiene concerns, not 5b.5 R2 correctness defects. The R2 anchors themselves are wording-complete, structurally placed, and topically coherent with their host invariants. Per `[[always-lean-clean-consistent]]` Rule 6 + nits-first-class memory: LOW advisories route to orchestrator for post-DROP_5 SPEC-hygiene decision; they do NOT force R3 absorption because (a) they exist SPEC-wide as pre-existing forms NOT introduced by R2, and (b) R2 anchors align with the dominant pre-existing convention. Zero R2-introduced asymmetry that breaks the established SPEC pattern. |

### Counterexamples

**Zero CONFIRMED HIGH/MED CEs. Three LOW advisories logged for orchestrator routing.**

- **LOW ADVISORY 5b.5.R2-A** — §1.1.14 skip rationale ("purely declarative prohibition") is defensible under canonical-home anchor policy (linter operation anchored at §6.11), but a strict reading of OWNERSHIP_CONTRACT §6 cross-ref discipline could argue cross-reference sites need their own anchors. Not blocking 5b.5 close. Orchestrator may queue post-DROP_5 hygiene pass for anchor-at-canonical-home vs anchor-at-cross-ref-site policy harmonization.
- **LOW ADVISORY 5b.5.R2-B** — §6.9 hierarchical-ID slug-derivation operation path (deterministic slug derivation, cached-slug lookup, alias-edge emission on rename) lacks §1.1.17/§7 anchor. §1.1.18 cross-references §6.9 for the operational mechanism. NOT in 5b.5 row 80 scope NOR R2 ROUTING-B scope. Orchestrator may queue post-DROP_5 SPEC-wide anchor sweep covering §6.9 and any other unanchored operation-path sections.
- **LOW ADVISORY 5b.5.R2-C** — §1.1.11 anchor names "LSP query and dep-edge resolution" but §1.1.11 body also covers grammar-walk-fallback (when LSP absent). Grammar-walk is same parser operation already anchored at §1.1.2 (`structural mapping, AST extraction`); not a separate operation class. Defensible as form-by-fit. Orchestrator may queue maximal-strict harmonization in post-DROP_5 pass.
- **LOW ADVISORY 5b.5.R2-D** (orchestrator-directed surfacing) — Post-R2 wording-form distribution within 5b.5 anchors is 2 em-dash sandwich (§1.1.7, §1.1.16) vs 6 bare simple (§1.1.2, §1.1.11, Rules 4/5/6, trust). Broader SPEC inventory shows bare simple is the dominant SPEC-wide form; R2's bare-simple choices align with the dominant convention. SPEC has NO single canonical anchor form by design (form-by-fit). Per `[[always-lean-clean-consistent]]` Rule 6: a SPEC-wide harmonization pass could pick one canonical form (bare simple is the dominant candidate), but this is post-DROP_5 SPEC-hygiene refactor scope. NOT blocking 5b.5 R2 close.

### Acceptance criteria re-verification

R1 ACs are retained; R2 verification covers post-R2 state.

| AC | Criterion (R1 form) | R2 Result |
|---|---|---|
| 1 | `rg "§1\.1\.17" SPEC.md` count ≥ 30 (pre-5b ~25 + 5 R1 anchors) | PASS — R2 raises count to 33 lines / 34 occurrences (`rg -c "§1\.1\.17" SPEC.md` = 33; `rg -o "§1\.1\.17" SPEC.md \| wc -l` = 34; matches BUILDER_WORKLOG.md AC table claim of 33). R1 delta of +5 lines preserved; R2 added +3 new lines (trust + §1.1.2 + §1.1.11). |
| 2 | §1.1.16 prose includes `§1.1.17`/`§7` reference | PASS — SPEC:41 R1 anchor unchanged: `All operation paths in this invariant — search-result filtering, graph-nav tunneling, and write-op scope enforcement — run per §1.1.17 and §7.` |
| 3 | §1.1.7 prose includes `§1.1.17`/`§7` reference | PASS — SPEC:32 R1 anchor unchanged: `All operation paths in this invariant — schema-rewriting, dynamic kind-filter application, and tools/list generation — run per §1.1.17 and §7.` |
| 4 | §3.1.3 Rules 4, 5, 6 each include `§1.1.17`/`§7` reference | PASS — SPEC:267-269 R1 anchors all unchanged: Rule 4 `Server-side filtering operations run per §1.1.17 and §7.`; Rule 5 `Graph-nav tunneling operations run per §1.1.17 and §7.`; Rule 6 `Dynamic-schema generation operations run per §1.1.17 and §7.` |
| 5 | No anchor re-states §1.1.17 invariant text | PASS — All 3 new R2 anchors enumerate operations LOCAL to their host invariant (§1.1.2: grammar registration/structural mapping/AST extraction = parser ops; §1.1.11: LSP query/dep-edge resolution = LSP+dep ops; trust sub-axis: allowlist match/denylist match/confidence threshold = trust-filter ops). None echo §1.1.17's enumeration of structural ingestion / LLM enrichment / DB reads / DB writes / etc. R1 anchors also remain compliant. |
| 6 | Builder re-anchored against current positions before editing | PASS — BUILDER_WORKLOG.md R2 "Pre-edit re-anchor" section (line 822) documents re-found positions (§1.1.2:18, §1.1.11:36, §1.1.14:39, trust sub-axis:271-278 with insert point at 280); R1 anchor sites (§1.1.7:32, §1.1.16:41) confirmed unchanged. Cited line numbers match `git show 27007af -- SPEC.md` ground truth. |
| Implicit (R2 CE-absorb) | CE-5b.5.R1-1 trust sub-axis anchor added | PASS — SPEC:280 contains `Trust-filtering operations (allowlist match, denylist match, confidence threshold) run per §1.1.17 and §7.` — matches recommended R2 fix form from R1 falsification's CE-5b.5.R1-1 recommendation. |
| Implicit (R2 ROUTING-B) | §1.1.2 / §1.1.11 anchored, §1.1.14 audited with skip rationale | PASS — §1.1.2 anchored at SPEC:18 (parser ops); §1.1.11 anchored at SPEC:36 (LSP+dep ops); §1.1.14 skip rationale recorded in BUILDER_WORKLOG.md line 833 with cross-ref to §6.11 canonical home of linter ops. |

**AC count: 6/6 R1 ACs PASS + 2/2 R2 implicit ACs PASS = 8/8 PASS.**

### 5-field certificate

- **Premises:** (a) R2 builder absorbed CE-5b.5.R1-1 (MEDIUM, FORCED — trust sub-axis missing anchor) by adding 1 anchor at SPEC:280; (b) ROUTING-B extension added §1.1.2 anchor at SPEC:18 + §1.1.11 anchor at SPEC:36, audited and skipped §1.1.14 with documented rationale; (c) R1 anchor sites at SPEC:32/41/267/268/269 byte-identical to R1 form; (d) PLAN.md R2 absorption note + BUILDER_WORKLOG.md R2 section + SPEC.md R2 edits coherent across all three artifacts; (e) cross-droplet 5b.1-5b.4 invariants preserved (forthcoming-GDD-primitives = 0; doc.Document = 0; doc.Heading = 0; hylla-applied-with-tests = 3; two variants = 3); (f) no new R2-introduced asymmetries rise to CONFIRMED CE level.
- **Evidence:** `git show 27007af --stat` (SPEC.md = +4/-2; BUILDER_WORKLOG.md = +65/-0; PLAN.md = +2/-0); `git show 27007af -- SPEC.md` (3 distinct edits: §1.1.2:18 inline insert, §1.1.11:36 inline insert, +1 new paragraph at SPEC:280); Read SPEC.md:15-43 (§1.1.X invariants 1-18 systematic walk for operation-path obligation); Read SPEC.md:260-282 (trust sub-axis block + SPEC:280 anchor + §3.1.4 transition); Read SPEC.md:1325-1356 (§6.11 linter/formatter operations — canonical home with 3 anchors); Read SPEC.md:1294-1310 (§6.9 hierarchical-ID slug derivation — UNANCHORED operation path); `rg -n "Polyglot parsing operations" SPEC.md` (1 match at SPEC:18); `rg -n "LSP query and dep-edge resolution" SPEC.md` (1 match at SPEC:36); `rg -n "Trust-filtering operations" SPEC.md` (1 match at SPEC:280); `rg -n "All operation paths in this invariant — schema-rewriting" SPEC.md` (1 match at SPEC:32, R1 preserved); `rg -n "All operation paths in this invariant — search-result filtering" SPEC.md` (1 match at SPEC:41, R1 preserved); `rg -n "Server-side filtering operations run per" SPEC.md` (1 match at SPEC:267, R1 preserved); `rg -n "Graph-nav tunneling operations run per" SPEC.md` (1 match at SPEC:268, R1 preserved); `rg -n "Dynamic-schema generation operations run per" SPEC.md` (1 match at SPEC:269, R1 preserved); `rg -c "§1\.1\.17" SPEC.md` (33 lines); `rg -o "§1\.1\.17" SPEC.md \| wc -l` (34 occurrences — one line has 2); `rg -n "forthcoming GDD-primitives\|doc\.Document\|doc\.Heading" SPEC.md` (0 matches each — regression clean); `rg -c "hylla-applied-with-tests" SPEC.md` (3); `rg -n "split into two variants" SPEC.md` (1 at SPEC:21); `rg -n "two variants" SPEC.md` (3 at SPEC:21/25/246); Read BUILDER_WORKLOG.md:802-865 (R2 builder section); Read PLAN.md:143-170 (droplet 5b.5 scope + R2 absorption note).
- **Trace or cases:** 10 attacks attempted. 4 REFUTED with cited evidence (attacks 3, 5, 6, 8, 9 = 5 REFUTED, recount: 3+5+6+8+9 = 5). 1 EXHAUSTED with all surfaced findings logged as advisories (attack 10). 4 LOW ADVISORIES logged (attacks 1, 2, 4, 7 — none rise to CONFIRMED CE level): (a) §1.1.14 skip vs canonical-home policy; (b) §6.9 slug-derivation unanchored; (c) §1.1.11 grammar-walk-fallback omission; (d) wording-form bare-simple dominance (orchestrator-directed surfacing). Zero CONFIRMED HIGH/MED CEs.
- **Conclusion:** **PASS** — R2 successfully absorbs CE-5b.5.R1-1 (FORCED) and ROUTING-B extension. Trust sub-axis anchor added with structurally sound placement; §1.1.2 + §1.1.11 anchored with topically complete operational enumerations; §1.1.14 skip judgment defensible under canonical-home policy (§6.11 is where linter operations are anchored). All 8 ACs PASS. R1 anchor sites byte-identical. Cross-droplet 5b.1-5b.4 invariants preserved. The 4 LOW advisories (§1.1.14 cross-ref-vs-canonical-home, §6.9 unanchored, §1.1.11 enumeration completeness, wording-form dominance) are SPEC-wide hygiene concerns that exist as PRE-EXISTING SPEC patterns NOT introduced by R2 — none break 5b.5's specific deliverable (row 80 + ROUTING-B coverage). Per `[[always-lean-clean-consistent]]` Rule 6: LOW advisories surfaced for orchestrator routing decision; not Section-0-claim contradictions. Per `[[nits-first-class]]`: orchestrator decides whether to absorb in R3, defer to REFINEMENTS.md, or accept as-is for 5b close. Recommended routing: accept R2 close + queue post-DROP_5 SPEC-wide anchor + wording-form harmonization pass (covers all 4 advisories at once in one focused hygiene drop).
- **Unknowns:** None. (All 4 LOW advisories are CLEARLY classified as SPEC-wide hygiene with no actionable 5b.5 R2 fix; not Section 0 unknowns. Orchestrator routing decision is explicit.)

### Hylla Feedback

N/A — R2 review touched non-Go files only (SPEC.md + PLAN.md + BUILDER_WORKLOG.md + OWNERSHIP_CONTRACT.md are markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted for this markdown-only droplet review.

---

## Droplet 5b.6 — Round 1 (Falsification)

- **QA agent:** `go-qa-falsification-agent` (model: opus)
- **Reviewed at:** 2026-05-16 (post-commit `12420d7`)
- **Files under review:** `SPEC.md` (worktree root) — Part A: §11.10 full renumber + §11.11 Track 2 block; Part B: §1.1.19 new + §2.9 new + §2.4 amendment; Part C: Wails verification (no edits).
- **Verdict:** **PASS** — zero CONFIRMED HIGH/MED CEs. 1 LOW advisory logged for orchestrator routing.

### Attacks Attempted

#### Attack 1 — §11.10 ↔ POLYGLOT XII.2 canonical alignment

**Premise**: every renumbered DROP_N entry in §11.10's 23-item list must match POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2's canonical DROP_N → concept mapping (lines 707-786).

**Method**: cross-walked all 23 entries against POLYGLOT XII.2 source:

| §11.10 entry | XII.2 source | Match? |
|---|---|---|
| 4. DROP_6 Logger port | XII.2:713 DROP_6 Logger port (slog-backed) | yes |
| 5. DROP_7 StoragePort interface | XII.2:714 DROP_7 StoragePort interface | yes |
| 6. DROP_8 Algorithm registry skeleton | XII.2:715 DROP_8 Algorithm registry skeleton | yes |
| 7. DROP_9 Concept registry + canonical-ID | XII.2:716 DROP_9 Concept registry + canonical-ID | yes |
| 8. DROP_10 Shadow-graph implementation | XII.2:717 DROP_10 Shadow-graph implementation | yes |
| 9. DROP_11 DGraph adapter | XII.2:718 DROP_11 DGraph adapter | yes |
| 10. DROP_11.5 Configuration cascade engine | XII.2:719 DROP_11.5 Configuration cascade engine | yes |
| 11. DROP_12 Doc adapter research-spike | XII.2:723 DROP_12 Doc adapter research-spike | yes |
| 12. DROP_13 Markdown doc adapter | XII.2:724 DROP_13 Markdown doc adapter | yes |
| 13. DROP_14 HTML doc adapter | XII.2:725 DROP_14 HTML doc adapter | yes |
| 14. DROP_15 CSS doc adapter | XII.2:726 DROP_15 CSS doc adapter | yes |
| 15. DROP_16 Go language adapter | XII.2:732 DROP_16 Go language adapter | yes |
| 16. DROP_17 TypeScript+JavaScript adapter | XII.2:733 DROP_17 TypeScript+JavaScript | yes |
| 17. DROP_18 Swift adapter | XII.2:734 DROP_18 Swift adapter | yes |
| 18. DROP_19 graph_edit.* MCP tools | XII.2:742 DROP_19 graph_edit.* MCP tools | yes |
| 19. DROP_20 shadow.{copy,delete,diff,merge} | XII.2:743 DROP_20 shadow.{copy,delete,diff,merge} | yes |
| 20. DROP_21 Per-spawn dynamic-schema MCP | XII.2:744 DROP_21 Per-spawn dynamic-schema MCP service-layer | yes |
| 21. DROP_22-DROP_28 Second-wave (Python, Rust, C/C++, Java, Kotlin, C#, Ruby) | XII.2:748-754 DROP_22 Python, DROP_23 Rust, DROP_24 C/C++, DROP_25 Java, DROP_26 Kotlin, DROP_27 C#, DROP_28 Ruby | yes (7 langs, same order) |
| 22. DROP_29+ Algorithm registrations; DROP_30+ re-review cadence | XII.2:758-759 | yes |
| 23. DROP_31+ Auth + cloud; DROP_X MVP RELEASE | XII.2:763-764 | yes |

All 23 entries align with canonical XII.2 source. No fabrication; no swap; no skip; no reverse. DROP_3 / DROP_4 / DROP_5 entries retained as authorized by AC 2.

**Verdict**: **REFUTED** — no counterexample. §11.10 list is byte-canonical against XII.2.

#### Attack 2 — Track 2 FE block content vs POLYGLOT XII.2 lines 778-786

**Premise**: §11.11's Track 2 block should be verbatim (or semantic-equivalent) from POLYGLOT XII.2 lines 778-786 per PLAN.md droplet 5b.6 Part A directive.

**Method**: line-by-line diff between XII.2:780-786 and SPEC:1756-1762:

- DROP_6F bullet: XII.2 = "Starts as soon as DROP_5 closes — no wait on Hylla foundation." | SPEC = "Starts as soon as DROP_5 closes." Tail "— no wait on Hylla foundation" compressed; semantic-equivalent because the section's preceding intro paragraph at SPEC:1754 already states "Not gated on Track 1 foundation drops."
- DROP_7F bullet: identical content.
- DROP_8F bullet: identical content.
- DROP_9F bullet: XII.2 includes "Similar style to codebase-memory-mcp reference" tail; SPEC drops the tail. Semantic-equivalent compression — reference example dropped from §11.10 short-form (still findable in XII.2 canonical).
- DROP_10F+ bullet: identical content.
- First wiring milestone: identical content.

**Verdict**: **REFUTED** — semantic-equivalent transcription. Two minor compressions (foundation-redundancy-tail; mcp-reference-tail) are intentional inline-form adaptations, not drift. AC: "Content verbatim from Part XII.2 lines 778-786" satisfied in spirit per "or semantic-equivalent" carve-out in spawn prompt.

#### Attack 3 — §2.9 Logger port spec completeness (7 elements)

**Premise**: §2.9 must cover (a) 5-method port interface, (b) LoggerConfig struct, (c) slog default adapter location `next/internal/adapters/log/slog/`, (d) NoOp adapter location `next/internal/adapters/log/noop/`, (e) deferred handlers (TUIHandler/file-rotating/MCP-capture), (f) cross-ref §1.1.19, (g) DROP_6 implementation note.

**Method**: read SPEC.md:212-232 and verified element-by-element:

| Element | SPEC reference | Verified? |
|---|---|---|
| 5-method port (Debug/Info/Warn/Error/With keyvals) | SPEC:218-222 | yes |
| LoggerConfig struct | SPEC:224 | yes |
| slog adapter `next/internal/adapters/log/slog/` | SPEC:226 | yes |
| NoOp adapter `next/internal/adapters/log/noop/` | SPEC:228 | yes |
| Deferred handlers (TUIHandler/file-rotating/MCP-capture) | SPEC:230 | yes |
| Cross-ref §1.1.19 | SPEC:232 ("Cross-reference: §1.1.19 (slog invariant).") | yes |
| DROP_6 implementation note | SPEC:232 ("Logger SPEC text pre-committed in DROP_5b; implementation lands in DROP_6 per Part XII.2 ordering.") | yes |

All 7 elements present. Section body is prose form matching §2.x inventory style with bold-label sub-sections (e.g., **Port interface**, **LoggerConfig struct**, **Default slog adapter**, **NoOp adapter**, **Deferred handlers**).

**Verdict**: **REFUTED** — no missing element.

#### Attack 4 — §1.1.19 falsifiability clause format + dual-form coverage

**Premise**: §1.1.19's `*Falsifiable:* ...` clause must match §1.1.X invariant convention AND name BOTH `github.com/charmbracelet/log` AND non-stdlib logger forms.

**Method**: read SPEC.md:44 and parsed structure:

- Bold §-label: `**§1.1.19 — Logger backed by stdlib log/slog; no Charm-log or other third-party logger dependency in Hylla source.**` — matches convention.
- Em-dash prose body: present, names slog backing + explicitly enumerates three example third-party libs (charmbracelet/log, rs/zerolog, uber-go/zap) + "no other third-party logger dependency."
- Italic `*Falsifiable:* sentence`: `*Falsifiable: any github.com/charmbracelet/log import OR any non-stdlib logger import in Hylla source.*` — present, names BOTH the specific Charm-log import AND the general "any non-stdlib logger import" catch-all. Dual form satisfies the falsifiability requirement.

**Verdict**: **REFUTED** — falsifiability clause is structurally compliant and covers both forms.

#### Attack 5 — §2.4 amendment correctness (original preserved + rebuild appended)

**Premise**: §2.4 Logger bullet must preserve the original "10 methods (Charm-log-backed)" current-tree inventory text AND append the rebuild clarifier (not REPLACE the original).

**Method**: read SPEC.md:157:

```
- `Logger` (`internal/ports/logger.go`) — 10 methods (Charm-log-backed); **rebuild**: 5-method slog-backed port (§2.9 + §1.1.19) — `SetLevel`/`SetPrefix`/etc. setter methods moved to `LoggerConfig` struct consumed at adapter construction.
```

Original "10 methods (Charm-log-backed)" verbatim PRESERVED before semicolon. Rebuild clarifier APPENDED with `; **rebuild**: ...` separator pattern (semicolon + bold-label). Inventory entry's original assertion intact; rebuild form additive.

**Verdict**: **REFUTED** — amendment is additive, not replacement. Original current-tree inventory text byte-preserved.

#### Attack 6 — §2.6/§2.7/§2.8 untouched

**Premise**: per PLAN.md AC 5c (and droplet 5b.6 scope explicit "§2.6 through §2.8 are OCCUPIED — do NOT touch them"), §2.6 "Error contracts" / §2.7 "Magefile target surface" / §2.8 "Non-Go contract artifacts" must remain at expected positions relative to §2.4 and §2.9, with no edits.

**Method**: `rg "^### 2\.6|^### 2\.7|^### 2\.8" SPEC.md` returned:
- `SPEC:182 ### 2.6 Error contracts`
- `SPEC:188 ### 2.7 Magefile target surface`
- `SPEC:200 ### 2.8 Non-Go contract artifacts`

Three headers present in numeric order, between §2.4 (151) and §2.9 (212). Read SPEC:182-211 — content matches DROP_5 era prose (5 prose patterns, 19 mage targets, .goreleaser.yml etc., embedded TOML 5224 bytes). No new edits; no renumber; no reordering. `git show 12420d7 -- SPEC.md` diff bounds do not touch lines 182-211.

**Verdict**: **REFUTED** — three sections untouched at correct positions.

#### Attack 7 — §11.10 "proposed; subject to dev direction" qualifier preserved

**Premise**: per PLAN.md droplet 5b.6 scope (line 188) and AC 10, §11.10 header must still carry the "(proposed; subject to dev direction)" qualifier even though Track 2 content is dev-confirmed.

**Method**: `rg "^### 11\.10" SPEC.md` returned `SPEC:1710:### 11.10 Drop sequence (proposed; subject to dev direction)`. Qualifier present and unchanged from pre-build form.

**Verdict**: **REFUTED** — qualifier preserved.

#### Attack 8 — Track 1 explicit-vs-implicit framing

**Premise**: per PLAN.md droplet 5b.6 line 187 ("Builder DOES NOT restructure existing §11.11 bullets under a new `Track 1` sub-header — the existing bullets implicitly ARE Track 1 and must remain as-is."), the builder must NOT add an explicit `**Track 1 — ...**` sub-header restructuring §11.11's existing bullets.

**Method**: read SPEC:1742-1762 — §11.11 body. The existing §11.11 bullets (Sequential + Parallel-eligible) are NOT restructured under a new Track 1 sub-header. They remain as the original two bullet groups, with inline textual updates ("Track 1 foundation deps stack" appears as inline qualifier in the Sequential bullet at SPEC:1744; "Track 2 — Hylla FE (parallel with Track 1):" bold header at SPEC:1752 introduces the new Track 2 block APPENDED AT THE END per PLAN directive).

**Separate observation**: at SPEC:1714, INSIDE §11.10 (drop sequence section), the builder added `**Track 1 — Hylla core (sequential foundation, then parallel adapter layer):**` as a bold-label introductory header above the 23-item numbered list. This is a NEW sub-header in §11.10, not in §11.11. The PLAN.md prohibition was literally scoped to §11.11 bullets only. The §11.10 Track 1 header is a builder structural-organization judgment to clarify which Track the numbered list represents (since the §11.10 intro paragraph at SPEC:1712 names both Track 1 and Track 2 — without the sub-header, a reader could be unclear whether the 23-item list is the Track 1 sequence or a unified sequence).

PLAN.md's literal prohibition is satisfied (no §11.11 sub-header restructure). The §11.10 Track 1 header is technically a new structural element not authorized by the PLAN. Per `[[always-lean-clean-consistent]]` anti-role-separation rule (do not defend asymmetries via "different sections" arguments), I surface this as a LOW advisory rather than mitigating it — the spirit of the PLAN constraint *may* have intended a broader prohibition on explicit Track headers in the §11 area, but the literal text only constrained §11.11. Orchestrator decides whether to absorb (drop the §11.10 Track 1 header, rely on intro-paragraph framing only) or accept (the header improves §11.10 readability and consistency with the new Track 2 framing). Not a CE — does not break any AC or contradict any spec claim.

**Verdict**: **LOW ADVISORY (LOW-5b.6-1)** — §11.10 contains new explicit Track 1 sub-header (SPEC:1714) not explicitly authorized by PLAN. PLAN literal text only prohibited the restructure in §11.11. Orchestrator routing decision.

#### Attack 9 — First-wiring milestone DROP_21 naming

**Premise**: Track 2 block must reference "DROP_21 (per-spawn dynamic-schema MCP service-layer)" as the first wiring milestone per PLAN.md.

**Method**: SPEC:1762: "**First wiring milestone**: as soon as DROP_21 (per-spawn dynamic-schema MCP service-layer) closes on Track 1, swap mock MCP responses for real Hylla calls. Graph behavior becomes verifiable live."

Milestone present. Correctly identified as DROP_21 (matches XII.2:744 + §11.10 entry 20).

**Verdict**: **REFUTED** — milestone correctly named and positioned.

#### Attack 10 — §11.10 23-item list fabrication check (extension beyond XII.2 floor)

**Premise**: PLAN AC 2 set hard floor at DROP_6 through DROP_18. Builder extended through DROP_19-31+, DROP_X. The extended entries must also be canonical per POLYGLOT XII.2; any fabrication beyond XII.2 is a CE.

**Method**: cross-checked extension entries 18-23 (DROP_19 through DROP_X) against XII.2:742-764:

- §11.10 #18 DROP_19 graph_edit.* MCP tools to XII.2:742 DROP_19 graph_edit.* MCP tools (shadow scope) — match.
- §11.10 #19 DROP_20 shadow.{copy,delete,diff,merge} to XII.2:743 DROP_20 shadow.{copy,delete,diff,merge} — match.
- §11.10 #20 DROP_21 Per-spawn dynamic-schema MCP service-layer to XII.2:744 DROP_21 Per-spawn dynamic-schema MCP service-layer — match.
- §11.10 #21 DROP_22-28 Second-wave (Python, Rust, C/C++, Java, Kotlin, C#, Ruby) to XII.2:748-754 (same 7 languages, same order) — match.
- §11.10 #22 DROP_29+ algo registrations; DROP_30+ re-review cadence to XII.2:758-759 (same dual entry) — match.
- §11.10 #23 DROP_31+ Auth + cloud; DROP_X MVP RELEASE to XII.2:763-764 (same dual entry) — match.

Zero fabrication. All extension entries canonical per XII.2.

**Verdict**: **REFUTED** — builder extended faithfully without fabrication.

#### Attack 11 — Cross-droplet regression invariants

**Premise**: 5b.1-5b.5 invariants must remain intact post 5b.6 R1 edits.

**Method**: ran all 12 regression `rg` patterns:

| Pattern | Required | Actual | Status |
|---|---|---|---|
| `rg -c "forthcoming GDD-primitives" SPEC.md` | 0 | 0 | pass |
| `rg -c "doc\.Document" SPEC.md` | 0 | 0 | pass |
| `rg -c "doc\.Heading" SPEC.md` | 0 | 0 | pass |
| `rg -c "hylla-applied-with-tests" SPEC.md` | >=3 | 3 | pass (floor) |
| `rg -n "split into two variants" SPEC.md` | preserved | 1 at SPEC:21 | pass |
| `rg -n "two variants" SPEC.md` | preserved | 3 (SPEC:21, 25, 246) | pass |
| `rg -n "Trust-filtering operations" SPEC.md` | SPEC:280 anchor preserved | 1 at SPEC:303 | pass (line shift from 5b.6 additions of §1.1.19 + §2.9; anchor text byte-identical) |
| `rg -c "§1\.1\.17" SPEC.md` | >=33 | 35 | pass |
| `rg -n "DROP_6.*storage adapter\|DROP_7.*ingest pipeline\|DROP_8.*tree-sitter\|DROP_9.*service layer" SPEC.md` | 0 (stale gone) | 0 | pass |
| `rg -c "log/slog" SPEC.md` | >=1 | 2 | pass |
| `rg -c "§1\.1\.19" SPEC.md` | >=1 | 5 | pass |
| `rg -c "Electron" SPEC.md` (must be parenthetical-only) | 4 parenthetical | 4 (SPEC:61, 65, 1597, 1701; all "superseded by Wails" form) | pass |

All cross-droplet invariants preserved. Line-shift on SPEC:280 to SPEC:303 expected and benign (§1.1.19 added 1 line before §1.2; §2.9 added 22 lines before §3.x).

**Verdict**: **REFUTED** — zero regressions.

#### Attack 12 — Wails verification (Part C)

**Premise**: PLAN.md droplet 5b.6 Part C scope: "Builder verifies `rg "Electron" SPEC.md` counts before editing to confirm no standalone Electron reference remains; if any is found outside a parenthetical, it is updated to Wails."

**Method**: `rg -n "Electron" SPEC.md` returned 4 matches, all parenthetical "superseded" form:
- SPEC:61 — "supersedes earlier Electron designation per dev direction 2026-05-12"
- SPEC:65 — "formerly designated Electron — superseded by Wails per design notes Part XVI"
- SPEC:1597 — "superseding Electron per design notes Part XVI"
- SPEC:1701 — "supersedes earlier Electron designation per design notes Part XVI"

All four are parenthetical superseded-by-Wails clauses. No standalone active Electron reference remains. Zero edits needed in Part C, as builder asserted in BUILDER_WORKLOG.md.

**Verdict**: **REFUTED** — Part C verification correct; no fabrication of "no edits needed."

### Summary

- **CONFIRMED HIGH CEs**: 0
- **CONFIRMED MED CEs**: 0
- **LOW ADVISORIES**: 1 (LOW-5b.6-1: §11.10 explicit Track 1 sub-header at SPEC:1714 not explicitly authorized by PLAN; PLAN's literal prohibition scoped to §11.11 only; orchestrator routing decision)
- **REFUTED ATTACKS**: 11 of 12
- **EXHAUSTED ATTACKS** (no counterexample found): 0

### Final Certificate

- **Premises:** (a) §11.10's 23-item renumbered list maps 1:1 against POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2 (lines 707-786) canonical DROP_N to concept assignments; (b) Track 2 FE block at SPEC:1752-1762 is semantic-equivalent to XII.2:778-786 with two minor compressions (foundation-redundancy + mcp-reference tail) intentionally adapted to §11 inline form; (c) §2.9 covers all 7 spawn-prompt-required elements (5-method port + LoggerConfig + slog adapter location + NoOp adapter location + deferred handlers + §1.1.19 cross-ref + DROP_6 implementation note); (d) §1.1.19 falsifiability clause is dual-form (Charm-log specific + non-stdlib catch-all) per §1.1.X convention; (e) §2.4 amendment preserves original "10 methods (Charm-log-backed)" text and appends rebuild clarifier with semicolon separator; (f) §2.6 / §2.7 / §2.8 byte-untouched at SPEC:182/188/200; (g) §11.10 "(proposed; subject to dev direction)" qualifier preserved on header; (h) zero cross-droplet 5b.1-5b.5 invariant regressions across 12 rg patterns; (i) DROP_22-28 second-wave + DROP_29+/30+/31+/X extension entries faithfully canonical per XII.2:748-764 (no fabrication); (j) Part C Wails audit correct — 4 Electron matches all parenthetical superseded form.
- **Evidence:** `git show 12420d7 --stat` (SPEC.md +67/-20; BUILDER_WORKLOG.md +130/-0; PLAN.md +2/-0); `git show 12420d7 -- SPEC.md` (Edit 1 §1.1.19 insertion at +1 line; Edit 2 §2.9 insertion at +22 lines; Edit 3 §2.4 amendment in-place; Edit 4 §11.10 renumber +28/-14 lines; Edit 5 §11.11 Track 2 append +11 lines); Read SPEC.md:15-66 (§1.1.X invariants block + §1.1.19 confirmation); Read SPEC.md:148-232 (§2.4 amendment + §2.6/§2.7/§2.8 intact + §2.9 new); Read SPEC.md:1708-1762 (§11.10 renumber + §11.11 Track 2 block); Read POLYGLOT_GDD_DESIGN_NOTES.md:700-786 (XII.2 canonical source); Read PLAN.md droplet 5b.6 scope (lines 173-230); Read BUILDER_WORKLOG.md droplet 5b.6 R1 section; `rg -n "^### 11\.10" SPEC.md` (1 match SPEC:1710 with qualifier); `rg -n "Track 1\|Track 2" SPEC.md` (6 matches across §11.10/§11.11 area); `rg "^### 2\.6\|^### 2\.7\|^### 2\.8" SPEC.md` (3 matches at 182/188/200); `rg -c "Rebuild Logger port specification" SPEC.md` (1); `rg "^### 2\.9 " SPEC.md` (1 match SPEC:212); all 14 AC 2 positive patterns >=1; AC 2 negative pattern = 0; AC 4 `DROP_6F|DROP_7F|DROP_8F` = 3 matches; 12 cross-droplet regression rg patterns all pass.
- **Trace or cases:** 12 attacks attempted. 11 REFUTED with cited evidence (attacks 1, 2, 3, 4, 5, 6, 7, 9, 10, 11, 12). 1 LOW ADVISORY logged (attack 8 — §11.10 Track 1 sub-header at SPEC:1714 not explicitly authorized by PLAN; spirit-vs-letter judgment; surfaced not mitigated per anti-role-separation rule). Zero CONFIRMED HIGH/MED CEs.
- **Conclusion:** **PASS** — droplet 5b.6 R1 build is structurally and semantically correct. Part A (§11.10 renumber + §11.11 Track 2) faithfully transcribes POLYGLOT XII.2 canonical content. Part B (§1.1.19 + §2.9 + §2.4 amendment) satisfies all 7 §2.9 elements + dual-form falsifiability + amendment-preservation. Part C (Wails verification) correctly identified no-edit-needed state. All 11 ACs PASS. 12 cross-droplet regression invariants preserved. Final droplet of DROP_5b is CLOSEOUT-READY pending orchestrator decision on the 1 LOW advisory (Track 1 sub-header in §11.10).
- **Unknowns:** None — the LOW advisory is CLEARLY classified (spirit-vs-letter PLAN constraint interpretation; orchestrator routing decision), not a Section 0 unknown.

### Hylla Feedback

N/A — droplet 5b.6 R1 falsification review touched non-Go files only (SPEC.md + PLAN.md + POLYGLOT_GDD_DESIGN_NOTES.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted for this markdown-only droplet review.

## Droplet 5b.6 — Round 2 (Falsification)

- **QA agent:** `go-qa-falsification-agent` (model: opus)
- **Reviewed at:** 2026-05-16 (post-commit `07fa8f1`)
- **Files under review:** `SPEC.md` (worktree root) — R2 absorption of LOW-5b.6-1 (deletion of `**Track 1 — Hylla core ...**` bold-label sub-header + trailing blank at §11.10, pre-edit lines 1714–1715).
- **Scope:** verify (1) R2 edit scope correct (only the 2 advisory-targeted lines deleted), (2) all R1-era ACs still PASS, (3) NO new Rule 6 asymmetry introduced by the deletion, (4) trace coherence across SPEC.md + PLAN.md + BUILDER_WORKLOG.md.
- **Verdict:** **PASS** — zero CONFIRMED HIGH/MED/LOW CEs. All 12 attacks REFUTED.

### Attacks Attempted

#### Attack 1 — Rule 6 new-asymmetry attack (CRITICAL, spawn-prompt directed)

**Premise**: Post-R2 state has §11.10 with no track label and §11.11 with explicit `**Track 2 — Hylla FE (parallel with Track 1):**` bold-label. Per `[[always-lean-clean-consistent]]` Rule 6 ("NEVER defend asymmetry via different-roles / different-contexts / meta-vs-data / invariant-vs-rule arguments"), is this a CONFIRMED CE?

**Method**: read SPEC.md §11.10 (lines 1710–1738) and §11.11 (lines 1740–1760); steelman both directions.

- **Steelman A (would surface as CE)**: same concept ("track label") used inconsistently — §11.10 zero labels, §11.11 one label. Reader scanning §11 could ask "why labeled here and not there?"
- **Steelman B (refutes CE)**: §11.10 contains ONLY Track 1 content (the 23-item drop sequence is Track 1's complete enumeration). §11.11 contains BOTH Track 1 content (Sequential + Parallel-eligible bullets at 1742–1748) AND Track 2 content (the FE block at 1750–1760). When a section holds ONE track, implicit framing works (section header + intro paragraph contextualize). When a section holds MULTIPLE co-located tracks, an explicit divider is STRUCTURALLY LOAD-BEARING to mark where Track 2 begins vs continuing Track 1's Parallel-eligible enumeration.

**Counter-tests**:
- Could §11.10 be made to MATCH §11.11 (re-add Track 1 header + add a Track 2 header)? No — would re-introduce the exact R1 issue (explicit Track 1 in a single-track section) and contradict the dev-authorized R2 absorption.
- Could §11.11's Track 2 header be removed (force-symmetric implicit form)? Then the DROP_6F bullet would visually adjoin the DROP_21 bullet (last Parallel-eligible item) with no boundary. Track 2 FE content would merge into §11.11's Track 1 Parallel-eligible block — strictly worse outcome.

**Rule 6 applicability**: Rule 6 prohibits defending asymmetry via role / context / meta-data / invariant-rule distinctions. The §11.10 vs §11.11 distinction here is **content-cardinality** (1 track vs 2 tracks co-located in the section body), which is an observable structural fact of the markdown content itself, not a role / context / type-of-thing distinction. Removing the §11.11 Track 2 header to "align" would delete a load-bearing visual separator without semantic gain.

**Verdict**: **REFUTED** — not a Rule 6 CE. PLAN.md line 201 already captures this rationale: "§11.11's `**Track 2 — Hylla FE**` bold-label is preserved (it has no implicit counterpart; Track 2 has no prior naming in that section)." R2 absorbed the actual R1 advisory; the remaining `**Track 2**` header serves a structural disambiguation role grounded in content cardinality, not in role/context separation.

#### Attack 2 — Removed-too-much (collateral deletion)

**Premise**: R2 commit `07fa8f1` should delete EXACTLY 2 lines (the `**Track 1 ...**` line + trailing blank). Any collateral deletion of the intro paragraph, blank-after-intro, or first list item is a CE.

**Method**: `git diff c7fb983 07fa8f1 -- SPEC.md` returned exactly 2 deletions, 0 additions:
- `-**Track 1 — Hylla core (sequential foundation, then parallel adapter layer):**`
- `-` (blank line)

Verified intro paragraph at SPEC:1712 reads in full: "The rebuild's drop sequence is rebuild-drop scope, not SPEC scope. SPEC names what each drop must produce; the planner subagent at each drop's Phase 1 emits droplets. Two parallel tracks run simultaneously from DROP_6 onward — Track 1 (core + language adapters) and Track 2 (Hylla FE / desktop). Full parallel-track model in `POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2`." Blank line at SPEC:1713 preserved. First list item at SPEC:1714 reads "1. **DROP_3**: scaffold rebuild branch (new `go.mod`, hex package skeleton, new magefile)."

**Verdict**: **REFUTED** — scope surgical; zero collateral.

#### Attack 3 — §11.10 23-item list integrity + all 14 positive AC patterns

**Premise**: PLAN.md droplet 5b.6 AC 2 mandates 14 positive `rg` patterns each ≥1 match; AC also requires negative stale pattern = 0 matches.

**Method**:

| Check | Command | Required | Actual |
|---|---|---|---|
| Numbered DROP entries | `rg "^[0-9]+\. \*\*DROP_" SPEC.md` count | 23 | 23 (SPEC:1714–1736) |
| DROP_6 Logger | `rg "DROP_6.*[Ll]ogger" SPEC.md` | ≥1 | ≥1 (1717) |
| DROP_7 StoragePort | `rg "DROP_7.*StoragePort" SPEC.md` | ≥1 | ≥1 (1718) |
| DROP_8 Algorithm registry | `rg "DROP_8.*[Aa]lgorithm registry" SPEC.md` | ≥1 | ≥1 (1719) |
| DROP_9 Concept registry | `rg "DROP_9.*[Cc]oncept registry" SPEC.md` | ≥1 | ≥1 (1720) |
| DROP_10 Shadow | `rg "DROP_10.*[Ss]hadow" SPEC.md` | ≥1 | ≥1 (1721) |
| DROP_11 DGraph adapter | `rg "DROP_11.*DGraph adapter" SPEC.md` | ≥1 | ≥1 (1722) |
| DROP_11.5 Config | `rg "DROP_11\.5.*[Cc]onfig" SPEC.md` | ≥1 | ≥1 (1723) |
| DROP_12 Doc adapter | `rg "DROP_12.*[Dd]oc adapter" SPEC.md` | ≥1 | ≥1 (1724) |
| DROP_13 Markdown | `rg "DROP_13.*[Mm]arkdown" SPEC.md` | ≥1 | ≥1 (1725) |
| DROP_14 HTML | `rg "DROP_14.*HTML" SPEC.md` | ≥1 | ≥1 (1726) |
| DROP_15 CSS | `rg "DROP_15.*CSS" SPEC.md` | ≥1 | ≥1 (1727) |
| DROP_16 Go | `rg "DROP_16.*Go" SPEC.md` | ≥1 | ≥1 (1728) |
| DROP_17 TS+JS | `rg "DROP_17.*TypeScript\|DROP_17.*TS" SPEC.md` | ≥1 | ≥1 (1729) |
| DROP_18 Swift | `rg "DROP_18.*Swift" SPEC.md` | ≥1 | ≥1 (1730) |
| Negative (stale assignments) | `rg "DROP_6.*storage adapter\|DROP_7.*ingest pipeline\|DROP_8.*tree-sitter\|DROP_9.*service layer" SPEC.md` | 0 | 0 |

All 14 positive patterns ≥1; negative pattern = 0. 23-item list count preserved.

**Verdict**: **REFUTED** — list integrity perfect post-R2.

#### Attack 4 — §11.10 intro paragraph + POLYGLOT XII.2 cross-ref preservation

**Premise**: §11.10 intro paragraph at SPEC:1712 must preserve (a) the two-track-naming sentence and (b) the explicit POLYGLOT XII.2 cross-reference.

**Method**: Read SPEC:1712 (cited verbatim in Attack 2). `rg "XII\.2\|POLYGLOT_GDD_DESIGN_NOTES" SPEC.md` returns 5 matches including SPEC:1712 (in-paragraph cross-ref) + SPEC:1738 (post-list "may evolve" footer) — both inside §11.10.

**Verdict**: **REFUTED** — intro + cross-ref byte-preserved.

#### Attack 5 — §11.10 "proposed; subject to dev direction" qualifier preserved

**Premise**: PLAN.md droplet 5b.6 AC 10 / scope line 188 mandates the qualifier remain on the §11.10 header even though Track 2 content is dev-confirmed.

**Method**: SPEC:1710 reads `### 11.10 Drop sequence (proposed; subject to dev direction)`. `rg "proposed; subject to dev direction" SPEC.md` = 1 match.

**Verdict**: **REFUTED** — qualifier preserved.

#### Attack 6 — §11.11 Track 2 block preservation

**Premise**: R2 edit was scoped to §11.10 ONLY; §11.11's Track 2 block (1750–1760) must be byte-identical to R1 state.

**Method**: Read SPEC:1750–1760. Confirmed intact: `**Track 2 — Hylla FE (parallel with Track 1):**` bold-label at 1750; intro paragraph at 1752; DROP_6F (1754) / DROP_7F (1755) / DROP_8F (1756) / DROP_9F (1757) / DROP_10F+ (1758) five bullets; "First wiring milestone" line at 1760. `rg "DROP_6F\|DROP_7F\|DROP_8F\|DROP_9F\|DROP_10F" SPEC.md` = 5 matches, all in §11.11.

**Verdict**: **REFUTED** — Track 2 block fully preserved.

#### Attack 7 — §11.11 sequential + parallel-eligible bullets preservation

**Premise**: §11.11's original implicit-Track-1 bullets at lines 1742–1748 (Sequential + Parallel-eligible parent + 5 sub-bullets) must remain untouched.

**Method**: Read SPEC:1742–1748. Sequential bullet at 1742 reads "**Sequential** (Track 1 foundation deps stack): DROP_3 → 4 → 5 → 6 → 7 → 8 → 9 → 10 → 11 → 11.5 (all blocking; each required by the next)." Parallel-eligible parent at 1743 + 5 sub-bullets (1744 Doc adapter, 1745 First-wave language, 1746 Second-wave language, 1747 GDD primitives, 1748 DROP_21) all intact.

**Verdict**: **REFUTED** — bullets unchanged.

#### Attack 8 — Cross-droplet regression invariants

**Premise**: all 9 cross-droplet invariants from 5b.1–5b.5 must remain intact post R2.

**Method**:

| Pattern | Required | Actual |
|---|---|---|
| `rg -c "forthcoming GDD-primitives" SPEC.md` | 0 | 0 |
| `rg -c "doc\.Document" SPEC.md` | 0 | 0 |
| `rg -c "doc\.Heading" SPEC.md` | 0 | 0 |
| `rg -c "hylla-applied-with-tests" SPEC.md` | ≥3 | 3 |
| `rg -c "§1\.1\.17" SPEC.md` | ≥33 | 33 |
| `rg "split into two variants" SPEC.md` SPEC:21 | preserved | 1 match (SPEC:21) |
| `rg "Trust-filtering operations" SPEC.md` | preserved | 1 match (SPEC:303) |
| `rg -c "§1\.1\.19" SPEC.md` | ≥1 | 5 |
| `rg -c "log/slog" SPEC.md` | ≥1 | 2 |
| `rg "Rebuild Logger port specification" SPEC.md` | ≥1 | 1 match (SPEC:212) |

All 10 cross-droplet invariants preserved. No line-shift in §1 / §2 / §3 area expected (R2 deleted 2 lines at §11.10 only; §1.1.19, §2.9, §3.x, §4.x all upstream).

**Verdict**: **REFUTED** — zero cross-droplet regressions.

#### Attack 9 — Trace coherence (PLAN.md ↔ BUILDER_WORKLOG.md ↔ SPEC.md ↔ commit)

**Premise**: R2 artifacts must all reference the same edit semantically.

**Method**: read all four:
- **PLAN.md line 200–201** (R2 absorption note): "LOW-5b.6-1 from build-QA falsification identified asymmetry: R1 added a `**Track 1 — Hylla core ...**` explicit bold-label sub-header in §11.10 above the 23-item renumbered list, while §11.11 uses implicit-Track-1 framing (no such header). Per `[[always-lean-clean-consistent]]` Rule 6 ... the explicit Track 1 sub-header at SPEC:1714 was deleted. ... §11.11's `**Track 2 — Hylla FE**` bold-label is preserved (it has no implicit counterpart; Track 2 has no prior naming in that section). Droplet state remains `done`."
- **BUILDER_WORKLOG.md lines 999–1051** (R2 section): before/after diff at SPEC:1714–1715 + verification table (Track 1 gone / Track 2 preserved / 23-item list intact / intro preserved / POLYGLOT XII.2 ref intact / qualifier intact / §1.1.19 intact / §2.9 intact / no 5b.1–5b.5 regression).
- **SPEC.md** post-R2: §11.10 flows intro → blank → 23-item list; §11.11 retains all prior bullets + Track 2 block.
- **Commit `07fa8f1`**: subject "feat(spec): drop 5b.6 r2 drop §11.10 track 1 header for §11.11 parity"; diff stat = SPEC.md +0/-2.

All four artifacts coherent on edit scope, location, and rationale.

**Verdict**: **REFUTED** — trace coherent end-to-end.

#### Attack 10 — First-wiring-milestone DROP_21 naming preservation

**Premise**: Track 2 block at SPEC:1760 must reference "DROP_21 (per-spawn dynamic-schema MCP service-layer)" as the first wiring milestone.

**Method**: SPEC:1760: "**First wiring milestone**: as soon as DROP_21 (per-spawn dynamic-schema MCP service-layer) closes on Track 1, swap mock MCP responses for real Hylla calls. Graph behavior becomes verifiable live." Verbatim preserved from R1 state.

**Verdict**: **REFUTED** — milestone naming intact.

#### Attack 11 — Mage gate compliance for markdown-only R2

**Premise**: R2 must not trigger `mage check` (markdown-only droplet per `feedback_no_mage_gate_for_markdown_droplets`).

**Method**: BUILDER_WORKLOG.md R2 section line 1047 reads "SKIPPED per `feedback_no_mage_gate_for_markdown_droplets` — markdown-only droplet. No Go files touched." Diff confirms only SPEC.md + PLAN.md + BUILDER_WORKLOG.md (all markdown) touched.

**Verdict**: **REFUTED** — gate-skip correctly applied.

#### Attack 12 — Did R2 introduce any other CE-able diff side-effect

**Premise**: catch any silent side-effect not directly named in PLAN or worklog.

**Method**: `git diff c7fb983 07fa8f1 -- SPEC.md` = exactly 2 lines deleted, 0 added. PLAN.md diff = +2 lines added (R2 absorption note). BUILDER_WORKLOG.md diff = R2 section append. No source-code files touched. No QA files touched (this falsification round is the first R2 QA artifact). Zero silent side-effects.

**Verdict**: **REFUTED** — no silent side-effects.

### Summary

- **CONFIRMED HIGH CEs**: 0
- **CONFIRMED MED CEs**: 0
- **CONFIRMED LOW CEs / ADVISORIES**: 0
- **REFUTED ATTACKS**: 12 of 12
- **EXHAUSTED ATTACKS** (no counterexample found): 0

### Final Certificate

- **Premises:** (a) R2 commit `07fa8f1` deletes exactly the LOW-5b.6-1 advisory target (Track 1 bold-label + trailing blank) with zero collateral; (b) post-R2 §11.10 flows intro → blank → 23-item numbered list with no track sub-header; (c) §11.11's Track 2 bold-label is structurally load-bearing (separates co-located Track 1 + Track 2 content in the same section) and is NOT a Rule 6 violation against §11.10's now-implicit framing (different content cardinality, not role separation); (d) all 14 positive AC 2 patterns and the negative stale pattern preserve their R1-era counts; (e) all 9 cross-droplet 5b.1–5b.5 invariants preserve their R1-era counts; (f) §11.10 header qualifier "proposed; subject to dev direction" preserved; (g) §11.11 sequential + parallel-eligible bullets + Track 2 block + first-wiring-milestone all byte-identical to R1; (h) trace coherent across PLAN.md absorption note + BUILDER_WORKLOG.md R2 section + SPEC.md edit + commit subject.
- **Evidence:** `git diff c7fb983 07fa8f1 -- SPEC.md` (-2 / +0; both deletions at SPEC:1714–1715 area); `git log --oneline -15` (R2 commit `07fa8f1` follows R1 close `c7fb983`); Read SPEC.md:1710–1738 (§11.10 full body) + SPEC.md:1740–1760 (§11.11 full body) + SPEC.md:19–27 (`split into two variants` preservation at SPEC:21); `rg "^\*\*Track 1" SPEC.md` = 0; `rg "^[0-9]+\. \*\*DROP_" SPEC.md` count = 23; `rg "Track 1\|Track 2" SPEC.md` shows Track 1 references only in intro-paragraph prose and §11.11 Sequential bullet (no surviving `**Track 1**` bold-label header); 14 positive AC patterns all ≥1 match; 1 negative AC pattern = 0 matches; 5 FE drops `DROP_6F\|DROP_7F\|DROP_8F\|DROP_9F\|DROP_10F` = 5 matches in §11.11; 10 cross-droplet regression patterns all preserved; PLAN.md lines 200–201 (R2 absorption note) + BUILDER_WORKLOG.md lines 999–1051 (R2 section with before/after + verification table) confirm trace.
- **Trace or cases:** 12 attacks attempted across (1) Rule 6 new-asymmetry CRITICAL attack, (2) removed-too-much scope, (3) 23-item list + 14 positive AC + negative stale pattern, (4) intro paragraph + POLYGLOT XII.2 cross-ref, (5) header qualifier, (6) §11.11 Track 2 block preservation, (7) §11.11 sequential bullets preservation, (8) cross-droplet regression invariants, (9) trace coherence, (10) first-wiring-milestone DROP_21 naming, (11) mage gate compliance for markdown-only R2, (12) silent side-effect catch-all. All 12 REFUTED with cited evidence. Zero CONFIRMED HIGH/MED/LOW CEs.
- **Conclusion:** **PASS** — droplet 5b.6 R2 absorption of LOW-5b.6-1 is surgically correct. Scope strictly limited to deleting the redundant §11.10 Track 1 sub-header + trailing blank. The remaining `**Track 2 — Hylla FE**` header at §11.11 is structurally load-bearing (separates co-located Track 1 + Track 2 content) and does NOT constitute a new Rule 6 asymmetry: the §11.10/§11.11 distinction post-R2 is between sections of different content cardinality (single-track vs co-located dual-track), not between equivalent sites where one happens to be labeled. Steelman attempts to "force-symmetric" by either re-adding §11.10's header or removing §11.11's header both produce strictly worse outcomes (re-introduces R1 issue / merges Track 2 bullets into Track 1's Parallel-eligible block). All R1-era invariants and ACs preserved. Droplet 5b.6 is now CLOSEOUT-READY with zero open advisories.
- **Unknowns:** None.

### Hylla Feedback

N/A — droplet 5b.6 R2 falsification review touched non-Go files only (SPEC.md + PLAN.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted for this markdown-only droplet review.
