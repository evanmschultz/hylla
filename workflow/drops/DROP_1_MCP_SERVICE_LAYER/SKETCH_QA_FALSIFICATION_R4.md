# Drop 1 — SKETCH QA Falsification — Round 4

**Verdict:** fail
**Reviewed sketch:** SKETCH.md (post-QA-round-3 revisions, 2026-05-09)
**Round-3 reference:** SKETCH_QA_FALSIFICATION_R3.md (verdict: fail; C1 + C2 unmitigated, C3 + C5 Mitigated, C4 Accepted)

Round-3 unmitigated attacks (C1, C2) and the Mitigated/Accepted residuals (C3, C5, C4) all received corresponding round-3 revisions. Re-attacking those revisions:

- **C1 (§7.2 rewrite)** — closed cleanly. Every `MCPInstanceConfig` reference in the sketch now attributes the type intro to Drop 2. No surviving leak.
- **C3 (§5.1 lead-in "All rules below are bidirectional")** — closed cleanly. The lead-in covers the asymmetry without forcing per-rule rephrasing.
- **C5 (§4.16 forward-looking reframe)** — closed cleanly. The "introduced in Drop 2 per §5.1; extended in Drops 3-4" anchor disambiguates the research-summary's drop attribution.
- **C2 (new §2.6 branch declaration)** — **partially closed**. The mechanism (declaration in sketch body, not in changelog) follows the A4 pattern correctly. **But the wording introduces a NEW ambiguity** ("current branch" vs explicit "`main`") which round 4 attacks below as **D1**.

Round-4 verdict is **fail** because D1 lands at major severity as Unmitigated.

---

## New attacks (round 4)

### D1 — §2.6 "current branch" wording is ambiguous; the dev's resolution was specifically `main`, but §2.6 reads as "wherever the planner is when they spawn"
- **Severity:** major
- **Sketch target:** §2.6 line 71 ("**Drop 1 lands on the current branch.** DROP_2 (per project `PLAN.md` — 'Hylla SPEC.md, foundational specification for the rebuild on a new branch') is independent of Drop 1 and tracked separately. Drop 1's service-layer extraction stands alone on the current branch; the rebuild branch is DROP_2's territory."); changelog line 8 ("**C2 (round-3 falsification UNMITIGATED) — required fix applied**: ... Dev clarified DROP_2 is independent; Drop 1 lands on current branch.")
- **Attack:** the round-2 B7 dev resolution that C2 propagates was: "DROP_2 is independent of Drop 1; Drop 1 lands on current branch" — recorded verbatim in `SKETCH_QA_FALSIFICATION_R2.md` and the round-2 changelog. The dev's statement was made in a conversation where the active git branch was `main` (per `gitStatus` `Current branch: main` and `Main branch ... main`). "Current branch" in the dev's spoken context unambiguously meant `main`.
  - But §2.6's body inherits "current branch" verbatim. The Phase 1.2 planner subagent reading `SKETCH.md` standalone has NO conversation context. They will read "Drop 1 lands on the current branch" as: "Drop 1 lands on whatever branch the orchestrator was on when this sketch was authored — figure it out from `git log` / `PLAN.md` / context cues."
  - Counter-scenario 1: by the time the planner spawns, the dev may have created a feature branch (e.g. `drop-1-mcp-service`) for the cascade work. The planner reads "current branch" — does that mean `main` (the project's eternal trunk), or `drop-1-mcp-service` (the active checkout's branch)? `WORKFLOW.md` Phase 6 implies merging back to `main` for `mage check` + push, which suggests `main` is canonical, but a feature-branch flow is also valid Hylla cascade discipline.
  - Counter-scenario 2: §11 References cite `github.com/evanmschultz/hylla@main` as the Hylla self-ingest source. §11's `@main` is the artifact_ref convention (latest snapshot). The planner could legitimately conflate "current branch" with "the branch `@main` resolves to" and assume the literal git branch is `main`. This is the intended reading — but it's INFERRED, not stated.
  - The round-3 C2 attack's required-revision phrasing was: "**Drop 1 lands on the current `main` branch.** DROP_2 (Hylla SPEC.md, per project root PLAN.md row 22) authors a foundational specification document for ongoing work on `main`, NOT a separate rebuild branch." Note: the C2 fix recommendation explicitly named `main` — the actual §2.6 revision dropped the explicit `main` and kept only "current branch."
  - This is the same pattern A4 attacked at round 1: load-bearing design facts under-specified at decision-point, leaving the planner to reverse-engineer the answer. The A4 fix locked §8.6 in §2.5 with explicit reasoning. The C2 fix should lock the branch as `main` explicitly, not as the deictic "current."
