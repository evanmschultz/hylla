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

---

## Droplet 2.1 — Round 2

## Verdict

`pass` — every Round 1 finding is meaningfully mitigated against committed source, and Round 2's edits introduce no new proof issues. Deliverables are ready for downstream §7.13 carry-forward / redesign / drop classification in `SPEC.md §3`.

## Part A — Round 1 mitigation verification

Per Round 1 finding, status with line cite into the Round 2 deliverable + cross-check against committed source.

### A1. Proof F1.1 — tree-sitter inversion (HIGH)

- **Status**: `mitigated`.
- **Round 2 edit**: `RESEARCH_HYLLA_INVENTORY.md:401`, `internal/adapters/parser/treesitter` bullet under family (e). New phrasing: *"The parser is genuinely **tree-sitter today** — `internal/adapters/parser/treesitter/parser.go:11-14` imports `github.com/tree-sitter/go-tree-sitter` + `github.com/tree-sitter/tree-sitter-go/bindings/go`, calls `tree_sitter.NewParser()` and walks `tree.RootNode()` (`parser.go:34-47`). What it is **not** today is polyglot: only the Go grammar is registered, and the parser emits `internal/lang/go.File` DTOs (Go-specific shape) rather than language-neutral parse-result DTOs. The rebuild's polyglot axis therefore hinges on (1) registering additional tree-sitter grammars, and (2) replacing the Go-DTO output with a language-neutral DTO model — **not** an engine swap."*
- **Source cross-check**: `internal/adapters/parser/treesitter/parser.go:1-50` confirms the imports (tree-sitter + tree-sitter-go bindings, `parser.go:12-13`), the package docstring (`// Package treesitter implements the parser port using Tree-sitter.`), `tree_sitter.NewParser()` at `:34`, `parser.SetLanguage(tree_sitter.NewLanguage(tree_sitter_go.Language()))` at `:36`, `tree.RootNode()` at `:47`. Round 2's claim is correct; the original Round 1 "Go-AST not tree-sitter" framing has been replaced. Also note the LSPPort / ParserPort coupling commentary at `:270, :276` already cited the `internal/lang/go` DTO shape as the coupling axis, which is consistent with the corrected framing.

### A2. Proof F1.2 — `work` screen public-state row wrong (MED)

- **Status**: `mitigated`.
- **Round 2 edit**: `RESEARCH_HYLLA_INVENTORY.md:178`, `work` row in the per-screen contract table. New phrasing: *"`title`, `message`, `spinner` (`bubbles/spinner.Model`), `work func() (tea.Cmd, error)`, `done chan workDoneMsg`, `finished bool` (`work_screen.go:13-20`); spinner-driven async work display | `read` (display surface for in-flight async tasks)"*.
- **Source cross-check**: `internal/cli/tui/work_screen.go:13-20` shows exactly the 6 fields claimed (`title string`, `message string`, `spinner spinner.Model`, `work func() (tea.Cmd, error)`, `done chan workDoneMsg`, `finished bool`). The fictitious `composite_log_buffer.go` and `core.ProgressUpdate` references are gone. Capability classification corrected from "in-flight ingest" to "in-flight async tasks" which matches the generic spinner-with-work-fn pattern.

### A3. Falsification CE-1 — `mage -l` count (HIGH)

- **Status**: `mitigated`.
- **Round 2 edit**: `RESEARCH_HYLLA_INVENTORY.md:492`, family (g) intro: *"**19 targets total**: 9 unnamespaced top-level targets, 2 `ui:*` namespaced targets, and 8 `dgraph:*` namespaced targets."* Top-level table at `:494-507` (9 rows: bootstrap/build/check/checkPkg/dev/fix/inspect/install/integration), `ui:*` table at `:508-513` (2 rows: ui:golden/ui:vhs), `dgraph:*` table at `:515-528` (8 rows).
- **Source cross-check**: live `mage -l` output (run during this review): 9 unnamespaced (`bootstrap`, `build`, `check*`, `checkPkg`, `dev`, `fix`, `inspect`, `install`, `integration`) + 2 `ui:*` (`golden`, `vhs`) + 8 `dgraph:*` (`clean`, `destroy`, `help`, `list`, `logs`, `reset`, `start`, `stop`) = **19 total**. Matches Round 2 exactly. Round 1's "17 targets total / 7-target dgraph:*" prose is replaced. Round 1 falsification said "11 + 8 = 19"; Round 2 says "9 + 2 + 8 = 19". Round 2 is the correct namespace split because `mage -l` lists `ui:*` as a namespace (ui:golden, ui:vhs) — the falsification reviewer's "11 top-level" lumped the two `ui:*` into top-level. Both totals are 19; Round 2's namespace breakdown is more precise.

