VERDICT: AUDITED · G31A · 140 live work nodes · DONE 7 / COVERED 20 / DEAD 7 / KEEP 106 / ESCALATE 0

**1. Cascade 37 — RE-PLAN**

Scope: `docs/cascades/37-2026-09-07-prompt-groups`. Code revision: `ed9b4e24004e78efe0b68af1204e09cbb0bb1f3b`. This is a read-only code-and-intent audit, not permission to dispatch or change records.

| Inventory computed from JSON | Count |
| --- | ---: |
| Total record files | 544 |
| QA twins, excluded from verdicts | 374 |
| Superseded records, excluded | 11 |
| QA/superseded overlap | 0 |
| Nonsuperseded terminal work: complete / failed | 15 / 4 |
| Live work: build / plan / audit / seal | 128 / 10 / 1 / 1 |
| DONE / COVERED / DEAD / KEEP / ESCALATE | 7 / 20 / 7 / 106 / 0 |
| Within KEEP: unchanged acceptance / KEEP-RECUT | 59 / 47 |

The goal remains necessary for Hylla to dogfood itself, but this decomposition is no longer a sound execution plan. Group-keyed storage and several exact checks already exist; cascade 46 owns much of generation and administration, and cascade 38 owns CLI full-ingest assembly. What remains includes real group-aware controls, artifact-kind associations, granularity defaults and enforcement, semantic-kind coverage, embedding-template consumption, raw-text fidelity, and the entire artifact-facet transport/storage/filtering chain. The tree explicitly drops some of those ratified obligations and retains acceptances contradicted by later rulings. Replace it with focused plans for those missing seams, fold the shared generation/admin work into 46 and ingest assembly into 38, and extend 48 with the actual exposed-value repairs after its audit. The 106 KEEP records are not 106 new features: ten are parent plans and several are verification-only refinements.

**Findings that change the plan**

- **Reject NUL in prompt-group names; preserve it in values.** DL-302, `docs/MVP_DECISIONS_LOG.md:12220`, explicitly changes the name grammar. `crates/hylla-settings/src/profile_name.rs:358` still accepts a name containing a visible character plus NUL: its test is whether *any* character is visible, not whether NUL occurs. PG-A4n, PG-F1 and PG-NUL-5 must not preserve the old accepted-name domain. This is an unimplemented ruling, not an unresolved choice.
- **Legitimate default layering survives.** DL-262, `docs/MVP_DECISIONS_LOG.md:9868`, explicitly permits a named profile to use the per-type default and requires deleting an override to restore it. DL-297 at `:12014` requires those defaults to be editable; HG-W2 owns packaged seeds. Preserve that layer through installed definitions, without another profile's override or an externally selectable compiled lookup. HG-P2/DG-5 must distinguish deleting an override from removing the last effective declaration. An active record cannot repeal DL-262.
- **Several NUL premises are wrong.** Harness argv/MCP seed and route args are JSON-serialized before binding (`crates/hylla-settings/src/harness.rs:182`, `routes.rs:88`), so JSON escapes embedded NUL rather than storing it as a literal text terminator. Environment names are validated before serialization. Raw skill content, prompt bodies, granularity, names and references still need exposure-specific repair. PG-NUL-5's claimed command-comparison false agreement is not present: `migrate.rs:1008` compares `headless_cmd <> cmd` in SQL before hydration. The subsequent raw `cmd` read at `:1028` can still lose bytes during migration.
- **Granularity CRUD is not granularity enforcement.** DL-297 at `:11989` requires supplied defaults and execution of the user's choice. `granularity_set/get/list` store opaque values (`crates/hylla-settings/src/granularity.rs:74`); the production enrichment context does not consume them (`crates/hylla-enrich/src/handlers/context.rs:379`). Restore this omitted obligation in PG/PG-A-v2's replacement plan.
- **Facets are genuinely missing.** `ArtifactMeta` has only display name and latest version (`crates/hylla-storage/src/traits.rs:40`); `IngestFinalize` has neither facet (`:1378`); `SearchQuery` has neither filter (`crates/hylla-model/src/search_types.rs:44`). No active cascade reviewed owns their full replacement. DL-297 at `:12002,12008` requires both persistence and filtering. Unsupported-vector refusals are useful milestones, not completion; vector facet filtering and the user-facing artifact query projection must be allocated explicitly.
- **Coverage must follow declarations and actual emitters.** The code builder still formats raw grammar kinds (`crates/hylla-ingest/src/builder/code.rs:700`), the declared code fallback has an empty requirement list (`crates/hylla-config/src/prompts.rs:73`), and separate emitters produce document and build kinds (`builder/doc.rs:315`, `surfaces/lockfile.rs:242`). DL-298 at `:12090` forbids calling code-only normalization complete coverage. Keep per-type seed bodies and declared mappings; do not rebuild a closed production taxonomy.
- **Fence rules include declared state.** DL-263 at `:9918`, DL-272 at `:10445`, and `SPEC.md:363` retain explicit, visible, non-inherited opt-out semantics. DL-299 at `:12108` separately supplies the embedding-destination carve-out. Re-cut the blanket fence acceptances against all three; no security escalation is needed.

**Active ownership checked**

