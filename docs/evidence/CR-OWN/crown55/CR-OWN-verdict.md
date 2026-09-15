VERDICT: REFUTED · CR-OWN · 3 BLOCKING, 3 MAJOR, 2 MINOR
Research done; acceptance[0] NOT met in this run: disposition table not written to CR-SEAL (dispatch orchestrator note: "Create no nodes and edit no other record"; standing rule: "WRITE NOTHING ELSE under docs/: only your own node's outcome"). Conflicts with record objective "through node.py on this node and CR-SEAL". Ownership forks below need developer/orchestrator rulings; not decidable by research.
HEAD fde3560958cbe5e52a340c18b47349855a9aca6c · checked 2026-09-15T00:04:15Z (date -u) · graphify calls: 3 (query "link_corpus concept analogy link handler slug endpoint"; explain run_link_corpus; path run_link_corpus link_corpus -> "No directed path found"). One earlier explain invocation did not run (zsh ate `echo ====`), not counted.
Shell-over-built-ins directive: dispatch text said "You have NO Read/Edit/Write tool" — false in this session; Read/Write used for file reads and scratch writes per system file-tool rule. No repo writes. Two Bash calls refused by rundir_gate (redirect `>` to scratch; `2>/dev/null`) — rerun without redirect.

## 1. LIVE SET (review claim, not recognizer property)
Source: docs/HANDOFF.md:265-290 §3 "What is actively being built" + docs/HANDOFF.md:74 "Cascades 31-43 are held by the developer except 37, 38, 39 and 41, which are in triage"; HC-SEAL-v3 comment: "orchestrator-confirmed LIVE SET: 44, 45, 46, 47, 48, 50, 51 (cascades 31-43 are developer-held, 49 is retired)"; HANDOFF:285-287 new 2026-09-14: 52,53,54,55,56.
Declared live list (20): 37 38 39 41 44 45 46 47 48 50 51 52 53 54 55 56 57 58 59 60.
- 57-60 NOT in HANDOFF §3 map; included on record evidence only (created 2026-09-14, non-terminal nodes, last comment ts 2026-09-14T23:03..23:59). MINOR: HANDOFF §3 omits 57-60.
- Excluded: 00-30 all-terminal (scratch survey: every node complete/failed); 31-36,40,42,43 developer-held (HANDOFF:74,290); 49 retired (HC-SEAL-v3; HANDOFF:284 "replaces the retired cascade 49").

## 2. VALIDATION PLAN — verbatim
Command (fully expanded):
python3 -B /Users/evanschultz/Developer/hylla/hylla/main/.claude/skills/cascade/cross_cascade.py /Users/evanschultz/Developer/hylla/hylla/main/docs/cascades 37-2026-09-07-prompt-groups 38-2026-09-08-dogfood-assembly 39-2026-09-08-harness-declaration 41-2026-09-08-gdd-isolation 44-2026-09-08-hardcode-conformance 45-2026-09-08-workflow-autonomy 46-2026-09-09-harness-generation 47-2026-09-10-summary-fidelity 48-2026-09-10-composite-key 50-2026-09-11-chunk-embed 51-2026-09-14-pin-bumps 52-2026-09-14-lsp-ingest 53-2026-09-14-node-ids 54-2026-09-14-community-detection 55-2026-09-14-concept-refine 56-2026-09-14-search-and-ruled-defects 57-2026-09-14-refutation-propagation 58-2026-09-14-kanban-live-mcp 59-2026-09-14-set-traversal 60-2026-09-14-finalize-recovery
Output (summary lines): "cascades in scope (20): ..." · "CROSS-CASCADE: 2693 unordered same-file pair(s)" · "WITHIN-CASCADE: 2 unordered same-file pair(s)" · "RESULT: RED" · exit 1.
55-involving rows: 0. `rg -c "\[55-2026-09-14-concept-refine\]"` over output -> no match (exit 1).
Positive control on same output (`rg -o "\[NN-2026...\]" | uniq -c`): 37=821, 38=340, 39=258, 41=43, 44=1454, 45=1408, 46=166, 47=116, 48=143, 50=585, 51=52, 56=4; sum 5390 = 2 x (2693+2) -> matcher sees every row; 55 absent is a real zero.
Cause: cascade 55 has NO kind=build record (`rg -l '"kind": "build"' docs/cascades/55-*` exit 1; 13 files: CR, CR-v2, CR-OWN, CR-SEAL + 9 QA). Recognizer only reads `kind == "build"` and status in {pending,in_progress} (cross_cascade.py:20,88).
DISPOSITION COUNT (literal recognizer): 0 pairs -> 0 dispositions owed. Per acceptance[2] this is NOT merge-safety evidence.
Behavior-test selection count: N/A (record).

