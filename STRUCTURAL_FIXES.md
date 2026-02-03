# Structural Findings and Fix Plan

Date: 2026-02-03
Repo: hylla (local)
Context: MCP dogfood run, repo-level ingest with full enrichment.

## Findings (from FINDINGS.md + MCP validation)

1) `external_docs` missing on blocks
   - Symptoms:
     - `has(external_docs)` returns no nodes after structural ingest.
   - Expected:
     - External docs cache should include hover/doc-comment text for stdlib + third-party refs.
   - Impact:
     - External dependency context unavailable to summaries and graph nav.

2) `code.defines_value_of` edges missing
   - Symptoms:
     - `has(defines_value_of)` returns no nodes after structural ingest.
   - Expected:
     - Explicit const/var type annotations should link to the type block.
   - Impact:
     - Type-level navigation gaps and less accurate dependency context.

3) Project docstring empty when module root has no package
   - Symptoms:
     - `code.Project.docstring` empty for module-root project with no root package files.
   - Expected:
     - Fall back to a package docstring within the module when root package is absent.
   - Impact:
     - Project summaries/docstring embeddings are missing or low quality.

4) MCP queries include closed-version duplicates
   - Symptoms:
     - `hylla_repo_overview`, `hylla_graph_nav`, `hylla_refs_find`, `hylla_node_full` return multiple versions.
   - Expected:
     - MCP tools should default to `version_end == MaxInt64`.
   - Impact:
     - Duplicate results and confusing navigation.

5) Graph navigation depth semantics (previously flagged)
   - Symptoms:
     - Depth semantics were off by one for `@recurse`.
   - Expected:
     - Depth should represent “hops from root”.
   - Impact:
     - Tool felt broken for common queries.
   - Status:
     - Depth handling already corrected in MCP query builder.

## Fix Plan

### A) External docs fallback (structural ingest)
- Use hover text when available; fall back to parsed doc comments from definition file.
- Cache external docs by dependency ID (unchanged schema).
 - Status: complete (stdlib docs now parsed via go/doc when hover/doc-comment unavailable; type index supplies import path fallback).

### B) Defines-value edges (structural ingest)
- Capture explicit const/var type annotations (including pointers + generics).
- Persist `code.defines_value_of` edges in the structural batch.
 - Status: complete (edges written during structural batch build + stored in Dgraph).

### C) Project docstring fallback
- Use module package docstrings when root package is absent.
- Prefer root package docstring if available later in the file walk.
 - Status: complete (root package takes precedence; module package fallback fills empty project docstring).

### D) MCP version filtering
- Add `version_end == MaxInt64` filter to repo overview, graph nav, refs, node full, keyword, and vector queries.
 - Status: complete (filters applied in MCP query builders + tests updated).

### E) Graph navigation depth semantics
- Keep `depth + 1` translation for Dgraph recurse.
- Ensure tests cover expected hop semantics.

## Validation Checklist

- Re-ingest repo and confirm:
  - `external_docs` populated for stdlib/third-party selectors.
  - `code.defines_value_of` edges present for explicit const/var types.
  - Project docstring populated when module root lacks a package.
  - MCP queries return only open-version nodes by default.
- `hylla_graph_nav` with depth=1 returns immediate neighbors for `contains` and `depends_on`.
