# Hylla Docs Notes (Seed)

This file captures short explanations we can later fold into the README and docs.

## Worktree quick start

Worktrees are recommended for parallel branch work. Team-supported patterns and
full commands are documented in `docs/WORKTREES.md`.

Current local model:

- the bare root is orchestration-only
- the integration checkout is the visible direct child `main/`
- new branch or lane checkouts should also be visible direct children such as
  `<bare>/<lane>`
- hidden `.tmp/` or `.worktrees/` checkout layouts are legacy-only and should
  not be the default going forward

Examples from the bare root:

```
git worktree add feature-x -b feature-x main
cd feature-x
mage checkPkg ./internal/cli
```

## Why there are no graph store Dockerfiles (yet)

We run graph store using official Docker images. For development and tests, the project
pulls a published `graphstore/standalone` image and runs it as a container. Because we
are not customizing the image, a local Dockerfile is unnecessary.

If we later need a custom build (extra tooling, offline builds, or pinned internal
images), we can add Dockerfiles and/or compose files then.

## How graph store runs in tests (Embedded-storage)

Integration tests use Embedded-storage to start a graph store container on demand:

- The test asks Docker to run a graph store image.
- Embedded-storage exposes the needed ports and waits for readiness.
- The test then connects to the mapped host port.

This means the graph store container only exists during the test run.

## Verifying graph store is running

Hylla can start graph store automatically for several common local flows:

```
mage dev
mage graphstore:clean
mage graphstore:list
mage build
./hylla
./hylla graphstore list
./hylla graphstore start --name fantasy --grpc-port 9180 --http-port 8180
hylla inspect --graphstore-start --source-dir .test-fixtures/hylla-fixture-go --enrichment-mode structural_only
hylla mcp --transport streamablehttp --listen :7389 --endpoint /mcp --graphstore-start
```

Manual checks are also fine:

```
docker ps | grep hylla-graphstore
curl -sf http://localhost:8080/health
```

## Managed local graph store instances

The product CLI is now the primary operator surface for named local graph store instances:

```bash
./hylla graphstore list
./hylla graphstore start --name local
./hylla graphstore start --name fantasy --grpc-port 9180 --http-port 8180
./hylla graphstore logs --name fantasy
./hylla graphstore stop --name fantasy
./hylla graphstore destroy --name fantasy
```

Behavior notes:

- all managed instances run under the same local Docker daemon; the instance name selects which container + volume pair Hylla should manage
- the legacy default local instance is `local`, which is what `mage dev` uses
- `local` keeps the legacy Docker names:
  - container: `hylla-graphstore`
  - volume: `hylla-graphstore-data`
- named instances use suffixed Docker resources:
  - container: `hylla-graphstore-<name>`
  - volume: `hylla-graphstore-data-<name>`
- `./hylla graphstore stop --name <name>` stops and removes the container but preserves the volume
- `./hylla graphstore destroy --name <name>` removes the container and volume without recreating the instance
- `./hylla graphstore list` shows all managed local instances, including stopped ones
- `./hylla graphstore start --name <name>` starts an existing instance or creates a new one
- when creating a new non-`local` instance, pass both `--grpc-port` and `--http-port` explicitly so the published ports are unambiguous

Mage keeps only checkout-local contributor convenience around that model:

```bash
mage graphstore:help
mage graphstore:list
mage graphstore:clean
```

- `mage graphstore:clean` removes the checkout-local `local` container and volume without recreating them
- use the product CLI, not Mage, for named-instance lifecycle operations such as `start`, `stop`, `destroy`, and `logs`

## Interactive TUI: graph store + MCP + Chat

Running `hylla` without subcommands launches the Bubble Tea + Huh interactive
menu. It can:

- Start graph store Docker containers (custom name/image/ports/volume).
- Run MCP servers (custom listen/endpoint).
- Show running graph store containers, MCP servers, and ingest runs.
- View MCP logs, view ingest logs, or stop MCP servers.
- Chat with a graph or the embedded Getting Started guide.
- Manage API keys in `.hylla/.env`.
- View the embedded README offline.

`Inspect` in the UI/CLI means ingest:
- It scans a repo snapshot and writes/refreshes graph data in the selected graph store graph.
- In commands, `hylla inspect ...` is the ingest entrypoint.

Notes:

- The TUI stops any MCP servers it started when you exit, but it **does not**
  stop or remove Docker containers.
- To connect ingest/MCP to a non-default graph store port, select “Custom address”
  in the menu or pass `--graphstore-addr` on the CLI.
- MCP graph selection only includes **running** graph store-backed graphs. Remote
  graph backends are not yet exposed in the TUI.
- Start new graph store containers from the main menu before launching ingest or MCP.
- If graph store is unavailable, the TUI shows an error modal and prompts you to
  return to the main menu to start graph store.
- If a port is already in use, Hylla shows an error modal and asks you to pick
  a different port.
- MCP logs are viewable in a scrollable screen; press `s` there to stop a
  running MCP server.
- The TUI auto-attaches reachable MCP servers already running from other local
  Hylla processes (`hylla mcp`) and shows them in the runtime process list.
- Attached external MCP instances are read-only from the TUI (stop from the
  owning process), and their log pane is bootstrapped from the configured
  Hylla log file.
- The TUI process pane is intentionally scoped to actionable runtime rows only;
  raw workspace/application logs belong in log files, not in the pane.
- LLM overrides in the TUI use the current runtime structured-model allowlist
  snapshot, which prefers the refreshed metadata cache and falls back to the
  embedded `resources/llm/structured_models.json` copy, plus a Custom option.

### Workspace process logs filter UX

In workspace process logs mode:

- The log viewport is scoped to the currently selected process (for example
  `mcp-01`), not the full global runtime log stream.
- `/` focuses the text filter input.
- `ctrl+o` opens the log-level filter modal.
- Log-level filters default to all levels enabled (`info`, `warn`, `error`,
  `debug`, `fatal`, and `other`).
- In the log-level modal:
  - `space` toggles the selected row,
  - `enter` applies staged changes,
  - `esc` cancels staged changes.
- `ctrl+y` copies only the currently visible filtered lines, and strips ANSI
  color/style escape sequences from clipboard text.

Known compact-view follow-up:

- Enrichment progress lines and enrichment completion lines do not yet share a
  fully uniform compact layout.
- The runtime event order is correct; the inconsistency is only in compact TUI
  presentation.
- Progress lines currently front-load counts like `4/250`, while completion
  lines front-load identity/message text.