The seven current roots' objectives and child titles were read, then the relevant covering objectives and acceptances were inspected. HC/44 owns workflow/harness declaration conformance; WA-v2/45 owns autonomy; HG2-v2/46 owns generation, seeds and five admin families; SF/47 owns body fidelity and DocsFidelity; CK/48 owns composite keys and the CK-A1 sibling-read audit; DG-v2/38 owns CLI assembly; PF/49 owns pin currency. No record from closed cascades 00–30 is cited as an owner. In particular, CK-A1 is findings-only, HG's admin list excludes granularity, HG3-PARITY is a lexical recognizer rather than an invoke-registration proof, and PF does not own adding the model's normalization dependency.

**2. Every live work node**

Citation abbreviations below are exact repo-relative path prefixes, used only to keep the table readable: `S/` = `crates/hylla-settings/src/`; `C/` = `crates/hylla-config/src/`; `L/` = `crates/hylla-llm/src/`; `R/` = `crates/hylla-runtime/src/`; `ST/` = `crates/hylla-storage/src/`; `SQL/` = `crates/hylla-storage-libsql/src/`; `MCP/` = `crates/hylla-mcp/src/`; `I/` = `crates/hylla-ingest/`; `CLI/` = `crates/hylla-cli/`; `FE/` = `crates/hylla-fe-api/`; `model/` = `crates/hylla-model/`; `concept/` = `crates/hylla-concept/src/`; `enrich/` = `crates/hylla-enrich/src/`; `workflow/` = `crates/hylla-workflow/`; `test-support/` = `crates/hylla-test-support/`. `H:n` means `HYLLA.md:n`. `D297:n`, for example, means **DL-297, `docs/MVP_DECISIONS_LOG.md:n`**. Covering IDs resolve within the active cascades named above.

DONE means the required behavior and supporting code/checks exist in HEAD, not that this audit reran them. COVERED grades ownership of the current need; PARTIAL states the remaining obligation explicitly. KEEP entries marked “verification gap” or “verification-only” do not claim the implementation itself is absent. KEEP-RECUT counts under KEEP.

