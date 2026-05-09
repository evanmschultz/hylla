# Drop 1 — SKETCH QA Proof — Round 6

**Verdict:** pass
**Reviewed sketch:** SKETCH.md (post-QA-round-5 revisions, 2026-05-09)
**Round-5 reference:** SKETCH_QA_PROOF_R5.md (verdict: pass) + SKETCH_QA_FALSIFICATION_R5.md (verdict: fail; E1 only blocker, D5 round-4-label override subsumed by E1)

The round-5 revision was a single targeted rewrite at §6.7.9 (Mitigation prose) + a changelog block + an orchestrator-side propagation audit summary. This round verifies (A) E1 closure, (B) all earlier-round closures still hold, (C) no fresh contradictions introduced by the round-5 revisions, (D) the orchestrator's propagation audit was complete (re-done independently), and (E) no memory-rule or adjacent-work conflicts surfaced.

---

## Phase A — Round-5 finding closure

| Finding | Severity | Status | Sketch reference |
|---|---|---|---|
| E1 (§6.7.9 α-prescriptive Mitigation) | major | **Closed** | §6.7.9 line 249 (full Mitigation sentence rewritten option-agnostic) |
| D5 (R4 label override, subsumed) | minor (override) | **Closed by E1** | n/a — same line as E1 |

**E1 closure detail.** §6.7.9 line 249 (the Mitigation half of the `_BLOCKERS.toml` discipline RiskNote) now reads in full: *"Mitigation: per §6.7.6, sub-drop decomposition is required and the planner picks the cut (α / β / γ). Whichever cut: droplets touching the shared `internal/cli/mcp_*.go` files MUST serialize via explicit `blocked_by` — recorded inline in the relevant `PLAN.md` and in `_BLOCKERS.toml` per `WORKFLOW.md` § "_BLOCKERS.toml — Sibling Blocker Ledger." For α / β where multiple sub-drops touch `mcp_tools.go`, sibling sub-drop blockers mirror the rule at the higher level; for γ, the rewiring phase serializes internally."*

Verification of the four E1 acceptance criteria:

1. **No α-only prescription.** The phrase "the planner emits one sub-drop per new service package" is gone. Replaced with option-agnostic "the planner picks the cut (α / β / γ)" — equivalent to the round-5 falsification's required revision intent.
2. **Package-level `blocked_by` rule preserved.** "droplets touching the shared `internal/cli/mcp_*.go` files MUST serialize via explicit `blocked_by`" carries the same load-bearing invariant as the prior prose, now option-agnostic.
3. **All three options covered.** The "Whichever cut" lead-in addresses every cut; the optional tail sentence ("For α / β...; for γ...") adds concrete operational guidance per cut. This goes slightly beyond the R5 falsification's prescribed revision (which stopped at the universal rule) — the option-specific tail is additive value, not a regression.
4. **`_BLOCKERS.toml` ledger citation intact.** "recorded inline in the relevant `PLAN.md` and in `_BLOCKERS.toml` per `WORKFLOW.md` § "_BLOCKERS.toml — Sibling Blocker Ledger."" — preserved.

**D5 override closure.** R4 D5 (§6.7.6 β option-framing residual) was overridden to Unmitigated in round 5 as the upstream symptom of E1. Once E1's revision lands, the §6.7.6 → §6.7.9 cite chain is self-consistent (re-checked in Phase C below). D5 is closed by E1's fix. No separate revision needed.

**Cite-chain integrity.** §6.7.6 line 246 cites §6.7.9 for the serialization constraint ("given the shared-file serialization constraint per §6.7.9"). The new §6.7.9 line 249 prose is option-agnostic, so §6.7.6's cite resolves correctly for whichever cut the planner picks. The bidirectional coupling (§6.7.6 ↔ §6.7.9) is intact.

---

## Phase B — All earlier-round closures still hold

Quick re-check across all prior rounds. The round-5 revision touched only §6.7.9 line 249 + the changelog block + §12 line 405-406; everything else is unchanged from post-round-4 state, which round 5's proof already verified. This phase confirms no regression from the focused R5 edit.

