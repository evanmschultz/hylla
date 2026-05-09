# RESEARCH_HYLLA_INVENTORY_CLI — per-flag CLI surface

Sub-file of `RESEARCH_HYLLA_INVENTORY.md` (droplet 2.1, drop DROP_2_HYLLA_SPEC). Every flag for every subcommand, including env-var overrides and default values.

Source files:
- `internal/cli/commands.go` — Cobra wiring + flag registration funcs.
- `internal/cli/args.go` — `ParseGlobalArgs` (root persistent flags, parsed manually before Cobra).
- `internal/cli/inspect.go`, `update.go`, `update_policy.go`, `mcp.go`, `llm_config.go`, `history.go`, `dgraph_command.go` — per-command flag binding + handler logic.
- `internal/cli/config.go` — env-var overrides for config fields.

---

## Root persistent flags (apply to every subcommand)

`registerGlobalFlags(root)` (`internal/cli/commands.go:220`). Parsed manually by `cli.ParseGlobalArgs` (`internal/cli/args.go:97`) so help-only invocations skip service init. Both `--flag value` and `--flag=value` forms accepted.

| Flag | Type | Default | Env override | Notes |
|---|---|---|---|---|
| `--config <path>` | string | `""` | `HYLLA_CONFIG` | Path to TOML config file. When unset, falls back to stable home (`$HYLLA_CONFIG_HOME/config.toml`) then parent-walks for `.hylla/config.toml`. Absolute paths must exist; relative paths search parents. |
| `--log-file <path>` | string | runtime default under `<config-dir>/logs/hylla.log` | `HYLLA_LOG_FILE` | Append-mode log file. |
| `--log-level <level>` | enum string | _config-derived; defaults to empty (= effective `info`)_ | `HYLLA_LOG_LEVEL` | One of `debug`, `info`, `warn`, `warning`, `error`. Unknown level returns error. |
| `--dgraph-addr <addr>` | string | from `[dgraph].addr` (default `localhost:9080`) | `HYLLA_DGRAPH_ADDR` | gRPC address override. |
| `--tmp-dir <path>` | string | `[ingest].temp_dir` from config | _none direct (the `temp_dir` config field is loaded via TOML)_ | Override base directory for temporary ingest clones. |
| `--mcp-discover-repo-graph <bool>` | bool-string | `[mcp].discover_repo_graph` (default `true`) | _none direct_ | Accepts `true|false|1|0|yes|no|y|n|on|off` (case-insensitive). |
| `--mcp-discover-local-graphs <bool>` | bool-string | `[mcp].discover_local_graphs` (default `false`) | _none direct_ | Same value parser as above. |
| `--mcp-local-graph-path <path>` | string array (repeatable) | `[]` | _none direct_ | Each occurrence appends to `MCP.LocalGraphPaths`. |

Quirks:
- Argument terminator `--` is honored; everything after is forwarded to the subcommand without further global parsing.
- Pre-Cobra parsing means typos like `--unknown-flag` flow through unchanged into Cobra's parser, which then triggers the "unknown flag:" usage hint via `hyllaErrorHandler` (`internal/cli/errors.go:37`).
- `HYLLA_SCHEMA_PATH` is the only env-only override that has **no** matching CLI flag — it is read in `cmd/hylla/main.go schemaPathFromEnv`.

---

## `hylla inspect`

Flag binder: `registerInspectFlags` (`internal/cli/commands.go:232`). Handler: `Runner.runInspect` (`internal/cli/inspect.go`). `DisableFlagParsing: true` — the handler parses flags itself.

