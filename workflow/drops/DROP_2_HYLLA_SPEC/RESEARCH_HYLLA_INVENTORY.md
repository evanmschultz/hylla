# RESEARCH_HYLLA_INVENTORY — current-tree functional inventory

Drop: DROP_2_HYLLA_SPEC, droplet 2.1, Round 1.

Scope: every external surface in committed Hylla Go code plus the non-Go contract artifacts, organized by surface family. Per-surface fields (per `SKETCH.md §7.3`): name, current input/output contract, capability classification (`read` / `mutation` / `ingest`), current scope-binding behavior. Behavioral oddities for the rebuild are noted inline as "Quirk:" lines. Internal helpers / Bubble Tea internal model state / private callsites are deliberately excluded.

Capability classification used throughout:
- **`read`** — read-only graph / metadata / config inspection.
- **`mutation`** — modifies the graph (write/delete/copy nodes; activate snapshots).
- **`ingest`** — runs the structural-+enrichment pipeline that creates/updates code nodes.

Scope-binding terminology:
- **artifact-scoped** — surface narrows by `artifact_ref` (typically `artifact_id@branch`); cross-artifact reads need a different invocation per artifact.
- **graph-scoped** — surface narrows by `graph_ref` (a registry key under `[graphs.*]`); selects which Dgraph backend to address.
- **snapshot-scoped** — surface accepts an optional `snapshot` int that overrides the active snapshot for historical reads.
- **process-scoped** — surface lives in process state (logger level, MCP server registry); not graph-scoped.
- **filesystem-scoped** — surface acts on local repo path (e.g. `--source-dir`) instead of graph data.

---

## (a) CLI subcommands + flags + config fields

The CLI binary is `hylla` built from `cmd/hylla` (`cmd/hylla/main.go`, `cmd/hylla/run.go`). The dispatcher is `internal/cli/Runner.Run` in `internal/cli/runner.go`. Subcommand registration lives in `internal/cli/commands.go`. Help is normalized via `cli.NormalizeHelpArgs` so `hylla h` / `hylla help` / `hylla -h` / `hylla --help` / `hylla <cmd> help` / `hylla <cmd> --help` all route through the Cobra help command (`internal/cli/args.go`).

Per the brief size guardrail this section indexes the subcommands here; per-flag depth is captured in `RESEARCH_HYLLA_INVENTORY_CLI.md` (sub-file). Config-field depth is captured in `RESEARCH_HYLLA_INVENTORY_CONFIG.md` so the §7.13 carry-forward / redesign / drop classification has stable per-field anchors.

### Global flags (root persistent)

Defined in `registerGlobalFlags` (`internal/cli/commands.go:220`), parsed by `cli.ParseGlobalArgs` (`internal/cli/args.go:97`). All apply to every subcommand.

- `--config <path>` — path to TOML config file; resolves with HYLLA_CONFIG env fallback and parent-walk discovery.
- `--log-file <path>` — append-mode log file; defaults under `runtime/<config-dir>/logs/hylla.log` when empty.
- `--log-level <debug|info|warn|warning|error>` — sets logger verbosity; rejected if unknown.
- `--dgraph-addr <addr>` — Dgraph gRPC override; merges into `core.DgraphConfig.Addr`.
- `--tmp-dir <path>` — overrides `core.IngestConfig.TempDir`.
- `--mcp-discover-repo-graph <bool>` — toggles repo-local graph discovery (parses `true|false|1|0|yes|no|on|off`).
- `--mcp-discover-local-graphs <bool>` — toggles configured-path graph discovery.
- `--mcp-local-graph-path <path>` — repeatable; appends to `MCP.LocalGraphPaths`.

Capability classification: `read` (no graph mutation by themselves; they configure the runner). Scope-binding: `process-scoped` until a subcommand consumes them.

Quirk: the parser accepts both `--flag value` and `--flag=value` forms; bool flags additionally accept `1/0/y/n/on/off` (`internal/cli/args.go parseBoolValue`).

### Subcommand index

| Cobra Use | Group ID | Capability | Scope-binding | Reference |
|---|---|---|---|---|
| `inspect` | `ingest` | `ingest` | filesystem-scoped + artifact-scoped + graph-scoped | `internal/cli/commands.go:79`, `internal/cli/inspect.go` |
| `update` | `ingest` | `ingest` | artifact-scoped + graph-scoped | `internal/cli/commands.go:99`, `internal/cli/update.go` |
| `update-policy show` | `ingest` | `read` | artifact-scoped + graph-scoped | `internal/cli/commands.go:136`, `internal/cli/update_policy.go` |
| `update-policy set` | `ingest` | `mutation` | artifact-scoped + graph-scoped | `internal/cli/commands.go:150`, `internal/cli/update_policy.go` |
| `mcp` | `server` | `read` + `ingest` (depending on tool called) | graph-scoped (per-call) | `internal/cli/commands.go:169`, `internal/cli/mcp.go` |
| `llm-config` | `config` | `read` | process-scoped | `internal/cli/commands.go:189`, `internal/cli/llm_config.go` |
| `history artifacts` | `history` | `read` | graph-scoped | `internal/cli/history.go` |
| `history artifact` | `history` | `read` | artifact-scoped + graph-scoped | `internal/cli/history.go` |
| `history runs` | `history` | `read` | artifact-scoped + graph-scoped | `internal/cli/history.go` |
| `history run` | `history` | `read` | artifact-scoped + graph-scoped | `internal/cli/history.go` |
| `dgraph list` | `runtime` | `read` | filesystem-scoped (Docker host) | `internal/cli/dgraph_command.go:72` |
| `dgraph start` | `runtime` | `mutation` (Docker container; not graph data) | filesystem-scoped (Docker host) | `internal/cli/dgraph_command.go:87` |
| `dgraph stop` | `runtime` | `mutation` (container preserve volume) | filesystem-scoped | `internal/cli/dgraph_command.go:105` |
| `dgraph destroy` | `runtime` | `mutation` (container + volume) | filesystem-scoped | `internal/cli/dgraph_command.go:121` |
| `dgraph logs` | `runtime` | `read` | filesystem-scoped | `internal/cli/dgraph_command.go:137` |

Note: only **5** subcommands (`list / start / stop / destroy / logs`) are registered on the `hylla dgraph` Cobra tree (`internal/cli/dgraph_command.go:153 cmd.AddCommand(...)`). The mage `dgraph:*` namespace additionally exposes `reset`, `clean`, and `help` targets — those are **mage-only** and have no CLI subcommand peer (see family (g)).
| `interactive` (hidden) | _none_ | `read` + delegates | process-scoped | `internal/cli/commands.go:207`, `internal/cli/menu.go` |
| `help` / `h` | _none_ | `read` | process-scoped | `internal/cli/commands.go:57` |

Quirks:
- `interactive` is registered but `Hidden: true`; it is the implicit default when `hylla` is invoked with no args (see `Runner.Run` `internal/cli/runner.go:54`).
- Subcommands declare `DisableFlagParsing: true` in many cases — flag parsing is delegated to per-command shims so help-only invocations don't invoke service init.
- The `mcp` subcommand registers `--transport streamablehttp` plus `--listen :7389` and `--endpoint /mcp` (`internal/cli/commands.go:293`), i.e. **the current MCP server is HTTP streaming**, not stdio. This is the surface that the SPEC's "no HTTP MCP" invariant targets — `hylla mcp` ships HTTP today.

Per-flag enumeration: `RESEARCH_HYLLA_INVENTORY_CLI.md`.

### Config layers + resolve order

Defined by `cli.ResolveConfig` (`internal/cli/config.go:59`). Order of precedence (low → high):

