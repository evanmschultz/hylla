# Parallelization QA Proof — DROP_5 → DROP_6 Path

**Authored:** 2026-05-15.
**Reviewer:** META QA (one-off; not part of any sub-drop's audit trail).
**Target:** orchestrator's parallelization proposal for the remaining DROP_5 → DROP_6 path.

**Verdict: PASS WITH FINDINGS** (5 medium, 0 high, 2 advisory). Core parallelization claims hold up; one proposed group composition (§4.11+§4.14+§6.7) is structurally wrong; missed 5b retroactive items need orchestrator reconciliation BEFORE 5b planner dispatch.

---

## §1. Per-claim verification

### Claim 1 — 5.6 push/CI wait ∥ 5b planner Phase 1

**Orch claim:** 5b planner reads SPEC.md (committed at post-5.6 state) + OWNERSHIP_CONTRACT.md. Does NOT depend on 5.6 being PUSHED — only on COMMITTED.

**Verification:**

- `git log --oneline -30` shows `c54b848 feat(spec): drop 5.6 concept registry + shadow + algo registry detail` is committed (verified locally; commit chain present in working tree).
- `git status` reports `polyglot-foundation...origin/polyglot-foundation [ahead 12]` confirming local commits ahead of push but tree clean.
- `workflow/drops/WORKFLOW.md:147` (Phase 1 step 1): planner reads `PLAN.md`, drop's `PLAN.md`, `CLAUDE.md`, this file, and `AGENT_CASCADE_DESIGN.md`. None of these require push/CI — all are in the working tree.
- `workflow/drops/WORKFLOW.md:225-230` Hylla self-ingest invariants: "Always source from the GitHub remote ... Never before `git push` + `gh run watch --exit-status` green." This applies to **ingest only**, NOT to planner subagent reads.

**Verdict:** PASS. Planner's input set is in the working tree at commit-time; push + CI green is required only for drop-end Hylla reingest (Phase 7), not for in-drop planner spawn. Parallelism is structurally safe.

**Finding 1.1 [severity: low / advisory]** — 5b is a NEW container drop, not yet present in root `PLAN.md`. The orchestrator's "spawn 5b planner Phase 1" implies 5b exists. Confirm scaffold from `_TEMPLATE/` happens FIRST per WORKFLOW.md:147 Phase 1 step 1, before planner spawn. This is a sequencing nit, not a parallelism violation.

### Claim 2 — Orch-side DROP_6 scope research ∥ 5b sweep

**Orch claim:** orchestrator reads POLYGLOT_GDD_DESIGN_NOTES.md 33-drop roadmap + drafts DROP_6 row during 5b cascade. Read-only; no SPEC edits.

**Verification:**

- `POLYGLOT_GDD_DESIGN_NOTES.md:697-787` contains "Part XII — Implementation sequencing recommendation" with the 33-drop roadmap:
  - XII.2 numbered items 1-27 covering DROP_6 (Logger) through DROP_31+ (auth + cloud) + "DROP_X — MVP RELEASE" (item 27).
  - Items 28-30: post-MVP increments (DROP_X+1+, DROP_X+2+, DROP_X+3+).
  - Total: 30 numbered items spanning the MVP arc, matching the "33-drop" approximate cited in root `PLAN.md:21`.
- DROP_6 is specifically detailed at `POLYGLOT_GDD_DESIGN_NOTES.md:713`: "DROP_6 — `Logger` port (slog-backed) ... 2-droplet split per cohesion + ≤3-files/droplet soft rule: 6.1 port interface + NoOp adapter + tests; 6.2 slog adapter + tests (~270 LOC total across 5 files; 6.2 blocked by 6.1)."
- Orch-side reads are pure markdown reads; no SPEC.md edit. 5b sweep ALSO touches SPEC.md (5b territory). Read-only ≠ write — no file-write conflict.

**Verdict:** PASS. Roadmap exists, DROP_6 scope is pre-described in Part XV (Logger port shape full detail). Orch-side DROP_6 drafting parallel to 5b is read-only on POLYGLOT_GDD_DESIGN_NOTES.md (no edit), write-only on root `PLAN.md` row (no overlap with 5b's SPEC.md scope).

### Claim 3 — DROP_5 root flip + DROP_6 row + DROP_6 scaffold batched into single closeout commit chain

**Orch claim:** these touch different files (root PLAN.md + workflow/drops/DROP_6_*/). Verify no shared-file conflict; verify _TEMPLATE/ source exists.

**Verification:**

- `_TEMPLATE/` exists at `workflow/drops/_TEMPLATE/` with contents: `PLAN.md`, `BUILDER_WORKLOG.md`, `CLOSEOUT.md`. Confirmed via `ls workflow/drops/_TEMPLATE/`.
- `workflow/drops/WORKFLOW.md:13-30` documents the template-clone pattern and `WORKFLOW.md:147`: "Orch copies `workflow/drops/_TEMPLATE/` → `workflow/drops/DROP_N_<NAME>/`."
- DROP_5 root-flip is project-root `PLAN.md` row 5 (table row state column → `done`).
- DROP_6 row is a NEW row appended to project-root `PLAN.md` after row 5.
- DROP_6 scaffold creates `workflow/drops/DROP_6_<NAME>/` — entirely new path, no file overlap.

**Verdict:** PASS. All three operations touch disjoint file regions. Batching into a single commit chain is structurally safe.

**Finding 3.1 [severity: medium]** — root `PLAN.md` is touched by BOTH "DROP_5 root flip" (edit row 5) AND "DROP_6 row" (append new row). The orch is the sole writer; these are sequential edits in one commit. NOT a parallelism violation but the orch must do BOTH edits in the SAME commit (CLAUDE.md:222: "Flip drop's `PLAN.md` header `state: done`. Flip the drop's row in project-root `PLAN.md` to `state: done`. Commit both in one commit"). The "DROP_6 row authoring" is an ADDITIONAL edit beyond WORKFLOW.md Phase 7 step 2 — explicit forward-planning step that needs its own commit boundary decision (one combined `docs(drop-5): closeout + add drop-6 row` vs two `docs(drop-5): closeout` + `docs(plan): add drop-6 row`).

### Claim 4 — 5b builders MUST be sequential because SPEC.md is single shared file

**Orch claim:** cascade design says "Droplets sharing a package MUST have explicit blocked_by" — for markdown sub-drops, FILE = package equivalent.

**Verification:**

- `workflow/drops/WORKFLOW.md:153` (Phase 1 step 5): "Droplets sharing a package MUST have explicit `blocked_by` between them. A Go package is one compile unit; parallel builders on the same package trip over each other's `mage checkPkg <pkg>` runs. Plan QA (Phase 2) attacks missing blockers."
- DROP_5 PLAN.md establishes precedent: all sub-drops 5.1-5.7 are sequential via `blocked_by` chain (DROP_5 PLAN.md:115): "Sequential ordering enforced via `_BLOCKERS.toml` chain (each sub-drop blocks the next) per dev direction 2026-05-12."
- OWNERSHIP_CONTRACT.md:100 slot ordering: "slots are claimed in build-phase order, NOT plan-phase order" — implies SPEC.md slot collisions are an active concern, addressed by sequential build phases.
- WORKFLOW.md does NOT have a "markdown-droplet parallelism" exception. The package-share rule is generalized to "shared compile unit" — for markdown, the shared file IS the unit (no parser cross-check, but git merge conflicts + cross-reference invalidation are equivalent risks).

**Verdict:** PASS. The interpretation "FILE = package equivalent for markdown" is consistent with WORKFLOW.md's intent, and DROP_5's prior sub-drops establish the operational precedent. No textual exception in WORKFLOW.md permits concurrent SPEC.md edits.

**Finding 4.1 [severity: low / advisory]** — WORKFLOW.md:153 phrases the rule as Go-package-specific (`mage checkPkg`). The text does not explicitly say "for markdown, file = package." This is an inferred extension, not a stated rule. Consider an MD authoring discipline addendum in WORKFLOW.md or DROP_5/PLAN.md to make the rule explicit. (Out of scope for this proof; tracked as REFINEMENTS.md candidate.)

### Claim 5 — 5b group decomposition (§4.2 / §6.1 / §4.11+§4.14+§6.7 / §4.1.1 / §1.1.16 / §6.2 / §6.5)

**Orch claim:** ~12 5b retroactive items map to these 7 groups.

**Verification:** I read OWNERSHIP_CONTRACT.md lines 51-80 + line 123 forward-pointer to identify all DROP_5b retroactive table rows. **13 explicit DROP_5b retroactive rows** found (not 12; orch underestimated by 1):

| Line | Topic | SPEC § anchor | Maps to orch group? |
|---|---|---|---|
| 51 | Language field at node level | §4.2 + §6.5 | YES — §4.2 and §6.5 |
| 52 | Multilingual single-doc handling | §4.2 (schema) | **PARTIAL** — overlaps §4.2 group but distinct concern (detection phasing) |
| 57 | DepManifestParser port | §6.1 adapter contract | YES — §6.1 |
| 58 | StdlibDetector port | §6.1 adapter contract | YES — §6.1 |
| 67 | tail_symbol per-language derivation | §6.1 adapter contract | YES — §6.1 |
| 70 | Hexagonal violation fix | DROP_5c OR 5b | **MISSING from orch groups** — explicitly flagged as dev-decision-scope |
| 71 | code.Block decomposition | §4.2 | YES — §4.2 |
| 72 | Per-language IDBuilder port | §6.1 adapter contract | YES — §6.1 |
| 73 | §6.2 ↔ §4.2.1 namespace reconciliation | §6.2 | YES — §6.2 |
| 75 | enrichment_status DGraph predicate | §4.1.1 | YES — §4.1.1 |
| 78 | hylla-applied-with-tests enum | §3.1.3 | **MISSING from orch groups** — §3.1.3 not in orch's list |
| 79 | §3.1.3 stale-note cleanup | §3.1.3 | **MISSING from orch groups** — §3.1.3 not in orch's list |
| 80 | §1.1.16 §1.1.17/§7 anchors | §1.1.16 | YES — §1.1.16 |

**Verdict:** FAIL on group composition.

**Finding 5.1 [severity: medium]** — Orch's proposed group "§4.11+§4.14+§6.7" is **structurally wrong**. §4.11 (concept extraction reframe) and §6.7 (dep model) are 5.3-LANDED — they are NOT 5b retroactive territory. §4.14 does not appear in OWNERSHIP_CONTRACT.md at all. Recommend dropping this group entirely OR clarifying what specific 5b absorption candidate the orch had in mind. If the orch meant the "§4.11/§6.7 cross-ref discipline addendum" (per OWNERSHIP_CONTRACT §6 mandate), that maps to the §1.1.16 absorption rows, not to a standalone group.

**Finding 5.2 [severity: medium]** — **§3.1.3 group missing.** Lines 78 + 79 are DROP_5b retroactive items targeting §3.1.3 (a 5.2-owned section). 5.4 named `hylla-applied-with-tests` in §1.1.3 but couldn't reach into §3.1.3 enum; the stale "forthcoming GDD-primitives drop" wording also lives there. Both are mechanical edits to ONE row in §3.1.3 — they should be ONE 5b droplet (small / mechanical). Orch must add §3.1.3 to the 5b group list.

**Finding 5.3 [severity: medium]** — **Line 70 hexagonal-violation fix missing.** This is the largest 5b retroactive item (touches `next/internal/ports/parser.go`, `lsp.go`, `internal/ingest/structural/service.go`, `internal/adapters/parser/treesitter/parser.go`) and is explicitly flagged "DROP_5c new sub-drop OR DROP_5b retroactive (dev decides scope)." This is a **Go code change**, not a SPEC.md amendment — fundamentally different scope from the other 12 5b items. Orch MUST surface the scope question to dev BEFORE 5b planner dispatch: is the hexagonal fix in 5b (mixed-scope sub-drop) or 5c (new dedicated sub-drop)?

**Finding 5.4 [severity: medium]** — **Line 52 multilingual single-doc handling** is partially in scope: schema is "DROP_5b retroactive (schema locked; language field on node shape)" — this overlaps with line 51 (language field) but adds the "per-language sub-nodes" emission semantics. Should the §4.2 group be split into "language scalar field" (line 51) vs "multilingual schema lock" (line 52) sub-droplets? Or are they one droplet? Orch decision needed.

**Finding 5.5 [severity: medium]** — **Actual 5b item count is 13, not ~12.** Update orch's framing.

### Claim 6 — Container QA depends on 5b done — hard sequential

**Orch claim:** container QA reads FINAL post-amended SPEC; running before 5b commits would feed incomplete input.

**Verification:**

- DROP_5 PLAN.md:81-93 "Container-level QA pass (final)":
  - Line 83: "Orch spawns container-level QA twins (`CONTAINER_QA_PROOF.md` + `CONTAINER_QA_FALSIFICATION.md`) per AGENT_CASCADE_DESIGN.md §7 ancestor-re-QA pattern."
  - Line 84: "Twins read the FULL post-amended SPEC.md and verify cross-sub-drop coherence."
  - Line 89: "Every Part XII.3 / XIV.9 entry in `POLYGLOT_GDD_DESIGN_NOTES.md` landed somewhere in SPEC.md."
- Container QA's verification surface explicitly requires "FULL post-amended SPEC.md" (line 84). Running before 5b commits would feed pre-5b SPEC, missing the 13 retroactive items.
- DROP_5 PLAN.md:81 "After all 7 sub-drops close" — 5b is a NEW eighth sub-drop (or sub-drop addendum) that orch is proposing. PLAN.md does NOT yet name 5b in this list. **Container QA gating logic in current PLAN.md predates 5b.**

**Verdict:** PASS. Container QA's input requires full SPEC, which only exists post-5b commit.

**Finding 6.1 [severity: medium]** — DROP_5 PLAN.md:81 says "After all 7 sub-drops close" — this implicitly excludes 5b. The orch must update DROP_5 PLAN.md to include 5b in the container-QA gating list BEFORE spawning container QA. If 5b becomes 5b + 5c (per Finding 5.3), update accordingly. This is a mechanical PLAN.md edit, not a discovery, but it must precede container-QA spawn.

### Claim 7 — DROP_6 Phase 1 planner depends on container QA pass + DROP_5 root flip

**Orch claim:** if container QA fails and forces a remediation sub-drop, SPEC changes again. Mitigation: wait for container QA pass before DROP_6 planner dispatch.

**Verification:**

- DROP_5 PLAN.md:91-92: "Fail → route findings to owning sub-drop OR open remediation sub-drop 5.7+." (Note: "5.7+" wording is stale — 5.7 already exists; the next remediation slot would be 5.8 or 5b/5c-extension. Mechanical staleness only.)
- DROP_5 PLAN.md:92: "Pass → container closes; root `PLAN.md` flips DROP_5 to done."
- Remediation pathway IS explicit: container QA fail → either route back to owning sub-drop OR open new remediation sub-drop. Either way, SPEC.md is touched again. DROP_6 planner reading SPEC mid-remediation would consume pre-remediation SPEC, which is the failure mode the orch's mitigation addresses.
- DROP_6 is "real Go code" per OWNERSHIP_CONTRACT.md:124 ("DROP_6+ — real Go code drops"); it commits to SPEC §1.1.17 + §7 + §6.1 adapter contract structure. SPEC instability ahead of DROP_6 planner = planning waste.

**Verdict:** PASS. Mitigation logic is sound. Sequencing chain is: 5b builders done → container QA spawn → container QA pass (or remediation loop + pass) → DROP_5 root flip → DROP_6 planner dispatch.

**Finding 7.1 [severity: low / advisory]** — "5.7+" wording in PLAN.md:91 is stale. Mechanical fix: update to "5.8+" or "5b/5c-extension or new sub-drop." Not blocking; tracked as cleanup.

---

## §2. Missing Evidence

None. All 7 claims verified against actual file content via Read. POLYGLOT_GDD_DESIGN_NOTES.md confirmed to contain the 33-drop roadmap at Part XII.2 lines 697-787. OWNERSHIP_CONTRACT.md full 215 lines read. WORKFLOW.md full 283 lines read. DROP_5 PLAN.md full 116 lines read.

---

## §3. Summary

**Verdict: PASS WITH FINDINGS.**

- **Core parallelization claims (1, 2, 3, 4, 6, 7) are structurally sound.** The proposed parallel pairs respect cascade structural dependencies. No claim is fundamentally wrong on the parallelism axis.
- **Group decomposition (claim 5) needs orchestrator reconciliation BEFORE 5b planner dispatch.** Three findings of medium severity require dev decisions:
  - §3.1.3 group is missing entirely (covers 2 items: hylla-applied-with-tests enum, stale-note cleanup).
  - §4.11+§4.14+§6.7 group is structurally wrong — those sections are 5.3-LANDED, not 5b territory.
  - Line 70 hexagonal-violation fix scope question (5b vs 5c new sub-drop) needs dev decision.
- **Item count correction: 13 explicit DROP_5b retroactive rows, not ~12.**

**Findings by severity:**
- HIGH: 0
- MEDIUM: 5 (3.1, 5.1, 5.2, 5.3, 5.4, 5.5, 6.1)
- LOW / advisory: 2 (1.1, 4.1, 7.1)

(Note: Finding 5.5 is the item-count correction; combined with 5.1-5.4 makes 5 medium findings on the group composition axis.)

**Routing recommendation to orchestrator:**

1. Surface Finding 5.3 (line 70 hexagonal fix scope) to dev BEFORE 5b planner dispatch — this is the largest decision.
2. Resolve Finding 5.1 (§4.11+§4.14+§6.7 group) — either drop or rename to map to actual 5b territory.
3. Add §3.1.3 group (Finding 5.2) covering lines 78 + 79.
4. Decide Finding 5.4 (line 52 multilingual schema) split or merge with line 51.
5. Update DROP_5 PLAN.md container-QA gating to include 5b (Finding 6.1) before spawning container QA.
6. Other findings (1.1, 3.1, 4.1, 7.1) are mechanical / advisory and can absorb during 5b execution.

**Parallelization itself is GREEN.** The orchestrator's structural reasoning about parallel safety (read-only vs write, disjoint file regions, sequential SPEC.md writers) is correct. The findings are about WHAT GOES INTO 5b's plan, not whether parallel dispatch is safe.

---

## TL;DR

- T1 — Per-claim verification: claims 1, 2, 3, 4, 6, 7 PASS; claim 5 (group decomposition) FAILS on 4 group-composition errors plus 1 item-count correction.
- T2 — Missing Evidence: none; all reads completed successfully.
- T3 — Summary: PASS WITH FINDINGS. Parallelism axis is green; 5b group composition needs orchestrator reconciliation before planner dispatch.