- This is tracked as a low-priority readability refinement for future TUI work,
  especially for single-process log views where the mixed layouts are easier to
  notice.

The footer intentionally keeps hints concise. A fuller context-aware `?` shortcut
reference is planned so users can discover focused commands without crowding the
bottom status line.

Docker cleanup (manual when you intentionally go around Mage):

- Stop a container: `docker stop <container>`
- Remove a container + data: `docker rm <container>` and
  `docker volume rm <volume>`
- List running containers: `docker ps -a | grep hylla-graphstore`

Removing a graph store container + volume is how you delete a graph’s stored data.
Hylla does not delete graphs automatically.

## Fixture strategy: source repo vs artifact roots

The Go fixture set now includes one canonical multi-module source repo:

- `hylla-fixture-go-2` contains three Go modules:
  - root,
  - `codec`,
  - `x/clock`
- `hylla-fixture-go` imports packages from all three to exercise cross-repo,
  multi-artifact behavior.

The important testing rule is:

- validate every artifact root directly,
- do not assume one repo root invocation is enough when the language supports
  multiple package/module roots inside one source repo.

Future fixture repos for other languages should mirror that language's package
model instead of copying Go's literally:

- Python: repo vs distribution/package roots
- JS/TS: monorepo/workspace packages
- Rust: workspace crates

## Local runtime files (.hylla + temp clones)

## Stable vs dev runtime split

The intended operator model is:

```bash
mage install
hylla
```

- `mage install` is the temporary stable install/update path while Hylla still needs a `replace charm.land/fantasy => github.com/evanmschultz/fantasy ...` fork override in `go.mod`
- `mage install` builds the current checkout and copies `hylla` into the active Go bin directory (`GOBIN`, otherwise the first `GOPATH/bin`, otherwise `~/go/bin`)
- versioned `go install github.com/evanmschultz/hylla/cmd/hylla@<tag>` is still the intended long-term public install path once the temporary Fantasy fork override is gone
- prerelease tags such as `v0.1.0-alpha.1` remain the intended dogfood release shape once versioned `go install` is unblocked
- the installed stable binary seeds `~/.hylla/config.toml` from the tracked example template on first run when no explicit config override is set
- the installed stable binary uses `~/.hylla/config.toml` by default and prefers it over nearby checkout-local config
- stable runtime files live under `~/.hylla/`:
  - config
  - `.env`
  - logs
  - metadata cache
  - runtime registries

The intended checkout-local dev model is:

```bash
cd /path/to/hylla/main
mage dev
```

- `mage dev` is the canonical dev entrypoint
- checkout-local dev uses the checkout's `.hylla/config.toml`
- dev runtime files stay under the checkout-local `.hylla/`
- `mage dev` keeps the existing checkout-local config settings, injects a separate dev graph store address at launch, and changes the default MCP listen address so dev can coexist with the stable dogfood runtime
- `mage dev` starts a separate named graph store instance on `localhost:9180` / `localhost:8180` by default, instead of sharing the stable `localhost:9080` instance

Codex/MCP ownership rule:

- checkout/product code should not publish `hylla-dev` into a global Codex config
- `hylla` remains the stable alias
- `hylla-dev` belongs only in the bare-repo PWD `.codex/config.toml` used for local orchestration agents

Hylla stores runtime files under the user home by default:

- `~/.hylla/.env` holds API keys and is loaded on startup if the same key is not
  already present in your shell environment.
- `~/.hylla/config.toml` is auto-created from the tracked example template on first stable run when missing.
- `~/.hylla/runtime/mcp_instances.json` stores MCP runtime endpoint state used
  for local process discovery/attachment. Entries are running-only; stale or
  stopped instances are pruned automatically.
- Override the base directory with `HYLLA_HOME=/path/to/dir`.

Temporary GitHub clones (for ingest) are stored under the OS user cache dir:

- macOS: `~/Library/Caches/hylla/ingest/<run_id>`
- Linux: `~/.cache/hylla/ingest/<run_id>`

You can override the temp base directory with:

- `ingest.temp_dir` in `.hylla/config.toml`
- `--tmp-dir` on the CLI

## Runtime logging to file (CLI + TUI)

Hylla can stream logs to stderr and append them to a file at the same time.

Configuration options (highest to lowest precedence):

- `--log-file /path/to/hylla.log`
- `HYLLA_LOG_FILE=/path/to/hylla.log`
- `[cli].log_file` in `.hylla/config.toml`

Default when unset:

- Running from a Hylla source clone: `<repo>/.hylla/logs/hylla.log`
- Running as an installed app: `<OS user config dir>/hylla/logs/hylla.log`
  - macOS example: `~/Library/Application Support/hylla/logs/hylla.log`
  - Linux example: `~/.config/hylla/logs/hylla.log`
  - Windows example: `%AppData%\\hylla\\logs\\hylla.log`

Related log level controls:

- `--log-level debug|info|warn|error`
- `HYLLA_LOG_LEVEL=...`
- `[cli].log_level` in `.hylla/config.toml`

Examples:

```
./hylla --log-level debug
./hylla mcp --listen :7389 --log-level debug
./hylla inspect --source-dir . --enrichment-mode full_enrichment --log-level debug
```

Chat debug logs now include:

- Graph context search start/finish with per-graph hit counts.
- Completion request metadata (`provider_ref`, `model`, prompt length).
- Completion response metadata (length + truncated preview).
- TUI render events (viewport render count and streamed response completion).

This makes it easier to tell whether:

- The LLM responded.
- The response was empty.
- The chat viewport actually rendered the assistant output.

## History and cost inspection

Hylla now has a non-TUI history surface for artifact metadata and durable LLM run history:

```bash
./hylla history artifacts
./hylla history artifact --artifact-ref github.com/evanmschultz/hylla@main
./hylla history runs --artifact-ref github.com/evanmschultz/hylla@main
./hylla history run --run-id inspect-update-123 --artifact-ref github.com/evanmschultz/hylla@main
```

These commands are intended for durable operator inspection:

- list stored artifact lineages and their latest run / lineage cost rollups
- inspect one artifact metadata row directly
- list historical runs from the durable `llm.Call` ledger
- inspect one historical run, including per-call provider/model/token/cost detail

Rendering expectations:

- non-TUI history output should stay on the `laslig` path
- final `inspect` / `update` success output should include the completed run metadata and latest-run cost summary
- matching cost metadata should also remain visible in graph explorer artifact details and in MCP metadata helpers

