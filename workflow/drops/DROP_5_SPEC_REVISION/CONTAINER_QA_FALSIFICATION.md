# DROP_5 — Container QA Falsification

**Round:** 1
**Date:** 2026-05-18
**Spawn model:** opus (per [[qa-opus-builders-sonnet]])
**Scope:** Cross-sub-drop coherence audit across all 9 closed sub-drops (5.1, 5.2, 5.3, 5.4, 5.5, 5.6, 5.7, 5b, 5c) plus their cumulative effect on SPEC.md + supporting artifacts (OWNERSHIP_CONTRACT.md, REFINEMENTS.md, root PLAN.md, `next/` Go tree).
**Pair:** Run parallel + background with `go-qa-proof-agent` (CONTAINER_QA_PROOF.md).
**Discipline:** [[always-lean-clean-consistent]] Rule 6 — surface ALL asymmetries; no role-separation defenses; classify by severity not by ownership lane.

---

## Claim under attack

DROP_5 container is ready to close. Each sub-drop sub-claim:

- 5.1-5.7 SPEC amendments cumulatively cohere with no internal contradictions, no orphan cross-refs, no numbering conflicts.
- 5b retroactively landed the 11 still-needed OWNERSHIP_CONTRACT obligations (rows 51-§6.5, 57, 58, 67, 71, 72, 73, 75, 78, 79, 80) + §11.10 renumber + §1.1.19 Logger invariant + §2.9 Logger port spec + §11.11 Track 2 FE.
- 5c retroactively landed the hexagonal port boundary in `next/internal/ports/` with 100% coverage.
- Root PLAN.md DROP_5 row + all 9 sub-drop inner PLAN.md state fields are consistent.
- mage check repo-wide green.
- All routed advisories aggregated into REFINEMENTS.md at L1 close.
- OWNERSHIP_CONTRACT.md row 70 properly reframed as `LANDED VIA DROP_5c`.

---

## Evidence sources used

- `git log --oneline -25` for commit-history boundary across DROP_5 sub-drops.
- `git status -s` clean working tree confirmation.
- `git ls-files next/internal/ports/` — 6 files all tracked.
- `Read` on SPEC.md (lines 1-78 for §1.1 invariants; 236-336 for §3.1; 645-680 for §4.3; 1700-1799 for §11/§12/§13).
- `Read` on OWNERSHIP_CONTRACT.md (lines 1-90).
- `Read` on REFINEMENTS.md (full file, 89 lines).
- `Read` on root PLAN.md (full file).
- `Read` on container DROP_5 PLAN.md, all 9 sub-drop inner PLAN.md state headers.
- `Read` on 5b PLAN.md droplet decomposition (§1 + §2).
- `Read` on 5c PLAN.md droplet decomposition + Closeout commitment section.
- `Read` on 5c BUILDER_QA_FALSIFICATION.md for LATENT-LOW catalog (Attack 4, 10, 14, etc.).
- `Read` on `next/internal/ports/types.go`, `ports_test.go`.
- `rg` audits: `§1\.1\.[0-9]+`, `§3\.1\.[0-9]+`, `§7`, `§1.1.17`, `DROP_[0-9]+`, `DROP_1[0-9]`, `DROP_5b retroactive`, `LANDED VIA`, `DepManifestParser|StdlibDetector|IDBuilder|TailSymbolFor`, `enrichment_status|code.GoBlock|code.PythonBlock`, `hylla-applied-with-tests|forthcoming GDD-primitives`, `internal/lang/go|internal/lang`, `go/ast|go/token|go/types`, `Track 1|Track 2`, `github.com/evanmschultz/hylla[^-]`, `TBD|TODO|FIXME|FUTURE §`.
- `Bash` (`cd next && mage check` from worktree root) — exit 0.
- Hylla MCP — UNAVAILABLE per spawn overrides; all evidence via Read / Bash / rg / git.

---

## Attacks

### Attack 1 — Cross-sub-drop SPEC contradictions (REFUTED)

**Hypothesis:** 5.1-5.7 amendments contradict each other where two sub-drops touched the same SPEC §-region from different angles. Specifically, 5.2 declared `capability_tier.file_write_mode` enum, 5.4 declared mode semantics, 5b.4 reconciled the enum split; check for residual contradiction.

