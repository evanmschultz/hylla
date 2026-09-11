VERDICT: AUDITED · G31E · 50 live work nodes · DONE 1 / COVERED 0 / DEAD 40 / KEEP 9 / ESCALATE 0

Audit baseline: HEAD `ed9b4e24004e78efe0b68af1204e09cbb0bb1f3b`, 2026-09-11. Paths below are repository-relative; source/policy line references use this HEAD unless stated otherwise; `DL-N:line` means `docs/MVP_DECISIONS_LOG.md:line`. KEEP-RECUT counts as KEEP. Recommendations only: no records were changed.

## Cascade dispositions and counts

Counts were calculated with `jq -s` from every JSON file in each assigned directory. Live means non-`qa-*`, null `superseded_by`, and status neither `complete` nor `failed`. Superseded counts are reported independently of status, not inferred from filenames.

| Cascade | Record files | QA twins | Superseded | Live WORK by kind | Verdict split | Disposition |
|---|---:|---:|---:|---|---|---|
| 40 — astra-planning | 179 | 102 | 9 | audit 24; build 9; plan 4; probe 2; seal 1 = **40** | DONE 0 / COVERED 0 / DEAD 31 / KEEP 9 / ESCALATE 0 | **FOLD** |
| 42 — cascade-py-hardening | 31 | 20 | 0 | build 6; plan 3; seal 1 = **10** | DONE 1 / COVERED 0 / DEAD 9 / KEEP 0 / ESCALATE 0 | **CLOSE** |

Cascade 40 mixes three goals that no longer belong together. Its instruction-consistency problem remains real: operational prose still selects an Opus planner despite the astra primary, and the planner personas do not identify themselves as fallbacks. However, preserving all non-planning roles is now expressly wrong under DL-317 and DL-318. Its Python commit gate and frozen terminal-blocker campaign would invest in restoring obsolete process state while the developer is deciding which work deserves to survive. Fold the surviving instruction and dispatch-evidence work into a small new **dispatch-policy-conformance** cascade, proposed here, not created. Do not carry forward the old seal, frozen inventory, or Python gate branches.

Cascade 42 is an investment in temporary tooling, not an unmet product capability. One useful repair already landed: confined personas can invoke `brief.py`. The wrappers, duplicate scripts and separate record-writing path otherwise remain, so this is not a claim that the hardening acceptance passed. Retire that hardening work in favor of the declared workflow and kanban replacement. The basis is the developer's explicit audit instruction about temporary tooling, HYLLA.md:885–888, and DL-288:11556–11564; no claim is made that dogfooding already works or that every Python defect is harmless.

## Authority and current ownership checked

Read HYLLA.md §1 in full, HANDOFF §0-START and §1, relevant SPEC invariants, the ratification entries, and DEFERRED. The relevant distinctions are:

- DL-306:12422–12444 still wants the astra primary, reachable Opus fallback, and correctly configured dispatch. DL-317:12932–12947 changes falsification by phase and preserves cross-family independence. DL-318:12956–12964 changes builders and requires `apply_patch`. Old acceptance freezing the other roles cannot survive these rulings.
- DL-196:4928 and DL-197:4922–4926 distinguish wanted defaults from impermissible compiled policy. DL-311:12690–12727 assigns capabilities to the engine and process behavior to declarations. DL-312:12750–12760 makes the taxonomies open registries seeded by definitions. A Python cleanup is not implementation of that product requirement.
- DL-241:8461–8469, DL-242:8539, and DL-316:12895–12900 make counts telemetry and distinguish substantive defects from record-shape defects. No recommendation treats an old blocker count as an MVP veto.
- HYLLA.md:227–235 and HANDOFF's 2026-09-10 authority ruling place the boundary in lagom's seal and pinned arguments. DL-288:11556–11564 rejects shell-spelling hardening as the product answer. No vulnerability or authority fork is asserted here.
- **RM25 is a stale citation in this tooling.** `node.py:4–7` explicitly describes its replacement by Hylla MCP/kanban but labels it RM25. Current `docs/DEFERRED.md:206` RM25 is the non-git creative/scientific snapshot-boundary question. This audit does not cite RM25 as authorizing tooling retirement; the explicit constitution and developer instructions supply that basis.