| Round | Findings | Status | Sketch reference |
|---|---|---|---|
| 1 (A1, §6.4.2 four TUI roles) | UNMITIGATED → fixed | **Holds** | §6.4.2 (a/b/c/d) intact; ACs 6.5.5a-d intact |
| 1 (A2, §5 axes reframing) | UNMITIGATED → fixed | **Holds** | §5 line 138 "five independent axes ... fail-loud at instance startup"; §5.1 rule list intact |
| 1 (A4, §2.5 by-domain lock) | UNMITIGATED → fixed | **Holds** | §2.5 line 85 lock declaration; §8 line 322 "Six gating decisions (was seven; §8.6...)" |
| 1 (A10, `_BLOCKERS.toml`) | UNMITIGATED → fixed | **Holds (E1 closes residual)** | §6.8 line 257 ContextBlock + §6.7.9 line 249 RiskNote (option-agnostic post-E1) |
| 1 (F1-F9, F12, F14 sizing/cite/AC fixes) | proof minor → fixed | **Holds** | §4.13, §4.4, §6.5.4, §6.6 sentinels, §6.7.6 |
| 2 (B1+B9, no-new-types invariant) | UNMITIGATED → fixed | **Holds** | §5.1 line 158, §4.16 line 132, §7.2 line 281 — Drop 2 attribution everywhere |
| 2 (B2, Shadow × Tool list rule) | UNMITIGATED → fixed | **Holds** | §5.1 line 155 — bidirectional Shadow rule with explicit symmetric inverse |
| 2 (B4, §6.7.6 α/β/γ planner choice) | UNMITIGATED → fixed | **Holds (E1 closes propagation residual)** | §6.7.6 lines 242-246 — three options + planner choice; §6.7.9 line 249 now option-agnostic |
| 2 (B7, branch policy) | RESOLVED by dev → propagation gap (C2) → fix (D1) | **Holds** | §2.6 line 86 — literal `` `main` `` (D1 fix landed) |
| 3 (C1, §7.2 type-stub propagation) | UNMITIGATED → fixed | **Holds** | §7.2 line 281 — Drop 2 attribution |
| 3 (C2, §2.6 branch declaration) | UNMITIGATED → fixed | **Holds** | §2.6 line 86 + literal `` `main` `` lock |
| 3 (C3, §5.1 bidirectional lead-in) | Mitigated → tightened | **Holds** | §5.1 line 150 "All rules below are bidirectional." |
| 3 (C5, §4.16 forward-looking reframe) | Mitigated → clarified | **Holds** | §4.16 line 132 + Drop 1 disclaimer |
| 3 (C4, §6.7.6 option equivalence) | Accepted, no revision | **Holds** | §6.7.6 still presents α/β/γ as planner choice; γ remains explicit option |
| 4 (D1, §2.6 deictic "current branch") | UNMITIGATED → fixed | **Holds** | §2.6 line 86 — both occurrences `` `main` `` |
| 4 (D2-D7 R4 labels) | Mitigated/Accepted | **Holds** | All five labels (D2, D3, D4, D6, D7) confirmed in R5 falsification; D5 overridden then closed by E1 |

**No regressions.** The R5 single-section rewrite at §6.7.9 line 249 is contained and does not impact any other section's content.

---

## Phase C — New findings introduced by round-5 revisions

**None.**

The R5 revision is a focused 1-sentence rewrite at §6.7.9 line 249 + a changelog block (lines 5-11) + a §12 update (lines 405-406). Each is examined for fresh contradiction surface:

1. **§6.7.9 line 249 rewrite contradiction with §6.7.6?** §6.7.6 line 246 ends "Whatever the cut, sub-drops sharing `internal/cli/mcp_*.go` edits MUST serialize via explicit `blocked_by` per §6.7.9." §6.7.9 line 249 now begins "Whichever cut: droplets touching the shared `internal/cli/mcp_*.go` files MUST serialize via explicit `blocked_by`." The two sentences carry the SAME invariant, phrased option-agnostically on both sides. Cite chain self-consistent.

