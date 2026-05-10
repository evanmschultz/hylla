# RESEARCH_HYLLA_INVENTORY_CONFIG — config-field surface (per-field anchors for §7.13)

Sub-file of `RESEARCH_HYLLA_INVENTORY.md` (droplet 2.1, drop DROP_2_HYLLA_SPEC). Per `SKETCH.md §7.13`, every config field surfaced here must later receive an explicit "carry forward as-is" / "redesign keeping contract" / "drop entirely" classification in `SPEC.md §3`. This file is the **stable per-field anchor list** the §7.13 sentinel can grep against.

Source: `internal/core/config.go` (struct + TOML tags + defaults via `core.DefaultConfig`), `internal/cli/config.go` (env-var overrides + merge funcs), `.hylla/config.example.toml` (canonical example).

The `Config` struct has **13 fields** total (12 TOML-serialized + 1 non-serialized `[meta]`) per `RESEARCH_HYLLA_VERIFICATION.md` V9 + `internal/core/config.go:32-58`: `[meta]` (synthetic; not serialized), `[dgraph]`, `[mcp]`, `[graphs.*]`, `[cli]`, `[chat]`, `[providers.*]`, `[enrichment]`, `[embedding]`, `[metadata]`, `[lsp]`, `[ingest]`, `[tui]`. *(The earlier "11 sections" prose count was wrong; corrected to 13 here.)*

Every field below is named with its TOML tag, Go type, default value (from `core.DefaultConfig`), env-var override (if any), and a one-line semantic note. The §7.13 classifier should land on each row in `SPEC.md §3`.

---

## `[dgraph]` (`core.DgraphConfig`)

| TOML field | Go type | Default | Env override | Note |
|---|---|---|---|---|
| `addr` | `string` | `"localhost:9080"` | `HYLLA_DGRAPH_ADDR`; CLI `--dgraph-addr` | Dgraph gRPC address. |

---

## `[mcp]` (`core.MCPConfig`)

| TOML field | Go type | Default | Env override | Note |
|---|---|---|---|---|
| `default_graph` | `string` | `"local"` | _none_ | Default graph registry key when MCP calls omit `graph_ref`. |
| `auth_mode` | `string` | `"none"` | _none_ | Auth mode (`none` / `oauth`). |
| `strict_graph_ref` | `*bool` | `true` | _none_ | When true, MCP calls must specify `graph_ref` if multiple graphs are registered. |
| `discover_repo_graph` | `*bool` | `true` | _none_ (CLI `--mcp-discover-repo-graph`) | Auto-discover repo-local graph from cwd. |
| `discover_local_graphs` | `*bool` | `false` | _none_ (CLI `--mcp-discover-local-graphs`) | Auto-discover graphs from configured paths. |
| `local_graph_paths` | `[]string` | `nil` | _none_ (CLI `--mcp-local-graph-path`, repeatable) | Local repo roots / manifests for discovery. |

---

## `[graphs.<key>]` (`core.GraphRegistry` → `core.GraphConfig`)

Map of graph keys to backend configurations. Common keys: `local` (default), `remote` (commented in example). Each entry:

| TOML field | Go type | Default | Note |
|---|---|---|---|
| `backend` | `string` | _empty_ | Backend kind (`dgraph` / `hylla`). Required. |
| `addr` | `string` | _empty_ | Dgraph gRPC address. |
| `base_url` | `string` | _empty_ | Hylla API base URL for remote graphs. |
| `auth_env` | `string` | _empty_ | Env var name holding remote auth token (e.g. `HYLLA_API_KEY`). |
| `graph_dir` | `string` | _empty_ | Local graph data directory. |

Quirk: `[graphs.local]` is created on first run by the stable-home seed (`internal/cli/config.go writeStableHomeConfig`). The `[graphs.remote]` block in the example is commented because the remote-Hylla-graph backend is not yet wired into the TUI.

---

## `[cli]` (`core.CLIConfig`)

| TOML field | Go type | Default | Env override | Note |
|---|---|---|---|---|
| `log_file` | `string` | runtime-derived under `<config-dir>/logs/hylla.log` | `HYLLA_LOG_FILE`; CLI `--log-file` | Append-mode log path. |
| `log_level` | `string` | `""` (= effective `info`) | `HYLLA_LOG_LEVEL`; CLI `--log-level` | Logger verbosity. |

