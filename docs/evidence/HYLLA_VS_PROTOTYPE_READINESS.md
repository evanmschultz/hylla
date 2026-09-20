# Hylla vs a Python prototype — what a cascade-record board would actually cost

Scope: can Hylla, as it stands in this tree, serve our `docs/cascades/*/*.json` records as
(a) a kanban board, (b) a clickable graph with blocker/follower/twin/parent traversal,
(c) a comment box that writes back onto a node, (d) a live channel notifying an orchestrator.

Every claim below is `file:line` against real bytes. `HYLLA.md` §1/§10 are NOT cited as evidence —
they state what must be, not what is.

---

## 1. INGEST — can a directory of JSON files become nodes with typed edges?

**JSON files are ingested, and they do become nodes.** The router sends everything that is not
`pdf`/`epub` to bage (`crates/hylla-ingest/src/router.rs:42-51`), and `config.json` routes to
`Route::Bage(Lang::Json)` (`router.rs:71-74`). The parser yields one block per JSON pair with
`block.kind == "pair"` and `block.name` = the key
(`crates/hylla-ingest/src/parser.rs:563-573`).

Those blocks become nodes: the file becomes a `code.File` node
(`crates/hylla-ingest/src/builder/code.rs:656`) and each block becomes
`format!("code.{}", block.kind)` — i.e. `code.pair`
(`crates/hylla-ingest/src/builder/code.rs:700`).

**But the edges are only containment.** Cross-file dependency resolution is language-gated to
four languages:

```
crates/hylla-ingest/src/resolve/mod.rs:255-260
    match lang {
        Language::Rust => resolve_rust(module_path, project),
        Language::TypeScript => resolve_ts(from_file, module_path, project),
        Language::Python => resolve_python(from_file, module_path, project),
        Language::Go => resolve_go(module_path, project),
    }
```

JSON is not in that enum. A `"blocked_by": ["some-node-id"]` in a record is a *value inside a pair
block*, not an import, so nothing in ingest turns it into an edge. Record-to-record topology —
the whole point of the graph view — would not exist.

The edge MODEL can express it. `EdgeFamily::DependsOn` carries a free-form `relation_kind` verb
(`crates/hylla-model/src/edge.rs:37-40`, validated non-empty at `edge.rs:90-100`), so
`blocked_by` / `twin_of` / `supersedes` are legal verbs today. Only the *deriver* is missing.

**Non-code, non-markdown paths that exist:** `Route::Doc` for `pdf`/`epub`
(`router.rs:22`, `router.rs:42-49`) via `hylla-doc`; and bage's total `Lang::for_path` fallback to
`Lang::Text` for anything unrecognised (`router.rs:50`, tested at `router.rs:77-83`). JSON is
neither of those — it is a first-class bage grammar.

### Embeddings are a hard precondition (DL-161 in force, in code)

```
crates/hylla-ingest/src/pipeline.rs:1125-1130
    if self.content_embedding.is_none() {
        let eligible_nodes = eligible_content_count(&cs.nodes);
        if eligible_nodes > 0 {
            return Err(IngestError::MissingEmbeddingDeclaration { eligible_nodes });
        }
    }
```

Ingest REFUSES, before any mutation, if content-bearing nodes exist and no embedding runtime was
declared. **Yes: an embedding provider must be declared, and every record chunk embedded, before
you can see a board at all.** I found no labelled structural-only escape hatch in the tree — no
`StructuralOnly` / `EmbeddingMode` symbol in `crates/hylla-ingest/src/embedding.rs` (searched for
`MissingEmbeddingDeclaration|structural|StructuralOnly|EmbeddingMode|embedding_mode`; the only
`structural` hits are eligibility-predicate prose, e.g. `embedding.rs:123`, `embedding.rs:1059`).

The devserver enforces the same at startup: a missing `models.embed_content` key is a typed reject
at config resolution (`crates/hylla-fe-api/src/bin/devserver.rs:2653`, and the wiring at
`devserver.rs:594`).

Also note each ingest allocates the next committed snapshot by ingest-count, not by caller choice
(`crates/hylla-fe-api/src/dto.rs:376-382`) — so "re-ingest the records after every edit" means a
new snapshot per edit.

