# DROP_4 — EnrichmentMode enum — Closeout

Written 2026-05-12 at drop-end. See `workflow/drops/WORKFLOW.md` § "Phase 7 — Closeout" for the step list.

- **Closed:** 2026-05-12
- **Final commit:** to be set on the closeout commit itself (`docs(drop-4): closeout, advance plan`)
- **CI run:** N/A — CI on this branch still runs the old-tree magefile at worktree root, not `next/`. Drop-end verification was the local `mage check` from `next/`. Release-flow CI cutover is a later drop.

Hylla currently runs **lean closeout** (single orch, only two aggregations: refinements + Hylla feedback). Ledger and wiki rollups are deferred.

**Failures retention.** Every QA round, every builder round, every plan revision stays in tree forever. Never `git rm` plan / QA / builder artifacts.

## What this drop produced

- New typed string enum `core.EnrichmentMode` in `next/internal/core/enrichment_mode.go` (51 LOC) with three constants (`EnrichmentModeStructuralOnly` / `EnrichmentModeEmbeddingsOnly` / `EnrichmentModeFull`), `String()` method, `IsValid()` method, and the locked SKETCH §3 godoc shape incorporating the §9.10 R3 boundary-discipline contract (A3.a zero-invalid + A3.b boundary-guarantee + A3.c no-re-trim downstream).
- Co-located external-package tests in `next/internal/core/enrichment_mode_test.go` (139 LOC, 4 `TestX` functions, 13 table cases across six case groups including a JSON silent-acceptance harness) achieving 100.0% coverage on `internal/core` per `mage checkPkg internal/core`.

## How it went

- **Cascade machinery shakedown — 1-droplet handling.** DROP_4 was the cascade's first 1-droplet drop. The workflow handled it cleanly: planner emitted a single droplet 4.1 with 13 acceptance bullets (A1–A13 with A11 withdrawn at R2), the WORKFLOW.md `_BLOCKERS.toml` rule correctly fired vacuously (single immediate child = no ledger file), and the sketch-QA → plan-QA → build-QA cycle ran without phase-shape distortion.
- **R3 prose-only absorption pattern validated.** Sketch-QA R2 surfaced 4 prose-tightening counterexamples (C13/C14/C15 + C5/M16). R3 absorbed them as ~10 lines of edits across §9.10 + §8.14 + §5 with no R3 sketch-QA round. This is the deferred-finding-turn-around-in-prose pattern surfaced as "disproportionate cost trap" by R2 falsification's process observation. Codified for future drops in SKETCH §11 step 2.
- **R2 plan absorption pattern validated.** Plan-QA R1 surfaced 7 confirmed counterexamples + 3 non-blocking proof notes. All 8 mechanical mitigations absorbed in PLAN R2 with no R2 plan-QA round (matches DROP_3 R2-no-plan-QA precedent).
- **TDD-RED-GREEN clean** per builder report. RED phase deliberately produced compile errors (test file imports `core.EnrichmentMode` before the type exists); GREEN phase added the production file; first `mage checkPkg internal/core` passed at 100% coverage with no REFACTOR phase needed.
- **Build-QA closed green on round 1.** Proof `pass-with-notes` (14/14 bullets PASS on semantic intent, 2 DROP_3-inherited sentinel-wording notes routed to refinements). Falsification `pass` (18 attack vectors REFUTED, 1 LOW accept-as-risk observation routed to refinements).

## Hylla Feedback Aggregation

Minimal this drop. The rebuild's `next/` is not a separately ingested Hylla artifact yet (deferred per SESSION_HANDOFF — too little surface). Subagent Go-symbol-discovery work this drop bypassed Hylla almost entirely; the orchestrator used `hylla_search_keyword` once during sketch-phase research to verify the current-tree `EnrichmentMode` constants. No new MCP misses recorded.

