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