The roots' actual objectives and their direct children's titles were read, including terminal/superseded children so their replacements were distinguishable. The active inventory is:

| Active cascade | Current ownership established from records | Relevance to this audit |
|---|---|---|
| 38, `DG-v2` | Production composition, declared run inputs, ingestion, prompts, corpus binding, audit attribution; e.g. `DG-2d`, `DG-3`, `DG-5`, `DG-6`, `DG-AUDITKEY-v2` | Product assembly; does not own planner-policy prose. |
| 44, `HC` | Composites, classifier taxonomy, hooks, sandbox limits, harness recipes, ingest bounds, events and board projections; `HC-1` through `HC-9`, with replacement branches for other children | Product declaration conformance; not a Python catalog or wrapper rewrite. |
| 45, `WA-v2` | Iteration, retry, causal activation, escalation, suspension and editable cascade data; notably `WA-11C` and `WA-12` | The replacement direction for process automation, not full coverage of the old commit-hook acceptance. |
| 46, `HG2-v2` | Harness generation, administrative surfaces and legacy transport removal; e.g. `HG-R2`, `HG-S2`, `HG-C2`, `HG-X2` | Product generation routes, not dev-time planner selection. |
| 47, `SF` | `SF-P` shipped summary bodies and `SF-F` durable docs fidelity | Does not own correcting the cascade skill or planner personas. |
| 48, `CK` | NUL-safe composite reads, typed NFC name, DDL guard, boundary proof and exposure audit | Unrelated to the surviving dispatch work. |
| 49, `PF` | Actions, Rust, Node, pnpm and FE dependency freshness; root currently has no direct work children | Not a model-policy cleanup owner. |

No live active-cascade node owns the surviving dispatch-policy repair. Accordingly there are **zero COVERED verdicts**. Product replacement direction is not mislabeled FULL coverage of Python acceptance.

## Cascade 40: per-live-node verdicts

For the terminal-blocker audit rows, **U1** means the developer's explicit 2026-09-11 instruction in this audit: cascades 00–30 were closed without re-audit, must be ignored, and must not be treated as owners. **U2** means this audit's replacement purpose: decide what is wanted from current code and ratified intent before restoring any old tree. These are attributable current instructions, not invented DL entries.