## Source-aware update planning

`hylla update` can now compare a matching local checkout against the tracked
remote target for one existing lineage before it applies work.

Examples:

```bash
./hylla update --artifact-ref github.com/evanmschultz/fantasy@feature-embeddings --dry-run
./hylla update --artifact-ref github.com/evanmschultz/fantasy@feature-embeddings --source-dir /Users/evanschultz/Documents/Code/third_party/fantasy --dry-run
./hylla update --artifact-ref github.com/evanmschultz/fantasy@feature-embeddings --source-dir /Users/evanschultz/Documents/Code/third_party/fantasy --source-choice local
./hylla update --artifact-ref github.com/evanmschultz/fantasy@feature-embeddings --source-dir /Users/evanschultz/Documents/Code/third_party/fantasy --source-choice remote
```

Behavior notes:

- `--source-dir` is only valid for one lineage at a time; use `--artifact-ref`
  and optionally `--branch`
- Hylla compares:
  - the stored lineage source identity
  - the tracked remote target commit
  - and the supplied local checkout HEAD
- when the supplied local checkout is ahead of the tracked remote target,
  Hylla requires an explicit choice instead of silently preferring one side
- `--source-choice auto` is the default when `--source-dir` is present
- `--source-choice local` forces the update to use the supplied local checkout
  HEAD
- `--source-choice remote` keeps the update on the tracked remote target even
  when the local checkout is ahead
- the TUI update picker mirrors the same model through the `s` source shortcut
  when a highlighted row needs a local-vs-remote decision

## VHS screenshot coverage for TUI

Use VHS to record repeatable TUI screenshots for menu/chat path debugging.

Run:

```
mage ui:vhs
```

To override the artifact directory or scenario pattern:

```
HYLLA_TUI_VHS_ARTIFACT_DIR=.tmp/vhs-artifacts \
HYLLA_TUI_VHS_RUN=TestTUIVHS_MenuCoverage \
mage ui:vhs
```

Notes:

- Requires `vhs` installed and available on `PATH`.
- The test writes screenshots into scenario-specific artifact directories and verifies expected images exist.
- Tape templates are tracked in `internal/cli/tui/testdata/vhs/`.
- Full contributor runbook: `docs/CONTRIBUTOR_TUI_VHS.md`.

## When to add Dockerfiles

Consider adding Dockerfiles if:

- We need custom graph store builds or sidecar tooling.
- CI requires fully offline builds with no registry access.
- We want to pin image digests in-house for reproducibility.

## Test behavior note

graph store integration tests will skip when Docker is unavailable. If Docker is
running, those tests will start a container and exercise schema install and
version-interval queries.

## Prompt sizing and model context windows

Hylla enforces prompt-size guardrails during enrichment:

- Structured summary models are allowlisted by the current runtime metadata snapshot, with `resources/llm/structured_models.json` as the embedded fallback, and each entry carries a per-model context window.
- Prompt tokens are counted with tiktoken and capped at 70% of the context window.
- If over budget, stdlib docstrings are dropped first, then third-party docstrings (dependency names remain).
- If still too large, enrichment stops and writes a failure artifact to `.hylla/logs/llm-failures/summary_failure_run_*.json`.

## Tooling requirements (Go structural ingest)

Hylla's Go ingest relies on two external components:

- `gopls` is required on the system PATH. Install with `go install golang.org/x/tools/gopls@latest`
  and ensure `GOBIN` (or `$GOPATH/bin`) is on PATH.
- `git` is required on the system PATH for local ingest and version metadata (tags, describe, status).
  Install by system:

macOS (Homebrew):

```
brew install git
```

Ubuntu/Debian:

```
sudo apt-get update
sudo apt-get install git
```

Fedora:

```
sudo dnf install git
```

Arch:

```
sudo pacman -S git
```

Windows (winget):

```
winget install --id Git.Git -e --source winget
```
- `golangci-lint` **v2** is required to match CI. Install with:
  `curl -sSfL https://golangci-lint.run/install.sh | sh -s -- -b "$(go env GOPATH)/bin" v2.8.0`
  and ensure `GOBIN` (or `$GOPATH/bin`) is on PATH. Older v1 installs will
  fail because `.golangci.yml` uses the v2 config format.
- Tree-sitter is used via Go bindings in the Hylla binary (no separate runtime
  binary). When building from source, a C toolchain may be required by the
  bindings; prebuilt releases avoid this.

## Test fixture repos

Hylla fixture repos live in separate GitHub repositories and are cloned into
`.test-fixtures/` (gitignored) by the Mage verification targets for local and
CI tests.

Use the Mage targets to drive fixture-backed verification:

```
mage check
mage checkPkg ./internal/cli
mage integration
```

To run live LLM tests (optional, env-gated):

```
mkdir -p .hylla
cp .hylla/config.example.toml .hylla/config.toml
export OPENAI_API_KEY=... # or whatever api_key_env values your config references
mage integration
```

To commit/push fixture changes without touching this repo, use ordinary `git`
commands inside the cloned fixture checkout, for example:

```
git -C .test-fixtures/hylla-fixture-go add -A
git -C .test-fixtures/hylla-fixture-go commit -m "feat: add rename case"
git -C .test-fixtures/hylla-fixture-go push -u origin HEAD
```

`mage check` also prefetches fixture dependencies using `go list -test ./...`
so LSP/enrichment runs against real third-party imports without requiring extra
manual steps.

## Inspecting a graph in Ratel

Tests write many overlapping snapshots, so use the dedicated inspect flow instead
of preserving test runs.

1) Build a clean inspect graph (includes summaries + embeddings; requires
provider API keys from your config):

```
mage inspect
```

To override the summary provider (uses provider_ref from config by default):

```
HYLLA_SUMMARY_PROVIDER=openrouter mage inspect
```

Under the hood this runs `hylla inspect --source-dir .test-fixtures/hylla-fixture-go --graphstore-start --enrichment-mode full_enrichment`.
The inspect flow uses provider refs from your config; set
`HYLLA_SUMMARY_PROVIDER=<provider_ref>` to override summaries.
If you run the binary outside the repo root, set `HYLLA_SCHEMA_PATH` to the
absolute path of `resources/schema/graphstore_v25.dql`.

If you want structural-only inspection (no summaries/embeddings), run:

```
HYLLA_INSPECT_ENRICHMENT_MODE=structural_only mage inspect
```

#### Inspect advanced flags (CLI + interactive menu)