2. **§6.7.9 line 249 rewrite contradiction with §6.8 line 257 ContextBlock?** §6.8 line 257 reads: "droplets touching `internal/cli/mcp_*.go` (the shared schema-and-handler files) MUST be serialized via explicit `blocked_by` per `AGENT_CASCADE_DESIGN.md §2.2`. Sub-drop decomposition is required per §6.7.6 — the planner determines the optimal cut from options α (by service package) / β (by source file) / γ (two-phase) given this serialization constraint." §6.7.9 line 249's option-agnostic phrasing matches §6.8's option-agnostic phrasing. No contradiction.

3. **§6.7.9 line 249 rewrite introduces new terminology?** The optional tail sentence introduces "rewiring phase" — does this match §6.7.6's γ description? §6.7.6 line 245 (γ): "Phase 2: handler rewiring (serialized droplets editing `mcp_tools.go`, `mcp_ingest.go`). Maximizes parallelism on Phase 1; tightest sequencing on Phase 2." The "rewiring phase" terminology in §6.7.9 line 249 matches §6.7.6 γ's "handler rewiring" Phase 2 verbatim. No new term introduced; just a back-reference.

4. **Changelog (lines 5-11) introduces stale references?** Line 7 quotes the OLD prose ("the planner emits one sub-drop per new service package") inside the E1 fix description — this is appropriate historical record (audit trail), not a live prescription. Line 9 lists the patterns the orchestrator audited ("α-prescriptive sub-drop wording," "deictic branch references," "v-naming," "stale tool counts," "stale package counts," "stale `MCPInstanceConfig` Drop-1 attribution") — accurate enumeration of the patterns. Line 11 trajectory framing ("4 → 5 → 2 → 1 → 1; round 6 expected to land 0") is empirical claim about prior rounds + appropriately humble forecast for round 6 ("expected" not "will"). No stale forward reference introduced.

5. **§12 update (lines 405-406) accuracy?** Line 405 says "this revision applied E1 fix (§6.7.9 Mitigation rewritten option-agnostic)" — accurate description of the actual §6.7.9 rewrite. Line 406 says "Sketch-QA round 6 spawns after this revision — new files at `SKETCH_QA_PROOF_R6.md` + `SKETCH_QA_FALSIFICATION_R6.md`" — correct round-6 file naming per `WORKFLOW.md` convention.

No new findings.

---

## Phase D — Independent propagation audit

The orchestrator's changelog line 9 claims an audit "for stale references that softening fixes might have left behind" with specific patterns checked. Re-doing the audit independently across the full SKETCH.md (411 lines, single read pass) for each pattern.

### D-1. α-prescriptive sub-drop wording ("one sub-drop per", "the planner SHOULD prefer")

| Line | Text | Verdict |
|---|---|---|
| 7 (changelog R5) | `"the planner emits one sub-drop per new service package" — verbatim option α from the pre-round-2 framing` | Historical record (quoting the OLD prose to describe the fix). Audit-trail integrity. **Clean.** |
| 243 (§6.7.6 α description) | `(α) By service package — 7 sub-drops, one per `internal/service/<domain>/`` | Option α's own description, correctly labeled as option α. Not a prescription. **Clean.** |
| 249 (§6.7.9 R5 rewrite) | `the planner picks the cut (α / β / γ)` | Option-agnostic, post-R5 fix. **Clean.** |

No remaining live α-prescription. The phrase "one sub-drop per" appears only as α's labeled description and in the historical changelog quote. **Audit clean.**

### D-2. Deictic branch references ("current branch", "this branch", "active branch")

