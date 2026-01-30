# Hylla Docs Notes (Seed)

This file captures short explanations we can later fold into the README and docs.

## Why there are no Dgraph Dockerfiles (yet)

We run Dgraph using official Docker images. For development and tests, the project
pulls a published `dgraph/standalone` image and runs it as a container. Because we
are not customizing the image, a local Dockerfile is unnecessary.

If we later need a custom build (extra tooling, offline builds, or pinned internal
images), we can add Dockerfiles and/or compose files then.

## How Dgraph runs in tests (Testcontainers)

Integration tests use Testcontainers to start a Dgraph container on demand:

- The test asks Docker to run a Dgraph image.
- Testcontainers exposes the needed ports and waits for readiness.
- The test then connects to the mapped host port.

This means the Dgraph container only exists during the test run.

## Verifying Dgraph is running

The repo includes Justfile helpers:

```
just dgraph-start
just dgraph-health
```

Manual checks are also fine:

```
docker ps | grep hylla-dgraph
curl -sf http://localhost:8080/health
```

## When to add Dockerfiles

Consider adding Dockerfiles if:

- We need custom Dgraph builds or sidecar tooling.
- CI requires fully offline builds with no registry access.
- We want to pin image digests in-house for reproducibility.

## Test behavior note

Dgraph integration tests will skip when Docker is unavailable. If Docker is
running, those tests will start a container and exercise schema install and
version-interval queries.

## Tooling requirements (Go structural ingest)

Hylla's Go ingest relies on two external components:

- `gopls` is required on the system PATH. Install with `go install golang.org/x/tools/gopls@latest`
  and ensure `GOBIN` (or `$GOPATH/bin`) is on PATH.
- Tree-sitter is used via Go bindings in the Hylla binary (no separate runtime
  binary). When building from source, a C toolchain may be required by the
  bindings; prebuilt releases avoid this.

## Test fixture repos

Hylla fixture repos live in separate GitHub repositories and are cloned into
`.test-fixtures/` (gitignored) for local and CI tests.

Use the Justfile recipes to manage fixtures:

```
just clone-test-repos
just ci-check
just refresh-test-repos
just remove-test-repos
just fixture-deps hylla-fixture-go
just fixture-test hylla-fixture-go
```

To commit/push fixture changes without touching this repo:

```
just fixture-commit hylla-fixture-go "feat: add rename case"
just fixture-push hylla-fixture-go
```

`just clone-test-repos` also prefetches fixture dependencies using
`go list -test ./...` so LSP/enrichment runs against real third-party imports
without requiring extra manual steps.

## Inspecting a graph in Ratel

Tests write many overlapping snapshots, so use the dedicated inspect flow instead
of preserving test runs.

1) Build a clean inspect graph (includes summaries + embeddings; requires OPENAI_API_KEY):

```
just inspect-graph
```

To use Anthropic summaries (OpenAI embeddings still required):

```
just inspect-graph-llm summary_provider=anthropic
```

Under the hood this runs:
`hylla inspect --enrich --repo-dir .test-fixtures/hylla-fixture-go` (defaults to cwd when omitted).
The inspect flow uses OpenAI for embeddings; set `summary_provider=anthropic` to use Anthropic summaries.
If you run the binary outside the repo root, set `HYLLA_SCHEMA_PATH` to the
absolute path of `resources/schema/dgraph_v25.dql`.

If you want structural-only inspection (no summaries/embeddings), run:

```
HYLLA_DGRAPH_ADDR=localhost:<grpc_port> go run ./cmd/hylla inspect --repo-dir .test-fixtures/hylla-fixture-go
```

2) Start Ratel:

```
docker run --rm -p 8000:8000 dgraph/ratel:latest
```

3) Find the Dgraph HTTP port and connect:

```
docker port hylla-dgraph-test 8080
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
    dgraph.type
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

Full JSON dump without embeddings (explicit fields, JSON tab):

```
{
  projects(func: type(code.Project), first: 1000) {
    uid
    dgraph.type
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
    dgraph.type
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
    dgraph.type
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
    dgraph.type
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
    dgraph.type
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
- `external_docs` contains LSP hover content for referenced symbols (stdlib/third‑party).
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
just dgraph-test-clean
just remove-test-repos
```

## Enrichment provider note

Embeddings are OpenAI-only right now. Anthropic does not provide embeddings, so
an OpenAI API key is required even if Anthropic is selected for summaries.
Use the composite enrichment adapter when summaries and embeddings come from
different providers.

Planned (Phase 4B): summaries and embeddings become independently selectable,
with OpenAI-compatible or Anthropic-compatible endpoints via base_url + headers.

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

Docstring capture uses tree-sitter for Go (package and decl comments). For other
languages, the parser should capture the language’s doc-comment equivalents
before enabling enrichment.

### Provider compatibility config (planned)

This is the intended hylla.toml shape once Phase 4B lands (names may adjust
slightly during implementation):

```
[enrichment]
provider = "openai"          # or "anthropic"
interface = "api"            # OpenAI: api|codex; Anthropic: api|claude_code
model = "gpt-4o-mini"
version = ""
max_tokens = 1024
temperature = 0.2
timeout = "30s"
retry_max = 2
budget_calls = 200
base_url = "https://llm.example.com/v1"
headers = { "X-API-Key" = "replace-me" }
extra_body = { "user" = "hylla" }

[embedding]
provider = "openai"
interface = "api"
model = "text-embedding-3-small"
dimensions = 1536
timeout = "30s"
retry_max = 2
budget_calls = 1000
budget_inputs = 20000
base_url = "https://llm.example.com/v1"
headers = { "X-API-Key" = "replace-me" }
extra_body = { "encoding_format" = "float" }
```

## Live LLM tests

By default, live LLM tests are opt-in and will not run even if API keys are set.
Use `just check-llm` to run the full check suite with live tests enabled.
Do not run `just check` and `just check-llm` at the same time; both spin up
Docker containers and gopls processes and can interfere with each other.

Live tests require:
- `OPENAI_API_KEY`
- `ANTHROPIC_API_KEY`

The `HYLLA_LLM_LIVE=1` flag gates the live adapter tests to avoid surprise API
usage during normal test runs.
Default test models are the cheapest options unless overridden by:
- `HYLLA_OPENAI_SUMMARY_MODEL`
- `HYLLA_OPENAI_EMBED_MODEL`
- `HYLLA_ANTHROPIC_SUMMARY_MODEL`

## Phase 7 idea (future hardening)

Add a guard in `WriteEnrichment` to validate or group mixed `repo_ref` /
`version_start` updates so future callers do not silently skip updates.
