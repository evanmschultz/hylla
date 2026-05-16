# DROP_5 → DROP_6 Parallelization — QA Falsification

**Reviewer:** `go-qa-falsification-agent` (meta plan-QA falsification, ad hoc; not bound to a sub-drop's WORKFLOW phase)
**Date:** 2026-05-15
**Target:** Orchestrator's 7-point parallelization recommendation for the remaining DROP_5 → DROP_6 path
**Working dir:** `/Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation/`

## Verdict: fail

Three CONFIRMED counterexamples, one of which is a structural blocker the orch plan misses entirely. Two further severity-moderate counterexamples expose under-specified work scope. Several attacks REFUTED — the orch's instinct to serialize 5b is correct in its conclusion but not for the reason given. Net recommendation: orch's plan needs revision before any spawn happens. See "Structural blocker the orch plan misses" at end.

- CONFIRMED counterexamples (unmitigated): 3 — CE-1, CE-3, CE-4 (CE-4 is the structural blocker).
- CONFIRMED counterexamples (severity-moderate, route to dev before dispatch): 2 — CE-2, CE-5.
- REFUTED attacks: 5 (orch's instinct is sound on those axes).
- EXHAUSTED with no counterexample: 1.

## Evidence base

All claims below are grounded in file:line citations against the post-build tree (HEAD=`3511edd`, 12 commits ahead of `origin/polyglot-foundation`, unpushed).

- `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` — DROP_5 container row + 7 sub-drop rows. Read in full.
- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` — cross-cutting concept ownership table (§1, 81 rows), §1.1.X slot table (§2), §5 forward-pointer to "DROP_5b". Read in full.
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.6_*/PLAN.md` + `BUILDER_WORKLOG.md` + `BUILDER_QA_FALSIFICATION.md` — confirms droplet 5.6.1 is `done`, all 14 ACs satisfied, build-QA verdict pass, R1.
- `workflow/drops/WORKFLOW.md` — Phase 6 (Verify) + Phase 7 (Closeout) — orch responsibility scope.
- `PLAN.md` (project-root) — DROP_5 row is `building`; no DROP_6 row exists.
- `SPEC.md` lines 490-544 — verified `node_language` field landed in §4.2.1:513 via 5.3 (NOT a pending 5b retroactive item, despite OWNERSHIP_CONTRACT §1 line 51 wording).
- `git status` + `git log --oneline -30` — HEAD=`3511edd docs(drop-5.6): droplet 5.6.1 qa green`; 12 commits unpushed.

## Counterexamples

### CE-1 — Orch claim "5.6 push/CI wait ∥ 5b planner Phase 1" presupposes DROP_5 closeout phases the workflow doesn't have

**Severity:** CONFIRMED, unmitigated. Structural workflow violation.
**Claim attacked:** Orch proposal #1 — "5.6 push/CI wait ∥ 5b planner Phase 1".
**Repro:** Read `workflow/drops/WORKFLOW.md` § "Phase 6 — Verify" + § "Phase 7 — Closeout".

The orch's framing splits "5.6 push/CI wait" off from the rest of 5.6 closeout, then parallelizes it with "5b planner Phase 1". This is structurally wrong on two counts:

1. **5.6 has NOT been verified yet.** `git status` shows 12 commits unpushed. Per WORKFLOW.md Phase 6 step 3-4: "`git push` once `mage check` is green. `gh run watch --exit-status` until remote CI green." This is `git push` for the **entire DROP_5 closeout**, not 5.6 in isolation — `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` lines 80-93 explicitly state "Container-level QA pass (final) After all 7 sub-drops close" must execute BEFORE the root `PLAN.md` flips DROP_5 to done. Push + CI green are part of THAT closeout sequence, not 5.6's own.

2. **There is no "5.6 push" event distinct from a future 5b or container-QA push.** Per WORKFLOW.md, each sub-drop's "done" state is filesystem-local (PLAN.md state flip + commit). The push-and-watch step happens once per L1 drop at Phase 6, not once per sub-drop. The orch's parallelization plan invents an intermediate "5.6 push" event that doesn't exist in the workflow.

**Concrete failure scenario:** if the orch dispatches a "5b planner" subagent NOW (with 5.6 commits unpushed and container QA un-run), and that subagent reads `OWNERSHIP_CONTRACT.md §5` (which names "DROP_5b retroactive" as a future drop), the subagent has no way to know whether container QA may surface findings that change 5b's scope (e.g., container QA might find a §4.3 / §4.10 inconsistency that 5b needs to absorb, or might invalidate one of the rows in OWNERSHIP_CONTRACT §1).

**Mitigation:** Orch should sequence Phase 6 (drop-end verify) + Phase 7 (closeout) + container-level QA pass per `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` lines 80-93 BEFORE any 5b activity. There is no opportunity to parallelize a "push wait" because the push is part of the same workflow phase that authoritatively gates 5b's scope.

### CE-2 — Orch claim "Orch-side DROP_6 scope research ∥ 5b sweep" assumes a stable DROP_5b scope that doesn't yet exist

**Severity:** CONFIRMED, moderate (route to dev before dispatch).
**Claim attacked:** Orch proposal #2 — "Orch-side DROP_6 scope research ∥ 5b sweep".
**Repro:** `OWNERSHIP_CONTRACT.md` §5 (forward-pointer) describes "DROP_5b" but does NOT define its scope; project-root `PLAN.md` line 42 has no DROP_5b row.

The orch's parallelization proposal lists "12 items" for 5b (with proposed groups A-G). I searched the actual sources of truth:

- `OWNERSHIP_CONTRACT.md` §1 rows marked `DROP_5b retroactive`: rows 51 (Language field), 57 (DepManifestParser port), 58 (StdlibDetector port), 67 (`tail_symbol` per-language derivation), 70 (Hexagonal violation fix — explicitly says "DROP_5c new sub-drop OR DROP_5b retroactive — dev decides scope"), 71 (`code.Block` decomp), 72 (per-language IDBuilder), 73 (§6.2/§4.2.1 namespace reconciliation), 75 (`enrichment_status` §4.1.1 predicate), 78 (`hylla-applied-with-tests` enum value), 79 (§3.1.3 stale-note cleanup), 80 (§1.1.16 cross-ref anchors). That's **12 rows** — orch's count agrees on count but row 70 is explicitly dev-undecided whether scope is 5b OR 5c.

- `OWNERSHIP_CONTRACT.md §5` line 123 also names: "language" field absorption — but `SPEC.md:513` ALREADY has `node_language: string @index(hash) .` landed in §4.2.1 (via 5.3). This row in `OWNERSHIP_CONTRACT §1:51` claims it is `DROP_5b retroactive (5.1 LANDED implicitly via parser-output; explicit node-level field added in DROP_5b SPEC §4.2 + §6.5 amendment)` — but the explicit predicate IS in SPEC §4.2.1 already. Either OWNERSHIP_CONTRACT is stale, or the contract considers §4.2.1 ≠ §4.2 (a real distinction; §4.2 has the slug+aliases+external_refs+domain+provenance bullet list while §4.2.1 has the universal type-family predicates). If the latter, the work item is "move/duplicate `node_language` mention from §4.2.1 to §4.2" — different scope than what the orch's "absorb Language field into §4.2" implies.

**Concrete failure scenario:** Orch dispatches a DROP_6-scope-research task in parallel with a 5b planner that needs to disambiguate row 51 + row 70 with dev. If dev's clarification reshapes row 70 from "5b retroactive" to "5c new sub-drop", the 5b planner's scope shrinks AND DROP_6 inherits a new "5c prerequisite" the parallel orch-side research didn't account for. **Cannot parallelize DROP_6 scope work against an unstable 5b scope.**

**Mitigation:** Orch should converge with dev on (a) row 51 actual work, (b) row 70 5b-vs-5c decision, (c) whether OWNERSHIP_CONTRACT §1 needs a cleanup pass to mark "already-landed" rows, BEFORE dispatching anything parallel.

### CE-3 — Orch claim "DROP_5 root flip + DROP_6 row + DROP_6 scaffold batched commit" violates Phase 7 step 2 + Phase 1 step 1 boundary

**Severity:** CONFIRMED, unmitigated. Workflow violation.
**Claim attacked:** Orch proposal #3 — "Batch DROP_5 root flip + DROP_6 row + DROP_6 scaffold".
**Repro:** WORKFLOW.md Phase 7 step 2 ("Flip drop's PLAN.md header state: done. Flip the drop's row in project-root PLAN.md to state: done. Commit both in one commit (docs(drop-N): closeout, advance plan)") vs Phase 1 step 1 ("Orch copies workflow/drops/_TEMPLATE/ → workflow/drops/DROP_N_<NAME>/. Sets PLAN.md header state: planning. Commits (docs(drop-N): scaffold drop dir from template)").

WORKFLOW.md prescribes **two separate commits** — one to close drop N (`docs(drop-N): closeout, advance plan`), another to scaffold drop N+1 (`docs(drop-N+1): scaffold drop dir from template`). The orch's "batch all three" violates this pattern by collapsing closeout + next-drop-scaffold into one commit.

**Concrete failure scenario:** if `git revert <batched-commit>` is later needed (e.g., container QA surfaces a finding that requires re-opening DROP_5), the revert ALSO removes the DROP_6 scaffold — which has nothing to do with the DROP_5 finding. The audit trail is now ambiguous: a reader looking at `git log --grep "drop-6"` for "when did DROP_6 start" gets a commit titled `docs(drop-5): closeout, advance plan` — the wrong drop name.

Additionally, **DROP_6 has no row in project-root PLAN.md yet** (verified: `PLAN.md` line 42 ends with DROP_5; lines 37-42 only enumerate 1-5). Adding a DROP_6 row is its own act per `PLAN.md` line 13: "Add one row per level_1 drop **before** Phase 1 starts." This too is a separate commit by precedent — see commits `4b49329 docs(drop-5.5): customize plan.md header from template` separated from `fd075b7 docs(drop-5.5): scaffold drop dir from template`.

**Mitigation:** Three separate commits, in order: (1) `docs(drop-5): closeout, advance plan` flipping DROP_5 to done. (2) `docs(plan): add DROP_6 row` adding the project-root PLAN.md row. (3) `docs(drop-6): scaffold drop dir from template` copying `_TEMPLATE/`.

### CE-4 — Structural blocker: orch plan completely ignores the container-level final QA pass

**Severity:** CONFIRMED, unmitigated. **STRUCTURAL BLOCKER orch plan misses entirely.**
**Claim attacked:** All 7 orch proposals (none mention container-level QA).
**Repro:** `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` lines 80-93.

The DROP_5 container PLAN.md is explicit:

> "After all 7 sub-drops close:
> - Orch spawns container-level QA twins (`CONTAINER_QA_PROOF.md` + `CONTAINER_QA_FALSIFICATION.md`) per AGENT_CASCADE_DESIGN.md §7 ancestor-re-QA pattern. Opus, parallel, background.
> - Twins read the FULL post-amended SPEC.md and verify cross-sub-drop coherence: No orphaned cross-references. No numbering conflicts across new §X.Y clauses. No definition drift (kind taxonomy from 5.1 still referenced correctly downstream). All tuple sub-axes from Part XIII appear in §3.1.3 expansion. Every Part XII.3 / XIV.9 entry in `POLYGLOT_GDD_DESIGN_NOTES.md` landed somewhere in SPEC.md. No decision lands in TWO places with conflicting framings.
> - Falsification twin actively attacks: can you construct a tuple where 5.2's axes are valid but 5.5's config cascade can't store them?
> - Fail → route findings to owning sub-drop OR open remediation sub-drop 5.7+.
> - Pass → container closes; root PLAN.md flips DROP_5 to done."

**Container QA is mandatory before root PLAN.md flips DROP_5 done.** None of the orch's 7 proposals mention CONTAINER_QA_PROOF.md / CONTAINER_QA_FALSIFICATION.md authoring. Worse: the orch's proposed sequence ("DROP_5 root flip + DROP_6 row + DROP_6 scaffold batched commit") attempts to flip DROP_5 done WITHOUT container QA. This is a direct violation of the container's own PLAN.md.

**Concrete failure scenario:** orch dispatches per the proposal. DROP_5 flips to done. DROP_6 starts. Two weeks later someone runs the container-QA-pass-equivalent ad hoc and finds a cross-sub-drop incoherence (e.g., 5.4's §1.1.3 file_write_mode enum names a value that doesn't appear in 5.2's §3.1.3 enum row — exactly the case OWNERSHIP_CONTRACT §1 row 78 warns about). Now DROP_6 must pause, DROP_5 must reopen, the absorbing work is no longer "retroactive 5b" but "active 5b mid-DROP_6". This is precisely the failure mode the cascade workflow's container-level QA gate prevents.

**Mitigation:** Orch plan must insert a container-QA pass between "5.6 closes" and "5b dispatch". The 5b dispatch itself may legitimately be part of container-QA fail routing (per PLAN.md:92 "Fail → route findings to owning sub-drop OR open remediation sub-drop 5.7+"), but it cannot be authored BEFORE container QA runs.

### CE-5 — Orch claim "5b builders sequential due to SPEC.md single-file constraint" rests on a WORKFLOW-misreading

**Severity:** CONFIRMED, moderate.
**Claim attacked:** Orch proposal #4 — "5b builders sequential due to SPEC.md single-file constraint" — the orch interprets "FILE = package equivalent" per WORKFLOW.md.
**Repro:** `WORKFLOW.md` Phase 1 step 5 (the only mention of file-vs-package in plan-QA gating): "Droplets sharing a package MUST have explicit `blocked_by` between them. A Go package is one compile unit; parallel builders on the same package trip over each other's `mage checkPkg <pkg>` runs. Plan QA (Phase 2) attacks missing blockers."

WORKFLOW.md explicitly says "**a Go package** is one compile unit." It says NOTHING about markdown files. The orch's extension to "FILE = package equivalent" for SPEC.md is an inference, not a workflow rule. There are two ways this could be wrong:

1. **Over-cautious:** if two markdown edits target completely disjoint section ranges (e.g., 5b row 51 touches §4.2 + §6.5; 5b row 57 touches §6.1; row 78 touches §3.1.3) and a builder agent's `Edit` tool calls are surgical, parallel builders COULD avoid clobbering each other — but only if the orch enforces a per-line-range ownership contract. **The OWNERSHIP_CONTRACT does NOT track line ranges per row, only section anchors.** Two builders both targeting "§4.2" on different sub-axes is a race even with surgical Edit calls because their concept of "the §4.2 prose" diverges (one is reading pre-edit, the other is reading post-the-first-builder's-edit, but both authored against the pre-state).

2. **Under-cautious:** the orch's "serialize" prescription assumes serialization is sufficient. But if builder N+1 reads SPEC.md POST-builder-N's edit, and builder N+1's planned change is anchored to a section that builder N moved/renamed/refactored, builder N+1's change set becomes structurally wrong. **The actual constraint is "5b builders need explicit re-anchoring after each prior builder commits"** — not just "sequential". This is a stronger constraint than the orch's prescription.

**Concrete failure scenario:** orch dispatches 5b row 78 builder ("add `hylla-applied-with-tests` enum value to §3.1.3 row"), then row 80 builder ("add §1.1.17/§7 cross-ref anchors to §1.1.16 prose"). Builder 1's edit re-flows §3.1.3 table and bumps §1.1.16's line numbers. Builder 2's planner-authored line-number references (the OWNERSHIP_CONTRACT-style `~:N` markers) are now stale. Builder 2 may target the wrong site.

**Mitigation:** 5b builders must be (a) sequential AND (b) each take an "re-anchor against current SPEC.md" pass before authoring. The orch's proposal correctly serializes them but underspecifies the re-anchoring requirement.

### CE-6 — Proposed Group A + Group G overlap is real; verified

**Severity:** REFUTED as falsification (orch correctly flagged this); but the row is confirmed-real, so the orch's risk flag is valid.

OWNERSHIP_CONTRACT §1 row 51 (Language field) names §4.2 AND §6.5 as touch sites. Row marked `**DROP_5b retroactive**`. If the orch's "Group A = §4.2 cluster" and "Group G = §6.5 cluster" both touch this row, the overlap is structural. Orch's instinct to flag is correct. No counterexample to construct.

### CE-7 — Proposed Group F + Group A overlap (code.Block in §4.2 vs §6.2)

**Severity:** REFUTED as a counterexample; ambiguity confirmed.

OWNERSHIP_CONTRACT §1 row 71 (`code.Block` decomposition) names "5.1 §4.2 + Stream C §3 + §6.9". The row explicitly says "5.1 §4.2" — so code.Block lives in §4.2 type-family, NOT §6.2 catalog. Orch's flagging of "Group F (§6.2 unprefixed-vs-prefixed) + Group A (§4.2 code.Block)" overlap is therefore on a different axis than the orch claimed: §6.2 catalog naming reconciliation (row 73) is distinct from code.Block decomposition (row 71). Two distinct 5b items in distinct SPEC sections; orch's group decomposition may have wrongly clustered them. Recommend: orch re-verifies group definitions against actual row sites before dispatch.

### CE-8 — Container QA can NOT partially-validate while 5b is in progress

**Severity:** REFUTED.
**Claim attacked:** Orch proposal #6 — "can container QA partially-validate while 5b in progress?"
**Repro:** `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` lines 82-92.

The container QA pass mandate is to read **the FULL post-amended SPEC.md** and verify cross-sub-drop coherence. Partial validation defeats the purpose: a partial pass that finds "no inconsistency in §4.2" while 5b is mid-flight on §4.2 is a useless check — the next 5b commit may introduce the inconsistency the partial pass missed. Container QA must run against a FROZEN post-5b SPEC. Orch's instinct that "container QA depends on 5b done" is structurally correct.

### CE-9 — Open DROP_5-derived cleanup does NOT necessarily block DROP_6

**Severity:** REFUTED with caveat.
**Claim attacked:** Orch proposal #7 — "if container QA surfaces low-severity finding routed to future cleanup drop (not 5b), is DROP_6 still safe?"

The cascade pattern allows for forward-routed cleanup items (`REFINEMENTS.md` at project root carries them). A low-severity SPEC finding routed to "future cleanup drop" is filesystem-equivalent to OWNERSHIP_CONTRACT's existing forward-pointer pattern. DROP_6 can safely start IF the finding is non-blocking for DROP_6's specific scope — but the orch CANNOT know that in advance without knowing DROP_6's scope. **Caveat:** the orch's proposal assumes DROP_6 = "first Go code drop in `next/`", but project-root PLAN.md does not yet say so. If DROP_6 happens to be another SPEC-revision drop, even a low-severity SPEC finding may block it.

### CE-10 — §-numbering land-grab race between 5b and DROP_6

**Severity:** EXHAUSTED with no counterexample.
**Claim attacked:** "if 5b adds new §1.1.X and DROP_6 also wants §1.1.X, slot allocation must coordinate."

`workflow/drops/DROP_5_SPEC_REVISION/PLAN.md §"§1.1.X invariant slot reservation"` (lines 95-108) shows §1.1.18 is pinned. `OWNERSHIP_CONTRACT.md §2` shows §1.1.18+ "Reserved for 5.6". 5.6 actually only landed §1.1.18 (per `SPEC.md` `BUILDER_WORKLOG` AC 1). So §1.1.19+ is open. The orch's plan does not include a §1.1.X reservation row for DROP_6. **No counterexample to construct in current state** — but the orch should add a §1.1.19+ slot-reservation discipline for DROP_6 to its plan as a forward-pointer. Mark as advisory, not blocker.

### CE-11 — "5b is markdown-only so mage check is trivially green" — verified-true

**Severity:** REFUTED.
**Claim attacked:** "is mage check trivially green for markdown-only 5b actually verifiable?"

Markdown edits don't touch `next/**` Go code, so `mage check` in `next/` has no .go input to fail on. WORKFLOW.md Phase 6 Step 1 says coverage <70% is a hard failure — but coverage gate runs against Go test output, which is unchanged. **No counterexample.** Orch is correct.

### CE-12 — Reingest timing

**Severity:** REFUTED.
**Claim attacked:** "if 5b starts before reingest finishes, does that affect anything?"

Reingest is for Hylla MCP query layer. 5b planner subagent on a markdown-only drop has no reason to query Hylla MCP (Hylla is Go-only — per WORKFLOW.md spawn contract preamble). `mage check` doesn't depend on reingest. **No counterexample.** Orch is correct.

## Structural blocker the orch plan misses

**CE-4 is the headline.** The orchestrator's entire 7-point parallelization proposal omits the container-level final QA pass that DROP_5's own `PLAN.md` lines 80-93 mandates. This is not a parallelization issue — it is a Phase-7-closeout-sequence issue that the parallelization proposal embeds and propagates.

Concrete consequence: if the orch dispatches per the proposal, DROP_5 flips done WITHOUT container QA. Any cross-sub-drop incoherence among 5.1-5.6 ships into DROP_6 silently. The exact failure mode container QA exists to prevent (5.5 cascade can't store 5.2 tuple; 5.4 enum names a value 5.2 doesn't ship; 5.3 §4.11 references §4.10 in a way that drifts post-5.6) is exactly the failure mode the orch's proposal would create.

**Required correction sequence (replaces orch's 7-point proposal):**

1. Orch authors container-level QA twins (PROOF + FALSIFICATION) against POST-5.6 SPEC.md. Background parallel. No 5b activity yet.
2. Container QA returns. If fail, the failures define 5b scope; orch routes per `DROP_5_SPEC_REVISION/PLAN.md:92`. If pass with no findings, OWNERSHIP_CONTRACT §1 5b rows define 5b scope.
3. Orch + dev converge on 5b scope (resolves CE-2's row 51 + row 70 ambiguity).
4. Orch authors `DROP_5b` row in project-root PLAN.md as a sub-drop of DROP_5 OR a sibling L1 drop (dev decision). Separate commit.
5. Orch sequences 5b builders (CE-5: sequential WITH re-anchor pass per builder).
6. Once 5b closes, run Phase 6 + Phase 7 for the L1 DROP_5 container: `mage check`, push, `gh run watch --exit-status`, reingest, CLOSEOUT.md, root PLAN.md flip. ONE closeout commit per WORKFLOW.md Phase 7 step 2.
7. THEN add DROP_6 row to project-root PLAN.md. Separate commit.
8. THEN copy `_TEMPLATE/` → `DROP_6_<NAME>/`. Separate commit.

The orch's instinct to parallelize is sound on the axes where the work is provably independent (DROP_6 scope research can run parallel with much else once DROP_5 closes). The orch's specific 7-point proposal mis-sequences phase boundaries and mis-counts which commits are atomic.

## Hylla Feedback

N/A — this falsification touched markdown coordination docs only. Hylla MCP is Go-only.

## Summary

- **Verdict:** fail.
- **Counterexamples confirmed:** 3 unmitigated (CE-1, CE-3, CE-4) + 2 moderate (CE-2, CE-5).
- **Structural blocker:** CE-4 (container QA omitted from orch plan).
- **Required action before any subagent dispatch:** orch authors container-QA pass, resolves CE-2 row-scope ambiguity with dev, replaces 3-in-1 batched commit with 3 separate commits.