---

## `[chat]` (`core.ChatConfig`)

| TOML field | Go type | Default | Env override | Note |
|---|---|---|---|---|
| `provider_ref` | `string` | `""` | `HYLLA_CHAT_PROVIDER_REF` | Provider registry key for chat. |
| `model` | `string` | `""` | `HYLLA_CHAT_MODEL` | Chat model. |
| `prompt_token_limit` | `int` | `48000` (`DefaultChatPromptTokenLimit`) | _none_ | Cap on prompt input tokens before older turns are trimmed. |
| `max_tokens` | `int` | `8192` (`DefaultChatMaxTokens`) | _none_ | Cap on chat output tokens. |
| `planner_max_steps` | `int` | `16` (`DefaultChatPlannerMaxSteps`) | _none_ | MCP planner step budget for graph chat. |
| `planner_max_tool_calls` | `int` | `4` (`DefaultChatPlannerMaxToolCalls`) | _none_ | Cap MCP tool invocations per planner step. |
| `planner_no_progress_limit` | `int` | `3` (`DefaultChatPlannerNoProgressLimit`) | _none_ | Bound repeated no-progress steps before forced final synthesis. |

---

## `[providers.<key>]` (`core.ProviderRegistry` → `core.ProviderConfig`)

Map of provider keys to provider entries. Stock keys in the example: `openai`, `together`, `openrouter`, `ollama`. Each entry:

| TOML field | Go type | Default | Note |
|---|---|---|---|
| `driver` | `string` | _empty_ | Driver kind (`fantasy`). |
| `type` | `string` | _empty_ | Provider type: `openai` / `anthropic` / `openai-compat` / `openrouter` / `azure` / `bedrock` / `google`. |
| `api_key_env` | `string` | _empty_ | Env var name holding the API key (e.g. `OPENAI_API_KEY`). |
| `base_url` | `string` | _empty_ | Provider base URL when supported (e.g. `https://api.together.xyz/v1`). |
| `headers` | `map[string]string` | `nil` | Request headers (e.g. `{ "X-Title" = "hylla" }` for OpenRouter). |
| `object_mode` | `string` | `""` (= `json`) | Structured-output mode: `auto` / `json` / `tool` / `text`. |
| `provider_options` | `map[string]any` | `nil` | Provider-specific request options. |
| `use_responses_api` | `bool` | `false` | Enable OpenAI Responses API when supported. |
| `organization` | `string` | _empty_ | OpenAI organization header. |
| `project` | `string` | _empty_ | OpenAI project header. |
| `vertex_project` | `string` | _empty_ | Vertex AI project. |
| `vertex_location` | `string` | _empty_ | Vertex AI location. |
| `skip_auth` | `bool` | `false` | Disable auth for providers that support it. |
| `azure_api_version` | `string` | _empty_ | Azure OpenAI API version. |
| `google_backend` | `string` | _empty_ | Google backend: `gemini` / `vertex`. |
| `google_project` | `string` | _empty_ | Google project (Vertex). |
| `google_location` | `string` | _empty_ | Google location (Vertex). |

---

## `[enrichment]` (`core.EnrichmentConfig`)

| TOML field | Go type | Default | Env override | Note |
|---|---|---|---|---|
| `provider_ref` | `string` | `""` | `HYLLA_SUMMARY_PROVIDER_REF`; CLI `--summary-provider` (inspect) | Provider registry key for summary generation. |
| `model` | `string` | `"gpt-4o-mini-2024-07-18"` | `HYLLA_SUMMARY_MODEL`; CLI `--summary-model` (inspect) | Summary model. |
| `version` | `string` | `""` | _none_ | Tracked enrichment version (advances with prompt revisions). |
| `max_tokens` | `int` | `256` | _none_ | Output-token budget per summary request. |
| `temperature` | `float64` | `0` | _none_ | Sampling temperature. Validation accepts `0 < t <= 1`. |
| `timeout` | `time.Duration` | `30s` | _none_ | Per-request timeout. |
| `retry_max` | `int` | `4` | _none_ | Retries per failed summary request. |
| `budget_calls` | `int` | `200` | _none_ | Cap on summary calls per run. |

