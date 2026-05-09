# Drop 1 — SKETCH QA Falsification — Round 5

**Verdict:** fail
**Reviewed sketch:** SKETCH.md (post-QA-round-4 revisions, 2026-05-09)
**Round-4 reference:** SKETCH_QA_FALSIFICATION_R4.md (verdict: fail; D1 unmitigated, D2-D7 Mitigated/Accepted)

Round-4 fix (D1: §2.6 "current branch" → `` `main` ``) closed cleanly in §2.6 body — both occurrences ("Drop 1 lands on `main`" + "stands alone on `main`") replaced. The literal-name lock is in place.

Round 5 attacks the post-R4 revision plus re-attacks all D2-D7 labels. **One fresh Unmitigated attack lands**: E1 (a §6.7.9 propagation orphan from the round-2 B4 fix that R3 + R4 missed). The §6.7.6 option-list (α/β/γ) was softened in round 2, but §6.7.9's "Mitigation" prose still presupposes option α was chosen — directly contradicting §6.7.6's "planner determines the cut" framing. R4's D5 attack (option-list framing residual) found the upstream symptom but missed the §6.7.9 sibling. This forces the round-4 D5 Mitigated label to **override → Unmitigated** per `feedback_no_sycophancy_verify_first.md`.

Convergence trajectory: round 2 had 5 unmitigated → round 3 had 2 → round 4 had 1 → round 5 has 1 (E1, surgical 1-line fix). Round 5's verdict is `fail` only because of E1; D1 closed and the D2/D3/D4/D6/D7 labels hold. Round 6 should close.

---

## New attacks (round 5)

### E1 — §6.7.9 "Mitigation" prose presupposes option α; contradicts §6.7.6's "planner determines the cut from α/β/γ"
- **Severity:** major
- **Sketch target:** §6.7.9 line 241 (`**`_BLOCKERS.toml` discipline.**` paragraph, last sentence: "Mitigation: per §6.7.6, the planner emits one sub-drop per new service package — within each sub-drop, droplets touching the shared `internal/cli/mcp_*.go` files serialize via `blocked_by` recorded both inline in the sub-drop's `PLAN.md` and in `_BLOCKERS.toml` per `WORKFLOW.md` § "_BLOCKERS.toml — Sibling Blocker Ledger.""); §6.7.6 lines 234-238 (three options α / β / γ + "planner determines the optimal cut").
- **Attack:** §6.7.9's Mitigation sentence cites §6.7.6 with the prescription "the planner emits **one sub-drop per new service package**." That phrasing is option **α** specifically (line 235: "(α) By service package — 7 sub-drops, one per `internal/service/<domain>/`"). But §6.7.6 lines 234-238 explicitly leave the cut to the planner — three viable options (α / β / γ), with γ getting "Maximizes parallelism on Phase 1" praise (line 237). The round-2 B4 fix softened §6.7.6 from "one sub-drop per service package (mandatory)" to "planner's choice from α/β/γ" (per round-2 changelog line 26). **§6.7.9's "Mitigation" prose was not updated** — it still reads the round-1 prescription.
  - Counter-scenario 1: a Phase 1.2 planner reads §6.7.6 first, considers option β ("by source file") or γ ("two-phase"), then reads §6.7.9 and sees "the planner emits one sub-drop per new service package." They face contradiction: §6.7.6 says "your call from α/β/γ"; §6.7.9 cites §6.7.6 as if α was already chosen. The planner has to reverse-engineer which is canonical.
  - Counter-scenario 2: if the planner picks β (by source file, 5 sub-drops), §6.7.9's Mitigation guidance ("within each sub-drop, droplets touching the shared `internal/cli/mcp_*.go` files serialize via `blocked_by`") is **incomplete** — it covers within-sub-drop serialization but not **cross**-sub-drop serialization across the shared `internal/cli` package. R4 D5 raised this exact ambiguity (R4 line 71-75) and labeled it Mitigated because "§6.7.9 line 234 says 'droplets sharing a package MUST have explicit `blocked_by`' — that's the package-level rule." **But §6.7.9's Mitigation prose presupposes α**, so the cross-sub-drop guidance for β doesn't actually exist in §6.7.9 — it has to be inferred from the §2.2 cite. The R4 D5 Mitigated label was incorrect; the real defect was deeper.
  - Counter-scenario 3: if the planner picks γ (two-phase), §6.7.9's Mitigation reads even worse — γ doesn't have "one sub-drop per service package" anywhere. Phase 1 has parallel skeletons (one per new package, but those are NEW packages, not the shared `internal/cli`); Phase 2 has serialized rewiring sub-drops. §6.7.9's Mitigation prescription doesn't fit γ at all.
  - This is the **same propagation-orphan pattern as round-3 C2** (B7 dev resolution recorded in QA artifacts but not in sketch body) and round-4 D1 (round-3 C2 fix incomplete). Round 2 fixed §6.7.6 but not §6.7.9. Rounds 3 + 4 didn't catch it. Round 5 catches it.
  - Cross-section integrity: §6.7.6 line 238 cites §6.7.9 ("given the shared-file serialization constraint per §6.7.9"); §6.7.9 cites §6.7.6 ("per §6.7.6, the planner emits..."). The two sections form a tight coupling; the propagation orphan in §6.7.9 directly undermines §6.7.6's softened framing.