Advanced flags override config values and inferred defaults. `hylla inspect --help`
includes a brief summary; this section is the detailed reference.

Precedence order:

1. CLI flags (including interactive menu overrides)
2. Config TOML values
3. Inferred defaults (module path from `go.mod`, git branch/commit, timestamped run ID)

Advanced flags:

- `--repo-id` (override module-derived repo ID)
- `--branch` (override branch name recorded in metadata)
- `--commit` (override commit hash recorded in metadata)
- `--ref` (checkout a tag/branch/commit before ingest; GitHub URL only)
- `--version` (override recorded semver tag; GitHub URL only; requires semver tags)
- `--run-id` (override ingest run ID)
- `--interactive=false` (disable version selection prompts for GitHub URLs)
- `--summary-provider` (override summary provider ref)
- `--summary-model` (override summary model)
- `--embedding-model` (override embedding model)

When you choose “No, use config defaults” in the interactive menu’s advanced
prompt, Hylla does **not** add any of the above overrides and falls back to
config values + inferred defaults.

Version-selection behavior:

- If the repo has semver tags/releases, Hylla suggests the latest release/tag
  and records a Go module-style version string for the ingested commit.
- If the repo has **no** semver tags, Hylla requires a commit hash ref for
  GitHub URL ingests. In that case, `module_version` is recorded as `0`, and
  version filters should rely on commit hashes instead of tags.

2) Start Ratel:

```
docker run --rm -p 8000:8000 graphstore/ratel:latest
```

3) Find the graph store HTTP port and connect:

```
docker port hylla-graphstore-test 8080
```

Open `http://localhost:8000`, click the connection (plug) icon, and set the
endpoint to `http://localhost:<port>` from the command above.
Leave ACL credentials empty (we do not enable ACLs in tests).

### Recommended queries

Connected graph view (Graph tab, replace the repo_id if needed):

```
{
  project(func: type(code.Project))
    @filter(eq(repo_id, "github.com/evanmschultz/hylla-fixture-go") AND eq(version_end, 9223372036854775807))
    @recurse(depth: 6, loop: true) {
    uid
    graphstore.type
    repo_id
    id
    block_kind
    code.contains
    code.depends_on @facets
    code.depends_on_package @facets
    code.defines_value_of @facets
  }
}
```

## Structural dogfood notes (2026-02-03)

- `external_docs` stores external docstrings only (stdlib + third-party doc comments).
- MCP queries now default to `version_end == MaxInt64` to avoid historical duplicates.
- `code.defines_value_of` edges are emitted for explicit const/var type annotations (including pointers/generics).

Full JSON dump without embeddings (explicit fields, JSON tab):

```
{
  projects(func: type(code.Project), first: 1000) {
    uid
    graphstore.type
    repo_id
    branch
    repo_ref
    id
    node_domain
    version_start
    version_end
    introduced_version
    introduced_commit
    definition_version_start
    definition_version_end
    definition_commit_start
    definition_commit_end
    latest_commit
    go_version
    content
    docstring
    docstring_accuracy
    docstring_completeness
    important_comments
    important_comment_types
    summary
    summary_context_ids
    build_goos
    build_goarch
    build_tags
    code.contains { uid id }
  }
  packages(func: type(code.Package), first: 5000) {
    uid
    graphstore.type
    repo_id
    branch
    repo_ref
    id
    node_domain
    parent_id
    internal
    is_test
    version_start
    version_end
    introduced_version
    introduced_commit
    definition_version_start
    definition_version_end
    definition_commit_start
    definition_commit_end
    latest_commit
    content
    docstring
    docstring_accuracy
    docstring_completeness
    important_comments
    important_comment_types
    summary
    summary_context_ids
    build_goos
    build_goarch
    build_tags
    code.contains { uid id }
    code.depends_on_package @facets { uid id }
  }
  blocks(func: type(code.Block), first: 20000) {
    uid
    graphstore.type
    repo_id
    branch
    repo_ref
    id
    node_domain
    parent_id
    internal
    external_docs
    is_test
    version_start
    version_end
    introduced_version
    introduced_commit
    definition_version_start
    definition_version_end
    definition_commit_start
    definition_commit_end
    latest_commit
    content
    docstring
    docstring_accuracy
    docstring_completeness
    important_comments
    important_comment_types
    summary
    visibility
    block_kind
    file_path
    scc_id
    scc_size
    level
    receiver_type_id
    import_aliases
    deps_project
    deps_third_party
    deps_stdlib
    deps_third_party_versions
    deps_stdlib_versions
    dependency_relations_project
    dependency_relations_third_party
    dependency_relations_stdlib
    enriched
    enriched_at
    enrichment_model
    enrichment_run_id
    summary_context_ids
    code.contains { uid id }
    code.depends_on @facets { uid id block_kind }
    code.defines_value_of @facets { uid id }
  }
  metadata(func: type(repo.Metadata), first: 1000) {
    uid
    graphstore.type
    repo_id
    branch
    repo_ref
    last_processed_commit
    target_commit
    last_processed_tag
    processed_at
    ingest_version
    schema_rev
    current_snapshot
    snapshot_ledger
    enrichment_models
    embedding_model
  }
  tasks(func: type(ingest.Task), first: 20000) {
    uid
    graphstore.type
    repo_id
    branch
    repo_ref
    node_domain
    target_id
    version_start
    run_id
    task_status
    task_attempts
    task_error
    input_digest
    task_created_at
    task_updated_at
  }
}
```

Why this query is useful:
- **Visual inspection**: load the JSON tab in Ratel to confirm every node, edge, and facet exists as expected.
- **LLM validation**: paste the JSON into an LLM to verify summary correctness, dependency ordering, and docstring evaluation without sending huge embeddings.

How to read the response:
- `projects`, `packages`, `blocks`, `metadata`, and `tasks` are the **actual node sets** returned.
- `extensions.metrics.num_uids` is **counts of predicates** present in the response, not real field values.  
  Example: `"repo_ref": 10` means 10 returned nodes have a `repo_ref` predicate.
- The edges in this dump are:
  - `code.contains`: containment (project → package → block, and struct → methods).
  - `code.depends_on`: per-block dependencies, with facet positions (line/col).
  - `code.depends_on_package`: package-level dependency edges.
- `summary_context_ids` lists the IDs used as context for that summary (children + direct deps).
- `external_docs` contains docstrings for referenced symbols (stdlib/third‑party).
- `docstring_accuracy`/`docstring_completeness` are LLM-provided enums about docstring truthfulness.
- `important_comments` and `important_comment_types` come from LLM extraction (TODO/WARN/DEPRECATED/etc).
- For full field meanings, use ARCHITECTURE.md (Data Model) as the definitive reference.

