VERDICT: SUPPORTED

### BLOCKING — one shared system cause

All three caps were caused by the same process/tooling defect: materially changed repair plans were counted as round 2 of the old plan, even though methodology defines repair-minted material as new material requiring its own lens round.

Evidence:

- `docs/CASCADE_METHODOLOGY.md:1146`: “A REPAIR-MINTED DROPLET IS NEW MATERIAL AND GETS ITS OWN LENS ROUND.”
- `.claude/skills/cascade/node.py:667-682` generates twin contracts from the target “AS IT STANDS.”
- `.claude/skills/cascade/node.py:736-755` counts rounds only by target/lens ID family.
- `.claude/skills/cascade/node.py:760-775` regenerates round 2 from the repaired current target.
- `.claude/skills/cascade/node_test.py:2103-2119` explicitly changes target objective/acceptance after round 1 and expects round 2 to grade the changed contract.
- `.claude/skills/cascade/node_test.py:2152-2170` then refuses a third family round.

Thus the system grades new bytes while consuming the old plan’s finite round budget. It has neither an immutable plan-incarnation identity nor a mandatory successor re-cut.

How it produced each named round-2 finding:

- **AP-M:** The re-cut planner output at `/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/apm_recut.txt:47-50` and `:77-80` introduced two independent ORACLEs into AP-M-1 and AP-M-2; current `AP-M-5.json:21-22` does likewise. `docs/evidence/CASCADE40_AP-M_SOL_R2.txt:3-5` detects those new multi-oracle clauses and the nondiscriminating executable-command falsifier.
- **AP-P:** `note_app.txt:1-4` ordered a re-cut after the premise changed. The new AP-P-2 contract in `scratchpad/amend_app.json:36-56` used a clean temporary project. `docs/evidence/CASCADE40_AP-P_SOL_R2.txt:3-5` then found that activation would deny its own implementation commit because the production tree already contained five missed-repoint edges—state the clean-project oracle could not expose.
- **AP-T:** The planner proposed reconciliation as AP-T-COUNT in `scratchpad/ap_t2.txt:96-168`, but it was absent from the landed round-1 plan (`docs/evidence/CASCADE40_AP-T_PROOF.txt:27`). Repair later introduced AP-T-RECON, blocked on the 23 segment parents (`AP-T-RECON.json:12-35`). Its first actual lens reading was labeled round 2, which found that those blockers do not wait for future classification leaves (`docs/evidence/CASCADE40_AP-T_SOL_R2.txt:3-5`).

### Shared-cause hypothesis tests

- **Orchestrator authored all defective clauses — REFUTED as the shared cause.** AP-M and AP-P clauses resolve to planner output. AP-T did suffer an orchestrator landing/transcription failure: the proposed reconciliation node was omitted before round 1 and later returned in altered form. The shared orchestrator fault was admitting repaired material into an existing capped QA family without enforcing methodology §9.1, not authoring every clause.
- **Orchestrator notes steered all three failures — REFUTED.** AP-T received no note. AP-M’s note encouraged the problematic machine-checkable recognizer, and AP-P’s note incorrectly claimed there was no supersede route, but notes cannot span all three.
- **Broad top-level drops caused all failures — REFUTED.** All three parents were already recursive `kind=plan` nodes. AP-P’s defect was bootstrap ordering, not a second oracle caused by parent breadth.
- **Rounds graded materially different plans — SUPPORTED across all three.** This is the common cause.

### MAJOR — repair controls were bypassed

Methodology §9.1 reports that repair-created or half-applied text dominates later blocking findings (`docs/CASCADE_METHODOLOGY.md:1117-1120`) and requires cross-segment edges to be re-derived after repair (`:1151-1155`). The current rerun path enforces neither requirement.

### Disposition

- **AP-M — RE-CUT.** Supersede the capped record and split AP-M-1, AP-M-2, and AP-M-5 into one-oracle droplets. The model-identity falsifier must reject an inert or valid-but-wrong Sol command, not merely prove executability.
- **AP-P — RE-CUT.** Supersede the capped record. Although `AP-P.json:67-69` says the five existing edges were later repaired, the successor must test production-tree bootstrap safety before activation, not only a clean temporary project.
- **AP-T — RE-CUT.** Supersede the capped record. Make every segment emit a stable classification/report leaf and block global reconciliation on those leaves. Split exact-set accounting and live-finding totals into separate, ordered oracle droplets.

Do not reopen any capped record in place.

### Explicit developer question

When a refutation materially changes a target subtree, should the system:

1. **Recommended:** supersede it and re-cut under a new target ID with fresh round-1 twins; or
2. retain the ID but introduce an immutable `plan_revision`/incarnation, with the two-round cap applied independently to each incarnation?

The current system does neither. Option 1 best preserves audit history and prevents trivial edits from resetting a cap.

### Proposed child

