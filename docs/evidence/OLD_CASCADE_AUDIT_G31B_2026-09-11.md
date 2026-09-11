VERDICT: AUDITED · G31B · 103 live work nodes · DONE 3 / COVERED 1 / DEAD 48 / KEEP 50 / ESCALATE 1

Audit date: 2026-09-11. HEAD: `ed9b4e24004e78efe0b68af1204e09cbb0bb1f3b`. This is a read-only code-and-intent assessment, not a test-run certificate. KEEP-RECUT counts as KEEP. Fifty KEEP records include parent plans and several parts of the same repair; they are not fifty independent product gaps.

DL citations below mean `docs/MVP_DECISIONS_LOG.md:<line>`. SPEC, HYLLA and HANDOFF citations name their own files. Code conclusions use current bytes; historical measurements in objectives are not treated as present facts.

**1. Cascade dispositions and computed counts**

Counts come from parsing every JSON record with jq, using the requested live-work predicate. Recursive file listings agree with the top-level JSON populations; there are no additional nested JSON records in these four directories. QA and superseded counts are independent categories. All four have zero superseded records.

| Cascade | Total files | QA twins | Superseded | Live work by kind | Verdict split | Disposition |
|---|---:|---:|---:|---|---|---|
| 31-e2e-corpus-race | 262 | 168 | 0 | build 3; plan 1; probe 1; seal 1 = **6** | DONE 1; KEEP 4; DEAD 1 | **FOLD** |
| 32-remediation | 137 | 44 | 0 | build 73; human-verify 6; plan 8; probe 2; research 1; seal 1 = **91** | DONE 2; COVERED 1; DEAD 44; KEEP 43; ESCALATE 1 | **RE-PLAN** |
| 33-writer-supersede | 6 | 2 | 0 | seal 1 = **1** | DEAD 1 | **CLOSE** |
| 34-devserver-cors | 11 | 6 | 0 | build 2; audit 1; plan 1; seal 1 = **5** | KEEP 3; DEAD 2 | **RE-PLAN** |
| **Group** | **416** | **220** | **0** | **103 live work** | **DONE 3 / COVERED 1 / DEAD 48 / KEEP 50 / ESCALATE 1** | |

There are also 93 terminal non-QA records: 88 in 31, two in 32, three in 33, none in 34. QA twins receive no independent verdict.

**31 — FOLD.** The root ordering race is repaired: the artifact spec creates its own precondition. Four remnants survive: repeating release identities, false source comments, the residual scope of settings-read contention, and the unperformed co-scheduling experiment. Move these to a small new **E2E reliability and contention** plan; keep the comment correction with that repair. PF owns pin currency, not runtime contention, so assigning these to PF would be false coverage. The historic push barrier and seal add nothing.

**32 — RE-PLAN.** Preserve the goal of actually dogfooding Hylla, but discard this tree's decomposition. Its writer/health machinery is temporary, the old HANDOFF inventory is gone, and DL-294 expressly rejects its GUI GDD mutation model. The unbuilt product seams are concrete: the desktop graph entry and declared ingest controls; a real declared corpus; correct MCP storage forwarding and GDD ordering; declaration-based harness seeds, PDF caps and config propagation; reported audit retention; and search-budget semantics. Plan these separately, with the active 38/44/45/46 work as dependencies where their acceptance actually overlaps. Keep document derivation and safe mechanical cleanup last, not as barriers to product work. A fresh plan is needed because the existing acceptance frequently requires preserving the very compiled default or trust gate today's rules reject.

**33 — CLOSE.** Its only live work record is a pre-build seal. The writer already supplies the history-preserving supersede mechanism, including non-QA work and terminal predecessors. There is no surviving implementation leaf to dispatch behind this barrier; do not reopen terminal WS work merely to satisfy the old seal.

