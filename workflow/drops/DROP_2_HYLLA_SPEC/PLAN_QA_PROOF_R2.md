# DROP_2 — Plan QA Proof — Round 2

## Verdict

`pass`

Round 2 of the planner edits **meaningfully mitigates all five Round 1 findings** (Proof F1; Falsification CE1, CE2, CE3, CE4) with concrete, evidence-grounded edits — not paper-over wording. Each mitigation holds against the original failure scenario in the Round 1 verdicts, and the Notes section explicitly flags the underlying CE1 gap as a future-refinement candidate (proper escalation rather than silent suppression).

No new proof issues were introduced by the Round 2 edits. The new content is internally consistent (line 30 dispatch wording matches line 59 Notes wording), cross-references resolve (all §7.x sentinel pointers + the "see `## Notes` CE1 mitigation" pointer land), the four new file-name patterns (`BUILDER_WORKLOG_2.X.md`, `BUILDER_QA_PROOF_2.X.md`, `BUILDER_QA_FALSIFICATION_2.X.md`) are uniform across droplets 2.1 / 2.2 / 2.3, no successor-framing leaked into the new prose, and no out-of-scope files were edited (`git status` shows only `M PLAN.md` inside the drop dir; `_BLOCKERS.toml`, `BUILDER_WORKLOG.md` template stub, `CLOSEOUT.md` template stub, `SKETCH.md`, and Round 1 plan-QA files are all unchanged).

Phase 3 may proceed to dev sign-off + transition to `state: building`. No further plan-QA round needed.

---

## Part A — Round 1 mitigation verification

### A1. Proof F1 — Droplet 2.3 missing explicit §7.12 sentinel hook

**Status:** mitigated.

Round 2 added the parity sentence to 2.3's Acceptance row at `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md:53`: *"Each section heading must also be stable enough that the `SKETCH.md §7.12` research-MD coverage sentinel can grep against it post-synthesis (parity with droplets 2.1 / 2.2 acceptance hooks)."* The phrasing matches the 2.1 / 2.2 pattern ("stable enough that the §7.x sentinel can grep against it post-synthesis"), and explicitly cites parity with the two sibling droplets. Round 1 Finding 1's recommendation (one-line edit naming `§7.12`) is satisfied verbatim.

### A2. Falsification CE1 — N-way append-file race

**Status:** mitigated.

Round 2 changes verified across four loci:

- **Per-droplet append files in Paths rows.** All three droplets list the new files explicitly:
  - 2.1 at `PLAN.md:35` — `BUILDER_WORKLOG_2.1.md`, `BUILDER_QA_PROOF_2.1.md`, `BUILDER_QA_FALSIFICATION_2.1.md`.
  - 2.2 at `PLAN.md:43` — `BUILDER_WORKLOG_2.2.md`, `BUILDER_QA_PROOF_2.2.md`, `BUILDER_QA_FALSIFICATION_2.2.md`.
  - 2.3 at `PLAN.md:51` — `BUILDER_WORKLOG_2.3.md`, `BUILDER_QA_PROOF_2.3.md`, `BUILDER_QA_FALSIFICATION_2.3.md`.
  Each entry annotated `(new — per-droplet append file, see ## Notes CE1 mitigation)` (or the appropriate `proof` / `falsification` variant). The deliverable `RESEARCH_*.md` is annotated `(new — deliverable)` to distinguish it from the append files.

- **Notes paragraph documents the rationale + scope.** `PLAN.md:60` carries a dedicated bullet: *"Per-droplet append files for DROP_2 only — divergence from `WORKFLOW.md` File Lifecycle table (CE1 mitigation, dev-accepted)."* The paragraph spells out (a) WORKFLOW.md's 2-way "retry the loser" baseline, (b) why 6 concurrent QA agents is N-way and exceeds that baseline's design point, (c) the surgical per-drop fix, (d) explicit "DROP_2 only" scoping.

- **Template stubs preserved.** `ls workflow/drops/DROP_2_HYLLA_SPEC/` confirms `BUILDER_WORKLOG.md` (550B) and `CLOSEOUT.md` (2.0k) are still on disk; `git status --short` shows neither as deleted. The Notes paragraph at line 60 explicitly says *"The drop-level template-stamped `BUILDER_WORKLOG.md` and `CLOSEOUT.md` files already in the drop dir remain as scaffolding placeholders (template-shaped, untouched by the research droplets)... Do NOT delete the template stubs."* Their role is documented: scaffolding placeholders not used for research-droplet append flow; `CLOSEOUT.md` is populated by orch at drop close per Phase 7.