---

## 2. FE — what actually renders today

### Kanban: SHIPPED, but it is a WORKFLOW-RUN board, not a record board

It is a real, complete feature with its own window:
- Entry `app/src/features/kanban/main.tsx:90` → `kanban.html`, registered as a Vite input at
  `app/vite.config.ts:79`.
- Board UI `app/src/features/kanban/KanbanPage.tsx:127-311` — eight columns, run selector, error
  alert, per-column counts.
- Eight columns, compiled: `app/src/features/kanban/board.ts:29-38`
  (`backlog, ready, running, blocked, waiting_on_human, failed, skipped, done`), a byte-mirror of
  `EventName::board_column` in `crates/hylla-workflow/src/board.rs`.

**What a card IS:** a `step_key` of ONE workflow run, placed by folding that run's lifecycle events
(`board.ts:66-108` maps the 20-name event taxonomy to a column; `board.ts:132-145` folds).
A cascade record is not a workflow step, has no `step_key`, and emits none of those 20 events — so
this board would show **nothing** for our records without new work.

Even its demo data is seeded by a hand-written example, not by a live orchestrator:
`crates/hylla-workflow/examples/kanban_demo.rs:233-299` opens `SettingsDb` and emits events
directly (it does drive real `Engine::run`s for two of three runs — `kanban_demo.rs:1`).
Playwright seeds it out-of-process at `app/tests/global-setup.ts:36`.

### Graph: SHIPPED, generic, and click-to-traverse ALREADY WORKS

- Renderer is `@cosmos.gl/graph` (`app/src/features/graph/GraphCanvas.tsx`, `toCosmos.ts`), own
  window via `app/graph.html`.
- Click selects a node; `GraphPage.tsx:329` mounts `NodeDetailPanel`.
- The detail panel lists **incoming and outgoing edges**
  (`app/src/features/graph/NodeDetailPanel.tsx:217-240`) and **each edge peer is a button that
  re-selects it** (`NodeDetailPanel.tsx:45-58`: *"click re-selects it"*). That is exactly the
  blocker/follower/twin/parent traversal asked for — it is edge-generic, so it works for any
  relation verb.
- Fold/expand of a `contains` subtree exists (`app/src/features/graph/useFold.ts:2`,
  `useFold.ts:23-30`).
- Arbitrary node kinds render. The default kind filter is a two-item DENY list, not an allow list:
  `crates/hylla-fe-api/src/dto.rs:212` (`DECL_LEVEL_EXCLUDED_KINDS = ["registry.SlotAnchor",
  "code.ImportTarget"]`) and `dto.rs:222-224`. The FE sends `kinds: []`
  (`app/src/features/graph/useGraphData.ts:118`), so `code.pair` nodes would show.

The backend supports it too: `NodeDetail` carries every incoming and outgoing edge
(`crates/hylla-fe-api/src/dto.rs:355-362`).

**Conclusion: (b) is essentially free — IF the records are in the graph with real edges.**

---

## 3. FE-API — is there any write route at all?

The `FeApi` trait is eight methods (`crates/hylla-fe-api/src/api.rs:60-101`):
`list_artifacts`, `graph_view`, `search`, `node_detail`, `graph_stats`, `graph_head`,
`ingest_start`, `enrichment_coverage`.

**`ingest_start` is the only corpus write.** There is no node write, no metadata write, no comment.

The devserver route table confirms it (`crates/hylla-fe-api/src/bin/devserver.rs:632-667`):

```
/artifacts /graph_view /search /node /graph_stats /graph_head /enrichment_coverage
/ingest /trust_check /trust_set /trust_list /harness /prompt /prompt_template
/granularity /model_settings /routes /workflow /workflow_def /workflow_events
```

Every write there other than `/ingest` targets **settings.db** (trust, harness profiles, prompt
templates, granularity, model settings, agent routes, workflow definitions) — none touches a
corpus node. The TS client mirrors this exactly: `app/src/lib/hylla/client.ts:161-260` — no node
write method exists.