1. `core.DefaultConfig()` (`internal/core/config.go:252`).
2. TOML file at the resolved config path (project-local `.hylla/config.toml`, parent-walked, or `$HYLLA_CONFIG_HOME/config.toml`). Path resolution: `--config` flag > `HYLLA_CONFIG` env > stable home > parent walk for `.hylla/config.toml` (`internal/cli/config.go:168`).
3. Sibling `.env` next to the resolved config (`loadHyllaEnvFile`, line 75).
4. Process env overrides (`applyEnvOverrides`, line 549) — `HYLLA_DGRAPH_ADDR`, `HYLLA_LOG_LEVEL`, `HYLLA_LOG_FILE`, `HYLLA_SUMMARY_PROVIDER_REF`, `HYLLA_EMBEDDING_PROVIDER_REF`, `HYLLA_SUMMARY_MODEL`, `HYLLA_EMBEDDING_MODEL`, `HYLLA_CHAT_PROVIDER_REF`, `HYLLA_CHAT_MODEL`, `HYLLA_METADATA_*` (Enabled / SourceBaseURL / StructuredURL / PricingURL / CacheDir / RefreshTTL / FetchTimeout / BackgroundRefresh).
5. CLI global flags (`applyGlobalOverrides`, line 615) — highest precedence.

Capability classification: layered config is `read` only (config resolution mutates no graph data). Scope-binding: `process-scoped`.

Quirks:
- Config path resolution silently writes a stable-home config file when no project / env config exists (`ensureStableHomeConfigPath`, line 98). First-run side effect.
- `HYLLA_SCHEMA_PATH` env var (defined in `cmd/hylla/main.go:17`) overrides the embedded DGraph schema; it is **not** in the TOML.
- Default log file resolves to a runtime path under the config dir even when nothing is set explicitly (`resolveDefaultLogFile`, line 134).

Per-config-field enumeration with carry-forward / redesign / drop anchors: `RESEARCH_HYLLA_INVENTORY_CONFIG.md`.

---

## (b) MCP tools

All MCP tools are registered by `mcpServer.registerTools` (`internal/cli/mcp_tools.go:20`). The transport is **HTTP streamable** today (`mcp` command flag default `streamablehttp`, `internal/cli/commands.go:293`). Tools use `mark3labs/mcp-go` server primitives.

The full registered tool list is **16 tools**. All accept JSON-shaped arguments via `mcp.NewTool` schema; outputs are returned via `toolResult` (JSON-encoded text envelope, `mcp_tools.go:1803`). Errors return via `toolError` (`mcp_tools.go:1812`).

| Tool | Capability | Scope-binding | Required args | Optional args (selection) |
|---|---|---|---|---|
| `hylla.graph.list` | `read` | graph-scoped (lists registry) | _none_ | _none_ |
| `hylla.config.refresh` | `mutation` (process) | process-scoped | _none_ | `config_path` |
| `hylla.dql.query` | `read` (mutations rejected by guardrail) | graph-scoped, optional artifact-scoped | `query` | `artifact_ref`, `branch`, `graph_ref`, `vars` (object) |
| `hylla.artifact.overview` | `read` | artifact-scoped + graph-scoped + snapshot-scoped | `artifact_ref` | `branch`, `graph_ref`, `limit`, `include_summary`, `snapshot` |
| `hylla.artifact.metadata` | `read` | artifact-scoped + graph-scoped | `artifact_ref` | `branch`, `graph_ref` |
| `hylla.artifact.list` | `read` | graph-scoped | _none_ | `graph_ref`, `limit` |
| `hylla.run.list` | `read` | optional artifact-scoped + graph-scoped | _none_ | `artifact_ref`, `branch`, `graph_ref`, `limit` |
| `hylla.run.get` | `read` | optional artifact-scoped + graph-scoped | `run_id` | `artifact_ref`, `branch`, `graph_ref` |
| `hylla.search` | `read` (hybrid keyword + vector) | optional artifact-scoped + graph-scoped + snapshot-scoped | _none_ (but at least one of `query`/`query_text`/`vector` required at runtime) | `search_types[]` (`keyword`/`vector`), `query`, `visibility_mode`, `test_mode`, `internal_mode`, `id_search_mode`, `fields[]`, `field`, `vector[]`, `query_text`, `embedding_model`, `node_type`, `limit`, `artifact_ref`, `branch`, `snapshot`, `graph_ref` |
| `hylla.search.keyword` | `read` | optional artifact-scoped + graph-scoped + snapshot-scoped | `query` | `visibility_mode`, `test_mode`, `internal_mode`, `id_search_mode`, `fields[]`, `node_type`, `limit`, `artifact_ref`, `branch`, `snapshot`, `graph_ref` |
| `hylla.search.vector` | `read` | optional artifact-scoped + graph-scoped + snapshot-scoped | `field` (`summary`/`content`/`docstring`) | `vector[]`, `query_text`, `embedding_model`, `visibility_mode`, `test_mode`, `internal_mode`, `node_type`, `limit`, `artifact_ref`, `branch`, `snapshot`, `graph_ref` |
| `hylla.refs.find` | `read` | artifact-scoped + graph-scoped + snapshot-scoped | `artifact_ref`, `node_id` | `branch`, `node_type` (`block`/`package`), `direction` (`inbound`/`outbound`), `traversal_scope`, `limit`, `snapshot`, `graph_ref` |
| `hylla.graph.nav` | `read` | artifact-scoped + graph-scoped + snapshot-scoped | `artifact_ref`, `node_id`, `edge` (enum: `contains`, `code.contains`, `depends_on`, `code.depends_on`, `depends_on_package`, `code.depends_on_package`, `defines_value_of`, `code.defines_value_of`) | `branch`, `direction`, `traversal_scope`, `depth`, `limit`, `snapshot`, `graph_ref` |
| `hylla.node.full` | `read` | artifact-scoped + graph-scoped + snapshot-scoped | `artifact_ref`, `node_id` | `branch`, `detail_mode` (`normal`/`raw`), `traversal_scope`, `graph_ref`, `limit`, `snapshot` |
| `hylla.ingest` | `ingest` | artifact-scoped + graph-scoped (target graph for write) | _none_ at schema level (handler enforces `source_dir` xor `source_url`) | `source_dir`, `source_url`, `artifact_id`, `branch`, `commit`, `ref`, `version`, `target_goos`, `target_goarch`, `build_tags[]`, `run_id`, `stream` (bool), `interactive` (bool), `enrichment_mode` (`structural_only`/`embeddings_only`/`full_enrichment`), `graph_ref` |
| `hylla.task.get` | `read` | process-scoped (in-memory task store) | `task_id` | _none_ |

Output payload contract per tool (selected):
- `hylla.graph.list` returns `graphListResponse` (registry rows: graph name + backend + addr + default flag).
- `hylla.dql.query` returns `{ "graph_ref": <name>, "response": <raw DQL JSON> }`. Mutation queries are rejected pre-execution by `s.guard.Validate` (`mcp_tools.go:278`).
- `hylla.artifact.overview` returns `{ "graph_ref", "include_summary", "response": <DQL payload normalized so `llm_cost_summary` is decoded JSON not string>}`.
- `hylla.artifact.metadata` returns one `repoMetadataItem` (struct definition `mcp_tools.go:366`) — fields include `artifact_ref`, `branch`, `current_snapshot`, `ingest_snapshot`, `source_url`, `target_commit`, `last_processed_commit`, `last_structural_commit`, `last_embedding_commit`, `last_enrichment_commit`, `latest_tag`, `latest_release`, `module_version`, `git_describe`, `enrichment_mode`, `summary_available`, `embedding_mode`, `enrichment_status`, `enrichment_error`, `enrichment_started_at`, `enrichment_ended_at`, `enrichment_models`, `embedding_model`, `processed_at`, `llm_cost_summary` (decoded `core.LLMCostSummary`).
- `hylla.artifact.list` returns `{ "graph_ref", "count", "source": "artifact.Metadata"|"code.Project", "artifacts": []repoListItem }` — falls back to `code.Project` query when no `artifact.Metadata` rows exist.
- `hylla.search` returns `searchEnvelope` (`graph_ref`, `results`, `search` (`searchResponseMeta` with sources/limit/visibility/test/internal/id-search-mode/keyword-fields/vector-field/snapshot/deduped/artifact_ref/branch), `responses` map per source).
- `hylla.search.keyword` / `hylla.search.vector` return the same envelope shape, single-source.
- `hylla.refs.find` returns `{ graph_ref, root, results, dedupe, response: <raw> }`.
- `hylla.graph.nav` returns `{ graph_ref, response: <raw>, results, dedupe }`.
- `hylla.node.full` returns `{ graph_ref, detail_mode, response: <raw or redacted> }`. In `normal` detail mode (default) summary fields are stripped when `summary_available=false`, and embedding vectors are replaced with `<field>_present: bool` + `<field>_dimensions: int` markers (`mcp_tools.go:1391 redactNodeFullResponse`).
- `hylla.ingest` (`mcp_tools.go:187`) returns task_id + initial status when `stream=false`; streams progress when `stream=true`. Driven through the same activation/pipeline service as the CLI inspect path.
- `hylla.task.get` returns the in-memory task entry; the task store is process-local and **not** persisted to Dgraph (`s.tasks` field, see `internal/cli/mcp.go`).

