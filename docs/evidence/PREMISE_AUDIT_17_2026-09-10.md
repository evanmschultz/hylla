# Premise audit — 17-2026-08-28-mv-defects

Author: premise-audit. Date: 2026-09-10.

Scope: 56 live nodes examined, 0 unreachable; 28 ESCALATE, 26 KEEP, 2 STALE. Live means status is neither complete nor failed. Terminal-node premises were not audited. A terminal target's status was consulted only to understand a live QA node's duty. These are audit judgments, not status changes, outcomes, approvals, or discharges.

Authority: docs/MVP_DECISIONS_LOG.md, resolved by DL number, then HYLLA.md for execution (a narrower summary does not repeal a ruling), SPEC.md for normative detail, docs/CASCADE_METHODOLOGY.md for process, docs/HANDOFF.md §0-START for current state. No archive document was cited as current state. A cascade's own claim was never treated as ratification.

Snapshot and method: first recorded code HEAD 543b930a279d6dfb0db23a6189451b4b801b7e3d; this was a concurrently changing workspace, not a frozen checkout. Read each live node's objective, acceptance, comments and validation contract, relevant source bytes, manifests/lockfile, and targeted git log -S history. Existing edits were left alone, including settled-summary.spec.ts; node.py/node_test.py changed concurrently, and the inspected node.py diff affected supersede, not comment. No cargo, listener, test mutation, checker run, git mutation, status/outcome write or repair was performed. Read-only findings about unexecuted tests are not test-pass claims.

All requested recent rulings were reread: DL-193, 196, 197, 241, 242, 250, 258, 300, 305, 311, 312, 316, 317, 318. No live node in this cascade mandates an ingest trust gate, prose dependency pin ledger, code-only GDD restriction, or new compiled event/kanban/MAST variant. DL-300 orders ChatModel removal; current ChatModel bytes are not evidence of continuing authorization. Its explicit embedder exception matters to MD-12/13. DL-258 preserves code and Markdown as first-class development inputs; no code-only narrowing was accepted.

Model-policy check: DL-317/318 plus HYLLA.md's current phase rows govern later dispatch. Planning uses astra with the declared fallback and family-sensitive plan falsification; builders use sol at risk-scaled effort; where sol built, build falsification goes to opus. These live nodes do not pin a model field. No agents were dispatched here. Historical family/effort language is not fresh authorization; QA remains read-only under DL-291 and grades builder mutation evidence instead of reenacting it.

Graphify: read the existing graph/report as navigation only, then verified authoritative files and code bytes. The graph report names bafb6032 and reports 0 input/0 output extraction tokens; that is the report's historical extraction cost, not this audit's model usage. No graph regeneration or persisted query output was written.

Shell-I/O instruction: no active instruction preferring shell reads AND heredoc writes over dedicated tools was received. Historical node comments say earlier agents received/refused such an attachment; those are history, not an attachment to this session. No such preference was followed. Reads used the user's explicitly authorized sed/head/rg forms; the evidence file was authored with apply_patch, and node comments only through absolute-path node.py.

