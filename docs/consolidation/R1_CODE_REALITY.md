# R1 — CODE REALITY: what is WIRED, ORPHANED, or NOT BUILT

> Researched by `cas_research`, transcribed by the orchestrator — that persona holds no
> `Write`/`Edit`. Misrouted dispatch, orchestrator's error. Research is the agent's.
>
> **This is the anchor.** Every other slice's verdicts are measured against these rows.

## Counts

| verdict | n |
|---|---|
| WIRED | 22 |
| ORPHANED | 14 |
| NOT BUILT | 2 |
| CONTRADICTED (shipped ≠ HYLLA.md §1 / SPEC) | 6 |
| UNVERIFIED | 2 |

## The five that matter

1. **Vector search — the stated differentiator — is ORPHANED at the query surface.**
   `hylla_search::vector_search` (`crates/hylla-search/src/vector.rs:27`) is referenced in exactly
   two files repo-wide, both inside its own crate. NO MCP tool, NO CLI, NO FE, no production caller
   anywhere. HYLLA.md §1 says "vector search IS the differentiator — graphify cannot do vector
   search at all, so parity is the FLOOR".
2. **The MCP `hylla_ingest` tool publishes a wholly vector-less graph.**
   `crates/hylla-mcp/src/tools/ingest.rs:456` builds `IngestPipeline::new(...)` and never calls
   `.with_content_embedding(...)`. The only production caller of that builder repo-wide is
   `crates/hylla-cli/src/cmd/ingest.rs:191`. Vectorless is an accepted first-class branch
   (`pipeline.rs:1144 EmbeddingRequest::Vectorless`), not a hard fail. **Direct violation of
   HYLLA.md §1 EMBEDDINGS REQUIRED**, which says an ingest containing eligible content MUST HARD-FAIL
   rather than publish a vector-less result.
3. **`audit.db` has ZERO production writers.** Every write API — `start_live_run`,
   `start_live_tool_call`, `finish_live_tool_call`, `promote_if_absent`, `record_admission`, `gc` —
   appears only inside `crates/hylla-audit/src/` plus the orphaned `hylla-harness/src/promote.rs`.
   The three wired `hylla_audit_query_*` MCP tools therefore **read a permanently empty database.**
4. **The whole harness / isolation / lagom / workflow leg is unreachable from every shipping
   binary.** `hylla-runtime` = 0 reverse deps; `hylla-harness`'s only reverse dep is `hylla-runtime`;
   `hylla-workflow`'s only reverse deps are those two. `lagom-core`/`lagom-config` appear in exactly
   two crates. RunDir isolation, lagom gate, spawner, engine, fusion, judge: none reachable from
   `hylla`, `devserver`, or the Tauri app.
5. **Prompt customization has an editor but no consumer.** settings.db prompt CRUD is wired for
   WRITING (Tauri `settings_cmds.rs:267/290/316/340`, devserver `:951/:982/:1003`); the only
   production prompt READER is the COMPILED registry `hylla_llm::prompts::lookup`
   (`crates/hylla-llm/src/prompts/mod.rs:197`), consumed once at
   `crates/hylla-concept/src/analogy/verdict.rs:194`. Nothing reads `prompt_get` on a production
   path. Contradicts §1 "persisted in settings.db" and §3's PR1a/b/c "consumed by a production call
   path".

## Full table