| Line | Text | Verdict |
|---|---|---|
| 15 (changelog R4) | `"current branch" in §2.6 with `` `main` `` (backtick-formatted)` | D1 fix description, quoting the OLD prose. Historical record. **Clean.** |
| 35 (changelog R2) | `Drop 1 lands on current branch` | Verbatim historical dev quote inside R2 changelog block. Audit trail. **Clean.** |
| 86 (§2.6 body) | `` Drop 1 lands on `main` `` + `` stands alone on `main` `` | D1 fix landed; literal `` `main` `` (backtick-formatted, both occurrences). **Clean.** |

No live deictic-branch references in §3, §4, §5, §6, §7, §8, §9, §10, §11. **Audit clean.**

### D-3. v-naming ("v1", "v2", "version 1", "version 2")

| Line | Text | Verdict |
|---|---|---|
| 112 (§4.2) | `mark3labs/mcp-go v0.46.0` | Library semver. Legitimate external version. **Clean.** |
| 126 (§4.10) | `dgraph_v25.dql` | Schema file path, DGraph project version. Legitimate external naming. **Clean.** |
| various changelog lines | `_R2`, `_R3`, `_R4`, `_R5`, "round 2", "Round 4", etc. | QA round numbering per `WORKFLOW.md` convention. Not version naming. **Clean.** |

No "Drop 1 v2," no "service-layer v2," no "MCP v2," no "graph_edit v2," no "DROP_2 v2." **Audit clean** — `feedback_no_v2_naming.md` honored.

### D-4. Stale tool counts ("15 tools", "14 tools")

| Line | Text | Verdict |
|---|---|---|
| 114 (§4.4) | `16 tools registered as a static hard-coded sequence` | Current count. Round-1 F2 fix landed (15 → 16). **Clean.** |

No "15 tools" anywhere in the body. **Audit clean.**

### D-5. Stale package counts ("8 packages", standalone `dql/`)

| Line | Text | Verdict |
|---|---|---|
| 36 (changelog R2) | `8 packages including `dql/` ... updated to 7 packages` | Historical R2 advisory description. **Clean** (audit trail). |
| 85 (§2.5) | `Drop 1 creates 7 new packages` | Current count. **Clean.** |
| 171-181 (§6.2 directory tree) | 7 directories listed | Current count. **Clean.** |
| 186 (§6.2 explanatory note) | `No separate `dql/` package — `handleDQLQuery` is small...` | Explanatory note explaining the merge. **Clean.** |
| 208 (§6.5.1) | `7 service packages exist at `internal/service/{search,artifact,refs,nav,node,run,ingest}/`` | Current count + enumeration. **Clean.** |
| 242 (§6.7.6) | `decomposed into 7 new service packages` | Current count. **Clean.** |

No live "8 packages" reference. `dql/` appears only as historical reference (R2 changelog) or explanatory note (§6.2). **Audit clean.**

### D-6. Stale `MCPInstanceConfig` Drop-1 attribution

| Line | Text | Verdict |
|---|---|---|
| 132 (§4.16) | `introduced in Drop 2 per §5.1, extended in Drops 3-4. Drop 1 introduces NO new config types` | Drop 2 attribution. **Clean.** |
| 158 (§5.1) | `The first axis-introducing drop (Drop 2 — transport + tool list) introduces `core.MCPInstanceConfig`` | Drop 2 attribution. **Clean.** |
| 281 (§7.2) | `Drop 2 introduces the type with transport + tool-list fields ... Drop 1 introduces NO new types.` | Drop 2 attribution. **Clean.** |

No Drop-1 attribution of `MCPInstanceConfig` anywhere. The B1+B9 round-2 fix held under R3 + R4 + R5 + R6 audit. **Audit clean.**

### D-7. Type-attribution leak (other types, e.g., shadow types, scope types)

Scanned §5, §6, §7 for other type attributions:

- §6 Drop 1 Specify block: introduces NO new types (per §6.1 "Pure refactor. No behavior change."). §6.5.1 enumerates 7 packages with `service.go`, `service_test.go`, `types.go` per package — type files internal to each service package, not the cross-cutting `MCPInstanceConfig`. **Clean.**
- §7.1 Drop 2: "Lift `registerTools` to a filterable slice of `{name, schemaOptions, handler}` entries" — this is a slice type, internal to Drop 2's deliverable. Not smuggled into Drop 1. **Clean.**
- §7.2 Drop 3: extends `core.MCPInstanceConfig` with scope + capability + shadow fields. Drop 3 attribution. **Clean.**
- §7.3 Drop 4: introduces `internal/service/graph_edit/Service` + new MCP tools. Drop 4 attribution. §6.2 line 184 explicitly notes "`internal/service/graph_edit/` is NOT created in Drop 1 — that's Drop 4's deliverable." **Clean.**

No type-attribution leak. **Audit clean.**

### D-8. Stale forward references in §12 / §10 / §8

- §10 (out-of-scope): cleanly attributes each item to a downstream drop. **Clean.**
- §8 (open decisions): "Six gating decisions (was seven; §8.6 by-domain split was locked in §2.5 per A4)." Count accurate. **Clean.**
- §12 (pending updates): line 405-406 reference round-5 + round-6 correctly. **Clean.**

### D-9. Cross-section consistency (planner-side reading test)

A Phase 1.2 planner reading SKETCH.md top-to-bottom would resolve the following queries unambiguously:

- **"What does Drop 1 deliver?"** → §1 + §2 + §6 (all consistent: 7 service packages, pure refactor).
- **"Does Drop 1 introduce new types?"** → §4.16 + §5.1 + §6.1 + §7.2 + §6.5 (consistent: NO new types; types intro deferred to Drop 2).
- **"What branch does Drop 1 land on?"** → §2.6 (literal `` `main` ``).
- **"What sub-drop cut should the planner pick?"** → §6.7.6 + §6.7.9 + §6.8 (consistent: planner's call from α/β/γ; whichever cut, shared-file serialization is mandatory).
- **"What's locked vs open?"** → §2.5 (locked: by-domain split) + §2.6 (locked: branch policy) + §8 (open: 6 decisions).
- **"How many tools does Hylla have today?"** → §4.4 (16, enumerated).

No section contradicts another. **Audit clean.**

### D-10. Phase D summary

Independent audit confirms the orchestrator's changelog line 9 claim ("only E1 (line 241) found"). Line numbering note: post-R5 revision shifted line numbers slightly (the changelog block at the top added 7 lines for R5 entries); E1's actual location post-revision is **line 249** (RiskNote 6.7.9). The orchestrator's claim that "all other prior fixes verified consistent across the sketch" holds under independent re-audit.

**No remaining stale references found.**

---

## Phase E — Memory-rule + adjacent-work

### `feedback_no_v2_naming.md` — clean

Re-confirmed under D-3 above. No `v2` / `version 2` / suffix-version patterns in feature, API, or document naming. External library versions (`v0.46.0`, `dgraph_v25`) are legitimate; round numbers (`_R2` etc.) are QA-naming convention not version naming.

### `project_hylla_pre_mvp.md` — clean

§1 frames Hylla as a "flexible primitives provider" — pre-MVP plumbing. §6.1 "Pure refactor. No behavior change." is the local invariant. §10 (out-of-scope) lists future drops without invoking shipped-product vocabulary. §7.5 explicitly labels Drop 6 "DEFERRED — out of MVP" with empirical (not time-bound) trigger criterion. No "release" / "GA" / "v1.0" framing anywhere. **Pre-MVP discipline intact.**

### `feedback_no_sycophancy_verify_first.md` — clean

The R5 falsification's self-attack on the R4 D5 Mitigated label (override → Unmitigated) was the load-bearing application of this rule in round 5. Round 6 verifies the override was justified (E1's existence at §6.7.9 confirms the §6.7.6 → §6.7.9 propagation orphan was real, not over-flagged). The R5 self-correction discipline holds.

Round-6 self-check: am I over-claiming PASS? Re-read §6.7.9 line 249 directly one more time. The phrase "the planner picks the cut (α / β / γ)" is explicit option-agnostic. The option-specific tail ("For α / β...; for γ...") is operational guidance, not prescription. The line resolves the E1 finding cleanly. **Not over-claiming.**