- **Future-refinement flag.** Same paragraph closes with: *"the underlying cascade rule (how N-way concurrent dispatch handles shared-append-file contention at scale, beyond the 2-way 'retry the loser' baseline) is a candidate for a future workflow-refinement drop that updates `WORKFLOW.md` File Lifecycle + Phase 5 step 4 with an explicit N-way story... DROP_2 does not solve the general rule — it patches one drop with the per-droplet-append pattern and surfaces the gap."* The general gap is explicitly punted to a future drop, not silently suppressed.

This mitigates the original CE1 failure scenario (3 builders + 6 QA agents racing on shared `BUILDER_WORKLOG.md` / `BUILDER_QA_PROOF.md` / `BUILDER_QA_FALSIFICATION.md`) at the file-write boundary: each agent writes to its own droplet-suffixed file, so there is no shared-file contention to race against.

### A3. Falsification CE2 — Droplet 2.3 missing size-pressure guardrail

**Status:** mitigated.

Round 2 added to 2.3's Acceptance row at `PLAN.md:53` the pattern-mirror clause: *"Scope guardrail (parity with droplet 2.1's size-pressure rule): even under size pressure, do NOT skip any priority-chain consumer (Swift / lykta TUI chain / Electron+web / Tillsyn / `ta`) entirely — produce shorter coverage rather than zero coverage. If `RESEARCH_CONSUMER_CONTRACTS.md` would exceed ~2k lines of MD, decompose into per-consumer sub-files in this drop dir (`RESEARCH_CONSUMER_CONTRACTS_SWIFT.md`, etc.) and have `RESEARCH_CONSUMER_CONTRACTS.md` index them, mirroring 2.1's per-family decomposition pattern."*

Comparison to Round 1 CE2's proposed mitigation: the planner adopted the proposal almost verbatim, with the priority-chain enumeration adapted to 2.3's actual chain (Swift / lykta TUI chain / Electron+web / Tillsyn / `ta`) per Round 1 evidence. Both halves of the original guardrail land — the "do NOT skip entirely" rule AND the per-consumer decomposition fallback. Sketch-QA Round 1 C2's false-pass-but-spec-is-wrong pattern (research file silently drops a priority-chain consumer, §7.5 sentinel passes mechanically) is closed.

### A4. Falsification CE3 — Build-QA dispatch ambiguity

**Status:** mitigated.

Round 1 CE3 named three different readings of the original line 30 phrasing ("build-QA twins fire per droplet at package-or-above level — for these markdown droplets, build-QA fires at the drop level"): per-droplet-individual, batch-after-all-three, or per-droplet-with-drop-scope-read. Round 2 replaced both occurrences with explicit per-droplet language:

- `PLAN.md:30` (Planner section "Parallel spawn." paragraph): *"Build-QA fires as **3 pairs total, one per droplet, dispatched per-droplet-as-builder-closes** (one QA-proof agent + one QA-falsification agent per droplet, dispatched after that droplet's `RESEARCH_*.md` is written). Pairs run in parallel because per-droplet append files (CE1 mitigation, see `## Notes` below) eliminate inter-pair file-write races. Each pair attacks its own droplet's `RESEARCH_*.md` output — not the drop as a single unit — preserving fresh-context isolation across the three independently-authored research outputs."*
- `PLAN.md:59` (Notes section): *"Build-QA dispatch — 3 pairs total, one per droplet, dispatched per-droplet-as-builder-closes."* The bullet then expands with the same 6-concurrent-agents fan-out + per-droplet-append justification.

The two locations use **identical "3 pairs total, one per droplet, dispatched per-droplet-as-builder-closes"** wording — verbatim consistency, not paraphrase drift. Round 1 CE3's recommended mitigation language ("one QA-proof agent and one QA-falsification agent per droplet, dispatched after that droplet's builder closes its `RESEARCH_*.md`") matches what landed verbatim.

### A5. Falsification CE4 — Hylla MCP scope conflict with surface family (h)

**Status:** mitigated.

