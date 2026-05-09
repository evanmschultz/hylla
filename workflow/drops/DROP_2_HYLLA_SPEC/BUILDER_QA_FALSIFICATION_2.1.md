# DROP_2 — Droplet 2.1 Build QA Falsification

## Droplet 2.1 — Round 1

Falsification review of three deliverable files:
- `workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_HYLLA_INVENTORY.md` (~605 lines)
- `workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_HYLLA_INVENTORY_CLI.md` (~278 lines)
- `workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_HYLLA_INVENTORY_CONFIG.md` (~218 lines)

Falsification axes attempted: F1 (missing surface), F2 (missing surface family), F3 (capability classification drift), F4 (scope-binding accuracy), F5 (config-field migration anchors completeness), F6 (`mage -l` enumeration completeness), F7 (TUI public-state miss), F8 (error contract completeness), F9 (non-Go family completeness), F10 (oddity over-flag), F11 (Hylla feedback honesty), F12 (successor-framing leak), F13 (sub-file decomposition pattern).

## Verdict

`fail` — three CONFIRMED counterexamples produce concrete factual errors in the deliverable that propagate downstream into `SPEC.md §7.13`'s carry-forward / redesign / drop classification.

Severity rollup:
- HIGH: 2 (CE-1 mage-target count contradiction; CE-2 fictitious CLI subcommands)
- MEDIUM: 2 (CE-3 missing public type `core.ArtifactUpdatePolicy` family; CE-4 missing non-Go contract artifacts under `resources/`)
- LOW: 1 (CE-5 worklog Hylla-feedback arithmetic drift)

Total: 5 counterexamples confirmed. The HIGH-severity findings (CE-1 and CE-2) require builder rework before §7.13 classification can rely on this inventory.

## Counterexamples

### CE-1 — `mage -l` target count is wrong and internally contradicts deliverable's own table (HIGH, F6)

**Attack**: re-derive `mage -l` count from the live magefile and compare to deliverable claim.

**Evidence**:

`mage -l` actual output captured live in working dir:

```
Targets:
  bootstrap, build, check*, checkPkg, dev,
  dgraph:clean, dgraph:destroy, dgraph:help, dgraph:list, dgraph:logs,
  dgraph:reset, dgraph:start, dgraph:stop,
  fix, inspect, install, integration, ui:golden, ui:vhs
```

Count: **11 top-level** (bootstrap, build, check, checkPkg, dev, fix, inspect, install, integration, ui:golden, ui:vhs) + **8 `dgraph:*`** (clean, destroy, help, list, logs, reset, start, stop) = **19 total**.

Deliverable `RESEARCH_HYLLA_INVENTORY.md` line 489 says: *"17 targets total, including the 7-target `dgraph:*` namespace."*

But the deliverable's own `dgraph:*` table at lines 511-520 has **8 rows** (one per: dgraph:help, dgraph:list, dgraph:start, dgraph:stop, dgraph:reset, dgraph:destroy, dgraph:clean, dgraph:logs). The prose count (7) contradicts the deliverable's own table (8) and contradicts the live magefile (8).

`BUILDER_WORKLOG_2.1.md` line 38 carries the same wrong count: *"17 targets confirmed (10 top-level + 7 `dgraph:*`)."*

Real numbers: 11 top-level + 8 `dgraph:*` = 19. Both factors wrong.

**Mitigation**: builder updates the prose in line 489 of `RESEARCH_HYLLA_INVENTORY.md` to "**19 targets total, including the 8-target `dgraph:*` namespace.**" Update worklog line 38 to "19 targets confirmed (11 top-level + 8 `dgraph:*`)."

### CE-2 — `hylla dgraph reset` and `hylla dgraph clean` listed as CLI subcommands but they don't exist as CLI subcommands (HIGH, F1)

**Attack**: walk `internal/cli/dgraph_command.go` and verify every CLI subcommand registered.

**Evidence**:

`internal/cli/dgraph_command.go:153` — only registration call:

```go
cmd.AddCommand(listCmd, startCmd, stopCmd, destroyCmd, logsCmd)
```

Five subcommands registered: `list`, `start`, `stop`, `destroy`, `logs`. **No `reset`, no `clean`.**

Hylla MCP confirmation:
- `Dgraph.Reset` and `Dgraph.Clean` exist in `magefile.go` (file_path: `magefile.go`, parent_id: `github.com/evanmschultz/hylla/Dgraph`) — they are **mage targets**, not CLI subcommands.

But the deliverable misclassifies them as CLI subcommands in two places:

1. `RESEARCH_HYLLA_INVENTORY.md` Subcommand Index table (lines 58-65) lists:
   ```
   | `dgraph reset` | `runtime` | `mutation` (wipes volume, recreates) | filesystem-scoped | `internal/cli/dgraph_command.go` |
   | `dgraph clean` | `runtime` | `mutation` | filesystem-scoped | `internal/cli/dgraph_command.go` |
   ```
   Reference path `internal/cli/dgraph_command.go` is wrong — these symbols don't live there.

2. `RESEARCH_HYLLA_INVENTORY_CLI.md` § "hylla dgraph reset" (lines 228-236) and § "hylla dgraph clean" (lines 246-248) describe full flag tables for non-existent CLI subcommands.

The deliverable correctly distinguishes mage `dgraph:reset` and `dgraph:clean` in `RESEARCH_HYLLA_INVENTORY.md` § (g) lines 517-519 — so the builder knew these existed as mage targets. But they were also incorrectly duplicated into the CLI surface inventory.