| Node id | Verdict | One-line reason |
|---|---|---|
| MD | ESCALATE | Root combines settled work with unratified feature isolation and credential policy; DL-196/197, DL-241/242, DL-292. |
| MD-2 | ESCALATE | rmcp preserves error.message; client display behavior is unproven, so changing channels is not yet justified (DL-305; no channel-change DL). |
| MD-2-build-qa-falsification | ESCALATE | rmcp preserves error.message; client display behavior is unproven, so changing channels is not yet justified (DL-305; no channel-change DL). |
| MD-2-build-qa-proof | ESCALATE | rmcp preserves error.message; client display behavior is unproven, so changing channels is not yet justified (DL-305; no channel-change DL). |
| MD-2a | ESCALATE | rmcp preserves error.message; client display behavior is unproven, so changing channels is not yet justified (DL-305; no channel-change DL). |
| MD-3 | ESCALATE | Refusal already exists, but its refusal-over-support choice rests on repealed size caps (DL-241/242; e87af3be). |
| MD-4 | ESCALATE | No DL authorizes absolute external-consumer test-feature exclusion; DL-113/190 permit test substrates. |
| MD-9-build-qa-proof | KEEP | Independent residue verification remains owed; named-column libsql probes exist (DL-213, DL-192). |
| MD-9c-build-qa-falsification | ESCALATE | Live lenses grade failed targets and superseded producer/probe contracts (DL-292/303; DL-213). |
| MD-10 | KEEP | The weak docs floor still exists; equality against the live registry remains coherent (DL-203, DL-242, DL-213). |
| MD-10-build-qa-falsification | KEEP | The weak docs floor still exists; equality against the live registry remains coherent (DL-203, DL-242, DL-213). |
| MD-10-build-qa-proof | KEEP | The weak docs floor still exists; equality against the live registry remains coherent (DL-203, DL-242, DL-213). |
| MD-11 | ESCALATE | Scan shipped in 30d3f4f1, but acceptance demands broader coverage and deletion detection than it provides (DL-203/242). |
| MD-11-build-qa-falsification | ESCALATE | Scan shipped in 30d3f4f1, but acceptance demands broader coverage and deletion detection than it provides (DL-203/242). |
| MD-11-build-qa-proof | ESCALATE | Scan shipped in 30d3f4f1, but acceptance demands broader coverage and deletion detection than it provides (DL-203/242). |
| MD-12 | KEEP | Production-constructor embedding proof is still missing; injected state bypasses it (DL-113/190/192; DL-294 retains ingest UI). |
| MD-12-build-qa-falsification | KEEP | Production-constructor embedding proof is still missing; injected state bypasses it (DL-113/190/192; DL-294 retains ingest UI). |
| MD-12-build-qa-proof | KEEP | Production-constructor embedding proof is still missing; injected state bypasses it (DL-113/190/192; DL-294 retains ingest UI). |
| MD-13 | ESCALATE | Fixture lifecycle defect is real, but scope preserves chat consumers ordered removed by DL-300 (DL-190/241). |
| MD-15 | KEEP | Retained ergonomics measurement remains wanted telemetry, not a numerical veto (DL-203/241/316; HYLLA §5). |
| MD-17 | ESCALATE | Compiled credential-name caps are not ratified by names-only storage; DL-164 versus DL-196/197 needs a ruling. |
| MD-17-build-qa-falsification | ESCALATE | Compiled credential-name caps are not ratified by names-only storage; DL-164 versus DL-196/197 needs a ruling. |
| MD-17-build-qa-proof | ESCALATE | Compiled credential-name caps are not ratified by names-only storage; DL-164 versus DL-196/197 needs a ruling. |
| MD-21 | ESCALATE | Emitter/import shipped in 3269db8f; remaining e2e evidence is explicitly unresolved (DL-315/318). |
| MD-21-build-qa-falsification | ESCALATE | Emitter/import shipped in 3269db8f; remaining e2e evidence is explicitly unresolved (DL-315/318). |
| MD-27c-build-qa-falsification | ESCALATE | Live lenses grade failed targets and superseded producer/probe contracts (DL-292/303; DL-213). |
| MD-27c-build-qa-proof | ESCALATE | Live lenses grade failed targets and superseded producer/probe contracts (DL-292/303; DL-213). |
| MD-27p5 | STALE | Both escape tests and partial-invisibility disclosure shipped in e045f336 (2026-09-08). |
| MD-27p5-build-qa-falsification | ESCALATE | Lenses still demand superseded marker-side prose, not the final two-arm contract (DL-242/291; e045f336). |
| MD-27p5-build-qa-proof | ESCALATE | Lenses still demand superseded marker-side prose, not the final two-arm contract (DL-242/291; e045f336). |
| MD-27u | ESCALATE | 5ff5e05c killed the proposed mapper change; the promised target-arm wire test remains a separate unresolved duty (DL-242). |
| MD-27y | ESCALATE | Proposed producer export crosses a nonexistent production dependency and retains string matching (DL-242; HYLLA §8). |
| MD-29-build-qa-falsification | KEEP | Independent review of the real mixed-scope counterexample remains owed (DL-213/203; 16be6d89). |
| MD-29-build-qa-proof | KEEP | Independent review of the real mixed-scope counterexample remains owed (DL-213/203; 16be6d89). |
| MD-30-build-qa-falsification | KEEP | Label/reopened-connection QA remains unperformed; implementation exists in 16be6d89 (DL-213/242). |
| MD-30-build-qa-proof | KEEP | Label/reopened-connection QA remains unperformed; implementation exists in 16be6d89 (DL-213/242). |
| MD-31-build-qa-falsification | KEEP | Label/reopened-connection QA remains unperformed; implementation exists in 16be6d89 (DL-213/242). |
| MD-31-build-qa-proof | KEEP | Label/reopened-connection QA remains unperformed; implementation exists in 16be6d89 (DL-213/242). |
| MD-33-build-qa-falsification | KEEP | Credential-rendering QA is still owed; fixes exist without settling accepted-name policy (DL-164/213/291). |
| MD-33-build-qa-proof | KEEP | Credential-rendering QA is still owed; fixes exist without settling accepted-name policy (DL-164/213/291). |
| MD-35-build-qa-falsification | KEEP | Credential-rendering QA is still owed; fixes exist without settling accepted-name policy (DL-164/213/291). |
| MD-35-build-qa-proof | KEEP | Credential-rendering QA is still owed; fixes exist without settling accepted-name policy (DL-164/213/291). |
| MD-36 | STALE | Command-parse and adapter-rendering locks already shipped in d7d2b74e (2026-09-09). |
| MD-36-build-qa-falsification | KEEP | Independent review of shipped remedy locks remains owed (DL-213/291; d7d2b74e). |
| MD-36-build-qa-proof | KEEP | Independent review of shipped remedy locks remains owed (DL-213/291; d7d2b74e). |
| MD-37-build-qa-falsification | KEEP | Credential-rendering QA is still owed; fixes exist without settling accepted-name policy (DL-164/213/291). |
| MD-37-build-qa-proof | KEEP | Credential-rendering QA is still owed; fixes exist without settling accepted-name policy (DL-164/213/291). |
| MD-38-build-qa-falsification-r2 | ESCALATE | Compiled credential-name caps are not ratified by names-only storage; DL-164 versus DL-196/197 needs a ruling. |
| MD-39-build-qa-proof | ESCALATE | Strictly below every live hit exceeds declared ranking semantics; zero/tie boundary is unsettled (DL-257/196/197). |
| MD-40-build-qa-falsification | KEEP | Graph interaction and picker QA remain valid after the terminal ruling (DL-294/213; db18e861). |
| MD-40-build-qa-proof | KEEP | Graph interaction and picker QA remain valid after the terminal ruling (DL-294/213; db18e861). |
| MD-41-build-qa-proof | KEEP | Graph interaction and picker QA remain valid after the terminal ruling (DL-294/213; db18e861). |
| MD-42-build-qa-proof | ESCALATE | The old scan was replaced; an immutable 10%-margin veto has no supporting ruling (DL-111/316; f4af1127). |
| MD-plan-qa-falsification-r4 | ESCALATE | Root combines settled work with unratified feature isolation and credential policy; DL-196/197, DL-241/242, DL-292. |
| MD-plan-qa-falsification-r5 | ESCALATE | Root combines settled work with unratified feature isolation and credential policy; DL-196/197, DL-241/242, DL-292. |
| MD-VEC-build-qa-falsification | KEEP | Typed caller/wire refusal QA remains owed; e0b8ff97 built it (DL-213; DL-312 does not close input-error types). |