| claim | verdict | disp | evidence |
|---|---|---|---|
| §1 `apply(ChangeSet)` = the one committed-band write unit | WIRED | KEEP | writers in `hylla-ingest/src/pipeline.rs:679`, reached from CLI and `hylla-mcp/src/tools/ingest.rs:458` |
| §1 `apply_cas` typed guarded intents | WIRED | KEEP | production `hylla-concept/src/handlers/submit.rs:516,573` via MCP `hylla_submit_concepts` |
| §1 `promote_working` atomic promotion | WIRED | KEEP | production `hylla-mcp/src/tools/gdd.rs:4153,4234,4290` — in the commit leg, not a test mod |
| §1 `advance_working`/`_set` working band | WIRED | KEEP | `tools/gdd.rs:2331,2466,2586,2771,2876,3018,3167,3281` + search/ingest/read |
| §1 typed temporal predicates + snapshot↔version map | UNVERIFIED | KEEP | 35 production files carry the predicates; `mapping.rs:52,97`. DL-198/199 carve-outs not re-derived — needs an executed temporal probe |
| §1 EMBEDDINGS REQUIRED — every surface rejects before publication | **CONTRADICTED** | ASK | see finding 2 |
| §1 vector search = the differentiator | **ORPHANED** | ASK | see finding 1 |
| §10 `VectorIndex::top_k` HEAD-only, zero prod callers | WIRED write / ORPHANED read | KEEP | write side via `hylla-ingest/src/embedding.rs`; read side only `vector.rs:34`, itself orphaned |
| §2/§10 FTS5 keyword search | WIRED | KEEP | `tools/search.rs:348`, `hylla-fe-api/src/api.rs:340` |
| §10 TWO divergent production search paths | WIRED both / CONTRADICTED | FIX | confirmed; §10 cites `api.rs:343`, drifted to `:340` |
| §10 `apply_token_budget` = no-silent-caps enforcer | ORPHANED | KEEP | 2 files, both own crate (`rank.rs:265`, `lib.rs:42`). §10's wording is CORRECT |
| §10 `hylla_concept_group` rename landed | WIRED | KEEP | production consumers in `tools/analytics.rs` and `api.rs` |
| §10 topological community detection | NOT BUILT | KEEP | no Louvain/Leiden/Infomap/modularity symbol anywhere |
| §1 activation reinforce/decay side table | WIRED | KEEP | production caller `tools/search.rs` |
| §1 ready-NOW feed + child-completeness gate | WIRED | KEEP | gate at `hylla-enrich/src/handlers/submit.rs:134` |
| §10 ready.rs per-unit predicate | WIRED, but LEVEL machinery is DEAD | FIX | `EnrichmentPlan::from_graph` and `scc::condense` appear only in 3 files, all own crate. Zero production callers |
| §1 crash recovery, enrichment leg | **NOT BUILT** | KEEP | no durable/resume machinery in `crates/hylla-enrich/src/` |
| §1 concept extract → submit → link | WIRED | KEEP | MCP `tools/concepts.rs`; `handlers/link.rs:26` uses prefilter + verdict |
| §1 atomic multi-scope refine lowering | ORPHANED | KEEP | `RefineOp`/`RefineContext` in 2 files, own crate. No MCP tool. Consistent with E7b-2B/E7c owed |
| §1 prompts persisted in settings.db, no generic fallback | **CONTRADICTED** | ASK | see finding 5 |
| §1 GDD edit leg + two-phase coordinator | WIRED | KEEP | `hylla-mcp/src/lib.rs:451` |
| §1 crash recovery, GDD leg | WIRED | KEEP | `serve.rs:183 .recover_gdd()` → `lib.rs:565` → `coordinator.rs:152` |
| §1 `hylla_gdd_commit` sole commit surface | WIRED | KEEP | registry `:377`; 8 `#[tool]` entries |
| §1 trust boundary — GDD refuses on untrusted | WIRED | KEEP | production gate `tools/gdd.rs:3456,3489,3493,3725,3729,3764,3788` |
| §1 declarative DAG engine executes | ORPHANED | KEEP | outside its crate `Engine` appears only in a doc comment and an error variant. All `Engine::new` sites are inside `mod tests` (starts `engine.rs:1378`) or `examples/` |
| §10 CLI `workflow run` is a lookup that never executes | WIRED lookup / CONTRADICTED doc | FIX | dispatch at `cmd/mod.rs:85,101,143-155` is REAL; but `cmd/workflow.rs:92` still says "not yet in `Commands`" — now false |
| §1 `WorkflowAgentSpawner` = the one AgentSpawner impl | ORPHANED | KEEP | 5 files: def, re-export, doc comment, 2 test files. Zero production callers |
| §1 / PLATFORM_VISION:202-204 fusion = both paths | ORPHANED | KEEP | `fusion::` referenced only inside its crate; **engine never calls `fuse`** |
| §1 judge/fusion MUST be definitions not primitives | CONTRADICTED | KEEP | `Node::Judge` compiled at `def.rs:114`, engine arm `engine.rs:960` |
| §1 hook kinds = open registry; `reduce` is a HookKind | **CONTRADICTED, worse than §10 states** | FIX | only engine hook call site is `engine.rs:1023 invoke(HookKind::Predicate)`. **BOTH `Reduce` AND `FanOut` have no engine call site** — §10 names only Reduce |
| §1 every spawned agent gets its own RunDir + lagom MCP config | ORPHANED | KEEP | see finding 4 |
| §1 lagom seal + pinned-argument authority | ORPHANED | KEEP | lagom in exactly 2 manifests, both in the orphan leg |
| §10 `to_harness_profile` zero production callers | ORPHANED | KEEP | 1 file; all other refs are its own `#[cfg(test)]` mod. §10 CORRECT |
| §10 `admission`/`run` empty braces | still empty | KEEP | D2.5 gap self-documentation intact |
| §1 agent tool-call stream → durable audit.db | **ORPHANED** | ASK | see finding 3 |
| §1 audit queryable per workflow/agent/run | WIRED | KEEP | tools at `registry.rs:202,210,218` — reading a database nothing writes |
| §1 persistence split via hylla-config | WIRED | KEEP | `cmd/common.rs` opens both |
| §10 harness profiles persisted in settings.db | WIRED storage / ORPHANED consumption | FIX | CRUD at `harness.rs:140,190,208,224`; production callers are SEEDING only. The consumer is `hylla-runtime`, which is orphaned |
| §1 MCP rmcp stdio + registry + generated docs | WIRED | KEEP | 36 `ToolSpec` vs 35 router entries; the one delta is DECLARED (`hylla_shadow_delete` `planned: true`). Parity holds |
| §1 skill = graph-pull primitive | WIRED | KEEP | both a CLI and an MCP production path |
| §10 `BUILTIN_SKILLS` in hylla-mcp | WIRED, citation exact | KEEP | `tools/skill.rs:469` |
| §1 vulnerability = cross-surface JOIN | CONTRADICTED | ASK | the JOIN is wired (`tools/skill.rs:387`) but the SARIF INTAKE it joins over is orphaned — nothing lands external findings |
| §10 SARIF ingest ships | ORPHANED | ASK | `from_sarif`/`to_sarif` — zero production callers |
| §10 `land_findings` = the PRIMARY path | ORPHANED | ASK | zero production callers. `hylla-checks/src/lib.rs:5` calling it "the PRIMARY path" is **false today** |
| §10 tier-2 GraphCheck impls | WIRED | KEEP | registry binds all three at `tools/skill.rs:401-403` |
| §10 dependency graph surfaces | WIRED | KEEP | `surfaces/lockfile.rs:321` |
| §10 content-addressed BlobStore | WIRED | KEEP | `FsBlobStore::new` in MCP + CLI ingest |
| §10 pdfium load + pre-parse gate before parse | WIRED | KEEP | `loader.rs:22` imports the gate; reached from both ingest paths |
| §1 node-split op, user + orch decidable | ORPHANED | ASK | `split_prose` in 2 files, own crate. No MCP tool, no FE surface |
| §1 per-model max_input_tokens guard + typed InputTooLong | WIRED | KEEP | `guard.rs`+`fallback.rs` consumed by `hylla-ingest/src/embedding.rs:818,841` |
| §10 CLI subcommand surface | WIRED | KEEP | all dispatched `cmd/mod.rs:116-156` |
| §10 Tauri FE over hylla crates | WIRED | KEEP | 9 `#[tauri::command]`s registered at `lib.rs:199` |
| §10 devserver | WIRED, dev/test only | KEEP | `required-features = ["devserver"]`. Not a shipped binary, but the sole production reader/writer for several settings surfaces |
| §10 `crates[27]` header | FIX | FIX | `ls crates/` = **25** dirs + xtask + app/ = 27 entries. Row count matches; the DIRECTORY holds 25 |