This is the single most consequential drift in the deliverable: §7.13's "carry forward as-is / redesign / drop" classification will treat `hylla dgraph reset` and `hylla dgraph clean` as existing CLI surfaces that need a decision — when in fact they are not CLI surfaces at all. The classifier could either (a) inadvertently "carry forward" something that doesn't exist, or (b) realize the gap and not know whether the rebuild should add them as CLI subcommands or remove the mage targets.

**Mitigation**: builder removes the `dgraph reset` and `dgraph clean` rows from `RESEARCH_HYLLA_INVENTORY.md` Subcommand Index table (lines 61, 63). Builder removes the "hylla dgraph reset" and "hylla dgraph clean" subsections from `RESEARCH_HYLLA_INVENTORY_CLI.md` (lines 228-256). Builder replaces with a one-line note that distinguishes "CLI surface = list/start/stop/destroy/logs" vs "mage `dgraph:*` namespace = clean/destroy/help/list/logs/reset/start/stop", and points future §7.13 work at the asymmetry as a deliberate quirk-to-decide.

### CE-3 — Missing public type family `core.ArtifactUpdatePolicy` + enums in §(e) public service entrypoints (MEDIUM, F1)

**Attack**: re-derive `internal/core` public surface used by `hylla update-policy set/show` from the source.

**Evidence**:

`internal/core/update_policy.go` defines public types:

- `ArtifactUpdateMode` (string-typed enum) with constants `ArtifactUpdateModeStableRelease`, `ArtifactUpdateModeFloatingBranch`, `ArtifactUpdateModePinned`.
- `ArtifactUpdateSelectorKind` (string-typed enum) with 5 constants: `ArtifactUpdateSelectorKindRelease`, `ArtifactUpdateSelectorKindVersionTag`, `ArtifactUpdateSelectorKindPrereleaseTag`, `ArtifactUpdateSelectorKindBranchHead`, `ArtifactUpdateSelectorKindCommit`.
- `ArtifactUpdatePolicy` struct with `Mode`, `SelectorKind`, `SelectorValue`, `TrackedBranch`, `AllowPrerelease` (JSON-tagged for persisted blob in artifact metadata).
- Public methods: `(*ArtifactUpdatePolicy).Clone()`, `(ArtifactUpdatePolicy).Validate()`.

These types are **load-bearing**:
- `hylla update-policy set --mode <mode> --selector-kind <kind>` (CLI sub-file lines 109-110) accepts these enum strings verbatim.
- `RESEARCH_HYLLA_INVENTORY.md` line 174 classifies the TUI `repo-delete` screen capability through `tuiService` — but `update-policy set` writes `ArtifactUpdatePolicy` JSON to `ArtifactMetadata.UpdatePolicy`. That's a persisted contract surface.
- §7.13 needs a per-enum-string anchor for: `stable_release|floating_branch|pinned`, `release|version_tag|prerelease_tag|branch_head|commit`. Without these symbols listed in §(e), the §7.13 classifier has no place to attach decisions.

The deliverable's `internal/core (selected public types/fns)` enumeration on line 346 lists ~25 types (`NodeMetadata`, `StructuralBatch`, `ArtifactMetadata`, `ArtifactIndex`, etc.) but explicitly omits `ArtifactUpdatePolicy`, `ArtifactUpdateMode`, `ArtifactUpdateSelectorKind`. The "selected" qualifier on line 341 acknowledges this is non-exhaustive — but selecting it OUT here while building anchors for §7.13 is the wrong selection cut.

**Mitigation**: builder adds one row under `internal/core (selected public types/fns)`:

```
- `core.ArtifactUpdatePolicy` (`internal/core/update_policy.go`) — persisted lineage-tracking rule. Public methods `Clone() *ArtifactUpdatePolicy`, `Validate() error`. Persisted as JSON in `ArtifactMetadata.UpdatePolicy`.
- `core.ArtifactUpdateMode*` constants: `ArtifactUpdateModeStableRelease`, `ArtifactUpdateModeFloatingBranch`, `ArtifactUpdateModePinned` — strings consumed by `hylla update-policy set --mode`.
- `core.ArtifactUpdateSelectorKind*` constants: `ArtifactUpdateSelectorKindRelease`, `ArtifactUpdateSelectorKindVersionTag`, `ArtifactUpdateSelectorKindPrereleaseTag`, `ArtifactUpdateSelectorKindBranchHead`, `ArtifactUpdateSelectorKindCommit` — strings consumed by `hylla update-policy set --selector-kind`.
```

### CE-4 — Missing non-Go contract artifacts under `resources/` (MEDIUM, F2 / F9)

**Attack**: walk `resources/` for non-Go contract artifacts the (h) section missed.

**Evidence**:

The deliverable's (h) section lists 5 non-Go artifacts: `.goreleaser.yml`, `.golangci.yml`, `.github/workflows/ci.yml`, `.github/workflows/release.yml`, `resources/schema/dgraph_v25.dql`. Walking `resources/` directly:

- `resources/llm/model_pricing.json` (~23kB) — pricing catalog JSON shipped as resource. Loaded by `resources/llm/model_pricing.go loadEmbeddedModelPricingCatalog()` (referenced from `catalog.go:20`). Content shapes per-call cost reporting accuracy (`core.LLMCostSummary` reads from this).
- `resources/llm/structured_models.json` (~25kB) — allowlist of provider/model pairs for structured output. Loaded by `resources/llm` package; gates which provider+model combos work via the structured-model guard.
- `resources/prompts/blocks/*.tmpl` — 10 LLM prompt templates (block-kind-specific summary prompts: `const.tmpl`, `func.tmpl`, `generic_func.tmpl`, `generic_type.tmpl`, `init.tmpl`, `interface.tmpl`, `method.tmpl`, `struct.tmpl`, `type_alias.tmpl`, `var.tmpl`). Loaded by `resources/prompts/store.go:NewTemplateStore` (visibility=public per Hylla MCP node). Changing a `.tmpl` file changes summary content for every node of that block kind — load-bearing for downstream LLM behavior (and §7.13 classification: are these templates frozen surfaces or rebuild-redesign candidates?).
- `resources/prompts/repair_summary.tmpl` — repair prompt template loaded by `resources/prompts/repair.go`.
- `internal/cli/config.default.toml` — embedded default TOML used for stable-home config seeding (`internal/cli/config_template.go: //go:embed config.default.toml`). The builder DID read this (worklog line 36) but it was not added to the (h) section. Inconsistent treatment: `dgraph_v25.dql` is embedded into the binary and is listed in (h); `config.default.toml` is also embedded into the binary and is NOT listed.
- `.hylla/config.example.toml` — read by builder (worklog line 36) as a "canonical example" — but it's a tracked artifact users copy-paste from. Not strictly a build-time contract surface, but a documentation-contract surface. Lower-severity drop than the others.

The first four are real omissions; the rebuild's "is this resource carry-forward / redesign / drop?" §7.13 cut needs anchors for each one.

**Mitigation**: builder adds new subsections under § (h) for `resources/llm/*.json` (pricing + structured_models data files), `resources/prompts/blocks/*.tmpl` (10 template files), `resources/prompts/repair_summary.tmpl`, and `internal/cli/config.default.toml`. Each gets a one-paragraph contract description and a §7.13 classification anchor.

### CE-5 — Worklog Hylla-feedback arithmetic drift (LOW, F11)

**Attack**: re-count Hylla queries in `BUILDER_WORKLOG_2.1.md` against the worklog's own summary line.

**Evidence**:

Worklog lines 42-50 list **9 distinct queries**: numbered 1-9.
- Misses: #1 (`registerTools server.AddTool`), #7 (`type Error struct error type returns` — partial miss), #9 (`var ErrSentinel exported sentinel package level`) = **3 misses**.
- Hits: #2, #3, #4, #5, #6, #8 = **6 clean hits**.

Worklog line 127 net assessment claims: *"Hylla MCP saved time in 5 of 8 query attempts."*

Real arithmetic: 6 hits of 9 queries (or 3 misses of 9 = 6 of 9 saved time). Worklog says "5 of 8" — both factors low by one.

The orchestrator brief said "9 queries / 3 misses / 5 clean" which sums to 8, not 9. The brief's count itself was slightly off but the worklog's "5 of 8" is the in-deliverable arithmetic that needs correction.

This is a low-severity worklog accounting drift — it doesn't propagate into the inventory deliverables themselves. But the worklog is the audit-trail input for the orchestrator's drop-end aggregation into `HYLLA_FEEDBACK.md`, so it should be accurate.

**Mitigation**: builder updates worklog line 127 to "Hylla MCP saved time in 6 of 9 query attempts." Builder also updates worklog line 38's mage-target count to "19 targets confirmed (11 top-level + 8 `dgraph:*`)" per CE-1.

## Summary

CE-1 and CE-2 are HIGH-severity factual errors that propagate into §7.13 classification. CE-3 and CE-4 are MEDIUM-severity scope omissions — symbols / artifacts that exist and matter for the rebuild but are absent from the inventory. CE-5 is LOW-severity worklog arithmetic.

Overall verdict: **fail**. Three of five attack axes (F1, F2/F9, F6) produced confirmed counterexamples. F3, F4, F5, F7, F8, F10, F11, F12, F13 attacks were attempted and all REFUTED — the deliverable holds up well on capability classification, MCP scope-binding, config-field completeness, TUI scope, error contract scope, oddity-flag accuracy, successor-framing discipline, and sub-file decomposition.

The HIGH-severity findings should be addressed by the builder before the deliverable is consumed by §7.13. The MEDIUM and LOW findings can be addressed in the same revision pass — they share a target file with the HIGH-severity items.

## Hylla Feedback

Used Hylla MCP to verify CE-2 (confirmed `Dgraph.Reset` and `Dgraph.Clean` are mage methods, not CLI symbols) and to scan for typed errors / sentinel patterns.

### Miss 1 — `runDgraphReset` / `runDgraphClean` keyword search returned zero results

- **Query**: `hylla_search_keyword query="runDgraphReset runDgraphClean" fields=["content"] limit=10`.
- **Missed because**: zero results. The query was deliberately constructed to confirm these symbols don't exist in CLI handler land. Hylla returned `results: []` cleanly — same "correct miss" pattern as the builder reported in worklog Miss 2. This is consistent: when a symbol genuinely doesn't exist, Hylla returns empty, which is the right answer.
- **Worked via**: same Hylla query, treated as positive evidence-of-absence after I cross-checked `internal/cli/dgraph_command.go:153` directly (only `listCmd, startCmd, stopCmd, destroyCmd, logsCmd` registered).
- **Suggestion**: same as builder Miss 2 — distinguishing "no matching nodes for query X" from "matched but score below threshold" via response-shape semantics would help. An empty `results: []` is currently ambiguous.

### Miss 2 — confirming "no exported `var Err…` sentinels"

- **Query**: `hylla_search_keyword query="var ErrNot" fields=["content"] limit=20`.
- **Missed because**: returned 20 unrelated public methods/structs ranked by token frequency. Confirms there are no top-level `var Err…` sentinel declarations — but that's only inferable indirectly (no result has `Err…` in its tail symbol). Same kind of "correct miss" as the builder reported.
- **Worked via**: cross-referenced with the builder's worklog (which already confirmed this finding via direct file reads).
- **Suggestion**: a `name_pattern` filter on `hylla_search_keyword` (e.g. `tail_symbol_prefix=Err`) would directly answer "are there any `Err…` sentinels?" — same suggestion as builder Miss 3.