- **Evidence:** §2.6 line 71 (full text quoted above); SKETCH_QA_FALSIFICATION_R2.md lines 90-104 (B7 attack + dev resolution); SKETCH_QA_FALSIFICATION_R3.md lines 25-35 (C2 attack + required revision explicitly recommending "current `main` branch"); §11 line 378 (`github.com/evanmschultz/hylla@main`); `gitStatus` `Current branch: main`.
- **Status:** Unmitigated.
- **Required revision:** §2.6 line 71 replace "Drop 1 lands on the current branch" → "**Drop 1 lands on the `main` branch.**" Throughout §2.6 replace "the current branch" / "current branch" → "`main`" (4 occurrences total per round-3 wording). The DROP_2-independence claim stays; the "rebuild branch" framing (DROP_2's territory) stays. The literal branch name closes the deictic gap.

### D2 — §2.6 self-citation "Per the A4 precedent established in §2.5" is incorrect; A4 was the round-1 ATTACK, the precedent is §2.5's LOCK
- **Severity:** minor
- **Sketch target:** §2.6 line 71 ("Per the A4 precedent established in §2.5, load-bearing branch policy goes in the sketch body — not in changelogs or QA artifacts — so a planner subagent reading `SKETCH.md` standalone has full branching context.")
- **Attack:** the §2.6 sentence cites "the A4 precedent established in §2.5." But:
  - A4 is the **round-1 falsification attack** that flagged decision-smuggling at §8.6 (per `SKETCH_QA_FALSIFICATION.md` round-1 + the round-1 changelog at line 35: "**A4 (falsification UNMITIGATED)**: §8.6 (by-domain vs flat package split) moved out of 'open decisions' — locked as decided in §2.5"). A4 itself is an **attack name**, not a precedent.
  - The **precedent** is the **fix** — §2.5's lock pattern that resulted from the A4 attack: "load-bearing design facts go in the sketch body, not in QA artifacts." That pattern is what §2.6 invokes.
  - The phrasing "the A4 precedent established in §2.5" conflates attack name with the resulting lock pattern. Future readers (Phase 1.2 planner, downstream-drop authors) reading §2.6 may search for "A4" expecting to find a precedent definition — they will find an attack, not a pattern.
  - Less load-bearing than D1 because the citation conflates attack-name with fix-pattern but doesn't change the operative meaning of §2.6's claim.
- **Evidence:** §2.6 line 71; round-1 changelog line 35 (A4 = falsification attack); §2.5 line 70 (the actual lock).
- **Status:** Mitigated.
- **Required revision:** §2.6 line 71 replace "Per the A4 precedent established in §2.5" → "Per the §2.5 lock pattern (load-bearing design facts go in the sketch body, not in QA artifacts)." OR shorter: "Per the §2.5 precedent." Either drops the attack-name confusion. Optional fix; not blocking.

### D3 — §4.16's "introduced in Drop 2 per §5.1, extended in Drops 3-4" framing is forward-tense in a current-state section; §4 promises Hylla-current-state research
- **Severity:** minor
- **Sketch target:** §4.16 line 117 ("**Config flow is layered already**: `core.DefaultConfig` → resolved file ... → `.hylla/.env` → env-var overrides → CLI-flag overrides (`internal/cli/config.go:58-87`). The future per-MCP-instance config layer (allowlist + scope + capability + shadow) is a localized addition — introduced in Drop 2 per §5.1, extended in Drops 3-4 — via new flags on `parseMCPArgs` + a new config layer on `mcpServer`. Drop 1 introduces NO new config types; this paragraph describes the slot Drops 2-4 fill.")
- **Attack:** §4 is framed as "**Hylla-side current state** (research findings, evidence-cited)" (line 92). §4.16 originally read as a research summary describing where future MCP-instance config plumbing **could** go (research-summary tone). The round-3 C5 fix re-attributed type intro to Drop 2 by adding the explicit forward-pointer "introduced in Drop 2 per §5.1, extended in Drops 3-4."
  - The forward-pointer is technically accurate, but it shifts the §4.16 paragraph's voice from research-summary ("here's where the slot is") to design-commitment ("here's where the work happens"). §4 is supposed to be the BEFORE picture. After the C5 fix, §4.16 is part-BEFORE (config flow today), part-AFTER (Drops 2-4 attribution).
  - Less load-bearing than D1 because the AFTER content is bracketed and explicitly noted as describing Drops 2-4 — a careful reader can disambiguate. But the §4 framing's promise (current state only) is partially broken.
  - Round-3 C5 was Mitigated; this is the residual structural smell.
- **Evidence:** §4 lead line 92 ("Hylla-side current state"); §4.16 line 117 (post-C5 revision quoted above).
- **Status:** Mitigated.
- **Required revision:** none required for the load-bearing content. Optional cleanup: split §4.16 into §4.16a (current state — config flow today) and a forward-pointer at §4.16b (or move the forward-pointer to §6.1's pure-refactor framing, which is the right home for Drop 1's "no new types" claim). Not blocking.

### D4 — Changelog's "trajectory converging" framing is a weak optimism cue, not a load-bearing claim — but the **next sentence** under-specifies what closure looks like
- **Severity:** nit
- **Sketch target:** changelog line 13 ("Round-3 sketch-QA verdicts at `SKETCH_QA_PROOF_R3.md` (FAIL; C1 + C2 propagation orphans) + `SKETCH_QA_FALSIFICATION_R3.md` (FAIL; C1 + C2 unmitigated, C3 + C5 Mitigated, C4 Accepted). Round-4 sketch-QA spawns after this revision lands. **Trajectory converging: round 2 had 5 unmitigated; round 3 has 2; both surgical.**")
- **Attack:** the "trajectory converging: round 2 had 5 unmitigated; round 3 has 2; both surgical" is empirically defensible (5 → 2 IS a real reduction). But it sets an expectation that round 4 should land 0 unmitigated. **D1 above breaks that expectation.** The changelog's prediction was not formally a claim — but it primes the dev to expect closure. If round 4 lands one or more unmitigated attacks, the trajectory framing becomes a sycophantic mis-read.
  - Independent re-checking with `feedback_no_sycophancy_verify_first.md`: the round-3 falsification's verdict integrity self-check (round-3 file lines 122-130) confirmed all prior verdicts. That's correct discipline. The changelog's "converging" claim is a separate, optimistic forward-projection — it could be falsified by round 4 producing new attacks (which it does).
  - Not a counterexample to Drop 1's correctness; it's a tone observation.
- **Evidence:** changelog line 13; round 4's D1 finding (above) showing the convergence claim was premature.
- **Status:** Accepted (changelog tone, not a design claim; the round 4 D1 finding itself is the rebuttal to the "converging" framing — that's enough).
- **Required revision:** none required. If the dev wants tighter framing, drop the convergence sentence and let the bare numbers speak.

### D5 — §6.7.6 three-option list (α / β / γ) under cascade-design re-attack: option α is **valid** under §2.2 but γ is **strictly preferable** when the planner has Phase-1-Phase-2 cascade routing available; round-3 C4 Accepted was correct, but round 4's pass needs to confirm no option violates the §2.2 droplets-share-package rule
- **Severity:** nit
- **Sketch target:** §6.7.6 lines 227-231 (three options α / β / γ).
- **Attack:** re-checking each option against `AGENT_CASCADE_DESIGN.md §2.2` (droplets sharing a Go package MUST have explicit `blocked_by`):
  - **α (by service package, 7 sub-drops)**: every sub-drop edits `internal/cli/mcp_*.go` files. The cascade rule applies at droplet level (within a sub-drop), AND at sub-drop level (between sub-drops sharing a package). The sketch text at line 228 says "every sub-drop edits shared `internal/cli/mcp_tools.go` handlers — sub-drops serialize via `_BLOCKERS.toml` per §6.7.9." This is `_BLOCKERS.toml` discipline at sub-drop level — valid per §2.2 (serialize via `blocked_by`). REFUTED — option α complies.
  - **β (by source file, 5 sub-drops)**: 4 sub-drops own non-`mcp_tools.go` source files (parallel-able since they touch different files within `internal/cli`); 1 sub-drop ("`mcp_tools.go` rewiring") touches the shared registration file last. But ALL FIVE sub-drops are in the `internal/cli` Go package — they share a compile unit per `AGENT_CASCADE_DESIGN.md §2.2`. Strictly speaking, they should serialize via `blocked_by` even though their files don't overlap. The sketch text at line 229 doesn't address this. Is this a real violation? `AGENT_CASCADE_DESIGN.md §2.2` rule is "droplets sharing a Go package MUST have explicit `blocked_by`" — the rule is at droplet (file+test) level, not at sub-drop level. Sub-drops decompose into droplets; if sub-drop A's droplets and sub-drop B's droplets all edit `internal/cli` but disjoint files, each pair of droplets across sub-drops still shares a package. **Open ambiguity**: does §2.2 force blocked_by between cross-sub-drop droplets in the same package, or only within-sub-drop droplets?
  - **γ (two-phase)**: Phase 1 = parallel skeletons in NEW packages (`internal/service/<pkg>/`) — no shared package, OK. Phase 2 = serialized rewiring in `internal/cli`. The Phase 2 sub-drop's droplets must serialize via `blocked_by` — that's the §2.2 path. Phase 1 droplets are in DIFFERENT new packages, so no §2.2 issue. REFUTED — γ complies cleanly.
  - β has the open ambiguity (cross-sub-drop §2.2 enforcement). The sketch's three-option presentation doesn't flag this. The planner could pick β assuming "sub-drops can run in parallel where they don't share `paths` / `packages`" (sketch language) without realizing the **package**-level serialization (not just file-level) applies.
  - This is the same pattern as round-2 B4 — sketch presents options at file-level when the rule is at package-level. The round-2 fix added the "shared-file serialization constraint" framing to §6.7.6 + §6.7.9, but the **package-level** constraint isn't explicit in the option descriptions.
  - Counter-argument: §6.7.9 line 234 says "droplets sharing a package MUST have explicit `blocked_by`" — that's the package-level rule. So β's planner would correctly serialize within `internal/cli` per §6.7.9. The option-list framing at §6.7.6 is just summary; the constraint at §6.7.9 is operative. Mitigated.
- **Evidence:** §6.7.6 lines 227-231; §6.7.9 line 234; `AGENT_CASCADE_DESIGN.md §2.2`.
- **Status:** Mitigated.
- **Required revision:** none required. Optional clarification: §6.7.6 option β line 229 add "(all 5 sub-drops touch the `internal/cli` package; per §6.7.9 + `AGENT_CASCADE_DESIGN.md §2.2`, droplets across sub-drops still serialize via `blocked_by`)."

### D6 — §12 "Pending updates" item 6 says planner spawns after open-decision sign-off, but doesn't enumerate the resolved §8 decisions; round-3's C2 fix CHANGED the open-decision count by adding §2.6 — but §8 still says "Six gating decisions (was seven; §8.6 by-domain split was locked in §2.5 per A4)"; the branch lock in §2.6 is a NEW lock that should reduce the count
- **Severity:** minor
- **Sketch target:** §8 line 308 ("**Six gating decisions** (was seven; §8.6 by-domain split was locked in §2.5 per A4). Sketch-QA may surface more."); §2.6 line 71 (new branch lock); §12 item 6 line 391 ("Then: Phase 1.2 of `WORKFLOW.md` — orchestrator spawns the planner subagent with this sketch + drop's `PLAN.md` reference + open-decisions resolutions...").
- **Attack:** §8 lists six gating decisions (8.1-8.6 in current numbering). The round-1 §A4 lock removed the original §8.6 (by-domain split, locked in §2.5). The round-3 C2 fix added §2.6 (Drop 1 branch lock). Was the branch question ever in §8?
  - Reading §8 (lines 308-314): the six current open decisions are 8.1 (tool-name dot-vs-underscore), 8.2 (capability tier names), 8.3 (shadow auto_cleanup default), 8.4 (mutation tool naming), 8.5 (user-supplied bound-param values), 8.6 (CLI-flag vs env-var support).
  - The branch question was NEVER in §8 — it was raised in round-2 falsification as B7 (after sketch was authored), resolved by dev statement, propagated as §2.6 in round 3. So §2.6's lock doesn't reduce the §8 count — the count was always six (post-§A4 lock).
  - But §8 line 308 says "Sketch-QA may surface more." It surfaced one (B7/C2/§2.6); the resolution is locked in §2.6, not in §8. That's the A4 pattern correctly applied — locks live in §2 (boundary), not §8 (open decisions). Clean.
  - Mitigated. The asymmetry between "open decisions" (§8) and "locked decisions" (§2 / §2.5 / §2.6) is structural, not a defect.
- **Evidence:** §8 line 308; §2.6 line 71; §12 line 391.
- **Status:** Mitigated.
- **Required revision:** none required.

### D7 — §6.4.2(c) "If a builder finds a remaining caller during extraction, the planner is alerted and the call site migrates to direct service calls in the same droplet" violates atomic-droplet sizing
- **Severity:** minor
- **Sketch target:** §6.4.2(c) line 187 ("If a builder finds a remaining caller during extraction, the planner is alerted and the call site migrates to direct service calls in the same droplet.")
- **Attack:** §6.4.2(c) describes the `tuiService.explorerMCPServer()` deletion path. The fallback handling — "remaining caller migrates to direct service calls in the same droplet" — extends the droplet's scope at runtime. Per `AGENT_CASCADE_DESIGN.md §2.1` (droplet sizing: ~80 LOC, ≤3 files) and `CLAUDE.md` § Drops and Droplets ("if a droplet is too large, add more droplets inside its parent plan rather than stretching one droplet"), this fallback is an open-ended droplet-stretch.
  - Counter-argument: the fallback is a contingency for an unexpected discovery during builder extraction. The expected case is no remaining callers (per §6.5.5c grep). The contingency phrasing acknowledges that real codebases sometimes have hidden callers. The droplet-stretch only happens if the contingency fires — typical case is the droplet stays atomic.
  - Risk: a builder hitting the contingency may stretch the droplet rather than escalate to the planner (path of least resistance under deadline pressure). The sketch language "the planner is alerted" is the gate, but builders aren't always disciplined about alerting. Mitigated by §6.5.5c's grep AC, which catches the case at QA time even if the builder silently stretched.
  - Not a counterexample to Drop 1's correctness; a process-discipline observation.
- **Evidence:** §6.4.2(c) line 187; `AGENT_CASCADE_DESIGN.md §2.1`; `CLAUDE.md` § Drops and Droplets.
- **Status:** Mitigated.
- **Required revision:** none required. Optional improvement: §6.4.2(c) tighten to "If a builder finds a remaining caller during extraction, **the builder MUST escalate to the orchestrator before stretching the droplet**; the planner decides whether the call-site migration lands in the same droplet or a follow-up." Makes the gate explicit.

---

## Re-attack of round-3 unmitigated fixes (C1, C2)

| Round-3 fix | Genuinely closed? | Notes |
|---|---|---|
| **C1 (`MCPInstanceConfig` leak in §7.2)** | **Yes** | §7.2 line 266 now reads: "Extend `core.MCPInstanceConfig` with scope + capability + shadow fields. Drop 2 introduces the type with transport + tool-list fields (per §5.1); Drop 3 extends; Drop 4 adds shadow-mutation fields. Drop 1 introduces NO new types." Consistent with §5.1 line 143 ("The first axis-introducing drop (Drop 2 — transport + tool list) introduces `core.MCPInstanceConfig`"). §4.16 line 117 ("introduced in Drop 2 per §5.1, extended in Drops 3-4") also consistent. §6.8 ContextBlocks (lines 238-248) correctly carries no `MCPInstanceConfig` ContextBlock — Drop 1 introduces no new types. **All `MCPInstanceConfig` references in the sketch attribute the type intro to Drop 2.** Cross-section consistency restored. |
| **C2 (B7 propagation — new §2.6)** | **Partially** | §2.6 line 71 declares the branch policy in the sketch body, following the A4 pattern correctly (load-bearing design fact in §2 boundary, not in changelog or QA file). The B7 dev resolution content is faithfully captured. **BUT** the wording "current branch" inherits the deictic ambiguity from the dev's spoken resolution rather than locking the literal branch name `main`. **D1 above flags this as Unmitigated** — surgical fix, but the round-3 C2 fix did not fully eliminate the gap C2 was supposed to close. Additionally, §2.6's self-citation to "the A4 precedent" is technically a citation precision issue (D2 above, Mitigated). |

---

## Re-attack of round-3 mitigated fixes (C3, C5)

| Round-3 fix | Properly closed? | Notes |
|---|---|---|
| **C3 (rule-list bidirectional lead-in)** | **Yes** | §5.1 line 135 reads: "**All rules below are bidirectional** — a config tuple violates the rule whichever side is missing. The explicit 'symmetric inverse' phrasing on rule 4 (Shadow × Tool list) is illustrative; the same logic applies to every rule." This collapses the asymmetry without forcing per-rule rephrasing. Re-checking each rule against bidirectional applicability:<br>• Rule 1 (Capability × Tools, mutation): bidirectional applies — `--allow-mutation` with no mutation tool in `--allow-tools` is a dead-config inverse. Covered.<br>• Rule 2 (Capability × Tools, ingest): same logic. Covered.<br>• Rule 3 (Shadow × Capability, auto-copy): `--shadow-auto-copy=false` (default) with `--allow-mutation` is fine; the bidirectional applies in the sense of "auto-copy without mutation = fail-loud" stated direction. Inverse "mutation without auto-copy = also a configuration choice" — NOT a fail-loud case (mutation has uses without auto-copy). The lead-in's "all rules bidirectional" claim overstates here. **Slight residual.** Not load-bearing; the rule's stated direction covers the operational fail-loud case.<br>• Rule 4 (Shadow × Tools): explicit symmetric inverse stated. Covered.<br>• Rule 5 (Scope × Tools): bidirectional applies — scope binding to a tool that doesn't accept the bound param is a fail-loud case. Inverse: tool requires a param that the scope doesn't bind — that's a runtime error, not startup. Different gate. The lead-in's "all rules bidirectional" claim doesn't fit cleanly here either.<br>**Verdict**: the C3 fix correctly closes the rule-1+2 inverse gap (the actual asymmetry the round-3 attack found) but the lead-in's universal "all bidirectional" framing slightly over-generalizes for rules 3 + 5. Not blocker; the operative cases are covered. |
| **C5 (§4.16 forward-looking reframe)** | **Yes** | §4.16 line 117 reads: "...The future per-MCP-instance config layer (allowlist + scope + capability + shadow) is a localized addition — introduced in Drop 2 per §5.1, extended in Drops 3-4 — via new flags on `parseMCPArgs` + a new config layer on `mcpServer`. Drop 1 introduces NO new config types; this paragraph describes the slot Drops 2-4 fill." The Drop 2 attribution + Drop 1 disclaimer disambiguate cleanly. **D3 above** flags a residual structural smell (forward-tense in current-state §4) but it's a Mitigated observation, not a load-bearing gap. |

---

## All-prior-rounds verdict integrity

Quick check: are A1/A2/A4/A10/B1+B9/B2/B4/B7/C1/C2 still all closed in the current sketch?

| Attack | Round | Original verdict | Current state |
|---|---|---|---|
| A1 (TUI 4 roles) | 1 | UNMITIGATED → fix landed | **Closed** — §6.4.2 (a/b/c/d) + ACs 6.5.5a-d + integration test 6.6.9 + RiskNote 6.7.8 all present. D7 above is a process-discipline observation on §6.4.2(c), not an A1 reopen. |
| A2 (orthogonality) | 1 | UNMITIGATED → fix landed | **Closed** — §5 line 121 ("five independent axes ... fail-loud at instance startup"). §5.1 join-validation rule list (5 rules + bidirectional lead-in) intact. |
| A4 (decision smuggling) | 1 | UNMITIGATED → fix landed | **Closed** — §2.5 lock present at line 70. §8 line 308 says "Six gating decisions." D2 above flags a citation precision issue at §2.6's A4-reference, not an A4 reopen. |
| A10 (`_BLOCKERS.toml`) | 1 | UNMITIGATED → fix landed | **Closed** — §6.8 line 242 + §6.7.9 line 234. |
| B1 + B9 (`MCPInstanceConfig` smuggling) | 2 | UNMITIGATED → fix landed | **Closed** — every type-intro reference attributes to Drop 2 (§4.16, §5.1, §7.2). C1's leak is closed (verified above). |
| B2 (Shadow × Tool list) | 2 | UNMITIGATED → fix landed | **Closed** — §5.1 rule 4 with explicit symmetric inverse + bidirectional lead-in. |
| B4 (sub-drop cut) | 2 | UNMITIGATED → fix landed | **Closed** — §6.7.6 three options α/β/γ, planner determines. D5 above re-attacks each option against §2.2; all three pass (β has minor option-list-framing residual, Mitigated). |
| B7 (DROP_2 branching) | 2 | RESOLVED by dev → propagation gap (C2) | **Partially closed** — §2.6 lock exists; D1 above flags the "current branch" deictic gap as Unmitigated. The B7 content is resolved; the propagation mechanism's wording isn't fully tight. |
| C1 (§7.2 stale claim) | 3 | UNMITIGATED → fix landed | **Closed** (verified above in C1 re-attack). |
| C2 (B7 → §2.6) | 3 | UNMITIGATED → fix landed | **Partially closed** — D1 above re-opens the same propagation surface that C2 was meant to close, just with a different surgical fix needed. |

**Summary**: A1/A2/A4/A10/B1+B9/B2/B4/C1 fully closed. B7/C2 closed in mechanism (declaration in sketch body) but D1 surfaces a wording residual within the same section. Round 4 lands one major Unmitigated (D1), one minor Mitigated (D2, D3, D5, D6, D7), one nit Accepted (D4).

---

## Memory-rule + adjacent-work conflicts

### `feedback_no_v2_naming.md` — clean
- Visual scan of the round-3 sketch text for "v2" / "version 2" patterns:
  - `v0.46.0` (mark3labs/mcp-go semver) — library version, OK.
  - `dgraph_v25.dql` — DGraph project's version naming, file path, OK.
  - `_R2` / `_R3` / `_R4` / "round-2" / "round-3" / "Round 4" / "QA round 2" / "QA round 3" / "round 4" — round numbering per `WORKFLOW.md` convention, NOT version naming. Line 13 ("round 2 had 5 unmitigated; round 3 has 2") is round numbering. Line 389 ("Round-4 sketch-QA spawns") is round numbering. Line 391 ("Round 4 spawns after this revision") is round numbering. Clean.
  - No "Drop 1 v2," no "service-layer v2," no "MCP v2," no "graph_edit v2," no "DROP_2 v2." Clean.
- **Specifically: round-tagging vs version-tagging**: `Round 4` is positioned as ordinal sequence (1, 2, 3, 4) within the QA round naming convention from `WORKFLOW.md` ("plan-QA writes round-suffixed files"). It is not a re-version of any concept (no "Round 4 of MCPInstanceConfig," no "Round 4 of service layer"). Clean.

### `project_hylla_pre_mvp.md` — clean
- §1 frames Hylla as a "flexible primitives provider" — pre-MVP plumbing, not a shipped-product upgrade. §6.1 "Pure refactor. No behavior change." is about LOCAL test invariants per §6.6.1. §10 (out-of-scope) lists future drops without invoking shipped-product vocabulary.
- §2.6's "rebuild branch is DROP_2's territory" framing — does this contradict the memory rule? The memory rule says "rebuild is the design, not a successor; functionality parity is for internal continuity only." §2.6's "DROP_2 ... rebuild on a new branch" wording adopts the project `PLAN.md` row 22's "rebuild" language verbatim (quoted from `PLAN.md` to faithfully cite the source). The sketch's own framing of Drop 1 is "service-layer extraction" — not "rebuild." DROP_2's "rebuild" is documented as DROP_2's territory, not Drop 1's. The memory rule applies to DROP_2's framing, not Drop 1's. Drop 1 ≠ rebuild ≠ successor. Clean.
- The §2.6 phrasing "Drop 1 lands on the current branch" + "DROP_2 ... rebuild branch" does not imply Drop 1 is a successor to a shipped product — it's parallel infrastructure work (refactor on `main`, spec authoring on a separate doc-track). Clean.

### `feedback_no_sycophancy_verify_first.md` — round-4 self-attack
- Round 4 attacks the round-3 verdicts directly:
  - **Was C1 actually load-bearing?** Yes — §7.2's stale claim directly contradicted §5.1's revised attribution. The proof sibling found the same defect independently. C1 was real.
  - **Was C2 actually load-bearing?** Yes — the A4 precedent established that load-bearing design facts go in the sketch body, and B7's resolution is load-bearing for the planner. C2 was real. **And D1 above shows C2's fix didn't fully close the gap** — the round-4 attack on §2.6's "current branch" wording finds a fresh residual in the same surface. The C2 attack was correct in identifying the propagation surface; the round-3 fix was incomplete in its execution.
  - **Did round 4 over-flag D1?** Re-checking: the dev's spoken resolution was "current branch" (per `SKETCH_QA_FALSIFICATION_R2.md` lines 90-104, transcribed verbatim from the dev's statement). The dev said "current branch," not literally "main." Is D1 demanding more precision than the dev intended? **Counter:** the dev's spoken context implied `main` (the project's eternal trunk; `gitStatus` confirms branch=main); the planner subagent reading SKETCH.md standalone has no spoken context. The C2 attack's required-revision phrasing explicitly recommended "current `main` branch" (combining the dev's word with the literal name). The round-3 §2.6 fix kept "current branch" without the literal `main`. D1 doesn't over-flag — it asks for the same explicit-name precision the round-3 attack already named.
  - **Was D5 over-flagging on the option-list framing?** Re-checking: the round-3 C4 attack flagged the option-list framing as hiding γ-recommendation, Accepted under "planner has decomposition autonomy." D5's re-attack adds a different angle (cross-sub-drop §2.2 enforcement on β) but also lands as Mitigated. The Accepted/Mitigated framing of both rounds is consistent. Not over-flagging.