Quirks called out by the rebuild:
- `hylla.config.refresh` mutates **process state** (it swaps `s.config`, `s.registry`, `s.options`) — the caller may shift which graphs are visible mid-session.
- `traversal_scope` enum (`artifact` / `source` / `global`) is reused across `refs.find`, `graph.nav`, `node.full` — implicit consumer-contract dependency.
- Vector search requires `field` to be one of `summary`/`content`/`docstring`; field schema is **singular** on `hylla.search`/`hylla.search.vector` but **array** (`fields[]`) on `hylla.search.keyword`. Asymmetric. Records as a known confusion vector.
- `hylla.search` schema is broad — allows `search_types[]` to be empty and infers from inputs (`mcp_tools.go:1605 normalizeSearchTypes`). The handler runs all matching modes when types are unset.
- `hylla.dql.query` accepts `vars` as a generic object but the handler binds it to `map[string]string` only (`mcp_tools.go:39` schema comment).
- `hylla.graph.nav` `edge` enum has dual aliases (with and without `code.` prefix); both forms are normalized to canonical `code.*` form by `normalizeNavEdge` (`mcp_tools.go:1676`).

---

## (c) TUI screens

The TUI is implemented as Bubble Tea models in `internal/cli/tui/`. Screen IDs and the shared `screen` interface are defined in `internal/cli/tui/screens.go`. Public-state shape only — internal helpers (filter logic, intra-screen helpers, message constructors) are excluded.

### Screen IDs (from `screens.go:9`)

```
screenChat       = "chat"
screenChatSetup  = "chat-setup"
screenInspect    = "inspect"
screenUpdate     = "update"
screenRepoDelete = "repo-delete"
screenDgraph     = "dgraph"
screenLLMConfig  = "llm-config"
screenReadme     = "readme"
screenWork       = "work"
screenEnvEntry   = "env-entry"
```

Plus the implicit "graph explorer" surface via `internal/cli/tui_adapter.go tuiService.SearchGraph` (consumed by chat).

### Per-screen contract

| Screen ID | Source file | Public state consumed | Capability of the underlying service it drives |
|---|---|---|---|
| `chat` | `internal/cli/tui/chat.go` | `tuiService.SearchGraph`, `tuiService.NodeFull`, `tuiService.GraphNav`, `tuiService.RefsFind`; planner step config (`core.ChatConfig.PlannerMaxSteps`/`PlannerMaxToolCalls`/`PlannerNoProgressLimit`) | `read` (delegates to MCP-shaped explorer handlers in-process) |
| `chat-setup` | `internal/cli/tui/chat.go` (chat setup phase) | provider list, model list (from `tuiService.ListProviders` + structured-model registry) | `read` (config inspection only) |
| `inspect` | `internal/cli/tui/inspect_screen.go`, `inspect_version_screen.go` | `tuiService.RepoCommitOptions`, `tuiService.RepoVersionHeadRelation` enum (`Same`/`Diverged`/...), `core.IngestConfig.EnrichmentMode` | `ingest` (delegates to inspect runner) |
| `update` | `internal/cli/tui/update_screen.go` | `internal/update.Service.PlanAllGroups`, per-row update plan | `ingest` (delegates) |
| `repo-delete` | `internal/cli/tui/repo_delete_screen.go` | `tuiService` repo list + delete confirmation flow | `mutation` (delete branch / artifact data) |
| `dgraph` | `internal/cli/tui/dgraph_screen.go` | `managedDgraphInstance` rows from `internal/cli/dgraph_command.go` lifecycle (list/start/stop/etc) | `mutation` (Docker container lifecycle, not graph data) |
| `llm-config` | `internal/cli/tui/llm_config_screen.go` | `core.Config.Providers`, `core.Config.Enrichment`, `core.Config.Embedding`, `core.Config.Chat`, structured-model snapshot | `read` |
| `readme` | `internal/cli/tui/readme_screen.go`, `markdown_screen.go`, `markdown_renderer.go` | repo readme markdown loaded from `core.ArtifactMetadata.ReadmeMarkdown` (DQL predicate), rendered via Glamour | `read` |
| `work` | `internal/cli/tui/work_screen.go` | `title`, `message`, `spinner` (`bubbles/spinner.Model`), `work func() (tea.Cmd, error)`, `done chan workDoneMsg`, `finished bool` (`work_screen.go:13-20`); spinner-driven async work display | `read` (display surface for in-flight async tasks) |
| `env-entry` | `internal/cli/tui/env_entry.go` | env-var prompt for missing API keys (e.g. `OPENAI_API_KEY`) | `mutation` (process env state) |
| graph-explorer | `internal/cli/tui/graph_explorer.go` (called from chat) | same MCP-shaped handlers via `tuiService.GraphNav`, `tuiService.NodeFull`, `tuiService.RefsFind` | `read` |

Scope-binding for all TUI screens: **process-scoped** for navigation, **artifact-scoped** for graph queries (the screen passes `artifact_ref` through `tuiService` calls). The TUI does not expose `graph_ref` selection per-screen today — it uses the runner's resolved default graph.

Quirks:
- Help-key handling is uniform via the `screen.Help` method; `backKeyHandler` is opt-in for screens that consume Esc (filtering, multi-phase confirmation).
- `internal/cli/tui/service.go RepoVersionHeadRelation` constants — `RepoVersionHeadRelationSame`, `RepoVersionHeadRelationDiverged`, etc — are publicly exported state enums consumed by `inspect_screen` / `inspect_version_screen` / external callers reading the type. They count as a public-state contract surface.
- The TUI re-uses `internal/cli/mcp_tools.go` handlers (e.g. `handleSearch`) directly via `tuiService` — i.e. the TUI is an in-process MCP client, not an independent service layer (`tui_adapter.go`).
- `chat-setup` writes to TOML config when the user edits provider/model selections (`core.Config.Chat.ProviderRef` etc) — it is `mutation` for config files, `read` for graph data.

---

## (d) `internal/ports/*` interfaces

Seven port files. Every method on every port is enumerated below. Port methods are the rebuild's adapter-contract surface — these IDs survive across implementation rewrites.

### `StoragePort` (`internal/ports/storage.go:11`)

