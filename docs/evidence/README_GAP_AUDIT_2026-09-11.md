VERDICT: AUDITED · 232 user-facing items · 207 missing · 13 wrong · 12 correct

# README gap audit

Audit target: `README.md` at working-tree HEAD `084fd1ac852c0513e0c936612c45278c924d284f`, under `/Users/evanschultz/Developer/hylla/hylla/main`.

The README does not give a user enough information to configure or operate the implementation. Its five planned-setting bullets preserve useful decisions, but omit most declarations and several immediate limits. The most consequential corrections are:

- Full ingest is the default **and currently refuses**; `embeddings` is the productive explicit mode. Ordinary structural-only ingest is still blocked for embedding-eligible input.
- MCP vector search **is implemented**. It needs an explicit neighbor count and only supports HEAD without keyword filters, ranges or cursors.
- Current GDD edits live files. Graph shadow tools do not implement the planned paired worktree/file-copy lifecycle.
- Ingest still cleans GDD working rows before candidate work. The ruled default refusal and transactional cleanup override are not implemented.
- Re-ingest is not an unchanged-content check. It can replace summaries and repeat embedding work.
- Keyword fields are accepted but ignored; FTS language filtering refuses. Keyword result pages have a compiled size of 20, with ranking within each page.
- Model, provider, timeout, tokenizer, batch, ranking and filesystem declarations need actual keys, defaults, precedence and restart guidance.
- Stored prompts, groups, granularity and harness declarations do not imply that generation honors them. Several complete user paths remain unbuilt.
- Concept identity is an exact sense ID; identical slug text does not force identical meaning.
- Universal original-byte blob retention, token-aware skills, complete harness generation, and universal cap reporting are stronger than the implementation.

## Method, counting, and evidence limits

**Graphify first: 8 successful `graphify query` calls, 0 `explain` calls**, all explicitly against `graphify-out/graph.json` (21,488 nodes). Queries preceded byte inspection of their code areas. Queries and budgets:

1. Config/settings/CLI/MCP declarations — 2,500 tokens; 313 nodes found, 87 shown.
2. Model/embedding resolution, SettingsDb/AgentProfile/tool registry — 1,600; 588 found, 51 shown.
3. SpawnerComposition/run_admitted/HookCaps/CompositeLibrary/EventName — 1,200; 222 found, 38 shown.
4. PromptGroup/ProfileName/template/granularity resolution — 1,200; 380 found, 38 shown.
5. ChunkParams/split policy/BoundedEmbedder/PdfGateCaps/repo walk — 1,200; 448 found, 37 shown.
6. link_corpus/shadow copy/GDD commit — 1,200; 287 found, 37 shown.
7. xtask/CI/workspace/bage relationships — 800; 432 found, 27 shown.
8. SkillDef/hooks/retractions/thresholds/fence/web — 900; 784 found, 28 shown.

Every graph result was budget-truncated; it was used for discovery, **not as exhaustive coverage or proof of absence**. Current Rust/TypeScript/schema bytes decide implementation status. Graphify reported a skill/package version mismatch; no graph rebuild or installation was performed.

The DL heading inventory was screened through **DL-322**, including out-of-order entries and lettered amendments; substantive product rulings were read and resolved by **DL number and explicit amendment**, not file order or a heading's historical assertion. HYLLA §1 supplies the requirement, not evidence of shipping. SPEC and DEFERRED were checked for scope and contradictory older clauses. The precedence map below records the material resolutions.

An inventory item is one independently useful declaration, behavior, refusal or limit. A jointly required tuple or one named tool's related operands may occupy one row; independent config leaves get separate rows. The count is of inventory rows, **not sentences, DLs, database columns, or MCP tools**. All rows receive exactly one README verdict: **MISSING** (no usable explanation), **WRONG** (related prose materially misleads, including missing current restrictions), or **CORRECT** (the stated scope/status is accurate). Additional editorial findings below are not counted again.

**SHIPPED** means implemented in these source bytes with the stated reachable surface; it does not certify a distributed release or a successful live run. **DESIGNED** means the claimed user control/contract is not complete. Where storage or a library exists, that piece is named explicitly. Post-MVP is always identified separately; unbuilt does not automatically mean deferred.

No builds, Cargo commands, test runs, provider calls, listening sockets, database mutations, or Git mutations were performed. CLI help was audited through clap declarations, including default/value parsers and the existing rendered-help tests; no binary was executed. Negative findings are bounded to the named sources, registrations and inspected production callers. This is a source audit, not runtime conformance certification.

## Evidence index

Inventory references below use these short source groups. Line numbers identify byte anchors, not immutable links; paths are relative to the repository root.

| Ref | Inspected authority and implementation anchors |
| --- | --- |
| C1 | `crates/hylla-config/src/`: `lib.rs`, `layers.rs:20–150`, `cascade.rs`, `models.rs:75–240,549–700`, `providers.rs:298–445`, `batch_budget.rs:32–65`, `weights.rs:49–55,125`, `data_dir.rs:109–315`, `git_identity.rs:23–65`, `workflow_run.rs:36–110`, `ingest.rs:18–45`, `pdf_gate.rs:41–120`, `prompts.rs:58–250`, `thresholds.rs:20–65`, `log_directive.rs`. |
| C2 | `crates/hylla-cli/src/cmd/`: `mod.rs:44–125`, `common.rs:47–220`, `ingest.rs:56–340,422,655`, `serve.rs:36–220`, `trust.rs:44–75`, `lsp.rs:33–60`, `retraction.rs:47–67`, `skill.rs:44–56,238–330`, `workflow.rs:45–83,175–267`, `capability.rs:23–90`, `data.rs`, `config.rs`. |
| C3 | `crates/hylla-settings/src/`: schema `migrate.rs:46,72–185,278–320,367–449,531–631,1206–1255`; `harness.rs:712–780`; `routes.rs:1–180`; `prompt.rs:48–175`; `prompt_group.rs`; `granularity.rs:1–150`; `profile_name.rs:330–376`; `composite.rs`; `lsp.rs`; `trust.rs`; `session.rs`; usage-skill/settings/workflow CRUD. |
| C4 | `crates/hylla-mcp/src/registry.rs:134–453` and `lib.rs`; `authority.rs`, `authority_gate.rs`, `scope.rs:20–120`, `filter.rs`; tools `search.rs:343–395`, `read.rs:23–90`, `link.rs:63–126`, `analytics.rs:26–192`, `settings.rs:95–239`, `audit.rs`, `skill.rs:734–842`, `enrich.rs:240–478`, `concepts.rs:394–614,801–890`, `ingest.rs:330–408,698–794`. |
| C5 | `crates/hylla-ingest/src/`: `pipeline.rs:69–82,854–883,942–1045`; `embedding.rs:451–489,548–624,772–850`; `builder/chunk.rs:43–134`; `walker.rs:53–80`; `skiplist.rs:16–82`; `router.rs:20–56`; `runner.rs:90–104`; `builder/code.rs:649–727`, document builders, eviction inventory, `git.rs`, retraction parsing/apply. Also `crates/hylla-llm/src/token_counter.rs:30–85`, `openai_compat.rs:30–124`, `bounded.rs`, guard/fallback/batch modules. |
| C6 | `app/src-tauri/src/settings_cmds.rs:112–150,221–395,505–576,643–817`; `lib.rs:246–350`; `hylla.rs`; `app/src/settings/` panels; `app/package.json`; `crates/hylla-fe-api/src/api.rs`, `dto.rs:249–262,366–382`, development client/server declarations. |
| C7 | `crates/hylla-doc/src/loader.rs:158–185`, `gate.rs`; `crates/hylla-enrich/src/handlers/{context,ready,submit}.rs`, policy/plan; `crates/hylla-llm/src/fence.rs`, `prompts/mod.rs:33–70,400–482`, `prompts/render.rs`. |
| C8 | `crates/hylla-mcp/src/tools/gdd.rs:1275–1338,1408–1494,1524–1721` and execution/gate functions; `tools/shadow.rs:164–232,287–380` and merge implementation; `crates/hylla-gdd/src/` coordinator/reingest/WAL. |
| C9 | `crates/hylla-runtime/src/{lib,routes,admission}.rs`; `crates/hylla-harness/src/{profile,defaults,rundir,seed,settings_boundary,spawn,gate,workflow}.rs` and adapters; `crates/hylla-workflow/src/def.rs:43–160`, validation/selectors/hooks/event/composite loading; `hooks.rs:95–175`; `definitions/composites/{judge,fusion}.json`. |
| C10 | `crates/hylla-storage-libsql/src/schema.rs:50–118,300–337`, `reconcile.rs:350–398`, `ingest_checkpoint.rs`, apply/promote/advance/vector and `search.rs:103–113,158–212`; `crates/hylla-model/src/` node, edge, snapshot/version/identity types. |
| C11 | `crates/hylla-search/src/rank.rs:145–147,203–240`, `keyword.rs:56–90` and vector/navigation/analytics; `crates/hylla-skill/src/skilldef.rs:56–117`, `lib.rs:177–190,300–320`; `crates/hylla-concept/src/` sense resolution/submit/link; `crates/hylla-checks/src/sarif_ingest.rs`, dependency joins. |
| C12 | `crates/hylla-audit/src/model.rs:288–303`, `lib.rs:701`, admission lookup and migrations; harness promotion/query integration. |
| C13 | `Cargo.toml:1–12`, `crates/hylla-cli/Cargo.toml`, `xtask/src/main.rs:1–26,74–155`, `app/package.json`, `crates/hylla-log/src/lib.rs:33,138–206`; test doubles at `hylla-ingest/src/embedding.rs:1285`, `hylla-llm/src/bounded.rs:55`. |

## Inventory

Each table states the present setting surface separately from the intended one. “No default ratified” is intentional: the README should not invent a number or key for an unbuilt control.

### Configuration, persistence, and installation

| ID | What users can declare or must know | Where | Default / refusal / limit | Implementation state | README | Evidence |
| --- | --- | --- | --- | --- | --- | --- |
| U001 | The declarations-first promise; editable defaults and loud enforcement | Definitions, settings, config and runtime | User owns policy; defaults may be overridden | DESIGNED: several compiled policies and disconnected declarations remain | MISSING | HYLLA §1; DL-157/197/304; C1/C6/C9 |
| U002 | Source installation and scope of the build | Root Cargo workspace; separate desktop app | Source build; no registry installation documented as available | SHIPPED: source manifests; release distribution is not proved by local bytes | WRONG | README 15–20/171–182; Cargo.toml:1–12; RM37 |
| U003 | Global --config path | CLI, explicit TOML path | Absent: defaults plus environment; no automatic hylla.toml discovery | SHIPPED | MISSING | C1/C2 |
| U004 | Global --json and help/version | CLI | Human output; --json false; standard -h/--help and -V/--version | SHIPPED; serve remains MCP protocol on stdout | MISSING | C2 |
| U005 | Ordinary scalar config precedence and provenance | CLI config via hylla-config | Defaults < explicit TOML < environment | SHIPPED; malformed selected values refuse; arbitrary unread keys are not proof of a control | MISSING | C1/C2 |
| U006 | Model settings precedence | settings.db models.<algo_id>, then CLI config/env | Defaults < stored model rows < explicit TOML < env on the wired CLI runtime path | SHIPPED; differs from the older DL-89/227 proposed order | MISSING | C2 common.rs:124–220 |
| U007 | Environment naming and value types | HYLLA_ prefix; double underscore means dot, single underscore literal | Environment overrides file; names lowercased; scalar inference | SHIPPED; arrays use TOML; no automatic .env loader | MISSING | C1 layers.rs:20–150; DL-206 |
| U008 | data_dir | Config/env HYLLA_DATA_DIR; desktop can supply base | Platform data directory/io.hylla.app; debug adds -dev; explicit override is verbatim | SHIPPED; empty/non-UTF8/unavailable paths refuse | MISSING | C1 data_dir.rs:182–270; DL-310 |
| U009 | storage.db_path | Config/env HYLLA_STORAGE__DB_PATH | <data root>/hylla.db; explicit :memory: supported | SHIPPED; changes corpus only, not settings/audit/blob roots | MISSING | C1 data_dir.rs:275–315 |
| U010 | settings.db, audit.db and blobs location | Derived from data root | settings.db, audit.db, blobs/; distinct stores | SHIPPED; not separate generic per-file override keys | MISSING | C1 data_dir.rs:109–159; C3 |
| U011 | Run directories and step cache | Derived from data root | agent-runs/ and step-cache/ siblings | SHIPPED path resolution; runtime caveats in workflow rows | MISSING | C1 data_dir.rs:129–175; C9 |
| U012 | Inspect resolved paths | CLI config show | Reports root/corpus/settings/blobs and provenance | SHIPPED; not an effective dump of every setting, provider or audit path | MISSING | C2 config.rs |
| U013 | Legacy data migration | CLI data migrate | Explicit invocation; old .hylla/db.sqlite3 and blobs copied, source preserved | SHIPPED; refuses missing source, existing destination and memory destination | MISSING | C2 data.rs:40–160 |
| U014 | Project declarations and machine overrides | Planned tracked hylla.toml plus ignored hylla.local.toml | Shared project facts in tracked file; local machine facts in ignored file | DESIGNED; no automatic paired-file reader in current CLI | MISSING | DL-301; C1/C2 |
| U015 | Per-project corpus/audit storage and database-as-cache | Planned /hylla/projects/{name}; global settings; declarations plus source rebuild cache | No shipped project layout/default name selector | DESIGNED; current paths are the common data root | MISSING | DL-301; C1 |
| U016 | Logging | RUST_LOG environment through hylla-config | info when unset; blank warns then uses info; malformed directive errors | SHIPPED; logs use stderr so MCP stdout stays protocol | MISSING | C1 log_directive.rs; C2; C13 |
| U017 | Settings migration failures | settings.db opened by supported surfaces | Automatic schema upgrade to version 17 | SHIPPED; newer schema refuses; divergent legacy headless_cmd vs cmd blocks argv migration without dropping row | MISSING | DL-178; C3 migrate.rs:367–407/1206–1255 |

### Models, providers, and embedding limits

