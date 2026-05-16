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