- **Round-3 verdict integrity confirmed.** Round-4 takes the round-3 verdicts as defensible and adds D1-D7 as new findings.

### `feedback_tillsyn_enforces_templates.md` — N/A
- Sketch is on the Hylla side; Tillsyn-template adoption is Tillsyn's responsibility per §3.2 / §3.4. Not a Hylla-side concern for this drop.

### Cascade-rule conflicts (`AGENT_CASCADE_DESIGN.md` re-check)

- **§2.2 droplets-share-package serialization**: §6.7.6 options α / β / γ all serialize correctly via `_BLOCKERS.toml` per §6.7.9 (D5 above re-confirms). Compliant.
- **§5.3 sub-drop decomposition mandate**: §6.7.6 line 227 + §6.8 line 242 preserve the mandate ("Sub-drop decomposition is required"). Compliant.
- **Droplet sizing (§2.1)**: §6.4.2(c) line 187 has a contingent droplet-stretch escape clause (D7 above, Mitigated). Compliant in expected case.
- **§6.5.5 sub-letters (a/b/c/d)**: each is yes/no-verifiable per the cascade rule for ACs. Round-2 B5 was Mitigated; round-3 didn't re-attack; round-4 confirms each sub-letter has explicit grep / integration-test verification. Compliant.

### DROP_2 cross-reference — clean (per round-3 + round-4 D1 caveat)
- §2.6 references DROP_2's "rebuild on a new branch" wording from project `PLAN.md` row 22 verbatim. The round-3 C2 fix correctly propagated B7's content into the sketch body. D1's residual (current-branch deictic) doesn't change the cross-reference correctness — it changes the wording precision of Drop 1's own branch declaration.