| ID | What users can declare or must know | Where | Default / refusal / limit | Implementation state | README | Evidence |
| --- | --- | --- | --- | --- | --- | --- |
| U018 | Algorithm identity and model assignment | settings.db model rows via Tauri model controls/MCP settings_model_*; config models.<algo_id> | No universal provider/model; embed_content is the wired content/query route | SHIPPED storage and embedding consumer; other algorithm rows do not prove generation | MISSING | DL-41/161/300; C1 models.rs; C2; C4 |
| U019 | Algorithm-id grammar | Model write/resolution surfaces | Lowercase ASCII a–z, digits, underscores; nonempty; no double underscore or trailing underscore | SHIPPED; invalid names refuse before persistence/resolution | MISSING | C1 models.rs:75–115 |
| U020 | models.<algo_id>.model | Model DB payload or config/env | Required; provider/model_id for provider-bound embedding; provider prefix removed on HTTP wire | SHIPPED; missing/blank/malformed binding refuses | MISSING | C1 models.rs:549–568; providers.rs:298–345 |
| U021 | models.<algo_id>.reasoning_effort | Model DB payload or config/env | Optional; low, medium, high, xhigh, normalized | SHIPPED persistence/resolver; not evidence full ingest uses the chosen effort | MISSING | C1 models.rs:118–175/570–584 |
| U022 | models.<algo_id>.max_input_tokens | Model DB payload or config/env | No embedding default; positive integer required by guard | SHIPPED for content ingest and query embedding | MISSING | C1 models.rs:585–602; C5 |
| U023 | models.<algo_id>.embedding_dim | Model DB payload or config/env | No default; nonzero u32 required for vector setup | SHIPPED; declaration/schema/provider dimension disagreement refuses | MISSING | C1 models.rs:635–657; C2 ingest/serve; C5 |
| U024 | models.<algo_id>.tokenizer | Model DB payload or config/env | No embedding default; only cl100k_base resolves | SHIPPED; o200k_base and unknown encodings refuse; BYO model does not mean any tokenizer works | MISSING | C1 models.rs:658; C5 token_counter.rs:30–85 |
| U025 | models.<algo_id>.margin | Model DB payload or config/env | 0 when absent; nonnegative integer | SHIPPED; SPEC's stronger nonzero-margin intent is not the actual default | MISSING | C1 models.rs:663–680; SPEC H |
| U026 | models.<algo_id>.fallback_policy | Model DB payload or config/env | No declared embedding default; resummarize, split, reject vocabulary | SHIPPED declaration; raw-content resummarize refuses, oversized split returns SplitDeferred, reject records over-cap omissions | MISSING | C1 models.rs:681; C5 embedding.rs:451–489/772–850 |
| U027 | embeddings.batch.max_batch_tokens | Config/env | 300000 positive aggregate tokens | SHIPPED default layer; no unlimited value | MISSING | DL-227/231; C1 batch_budget.rs:32–65; C2 common.rs |
| U028 | embeddings.batch.max_batch_items | Config/env | 2048 positive items | SHIPPED default layer | MISSING | C1 batch_budget.rs:32–35; models.rs:626–634 |
| U029 | models.<algo_id>.max_batch_tokens | Model DB payload or config/env | Inherits embeddings.batch.max_batch_tokens unless explicitly overridden | SHIPPED; per-algorithm value wins; positive only | MISSING | DL-227/231; C1 models.rs:604–625 |
| U030 | models.<algo_id>.max_batch_items | Config/env only; absent from AlgoModelSetting and MCP/Tauri model payload | Inherits embeddings.batch.max_batch_items unless explicitly overridden | SHIPPED config override; DESIGNED parity with model-settings controls | MISSING | C1 models.rs:626–634 |
| U031 | providers.<provider>.base_url | Config/env | Required; OpenAI-compatible endpoint, local or remote, selected by user | SHIPPED for bounded content/query embedder | MISSING | C1 providers.rs:298–445; C5 |
| U032 | providers.<provider>.auth_mode | Config/env | Required: none or api_key; not inferred from endpoint | SHIPPED | MISSING | C1 providers.rs:324–360 |
| U033 | providers.<provider>.key_env_var | Config/env names an environment variable | Required in api_key mode; forbidden in none mode; missing/blank live value refuses | SHIPPED; names persist, values resolved at boundary | MISSING | C1 providers.rs:341–445 |
| U034 | providers.<provider>.timeout_ms | Config/env | Required positive milliseconds; no baked default | SHIPPED for bounded content/query embedding; legacy concept client differs | MISSING | DL-162; C1 providers.rs:363–370; C5 |
| U035 | providers.<provider>.connect_timeout_ms | Config/env | Required positive milliseconds; no baked default | SHIPPED for bounded content/query embedding | MISSING | DL-162; C1 providers.rs:363–370; C5 |
| U036 | Runtime reload boundary | Restart CLI serve after model/provider declaration changes | Configured runtime constructed at startup | SHIPPED; successful settings write does not hot-swap active embedder | MISSING | DL-162; C2 serve.rs; C4 model tools |
| U037 | Eligibility and zero-vector results | Ingest guard and report; no user bypass on current eligible path | Contentless/zero-eligible input may yield zero vectors; missing runtime for eligible input refuses | SHIPPED; over-cap item rejection is reported, not silent omission | MISSING | DL-161; C5 pipeline.rs/embedding.rs |
| U038 | Provider failures and retry/failover | HTTP bounds now; ordered endpoints/retry limits planned | Current bounded embedding fails rather than silently continuing; no shipped endpoint failover declaration | DESIGNED for retry/backoff/failover; fail-stop bounded content path SHIPPED | MISSING | HYLLA §1:317–332; C5; DEFERRED |
| U039 | What code and documents embed | Planned ingest modes and fixed summary rule | Code: summary only; documents: each chunk content plus summary; summaries always embedded | DESIGNED; shipped embeddings mode uses raw structural content; no full generation path | CORRECT | README designed section; DL-319/320; C5 embedding.rs |
| U040 | Models selected by Hylla's own developers are not user defaults | User model declarations | No user embedding model selected automatically | SHIPPED required binding; developer model-role policies are process, not product settings | MISSING | DL-41/155/157; C1/C2 |

### Ingest, source coverage, chunks, and recovery

| ID | What users can declare or must know | Where | Default / refusal / limit | Implementation state | README | Evidence |
| --- | --- | --- | --- | --- | --- | --- |
| U041 | Ingest command and target identity | CLI ingest repo PATH --artifact-id ID --branch NAME | PATH and ID required; CLI branch main; MCP branch required | SHIPPED | MISSING | C2 ingest.rs:206–253; C4 ingest.rs:348–378 |
| U042 | Full ingest mode | CLI --mode full; MCP mode full or omitted | Default full | DESIGNED generation; SHIPPED typed EnrichmentUnavailable refusal before corpus work | WRONG | README ingest overview and planned modes; DL-296; C2/C4 |
| U043 | Embeddings-only ingest mode | CLI --mode embeddings; MCP mode embeddings | Explicit opt-in; structure and embeddings without summaries | SHIPPED | MISSING | DL-296; C2 ingest.rs:152–164; C4 ingest.rs:330–378 |
| U044 | Structural-only ingest mode | CLI --mode structural; MCP mode structural | Explicit opt-in; no vectors | DESIGNED for ordinary eligible content and honest artifact/node labels; SHIPPED path still rejects eligible input without runtime | WRONG | README planned mode is correctly labelled but omits existing narrow mode/refusal; DL-320; C2/C5 |
| U045 | Per-ingest artifact type | Planned Tauri/MCP ingest declaration | User supplied; no shipped field/default | DESIGNED; no artifact_type argument or indexed artifact facet in current tool/schema | MISSING | DL-297; C4 ingest DTO; C10 schema |
| U046 | Per-ingest prompt group and recorded facets | Planned Tauri/MCP ingest declaration, artifact metadata and search filters | Default group is default; arbitrary named groups | DESIGNED; storage exists but ingest binding/filter controls absent | MISSING | DL-253/297; C3/C4/C10 |
| U047 | Global split size in characters | Planned settings.db via Tauri and MCP | Numeric default not ratified in DL-320; do not invent one | DESIGNED; current doc chunk constants are not this control | CORRECT | README designed section; DL-320; C5 chunk.rs |
| U048 | Per-ingest character split override | Planned Tauri and MCP ingest parameter | Inherit global declaration | DESIGNED; no such argument on shipped ingest DTO/CLI | CORRECT | README designed section; DL-320; C4/C5 |
| U049 | Oversized split nodes and model refusal | Planned node construction at declared character boundary | _N path-id suffix; every eligible byte retained; incompatible size refuses without clamp | DESIGNED; SplitDeferred still reachable; current soft doc maximum is different | CORRECT | README designed section; DL-320 supersedes token sizing DL-218/223; C5 |
| U050 | Current document chunk parameters | Compiled ChunkParams; not working config controls | min_chars 500; max_chars 1000; overlap_chars 100 | SHIPPED constants; maximum is soft for oversized paragraphs, overlap word-snapped; no global/per-ingest user override | MISSING | C5 chunk.rs:43–134 |
| U051 | Which files are included | Input root plus .gitignore/.ignore/global git excludes | Sorted walk of surviving files; require_git(false); hidden-file default from ignore walker | SHIPPED; not every byte under a directory is ingested | MISSING | C5 walker.rs:53–80 |
| U052 | Compiled skip list | No supported override; excludes filenames, directory components, binary extensions | Exact inventory in scope note below; manifests retained; dependency surface reads selected lockfiles separately | SHIPPED; all-minus-skip-list is not fully user-declarable | MISSING | C5 skiplist.rs:16–82; DL-45/59; RM35 |
| U053 | Per-project/per-artifact include/exclude declarations | Planned settings.db, Tauri/MCP/CLI with one-run override | No shipped selector or .hyllaignore; .ignore is current lever | DESIGNED, post-MVP RM35 | MISSING | RM35; C1/C2/C4/C5 |
| U054 | ingest.file_root_kinds | Config resolver; proposed authoritative-walk injection | code.File, doc.File, doc.Doc; nonempty list required | DESIGNED as effective control; resolver/default definition exists but no production consumer | MISSING | DL-228/233/269; C1 ingest.rs; C5 evict_inventory.rs |
| U055 | Code and Markdown ingest/GDD scope | Source paths and bage parser | Code and Markdown, including Markdown directories, are MVP target | SHIPPED ingest/edit primitives; full GDD copy lifecycle remains designed; other formats have no correctness promise | MISSING | DL-258/322; C5 router/runner; C8 |
| U056 | Original source retention | Code/Markdown graph text and locators; document blob store | Bage route stores zero blobs; supported PDF route stores raw bytes plus page images | SHIPPED split behavior; universal content-addressed-originals claim is false | WRONG | README ingestion bullet; C5 runner.rs:90–104; C7 |
| U057 | PDF library selection | CLI config/env doc.pdfium_lib_path; MCP env HYLLA_DOC__PDFIUM_LIB_PATH | No library declaration: documents reported skipped; declared bind failure refuses | SHIPPED; MCP loader reads env-only, not serve's --config file | MISSING | C2 ingest.rs:655; C4 ingest.rs:757–794 |
| U058 | MCP document blob destination | hylla_ingest blob_root | .hylla/blobs relative to server cwd | SHIPPED; differs from CLI data-root blobs; set explicitly to avoid split storage | MISSING | C4 ingest.rs:371/698–699; C1 |
| U059 | PDF output and non-code limitations | Supported PDF DocLoader | Raw source, per-page PNG and extracted text; no editable PDF locators | SHIPPED PDF path; EPUB routed but no EPUB loader, docx conversion absent | WRONG | README all-documents page-render wording; DL-202/258; C5 router; C7 |
| U060 | doc.pdf_gate.max_file_bytes | Intended config/env; actual loader uses defaults | 268435456 bytes | DESIGNED override; SHIPPED fixed limit | MISSING | C1 pdf_gate.rs:41–48; C7 loader.rs:185 |
| U061 | doc.pdf_gate.max_object_count | Intended config/env; actual loader uses defaults | 1000000 | DESIGNED override; SHIPPED fixed limit | MISSING | C1/C7 |
| U062 | doc.pdf_gate.max_nesting_depth | Intended config/env; actual loader uses defaults | 32 | DESIGNED override; SHIPPED fixed limit | MISSING | C1/C7 |
| U063 | doc.pdf_gate.max_decompression_ratio | Intended config/env; actual loader uses defaults | 100 | DESIGNED override; SHIPPED fixed limit | MISSING | C1/C7 |
| U064 | doc.pdf_gate.max_total_decompressed | Intended config/env; actual loader uses defaults | 1073741824 bytes | DESIGNED override; SHIPPED fixed limit | MISSING | C1/C7 |
| U065 | doc.pdf_gate.max_pages | Intended config/env; actual loader uses defaults | 10000 | DESIGNED override; SHIPPED fixed limit | MISSING | C1/C7 |
| U066 | PDF hazard warnings and sandbox boundary | Loader reports JS/OpenAction/AA/Launch/EmbeddedFile flags | Nonfatal typed warnings; structural violations refuse | SHIPPED preparse gate; native-parser process/OS confinement DESIGNED post-MVP RM22 | MISSING | DL-2; RM22; C7 gate.rs |
| U067 | Ingest safety assumption and LSP integration | Every ingest help/tool description owes warning; BYO registered LSP | DO NOT INGEST UNTRUSTED CODE; no MVP ingest trust gate | DESIGNED LSP-assisted ingestion; SHIPPED CLI/registry warning, but current ingest is static; warning's present-tense LSP claim overstates code | MISSING | DL-250 overrides DL-249 and old static-only design; C5; C2/C4 descriptions |
| U068 | Dirty-tree ingest | CLI --allow-dirty | false; dirty repo refuses; opt-in suppresses clean-HEAD provenance mapping | SHIPPED; MCP has no matching flag | MISSING | C2 ingest.rs:237–241; C5 git/pipeline |
| U069 | Release version override | CLI --release-version MAJOR.MINOR.PATCH | Absent: clean git first-parent ordinal; non-git has no fabricated release | SHIPPED; explicit semver takes precedence over ordinal | MISSING | DL-3/24/25; C2 ingest; C5 git.rs |
| U070 | Release display label | CLI --release-label TEXT | None; label separate from sortable release value | SHIPPED; prerelease/build identifiers are not full ordering semantics | MISSING | DL-219; C2/C10 |
| U071 | Git history assumptions | CLI git ingest | First-parent ordinal scoped to artifact/branch; raw hash retained; shallow history refuses | SHIPPED; not date ordering or branch-global semver guessing | MISSING | DL-219; C5 git.rs |
| U072 | MCP release declaration | hylla_ingest version | Required bare semver; no automatic git ordinal parity | SHIPPED current restriction; parity post-MVP RD4 | MISSING | DL-25; C4 ingest.rs:348–378; DEFERRED |
| U073 | Document DOI binding | CLI ingest repo --doi | None; normalized DOI; requires exactly one doc.Doc root | SHIPPED; bind failure can follow committed ingest, is reported with nonzero outcome | MISSING | DL-33; C2 ingest.rs:244–277/422 onward |
| U074 | Unchanged re-ingest and cost | Same artifact_id/branch; no detect/refuse option yet | Accepted on eligible rerun shapes; may replace HEAD summaries and repeat embedding spend | SHIPPED limitation; detect/refuse post-MVP RM27; release-stamp and recovery exceptions remain designed | MISSING | DL-256; RM27; C5 pipeline and builders |
| U075 | Duplicate content under different artifact IDs | Caller chooses artifact identity | Separate graph histories and embedding work; document blobs may deduplicate by hash | SHIPPED; graph-level cross-artifact dedup is not promised | MISSING | DL-256; C5/C7/C10 |
| U076 | Ingest with GDD working rows | Planned default refusal plus explicit recorded cleanup override | Refuse without cleanup; opt-in cleanup atomic with candidate apply | DESIGNED; actual pipeline calls destructive reconcile before candidate work; no CLI cleanup override | MISSING | DL-234; C5 pipeline.rs:854–881; C10 reconcile.rs:350–398 |
| U077 | Checkpoint recovery and operator abandon | CLI ingest abandon --artifact-id ID --branch NAME --candidate SNAPSHOT | Branch main; exact candidate required; no automatic tolerance for unsupported payload | SHIPPED command and version refusal; remedy clears retained checkpoint, not GDD session | MISSING | DL-240; C2 ingest.rs:81–149; C10 ingest_checkpoint.rs |
| U078 | Crash-recovery boundaries | Ingest journal, GDD WAL, durable per-node enrichment | Resume/retry explicit tools or same candidate; no global rollback promise across DB/file/provider effects | SHIPPED mechanisms; planned cross-store prompt binding must join recovery | MISSING | DL-262; SPEC INV-078; C5/C8/C10 |
| U079 | Forward-only ingest and absent historical versions | Ingest chronology; explicit temporal reads | No automatic back-ingest; no retroactive history reconstruction | SHIPPED restriction; back-in-time ingest post-MVP RM15 | MISSING | SPEC DES-102; DEFERRED; C5/C10 |
| U080 | Structural parsing concurrency | Current pipeline builder API; no user config/CLI/MCP knob | Host available_parallelism, fallback 4; workers bounded by file count | SHIPPED compiled default; effective user-declared parsing concurrency DESIGNED | MISSING | C5 pipeline.rs:69–82/962 |