- **Evidence:** §6.7.9 line 241 (full prose quoted above); §6.7.6 lines 234-238 (three options); round-2 changelog line 26 (B4 fix scope); R4 D5 attack at SKETCH_QA_FALSIFICATION_R4.md lines 67-78 (option-list framing residual, Mitigated — this round overrides to Unmitigated via E1).
- **Status:** Unmitigated.
- **Required revision:** §6.7.9 line 241 last sentence — replace "Mitigation: per §6.7.6, the planner emits one sub-drop per new service package — within each sub-drop, droplets touching..." with "Mitigation: per §6.7.6, the planner picks one of options α / β / γ for sub-drop decomposition; whichever cut the planner chooses, droplets sharing the `internal/cli` Go package (across or within sub-drops) MUST serialize via explicit `blocked_by` per `AGENT_CASCADE_DESIGN.md §2.2` — recorded both inline in the relevant sub-drop's `PLAN.md` and in `_BLOCKERS.toml` per `WORKFLOW.md` § "_BLOCKERS.toml — Sibling Blocker Ledger."" Surgical 1-sentence rewrite. Closes the propagation orphan and explicitly states the package-level rule for cross-sub-drop droplets.

### E2 — Changelog line 15 + line 27 retain "current branch" verbatim quotes; visually adjacent to D1's `` `main` `` fix on line 7
- **Severity:** nit
- **Sketch target:** changelog line 15 (`**C2 ... — required fix applied**: B7's resolution ("Drop 1 lands on current branch; DROP_2 is independent" — dev statement)...`); changelog line 27 (round-2 changelog: `Dev clarified DROP_2 is independent; Drop 1 lands on current branch.`); changelog line 7 (D1 fix description: `**Fix**: replaced 2 occurrences of "current branch" in §2.6 with`` `main` ``).
- **Attack:** the changelog quotes the dev's verbatim round-2 statement ("Drop 1 lands on current branch") at line 15 and again at line 27. Round-4 D1 attacked the deictic "current branch" wording in §2.6 body and replaced it with `` `main` ``. The changelog now contains both `` `main` `` (line 7, the D1 fix description) AND "current branch" (lines 15 + 27, historical record of the dev's round-2 statement) within the same changelog section.
  - Skim-reader experience: a Phase 1.2 planner reading the changelog top-to-bottom sees `` `main` `` at line 7, then "current branch" at line 15 ~8 lines below. Cognitive friction: which is canonical?
  - Counter-argument: the §2 boundary section is the load-bearing source for design facts per the A4 pattern (round-1 changelog line 35 + §2.5 + §2.6 self-citation). Changelog quotes are historical record, not design source. A planner who knows the A4 pattern reads §2.6 for the canonical branch policy and treats changelog quotes as audit trail. The "current branch" quote is **defensible as historical record** — it's quoting the dev's exact statement.
  - Counter-counter: the round-4 D1 fix description at line 7 itself uses `` `main` `` + parenthetical "(backtick-formatted)" — explicitly noting the disambiguation. If the changelog can disambiguate at line 7 with explicit `main`, the surrounding "current branch" quotes at lines 15 + 27 could carry the same disambiguation (e.g. "current branch [resolved as `main`]") for skim-reader friction reduction.
  - Not load-bearing because §2.6 is the canonical source. Pure stylistic friction.
- **Evidence:** changelog line 7 (D1 fix description); changelog line 15 (C2 description); changelog line 27 (round-2 changelog, verbatim dev quote); §2.6 line 78 (canonical lock).
- **Status:** Mitigated. Changelog quotes are historical record; planner reads §2.6 for design facts.
- **Required revision:** none required. Optional clarity improvement: changelog line 15 + line 27 add a parenthetical "(`main` per §2.6)" inline with the "current branch" quote. Not blocking; the §2.6 lock dominates.

### E3 — Changelog "trajectory converging" claim from round 3 (line 20) was not updated in round 4 changelog block; if round 5 finds new attacks (it does, via E1), the trajectory framing is retroactively over-confident
- **Severity:** nit
- **Sketch target:** round-3 changelog line 20 ("Trajectory converging: round 2 had 5 unmitigated; round 3 has 2; both surgical."); round-4 changelog block lines 5-10 (no "trajectory converging" claim — just D1 fix + D2-D7 invitation to round 5).
- **Attack:** the round-3 changelog at line 20 made an empirical claim about convergence (5 → 2 unmitigated). The round-4 changelog at lines 5-10 wisely did NOT extend the trajectory claim (it explicitly invites round 5 to "surface fresh attacks if any actually land"). But the round-3 line 20 claim is still in the document. Round 5's E1 finding shows the trajectory was real but not fully closed — round 5 lands 1 Unmitigated. The round-3 statement said "round 3 has 2; both surgical" — that's factually accurate at the time of writing. The implicit "round 4 will land 0 unmitigated" expectation is **already disproven by round 4's D1 finding** (the round-4 falsification file noted this at R4 line 60). Round-4's verdict-issuance discipline was correct.
  - Round-4 changelog (lines 5-10) is appropriately humble: explicitly notes "round-5 sketch-QA may surface fresh attacks if any actually land." That framing aged well — round 5 did surface E1.
  - The round-3 changelog statement is now historical record of an over-confident-at-the-time claim. Should it be redacted? No — historical accuracy beats backfilled hindsight. The R4 D4 Accepted label holds.
  - The round-4 changelog's appropriate humility (no trajectory claim) is itself a positive signal. R4 D4 Accepted holds; round 5 confirms the discipline.
- **Evidence:** round-3 changelog line 20; round-4 changelog lines 5-10; R4 D4 self-attack at SKETCH_QA_FALSIFICATION_R4.md lines 56-64.
- **Status:** Accepted (historical record; round 4's discipline appropriately humble; round 5 confirms).
- **Required revision:** none.

### E4 — §6.7.6 line 238 cite chain ("per §6.7.9 + the cascade design's 'depth driven by domain, not constant' rule") is sound, but §6.7.9's broken Mitigation (E1) cascades into §6.7.6's authority
- **Severity:** minor (subsumed by E1's fix)
- **Sketch target:** §6.7.6 line 238 ("The planner determines the optimal cut at Phase 1.2 given the shared-file serialization constraint per §6.7.9 + the cascade design's 'depth driven by domain, not constant' rule (`AGENT_CASCADE_DESIGN.md §5.3`).").
- **Attack:** §6.7.6 line 238 cites §6.7.9 as the authoritative source for the "shared-file serialization constraint." But E1 above shows §6.7.9's Mitigation prose presupposes option α — so the cite chain breaks for options β / γ. A planner picking β or γ reads §6.7.9 and finds α-shaped guidance. The cite chain is sound IFF E1 is fixed; broken otherwise.
  - Subsumed: once E1's required revision lands (§6.7.9 Mitigation sentence rewritten to cover all three options), §6.7.6 line 238's cite chain becomes self-consistent.
- **Evidence:** §6.7.6 line 238; §6.7.9 line 241; E1 above.
- **Status:** Mitigated (subsumed by E1's fix).
- **Required revision:** none beyond E1's required revision.

---

## Re-attack of round-4 D1 fix

| Round-4 fix | Genuinely closed? | Notes |
|---|---|---|
| D1 (§2.6 "current branch" → `` `main` ``) | **Yes** | §2.6 line 78 reads: "**Drop 1 lands on `main`.** ... Drop 1's service-layer extraction stands alone on `main`; the rebuild branch is DROP_2's territory." Both occurrences of "current branch" replaced with `` `main` `` (backtick-formatted). The literal-name lock is in place; planner subagent reading SKETCH.md standalone has unambiguous branch context. The round-4 changelog at line 7 documents the fix scope ("2 occurrences in §2.6"). The round-4 D1 attack's "4 occurrences total" claim (R4 line 31) was an over-count — only 2 occurrences existed in §2.6 body; the additional 2 the R4 attack referenced were in the changelog historical quotes, which are appropriately retained as audit trail (per E2 above, Mitigated). **D1 is genuinely closed.** No new ambiguity introduced. |

**Side-attack on D1 closure**: does the §2.6 fix introduce any new ambiguity (e.g. "is `main` always the branch where Drop 1 lands, even if the dev creates a feature branch first?")? Re-reading §2.6: "Drop 1 lands on `main`. ... Drop 1's service-layer extraction stands alone on `main`." The literal `` `main` `` is unambiguous as a git branch name. If the dev creates a feature branch (e.g. `drop-1-mcp-service`) for the cascade work and merges to `main` at Phase 6, the planner still understands "Drop 1 lands on `main`" as the canonical merge target. The feature-branch ↔ main flow is standard Hylla cascade discipline (per `WORKFLOW.md` Phase 6). No new ambiguity. **Closure confirmed.**

**Cross-sketch deictic-branch sweep**: searched the full SKETCH.md (read in single 401-line pass) for residual "current branch" / "this branch" / "the working branch" wording. Findings:
- §2.6 body: `` `main` `` (literal). Clean.
- Changelog line 15 (C2 description): "current branch" verbatim, historical quote of dev statement. Per E2 above, Mitigated (historical record).
- Changelog line 27 (round-2 changelog): "current branch" verbatim, historical quote. Per E2 above, Mitigated.
- §11 References line 384: `github.com/evanmschultz/hylla@main` — artifact_ref convention, not git branch. Disjoint from D1's deictic concern.
- No other deictic branch references in the sketch. **Sweep clean.**

---

## Re-attack of round-4 D2-D7 Mitigated/Accepted labels

### D2 (§2.6 self-citation "Per the A4 precedent established in §2.5") — **R4 label: Mitigated. Round-5 verdict: Mitigated holds.**
- §2.6 cites "the A4 precedent established in §2.5." Re-attacking: A4 is the round-1 falsification attack name (per round-1 changelog line 35); the precedent is §2.5's lock pattern that resulted from A4. Citation conflates attack-name with fix-pattern.
- Counter-counter: the §2.6 sentence self-clarifies inline ("load-bearing branch policy goes in the sketch body — not in changelogs or QA artifacts"). A planner reading §2.6 doesn't need to chase what A4 is to understand the precedent — the prose itself defines it.
- Cost of confusion: a planner searching for "A4" finds it in round-1 changelog as an attack name. Recovery: ~30 seconds to recognize "the precedent IS §2.5's lock; A4 was the attack that triggered the lock." Suboptimal but self-clarifying. Mitigated holds.
- **Verdict:** R4 label confirmed (Mitigated).

### D3 (§4.16 forward-tense "introduced in Drop 2 per §5.1, extended in Drops 3-4" in current-state §4) — **R4 label: Mitigated. Round-5 verdict: Mitigated holds.**
- §4 framing (line 99): "Hylla-side current state (research findings, evidence-cited)." §4.16 has a forward-pointer mid-paragraph attributing type intro to Drop 2.
- Re-attacking: a planner reading §4 to understand "what is Hylla today?" sees forward-tense in §4.16. Voice shift mid-section.
- Counter-counter: the §4.16 sentence has explicit "Drop 1 introduces NO new config types; this paragraph describes the slot Drops 2-4 fill" disclaimer at end. The disclaimer disambiguates voice (current-state context + Drops 2-4 forward-pointer + Drop 1 disclaimer). Careful reader recovers.
- The cost: a skim-reader may register §4.16 as design-commitment rather than research-summary. But the disclaimer is enforced. Mitigated holds.
- **Verdict:** R4 label confirmed (Mitigated).

### D4 (changelog "trajectory converging" optimism) — **R4 label: Accepted. Round-5 verdict: Accepted holds.**
- Round-3 changelog line 20 made an empirical claim ("round 2 had 5 unmitigated; round 3 has 2"). Round 4 disproved the implicit "round 4 will land 0" expectation by finding D1.
- Round 4 self-attacked the convergence framing as premature (R4 D4 lines 56-64). Round 5 confirms: E1 above adds 1 fresh Unmitigated (so trajectory remains converging but not yet at 0).
- Round-4 changelog (lines 5-10) wisely did NOT extend the trajectory claim — explicit invitation to round 5 to "surface fresh attacks if any actually land." That discipline aged well; round 5 lands E1.
- **Verdict:** R4 label confirmed (Accepted). The trajectory claim is historical record; future rounds shouldn't add convergence-prediction prose.

### D5 (§6.7.6 three-option list α/β/γ option-framing residual) — **R4 label: Mitigated. Round-5 verdict: OVERRIDE → Unmitigated (via E1).**
- R4 D5 (lines 67-78) re-attacked each option α/β/γ against `AGENT_CASCADE_DESIGN.md §2.2` and concluded all three comply. R4 noted that β has "the open ambiguity (cross-sub-drop §2.2 enforcement)" but labeled Mitigated because "§6.7.9 line 234 says 'droplets sharing a package MUST have explicit `blocked_by`' — that's the package-level rule. So β's planner would correctly serialize within `internal/cli` per §6.7.9."
- **R4's reasoning was incomplete.** §6.7.9's Mitigation prose **presupposes option α** ("the planner emits one sub-drop per new service package"). R4 D5 found the upstream symptom (β's option-list framing residual) but missed the §6.7.9 propagation orphan downstream. E1 above formalizes this.
- Per `feedback_no_sycophancy_verify_first.md`: I am attacking my own (round-4) label. R4 D5 should have been Unmitigated, not Mitigated. The round-4 agent under-flagged.
- **Round-5 override**: D5 → Unmitigated, subsumed by E1's required revision (rewrite §6.7.9 Mitigation sentence to cover all three options + state the package-level cross-sub-drop rule explicitly).
- **Verdict:** R4 label OVERRIDDEN. D5 is Unmitigated (subsumed by E1).

### D6 (§8 vs §2.6 lock asymmetry — open-decision count) — **R4 label: Mitigated. Round-5 verdict: Mitigated holds.**
- §8 line 314: "Six gating decisions (was seven; §8.6 by-domain split was locked in §2.5 per A4)." §2.6 added in round 3 (branch lock). Was the branch question ever in §8?
- Re-attacking: §8.1-§8.6 in current numbering are tool-name dot/underscore, capability tier names, shadow auto_cleanup, mutation tool naming, user-supplied bound-param values, CLI-flag vs env-var support. Branch question was never in §8 — raised post-sketch-author in round-2 (B7), resolved by dev, propagated as §2.6 in round 3. So §2.6's lock doesn't reduce §8's count.
- Renumbering note: original §8.6 (by-domain) was locked → moved to §2.5; current §8.6 is the original §8.7. The "(was seven)" parenthetical at §8 line 314 documents the count change but doesn't enumerate the renumber. A reader expecting §8.6 to still be "by-domain" will be confused — but the parenthetical helps.
- The asymmetry (locks live in §2; open decisions live in §8) is structural, per the A4 pattern. Clean.
- **Verdict:** R4 label confirmed (Mitigated).

### D7 (§6.4.2(c) "remaining caller migrates in same droplet" droplet-stretch contingency) — **R4 label: Mitigated. Round-5 verdict: Mitigated holds.**
- §6.4.2(c) line 194 contingency clause: "If a builder finds a remaining caller during extraction, the planner is alerted and the call site migrates to direct service calls in the same droplet."
- Re-attacking: per `AGENT_CASCADE_DESIGN.md §2.1` (~80 LOC, ≤3 files), arbitrary "in the same droplet" contingency could inflate. What if remaining caller is in a 4th file?
- Counter-counter: §6.5.5c grep AC enforces "no remaining callers" at QA time. If grep finds a caller, QA fails the droplet — the contingency is Phase-5-gated, not silent stretch. Expected case (no remaining callers per Phase 1.2 planner spot-check) means contingency rarely fires.
- Real-world risk: a builder hitting the contingency may stretch the droplet under deadline pressure rather than escalate. The "the planner is alerted" gate is wording, not enforcement. Mitigated by §6.5.5c QA grep.
- **Verdict:** R4 label confirmed (Mitigated). Optional improvement remains (make escalation explicit per R4's recommendation), not blocking.

---

## All-prior-rounds verdict integrity

Quick check: are A1/A2/A4/A10/B1+B9/B2/B4/B7/C1/C2/C3/C5/D1 still all genuinely closed in the current sketch?

| Attack | Round | Original verdict | Current state |
|---|---|---|---|
| A1 (TUI 4 roles) | 1 | UNMITIGATED → fixed | **Closed.** §6.4.2 (a/b/c/d) + ACs 6.5.5a-d + integration test 6.6.9 + RiskNote 6.7.8 all present. |
| A2 (orthogonality) | 1 | UNMITIGATED → fixed | **Closed.** §5 line 128 ("five independent axes ... fail-loud at instance startup"). §5.1 join-validation rule list (5 rules + bidirectional lead-in) intact. |
| A4 (decision smuggling) | 1 | UNMITIGATED → fixed | **Closed.** §2.5 lock present at line 77. §8 line 314 says "Six gating decisions." |
| A10 (`_BLOCKERS.toml`) | 1 | UNMITIGATED → fixed | **Partially compromised by E1.** §6.8 line 249 ContextBlock present + §6.7.9 line 241 RiskNote present. **But E1 above shows §6.7.9's Mitigation prose presupposes option α**, undermining the `_BLOCKERS.toml` discipline guidance for options β / γ. The A10 ContextBlock at §6.8 ("droplets touching `internal/cli/mcp_*.go` ... MUST be serialized via explicit `blocked_by` per `AGENT_CASCADE_DESIGN.md §2.2`") is intact and option-agnostic. The §6.7.9 RiskNote is the propagation orphan. A10's content is conceptually closed; the §6.7.9 wording is the residual gap E1 must fix. |
| B1 + B9 (`MCPInstanceConfig` smuggling) | 2 | UNMITIGATED → fixed | **Closed.** §4.16 / §5.1 / §7.2 all attribute type intro to Drop 2. §6.8 ContextBlocks carry no `MCPInstanceConfig` block. Cross-section consistency intact. |
| B2 (Shadow × Tool list) | 2 | UNMITIGATED → fixed | **Closed.** §5.1 rule 4 with explicit symmetric inverse + bidirectional lead-in. |
| B4 (sub-drop cut) | 2 | UNMITIGATED → fixed | **Partially compromised by E1.** §6.7.6 three options α/β/γ + "planner determines" framing intact. **But §6.7.9's Mitigation prose was not updated by the B4 fix** — it still reads the round-1 prescription "the planner emits one sub-drop per new service package" (option α). E1 above formalizes this propagation orphan. B4's content is conceptually closed at §6.7.6; §6.7.9 is the propagation residual. |
| B7 (DROP_2 branching) | 2 | RESOLVED by dev → propagation gap (C2) → fix (D1) | **Closed.** §2.6 declares branch policy with literal `` `main` `` lock (D1 fix landed cleanly per re-attack table above). |
| C1 (§7.2 stale `MCPInstanceConfig` claim) | 3 | UNMITIGATED → fixed | **Closed.** §7.2 line 273 attributes type intro to Drop 2; consistent with §5.1 and §4.16. |
| C2 (B7 → §2.6 propagation) | 3 | UNMITIGATED → wording gap (D1) → fix | **Closed.** §2.6 with literal `` `main` `` (D1 fix landed). |
| C3 (rule-list bidirectional lead-in) | 3 | Mitigated → fix landed as tightening | **Closed.** §5.1 line 142 "All rules below are bidirectional" lead-in present. |
| C5 (§4.16 forward-looking) | 3 | Mitigated → fix landed as clarification | **Closed.** §4.16 line 124 forward-pointer + Drop 1 disclaimer. |
| D1 (§2.6 deictic "current branch") | 4 | UNMITIGATED → fixed | **Closed.** Confirmed in re-attack table above. |

**Summary**: A1/A2/A4/B1+B9/B2/B7/C1/C2/C3/C5/D1 fully closed. A10 + B4 conceptually closed in their primary section but **§6.7.9's Mitigation prose is the propagation orphan** (E1) that compromises the load-bearing _BLOCKERS.toml + sub-drop-cut guidance for options β / γ. Round 5 verdict is `fail` because of E1; A10/B4 are not re-opened — they're documented in their canonical sections (§6.8 + §6.7.6 respectively). The failure is the §6.7.9 Mitigation sentence's stale α-prescription.

---

## Memory-rule + adjacent-work conflicts

### `feedback_no_v2_naming.md` — clean
- Visual scan of post-R4 sketch text for "v2" / "version 2" / suffix-version patterns:
  - `v0.46.0` (mark3labs/mcp-go semver) — library version, OK.
  - `dgraph_v25.dql` — DGraph project's version naming, file path, OK.
  - `_R2` / `_R3` / `_R4` / `_R5` / "round 2" / "round 3" / "Round 4" / "Round 5" — round numbering per `WORKFLOW.md` convention. NOT version naming.
  - No "Drop 1 v2," no "service-layer v2," no "MCP v2," no "graph_edit v2," no "DROP_2 v2." Clean.
- **Round-tagging vs version-tagging**: round numbers (1, 2, 3, 4, 5) are ordinal sequence within the QA naming convention. Not a re-version of any concept. Clean.

### `project_hylla_pre_mvp.md` — clean
- §1 frames Hylla as a "flexible primitives provider" — pre-MVP plumbing. §6.1 "Pure refactor. No behavior change." is local invariant. §10 (out-of-scope) lists future drops without invoking shipped-product vocabulary.
- §2.6's "rebuild branch is DROP_2's territory" framing — DROP_2's "rebuild" content is documented as DROP_2's territory, not Drop 1's. Drop 1 ≠ rebuild. Memory rule applies to DROP_2 framing, not Drop 1. Clean (per round-4 conclusion; round-5 confirms).

### `feedback_no_sycophancy_verify_first.md` — round-5 self-attack
- Round 5 attacks the round-4 D5 Mitigated label directly per E1 + the "Re-attack of round-4 D2-D7" section above.
- **Was D5 over-flagged in round 4?** R4 found the option-list framing residual but accepted §6.7.9's coverage of cross-sub-drop §2.2 enforcement. Re-checking §6.7.9 line 241 directly: the Mitigation sentence presupposes option α. R4's reasoning chain ("§6.7.9 line 234 says 'droplets sharing a package MUST have explicit `blocked_by`'") confused the package-level **invariant** (line 241 first half: "Per `AGENT_CASCADE_DESIGN.md §2.2`, droplets sharing a package MUST have explicit `blocked_by`") with the **prescriptive Mitigation** (line 241 second half: "the planner emits one sub-drop per new service package"). The invariant is option-agnostic; the Mitigation is α-specific. R4 saw the invariant and called it sufficient; in fact the Mitigation is the section a planner reads for guidance. **R4 D5 was under-flagged.** Round 5 corrects via E1.
- **Was E1 over-flagged in round 5?** Re-checking: E1's claim is that §6.7.9 line 241's last sentence presupposes option α. Reading the sentence directly: "Mitigation: per §6.7.6, the planner emits one sub-drop per new service package — within each sub-drop, droplets touching the shared `internal/cli/mcp_*.go` files serialize via `blocked_by`..." The phrase "**emits one sub-drop per new service package**" is verbatim option α (per §6.7.6 line 235: "(α) By service package — 7 sub-drops, one per `internal/service/<domain>/`"). The §6.7.9 Mitigation is α-prescriptive, not option-agnostic. E1 is correctly flagged. Not over-flagging.
- **Round-4 verdict integrity**: round 4's re-attack of round-3 fixes (C1, C2, C3, C5) was correct. The new findings (D1-D7) were correctly enumerated. The R4 D5 Mitigated label is the only override needed. All other R4 labels (D1 Unmitigated, D2 Mitigated, D3 Mitigated, D4 Accepted, D6 Mitigated, D7 Mitigated) hold under round-5 re-attack.

### `feedback_tillsyn_enforces_templates.md` — N/A
- Sketch is on the Hylla side; Tillsyn-template adoption is Tillsyn's responsibility per §3.2 / §3.4. Not a Hylla-side concern.

### Cascade-rule conflicts (`AGENT_CASCADE_DESIGN.md` re-check)
- **§2.1 droplet sizing**: §6.4.2(c) line 194 contingency clause has soft-stretch potential (D7 Mitigated, holds). §6.5.5c grep AC is the gate.
- **§2.2 droplets-share-package serialization**: §6.7.9 line 241 first half (the invariant) is option-agnostic and correctly states the rule. §6.7.9 line 241 second half (the Mitigation) is α-prescriptive — E1 finding. §6.8 ContextBlocks line 249 ("droplets touching `internal/cli/mcp_*.go` ... MUST be serialized via explicit `blocked_by`") is option-agnostic and intact. The cascade rule itself is honored conceptually; the §6.7.9 wording is the propagation orphan.
- **§5.3 sub-drop decomposition mandate**: §6.7.6 line 234 ("**Sub-drop decomposition is MANDATORY**") + §6.8 line 249 carry the mandate. Compliant.
- **Section labels (a/b/c/d)**: §6.5.5 sub-letters each have explicit grep / integration-test verification. Compliant.

### DROP_2 cross-reference — clean
- §2.6 references DROP_2's "rebuild on a new branch" wording from project `PLAN.md` row 22 verbatim. Round 5 confirms: §2.6 line 78 + §11 line 384 + project `PLAN.md` row 22 form a consistent cross-reference chain.

---

## Convergence trajectory + claim audit

| Round | Unmitigated | New attacks | Cumulative scope |
|---|---|---|---|
| 1 | 4 (A1, A2, A4, A10) | 9 findings | First-draft sketch attack surface |
| 2 | 5 (B1, B2, B4, B7, B9) | 5 new + round-1 closed | Type-intro smuggling + sub-drop cut + branch ambiguity |
| 3 | 2 (C1, C2) | 4 new + round-2 closed | Cross-section propagation orphans (§7.2 stale + §2.6 missing) |
| 4 | 1 (D1) | 7 new + round-3 closed | Wording-precision residual on round-3 §2.6 fix |
| 5 | 1 (E1) + 1 R4 override (D5 → Unmitigated, subsumed by E1) | 4 new + round-4 partially closed | Propagation orphan from round-2 B4 fix at §6.7.9 |

The trajectory IS converging (4 → 5 → 2 → 1 → 1) but not yet at 0. Round-5's E1 is **a round-2 propagation orphan that R3 + R4 missed** — the same propagation-orphan failure mode that produced C2 (round 3) and D1 (round 4). Pattern: each round catches some propagation orphans from prior rounds but introduces or surfaces new ones. **Round 6 should be the first round with 0 unmitigated** if the §6.7.9 fix is surgical. If round 6 surfaces another propagation orphan, the "trajectory converging" framing should be permanently dropped from changelogs.

**Cross-attack on the convergence claim**: are there NEW attack surfaces the cumulative revisions opened that haven't been audited yet? Re-examining each cumulative-revision section:
- **§2.5 (round-1 A4 lock)**: stable across rounds 2-4-5. No new opened surface.
- **§2.6 (round-3 C2 add + round-4 D1 fix)**: post-D1 fix is internally consistent. No new opened surface.
- **§4.16 (round-3 C5 reframe)**: post-C5 + R4 D3 Mitigated. No new opened surface.
- **§5.1 (round-2 B2 + round-3 C3 lead-in)**: post-C3 lead-in. No new opened surface beyond R4 D5 → round-5 E1 (which is in §6.7.9, not §5.1).
- **§6.4.2 (round-1 A1 expand + round-2 B5 sub-letters)**: post-B5 + R4 D7 Mitigated. No new opened surface.
- **§6.7.6 (round-2 B4 softening)**: round-5 E1 finds the §6.7.9 propagation orphan from B4 fix. **One new surface opened.**
- **§6.7.9 (round-1 A10 add)**: round-5 E1 — Mitigation prose stale post-B4 softening. **The opened surface.**
- **§6.8 ContextBlocks (round-1 A10 + round-2 B1+B9 delete)**: post-B1+B9 stable. No new opened surface.
- **§7.2 (round-3 C1 rewrite)**: stable. No new opened surface.
- **§8 (round-1 A4 renumber + count update)**: stable + R4 D6 Mitigated. No new opened surface.

**Conclusion**: cumulative revisions opened exactly one new surface that round 5 catches — §6.7.9's Mitigation prose post-B4 softening. E1's surgical fix closes it. No other new surfaces audited in.

---

## Summary

- **Unmitigated (1 + 1 override)**: E1 (§6.7.9 Mitigation prose presupposes option α; contradicts §6.7.6's planner-choice framing — propagation orphan from round-2 B4 fix that R3 + R4 missed). **Plus** R4 D5 label OVERRIDDEN to Unmitigated, subsumed by E1's required revision.
- **Mitigated (2 + 5 holds)**: E2 (changelog "current branch" historical quotes). E4 (§6.7.6 cite chain to §6.7.9 — subsumed by E1). **Plus**: D2 (A4 self-citation), D3 (§4.16 forward-tense), D6 (§8 vs §2.6 lock asymmetry), D7 (§6.4.2(c) droplet-stretch contingency) — all R4 labels hold.
- **Accepted (1 + 1 holds)**: E3 (round-3 changelog "trajectory converging" framing — round-5 confirms E1's existence as the rebuttal). **Plus**: D4 (R4 label holds).

**Verdict: fail.** One Unmitigated attack lands at major severity:

- **E1** is a load-bearing planner-input gap. The Phase 1.2 planner subagent reading §6.7.6 + §6.7.9 finds a contradiction: §6.7.6 says "planner picks α/β/γ"; §6.7.9 cites §6.7.6 as if α was prescribed. **Surgical 1-sentence fix** to §6.7.9's Mitigation sentence — rewrite to cover all three options + state the package-level cross-sub-drop rule explicitly.

**Round-4 fixes for D1 closed cleanly.** D2/D3/D4/D6/D7 R4 labels hold. **R4 D5 label is OVERRIDDEN → Unmitigated** because §6.7.9's α-prescriptive Mitigation prose was missed; E1 above formalizes the override and provides the required revision.

**All prior-round attacks closed except A10 + B4 partial residuals at §6.7.9** — both formally closed in their primary sections (§6.8 + §6.7.6) but the §6.7.9 wording is the propagation orphan E1 must fix.

**Round-5 progress vs round 4**: round 4 had 1 Unmitigated (D1, wording residual of round-3 C2 fix); round 5 has 1 Unmitigated (E1, propagation orphan of round-2 B4 fix). Pattern: each round catches some propagation orphans, surfaces or introduces new ones. **Round 6 should land 0 unmitigated** after E1's surgical fix — if it doesn't, the propagation-orphan failure mode is endemic and a structural process change (e.g. a "cumulative-revision propagation audit" sub-step inside Phase 3) is warranted.

---

## Hylla Feedback

Per `CLAUDE.md` § "Code Understanding Rules," recording every Hylla MCP miss that forced a fallback.

**N/A — round was MD-only, no Go code under review.** The round-5 attack surface is entirely sketch-internal cross-section consistency, propagation-orphan detection, round-4-fix re-attacks, R4 self-flagged-label re-attacks, memory-rule re-checks, and convergence-claim auditing. All evidence-gathering used direct `Read` on `SKETCH.md` (full 401-line pass), `SKETCH_QA_FALSIFICATION_R4.md` (full file), the drop's `PLAN.md`, and the project root `PLAN.md`. SKETCH and supporting documents are MD files (not Go code), so Hylla's Go-only index does not cover them per `CLAUDE.md` § "Code Understanding Rules" rule 3. No `hylla_*` MCP queries were issued this round because no Go code symbol resolution was needed.

**Bash sandbox denials**: bash `grep` invocations for cross-checking residual deictic-branch wording and §6.7.6 ↔ §6.7.9 contradiction were denied this round (1 attempt). Worked around via visual scan of the full SKETCH.md (read in single 401-line pass) — adequate for sketch-QA scope. **Same environment artifact as rounds 2-3-4 — not a Hylla gap.**