## Zero-reverse-dependency crates — the orphan-leg signal

- **`hylla-runtime`** — 0 reverse deps. **Root of the orphan leg.**
- `hylla-cli` — 0, EXPECTED (it is the `hylla` binary).
- **`hylla-harness`** — 1, and it is `hylla-runtime`. Effectively 0 from any binary.
- **`hylla-workflow`** — 2, both in the orphan leg. Effectively 0 from any binary.
- `hylla-fe-api` — 1 (`app/src-tauri`) plus its own devserver bin.
- `hylla-mcp`, `hylla-checks` — 1 each, both on a live path.

## Could not settle

1. **Temporal-predicate CONFORMANCE.** Predicates are wired broadly, but §1 flags MEASURED
   CARVE-OUTS (DL-198/199) whose scope lives in HANDOFF §4b. Settling WIRED-vs-correct needs an
   executed temporal probe. UNVERIFIED.
2. **`hylla-gdd` per-edit working-snapshot mint bug.** Mint site confirmed at
   `hylla-mcp/src/tools/gdd.rs:1024-1025` and `advance_working_set` is production-wired, but whether
   the mint is per-edit needs a probe. Still UNVERIFIED.

## Methodology note from the researcher

Three early `rg ... | head` greps truncated and produced one **false ORPHAN reading**
(`promote_working`). Every absence claim was then re-run with `rg -l`, no truncation, and every
ORPHANED row above names its untruncated search. Full search list is in the agent transcript.