## ESCALATE list — priority order

1. Credential-name policy — MD-17, its two QA twins, and MD-38-build-qa-falsification-r2: DL-164's names-only rule does not authorize the compiled 64/16 classifier. Decide the declarative policy or explicit grammar boundary; no local heuristic strengthening.
2. Retry semantics and clobber ownership — MD and MD-27u: choose the machine-readable remedy/retry contract; generic retryable plus prose is still the root's explicit unresolved fork. MD-27u's original mapper was made unnecessary by 5ff5e05c, but its target-arm wire observer is not settled.
3. Error classification seam — MD-27y: ingest only dev-depends on the proposed producer crate, and a shared string still leaves production string matching. Planner/developer must choose the typed port design or explicitly authorize a different seam.
4. Actual caller visibility — MD-2, MD-2a and both MD-2 QA twins: identify the client whose rendering matters. The resolved rmcp implementation preserves the message, while client UI presentation is not proven. A channel change has no established defect premise yet.
5. Test-feature product scope — MD-4 and MD: decide accidental shipping exclusion versus impossible-to-enable-for-any-consumer exclusion. No DL found authorizes the latter, and the required compile experiment was outside this audit's permissions.
6. Vector filter product choice — MD-3: decide refusal versus support without the repealed file cap. Typed refusals are already built; a test-input error enum is not automatically a DL-312 workflow-taxonomy violation.
7. Surviving fixture scope — MD-13: retain the valid lifecycle goal but decide its boundary against DL-300's ordered chat removal. Do not require obsolete chat consumers to survive just because they are in the old ripple list.
8. Ranking policy boundary — MD-39-build-qa-proof: decide whether zero/tied live scores need strict precedence over retracted hits. The current gated formula and DL-257 do not establish the acceptance's universal strict ordering.
9. Prose scan contract — MD-11 and both QA twins: decide bounded line-leading-comment membership versus universal coverage/deletion detection. 30d3f4f1 shipped the former; blindly expanding it would implement an unstated completeness policy.
10. Outstanding integration evidence — MD-21 and its live falsification: reconcile the already-built emitter and the pre-existing readiness-ledger edit; obtain the quiet-tree e2e observation already owed by the record. No further emitter construction is justified.
11. Review purpose and recovery — MD-plan-qa-falsification-r4/r5, MD-27p5's two QA twins, MD-27c's two QA twins, MD-9c-build-qa-falsification: the orchestrator must identify the authorized current lens duty after old rounds/contracts/failed targets. Where final scope is settled this is a disposition decision, not a request to re-ratify DL-291 or change record fields for a checker.
12. Performance boundary — MD-42-build-qa-proof: define what reliability failure is substantive and whether the 10% margin is telemetry or a specifically justified bound. DL-111 does not make the old timing number immutable.