### Prompts, semantic kinds, and enrichment

| ID | What users can declare or must know | Where | Default / refusal / limit | Implementation state | README | Evidence |
| --- | --- | --- | --- | --- | --- | --- |
| U081 | Custom prompt bodies by group/node type/action | settings.db prompt_templates; Tauri prompt list/get/upsert/delete | Omitted group in get/upsert/delete selects default; list can enumerate groups | SHIPPED persistence/Tauri API; generation consumption and MCP prompt CRUD DESIGNED | MISSING | DL-253/297; C3 prompt.rs; C6 settings_cmds.rs:286–395; C4 registry |
| U082 | Prompt groups as independent user-owned sets | settings.db prompt_groups; full Tauri/MCP management planned | Arbitrary names; no fixed domain vocabulary or group-count ceiling | DESIGNED complete surface; group CRUD library/table SHIPPED, no registered group management API | MISSING | DL-297; C3 prompt_group.rs; C6/C4 |
| U083 | Prompt group name identity | ProfileName parser for stored group keys | NFC, trimmed, exact case-sensitive comparison; default reserved spelling | SHIPPED; blank/refused-class-only names fail; no rendered-width guarantee | MISSING | DL-266/267; C3 profile_name.rs:330–376 |
| U084 | Embedded NUL in group names | Planned key validation on all declaration surfaces | Refuse any embedded NUL | DESIGNED; current parse can accept NUL inside a name with other accepted characters | MISSING | DL-302; C3 profile_name.rs:358–369 |
| U085 | Override resolution and provenance | Planned generation resolver over settings then builtin bodies | Group overrides only its own exact key; deletion restores builtin; no other group's body borrowed | DESIGNED end-to-end; stored row get is not a layered generation resolver | MISSING | DL-10/262; C3 prompt.rs; C7 prompts/mod.rs |
| U086 | Prompt bodies in config files | No MVP body-config layer; settings rows are customization surface | No body TOML fallback between settings and builtin | DESIGNED layered contract; do not confuse taxonomy config with prompt body loading | MISSING | DL-262/301; C1 prompts.rs; C3 |
| U087 | Per-kind prompt coverage | Builtin templates plus planned declarable taxonomy | Code function/method/aggregate/trait/module/file/package/project/const/macro/test/config; paper chunk/section/page/whole; book also chapter; concept phases | DESIGNED production coverage; builtin bodies SHIPPED, package/project presence alone proves no ingest emitter/consumer | MISSING | DL-253/297/298; C7 prompts/mod.rs; C5 builder |
| U088 | prompts.node_types taxonomy | Config array of raw, semantic, required action/key entries; settings projection designed | Shipped definition lists semantic code/doc/book mappings; unknown/uncovered key refuses in resolver | DESIGNED effective ingest control; resolver only has test consumers; builder still emits raw grammar vocabulary | MISSING | DL-195/253/262/298; C1 prompts.rs; C5 builder/code.rs |
| U089 | Summary granularity per group and kind | settings.db summary_granularity; Tauri/MCP control planned | Stored value is an opaque string; no global magic size/default; exact-key miss typed | DESIGNED user path/consumer; CRUD storage SHIPPED | MISSING | DL-297; C3 granularity.rs; C6/C4 |
| U090 | Chat prompt fence and custom replacement | Template body; editor and renderer must agree | Builtin fenced; missing markers refuse; user can explicitly declare another boundary or UNFENCED for exact key | DESIGNED complete opt-out/reporting path; checked fenced renderer SHIPPED | MISSING | DL-253/263/272; C7 fence.rs/prompts/render.rs |
| U091 | Copy/legacy template fence refusal | Planned exact-key binding of opt-out | Never inherit UNFENCED; foreign/copied/unmigrated body without markers refuses, never fabricated wrapping | DESIGNED | MISSING | DL-263/272; C3/C7 |
| U092 | Non-fenced embedding-input templates | Planned separate EmbedInput renderer per declared kind | No chat instruction/data fence in embedding input; no caller flag bypass | DESIGNED; registry has EmbedInput but raw content path is not this declared render surface | MISSING | DL-299; C7 prompts/mod.rs; C5 |
| U093 | Deferred Extract/Refine/CrossJudge consumers | Prompt resolution | No MVP consumers; designed typed refusal naming kind and RM32 | DESIGNED refusal; current lookup still returns builtin templates for all three | MISSING | DL-260; RM32; C7 prompts/mod.rs:469–477 |
| U094 | Bottom-up summary submission | MCP hylla_enrichment_context, hylla_enrichment_ready, hylla_submit_summary | Context/readiness pinned; submit items node_id, summary, algo_provenance, algo_version required | SHIPPED containment completeness and per-item acceptance/refusal; no automatic summary generation | CORRECT | README enrichment substance outside dated block; C4 enrich.rs:240–478; C7 enrich handlers |
| U095 | Enrichment readiness and restart | MCP hylla_enrichment_ready | Ready-now units; persisted completion excludes completed summaries, no level-barrier generation loop | SHIPPED; stale-flag production writers remain absent | MISSING | DL-10/193; C7 ready/plan; SPEC M |
| U096 | Separate editor and summarizer identities | Planned workflow declaration and authenticated submission | Default two distinct roles; explicit user override follows declared policy and is audited | DESIGNED; summary submission carries no authenticated agent identity | MISSING | DL-243; C4 enrich.rs:311–332 |
| U097 | Harness-driven summary/concept generation | Planned declared agent routes | Harness agents; no MCP sampling; direct HTTP exception only for embeddings | DESIGNED conformance; full ingest refuses, legacy link_corpus still calls direct ChatModel | WRONG | README dated empty-runtime narrative and present-tense introduction; DL-193/300; C4/C9 |

### Harness declarations, authority, credentials, and audit

| ID | What users can declare or must know | Where | Default / refusal / limit | Implementation state | README | Evidence |
| --- | --- | --- | --- | --- | --- | --- |
| U098 | Bring your own harness CLI and authentication | settings.db harness_profiles, desktop harness settings | Claude/Codex seeds subscription; omp seed API key; no bundled model service | SHIPPED profile storage; complete declared invocation path DESIGNED | MISSING | DL-155/157/158; C3 harness.rs:712–780; C9 |
| U099 | Harness argv list | harness_profiles.argv via Tauri | Seeds: claude [-p], codex [exec,--json], omp [-p] after binary; one argv list, no shell splitting | SHIPPED storage; adapters still add invocation details | MISSING | DL-158/178/289/304; C3/C9 |
| U100 | argv placeholders for run/settings/MCP paths | Planned user-authored argv substitutions | User names placements; no implicit CLI convention | DESIGNED; runtime adapters still own appended/config-path arguments | MISSING | DL-304; C9 adapters and routes |
| U101 | Harness cwd | harness_profiles.cwd via Tauri | Stored optional; seeds None; intended user declaration honored exactly | DESIGNED complete honoring; RunDir defaults/relative constraints remain adapter behavior | MISSING | DL-157/158/304; C3 harness.rs; C9 |
| U102 | Harness config_dir and mcp_seed | harness_profiles via Tauri | Seed config_dir matches harness name; mcp_seed None; env values in seed refused | SHIPPED storage; complete routing honoring DESIGNED | MISSING | DL-164/304; C3/C9 |
| U103 | Harness output_mode | harness_profiles via Tauri | json for claude, jsonl for codex, text for omp; accepted settings tokens json/jsonl/text | SHIPPED storage and known-adapter parsing; not arbitrary schema adaptability | MISSING | C3 harness.rs; C6 settings_cmds.rs:112–150; C9 |
| U104 | Harness timeout_ms | harness_profiles via Tauri | 120000 ms seeds; zero rejected | SHIPPED declaration/storage and runner timeout; CLI full generation remains absent | MISSING | C3 harness.rs; C6; C9 spawn.rs |
| U105 | Harness API auth, key name and base URL | harness_profiles.api_auth_mode/api_key_env_var/api_base_url via Tauri | subscription or api_key; omp OPENROUTER_API_KEY and https://openrouter.ai/api/v1; other seeds no key/base | SHIPPED stored subscription/api_key fields; runner AuthMode::None has no settings enum equivalent; complete canonical parity DESIGNED | MISSING | DL-155/206; C3/C6/C9 |
| U106 | Env secret handling and plaintext argv | Env names persisted; values resolved from live environment | Explicit env-value maps refuse before serialization; argv bytes persist verbatim, including secrets if supplied | SHIPPED bounded settings rule; not blanket credential secrecy | MISSING | DL-164/169/206/289; C3 harness/routes; C9 |
| U107 | Command secret source | Planned user-declared command plus warning at declaration | Store verbatim; warn that command text may contain plaintext; do not content-screen/refuse by kind | DESIGNED; no key_command control in config/settings/runtime inspected | MISSING | DL-290 supersedes DL-206 deferral; C1/C3/C9 |
| U108 | Agent route identity and model | settings.db agent_routes via Tauri set/list; full MCP control planned | No route/default fallback; agent_type selects declared kind/profile/model | SHIPPED stored rows/resolver; CLI routes fail MissingSpawnInputs | MISSING | DL-172/186/188; C3 routes.rs; C9; C2 workflow.rs:230–234 |
| U109 | Route upstream and policy assets | agent_routes base_policy_ref, upstream_command, upstream_args, upstream_env_names; config lagom.policy_root | Policy root required; no guessed path; env values resolved at spawn; hand-written authority flags refuse | SHIPPED declarations/resolver; complete spawn input path DESIGNED | MISSING | DL-172/188; C1 data_dir.rs:208–234; C3/C9 |
| U110 | Route pin_tools inventory | Planned agent_routes wire-name declaration; caller supplies live schemas | Explicit inventory required; runtime only enforces; no persisted schema copies | DESIGNED persisted inventory; field absent from current agent_routes row | MISSING | DL-244/286; C3 routes.rs; C9 |
| U111 | Per-route deny set | agent_routes.deny_set_ref and editable policy assets | Missing differs from explicit empty; empty allowed by design, recommend retaining useful restrictions and record applied set | SHIPPED field/loading substrate; generalized adapter removal guarantee DESIGNED | MISSING | DL-197/304; C3/C9 |
| U112 | Authority versus hiding tools | Lagom sealed policy pins tools/arguments/branch/snapshot; harness adapters control advertised tools | Denial is not proof of removal from context; narrow-only authority merge | SHIPPED gate primitives; cross-harness context-removal conformance incomplete | MISSING | DL-157/197/304; C9 gate.rs/adapters; C4 authority |
| U113 | Run-directory isolation limit | Default launch definition plus actual harness/OS sandbox declarations | Separate temp cwd/config/MCP seed; a directory alone cannot stop filesystem access outside it | SHIPPED RunDir mechanism; complete user-declared isolation/default-definition path DESIGNED | MISSING | DL-155/158/186/304; C9 rundir/settings_boundary |
| U114 | Commit/file surfaces and defaults | Declared lagom policy and harness definitions | Intended spawned agents use gated GDD; commit defaults to orchestrator; user may declare other surfaces | DESIGNED generalized user control; do not call a denylist the security boundary | MISSING | DL-158/160/197/304; C9/C4 |
| U115 | Cross-harness instruction/settings translation | Planned lagom user-authored translations | No default universal translation guarantee | DESIGNED | MISSING | DL-158; HYLLA §1; C9 |
| U116 | Audit capture and query scope | audit.db; MCP audit_query_workflow/agent/run; Tauri views | IDs select streams; optional limit drains when absent | SHIPPED storage/query/capture for known runner paths; universal capture across arbitrary harnesses not established | MISSING | DL-10/130/304; C4 audit.rs; C9/C12 |
| U117 | Audit retention | Planned user control backed by AuditDb::gc Retention | Library default 30 days; Forever supported by type | DESIGNED reachable setting/scheduler; library GC exists, no CLI/MCP retention control; distinct from copy-history retention | MISSING | DL-10; SPEC INV-214; C12 model.rs:288–303/lib.rs:701; C1/C4 |
| U118 | Profile deletion and migration safeguards | Tauri harness delete/settings migration | Referenced profiles refuse deletion; invalid migration leaves user data intact | SHIPPED | MISSING | C3 harness.rs/migrate.rs; C6 |
| U119 | Usage instructions for users and spawned agents | CLI skill install --dest PATH; settings.db usage_skills; runtime seed files | Explicit destination required; generated onboarding named entry; install may replace destination | SHIPPED onboarding export/persistence; universal spawn seeding subject to runtime path gaps | MISSING | DL-41; C2 skill.rs:238–330; C3 skills; C9 |
| U120 | Scoped credentials and hiding keys from agents | Planned per-project/route/workflow bindings, desktop credential facilities | Current process env shared by declared routes; no complete scope isolation | DESIGNED post-MVP RM34; never claim agents cannot read provided env keys | MISSING | RM34; DL-206; C9 |

### Workflow and desktop declarations