**34 — RE-PLAN.** The server already rejects foreign-origin mutations before routing. It still allows foreign-origin GETs and stamps wildcard read access, while its compulsory loopback origin constants cannot be removed by declaration. Recut the goal as **a replaceable declared development-server CORS policy**, preserving mutation refusal and allowing the operator to declare read exposure. Do not encode the old arbitrary three-route read exception as a compiled table. This is browser-origin policy, not authentication: no-Origin local clients remain outside that boundary. DL-250 does not repeal the separate GDD trust gate, and lagom's MCP pins do not control this HTTP listener.

**Active ownership checked before KEEP**

Read the current roots' objectives and current children's titles in all seven active cascades: DG-v2, HC, WA-v2, HG2-v2, SF, CK and PF. Their actual ownership is assembly/admission/corpus binding and audit identity (38); declaration-driven composites, recipes, hooks, events and boards (44); durable autonomous workflow primitives (45); harness generation and configuration administration (46); prompt truthfulness and DocsFidelity (47); composite key/read correctness (48); and pin freshness (49).

The most consequential exclusion is explicit: **DG-6 excludes harness-profile seeding**; it owns route and workflow defaults only. **HG-W2 excludes machine-specific harness defaults.** HC-5 owns recipe-to-child invocation, but its oracle does not repair the existing default-profile seeder's NULL bind or prove that every shipped profile speaks its declared output protocol. Thus RM-E1's seed/protocol remainder is genuinely unowned. HC-7's fusion work likewise does not promise a shared contribution-unit type. SF's fidelity field does not correct the concrete false ECR comments. CK's read boundary does not own settings startup lock handling.

**2. Every live work node**

**31 — e2e-corpus-race**

| Id | Kind | Verdict | Evidence and reason |
|---|---|---|---|
| ECR | plan | DONE | The spec provisions its own second artifact before loading and preserves scope switching/mobile checks: `app/tests/e2e/artifacts.spec.ts:118`; `585dbc67`. |
| ECR-2 | build | KEEP | False no-pollution claims survive in `app/tests/e2e/graph.spec.ts:35` and `app/src/features/graph/useGraphData.ts:12,69`; DL-203:6844 and HYLLA §8 require truthful source prose. |
| ECR-16 | build | KEEP | Both version mints still repeat modulo 100,000 and share the artifact: `app/tests/e2e/graph-data.spec.ts:134`, `app/tests/e2e/graph.spec.ts:263`; DL-111:2540 requires reliable end-to-end behavior. |
| ECR-36 | build | KEEP-RECUT | List/query retry is built (`crates/hylla-settings/src/util.rs:111`, `c6ac2381`), but the all-read acceptance still reaches bare startup queries in `crates/hylla-settings/src/migrate.rs:1066`; narrow to the remaining startup lock behavior, DL-111:2540. Preserve migration statements' intentional no-retry posture (:974); this is not permission to replay DDL. |
| ECR-75 | probe | KEEP | The compile-bearing timeouts remain: `app/tests/global-setup.ts:41`, `app/playwright.config.ts:222`; the mechanism is unmeasured here. DL-111:2542 preserves useful parallelism. |
| ECR-SEAL | seal | DEAD | Pre-build barrier for an already repaired root; a new focused remainder needs its own seal, not this historical gate (HYLLA.md:879). |

**32 — remediation**