## Per-node answers

Grouped only where the listed live nodes share the same substantive question. Each listed id receives the stated answers to all three audit questions. KEEP for a QA node means the independent review itself is unperformed in that live record; implementation already existing does not discharge that review. A copied builder mutation recipe is interpreted under DL-291, not as a new authorization for QA to write.

### MD, MD-plan-qa-falsification-r4, MD-plan-qa-falsification-r5 — ESCALATE

1. **Premise ratified?** DL-113 supports real backend evidence and faithful doubles; DL-203 supports truthful documentation. No DL found authorizes this root's stronger claim that any external consumer must be unable to compile a test helper, or its chosen secret-name classifier. The root is not authority for those requirements.

2. **Already moot in code?** Current code already has typed vector refusals (search.rs:275, 463), secret validation (harness.rs:635), and shell-remedy locks (cmd/mod.rs:497). The root also preserves an explicit developer fork: retryable versus retryable-after-promotion versus a typed remedy field. enrich.rs:418-426 still emits retryable with prose, so that fork remains substantive.

3. **Acceptance coherent?** Do not re-run the old root contract wholesale. Its fourth/fifth plan-falsification records also require a DL-292 root-cause-audit disposition before another round; no evidence in these live records settles that. DL-317 requires routing by actual planner family. Human ruling: settle the root's intended remaining scope and the machine-readable retry semantics, then have the planner reconcile its contracts.

### MD-2, MD-2a, MD-2-build-qa-proof, MD-2-build-qa-falsification — ESCALATE

1. **Premise ratified?** No DL found mandates converting this ingest error to CallToolResult. DL-305 makes the lockfile authoritative: Cargo.lock:4319 resolves rmcp 2.1.0.

2. **Already moot in code?** ingest.rs:125-158 retains the remedy in invalid_params(message, None). In the resolved registry source rmcp-2.1.0, service.rs:1186-1197 sends JsonRpcMessage::error; model.rs:529-539 carries ErrorData.message; service.rs:1254-1262 delivers ServiceError::McpError(error). CallToolResult::error at model.rs:3047-3053 instead carries content and is_error: Some(true). Thus wire delivery is present. Its model.rs:3014-3019 prose asserts that clients typically render protocol errors opaquely; that is not a measurement of this project's intended client.

3. **Acceptance coherent?** The research/build contract conflates client receipt with operator presentation, then requires an alternative error shape conditionally. Human ruling: name the client and whether remedy visibility there is the requirement; obtain that client's observation before authorizing a channel change. The QA twins inherit the same unresolved premise. No transport test or UI run was executed here.

### MD-3 — ESCALATE

1. **Premise ratified?** No DL found selects refusal over implementing the four filters. NO SILENT CAPS supports an honest limitation, not this particular product choice. DL-241/242 explicitly repeal the file/symbol veto used in the objective and ruling comment.

2. **Already moot in code?** git log -S VectorRefusal -- crates/hylla-mcp/src/tools/search.rs finds e87af3be (2026-08-29); the macro now declares seven refusals at :300, the pre-read guard at :463 returns them, and typed caller/wire locks exist at :1106/:1123 (e0b8ff97, 2026-09-02). This is not unbuilt enum work.

3. **Acceptance coherent?** The node still describes an exhaustive match as enumeration while a later comment correctly retracts that claim and code uses a macro. DL-312 concerns workflow events, columns and MAST; it does not by itself forbid every typed input error. Human ruling: keep the product's refusal policy or implement filter support on substantive grounds, then reconcile the old plan. Neither a cap-based choice nor shipped bytes ratifies user intent.

### MD-4 — ESCALATE

1. **Premise ratified?** DL-113 permits faithful doubles and protocol fixtures and disallows substituting them for semantic acceptance. DL-190 puts the shared substrate in hylla-test-support. Neither requires the root's absolute external-consumer uncompileability claim.

2. **Already moot in code?** hylla-ingest/Cargo.toml:43-55 publicly declares test-doubles and enables it through dev-dependencies; lib.rs:34-35 exposes testing behind that feature. hylla-llm/bounded.rs:43 and hylla-fe-api/lib.rs:43 carry the same feature route. The required external-consumer compile probe was not run because cargo is forbidden for this audit.

3. **Acceptance coherent?** Human ruling: distinguish preventing accidental inclusion in Hylla's shipped artifacts from prohibiting any downstream's explicit feature selection. The latter is larger scope than the cited rules. Preserve supported test consumers; do not manufacture an enforcement mechanism merely to satisfy the root. The numerical sub-plan rationale is also superseded by DL-241/242.

### MD-9-build-qa-proof — KEEP