`id`: `AP-CAP-REVISION`  
`kind`: `plan`  
`title`: Make plan-QA rounds identify the plan material they grade

`objective`: After the developer ruling, recursively decompose the canonical plan-incarnation identity, rerun transition, validation, and documentation changes so repair-minted material receives an independent lens family while old evidence remains immutable.

`acceptance`:

- **ORACLE:** In one isolated state-machine fixture, refute round 1, materially change the execution-binding target subtree, and prove that the next dispatch is either round 1 of a new incarnation or a refusal instructing a successor re-cut; unchanged material still permits only round 2 and refuses a third same-incarnation review.
- **GUARD:** Material identity covers title, objective, acceptance, paths, crates, blockers, validation, context blocks, seams, `require_children_complete`, and descendant execution-binding records; status, comments, outcome, and sizing telemetry cannot reset it.
- **GUARD:** Superseded targets and twins remain immutable and audit-visible; no waiver, baseline, or override path is introduced.
- **GUARD:** Repair-minted records receive independent twins and cross-segment dependencies are re-derived.

`paths`:

- `.claude/skills/cascade/node.py`
- `.claude/skills/cascade/node_test.py`
- `.claude/skills/cascade/regen_twins.py`
- `.claude/skills/cascade/check_nodes.py`
- `.claude/skills/cascade/check_nodes_test.py`
- `.claude/skills/cascade/brief.py`
- `.claude/skills/cascade/SKILL.md`
- `docs/CASCADE_METHODOLOGY.md`
- `docs/cascades/FORMAT.md`
- `docs/MVP_DECISIONS_LOG.md`

`crates`: `[]`  
`blocked_by`: `[]`; decomposition is blocked on the developer’s policy answer.

`validation_plan`: First recurse this plan. The writer/state-transition child’s narrow command is `python3 -B .claude/skills/cascade/node_test.py`. The separately ordered checker child uses `python3 -B .claude/skills/cascade/check_nodes_test.py`. They must not be presented as parallel droplets sharing one oracle.

`context_blocks`:

- `ref: .claude/skills/cascade/node.py:636`
  - `anchor_state: existing`
  - `anchor_text: # the longest reached twelve. A third round is not more grading — it is the same lens re-reading`
- `ref: .claude/skills/cascade/node.py:668`
  - `anchor_state: existing`
  - `anchor_text: """The objective and acceptance a QA twin of <kind> MUST carry for <target> AS IT STANDS.`
- `ref: .claude/skills/cascade/node.py:748`
  - `anchor_state: existing`
  - `anchor_text: if old.get("qa_phase") == "plan" and nxt > MAX_ROUND:`
- `ref: .claude/skills/cascade/node.py:775`
  - `anchor_state: existing`
  - `anchor_text: new["objective"], new["acceptance"] = twin_contract(old.get("kind"), tgt)`
- `ref: .claude/skills/cascade/node_test.py:2108`
  - `anchor_state: existing`
  - `anchor_text: case("the replacement's brief is REGENERATED from the target's CURRENT record", "OK",`
- `ref: docs/CASCADE_METHODOLOGY.md:1146`
  - `anchor_state: existing`
  - `anchor_text: 3. **A REPAIR-MINTED DROPLET IS NEW MATERIAL AND GETS ITS OWN LENS ROUND.** Not the segment's next`
- `ref: docs/cascades/FORMAT.md:83`
  - `anchor_state: existing`
  - `anchor_text: "objective": "One line: what changes and why.",`

`sizing`: Plan-only record: `prod_symbols=0`, `prod_loc=0`, `test_loc=0`, `prod_files=0`. Expected recursion: two ordered implementation droplets.

### Validation accounting

Commands included:

- `graphify query "For AP-CAP-AUDIT, what shared orchestrator or planning-system cause connects the round-2 AP-M multiple-oracle defect, AP-P bootstrap activation defect, and AP-T blocker/classification-leaf defect? Locate the records, briefs, verdicts, captures, notes, and methodology rules involved."`
- `graphify query "Where does cascade plan-QA rerun round numbering, twin regeneration, and the two-round cap track whether the target plan materially changed between rounds? Locate node.py rerun, regen_twins.py, check_nodes.py, and brief.py." --budget 5000`
- `python3 -B .claude/skills/cascade/brief.py 'docs/cascades/40-2026-09-08-astra-planning' --id AP-M --persona planner --codex --note-file '/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/note_apm.txt'`
- The equivalent AP-P command with `note_app.txt`, and AP-T without a note file.

Selections read: 6 primary round-verdict files, 3 round-2 Sol captures, 1 additional round-2 proof, 3 parent records including comments, 33 non-QA direct child records, 2 relevant AP-M-4 QA twins, 3 rendered briefs, 2 orchestrator notes, and all 4 required methodology sections.

Final `git status --short` output: empty. No files were modified and no sockets were bound.