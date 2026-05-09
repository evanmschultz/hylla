# DROP_2 — Droplet 2.1 Build QA Proof

## Droplet 2.1 — Round 1

## Verdict

`pass-with-revisions`

The deliverables substantively support the SKETCH §5.1 brief and the §7.3 / §7.12 / §7.13 sentinels — every surface family has its own section, every per-surface row carries non-stub content for name + I/O contract + capability + scope-binding, every config field has a stable §7.13 anchor, and the Hylla Feedback section is well-formed. Two factual errors and two §7.8(b) allow-list candidates were found that should be corrected or routed before SPEC synthesis.

## Findings

### 1. **HIGH — `internal/adapters/parser/treesitter/` description is factually inverted**

- **Severity**: HIGH (load-bearing factual error that the SPEC will inherit if not corrected).
- **Where**: `RESEARCH_HYLLA_INVENTORY.md:398` and `BUILDER_WORKLOG_2.1.md:80`.
- **Claim made**: *"Quirk: despite the package name, today the parser is Go-AST-based not tree-sitter (file `internal/adapters/parser/treesitter/`); the rebuild's polyglot axis hinges on this package growing real grammar coverage."* The worklog likewise states *"`internal/adapters/parser/treesitter/` package is named tree-sitter but the parser is Go-AST today."*
- **Evidence**: `internal/adapters/parser/treesitter/parser.go:1-50` actually imports `github.com/tree-sitter/go-tree-sitter` and `github.com/tree-sitter/tree-sitter-go/bindings/go`, constructs `tree_sitter.NewParser()`, calls `parser.SetLanguage(tree_sitter.NewLanguage(tree_sitter_go.Language()))`, parses with `parser.Parse(content, nil)`, and walks `tree.RootNode()` / `NamedChild` / `Kind() == "package_clause"` etc. (`internal/adapters/parser/treesitter/parser.go:11-141`). This is real tree-sitter, not Go's `go/ast` stdlib. The package docstring even says `// Package treesitter implements the parser port using Tree-sitter.`.
- **What's actually true**: the parser uses tree-sitter (correctly named) but only registers the Go grammar today (`tree_sitter_go.Language()`). The polyglot-axis critique is valid — it's monolingual today — but the framing must be "tree-sitter, Go-grammar-only today" rather than "Go-AST-based not tree-sitter." The two claims have different rebuild implications: the latter implies a parser-engine swap; the former implies a grammar-registration extension.
- **Recommendation**: replace the inverted claim with the correct one in both files. Suggested wording for `RESEARCH_HYLLA_INVENTORY.md:398`: *"Quirk: today the parser uses tree-sitter (`github.com/tree-sitter/go-tree-sitter`) but only registers the Go grammar (`tree_sitter_go.Language()`); the rebuild's polyglot axis hinges on this package growing additional grammar registrations and a language-agnostic DTO model."* Mirror the correction in `BUILDER_WORKLOG_2.1.md:80`. Also update the Go-DTO-coupling note around `LSPPort` / `ParserPort` (line 270, 276) to make clear the coupling is at the **DTO** layer (`internal/lang/go`), not the parser-engine layer.

### 2. **MEDIUM — `composite_log_buffer.go` cited as a `work` screen source but does not exist**