| ID | What users can declare or must know | Where | Default / refusal / limit | Implementation state | README | Evidence |
| --- | --- | --- | --- | --- | --- | --- |
| U121 | Workflow definition identity and graph | settings.db workflow_defs JSON; Tauri workflow upsert/list/get | Explicit id/name/schema_version; executable schema 2; no automatic installed workflow | SHIPPED storage and definition loading; full agent execution blocked by spawn inputs | MISSING | C3 workflow; C6; C9 def.rs/C2 workflow.rs |
| U122 | Five executable workflow primitives | Definition graph | agent, parallel, pipeline, conditional, loop; agent_type is user-declared | SHIPPED schema; judge/fusion are composed definitions, reduce is a hook kind | MISSING | HYLLA §1; C9 def.rs:107–160 |
| U123 | Workflow selectors and ordering | Definition inputs, dependency edges, inline conditional predicates | Empty input/edge lists allowed; first true arm then final else | SHIPPED; invalid references, scope crossings, duplicate IDs and illegal cycles refuse | MISSING | C9 def.rs/selector.rs/validate.rs |
| U124 | Loop bound and definition nesting | Definition loop.max_iterations and graph structure | Explicit positive loop bound required; MAX_NESTING 3 for one graph definition | SHIPPED; graph nesting is not an agent-lineage depth cap | MISSING | DL-186; C9 validate.rs |
| U125 | Workflow composites | settings.db workflow_composites; JSON definitions/composites/judge.json and fusion.json | Shipped definitions loaded; stored name shadows builtin, delete reveals builtin | SHIPPED library storage/lowering; no Tauri/MCP composite CRUD surface; complete editable product flow DESIGNED | MISSING | DL-196; C3 composite.rs; C9 def.rs/persist |
| U126 | Workflow run declaration | CLI workflow run WORKFLOW_ID --artifact-id --branch --snapshot --capability --hook-seed | All named flags required; no branch or capability fallback | SHIPPED admission and engine call; any persisted route lacks CLI spawn_inputs and refuses | MISSING | DL-186; C2 workflow.rs:45–83/175–267; C9 |
| U127 | Mint workflow capability | CLI capability mint WORKFLOW_ID --artifact-id --branch --snapshot | Required scope tuple; bare secret token on stdout even with --json | SHIPPED; not an MCP tool; run must present matching durable authority; duplicate admission lineage refuses | MISSING | DL-186/187; C2 capability.rs; C12 |
| U128 | workflow.run.spawn_concurrency | Config/env | 4 positive concurrent spawns | SHIPPED resolution/injection, subject to route readiness | MISSING | C1 workflow_run.rs:36–57; C2 workflow.rs |
| U129 | workflow.run.step_concurrency | Config/env | 8 positive concurrent steps | SHIPPED resolution/injection | MISSING | C1/C2/C9 |
| U130 | workflow.run.emitter_capacity | Config/env | 1024 positive buffered events | SHIPPED; lag/drop must be treated as event delivery limitation, not infinite buffer | MISSING | C1/C2/C9 event emitter |
| U131 | workflow.run.max_retries | Config/env | 0 extra attempts | SHIPPED run-wide policy; per-step retry/exhaustion target still DESIGNED | MISSING | C1/C2; DL-311 |
| U132 | workflow.run.base_backoff_ms | Config/env | 50 milliseconds | SHIPPED run-wide retry delay | MISSING | C1/C2 |
| U133 | workflow.run.max_backoff_ms | Config/env | 5000 milliseconds | SHIPPED run-wide backoff ceiling | MISSING | C1/C2 |
| U134 | Hook replay seed and sandbox capabilities | CLI --hook-seed; declared JS and injected hylla operations | Explicit seed; deterministic clock/randomness; three current kinds predicate, fan_out, reduce; capability-scoped operations | SHIPPED known hook sandbox; open hook registry DESIGNED | MISSING | DL-10/34; C9 hooks.rs |
| U135 | Hook resource limits | HookLimits supplied in Rust; no config/DB fields in inspected product surfaces | Heap 8 MiB, stack 256 KiB, 5000000 interrupt ticks, GC 1 MiB, deadline 1000 ms | DESIGNED reachable per-workflow limits; SHIPPED enforced compiled defaults | MISSING | C9 hooks.rs:95–132; C1/C3 |
| U136 | Hook refused memory values | HookLimits constructor | At least 128 KiB; inclusive 1970000–2040000-byte band refused | SHIPPED typed guard for native runtime hazard; not an adjustable global performance target | MISSING | C9 hooks.rs:100–110/143; DL-113/115 |
| U137 | Open hook/event/kanban/audit-taxonomy registries | Planned definition-supplied registries | Seed names retained; 20 event names, 8 board columns, 14 MAST modes are seed data, not closed product limits | DESIGNED; existing enum-based event/hook/taxonomy vocabulary is not open declaration conformance | MISSING | DL-312; C9 hooks/events/audit |
| U138 | Event subscribers and activation causality | Planned workflow definitions plus durable event-to-activation join | User declares match/action; causing event ID persisted and queryable | DESIGNED; emitter/event rows alone do not provide subscriber activation contract | MISSING | DL-311; C3 workflow_events; C9 |
| U139 | Suspend/resume and escalation timeout | Planned durable workflow continuation, resume surface and definition | Timeout value, recipient, expiry action all declared; resumed steps not repeated | DESIGNED MVP-required; no workflow resume command/tool in current registries | MISSING | DL-311; C2/C4/C9 |
| U140 | Per-step retry exhaustion routing | Planned definition data | User declares extra attempts and destination when exhausted; no compiled process concept | DESIGNED; current run-wide retry knobs are narrower | MISSING | DL-311; C9 def.rs; C1 workflow_run.rs |
| U141 | Fusion strategy and attribution | Planned editable workflow compositions; audit contribution records | User selects naive judge-compose or bage unit-level fusion; no universal winner policy | DESIGNED complete user path; composites/library pieces exist; bage promotion evaluation-gated | MISSING | HYLLA §1; DEFERRED EG2; C9 |
| U142 | Desktop operating model | In-app terminal sessions rooted at existing directories; launch BYO orchestrator there | Agent works over MCP; desktop is terminal plus graph/settings/ingest/trust views | SHIPPED terminal shell; durable per-project integration has remaining design work | MISSING | DL-294; C6 app/lib.rs |
| U143 | Board-to-agent communication | Planned declared long-lived bidirectional MCP connection | Both orchestrator and other agents; transport choice not ratified | DESIGNED MVP-required, dogfood-deferred; current stdio request/response is not proof of board messaging | MISSING | DL-295; C4 registry/lib.rs; DEFERRED AF58 |

### GDD, trust, and editing

| ID | What users can declare or must know | Where | Default / refusal / limit | Implementation state | README | Evidence |
| --- | --- | --- | --- | --- | --- | --- |
| U144 | GDD copy workspace pairing | Planned graph branch paired with temp git worktree or non-code file copy | Agents edit copy, never live checkout/graph | DESIGNED; current GDD edits in place and shadow copy is graph-only | CORRECT | README explicitly designed; DL-322; C8 |
| U145 | Grouping edits into a copy | Planned settings.db via Tauri/MCP | User-defined grouping; no numeric or workflow-shaped default ratified | DESIGNED | CORRECT | README designed section; DL-322 |
| U146 | Copy history retention | Planned settings.db via Tauri/MCP | 30 days; forever allowed | DESIGNED; no current retention key/tool/scheduler | CORRECT | README designed section; DL-322; C1/C3/C4 |
| U147 | Copy merge and summaries | Planned file-first git merge then ingest; non-code original hash guard | Conflict/original changed: fail loud; unchanged summaries carry by path ID/content hash | DESIGNED; current shadow_merge copies graph rows, not this file merge | CORRECT | README designed copy text; DL-322; C8 shadow.rs |
| U148 | Universal row UUID and path identity | Planned all Hylla DBs; code/content also deterministic path IDs | Per-record UUID; node/edge version range addressable | DESIGNED; current nodes/edges and settings tables lack universal UUID columns | CORRECT | README designed section; DL-217/321; C3/C10 |
| U149 | GDD editing trust decision | settings.db trusted_paths; CLI trust add/revoke/list and desktop trust popup | Unknown/denied refuse; user pre-grants trust; agents cannot self-grant headlessly | SHIPPED gate; no MCP trust-management tool | MISSING | DL-10/12/15/40; C2 trust.rs; C3 trust; C8 |
| U150 | CLI trust flags and matching | trust add PATH [--dir] [--deny]; revoke PATH; list [--limit N] | add trusts repo by default; directory scope opt-in; limit absent drains | SHIPPED; filesystem root refused; trusted NFC-exact, denied full-fold; canonicalize at enforcement | MISSING | DL-12/14/15; C2/C3 |
| U151 | Trust binding and repair | First durable GDD write binds root/artifact; CLI trust repair | Reservations durable; no automatic reap; repair only when no live sessions/serve | SHIPPED; list shows pins/refcounts; repair is not ordinary revoke or GDD abandon | MISSING | DL-82/84/86; C2 trust.rs; C3 trust |
| U152 | BYO language server | settings.db lsp_servers; CLI lsp add LANGUAGE --command BIN --arg ... --root-marker ... | No bundled binary/default; arguments/root markers must be explicitly supplied; bare flags declare empty lists | SHIPPED registration; use --arg=--stdio for option-like args | MISSING | DL-40/60; C2 lsp.rs:33–60; C3 lsp |
| U153 | Language server lifecycle and edit refusal | CLI lsp list [--limit N], remove LANGUAGE; GDD code gate | List drains absent limit; language normalized lowercase; code requires grammar plus LSP, config grammar only, docs exempt | SHIPPED registry/GDD gate; not evidence LSP-assisted ingest ships | MISSING | DL-40/60/250; C2/C8 |
| U154 | Region/file GDD operations | MCP hylla_graph_edit leg with artifact/branch; node/region anchors and replacement data | Explicit operation; stale hash/sequence or ambiguous region refuses | SHIPPED in-place edit/create/delete/move primitives; edits affect real files today | MISSING | C8 gdd.rs:1331 onward; C9; DL-322 |
| U155 | Graph-only node/edge/metadata operations | MCP graph_edit_add_node/add_edge/update_metadata/remove_edge | corpus false; artifact/branch required for artifact scope; repo_path needed for trust; content/name changes explicit | SHIPPED, authority/trust gated; graph metadata is not a second GUI edit engine | MISSING | C8 gdd.rs:1408–1494; DL-294 |
| U156 | Edge semantics and self-loop refusal | MCP graph_edit_add_edge fields edge_family/relation_kind/confidence/confidence_tier | Families contains/depends_on/defines_value_of; dependency verb required only for depends_on; tiers extracted/inferred/ambiguous; confidence [0,1] | SHIPPED; self-edge allowed only depends_on with relation_kind exactly calls; all other self-edges refuse | MISSING | DL-150/150a; C10 model edge; C8 |
| U157 | Commit identity configuration | Config/env gdd.commit_name and gdd.commit_email | Neither permits server start; commit needs both; one missing or blank refuses | SHIPPED; no fallback to guessed git identity | MISSING | C1 git_identity.rs; C2/C8 |
| U158 | GDD commit and dirty override | MCP hylla_gdd_commit repo_path/artifact_id/branch/message/allow_dirty | allow_dirty false; touched paths only; graph-only promotion may return commit null | SHIPPED; hash provenance only, ingest owns ordinal release mapping; no-op session may refuse | MISSING | DL-82/85; C8 gdd.rs:1524–1537/1642–1665 |
| U159 | GDD WAL location and startup recovery | Config/env gdd.wal_dir | .hylla/gdd-wal relative to server cwd; materialized when needed | SHIPPED; serve replays WAL before serving; declare absolute path for predictable storage | MISSING | C2 common.rs:47–54/serve.rs; C8 |
| U160 | GDD resume/read/abandon | MCP hylla_gdd_resume, hylla_gdd_read, hylla_gdd_abandon | Explicit artifact/branch; abandon force false; owning session/shadow identity; read uses current anchored file text | SHIPPED; stale ownership, drift, unmapped HEAD refuse on guarded paths; force can overwrite dirty touched files | MISSING | C8 gdd.rs:1543–1721; SPEC K |
| U161 | Shadow tool status and namespace | MCP hylla_shadow_copy/diff/merge; planned hylla_shadow_delete | copy destination shadow/<UUID> if omitted; diff/merge require both branches | SHIPPED graph operations, delete planned/unavailable; no paired file-copy guarantee | MISSING | C4 registry.rs:413–437; C8 shadow.rs |
| U162 | Concurrent edit/session limit | Current settings gdd_sessions plus authority binding | One working session per artifact/branch; edits update working rows rather than retaining per-edit history | SHIPPED old mechanism; whether it survives inside DL-322 copies is explicitly open | MISSING | DL-60/322; C3 session; C8/C10 |

### MCP, retrieval, temporal queries, and skills

| ID | What users can declare or must know | Where | Default / refusal / limit | Implementation state | README | Evidence |
| --- | --- | --- | --- | --- | --- | --- |
| U163 | Connect an MCP client | CLI hylla serve; client launches command/args as stdio process | Stdio transport; stdout reserved for protocol | SHIPPED | MISSING | C2 serve.rs; C4 lib.rs |
| U164 | Serve authority binding | CLI serve --artifact-id --branch --version-pin | All absent: unbound operator server; partial tuple refuses; all present binds scope | SHIPPED; unbound server is privileged, not an equivalent agent profile | MISSING | C2 serve.rs:36–61; C4 authority_gate.rs |
| U165 | Serve range and write identity | CLI --version-range --session-id --shadow-id | None; supplied write identity nonempty; scope/range consistent with binding | SHIPPED validation; no implicit session identity from a profile name | MISSING | C2 serve.rs; C4 authority.rs/authority_gate.rs |
| U166 | Read query scope and version pin | MCP read/search/navigation/analytics/skill/enrichment-read params | artifact_id, branch, version_pin mandatory; no omitted-pin latest on these tools | SHIPPED requirement; DL-257 no-temporal-argument default remains DESIGNED on these DTOs | MISSING | DL-257; C4 read/search/analytics/enrich/skill |
| U167 | Pin syntax and time-travel limits | MCP version_pin and CLI serve --version-pin | @LATEST, snapshot:<i64>, release:<x.y.z>, git_hash:<hash>; @LATEST resolves before reads | SHIPPED; unknown pin/above-bound access refuses; vector supports current HEAD only | MISSING | C4 authority.rs/search.rs; C10 |
| U168 | Version range and release schemes | MCP version_range, CLI serve --version-range | Absent; <lower>..<upper>, optional bound; upper cannot exceed pin; incompatible schemes refuse | SHIPPED; semver versus git-ordinal never silently ordered together | MISSING | DL-24/25; C4 authority.rs |
| U169 | Snapshot versus release and field names | MCP results and storage windows | Snapshot ingest count/bands differ from release identity; semver component below 2^21 | SHIPPED axis distinction; version_start/end still snapshot fields; snapshot_* rename DESIGNED | WRONG | README as_of_version wording; DL-219; C4 read.rs:77–84; C10 |
| U170 | Keyword search, fields and filters | hylla_search query, fields, imports, language, kind | Keyword default; name/content FTS; fields empty, imports/language/kind absent | SHIPPED exact kind and imports lookup; fields ignored; FTS language refuses; imports branch also ignores language/fields/cursor | MISSING | C4 search.rs:343–395; C10 search.rs:158–212; C11 keyword.rs:56–90 |
| U171 | Vector search mode and count | hylla_search mode object with k | Explicit positive k; no implicit neighbor count | SHIPPED read path via hylla_search::vector_search | WRONG | README vector write-only correction; C4 search.rs; C11 vector |
| U172 | Vector unsupported input refusal | hylla_search vector mode | Refuses nonempty fields, imports, language, kind, version_range, cursor and historical pin | SHIPPED HEAD-only, unpaged capability; no silent filter dropping | MISSING | C4 search.rs VectorRefusal/guards |
| U173 | Search pagination and report | hylla_search cursor and returned next_cursor | First page without cursor; FTS page cap 20; next_cursor resumes; rank reorders within each page | SHIPPED FTS pagination; no adjustable page limit/token budget; imports facet returns drained results without cursor semantics | MISSING | C10 search.rs:103–113; C11 keyword.rs; C4 search.rs |
| U174 | Retrieval reinforcement | hylla_search reinforce | true; set false to avoid recording activation for returned nodes | SHIPPED local usage data; distinct from durable versioned facts | MISSING | DL-33; C4 search.rs:360–367; C11 |
| U175 | weights.veracity_weight | Config/env consumed by serve retrieval | 1.0; accepted [0,1] | SHIPPED; at values below 1 current blend does not force retracted score to zero, a DL-245/257 conformance gap | MISSING | C1 weights.rs:49–55; C11 rank.rs:145–147/214–240 |
| U176 | weights.activation_weight | Config/env | 0.5; [0,1] | SHIPPED | MISSING | C1 weights.rs; C11 |
| U177 | weights.ucb_c | Config/env | 1.4142135623730951; nonnegative, zero allowed | SHIPPED; exploration strength, not certainty estimate | MISSING | C1 weights.rs; C11 |
| U178 | weights.decay_half_life_snapshots | Config/env | 30.0; positive | SHIPPED; snapshot units, not days | MISSING | C1 weights.rs; C11 |
| U179 | weights.decay_floor | Config/env | 0.1; [0,1], zero allowed | SHIPPED | MISSING | C1 weights.rs; C11 |
| U180 | Veracity, confidence and activation interpretation | Returned facts/edges and ranking; weights config | Absent veracity is unknown, edge confidence is separate, activation non-versioned | SHIPPED weighted search uses veracity/activation/UCB; no node confidence factor or TrustRank propagation | MISSING | DL-33/257; C11 rank.rs:203–214; DEFERRED EG1 |
| U181 | Exact node reads | hylla_node_full id plus mandatory scope/pin | One exact node; missing or hidden node not disclosed | SHIPPED; content/locator/summary may be absent; no universal historical-source reconstruction | MISSING | C4 read.rs |
| U182 | Graph navigation | hylla_graph_nav start, max_hops, edge_kinds, scope/pin | Positive max_hops required; empty edge_kinds traverses any kind | SHIPPED; hop bound is not token-aware and output is visited IDs, not a universal limit report | MISSING | C4 tools/link.rs:63–102; C11 |
| U183 | Import reverse lookup | hylla_imports_find import_name plus scope/pin | Explicit import target; drained matching lookup | SHIPPED; not automatic dependency source download | MISSING | C4 tools/link.rs:111–126; C11 |
| U184 | Degree ranking and scope of counts | hylla_god_nodes limit/include_kinds/include_all; hylla_graph_stats | limit required for god_nodes; include_all false; empty kinds uses behavior-carrier filter; stats has no limit | SHIPPED; include_all overrides kinds, exclusion reported; degree is not credibility rank | MISSING | C4 analytics.rs:26–101 |
| U185 | Shortest path | hylla_shortest_path from/to plus scope/pin | Directed fewest-hop path; None if none | SHIPPED; not highest-confidence or minimum-token route | MISSING | C4 analytics.rs:107–133; C11 analytics |
| U186 | Concept group projection | hylla_concept_group scope/pin | Returns concept senses with member IDs; not topological communities | SHIPPED projection; no hylla_community alias | MISSING | DL-173; C4 analytics.rs:160–192 |
| U187 | MCP model administration authority | hylla_settings_model_set/get/list | Unbound operator only; all three denied to bound agents, including reads; set validates then upserts | SHIPPED; no model-delete MCP tool; desktop supports deletion | MISSING | DL-89; C4 settings.rs/registry; C6 |
| U188 | User-authored graph skill definition | CLI skill run FILE --artifact-id ID [--branch NAME] [--seed ID repeat] | Branch main; seeds empty; TOML name/scope_key/bound required, bound positive, edge_kinds/checks empty default | SHIPPED; unknown check refuses; no legacy debrief aliases | MISSING | DL-45; C2 skill.rs; C11 skilldef.rs |
| U189 | MCP skill selection and built-in bounds | hylla_skill_list / hylla_skill_run skill_name,seeds,scope/pin | trace-imports, trace-calls, trace-dependencies, audit-resource-pairing; each bound 50 nodes | SHIPPED fixed MCP catalog; custom TOML via CLI is not MCP catalog customization | MISSING | C4 skill.rs:734–842 |
| U190 | Skill bounds, findings and unknowns | TOML bound plus current compiled findings cap | Node count, not model tokens; maximum 256 findings with truncation in unknowns | SHIPPED; no token-aware guarantee or model-quality benchmark | WRONG | README primitive paragraph; C11 skilldef.rs/lib.rs:300–320 |
| U191 | Provider-only skill semantics | SkillResult returned to calling harness | Findings, graph nodes, suggested_next and unknowns; no verdict | SHIPPED | CORRECT | README primitive paragraph; C11 lib.rs:177–190 |
| U192 | General no-silent-cap promise | Per-tool limit/pagination contracts | Draining where offered; explicit bounds where provided | DESIGNED universal conformance; fixed skill/catalog/graph caps and incomplete signals mean README blanket is too strong | WRONG | README storage bullet; C4/C11 |

