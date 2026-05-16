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