Recognizer falsifier (scratch only, /private/tmp/.../scratchpad/crown55/fx, via Write tool):
- a/X1 build pending paths [crates/hylla-concept/src/handlers/link.rs]; b/Y1 build pending paths [crates/hylla-mcp/src/tools/concepts.rs] -> `cross_cascade.py <fx> a b` "CROSS-CASCADE: 0" "RESULT: GREEN" exit 0.
- mutate b/Y1 paths to link.rs -> "CROSS-CASCADE: 1 unordered same-file pair(s) / crates/hylla-concept/src/handlers/link.rs / X1 [a] vs Y1 [b]" "RESULT: RED" exit 1.
- c/Z1 status=blocked same path -> `a c` "RESULT: GREEN" exit 0 (held excluded, cross_cascade.py:16-21 confirmed).
- Y1 restored to concepts.rs; re-run `a b` -> "RESULT: GREEN". No repo mutation; `git status --short` shows only pre-existing M hylla-cli/tests/hg_orch_only_predeser.rs, hylla-mcp/src/lib.rs, hylla-mcp/src/registry.rs and ?? admin_* files (not mine).
Discharges unknowns[1] of CR-OWN (falsifier pair now executed).

## 3. HELD / SEMANTIC OWNERSHIP (review claims; scratch owners.py over non-terminal records in live set, path substring match)
Anchors re-derived: crates/hylla-concept/src/handlers/link.rs:105 "pub async fn link_corpus(" ; crates/hylla-mcp/src/tools/concepts.rs:801 "async fn run_link_corpus(" — both match. Slug rebuild still live: link.rs:216-222 "concept_node_id(&ConceptSlug::from_raw(a.clone()))". graphify explain: run_link_corpus called by ".hylla_link_corpus_tool() [calls] concepts.rs:L648". `rg -l link_corpus --type rust crates`: guard.rs, handlers/link.rs, mcp registry.rs, mcp lib.rs, concept lib.rs, analogy/verdict.rs, handlers_libsql.rs, concepts.rs, model edge.rs — NO hylla-cli file.