### A4. Falsification CE-2 — fictitious CLI subcommands (HIGH)

- **Status**: `mitigated`.
- **Round 2 edit**: `RESEARCH_HYLLA_INVENTORY.md:46-66`, Subcommand Index table now ends at `dgraph logs` (`dgraph_command.go:137`); no `dgraph reset` / `dgraph clean` rows present. Lines 58-62 give correct line numbers (start :87, stop :105, destroy :121, logs :137). Clarifying paragraph at `:64` reads: *"Note: only **5** subcommands (`list / start / stop / destroy / logs`) are registered on the `hylla dgraph` Cobra tree (`internal/cli/dgraph_command.go:153 cmd.AddCommand(...)`). The mage `dgraph:*` namespace additionally exposes `reset`, `clean`, and `help` targets — those are **mage-only** and have no CLI subcommand peer (see family (g))."* Sub-file `RESEARCH_HYLLA_INVENTORY_CLI.md:200-252` has 5 subsections (`list`, `start`, `stop`, `destroy`, `logs`) with the correct line numbers; no `reset` / `clean` subsections.
- **Source cross-check**: `internal/cli/dgraph_command.go:153` reads `cmd.AddCommand(listCmd, startCmd, stopCmd, destroyCmd, logsCmd)` — exactly 5 subcommands. `listCmd` declared at `:72`, `startCmd` at `:87`, `stopCmd` at `:105`, `destroyCmd` at `:121`, `logsCmd` at `:137`. All 4 line numbers cited in Round 2 deliverable are correct (B4 below). No `resetCmd` or `cleanCmd` defined anywhere in the file. Mitigation holds.

### A5. Falsification CE-3 — missing `core.ArtifactUpdatePolicy` family (MED)

- **Status**: `mitigated`.
- **Round 2 edit**: `RESEARCH_HYLLA_INVENTORY.md:353-355`, three new bullets appended to family (e) `internal/core` selected types list: (i) `ArtifactUpdatePolicy` struct with field list + Clone/Validate methods + line range `:37-44`; (ii) `ArtifactUpdateMode*` constants (3 values, line range `:13-19`, with literal string values `"stable_release"`, `"floating_branch"`, `"pinned"`); (iii) `ArtifactUpdateSelectorKind*` constants (5 values, line range `:25-35`, with literal string values `"release"`, `"version_tag"`, `"prerelease_tag"`, `"branch_head"`, `"commit"`).
- **Source cross-check**: `internal/core/update_policy.go:9-77` confirms — `ArtifactUpdateMode` declared at `:10`, 3 constants at `:13-19` with the exact strings, `ArtifactUpdateSelectorKind` at `:22`, 5 constants at `:24-35` with the exact strings, struct at `:37-44` with 5 JSON-tagged fields (`Mode`, `SelectorKind`, `SelectorValue`, `TrackedBranch`, `AllowPrerelease`), `Clone` at `:47`, `Validate` at `:58`. Constant identifiers and string values in Round 2 match source exactly (B3 below verifies spelling).

### A6. Falsification CE-4 — missing non-Go artifacts (MED)

- **Status**: `mitigated`.
- **Round 2 edit**: `RESEARCH_HYLLA_INVENTORY.md:605-633`, five new subsections appended to family (h):
  - `### resources/llm/model_pricing.json` (:605-609) — embedded JSON pricing catalog (~23 kB), capability `read`, scope-binding process-scoped, quirk re schema-implicit provider keying.
  - `### resources/llm/structured_models.json` (:611-615) — embedded structured-model allowlist (~25 kB), `read`, process-scoped, quirk re fail-closed structured-model guard.
  - `### resources/prompts/blocks/*.tmpl` (:617-623) — 10 block-kind templates enumerated, `read`, process-scoped, quirk re 1:1 enum-to-file coupling.
  - `### resources/prompts/repair_summary.tmpl` (:625-627) — single repair template (~1.3 kB), `read`, process-scoped.
  - `### internal/cli/config.default.toml` (:629-633) — embedded TOML first-run seed (~5.2 kB), `mutation` (filesystem write on first run), filesystem-scoped, quirk re drift with `.hylla/config.example.toml`.
