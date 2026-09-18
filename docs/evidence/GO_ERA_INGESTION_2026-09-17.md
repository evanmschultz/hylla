# The original Go ingestion engine, compared with the Rust port (2026-09-17)

Read-only research, landed from its hand-back. Every read was `git show` / `git ls-tree` / `git grep`
at a fixed revision in THIS repository; nothing was checked out.

## Where it is

- The real engine is the first ("old") Go tree: first ingest commit `1b47fb84` (2025-12-28), deleted
  by `5adf9245` (2026-05-18, "delete old tree at root"). **All evidence below is read at `5adf9245^`.**
  It ran gopls, tree-sitter-go and go/packages, stored into Dgraph, and did bottom-up LLM summaries
  plus embeddings.
- A second Go tree (`next/`, then `internal/`) replaced it and was purged by `06b64cd8` (2026-07-07).
  It used bage, and its `LSPPort` had only a fake implementation
  (`docs/archive/RUST_REWRITE_EVALUATION.md:34`). It is not the original design.
- Earliest ancestor before the Hylla name: GitHub `evanmschultz/fenec_dev`, Python, created
  2023-12-06, "Hierarchical Knowledge Graph Constructor for Codebase Understanding" — likely the
  "three years ago" origin. Not analysed.

## How it ingested (paths at `5adf9245^`)

**Language:** Go only, `tree-sitter/go-tree-sitter` with `tree-sitter-go`
(`internal/adapters/parser/treesitter/parser.go:12-13,36`).

**Language server:** gopls, run as `exec.Command("gopls", "-mode=stdio")`
(`internal/adapters/lsp/gopls/client.go:90,112`). **A missing gopls failed loud**: `preflightErrors`
calls `exec.LookPath("gopls")` (`internal/cli/preflight.go:15-16`) and the runner returns "preflight
failed" with an install hint before any command (`internal/cli/runner.go:51-52`); gopls errors abort
the ingest (`mcp_ingest.go:495-505`). Requests used: `textDocument/definition` (`client.go:243`),
`textDocument/references` (`client.go:304`), `textDocument/hover` for docs (`client.go:348`).

**Cross-file edges, a hybrid:** a go/packages type index is the primary resolver and gopls the
fallback (`internal/ingest/structural/type_index.go:17,69`; `definition_resolver.go:17-64`).
References drive file-set expansion — directories of referencing and defining files are pulled into
the ingest (`fileset.go:73-106,143-146,188`). Each typed identifier use inside a declaration is
resolved to its definition, and the owning top-level declaration becomes the edge target
(`service.go:1012-1087`); build-tag-excluded files fall back to gopls definition
(`fileset.go:152-157`, `service.go:1089-1112`).
**Edges carried typed relations** (`core/types.go:236-255`): calls, uses_type, implements, embeds,
reads, writes, converts, asserts, panics (`service.go:1171-1182`, `internal/lang/go/relations.go`).
Also `DefinesValueEdge`, `PackageDependencyEdge` from imports (`service.go:441-453`), external
stdlib and third-party relations with hover or stdlib docs, and `ContainsEdge`.

**Hierarchy:** Project, then Package, then Block. **No file node, no directory node**
(`core/types.go:257-436`). A package is a Go package (a directory of files) with the import path as
its id (`service.go:365-388`); a project is `"project:"+projectKey` (`service.go:619-624`). Blocks:
func, method, struct, interface, const, var, type alias, generic func/type, init. A method is
contained by its receiver type (`service.go:461-511`). Levels were per block, over Tarjan strongly
connected components, level 0 meaning no outgoing dependencies (`structural/graph.go:204-231,317-365`).

**Ids:** import path plus symbol — `path.Join(importPath, Receiver.Name or Name)`
(`internal/lang/go/ids.go:15-21`) — root-independent. `FilePath` stored relative to the project root
(`file_paths.go:11-50`), absolute only for files outside the root.

**Bottom-up summaries:** readiness-driven, not level batches; each work item carries `Deps` and runs
when all are done (`internal/ingest/enrichment/service.go:955-1048`), over strongly connected block
groups (`service.go:759`).

| Node | Waits for and is built from |
|---|---|
| Block group | contained child blocks plus same-project dependency blocks outside the group (`summary_context.go:171-215`); prompt also gets content, docstring and external docs (`service.go:1549-1572`) |
| Package | eligible child blocks, public or internal, tests excluded (`summary_context.go:49-76`); package dependencies wired as prerequisites |
| Project | direct child packages (`summary_context.go:40-46`) |

**What was embedded:** full mode — each block's summary, raw content and docstring (three vectors,
`service.go:1692-1720`); packages and projects — summary and docstring only, NEVER raw content
(`service.go:1734-1748`). Embeddings-only mode — content plus docstring, no summary. **No
statement-level nodes existed.**

## Side by side with the Rust port

| Rust today | Original Go | Verdict |
|---|---|---|
| No LSP in ingest | gopls required, checked at preflight; drives file-set expansion, edge resolution and docs | DIVERGES — missing in Rust |
| Containment, file-level imports, declaration references; no call edges | Type-checked declaration edges with nine typed relations including calls; package import graph | DIVERGES — typed relations and calls missing in Rust |
| No package/module/directory nodes; file is the top | Project above Package (the directory) above Block; no file node | DIVERGES — package and project levels missing in Rust |
| Ids embed the absolute file path | Import path plus symbol, root-independent; file path root-relative | DIVERGES |
| Raw content embedded at every level, statements included | Blocks: summary + content + docstring; packages and projects: summary + docstring only; no statement nodes | DIVERGES |
| Never embeds summaries; full mode refused | Full mode was the main path and embedded a summary for every node | DIVERGES — missing in Rust |
| (ordering) | Readiness-driven over strongly connected groups | Matches HYLLA §10's per-unit dependency rule |