| Id | Kind | Verdict | Evidence and reason |
|---|---|---|---|
| RM | plan | KEEP-RECUT | Dogfooding and truthful declarations remain wanted; this mixed tooling/cockpit tree is obsolete (DL-294:11830; DL-296:11902; `docs/HANDOFF.md:166`). |
| RM-A1 | build | KEEP | Crate facts are not generated; `xtask/src/doc_counts.rs:31` only checks the old table. DL-203:6847 explicitly wants generated crate facts. |
| RM-A2 | build | KEEP-RECUT | No `docs/reference/CRATES.md` exists; generate only facts actually worth publishing, with drift checks, under DL-203:6847; do not turn size telemetry into a work veto (DL-316:12895). |
| RM-A3 | build | KEEP | The checker still reads HYLLA.md (`xtask/src/doc_counts.rs:32`); repoint after generation, DL-203:6847. |
| RM-A4 | build | KEEP | HYLLA §11 still holds the gotcha inventory (`HYLLA.md:1032`); reduce read-first duplication while retaining procedures, DL-203:6837. |
| RM-A5 | build | KEEP | No prose-anchor task is registered (`xtask/src/main.rs:58`); checked surviving citations address DL-203:6847's explicit citation-drift problem. |
| RM-A6 | build | KEEP | No prose-anchor task or hosted invocation exists; wire the real citation check after A5, not merely an unused local task (DL-203:6847; `xtask/src/main.rs:83`). |
| RM-A7 | build | KEEP-RECUT | No prose-state task exists (`xtask/src/main.rs:58`); any advisory must respect HANDOFF as the state home and distinguish architecture from state, DL-203:6833, rather than institutionalize duplicate status slots. |
| RM-A8 | build | DEAD | A new Rust reader of temporary cascade JSON prolongs the tooling replaced by Hylla's board; HYLLA.md:879,885 and DL-311:12691. |
| RM-A9 | build | DEAD | The old pending-work index is gone (`docs/HANDOFF.md:3,14`); adding a pointer to the unwanted temporary A8 command has no remaining value. |
| RM-A10 | plan | DEAD | The source inventory no longer exists: current HANDOFF has an intent map at :160, not the old §4 numbered defects; do not mint records from the obsolete census (DL-203:6833). |
| RM-A11 | build | DEAD | The old §4 is already removed; the required pointer into this obsolete tree would recreate false ownership (`docs/HANDOFF.md:3`; DL-203:6833). |
| RM-A12 | build | KEEP-RECUT | The authored table remains at `HYLLA.md:984`; move durable notes but rederive or drop status claims, rather than preserving stale judgments verbatim, DL-203:6837,6844. |
| RM-A13 | build | KEEP-RECUT | Anchor only citations surviving the new information layout; its assumed destinations do not exist yet (DL-203:6847; `HYLLA.md:984,1032`). |
| RM-A14 | build | KEEP-RECUT | Apply A7's advisory to the actual authoritative files, not a stale measured universe; no baseline or gate on findings (DL-203:6830; DL-316:12895). |
| RM-AR | plan | KEEP-RECUT | The one-fact/one-home goal survives, but the old HANDOFF conversion and cascade work-index limbs do not (DL-203:6830; `docs/HANDOFF.md:3`). |
| RM-B | plan | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-B1 | build | DEAD | Adding `withdrawn` is the old exit design; DL-292:11748 chooses audit then supersession, which exists (`.claude/skills/cascade/node.py:1253`). |
| RM-B2 | build | DEAD | A new writable terminal state is unnecessary beside the ruled supersede path; DL-292:11748; `.claude/skills/cascade/node.py:1374`. |
| RM-B3 | build | DEAD | Publishing a new withdrawn status depends on the retired B1/B2 design; DL-292:11748. |
| RM-B4 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-B5 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-B6 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-B7 | research | DEAD | Its task is to fold cascades 09 into 23, both explicitly closed by the developer; neither is a current owner. No closed record was inspected. |
| RM-B8 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-B9 | build | DEAD | The proposed withdraw verb is the abandoned exit design, superseded by the existing history-preserving mechanism; DL-292:11748; `.claude/skills/cascade/node.py:1374`. |
| RM-B10 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-B11 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-B12 | build | DONE | Recovery exists through non-QA `cmd_supersede`, plus the QA rerun path; successor validation and unconditional supersession stamp are in `.claude/skills/cascade/node.py:1289,1374`; `c1533c60`, DL-292:11748. |
| RM-B13 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-B14 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-C | plan | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-C1 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-C2 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-C3 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-C4 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-C5 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-C6 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-C7 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-C8 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-C9 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-C10 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-C11 | probe | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-C12 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-C13 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-C15 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-C16 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-C17 | build | DEAD | Temporary cascade/checker/gate hardening; replace through Hylla's declared workflow and board, not another Python process layer (HYLLA.md:879,885; DL-311:12691; DL-288:11555). |
| RM-C18 | build | DEAD | Its acceptance deliberately turns record-shape contradiction into FAIL; DL-316:12895 explicitly makes record-shape gaps nonblocking. Do not add this gate. |
| RM-D | plan | KEEP-RECUT | DL-294:11823 preserves desktop viewing and ingest but voids the cockpit's GDD mutations; separate launcher/viewer work from real-corpus acceptance. |
| RM-D1 | build | KEEP | No graph-window command is registered: `app/src-tauri/src/lib.rs:246,315` registers settings only; desktop graph viewing survives DL-294:11838. |
| RM-D2 | build | KEEP | No graph.open/openGraphWindow entry exists in the app sources; build on the existing command palette and D1, per DL-294:11838,11842. |
| RM-D3 | human-verify | KEEP | Actual desktop opening/focus/responsive acceptance is still owed after D1/D2; an HTTP test cannot prove it (DL-294:11838; HYLLA.md:951). |
| RM-D4 | build | KEEP-RECUT | `IngestRequest` lacks allow_dirty (`crates/hylla-fe-api/src/dto.rs:366`); carry explicit consent but recut around current ingest modes and warning-only trust posture (DL-294:11838; DL-250:9025; DL-296:11902). |
| RM-D5 | build | KEEP-RECUT | Launcher sends fixed request with no consent (`app/src/features/graph/GraphPage.tsx:59`); add per-run consent, remove trust-grant prerequisite, retain loud consequences (DL-250:9025; DL-294:11838). |
| RM-D6 | build | KEEP-RECUT | Submission still invents basename/main/0.0.0 (`app/src/features/graph/GraphPage.tsx:61`); user-editable identity is wanted, with defaults as definitions and no ingest trust gate (DL-197:4922; DL-258:9586). |
| RM-D7 | human-verify | KEEP-RECUT | Confirm a user-supplied route against a fresh project corpus; do not assume the obsolete 270-MB/dim-8 inventory or demand secret values (DL-161:6534; DL-301:12166). |
| RM-D8 | probe | KEEP-RECUT | Real-corpus acceptance remains unexecuted here; require full summaries as well as real vectors, code AND Markdown, and preregistered row/neighborhood checks (DL-296:11902; DL-258:9571). |
| RM-D9 | build | DEAD | This projection was support for the discarded GDD cockpit. DL-294:11838 leaves display possible, but does not require a working-band panel; do not infer a new MVP requirement from that permission. |
| RM-D10 | build | DEAD | Public in-process GDD host methods were only enabling GUI mutations; DL-294:11830 explicitly voids that premise. |
| RM-D11 | build | DEAD | Adding devserver commit/abandon for the cockpit is void under DL-294:11830; MCP retains the GDD operations. |
| RM-D12 | build | DEAD | Commit/abandon panel is explicitly void under DL-294:11830. |
| RM-D13 | human-verify | DEAD | Human verification of GUI commit/abandon grades a product path DL-294:11830 rejects; MCP acceptance belongs in the replacement dogfood plan. |
| RM-D14 | build | KEEP-RECUT | Consent reset is still needed with D5; replace its claimed universal egress oracle with bounded transport/storage checks and actual desktop/browser reloads (DL-294:11838; DL-250:9025). |
| RM-D15 | build | DEAD | Desktop commit/abandon host contradicts DL-294:11830. |
| RM-D16 | human-verify | KEEP-RECUT | Verify both hosts resolve the newly declared project corpus; use its actual identity/dimension, not a presumed old database (DL-301:12166; DL-294:11838). |
| RM-E | plan | KEEP-RECUT | Declared PDF caps, harness seed correctness, audit retention and config propagation remain real seams; old compiled-profile/parser policy is invalid (DL-197:4922; DL-304:12289). |
| RM-E1 | build | KEEP-RECUT | Seeder still binds `Value::Null` at `crates/hylla-settings/src/harness.rs:370`; replace compiled profiles with editable definitions and prove materialization using declared recipes, not a name-to-kind table (DL-197:4922; DL-304:12289). |
| RM-E1b | build | COVERED | PARTIAL — live HC-5 owns declared recipe-to-child argv. Its proposed compiled OutputMode→flags table is dead (DL-304:12302); protocol-correct shipped argv remains in the RM-E1 recut. |
| RM-E1c | build | KEEP-RECUT | Duplicate constructors survive (`crates/hylla-harness/src/defaults.rs:82`, `crates/hylla-harness/src/settings_boundary.rs:64`); remove after definition-based seeding, not in favor of one compiled constructor (DL-197:4922). |
| RM-E2 | build | DONE | Serve opens the config-resolved audit DB and attaches it (`crates/hylla-cli/src/cmd/serve.rs:177,180,222`); actual stdio coverage at `crates/hylla-cli/tests/serve_audit_wired.rs:36`; `92708165`. |
| RM-E3 | build | KEEP-RECUT | `AuditDb::gc` exists at `crates/hylla-audit/src/lib.rs:701` but serve only opens the store (:229); wire declared retention/forever plus reported startup GC (DL-10:133; SPEC:721). |
| RM-E3g | human-verify | DEAD | A separate human gate on config-key spelling is unnecessary: SPEC:721 already requires configurable retention and forever; ordinary implementation can choose a tagged declaration and reported startup pass (DL-160:4529). |
| RM-E4 | build | KEEP-RECUT | Both PdfGateCaps types survive (`crates/hylla-config/src/pdf_gate.rs:58`, `crates/hylla-doc/src/gate.rs:74`); checked conversion is needed, but remove the acceptance locking a compiled default (DL-197:4922; DEFERRED RM22:20). |
| RM-E5 | build | KEEP | CLI defaults omit PDF caps (`crates/hylla-cli/src/cmd/common.rs:86`); MCP uses empty defaults (:766). Feed the shipped definition to both real resolvers (DL-197:4922; DEFERRED RM22:20). |
| RM-E6 | build | KEEP | Loader invokes `PdfGateCaps::default()` at `crates/hylla-doc/src/loader.rs:185`; enforce the resolved caps before parsing (DL-197:4922; DEFERRED RM22:20 expressly keeps this wiring in scope). |
| RM-E7 | build | KEEP-RECUT | Unused/duplicate helper names survive (`crates/hylla-mcp/src/filter.rs:54`, `crates/hylla-enrich/src/plan.rs:73`); rederive callers before deletion and preserve the real assertions, DL-111:2540. Low-priority cleanup, not a dogfood gate. |
| RM-E8 | build | KEEP-RECUT | Search never calls the budget helper and returns no elided field (`crates/hylla-mcp/src/tools/search.rs:556,596`); replace name+kind byte costing with an honest declared contract after E8g (DL-111:2540; SPEC:496). |
| RM-E8g | human-verify | ESCALATE | Decide whether budget-elided search hits may be permanently omitted or must remain retrievable; current helper has no continuation (`crates/hylla-search/src/rank.rs:272`), and SPEC:496 governs skills, not this ranked-search paging choice. |
| RM-E9 | build | KEEP | MCP loader builds `Cascade::standard("", None)` (`crates/hylla-mcp/src/tools/ingest.rs:766`), unlike CLI's file-aware resolver (:653); propagate the user's config (DL-197:4922; DL-301:12166). |
| RM-F | plan | KEEP-RECUT | Storage forwarding, band semantics and GDD ordering remain relevant; replace the stale repair decomposition with correctness-first seams (DL-234:8052; DL-69:1536). |
| RM-F1 | build | KEEP-RECUT | Wrapper at `crates/hylla-mcp/src/tools/ingest.rs:167,701` inherits empty band methods (`crates/hylla-storage/src/traits.rs:2194,2244`); use from_shared (:509) but prove refusal/explicit transactional cleanup, never revive auto-clean (DL-234:8052). |
| RM-F2 | build | KEEP-RECUT | Only the local skill-wrapper guard exists; no workspace task at `xtask/src/main.rs:58`. Guard inherited port defaults with proper item-extent parsing and real CI wiring, preserving test-doubles classification (DL-234:8052; DL-111:2540). |
| RM-F3 | build | KEEP-RECUT | All three shares are raw f64 (`hylla-audit/src/model.rs:207`, `hylla-workflow/src/fusion/mod.rs:79`, `crates/hylla-workflow/src/audit_agent.rs:1040`); retain checked units while accommodating HC-7's new composition path, DL-10:133 and HYLLA.md:198. |
| RM-F4 | build | KEEP | Persisted DDL still repeats literal SCALE at `crates/hylla-storage-libsql/src/schema.rs:193,199`; derive it without changing emitted DDL. This is structural numeric consistency, not user policy (DL-69:1536). |
| RM-F5 | build | KEEP | SQL repeats the working/committed predicate in `crates/hylla-storage-libsql/src/reconcile.rs:99`; centralize with parenthesized, same-row-set proofs, DL-69:1536. |
| RM-F6 | build | KEEP | Read/search predicates remain independently written (`crates/hylla-storage-libsql/src/reads.rs:720`, `search.rs:297`); preserve legacy, negative and two-scope behavior, DL-69:1536,1550. |
| RM-F7 | build | KEEP | Write/DDL predicates remain separate (`crates/hylla-storage-libsql/src/schema.rs:193`, `reconcile.rs:99`); extend the same tested owner without exemptions, DL-69:1536. |
| RM-F8 | build | KEEP-RECUT | Commit and abandon derive session before their guard (`crates/hylla-mcp/src/tools/gdd.rs:4264,4272,4594,4599`); fix ordering with concurrency evidence, not a frozen twelve-call count. DL-234:8052; DL-316:12913. No authority escape claimed. |
| RM-F9 | build | KEEP-RECUT | Git plumbing still resides in MCP and gix is linked (`crates/hylla-mcp/Cargo.toml:32`, `tools/gdd.rs:4716`); preserve typed refusals during extraction, including the newer CAS/refusal ruling (`docs/HANDOFF.md:91`); DL-111:2540. Low priority. |
| RM-SEAL | seal | DEAD | The old whole-tree barrier cannot compose dead cockpit/tooling branches; replacement plans get fresh seals (DL-294:11830; HYLLA.md:879). |

