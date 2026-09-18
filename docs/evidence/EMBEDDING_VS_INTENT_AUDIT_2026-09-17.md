# What Hylla embeds, measured against the developer's intent (2026-09-17)

Read-only investigation, landed from its hand-back. Graphify first, then source bytes, then the probe
database `/private/tmp/hylla-probe-hylla-log/hylla.db` (crates/hylla-log: 581 open nodes, 202
embedding rows by `count(node_id)`, 0 summaries).

**The intent it was checked against:** embeddings exist only for meaningful units — functions and
their equivalents and above. Files, modules, packages and other containers embed ONLY a summary,
built bottom-up from the summaries of what they contain and depend on. Small things inside a function
are not embedded; they are reached through the graph.

## 1. What each mode embeds

- Only two modes run. `--mode full` (the default) is refused before anything is read, on the CLI
  (`crates/hylla-cli/src/cmd/ingest.rs:292-296`, `EnrichmentUnavailable` at `:189-200`) and on MCP
  (`crates/hylla-mcp/src/tools/ingest.rs:671-673`).
- `structural` withholds the embedding runtime (`ingest.rs:365-372`); eligible content still fails
  loud, so it only works for walks with nothing embeddable.
- `embeddings` decides per node from structure alone, never from mode, kind or summary. The only rule
  is `NodeCore::embedding_eligibility` (`crates/hylla-model/src/node.rs:490-506`): slot anchors are
  excluded; any non-blank `content` is embedded; a node with no content but a locator range is
  embedded from the source bytes at that range. The planner `plan_content_embeddings`
  (`crates/hylla-ingest/src/embedding.rs:1017-1044`) has no kind filter and no summary branch.
- Code containers embed RAW content: `code.File` carries the whole file (`builder/code.rs:640-666`);
  every declaration, including `mod_item`, `impl_item` and whole function bodies, carries its exact
  slice (`decl_node`, `code.rs:690-710`). Probe: `Cargo.toml` embedded from 700 raw bytes; `lib.rs`
  (57,817 bytes) and the test `mod_item` (45,371 bytes) got no vector only because they exceeded the
  size cap, not because containers are excluded.
- Doc containers: `doc.File`/`doc.Doc` have no content or locator and are not embedded. `doc.Section`
  embeds raw bytes over its heading's whole span including nested subsections (`builder/doc.rs:14-17`),
  so a parent re-embeds its children's text at every depth. For PDF/EPUB both `doc.Page`
  (`docload.rs:231`) and `doc.Chunk` (`chunk.rs:317`) are embedded.
- **No summary is ever embedded for a code or doc node.** `hylla_submit_summary`
  (`hylla-enrich/src/handlers/submit.rs`, `hylla-mcp/src/tools/enrich.rs`) writes enrichment and never
  calls an embedder. The only summary embedding anywhere is for concept summaries in the analogy
  prefilter (`hylla-concept/src/analogy/prefilter.rs:179-186`).

Against DL-328 (`docs/MVP_DECISIONS_LOG.md:13211-13222`): embeddings mode follows it; full mode
complies only vacuously, since it is refused and no embed-the-summary branch exists; DL-320 item 3
("a summary is always embedded") is unimplemented; structural mode writes no vectors but nothing
labels nodes or artifact metadata as vector-less and summary-less, so DL-320 item 4's labelling half
is unmet.

## 2. Container summaries

- `DefaultEligibilityPolicy::classify` (`hylla-enrich/src/policy.rs:169-194`) makes `code.File`,
  `doc.File`, `doc.Doc` summarizable — and every UNKNOWN kind too, including `let_declaration`,
  `attribute_item`, `use_declaration`, `field_declaration`. Excluded: slot anchors, blocks,
  import/external stubs, and the nine tier-2 site kinds.
- **No package, module or directory level exists in the graph.** No production code mints
  `code.Package`, `code.Module` or directory/crate nodes; they appear only as prompt-registry rows
  (`hylla-config/src/prompts.rs:65,71`) and tests (`hylla-search/src/imports.rs:642`). `code.File` is
  the top of the tree, so a rollup above the file has nothing to attach to.
- The enrichment MCP tools exist (`hylla-mcp/src/registry.rs:397,405`) and an external harness could
  drive them; nothing inside Hylla does, since both ingest surfaces refuse full mode. Probe: 0 of 581
  nodes carry `enrichment_json`.