| Flag | Type | Default | Notes |
|---|---|---|---|
| `--source-dir <path>` | string | cwd | Local source root. |
| `--source-url <url>` | string | `""` | GitHub source URL (`https://github.com/org/repo.git` or `github.com/org/repo`). Mutually exclusive with `--source-dir` for clone-then-ingest mode. |
| `--artifact-id <id>` | string | derived | Override the canonical artifact id when source detection isn't sufficient. |
| `--branch <name>` | string | git-detected | Override the branch recorded in metadata. |
| `--commit <hash>` | string | git-detected | Override the recorded commit hash. |
| `--ref <git ref>` | string | `""` | Checkout this git ref (tag/branch/commit) before parsing. |
| `--version <semver>` | string | `""` | Override recorded semver tag. |
| `--run-id <id>` | string | `inspect-<timestamp>` | Override ingest run identifier. |
| `--enrichment-mode <mode>` | enum string | `[ingest].enrichment_mode` (default `embeddings_only`) | `structural_only` / `embeddings_only` / `full_enrichment`. |
| `--interactive <bool>` | bool | `true` | Prompt for version selection when missing (GitHub URL only). |
| `--graph <key>` | string | `[mcp].default_graph` (default `local`) | Graph registry key (must exist under `[graphs.*]`). |
| `--dgraph-addr <addr>` | string | `--dgraph-addr` global / config | Per-command override; takes precedence over global. |
| `--dgraph-start <bool>` | bool | `false` | Start a Dgraph Docker container before ingest. |
| `--dgraph-name <name>` | string | `local` (the legacy unnamed default) | Container name override. |
| `--dgraph-grpc-port <int>` | int | `0` (use config default) | gRPC host port override. |
| `--dgraph-http-port <int>` | int | `0` | HTTP host port override. |
| `--dgraph-image <ref>` | string | `dgraph/standalone:v25.x` (current pinned) | Docker image override. |
| `--dgraph-volume <name>` | string | derived | Docker volume name override. |
| `--summary-provider <ref>` | string | `[enrichment].provider_ref` | Override summary provider registry key. |
| `--summary-model <model>` | string | `[enrichment].model` | Override summary model. |
| `--embedding-model <model>` | string | `[embedding].model` | Override embedding model. |

Capability: `ingest`. Scope-binding: `graph-scoped` (target graph) + `artifact-scoped` (the artifact being ingested) + `filesystem-scoped` (source path).

---

## `hylla update`

Flag binder: `registerUpdateFlags` (`internal/cli/commands.go:257`). Handler: `Runner.runUpdate` (`internal/cli/update.go`). `DisableFlagParsing: true`.

| Flag | Type | Default | Notes |
|---|---|---|---|
| `--all` | bool | `false` | Update every ingested lineage in the selected graph. |
| `--artifact-ref <ref>` | string | `""` | Update one artifact lineage; format `artifact_id[@branch]`. |
| `--branch <name>` | string | parsed from `--artifact-ref` | Override branch when `--artifact-ref` omits it. |
| `--source-dir <path>` | string | `""` | Compare a local checkout against the tracked remote target before updating. |
| `--source-choice <kind>` | enum | `""` | One of `auto` / `remote` / `local`. Required when `--source-dir` is set and local vs remote diverged. |
| `--dry-run` | bool | `false` | Preview update actions without executing them. |
| `--mode <mode>` | enum | `""` | Filter by `stable_release` / `floating_branch` / `pinned`. |
| `--graph <key>` | string | default | Graph registry key. |
| `--dgraph-addr <addr>` | string | global/config | Override. |
| `--only-outdated` | bool | `false` | Hide rows that don't require new work. |

Capability: `ingest` (re-runs the inspect pipeline for updated targets) or `read` when `--dry-run`.

---

## `hylla update-policy show`

Flag binder: `registerUpdatePolicyShowFlags` (`internal/cli/commands.go:271`). Handler: `Runner.runUpdatePolicyShow`.

| Flag | Type | Default | Notes |
|---|---|---|---|
| `--artifact-ref <ref>` | string | required | `artifact_id[@branch]`. |
| `--branch <name>` | string | parsed from ref | Override branch. |
| `--graph <key>` | string | default | Graph registry key. |
| `--dgraph-addr <addr>` | string | global/config | Override. |

Capability: `read`.

## `hylla update-policy set`

Flag binder: `registerUpdatePolicySetFlags` (`internal/cli/commands.go:279`). Handler: `Runner.runUpdatePolicySet`.