- **Source cross-check (filesystem)**: `ls -la` confirms all five paths exist with sizes that match Round 2's claims:
  - `resources/llm/model_pricing.json` — 23,043 bytes (matches "~23 kB").
  - `resources/llm/structured_models.json` — 25,265 bytes (matches "~25 kB").
  - `resources/prompts/blocks/` — 10 .tmpl files (`const`, `func`, `generic_func`, `generic_type`, `init`, `interface`, `method`, `struct`, `type_alias`, `var`), each ~2.5 kB. Exhaustive set matches the deliverable's enumeration exactly.
  - `resources/prompts/repair_summary.tmpl` — 1,322 bytes (matches "~1.3 kB").
  - `internal/cli/config.default.toml` — 5,224 bytes (matches "~5.2 kB").
- All 5 entries follow the (h) family shape (capability + scope-binding + behavioral quirk).

### A7. Falsification CE-5 — worklog Hylla-feedback arithmetic (LOW)

- **Status**: `mitigated`.
- **Round 2 edit**: `BUILDER_WORKLOG_2.1.md:144-146`, "Round 1 worklog stat correction" subsection at the top of Round 2: *"Round 1 line 127 said 'Hylla MCP saved time in 5 of 8 query attempts'; the correct count is 6 of 9."* Builder explicitly chose to leave Round 1 prose intact and add the correction in the Round 2 section to preserve audit-trail integrity.
- **Cross-check**: Round 1 §"Hylla MCP queries run" (lines 42-50) does enumerate 9 numbered queries; misses are #1, #7, #9; that's 9 - 3 = 6 saved-time queries against 9 attempts. The corrected count is right; the Round 2 placement (Round 2 section rather than in-place rewrite of Round 1 prose) matches the audit-trail rule from `WORKFLOW.md`.

### A8. Proof F1.3 — third-party `[Vv]2` allow-list extension (LOW)

- **Status**: `mitigated` (handled per spawn-brief instruction: documented in worklog rather than rephrased in deliverable).
- **Round 2 edit**: `BUILDER_WORKLOG_2.1.md:220-228`, new "## Allow-list extensions for closeout review" subsection enumerates the 5 allow-list candidates with citation locations: `GoReleaser v2`, `golangci-lint v2`, `Dgraph v25`, `dgraph_v25.dql`, `dgraph/standalone:v25.x` / `dgraph/standalone:v25.1.0`. Each is tagged as a third-party / filename reference, not own-prose Hylla framing.
- **Cross-check**: the spawn-brief explicitly directed "document the allow-list extension in BUILDER_WORKLOG_2.1.md Round 2 section per the brief's instruction (rather than rephrasing the deliverable)." Round 2 followed this exactly. Per the system-reminder paradigm-override at the top of this proof spawn, the orchestrator has now extended the allow-list to cover these third-party + filename refs, and will roll the entries into `CLOSEOUT.md` at drop close. Mitigation holds.

### A9. Proof F1.4 — `[graphs.<key>]` field count spot-check (LOW)

- **Status**: `mitigated` (no edit required; spot-check passes).
- **Round 2 evidence**: builder reports "no edits required" — `RESEARCH_HYLLA_INVENTORY_CONFIG.md:34-46` already lists exactly 5 fields: `backend`, `addr`, `base_url`, `auth_env`, `graph_dir`.
- **Source cross-check**: `internal/core/config.go:87-98` defines `GraphConfig` with exactly 5 fields: `Backend` (`backend`), `Addr` (`addr`), `BaseURL` (`base_url`), `AuthEnv` (`auth_env`), `GraphDir` (`graph_dir`). Field count summary at `:193` of the CONFIG sub-file (*"`[graphs.<key>]`: 5 fields per entry"*) is correct. Spot-check passes — no edit needed; Round 2's "no-op on this finding" is the right call.

**Part A status counts**: 9 of 9 mitigated; 0 partial; 0 not addressed; 0 paper-over.

## Part B — New issues in Round 2

Audit of Round 2's edits for newly-introduced proof issues, against the source and against deliverable internal consistency.

### B1. Top-level + `ui:*` + `dgraph:*` enumeration completeness against live `mage -l`