---

## `[embedding]` (`core.EmbeddingConfig`)

| TOML field | Go type | Default | Env override | Note |
|---|---|---|---|---|
| `provider_ref` | `string` | `""` | `HYLLA_EMBEDDING_PROVIDER_REF` | Provider registry key for embeddings. |
| `model` | `string` | `"text-embedding-3-small"` | `HYLLA_EMBEDDING_MODEL`; CLI `--embedding-model` (inspect) | Embedding model. |
| `dimensions` | `int` | `0` | _none_ | Override embedding dimensions when the provider supports it. |
| `timeout` | `time.Duration` | `30s` | _none_ | Per-request timeout. |
| `retry_max` | `int` | `2` | _none_ | Retries. |
| `budget_calls` | `int` | `1000` | _none_ | Cap on embedding calls per run. |
| `budget_inputs` | `int` | `20000` | _none_ | Cap on individual embedding inputs per run. |
| `max_input_tokens` | `int` | `8000` | _none_ | Hard per-input token cap before oversize handling. |
| `chunk_tokens` | `int` | `2000` | _none_ | Target chunk size for `chunk_average`. |
| `oversize_policy` | `core.EmbeddingOversizePolicy` (`string`) | `"chunk_average"` | _none_ | One of `chunk_average` / `truncate` / `skip`. |

---

## `[metadata]` (`core.MetadataConfig`)

Configures runtime metadata refresh for structured models + pricing.

| TOML field | Go type | Default | Env override | Note |
|---|---|---|---|---|
| `enabled` | `*bool` | `true` | `HYLLA_METADATA_ENABLED` | Toggle runtime metadata refresh + cache usage. |
| `source_base_url` | `string` | `""` (= canonical published location) | `HYLLA_METADATA_SOURCE_BASE_URL` | Remote base URL hosting JSON metadata. |
| `structured_url` | `string` | `""` | `HYLLA_METADATA_STRUCTURED_URL` | Override individual structured-model JSON URL. |
| `pricing_url` | `string` | `""` | `HYLLA_METADATA_PRICING_URL` | Override individual pricing JSON URL. |
| `cache_dir` | `string` | `""` (= OS-scoped Hylla cache dir) | `HYLLA_METADATA_CACHE_DIR` | Local metadata cache directory. |
| `refresh_ttl` | `time.Duration` | `12h` | `HYLLA_METADATA_REFRESH_TTL` | How often long-running processes refresh cached metadata. |
| `fetch_timeout` | `time.Duration` | `30s` | `HYLLA_METADATA_FETCH_TIMEOUT` | Bound one metadata fetch attempt. |
| `background_refresh` | `*bool` | `true` | `HYLLA_METADATA_BACKGROUND_REFRESH` | Enable ticker loop in long-running processes. |

---

## `[lsp]` (`core.LSPConfig`)

| TOML field | Go type | Default | Env override | Note |
|---|---|---|---|---|
| `cache_dir` | `string` | `""` | _none_ | Override default cache root for LSP and Go tool caches. |
| `debug_logging` | `bool` | `false` | _none_ | Enable gopls logfiles + RPC tracing. |
| `timeout` | `time.Duration` | `30s` | _none_ | LSP request timeout. |

---

## `[ingest]` (`core.IngestConfig`)

| TOML field | Go type | Default | Env override | Note |
|---|---|---|---|---|
| `enrichment_mode` | `string` | `"embeddings_only"` (`core.EnrichmentModeEmbeddingsOnly`) | _none_ (CLI `--enrichment-mode` inspect/MCP) | One of `structural_only` / `embeddings_only` / `full_enrichment`. |
| `temp_dir` | `string` | `""` | _none_ (CLI `--tmp-dir` global) | Base directory for temporary ingest clones. |

---

## `[tui]` (`core.TUIConfig`)

All fields are `*bool` (so unset → use default true). Methods on `TUIConfig` honor nil = default-true.