| Flag | Type | Default | Notes |
|---|---|---|---|
| `--artifact-ref <ref>` | string | required | `artifact_id[@branch]`. |
| `--branch <name>` | string | parsed from ref | Override branch. |
| `--mode <mode>` | enum | required | `stable_release` / `floating_branch` / `pinned`. |
| `--selector-kind <kind>` | enum | required for `stable_release` | `release` / `version_tag` / `prerelease_tag` / `branch_head` / `commit`. |
| `--selector-value <value>` | string | required for explicit selectors | Selector payload (e.g. tag name `v0.4.4`). |
| `--tracked-branch <name>` | string | `""` | For `floating_branch` mode. |
| `--allow-prerelease <bool>` | bool-string | `""` | `true` / `false` when prerelease tracking is allowed. |
| `--graph <key>` | string | default | Graph registry key. |
| `--dgraph-addr <addr>` | string | global/config | Override. |

Capability: `mutation` (writes `update_policy` JSON blob to artifact metadata).

---

## `hylla mcp`

Flag binder: `registerMCPFlags` (`internal/cli/commands.go:292`). Handler: `Runner.runMCP` (`internal/cli/mcp.go`). `DisableFlagParsing: true`.

| Flag | Type | Default | Notes |
|---|---|---|---|
| `--transport <kind>` | enum | `streamablehttp` | The schema/help text pins one transport — `streamablehttp` — explicitly. **HTTP MCP is the only current transport**; this is the surface targeted by the SPEC's "no HTTP MCP" rebuild invariant. |
| `--listen <addr>` | string | `:7389` (`defaultMCPListenAddr` in `mcp.go`) | Streamable HTTP listen address. |
| `--endpoint <path>` | string | `/mcp` | HTTP endpoint path. |
| `--default-graph <key>` | string | `[mcp].default_graph` (default `local`) | Default graph registry key override for MCP-served graphs. |
| `--graph <key>` | string array (repeatable) | `[]` | Graph registry key(s) to serve; each must exist under `[graphs.*]`. |
| `--dgraph-start <bool>` | bool | `false` | Start Dgraph Docker containers for graphs before serving. |
| `--dgraph-name <name>` | string | `""` | Container name override (single graph). |
| `--dgraph-grpc-port <int>` | int | `0` | gRPC host port override. |
| `--dgraph-http-port <int>` | int | `0` | HTTP host port override. |
| `--dgraph-image <ref>` | string | pinned default | Docker image override. |
| `--dgraph-volume <name>` | string | `""` | Docker volume name override. |

Capability: launches a long-running server. Per-MCP-call capability classification is per-tool (see `(b) MCP tools` in the parent file). Scope-binding: process-scoped at startup; per-call graph-scoped + artifact-scoped.

Quirks:
- `--default-graph` and `--graph` are **separate**: `--graph` selects which graphs to serve (multi-graph fanout); `--default-graph` selects which one is implicit when an MCP call omits `graph_ref`.
- The `--transport` enum has only one value today — the flag is shipped as if multi-transport is supported but the implementation gates on `streamablehttp` only. The rebuild's "stdio only" invariant collapses this surface.

---

## `hylla llm-config`

No flags beyond globals. Handler: `Runner.runLLMConfig` (`internal/cli/llm_config.go`).

Output: laslig-rendered table of resolved provider/model selections for `enrichment`, `embedding`, `chat`, plus structured-model snapshot info (loaded-at, source kind ∈ `embedded`/`cache`/`remote`).

Capability: `read`. Scope-binding: process-scoped (config inspection only).

---

## `hylla history *`

Subcommands: `artifacts`, `artifact`, `runs`, `run`. Defined in `internal/cli/history.go` (handler `Runner.runHistory…` family). All `read`.

### `hylla history artifacts`

| Flag | Default | Notes |
|---|---|---|
| `--graph <key>` | default | Graph registry key. |
| `--dgraph-addr <addr>` | global/config | Override. |
| `--limit <int>` | `50` (`defaultHistoryArtifactLimit`) | Cap the artifact-list rows. |

### `hylla history artifact`