1. **Premise ratified?** DL-213 requires independent QA; DL-192 governs the embedding-count observation hazard.

2. **Already moot in code?** serve.rs:755-792 compares the residue table set, derives a real column by property, and reads through libsql. :814-850 drives the actual refusal and checks before/after ANALYZE plus settings.db absence. This makes the build available to review, not the live proof review complete; its outcome remains null.

3. **Acceptance coherent?** Coherent as a review of residue completeness and real column probes, not a demand to replace enumeration with COUNT. The test-only observer is not an ingest trust gate (DL-250). No numerical performance veto or compiled workflow taxonomy is required.

### MD-9c-build-qa-falsification, MD-27c-build-qa-proof, MD-27c-build-qa-falsification — ESCALATE

1. **Premise ratified?** DL-213 supports independent review, but DL-292/303 require an explicit recovery path after failed work; a surviving QA record does not authorize rebuilding its failed target.

2. **Already moot in code?** Only the failed target status was used; terminal premises were not audited. The live MD-9c lens now encounters serve.rs:689-792's property-selected column probe rather than SELECT 1. The live MD-27c lenses encounter reject_working_clobber and the working-frontier/concept-submit locks at storage-libsql/apply.rs:8178/:8243, with further payload routing in 5ff5e05c.

3. **Acceptance coherent?** Human/orchestrator disposition: identify the current work and review contract these lenses should serve, or retire their duties through the authorized process. MD-27c's exact suite-growth count is not a substantive gate (DL-241/316), and its all-is_gdd_working_band funnel rule is wider than proving caller-appropriate clobber remedies.

### MD-10, MD-10-build-qa-proof, MD-10-build-qa-falsification — KEEP

1. **Premise ratified?** DL-203 requires truthful/generated facts; DL-242 requires a discriminating localized oracle; DL-213 warrants the independent reviews. No separate DL mandates this exact test function, but these clauses directly support the stated defect repair.

2. **Already moot in code?** mcp/lib.rs:2846-2863 still checks assert_live plus names.len() >= 20. The sibling header test at :2873-2929 already compares the live routed set. The requested bidirectional module-doc equality is not there.

3. **Acceptance coherent?** This replaces a slack numerical proxy with a semantic set relationship; it is not work to reach a count. It consumes the current live registry and excludes planned entries, not a newly compiled workflow taxonomy. Builder mutation evidence is graded read-only under DL-291.

### MD-11, MD-11-build-qa-proof, MD-11-build-qa-falsification — ESCALATE

1. **Premise ratified?** DL-203 supports truthful prose and DL-242 discriminating checks. No DL found requires every arbitrary comment deletion to fail or prescribes the intended completeness inventory for these two files.

2. **Already moot in code?** git log -S every_wire_name_in_the_registry_and_error_prose_names_a_registry_entry identifies 30d3f4f1 (2026-09-02). lib.rs:2788-2824 scans shipped-region line-leading // backticked spans and pins each deepest anchor; it expressly excludes trailing and block comments. This is an existing, bounded scanner, not an absent surface.

3. **Acceptance coherent?** The acceptance says every wire-name claim and deletion of a previously fixed span must fail. Membership plus deepest-anchor checks cannot establish that for arbitrary earlier spans. Human ruling: whether the bounded scanner is the intended deliverable or a completeness inventory is wanted. Do not expand a prose scanner or delete the obligation silently. Twins inherit the mismatch.

### MD-12, MD-12-build-qa-proof, MD-12-build-qa-falsification — KEEP

1. **Premise ratified?** DL-113/190 support testing production wiring with a protocol fixture; DL-192 permits top_k as the observer with k above expected. DL-300 explicitly preserves HTTP embeddings, and DL-294 explicitly retains the ingest launcher.

2. **Already moot in code?** hylla.rs:328-396 resolves the real runtime inside build_state_from. The graph-head ingest proof at :959 still calls state(); :455-468 builds LiveFeApi directly with testing::content_embedding_runtime. The existing build_state_from tests cover configuration/refusal, not that positive ingestion-to-vector-row path.

3. **Acceptance coherent?** Coherent when the missing-declaration control observes refusal at INGEST: production startup deliberately carries the missing-route error instead of crashing the terminal. This does not authorize a startup-fatal change. Retain the legitimate injected helper tests; fixture semantics are wire evidence, not a claim of model quality. QA reads builder mutation evidence under DL-291.

### MD-13 — ESCALATE

1. **Premise ratified?** DL-190 supports the shared embeddings fixture and DL-113 permits protocol testing. DL-300 removes ChatModel and preserves embeddings; the plan cannot treat all old chat consumers as mandatory survivors.

2. **Already moot in code?** fixture_server.rs:72-219 still returns String URLs and spawns detached blocking listeners. openai_compat.rs:232 still implements ChatModel, with chat fixture calls at :437/:452/:474. Those bytes exist but are ordered removed, not ratified by their presence.