**Walk-through:** SPEC §1.1.3 (lines 21-27) names `Mode 1 read-only-graph`, `Mode 2 shadow-metadata`, `Mode 3 (two variants) hylla-applied / hylla-applied-with-tests`. SPEC §3.1.3 table row at line 269 enum reads `read-only-graph / shadow-metadata / hylla-applied / hylla-applied-with-tests`. Note text reads `mode semantics defined in §1.1.3 (landed in DROP_5.4); hylla-applied and hylla-applied-with-tests are the two variants of mode 3 per §1.1.3`. Three sites (§1.1.3 prose at SPEC:21, Mode 3 bullet at SPEC:25, §3.1.3 table at SPEC:269) all use consistent "two variants" terminology per 5b.4 R3 absorption. `rg "forthcoming GDD-primitives"` returns 0 matches (stale wording removed). REFUTED.

**Conclusion:** No contradiction. The file_write_mode enum-vs-semantics ownership boundary between 5.2 and 5.4 was actually reconciled by 5b.4.

### Attack 2 — Orphan SPEC cross-references (REFUTED)

**Hypothesis:** Sub-drops that amended SPEC.md may have left `§X.Y` cross-refs pointing to sections that no longer exist or were renumbered post-amendment.

**Walk-through:** `rg "§1\.1\.20|§1\.1\.21" SPEC.md` returns 0 matches — no forward-pointers to unauthored §1.1.X slots. `rg "§3\.1\.16|§3\.1\.17"` returns 0 matches. `rg "§6\.12|§6\.13|§6\.14|§6\.15"` returns 0 matches. `rg "§7\.\d+"` family is heavily used (54 matches) but all point to subsections that exist (§7.1 ready-queue, §7.2 pool sizing, §7.6 output_mode dispatch, §7.7 model_keypath resolution). The bracket-marker `[FUTURE §4.1.1-status]` is removed (per 5b.2 droplet AC 3 — `rg "\[FUTURE §4\.1\.1-status\]" SPEC.md` returns 0 matches). All §1.1.17 / §7 anchors land on present text. REFUTED.

### Attack 3 — Cumulative DROP_X numbering integrity (REFUTED)

**Hypothesis:** 5b.6 R2 absorbed §11.10 renumber to POLYGLOT XII.2 canonical (DROP_6=Logger, DROP_7=StoragePort, DROP_8=Algorithm registry, DROP_9=Concept registry, DROP_16=Go language adapter). Other SPEC sections may still carry STALE DROP_X numbering that contradicts §11.10 post-5b.6.

**Walk-through:** Audited every DROP_N reference in SPEC.md via `rg "DROP_[0-9]"` + `rg "DROP_1[0-9]"`.

Sites checked:
- SPEC:232 — "Logger SPEC text pre-committed in DROP_5b" — consistent with §11.10 line 1717 DROP_6 Logger.
- SPEC:652 — "DROP_8 ships the registry skeleton" — consistent with §11.10 line 1719 DROP_8 Algorithm registry.
- SPEC:1712-1736 — §11.10 numbered list DROP_3-DROP_31+ — internally consistent.
- SPEC:1742-1748 — §11.11 parallel/sequential explanation — uses same DROP_N references.
- SPEC:1754 — `DROP_6F — stil-solid scaffold` — Track 2 FE-series numbering, distinct from Track 1 DROP_6=Logger. No collision (suffix `F` distinguishes).

No stale DROP_X numbering. The 5b.6 R2 renumber + Track 2 FE addition is cleanly internally consistent. REFUTED.

### Attack 4 — Trust sub-axis anchor coverage (REFUTED)

**Hypothesis:** 5b.5 R2 added §1.1.17/§7 anchors at 6+3 sites. The anchor pattern may be inconsistent and an operation-path-bearing §1.1.X invariant may be missing an anchor.