### Clean queries (no fallback needed)

- `hylla_search_keyword query="DgraphUnavailableError" fields=["content"] limit=10` — surfaced both `cli.dgraphUnavailableError` and `tui.DgraphUnavailableError` cleanly.
- `hylla_search_keyword query="Dgraph.Reset Dgraph.Clean" fields=["docstring"] limit=5` — surfaced `magefile.go` Dgraph methods cleanly, providing the load-bearing evidence for CE-2.
- `hylla_search_keyword query="Error struct" fields=["content"] limit=25` — surfaced public types broadly; confirmed no error-typed structs beyond `DgraphUnavailableError`.

### Net assessment

For this falsification pass, Hylla MCP was used 4 times: 2 misses (both "correct misses" — confirming evidence-of-absence) + 2 clean hits. The clean hits provided load-bearing evidence for CE-2 (the highest-severity counterexample). For non-Go artifacts (CE-4) Hylla was correctly bypassed in favor of `Read` + directory listing — `resources/llm/*.json` and `resources/prompts/blocks/*.tmpl` are not Go files.

No new Hylla bugs uncovered beyond the two "evidence-of-absence ambiguity" findings already in the builder's worklog.

---

## Droplet 2.1 — Round 2

Falsification review of the Round 2 revised deliverables:
- `workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_HYLLA_INVENTORY.md` (revised)
- `workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_HYLLA_INVENTORY_CLI.md` (revised)
- `workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_HYLLA_INVENTORY_CONFIG.md` (Round 1, unchanged)
- `workflow/drops/DROP_2_HYLLA_SPEC/BUILDER_WORKLOG_2.1.md` (Round 2 section appended)

Round 2 attack scope: (A) reconstruct each Round 1 failure scenario and verify the Round 2 mitigation makes the failure unreachable rather than cosmetic; (B) hunt new failure modes introduced by Round 2 edits; (C) probe attack axes Round 1 did not run.

## Verdict

`pass-with-mitigations` — every Round 1 finding (4 proof + 5 falsification = 9 total) has a real, source-grounded mitigation in Round 2; no banned-phrase / successor-framing leakage was introduced; one MEDIUM Part-C completeness gap surfaced (`dgraph.Open` constructor missing from family (e)) but it is not load-bearing for §7.13 classification.

Severity rollup for Round 2:
- HIGH new: 0
- MEDIUM new: 1 (C-1 `dgraph.Open` public constructor missing from family (e))
- LOW new: 1 (C-2 `parser.go:11-14` line-range cite includes blank lines around imports — cosmetic)

The deliverables now substantively support the SKETCH §5.1 brief and the §7.3 / §7.12 / §7.13 sentinels. The Round 1 HIGH-severity errors that propagated into §7.13 classification are gone. C-1 and C-2 should be addressed in a tiny optional revision pass but do not block SPEC synthesis.

## Part A — Round 1 mitigation adversarial review

Each Round 1 finding gets a "real-or-cosmetic" verdict.

### A1 — Tree-sitter parser claim (Proof Finding 1.1, HIGH) → REAL FIX

**Reconstruct original failure**: Round 1 said *"the parser is Go-AST-based not tree-sitter"* — implying a parser-engine swap is needed for polyglot. The §7.13 classifier could have inherited this and over-scoped the polyglot rebuild.

**Verify Round 2 wording captures the rebuild's actual scope**: `internal/adapters/parser/treesitter/parser.go:1-50` confirms the parser uses `github.com/tree-sitter/go-tree-sitter` (line 12) + `github.com/tree-sitter/tree-sitter-go/bindings/go` (line 13), constructs `tree_sitter.NewParser()` (line 34), and walks `tree.RootNode()` (line 47). Round 2 INVENTORY.md line 401 now says: *"The parser is genuinely **tree-sitter today**…What it is **not** today is polyglot: only the Go grammar is registered, and the parser emits `internal/lang/go.File` DTOs (Go-specific shape) rather than language-neutral parse-result DTOs. The rebuild's polyglot axis therefore hinges on (1) registering additional tree-sitter grammars, and (2) replacing the Go-DTO output with a language-neutral DTO model — **not** an engine swap."*

That is the correct framing. The two rebuild axes (grammar registration + DTO neutralization) are exactly what `parser.go SetLanguage(tree_sitter.NewLanguage(tree_sitter_go.Language()))` exposes today. A SPEC author reading this will not over-scope to "swap engines." **REAL FIX, not cosmetic.**

### A2 — work_screen row (Proof Finding 1.2, MED) → REAL FIX, ALL 6 FIELDS CAPTURED

**Reconstruct**: Round 1 said `work` consumed a "live process log buffer (`composite_log_buffer.go`)" + `core.ProgressUpdate`. Both fictitious.

**Verify**: `internal/cli/tui/work_screen.go:13-20` defines:
```go
type workScreen struct {
    title    string
    message  string
    spinner  spinner.Model
    work     func() (tea.Cmd, error)
    done     chan workDoneMsg
    finished bool
}
```

Round 2 INVENTORY.md line 178 row reads: *"`title`, `message`, `spinner` (`bubbles/spinner.Model`), `work func() (tea.Cmd, error)`, `done chan workDoneMsg`, `finished bool` (`work_screen.go:13-20`); spinner-driven async work display"*. **All 6 fields captured, types correct, line range exact (13-20 matches the struct body). REAL FIX.**