| ID | Kind | Verdict | Reason and evidence |
| --- | --- | --- | --- |
| PG-A-v2 | plan | KEEP-RECUT | Registry exists, but lacks artifact-kind scope and enforced granularity; S/prompt_group.rs:79; D297:11983,11989. |
| PG-A1d | build | DONE | Raw omitted-group INSERT refuses; explicit-group control succeeds; S/migrate.rs:3396; c1c34c62. |
| PG-A1k | build | KEEP | Verification gap: keyed CRUD exists, but only sampled sibling tests, not the complete operation model; S/prompt.rs:295; D253:9180; D242:8554. |
| PG-A1r | build | KEEP | Recovery cases exist separately; complete schema-and-relation convergence assertion is missing; S/migrate.rs:3430,3459,3501; D242:8554. |
| PG-A3m | build | DONE | Typed full-key miss tested with both sibling axes present; S/granularity.rs:252; 4d441ca2. |
| PG-A3o | build | KEEP | Verification gap: test overwrites only declared()[1], not every constructed key; S/granularity.rs:281; D297:11989. |
| PG-A4b2 | build | DONE | Independent empty-group create/list/delete lifecycle and typed misses exist; S/prompt_group.rs:262; c6a39c03. |
| PG-A4c | build | KEEP | Lookup never consults registry and conflates unknown group with missing row; S/prompt.rs:89; D297:11983; D253:9186. |
| PG-A4d | build | KEEP | Delete guard checks templates only, leaving granularity references unprotected; S/prompt_group.rs:191; D297:11989,11997. |
| PG-A4f | build | KEEP | PromptNotFound still formats ProfileName with Debug; exact group-bearing error contract missing; S/error.rs:23; D297:11997. |
| PG-A4n | build | KEEP-RECUT | Reject NUL in ProfileName first; current parser accepts visible NUL-bearing names. Replace acceptance-preserving-NUL clause; S/profile_name.rs:358; D302:12220. |
| PG-A4r | build | KEEP | Existing migration test compares template rows only, omitting granularity relation; S/migrate.rs:3582; D297:11989; D242:8554. |
| PG-A5 | build | KEEP | Legacy templates are carried without populating independent group registry; S/migrate.rs:3582; S/prompt.rs:48; D297:11983. |
| PG-A6 | build | KEEP | Template upsert writes only prompt_templates; atomic registry declaration is absent; S/prompt.rs:48; D297:11983. |
| PG-B-v2 | plan | KEEP-RECUT | Coverage must range declared/emitted kinds and editable seeds, not the closed compiled catalog; C/prompts.rs:73; D253:9190; D298:12090. |
| PG-B4c | build | DONE | Both signature counts are exercised on synthetic one- and three-function inputs; L/prompts/mod.rs:623,633; 9df75767. |
| PG-B5a2 | build | DONE | Generated disk fixtures run FileParser, derive raw keys, and resolve each through taxonomy; I/tests/prompt_taxonomy_covers_minted_kinds.rs:132; 21360118. |
| PG-B5a3 | build | KEEP-RECUT | Declared code fallback has no summarize requirement; supply editable semantic default rather than expand production enum authority; C/prompts.rs:73; D297:11976; D298:12062. |
| PG-B5b | build | KEEP | Cross-file index role still derives from minted kind; separate parser role before canonicalization; I/src/builder/code.rs:921; D298:12048. |
| PG-B5c | build | KEEP | Builder still emits format!(code.{raw-kind}); canonicalize through declaration; I/src/builder/code.rs:700; D298:12048. |
| PG-B6b | build | KEEP-RECUT | Declare semantic-to-template association in seed data; do not make new enum matches the production authority; L/prompts/mod.rs:400; D253:9190. |
| PG-B6c | build | KEEP-RECUT | Compare declared summarize requirements with installed template keys, not public compiled lookup; C/prompts.rs:73; D253:9190; HG-L2. |
| PG-B6d | build | KEEP-RECUT | Retain duplicate-key detection over seed/declaration identity; taxonomy_key is absent; L/prompts/mod.rs:308; D297:11976. |
| PG-B6e | build | DEAD | Locking exactly five compiled no-taxonomy exceptions is obsolete with declared destinations; preserve RM32 refusal separately; D253:9190; D260:9659; HG-L2. |
| PG-B6f | build | KEEP-RECUT | Preserve researched seed-key spellings as definition tests, not a second production resolver; C/prompts.rs:61; D253:9190. |
| PG-B7 | build | KEEP-RECUT | Template remains Copy with static body/version; ensure owned runtime body plus provenance reaches reader, without requiring this exact type; L/prompts/mod.rs:316; D297:12025; DG-5 names this prerequisite. |
| PG-B7a | build | DEAD | Borrowed Cow storage for compiled fallback is representation hardening, not an MVP need once consumers cannot select it; L/prompts/mod.rs:316; D196:4928; HG-L2/HG-W2. |
| PG-B7b | build | KEEP-RECUT | Preserve body/version association in the runtime representation selected for B7; fields remain independently public; L/prompts/mod.rs:323; D297:11993; concept/analogy/verdict.rs:203. |
| PG-B8 | build | KEEP-RECUT | Distinct bodies still required, but compare active shipped definitions; all-kind lookup conflicts with deferred refusal and private lookup; L/prompts/mod.rs:1081; D297:11976; D260:9663. |
| PG-C-v2 | plan | KEEP-RECUT | Fold stored reader into HG-P2/DG-5; retain taxonomy wiring, pinned dependencies and typed fence refusals; enrich/handlers/context.rs:379; D253:9190; D297:12025. |
| PG-C1 | build | KEEP-RECUT | Keep declared default-layer continuation and typed RM32 refusal; replace compiled lookup with editable seeds, not fail-on-any-override-miss; L/prompts/mod.rs:400; D262:9870; D260:9663. |
| PG-C1a | build | KEEP-RECUT | Remove public raw-kind resolver and validate declared key identity; from_bage_kind remains public; L/prompts/mod.rs:110; D298:12048; HG-L2 only hides lookup. |
| PG-C2 | build | KEEP-RECUT | Select summarize action through actual operator taxonomy at production read boundary; enrich tool has no prompt field; MCP/tools/enrich.rs:240,283; D253:9190. |
| PG-C2b | build | COVERED | PARTIAL: HG-P2/HG-GC2 own selected stored bytes; DG-5's deletion-refusal premise must distinguish deleting sole declaration from deleting override. Default-layer restoration remains owed; D262:9870,9895. |
| PG-C2c | build | KEEP | Real serve taxonomy-to-prompt response proof is absent; runtime rendering ownership does not establish this stdio projection; MCP/tools/enrich.rs:283; D253:9190. |
| PG-C2d | build | KEEP | Tool has no action/key-resolution refusal matrix; implement undeclared/missing/ambiguous/dangling distinctions; MCP/tools/enrich.rs:240; D253:9190. |
| PG-C2e | build | KEEP-RECUT | Attach typed unsafe-template refusal to HG-P2, respecting explicit fence state/opt-out; tool has no renderer; MCP/tools/enrich.rs:283; D263:9918; D272:10445. |
| PG-C3 | build | KEEP | Context loads containment only; import edge selection at the pin is absent; enrich/handlers/context.rs:394; D217:7446. |
| PG-C3b | build | KEEP | Wire DTO contains children but no dependency array; MCP/tools/enrich.rs:283; D217:7446. |
| PG-C3n | build | KEEP | Pinned child resolver exists, but no imports-set resolution feeds context; enrich/handlers/context.rs:394; D217:7446. |
| PG-C4 | build | DEAD | Duplicate waiting record for H4a, with no independent work; retain DL-299 implementation under H4a; D299:12108; D316:12895. |
| PG-D-v2 | plan | KEEP-RECUT | Use HG's admin registry, retain missing granularity operations and facet search; MCP/registry.rs:129; D297:11997,12008. |
| PG-D1 | build | KEEP-RECUT | Operation correspondence is wanted; derive it from HG's live registry, avoiding a parallel eleven-operation vocabulary; HG3-ADMIN; D297:11997. |
| PG-D10 | build | COVERED | FULL authority mechanism: HG3-GATE gates every Sm operation before decoding; new granularity tools must enter Sm. Existing registry inventory is not itself a gate. |
| PG-D2 | build | COVERED | FULL current functionality: HG-PS2 owns orchestrator template CRUD/readback, using the same repository as Tauri; HG3-ADMIN supplies registration. |
| PG-D3 | build | COVERED | FULL current functionality: HG-PS2 owns template upsert/readback and HG-PC2 proves edits reach generation. |
| PG-D3b | build | COVERED | PARTIAL: HG-PS2 owns delete implementation; exhaustive keyed delete/readback model is not its stated oracle. Fold that verification into HG-PS2. |
| PG-D4 | build | COVERED | FULL: HG-GS2 owns independent group creation and drained listing, including groups seeded from the Tauri repository path. |
| PG-D4b | build | COVERED | PARTIAL: HG-GS2 owns group delete; retain exact refused-delete state/readback check there. HG-GT2 separately requires the shared typed referenced-delete behavior. |
| PG-D5 | build | KEEP | No granularity admin family in HG3-ADMIN or current MCP registry; set/get/list still owed; MCP/registry.rs:129; D297:11989,11997. |
| PG-D5b | build | KEEP | Granularity unset is absent from repository and both admin surfaces; S/granularity.rs:74,113,148; D297:11997. |
| PG-D6 | build | KEEP-RECUT | Reuse whole-router parity and HG3-ADMIN; extend to granularity and operation correspondence instead of a second PromptOp authority; MCP/lib.rs:1059; D297:11997. |
| PG-D7 | build | KEEP | SearchParams lacks the facets, so pinned keyword membership cannot be expressed; MCP/tools/search.rs:319; D297:12008. |
| PG-D7b | build | KEEP-RECUT | Typed refusal is needed until vector push-down exists, but cannot finish the wanted facet filtering; MCP/tools/search.rs:324; D297:12008. |
| PG-D8 | build | KEEP-RECUT | Generate docs from HG's registered admin family plus granularity; old Prompt heading/population is obsolete; MCP/registry.rs:77; D297:11997; SPEC.md:347. |
| PG-D9 | build | KEEP-RECUT | HG3-PARITY scans lexical declarations, not invoke registration; retain actual registration correspondence including granularity; app/src-tauri/src/settings_cmds.rs:302; D297:11997. |
| PG-D9a | build | COVERED | PARTIAL: HG-GT2 owns group commands/registration and core lifecycle; production-invoke lifecycle oracle remains to fold into it. |
| PG-D9b | build | KEEP | Tauri granularity listing is absent, outside HG's five admin families; app/src-tauri/src/settings_cmds.rs:299; D297:11997. |
| PG-D9c | build | KEEP | Tauri keyed granularity unset is absent; S/granularity.rs:148; app/src-tauri/src/settings_cmds.rs:299; D297:11997. |
| PG-E-v2 | plan | KEEP-RECUT | UI still has two-axis template editing, no independent group or granularity controls; app/src/settings/sections/PromptTemplatesSection.tsx:133; D297:11983,11989,11997. |
| PG-E10 | build | KEEP | PromptGroup has name/timestamp only; nullable artifact-kind association migration is absent; S/prompt_group.rs:79; D297:11983. |
| PG-E11 | build | KEEP-RECUT | Persist association and apply it when selecting groups; CRUD of a nullable label alone does not enforce artifact-kind scope; S/prompt_group.rs:97; D297:11983. |
| PG-E12 | build | KEEP | HTTP group registry lifecycle and kind filtering are absent; FE/src/bin/devserver.rs:654; D297:11983,11997. |
| PG-E13 | build | COVERED | PARTIAL: HG-GT2 owns IPC group lifecycle; artifact-kind assignment/filtering remains unowned and must be added with E10/E11. |
| PG-E14 | build | KEEP | No group registry methods in real browser client; implement both transports including association; app/src/lib/hylla/client.ts:426; D297:11983,11997. |
| PG-E15 | build | KEEP | No independent empty-group management or kind filtering in settings editor; app/src/settings/sections/PromptTemplatesSection.tsx:64; D297:11983,11997. |
| PG-E16 | build | KEEP-RECUT | Combine with D9's real registration check; HG3-PARITY's line recognizer cannot prove command registration; HG3-PARITY; D297:11997. |
| PG-E17 | build | KEEP | Group refusal needs complete unchanged-registry observation alongside new HTTP/UI path; S/profile_name.rs:358; D297:11997; D302:12220. |
| PG-E18 | build | KEEP | Correct-and-resubmit group workflow is absent with group UI; app/src/settings/sections/PromptTemplatesSection.tsx:64; D297:11997. |
| PG-E19 | build | KEEP | HTTP granularity handlers exist but real browser client has no granularity methods; app/src/lib/hylla/client.ts:426; D297:11989,11997. |
| PG-E2 | build | KEEP | HTTP behavior exists; revised whole-domain keyed model oracle does not. Verification-only residual at FE/tests/granularity_http.rs:189; D297:11989; D242:8554. |
| PG-E20 | build | KEEP-RECUT | Both-transport correspondence must include new group/granularity methods; reuse actual client inventory and state honest syntax limits; app/src/lib/hylla/client.ts:426; D297:11997. |
| PG-E3 | build | KEEP | Values-in-use listing from stored granularity is missing; router has only keyed GET/POST; FE/src/bin/devserver.rs:654,1381; D297:11989. |
| PG-E4 | build | KEEP | IPC already carries group key; revised exact multi-key state-trace oracle remains missing; app/src-tauri/src/settings_cmds.rs:1040; D297:11997; D242:8554. |
| PG-E5 | build | KEEP | Tauri granularity adapters are absent despite HTTP implementation; app/src-tauri/src/settings_cmds.rs:299; D297:11989,11997. |
| PG-E6 | build | KEEP | Real editor client omits group on upsert/delete; full group-specific body editing is unbuilt; app/src/settings/sections/PromptTemplatesSection.tsx:133,151; D297:11997. |
| PG-E7 | build | KEEP-RECUT | Build arbitrary per-node granularity control and connect it to enforcement; storage-only UI is insufficient; S/granularity.rs:74; D297:11989. |
| PG-E8 | build | KEEP | Independent group creation UI and its backend-refusal alert are absent; app/src/settings/sections/PromptTemplatesSection.tsx:271; D297:11983,11997. |
| PG-E9 | build | KEEP | Real browser client still cannot send group; HTTP backend alone is not client transport fidelity; app/src/lib/hylla/client.ts:426; D297:11997. |
| PG-F-v2 | plan | KEEP-RECUT | Both metadata facets and filter transport are unbuilt; restore vector filtering omitted by old plan; ST/traits.rs:40; D297:12002,12008. |
| PG-F0 | build | KEEP-RECUT | Model has no normalization dependency; relocate shared parser dependency at current resolved pin, not mandated 0.1.25; model/Cargo.toml:11; D266:10047; PF owns currency, not this edge. |
| PG-F1 | build | KEEP-RECUT | Add shared typed facet identity, but preserve DL-302 NUL rejection for ProfileName instead of reproducing pre-ruling parser behavior; S/profile_name.rs:358; D266:10047; D302:12220. |
| PG-F10 | build | KEEP | Storage exposes unfiltered list_artifacts, no facet-paged artifact catalog; SQL/artifact.rs:243; D297:12008. |
| PG-F10d | build | KEEP | Typed unsupported default for new artifacts_page remains absent with that port; ST/traits.rs:2701; D297:12008; H:53. |
| PG-F11 | build | KEEP | MCP ingest accepts mode but no facet pair; wire-to-persisted metadata remains unbuilt; MCP/tools/ingest.rs:375; D297:12002. |
| PG-F12 | build | KEEP | FE IngestRequest contains only repo/artifact/version; HTTP cannot carry facets; FE/src/dto.rs:366; D297:12002. |
| PG-F13 | build | KEEP | Desktop shares the facet-free request; registered invoke-to-persistence path is still owed; FE/src/dto.rs:366; D297:12002. |
| PG-F14 | build | KEEP-RECUT | Build facet inputs on both transports, removing mandatory ingest trust grant from fixture premise; FE/src/dto.rs:366; D297:12002; D250:9025. |
| PG-F15 | build | KEEP | Actual filtered SQL execution proof remains absent with facet read paths; SQL/artifact.rs:247; D297:12008. |
| PG-F2 | build | KEEP | Artifact metadata has no facet columns or upgrade path; SQL/artifact.rs:52; ST/traits.rs:40; D297:12002. |
| PG-F2i | build | KEEP | Facet indexes cannot exist without the absent columns; SQL/artifact.rs:52; D297:12002,12008. |
| PG-F3 | build | KEEP | Artifact advance handles only display_name/latest_version; preserve newly declared facets on advance; SQL/artifact.rs:131; D297:12002. |
| PG-F4 | build | KEEP | SearchQuery lacks both facets; implement declared predicates before pagination; model/src/search_types.rs:44; D297:12008. |
| PG-F5 | build | KEEP | NodeQuery has no artifact facet filters; add SQL filtering without dropping unfiltered orphans; model/src/query.rs:79; D297:12008. |
| PG-F6 | build | KEEP | Finalize request lacks both facets; atomic head/facet publication is absent; ST/traits.rs:1378; D297:12002. |
| PG-F6b | build | KEEP | Pipeline constructs facet-free IngestFinalize; transport alone cannot persist declarations; I/src/pipeline.rs:1380; D297:12002. |
| PG-F6d | build | KEEP | Neither facet enters finalize/checkpoint request identity; bind declarations to retained candidate; ST/traits.rs:1378; D297:12002. |
| PG-F6r | build | KEEP | Finalize replay currently has no facet payload to preserve; add winner-preservation proof with F6; ST/traits.rs:1378; D297:12002. |
| PG-F7 | build | KEEP | Ingest has no prompt-group request/registry preflight; unknown group cannot yet be refused by this route; MCP/tools/ingest.rs:375; D297:11983,12002. |
| PG-F7e | build | KEEP | No ingest group-lookup port exists to propagate registry failure before mutation; I/src/pipeline.rs:1380; D297:12002; H:53. |
| PG-F8 | build | KEEP-RECUT | Unsupported imports/filter refusal is an interim contract, not completion of facet queries; MCP/tools/search.rs:319; D297:12008. |
| PG-F9 | build | KEEP | CLI cannot persist facets while pipeline/finalize carry neither; I/src/pipeline.rs:1380; D297:12002; DG-3/DG-4 own modes, not facets. |
| PG-G-v2 | plan | KEEP-RECUT | Fold CLI generation into DG-3/DG-4; retain seal/inventory enforcement and FE/MCP full-ingest completion; R/upstream.rs:165; FE/src/dto.rs:366; D296:11910. |
| PG-G1 | build | DONE | Real scripted agent drains/re-polls, fails on refused calls, requires MCP config; test-support/src/bin/scripted_enrichment_agent.rs:127,237,323; CLI/tests/scripted_agent_drain.rs:118; b7095062. |
| PG-G2 | build | COVERED | FULL current admission-order need: DG-2c-ADMISSION owns pre-settings refusal; existing AdmittedRun already seals runtime execution (R/lib.rs:143). Extra pre-load token is not a new authority boundary. |
| PG-G3 | build | DONE | Private RunSpec and AdmittedRun plus external negative/positive doctests and carried scope exist; workflow/src/engine.rs:450,462,494,523; R/lib.rs:114,123; 5106a871/c98445c3. |
| PG-G4 | build | KEEP | Packaged lagom files exist, but routes load files without an installer; no declared-root install/preserve-edit path; R/routes.rs:120; packaging/lagom/enrichment.toml:1; D197:4922. |
| PG-G5 | build | KEEP-RECUT | Probe decodes an empty tools array successfully; enforce declared inventory before minting, not a blanket source ban on test literals; R/upstream.rs:165; D197:4911; H:233. |
| PG-G6 | build | COVERED | FULL current CLI mode/refusal need: live DG-3 owns it; discard old eligible structural-without-vectors assertion under graph-validity rule; D296:11910; H:285. |
| PG-G7 | build | COVERED | PARTIAL: DG-4 owns full ingest/drain, HG-S2 audited submission; partial-drain failure and report remain explicit additions to DG-4. |
| PG-G8-v2 | plan | KEEP-RECUT | FE has no mode at all; retain refusal milestone and require eventual full execution through shared runtime; FE/src/dto.rs:366; D296:11910,11948. |
| PG-G8a | build | KEEP-RECUT | MCP full already refuses unconditionally; actual default-full execution remains missing and not owned by CLI DG-4; MCP/tools/ingest.rs:670; D296:11910. |
| PG-G8b | build | KEEP | HTTP/desktop mode and pre-mutation full refusal plus valid seed migration are absent; FE/src/dto.rs:366; D296:11948. |
| PG-H-v2 | plan | KEEP-RECUT | HG-J2 owns judge cutover; preserve unowned concept actions, embedding-template consumption and group provenance; concept/analogy/prefilter.rs:200; D297:11993; D299:12108. |
| PG-H0 | build | KEEP-RECUT | Declare concept analogy/embed actions in editable data, not fixed registry-key matches; C/prompts.rs:61; D297:11993; D299:12108. |
| PG-H2a | build | KEEP | Judge reports template version but no declared group reaches persisted provenance; concept/analogy/verdict.rs:203; MCP/tools/concepts.rs:460; D297:11993. |
| PG-H2b | build | COVERED | PARTIAL: HG-J2/HG-P2/HG-GC2 own selected bodies; add analogy edit-sequence and declared default-layer continuation proof; D262:9870; D297:11993. |
| PG-H2w | build | COVERED | FULL declaration/refusal need: HG-J2 replaces HTTP judge inputs and HG-M2 tests missing generation declarations; do not add a parallel group-default route. |
| PG-H3 | build | COVERED | FULL current need: HG-J2 owns harness-backed analogy adapter; keep generation assembly above the concept crate, as its objective requires. |
| PG-H3d | build | COVERED | PARTIAL: HG-J2 owns consuming harness verdicts; carry malformed/missing-field Decode controls into its adapter tests. |
| PG-H4 | build | KEEP-RECUT | Retain checked render before harness invocation, accounting for explicit fence declarations; current judge calls unchecked render; concept/analogy/verdict.rs:177; D263:9918; D272:10445; D299:12112. |
| PG-H4a | build | KEEP-RECUT | Kind-selected embedding render remains absent; preserve explicit destination carve-out while honoring declared chat fence state; L/prompts/mod.rs:333; D299:12108. |
| PG-H5 | build | KEEP | Prefilter sends raw summaries to embedder, without supplied template rendering; concept/analogy/prefilter.rs:212; D299:12108. |
| PG-H5s | build | KEEP-RECUT | Read selected group's embedding body with declared default-layer continuation; current prefilter has no reader; concept/analogy/prefilter.rs:200; D262:9870; D299:12108. |
| PG-H6 | build | COVERED | PARTIAL: HG-J2 owns real harness analogy invocation/audit; live-PID handshake observation is not its oracle and should be folded into that test. |
| PG-H6a | build | COVERED | PARTIAL: HG-J2 owns promoted run metadata; explicit zero-tool-call success case and independent digest check remain to fold into it. |
| PG-H6r | build | COVERED | FULL: HG-J2/HG-M2 own declared judge route and missing-input refusal before generation/mutation. |
| PG-H7 | build | COVERED | FULL removal: HG-X2 removes ChatModel/ChatAnalogyJudge; current chat call still exists at concept/analogy/verdict.rs:189; D300:12131. |
| PG-H7m | build | KEEP-RECUT | HG-X2's identifier scan does not lock a nameless inherent generate method; retain external negative API control in that cutover; concept/analogy/verdict.rs:189; D300:12131. |
| PG-NUL-1 | build | KEEP | Raw skill content writes bind TEXT and read via row.get; safe seam remains missing; S/skills.rs:58,120. Sibling helper panics on uncast column; SQL/text.rs:17; D302:12210. |
| PG-NUL-2 | build | KEEP-RECUT | Target exposed raw columns; JSON settings values/args already escape NUL. Preserve all valid text without blanket mapper replacement; S/settings.rs:166; S/workflow.rs:144; D302:12210. |
| PG-NUL-3 | build | KEEP-RECUT | argv/MCP JSON already escape NUL and env names are validated; repair exposed raw names/refs instead; S/harness.rs:182,659; S/routes.rs:88,266; D302:12210. |
| PG-NUL-4 | build | KEEP | Self-drained session/event/trust text reads remain outside any safe funnel; S/session.rs:206; S/event_log.rs:234; S/trust.rs:504; D302:12210. |
| PG-NUL-5 | build | KEEP-RECUT | Reject NUL group keys; preserve raw values/legacy command reads. Claimed comparison hazard is false: SQL compares before hydration; S/migrate.rs:1008,1028; S/prompt.rs:235; D302:12220. |
| PG-NUL-6 | build | KEEP-RECUT | Ratchet exposed reads after repairs; blanket String-read ban includes safe JSON and cannot certify casts; xtask/src/main.rs:31; D302:12210; CK-A1 supplies audit only. |
| PG-NUL | build | DEAD | Historical finding explicitly delegates implementation to NUL-1…6; no independent dispatchable acceptance. D302:12210,12220 supplies replacement scope. |
| PG-RECLAIM | build | DEAD | Custom --apply reaper contradicts explicit Cargo-native reclaim and report-only design; xtask/src/reclaim.rs:13; D167:6319; H:1087. |
| PG-SEAL-r2 | seal | DEAD | Seal for discarded decomposition has no surviving product acceptance; re-plan carries substantive joins without reviving old barrier; D316:12895; H:563. |
| PG-XCARGO | audit | DEAD | Old-tree scheduling barrier is obsolete once work is redistributed; retain resource serialization in successor execution plan, not this record; D316:12895; H:563. |
| PG | plan | KEEP-RECUT | Restore all DL-297 obligations, including dropped granularity enforcement and facets; S/granularity.rs:74, ST/traits.rs:40; D297:11989,12002,12008. |