**Walk-through:** `rg "§1\.1\.17 and §7" SPEC.md` returns 26 matches; `rg "§1\.1\.17" SPEC.md` returns 35 matches. All §1.1 anchored sites confirmed via Read:
- §1.1.2 (polyglot tree-sitter) — anchored "Polyglot parsing operations ... run per §1.1.17 and §7."
- §1.1.3 (Mode 1/2/3 prose) — each mode body carries an anchor.
- §1.1.7 (token efficiency) — anchored "operation paths in this invariant — schema-rewriting, dynamic kind-filter application, and tools/list generation — run per §1.1.17 and §7."
- §1.1.11 (LSP-required) — anchored "LSP query and dep-edge resolution operations run per §1.1.17 and §7."
- §1.1.16 (search-result + graph-nav consumer-gate) — anchored.
- §1.1.14 (Hylla never runs tests) — UNANCHORED, by design — declarative prohibition with no concurrent operation paths to anchor (per 5b.5 R2 absorption Note: "skipped — purely declarative prohibition — no concurrent operation paths to anchor"). This non-anchor was a deliberate decision routed to REFINEMENTS.md (entry `5b.5.R2-A`) for future SPEC-hygiene drop to decide whether to add cross-ref anchors or rely on canonical-home policy explicitly.
- §1.1.18 (concept canonical-ID slug stability) — declarative invariant; cross-refs §4.10/§6.9.
- §1.1.19 (Logger slog) — declarative prohibition (no Charm-log); not an operation-path invariant.

Pattern: §1.1.X invariants describing operation paths carry the anchor; pure declarative-prohibition invariants do not. The pattern is consistent. The four LOW advisories from 5b.5 R2 (anchor-form harmonization, §6.9 derivation anchor, §1.1.11 grammar-walk-fallback, §1.1.14 anchor-policy ambiguity) are SPEC-wide hygiene concerns rolled forward to a post-DROP_5 hygiene drop — they're not contradictions or omissions inside DROP_5's scope. REFUTED for DROP_5 close.

### Attack 5 — 5c hex-violation absorption completeness (REFUTED)

**Hypothesis:** `next/internal/ports/` exists with 6 files. Verify NO file in `next/` imports the OLD-TREE `internal/lang/go` / `internal/ports/parser.go` / `go/ast`, `go/token`, `go/types` etc.

**Walk-through (live):**
- `cd next && rg -l "internal/lang/go|internal/lang"` → zero matches.
- `cd next && rg "go/ast|go/token|go/types"` → zero matches.
- `rg "github.com/evanmschultz/hylla[^-]" --include='*.go'` after `cd next` → zero matches.
- `git ls-files next/internal/ports/` → 6 files all tracked: `types.go`, `parser.go`, `parser_fake.go`, `lsp.go`, `lsp_fake.go`, `ports_test.go`.
- `ports_test.go` imports: `context`, `errors`, `testing`, `github.com/evanmschultz/hylla-next/internal/ports` (correct — hylla-NEXT module, not old-tree hylla).
- `types.go` package declaration confirms `package ports` at line 13 with hex-discipline language-neutral types (`Position`, `Range`, `Import`, `Decl`, `ParsedFile`, `Definition`, `PackageInfo`, `Reference`).

REFUTED — hex violation absorption is complete in `next/`. Old-tree `internal/lang/go` violations remain only in reference-only old tree (CLAUDE.md confirms old tree is "reference-only — never imported by rebuild code"), pre-fixed by design.

### Attack 6 — Logger port pre-commit (5b.6) ↔ DROP_6 readiness (REFUTED)

**Hypothesis:** §1.1.19 + §2.9 + §2.4 in SPEC. Does the §2.9 port spec match what DROP_6 builder will create?

**Walk-through:**
- §1.1.19 (SPEC:44) declares Logger backed by stdlib `log/slog`; no third-party logger import. Falsifiable via `github.com/charmbracelet/log` import detection.
- §2.4 (SPEC:157 vicinity per earlier grep hit) carries the parenthetical "rebuild: 5-method slog-backed port (§2.9 + §1.1.19) — `SetLevel`/`SetPrefix`/etc. setter methods moved to `LoggerConfig`".
- §2.9 (the new section) declares port interface shape (Debug/Info/Warn/Error/With keyvals), LoggerConfig struct, slog default adapter location (`next/internal/adapters/log/slog/`), NoOp adapter location.
- §11.10 line 1717 names DROP_6 Logger port and its shape: "Logger port (slog-backed; §2.9 + §1.1.19). Port shape: Debug/Info/Warn/Error + With(keyvals) Logger; setters in LoggerConfig struct; default slog adapter; NoOp adapter. Foundational — needed by all subsequent subsystems."