Round 2 rewrote the relevant clause in 2.1's Acceptance row at `PLAN.md:37` from the original ambiguous *"Hylla MCP first per `CLAUDE.md` § 'Code Understanding Rules' rule 1; fallbacks recorded under `## Hylla Feedback`"* to: *"Tools per surface family per `CLAUDE.md` § 'Code Understanding Rules': for surface families (a)–(g) (Go-code surfaces), Hylla MCP first per rule 1; fallbacks recorded under `## Hylla Feedback`. For surface family (h) (non-Go contract artifacts: `.goreleaser.yml`, `.golangci.yml`, `.github/workflows/*`, `resources/schema/*.dql`), use `Read` / `Grep` / `Glob` / `Bash` directly per rule 3 — Hylla MCP is out of scope for (h); do NOT record Hylla queries against (h) as misses."*

Round 1 CE4's recommended mitigation language matches verbatim. Both failure scenarios from CE4 are closed: (a) wasted Hylla queries against `.goreleaser.yml` / `.golangci.yml` / workflows / `.dql` won't happen (rule 3 is named explicitly for family (h)); (b) the spurious-miss-record-in-HYLLA_FEEDBACK risk is closed by the explicit *"do NOT record Hylla queries against (h) as misses"* clause.

---

## Part B — New issues in Round 2

No new proof issues; Round 2 is incrementally cleaner than Round 1.

Sweep results across all seven Part B axes:

- **B1 (contradictions in new content).** Line 30 and line 59 carry **identical** "3 pairs total, one per droplet, dispatched per-droplet-as-builder-closes" wording. The CE1 mitigation rationale is co-located in line 60's Notes bullet, referenced by both line 30 ("see `## Notes` below") and line 35 / 43 / 51's Paths annotations ("see `## Notes` CE1 mitigation"). No internal contradiction.