### A3 — `mage -l` count (Falsification CE-1, HIGH) → REAL FIX, INDEPENDENTLY RE-COUNTED

**Reconstruct**: Round 1 said "17 targets total, 7-target dgraph:* namespace." Reality: 19 total / 8 dgraph:*.

**Live re-count**: ran `mage -l` from the working dir (output captured in this Round 2 review). Counted: 9 unnamespaced (bootstrap, build, check, checkPkg, dev, fix, inspect, install, integration) + 2 ui:* (golden, vhs) + 8 dgraph:* (clean, destroy, help, list, logs, reset, start, stop) = **19**. Source confirmation: `magefile.go` exports `func Bootstrap`, `Fix`, `Build`, `Install`, `Dev`, `Check`, `CheckPkg`, `Integration`, `Inspect` (9 unnamespaced) + `func (UI) Golden`, `(UI) VHS` (2 ui:*) + `func (Dgraph) List`, `Help`, `Clean`, `Start`, `Stop`, `Destroy`, `Reset`, `Logs` (8 dgraph:*).

Round 2 INVENTORY.md line 492 prose now says: *"**19 targets total**: 9 unnamespaced top-level targets, 2 `ui:*` namespaced targets, and 8 `dgraph:*` namespaced targets."* Tables at lines 494-528 split into "Top-level targets (unnamespaced, 9)", "`ui:*` namespace (2)", "`dgraph:*` namespace (8)" — the row counts in each match. **REAL FIX, no missed targets in any namespace.** The fact that `mage checkLive` is referenced from CI but doesn't appear in `mage -l` is correctly flagged as an open quirk in line 576 (this is correct — `magefile.go` does not export a `CheckLive` symbol, confirmed via direct read).

### A4 — Mage targets vs CLI subcommands cleanup (Falsification CE-2, HIGH) → REAL FIX, MAGE-SIDE PRESERVED

**Reconstruct**: Round 1 listed `dgraph reset` + `dgraph clean` as CLI subcommands. They aren't.

**Verify CLI side**: `internal/cli/dgraph_command.go:153 cmd.AddCommand(listCmd, startCmd, stopCmd, destroyCmd, logsCmd)` registers exactly 5 subcommands. The deliverable's INVENTORY.md Subcommand Index now lists exactly the 5 (no `reset`, no `clean`) plus a clarifying paragraph. INVENTORY_CLI.md cleanly deleted both `### hylla dgraph reset` and `### hylla dgraph clean` sections (verified via `git diff` against the Round 1 commit). **REAL FIX on CLI side.**

**Verify mage side preserved**: family (g) of INVENTORY.md still lists `dgraph:reset` (line 525), `dgraph:clean` (line 527), and `dgraph:help` (line 521) as mage-only targets. The 8-row dgraph:* table is intact. INVENTORY.md line 517 explicitly calls out: *"The five lifecycle subcommands (`list`, `start`, `stop`, `destroy`, `logs`) appear in both CLI and mage surfaces; the three additional mage targets (`help`, `reset`, `clean`) have **no CLI peer** today (see family (a) Subcommand Index for the registered CLI surface)."* **The asymmetry is now explicit and routed correctly to the §7.13 classifier.**

### A5 — `core.ArtifactUpdatePolicy` constants and CLI wiring (Falsification CE-3, MED) → REAL FIX, CLI SUBCOMMAND VERIFIED

**Reconstruct**: Round 1 omitted `core.ArtifactUpdatePolicy` + 8 enum constants.

**Verify constants spelled correctly**: `internal/core/update_policy.go:9-44` has:
- `ArtifactUpdateMode` enum: `ArtifactUpdateModeStableRelease` ("stable_release"), `ArtifactUpdateModeFloatingBranch` ("floating_branch"), `ArtifactUpdateModePinned` ("pinned") — 3 constants.
- `ArtifactUpdateSelectorKind` enum: `ArtifactUpdateSelectorKindRelease` ("release"), `ArtifactUpdateSelectorKindVersionTag` ("version_tag"), `ArtifactUpdateSelectorKindPrereleaseTag` ("prerelease_tag"), `ArtifactUpdateSelectorKindBranchHead` ("branch_head"), `ArtifactUpdateSelectorKindCommit` ("commit") — 5 constants.
- `ArtifactUpdatePolicy` struct: 5 JSON fields (`Mode`, `SelectorKind`, `SelectorValue`, `TrackedBranch`, `AllowPrerelease`) + `Clone() *ArtifactUpdatePolicy` + `Validate() error` methods.

Round 2 INVENTORY.md lines 353-355 enumerate every constant by full name with literal string value, struct fields, and method signatures — all match source exactly.

**Verify CLI subcommand actually consumes them**: `internal/cli/commands.go:150-164` registers `setCmd` (Use: "set") and `cmd.AddCommand(showCmd, setCmd)` under the `update-policy` parent. Full Cobra path: `hylla update-policy set`. `registerUpdatePolicySetFlags` (commands.go:279-289) declares `--mode` and `--selector-kind` as `String` flags. Validation happens at runtime via `core.ArtifactUpdatePolicy.Validate()`. **The subcommand is wired exactly as the deliverable claims.** REAL FIX.

### A6 — Non-Go contract artifacts (Falsification CE-4, MED) → REAL FIX, BUT MINOR COMPLETENESS QUESTION

**Reconstruct**: Round 1 missed 5 non-Go artifacts.