- **Verdict**: pass. Round 2 lists 9 unnamespaced targets (`bootstrap`, `build`, `check`, `checkPkg`, `dev`, `fix`, `inspect`, `install`, `integration`), 2 `ui:*` (`ui:golden`, `ui:vhs`), and 8 `dgraph:*` (`clean`, `destroy`, `help`, `list`, `logs`, `reset`, `start`, `stop`). Live `mage -l` matches set-equal. No new omissions or duplications.

### B2. Family (h) non-Go artifact entries — non-stub per family shape

- **Verdict**: pass. Each of the 5 new subsections includes (i) a one-paragraph description of capability + load semantics, (ii) a capability classification (`read` x4, `mutation` x1), (iii) scope-binding (process-scoped x4, filesystem-scoped x1), (iv) at least one behavioral quirk for the rebuild (schema-implicit pricing keys; fail-closed structured guard; 1:1 enum-to-file coupling; first-run side-effect drift with `.hylla/config.example.toml`). Shape matches the existing family (h) entries (`.goreleaser.yml`, `.golangci.yml`, etc).

### B3. CE-3 fix — `ArtifactUpdate*` constant spelling

- **Verdict**: pass. Cross-check Round 2 deliverable line 354 (mode constants) against `update_policy.go:13-18`: `ArtifactUpdateModeStableRelease` ↔ `:14`, `ArtifactUpdateModeFloatingBranch` ↔ `:16`, `ArtifactUpdateModePinned` ↔ `:18`. String values `"stable_release"`, `"floating_branch"`, `"pinned"` match `:14, :16, :18` exactly. Cross-check line 355 (selector-kind constants) against `:25-35`: `ArtifactUpdateSelectorKindRelease` ↔ `:26` (`"release"`), `ArtifactUpdateSelectorKindVersionTag` ↔ `:28` (`"version_tag"`), `ArtifactUpdateSelectorKindPrereleaseTag` ↔ `:30` (`"prerelease_tag"`), `ArtifactUpdateSelectorKindBranchHead` ↔ `:32` (`"branch_head"`), `ArtifactUpdateSelectorKindCommit` ↔ `:34` (`"commit"`). All 8 constant identifiers + 8 string values match source exactly.

### B4. CE-2 fix — dgraph subcommand line numbers

- **Verdict**: pass. Round 2's per-subcommand line numbers in `RESEARCH_HYLLA_INVENTORY.md:58-62` map to `internal/cli/dgraph_command.go`:
  - `dgraph list` cited as `:72` — source: `listCmd := &cobra.Command{` at `:72`. Match.
  - `dgraph start` cited as `:87` — source: `startCmd := &cobra.Command{` at `:87`. Match.
  - `dgraph stop` cited as `:105` — source: `stopCmd := &cobra.Command{` at `:105`. Match.
  - `dgraph destroy` cited as `:121` — source: `destroyCmd := &cobra.Command{` at `:121`. Match.
  - `dgraph logs` cited as `:137` — source: `logsCmd := &cobra.Command{` at `:137`. Match.
  - `cmd.AddCommand(...)` cited as `:153` — source confirms exactly. Match.
- All five line cites correct.

### B5. Successor-framing audit on Round 2 own-prose edits

- **Verdict**: pass. Re-reading the Round 2 deliverable edits (tree-sitter bullet at `:401`, work_screen row at `:178`, family (g) intro/tables `:492-528`, subcommand index `:46-66`, family (e) policy bullets `:353-355`, family (h) new subsections `:605-633`, sub-file CLI corrections at `:200-252`, CONFIG sub-file no-op): no banned own-prose tokens (`v2`, `version 2`, `next-gen`, `successor`, `Mark II`, `revision 2`, etc) introduced. Third-party + filename hits (`GoReleaser v2`, `golangci-lint v2`, `Dgraph v25`, `dgraph_v25.dql`, `dgraph/standalone:v25.x`, `v25.1.0`) are the same allow-list candidates already enumerated in A8 — no new ones added. Hylla framing throughout Round 2 stays "rebuild" / "polyglot axis" / "the rebuild's …" — consistent with §7.8.

### B6. Round 1 prose left intact — could stale claims mislead a literal reader?