Edges with facets (JSON tab, explicit edges; use for detailed inspection):

```
{
  projects(func: type(code.Project), first: 1000) {
    uid
    id
    code.contains { uid id }
  }
  packages(func: type(code.Package), first: 5000) {
    uid
    id
    code.contains { uid id }
    code.depends_on_package @facets { uid id }
  }
  blocks(func: type(code.Block), first: 20000) {
    uid
    id
    block_kind
    code.depends_on @facets { uid id block_kind }
    code.defines_value_of @facets { uid id }
  }
}
```

Notes:

- `expand(_all_)` requires a `func: type(...)` root. `has(...)` + `@filter(type(...))` will error.
- `expand(_all_)` does not support facets; use the explicit edge query above for facet inspection.
- Reverse traversal (`~code.contains`) requires `@reverse` in the schema. If you update the schema, rebuild the inspect graph.

Cleanup when you are done:

```
mage inspect and mage check* clean up temporary test state automatically unless
HYLLA_KEEP_TEST_GRAPHSTORE=1 or HYLLA_KEEP_TEST_REPOS=1 is set.
```

If you intentionally retain that state, clean it manually:

```
docker rm -f hylla-graphstore-test
rm -rf .test-fixtures
```

## Enrichment provider note

Embeddings require a provider that supports them. With Fantasy, embeddings are
available for OpenAI and OpenAI-compatible providers (including OpenRouter and
Azure). Anthropic remains summary-only. Use the composite enrichment adapter
when summaries and embeddings come from different providers.

Phase 5B adds a provider registry and provider_ref selection with Fantasy as the
only LLM API. There are no legacy provider fields or SDK fallbacks.

## Structured summary outputs (current)

We require LLM responses to return structured JSON for summaries, including:

- summary text
- docstring accuracy/completeness enums
- important_comments array with indexed type tags

Anthropic structured output is enforced via tool use + JSON schema. If the model
returns invalid JSON, the caller retries up to the configured limit; after
retries are exhausted, it falls back to plain-text summaries and logs warnings
with enough context to diagnose prompt or model issues.

Docstring embeddings are required (not optional). These are stored alongside
summary and content embeddings so retrieval can be docstring-only when needed.

Known follow-up from live local validation on 2026-03-29:

- local Ollama `qwen3-embedding:8b` reproduced provider-side NaN embedding
  failures for some short docstring inputs,
- the failure reproduced outside Hylla on both `/v1/embeddings` and
  `/api/embed`, so it is not merely a Hylla wrapper issue,
- Hylla should add field-level embedding diagnostics and finite-value vector
  validation before we consider that local embedding path fully hardened.

Docstring capture uses tree-sitter for Go (package and decl comments). For other
languages, the parser should capture the language’s doc-comment equivalents
before enabling enrichment.

### Provider registry config (Phase 5B)

This is the intended `.hylla/config.toml` shape once Phase 5B lands (names may adjust
slightly during implementation). provider_ref selects from [providers.<name>].
Provider-specific knobs are configured under providers.<name>.provider_options.
Provider-level knobs are configured directly on providers.<name>, including
organization/project, vertex_project/vertex_location, azure_api_version,
google_backend/google_project/google_location, skip_auth, use_responses_api,
object_mode, base_url, and headers.

```
[providers.openai]
type = "openai"
api_key_env = "OPENAI_API_KEY"
object_mode = "tool"

[providers.openaicompat]
type = "openai-compat"
base_url = "https://api.deepseek.com/v1"
api_key_env = "DEEPSEEK_API_KEY"
headers = { "X-App" = "hylla" }

[enrichment]
provider_ref = "openai"
model = "gpt-4o-mini-2024-07-18"
version = ""
max_tokens = 1024
temperature = 0.0
timeout = "30s"
retry_max = 2
budget_calls = 200

[embedding]
provider_ref = "openai"
model = "text-embedding-3-small"
timeout = "30s"
retry_max = 2
budget_calls = 1000
budget_inputs = 20000

[chat]
provider_ref = "openai"
model = "gpt-4o-mini-2024-07-18"
max_tokens = 8192
```

### Local config files

Use `.hylla/config.toml` for developer-local configs (gitignored). An example
config lives at `.hylla/config.example.toml` in the repo for reference. Each developer
can pick their own provider + models by changing `providers.*` entries and the
`enrichment` / `embedding` / `chat` provider_ref + model values (and `chat.max_tokens`), then setting the
matching `api_key_env` variable in their shell or `.hylla/.env`. Our local config defaults to
the current dogfood provider/model set captured in the tracked example template, so developers should
set the matching API key env vars for whichever providers that config references
(or swap providers to match their available keys). Some OpenAI-compatible providers do not accept a
`dimensions` parameter for embeddings, so omit the `dimensions` field when your
provider rejects it. Hylla defaults to leaving `embedding.dimensions` unset, so
only add it when you know your provider supports dimension overrides.

The tracked example config is also the first-run bootstrap template for stable
home installs, so keep it aligned with the current dogfood defaults you want
new stable installs to inherit.

API keys must **not** be stored in `.hylla/config.toml`. Hylla validates config
files and will error if it detects `api_key` fields in TOML.

### Local env file (.hylla/.env)

Hylla loads `.hylla/.env` on startup and treats it as a local override for
provider keys. The TUI can manage these keys via “Manage API keys (.env)”.

Default path: `~/.hylla/.env` (override with `HYLLA_HOME`).

### Temp ingest clones

Repo URL ingests clone into a temp directory under the OS user cache by default:

- macOS: `~/Library/Caches/hylla/ingest/<run_id>`
- Linux: `$XDG_CACHE_HOME/hylla/ingest/<run_id>` (or `~/.cache/hylla/ingest/<run_id>`)
- Windows: `%LocalAppData%\hylla\ingest\<run_id>`

Override with `ingest.temp_dir` in `.hylla/config.toml` or `--tmp-dir` on the CLI.
Relative override paths resolve against the config file directory. Successful runs
clean up the temp directory; failures leave it for debugging.

### Worktrees (optional)

We recommend Git worktrees for parallel branch work, but they are not required.
The repo remains a normal clone; worktrees are linked checkouts that let you
keep multiple branches active without mixing changes. Codex should be launched
from the main worktree (repo root). When working on a branch, `cd` into that
worktree to edit, test, and commit. See `docs/WORKTREES.md` for details.