**33 — writer-supersede**

| Id | Kind | Verdict | Evidence and reason |
|---|---|---|---|
| WS-SEAL | seal | DEAD | Only a pre-build barrier remains; supersede already exists (`.claude/skills/cascade/node.py:1253,1374`; `c1533c60`). No new writer work follows this seal (HYLLA.md:879). |

**34 — devserver-cors**

| Id | Kind | Verdict | Evidence and reason |
|---|---|---|---|
| CORS | plan | KEEP-RECUT | Preserve existing mutation refusal and finish a replaceable declared origin/read policy; the root's original all-wide-read posture is not the right contract (`crates/hylla-fe-api/src/bin/devserver.rs:252,295`; DL-197:4922). |
| CORS-B1 | build | KEEP-RECUT | Mutation refusal is built (`crates/hylla-fe-api/src/bin/devserver.rs:294,327`; `2f5f6313`), but defaults remain compulsory compiled origins and flags only add (:252,272). Make policy replaceable as declared, DL-197:4922. |
| CORS-B2 | build | KEEP-RECUT | GET is still unconditionally allowed and receives wildcard ACAO (`crates/hylla-fe-api/src/bin/devserver.rs:295,348`); default-deny reads remain useful, but the arbitrary fixed three-route exception must be declaration data, DL-197:4922. |
| CORS-CAP-AUDIT | audit | DEAD | The historical audit exists (`docs/evidence/CASCADE_34_CAP_AUDIT.md:229,317`); reopening temporary persona/round-policy repair is not missing product work. Its model fork predates DL-317/318; HYLLA.md:879. |
| CORS-SEAL | seal | DEAD | The old one-droplet barrier predates the read-policy and declaration recut; replace it with the new plan's review (DL-197:4922; HYLLA.md:879). |

