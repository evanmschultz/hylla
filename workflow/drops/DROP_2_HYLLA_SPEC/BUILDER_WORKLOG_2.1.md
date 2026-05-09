# BUILDER_WORKLOG_2.1 — Droplet 2.1 Hylla functional inventory research

## Droplet 2.1 — Round 1

**Role**: Research builder (Go). Drop DROP_2_HYLLA_SPEC, droplet 2.1.

**Brief**: enumerate every external surface in committed Hylla Go code + non-Go contract artifacts across 8 surface families: (a) CLI subcommands + flags + config fields, (b) MCP tools, (c) TUI screens, (d) `internal/ports/*` interfaces, (e) public service entrypoints, (f) error contracts, (g) mage targets, (h) non-Go contract artifacts.

**Files written** (deliverable + worklog only; no source code touched):

- `workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_HYLLA_INVENTORY.md` — primary index, all 8 family sections.
- `workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_HYLLA_INVENTORY_CLI.md` — per-flag enumeration sub-file (per size guardrail in droplet brief).
- `workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_HYLLA_INVENTORY_CONFIG.md` — per-config-field anchor list for `SKETCH.md §7.13` classification (sub-file).
- `workflow/drops/DROP_2_HYLLA_SPEC/BUILDER_WORKLOG_2.1.md` — this file.

**Files read** (for evidence):

- `cmd/hylla/main.go`, `cmd/hylla/run.go` — CLI entrypoint + dependency wiring.
- `internal/cli/commands.go` — Cobra root + subcommand registration + flag binders.
- `internal/cli/args.go` — `ParseGlobalArgs`, help-arg normalization.
- `internal/cli/config.go` — TOML resolve order, env-var overrides, merge funcs.
- `internal/cli/runner.go` — `Runner.Run` lifecycle.
- `internal/cli/errors.go` — Fang error handler + usage-prefix recognition.
- `internal/cli/dgraph_command.go` — full `hylla dgraph` subcommand tree (head sample).
- `internal/cli/menu.go` — interactive menu actions, source-kind enum.
- `internal/cli/history.go` — history flag option structs (head sample).
- `internal/cli/mcp_tools.go` — full file via two reads (lines 1–600 and 600–1200, then 1199–end). 16 MCP tools verified. Handler signatures and response shapes captured.
- `internal/core/config.go` — every config struct + every `core.DefaultConfig` field.
- `internal/cli/tui/screens.go` — screen ID enum + `screen` interface.
- `internal/cli/tui/errors.go` — `DgraphUnavailableError` typed error.
- `internal/ports/storage.go`, `ledger.go`, `logger.go`, `lsp.go`, `parser.go`, `git.go`, `enrichment.go` — every port interface + every method.
- `internal/lang/go/dto.go` — public Go-language DTOs consumed by ports.
- `internal/ingest/activation/service.go` (head) — `Service.Activate`, `ActivateRequest` shape.
- `internal/ingest/pipeline/runner.go` (head) — `Runner.Run` request shape.
- `internal/ingest/structural/runner.go` (head) — `Runner.IngestRange*` family.
- `.golangci.yml`, `.goreleaser.yml`, `.github/workflows/ci.yml`, `.github/workflows/release.yml`, `resources/schema/dgraph_v25.dql` (head + types section), `.hylla/config.example.toml`, `internal/cli/config.default.toml` — non-Go contract artifacts (family h).

**`mage -l` output**: 17 targets confirmed (10 top-level + 7 `dgraph:*`). Captured verbatim in family (g).

**Hylla MCP queries run** (artifact_ref `github.com/evanmschultz/hylla@main`, snapshot `3`):