`read` operations (graph queries / metadata reads):
- `Query(ctx, query, vars) ([]byte, error)` — raw DQL.
- `LookupProjects(ctx, artifactRef, ids) (map[string]NodeMetadata, error)` — latest-state projects.
- `LookupProjectsIntroduced(ctx, artifactRef, ids)` — earliest-introduced projects.
- `LookupPackages(ctx, artifactRef, ids)` / `LookupPackagesIntroduced(ctx, artifactRef, ids)` — same shape, package-scoped.
- `LookupBlocks(ctx, artifactRef, ids)` / `LookupBlocksIntroduced(ctx, artifactRef, ids)` — block-scoped.
- `PreviousSnapshot(ctx, artifactRef, currentStart) (int64, error)`.
- `PackageIDsForFilePaths(ctx, artifactRef, paths) ([]string, error)`.
- `EmptyPackageIDs(ctx, artifactRef, packageIDs) ([]string, error)` — open-block emptiness check.
- `ProjectIDsForPackageIDs(ctx, artifactRef, packageIDs) ([]string, error)`.
- `EmptyProjectIDs(ctx, artifactRef, projectIDs) ([]string, error)`.
- `LoadOpenStructuralBatch(ctx, artifactRef, blockIDs, packageIDs, projectIDs) (StructuralBatch, error)`.
- `LoadBlockEnrichmentInputs` / `LoadPackageEnrichmentInputs` / `LoadProjectEnrichmentInputs(ctx, artifactRef, ids, snapshot) (map[string]EnrichmentInput, error)`.
- `LookupEnrichmentSnapshots(ctx, artifactRef, ids, snapshot, nodeType) (map[string]EnrichmentSnapshot, error)`.
- `LoadArtifactMetadata(ctx, artifactRef) (ArtifactMetadata, bool, error)`.
- `LoadArtifactIndex(ctx, artifactID) (ArtifactIndex, bool, error)`.

`mutation` operations (graph writes / closes):
- `InstallSchema(ctx) error` — applies canonical DQL schema.
- `WriteStructural(ctx, batch StructuralBatch) error`.
- `TouchOpenStructuralMetadata(ctx, artifactRef, latestCommit, projectIDs, packageIDs, blockIDs) (int, int, int, error)` — touches latest-commit / commit-membership for live structural rows; counts returned per node tier (project/package/block).
- `CloseProjects(ctx, artifactRef, ids, versionEnd, snapshotEnd, commitTimestampEnd, currentStart) error`.
- `CloseProjectsDefinition(ctx, artifactRef, ids, definitionVersionEnd, definitionSnapshotEnd, definitionCommitEnd, commitTimestampEnd, currentStart) error`.
- `ClosePackages` / `ClosePackagesDefinition` — same shape, package-scoped.
- `CloseBlocks` / `CloseBlocksDefinition` — same shape, block-scoped.
- `CloseFilePaths(ctx, artifactRef, paths, versionEnd, snapshotEnd, commitTimestampEnd) error`.
- `CloseFilePathsDefinition(ctx, artifactRef, paths, definitionVersionEnd, definitionSnapshotEnd, definitionCommitEnd, commitTimestampEnd) error`.
- `DeleteRun(ctx, artifactRef, runID) error`.
- `WriteEnrichment(ctx, updates []EnrichmentUpdate) error`.
- `UpsertArtifactMetadata(ctx, metadata ArtifactMetadata) error`.
- `UpsertArtifactIndex(ctx, index ArtifactIndex) error`.
- `DeleteArtifactIndex(ctx, artifactID) error`.
- `ClearRunID(ctx, artifactRef, runID) error`.
- `CopyBranch(ctx, source ArtifactRef, target ArtifactRef) error`.
- `DeleteBranch(ctx, artifactRef ArtifactRef) error`.

Scope-binding: nearly every method is **artifact-scoped** (takes `core.ArtifactRef`). Cross-artifact reads go through DQL via `Query`. `LoadArtifactIndex` / `UpsertArtifactIndex` / `DeleteArtifactIndex` are **artifact-id-scoped only** (no branch). `InstallSchema` is **graph-scoped** (process-level).

Sibling interface in same file: `LLMCallLedgerWriter` (`internal/ports/storage.go:93`) — `UpsertLLMCallRecords(ctx, records []LLMCallRecord) error`. Called by enrichment when a backing store supports the durable LLM call ledger; not all backends will.

Quirks:
- The interface mixes versioning bounds: `versionEnd` (snapshot ordinal), `snapshotEnd` (snapshot int), `commitTimestampEnd` (unix seconds), `definitionCommitEnd` (string commit hash) — every close-method signature is wide. Live bounds wiring is handled in the structural service.
- `TouchOpenStructuralMetadata` is invoked with all-empty slices to mean "touch everything for this artifact_ref" — overload semantics on input.

### `LedgerPort` (`internal/ports/ledger.go:11`)

- `CreateTasks(ctx, tasks []IngestTask) error` — `mutation`.
- `UpdateTask(ctx, update IngestTaskUpdate) error` — `mutation`.
- `ListTasks(ctx, artifactRef, versionStart, statuses) ([]IngestTask, error)` — `read`.
- `GetTask(ctx, artifactRef, targetID, versionStart) (IngestTask, bool, error)` — `read`.
- `LatestTask(ctx, artifactRef, targetID, beforeVersionStart) (IngestTask, bool, error)` — `read`.

Scope-binding: artifact-scoped + version-scoped. The ledger persists ingest task lifecycle for crash-safe resume.

### `Logger` (`internal/ports/logger.go:21`)

Process-scoped structured logger:
- `Debug` / `Info` / `Warn` / `Error(msg string, keyvals ...any)` — `read` (no graph effect, only stdout/stderr/log file).
- `With(keyvals ...any) Logger` — returns child logger.
- `SetLevel(level LogLevel)` — `mutation` (process state only).
- `SetReportTimestamp(bool)` / `SetReportCaller(bool)` / `SetTimeFormat(string)` / `SetPrefix(string)` — `mutation` (process state).

`LogLevel` constants (`internal/ports/logger.go:7`): `LogLevelDebug`, `LogLevelInfo`, `LogLevelWarn`, `LogLevelError`, `LogLevelFatal`.

### `LSPPort` (`internal/ports/lsp.go:11`)

All `read`. All file-scoped (URI). All consume Go-specific DTOs from `internal/lang/go`.
- `Definition(ctx, fileURI, pos golang.Position) (golang.Definition, error)`.
- `PackageInfo(ctx, fileURI) (golang.PackageInfo, error)`.
- `References(ctx, fileURI, pos) ([]golang.Reference, error)`.
- `Doc(ctx, fileURI, pos) (string, error)`.

Quirk: the port type imports `internal/lang/go` which couples the port to the Go-only DTO model. The rebuild's polyglot tree-sitter axis must replace these DTOs with a language-agnostic shape (called out as a known design pivot in `SKETCH.md §4.6`).

### `ParserPort` (`internal/ports/parser.go:11`)

- `ParseFiles(ctx, paths []string) ([]golang.File, error)` — `read`.

Quirk: same Go-DTO coupling as `LSPPort`. There is no `ParserPort` for non-Go languages today.

### `GitDiffPort` (`internal/ports/git.go:11`)

- `Diff(ctx, repoRoot, fromRev, toRev string) (core.Diff, error)` — `read`.

Filesystem-scoped. Uses `core.Diff` (file-change DTO with `Kind` enum: `DiffChangeAdd`/`DiffChangeModify`/`DiffChangeDelete`/`DiffChangeRename`).

### `EnrichmentPort` (`internal/ports/enrichment.go:11`)

- `Summarize(ctx, req core.SummaryRequest) (core.SummaryResult, error)` — `read` (LLM-side; no graph mutation).
- `Embed(ctx, req core.EmbeddingRequest) (core.EmbeddingResult, error)` — `read`.

Quirk: an extension point exists via the unexported `structuredStreamingPort` interface (`internal/cli/structured_models.go`), used only when the backing provider implements `SummarizeStream`. The structured-model guard validates the provider+model pair against `resources/llm/MetadataSnapshot` before forwarding.

---

## (e) Public service entrypoints

"Public" here = called from outside the declaring package, per the brief. Listed by package.

### `internal/ingest/activation` (`internal/ingest/activation/service.go`)