| TOML field | Go type | Default | Env override | Note |
|---|---|---|---|---|
| `show_home_on_startup` | `*bool` | `true` | _none_ | Open home/command modal on launch. |
| `show_prereq_setup_on_startup` | `*bool` | `true` | _none_ | Open prereq setup prompts on launch. |
| `show_planner_progress` | `*bool` | `true` | _none_ | Render planner/tool progress rows in graph chat. |
| `confirm_auto_ports` | `*bool` | `true` | _none_ | Require explicit confirmation for auto-selected Docker ports. |

---

## Synthetic / non-TOML config

- `core.Config.Meta.ConfigPath` (`*core.ConfigMeta`) — the resolved config file path. **Not serialized** (`toml:"-"`). Set by `ResolveConfig`.
- `HYLLA_SCHEMA_PATH` env var — overrides the embedded DGraph schema path. Read in `cmd/hylla/main.go schemaPathFromEnv`. **Not in TOML**.
- `HYLLA_LLM_SCOPE` env var — referenced in `.github/workflows/ci.yml` for live-CI scoping (`provider` / `mcp`). Used internally by `mage checkLive`. Not a runtime hylla config field per se, but it shapes which integration suites run.
- `HYLLA_CONFIG_HOME` env var — implicit OS-scoped home dir (resolved by `resolveHyllaHomeDir`); influences which stable-home config path is used.

---

## Config-field count summary

- `[dgraph]`: 1 field.
- `[mcp]`: 6 fields.
- `[graphs.<key>]`: 5 fields per entry (open map).
- `[cli]`: 2 fields.
- `[chat]`: 7 fields.
- `[providers.<key>]`: 17 fields per entry (open map).
- `[enrichment]`: 8 fields.
- `[embedding]`: 10 fields.
- `[metadata]`: 8 fields.
- `[lsp]`: 3 fields.
- `[ingest]`: 2 fields.
- `[tui]`: 4 fields.
- Synthetic / env-only: 4 (HYLLA_SCHEMA_PATH, HYLLA_LLM_SCOPE, HYLLA_CONFIG_HOME, ConfigMeta.ConfigPath).

Total scalar config knobs: **77** in stock layout (counting one provider entry + one graph entry; each additional `[providers.X]` / `[graphs.X]` block adds another full set).

The §7.13 classifier in `SPEC.md §3` must produce a row per field above (one of `carry forward as-is` / `redesign keeping contract` / `drop entirely` per row). The counts here let the sentinel grep verify completeness.

---

## Behavioral oddities relevant to the rebuild

- **First-run side effect**: `ensureStableHomeConfigPath` writes a stable-home config when no project / env config exists. The rebuild should make first-run config seeding either explicit (a `hylla init` command) or remove the side effect.
- **Asymmetric env coverage**: many fields have env-var overrides (notably under `[enrichment]`, `[embedding]`, `[chat]`, `[metadata]`); many don't (`[mcp].auth_mode`, `[mcp].strict_graph_ref`, `[chat].planner_*`, every `[providers.<key>]` field). The pattern is "what users want to override per-shell" gets an env var, "what stays config-file-only" doesn't. The rebuild should make this declarative rather than enumerated by hand.
- **`*bool` vs `bool` distinction**: pointer-bool fields (`MCP.StrictGraphRef`, `MCP.DiscoverRepoGraph`, `MCP.DiscoverLocalGraphs`, `Metadata.Enabled`, `Metadata.BackgroundRefresh`, all `[tui].*`) treat nil as "use default true" — i.e. the absence of a TOML key is meaningful. Bare-bool fields (`LSP.DebugLogging`, `Provider.UseResponsesAPI`, `Provider.SkipAuth`) treat nil as "false". The two patterns coexist and the choice is unprincipled in places. The rebuild should pick one convention.
- **Provider config explosion**: `core.ProviderConfig` is 17 fields, many of which only apply to one provider type (e.g. `vertex_project`, `azure_api_version`, `google_backend`). The rebuild's "provider registry" axis should consider per-type provider sub-schemas instead of a fat shared struct.
- **MCP graph discovery + strict-graph-ref interaction**: when `[mcp].strict_graph_ref=true` and `[mcp].discover_repo_graph=true`, MCP calls without `graph_ref` will resolve to the discovered repo graph silently. When `strict_graph_ref=true` and `discover_repo_graph=false`, the same calls error out. Three-way interaction (default_graph + discover + strict) is non-obvious.