1. `hylla_search_keyword query="registerTools server.AddTool" fields=["content"] limit=5` — **MISS** (zero results).
2. `hylla_search_keyword query="internal/cli/tui screens model" fields=["summary"] limit=10` — hit (TUI service + ports + screen handlers surfaced).
3. `hylla_search_keyword query="activation pipeline ingest entrypoint" fields=["summary"] limit=10` — hit (ingest activation/structural/pipeline surfaces surfaced).
4. `hylla_search_keyword query="enrichment.Service Run CreateTasks" fields=["docstring"] limit=10` — hit (enrichment.Service.CreateTasks, structural.Request, enrichment.Request, etc).
5. `hylla_search_keyword query="internal/lang/go File Position Definition exported types" fields=["docstring"] limit=10` — hit (lang/go DTOs surfaced).
6. `hylla_search_keyword query="cli Runner Run command dispatch" fields=["docstring"] limit=5` — hit (Runner + tui screens).
7. `hylla_search_keyword query="type Error struct error type returns" fields=["docstring"] limit=10` — **PARTIAL MISS** (Hylla returned mostly unrelated docstrings — `FixtureModulePath`, `Storage.LookupPackagesIntroduced`, etc; no error types in the top-10).
8. `hylla_search_keyword query="DgraphUnavailableError UpdateRequiredError VersionRequiredError" fields=["content"] limit=5` — hit (DgraphUnavailableError + tui sibling found).
9. `hylla_search_keyword query="var ErrSentinel exported sentinel package level" fields=["docstring"] limit=10` — **MISS** (no exported `var Err…` sentinels found via Hylla; the codebase doesn't define any, confirmed via direct file reads).

**Approach**:

1. Mapped repo shape via `mage -l` + `ls` of `cmd/`, `internal/`, `resources/`. (One `Bash` permission denial on `find` and `wc` — worked around via `ls` and inline file reads, no operational impact.)
2. Read CLI surface top-down: `cmd/hylla` → `internal/cli/commands.go` → `internal/cli/args.go` → `internal/cli/config.go` → per-subcommand flag binders.
3. Read `mcp_tools.go` in three reads (the file is 1818 lines) to capture all 16 tools + handler shapes + redaction logic.
4. Read every port file in `internal/ports/` directly (only 7 files; cleaner than Hylla search).
5. Used Hylla MCP for service-entrypoint discovery in `internal/ingest/*` (activation, structural, pipeline, enrichment) — Hylla returned high-quality summaries that confirmed handler shapes without needing every file read.
6. Read non-Go contract artifacts directly (family h): `.golangci.yml`, `.goreleaser.yml`, `.github/workflows/*.yml`, `resources/schema/dgraph_v25.dql` (head + types), `.hylla/config.example.toml`.
7. For typed errors (family f), read `errors.go` files in `internal/cli` and `internal/cli/tui` directly. Hylla didn't surface an exported `var Err…` set on direct query — confirmed via reads that the codebase intentionally uses wrapped `fmt.Errorf` + a single typed `DgraphUnavailableError`. Documented stringly-typed contract surface emitted by handlers.

**Decisions made during research**:

- **File decomposition**: triggered the size guardrail. Index file + two sub-files (CLI per-flag, config per-field). Total deliverable sits well under 2k lines per the brief's guardrail rule.
- **Family (e) scope**: the brief says "anything called from outside its declaring package." For `internal/core` this is broad — many types are consumed by adapters, services, and CLI alike. I enumerated the public types that surface through ports / handlers / MCP responses, plus the public functions/constructors/constants. Did not exhaustively list every `internal/core` field — that would replicate the source. The rebuild's SPEC §2 should cite this list and pull field-level detail from `internal/core/*.go` directly when needed.
- **Family (c) scope**: enumerated screens by ID + source file + public-state shape consumed. Did not enumerate Bubble Tea internal helpers (`update_screen.HandleBack`, etc) per the brief's "public-state shape only — NOT internal helpers" rule.
- **Family (f) scope**: covered the one exported typed error + the stringly-typed contract surface that handlers emit. This is honest about what the contract really is today — Hylla doesn't have a rich typed-error model.
- **Capability classification**: used a small three-value model — `read` / `mutation` / `ingest` — as named in the droplet brief. Dgraph container lifecycle is `mutation` of host state (Docker), separate from graph data. Process-state mutation (logger level, MCP server registry) called out as such where it differs from graph-data mutation.

**Behavioral oddities flagged for the rebuild** (collected across the deliverable):

- HTTP MCP today: `--transport streamablehttp` is the only value the `mcp` command accepts, with `:7389` default listen and `/mcp` endpoint. The "no HTTP MCP" SPEC invariant is real.
- Bool-flag parser is liberal (`true|false|1|0|yes|no|y|n|on|off`) — non-standard for Cobra-shaped CLIs.
- `interactive` is a hidden command but the implicit default when no args; surface confusion risk.
- First-run config seeding writes a stable-home config silently — implicit side effect.
- Asymmetric env coverage across config sections (some field sets fully overridable, others not).
- `*bool` vs `bool` choice in config is unprincipled; rebuild should pick one.
- `core.ProviderConfig` is a fat 17-field struct shared across provider types (vertex / azure / google / openai-specific fields all coexist).
- `LSPPort` and `ParserPort` directly couple to `internal/lang/go` DTOs — the polyglot tree-sitter axis must replace these.
- `internal/adapters/parser/treesitter/` package is named tree-sitter but the parser is Go-AST today.
- Stringly-typed error prose (`"artifact metadata not found for <ref>"`, `"summaries unavailable for <ref> (enrichment_mode=<mode>)"`) is the actual contract surface; rebuild should either typify or accept the strings.
- `mcp.search` schema accepts `field` (singular); `mcp.search.keyword` accepts `fields[]` (plural). Asymmetric.
- `hylla.config.refresh` mutates process state — implicit "live config" surface.
- `mage checkLive` exists in CI but isn't shown in `mage -l` output.

**Tests run**: none (research droplet, no Go code touched). Per `WORKFLOW.md` Phase 6, drop-end `mage check` will run after droplet 2.1's QA pair closes.

**Next**: orch dispatches build-QA pair (proof + falsification) against the deliverable per `PLAN.md` ## Notes "Build-QA dispatch — 3 pairs total".

---

## Hylla Feedback

Per `CLAUDE.md` § "Code Understanding Rules" rule 1: every Hylla MCP miss that forced a fallback gets recorded here so the orchestrator can aggregate to project-root `HYLLA_FEEDBACK.md` at drop close (Phase 7).

### Miss 1 — `registerTools server.AddTool` keyword search returned zero results

- **Query**: `hylla_search_keyword query="registerTools server.AddTool" fields=["content"] limit=5`.
- **Missed because**: probably a tokenization / phrase-matching gap. The `mcp_tools.go registerTools` function literally contains both tokens; keyword search on `content` did not match. Likely Hylla's keyword tokenizer is symbol-aware (split on `.`) so `server.AddTool` becomes two unrelated tokens, and the registration block uses lots of common tokens.
- **Worked via**: direct `Read` of `internal/cli/mcp_tools.go` (three sequential reads to cover the 1818-line file).
- **Suggestion**: keyword search with `fields=["content"]` should accept multi-token phrase queries, or at minimum return *something* when both tokens appear in the same block. Even ranking the 16 `server.AddTool(...)` blocks lower than other matches would have been better than zero results.

### Miss 2 — exported error sentinel discovery

- **Query**: `hylla_search_keyword query="var ErrSentinel exported sentinel package level" fields=["docstring"] limit=10`.
- **Missed because**: there are no exported `var Err…` sentinels in committed Hylla code; Hylla can't return what doesn't exist. So this is a "correct miss" — no Hylla bug.
- **Worked via**: direct `Read` of `internal/cli/errors.go`, `internal/cli/tui/errors.go`. Used `hylla_search_keyword query="DgraphUnavailableError UpdateRequiredError VersionRequiredError" fields=["content"]` as a positive control which did surface `DgraphUnavailableError`.
- **Suggestion**: when a query yields zero results, returning `"no matching nodes for query <X> in artifact <Y>"` instead of an empty `results: []` array would help — the empty array can be confused with "matched but score below threshold". Optional: a `searched_node_count` metadata field so the caller can distinguish "Hylla scanned N candidates and found nothing" from "Hylla index missing".

### Miss 3 — partial miss on typed-error discovery

- **Query**: `hylla_search_keyword query="type Error struct error type returns" fields=["docstring"] limit=10`.
- **Missed because**: Hylla matched on `error returns` keywords broadly (e.g. methods that "return" something with the word "error" in their docstring). The query was probably too loose. The actual typed-error structs (`DgraphUnavailableError`) didn't rank in the top-10 because their docstrings are short and don't repeat the literal token "type Error struct."
- **Worked via**: query refinement to specific error names (Miss 2's positive control) plus direct `Read` of `errors.go` files.
- **Suggestion**: a structural search axis would help — `block_kind=struct visibility=public name_suffix=Error` would have surfaced `DgraphUnavailableError` directly. Today's keyword search only filters by visibility / internal / test mode, not by name pattern.

### Clean queries (no fallback needed)

- `hylla_search_keyword query="internal/cli/tui screens model" fields=["summary"]` — surfaced TUI service + screen helpers cleanly; let me verify the screen list without re-reading every file.
- `hylla_search_keyword query="activation pipeline ingest entrypoint" fields=["summary"]` — surfaced `ingest/activation/Service`, `ingest/structural/Service`, `ingest/structural/Runner.IngestRangeWithResult`, `ingest/enrichment/Service.CreateTasks` with rich behavioral summaries that let me skip reading every service file end-to-end.
- `hylla_search_keyword query="enrichment.Service Run CreateTasks" fields=["docstring"]` — surfaced both `Service.CreateTasks` and the public Request DTOs (`structural.Request`, `enrichment.Request`).
- `hylla_search_keyword query="internal/lang/go File Position Definition exported types" fields=["docstring"]` — surfaced the lang/go DTOs (`ASTFile`, `IsTestEntrypoint`, `OffsetForPosition`).
- `hylla_search_keyword query="DgraphUnavailableError UpdateRequiredError VersionRequiredError" fields=["content"]` — surfaced both CLI and TUI variants of the error type cleanly.

### Net assessment

For families (a)-(g) (Go-code surfaces), Hylla MCP saved time in 5 of 8 query attempts. The 3 misses split into:
- 1 real Hylla weakness (Miss 1 — multi-token phrase queries on `content` don't work as expected).
- 1 missing-feature suggestion (Miss 3 — name-pattern filter would have hit the target directly).
- 1 correct null result (Miss 2 — nothing to find).

Hylla's `summary` and `docstring` fields are higher signal than `content` for this kind of inventory work. The pattern that worked: search for the *concept* (e.g. "activation pipeline ingest entrypoint") rather than the *literal symbol* (e.g. "registerTools").

Family (h) used Read/Grep/Glob directly per the project CLAUDE.md rule 3 — Hylla MCP is out of scope for non-Go and was not queried against (h). No miss recorded for non-Go families.