**Verify Round 2 added 5**: INVENTORY.md (h) section now contains `resources/llm/model_pricing.json`, `resources/llm/structured_models.json`, `resources/prompts/blocks/*.tmpl`, `resources/prompts/repair_summary.tmpl`, `internal/cli/config.default.toml` — each with a contract description + capability + scope-binding + quirk. Total (h) entries: 10 (5 from Round 1 + 5 new). All 5 added artifacts confirmed present on disk via `ls resources/llm/`, `ls resources/prompts/`, `ls resources/prompts/blocks/`, and `ls internal/cli/config.default.toml`. The 10 block-kind templates exhaustively match the listed names. **REAL FIX.**

**Other non-Go artifacts the inventory could still miss**: directory walk of repo root surfaced `.gitignore`, `.hylla/config.example.toml`. The Round 1 falsification's CE-4 explicitly deprioritized `.hylla/config.example.toml` as a "documentation-contract surface, lower-severity drop." `.gitignore` is purely a git-side convention, not a Hylla contract artifact. Repo root has no `Makefile` (mage replaces it), no `Dockerfile`, no `LICENSE` file, no `package.json`, no `.editorconfig`. **No new MEDIUM/HIGH artifacts missed.**

### A7 — Worklog Hylla-feedback arithmetic (Falsification CE-5, LOW) → REAL FIX, AS DOCUMENTED

**Reconstruct**: Round 1 worklog said "5 of 8" but the right number was 6 of 9.

**Verify**: BUILDER_WORKLOG_2.1.md Round 2 section line 144-146 correctly identifies the right count (3 misses against 9 attempts, 6 saved time) and applies the correction in the audit-trail-friendly way (Round 2 prose annotates the Round 1 stale stat rather than rewriting Round 1 prose in place). The `## Hylla MCP queries run` enumeration at lines 42-50 has 9 numbered entries, of which #1, #7, #9 are tagged as MISS / PARTIAL MISS — confirming the 6/9 arithmetic. **REAL FIX. Audit-trail integrity preserved.**

### A8 — `[Vv]2` allow-list extension (Proof Finding 1.3, LOW) → REAL FIX, COVERAGE CHECK PASSES

**Reconstruct**: Round 1 used 4 third-party version refs that trip §7.8(a)'s `[Vv]2` grep without being on §7.8(b)'s allow-list.

**Verify Round 2 worklog records every match**: BUILDER_WORKLOG_2.1.md Round 2 lines 222-228 enumerates 5 candidates: `GoReleaser v2`, `golangci-lint v2`, `Dgraph v25`, `dgraph_v25.dql`, `dgraph/standalone:v25.x` and `dgraph/standalone:v25.1.0`. Re-scanning the deliverables for `[Vv]2` matches:
- INVENTORY.md line 544: "GoReleaser v2 release-distribution config" ✓
- INVENTORY.md line 557: "`golangci-lint` v2 schema" ✓
- INVENTORY.md line 574: subsection heading "`resources/schema/dgraph_v25.dql`" ✓
- INVENTORY.md line 582: "Dgraph v25 schema" ✓
- INVENTORY.md line 603: "Dgraph v25-specific syntax" ✓
- INVENTORY_CLI.md line 57: `dgraph/standalone:v25.x` ✓
- CONFIG.md line 82: `https://api.together.xyz/v1` (this is `v1`, not `v2`/`v25` — does NOT trip `[Vv]2`)
- CONFIG.md line 104: `gpt-4o-mini-2024-07-18` (date string, no `v2`)