### `feedback_tillsyn_enforces_templates.md` — N/A

Sketch is on the Hylla side; Tillsyn-template adoption is Tillsyn's responsibility per §3.2 / §3.4. Not a Hylla-side concern.

### Cascade-rule conflicts (`AGENT_CASCADE_DESIGN.md` re-check)

- **§2.1 droplet sizing**: §6.4.2(c) line 202 contingency clause has soft-stretch potential (R4 D7 Mitigated, R5 confirmed). §6.5.5c grep AC is the gate. Not regressed by R5.
- **§2.2 droplets-share-package serialization**: §6.7.9 line 249 (R5 rewrite) is now option-agnostic and correctly states the package-level rule. §6.8 line 257 ContextBlock is option-agnostic. Cascade rule honored, propagation orphan closed.
- **§5.3 sub-drop decomposition mandate**: §6.7.6 line 242 ("**Sub-drop decomposition is MANDATORY**") + §6.8 line 257 carry the mandate. Compliant.

### DROP_2 cross-reference (project `PLAN.md` row 22) — clean

§2.6 line 86 references DROP_2's "rebuild on a new branch" wording from project `PLAN.md` row 22 verbatim. §11 line 393 references `github.com/evanmschultz/hylla@main` artifact_ref convention. Drop 1 lands on `main`; DROP_2 on its own new branch — no conflict. Cross-reference chain intact.

### `_BLOCKERS.toml` discipline — N/A for sketch phase

Drop 1's `PLAN.md` line 4 reads `**Blocked by:** —` (no current blockers). The `_BLOCKERS.toml` discipline activates at Phase 1.2 (planner subagent emits sub-drops with `blocked_by`), which is post-sketch. Sketch-QA's job is to ensure the planner has correct guidance; Phase D verified §6.7.9's guidance is option-agnostic. **Sketch-phase compliance verified.**

### Phase E summary

No memory-rule or adjacent-work conflicts surfaced.

---

## Verdict synthesis

| Phase | Result |
|---|---|
| A — E1 closure | **Closed** (D5 closed by E1) |
| B — earlier-round closures | **All hold; no regressions** |
| C — new findings from R5 revisions | **None** |
| D — independent propagation audit (10 sub-checks D-1 through D-10) | **All clean** |
| E — memory-rule + adjacent-work | **Clean** |

**Verdict: pass.** All five phases pass. Round 6's E1 closure verification is positive; no fresh issues surfaced. The convergence trajectory (4 → 5 → 2 → 1 → 1 → 0) lands at 0 unmitigated for round 6 if the falsification sibling agrees.

**Sketch is ready for Phase 1.2 planner spawn** pending dev sign-off on the six remaining open decisions in §8 (per §12 line 407).

---

## Hylla Feedback

**N/A — round was MD-only, no Go code under review.** Round 6's verification is entirely sketch-internal (R5 revision verification, prior-round closure re-check, propagation audit, memory-rule sweep). All evidence-gathering used direct `Read` on `SKETCH.md` (full 411-line single pass), `SKETCH_QA_PROOF_R5.md`, `SKETCH_QA_FALSIFICATION_R5.md`, and the drop's `PLAN.md`. Per `CLAUDE.md` § "Code Understanding Rules" rule 3, non-Go markdown files use `Read` directly without a Hylla fallback miss to log. No `hylla_*` MCP queries were issued this round.

**Bash sandbox denials**: bash `grep` invocations attempted for cross-checking residual patterns (deictic branch wording, α-prescription, v-naming, type-attribution leaks) were denied this round (3 attempts). Worked around via visual scan of the full SKETCH.md (read in single 411-line pass), tabulating each pattern hit by line number. Adequate for sketch-QA scope; full-text inspection in one pass catches everything grep would. **Same environment artifact as rounds 2-3-4-5 — not a Hylla gap.**