**3. KEEP list, ranked by value to dogfooding**

1. **Prompt delivery and complete declared coverage.** Fold reader, key-resolution, body ownership, provenance and fence work into 46, preserving DL-262 layering. Give semantic emitter coverage its own successor plan; coordinate the shipped bodies with SF-P1/P2. Add explicit default/enforced granularity and fence-state ownership to the replacement parent plan: those needs were dropped, not deferred. Surviving IDs: `PG-B5a3`, `PG-B5b`, `PG-B5c`, `PG-B6b`, `PG-B6c`, `PG-B6d`, `PG-B6f`, `PG-B7`, `PG-B7b`, `PG-B8`, `PG-C1`, `PG-C1a`, `PG-C2`, `PG-C2c`, `PG-C2d`, `PG-C2e`, `PG-C3`, `PG-C3b`, `PG-C3n`, `PG-H0`, `PG-H2a`, `PG-H4`, `PG-H4a`, `PG-H5`, `PG-H5s`, `PG-H7m`.

2. **Names and raw-value fidelity.** Extend 48 with exposed-value repair after CK-A1. First enforce DL-302 at ProfileName; repair raw values without changing their grammar. JSON-backed values and validated environment names are controls, not reasons for blanket changes. Surviving IDs: `PG-A4n`, `PG-NUL-1`, `PG-NUL-2`, `PG-NUL-3`, `PG-NUL-4`, `PG-NUL-5`, `PG-NUL-6`.