Three sites internally consistent (5 + With method counts match across §2.9 + §11.10; slog backing + adapter locations match). DROP_6 builder has a coherent shape to build to. REFUTED.

### Attack 7 — mage check repo-wide live (REFUTED)

**Live run:** `cd next && mage check; echo "EXIT=$?"` →
```
	github.com/evanmschultz/hylla-next/cmd/hylla		coverage: 0.0% of statements
ok  	github.com/evanmschultz/hylla-next/internal/core	(cached)	coverage: 100.0% of statements
ok  	github.com/evanmschultz/hylla-next/internal/ports	(cached)	coverage: 100.0% of statements
EXIT=0
```
Exit 0. `internal/core` 100%; `internal/ports` 100%; `cmd/hylla` 0% (testless help-stub per DROP_3 carve-out; SKETCH §11.10 + DROP_3 closeout precedent permits). REFUTED.

### Attack 8 — REFINEMENTS.md aggregation completeness (CONFIRMED-LOW)

**Hypothesis:** 5b had 4 LOW advisories routed (line 89 entry). 5c had LATENT-LOWs across droplets (5c.1 Attack 4 LOC creep, 5c.1 Attack 10 Kind-string fail-loud, 5c.1.5 Attack 3 subpackage walk, 5c.2 Attack 7 language-agnostic regression, 5c.2 `Source []byte` deferred). Verify ALL routed items are present in REFINEMENTS.md at DROP_5 close.

**Walk-through:** `rg "DROP_5c|LOC overshoot|DeclKind|Source \[\]byte|Kind string|Subpackage walk|subtest" REFINEMENTS.md` returns ZERO matches in REFINEMENTS-content lines (only one Stream-C-finding match at line 50 from DROP_5.3 pre-DROP_5c content, framing the hex violation as DROP_6+ precondition).

REFINEMENTS.md last entry is DROP_5b at line 87-89. There is **no DROP_5c entry** in REFINEMENTS.md.

The 5c LATENT-LOWs:
- 5c.1 Attack 4 (LOC creep 248 > 200 soft ceiling — Godoc-heavy DTOs; planner LOC-budget heuristic candidate).
- 5c.1 Attack 10 (`Kind string` not typed enum — silent-typo fail-loud risk; routed to DROP_9+ structural-mapper ingest boundary).
- 5c.1.5 Attack 3 (Subpackage walk depth bleed — magefile dormant edge case).
- 5c.2 Attack 7 (Language-agnostic regression by-design — by-design item, not a finding).
- 5c.2 Source `[]byte` deferred (raw file content; future structural-mapper drops re-read from `ParsedFile.Path` if needed; routing item for DROP_9+).
- 5c.3 R1 Attack 14 (subtest-coverage symmetry — ABSORBED R2 inline; no routing needed).

**Severity LOW.** Of the 5 NEW routing items (Attack 4, 10, Subpackage walk, Source []byte, plus Attack 7 by-design), at least 3 (LOC budget, `Kind string` → DROP_9+ enum, Source []byte → DROP_9+ structural-mapper) are real future-drop routing items that the memory `[[closeout-streamline]]` says belong in REFINEMENTS.md if they're real deferred items. Attack 14 (subtest symmetry) was absorbed R2 — properly NOT routed. Attack 7 by-design — properly NOT routed. Attack 3 magefile dormant edge case — borderline.

**Counterexample status:** CONFIRMED but LOW severity. DROP_5c never had a separate Phase-7 CLOSEOUT.md aggregation pass (CLOSEOUT.md is still template-content with `YYYY-MM-DD` placeholders + angle-bracket Refinements prompt). The 5c L1-batched closeout pattern (per REFINEMENTS.md DROP_5.6 push-cadence entry line 79: "Sub-drop closeouts commit locally; L1 closeout pushes") implies the L1 (DROP_5 container) closeout is where 5c REFINEMENTS items would be aggregated. **This container close has not yet executed Phase 7 aggregation.** Routing item for the orchestrator: when closing DROP_5, append a `### DROP_5c — Hexagonal violation fix (closed 2026-05-16)` block to REFINEMENTS.md capturing the 3-5 real LATENT-LOWs surfaced across 5c.1/5c.1.5/5c.2 plus the by-design item for completeness.