### Concepts, retractions, and corpus meaning

| ID | What users can declare or must know | Where | Default / refusal / limit | Implementation state | README | Evidence |
| --- | --- | --- | --- | --- | --- | --- |
| U193 | Exact concept senses and homonyms | MCP hylla_submit_concepts selection | Auto default; exact sense ID or new with caller-stable UUIDv4 mint key; slug not unique meaning | SHIPPED; zero/one/many resolution never guesses among multiple senses | WRONG | README global slug-collapse paragraph; DL-116; C4 concepts.rs; C11 concept handlers |
| U194 | Concept submission arguments and retry identity | hylla_submit_concepts scope, concepts(name/summary/domain/node_ids/selection), edge_version | Explicit edge version; new mint key stable on retry; reusing key converges | SHIPPED; invalid alias/cycle/dangling target or ambiguous slug refuses before affected writes | MISSING | DL-116; C4 concepts.rs |
| U195 | Concept extraction readiness bookkeeping | hylla_concept_extract_ready/mark_done | Explicit artifact/branch; ready is summary-frontier based; done marker is artifact-level | SHIPPED bookkeeping; not a built-in concept-generation agent | MISSING | C4 concepts.rs/registry; C11 |
| U196 | Analogy candidate/judge declarations | hylla_link_corpus concepts, embed_base_url/model, judge_base_url/model, thresholds_toml, budget, models_toml, embed_algo_id, run_id, resummarize_attempt | No universal thresholds; positive budget and attempt; explicit model declarations | SHIPPED legacy caller-configured pipeline; separate from serve's bounded provider config | MISSING | C4 concepts.rs/link.rs; C1 thresholds.rs |
| U197 | Per-model analogy thresholds | thresholds_toml with exact model table entries embed and judge | Required exact model key; no fallback model or universal threshold | SHIPPED parsing/lookup; threshold table accepts floats without a general range guard here | MISSING | C1 thresholds.rs:20–65; C4 link |
| U198 | Analogy runtime and correctness limits | Current link_corpus HTTP adapters and slug cards | Authless OpenAiCompat::new for embed/judge; no configured timeout proof; direct ChatModel judge | SHIPPED but nonconforming to DL-300/timeout invariant; do not claim every route is harness-backed or exact-sense-safe | WRONG | README unqualified linking overview; DL-116/300; C4 concepts.rs:801–890; C5 openai_compat.rs |
| U199 | Self-pair filtering and reported work | link_corpus report | Self-loop candidates excluded and counted; budget limits judged work | SHIPPED; edge validation only calls permits self-edge | MISSING | DL-150/153; C11 concept/link; C4 |
| U200 | Retraction source selection and offline default | CLI ingest retractions --artifact-id ID [--branch NAME] [--rw-csv FILE] [--query-doi DOI repeat] [--live] | Branch main; offline by default; query-doi without --live refuses; no bundled CSV | SHIPPED CSV/Crossref/OpenAlex ingestion; download/use source data yourself | MISSING | DL-10; C2 retraction.rs:47–67; C5 retraction |
| U201 | DOI matching and conflicting reports | Retraction pipeline and DOI bindings | Unmatched retained/reported; deterministic conflict winner and skipped/out-of-scope/retry results exposed | SHIPPED; no paper node invented for an absent DOI | MISSING | DL-10/33; C2 retraction report; C5 retraction |
| U202 | Retraction value map | Current fixed code, not config keys | Retracted 0.0; Concern 0.5; Corrected 0.5; Reinstated None | SHIPPED graded floats; custom map post-MVP RM28; DL-10 provisional .05/.5/.85/1 is superseded | MISSING | DL-257; C5 retraction/apply.rs:96; RM28 |
| U203 | Current versus refuted result visibility | Default open windows and ranking | Refuted current nodes remain eligible; suppression by rank, not removal | DESIGNED every-surface zero rank; weighted search partially implements, unranked reads/nav and weight<1 limit guarantee | MISSING | DL-245/257; C4/C11 |
| U204 | Stale-review propagation and configurable frontier | Planned declaration-backed dependency closure and later enrichment | Flag transitive actual dependants; no automatic rewrite; no unrelated-version propagation | DESIGNED; review_due has no production raising writer; schema index missing | MISSING | DL-217/257; SPEC INV-051; C7/C10 |
| U205 | Refutation legitimacy and reversal | Planned community legitimacy and reversible flags with audit history | No corpus-scale truth determination; no MVP user-clear/reversal workflow | DESIGNED post-MVP RM29; external Reinstated fact is not this workflow | MISSING | DL-257; RM29; C5/C10 |
| U206 | Version-matched external dependencies | Planned depending-node declaration and later materialization | Absent library is data, not a synthetic node; edge only for exact used version, no compatible-range guess | DESIGNED; current import target builder still creates synthetic nodes and lacks version joins | MISSING | DL-261; C5 builder/code.rs; SPEC I |
| U207 | Topological communities and edge weights | Planned user-declared weighted graph projection and map-equation detector | Imports weighted; containment low/zero; hierarchical, undirected, PRNG-free; Markov time fixed at 1 for MVP | DESIGNED integrated detector/weight surface; ConceptGroup projection is not this capability | MISSING | DL-149/173/254/309; C4 analytics; SPEC DES-140 |
| U208 | Community quality claims and knobs not offered | Planned community analysis | No PRNG seed, no exposed Markov-time control; no statistical significance, Leiden optimality or text-quality claim | DESIGNED limits; never invent a required CPM gamma under current map-equation design | MISSING | DL-173/309; DEFERRED |

### Additional designed controls and explicit roadmap boundaries

| ID | What users can declare or must know | Where | Default / refusal / limit | Implementation state | README | Evidence |
| --- | --- | --- | --- | --- | --- | --- |
| U209 | Spawn depth budget | Planned workflow definition spawn_budget.max_depth | Required declaration; descendants narrow only; numeric shipped default not established | DESIGNED; no spawn_budget field in current definition schema | MISSING | SPEC DES-180; C9 def.rs/runtime |
| U210 | Total spawn budget | Planned workflow definition spawn_budget.max_total_spawns and durable ledger | Explicit bound; retries count, cache hits/resumed completed steps do not | DESIGNED; run concurrency settings are not this total budget | MISSING | SPEC DES-180; C9/C12 |
| U211 | Workflow reentrancy policy | Planned workflow definition spawn_budget.reentrancy | forbid or allow explicitly; missing budget refuses | DESIGNED; no implicit top-level bypass or inferred depth-zero reset | MISSING | SPEC DES-180; DL-186; C9 |
| U212 | Scope kinds, languages, and tool allow/deny sets | ScopeBinding kinds_allow/kinds_deny, language_allow/language_deny, tools_allow/tools_deny; planned declared profiles | Allow absent: unrestricted; allow empty: none; deny empty: no exclusions; current literal deny wins overlap | DESIGNED hierarchical allow/overlap refusal and user path; SHIPPED literal Rust scope/filter substrate does not meet that design | MISSING | SPEC INV-142/143/DES-110; C4 scope.rs/filter.rs |
| U213 | Algorithm provenance filters and confidence threshold | Planned immutable versioned algorithm registry and declarations | Allow/deny AND confidence threshold; literal overlap refuses; replay status explicit | DESIGNED; not exposed in current MCP search/schema | MISSING | SPEC DES-142; C4/C10 |
| U214 | Re-review cadence | Planned declaration mode/interval/sample_rate/minimum_confidence_delta/algo scope | Mode explicit; no universal schedule; algorithm-version changes may trigger marking | DESIGNED, unresolved cadence; no current scheduler-controlled settings path | MISSING | SPEC DES-130; C1/C3/C7; DEFERRED |
| U215 | Curated edge metadata and algorithm metadata | Planned two separate open key/value bags | Empty/absent until declared; Hylla-queryable fields require indexed columns | DESIGNED; current graph_edit metadata tool changes node name/content, not arbitrary bags | MISSING | DL-224; SPEC DES-114; C8/C10 |
| U216 | Concept annotations and ontology references | Planned external_refs, domain, aliases, provenance, parent/children/depth and relation vocabulary | User annotations; external refs not fetched/validated/joined automatically | DESIGNED additional concept model; current concept DTO domain is not all these fields | MISSING | SPEC DES-141; C4 concepts; C10 |
| U217 | Language attributes and cross-language relations | Planned indexed node_language and language-neutral code fields/extensions | Code or human-language attribute; no repo-wide language default; uncertain visibility unknown | DESIGNED universal model; keyword language filter today does not prove doc-language column | MISSING | SPEC DES-104/113/115/116; C4/C10 |
| U218 | Desktop graph display filters | Tauri graph view query scope/kinds/include_concept_groups | Empty kinds: declaration-level projection; include_concept_groups false | SHIPPED; graph display is not corpus mutation or full-body dump | MISSING | C6; hylla-fe-api/src/dto.rs:249–262 |
| U219 | Frontend development endpoint | HYLLA_FE_API_ADDR plus corresponding client transport | 127.0.0.1:4952 devserver; not MCP transport | SHIPPED development surface only; no listener started in this audit | MISSING | SPEC DES-154; hylla-fe-api/src/bin/devserver.rs; app/src/lib/hylla |
| U220 | Single-URL static web ingest | Planned user URL; no crawl declaration in MVP | Static extraction first; empty extraction reported; one URL per invocation | DESIGNED; no hylla-web crate or CLI/MCP web-ingest entry in current tree | MISSING | DL-251; RM26; C2/C4 |
| U221 | Optional user browser/driver | Planned declared browser route | No bundled or auto-downloaded browser/driver; absent required route fails loudly | DESIGNED; no current browser config key to publish | MISSING | DL-251; C1/C2/C4 |
| U222 | Robots, batching and responsible web automation | Planned web-ingest docs; no working robots policy selector | MVP design does not request/honor robots.txt for a user-supplied URL; no crawling | DESIGNED; robots policy/rate-limit decision post-MVP RM26, not guaranteed enforcement | MISSING | RM26; DL-251 |
| U223 | External commits and dirty overlay | Planned watcher/declaration or optional hook; current explicit ingest/GDD recovery | No automatic external-change reconcile promised | DESIGNED post-MVP RM16; current dirty checks and WAL are narrower | MISSING | SPEC DES-161/163; DEFERRED; C8 |
| U224 | Automatic release detection for non-code/native schemes | Planned ingesting agent asks user if uncertain | No guessing; current explicit release/label or git ordinal | DESIGNED post-MVP RM17/RM14; not a current dialogue flow | MISSING | DEFERRED; C2 ingest |
| U225 | Dependency/reference drill-down depth | Planned user depth/budget declarations | No automatic clone/network recursive ingest now | DESIGNED post-MVP RM9 with trust/sandbox work | MISSING | DL-45; DEFERRED RM9/RM20/RM21; C5 |
| U226 | Non-code format conversion and richer extraction | Planned document loaders/conversion/multimodal pipeline | Code/Markdown MVP editing; no docx/EPUB/PDF round-trip guarantee | DESIGNED post-MVP RM30; PDF read ingestion is separate | MISSING | DL-258; SPEC DES-121/131/132; C7 |
| U227 | Scientific trust propagation | Planned evaluated TrustRank and regenerative side table | No validated propagation default; external veracity facts remain distinct | DESIGNED evaluation-gated EG1; not present corpus truth detection | MISSING | SPEC DES-184; DEFERRED; C11 |
| U228 | User-triggered staleness checks | Planned GDD-project workflow declaration | User chooses whether/event/schedule, stale definition and response; report only, no automatic updater | DESIGNED post-MVP RM38; Hylla repo's own 72h policy is not user's fixed policy | MISSING | RM38; DL-311; C9 |
| U229 | Artifact deprecation lifecycle | Planned authority-gated workflow state declarations | User declares allowed actors/transitions; no ordinary-agent destructive cleanup authority | DESIGNED post-MVP RM36 | MISSING | RM36; C9 |
| U230 | Hosted accounts, sync, sharding and alternate backend | Planned separate hosting/storage capabilities | Current local embedded libsql; account/token issuance excluded from MCP | DESIGNED hosted/sync/sharding/Nebula/mobile/remote features; not current settings options | MISSING | SPEC DES-153; DEFERRED RM10/11/13 and open questions; C2/C4 |
| U231 | Vulnerability analysis scope | SARIF ingestion/check library and graph joins | Supplied scanner results; Hylla does not install/run all named scanners or decide vulnerability truth | SHIPPED parsing/check substrate; full outward scan workflow not established by registry | WRONG | README Honesty scanner sentence needs qualification; C11 hylla-checks/sarif_ingest.rs; C2/C4 |
| U232 | Prompt-injection guarantee | Template boundary and caller/harness behavior | Explicitly unsolved; fence reduces exposure, not protection guarantee | SHIPPED limitation correctly stated | CORRECT | README Honesty; HYLLA §1; SPEC open questions |