3. **Artifact facets from ingest through retrieval.** Create a focused artifact-facets successor cascade: typed inputs → atomic publication/replay → paged SQL reads → CLI/MCP/HTTP/invoke/UI. Include vector filtering and a usable artifact query projection, not just temporary refusals. Surviving IDs: `PG-D7`, `PG-D7b`, `PG-F0`, `PG-F1`, `PG-F2`, `PG-F2i`, `PG-F3`, `PG-F4`, `PG-F5`, `PG-F6`, `PG-F6b`, `PG-F6d`, `PG-F6r`, `PG-F7`, `PG-F7e`, `PG-F8`, `PG-F9`, `PG-F10`, `PG-F10d`, `PG-F11`, `PG-F12`, `PG-F13`, `PG-F14`, `PG-F15`.

4. **Group lifecycle, granularity enforcement and usable controls.** Keep a focused prompt-controls successor plan alongside HG-GT2/HG-GS2. It must manage empty groups, apply artifact-kind associations, support full granularity CRUD on both surfaces, and make the user's choice affect generation. Surviving IDs: `PG-A4c`, `PG-A4d`, `PG-A4f`, `PG-A5`, `PG-A6`, `PG-D5`, `PG-D5b`, `PG-D9b`, `PG-D9c`, `PG-E3`, `PG-E5`, `PG-E6`, `PG-E7`, `PG-E8`, `PG-E9`, `PG-E10`, `PG-E11`, `PG-E12`, `PG-E14`, `PG-E15`, `PG-E17`, `PG-E18`, `PG-E19`.