- `NewService(storage StoragePort, ledger LedgerPort, logger Logger) (*Service, error)` — constructor; required ports validated.
- `Service.Activate(ctx, ActivateRequest) error` — `mutation`. Promotes a staged snapshot to active. Validates no pending ingest/enrichment tasks first; updates `ArtifactMetadata.CurrentSnapshot`, `TargetCommit`, `LastProcessedCommit`, `ProcessedAt`, snapshot ledger; updates `ArtifactIndex` branch entries + default branch; clears staging `run_id`.
- `Service.CopyBranch(ctx, source ArtifactRef, target ArtifactRef) error` — `mutation`. Calls `StoragePort.CopyBranch`, propagates index updates.
- `Service.DeleteBranch(ctx, artifactRef ArtifactRef) error` — `mutation`. Calls `StoragePort.DeleteBranch`, propagates index updates.

`ActivateRequest` (struct, same file) — public input DTO.

### `internal/ingest/structural` (`internal/ingest/structural/runner.go`, `service.go`)

- `NewRunner(diff GitDiffPort, service *Service) (*Runner, error)` — constructor.
- `NewService(...)` — constructor (defined in `service.go`; takes storage, lsp, parser, logger).
- `Runner.IngestRange(ctx, repoRoot, fromRev, toRev, Request) error` — `ingest`. Thin wrapper around `IngestRangeWithBatch`.
- `Runner.IngestRangeWithBatch(ctx, repoRoot, fromRev, toRev, Request) (StructuralBatch, error)` — `ingest`.
- `Runner.IngestRangeWithResult(ctx, repoRoot, fromRev, toRev, Request) (IngestBatchResult, error)` — `ingest`. Computes diff, closes deleted/renamed file definitions, ingests changed Go files. Returns persisted batch + materialization counts.
- `Service.Ingest` / `Service.IngestWithBatch` / `Service.IngestWithResult(ctx, Request)` — `ingest`. Lower-level entrypoints called by `Runner`. Public.
- `Service.DeleteFiles(ctx, artifactRef, repoRoot, deleted, definitionClosed, snapshotStart, versionStart, commit, versionTimestamp) error` — `mutation`.
- Public DTOs: `Request`, `IngestBatchResult`. Both in `service.go`.

### `internal/ingest/enrichment` (`internal/ingest/enrichment/service.go`)

- `NewService(...)` — constructor.
- `Service.CreateTasks(ctx, CreateTasksRequest) error` — `mutation` (ledger). Seeds tasks after a structural run.
- `Service.Run(ctx, Request) (Report, error)` — `ingest`. Drives the enrichment loop: load tasks, call summary/embedding providers via `EnrichmentPort`, persist results via `StoragePort.WriteEnrichment`, update artifact metadata enrichment status.
- Public DTOs: `Request`, `CreateTasksRequest`, `Report`.

### `internal/ingest/pipeline` (`internal/ingest/pipeline/runner.go`)

- `NewRunner(structuralRunner *structural.Runner, enrichmentService *enrichment.Service) (*Runner, error)`.
- `Runner.Run(ctx, Request) error` — `ingest`. Calls `structural.IngestRangeWithBatch`, then enrichment `CreateTasks` + `Run`. `Request` bundles structural + enrichment requests.

### `internal/ingest/embeddings` (`internal/ingest/embeddings/service.go`)

- `Service.Embed(ctx, ...)` and oversize-handling helpers — invoked from enrichment when embeddings-only mode runs.

### `internal/ingest/poststructural` (`internal/ingest/poststructural/poststructural.go`)

- Post-structural enrichment digest hooks — runs after structural ingest to compute additional graph predicates (e.g. `dependency_relations_*` rollups).

### `internal/ingest/projectpath` (`internal/ingest/projectpath/root.go`)

- `RepoRoot(path string) (string, error)` — discovers a repo root by walking up to find `.git` / `go.mod`. Used by inspect / update flows.

### `internal/core` (selected public types/fns)