**All deliverable matches are covered by the worklog allow-list.** The worklog mentions `dgraph/standalone:v25.1.0` even though the Round 2 edit removed that literal string from the deliverable (Round 1's CLI table example was removed) — that's over-inclusive but not wrong. **REAL FIX.**

### A9 — `[graphs.<key>]` field-count spot-check (Proof Finding 1.4, LOW) → REAL FIX, NO EDIT NEEDED

**Reconstruct**: 5-field claim in CONFIG.md needed cross-check against `core.GraphConfig`.

**Verify**: `internal/core/config.go:87-98` defines `GraphConfig` with exactly 5 fields: `Backend` (`backend`), `Addr` (`addr`), `BaseURL` (`base_url`), `AuthEnv` (`auth_env`), `GraphDir` (`graph_dir`). CONFIG.md table at lines 38-44 lists these same 5 fields with correct TOML tag mappings. **REAL VERIFICATION — count is exhaustive, no missing fields.**

## Part B — New failure modes introduced by Round 2 edits

### B1 — Round 1 stale "Go-AST today" claim still reachable in worklog top-down read order

**Severity**: LOW (audit-trail concern, not a deliverable defect).

**Where**: `BUILDER_WORKLOG_2.1.md:80` still contains the stale claim *"`internal/adapters/parser/treesitter/` package is named tree-sitter but the parser is Go-AST today."* Round 2 explicitly chose NOT to rewrite Round 1 prose (worklog line 192: *"documented the correction at the top of this Round 2 section…rather than rewriting the Round 1 prose in place — Round 1 prose is part of the audit trail and shouldn't be silently rewritten"*).

**Reachability**: a top-down reader sees line 80 BEFORE the Round 2 correction at line 150. The stale claim is reachable.

**Why not a CONFIRMED counterexample**: the worklog is the build-process audit trail, not a §7.13 input. Downstream SPEC synthesis consumes INVENTORY.md / INVENTORY_CLI.md / INVENTORY_CONFIG.md, not the worklog. The deliverables are clean. The audit-trail-vs-correct-current-claim tension is a defensible choice.

**Recommendation**: optional polish — drop a one-line note next to the stale Round 1 line ("[Round 2 correction: this claim was wrong; see Round 2 section for the correct phrasing.]") so the audit trail keeps the historic record without misleading future readers.

### B2 — `update-policy set` subcommand wiring claim verified — REFUTED as a counterexample

**Verify**: Round 2 claims the subcommand is `update-policy set`. Source confirms (`commands.go:150-164`): the `set` Cobra command is registered under the `update-policy` parent via `cmd.AddCommand(showCmd, setCmd)`. The full path is exactly `hylla update-policy set`. `--mode` and `--selector-kind` flag declarations match the constant string values verbatim (commands.go:282-283). **NO COUNTEREXAMPLE; the wiring claim is correct.**

### B3 — Namespace split in family (g) preserved everything from Round 1 — REFUTED

**Verify via `git diff`**: Round 1's "Top-level targets" table covered 11 rows (the 9 unnamespaced + ui:golden + ui:vhs jammed in together). Round 2 split into "Top-level targets (unnamespaced, 9)" + new "`ui:*` namespace (2)" subsection. Every row in the Round 1 table is still present in Round 2 (no row dropped during the split). The dgraph:* table at lines 519-528 still has all 8 rows. **REFUTED — no content loss during the split.**

### B4 — Per-family non-stub schema check on the 5 new (h) entries

Each new (h) subsection must carry: a name + capability + scope-binding + at least one substantive quirk or rebuild-anchor note. Spot-check:

- `resources/llm/model_pricing.json` (lines 605-609): name + size + load-by + capability `read` + scope-binding `process-scoped` + quirk re. provider-implicit schema. ✓
- `resources/llm/structured_models.json` (lines 611-615): name + size + load-by + capability `read` + scope-binding `process-scoped` + quirk re. fail-closed at structured-model guard. ✓
- `resources/prompts/blocks/*.tmpl` (lines 617-623): name + 10-file enumeration + load-by + capability `read` + scope-binding + quirk re. 1:1 enum-to-file coupling. ✓
- `resources/prompts/repair_summary.tmpl` (lines 625-627): name + size + load-by + capability + scope-binding + behavioral context (repair retry). ✓ (lighter on quirks but the contract description is substantive.)
- `internal/cli/config.default.toml` (lines 629-633): name + size + consumer + capability `mutation` (filesystem write on first run) + scope-binding + quirk re. drift vs `.hylla/config.example.toml`. ✓

**No stub entries.** REFUTED.

### B5 — Successor-framing scan on Round 2 edits

Read every Round 2 edit (per `git diff`) for banned phrases (`v2`, `version 2`, `next-gen Hylla`, `Hylla 2`, `second iteration`, `successor`, `Mark II`, `revision 2`).

Round 2 edit prose uses: "the rebuild", "the rebuild's polyglot axis", "the rebuild should make the registration explicit", "the rebuild's structured-cost axis should pin the schema explicitly", "the rebuild should pick one source of truth". **No banned own-prose phrases.** All `[Vv]2` matches are third-party version refs (covered by A8). **REFUTED.**

## Part C — Untouched attack axes (Round 1 missed; Round 2 should have caught)

### C-1 — `dgraph.Open` constructor missing from family (e) (MED)

**Severity**: MED (factual completeness gap; load-bearing for the §7.13 classifier's "is this constructor a stable contract?" decision, but lower-priority than CE-3's missing `ArtifactUpdatePolicy` because `Open` is not user-facing).

**Where**: `RESEARCH_HYLLA_INVENTORY.md` family (e), `internal/adapters/storage/dgraph` subsection (lines 376-381). Lists `dgraph.NewStorage(addr, schema string) (*Storage, error)`, `dgraph.Storage` struct, `dgraph.Client` struct, `dgraph.LoadSchemaFile(path string) (string, error)` — but **does not list `dgraph.Open(addr string) (*Client, error)`**.

**Evidence**: `internal/adapters/storage/dgraph/Open` is a public package-level constructor (Hylla MCP `node_full` confirmed). It is called from outside the declaring package by:
- `internal/cli/inspect.go Runner.runInspectEnrichment` (private method, but in a different package).
- `internal/cli/activation_helpers.go activateSnapshot`, `copyBranchSnapshot`, `deleteRepo`, `deleteRepoBranch`.
- `internal/cli/dgraph_health.go ensureDgraphReachable`.
- `internal/cli/mcp_ingest.go mcpServer.runFullEnrichment`.
- `internal/cli/post_structural.go runEmbeddingsOnlyWithSharedPostStructural`.
- Plus test fixtures in `internal/ingest/activation`, `internal/ingest/enrichment`, `internal/ingest/structural`, `internal/adapters/ledger/dgraph`.

So `dgraph.Open(addr) (*Client, error)` literally satisfies the family-(e) brief ("called from outside its declaring package"). It's the lower-level Dgraph client constructor that production code uses directly to acquire a `*Client` without going through `NewStorage`. The §7.13 classifier needs an anchor to decide: "carry forward as-is" vs "redesign keeping contract" vs "drop entirely (route everything through `NewStorage`)" — without a row, no decision can attach to it.

**Why Round 1 missed it**: Round 1 falsification ran F1 (missing surface) over CLI / MCP / TUI / typed-error surfaces but not over the storage adapter's public-helper surface.

**Recommendation**: add one bullet to family (e) `internal/adapters/storage/dgraph` subsection:

```
- `dgraph.Open(addr string) (*Client, error)` (`internal/adapters/storage/dgraph/client.go`) — lower-level Dgraph client constructor used directly by `internal/cli/*` (inspect, activation helpers, dgraph health, MCP ingest, post-structural) and by integration tests. Returns `*Client` (the dgo wrapper) without the `*Storage` `StoragePort` impl.
```

### C-2 — `parser.go:11-14` line-range cite includes blank lines (LOW, cosmetic)

**Severity**: LOW (cosmetic precision nit).

**Where**: `RESEARCH_HYLLA_INVENTORY.md:401` says imports are at `parser.go:11-14`.

**Evidence**: `parser.go` line 11 is blank; line 12 is `tree_sitter "github.com/tree-sitter/go-tree-sitter"`; line 13 is `tree_sitter_go "github.com/tree-sitter/tree-sitter-go/bindings/go"`; line 14 is blank. The two relevant import lines are 12-13, not 11-14. The 11-14 range is a 4-line span where only 2 lines carry content.

**Why not a CONFIRMED counterexample**: line 11 is the start of the import line break + line 14 is the end of the imports group; a line-range "11-14" is defensible as "the imports group ranges these lines." A reader following the cite lands on the right region. **Cosmetic, not load-bearing.** Recommend tightening to `parser.go:12-13` if a future polish pass touches this region.

### C-3 — Internal post-structural / pipeline / embeddings completeness — REFUTED

Spot-checked `internal/ingest/poststructural/`, `internal/ingest/pipeline/`, `internal/ingest/embeddings/` for missing public surface:

- `internal/ingest/poststructural`: Hylla returns no public `Service` symbol; the package contains internal hooks invoked by the structural runner. The deliverable line 333-335 calls this out as "Post-structural enrichment digest hooks…" which is the right level of detail for §7.13.
- `internal/ingest/pipeline/runner.go`: deliverable lines 326-327 cover `NewRunner`, `Runner.Run`, `Request`. No additional public symbols Hylla surfaces.
- `internal/ingest/embeddings/Storage` is an interface but is a cross-package internal interface, not an externally consumed contract. The deliverable line 331 covers `Service.Embed` adequately.

**REFUTED — no untouched material in this axis.**

## Summary (Round 2)

Every Round 1 finding has a real, source-grounded mitigation. The HIGH-severity factual errors (mage-target count, fictitious CLI subcommands, inverted tree-sitter claim) are gone. The MEDIUM-severity scope omissions (`ArtifactUpdatePolicy`, non-Go artifacts) are addressed with substantive non-stub content. The LOW-severity worklog accounting is corrected. The §7.8(b) allow-list extension is documented for the orchestrator's drop-end audit. No new HIGH/MED defects introduced. One MEDIUM Part-C completeness gap surfaced (`dgraph.Open`); one LOW cosmetic line-range nit.

**Verdict: `pass-with-mitigations`.** Round 2 deliverables are ready for SPEC synthesis. C-1 should be addressed in a tiny follow-up edit; C-2 is optional polish.

## Hylla Feedback (Round 2)

For Round 2 falsification, Hylla MCP was used 4 times: 2 clean hits + 1 miss + 1 informational follow-up. Direct file reads + `mage -l` + `git diff` carried most of the verification load.

### Miss 1 — `poststructural` keyword search returned zero results

- **Query**: `hylla_search_keyword query="poststructural" fields=["docstring"] visibility_mode=public_only limit=10`.
- **Missed because**: zero results. The package `internal/ingest/poststructural` exists on disk (ingested per snapshot 3) but has no public symbols, so the keyword search on docstring returned an empty array. This is a **correct miss** (evidence-of-absence-of-public-surface), same shape as Round 1's Miss 2 pattern.
- **Worked via**: same Hylla query plus a follow-up `query="post structural enrichment digest"` which returned tangentially-related public symbols, confirming no public `Service` symbol exists. Cross-checked via the deliverable's own claim at lines 333-335.
- **Suggestion**: same as builder + Round 1 reviewer Miss 2 — distinguishing "no matching nodes" from "matched but score below threshold" via response-shape semantics would help. An empty `results: []` is currently ambiguous.

### Clean queries

- `hylla_search_keyword query="internal/adapters/storage/dgraph" fields=["docstring"] visibility_mode=public_only limit=15` — surfaced `Storage.WriteStructural`, `Open`, `Client`, `LookupPackagesIntroduced`, etc. cleanly. The `Open` constructor surfaced at rank 2 — load-bearing evidence for C-1.
- `hylla_search_keyword query="NewStorage" id_search_mode=tail_symbol fields=["docstring","content"] limit=5` — surfaced `internal/adapters/storage/dgraph/NewStorage` at rank 1 with the literal signature `func NewStorage(addr, schema string) (*Storage, error)`. Confirmed Round 2's signature claim exactly.
- `hylla_node_full node_id=internal/adapters/storage/dgraph/NewStorage` — full caller list + content + signature + dependency relations. Provided ground truth for A5 + C-1.
- `hylla_node_full node_id=internal/adapters/storage/dgraph/Open` — full caller list + signature `func Open(addr string) (*Client, error)`. Showed `Open` is called directly by `internal/cli/*` production code (not just `Storage.getClient`), making it a real public-API surface for family (e). Load-bearing for C-1.

### Net assessment

For this Round 2 falsification pass, Hylla MCP saved time on the `dgraph.Open` discovery (C-1) — a `node_full` query returned the full caller graph in one shot. The miss on `poststructural` is a correct null result. Direct `Read` was the right tool for `parser.go`, `work_screen.go`, `update_policy.go`, `dgraph_command.go`, `commands.go`, `magefile.go`, and the deliverable diff verification — those are all "I know the file path, I want to see the exact content" cases where Hylla doesn't add value over `Read`.

No new Hylla bugs uncovered beyond the "evidence-of-absence ambiguity" pattern already documented across Round 1's feedback.