**3. KEEP list, ranked by value to Hylla dogfooding itself**

The following grouping covers every KEEP record exactly once. Parent records are retained needs to re-plan, not additional build tasks.

1. **Protect the real MCP/GDD path:** RM-F1, RM-F8, RM-F2, RM-F. Use the real storage object; prove working-row refusal and explicit transactional cleanup; take the operation guard before deriving session state. Existing candidate-apply checks still exist, so the wrapper omission alone is not proof of data loss or a vulnerability. Preserve lagom's fixed arguments and distinguish ordinary refusal from genuine CAS drift.
2. **Produce and use a real corpus:** RM-D7, RM-D8, RM-D16. User-declared embedding route and project paths, full harness-generated summaries, row-level vector evidence and desktop/HTTP consumption of that same corpus. Coordinate with DG-4 and HG generation work without pretending their fixtures constitute this attended real-corpus acceptance. No provider choice or private declaration was invented in this audit.
3. **Make the desktop's retained surfaces usable:** RM-D1, RM-D2, RM-D3, RM-D4, RM-D5, RM-D6, RM-D14, RM-D. Reuse the terminal app and command palette, expose graph viewing and per-run ingest declarations. Remove the launcher's current trust gate at `app/src/features/graph/GraphPage.tsx:46`: DL-250:9025 permits an ingestion warning, not an ingest trust barrier. Keep GDD mutation over MCP. Consent tests must state their browser/desktop coverage; an enumerated egress spy is not proof against every conceivable persistence channel.
4. **Make shipped harness declarations runnable:** RM-E1, RM-E1c. Replace compiled default constructors and the seeder's NULL MCP seed with editable definitions, preserve user edits, and prove each seeded profile's real configuration and output protocol. Work alongside HC-5; do not add an OutputMode-to-required-flags policy table.
5. **Enforce declared PDF settings on both ingest paths:** RM-E9, RM-E4, RM-E5, RM-E6. Thread the operator file, resolve shipped defaults, checked-convert caps, and enforce them in the loader. RM22 at `docs/DEFERRED.md:20` defers the native sandbox worker, **not** these already-owed config repairs.
6. **Finish the declared browser-origin boundary:** CORS-B1, CORS-B2, CORS. Preserve the built refusal; replace mandatory compiled origins with overridable defaults; make the read-exposure policy declaration data. Test allowed, refused and no-Origin behavior without claiming a local authentication boundary.
7. **Keep dogfood verification reliable:** ECR-16, ECR-36, ECR-75, ECR-2. Resolve identity collision across both sibling specs; assess and test only the remaining startup-read contention seam; measure the co-scheduling mechanism; remove the actual false comments. Runtime list retry already exists. Migration DDL statements deliberately fail loud without replay (`crates/hylla-settings/src/migrate.rs:974`); do not extend a retry wrapper indiscriminately around a schema rebuild.
8. **Finish truthful audit/search serving:** RM-E3, RM-E8, RM-E. Retention/forever is already specified; a tagged declaration and reported startup GC are ordinary implementation choices, not a required developer fork. Respect DL-301's per-project audit scope. Search needs the decision below before a replacement budget contract is built.
9. **Consolidate persistent band semantics and contribution units:** RM-F3, RM-F4, RM-F5, RM-F6, RM-F7. Checked units and one SQL predicate owner are still absent. Preserve exact row sets and persisted DDL; do not confuse structural SCALE with user-selected policy. These changes follow the direct correctness repairs, not precede them.
10. **Generate the persistent documentation that still earns its place:** RM-A1, RM-A2, RM-A3, RM-A4, RM-A5, RM-A6, RM-A7, RM-A12, RM-A13, RM-A14, RM-AR. DL-203 explicitly requires generated facts and checked citations. Drop obsolete inventories, minimize published counts, and keep state lint advisory. A citation check verifies a referenced span, not the truth of prose about it; SF remains complementary. Do not create a second work scheduler over temporary JSON.
11. **Mechanical cleanup after the product works:** RM-E7, RM-F9. Re-derive callers before removing helpers; move git plumbing only while preserving behavior and distinct errors. These are the lowest-value survivors and are not reasons to delay dogfooding.
12. **Replacement coordination:** RM. Replace the mixed root with the concrete packages above. Do not dispatch its old seal or revive its dead branches.