- **Positive control — `EnrichmentMode structural_only embeddings_only full_enrichment` keyword lookup worked first-try.** `hylla_search_keyword(query="EnrichmentMode structural_only embeddings_only full_enrichment", artifact_ref="github.com/evanmschultz/hylla@main", fields=["content", "docstring"])` returned the three constants on ranks 1, 2, and 9 of the result set with full `parent_id` / `file_path` / `docstring` payloads. Multi-keyword query that combines the symbol name + all three wire-string values worked cleanly — second positive control after DROP_3's `OpenVersionEnd` lookup. Trend: when the query is a concept-shaped multi-term combination of symbol + content tokens, keyword lookup converges fast.
- **Cross-worktree `Read` permission boundary (session sandbox issue, NOT Hylla).** The builder attempted `Read` on `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/core/ingest_modes.go` from the `polyglot-foundation/` session and was permission-denied. The session sandbox is scoped to the polyglot-foundation worktree. The builder fell back to SKETCH + PLAN + SPEC verbatim string-value citations, which were authoritative. This is a session-sandbox configuration issue, not a Hylla index gap — `hylla_node_full` against `github.com/evanmschultz/hylla@main/internal/core/EnrichmentModeStructuralOnly` would have worked but was not attempted because the SPEC documents already provided the needed wire strings.
- **No new MCP fallback misses to record.** All other QA-side Hylla Feedback subsections reported N/A (Hylla is Go-only; non-Go cascade-markdown review work bypasses Hylla by design per CLAUDE.md § Code Understanding Rules item 3).

## Refinements

Three usage findings from build-QA Round 1 surfaced for future-drop absorption. Append to `REFINEMENTS.md` § DROP_4 section.

- **Build-QA proof F1 — sentinel `head -1 ... | grep -qE '^package core_test$'` is line-position-fragile.** The test file in DROP_4 (matching DROP_3's `artifact_ref_test.go` convention) leads with a `// Package core_test ...` docstring on lines 1-4 and `package core_test` on line 5. The line-1-anchored sentinel mismatches the actual file shape even though the semantic intent (external test package, not placeholder) holds. **Refinement**: rephrase as line-agnostic `grep -nE '^package core_test$' next/internal/core/enrichment_mode_test.go` returns exactly 1 match. Apply to future drops' SKETCH/PLAN sentinel templates. Inherited from DROP_3's SKETCH §8.7 — DROP_3's plan-QA accepted the same sentinel; this is a drift accumulating across drops.
- **Build-QA proof F2 — sentinel `grep -r "github.com/evanmschultz/hylla[^-]" next/` matches prose, not imports.** Returns 3 prose hits (`next/README.md` ×2, `next/internal/core/artifact_ref.go:43` godoc comment ×1) at HEAD and at `HEAD~1` — all DROP_3-inherited. Zero hits in any `.go` import statement. The sentinel's stated intent ("no old-tree module IMPORTED") is met. **Refinement**: rephrase to quoted-import-statement form: `grep -rE '"github.com/evanmschultz/hylla[^-]"' next/ --include='*.go'` returns zero matches. Apply to future drops.
- **Build-QA falsification F1 — no compile-time `var _ fmt.Stringer = ...` interface assertion** on `EnrichmentMode`. Today's code satisfies `fmt.Stringer` via the `(m EnrichmentMode) String() string` method, but a future receiver-mode change (e.g. flipping to pointer receiver) could silently break interface satisfaction without a test failure. Falsification recommended accept-as-risk with a "better landed as a project-wide convention" framing. **Refinement candidate for a future hygiene drop**: add `var _ fmt.Stringer = EnrichmentModeStructuralOnly` (and equivalent for other typed-string-alias enums when they land) to lock the interface contract at compile time. Apply to `internal/core` package-wide.

## Hylla Self-Reingest

- **Triggered:** Not triggered for DROP_4.
- **Mode:** N/A.
- **Source:** N/A.
- **Result:** Deferred — the rebuild artifact (`github.com/evanmschultz/hylla-next@polyglot-foundation`) is still not ingested as a separate Hylla artifact. DROP_3 closeout deferred ingest because the rebuild had too little semantic surface (4 `.go` files) for semantic search to add value over direct `Read`. DROP_4 adds 2 more `.go` files for a total of 6 — still below the meaningful-surface threshold. The trigger for first-ingest remains "when the rebuild has 5+ files with significant content" per SESSION_HANDOFF §2.6, where the threshold is content-density not pure file count. Re-evaluate at DROP_5 close (Logger port or StoragePort interface would likely cross the threshold).