**The only node-metadata write in the product is over MCP, and it is expensive.**
`hylla_graph_edit_update_metadata` (`crates/hylla-mcp/src/tools/gdd.rs:1477-1495`) — with siblings
`hylla_graph_edit_add_node` (`gdd.rs:1403-1426`, tool at `gdd.rs:1746-1758`),
`_add_edge` (`gdd.rs:1428-1453`), `_remove_edge` (`gdd.rs:1455-1475`). Three problems for a
comment box:

1. It is **GDD working-band**: the tool description says *"Opens at working(head_band, seq),
   uncommitted until hylla_gdd_commit"* (`gdd.rs:1765`), and its output carries a packed working
   snapshot (`gdd.rs:1500-1505`). A comment is therefore a GDD session + a git commit.
2. It accepts **only `name` and `content`** (`gdd.rs:1491-1494`) — there is no arbitrary metadata
   key, so a comment must overwrite the node's content.
3. It requires a **trusted `repo_path` anchor** on every call (`gdd.rs:1409-1410`).

---

## 4. WORKFLOW/AGENT — the `spawn_inputs` claim, verified

**The claim is TRUE.** Verbatim, with its own comment:

```
crates/hylla-cli/src/cmd/workflow.rs:227-238
    let spawner = resolve_spawner(SpawnerComposition {
        settings: db.clone(),
        audit,
        policy_root: policy_root.path.into_std_path_buf(),
        run_root: dirs.agent_runs().path.into_string(),
        // EMPTY by design — see the module doc. Every persisted route refuses
        // by name rather than being completed with values nobody declared.
        spawn_inputs: HashMap::new(),
        spawn_concurrency: bound(&bounds.spawn_concurrency.value, "spawn_concurrency")?,
    })
```

Line **234** is `spawn_inputs: HashMap::new(),`. The module docstring states the consequence
plainly (`workflow.rs:127-130`): *"The route table's spawn-scoped half is supplied EMPTY … so a
persisted `agent_routes` row is a typed `RuntimeError::MissingSpawnInputs` naming the key."*

The refusal is real:

```
crates/hylla-runtime/src/routes.rs:251-256
        let spawn =
            inputs
                .get(&row.agent_type)
                .ok_or_else(|| RuntimeError::MissingSpawnInputs {
                    agent_type: row.agent_type.clone(),
                })?;
```