- **Verdict**: pass. Audit candidates:
  - Round 1 BUILDER_WORKLOG_2.1.md `:80` ("`internal/adapters/parser/treesitter/` package is named tree-sitter but the parser is Go-AST today.") — Round 2 worklog explicitly addresses this at `:151-153` under "Proof Finding 1.1 — tree-sitter parser claim was inverted (HIGH)" with the corrected framing and source-line evidence. The Round 1 line stays in the worklog as an audit-trail entry. A literal reader following the worklog top-to-bottom hits the Round 2 correction immediately after Round 1 reviewer findings — the chronological structure plus explicit "## Findings applied" subsection makes the audit-trail-vs-current-truth distinction obvious.
  - Round 1 BUILDER_WORKLOG_2.1.md `:127` ("5 of 8 query attempts") — Round 2 worklog `:144-146` under "Round 1 worklog stat correction" explicitly addresses this with the corrected count. Round 1 line stays as audit-trail.
  - The actual deliverables (`RESEARCH_HYLLA_INVENTORY.md`, `RESEARCH_HYLLA_INVENTORY_CLI.md`, `RESEARCH_HYLLA_INVENTORY_CONFIG.md`) had Round 2's edits applied **in place** rather than appended (the deliverables are the source of truth that downstream `SPEC.md §7.13` consumes). The worklog-vs-deliverable split is correct: deliverables are the load-bearing artifact (rewritten in place), worklog is the audit-trail (Round 1 prose preserved + Round 2 corrections appended). A literal SPEC author reading the deliverable cannot stumble on a stale Round 1 claim because the deliverables themselves were rewritten.
- No misleading-stale-claim risk identified.

### B7. Any unaddressed Round 1 finding?

- **Verdict**: pass (none). Part A above covers every Round 1 finding (4 proof findings F1.1–F1.4, 5 falsification counterexamples CE-1–CE-5). Each has `mitigated` status with line-cited evidence. Round 1 falsification verdict listed `2H/2M/1L` (5 counterexamples); Round 1 proof verdict listed `1H/1M/2L` (4 findings); 9 total findings, 9 addressed. No outstanding work.

**Part B count by severity**: 0 HIGH / 0 MEDIUM / 0 LOW = **zero new proof issues**. Round 2 is cleaner than Round 1.

## Summary

Round 2 mitigates all 9 Round 1 findings against committed source, with line-cited evidence for each, and introduces no new proof issues. The HIGH-severity factual errors (tree-sitter inversion, fictitious CLI subcommands, wrong mage-target count) are corrected with the right framing (tree-sitter today, polyglot axis = grammar registration + DTO model not engine swap; CLI surface = 5 subcommands, mage `dgraph:*` namespace = 8 targets; total = 19 with 9 + 2 + 8 namespace breakdown). The MED-severity scope omissions (`core.ArtifactUpdatePolicy` family + 8 enum constants; 5 non-Go contract artifacts) are added with full per-entry shape matching the existing family conventions. The LOW-severity items (allow-list extensions, worklog stat correction, `[graphs.<key>]` spot-check) are handled correctly per the spawn-brief instructions and the audit-trail rule.

The deliverables now substantively support `SKETCH.md §7.3` (per-surface sentinel), `§7.12` (research-MD coverage sentinel), and `§7.13` (carry-forward / redesign / drop classification anchors). Audit-trail integrity preserved: Round 1 prose stays in `BUILDER_WORKLOG_2.1.md`; Round 2 corrections appended; deliverables themselves rewritten in place.

**Verdict: `pass`**. No blocking findings. Drop 2.1 build-QA proof closes green; orch can dispatch the parallel Round 2 falsification (or aggregate with this proof verdict if both round-2 reviews close clean).

## Hylla Feedback (Round 2)

No Hylla MCP queries were run during this Round 2 proof review. All evidence is repo-local Go source (file:line cites) and direct filesystem listings. The Round 2 builder also did not run Hylla MCP (see `BUILDER_WORKLOG_2.1.md:206-207`). No new misses to record.

The Round 1 Hylla-feedback inventory in `BUILDER_WORKLOG_2.1.md:92-134` and in this file's `## Hylla Feedback` section above (1 miss / 1 clean from the Round 1 proof pass) stands as the canonical drop-2.1 Hylla-feedback corpus for the orch's drop-end `HYLLA_FEEDBACK.md` rollup. With the Round 2 stat correction applied, the count is: 6 of 9 saved-time queries from the builder + 1 of 2 saved-time queries from the Round 1 proof reviewer + 2 of 4 saved-time queries from the Round 1 falsification reviewer = 9 of 15 saved-time queries across Drop 2.1; 6 misses (3 builder + 1 proof + 2 falsification) categorized as: 1 real keyword-tokenizer weakness, 1 missing name-pattern feature, 4 correct-null-result cases.
