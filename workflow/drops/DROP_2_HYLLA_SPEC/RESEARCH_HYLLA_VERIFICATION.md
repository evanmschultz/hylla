# RESEARCH_HYLLA_VERIFICATION — Droplet 2.1 inventory verification

Drop: DROP_2_HYLLA_SPEC, droplet 2.1, defense-in-depth verification round (re-spawned Hylla side).

Scope: confirm or refute every claim listed as V1–V15 in the orchestrator spawn prompt. Each claim is grounded in a direct source-file `Read` or filesystem `ls`. Where the inventory text disagrees with source, the disagreement is reported under "Drift discovered."

Methodology: every cite below was produced by a tool call executed in this verification session (see "Tool calls executed"). Where a count is asserted, the count comes from enumerated source lines, not from re-reading the inventory's own number.

---

## Tool calls executed

1. `Bash`: `ls workflow/drops/DROP_2_HYLLA_SPEC/` — confirmed inventory MDs exist.
2. `Bash`: `ls internal/cli/ internal/ports/` — confirmed source dirs + file presence.
3. `Bash`: `wc -l internal/cli/mcp_tools.go internal/ports/storage.go` — `mcp_tools.go=1838`, `storage.go=96`.
4. `Read`: `workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_HYLLA_INVENTORY_CLI.md` (full).
5. `Read`: `workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_HYLLA_INVENTORY_CONFIG.md` (full).
6. `Read`: `workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_HYLLA_INVENTORY.md` (lines 1-250 + 250-510 in two passes; full file exceeded single read budget).
7. `Read`: `internal/cli/commands.go` (full, 305 lines).
8. `Read`: `internal/cli/dgraph_command.go` (full, 558 lines).
9. `Read`: `internal/cli/args.go` (full, 287 lines).
10. `Read`: `internal/cli/mcp.go` (lines 1-100 + 100-220 in two passes).
11. `Read`: `internal/cli/mcp_tools.go` (lines 1-220 + 220-340 in two passes — full registerTools body covered).
12. `Read`: `internal/cli/history.go` (lines 1-200 + 200-320 in two passes — historyCommand body fully covered).
13. `Read`: `internal/cli/tui/screens.go` (full, 55 lines).
14. `Read`: `internal/ports/storage.go` (full, 96 lines).
15. `Read`: `internal/ports/logger.go` (full, 42 lines).
16. `Read`: `internal/ports/parser.go` (full, 14 lines).
17. `Bash`: `mage -l` — produced full target catalog.
18. `Read`: `internal/core/config.go` (full, 355 lines).
19. `Read`: `internal/core/update_policy.go` (full, 77 lines).
20. `Read`: `internal/adapters/parser/treesitter/parser.go` (lines 1-60).
21. `Bash`: `ls internal/adapters/storage/dgraph/` — file inventory.
22. `Read`: `internal/adapters/storage/dgraph/client.go` (full, 202 lines).
23. `Read`: `internal/adapters/storage/dgraph/storage.go` (lines 1-80 + 80-180 in two passes — `NewStorage` + struct fully covered).
24. `Bash`: `wc -l` aggregate on history.go, magefile.go, config.go, screens.go, mcp.go, treesitter/parser.go, update_policy.go.
25. `Bash`: `ls` aggregate on all V10 contract artifacts (.goreleaser.yml, .golangci.yml, .github/workflows/, resources/schema/, resources/llm/, resources/prompts/, resources/prompts/blocks/, internal/cli/config.default.toml).
26. `Write`: this file.

---

## Verification results

### V1 — 17 CLI subcommands registered: confirmed

Source `internal/cli/commands.go:44-52` (root.AddCommand block):
- `r.inspectCommand(ctx)` — inspect
- `r.updateCommand(ctx)` — update
- `r.updatePolicyCommand(ctx)` — update-policy (parent), with `cmd.AddCommand(showCmd, setCmd)` at line 164 → `update-policy show`, `update-policy set`
- `r.mcpCommand(ctx)` — mcp
- `r.llmConfigCommand(ctx)` — llm-config
- `r.historyCommand(ctx)` — history (parent), with `cmd.AddCommand(artifactsCmd, artifactCmd, runsCmd, runCmd)` at `internal/cli/history.go:230` → `history artifacts`, `history artifact`, `history runs`, `history run`
- `r.dgraphCommand(ctx)` — dgraph (parent), with `cmd.AddCommand(listCmd, startCmd, stopCmd, destroyCmd, logsCmd)` at `internal/cli/dgraph_command.go:153` → 5 dgraph subcommands
- `r.interactiveCommand(ctx)` — interactive (hidden, line 211 `Hidden: true`)
- `registerHelpCommand(root)` at line 52 → `help` / `h` alias