| Id | Kind | Verdict | Reason and evidence |
|---|---|---|---|
| AP | plan | KEEP-RECUT | Preserve instruction consistency only; its non-planning-role freeze conflicts with DL-317:12932 and DL-318:12956, while stale dispatch instructions remain at HYLLA.md:738,794. |
| AP-M2 | plan | KEEP-RECUT | The need survives DL-306:12422, but its “nothing else moves” contract contradicts DL-317:12932 and DL-318:12956; consolidate into the proposed policy cascade. |
| AP-M2-1 | build | KEEP-RECUT | HYLLA.md:738,794 still prescribe Opus planning; :721–722 also says Opus is the floor everywhere. Recut beyond two sentences and the obsolete eight-row freeze using DL-306:12422 and DL-318:12956. |
| AP-M2-2 | build | KEEP-RECUT | DL-140:3805 and DL-148:3949,3953 lack forward markers; DL-306:12420 lacks the requested explicit supersession relation. Add navigable markers through DL-317/318 without rewriting history or reinstating old role freezes. |
| AP-M2-3 | build | KEEP-RECUT | Methodology:1170 still prescribes Opus planning. Its protected builder paragraph also predates DL-318:12956; use policy pointers rather than freezing stale non-planning instructions. |
| AP-M2-4 | build | KEEP-RECUT | Cascade SKILL.md:39 still dispatches planner personas; :154–169 describes phase-QA dispatch, not a primary-planner example. DL-306:12441–12448 supplies the flag obligation; retain a dated verified example with policy pointers. |
| AP-M2-5 | build | KEEP-RECUT | Cascade SKILL.md:22–24 still checks an Opus planner and requires Sol indiscriminately. Reconcile the actual dispatch pair with DL-306:12422 and DL-317:12939–12947; do not freeze now-stale fallback/builder prose. |
| AP-M2-6 | build | KEEP | Both `.claude/agents/cas_rs_plan.md:4` and `cas_fe_plan.md:4` retain Opus but neither file frames the persona as fallback; DL-306:12433–12439 explicitly keeps that route. Add framing and the policy pointer. |
| AP-M2-P | probe | KEEP-RECUT | The required `docs/evidence/ASTRA_DISPATCH_PROVENANCE.txt` is absent. DL-317:12929–12930 already records a successful probe, so first recover its capture; only repeat if unavailable, preserving invocation, exit and returned message per DL-306:12433–12448. |
| AP-P2 | plan | DEAD | Retire the temporary commit-gate expansion; production replanning is declaration behavior under DL-311:12690–12702, and records migrate to Hylla under HYLLA.md:885–888. The Python gate is not claimed repaired. |
| AP-P2-1 | build | DEAD | `EXEMPT_SUITES` at `.claude/hooks/subagent_gate.py:1180` still omits this suite; adding an exemption solely to build the retired gate branch has no surviving purpose (DL-288:11556). |
| AP-P2-2 | build | DEAD | Checker:629 and guard:67–68 still couple on literal FAILED; generalizing hypothetical Python statuses hardens the retired branch, not DL-311's declared workflow (12690–12702). |
| AP-P2-3 | build | DEAD | `.claude/hooks/cascade_records_guard.py:310` still uses staged paths; retire the proposed filesystem/mtime commit gate under the temporary-tooling instruction and HYLLA.md:885–888. |
| AP-P2-P0 | probe | DEAD | Its bootstrap-denial/per-directory timing measurement exists only to arm AP-P2-3; no surviving implementation consumes it (HYLLA.md:885–888). |
| AP-SEAL | seal | DEAD | Seals the abandoned mixed tree and explicitly names predecessor AP-M/AP-P/AP-T cuts; a new policy-only plan needs its own review, not this barrier (DL-316:12895–12900). |
| AP-T2 | plan | DEAD | Its 121-blocker/23-directory campaign is superseded by U1/U2; restoring that frozen population is not an MVP goal. HYLLA.md:885–888 distinguishes transient records from current product state. |
| AP-T2-C01 | audit | DEAD | U1 explicitly closes and excludes target cascade 01; no re-audit or ownership claim is permitted. |
| AP-T2-C03 | audit | DEAD | U1 explicitly closes and excludes target cascade 03. |
| AP-T2-C05 | audit | DEAD | U1 explicitly closes and excludes target cascade 05. |
| AP-T2-C07 | audit | DEAD | U1 explicitly closes and excludes target cascade 07. |
| AP-T2-C08 | audit | DEAD | U1 explicitly closes and excludes target cascade 08. |
| AP-T2-C09 | audit | DEAD | U1 explicitly closes and excludes target cascade 09. |
| AP-T2-C12 | audit | DEAD | U1 explicitly closes and excludes target cascade 12. |
| AP-T2-C14 | audit | DEAD | U1 explicitly closes and excludes target cascade 14, regardless of its extra historical guard. |
| AP-T2-C17 | audit | DEAD | U1 explicitly closes and excludes target cascade 17. |
| AP-T2-C18 | audit | DEAD | U1 explicitly closes and excludes target cascade 18. |
| AP-T2-C20 | audit | DEAD | U1 explicitly closes and excludes target cascade 20. |
| AP-T2-C23 | audit | DEAD | U1 explicitly closes and excludes target cascade 23. |
| AP-T2-C25 | audit | DEAD | U1 explicitly closes and excludes target cascade 25. |
| AP-T2-C26 | audit | DEAD | U1 explicitly closes and excludes target cascade 26. |
| AP-T2-C28 | audit | DEAD | U1 explicitly closes and excludes target cascade 28. |
| AP-T2-C29 | audit | DEAD | U1 explicitly closes and excludes target cascade 29. |
| AP-T2-C30 | audit | DEAD | U1 explicitly closes and excludes target cascade 30. |
| AP-T2-C31 | audit | DEAD | Retire the old terminal-unwedging campaign under U2, not the substantive findings: current JSON still has three failed blockers; current intent audit must decide surviving work first (HYLLA.md:885–888). |
| AP-T2-C32 | audit | DEAD | U2 replaces old tree-restoration triage; 14 failed blockers still feed RM-SEAL, so this is not a DONE claim or proof their findings vanished (HYLLA.md:885–888). |
| AP-T2-C33 | audit | DEAD | U2 replaces old tree-restoration triage; one failed blocker still feeds WS-SEAL. Preserve findings with any surviving need, rather than reopening this audit tree (HYLLA.md:885–888). |
| AP-T2-C34 | audit | DEAD | U2 replaces old tree-restoration triage; two failed blockers still feed CORS-SEAL. Current intent audit decides whether the target remains wanted (HYLLA.md:885–888). |
| AP-T2-C35 | audit | DEAD | U2 retires the old campaign; current JSON has no failed record blocking a nonterminal record. This does not assert cockpit acceptance is implemented (HYLLA.md:885–888). |
| AP-T2-C36 | audit | DEAD | U2 retires the old campaign; current JSON has no failed record blocking a nonterminal record. This does not assert corpus-binding acceptance is implemented (HYLLA.md:885–888). |
| AP-T2-RECON | audit | DEAD | Its required join over all 23 old reports includes the 17 excluded targets; U1/U2 invalidate the population, not merely its old count. |