- **B2 (broken cross-references).** All cross-refs in new content land: `SKETCH.md §7.12` (referenced in 2.3's new sentence; defined at `SKETCH.md:178` per Round 1 evidence); `WORKFLOW.md` File Lifecycle table (referenced in line 60; verified at `WORKFLOW.md:35-44`); `WORKFLOW.md` Phase 5 step 4 "retry the loser" (referenced in line 60; verified at `WORKFLOW.md:194`); `WORKFLOW.md` Phase 6 + Phase 7 (referenced in lines 59 / 60; verified at `WORKFLOW.md:199-211` and `WORKFLOW.md:212-231`). The "see `## Notes` below" pointer at line 30 lands on the new line 60 bullet.

- **B3 (per-droplet file-naming uniformity).** All three droplets use the identical pattern `BUILDER_<role>_2.<droplet>.md`:
  - 2.1: `BUILDER_WORKLOG_2.1.md` / `BUILDER_QA_PROOF_2.1.md` / `BUILDER_QA_FALSIFICATION_2.1.md`
  - 2.2: `BUILDER_WORKLOG_2.2.md` / `BUILDER_QA_PROOF_2.2.md` / `BUILDER_QA_FALSIFICATION_2.2.md`
  - 2.3: `BUILDER_WORKLOG_2.3.md` / `BUILDER_QA_PROOF_2.3.md` / `BUILDER_QA_FALSIFICATION_2.3.md`
  Three roles × three droplets = nine new file references, all uniform. No drift.

- **B4 (Notes paragraph captures rationale + future-refinement flag).** Line 60's bullet meets both bars:
  - **Rationale (WHY):** explicit comparison of WORKFLOW.md's 2-way "retry the loser" design point against DROP_2's 6-concurrent-QA-agent fan-out. *"That convention is safe at 2-way (proof + falsification per single droplet) but DROP_2 dispatches 3 builder droplets in parallel followed by 3 build-QA pairs (6 QA agents total) — an N-way append race against the shared files that 'retry the loser' was not designed to scale with droplet count."* The N-way-vs-2-way framing is the load-bearing reason; it is named directly.
  - **Future-refinement flag:** *"**Future-refinement flag — not in DROP_2 scope:** the underlying cascade rule (how N-way concurrent dispatch handles shared-append-file contention at scale, beyond the 2-way 'retry the loser' baseline) is a candidate for a future workflow-refinement drop that updates `WORKFLOW.md` File Lifecycle + Phase 5 step 4 with an explicit N-way story (per-droplet append files vs orchestrator-mediated serialization vs other patterns). DROP_2 does not solve the general rule — it patches one drop with the per-droplet-append pattern and surfaces the gap."* Three candidate solutions named (per-droplet append files / orchestrator-mediated serialization / other patterns) so the future drop has scoping cues, but explicit "DROP_2 does not solve the general rule" punt.

- **B5 (successor-framing in new content).** Visual scan of all Round 2 additions (lines 30, 35, 43, 51, 53, 59, 60) — zero matches against the banned-terms set (`v2`, `version 2`, `next-gen`, `Hylla 2`, `second iteration`, `successor`, `Hylla successor`, `Mark II`, `revision 2`). The new prose uses doctrine-approved alternatives: *"the rebuild"* (2.3 acceptance, used in original Round 1 prose), *"the research droplets"* (line 60), *"DROP_2"* (line 60), *"per-droplet"* (lines 30, 35, 43, 51, 59, 60). Round 1 P8 verified the original PLAN.md was clean; Round 2's additions preserve that.

- **B6 (CE3 dispatch consistency vs WORKFLOW.md Phase 5).** WORKFLOW.md Phase 5 step 4 at `WORKFLOW.md:194` reads: *"Append-not-overwrite. Two parallel subagents writing to different files — no merge race. If both write to the same file via append-edit and one fails because the other won the write, orch retries the loser."* This is the 2-way design point. The Round 2 Notes paragraph at line 60 explicitly names this divergence (*"divergence from `WORKFLOW.md` File Lifecycle table (CE1 mitigation, dev-accepted)... `'retry the loser'` was not designed to scale with droplet count"*), and the Round 2 line 30 / 59 dispatch language relies on per-droplet append files **specifically because** the shared-file Phase-5-step-4 design isn't N-way-safe. The "pairs run in parallel because per-droplet append files... eliminate inter-pair file-write races" claim at line 30 is logically consistent with WORKFLOW.md Phase 5 step 4: WORKFLOW.md Phase 5 step 4 says parallel writers to **different files** are race-free, and Round 2's per-droplet append files put each agent on a different file. The divergence is acknowledged as scoped-to-DROP_2 with a future-refinement flag.

- **B7 (out-of-scope edits).** `git status --short workflow/drops/DROP_2_HYLLA_SPEC/` reports exactly one modified file: `M workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md`. Nothing else in the drop dir is modified.
  - `_BLOCKERS.toml`: confirmed unchanged via `Read` — content matches the planner's original Phase 1 output (zero `[[blockers]]` rows + the 13-line explanatory header). Per Round 2 brief expectation.
  - `BUILDER_WORKLOG.md` (template stub): confirmed unchanged via `Read` — 6-line template content from the original `_TEMPLATE/` stamp.
  - `CLOSEOUT.md` (template stub): confirmed unchanged via `Read` — 28-line template content from the original `_TEMPLATE/` stamp.
  - `SKETCH.md` and the four `SKETCH_QA_*.md` files (Round 1 + Round 2 sketch-QA): not in `git status` modified list; untouched.
  - `PLAN_QA_PROOF.md` and `PLAN_QA_FALSIFICATION.md` (Round 1 plan-QA files): not in `git status` modified list; untouched.
  - Project-root `PLAN.md`: also shown as `M` in the broader `git status` per session metadata, but that modification is from the earlier scaffold pass adding the `DROP_2` row (verified during Round 1 P10) — not from Round 2 planner edits.

  Round 2 planner edited only the file it was supposed to edit. No scope leak.

---

## Hylla Feedback

N/A — markdown-only review, Hylla not consulted. The verification targets (`workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md`, `_BLOCKERS.toml`, `BUILDER_WORKLOG.md`, `CLOSEOUT.md`, `PLAN_QA_PROOF.md`, `PLAN_QA_FALSIFICATION.md`, `workflow/drops/WORKFLOW.md`) are all markdown / TOML and outside Hylla's indexing scope per `CLAUDE.md` § "Code Understanding Rules" rule 3 ("Non-Go code: use `Read`, `Grep`, `Glob`, `Bash` directly. Hylla doesn't cover non-Go files."). Verification used `Read` for full-file content scans, `Bash` for `git status --short` + directory listing, and `git diff` for the Round 1 → Round 2 delta. This is the expected zero-Hylla-query footprint for a plan-QA proof pass on a markdown-authoring drop's revision round, identical to Round 1's footprint.