### Config precedence

Resolution order:

- `--config` (explicit path)
- `HYLLA_CONFIG` (explicit path)
- `~/.hylla/config.toml`
- nearest `.hylla/config.toml` (cwd → parents)
- defaults

Stable installs now seed and prefer `~/.hylla/config.toml` by default. Checkout-local dev flows should use
`mage dev`, which passes the local `.hylla/config.toml` explicitly.

### Structured output allowlist

Hylla requires structured JSON outputs for summaries. To avoid schema failures
at runtime, summary models must be allowlisted in the current runtime metadata
snapshot, which prefers the refreshed cache and falls back to
`resources/llm/structured_models.json`. The allowlist is intentionally strict;
if a summary model is not listed, Hylla fails fast with a clear error. Use it
only for providers that explicitly guarantee schema-validated structured output
(for example OpenAI response_format json_schema, Gemini structured output, or
Anthropic tool use). OpenAI-compatible JSON mode alone is not sufficient. To
add a model, update the canonical JSON allowlist in the repo and include a
source link showing structured JSON support. `model_id` supports a trailing `*` for prefix matches
(e.g. `openai/gpt-4o*`).

Each allowlisted model also records a `context_window`. Hylla enforces a 70%
prompt budget using that window by dropping stdlib docstrings first, then
third-party docstrings, before failing the run and logging a summary failure
artifact if the prompt is still too large.

### Structured summary failure artifacts

When structured summaries exhaust their retry budget, Hylla writes a JSON
failure artifact containing the prompt, raw response (if any), model metadata,
and schema to `.hylla/logs/llm-failures/`. The directory is created only on
failure, and `.hylla/logs/` is gitignored by default.

Planned: expose an MCP tool for filing **Hylla-repo** GitHub issues when a
user/agent knows a model supports schema-validated structured output but it is
missing from the list (or another Hylla-specific issue needs reporting). Issues
created this way must always append a fixed Hylla footer to mark programmatic
origin (non-configurable for Hylla-repo issues). Cross-repo issue/PR creation
with configurable credit footer is deferred to a later phase.

### Allowlist automation + micro releases (planned)

The structured-output allowlist is embedded into the Hylla binary. To keep
package-manager installs (Brew, etc.) up to date, we plan to:

- run a daily CI job that checks provider model lists
- use Codex to verify structured-output guarantees and update the allowlist
- ship a micro release (patch bump) on every allowlist change

This keeps `brew upgrade hylla` aligned with the latest allowlist.
Details live in `docs/CI_ALLOWLIST_AUTOMATION.md`.

Issue guidance: when a model fails the allowlist check, users should update to
the latest Hylla release first. MCP issue templates should include the
installed version and latest release version for verification.

### OSS launch checklist (planned)

Before making the repo public, complete the checklist in
`docs/OSS_RELEASE_CHECKLIST.md` (branch protections, CODE_OF_CONDUCT,
CONTRIBUTING, SECURITY, templates, CODEOWNERS, release workflow, etc).

### Prompt caching (planned)

When a provider supports prompt caching, Hylla should enable it for **all**
prompt templates (language-specific included). This is an optimization only and
does not change correctness.

Caching must be **configurable per provider** because each provider exposes
different cache controls. Plan to add provider-level config fields for caching
policies (and allow per-request overrides when a provider supports them). Avoid
model-specific caching knobs unless a provider explicitly ties caching behavior
to a model.

Guidelines:

- Put static content (system rules, scoring rubric, examples, tool definitions)
  **first** so cache prefixes are stable across requests.
- Put variable content (code, repo context, user query) at the end.
- Use provider-specific cache controls where required (some providers require
  explicit cache breakpoints).
- Document any minimum token thresholds for caching and avoid tiny prompts that
  cannot cache.
- Log cached token usage when providers expose it.

References:
- OpenAI prompt caching: https://platform.openai.com/docs/guides/prompt-caching
- Anthropic prompt caching: https://docs.anthropic.com/en/docs/build-with-claude/prompt-caching
- Gemini context caching: https://ai.google.dev/gemini-api/docs/caching
- OpenRouter prompt caching: https://openrouter.ai/docs/features/prompt-caching

### Prompt template examples (planned)

All prompt templates must include **examples** that demonstrate:

- High / medium / low docstring accuracy + completeness.
- Clear, ambiguous, and misleading summaries.
- Typical important-comment extraction (TODO/WARN/DEPRECATED).

Each language template should include language-specific examples with expected
scores and confidence values so LLM outputs are consistent across languages.

### Hylla-repo issue template (planned)

Required fields:
- issue_type, summary, expected_vs_actual
- repo_ref, commit_sha, graph_ref
- hylla_version, os/arch
- provider_ref + model
- error_snippet (redacted)
- evidence link (for allowlist requests)

Fixed footer (always appended):
`Created via Hylla MCP | hylla_version=<v> | request_id=<id>`

## Live LLM tests

By default, live LLM tests are opt-in and will not run even if API keys are set.
Use `mage integration` to run the live provider + MCP suite.
Do not run `mage check` and `mage integration` at the same time; both spin up
Docker containers and gopls processes and can interfere with each other.

For faster iteration on a single package, use:

```
mage checkPkg ./internal/cli
```

Live tests require API keys referenced by the providers in your config (for
example `OPENAI_API_KEY` or `TOGETHERAI_API_KEY`).
Live tests read provider_ref + model settings from `HYLLA_CONFIG` (if set) or
`.hylla/config.toml` in the repo root.

The `HYLLA_LLM_LIVE=1` flag gates the live adapter tests to avoid surprise API
usage during normal test runs.
Default test models come from your config unless overridden by:
- `HYLLA_SUMMARY_PROVIDER_REF`
- `HYLLA_EMBEDDING_PROVIDER_REF`
- `HYLLA_SUMMARY_MODEL`
- `HYLLA_EMBEDDING_MODEL`

### Planned CI LLM config

GitHub Actions now uses a generated CI config with hosted-runner-safe provider
settings and triggers live jobs only when relevant provider/enrichment/MCP files
changed. Workflows should set `HYLLA_CONFIG` to that CI-specific file and
source API keys from GitHub Secrets only.

Example local invocation:

```
export OPENAI_API_KEY=...
mage integration
```

`mage integration` prints the resolved summary/embedding provider + model before
running tests, so contributors can confirm which configuration is live.