The 31–36 counts above were independently derived from JSON by joining failed records to nonterminal holders' `blocked_by` arrays, exactly the old audit's population rule. They are blocker counts, **not finding counts**. In 31 the blockers are `ECR-62`, `ECR-63`, and `HS-6-build-qa-falsification`; their presence establishes that wholesale “already resolved” would be false. No substantive verdict on their underlying code is claimed here. Retiring these AP-T2 records does not authorize deleting evidence or calling a failed finding fixed. The current audits of those cascades must carry forward any substantive need they retain.

## Cascade 42: per-live-node verdicts

| Id | Kind | Verdict | Reason and evidence |
|---|---|---|---|
| CP | plan | DEAD | A new unified/graded Python tool surface is investment in the temporary replacement target, not an MVP product gap; HYLLA.md:885–888 and DL-288:11556–11564. |
| CP-A | plan | DEAD | Retire the dispatcher/catalog/wrapper consolidation goal; current `mint_spec.py:53` is still a create wrapper, not an upsert. Temporary-tooling basis: HYLLA.md:885–888. |
| CP-A1 | build | DEAD | `verify_anchors.py:25–38` and `fix_tree.py:34–56` still exist; deletion plus new coverage is unbuilt housekeeping of the temporary tooling (HYLLA.md:885–888), not DONE. |
| CP-A2 | build | DEAD | `planner_behind_seal.py:21–31` still owns its separate walk; folding it into the checker is retired tooling hardening (HYLLA.md:885–888), not a repeal of valid planning-order discipline. |
| CP-A3 | build | DONE | `subagent_gate.py:1171,1186` adds RENDERER to the pinned set; :1271–1287 preserves operand/options/path narrowing; tests :673–680 exercise renderer admission and planted-copy refusal. Commit `6e75234a1b3a5278f71134bd536bcd36a9277e9d`. |
| CP-A4 | build | DEAD | `mint_spec.py:53` still calls create; `mint.py:19` and `amend.py:17` remain. Retire the generalized spec upsert, rather than grow this temporary writer (HYLLA.md:885–888). |
| CP-A5 | build | DEAD | `recut.py:59` still writes directly. Moving it into node.py would harden temporary authoring machinery; retire that proposed operation under HYLLA.md:885–888, without calling its present write path sound. |
| CP-A6 | build | DEAD | No catalog test exists in the enumerated directory; runtime script-set catalog enforcement is further investment in the temporary surface (HYLLA.md:885–888). |
| CP-B | plan | DEAD | The universal mutation/guard-removal audit remains broader than the existing suites; do not build a mutation-testing program for the retired tooling goal (HYLLA.md:885–888; DL-288:11556). |
| CP-SEAL | seal | DEAD | No surviving CP implementation branch needs this quiescence/seal campaign; retire with its target tree. This does not repeal substantive review under DL-316:12895. |