## Decision resolution and scope ledger

This table resolves product rulings; it is evidence for the audit, not proposed README prose. The README should state present behavior and future scope without recounting decisions.

| Subject | Controlling resolution |
| --- | --- |
| Declaration ownership and harness behavior | DL-41, DL-155, DL-157, DL-158, DL-160, DL-197, DL-304. Earlier mandatory allowlist/sole-file-surface claims are defaults users can replace; sealed authority and accurate reporting remain requirements. |
| Config precedence | DL-89 and DL-227 describe a settings-over-file recommendation; current CLI bytes put explicit file over stored model rows. Report actual precedence and flag the disagreement, rather than teach a precedence the reader does not implement. DL-231 locates aggregate defaults outside a model leaf. |
| Agent admission, routes, and inventory | DL-172/186/187/188 establish strict capability admission, durable lookup and stored routes. DL-183 rehomes conversion above settings. DL-286 supersedes DL-176's runtime-sourced inventory and ratifies DL-244 except its unsupported per-invocation-text analogy. |
| Secret declarations | DL-164/169/206: environment names persist, values resolve live. DL-289 limits refusal to env-value maps and preserves argv. DL-290 permits command sources with declaration-time plaintext warning; it supersedes DL-206's command-source deferral. RM34 separately defers credential scoping. |
| Ingest modes, splitting, UUIDs | DL-296 gives three modes, full default. DL-319's structural-only deferral is reversed by DL-320. DL-320 also replaces the token-sized user split declaration in DL-218/223/246 with characters while retaining model-token compatibility checks, new _N nodes and the fixed summary-embedding rule. DL-321 broadens DL-217 to every database row. |
| Prompts and kinds | DL-195/253/262 distinguish semantic taxonomy from body resolution. DL-262's amended MVP body order is settings → builtin, not settings → file → builtin. DL-263/272 allow explicit exact-key UNFENCED with reporting; copied/legacy mismatches refuse rather than invent a fence. DL-266/267 specify bounded Unicode identity, DL-302 adds NUL refusal, DL-297 adds groups/granularity/facets, DL-298 moves canonicalization to builders, DL-299 separates embedding rendering. |
| Prompt consumers and generation | DL-260/RM32 defer only Extract/Refine/CrossJudge consumers; a present template is not a consumer. DL-193 and DL-300 require harness generation and remove direct ChatModel generation. Neither makes an unfinished route shipped. |
| Ingest trust | DL-250 supersedes DL-249's never-execute clause and the older DL-1/40b/static-only wording. LSP-assisted ingestion is MVP-required; safety is a trusted-input assumption with a point-of-use warning. Current static code is narrower. GDD consent survives independently. |
| Temporal/version identity | DL-3 explicit semver wins; DL-24 reverses DL-22's version=NULL interim for git ordinals; DL-25 retains MCP/FE auto-git parity deferral. DL-219 distinguishes snapshot fields from release identities. DL-257 requires omitted-temporal-input open windows, but current MCP DTOs still require a pin. |
| Re-ingest and working state | DL-228/233/269 retain declarable file-root inventory; later DL-270/271 are implementation corrections, not user knobs. DL-234 supersedes DL-232: default refuse, explicit transactional cleanup. DL-240 requires a real abandon remedy for old checkpoint payloads. DL-256/RM27 leave unchanged-content refusal post-MVP with release-stamp and post-wipe recovery exceptions. |
| GDD | DL-60/82/84/85/86 describe the current working-band/TOFU/commit mechanisms; DL-160 says commit records hash provenance, not an ordinal stamp. DL-243 declares separate default editor/summarizer identities. DL-258 extends development scope to code and Markdown. DL-322 supersedes the live-state/copy and non-git boundary assumptions of older DL-60/221: graph+files copy, user grouping, file-first merge, original-hash guard, retention. Internal working-band survival is open. |
| Concepts and credibility | DL-116 exact senses defeat README slug collapse. DL-150/150a allow only calls self-loops; DL-153 reports filtered self-pairs. DL-257 ratifies current fixed graded retraction values and current-but-refuted visibility; RM28/29 defer richer grades and legitimacy/reversal. Do not revive DL-10's provisional .05/.5/.85/1 map. |
| Dependency/community meaning | DL-261 supersedes synthetic absent-dependency stubs and requires exact version matching. DL-149/173/254/309 choose weighted imports and map equation. Read DL-309's amended body: hierarchical and undirected, PRNG-free, Markov time 1, no exposed seed/resolution dial. Do not copy its stale two-level heading or SPEC's CPM-γ language. |
| Workflows and app | DL-294 makes the app a terminal and GDD mutation MCP-only; no missing GUI GDD editor should be invented. DL-295's bidirectional board communications are MVP-required but dogfood-deferred. DL-311/312 require event causality, continuation/retry capabilities and open registries; earlier closed vocabularies are seeds. |
| Web and roadmap | DL-251 gives static-first single-URL/BYO-browser/no-download design; RM26 owns robots/automation policy. RM9/14–17/19–23/27–30/32/34–38 and EG1/EG2 remain explicit scope limits; their older static-ingest/non-git prose cannot override DL-250/322. |
| Distribution, size, licensing, process | DL-308 establishes the MPL preference/permission; RM37 defers registry publication. DL-314's 45 MiB goal supersedes older 30/36/38/40 MiB goals and is **not a user limit**. DL-141 makes HYLLA the constitution. Planning personas, role-model assignments, QA round budgets and cascade rules (including DL-303/306/313/315–318) govern this repository's development, not user product settings. |

SPEC still contains incompatible older design prose: DES-112 synthetic stubs versus DL-261; DES-120 token-sized splitting versus DL-320; DES-140's required resolution parameter versus DL-309; DES-162/164 git-only premises versus DL-322; INV-191/static-only ingestion versus DL-250; INV-140's transport exclusivity must not foreclose DL-295's still-open mechanism. These are upstream documentation defects, not reasons to repeat them in README. No source was edited to resolve them.

## settings.db: every current table and its user surface

There are **13 current logical tables** at schema version 17. Temporary migration tables such as harness_profiles_v11 and prompt_templates_v13 are not additional product stores.

| Table | User-facing role and reachable management |
| --- | --- |
| settings | Generic JSON key/value substrate. Model rows use models.<algo_id>; Tauri and MCP model tools manage them. Generic storage is not a generic effective-settings API. |
| harness_profiles | Named argv/cwd/config/MCP-seed/output/timeout/API profiles; Tauri CRUD. Stored values do not prove complete spawn honoring. |
| prompt_templates | Exact group/node_type/action bodies; Tauri CRUD. No prompt-management tool in MCP registry. |
| workflow_defs | Named versioned JSON definitions; Tauri save/list/get; CLI reads and validates them. |
| trusted_paths | Repository/directory trust decisions, artifact binding and durable reservation state; CLI/desktop trust surfaces. |
| workflow_events | Durable event envelopes, IDs/cursor/timestamps/scope/run/step/name/payload; desktop event query. This is not the separate tool-call audit database or an activation-causality join. |
| lsp_servers | Language/command/args/root markers; CLI and settings substrate, consumed by GDD. |
| gdd_sessions | Artifact/branch session/shadow ownership/generation; lifecycle through GDD tools, not a free-form user settings editor. |
| usage_skills | Named editable instruction text; onboarding install exports and records content. Not the same store as graph-pull SkillDef execution. |
| agent_routes | Agent type/kind/profile/model/policy/upstream argv/env names/deny-set reference; Tauri set/list and resolver. No persisted pin_tools inventory yet. |
| summary_granularity | Opaque group/node-type value; storage CRUD only in inspected registered product paths. |
| prompt_groups | First-class group identity; storage CRUD/reference guards, no registered group CRUD product surface. |
| workflow_composites | Named JSON bodies overriding shipped composite definitions in declaration loading; no registered Tauri/MCP management surface. |

The model payload shared by Tauri/MCP contains model, reasoning_effort, max_input_tokens, max_batch_tokens, embedding_dim, tokenizer, fallback_policy and margin. **max_batch_items is a config-resolver field, but is absent from that payload.** Do not advertise identical editable fields on all surfaces.

## MCP registry coverage

The registry contains **37 wire names: 36 non-planned entries and one planned entry**. “Non-planned” is the registry bit, not proof that every requested mode succeeds. Full ingest is the clearest counterexample.

| Family | Exact registry names | Immediate user contract |
| --- | --- | --- |
| Retrieval | hylla_search, hylla_node_full, hylla_graph_nav, hylla_imports_find | Scope/pin required; keyword and restricted vector modes; explicit navigation depth. |
| Analytics | hylla_god_nodes, hylla_shortest_path, hylla_graph_stats, hylla_concept_group | Explicit god-node limit; directed shortest path; groups are sense membership. |
| Audit | hylla_audit_query_workflow, hylla_audit_query_agent, hylla_audit_query_run | Durable audit queries by supplied identity; limit optional. |
| Model administration | hylla_settings_model_set, hylla_settings_model_get, hylla_settings_model_list | Operator's unbound server only, even for reads; list optional limit. |
| Summaries | hylla_enrichment_context, hylla_submit_summary, hylla_enrichment_ready | Pull context/readiness, submit explicit summary items; no automatic generator. |
| Concepts | hylla_submit_concepts, hylla_link_corpus, hylla_concept_extract_ready, hylla_concept_extract_mark_done | Exact sense selection; explicitly configured legacy linking; artifact-level done marker. |
| Skills | hylla_skill_run, hylla_skill_list | Four compiled choices on MCP; CLI accepts an authored TOML file. |
| Edits | hylla_graph_edit, hylla_graph_edit_add_node, hylla_graph_edit_add_edge, hylla_graph_edit_update_metadata, hylla_graph_edit_remove_edge | File legs edit_region/create_file/delete_file/move_file plus graph mutations; trust/authority and current in-place behavior. |
| GDD lifecycle | hylla_gdd_commit, hylla_gdd_abandon, hylla_gdd_resume, hylla_gdd_read | Commit message/dirty override, abandon force override, explicit scope and session rules. |
| Shadows | hylla_shadow_copy, hylla_shadow_diff, hylla_shadow_merge | Graph-only branch operations; not paired file workspaces. |
| Planned shadow tool | hylla_shadow_delete | planned=true; not callable as an implemented delete operation. |
| Ingest | hylla_ingest | repo/artifact/branch/semver required; blob_root optional; mode full defaults to refusal. |

No registry tools offer prompt/group/granularity/harness/route/composite CRUD, workflow start/resume, trust or LSP administration, retention settings, browser declarations, credential minting, or chunk-size controls. Do not invent a wire name for any of these. Desktop command registration also does not establish MCP parity.

## Sentence-level README review

Line anchors refer to the audited README. These are edits the orchestrator should make; no README change is made here. A multi-clause sentence can contain both a true mechanism and an overclaim.

| Location / exact identifying wording | Finding and required disposition |
| --- | --- |
| 5–7: “ingests polyglot code, documents, and configuration … enforces … summaries, mints … edges” | Split capabilities/status. Structural ingest, explicit summary submission, and legacy linking exist; automatic full ingest is unavailable and linking has the recorded provider/sense limits. The introduction must not read as a complete working pipeline. |
| 15: “pure-Rust rebuild” | The implementation workspace is Rust, but the product also uses TypeScript/React, native pdfium and QuickJS. Use “Rust core” if pure-Rust implies no native/other-language runtime. |
| 16: “There is no installable binary yet” | Narrow to release/distribution status. Local manifests define a buildable CLI binary; this audit did not query release channels or execute installation. Do not equate absent crates.io publication with no binary that can be built from source. |
| 16–20: prior Go/Wails “proved the core mechanisms end-to-end”; “cleaner storage seam” | Historical narrative and unsupported comparative proof in the requested evidence set. Remove from outward present-state prose or move a substantiated release-history account elsewhere. Active-development/Apache status can remain. |
| 31–33: “builds all of it … becomes a single bounded query” | Overclaim. Ignore/skip rules, unresolved/versionless dependencies, incomplete loaders, depth/count limits, and follow-up reads prevent an all-corpora/single-query guarantee. Describe an initial query plus explicit traversal. |
| 37: “deterministic, token-aware graph pull” | False as a shipped skill contract: SkillDef bounds nodes; findings cap is 256; MCP choices fix bound 50. Token-budgeted skill pagination is an owed contract. |
| 44–47: cheap model/premier model comparison | Unsupported outcome/quality comparison with no model, fixture, cost or method. Remove; deterministic context can be described without promising comparative reasoning quality. |
| 51–64: structural graph, bottom-up summaries and cross-domain analogy explanation | Preserve the enforced child-completeness mechanism, but label generation and end-to-end concept quality as incomplete. The legacy judge path's existence is not evidence of current conforming harness generation or exact-sense-safe cross-artifact linking. |
| 67–69: “one global physical concept node per slug … collapse onto a single node” | False. Exact sense IDs are authoritative; multiple homonyms share a slug; ambiguous Auto requests refuse and return candidates. |
| 77–81: “Graph + Keyword + Vector + GraphRAG on libsql”; native-index/thin-projection assertions | Embedded libsql, FTS and vector capabilities are real. A separately complete/native GraphRAG product capability is not established by the bytes. Describe stored graph, FTS, vectors and Hylla traversal directly; ranking/scope work is more than merely passing through a native index. |
| 81: “Writes land through a single atomic apply(ChangeSet)” | False universal. Working-band advance, guarded CAS, promotion and typed candidate/checkpoint operations are distinct write primitives. User text can say each operation has defined transaction boundaries; no one transaction covers files, both DBs and providers. |
| 81–82: “reads are cursor-drained by default (any truncation … reported limit)” | Overbroad. Explicit depth, fixed skills/findings bounds, and vector k exist; not every truncation has an adjustable limit argument or uniform report. Document per-tool contracts. |
| 83–87: “~20 grammars”; “config and vulnerability surfaces are text-only” | The grammar count needs a reproducible inventory of the pinned bage release, not a floating approximate product metric. Config files route through bage (router has a JSON example); SARIF is structurally parsed. Distinguish ordinary config parsing from selected surface text extraction. No unsupported replacement grammar count is proposed. |
| 88–91: “original bytes are content-addressed and kept verbatim; documents also keep per-page renders” | False universal. FileBuildOutput states zero blobs for bage code/Markdown; PDF loader retains raw bytes and page images. EPUB routing is not an EPUB loader, and Markdown is not page-rendered. Narrow to the supported PDF path and explain locators/text elsewhere. |
| 92–97: “as_of_version reads”; identity and summaries stable “across structural drift” | The public API is version_pin/version_range over snapshot windows, not an as_of_version field. Temporal storage exists, but re-ingest can wipe enrichment and dependency-derived invalidation/UUID work is incomplete. Stable path identity is not a promise to retain every summary. |
| 98–107: “Corrected 2026-08-09” enrichment parenthesis, including its repeated ending | Delete the entire correction narrative. The substantive claim that hylla-runtime has empty admission/run modules and zero reverse dependencies is false: CLI links runtime, admits and calls run_admitted. The remaining issue is missing spawn inputs/full generation, not an empty runtime crate. |
| 108–111: “Corrected 2026-08-09 … SolidJS … dropped …” | Delete the whole dated correction. State only “Tauri + React + TypeScript desktop terminal, based on terax,” with attribution. Current stack is supported by manifests. |
| 112–117: keyword-only/write-only-vector correction | False. hylla_search exposes keyword and vector retrieval. Delete the dated block and document the HEAD/k/filter limitations. |
| 119–120: “this README intentionally does not hardcode version numbers” | Self-contradictory beside React 19/Tauri v2/terax v0.8.5 and the approximate grammar count. Keep only the useful statement that dependency pins live in manifests/lockfiles; fork attribution may retain its provenance where needed. |
| 124–126: “Every value below … settings.db through desktop app or MCP; nothing is compiled in unless it says so” | It is under a planned heading, which is good. Still distinguish adjustable declarations from fixed invariants (summary embedding/UUIDs), mechanisms rather than values (file-first merging), and the newly ruled shared-project TOML/cache model. No implied existing controls. |
| 141–143: planned ingest modes | Correct full-default/structural intent, but incomplete and misleading without the shipped embeddings mode and current full/structural refusals. Add a present-state mode table before planned behavior. |
| 147–152: named scanner output ingestion “as SARIF and correlating it” | SARIF/check/join substrate exists, but no generic scanner invocation/install or public SARIF command/tool appears in the audited CLI/MCP inventories. Say it can represent supplied findings; do not imply the named scanners run for a user on ingest. |
| 163–165: “all paths use real infrastructure — no behavioral mocks” | False. FakeEmbedder, Stub and recording/counting embedders exist under test boundaries. Say embedded-storage tests use real libsql; test doubles and live provider tests serve different checks. |
| 169–177: build/test/CI description and “only live … tests are opt-in” | Root cargo workspace excludes app/src-tauri. Root gate does not certify frontend/native app; nextest/coverage may visibly skip when tooling is missing. Optional native harness/LSP/pdfium and ignored integration paths also exist. Keep the root commands with exact scope and separate app prerequisites. |
| 181–184: workspace includes “the Tauri app” | Organizationally in repository, but not a root Cargo workspace member. Distinguish repository crates from the separately built app. |
| 189–190: CLAUDE.md as “project constitution” | Wrong authority after DL-141. Point to HYLLA.md; SPEC provides normative details, decisions log resolves rulings, DEFERRED separates roadmap. |
| Licensing footer | No contrary package-license evidence established here. Retain attribution; this audit does not certify the transitive license closure or make a new legal claim. “No GPL/…” is an ongoing release/build assertion needing its own dependency evidence, not validated by the README audit. |