- Cost consequence: because statement-level nodes are summarizable, a file cannot complete bottom-up
  until every `let`, attribute and `use` in it has its own agent-written summary.

## 3. The graph at statement level

- Probe edges: all but one type are `contains` from the code builder (e.g. `function_item →
  let_declaration` 56, `let_declaration → Panic` 10, `struct_item → field_declaration` 6); plus 3
  file-level `depends_on/imports` edges to `code.ImportTarget`. No `references`, no `calls`.
- `references` (`code.rs:1816-1829`) run declaration to declaration, FROM a `CandidateAndSpan` kind
  (`pipeline.rs:1590-1628`, allowlist `code.rs:880-909`) — never `let`, `use` or `impl`.
- **No `calls` edges are produced in production code**; every hit is under `#[cfg(test)]`.
- **No LSP is used in ingest.** `resolve/mod.rs` is a static path resolver; LSP code exists only in the
  settings registry and the CLI `lsp` command. The HYLLA.md trust-boundary claim that LSP-assisted
  ingest is required (DL-250) is unbuilt.
- `hylla-checks` pairing (`tier2_pairing.rs:74-115`) reads nodes and `Contains` edges only, never
  vectors, grouped by direct parent.
- **Un-embedding statement-level nodes loses nothing**: no analysis reads their vectors, and FTS still
  indexes their content.
- **Statement nodes actively hurt the leak check**: tier-2 sites sit under a `let_declaration` rather
  than the function, so an acquisition in `let f = File::open(..)` and its release elsewhere in the
  same function land in different scopes and get flagged as unpaired — a false positive.

## 4. Absolute paths in node ids — confirmed

- The file id is built from `parsed.file_path` verbatim (`builder/code.rs:125-128`, `file_node_id`
  `:1113-1114`); the walker yields absolute paths when the root is absolute (`walker.rs:40-42`); the
  pipeline keys ids on the walked string (`pipeline.rs:1487-1507`); neither CLI (`ingest.rs:379`) nor
  MCP normalizes.
- Probe id: `probe-hylla-log@main//Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-log/src/lib.rs`
  (note the double slash). `locator_json.file_path` is absolute too.
- Against DL-217 (`MVP_DECISIONS_LOG.md:7437-7441`), which requires ids SHARED across versions of the
  same logical thing: the same file from `main/`, a worktree, or a temp copy gets different ids, and a
  relative root gives a third. Identity, slot anchors, rename continuity and DL-322's summary carry-over
  by path id all break, and the username leaks into every id.
- The `nodes` and `edges` tables carry no UUID column, so DL-217/DL-321's per-version UUID half is
  unbuilt.

## 5. Walker scope

`walk()` (`walker.rs:58-93`) uses `ignore::WalkBuilder::new(root)`, descends only below the root,
filters hidden entries, applies `.gitignore`/`.ignore` and the skip list, and does not follow symlinks
by default. Cascade copies live in the system temp dir (`copies.py:46-47`), sibling worktrees beside
`main/`. **Ingesting `main/` cannot reach temp clones or sibling worktrees.**

## 6. Discrepancies against the intent, highest impact first

1. Every containment level embeds raw content, duplicated at each level; nothing embeds a summary.
   Large containers end up rejected for size and have no vector at all.
2. Statement-level nodes are embedded: ~146 of 202 probe vectors (~72%) are below function level;
   57 have under 40 bytes of content (`#[test]` ten-plus times, `return`, `Box::new(NoopLogger)`).
3. No summary embedding exists anywhere; full mode is refused, so a summary-first corpus cannot be
   produced.
4. No package, module or directory nodes; rollup stops at the file.
5. Enrichment eligibility includes statement kinds (`policy.rs:193`), so bottom-up enrichment would
   summarize every `let`, attribute and `use` and block file completion on them.
6. Absolute, caller-dependent node ids.
7. The "reachable through the tree-sitter and LSP graph" premise is only partly true: containment,
   file-level imports and declaration-level references exist; no LSP and no `calls` edges.
8. Paper pages and their chunks are both embedded.
9. Structural mode carries no vector-less/summary-less labelling.
10. `code.File` stores the whole file again in `nodes` and FTS on top of every declaration slice.