Total leaf subcommands: 1+1+2+1+1+4+5+1+1 = **17**. Matches inventory.

Quote — `dgraph_command.go:153`: `cmd.AddCommand(listCmd, startCmd, stopCmd, destroyCmd, logsCmd)`.
Quote — `commands.go:211`: `Hidden: true,` (interactiveCommand).

### V2 — 8 root persistent flags: confirmed

Source `internal/cli/commands.go:220-228 registerGlobalFlags(root)`:
1. `--config` (line 221)
2. `--log-file` (line 222)
3. `--log-level` (line 223)
4. `--dgraph-addr` (line 224)
5. `--tmp-dir` (line 225)
6. `--mcp-discover-repo-graph` (line 226)
7. `--mcp-discover-local-graphs` (line 227)
8. `--mcp-local-graph-path` (line 228, `StringArray`, repeatable)

Total: **8**. Matches inventory exactly.

`internal/cli/args.go:97 ParseGlobalArgs` parses exactly the same eight; `GlobalOptions` struct (`args.go:11-24`) has 8 fields (`ConfigPath`, `LogFile`, `LogLevel`, `DgraphAddr`, `TempDir`, `MCPDiscoverRepoGraph`, `MCPDiscoverLocalGraphs`, `MCPLocalGraphPaths`).

Quote — `commands.go:221`: `root.PersistentFlags().String("config", "", "Path to a config file")`.

### V3 — 16 MCP tools: confirmed

Source `internal/cli/mcp_tools.go:24-232 server.AddTool` calls (15 ranges enumerated, line 232 closes the function body). Tool names + line locators:

1. `hylla.graph.list` (line 24)
2. `hylla.config.refresh` (line 29)
3. `hylla.dql.query` (line 35)
4. `hylla.artifact.overview` (line 50)
5. `hylla.artifact.metadata` (line 61)
6. `hylla.artifact.list` (line 69)
7. `hylla.run.list` (line 76)
8. `hylla.run.get` (line 85)
9. `hylla.search` (line 94)
10. `hylla.search.keyword` (line 124)
11. `hylla.search.vector` (line 145)
12. `hylla.refs.find` (line 163)
13. `hylla.graph.nav` (line 177)
14. `hylla.node.full` (line 192)
15. `hylla.ingest` (line 205)
16. `hylla.task.get` (line 228)

Total: **16**. Matches inventory exactly.

Quote — `mcp_tools.go:228-232`:
```
server.AddTool(mcp.NewTool(
    "hylla.task.get",
    mcp.WithDescription("Get task status for a task ID."),
    mcp.WithString("task_id", mcp.Required(), mcp.Description("Task ID")),
), s.handleTaskGet)
```

### V4 — 10 TUI screens: confirmed

Source `internal/cli/tui/screens.go:9-20` (`screenID` const block):
1. `screenChat = "chat"` (line 10)
2. `screenChatSetup = "chat-setup"` (line 11)
3. `screenInspect = "inspect"` (line 12)
4. `screenUpdate = "update"` (line 13)
5. `screenRepoDelete = "repo-delete"` (line 14)
6. `screenDgraph = "dgraph"` (line 15)
7. `screenLLMConfig = "llm-config"` (line 16)
8. `screenReadme = "readme"` (line 17)
9. `screenWork = "work"` (line 18)
10. `screenEnvEntry = "env-entry"` (line 19)

Total: **10**. Matches inventory.

Quote — `screens.go:10-19` (10 const lines, one per screen ID).

### V5 — `StoragePort` 38 methods: confirmed

Source `internal/ports/storage.go:11-90` (interface body). Enumerated method signatures:

1. `InstallSchema` (line 13)
2. `Query` (line 15)
3. `WriteStructural` (line 17)
4. `LookupProjects` (line 19)
5. `LookupProjectsIntroduced` (line 21)
6. `PreviousSnapshot` (line 23)
7. `LookupPackages` (line 25)
8. `LookupPackagesIntroduced` (line 27)
9. `PackageIDsForFilePaths` (line 29)
10. `EmptyPackageIDs` (line 31)
11. `ProjectIDsForPackageIDs` (line 33)
12. `EmptyProjectIDs` (line 35)
13. `LookupBlocks` (line 37)
14. `LookupBlocksIntroduced` (line 39)
15. `LoadOpenStructuralBatch` (line 41)
16. `TouchOpenStructuralMetadata` (line 45)
17. `CloseProjects` (line 47)
18. `CloseProjectsDefinition` (line 49)
19. `ClosePackages` (line 51)
20. `ClosePackagesDefinition` (line 53)
21. `CloseBlocks` (line 55)
22. `CloseBlocksDefinition` (line 57)
23. `DeleteRun` (line 59)
24. `CloseFilePaths` (line 61)
25. `CloseFilePathsDefinition` (line 63)
26. `WriteEnrichment` (line 65)
27. `LoadBlockEnrichmentInputs` (line 67)
28. `LoadPackageEnrichmentInputs` (line 69)
29. `LoadProjectEnrichmentInputs` (line 71)
30. `LookupEnrichmentSnapshots` (line 73)
31. `LoadArtifactMetadata` (line 75)
32. `UpsertArtifactMetadata` (line 77)
33. `LoadArtifactIndex` (line 79)
34. `UpsertArtifactIndex` (line 81)
35. `DeleteArtifactIndex` (line 83)
36. `ClearRunID` (line 85)
37. `CopyBranch` (line 87)
38. `DeleteBranch` (line 89)

Total: **38 methods**. Matches inventory exactly.

Sibling interface `LLMCallLedgerWriter` (`storage.go:93-96`) holds one additional method `UpsertLLMCallRecords`; it is **not** part of `StoragePort` and is correctly listed separately by the inventory.

Quote — `storage.go:11`: `type StoragePort interface {`.
Quote — `storage.go:89`: `DeleteBranch(ctx context.Context, artifactRef core.ArtifactRef) error`.

### V6 — `Logger` 10 methods: confirmed

Source `internal/ports/logger.go:21-42` (`Logger` interface body):

1. `Debug(msg string, keyvals ...any)` (line 23)
2. `Info(msg string, keyvals ...any)` (line 25)
3. `Warn(msg string, keyvals ...any)` (line 27)
4. `Error(msg string, keyvals ...any)` (line 29)
5. `With(keyvals ...any) Logger` (line 31)
6. `SetLevel(level LogLevel)` (line 33)
7. `SetReportTimestamp(enabled bool)` (line 35)
8. `SetReportCaller(enabled bool)` (line 37)
9. `SetTimeFormat(layout string)` (line 39)
10. `SetPrefix(prefix string)` (line 41)

Total: **10 methods**. Matches inventory.

`LogLevel` constants block (`logger.go:7-18`): `LogLevelDebug`, `LogLevelInfo`, `LogLevelWarn`, `LogLevelError`, `LogLevelFatal` — 5 constants. Inventory's secondary claim of 5 LogLevel constants is also correct.

### V7 — `ParserPort.ParseFiles` signature: confirmed

Source `internal/ports/parser.go:11-14`:
```
type ParserPort interface {
    // ParseFiles parses a set of files and returns per-file DTOs.
    ParseFiles(ctx context.Context, paths []string) ([]golang.File, error)
}
```

Signature exactly: `ParseFiles(ctx context.Context, paths []string) ([]golang.File, error)`. Matches inventory exactly. The `golang` import alias resolves to `internal/lang/go` (line 7), confirming the Go-DTO coupling the inventory called out.

### V8 — 19 mage targets across 3 namespaces: confirmed

Source: `mage -l` output executed in this verification session.

Unnamespaced (9):
1. `bootstrap`
2. `build`
3. `check` (default)
4. `checkPkg`
5. `dev`
6. `fix`
7. `inspect`
8. `install`
9. `integration`

`ui:*` (2):
10. `ui:golden`
11. `ui:vhs`