CP-A3 is a static implementation finding, not a claimed fresh suite run. `git log -S 'RENDERER = ' -- .claude/hooks/subagent_gate.py` located the commit; its actual patch adds the pinned renderer and three test cases. HEAD's `brief.py:281–288` reads the record/note and writes the result to stdout. The generic gate comparison admits both anchored spellings and refuses the specified interior-path variants; the renderer is not a special loose matcher. The pre-existing uncommitted `brief.py` changes were not used as proof of what HEAD shipped.

## KEEP list, ranked by value to reaching dogfood

1. **Repair instructions used to dispatch the remaining MVP work.** `AP`, `AP-M2`, `AP-M2-1`, `AP-M2-3`, `AP-M2-4`, `AP-M2-5`, `AP-M2-6`. These are seven records describing overlapping parts of one useful result, not seven independent MVP features. Proposed destination: a new small **dispatch-policy-conformance** cascade. Reconcile primary/fallback planner routing, phase-specific independent QA and current builders; retain one policy home and turn other sites into pointers. Remove guards freezing superseded roles and old row counts. Authority: DL-306:12422, DL-317:12932–12947, DL-318:12956–12964.
2. **Make the primary-planner invocation reviewable from durable evidence.** `AP-M2-P`, ordered before the example portion of `AP-M2-4`. Recover the already-observed 09-10 capture first; if it cannot be recovered, perform one bounded probe and retain the invocation, completion/exit and nonempty returned message. Do not reopen model availability as an unsettled design choice. Same proposed destination; DL-306:12433–12448 and DL-317:12929–12930.
3. **Make historical policy supersession navigable.** `AP-M2-2`. Add markers linking old planning/floor claims through the applicable newer decisions; preserve append-only historical text. Same proposed destination; DL-306:12422, DL-317:12932 and DL-318:12956. This reduces rediscovery but ranks below repairing instructions agents actually execute.

Nine KEEP records survive, including the two parent plans. They should be consolidated, not dispatched verbatim. No product feature is newly assigned by this report.

## ESCALATE list

None. No unsettled design fork was found. The policy rulings and the developer's closure/replacement instructions settle the relevant choices.

## Process and limits

- **Eight graphify calls**, all against the existing `graphify-out/graph.json`: five `query` calls for cascade/model/gate tooling, terminal blockers, checker/mint/seal utilities, renderer exemptions, and record writers; three `explain` calls for `cascade_records_guard.py`, `mint_spec.py`, and `node.py`. Calls preceded the corresponding source reads. Broad query output was truncated, so named explanations and real source bytes supplied the implementation evidence; absence was never inferred from truncated graph output.
- Graphify reported 21,473 graph nodes and a skill/package skew, 0.9.54 versus 0.9.55. No rebuild, installation, reflection write, or saved query was attempted under the one-file-write constraint.
- All 50 assigned live work records were reachable. No QA twin received a verdict; none of the nine superseded work records did. `CP-C` is failed and excluded. Cascades 00–30 were not opened or re-audited; U1 supplies their disposition, not an inferred code result.
- No cargo, node.py invocation, test suite, listening socket, git mutation or external message was used. Static evidence supports the one DONE result; no fresh test success or executed falsifier is claimed. JSON counts used `jq`, so no helper script was created.
- HEAD was recorded above and remained unchanged. `.claude/skills/cascade/brief.py` and `docs/HANDOFF.md` already had uncommitted changes. During the audit, other work also changed cascade `SKILL.md`, `CASCADE_METHODOLOGY.md`, and added unrelated evidence. Those changes were left untouched. The new cross-cascade-overlap instructions shift the methodology policy sentence from HEAD line 1170 to working-tree line 1195, and the skill's QA section from 154 to 157; they do not fix the policy discrepancies reported here. HEAD bytes were read separately where relevant to DONE. This report is the only file this auditor created or modified, using `apply_patch`.
- **Instruction check: ABSENT.** No instruction telling this auditor to prefer shell reads and heredoc writes over dedicated tools was received. No heredoc write was used; any such write instruction would have been refused under the user's explicit constraint.