3. **Acceptance coherent?** Human/planner ruling: scope lifecycle ownership around the surviving embedder/shared transport consumers and coordinate chat removal. Do not preserve or harden the chat-only route merely to satisfy every-old-call-site language. The current file-count justification is superseded by DL-241/242; the actual ownership and head-of-line defect survives.

### MD-15 — KEEP

1. **Premise ratified?** HYLLA.md:755-760 explicitly requires durable MCP ergonomics captures; DL-203 requires reproducible published counts and DL-241/316 preserve measurement without count-based blocking.

2. **Already moot in code?** The node has no outcome. A targeted evidence search for MV-V-c, ergonomics, tool-count delta and equal-k keyword/vector captures found no matching completed capture; it found unrelated research/disposition documents. No global proof of absence is claimed.

3. **Acceptance coherent?** The deliverable is a raw reproducible measurement with equal k/corpus and a labeled token estimate, not achieving a numeric target. It is still owed on the available record. Scope its change-set endpoints explicitly when dispatched, after the wire-description policy is settled. This audit did not run the probe.

### MD-17, MD-17-build-qa-proof, MD-17-build-qa-falsification, MD-38-build-qa-falsification-r2 — ESCALATE

1. **Premise ratified?** DL-164 requires names rather than resolved secret values in persistence. No DL found ratifies maximum name length 64, maximum underscore-free segment 16, or resolving a variable at declaration time. DL-196/197 forbid non-overridable compiled policy even when wanted.

2. **Already moot in code?** Shared validation already entered harness.rs in e87af3be (2026-08-29); harness.rs:635 and its parity cases :1088-1104 use EnvVarName::parse. providers.rs:134/:144 hardcodes MAX_LEN=64 and MAX_SEGMENT_LEN=16; the latter arrived in 39b1a8f8 (2026-08-29). This is already-built heuristic policy, not an open persistence door of the original shape.

3. **Acceptance coherent?** Human ruling: declare the policy, ratify an explicit grammar boundary if intended, or choose a different names-only mechanism. Do not strengthen the heuristic or make declaration-time environment availability mandatory without that ruling. Rendering protection remains useful; it is not proof that all accepted names are nonsecrets. The live MD-38 lens inherits the unresolved classification goal.

### MD-21, MD-21-build-qa-falsification — ESCALATE

1. **Premise ratified?** DL-203 supports removing duplicate declarations; DL-315 makes the producer own invalidated callers. The live record's latest comment already rules the readiness-ledger disposition not-readiness.

2. **Already moot in code?** fixtures.rs:246 compares the committed JSON to the emitter and supports regeneration; playwright.config.ts:5 imports that JSON. git log -S the drift-test symbol finds 3269db8f (2026-09-10). settled-summary.spec.ts:166 has the not-readiness entry in the current, pre-existing dirty worktree. The node explicitly records an unverified e2e run and owed quiet-tree verification.

3. **Acceptance coherent?** Do not dispatch another build of the emitter. Orchestrator must reconcile the current ledger edit and run/assess the outstanding e2e observation, including the nine failures its comment says are unexplained. This is not fully STALE because the accepted end-to-end obligation is unresolved, and not KEEP-as-unbuilt because the mechanism shipped.

### MD-27p5 — STALE

1. **Premise ratified?** DL-242 supports the original discriminating lexer-lock goal; no ruling kills that goal. The build is moot by shipment.

2. **Already moot in code?** git log -S escape -- crates/hylla-test-support/tests/self_test.rs identifies e045f336. Current :3127 and :3152 contain separate string/character escape fixtures; :2944-2968 distinguishes whole-backend from partial invisibility and retains the marker residual. The node's existing comment also reports two compiled mutation reds and restoration; those were not re-executed here.

3. **Acceptance coherent?** The current build acceptance is coherent but already delivered. No permanent code change is justified. The live QA twins are separate and receive their own verdict below.

### MD-27p5-build-qa-proof, MD-27p5-build-qa-falsification — ESCALATE

1. **Premise ratified?** DL-213 still wants independent QA. It does not authorize grading an abandoned cut; DL-242 requires the oracle to match the actual claim.

2. **Already moot in code?** Both live lenses have empty acceptance arrays but substantive objectives. Proof asks for marker-side counterparts; falsification asks about a paragraph adding marker-side words and floor values. Their target explicitly says the marker-side residual already exists and must NOT be duplicated, and the floors are bare >0. The final code and distinct fixtures are present in e045f336.

3. **Acceptance coherent?** Human/orchestrator disposition: reconcile which final contract these reviews should grade and what prior mutation evidence is reusable. This is a wrong review purpose, not an empty-field checker issue. Do not rewrite the final code to satisfy superseded prose.

### MD-27u — ESCALATE

