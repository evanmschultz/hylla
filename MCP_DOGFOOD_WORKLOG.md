# MCP Dogfood Worklog (HTTP-only + Search Aggregation)

Status: 2026-02-02

## Decisions (Locked)

- **MCP transport:** HTTP-only default. Stdio is discouraged and removed from docs/examples to avoid duplicate MCP entries.
- **Config naming:** Project config is `.hylla/config.toml` (nearest parent wins). Global config is `${XDG_CONFIG_HOME:-~/.config}/hylla/config.toml`. No legacy `hylla.toml` / `hylla.toml.local`.
- **Search aggregation:** Add a hybrid search tool that can run keyword + vector and **always** returns dedup metadata (per-node sources + counts + ranks), even for single-source searches.

## Work Items (Active)

- [ ] Create `.hylla/config.example.toml` and migrate references from `hylla.toml.example`.
- [x] Create `.hylla/config.example.toml` and migrate references from `hylla.toml.example`.
- [x] Update config discovery to use `.hylla/config.toml` + XDG global path (no legacy fallback).
- [x] Update Justfile recipes and tests to reflect new config locations.
- [x] Implement hybrid search tool + dedup metadata (keyword/vector/hybrid) and update tests.
- [x] Update docs: AGILE_PLAN, ARCHITECTURE, README_NOTES, roadmap, OSS checklist, AGENTS/CLAUDE.
- [x] Update local `.codex/config.toml` (project) to **HTTP-only** MCP for Hylla.

## Progress Log

- 2026-02-02: Worklog created; decisions captured.
- 2026-02-02: Config discovery now targets `.hylla/config.toml` + XDG global path; example config moved to `.hylla/config.example.toml`; Justfile + tests updated.
- 2026-02-02: Hybrid search + dedupe metadata implementation added (keyword/vector/hybrid), with new tests for dedupe + hybrid flow.
- 2026-02-02: Docs updated for HTTP-only MCP + XDG config paths; local `.codex/config.toml` switched to HTTP-only.
- 2026-02-02: MCP CLI default transport switched to Streamable HTTP; default listen port set to :8090.
- 2026-02-02: Migrated local `hylla.toml.local` into `.hylla/config.toml` (gitignored).
- 2026-02-02: Stdio transport removed from MCP CLI; added `just mcp-dev` + package test recipes.

## Research Notes

- MCP transports (stdio + streamable HTTP) and client guidance verified via spec docs.
- Codex config format verified (web_search setting placement/values).

## Search Aggregation Details

- **Sources:** `keyword`, `vector` (hybrid tool runs both when requested/inferred).
- **Dedup metadata (per node):**
  - `sources`: count per search source (e.g., `{"keyword":1,"vector":1}`).
  - `ranks`: best (lowest) rank per source.
  - `score`: sum of per-source scores where each score is `(limit - rank + 1)`.
  - `total_hits`: total source hits merged into the node.
- **Dedup behavior:** unique IDs only; `deduped = total_hits - unique_nodes`.
- **Ordering:** sort by `score` desc, then `total_hits` desc, then `id` asc.