**Is there ANY production caller of the harness spawn path?** `resolve_spawner` appears in exactly
three files: `crates/hylla-cli/src/cmd/workflow.rs` (the call, line 227),
`crates/hylla-runtime/src/lib.rs` (the definition), and
`crates/hylla-runtime/tests/production_compose.rs` (a test). The only non-test caller in the tree
passes an empty map. No MCP tool runs a workflow either — the MCP registry exposes
`hylla_admin_workflow_get/list/upsert` only (`crates/hylla-mcp/src/registry.rs`, and
`crates/hylla-mcp/src/tools/admin_workflows.rs:100` is described "Orch-only: lists declared
workflows").

**So: Hylla cannot dispatch an agent from a workflow today.** The engine runs (the kanban demo
drives real `Engine::run`s), but any `agent` node's route is refused by name.

---

## 5. LIVE CHANNEL — none

`rg -n "EventSource|WebSocket|event-stream|tungstenite|Sse" crates/ app/src app/src-tauri/src
app/package.json` → **exit 1, zero matches.**

The kanban's "live" feed is **1-second cursor polling**:
`app/src/features/kanban/useWorkflowEvents.ts:28` (`POLL_INTERVAL_MS = 1000`), loop at
`useWorkflowEvents.ts:123-128` and `153-170`, against `GET /workflow_events`
(`devserver.rs:518-530`).

And the SSE machinery was **deliberately removed**:

```
crates/hylla-fe-api/src/bin/devserver.rs:532-535
/// `POST /ingest`: … (U7 ruling (b) — the
/// fake-async run-handle + SSE-poll machinery is deleted; the request holds
/// open until the batch has landed).
```

There is no push channel to notify an orchestrator, and no corpus-side poll marker consumer other
than `graph_head` (`api.rs:86`), which is a graph-growth counter, not an event feed.

---

## 6. VERDICT

**"Dogfood nearly now" is TRUE for exactly one of the four asks and FALSE for the other three.**

| Ask | State |
|---|---|
| (b) clickable graph, traverse edges | **Shipped and generic.** Blocked only on getting records *in* with real edges. |
| (a) kanban board | **Shipped, wrong subject.** It is a workflow-run step board keyed on `step_key` + a 20-event taxonomy. Our records are neither. |
| (c) comment writes back onto a node | **Absent from fe-api entirely.** Only reachable as an MCP GDD working-band edit that overwrites `content` and needs a git commit. |
| (d) live channel | **Absent.** Zero SSE/WS; the one "live" surface is a 1s poll over settings.db events. |

The honest framing: Hylla today is a **read-only viewer over a code graph**. The graph half of the
ask is the part it was built for and would land almost free. The board, the write-back and the
live channel are all new surfaces, and one of them (write-back) needs a design decision, not just
code — because the only existing node-write mechanism is a GDD session, which is the wrong shape
for a comment box.

### Shortest true path — the distinct pieces of unbuilt work

Read-only board + graph over our records (**6 pieces**):

1. **Record→node ingest surface.** JSON already parses to `code.File` + `code.pair` nodes
   (`builder/code.rs:656`, `:700`), but a record must land as ONE node with its id, status, kind
   and title — not as a bag of key nodes named `status`, `paths`, `acceptance`.
2. **Record→edge resolver.** Turn `blocked_by` / `superseded_by` / `parent` / twin references into
   `EdgeFamily::DependsOn` edges with relation-kind verbs. The model already allows the verbs
   (`edge.rs:37-40`); `resolve/mod.rs:255-260` has no arm that could do it.
3. **Board projection over records.** `board.ts:66-108` maps *events* to columns; a record board
   maps *record status* to columns. That is a second, parallel projection in both `board.rs` and
   `board.ts`, plus a page that reads `graph_view` instead of `workflowEvents`.
4. **A corpus read the board can poll.** `graph_head` (`api.rs:86`) is the only cheap growth
   marker; a board needs status-bearing node reads, so either a new fe-api projection or a
   `graph_view` + `node_detail` fan-out with its own cost story.
5. **An incremental record-update path.** Ingest allocates a fresh snapshot per run
   (`dto.rs:376-382`) and is the only corpus write in fe-api. Re-ingesting 2500+ records on every
   node edit is not a board refresh; something cheaper is required.
6. **An embedding budget and declaration.** Not code, but a hard gate: `pipeline.rs:1125-1129`
   refuses without it, and `devserver.rs:2653` refuses to start without `models.embed_content`.
   Every record chunk gets embedded. If a labelled structural-only mode is wanted instead, that
   mode does not exist in the tree and becomes a 7th piece.

Add write-back and live notification (**+3 pieces, 9 total**):

7. **An fe-api node-write route** — a 9th `FeApi` trait method, a devserver route, a Tauri command,
   a `HyllaClient` method, and a UI. None of these exist (`api.rs:60-101`,
   `devserver.rs:632-667`, `client.ts:161-260`).
8. **A non-GDD corpus write for a comment.** Today's only node-metadata write is GDD working-band
   and clobbers `content` (`gdd.rs:1477-1495`, `:1765`). A comment box needs either an
   append-style field or a decision to route comments through a GDD session + `hylla_gdd_commit`.
9. **A push channel** (SSE or WS) in fe-api plus a subscriber, since none exists and the previous
   attempt was explicitly deleted (`devserver.rs:532-535`) — or accept polling and build the
   out-of-browser orchestrator sink, which also does not exist.

And if the goal is the *real* dream — the cascade running AS a Hylla workflow so the existing
kanban is correct by construction — that adds a **10th and largest piece**: agent dispatch.
`workflow.rs:234` hands the spawner an empty map by design, `routes.rs:251-256` refuses every
persisted route by name, and no production caller supplies the other half.

**Bottom line: a clickable record graph is ~2 pieces plus an embedding bill. A kanban with a
comment box and a live channel is ~9. Dogfooding the cascade itself is ~10.**
