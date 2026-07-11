# MCP Tool Reference

## Transport and Progress Updates

Hylla MCP uses Streamable HTTP. Progress notifications require an SSE listener:

- Open a GET `/mcp` Streamable HTTP listener and keep it open.
- Reuse the same `Mcp-Session-Id` header from your POST tool calls.
- If your client cannot keep a listener open, pass `stream=true` to `hylla.ingest` to keep the tool call open and receive progress over the response SSE stream.

## Notifications

### hylla.task.progress

Fields in the notification payload:

- `task_id` (string): Task identifier.
- `status` (string): `queued`, `running`, `completed`, or `failed`.
- `progress` (number): Current progress value.
- `total` (number): Progress maximum (defaults to 100).
- `message` (string): Latest progress message.
- `error` (string): Failure message when status is `failed`.

## Tools

### hylla.graph.list

Purpose: List configured graphs and defaults.

Arguments: none.

Response: Graph registry snapshot (graphs + defaults).

### hylla.config.refresh

Purpose: Reload config and refresh graph registry.

Arguments:

- `config_path` (string, optional): Override config file path.

Response: Updated graph registry snapshot and resolved config path.

### hylla.dql.query

Purpose: Run ad-hoc DQL queries with guardrails (no mutations).

Arguments:

- `query` (string, required): DQL query.
- `artifact_ref` (string, optional): `artifact_id@branch` for metadata checks.
- `branch` (string, optional): Override the artifact branch when `artifact_ref` omits it.
- `graph_ref` (string, optional): Graph registry key.
- `vars` (object, optional): DQL variable map.

Response: `{ graph_ref, response }` where `response` is raw graph-store JSON.

### hylla.artifact.overview

Purpose: Summarize artifact metadata with example nodes.

Arguments:

- `artifact_ref` (string, required): `artifact_id@branch`.
- `branch` (string, optional): Override the artifact branch when `artifact_ref` omits it.
- `graph_ref` (string, optional): Graph registry key.
- `limit` (number, optional): Max items per section.
- `include_summary` (bool, optional): Include summaries in results.

Response: Overview payload with metadata and example nodes.

### hylla.artifact.metadata

Purpose: Return normalized artifact metadata and decoded cost rollups for one artifact branch.

Arguments:

- `artifact_ref` (string, required): `artifact_id@branch`.
- `branch` (string, optional): Override the artifact branch when `artifact_ref` omits it.
- `graph_ref` (string, optional): Graph registry key.

Response: `{ graph_ref, source, metadata }` where `metadata` includes decoded `llm_cost_summary`.

### hylla.artifact.list

Purpose: List artifact refs available in the selected graph.

Arguments:

- `graph_ref` (string, optional): Graph registry key.
- `limit` (number, optional): Max artifacts to return.

Response: `{ graph_ref, count, source, artifacts }`.

### hylla.run.list

Purpose: List historical LLM runs assembled from the durable `llm.Call` ledger.

Arguments:

- `artifact_ref` (string, optional): `artifact_id@branch`.
- `branch` (string, optional): Override the artifact branch when `artifact_ref` omits it.
- `graph_ref` (string, optional): Graph registry key.
- `limit` (number, optional): Max historical runs to return.

Response: `{ graph_ref, count, runs }`.

### hylla.run.get

Purpose: Return one historical LLM run plus durable per-call detail rows.

Arguments:

- `run_id` (string, required): Historical run id.
- `artifact_ref` (string, optional): `artifact_id@branch`.
- `branch` (string, optional): Override the artifact branch when `artifact_ref` omits it.
- `graph_ref` (string, optional): Graph registry key.

Response: `{ graph_ref, run }` for one match, or `{ graph_ref, count, runs }` when the same run id exists in multiple artifact scopes.

### hylla.search

Purpose: Hybrid search across keyword and vector signals with dedupe metadata.

Arguments:

- `search_types` (array, optional): `keyword` and/or `vector`.
- `query` (string, optional): Search terms.
- `fields` (array, optional): `summary`, `docstring`, `content`.
- `field` (string, optional): Embedding field (`summary`, `content`, `docstring`).
- `vector` (array, optional): Embedding vector.
- `query_text` (string, optional): Text to embed.
- `embedding_model` (string, optional): Override embedding model.
- `node_type` (string, optional): `block`, `package`, `project`, or `any`.
- `limit` (number, optional): Max results per type.
- `artifact_ref` (string, optional): `artifact_id@branch`.
- `branch` (string, optional): Override the artifact branch when `artifact_ref` omits it.
- `graph_ref` (string, optional): Graph registry key.

Response: Results array with dedupe metadata and raw query responses.

Defaults:

- `node_type` defaults to `block` when omitted.
- `search_types` auto-selects from provided inputs (keyword and/or vector).

### hylla.search.keyword

Purpose: Keyword search across summaries/docstrings/content.

Arguments:

- `query` (string, required): Search terms.
- `fields` (array, optional): `summary`, `docstring`, `content`.
- `node_type` (string, optional): `block`, `package`, `project`, or `any`.
- `limit` (number, optional): Max results per type.
- `artifact_ref` (string, optional): `artifact_id@branch`.
- `branch` (string, optional): Override the artifact branch when `artifact_ref` omits it.
- `graph_ref` (string, optional): Graph registry key.

Response: Results array with dedupe metadata and raw query response.

Defaults:

- `node_type` defaults to `block` when omitted.

### hylla.search.vector

Purpose: Vector similarity search over embeddings.

Arguments:

- `field` (string, required): `summary`, `content`, or `docstring`.
- `vector` (array, optional): Embedding vector.
- `query_text` (string, optional): Text to embed.
- `embedding_model` (string, optional): Override embedding model.
- `node_type` (string, optional): `block`, `package`, `project`, or `any`.
- `limit` (number, optional): Max results per type.
- `artifact_ref` (string, optional): `artifact_id@branch`.
- `branch` (string, optional): Override the artifact branch when `artifact_ref` omits it.
- `graph_ref` (string, optional): Graph registry key.

Response: Results array with dedupe metadata and raw query response.

Defaults:

- `node_type` defaults to `block` when omitted.

Query orchestration note:

- `hylla.search.keyword`, `hylla.graph.nav`, and `hylla.search.vector` are separate tool calls.
- For code investigation, the default recommended flow is:
  1. `hylla.search.keyword`
  2. `hylla.graph.nav`
  3. `hylla.search.vector`

### hylla.refs.find

Purpose: Find inbound/outbound references for a node.

Arguments:

- `artifact_ref` (string, required): `artifact_id@branch`.
- `branch` (string, optional): Override the artifact branch when `artifact_ref` omits it.
- `node_id` (string, required): Stable node ID.
- `node_type` (string, optional): `block` or `package`.
- `direction` (string, optional): `inbound` or `outbound`.
- `limit` (number, optional): Max references.
- `graph_ref` (string, optional): Graph registry key.

Response: Reference list with node metadata.

### hylla.graph.nav

Purpose: Traverse graph edges with recursion.

Arguments:

- `artifact_ref` (string, required): `artifact_id@branch`.
- `branch` (string, optional): Override the artifact branch when `artifact_ref` omits it.
- `node_id` (string, required): Stable node ID.
- `edge` (string, required): `contains`, `depends_on`, `depends_on_package`, or `defines_value_of`.
- `direction` (string, optional): `inbound` or `outbound`.
- `depth` (number, optional): Recurse depth.
- `limit` (number, optional): Max roots.
- `graph_ref` (string, optional): Graph registry key.

Response: Graph traversal payload plus `results` (deduped nodes) and `dedupe` counts.

### hylla.node.full

Purpose: Expand a node with all predicates and reverse edges.

Arguments:

- `artifact_ref` (string, required): `artifact_id@branch`.
- `branch` (string, optional): Override the artifact branch when `artifact_ref` omits it.
- `node_id` (string, required): Stable node ID.
- `graph_ref` (string, optional): Graph registry key.
- `limit` (number, optional): Max reverse edges.

Response: Full node payload.

### hylla.ingest

Purpose: Ingest a repo snapshot (structural or enrichment modes).

Arguments:

- `source_dir` (string, optional): Local source root to ingest.
- `source_url` (string, optional): GitHub source URL to ingest.
- `artifact_id` (string, optional): Override the canonical artifact id.
- `branch` (string, optional): Override git branch.
- `commit` (string, optional): Override git commit hash.
- `ref` (string, optional): Git ref to materialize before ingest.
- `version` (string, optional): Semver tag to materialize before ingest.
- `target_goos` (string, optional): Override GOOS for build-tag evaluation.
- `target_goarch` (string, optional): Override GOARCH for build-tag evaluation.
- `build_tags` (array, optional): Additional Go build tags.
- `run_id` (string, optional): Override ingest run ID.
- `enrichment_mode` (string, optional): `structural_only`, `embeddings_only`, or `full_enrichment`.
- `graph_ref` (string, optional): Graph registry key.
- `stream` (bool, optional): Stream progress in the tool response and block until completion.

Response: `{ task: <taskRecord> }` where `taskRecord` includes status and progress fields.

Behavior:

- Default (async): Returns immediately with a task record and emits `hylla.task.progress` notifications as the task runs.
- `stream=true`: Keeps the tool call open, streams `hylla.task.progress` events over SSE, and returns when the ingest completes.
- When `source_dir` points at a Git checkout with a canonical GitHub remote,
  Hylla derives artifact identity from that remote lineage instead of forking
  on the local filesystem path.
- Reusing the same `artifact_id@branch` through `hylla.ingest` is the current
  branch-scoped MCP update path for already ingested lineages; there is no
  separate `hylla.update` MCP tool.

### hylla.task.get

Purpose: Fetch task status by ID.

Arguments:

- `task_id` (string, required): Task identifier.

Response: Task record with status, progress, and timestamps.