**Routing:** This finding is a procedural counterexample against the container close — to be absorbed BEFORE state-flips to `done`. Severity LOW because the LATENT-LOW content itself is preserved in the BUILDER_QA_FALSIFICATION.md files (audit-trail intact); only the aggregation roll-up is missing.

### Attack 9 — OWNERSHIP_CONTRACT.md row 70 reframe accuracy (REFUTED for row 70; CONFIRMED for sibling rows)

**Hypothesis:** OWNERSHIP_CONTRACT.md row 70 should now read "LANDED VIA DROP_5c". Verify present + accurate.

**Walk-through:**
- Row 70 (line 70) reads: `**LANDED VIA DROP_5c 2026-05-16** — Hexagonal violation fix (DROP_6+ precondition). [...]` Ownership column reads: `**DROP_5c LANDED** (4 droplets: 5c.1 types, 5c.1.5 magefile fix, 5c.2 interfaces, 5c.3 fakes+tests at 100% coverage)`. Cross-ref column: `**DROP_6+** precondition met`. Row 70 reframe is present + correct per DROP_5c PLAN.md §Notes CE-1 closeout commitment.

**REFUTED for row 70 itself.** But during this audit, surfacing a CLOSELY-RELATED asymmetry:

**Sub-finding — CONFIRMED-LOW for 5b sibling rows:** Row 73 was updated to `LANDED VIA 5b.3 R1+R2 (2026-05-16)`. Row 52 was annotated `(LANDED VIA §4.2.1 SPEC.md:513 — schema-lock obligation satisfied)` inline. But the OTHER 5b-LANDED rows that 5b.1-5b.5 actually closed do NOT have `LANDED VIA 5b` markers:
- Row 57 (DepManifestParser §6.1) — `rg DepManifestParser SPEC.md` returns 2 matches at SPEC:985 + SPEC:1256 — content IS LANDED via 5b.1, but ownership column still reads `**DROP_5b retroactive** into 5.1 §6.1 adapter contract`.
- Row 58 (StdlibDetector §6.1) — `rg StdlibDetector SPEC.md` returns 2 matches at SPEC:986 + SPEC:1259 — content LANDED via 5b.1, ownership column still `**DROP_5b retroactive**`.
- Row 67 (tail_symbol per-language derivation) — `rg TailSymbolFor SPEC.md` returns matches at §6.1 + cross-ref site — content LANDED via 5b.1, ownership column still `**Carry-forward from current Hylla** (schema:17) + **DROP_5b retroactive** for per-language derivation`.
- Row 71 (code.Block decomp) — `rg "code\.GoBlock" SPEC.md` returns matches at SPEC:574, 580, 591 — content LANDED via 5b.2, ownership column still `**DROP_5b retroactive** into 5.1 §4.2`.
- Row 72 (per-language IDBuilder port) — content LANDED via 5b.1 at SPEC:987, ownership column still `**DROP_5b retroactive** into 5.1 §6.1 adapter contract`.
- Row 75 (enrichment_status predicate) — content LANDED via 5b.2 at SPEC:507 + downstream refs, ownership column still `**DROP_5b retroactive** (§4.1.1 predicate registration ...)`.
- Row 78 (hylla-applied-with-tests enum value) — content LANDED via 5b.4 at SPEC:269, ownership column still `**DROP_5b retroactive** (mechanical enum addition ...)`.
- Row 79 (§3.1.3 stale-note cleanup) — `rg "forthcoming GDD-primitives" SPEC.md` returns 0 matches — content LANDED via 5b.4, ownership column still `**DROP_5b retroactive** (mechanical wording cleanup ...)`.
- Row 80 (§1.1.17/§7 cross-ref anchors at 7 sites) — anchors PRESENT in SPEC via `rg "§1\.1\.17" SPEC.md` returning 35 matches — content LANDED via 5b.5 R1+R2, ownership column still `**DROP_5b retroactive** (mechanical anchor additions ...)`.

`rg "DROP_5b retroactive" workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` returns 14 matches — most are stale post-5b close.