1. **Premise ratified?** Caller-actionable clobber refusal remains coherent under the storage/enrichment contract. No DL found ratifies a new WorkingBandApply-to-retryable mapping; the root's retry-tag design fork also remains open.

2. **Already moot in code?** 5ff5e05c (2026-09-05), found by git log -S 'enrichment submit payload', routes payload windows through reject_working_clobber at apply.rs:1205-1216. Existing enrich.rs:417-426 already carries CasDrift's remedy. Its test at :1643 moves a CHILD; :1625-1635 says the TARGET case is locked at the port and not by this sequential MCP fixture.

3. **Acceptance coherent?** The node's own later comment re-cuts it to a target-arm test, but the objective/acceptance still demand an obsolete mapping and exact 499-to-500 count. Human/planner ruling: define the remaining end-to-end target observer and resolve machine-readable retry semantics. Do not add the now-unneeded production mapping or count-driven test.

### MD-27y — ESCALATE

1. **Premise ratified?** No DL found authorizes coupling ingest to the libsql adapter for an error string. HYLLA.md:843 requires typed variant branching. DL-242 requires stopping a plan whose own seam cannot build as prescribed.

2. **Already moot in code?** hylla-ingest/Cargo.toml:55 lists hylla-storage-libsql ONLY under [dev-dependencies], opened at :46. Retraction apply.rs:79/:1007 declares and matches the copied clause; storage-libsql/apply.rs:701 independently renders it. The required production import is unavailable under today's manifest.

3. **Acceptance coherent?** The node explicitly says this condition returns the design to the planner, so it is not KEEP. Human/planner ruling: put a typed classification on the storage port or explicitly authorize another design; exporting prose from the adapter does not settle the semantic matching problem. DL-259's permission for ordinary workspace path dependencies is not authority for this product coupling.

### MD-29-build-qa-proof, MD-29-build-qa-falsification — KEEP

1. **Premise ratified?** DL-213 requires QA and DL-203 supports truthful invariant claims.

2. **Already moot in code?** changeset.rs:41-48 now explains validation order; :255-274 constructs valid batch scope plus an invalid different node scope and checks Node(InvalidScope). git log -S that test finds 16be6d89 (2026-08-29). Neither live QA node has an outcome.

3. **Acceptance coherent?** The review is coherent and unperformed in these records. It need not rebuild the shipped test or prove all mixed valid scopes fail; the acceptance's actual counterexample uses an invalid item scope.

### MD-30-build-qa-proof, MD-30-build-qa-falsification, MD-31-build-qa-proof, MD-31-build-qa-falsification — KEEP

1. **Premise ratified?** DL-213 requires independent review; DL-242 supports strengthening weak assertions without inventing product scope.

2. **Already moot in code?** providers.rs:1111-1124 checks the label field by equality and separately observes its rendering. migrate.rs:2514-2554 observes a quoted row label, drops the original connection and opens a fresh one to check schema version 10. git log -S 'let reopened_db' identifies 16be6d89 for the original repair. The four live review outcomes are null.

3. **Acceptance coherent?** Coherent independent reviews of already-built oracle changes. The MD-30 lens should actually assess field equality versus the rendering claim, not assume a green contains assertion proves equality. No secret-policy change is authorized by these test-review nodes.

### MD-33-build-qa-proof, MD-33-build-qa-falsification, MD-35-build-qa-proof, MD-35-build-qa-falsification, MD-37-build-qa-proof, MD-37-build-qa-falsification — KEEP

1. **Premise ratified?** DL-164 supports keeping values out of the persistence/reporting path; DL-213 still requires the reviews. These nodes grade a rejected credential's rendering, not the classifier's legitimacy.

2. **Already moot in code?** harness.rs:635 and migrate.rs:870 use SettingsError::api_key_refusal_label (error.rs:357); a50bda90 and bedc0020 (2026-08-29) introduced the corresponding protections. harness.rs:1055, providers.rs:1070-1105, and migrate.rs:2562-2624 exercise credential-shaped labels, source chains and zero-mutation migration. The six live review records have null outcomes.

3. **Acceptance coherent?** Review those real paths and ordinary-label controls. The copied validation recipes describe pre-fix mutation runs; DL-291 settles their ownership: twins read the builder's evidence and run existing tests, never restore old leaks themselves. No new human ruling is required to obey DL-291, and no test execution is claimed by this audit.

### MD-36 — STALE

1. **Premise ratified?** The original safe-remedy goal remains legitimate; shipment makes this build moot.

2. **Already moot in code?** git log -S 'let runnable = match shlex::split' and -S the adapter test both identify d7d2b74e. cmd/mod.rs:497-516 tests command runnability; storage-libsql/lib.rs:1508-1548 covers hostile keys through actual Display and compares the remedy to the port. The node already contains a builder report with the old-versus-new oracle contrast.