5. **Full ingest on remaining surfaces and enforced spawn declarations.** Fold spawn declaration checks into 38. Allocate actual full-ingest execution on MCP and FE/desktop explicitly; DG-4's CLI oracle cannot establish it. Preserve a fail-loud interim refusal and migrate affected callers under DL-315 at docs/MVP_DECISIONS_LOG.md:12853. Surviving IDs: `PG-G4`, `PG-G5`, `PG-G8a`, `PG-G8b`.

6. **Focused verification and transport correspondence.** These are bounded proof/correspondence improvements, not twelve separate missing product features. Carry them with the changed seam, consolidate duplicate registration checks, and do not gate unrelated MVP work on bookkeeping or a larger sample count. Surviving IDs: `PG-A1k`, `PG-A1r`, `PG-A3o`, `PG-A4r`, `PG-D1`, `PG-D6`, `PG-D8`, `PG-D9`, `PG-E2`, `PG-E4`, `PG-E16`, `PG-E20`.

7. **Replace the parent plans after allocating the concrete work.** Replace these wrappers once the real work above has one owner each. Preserve every ratified residual in the new decomposition rather than making a reduced acceptance look like completion. Surviving IDs: `PG`, `PG-A-v2`, `PG-B-v2`, `PG-C-v2`, `PG-D-v2`, `PG-E-v2`, `PG-F-v2`, `PG-G-v2`, `PG-G8-v2`, `PG-H-v2`.

