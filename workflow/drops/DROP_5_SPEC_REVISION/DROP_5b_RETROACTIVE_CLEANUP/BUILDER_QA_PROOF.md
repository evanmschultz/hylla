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