- **Severity**: MEDIUM (broken file:line citation; the rebuild's research substrate must be accurate).
- **Where**: `RESEARCH_HYLLA_INVENTORY.md:178` (table row for `work`).
- **Claim made**: row reads *"`work` | `internal/cli/tui/work_screen.go` | live process log buffer (`composite_log_buffer.go`); progress events from `core.ProgressUpdate` | `read` (display surface for in-flight ingest)"*.
- **Evidence**: `internal/cli/tui/work_screen.go` exists (verified by `ls`) and defines `workScreen` with fields `title / message / spinner / work / done / finished` (`internal/cli/tui/work_screen.go:13-20`). However, the file `internal/cli/tui/composite_log_buffer.go` does NOT exist in the repo (`ls /Users/evanschultz/Documents/Code/hylla/hylla/main/internal/cli/tui/composite_log_buffer.go` → "No such file or directory"). Furthermore, `workScreen` does not consume a log buffer at all — its public state is `title / message / spinner / work-fn / done-channel`, i.e. a generic spinner-with-work-fn pattern, not a process-log surface.
- **Recommendation**: correct the row. The actual `work` screen consumes a `work func() (tea.Cmd, error)` callback + spinner; not a log buffer. Suggested replacement: *"`work` | `internal/cli/tui/work_screen.go` | spinner state + work callback (`work func() (tea.Cmd, error)`); reports completion via `workDoneMsg{err, next}` | `read` (display surface for in-flight async work)"*. Drop the `composite_log_buffer.go` and `core.ProgressUpdate` references unless a different screen actually consumes them; if so, surface that screen separately.

### 3. **LOW — `[Vv]2` allow-list candidates: third-party version references**

- **Severity**: LOW (legitimate factual references; the §7.8(b) allow-list as written doesn't explicitly cover them).
- **Where**: 
  - `RESEARCH_HYLLA_INVENTORY.md:537` — *"GoReleaser v2 release-distribution config"*.
  - `RESEARCH_HYLLA_INVENTORY.md:549` — *"`golangci-lint` v2 schema"*.
  - `RESEARCH_HYLLA_INVENTORY.md:574` — *"resources/schema/dgraph_v25.dql"* and surrounding text *"canonical Dgraph v25 schema"*.
  - `RESEARCH_HYLLA_INVENTORY.md:594` — *"Dgraph v25-specific syntax"*.
- **Why a finding**: SKETCH §7.8(a) banned-pattern grep is `[Vv]2` case-insensitive across `main/SPEC.md` + `workflow/drops/DROP_2_HYLLA_SPEC/` — these matches will trip it. The §7.8(b) allow-list explicitly names *"planning-doc verbatim quotes; sketch-QA file body that names the forbidden phrases as a rule statement; `hylla-architecture.md §6.3` "0.x.y forever" semver context"* — third-party tool version references (GoReleaser v2, golangci-lint v2, Dgraph v25) are NOT explicitly enumerated.
- **Evidence**: these are factually correct references to third-party tool / schema versions, not framing of Hylla as a successor product. They are the actual filenames / config-schema versions in committed code: `.goreleaser.yml` is GoReleaser v2 schema; `.golangci.yml` is golangci-lint v2 schema; `resources/schema/dgraph_v25.dql` is the literal filename.
- **Recommendation**: route this to dev for §7.8(b) allow-list expansion before SPEC synthesis. Two viable paths: (a) expand the allow-list to include "third-party tool/schema version references where the version IS the literal filename or schema-version identifier" — this is the right call IMO and the Hylla-as-successor concern doesn't apply; (b) reword these references to elide the version (e.g. "GoReleaser release-distribution config" without the v2). Path (a) is cleaner because the file is literally named `dgraph_v25.dql`.

### 4. **LOW — partial `[graphs.<key>]` field count drift between primary deliverable and CONFIG sub-file**

- **Severity**: LOW (internal consistency between the primary index and the sub-file).
- **Where**: `RESEARCH_HYLLA_INVENTORY_CONFIG.md:34-46` (`[graphs.<key>]` table) lists 5 fields: `backend`, `addr`, `base_url`, `auth_env`, `graph_dir`. Then line 193 says *"`[graphs.<key>]`: 5 fields per entry."* The primary deliverable doesn't enumerate `[graphs.*]` field detail (correctly delegates).
- **Why a finding**: the §7.13 sentinel will grep this list against `SPEC.md §3` per-field labels. If `core.GraphConfig` has additional fields (e.g. registry-key, default-flag) that exist in source but aren't in the table, the sentinel could miss them. I did not exhaustively verify `core.GraphConfig` field-count against `internal/core/config.go`; the deliverable's count is plausible but unverified by me here.
- **Recommendation**: spot-check `core.GraphConfig` struct definition at `internal/core/config.go` and confirm the 5-field count is exhaustive (or list the missing ones). If exhaustive, this row passes; if not, add the missing fields. This is bookkeeping completeness, not a structural bug.

## Spot-check verifications (passes)

These checks confirm the deliverable is substantively correct:

- **P1 (8 surface families present)**: PASS. All eight `## (a)` through `## (h)` headings are present in `RESEARCH_HYLLA_INVENTORY.md` lines 21, 96, 145, 192, 293, 443, 487, 532.
- **P2 (per-surface 4 sub-fields, non-stub)**: PASS for spot-checked surfaces. `hylla.ingest` (MCP, line 118): name + full input schema + scope-binding (artifact + graph) + capability `ingest` — substantive content with handler ref `mcp_tools.go:187`. `chat` (TUI, line 170): name + full state list + scope-binding (process + artifact) + capability `read` — substantive. `StoragePort.WriteStructural` (port, line 217): full method signature + scope-binding (artifact-scoped) + capability `mutation` — substantive. `mage check` (line 497): description + capability + scope + default-target callout — substantive. `--transport` MCP CLI flag (`RESEARCH_HYLLA_INVENTORY_CLI.md:127`): full type + default + notes — substantive.
- **P3 (§7.13 config anchors)**: PASS. `RESEARCH_HYLLA_INVENTORY_CONFIG.md` enumerates every TOML section (`[dgraph]` through `[tui]`) in tables with TOML tag + Go type + default + env override + note. Synthetic / non-TOML config (HYLLA_SCHEMA_PATH, HYLLA_LLM_SCOPE, HYLLA_CONFIG_HOME, ConfigMeta) called out separately. Total scalar config knob count = 77 — explicit anchor for the §7.13 sentinel.
- **P4 (16 MCP tools, not 15)**: PASS. Verified directly against `internal/cli/mcp_tools.go:20-211 registerTools` — counted 16 `server.AddTool(mcp.NewTool(...))` calls at lines 24, 28, 33, 46, 56, 63, 69, 77, 85, 112, 131, 148, 161, 175, 187, 208. Tool names: `hylla.graph.list`, `hylla.config.refresh`, `hylla.dql.query`, `hylla.artifact.overview`, `hylla.artifact.metadata`, `hylla.artifact.list`, `hylla.run.list`, `hylla.run.get`, `hylla.search`, `hylla.search.keyword`, `hylla.search.vector`, `hylla.refs.find`, `hylla.graph.nav`, `hylla.node.full`, `hylla.ingest`, `hylla.task.get`. The deliverable's 16-tool list matches exactly. The drift from SKETCH §3.5's "15 tools" claim is real and correctly flagged in the deliverable.
- **P6 (HTTP MCP transport flag)**: PASS. `internal/cli/commands.go:293` literally reads `cmd.Flags().String("transport", "streamablehttp", "MCP transport (streamablehttp)")` — the help text pins one transport value. Confirmed at `RESEARCH_HYLLA_INVENTORY.md:71` and `RESEARCH_HYLLA_INVENTORY_CLI.md:127`. The "no HTTP MCP" rebuild invariant correctly targets this surface.
- **P7 (`mage checkLive` referenced in CI but absent from `mage -l`)**: PASS. `mage -l` output shows 17 targets with no `checkLive`; `.github/workflows/ci.yml` lines 207 and 305 invoke `mage checkLive` in `llm-provider-live` and `llm-mcp-live` jobs. The deliverable correctly flags this at `RESEARCH_HYLLA_INVENTORY.md:528` and `:568`.
- **P8 (successor-framing audit, own-prose)**: PASS for own-prose Hylla framing. The deliverables consistently use "rebuild" / "the rebuild's polyglot axis" / "the rebuild should consider…". No "v2 of Hylla" / "next-gen" / "successor" / "Mark II" / "second iteration" / "Hylla 2" framing in own-prose. The `[Vv]2` regex matches in finding 3 are third-party tool versions, not Hylla product framing.
- **P9 (§7.3 sentinel feasibility — surface names grep-matchable)**: PASS. Spot-checked 10 surface anchors:
  1. `hylla inspect` — table row at `RESEARCH_HYLLA_INVENTORY.md:48`.
  2. `hylla.search.keyword` — table row at `RESEARCH_HYLLA_INVENTORY.md:113`.
  3. `chat` (TUI screen) — table row at `RESEARCH_HYLLA_INVENTORY.md:170`.
  4. `StoragePort.InstallSchema` — `### StoragePort` heading + bullet at `:198, :216`.
  5. `LedgerPort.CreateTasks` — `### LedgerPort` heading + bullet at `:242-244`.
  6. `mage check` — table row at `:497`.
  7. `mage dgraph:start` — table row at `:515`.
  8. `tui.DgraphUnavailableError` — `### Exported typed errors` bullet at `:449`.
  9. `.goreleaser.yml` — `### .goreleaser.yml` heading at `:534`.
  10. `dgraph_v25.dql` — `### resources/schema/dgraph_v25.dql` heading at `:574`.
  Each is a stable, unique substring that the §7.3 per-surface sentinel grep can target.
- **P10 (§7.12 sentinel feasibility — research-MD heading stability)**: PASS. The primary deliverable's section headings are stable, descriptive, distinct: `## (a) CLI subcommands…` through `## (h) Non-Go contract artifacts`, plus sub-headings (`### Global flags`, `### Subcommand index`, `### Per-screen contract`, etc.). The sub-files use `## hylla <subcommand>` sections (CLI) and `## [<config-section>]` sections (config) — all greppable, all unique within their files.
- **P11 (non-Go family (h) handling)**: PASS. The Hylla Feedback section in `BUILDER_WORKLOG_2.1.md:134` explicitly states *"Family (h) used Read/Grep/Glob directly per the project CLAUDE.md rule 3 — Hylla MCP is out of scope for non-Go and was not queried against (h). No miss recorded for non-Go families."* No Hylla queries against family (h) appear in the worklog's miss list.
- **P12 (Hylla feedback completeness)**: PASS. `BUILDER_WORKLOG_2.1.md:92-134` reports 9 queries (3 misses + 5 clean + 1 partial-miss merged into the 3 miss count). Each miss has the four required fields: Query / Missed because / Worked via / Suggestion. Net assessment paragraph at line 126 routes the misses into Hylla weakness vs. missing-feature vs. correct-null-result categories. Format matches `CLAUDE.md` § "Hylla Query Hygiene".

## Summary

The three research deliverables substantively meet the SKETCH §5.1 brief. The §7.3 per-surface sentinel will grep cleanly against the 8 surface families' contents; the §7.12 research-MD coverage sentinel will grep cleanly against stable section headings; the §7.13 config-field migration anchors are present in `RESEARCH_HYLLA_INVENTORY_CONFIG.md` with a 77-knob count summary. The MCP tool drift (15 → 16) and the HTTP transport / `mage checkLive` quirks are correctly flagged. Hylla Feedback is well-formed.

Two factual corrections (Findings 1, 2) must land before orch authors `main/SPEC.md` — the inverted tree-sitter claim is high-priority because the SPEC's polyglot-ingestion §6 will inherit it. Two low-severity items (Findings 3, 4) route to dev for allow-list expansion / completeness spot-check.

**Verdict: `pass-with-revisions`**. Findings 1 and 2 must be fixed (surgical edits to two files); Findings 3 and 4 should be routed to dev.

## Hylla Feedback

### Miss 1 — vector / hybrid search by Go symbol literal

- **Query**: `hylla_search_keyword query="registerTools mcp tools AddTool" fields=["content"] artifact_ref=github.com/evanmschultz/hylla@main limit=5`.
- **Missed because**: keyword search on `content` ranked unrelated structs (`MCPConfig`, `ChatConfig`, `DefaultConfig`) above the actual `registerTools` block in `internal/cli/mcp_tools.go`. The function literally has 16 `server.AddTool(mcp.NewTool(...))` calls but Hylla's tokenizer apparently matches on the dotted form somewhere unhelpful.
- **Worked via**: direct `Read` of `internal/cli/mcp_tools.go` (lines 1-300) — saw all 16 `server.AddTool(mcp.NewTool("hylla.<name>",` registrations directly.
- **Suggestion**: matches the builder's Miss 1 from `BUILDER_WORKLOG_2.1.md` — phrase queries on `content` underperform when the tokens are common Go symbols. A name-pattern axis (`name_match=registerTools`) would have surfaced the right block immediately.

### Miss 2 — none for the QA proof pass beyond Miss 1

The two `hylla_search_keyword` calls I ran during this review (`registerTools mcp tools AddTool`, `treesitter parser ast NewParser`) — the first missed (Miss 1 above), the second hit cleanly (surfaced `internal/adapters/parser/treesitter/New` at rank 5 with the docstring *"New constructs a Tree-sitter parser adapter"*, which directly disproved the deliverable's "Go-AST" claim and produced Finding 1). Net: 1 miss / 1 clean over a 2-query review pass — better signal than a typical inventory pass because I was spot-checking specific symbol claims rather than enumerating broad surfaces.

The builder's Hylla Feedback section in `BUILDER_WORKLOG_2.1.md` carries the broader research-pass feedback (3 misses / 5 clean across 9 queries). Aggregating this review's 1 miss with the builder's 3 misses gives Drop 2.1 a total of 4 misses for the orch's drop-end `HYLLA_FEEDBACK.md` rollup.