3. **Acceptance coherent?** The test build is present. This is not a new runtime security finding and does not discharge its independent reviews.

### MD-36-build-qa-proof, MD-36-build-qa-falsification — KEEP

1. **Premise ratified?** DL-213 keeps QA owed after implementation; DL-291 assigns mutations to the builder.

2. **Already moot in code?** Current cmd/mod.rs:497-516 and storage-libsql/lib.rs:1508-1548 implement the target; the build comment retains mutation evidence. Both live review outcomes are null.

3. **Acceptance coherent?** Coherent review of safety-oracle discrimination and preservation of the ordinary command. Read the builder contrast; do not rerun the copied pre-fix mutation recipe as an Opus writer. A shipped test alone is not an independent QA verdict.

### MD-39-build-qa-proof — ESCALATE

1. **Premise ratified?** DL-257 retains refuted nodes, ranked down, and DL-196/197 protect operator declarations. No DL found mandates a strict total order placing every retracted hit below every live hit for all legal weights/scores.

2. **Already moot in code?** 89a5f3d7 (2026-08-29) gates the exploration term: rank.rs:240 computes ((base*r+ucb)*g). :531-563 tests a positive live score with exploration; :566-586 preserves partial declared weight. A live zero-base hit with declared ucb_c=0 can tie a retracted zero score, so this test is not the acceptance's universal strict ordering proof.

3. **Acceptance coherent?** Human ruling: require only that exploration cannot lift retracted hits, or add a strict ordering policy for zero/tie cases. Do not insert a compiled tie-break or override user weights to satisfy broader wording.

### MD-40-build-qa-proof, MD-40-build-qa-falsification, MD-41-build-qa-proof — KEEP

1. **Premise ratified?** DL-294 expressly retains the graph view and does not repeal display interactions. DL-213 requires the remaining reviews.

2. **Already moot in code?** GraphCanvas.tsx:267-303 arbitrates narrow-layout clicks; :649-750 computes pick candidates using overlap order, with db18e861 (2026-08-29) adding overdrawn handling. graph-canvas.spec.ts:447-497 compares Cosmos hover identity with returned IDs. The three live QA outcomes remain null.

3. **Acceptance coherent?** Folding the view is not a graph/GDD storage mutation, so DL-294 does not kill these nodes. Review the actual picker and panel geometry at the stated viewports. DL-291 makes any copied restore-the-bug recipe builder evidence to inspect, not permission for QA mutation. No browser/server run occurred here.

### MD-42-build-qa-proof — ESCALATE

1. **Premise ratified?** DL-111 wants useful performance and bounded parallelism but treats exact latency as reviewable telemetry. No DL found ratifies this 10% margin as an immutable acceptance boundary.

2. **Already moot in code?** git log -S scanForNode identifies f4af1127 (2026-08-29) replacing the old grid path and later 71407661 (2026-09-02). Current graph-nav-breakpoints.spec.ts:64-95 uses addressable-point candidates and real hover confirmation. Current durations were not measured here.

3. **Acceptance coherent?** Human ruling: define the reliability/coverage property that blocks and treat measured margin appropriately. The instruction to restore the old scan conflicts with DL-291 if aimed at the proof lens. A performance number or historical 29-second observation is not a current defect by itself.

### MD-VEC-build-qa-falsification — KEEP

1. **Premise ratified?** DL-213 requires independent review and HYLLA §8 requires callers to branch on typed errors. DL-312 opens workflow taxonomies, not every Rust error enum.

2. **Already moot in code?** e0b8ff97 (2026-09-02) carries VectorRefusal through ToolError. search.rs:101-106 exposes refused_param in wire data, :1106 tests every inventoried typed refusal, and :1123 tests distinct wire tags. The live falsification outcome is null.

3. **Acceptance coherent?** Coherent review of error information preservation; it does not ratify the separate decision to refuse filters (MD-3). The inventory now has seven variants, so grade the declared range rather than rebuild a historical four-name list.

## Dependency-source detail for MD-2/MD-2a

The resolved source root is /Users/evanschultz/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/rmcp-2.1.0/src/. Literal implementation excerpts: model.rs:535 `pub message: Cow<'static, str>`; service.rs:1193 `JsonRpcMessage::error(error, Some(id))`; service.rs:1262 `responder.send(Err(ServiceError::McpError(error)))`; model.rs:3051 `is_error: Some(true)`. The error-result path carries the supplied `content`; the protocol path carries `error.message`. These bytes establish delivery to an rmcp client, not the UI policy of an unspecified operator client.

Each live-node comment contains this single cascade evidence body so the per-node judgment and its supporting context are durable without creating one evidence file per node. Only the row and section naming that node state its verdict. Repairs and dispositions remain with the orchestrator/planner/developer.