E8 surface (link.rs, concepts.rs, analogy/*):
- 37 PG-H2a pending build: paths link.rs, handlers_libsql.rs, concepts.rs; objective "Pass PG-H2w's validated group into link_corpus as a required parameter". PG-H5 pending: link.rs, prefilter.rs, analogy_llm.rs, concepts.rs; "Add a required caller-supplied EmbedInput template parameter to embed_and_rank and thread it through link_corpus". Also PG-H2b/H2w/H5s/H6/H6a/H6r concepts.rs; PG-H3/H3d/H4 analogy/agent.rs; PG-B7, PG-H7 verdict.rs. PG root status in_progress, in triage (HANDOFF:288).
- 46 HG-X2 pending: verdict.rs, concept lib.rs, analogy_llm.rs; HG-J2 pending: concepts.rs.
- 47 SF-F1 pending build + SF-F-v2 plan: concepts.rs, handlers_libsql.rs, extract_ready_libsql.rs.
E7b surface (refine.rs, sense.rs, mint.rs, submit.rs):
- 50 CE-M-STATE-NODE-MIGRATION pending plan: refine.rs, sense.rs, mint.rs, extract_ready.rs, concepts.rs, hylla-cli ingest.rs. CE-V / CE-V-CONCEPT / CE-V-CONCEPT-SCOPE plans: mint.rs, submit.rs, handlers_libsql.rs.
- 56 SD-v2 (pending plan) intended-but-UNCREATED SD-CAS: paths incl. crates/hylla-concept/src/handlers/submit.rs, handlers_libsql.rs, crates/hylla-mcp/src/tools/concepts.rs; ref "crates/hylla-storage/src/error.rs:446" anchor "CasDrift {"; SD-v2 unknowns: "node.py create refused the SD-TIME, SD-CAS and SD-SKIP kind=plan children". Not visible to recognizer (uncreated). SD-NAV path is crates/hylla-mcp/src/tools/link.rs (graph navigation) — distinct file from concept handlers/link.rs; not an overlap.
E7c surface (hylla-mcp/src/registry.rs, Wm inventory):
- 46 HG3-ADMIN in_progress build registry.rs; working tree has uncommitted M crates/hylla-mcp/src/registry.rs + lib.rs (concurrent actor). HG3-PARITY pending, HG3-v2 plan.
- 37 PG-D2/D3/D3b/D4/D4b/D5/D5b pending builds + PG-D-v3 plan; 50 CE-D-MCP-AUTH, CE-D-MCP-GLOBAL, CE-M-GENERATED-DOC pending builds.
Held (status=blocked) touching these surfaces: 37 PG-F9, PG-G6, PG-G7 (hylla-cli ingest.rs). None on concept/registry files.

E4C-1 / Q4:
- docs/MVP_EXECUTION_PLAN.md:26 "E4C-1,IN_PROGRESS,..." ; :40 "Q4,PENDING,\"CLI feature matrix + slim-sidecar rebaseline\"" ; :52 E8 "serialize behind E4C-1/Q4 on hylla-cli/src/cmd/ingest.rs" ; :130 "Known integration fences are E4C-1/Q4/E8 (`hylla-cli/src/cmd/ingest.rs` + CLI/Cargo) and E7c/EM2B (MCP registry)". Overlay dated "2026-07-27" (:14).
- Landed: d9a007c7 2026-07-25 "feat(config): add typed provider authority"; 5c0bef94 2026-07-27 "feat(cli): bootstrap vector width before schema"; 1c0897e6 2026-07-27 "docs(mvp): publish E4C-1B0 checkpoint". E7b: de8b7327 2026-07-25 "feat(storage): guard concept mutation CAS"; d6d178e9 2026-07-25 "feat(concept): guard submit memberships with CAS"; f4431612 2026-07-25 "feat(concept): refine exact senses".
- `git log -i -E --grep='multi-scope|E7b-2|ConceptMutation|E4C-1B1|E4C-1B2|feature matrix|slim sidecar'` -> 0 commits; `--grep='\bQ4\b'` 0; `--grep=EM2B` 0 (message recognizer only).
- Live cascade records: `rg -e E4C -e '\bQ4\b' -e 'feature matrix' -e 'slim.sidecar' -e EM2B` hits only 38/39/45/47 files; inspected: QA question labels ("## Q4 — ISOLATION CORRECTION", "answers your brief Q4") and fixture name FE3B_E4C0_FIXTURE.json. No unit owner.
- hylla-cli/src/cmd/ingest.rs current claimants (non-terminal): 37 PG-F5 (pending), PG-F9/G6/G7 (blocked); 38 DG-4 (pending), DG-3-v2 (plan); 44 HC-R2-6 (pending); 50 CE-D-WIRE, CE-M-CLI-EXECUTION, CE-M-CLI-HELP (pending) + plans; 52 LI-SURFACES (plan); 60 FR3-v2 (plan). Last commit on file 7dcaa142 2026-09-09.

## FINDINGS
B1 BLOCKING (acceptance[0]) — Disposition table not recorded on CR-SEAL. Literal count is 0, but writing CR-SEAL is outside this dispatch's authority (orchestrator note). Owner: orchestrator — either authorize a CR-SEAL comment via node.py or amend acceptance[0]. Paste-ready CR-SEAL text: "CR-OWN literal scan 2026-09-15T00:04:15Z @ fde35609, live list (20) 37 38 39 41 44 45 46 47 48 50 51 52 53 54 55 56 57 58 59 60: 55-involving pairs = 0 (55 has no kind=build records); dispositions = 0. NOT merge-safety evidence; re-run after CR-v2 leaves exist."
B2 BLOCKING (E4C-1/Q4) — UNOWNED. MVP plan rows E4C-1 IN_PROGRESS / Q4 PENDING have no live cascade owner and no matching commit since 2026-07-27. The fence file hylla-cli/src/cmd/ingest.rs is claimed by 37/38/44/50/52/60 instead. link_corpus has no hylla-cli caller today, so the fence binds only an E8 standing-trigger leaf that lands in ingest.rs. Needs developer ruling: re-home E4C-1B1*/B2/Q4 to a live cascade, or retire the MVP-plan rows. Until then E8's trigger leaf must not dispatch into ingest.rs. Not decided here.
B3 BLOCKING (37/55) — link_corpus signature is contended. 37 PG-H2a (group param) and PG-H5 (EmbedInput template) both change link_corpus/run_link_corpus. E8 converts the same seam to exact-ID. Both are pending builds today, but 55 has no leaf, so the recognizer cannot see the pair. Genuine FORK for developer: (a) MERGE ORDER, 37 H-segment before 55 E8, with E8 re-deriving anchors; (b) FOLD PG-H2a/H5 into E8's link conversion; (c) CEDED SEAM, 37 cedes link_corpus to 55. 37 is in triage and outside the recorded 46->44->45->48 chain, so no order decides it.
M1 MAJOR (56/55) — typed CAS drift. SD-CAS (uncreated) plans to split StorageError::CasDrift causes across concept submit.rs and mcp concepts.rs. E7b acceptance requires "typed drift/failure" from the refine transaction. Recommended CEDED SEAM (SD-CAS owns the CasDrift cause enum, E7b consumes it; E7b-2B storage leaf ordered after SD-CAS lands) — FORK, ruling owed. Recognizer blind (uncreated leaf).
M2 MAJOR (50/55, 46/55, 47/55) — additional semantic overlaps not in the objective. 50 CE-M-STATE-NODE-MIGRATION and CE-V-CONCEPT touch refine.rs/sense.rs/mint.rs/submit.rs (E7b). 46 HG-X2/HG-J2 touch verdict.rs/concepts.rs (E8 harness verdict, provider route). 47 SF-F1 touches concepts.rs. Suggested: MERGE ORDER 55 after 46 (46 first in recorded order; E8 "declared provider authority" should consume 46's harness route — candidate CEDED SEAM to 46) and after 44 transitively for 47/50. 55's slot in the merge order is unrecorded. Preserves 46 -> 44 -> 45 -> 48; proposes no change to it.
M3 MAJOR (E7c/registry) — hylla-mcp/src/registry.rs is under active uncommitted edit (46 HG3-ADMIN in_progress, git status M). It is also claimed by 37 PG-D* and 50 CE-D-MCP-*. E7c Wm-inventory leaves must re-derive after 46 merges. The EM2B co-fence has no owner (0 records, 0 commits).
m1 MINOR — HANDOFF §3 omits cascades 57-60. Live-set completeness for them rests on record activity only.
m2 MINOR — The recognizer is blind to held records, uncreated leaves, and directory/semantic overlap. Executed falsifier confirms held-exclusion. Re-run is mandatory after CR-v2 decomposition (acceptance[2]).
No implementation, QA or status change made. No node created.

## SELF-AUDIT
| claim | backing call |
|---|---|
| CR-OWN/CR-SEAL/CR-v2 contracts | node.py show x3 |
| cross_cascade LIVE/HELD/build-only | Read cross_cascade.py |
| per-cascade statuses, 55 no builds | survey.py run; rg -l kind build 55 |
| live-set sources | Read HANDOFF 70-89, 255-294; rg HC-SEAL-v3 line 67 |
| 2693/2/RED, 0 rows, control counts | cross_cascade runs x3 |
| falsifier GREEN/RED/held/restore | cross_cascade on fx x4 + Write x4 |
| semantic owners by path | owners.py run; node.py show PG-H5, PG-H2a, CE-M-STATE-NODE-MIGRATION, PG, SD-NAV/RANK/CLI, SD-v2 |
| SD-CAS uncreated + paths | rg SD-v2.json; node.py show SD-v2 unknowns |
| anchors, slug rebuild, no CLI caller | rg anchors/slug/link_corpus; graphify explain/path |
| MVP plan E4C-1/Q4/E8 text | rg E4C/Q4; Read MVP_EXECUTION_PLAN 14-55, 118-133 |
| commits & dates | git log -1 x5; git log greps |
| E4C/Q4 not owned in live records | per-dir rg loop; rg -o context 38/39/45/47 |
| ingest.rs last commit | git log -- ingest.rs |
| working-tree registry edits | git status --short |
Unbacked claims: none retained.
