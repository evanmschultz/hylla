# DROP_5b — Builder QA Proof

Append a `## Droplet N.M — Round K` section per build-QA proof pass. See `workflow/drops/WORKFLOW.md` § "Phase 5 — Build-QA (per droplet)" for what each section should contain. Rounds accumulate — never `git rm` between rounds.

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