**HYLLA §8 correction-narrative ban:** README has three dated parenthetical narratives, with **four occurrences of “Corrected 2026-08-09”** because the enrichment one repeats it. Remove all three whole narratives, including old/new stack explanations, code-search commands, and DL-history text. Replace with current-state statements. This audit necessarily identifies offending text; it does not propose reproducing it in README.

## Concrete scope details the compact README must link or carry

The structural skip list currently excludes these exact filenames: Cargo.lock, package-lock.json, yarn.lock, pnpm-lock.yaml, go.sum, poetry.lock, .DS_Store, Thumbs.db. Directory components: node_modules, vendor, target, dist, build, .git, .cache, __pycache__, graphify-out, .hylla. Binary/archive/image extensions: exe, dll, so, dylib, a, o, class, pyc, zip, tar, gz, 7z, rar, png, jpg, jpeg, gif, ico, bmp. This is the **structural walker**; selected dependency/config surface collectors can still inspect lockfiles. Do not tell users to add a nonexistent config override, or promise .rgignore support just because a deferred note mentions it: the inspected walker explicitly configures the ignore crate, not a custom .rgignore filename.

GDD file operands are concrete: edit_region takes node_id/new_text; create_file takes path/content; delete_file takes path/expected_raw_hash; move_file takes from/to/expected_raw_hash. Graph metadata tools take repo_path for trust and corpus=false by default; artifact/branch are required when not corpus-scoped. add_edge requires endpoints/family/confidence, with optional relation/tier; update_metadata offers name/content, not arbitrary metadata bags. GDD abandon force=true can restore over externally changed touched files. Ingest checkpoint abandon requires the exact candidate shown in its refusal; it is not that destructive GDD operation.

Semver is the sortable major/minor/patch triple with each component below 2^21; prerelease/build text belongs in the label, not a silently invented total order. A git hash is provenance mapped to first-parent ordinal by ingest, whereas a GDD commit's ordinal-named result is not proof that it recorded a GitOrdinal release stamp.

Defaults exposed through libraries but not working configuration must remain labelled: document chunk 500/1000/100 characters, six PDF caps, four MCP skills bounded at 50 nodes, 256 findings, hook resource limits, literal scope deny precedence, fixed retraction map, and audit-retention type. Those values explain current behavior; they do not establish HYLLA's promised editable-definition control.

## Proposed README structure

Use this order so a new user sees the usable path and its limits before architecture:

1. What Hylla does; current capability table.
2. Build and connect a harness.
3. Where declarations and data live.
4. Configure an embedding provider and models.
5. Ingest modes, input scope, versions and cost.
6. Search, navigation and skills.
7. Trust, language servers and current GDD behavior.
8. Prompts, concepts and retractions.
9. Harness profiles, workflows, credentials and audit.
10. Designed controls not yet available.
11. Post-MVP boundaries.
12. Contribution/reference/license links.

Keep the detailed control tables near their workflows, using collapsible tables if length warrants it. The inventory is the migration checklist for this text: a terse README may link to a maintained user reference, but not to an unbuilt control or to an internal decision log as its sole explanation. No new reference file is created by this audit. The sections below are proposed user-facing text, not claims of work performed during this audit.

### Proposed opening and status section

> Hylla is a local graph-context provider with a Rust core, an MCP server, and a desktop terminal based on terax. It parses source and supported documents into a versioned graph, lets an agent submit grounded summaries, and provides search, navigation and reusable graph pulls called skills.
>
> Hylla is in active development. You bring your own agent harness and embedding endpoint. A feature described as planned below is not a working control yet.

| Available in the source implementation | Current limit |
| --- | --- |
| CLI and MCP structural/content-embedding ingest | Select embeddings explicitly. Full is the default but returns an unavailable error. |
| MCP keyword and vector search | Vector search needs k and supports HEAD only, without keyword filters, ranges or cursors. |
| Bottom-up summary submission | Hylla checks child completeness; full automatic summary generation is incomplete. |
| Concept sense submission and graph groups | Exact sense identity is supported; the legacy analogy-linking path has separate provider and correctness limits. |
| Trust-gated GDD tools | Current tools edit live files. The paired-copy workflow described below is planned. |
| Desktop terminal, graph and settings surfaces | Stored settings do not all have complete runtime consumers or MCP equivalents. |

### Proposed build and connection section

> Build the CLI from the repository:
>
> ```sh
> cargo build --locked -p hylla-cli
> ./target/debug/hylla --help
> ```
>
> This builds the CLI, not the desktop app. The desktop has a separate Tauri manifest and the Node/pnpm requirements in app/package.json. Registry publication is pending; use the source-build instructions rather than assuming cargo install hylla is available.
>
> In your harness's MCP configuration, launch the built binary with an explicit config file:
>
> ```json
> {
>   "mcpServers": {
>     "hylla": {
>       "command": "/absolute/path/to/hylla/target/debug/hylla",
>       "args": ["--config", "/absolute/path/to/hylla.toml", "serve"]
>     }
>   }
> }
> ```
>
> Complete the embedding declarations below before starting serve. Hylla uses stdio MCP; its stdout is protocol traffic. Use the same config and data root for ingestion and serving.
>
> An unbound serve process is the operator surface and can manage model settings. A spawned agent should receive its declared, sealed tool and argument policy. A bound server takes --artifact-id, --branch and --version-pin together; a partial tuple is an error. --version-range can narrow its window, and --session-id/--shadow-id carry write-session identity.
>
> --json selects structured CLI reports. It does not turn serve into a JSON command runner, and capability mint deliberately prints a bare token. --help on each command describes its actual arguments.

### Proposed configuration and data section

> Pass a TOML file with --config. Hylla does not currently discover a project hylla.toml automatically. Ordinary CLI settings resolve from defaults, then that file, then environment variables. On the wired model-runtime path, saved model settings are inserted before the explicit file, so file and environment values override the desktop/MCP row.
>
> Environment names start with HYLLA_. Two underscores separate nested keys: HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS maps to models.embed_content.max_input_tokens. Use TOML for arrays. Export credentials through your shell or your own environment tooling; Hylla does not load a .env file for you.
>
> Run hylla --config /path/hylla.toml config show to inspect resolved data paths and their sources. It reports paths, not a full effective-settings dump. A successful arbitrary settings.db write does not make a key operational.

| Setting | Current default / effect |
| --- | --- |
| data_dir / HYLLA_DATA_DIR | Platform data directory/io.hylla.app; debug builds add -dev. An explicit override is used verbatim. |
| storage.db_path | hylla.db under that root; changes only the corpus path. |
| settings.db | Declarations and local settings under the data root. |
| audit.db | Separate tool-call/admission audit under the data root. |
| blobs/ | CLI document blobs under the data root. MCP ingest instead defaults blob_root to .hylla/blobs relative to server cwd; pass it explicitly when needed. |
| agent-runs/ and step-cache/ | Derived directories under the data root. |
| gdd.wal_dir | .hylla/gdd-wal relative to server cwd; choose an absolute path for a predictable recovery location. |
| lagom.policy_root | Required policy-asset root for workflow route assembly; no guessed default. |
| RUST_LOG | info when unset. A blank value warns and uses info; invalid syntax errors. Logs go to stderr. |

> hylla data migrate copies the legacy .hylla/db.sqlite3 and blobs into the resolved data root, preserving the source. It refuses an existing destination, absent source or memory database target. Settings upgrades can refuse unsupported schemas or an ambiguous legacy harness command rather than dropping your declaration.

### Proposed embedding-provider and model section

> Hylla chooses no embedding provider or model for you. Declare an OpenAI-compatible endpoint and a matching model. Local and remote endpoints use the same declaration shape. The provider/model string selects the provider table; the part after the first slash is sent as the provider's model ID.
>
> For the current content-ingest and vector-query route, configure models.embed_content. Your endpoint, output dimension and tokenizer must actually match the chosen model. Only cl100k_base is wired as a tokenizer today; another name is refused. This is a compatibility limit, not a recommendation to label an incompatible model cl100k_base.

| Key | What to supply |
| --- | --- |
| models.embed_content.model | provider/model_id; required. |
| models.embed_content.embedding_dim | Positive vector width returned by that model; required. |
| models.embed_content.max_input_tokens | Positive per-input model cap; required. |
| models.embed_content.tokenizer | cl100k_base only if it matches the model; required. |
| models.embed_content.margin | Nonnegative token margin; omitted means 0. |
| models.embed_content.fallback_policy | reject is the currently usable over-cap raw-content policy. split refuses oversized work as unavailable; resummarize is not valid for raw content. |
| providers.PROVIDER.base_url | Your endpoint URL; required. |
| providers.PROVIDER.auth_mode | Explicit none or api_key. |
| providers.PROVIDER.key_env_var | Environment variable name required for api_key; omit for none. A missing or blank live key fails. |
| providers.PROVIDER.timeout_ms | Positive total timeout in milliseconds; required, no default. |
| providers.PROVIDER.connect_timeout_ms | Positive connection timeout in milliseconds; required, no default. |

> Do not put a key value in key_env_var. It names the environment variable to read. A declared provider failure stops bounded ingest/query embedding; Hylla does not silently continue without embeddings.

| Adjustable batch key | Default |
| --- | --- |
| embeddings.batch.max_batch_tokens | 300000 aggregate tokens per request |
| embeddings.batch.max_batch_items | 2048 inputs per request |
| models.ALGO.max_batch_tokens | Inherits the aggregate token default |
| models.ALGO.max_batch_items | Inherits the aggregate item default; config/environment only today |

> Every batch bound must be positive. A per-input token cap and an aggregate batch cap solve different problems; declare both correctly for your provider.
>
> Desktop model settings and the operator-only MCP tools hylla_settings_model_set/get/list manage model, reasoning_effort, max_input_tokens, max_batch_tokens, embedding_dim, tokenizer, fallback_policy and margin. reasoning_effort accepts low, medium, high or xhigh. Algorithm IDs use lowercase ASCII letters, digits and single underscores, without a trailing underscore. The current payload does not contain max_batch_items.
>
> A saved model row does not prove its algorithm has a running consumer. Restart serve after changes that should affect its configured embedder; settings writes do not replace an already constructed runtime.

### Proposed ingest, scope and recovery section

> Ingest only trusted code. The MVP design includes language servers that can run build scripts, macros or plugins, and has no ingest-side trust gate. The current structural ingest implementation still uses static resolution; LSP-assisted ingest is unfinished. GDD has a separate trust gate.

| Mode | Current result |
| --- | --- |
| full, including omitted mode | Refuses because full summary generation is unavailable. |
| embeddings | Builds structure and raw-content embeddings, without summaries. |
| structural | Has no embedding runtime; ordinary embedding-eligible content still refuses. The general labelled structural-only mode is planned. |

> With a complete embedding config, the current CLI path is:
>
> ```sh
> ./target/debug/hylla --config /path/hylla.toml ingest repo /path/project \
>   --artifact-id my-project --branch main --mode embeddings
> ```
>
> artifact-id names the corpus artifact; branch names its development line and defaults to main on CLI. Choose both deliberately: identical source under a different artifact ID gets separate graph history and embedding work.
>
> The walker honors .gitignore, .ignore and global git excludes, then applies a compiled skip list for caches, build output, vendored directories, selected lockfiles and binaries. Selected dependency collectors inspect some lockfiles separately. A Hylla-specific include/exclude declaration and one-run override are planned; they do not exist as a CLI flag or config key today.
>
> Code and Markdown use the source parser. Supported PDF loading retains original document bytes, page images and extracted text. Select the native library with doc.pdfium_lib_path; missing configuration produces reported document skips, and a bad declared library fails. MCP PDF loading currently reads that path from HYLLA_DOC__PDFIUM_LIB_PATH rather than serve's config file. EPUB routing does not provide an EPUB loader, and document-format conversion is not available.
>
> Do not assume every code or Markdown source has a content-addressed backup: their graph text/locators differ from PDF blob storage. Ignore and parser/loader coverage also limit what an ingest represents.
>
> Clean git ingestion records first-parent ordinal and hash provenance; shallow history refuses. --release-version MAJOR.MINOR.PATCH takes precedence over an automatically derived ordinal. --release-label is display text. Non-git sources do not receive a guessed release. MCP hylla_ingest instead requires repo, artifact_id, branch and a bare semver version.
>
> Dirty git input refuses by default. --allow-dirty is explicit and suppresses clean-HEAD provenance mapping. --doi attaches a normalized DOI to a single document root; a binding error may be reported after structural ingest committed, so check the whole report.
>
> **Before re-ingesting:** current ingest can delete GDD working rows during reconciliation, even if later work fails. Finish or deliberately abandon edit sessions first. The planned default refusal and transactional override are not implemented.
>
> Re-ingesting unchanged content is not reliably detected. It can replace existing summaries and repeat embedding work. Unchanged-content refusal is post-MVP; graph deduplication across different artifact IDs is not promised.
>
> An unsupported retained checkpoint reports an exact candidate and an abandon remedy:
>
> ```sh
> hylla --config /path/hylla.toml ingest abandon \
>   --artifact-id my-project --branch main --candidate CANDIDATE_FROM_ERROR
> ```
>
> Replace CANDIDATE_FROM_ERROR with the reported integer. This clears the named ingest checkpoint; it is not GDD abandon and does not authorize arbitrary history deletion. Older-version ingest and automatic reconstruction of missing history are not supported.