## Distribution (planned)

We plan to ship signed release binaries and package them for common managers:
Homebrew (macOS/Linux), Scoop/winget (Windows), and apt/yum (Linux). The current
direction is a **single `hylla` binary** with an MCP subcommand (for version
alignment), plus an optional `hylla-mcp` shim/alias in packages for users who
only want MCP. If we decide to publish separate binaries, they will share the
same release version and config precedence.

## MCP dogfooding (Phase 6 planning)

Hylla dogfooding is MCP-first. The MCP server is the primary interface for
agents and editor clients, and all other post-MCP work (module split,
telemetry/observability, docs/papers ingestion) waits until MCP is complete.

### MCP CLI entrypoint

Run MCP locally via the single binary:

```
hylla mcp --transport streamablehttp --listen :7389 --endpoint /mcp
```

The default local MCP listen port is `:7389` (mnemonic: approximately `e^2 * 1000`).

HTTP is the only supported transport for local + remote parity.

For local development, build the binary from the tracked checkout and then run
the MCP server directly:

```
mage build
./hylla mcp --transport streamablehttp --listen :7389 --endpoint /mcp
```

If you want Ratel alongside that flow, start it separately and point it at the
same graph store HTTP endpoint on `:8080`.

### Codex local MCP config (optional)

If you want Codex to run Hylla MCP locally for this repo, create a project-
scoped config file (ignored by git) and point it at the local binary.

```
mage build
mkdir -p .codex
cat <<'EOF' > .codex/config.toml
[mcp_servers.hylla]
url = "http://localhost:7389/mcp"
EOF
```

Notes:

- `.codex/config.toml` is intentionally gitignored (local-only).
- Start the MCP server in a separate terminal: `hylla mcp --transport streamablehttp --listen :7389 --endpoint /mcp`.
- The MCP server stays scoped to this repo directory.

### MCP client progress updates

Long-running tools emit `hylla.task.progress` notifications. Clients must
either keep a Streamable HTTP SSE listener open or request streaming mode:

- Open a GET `/mcp` listener and reuse the same `Mcp-Session-Id` header as tool calls.
- Or pass `stream=true` to `hylla.ingest` to keep the tool call open and stream progress over the response.

Full tool and notification docs live in `docs/MCP_TOOLS.md`.

### Query language: DQL (single language)

Hylla uses DQL as the single query language for MCP. DQL is the native graph store
query language and provides the full graph feature set (facets, recurse,
reverse edges, variable blocks). GraphQL is optional and deferred.

### MCP query surface (read-only)

- MCP query tool accepts **DQL queries only** (no raw DQL mutations).
- DQL mutations are executed via explicit MCP tools (ingest/rebuild/activate)
  and always run as long-running tasks with progress notifications + task IDs.

### MCP control tools

- `hylla.graph.list` returns the current graph registry snapshot.
- `hylla.config.refresh` reloads config (CLI/env/toml) and refreshes the graph
  registry when manifests or config files change. Accepts optional
  `config_path` to reload a specific file.

### DQL helper operations (guardrailed)

MCP exposes named DQL helper operations for common workflows and LLM safety.
These are preferred over ad-hoc DQL:

- repo overview (project/package rollups, summaries, docstrings)
- graph navigation (code.contains, code.depends_on, code.depends_on_package)
- find-references / impact analysis (reverse edges, caller/callee)
- hybrid search (keyword + vector) with per-node dedupe metadata
- vector similarity search (summary/docstring embeddings)
- keyword search (summary/docstring/content predicates)

Ad-hoc DQL remains available, but all queries are guardrailed.

### Search response shape (keyword/vector/hybrid)

Search responses always return dedup metadata, even for single-source searches:

- `results`: array of nodes with `metadata`:
  - `sources`: count per search source (keyword/vector).
  - `ranks`: best (lowest) rank per source.
  - `score`: sum of per-source scores where each score is `(limit - rank + 1)`.
  - `total_hits`: total source hits merged into the node.
- `search`: parameters used (sources, limit, node_type, keyword_fields, vector_field, deduped).
- `response` / `responses`: raw graph store payload(s) for debugging.

Ordering is by `score` desc, then `total_hits` desc, then `id` asc.

### Guardrails (fail-hard)

All MCP queries fail fast when limits are missing or exceed thresholds.
Guardrails are mandatory for both local and enterprise deployments.

Current defaults:

- Hard cap: **50 unique nodes** per response.
- Explicit `first`/`limit` required in the root query.
- `@recurse` depth is capped.
- `expand(_all_)` is **helper-only** (ad-hoc DQL must be explicit).
- Timeouts and cost budgets are enforced per request.
- Structural ingest requires a clean worktree; dirty changes are not included in commit-based diffs.

### Enrichment modes (structural-only supported)

Hylla must support ingest without summaries when desired:

- `structural_only`: no LLM calls.
- `embeddings_only`: content/docstring embeddings only (no summaries).
- `full_enrichment`: summaries + embeddings.

Repo metadata tracks enrichment availability so queries can fail fast:

- `enrichment_mode`
- `summary_available`
- `embedding_mode`
- `enrichment_models` / `embedding_model`
- `ingest_snapshot` / `ingest_snapshot_ledger`
- `last_structural_commit`, `last_embedding_commit`, `last_enrichment_commit`
- `latest_tag` (latest reachable git tag at ingest time)
- `latest_release` (latest GitHub release tag at ingest time)
- `module_version` (exact semver tag, or pseudo-version when tags exist; `0` when no semver tags)

Embedding mode values:

- `content_docstring` (embeddings-only)
- `summary_content_docstring` (full enrichment)

Default ingest mode is configured via `[ingest].enrichment_mode`.

MCP should check cached repo metadata before running queries and fail fast if a
request needs summaries or embeddings that do not exist. This avoids extra
database calls per request (metadata is cached per graph with TTL or refreshed
after ingest tasks complete).

### Multi-graph selection (explicit)

Hylla supports multiple graphs (local + remote) but **requires explicit graph
selection** when more than one graph is configured.

- OSS does **not** use graph store multitenancy/namespaces.
- Cross-graph queries are executed and merged by MCP, not by graph store.
- Repo-local graphs are auto-discovered by default and treated as the default
  graph for the current working directory (even when strict graph_ref is on).
- Local discovery across other repos is opt-in via `discover_local_graphs`.

Graph registry lives in `.hylla/config.toml`, supports multiple local + remote graphs,
and defaults remote backends to Hylla:

```
[mcp]
default_graph = "local"
strict_graph_ref = true
discover_repo_graph = true
discover_local_graphs = false
local_graph_paths = []

[graphs.local]
backend = "graphstore"
addr = "localhost:9080"
graph_dir = ".hylla/graph"

[graphs.remote]
backend = "hylla"
base_url = "https://api.example.com"
auth_env = "HYLLA_API_KEY"
```

#### Repo-local graph bundles (auto-discovery)

Hylla discovers repo-local graphs via a manifest at:

```
<repo>/.hylla/graph/graph.toml
```

Minimal manifest example:

```
addr = "localhost:9080"
```

Optional fields:

- `name` (explicit graph registry name)
- `backend` (`graphstore` or `hylla`)
- `addr` (graph store gRPC address)
- `base_url` + `auth_env` (remote Hylla graphs)
- `graph_dir` (graph data directory; defaults to the manifest directory)

If `graph_dir` does not exist, MCP logs a warning but still starts, so agents
can create a graph after MCP is running.

#### Export/restore workflow (OSS sharing)

OSS users should share graphs via **graph store export artifacts**, not raw graph store
data directories. Exports are portable across machines and avoid committing
large, opaque storage files to git.

Recommended flow:

- Generate a graph store export from the local graph (graph store admin export).
- Store the export artifact (compressed) in a shared location (release asset,
  artifact store, or file share), and commit only the manifest + pointer.
- On a new machine, restore/import the export into a local graph store instance.

Sharing between devs:

- Teams publish the export artifact to their preferred storage (GitHub release,
  CI artifact store, or shared bucket) and keep `.hylla/graph/graph.toml` in the
  repo so other devs can restore the graph with a single download + import.

Enterprise can offer hosted graphs with optional export downloads, but export
size/count limits belong in the hosted service (not OSS).

`graph_dir` is intended to point at a repo-local graph bundle (graph store data dir)
so teams can share the graph alongside the repo when desired.

#### Local discovery across repos (opt-in)

To discover graphs outside the current repo, enable discovery and list paths:

```
[mcp]
discover_local_graphs = true
local_graph_paths = ["/path/to/repo-a", "/path/to/repo-b/.hylla/graph/graph.toml"]
```

CLI overrides:

- `--mcp-discover-repo-graph=true|false`
- `--mcp-discover-local-graphs=true|false`
- `--mcp-local-graph-path <path>` (repeatable)

When multiple graphs exist and no repo-local graph is detected, strict mode
still requires an explicit `graph_ref`.

#### Concurrency note

graph store supports multiple clients concurrently; Hylla MCP assumes multiple
agents can read/write the same graph at the same time.

### Auth model

- Local HTTP transport: no auth; environment variables only.
- Remote HTTP transport (enterprise): OAuth 2.1 (client-credentials).
  API keys may be issued to users but are used to mint OAuth tokens.

### Progress + long-running tasks

Ingest/rebuild flows must return task IDs and emit MCP progress notifications.
MCP clients should be able to wait on tasks (poll or subscribe) and surface
progress updates in the editor/agent UI.

### Telemetry + observability (planned)

Research/discussion required before implementation. Proposed event schema:
- event_id, occurred_at, hylla_version, command, repo_ref_hash, graph_ref
- provider_ref + model, error_kind, error_stage, error_snippet (redacted)
- duration_ms, retry_count

Privacy/sampling (proposed):
- opt-in, default off; no source/code content by default; redact secrets
- hash repo refs; send all fatal errors, sample warnings
- throttle repeats via event_id + dedupe window

## Advanced LSP analogy (planned, must be validated)

Hylla aims to act as an advanced, graph-native LSP for repo understanding and
analysis. We will **not** claim these capabilities as guaranteed until tests
and fixtures validate them:

- Goroutine leaks (missing cancellation, blocked receives).
- Resource leaks (`Close()` missing on files/conns/rows).
- Context misuse (incorrect roots, dropped deadlines).
- Deadlocks / lock-order hazards.
- Data races / shared-state hazards.
- Error-handling gaps (ignored or unwrapped errors).
- Panic paths (nil deref, failed type assertions).
- Logging gaps (missing context, missing error fields).

Planned validation:

- Add fixture repos that contain each of the above issues while still passing
  formatting, vet, and lint (no trivial failures).
- Add tests that prove Hylla’s graph + summaries surface the signals needed to
  identify each issue.
- Treat these tests as a benchmark suite for comparing LLMs.

## Phase 7 ideas (future hardening)

Phase 7 includes quality/risk metadata, scorecards, and vulnerability
enrichment. Planned scope:

- Deterministic, node-level metrics: docstring coverage, complexity, churn,
  coupling, test density, lint findings (from static tooling, not LLM).
- LLM-derived signals (advisory only): docstring accuracy, summary clarity,
  risk flags, each with a confidence score and short reasoning.
- Repo-level scorecard rollup stored in repo.Metadata:
  - Weighted aggregate scores per category (docs, complexity, testing, security,
    dependency health, freshness).
  - Coverage + confidence; track percentage of LLM contribution.
  - `generated_at`, `sources`, and `model_refs` for auditability.
- Vulnerability metadata sources (planned):
  - OSV API for known vulnerabilities.
  - deps.dev for dependency graph + package metadata.
  - Go vulnerability database for Go-specific module advisories.
  - OpenSSF Scorecard for repo hygiene/security signals.
  - Libraries.io for supplementary metadata (rate-limited, scraped; optional).
- OSV is an **aggregator**; corrections should go to the authoritative source.
  If that fails, file an OSV `data quality` issue. Direct OSV submissions are
  only for new data sources and require validation; consider this only after
  release and significant testing.
- Prompt caching must be enabled where supported and template examples must be
  present before enabling quality scoring in production.

References:
- OSV API + querybatch: https://google.github.io/osv.dev/post-v1-querybatch/
- OSV FAQ (data quality guidance): https://google.github.io/osv.dev/faq
- OSV new data source process: https://google.github.io/osv.dev/data/new
- deps.dev API: https://docs.deps.dev/api/v3/
- Go vulnerability database: https://go.dev/doc/security/vuln/database
- OpenSSF Scorecard: https://www.scorecard.dev/
- Libraries.io API: https://libraries.io/api

Keep the existing Phase 7 hardening guard:
- Add a guard in `WriteEnrichment` to validate or group mixed `repo_ref` /
  `version_start` updates so future callers do not silently skip updates.