- `core.DefaultConfig() Config` — root config defaults.
- `core.ArtifactRef` (`internal/core/types.go`) — `{ ArtifactID, Branch }` plus `String()`. Foundation key used everywhere.
- `core.ParseArtifactRef(string) (ArtifactRef, error)` — string → ref.
- `core.NodeMetadata`, `core.StructuralBatch`, `core.EnrichmentInput`, `core.EnrichmentSnapshot`, `core.EnrichmentUpdate`, `core.ArtifactMetadata`, `core.ArtifactIndex`, `core.IngestTask`, `core.IngestTaskUpdate`, `core.IngestTaskStatus`, `core.SummaryRequest`, `core.SummaryResult`, `core.EmbeddingRequest`, `core.EmbeddingResult`, `core.LLMCallRecord`, `core.LLMRunReport`, `core.LLMCostSummary`, `core.RunCostTotals`, `core.ProgressUpdate`, `core.ProgressPhase`, `core.Diff`, `core.DiffChange`, `core.BlockKind`, `core.BuildLabels`, `core.DependencyEdge`.
- `core.Visibility` constants (`VisibilityPublic`, etc).
- `core.ArtifactKind*` constants (`ArtifactKindNPMPackage`, etc — see `types.go`; the rebuild's polyglot axis depends on this enum being open enough).
- `core.EnrichmentMode*` constants: `EnrichmentModeStructuralOnly`, `EnrichmentModeEmbeddingsOnly`, `EnrichmentModeFull` (`internal/core/ingest_modes.go`).
- `core.EmbeddingMode*` constants: `EmbeddingModeNone`, `EmbeddingModeContentDocstring`, `EmbeddingModeSummaryContentDocstring` (`internal/core/enrichment.go`).
- `core.EnrichmentStatus*` constants (`internal/core/enrichment_status.go`): `Pending`, `Running`, `Complete`, `Failed`, `Skipped`.
- `core.EmbeddingOversizePolicy*` (`internal/core/config.go:22`): `ChunkAverage`, `Truncate`, `Skip`.
- `core.ArtifactUpdatePolicy` struct (`internal/core/update_policy.go:37-44`) — persisted-JSON contract surface consumed verbatim by `hylla update-policy show` / `hylla update-policy set`. Fields: `Mode`, `SelectorKind`, `SelectorValue`, `TrackedBranch`, `AllowPrerelease` (5 JSON fields). Methods: `Clone() *ArtifactUpdatePolicy`, `Validate() error`.
- `core.ArtifactUpdateMode*` constants (`internal/core/update_policy.go:13-19`) — 3 values: `ArtifactUpdateModeStableRelease` (`"stable_release"`), `ArtifactUpdateModeFloatingBranch` (`"floating_branch"`), `ArtifactUpdateModePinned` (`"pinned"`). The exact string values surface as CLI `--mode` flag values and as JSON-persisted enum payloads in artifact metadata.
- `core.ArtifactUpdateSelectorKind*` constants (`internal/core/update_policy.go:25-35`) — 5 values: `ArtifactUpdateSelectorKindRelease` (`"release"`), `ArtifactUpdateSelectorKindVersionTag` (`"version_tag"`), `ArtifactUpdateSelectorKindPrereleaseTag` (`"prerelease_tag"`), `ArtifactUpdateSelectorKindBranchHead` (`"branch_head"`), `ArtifactUpdateSelectorKindCommit` (`"commit"`). String values surface as CLI `--selector-kind` flag values and as persisted JSON.

### `internal/cli` (process-public)

- `cli.NewRunner(logger, storage, config, schema, options) *Runner`.
- `cli.Runner.Run(ctx, args []string) error`.
- `cli.GlobalOptions` — public DTO.
- `cli.ParseGlobalArgs(args) (GlobalOptions, []string, error)`.
- `cli.ResolveConfig(GlobalOptions) (core.Config, error)`.
- `cli.ApplyLogLevel(ports.Logger, string) error`.
- `cli.NormalizeHelpArgs(args) []string`.
- `cli.IsHelpOnlyInvocation(args) bool`.
- `cli.CombineLogOutputs` / `cli.CombineInteractiveLogOutputs` — log fan-out.

These are the public entrypoints of the `cli` package that `cmd/hylla` and tests rely on.

### `internal/update` (`internal/update/service.go`)

- `update.Service.PlanAllGroups(ctx, ...)` — `read`. Builds grouped per-repo/branch dry-run update plans for every stored lineage.
- `update.RepoBranchKey` + `String()` — public selection-map key.

### `internal/adapters/storage/dgraph`

- `dgraph.NewStorage(addr, schema string) (*Storage, error)` — constructor returning `StoragePort` impl.
- `dgraph.Storage` struct — implements `StoragePort` + `LLMCallLedgerWriter`.
- `dgraph.Client` struct (`internal/adapters/storage/dgraph/client.go`) — wraps the Dgraph Go client; exposes `Query`, `QueryWithVars`, `Mutate`, etc. Public so other adapters and tests can access raw Dgraph operations.
- `dgraph.LoadSchemaFile(path string) (string, error)` — reads schema from disk.

### `internal/adapters/ledger/dgraph`

- `dgraph.NewLedger(client *dgraphstore.Client) (*Ledger, error)` — `LedgerPort` impl backed by Dgraph (`internal/adapters/ledger/dgraph/ledger.go`).

### `internal/adapters/ledger/memory`

- `memory.NewLedger() *Ledger` — in-memory `LedgerPort` for tests.

### `internal/adapters/git/gogit`

- `gogit.New() *Diff` — `GitDiffPort` impl.

### `internal/adapters/lsp/gopls`

- `gopls.NewClient(...) (*Client, error)` — `LSPPort` impl.

### `internal/adapters/parser/treesitter`

- `treesitter.New() *Parser` — `ParserPort` impl. The parser is genuinely **tree-sitter today** — `internal/adapters/parser/treesitter/parser.go:12-13` imports `github.com/tree-sitter/go-tree-sitter` + `github.com/tree-sitter/tree-sitter-go/bindings/go`, calls `tree_sitter.NewParser()` and walks `tree.RootNode()` (`parser.go:34-47`). What it is **not** today is polyglot: only the Go grammar is registered, and the parser emits `internal/lang/go.File` DTOs (Go-specific shape) rather than language-neutral parse-result DTOs. The rebuild's polyglot axis therefore hinges on (1) registering additional tree-sitter grammars, and (2) replacing the Go-DTO output with a language-neutral DTO model — **not** an engine swap.

### `internal/adapters/storage/dgraph`

- `dgraph.Open(addr string) (*Client, error)` — public package-level constructor opening a DGraph gRPC connection. Production code calls this directly without going through `NewStorage`: `internal/cli/inspect.go`, `internal/cli/activation_helpers.go`, `internal/cli/dgraph_health.go`, `internal/cli/mcp_ingest.go`, `internal/ingest/poststructural/post_structural.go`. Surfaced for SPEC §7.13 carry-forward / redesign / drop classification.
*(Earlier round had a fabricated `dgraph.NewStorage(client *Client) ports.StoragePort` row here — refuted by `RESEARCH_HYLLA_VERIFICATION.md` V15. The actual signature is `NewStorage(addr, schema string) (*Storage, error)` per `internal/adapters/storage/dgraph/storage.go:134`. See the earlier `dgraph.NewStorage` row in family (e) — that one is correct.)*

### `internal/adapters/enrich/composite`, `internal/adapters/enrich/fantasy`

- `fantasy.NewProvider(...)` — `EnrichmentPort` impl backed by the `evanmschultz/fantasy` LLM client.
- `composite.NewProvider(...)` — composite that swaps providers per request type.

### `internal/adapters/observability/logger`

- `logger.New(io.Writer) ports.Logger` — Charm-log-backed `Logger` impl.
- `logger.ProcessLogStyles() *log.Styles` — shared raw-log palette used by CLI + TUI.

### `internal/lang/go` (`internal/lang/go/dto.go`)

Public DTOs consumed by `LSPPort` / `ParserPort`:
- `golang.Position{Line, Column}` (column = 0-based byte offset).
- `golang.Range{Start, End}`.
- `golang.File{URI, Path, PackageName, PackageImportPath, Build, Decls, Imports, DocComment, Source}`.
- `golang.Import{Path, Alias}`.
- `golang.Decl{Name, Receiver, Kind, NameRange, SpanRange, ReceiverRange, Doc}`.
- `golang.Definition{PackageImportPath, Name, Receiver, Kind, Doc, URI, Position}`.
- `golang.PackageInfo{ImportPath, Name, ModulePath, ModuleVersion, GoVersion}`.
- `golang.Reference{URI, Range, PackageImportPath, Name, Receiver, Kind}`.
- Public funcs: `OffsetForPosition(source []byte, pos Position) int`, `IsTestEntrypoint(name string) bool`.
- `golang.ASTFile` (`relations.go`) — wraps a parsed file + token fileset for relation analysis.

### `internal/testutil`

- `testutil.FixtureModulePath(repo, module string) string` — absolute path to a fixture module.
- `testutil.RequireFixtureRepoPath(t, repo string) string` — failing test helper.

These appear in **public** API surface even though they live under `internal/` because external test packages in the repo (and would-be cross-repo testing harnesses) may consume them.

### `resources/llm`

- `llm.MetadataSnapshot` — public struct (`resources/llm/metadata_store.go`). Captures structured-model allowlist + pricing catalog snapshot. Source kind ∈ `embedded`/`cache`/`remote`.
- `llm.Default()`, `llm.LoadEmbedded()`, etc — constructors.
- `llm.MatchStructuredModel(provider, model)` — allowlist check used by the structured-model guard.

### `resources/schema`

- `schemaassets.Default() string` — embedded canonical DQL schema text (used when `HYLLA_SCHEMA_PATH` is empty).

---

## (f) Error contracts

Hylla's typed-error and exported-sentinel surface is small. Most errors are wrapped `fmt.Errorf` with `%w` pointing at private causes. The contract surface exposed externally:

### Exported typed errors

- **`tui.DgraphUnavailableError`** (`internal/cli/tui/errors.go:7`) — struct `{ Addr string }`. Constructor `tui.NewDgraphUnavailableError(addr)`. `Error()` formats `"Dgraph is not reachable at <addr>. Start Dgraph (Docker) from the main menu and try again."`. Used by TUI screens to signal Dgraph connectivity gaps to higher-level navigation. Test code and external consumers may type-assert against `*tui.DgraphUnavailableError`.

### Unexported but surface-affecting

- `cli.dgraphUnavailableError` (`internal/cli/dgraph_health.go`) — CLI-side mirror of the TUI variant. Not exported but its `Error()` text is part of the human-facing CLI contract: any consumer that grep-matches CLI output will see "Dgraph is not reachable…" prose.
- `cli.hyllaErrorHandler` (`internal/cli/errors.go:15`) — Fang-style error rendering. Recognized usage-error prefixes (lowercased) drive the "Try --help for usage." hint:
  - `flag needs an argument:`
  - `unknown flag:`
  - `unknown shorthand flag:`
  - `unknown command`
  - `invalid argument`
  - `bad flag syntax:`
  
  These prefixes are themselves a contract — Cobra-emitted strings the rebuild must keep producing or replace deliberately.

### Sentinels

No exported `var Err…` package-level sentinels surface in the search results. Instead, the codebase wraps stdlib errors:
- `os.ErrNotExist` is wrapped through `errors.Is` checks (e.g. `internal/cli/config.go:118 errors.Is(err, os.ErrExist)`).
- `flag.ErrHelp` is special-cased in `Runner.Run` (`internal/cli/runner.go:64`) to suppress error-handler invocation when the user requested help.

### Typed errors returned but locally-defined

Several handlers return errors whose **string content** is a contract surface even though the wrapping type is `*errors.errorString` (`fmt.Errorf` without `%w`). Examples from `mcp_tools.go`:
- `"artifact metadata not found for <ref>"` — `hylla.artifact.overview`/`metadata`/`refs.find`/`graph.nav`/`node.full` all emit this verbatim when `LoadArtifactMetadata` returns `exists=false` (e.g. `mcp_tools.go:338`). Consumers that branch on this prose are coupled to it.
- `"summaries unavailable for <ref> (enrichment_mode=<mode>)"` — emitted by `ensureQueryMetadata` when `needs.Summary && !metadata.SummaryAvailable` (`mcp_tools.go:1530`).
- `"summary embeddings unavailable for <ref> (embedding_mode=<mode>)"` — same source.
- `"embeddings unavailable for <ref> (embedding_mode=<mode>)"` — same source.
- `"enrichment failed for <ref>: <message>"` / `"enrichment still running for <ref>"` / `"enrichment skipped for <ref>"` — same source; emitted based on `metadata.EnrichmentStatus`.

Quirk: these are stringly-typed contracts. The rebuild can either promote them to typed sentinels (`ErrArtifactNotFound`, `ErrSummariesUnavailable`, etc.) or accept them as a stable string-contract surface (today's de-facto behavior).

### TUI screen-level error message constants

`internal/cli/tui/service.go` defines status enum constants like `RepoVersionHeadRelationSame` / `RepoVersionHeadRelationDiverged` that downstream callers branch on. These are not errors but they are public-state contracts that surface back out to consumers (`tuiService.RepoVersionHeadRelation`).

---

## (g) Mage targets

Discovered via `mage -l`. Captured directly from `magefile.go` (repo root). **19 targets total**: 9 unnamespaced top-level targets, 2 `ui:*` namespaced targets, and 8 `dgraph:*` namespaced targets.

### Top-level targets (unnamespaced, 9)

| Target | Capability | Description |
|---|---|---|
| `bootstrap` | `mutation` (host) | Installs pinned Go tooling (gofumpt, gopls, golangci-lint, mage) required by local + CI verification. |
| `build` | `read` (write to `bin/`) | Compiles the Hylla CLI binary to `bin/hylla`. |
| `check` | `read` (verification) | Default target. Runs the deterministic tracked verification lane (lint + vet + test, race detector on, coverage gate at 70%). |
| `checkPkg <pkg>` | `read` | Strict per-package verification for one Go package. |
| `dev` | `mutation` (host) | Starts a checkout-local Dgraph instance when needed and launches Hylla with local config + dev runtime overrides. |
| `fix` | `mutation` (filesystem) | Formats tracked Go sources with gofumpt. |
| `inspect` | `ingest` | Runs one local inspect pass against the primary fixture repository. |
| `install` | `mutation` (`$GOBIN`) | Builds the Hylla CLI and copies it into `$GOBIN`. **Dev-only** per `CLAUDE.md`; agents must not call this. |
| `integration` | `read` + LLM live | Runs only the live LLM/provider integration lane. Opt-in. |

### `ui:*` namespace (2)

| Target | Capability | Description |
|---|---|---|
| `ui:golden` | `read` (write golden snapshots when env requests update) | Runs deterministic TUI golden-coverage suite. |
| `ui:vhs` | `mutation` (filesystem; renders VHS gifs) | Runs TUI VHS scenarios into the configured artifact directory. |

### `dgraph:*` namespace (8)

Mage namespace partially mirroring the `hylla dgraph` CLI surface, intended for dev/CI scaffolding without depending on the hylla binary being on `$PATH`. The five lifecycle subcommands (`list`, `start`, `stop`, `destroy`, `logs`) appear in both CLI and mage surfaces; the three additional mage targets (`help`, `reset`, `clean`) have **no CLI peer** today (see family (a) Subcommand Index for the registered CLI surface).

| Target | Capability | Description |
|---|---|---|
| `dgraph:help` | `read` | Explains the checkout-local Dgraph model and points operators at the CLI-first lifecycle surface. |
| `dgraph:list` | `read` | Prints managed local Dgraph instances discovered from Docker. |
| `dgraph:start` | `mutation` (Docker) | Launches or restarts one named local Dgraph instance. |
| `dgraph:stop` | `mutation` (Docker; preserves volume) | Stops and removes one named local Dgraph container while preserving its volume. |
| `dgraph:reset` | `mutation` (Docker; wipes volume) | Wipes one named local Dgraph instance and recreates it with the same or default ports. |
| `dgraph:destroy` | `mutation` (Docker; deletes volume) | Stops and removes one named local Dgraph instance, including its volume, without restarting it. |
| `dgraph:clean` | `mutation` (Docker) | Removes the default local Dgraph container and volume without recreating them. |
| `dgraph:logs` | `read` | Streams docker logs for one named local Dgraph instance. |

Scope-binding for all mage targets: **filesystem-scoped** (operate on the working checkout) + **Docker-host-scoped** for `dgraph:*` and `dev`.

Quirks:
- `mage check` is the **default target** — a bare `mage` invocation runs `check`.
- `mage install` is **dev-only** per project CLAUDE.md — agents must not run it.
- `mage integration` is **opt-in** (only when LLM/provider/MCP/config behavior changed).
- The CI workflow (`.github/workflows/ci.yml`) calls `mage bootstrap` then `mage check`; the optional `llm-provider-live` and `llm-mcp-live` jobs call `mage checkLive` (a target that does not show in `mage -l` — likely another magefile-gated target the rebuild should keep or replace explicitly).

---

## (h) Non-Go contract artifacts

### `.goreleaser.yml`

GoReleaser v2 release-distribution config (`.goreleaser.yml`). Contract surface for downstream installers / Homebrew / etc.

- Build: `id=hylla`, `main=./cmd/hylla`, `binary=hylla`, `CGO_ENABLED=0`, ldflags `-s -w -X main.version={{ .Version }}`.
- Archive: tar.gz format.
- Checksum: `checksums.txt`.
- Release: `prerelease: auto` (auto-flags pre-releases by tag pattern).

Capability: `mutation` of release artifacts (uploaded to GitHub releases). Scope-binding: tag-scoped (triggered by `v*` tag push per `release.yml`).

Quirk: the binary version is injected via `-X main.version=<tag>`. The constant lives in `cmd/hylla/main.go:14` as `const version = "dev"` — the linker overrides it on tagged builds.

### `.golangci.yml`

`golangci-lint` v2 schema (`.golangci.yml`). Contract surface for code quality. Pinned Go version `1.26`.

- `linters.settings.funlen`: 100 lines / 60 statements.
- Exclusions: `_test.go` and `testing_helpers.go` exempt from `funlen`.

Capability: `read` (verification only). Scope-binding: filesystem-scoped (lints tracked Go files).

Quirk: this file is the only non-magefile statement of "function length matters" — the rebuild's quality bars (`SKETCH.md §4.7`) should make this rule explicit rather than implicit in lint config.

### `.github/workflows/ci.yml`

Two-tier CI:
- `check` job — always runs. Sets up Go, installs mage + bootstrap tools, runs `mage check`. This is the contract floor for every PR.
- `llm-provider-live` and `llm-mcp-live` jobs — conditionally run based on file-change detection (specific paths like `cmd/hylla/*`, `internal/cli/mcp*`, `resources/llm/*`, `internal/ingest/enrichment/*`, etc). Need `OPENAI_API_KEY` secret. Each writes a CI config under `.hylla/config.ci.toml` and runs `mage checkLive`.

Capability: `read` (verification). Scope-binding: tag-scoped + branch-scoped (PR + push to `main` + manual `workflow_dispatch`).

Quirk:
- The path-trigger lists for `llm_provider` and `llm_mcp` overlap heavily but are not identical. Adding new files to `internal/cli/mcp*` or `resources/llm/*` automatically extends the live-check coverage; adding files outside the listed paths does not. The rebuild's CI surface should make these triggers more declarative or auto-detected.
- `mage checkLive` is referenced from CI but not present in `mage -l` output. Either it's a magefile target that hasn't been re-listed since rename or it's an opaque CI shim — the rebuild should rationalize.

### `.github/workflows/release.yml`

Pushes `v*` tags or manual `workflow_dispatch` invoke `goreleaser release --clean` with `GITHUB_TOKEN`. Requires `contents: write` permission. Capability: `mutation` (publishes release artifacts). Scope-binding: tag-scoped.

### `resources/schema/dgraph_v25.dql`

The canonical Dgraph v25 schema. Embedded into the binary via `resources/schema/embed.go` (`schemaassets.Default()`). Loaded at runtime by `dgraph.NewStorage`; can be overridden via `HYLLA_SCHEMA_PATH` env.

Schema surface (truncated; see file for full):

- **Shared predicates**: `source_id`, `source_kind`, `source_ref`, `source_url`, `artifact_id`, `artifact_kind`, `artifact_ref`, `artifact_subpath`, `branch`, `language`, `code_unit_kind`, `node_domain`, `id`, `tail_symbol`, `target_id`, `parent_id`, `contains_ids[]`, `internal`, `is_test`, `version_*`, `snapshot_*`, `introduced_*`, `definition_*`, `latest_commit`, `commit_timestamp_end`, `commit_membership[]`, `go_version`, `build_goos[]`, `build_goarch[]`, `build_tags[]`.
- **`code.Block` predicates**: `content`, `content_embedding` (HNSW cosine vector), `summary`, `summary_embedding` (HNSW cosine), `docstring`, `docstring_embedding` (HNSW cosine), `docstring_accuracy`, `docstring_completeness`, `important_comments` (JSON array), `important_comment_types[]`, `visibility`, `block_kind`, `file_path`, `scc_id`, `scc_size`, `level`, `receiver_type_id`, `depends_on_ids[]`, `defines_value_of_id`, `import_aliases` (JSON), `external_docs` (JSON map).
- **Denormalized dependency slices**: `deps_project[]`, `deps_package[]`, `deps_third_party[]`, `deps_stdlib[]`, plus their `_versions` JSON-string siblings, plus `dependency_relations_*` JSON maps.
- **Enrichment task predicates**: `task_status`, `task_attempts`, `task_error`, `task_created_at`, `task_updated_at`, `enriched`, `enriched_at`, `enrichment_model`, `enrichment_run_id`, `input_digest`.
- **Edges (with reverse index)**: `repo_project_snapshots`, `code.contains`, `code.depends_on`, `code.depends_on_package`, `code.defines_value_of`.
- **`artifact.Metadata` predicates**: `last_processed_commit`, `target_commit`, `last_processed_tag`, `processed_at`, `ingest_version`, `schema_rev`, `current_snapshot`, `snapshot_ledger`, `ingest_snapshot`, `ingest_snapshot_ledger`, `snapshot_descriptors`, `last_structural_commit`, `last_embedding_commit`, `last_enrichment_commit`, `latest_tag`, `latest_release`, `module_version`, `git_describe`, `readme_markdown`, `top_level_markdown_docs`, `enrichment_models`, `embedding_model`, `enrichment_mode`, `summary_available`, `embedding_mode`, `enrichment_status`, `enrichment_error`, `enrichment_started_at`, `enrichment_ended_at`, `llm_cost_summary`.
- **`llm.Call` predicates**: `call_key`, `llm_operation`, `provider_type`, `provider_ref`, `model_requested`, `model_reported`, `request_id`, `pricing_mode`, `pricing_version`, `cost_source`, token counters, cost columns, `target_node_type`, `target_ids[]`, `recorded_at`.
- **`artifact.Index` predicates**: `index_json`, `default_branch`, `updated_at`.
- **Type definitions**: `code.Project`, `code.Package`, `code.Block`, `ingest.Task`, `llm.Call`, `artifact.Metadata`, `artifact.Index`.

Capability: `read` schema (loaded once); `mutation` semantics drive what `StoragePort` can do. Scope-binding: graph-scoped (one schema per Dgraph instance).

Quirks:
- Vector embeddings are `float32vector @index(hnsw(metric:"cosine"))` — three different fields (`summary`, `content`, `docstring`). Dimensions are not pinned in the schema; they are validated at write time.
- `commit_membership[]` is `@index(exact)` — used for "show all snapshots that contain commit X" queries.
- The schema embeds Dgraph v25-specific syntax (`@index(hnsw(...))` form) — the rebuild should consider whether to pin the Dgraph version explicitly in SPEC §1 invariants.

### `resources/llm/model_pricing.json`

Embedded JSON catalog of per-model token pricing (file size ~23 kB; loaded by `resources/llm/model_pricing.go`). Consumed by the cost-tracking lane to convert token counters into denominated cost columns. Capability: `read`. Scope-binding: process-scoped (loaded once at start; refreshable via `[metadata]` config).

Quirk: schema is provider-implicit — entries key off model id strings without an explicit provider field; ambiguity resolved by load-order in `metadata_store.go`. The rebuild's structured-cost axis should pin the schema explicitly.

### `resources/llm/structured_models.json`

Embedded JSON allowlist of provider+model pairs supporting structured output (file size ~25 kB; loaded by `resources/llm/structured.go`). Consumed by the structured-model guard before forwarding `Summarize`/`Embed` requests through `EnrichmentPort`. Capability: `read`. Scope-binding: process-scoped.

Quirk: this file plus `model_pricing.json` are the two canonical JSON contract artifacts the runtime metadata refresh (`[metadata]` config family) tries to keep current; missing entries fail-closed at the structured-model guard.

### `resources/prompts/blocks/*.tmpl`

10 Go-template files (one per block-kind summary): `const.tmpl`, `func.tmpl`, `generic_func.tmpl`, `generic_type.tmpl`, `init.tmpl`, `interface.tmpl`, `method.tmpl`, `struct.tmpl`, `type_alias.tmpl`, `var.tmpl`. Loaded via `resources/prompts/store.go` and rendered by the enrichment summary path. Each file is ~2.5 kB and follows the same Go-text-template grammar.

Capability: `read` (loaded once; rendered per-summary). Scope-binding: process-scoped. The set is **block-kind exhaustive today** — adding a new `core.BlockKind` enum value without adding a matching `.tmpl` will fail the prompt-store load step.

Quirk: the 1:1 enum-to-file coupling is implicit. The rebuild should make the registration explicit (manifest TOML or generated index) so adding/removing block kinds is a single-source change.

### `resources/prompts/repair_summary.tmpl`

Single Go-template file (~1.3 kB) loaded by `resources/prompts/repair.go`. Used by the enrichment retry path when an initial summary attempt produces an invalid structured response — the repair prompt re-prompts the model with the raw output to coax a valid response. Capability: `read`. Scope-binding: process-scoped.

### `internal/cli/config.default.toml`

Embedded TOML (~5.2 kB) consumed by `internal/cli/config.go` as the canonical first-run seed for the stable-home config path (`$HYLLA_CONFIG_HOME/config.toml`). When `ensureStableHomeConfigPath` runs and no config exists, this file's contents are written verbatim. Capability: `mutation` (filesystem write on first run). Scope-binding: filesystem-scoped.

Quirk: the file is **not** the same as `.hylla/config.example.toml` at the repo root — the example file is human-facing documentation, the embedded `config.default.toml` is the canonical first-run seed. Drift between the two is a known minor risk (the rebuild should pick one source of truth).

---

## Sub-files (per size guardrail)

The deliverable also includes:
- `RESEARCH_HYLLA_INVENTORY_CLI.md` — per-flag enumeration for every subcommand (every flag, env-var override, default value, parse semantics).
- `RESEARCH_HYLLA_INVENTORY_CONFIG.md` — every TOML config field at every layer with the carry-forward / redesign / drop classification anchor for `SKETCH.md §7.13`.

These sub-files extend the (a) section without duplicating the index above.