### Proposed search, navigation and skills section

> Start with hylla_search, then inspect node IDs or follow graph edges. Read tools require artifact_id, branch and version_pin. Use @LATEST, snapshot:<integer>, release:<major.minor.patch> or git_hash:<hash>. @LATEST is resolved before reading; a bound agent cannot use it to exceed its declared ceiling. Optional version_range narrows the read window and may not exceed the pin.
>
> Snapshot numbers describe graph history; release versions and git ordinals identify releases. Current version_start/version_end fields contain snapshot values.
>
> Keyword search is the default and searches indexed name/content. Exact kind filtering works, and imports selects a separate reverse lookup. The fields parameter is currently ignored. FTS refuses language filtering because the stored language column is absent; the imports branch also does not honor fields, language or cursor. Do not rely on these declarations to narrow results. FTS returns pages of up to 20, with ranking within each page; pass the returned cursor to continue. Vector search uses mode: {"k": 20}, where 20 is an example caller-chosen count, not a default. It only supports the current HEAD and refuses nonempty fields, imports, language, kind, version_range and cursor. A long vector query also must fit the configured model cap.
>
> Search records local usage reinforcement by default; set reinforce:false for a non-reinforcing call. This changes usage data, not the graph's versioned facts.

| Ranking control | Default |
| --- | --- |
| weights.veracity_weight | 1.0, range 0–1 |
| weights.activation_weight | 0.5, range 0–1 |
| weights.ucb_c | 1.4142135623730951, nonnegative |
| weights.decay_half_life_snapshots | 30.0 snapshots, positive |
| weights.decay_floor | 0.1, range 0–1 |

> A node's external veracity, an edge's provenance confidence, and local usage activation are different signals. Current node ranking uses veracity, activation and exploration. Setting veracity_weight below 1 weakens retraction suppression; current code does not enforce zero rank for retracted nodes across every surface.
>
> hylla_node_full reads one exact node. hylla_graph_nav needs max_hops and optionally edge_kinds. hylla_imports_find takes import_name. hylla_shortest_path returns a directed fewest-hop path. hylla_god_nodes needs limit; its default filters to behavior-carrying kinds, include_kinds supplies an exact replacement, and include_all bypasses both. hylla_graph_stats reports counts. hylla_concept_group reports concept-sense membership, not detected graph communities.
>
> Skills return a bounded starting graph, findings, leads and unknowns; they do not render a verdict. CLI skill run accepts a TOML definition with name, scope_key, positive bound, optional edge_kinds and optional checks, plus caller-supplied seeds. Unknown check names fail. Empty edge_kinds means all kinds; empty checks means no checks.
>
> MCP exposes trace-imports, trace-calls, trace-dependencies and audit-resource-pairing, each currently bounded to 50 nodes. The overall findings cap is 256 and is reported when reached. These are node/finding bounds, not model-token budgets. Custom MCP skill-file loading and token-budgeted pagination are not complete.

### Proposed trust, language server and GDD section

> GDD editing requires user-granted trust. Use the desktop trust dialog or:
>
> ```sh
> hylla trust add /path/project
> hylla trust list
> ```
>
> trust add defaults to a trusted repository. --dir grants directory scope; --deny records a denial. trust revoke removes the declaration. A filesystem-root grant is refused. Headless agents cannot grant trust to themselves. Trust paths have conservative Unicode/case matching, so a denial can apply more broadly than a grant.
>
> Trust also binds the root to an artifact and tracks in-flight reservations. After a crash, inspect trust list. Only use trust repair when you have stopped relevant sessions and servers; it repairs stale reservations and preserves durable binding.
>
> Supply the language server yourself. lsp add takes language, --command, repeatable --arg and --root-marker. Use bare --arg or --root-marker to explicitly declare an empty list; use --arg=--stdio when the value starts with a hyphen. lsp list optionally takes --limit; lsp remove removes a registration. Code editing requires its grammar and LSP; config needs its grammar, and documents are exempt from the LSP gate.
>
> Current GDD tools edit **live files**. They support anchored region replacement and whole-file create/delete/move, plus graph metadata operations. They are not the planned copy workspace. Stale source hashes, missing registrations and incompatible session state can refuse an edit.
>
> Declare gdd.commit_name and gdd.commit_email together before committing through hylla_gdd_commit. The tool takes a commit message, stages session-touched paths, and defaults allow_dirty to false. A graph-only promotion can return a null commit. It records hash provenance; ingest records the release ordinal.
>
> Use hylla_gdd_read for anchored current text and hylla_gdd_resume for a retained working band. hylla_gdd_abandon restores touched files and discards working state; force defaults to false, and true explicitly allows restoring over drifted live bytes. These operations have different effects from ingest checkpoint abandon.
>
> Graph shadow_copy/diff/merge tools are present; shadow_delete is planned. Current shadow copies do not create an isolated git worktree or copy source files. Avoid interpreting a shadow branch name as filesystem isolation.

### Proposed prompts, concepts and retractions section

> An external agent can pull enrichment context, ask which units are ready, and submit summaries. Hylla checks containment children before accepting a parent summary and persists completion so finished summaries do not need to be resubmitted on ordinary restart. Submission takes node_id, summary, algo_provenance and algo_version. It does not yet prove a separate summarizer identity or automatically generate the summary.
>
> The desktop can store prompt overrides by prompt group, node type and action. Group names are normalized to NFC, trimmed and case-sensitive; default is the default group. Full group management, per-kind granularity, ingest binding, search facets and MCP prompt editing are incomplete. A saved row should not be treated as evidence that a model call used it.
>
> Planned resolution uses the exact group's override, then that node/action's builtin. It never borrows another named group's text. Templates cover individual code blocks and file/package/project levels, paper levels, book levels including chapters, and concept actions. Semantic kind declarations select the template key. No single generic prompt substitutes for an uncovered kind.
>
> Chat templates show the instruction/data fence in editable text. Complete explicit UNFENCED declaration/reporting and safe copied-template handling are planned; missing markers must not be silently repaired. Embedding inputs have a separate planned non-fenced render contract. Extract, Refine and CrossJudge prompt consumers are post-MVP; their intended refusal is not implemented just because templates are present.
>
> Concept identity is an exact sense ID. The same slug can name different meanings. Auto selection succeeds only when it can resolve unambiguously; otherwise select an exact sense, or request a new sense with a stable UUIDv4 mint key. Keep that key across retries. Concept extraction completion is recorded for the artifact.
>
> The current analogy-linking tool requires explicit concept cards, embedding/judge models and endpoints, per-model thresholds, a positive candidate budget, model guard declarations and a run ID. It is a legacy direct-HTTP path with auth/timeout/sense limitations; it is not the completed harness-driven concept pipeline.
>
> Retraction ingestion is offline by default. Supply a local Retraction Watch CSV with --rw-csv; no dataset is bundled. --query-doi is repeatable and requires --live for Crossref/OpenAlex lookups. Reports include unmatched DOIs and conflicts. DOI binding is explicit.
>
> The current map is retracted → 0.0, concern/corrected → 0.5, reinstated → unknown. It is a fixed map, not a configurable truth algorithm. Refuted current nodes are not supposed to disappear as if deleted. Transitive stale-review marking, richer user-defined grades, legitimacy/reversal workflows and evaluated TrustRank remain unfinished or post-MVP. Hylla does not determine the truth of the scientific literature.

### Proposed harness, workflow and audit section

> You bring the CLI harness. Desktop harness profiles store a name, argv, cwd, config directory, MCP seed, output mode, timeout and API declarations. Seed profiles use subscription auth for Claude/Codex and API-key auth for omp; the seed timeout is 120000 ms. Known stored output modes are json/jsonl/text. Stored auth modes are subscription/api_key; the runner's no-auth variant has not reached the settings surface.
>
> Store environment variable **names**, not secret values. Hylla resolves values from the live environment. argv is stored exactly as declared; putting a secret in argv puts plaintext in settings.db. Command secret sources with a declaration-time warning are planned. Per-project/route/workflow credential isolation is post-MVP; do not assume an agent cannot read a credential supplied to its own process.
>
> Agent routes select the harness profile, model, policy assets, upstream command/arguments/environment names and deny-set reference. Missing route data fails rather than choosing a harness for you. Complete argv placeholder substitution, honor of every cwd/config/seed choice, declared tool inventories, and cross-harness translation are still in development.
>
> A separate run directory gives an agent its own working directory and generated files. It is not filesystem confinement. Tool hiding also differs from authority: a denied tool may still be visible to some harnesses. Sealed policies pin tool arguments and scope; an actual harness/OS sandbox supplies filesystem restrictions.
>
> Workflow definitions are versioned JSON stored in settings.db. They compose agent, parallel, pipeline, conditional and loop nodes. Judge and fusion are composite definitions. Inputs refer to declared dependencies; conditional predicates run in the hook sandbox; loops require an explicit positive iteration cap. Current graph nesting is limited to 3, independently of future spawn-depth budgets.
>
> workflow run requires a workflow ID, artifact, branch, snapshot, capability and hook seed. capability mint is a CLI-only operator action and prints the secret token. Agent routes currently refuse because the CLI does not supply complete spawn inputs; a saved workflow/profile does not make a runnable agent workflow.

| Working run-level configuration | Default |
| --- | --- |
| workflow.run.spawn_concurrency | 4 |
| workflow.run.step_concurrency | 8 |
| workflow.run.emitter_capacity | 1024 |
| workflow.run.max_retries | 0 |
| workflow.run.base_backoff_ms | 50 |
| workflow.run.max_backoff_ms | 5000 |

> These are not total-spawn or recursion budgets. Those declarations and durable accounting remain planned.
>
> Hook limits currently come from library defaults: 8 MiB heap, 256 KiB stack, 5000000 interrupt ticks, 1 MiB GC threshold and a 1000 ms deadline. Memory below 128 KiB and the known unsafe 1970000–2040000-byte band are refused. No current settings control exposes all of these limits.
>
> audit.db stores supported runner tool-call streams separately from the corpus and settings. Query by workflow, agent or run, optionally with an explicit limit. The retention library supports 30 days and forever, but a complete user setting/cleanup path is not available. Copy-history retention is a separate planned control.
>
> The desktop is a terminal: launch the orchestrator in an in-app terminal rooted at your project, and let the agent use MCP. Graph and settings views complement that session. Board-to-running-agent communication is planned for MVP, as are open event/board/audit taxonomies, declared subscribers with a durable causing-event ID, durable suspend/resume, and per-step retry/exhaustion routing.

### Proposed designed-controls section

> **Designed and not yet fully built.** These are controls we intend users to own. Do not add guessed keys to your config and expect them to work.
>
> - Share project declarations in tracked hylla.toml and keep machine overrides in ignored hylla.local.toml. Store corpus/audit data per project, with databases rebuilt from declarations and source.
> - Choose full, embeddings-only or labelled structural-only ingest; choose character split size globally and for one ingest. Splits create _N nodes; incompatible model input fails without clamping. Code embeds summaries; documents embed chunk content and summaries; a summary is always embedded.
> - Choose prompt groups, per-kind/action bodies, semantic kinds and summary granularity. Record artifact type/group on ingest and filter by them. Enforce exact-key fence declarations and embedded-NUL refusal.
> - Develop on a paired graph/file copy. Choose what shares a copy and how long history is retained: 30 days by default, forever allowed. Merge files first, fail on conflicts/original-file drift, then ingest merged source while retaining unchanged summaries. Every database record receives a UUID; code/content also retain path IDs.
> - Declare agent invocation, policy, tool inventory and context-removal behavior. Defaults use separate run directories and distinct editor/summarizer roles, but policy overrides remain user declarations with explicit audit.
> - Declare workflow depth/total-spawn/reentrancy budgets, event subscribers, suspension timeout/recipient/expiry actions and per-step exhaustion targets. Replace hook kinds, event names, board columns and audit taxonomies through open registries.
> - Declare algorithm versions, provenance allow/deny filters, confidence thresholds and review cadence. Keep curated annotations separate from algorithm parameters. Represent absent dependencies as declarations and connect only an exactly matching ingested version.
> - Set weighted topological community inputs. The designed detector is hierarchical, undirected and deterministic, with fixed MVP Markov time 1; there is no seed or exposed resolution dial. Concept groups already shown in the app are a different projection.
> - Fetch one explicitly supplied web URL through static extraction, reporting an empty result. Bring and declare an optional browser/driver yourself; Hylla will not bundle or download one.
>
> Current PDF caps and the file-root-kind/taxonomy resolvers also need runtime wiring before their settings can be advertised as effective overrides. Current PDF limits are 256 MiB input, 1000000 objects, depth 32, ratio 100, 1 GiB total decompression and 10000 pages. Current document chunks use 500/1000/100 character minimum/soft maximum/overlap. These are implementation defaults, not the finished character-split declaration.

### Proposed post-MVP and honesty section

> Planned after MVP: unchanged-content re-ingest refusal; declared per-project/artifact ingest exclusions and per-run overrides; scoped credentials; richer retraction grades and legitimacy/reversal; dependency/reference drill-down; automatic native version detection and fuller release ordering; backward ingest; proactive external-edit/commit detection; document-format conversion; evaluated trust propagation; hosted/sync/sharded/alternate-backend/mobile capabilities; declared report-only staleness checks and gated artifact lifecycle.
>
> Native PDF process/OS sandboxing is also post-MVP. The current structural PDF gate is not a native-parser sandbox. The designed single-URL web path does not honor robots.txt; crawler/automation policy is not decided, so do not present it as enforcement.
>
> Prompts do not solve prompt injection. Graph checks and supplied SARIF findings are not a guarantee of vulnerability coverage, and Hylla does not run every named external scanner for you. No model quality, graph-scale or cost claim should be read as a benchmark unless its fixture and method are published.
>
> For contributors, cargo xtask ci is the root local gate. It may report missing optional runner/coverage tooling; it does not certify the separately built desktop. Real libsql tests, test doubles and opt-in live integrations cover different properties.
>
> Reference: HYLLA.md is the project constitution; SPEC.md carries normative detail; the decisions log records ratified rulings; DEFERRED.md states roadmap boundaries. Dependency pins live in manifests and lockfiles. Retain the existing Apache and terax attribution with the release's dependency-license evidence.

## Completion and review checklist

- One evidence file is the authorized deliverable; README edits remain with the orchestrator.
- Preserve all inventory controls either in README or a user reference linked directly from the relevant section. A link to an internal ruling without the setting/default/limit does not close the gap.
- Label incomplete **user paths**, even when their database tables, config resolver, template or registry entry already exists.
- Carry the current unsafe/incomplete ingest and GDD behaviors into the operating instructions before any quickstart.
- Keep design descriptions free of invented keys, numerical defaults or CLI/MCP verbs.
- Remove the dated correction blocks; retain source/evidence history here and in the decisions log, not proposed outward prose.
- Validation for this artifact: inventory row structure/counts and one-file diff/whitespace checks. No runtime tests were executed under this audit's restrictions.