**Severity LOW.** Per memory `[[plan-docs-living-only]]`: "plan docs are forward-looking only — no resolved/historical lists." The clean-consistent ([[always-lean-clean-consistent]] Rule 6) end-state would either:
- (a) STRIKE the 5b-landed rows entirely (consistent with `[[plan-docs-living-only]]`'s "git log carries resolution history" principle), OR
- (b) Mark each `LANDED VIA 5b.<droplet> (2026-05-16)` matching the row 70/73 pattern.

OWNERSHIP_CONTRACT is a coordination doc (planner-read input), not a SPEC artifact. Post-DROP_5 close it becomes historical reference. But for inheritance into DROP_6+ planning, stale `DROP_5b retroactive` labels could mislead a future planner into thinking work is still pending. **Counterexample CONFIRMED but LOW severity — does not block DROP_5 close, but cleanly-consistent end state means the orchestrator should absorb this hygiene pass at L1 close OR route it as a REFINEMENTS.md item.**

**Routing recommendation:** Container close hygiene pass — either strike 5b-landed rows OR add `LANDED VIA 5b.<N> 2026-05-16` annotations to rows 57, 58, 67, 71, 72, 75, 78, 79, 80. Row 52 already has an inline `(LANDED VIA ...)` parenthetical; pattern-match that style across the sibling rows.

### Attack 10 — Container PLAN.md state vs sub-drop states (REFUTED for sub-drops; expected-state for container)

**Hypothesis:** All 9 sub-drops marked `done` + each sub-drop dir's PLAN.md state field shows `done` + closed date; container PLAN.md state should be `building` (not yet `done` — this QA pass IS what gates the flip).

**Walk-through:**
- Sub-drop 5.1 PLAN.md line 3: `**State:** done`, closed 2026-05-12.
- 5.2 PLAN.md: `done`, closed 2026-05-12.
- 5.3 PLAN.md: `done`, closed 2026-05-14.
- 5.4 PLAN.md: `done`, closed 2026-05-14.
- 5.5 PLAN.md: `done`, closed 2026-05-15.
- 5.6 PLAN.md: `done`, closed 2026-05-15.
- 5.7 PLAN.md: `done`, closed 2026-05-14.
- 5b PLAN.md: `done`, closed 2026-05-16.
- 5c PLAN.md: `done`, closed 2026-05-16.

All 9 sub-drops in `done` state with proper closed dates. Container DROP_5 PLAN.md state is `building` per its line 3 — which is the EXPECTED interim state pending this Container QA pass + Phase 7 closeout. Root `PLAN.md` DROP_5 row also reads `building` — consistent with container internal state. After this CONTAINER_QA passes + Phase 7 closeout commits, state flips to `done`.

REFUTED — sub-drop states fully consistent.

### Attack 11 — Cross-sub-drop drift (5b markdown edits breaking 5.X SPEC references) (REFUTED)

**Hypothesis:** 5b.1-5b.6 edits to SPEC.md may have accidentally broken cross-references authored by 5.1-5.7 sub-drops (line-number drift, anchor-form drift).

**Walk-through:** Plan-QA discipline for 5b explicitly addressed this. 5b's PLAN.md §2 Droplet 5b.1 AC 6 reads: "Builder re-anchors against current §6.1 line range before editing (do NOT rely on lines 928-931 literally — re-read to find current position)." Same re-anchor mandate carries across 5b.2-5b.6. Build-QA on 5b confirmed acceptance — `rg "see §" + "per §"` audit returns 111 SPEC cross-refs, all pointing to existing sections.

Notable cross-sub-drop references:
- §1.2.4.5 references `kind=doc.Section` — landed via 5.3 §4.2.1; row 73 (5b.3) updated §6.2 Structural row to `doc.Doc, doc.Section, doc.Paragraph` to align with §4.2.1. Now coherent.
- §3.1.15 references `[graphs.<key>]` (per 5.5 §3.1.15) — referenced by §3.1.6 (line 307: "In the configuration cascade (§3.1.15), `[graphs.<key>]` sections..."). Coherent.
- §7.1 references `enrichment_status` — landed via 5b.2 row 75 — and bracket `[FUTURE §4.1.1-status]` removed. Coherent.
- §11.10 references SPEC §-numbers for each DROP_N: e.g. DROP_6 Logger refers to §2.9 + §1.1.19 (both 5b.6-landed). Coherent.

REFUTED — no cross-drift detected.

### Attack 12 — 5c untracked-types.go miss recurrence (REFUTED)

**Hypothesis:** Earlier in 5c.1 we had a tracking miss (`types.go` was untracked for several commits before being caught). Verify all 5c Go files are committed + tracked NOW.

**Walk-through:**
- `git status next/` → "nothing to commit, working tree clean".
- `git ls-files next/internal/ports/` → 6 files all tracked.
- `git ls-files --others --exclude-standard next/` → zero untracked.

REFUTED.

### Attack 13 — 5b.6 R2 §11.10 Track 1 header drop (REFUTED)

**Hypothesis:** §11.10 should NOT have an explicit `Track 1` sub-header (per 5b.6 R2 absorption — Track 2 content APPENDED inside existing §11.11 body without restructuring existing bullets under a new Track 1 sub-header).

**Walk-through:** `rg "Track 1|Track 2" SPEC.md` returns 5 matches. Reading SPEC:1710-1760:
- §11.10 (line 1710) opens: "The rebuild's drop sequence is rebuild-drop scope, not SPEC scope. SPEC names what each drop must produce; the planner subagent at each drop's Phase 1 emits droplets. Two parallel tracks run simultaneously from DROP_6 onward — Track 1 (core + language adapters) and Track 2 (Hylla FE / desktop). Full parallel-track model in `POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2`."
- §11.11 (line 1740) opens: "**Sequential** (Track 1 foundation deps stack): DROP_3 → 4 → 5 → 6 → 7 → 8 → 9 → 10 → 11 → 11.5 (all blocking; each required by the next)."
- §11.11 (line 1750): "**Track 2 — Hylla FE (parallel with Track 1):**" — bold-label inline header inside §11.11 body, listing DROP_6F through DROP_10F+.

No `### Track 1` heading (no triple-hash heading anywhere); the original §11.10 numbered list (DROP_3-DROP_31+) is preserved WITHOUT being nested under a "Track 1" sub-header, per 5b.6 R2 absorption. Track 2 is an inline `**bold**` label block at end of §11.11, per the R2 fix. REFUTED.

### Attack 14 — Concurrent 5.6/5.7 ownership conflict (algo registry output_mode + model_keypath fields) (REFUTED)

**Hypothesis:** Multiple OWNERSHIP_CONTRACT rows (76, 77) declare shared ownership across 5.5 + 5.6 + 5.7 — verify no double-definition drift.

**Walk-through:**
- Row 76: `output_mode` field in algo-entry records — 5.7 owns §7.6 dispatcher behavior; 5.6 owns §4.3 algo-entry field shape. SPEC §4.3 (line 657) declares `output_mode: enum { object, tool, auto }` with cross-ref to §7.6 for dispatcher; §7.6 (per `rg "§7\.6"`) cross-refs §4.3. Cross-references reciprocal. No double-definition.
- Row 77: `models.<algo_id>` cascade keypath family — 5.5 declares cascade location; 5.6 declares algo-entry `model_keypath` field; 5.7 declares §7.7 resolution semantics. SPEC §3.1.15 declares cascade family; §4.3 (line 658) declares `model_keypath: string` field; §7.7 (per anchors found) declares resolution semantics. Three-way cross-refs present. No drift.

REFUTED.

---

## Counterexamples

### CE-1 (LOW): REFINEMENTS.md missing DROP_5c routing block

DROP_5c surfaced 3-5 real LATENT-LOW routing items (5c.1 LOC creep, 5c.1 `Kind string` fail-loud, 5c.1.5 subpackage walk dormant, 5c.2 Source []byte deferred). REFINEMENTS.md ends at line 89 with the DROP_5b entry. No DROP_5c-titled block exists. The 5c.3 R2 subtest-symmetry advisory was properly absorbed inline (not routed). The remaining items should land at L1 (DROP_5 container) closeout per the established "L1-batched push" pattern (REFINEMENTS.md:79).

**Severity:** LOW. The advisory content is preserved verbatim in `DROP_5c_HEXAGONAL_VIOLATION_FIX/BUILDER_QA_FALSIFICATION.md`; only the L1-aggregation roll-up is missing.

**Routing:** Orchestrator absorbs at L1 closeout — append `### DROP_5c — Hexagonal violation fix (closed 2026-05-16)` block to REFINEMENTS.md capturing the 3-5 routing items.

### CE-2 (LOW): OWNERSHIP_CONTRACT.md stale `DROP_5b retroactive` labels post-5b close

9 rows (57, 58, 67, 71, 72, 75, 78, 79, 80) retain `**DROP_5b retroactive**` in the ownership column despite content having LANDED via 5b.1-5b.5 droplets. Row 70 (`LANDED VIA DROP_5c`) and row 73 (`LANDED VIA 5b.3 R1+R2`) and row 52 (inline `(LANDED VIA §4.2.1 ...)`) follow a `LANDED VIA <N>` annotation pattern; 9 sibling rows do not. Per [[plan-docs-living-only]] + [[always-lean-clean-consistent]] Rule 6: clean end-state strikes the rows OR annotates uniformly.

**Severity:** LOW. OWNERSHIP_CONTRACT is a coordination doc (planner-read input); post-DROP_5 it becomes historical reference. Stale labels could mislead a DROP_6+ planner into thinking 5b work is still pending. Audit-trail integrity is preserved (5b PLAN.md droplet decomposition + builder worklogs + git log all show LANDED status); the stale labels are a doc-hygiene gap, not a content gap.

**Routing:** Container close hygiene pass — strike OR annotate `LANDED VIA 5b.<N> 2026-05-16` on rows 57, 58, 67, 71, 72, 75, 78, 79, 80 to match the row 70 / row 73 / row 52 pattern.

---

## Unknowns

- **Hylla MCP unavailable per spawn overrides.** All evidence gathered via Read / Bash / rg / git. The 35 §1.1.17 anchor matches + 111 cross-ref matches were enumerated by rg; spot-checked individual anchors via Read; not exhaustively re-read every match. A future container-QA pass with Hylla MCP could graph-walk the §-anchor citation network for a more rigorous cross-reference completeness audit.
- **Performance §1.1.17 falsifiable targets (a) first-ingest 100k-LOC ≤ 10min on 16-core hardware; (b) incremental 100-file PR ≤ 3min; (e) parallel ≥ 50× serial baseline.** These are forward-looking falsifiable targets that DO NOT have implementation evidence yet (no `next/` ingest pipeline exists — DROP_8+ ships that). Cannot be falsified at SPEC-revision close; will be validated at first DROP_8+ benchmark run. Not a DROP_5-blocker.

---

## Verdict

**PASS** — DROP_5 container ready to close, subject to absorption of two LOW-severity hygiene CEs at L1 closeout.

- 12 attack families REFUTED with concrete evidence.
- 1 attack (CE-1) CONFIRMED-LOW: REFINEMENTS.md missing DROP_5c routing block — to be appended at L1 close.
- 1 attack (CE-2) CONFIRMED-LOW: OWNERSHIP_CONTRACT.md stale `DROP_5b retroactive` labels on 9 sibling rows — strike or uniform-annotate at L1 close.
- No HIGH/MED counterexamples surfaced.
- Cross-sub-drop coherence is clean: §1.1.X invariants land consistently; DROP_X numbering reconciled to POLYGLOT XII.2 canonical; Logger port pre-commit aligned across §1.1.19 / §2.4 / §2.9 / §11.10; hex violation absorbed in `next/internal/ports/` at 100% coverage; mage check exit 0; all 9 sub-drops in `done` state; root + container PLAN.md `building` is the expected state pre-Phase-7-flip.

LOW CEs roll to orchestrator for absorption pre-state-flip; both are markdown-only doc hygiene patches.

---

## Hylla Feedback

N/A — Hylla MCP unavailable this session per spawn prompt overrides. All evidence gathered via `Read` (SPEC.md, OWNERSHIP_CONTRACT.md, REFINEMENTS.md, sub-drop PLAN.md headers, root PLAN.md, 5c types.go + ports_test.go), `Bash` (`cd next && mage check`, `git ls-files`, `git status`, `rg`-based audits across SPEC.md + OWNERSHIP_CONTRACT.md), and `git log` for commit-history boundary. No Hylla query attempted, no fallback miss to record. Once Hylla MCP returns, a future container-QA pass could leverage `hylla_graph_nav` for SPEC §-anchor cross-reference network walks — but for this DROP_5 close, direct grep+Read evidence is authoritative because Hylla would be stale on every SPEC.md edit post the last reingest anyway.