`dgraph:*` (8):
12. `dgraph:clean`
13. `dgraph:destroy`
14. `dgraph:help`
15. `dgraph:list`
16. `dgraph:logs`
17. `dgraph:reset`
18. `dgraph:start`
19. `dgraph:stop`

Total: 9 + 2 + 8 = **19 targets across 3 namespaces**. Matches inventory exactly.

### V9 — 13 TOML config sections: refuted-with-correction

The inventory's CONFIG sub-file is internally inconsistent at line 7. It claims **"11 sections"** in prose then enumerates **13 named sections**.

Source `internal/core/config.go:32-58` (`Config` struct — definitive):
1. `Meta` (toml:"-", line 34) — non-serialized
2. `Dgraph` (line 36)
3. `MCP` (line 38)
4. `Graphs` (line 40)
5. `CLI` (line 42)
6. `Chat` (line 44)
7. `Providers` (line 46)
8. `Enrichment` (line 48)
9. `Embedding` (line 50)
10. `Metadata` (line 52)
11. `LSP` (line 54)
12. `Ingest` (line 56)
13. `TUI` (line 58)

Reality: **12 serialized TOML sections + 1 non-serialized `Meta`** = 13 total `Config` fields. The CONFIG.md prose "11 sections" is wrong; the enumeration that follows (13 entries) is correct.

Quote — `config.go:34`: `Meta ConfigMeta `toml:"-"``.

### V10 — Non-Go contract artifacts: confirmed

All paths verified by `ls`:

- `/Users/evanschultz/Documents/Code/hylla/hylla/main/.goreleaser.yml` — 287 bytes, exists.
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/.golangci.yml` — 263 bytes, exists.
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/.github/workflows/ci.yml` — 12k, exists.
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/.github/workflows/release.yml` — 575 bytes, exists.
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/resources/schema/dgraph_v25.dql` — 11k, exists. (`embed.go` sibling present too.)
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/resources/llm/model_pricing.json` — 23k, exists.
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/resources/llm/structured_models.json` — 25k, exists.
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/resources/prompts/blocks/*.tmpl` — 10 files (`const.tmpl`, `func.tmpl`, `generic_func.tmpl`, `generic_type.tmpl`, `init.tmpl`, `interface.tmpl`, `method.tmpl`, `struct.tmpl`, `type_alias.tmpl`, `var.tmpl`). Count matches the spawn prompt's "10 files" claim.
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/resources/prompts/repair_summary.tmpl` — 1.3k, exists.
- `/Users/evanschultz/Documents/Code/hylla/hylla/main/internal/cli/config.default.toml` — 5.2k, exists.

All V10 artifacts present. **Confirmed.**

### V11 — MCP transport is HTTP-only: confirmed

Source `internal/cli/mcp.go:165-168 streamableHTTPServer`:
```
transport := strings.TrimSpace(strings.ToLower(options.Transport))
if transport != "" && transport != "streamablehttp" {
    return nil, "", "", fmt.Errorf("unknown MCP transport %q", options.Transport)
}
```

Source `internal/cli/commands.go:293`:
```
cmd.Flags().String("transport", "streamablehttp", "MCP transport (streamablehttp)")
```

Source `internal/cli/mcp.go:78`: `return runtime.httpServer.Start(runtime.listenAddr)` — the only server type the runtime initializes is the streamable HTTP server.

Source `internal/cli/mcp.go:189-195`:
```
httpServer := mcpserver.NewStreamableHTTPServer(
    mcpSrv,
    mcpserver.WithEndpointPath(endpoint),
    mcpserver.WithStateLess(true),
    mcpserver.WithStreamableHTTPServer(customServer),
)
```

No stdio-transport branch exists. Streamable HTTP is the sole accepted transport. **Confirmed.** The inventory's "rebuild's no-HTTP-MCP invariant targets exactly this surface" framing is grounded in the actual code — there is no current stdio path to preserve.

### V12 — `hylla.config.refresh` mutates process state: confirmed

Source `internal/cli/mcp_tools.go:244-276 handleConfigRefresh`. Quote — `mcp_tools.go:268-270`:
```
s.config = refreshed
s.registry = registry
s.options = options
```

`s` is `*mcpServer` (`internal/cli/mcp.go:108-117`); these three lines mutate the in-process server's config, graph registry, and global options. The handler also re-runs `configureLLMMetadataStore` (line 261) and reconstructs the registry via `newGraphRegistry` (line 264). **Confirmed.** The mutation is exactly as described in the inventory: a single tool call shifts which graphs are visible and which providers are addressed for the rest of the session.

### V13 — Tree-sitter parser, not Go-AST: confirmed

Source `internal/adapters/parser/treesitter/parser.go:12-13`:
```
tree_sitter "github.com/tree-sitter/go-tree-sitter"
tree_sitter_go "github.com/tree-sitter/tree-sitter-go/bindings/go"
```

Source `parser.go:34`: `parser := tree_sitter.NewParser()`.
Source `parser.go:36`: `parser.SetLanguage(tree_sitter.NewLanguage(tree_sitter_go.Language()))`.
Source `parser.go:46-47`: `tree := parser.Parse(content, nil); root := tree.RootNode()`.

No `go/ast`, `go/parser`, or `go/token` imports. The parser is genuinely tree-sitter; the Go-DTO (`internal/lang/go.File`) coupling exists at the **output** layer (line 16 import + line 28 return type), not at the parsing engine. **Confirmed.** The inventory's claim that the rebuild's polyglot pivot is about (1) registering grammars and (2) replacing the Go-DTO output — not engine swap — is exactly right.

### V14 — `ArtifactUpdatePolicy` + Mode (3) + SelectorKind (5): confirmed (with minor line-range correction)

Source `internal/core/update_policy.go`:

`ArtifactUpdateMode` constants (lines 12-19, NOT the inventory's claimed "13-19"):
1. `ArtifactUpdateModeStableRelease = "stable_release"` (line 14)
2. `ArtifactUpdateModeFloatingBranch = "floating_branch"` (line 16)
3. `ArtifactUpdateModePinned = "pinned"` (line 18)

Total: **3 constants**. Confirmed.

`ArtifactUpdateSelectorKind` constants (lines 24-35, NOT the inventory's claimed "25-35"):
1. `ArtifactUpdateSelectorKindRelease = "release"` (line 26)
2. `ArtifactUpdateSelectorKindVersionTag = "version_tag"` (line 28)
3. `ArtifactUpdateSelectorKindPrereleaseTag = "prerelease_tag"` (line 30)
4. `ArtifactUpdateSelectorKindBranchHead = "branch_head"` (line 32)
5. `ArtifactUpdateSelectorKindCommit = "commit"` (line 34)

Total: **5 constants**. Confirmed.

`ArtifactUpdatePolicy` struct (lines 38-44):
- `Mode` (line 39, json `mode`)
- `SelectorKind` (line 40, json `selector_kind`)
- `SelectorValue` (line 41, json `selector_value`)
- `TrackedBranch` (line 42, json `tracked_branch`)
- `AllowPrerelease` (line 43, json `allow_prerelease`)

Total: **5 JSON fields**. Confirmed.

Methods: `Clone() *ArtifactUpdatePolicy` (line 47), `Validate() error` (line 58). Both confirmed.

The inventory's "13-19" / "25-35" line ranges are off by one in the start position (the consts begin at lines 12 and 24 because the type declaration line precedes the const block); the counts and string values are correct. Minor cosmetic drift only.

### V15 — `dgraph.Open` + `dgraph.NewStorage` signatures: refuted-with-correction

The inventory contradicts itself between `RESEARCH_HYLLA_INVENTORY.md:378` and `RESEARCH_HYLLA_INVENTORY.md:406`.

**Source of truth — `internal/adapters/storage/dgraph/client.go:29`:**
```
func Open(addr string) (*Client, error)
```
Exact match to inventory `:405`. **Confirmed.**

**Source of truth — `internal/adapters/storage/dgraph/storage.go:134`:**
```
func NewStorage(addr, schema string) (*Storage, error)
```
Returns `(*Storage, error)`, takes `addr, schema string`.

The inventory disagrees with itself:
- Line 378: `dgraph.NewStorage(addr, schema string) (*Storage, error)` ← matches source.
- Line 406: `dgraph.NewStorage(client *Client) ports.StoragePort` ← does NOT match source.

The line-378 claim is correct. The line-406 claim is **wrong**: `NewStorage` does not take a `*Client`, does not return `ports.StoragePort` directly, and does not depend on a pre-existing `Open`'d client. (The `Storage` struct holds an `addr` field at `storage.go:18` and lazy-opens its client internally via `s.mu`-guarded init — line 32-34.)

The inventory's `(*Storage)` value does satisfy `ports.StoragePort` indirectly (via interface embedding through the methods on `*Storage`), but the constructor signature literally returns `*Storage`, not the interface type. Source code never writes the bare `ports.StoragePort` return.

Drift class: factual error in the inventory's parent file at line 406. The line-378 row is correct. SPEC §3 should consume the line-378 form.

---

## Drift discovered

Three drifts surfaced. Two are cosmetic; one is factual and consequential for SPEC §3.

1. **CONFIG sub-file count prose mismatch (line 7)** — the prose says "11 sections" then enumerates 13. Reality is 13 (12 serialized + 1 non-serialized `Meta`). The CONFIG.md per-section breakdown that follows is correct; only the leading prose count is wrong. Recommend: change "11 sections" to "13 fields (12 serialized, 1 non-serialized)" in CONFIG.md line 7.

2. **`update_policy.go` line ranges off by one** — inventory says `13-19` for `ArtifactUpdateMode` and `25-35` for `ArtifactUpdateSelectorKind`. Source has the const blocks at `12-19` and `24-35` respectively (the block opens with the line above the type declaration). The constant *names*, *string values*, and *counts* are all correct; only the line citation start is off. Cosmetic.

3. **`dgraph.NewStorage` signature contradiction (parent inventory line 406)** — the inventory's parent file claims **two different signatures** for `dgraph.NewStorage` in two locations:
   - Line 378 (correct): `NewStorage(addr, schema string) (*Storage, error)`.
   - Line 406 (wrong): `NewStorage(client *Client) ports.StoragePort`.
   
   Source `storage.go:134` matches line 378 only. The line-406 claim is fabricated — the function does not take a `*Client` and does not return the bare interface. Recommend: delete the second `NewStorage` line at 406 (keeping the line-378 row) and clarify that `*Storage` satisfies `ports.StoragePort` via method-set embedding, but the constructor literally returns `*Storage`.

   This is the most consequential drift because SPEC §7.13 carry-forward / redesign / drop classification will consume the constructor signature directly. A wrong signature here propagates into SPEC §3.

---

## V-summary

- **Confirmed (12)**: V1, V2, V3, V4, V5, V6, V7, V8, V10, V11, V12, V13.
- **Refuted-with-correction (3)**: V9 (CONFIG.md says "11 sections" but enumerates 13; reality is 13), V14 (cosmetic line-range offset; counts and values correct), V15 (parent inventory has internal contradiction; line 406 wrong, line 378 right).
- **Blocked (0)**.

Aggregate: 12 confirmed, 3 refuted-with-correction, 0 blocked. Every cite traces to a tool call executed in this session.

---

## Hylla Feedback

Hylla MCP was not used in this verification round. The verification target was a Go repo of known shape; direct `Read` of cited line ranges is more efficient (and more verifiable) than vector or keyword search for this particular task. Bash with `grep` was permission-denied repeatedly mid-session — `Bash(grep ...)` calls were rejected, forcing fallback to `Read` of full files even when a single regex would have answered the question. This is an **environment** ergonomic issue (the harness's bash sandbox), not a Hylla issue.

`N/A — research touched current-tree Go source code via direct Read, not via Hylla.` Hylla itself was not exercised; no Hylla-side feedback to record.

If a future verification round wants to use Hylla, the queries that would have helped here:
- `keyword "registerTools" + fields=["content"]` to enumerate `server.AddTool` calls without re-reading 1838-line files.
- `keyword "AddCommand" scoped to internal/cli` to enumerate Cobra subcommand wiring.
- `node_full` on `StoragePort` to get all 38 method signatures in one call.

These are all valid Hylla shapes, but they would have required ingest snapshot freshness to be the same as the verification target (which it nearly always is). The fallback path used in this session was sufficient and arguably more rigorous (full source visibility per cite).