**4. ESCALATE list**

**RM-E8g — Should a search response size limit permanently omit lower-ranked hits, or let callers retrieve them in later pages?**

- **Report permanent elision:** return the highest-ranked prefix plus an explicit omitted-hit count. Lowest implementation cost; callers must change the query or budget to see the rest.
- **Provide continuation for omitted hits:** return a continuation tied to the query's scope and ordering. More state/pagination work, especially for ranked vector results; callers can retrieve everything without raising the response limit.
- **Leave ranked search uncapped for now and bound only context bundles:** smallest immediate change; search replies can remain large, and the broader search-budget requirement must be explicitly deferred.

The existing helper costs only UTF-8 bytes in `name + kind`, despite its approximate-character wording (`crates/hylla-search/src/rank.rs:272,276`); it does not bound the emitted DTO or agent context. The current search output has items, truncation and a storage cursor, but no budget-elision contract (`crates/hylla-mcp/src/tools/search.rs:596`). SPEC:496 requires reported budgeted pagination for **skills**; it does not settle how to page a separately reranked search result. Resolve this user-visible loss/recovery choice first. The replacement should name the actual byte/token measure and explicitly implement or refuse it in each search mode; these must not become silent builder choices. No authority or isolation escalation is warranted.

**5. Process and limits**