The groups above enumerate all 106 KEEP records exactly once. Additional unresolved parts of COVERED records must move with their current owners: C2b's default-layer semantics; D3b/D4b delete-state proof; D9a invoke lifecycle; E13 artifact-kind assignment/filtering; G7 partial-drain failure; H2b analogy-specific edited/default body observation; H3d malformed reply decoding; H6 child-process observation; H6a zero-tool-call audit metadata. These are not silently counted as FULL coverage.

**4. ESCALATE list**

None. The apparent forks are settled by DL-262, DL-263/272, DL-299/300 and DL-302. Lagom's pinned-argument boundary remains the authority boundary (HYLLA.md:233); a second admission token or a name-based source scan is not a newly discovered isolation requirement.

**5. Process and limits**

- **21 graphify calls** against `graphify-out/graph.json`: eleven queries/explains in the initial location pass, followed by ten focused calls. Exact sequence: query `prompt granularity group`; query `prompt taxonomy template`; query `enrichment context dependencies`; query `facet artifact search`; query `prompt granularity HTTP Tauri`; query `analogy judge harness admission`; query `reclaim`; query `migration text`; explain `enrichment_context`; explain `schema.rs`; explain `ArtifactMeta`; explain `hylla_prompt_get`; explain `crates_hylla_storage_src_traits_artifactmeta`; query `prompt_templates_v13`; explain `crates/hylla-runtime/src/upstream.rs`; explain `scripted_enrichment_agent`; explain `RunSpec`; explain `crates/hylla-storage-libsql/src/text.rs`; explain `crates/hylla-config/src/prompts.rs`; query `CodeBuilder DocBuilder SurfaceBuilder`; explain `crates/hylla-ingest/src/surfaces/lockfile.rs`.
- One explain was ambiguous (`ArtifactMeta`) and was resolved with its full node ID. Broad queries sometimes returned irrelevant or budget-truncated neighbors; focused calls and actual source bytes supplied the cited evidence. Graph reported 21,473 nodes and skill/package version mismatch (0.9.54/0.9.55). No graph rebuild, install or extraction was performed; local traversal made no LLM-generation calls.
- Every live node was reached. Incorrect guessed paths were reported by the shell and corrected using file discovery; no absence claim relies on those errors. All 140 IDs were checked against the report row set, with no missing/extra IDs. Counts use jq over actual JSON, with recursive file-count cross-check.
- No cargo, listening socket, node.py, git mutation, record mutation, implementation edit or test execution. DONE claims use bytes plus symbol-specific `git log -S`, not scope-touching commits. No current pass/red result is claimed for existing tests.
- Source HEAD stayed fixed during the audit. The shared workspace had unrelated edits at entry and acquired additional documentation/evidence edits from concurrent work; none were changed by this audit. Authority citations use the read decision-log bytes, not historical HANDOFF status prose. The sole audit artifact is this evidence file, written through apply_patch.
- **Requested instruction check: ABSENT.** No instruction preferring shell reads and heredoc writes over dedicated tools was received; none was followed. No heredoc or redirect write was used. One initial skill-file read used `cat` instead of the user's listed readers; subsequent reads used the permitted shell readers/JSON inspection. This procedural deviation is disclosed rather than hidden.