| Flag | Default | Notes |
|---|---|---|
| `--artifact-ref <ref>` | required | `artifact_id[@branch]`. |
| `--branch <name>` | parsed from ref | Override. |
| `--graph <key>` | default | Graph registry key. |
| `--dgraph-addr <addr>` | global/config | Override. |

### `hylla history runs`

| Flag | Default | Notes |
|---|---|---|
| `--artifact-ref <ref>` | optional | Filter by artifact. |
| `--branch <name>` | from ref | Override. |
| `--graph <key>` | default | Graph registry key. |
| `--dgraph-addr <addr>` | global/config | Override. |
| `--limit <int>` | `50` (`defaultHistoryRunLimit`); max `200` (`maxHistoryRunLimit`) | Cap. |

### `hylla history run`

| Flag | Default | Notes |
|---|---|---|
| `--run-id <id>` | required | Run identifier from the durable `llm.Call` ledger. |
| `--artifact-ref <ref>` | optional | Scope. |
| `--branch <name>` | from ref | Override. |
| `--graph <key>` | default | Graph registry key. |
| `--dgraph-addr <addr>` | global/config | Override. |

---

## `hylla dgraph *` family

Defined in `internal/cli/dgraph_command.go`. The CLI surface registers exactly **5** subcommands via `cmd.AddCommand(listCmd, startCmd, stopCmd, destroyCmd, logsCmd)` (`dgraph_command.go:153`): `list`, `start`, `stop`, `destroy`, `logs`. The mage `dgraph:*` namespace separately exposes `reset`, `clean`, and `help` targets — those are mage-only and have no peer subcommand on the `hylla` binary today (see family (g) of the parent file).

### `hylla dgraph list`

No flags beyond globals. `read`. (`dgraph_command.go:72`)

### `hylla dgraph start`

(`dgraph_command.go:87`)

| Flag | Default | Notes |
|---|---|---|
| `--name <name>` | required | Instance name; must match `^[a-z0-9][a-z0-9._-]*$`. |
| `--image <ref>` | `""` (handler defers to upstream pinned image) | Docker image override. |
| `--volume <name>` | derived | Volume name override. |
| `--grpc-port <int>` | `0` | Host port mapped to container port 9080. Required (alongside `--http-port`) when creating a new named instance other than `local`. |
| `--http-port <int>` | `0` | Host port mapped to container port 8080. Same pairing rule as `--grpc-port`. |

Capability: `mutation` (Docker container; not graph data).

Quirk: parser enforces "ports must be provided together" — passing only one of `--grpc-port` / `--http-port` errors. The legacy unnamed instance `local` is the only name allowed to bypass the new-instance port-required rule.

### `hylla dgraph stop`

(`dgraph_command.go:105`)

| Flag | Default | Notes |
|---|---|---|
| `--name <name>` | required | Instance name. |

Capability: `mutation` (removes container, preserves volume).

### `hylla dgraph destroy`

(`dgraph_command.go:121`)

| Flag | Default | Notes |
|---|---|---|
| `--name <name>` | required | Instance name. |

Capability: `mutation` (removes container + volume).

### `hylla dgraph logs`

(`dgraph_command.go:137`)

| Flag | Default | Notes |
|---|---|---|
| `--name <name>` | required | Instance name. |

Capability: `read` (streams `docker logs -f`; does not kill the container).

---

## `hylla interactive` (hidden)

No flags. Implicit default when `hylla` is invoked with no args. Launches the Bubble Tea TUI menu (`internal/cli/menu.go`).

Capability: `read` + delegates per selection. Scope-binding: process-scoped.

---

## `hylla help` / `hylla h`

Aliases registered in `registerHelpCommand` (`internal/cli/commands.go:57`). Accept arbitrary subcommand-path args. Output is Cobra's standard help via the help command's `RunE`.

`NormalizeHelpArgs` (`internal/cli/args.go:27`) additionally rewrites:
- Leading `help` / `h` → canonical `help` form (preserved).
- Any `--help` / `-h` flag mid-arglist → re-routes to `help <command-path>`.
- Trailing `help` / `h` token (e.g. `hylla mcp help`) → re-routes to `help mcp`.

Capability: `read`.