- **Graphify calls: 7**, all against the existing `graphify-out/graph.json`: query `Artifact retry supersede Cors`; query `prose doc_counts`; query `gdd band Contribution budget PdfGateCaps`; query `dev_cors provisionScopeArtifact`; query `openGraphWindow IngestLauncher StorageAdapter ContributionShare`; query `cmd_supersede cascade_health default_profiles`; explain `cmd_supersede`. The CLI reported 21,473 nodes. Queries were locators, followed by actual source reads. Several outputs were budget-truncated; no absence claim rests on those outputs. The CLI warned that installed skill 0.9.54 differs from package 0.9.55; neither was changed.
- Every one of the **103 live work records** received a verdict. No node was inaccessible. Live human/probe execution was intentionally not attempted: ECR-75, RM-D3, RM-D7, RM-D8 and RM-D16 require build/browser/desktop/provider activity outside this audit's authorized execution. Their old measurements are not reused as current proof. The startup contention residual and CORS exposure are source observations, not newly executed experiments.
- JSON counts were computed with jq, independently checked against recursive `rg --files --no-ignore` listings. No Python helper or other scratch file was created. QA twins and terminal/superseded history were filtered exactly as requested; cascades 00–30 were neither audited nor used as owners.
- HEAD stayed at the commit named above. Pre-existing/concurrent edits were visible in HANDOFF and cascade tooling/governance; they were not changed by this audit. Product-source proofs are from HEAD-clean code paths. A concurrent node.py edit appeared during verification; git show HEAD confirmed the cited supersede behavior and HEAD coordinates independently. Current HANDOFF context was read as working-tree state. No cargo, node.py execution, listening socket, git mutation, external message, or cascade-record write was performed. The only auditor-created file is this report, written through apply_patch. Test source and symbol-introduction commits were inspected; tests were **not run**.
- The temporary-tooling citation is HYLLA.md:879,885 and `.claude/skills/cascade/node.py:5`. **Do not cite DEFERRED RM25 as that deferral:** its current entry at `docs/DEFERRED.md:206` concerns non-git creative/scientific promotion boundaries. The node.py docstring's RM25 reference is stale.
- **Shell-reads/heredoc-writes preference instruction: ABSENT.** No such instruction reached this session as an operative direction. A historical audit file quotes having received one; that is evidence about its session, not an instruction to this one. No heredoc, redirect write, tee, sed -i or Python -c was used.