---

## Summary

- **Unmitigated (1)**: D1 (§2.6 "current branch" wording inherits deictic ambiguity from dev's spoken resolution; should be literal `main`).
- **Mitigated (5)**: D2 (§2.6 A4 self-citation precision), D3 (§4.16 forward-tense in current-state §4), D5 (§6.7.6 option-list framing residual), D6 (§8 open-decision count vs §2.6 lock asymmetry), D7 (§6.4.2(c) droplet-stretch contingency).
- **Accepted (1)**: D4 (changelog "trajectory converging" framing — round 4 D1 itself is the rebuttal).

**Verdict: fail.** One Unmitigated attack lands at major severity:

- **D1** is a load-bearing planner-input gap. The Phase 1.2 planner subagent reads `SKETCH.md` standalone and needs the literal branch name `main` in §2.6, not the deictic "current branch" inherited from the dev's spoken context. **Surgical 1-line fix** — replace 4 occurrences of "current branch" / "the current branch" in §2.6 with "`main`" (the literal branch name).

**Round-3 fixes for C1 / C3 / C5 closed cleanly.** C2's mechanism (declaration in sketch body, A4 pattern) is correct; only the wording needs the literal-name lock. C4 stays Accepted.

**All prior-round attacks (A1/A2/A4/A10/B1+B9/B2/B4/B7/C1) closed and remain closed in the current sketch.** C2's surgical residual is the only unfinished propagation.

**Round-4 progress vs round 3**: round 3 had 2 Unmitigated (C1 + C2); round 4 has 1 Unmitigated (D1, a wording residual of the C2 fix). The trajectory is genuinely converging, but the round-3 changelog's "converging" claim was premature — D1 disproves the implicit "round 4 will land 0 unmitigated" expectation. After D1's 1-line fix, round 5 should close the sketch-QA loop.

---

## Hylla Feedback

Per `CLAUDE.md` § "Code Understanding Rules," recording every Hylla MCP miss that forced a fallback.

**N/A — round was MD-only, no Go code under review.** The round-4 attack surface is entirely sketch-internal consistency, deictic-wording precision, changelog-vs-body propagation, round-3-fix re-attacks, and memory-rule re-checks. All evidence-gathering used direct `Read` on `SKETCH.md` (full file, 394 lines), `SKETCH_QA_FALSIFICATION_R3.md`, `SKETCH_QA_PROOF_R3.md`, `SKETCH_QA_FALSIFICATION_R2.md`, `SKETCH_QA_PROOF_R2.md`, the project root `PLAN.md`, and the drop's `PLAN.md`. The SKETCH and supporting documents are MD files (not Go code), so Hylla's Go-only index does not cover them per `CLAUDE.md` § "Code Understanding Rules" rule 3. No `hylla_*` MCP queries were issued this round because no Go code symbol resolution was needed.

**Bash sandbox denials**: bash `grep` invocations for cross-checking `MCPInstanceConfig` references and branch wording were denied this round (2 attempts). Worked around via visual scan of the full SKETCH.md content (read in single 394-line pass). The visual-scan fallback path is slower for raw-text searches but adequate for sketch-QA scope. **Same environment artifact as rounds 2 + 3 — not a Hylla gap.**
