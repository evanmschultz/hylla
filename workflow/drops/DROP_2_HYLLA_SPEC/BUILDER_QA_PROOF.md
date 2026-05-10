# DROP_2 — SPEC Synthesis Build QA Proof

## Synthesis — Round 1

Cold-read attack on `main/SPEC.md` against SKETCH §7 acceptance criteria, dev-LOCKED decisions from build-QA closeout (§8.4 graph depth lighter-touch / §5 chat schema-rewriting / §5 config-mutation exclusion / §8.6 sibling-defer auto-resolved), DROP_1 §8 LOCKED decisions, and the three research deliverables in this drop dir.

## Verdict

**fail**

The SPEC ships several load-bearing fabrications in §2 (functional inventory). Multiple subcommands listed do not exist in the current tree, root flags are wrong, TUI screen IDs are wrong, TOML config sections are wrong, and four `RESEARCH_VISION_DISTILLATION.md` axes (e, g, i, j) are neither cited in SPEC §1/§3/§4/§9/§10 nor explicitly deferred in §11. The SPEC §2 is the rebuild's audit trail of "what surfaces exist today" — getting it wrong propagates wrong assumptions into every downstream rebuild drop. The dev-LOCKED §5 decisions and DROP_1 §8 LOCKED decisions all carry forward correctly, and the cross-artifact graph + polyglot ingestion + capability-axis disambiguation are correctly structured — but the §2 surface inventory needs surgical correction before this SPEC can serve as the rebuild's truth-source.

## Findings

### 1. CRITICAL — SPEC §2.1 lists subcommands that do not exist

**Severity**: high (factual fabrication of current-tree surfaces)

**Evidence**: `main/SPEC.md:53` claims:

> "**Subcommands** (current 17): `inspect`, `update`, `update-policy`, `mcp`, `chat`, `dgraph list / start / stop / destroy / logs` (5 registered subcommands per `internal/cli/dgraph_command.go:153`; NOT `reset` / `clean` — those exist only as mage targets), `dql`, `graphs`, `runs`, `task`, `version`, `help`. Plus the `inspect` family aliases."

The actual subcommand surface per `RESEARCH_HYLLA_INVENTORY.md:46-66` and `RESEARCH_HYLLA_INVENTORY_CLI.md:35-273` is:

`inspect`, `update`, `update-policy show`, `update-policy set`, `mcp`, `llm-config`, `history artifacts`, `history artifact`, `history runs`, `history run`, `dgraph list`, `dgraph start`, `dgraph stop`, `dgraph destroy`, `dgraph logs`, `interactive` (hidden), `help` / `h`.

**SPEC fabricates**: `chat`, `dql`, `graphs`, `runs`, `task`, `version` — none of these exist as registered Cobra subcommands on the current tree.

**SPEC misses**: `llm-config`, `history *` family (4 subcommands), `interactive` (hidden), `update-policy show / set` (split), and the `h` alias.

**Recommendation**: rewrite §2.1 subcommand enumeration verbatim from `RESEARCH_HYLLA_INVENTORY_CLI.md`. The rebuild will redesign this surface; getting the current state right is non-negotiable for the SKETCH §7.3 sentinel.

---

### 2. CRITICAL — SPEC §2.1 root persistent flags list is wrong

**Severity**: high (factual fabrication)

**Evidence**: `main/SPEC.md:51` claims:

> "**Root persistent flags**: `--config <path>` / `--log-format` / `--log-level` / `--no-color` / `--json` / `--quiet` / `--verbose`."

The actual root persistent flags per `RESEARCH_HYLLA_INVENTORY_CLI.md:13-32` (sourced from `registerGlobalFlags` at `internal/cli/commands.go:220` and `cli.ParseGlobalArgs` at `internal/cli/args.go:97`) are:

`--config`, `--log-file`, `--log-level`, `--dgraph-addr`, `--tmp-dir`, `--mcp-discover-repo-graph`, `--mcp-discover-local-graphs`, `--mcp-local-graph-path`.

**SPEC fabricates**: `--log-format`, `--no-color`, `--json`, `--quiet`, `--verbose` — none of these are root persistent flags on the current tree.

**SPEC misses**: `--log-file`, `--dgraph-addr`, `--tmp-dir`, `--mcp-discover-repo-graph`, `--mcp-discover-local-graphs`, `--mcp-local-graph-path`.

**Recommendation**: replace §2.1's root-flag bullet with the actual list from `RESEARCH_HYLLA_INVENTORY_CLI.md:17-26` table.

---

### 3. CRITICAL — SPEC §2.1 TOML config sections list is wrong

**Severity**: high (factual fabrication)

**Evidence**: `main/SPEC.md:55-56` claims:

> "**Config sections** (11 TOML sections per `internal/core/config.go`):
> - `[core]`, `[mcp]`, `[providers.<provider>]` (one per LLM provider), `[graphs.<key>]` (5 fields: `backend`, `addr`, `base_url`, `auth_env`, `graph_dir` per `core.GraphConfig`), `[enrichment]`, `[embedding]`, `[chat]`, `[metadata]`, `[tui]`, `[update]`, `[bootstrap]`."

The actual TOML root per `RESEARCH_HYLLA_INVENTORY_CONFIG.md:7` lists 13 sections (one synthetic): `[meta]` (synthetic; not serialized), `[dgraph]`, `[mcp]`, `[graphs.*]`, `[cli]`, `[chat]`, `[providers.*]`, `[enrichment]`, `[embedding]`, `[metadata]`, `[lsp]`, `[ingest]`, `[tui]`.

**SPEC fabricates**: `[core]`, `[update]`, `[bootstrap]` — none of these sections exist in the actual `internal/core/config.go`.

**SPEC misses**: `[dgraph]`, `[cli]`, `[lsp]`, `[ingest]` — all four of which DO exist per the inventory's per-section anchor file.

**Recommendation**: rewrite the §2.1 config-section bullet to cite the actual 12 serializable sections (13 minus synthetic `[meta]`) per `RESEARCH_HYLLA_INVENTORY_CONFIG.md:7`. Section count + names must match the per-field anchors §7.13 will sentinel against.

---

### 4. CRITICAL — SPEC §2.1 env-var families list is wrong

**Severity**: medium-high (partial fabrication; partial accurate)

**Evidence**: `main/SPEC.md:58` claims:

> "**Env-var overrides** (14 named, per `core.ResolveConfig` in `internal/cli/config.go:58-87`): `HYLLA_CONFIG`, `HYLLA_LOG_*` family, `HYLLA_GRAPH_*` family, `HYLLA_DGRAPH_*` family, `HYLLA_PROVIDER_*` family, etc."

Per `RESEARCH_HYLLA_INVENTORY.md:82` (sourced from `applyEnvOverrides` at `internal/cli/config.go:549`), the actual env vars are:

`HYLLA_DGRAPH_ADDR`, `HYLLA_LOG_LEVEL`, `HYLLA_LOG_FILE`, `HYLLA_SUMMARY_PROVIDER_REF`, `HYLLA_EMBEDDING_PROVIDER_REF`, `HYLLA_SUMMARY_MODEL`, `HYLLA_EMBEDDING_MODEL`, `HYLLA_CHAT_PROVIDER_REF`, `HYLLA_CHAT_MODEL`, `HYLLA_METADATA_*` (8 sub-vars: Enabled / SourceBaseURL / StructuredURL / PricingURL / CacheDir / RefreshTTL / FetchTimeout / BackgroundRefresh).

Plus `HYLLA_CONFIG` (read at config-path resolve time per `internal/cli/config.go:168`) and `HYLLA_SCHEMA_PATH` (read at `cmd/hylla/main.go:17`) outside `applyEnvOverrides`.

**SPEC fabricates**: `HYLLA_GRAPH_*` family (does not exist), `HYLLA_PROVIDER_*` family (the actual names are `HYLLA_SUMMARY_PROVIDER_REF` / `HYLLA_EMBEDDING_PROVIDER_REF` / `HYLLA_CHAT_PROVIDER_REF` — three discrete vars, not a `*` family).

**Recommendation**: replace the §2.1 env-var bullet with the literal list from `RESEARCH_HYLLA_INVENTORY.md:82` plus the `HYLLA_CONFIG` + `HYLLA_SCHEMA_PATH` callouts.

---

### 5. CRITICAL — SPEC §2.3 TUI screen IDs are wrong

**Severity**: high (factual fabrication of current-tree surface)

**Evidence**: `main/SPEC.md:91` claims:

> "The Bubble Tea TUI in `internal/cli/tui/` exposes 10 screen IDs per `internal/cli/tui/screens.go:9-20` plus the graph-explorer surface. Each screen consumes data from the in-process `Service` interface (see §2.5). Public screens: `setup`, `graph_select`, `dgraph`, `mcp`, `inspect`, `inspect_version`, `update`, `delete`, `chat`, `work`."

The actual screen IDs per `RESEARCH_HYLLA_INVENTORY.md:151-162` (sourced from `internal/cli/tui/screens.go:9`) are:

`screenChat = "chat"`, `screenChatSetup = "chat-setup"`, `screenInspect = "inspect"`, `screenUpdate = "update"`, `screenRepoDelete = "repo-delete"`, `screenDgraph = "dgraph"`, `screenLLMConfig = "llm-config"`, `screenReadme = "readme"`, `screenWork = "work"`, `screenEnvEntry = "env-entry"`. Plus the implicit graph-explorer surface.

**SPEC fabricates**: `setup`, `graph_select`, `mcp`, `inspect_version`, `delete` — none of these are screen IDs on the current tree.

**SPEC misses**: `chat-setup`, `repo-delete`, `llm-config`, `readme`, `env-entry`.

**Recommendation**: replace §2.3 screen list with the literal IDs from `RESEARCH_HYLLA_INVENTORY.md:151-162`. Note: the inventory enumerates per-screen capability + source file in the table at line 168 — the SPEC could cite that whole table by reference rather than restating.

---

### 6. HIGH — SPEC drops 4 vision axes without citation or deferral

**Severity**: high (SKETCH §7.4 + §7.12 acceptance violation)

**Evidence**: `RESEARCH_VISION_DISTILLATION.md` carries one `##` heading per axis per the brief; SKETCH §7.4 requires every heading to map to a SPEC cite in §1 / §3 / §4 / §9 / §10 / §11, and SKETCH §7.12 requires explicit deferral in `CLOSEOUT.md` § "Research findings explicitly dropped" otherwise.

The 10 vision axes are: (a) cross-artifact graph, (b) three-tier model, (c) cross-repo dependency DAG, (d) versioning invariants, (e) per-ecosystem workspace linking, (f) cloud + auth boundary, (g) product-phase split, (h) polyglot ingestion (additional), (i) license-tier permanence (additional), (j) profit-sharing data-model (additional).

SPEC coverage:
- (a) ✓ SPEC §1.3 + §4
- (b) ✓ SPEC §4.5
- (c) ✓ SPEC §4.4
- (d) ✓ SPEC §1.1.8
- (e) **MISSING** — SPEC mentions `bubbletea/v2` / `lipgloss/v2` (§3.3, §8.1.3) but never cites the per-ecosystem workspace-linking + Renovate cascade + drift-as-build-error invariant; charm.land normative path rule is implicit only.
- (f) ✓ SPEC §9
- (g) **MISSING** — Phase 1 / Phase 2 product-phase split is not named in SPEC. SPEC §1.4 mentions "build-order" framing but never cites `hylla-architecture.md §2`'s Phase 1 / Phase 2 deferral rule.
- (h) ✓ SPEC §6
- (i) **MISSING** — Apache 2.0 forever invariant is not cited in SPEC §1 invariants.
- (j) **MISSING** — profit-sharing-as-data-model-constraint is not named in SPEC §1 / §4. SPEC §4.1 names `metadata` as an "open key/value bag" but never names source-attribution + copyright-holder + author metadata as schema-enforced per `hylla-project.md:117`.

**Recommendation**: choose for each missing axis (e/g/i/j): either cite the axis in §1 invariants / §10 migration / §11 deferred (per SKETCH §7.4 routing), or explicitly drop with rationale at closeout per SKETCH §7.12. Recommended bias: cite axes (e) + (i) + (j) as SPEC §1 invariants since each is a falsifiable design constraint per the research file's "constraints implied for the rebuild" subsections; defer axis (g) to §11 since Phase 1 / Phase 2 distinction is mostly Apple-native-first scoping that the rebuild inherits implicitly.

---

### 7. MEDIUM — Numeric drift on `internal/ports/*` method counts

**Severity**: medium (load-bearing? probably not, but the SPEC names exact counts)

**Evidence**: `main/SPEC.md:99-105` claims:

> "`StoragePort` (`internal/ports/storage.go`) — 39 methods + the `LLMCallLedgerWriter` sub-interface."
> "`Logger` (`internal/ports/logger.go`) — 9 methods (Charm-log-backed)."

Per the enumeration in `RESEARCH_HYLLA_INVENTORY.md:198-258`:
- `StoragePort` reads: 19 methods (Query, LookupProjects, LookupProjectsIntroduced, LookupPackages, LookupPackagesIntroduced, LookupBlocks, LookupBlocksIntroduced, PreviousSnapshot, PackageIDsForFilePaths, EmptyPackageIDs, ProjectIDsForPackageIDs, EmptyProjectIDs, LoadOpenStructuralBatch, LoadBlockEnrichmentInputs, LoadPackageEnrichmentInputs, LoadProjectEnrichmentInputs, LookupEnrichmentSnapshots, LoadArtifactMetadata, LoadArtifactIndex).
- `StoragePort` mutations: 19 methods (InstallSchema, WriteStructural, TouchOpenStructuralMetadata, CloseProjects, CloseProjectsDefinition, ClosePackages, ClosePackagesDefinition, CloseBlocks, CloseBlocksDefinition, CloseFilePaths, CloseFilePathsDefinition, DeleteRun, WriteEnrichment, UpsertArtifactMetadata, UpsertArtifactIndex, DeleteArtifactIndex, ClearRunID, CopyBranch, DeleteBranch).
- Total = 38, not 39. (SPEC may be counting `LLMCallLedgerWriter.UpsertLLMCallRecords` inside the total; that's one method on a sub-interface.)
- `Logger` methods per `RESEARCH_HYLLA_INVENTORY.md:252-258`: 4 levels (Debug/Info/Warn/Error) + With + 5 mutators (SetLevel/SetReportTimestamp/SetReportCaller/SetTimeFormat/SetPrefix) = 10 methods, not 9.

**Recommendation**: either tighten the counts to match the inventory exactly or qualify with "approximately N" / replace with "method count: see RESEARCH_HYLLA_INVENTORY.md §(d)". Off-by-one on enumerated counts isn't a load-bearing rebuild error but it's the kind of thing a reader will notice and lose trust over.

---

### 8. MEDIUM — `dgraph.Storage` constructor signature drift

**Severity**: medium (single-cite drift; orchestrator reads from inventory, gets wrong shape)

**Evidence**: `main/SPEC.md:119` claims:

> "`internal/adapters/storage/dgraph` — `dgraph.Open(addr string) (*Client, error)` + `dgraph.NewStorage(client *Client) ports.StoragePort`."

`RESEARCH_HYLLA_INVENTORY.md:378-407` lists two seemingly-conflicting forms:
- Line 378: `dgraph.NewStorage(addr, schema string) (*Storage, error)` — 2-arg
- Line 405: `dgraph.NewStorage(client *Client) ports.StoragePort` — 1-arg

The inventory itself has internal drift here. The SPEC follows the second form, but the orchestrator should verify which is current and reconcile with the inventory in a follow-up.

**Recommendation**: orchestrator runs an LSP/hylla-search check on `dgraph.NewStorage` to determine the actual current signature; reconcile both inventory and SPEC. Not a SPEC-author-fault per se, but a reviewable discrepancy.

---

### 9. LOW — SPEC §2.7 mage `dgraph:*` count claim

**Severity**: low (cross-checks fine, but the SPEC pluralizes one count)

**Evidence**: `main/SPEC.md:138` claims:

> "**`dgraph:*` namespace (8)**: `dgraph:start`, `dgraph:stop`, `dgraph:list`, `dgraph:logs`, `dgraph:destroy`, `dgraph:reset`, `dgraph:clean`, `dgraph:help`."

`RESEARCH_HYLLA_INVENTORY.md:520-533` confirms 8 targets. ✓ Correct.

The note "`dgraph:reset` and `dgraph:clean` exist ONLY as mage targets — not as `hylla` CLI subcommands" matches `RESEARCH_HYLLA_INVENTORY_CLI.md:202` ("the mage `dgraph:*` namespace separately exposes `reset`, `clean`, and `help` targets — those are mage-only"). ✓

This finding is just confirming nothing's wrong here. No action required.

---

### 10. LOW — Unverified per-line `AddTool` call sequence

**Severity**: low (claim might be right, can't verify without reading the file)

**Evidence**: `main/SPEC.md:64` claims:

> "Hylla today registers **16 MCP tools** as a static hard-coded sequence in `internal/cli/mcp_tools.go:registerTools` (function span lines 19-212; `AddTool` calls at lines 24/28/33/46/56/63/69/77/85/112/131/148/161/175/187/208)."

`RESEARCH_HYLLA_INVENTORY.md:97-100` confirms 16 tools in `mcpServer.registerTools` at line 20 (off-by-one vs SPEC's 19; trivial). DROP_1 SKETCH §4.4 says the function span is `19-212` and `AddTool` call sequence is "lines 24-211". The per-line breakdown in SPEC (`24/28/33/46/56/63/69/77/85/112/131/148/161/175/187/208`) is 16 specific line numbers — this looks like an honest copy from somewhere but neither the inventory nor DROP_1 SKETCH lists per-call line numbers. Either the orch verified these against `internal/cli/mcp_tools.go` directly, or they're fabricated.

**Recommendation**: orchestrator confirms the per-line breakdown is real (one-shot Read on `internal/cli/mcp_tools.go:19-212`); if fabricated, replace with "16 `AddTool` calls in sequence" (less precise but truthful). The line numbers are not load-bearing for the rebuild — the count and the function span are.

---

### 11. LOW — SPEC §3.5 names a service that's not yet locked

**Severity**: low (forward-looking statement; correctly framed as future)

**Evidence**: `main/SPEC.md:193` claims:

> "**Add at rebuild**: `internal/service/graph_edit/` (DROP_1 Drop 4 deliverable in current-tree, carries forward as a permanent service in the rebuild)."

DROP_1 SKETCH §6.2 line 199 confirms: "`internal/service/graph_edit/` is NOT created in Drop 1 — that's Drop 4's deliverable (new MCP surface, not a refactor of existing code)." ✓ The SPEC framing is correct (forward-looking; cites DROP_1 §7.3 / Drop 4).

No action required; this is confirmation.

---

## Verification of dev-LOCKED + DROP_1 §8 LOCKED decisions

Per the prompt's P14 + P15 explicit list:

- **§8.4 graph-depth lighter-touch (algorithm registry / pluggable)**: SPEC §4.3 explicitly says "The rebuild **does not lock specific algorithms in the SPEC**" + "Algorithm choice is rebuild-drop scope, not SPEC scope." ✓ PASS
- **§5 chat schema-rewriting (option (c))**: SPEC §5.5 explicitly commits to "function-callback fields (`Stream func(string)`, `Progress func(MCPChatProgress)`) are not advertised; consumers pass an MCP-native `progressToken` field instead, and the server emits `notifications/progress` events." ✓ PASS
- **§5 config-mutation EXCLUDED from MCP**: SPEC §5.4 explicitly says "Config-Mutation class stays on the in-process Go boundary. The rebuild's MCP NEVER advertises tools that mutate the user's Hylla configuration." ✓ PASS
- **§8.6 sibling-defer (auto-resolved)**: SPEC §8 has 5 consumers (TUI chain, stil-swift, Solid/Astro Electron, Tillsyn, ta) plus §8.6 raw `.mcp.json` adopters. ✓ PASS — matches research's 5-consumer priority chain.
- **DROP_1 §8.1 dot-style names**: SPEC §1.1.3 + §3.2 + §5.5 all use dot-style (`hylla.graph_edit.add_node` etc.). ✓ PASS
- **DROP_1 §8.2 tier names `scoped-read` / `scoped-edit` / `full`, no `orch`**: SPEC §5.1 + §5.3 + §5.5 use these exact names; no `orch` alias. ✓ PASS
- **DROP_1 §8.3 shadow `auto_cleanup` default false**: SPEC §5.1 table row for Shadow graph names "default `false` per DROP_1 §8.3 LOCKED". ✓ PASS
- **DROP_1 §8.4 mutation tools `hylla.graph_edit.{add_node, add_edge, update_metadata, remove_edge}`**: SPEC §1.1.3 + §3.2 lists all four. ✓ PASS
- **DROP_1 §8.5 schema-rewriting**: SPEC §5.5 + §5.7 both name schema-stripping per DROP_1 §8.5 LOCKED. ✓ PASS
- **DROP_1 §8.6 BOTH CLI flags + env vars**: SPEC §5.6 confirms with explicit Pattern A + Pattern B + Pattern C. ✓ PASS

## Verification of orthogonal-axis disambiguation (P16)

SPEC §5.1 names the 5-axis dynamic-config tuple (Transport / Tool list / Scope binding / Capability tier / Shadow). SPEC §5.3 names the 5 capability classes (Read / Artifact-Mutation / Ingest-Lifecycle / Config-Mutation / Chat-LLM). SPEC §5.1 closing paragraph + §5.3 leading paragraph both explicitly call out the "same number, different concept" disambiguation per droplet 2.3 R2 falsification CE6 — the language is preserved verbatim. ✓ PASS

## Verification of edge contract (P17)

SPEC §4.1 lists: `source_node_id` / `target_node_id` / `relation_kind` / `algo_provenance` / `confidence` / `metadata` / `version_start` + `version_end`. ✓ All required fields present.

## Verification of polyglot adapter shape (P18)

SPEC §6.1 names: `Grammar`, `StructuralMapper`, `EnrichmentHooks`, `RefResolver`. ✓ All four present.

## Verification of `ta` framing (P19)

SPEC §8.5 says "ta is a sibling reference — useful as design input for §6 polyglot tree-sitter (markdown ingestion pattern) and §5 MCP tool design (project-`path`-pinned per-call scope, schema-validated mutation gates), NOT a Hylla consumer." ✓ PASS — frames ta as reference not consumer.

## Verification of `research/` correction (P20)

SPEC §1.3 cites `research/hylla_research_engineering_proposal.md` (not `ro-project.md`); SPEC §12 references the same path correctly. ✓ PASS — droplet 2.3 R2/R3 correction stuck.

## Verification of polyglot tree-sitter day-one rule (P7)

SPEC §1.1.2 names "polyglot tree-sitter from day one" as a hard invariant; SPEC §6 dedicates a full section to polyglot ingestion. ✓ PASS — both locations have the rule.

## Verification of HTTP MCP NOT a target (P9)

SPEC §1.1.1 names stdio MCP only with "HTTP transport is dropped entirely (it lives only in §10 migration and §11 deferred, never as a target capability)." SPEC §10.5 names HTTP MCP transport drop with stdio-only target. SPEC §3.2 names HTTP transport in the "Drop entirely" classification. No mention of HTTP MCP as a target capability anywhere in SPEC §5 (rebuild capability axes). ✓ PASS

## Verification of DROP_1 5-drop arc cite (P6)

SPEC §5 + §5.1 explicitly absorb DROP_1's 5-axis dynamic-config tuple with citations to DROP_1 Drop 2 / Drop 3 / Drop 4. SPEC §12 references `workflow/drops/DROP_1_MCP_SERVICE_LAYER/SKETCH.md`. ✓ PASS

## Verification of successor-framing (P8)

SPEC §1 prose explicitly states "deliberately avoids successor-framing ('v2', 'version 2', 'next-gen Hylla', ...)" — that's the rule statement itself, allow-listed per SKETCH §7.8(b). Spot-check for other matches: third-party version refs (`Charm v2`, `bubbletea/v2`, `lipgloss/v2`, `GoReleaser v2`, `golangci-lint v2`, `Dgraph v25`, `dgraph_v25.dql`, `Astro 5`) all on the third-party allow-list per the orchestrator-supplied audit. No own-prose successor framing detected in SPEC. ✓ PASS

## Verification of `mage check` reference (P10) + self-reingest (P11)

SPEC §7.1: "`mage check` from the primary worktree must pass green before any drop closes." ✓ PASS (consistent with SKETCH §7.10).

SPEC §10.4 names the self-ingest baseline migration; consistent with SKETCH §7.11 closeout-time-only concern. ✓ PASS

## Verification of §3.8 commitment to defer per-config-field labels (P13)

SPEC §3.8: "The rebuild commits to applying carry-forward / redesign / drop labels per config field at rebuild-drop time, with the per-field anchors captured in `RESEARCH_HYLLA_INVENTORY_CONFIG.md`. No per-field labels are committed in this SPEC (lighter-touch per dev decision). The §7.13 sentinel verifies labels are applied at SPEC-§3-ingest time during rebuild drops, not at this SPEC's authoring time." ✓ PASS — explicit deferral commitment recorded.

## Hylla Feedback

N/A — this review touched only markdown files (SPEC.md, SKETCH.md, three RESEARCH_*.md, DROP_1 SKETCH). Hylla is Go-only today; no Hylla queries needed for this proof pass. The factual checks against current-tree Go code (subcommand list, root flags, config sections, env vars, TUI screen IDs) were resolved through the inventory MDs (which themselves rest on Hylla queries by Agent A); the proof reviewer treats those research MDs as the authority per SKETCH §6.4 / §7.3 / §7.13.

## Premises / Evidence / Trace / Conclusion / Unknowns

**Premises**

- SPEC is the rebuild's truth-source per DROP_2 SKETCH §1.6 + §2.3.
- Research MDs (`RESEARCH_HYLLA_INVENTORY.md`, `RESEARCH_HYLLA_INVENTORY_CLI.md`, `RESEARCH_HYLLA_INVENTORY_CONFIG.md`, `RESEARCH_VISION_DISTILLATION.md`, `RESEARCH_CONSUMER_CONTRACTS.md`) are the synthesis substrate per SKETCH §6.1.
- SKETCH §7 acceptance criteria are yes/no-verifiable; build-QA's job is to enforce per-criterion sentinels.

**Evidence**

- SPEC.md `:1-702` read end-to-end.
- SKETCH.md `:1-265` read end-to-end (12 acceptance criteria + 8 open decisions + dev-LOCKED §8 sign-off).
- `RESEARCH_HYLLA_INVENTORY.md` first 700 lines read (CLI + MCP tools + TUI + ports + service entrypoints + error contracts + mage targets + non-Go artifacts).
- `RESEARCH_HYLLA_INVENTORY_CLI.md` `:1-273` read (per-flag enumeration).
- `RESEARCH_HYLLA_INVENTORY_CONFIG.md` `:1-80` read (TOML section + per-field anchors).
- `RESEARCH_VISION_DISTILLATION.md` read end-to-end (10 axes a-j + 5 drift findings + axes table).
- `RESEARCH_CONSUMER_CONTRACTS.md` first 150 lines read (5-consumer priority chain + 42-method TUI Service breakdown).
- DROP_1 SKETCH §3-8 read for §8 LOCKED decisions (8.1-8.6) + §7.3 shadow-tool list (`copy / delete / diff / merge`).

**Trace**

For each P-criterion in the prompt:
- P1 (file existence) — confirmed via `wc -l` (702 lines).
- P2 (12 sections) — SPEC has §1-§12 ✓.
- P3 (every external surface in SPEC §2 with 4 sub-fields) — SPOT-CHECK FAILED on subcommands, root flags, TUI screens, TOML config sections, env vars (Findings 1, 2, 3, 4, 5).
- P4 (vision axes) — SPOT-CHECK FAILED on axes (e), (g), (i), (j) (Finding 6).
- P5 (consumers) — PASS (5 consumers + raw `.mcp.json` § 8.6).
- P6 (DROP_1 5-drop arc) — PASS (§5.1 + §12).
- P7 (polyglot day-one in §1 + §6) — PASS.
- P8 (no own-prose successor-framing) — PASS.
- P9 (no HTTP MCP target) — PASS.
- P10 (mage check note) — PASS.
- P11 (self-reingest §10) — PASS.
- P12 (research-MD coverage sentinel) — PARTIAL FAIL (4 vision axes uncited per Finding 6).
- P13 (config-field §3.8 deferral commitment) — PASS.
- P14 (4 dev decisions) — PASS for all four.
- P15 (DROP_1 §8.1-8.6 LOCKED) — PASS for all six.
- P16 (5-axis vs 5-class disambiguation) — PASS.
- P17 (edge contract fields) — PASS.
- P18 (polyglot adapter shape) — PASS.
- P19 (ta framing) — PASS.
- P20 (research/ correction) — PASS.

**Conclusion**

`fail` — primarily on §2.1 / §2.3 functional inventory factual fabrications (Findings 1-5) plus §1 / §3 / §4 / §11 silent omission of vision axes (e) / (g) / (i) / (j) (Finding 6). The dev-LOCKED §5 decisions and DROP_1 §8 LOCKED decisions all carry forward correctly; the cross-artifact graph + polyglot ingestion + capability-axis disambiguation are correctly structured. The fixes are surgical:

1. Replace §2.1 subcommand / root-flag / TOML-section / env-var prose with the literal lists from `RESEARCH_HYLLA_INVENTORY.md` + `RESEARCH_HYLLA_INVENTORY_CLI.md` + `RESEARCH_HYLLA_INVENTORY_CONFIG.md`.
2. Replace §2.3 TUI screen list with the literal IDs from `RESEARCH_HYLLA_INVENTORY.md:151-162`.
3. Either cite axes (e) / (g) / (i) / (j) in SPEC §1 / §10 / §11 or explicitly defer in §11 with rationale + closeout entry.
4. Tighten the per-port method counts (Finding 7) and the per-line `AddTool` claim (Finding 10) — minor precision fixes.

After these fixes the SPEC will support all 13 SKETCH §7 acceptance criteria and earn its role as the rebuild's truth-source.

**Unknowns**

- 1.u.1 Whether the per-line `AddTool` breakdown in SPEC §2.2 (`24/28/33/46/56/63/69/77/85/112/131/148/161/175/187/208`) is verified or fabricated. Routes to orchestrator for a Read-pass over `internal/cli/mcp_tools.go:19-212`.
- 1.u.2 The `dgraph.NewStorage` constructor signature drift in `RESEARCH_HYLLA_INVENTORY.md:378` vs `:405` (2-arg vs 1-arg form). Routes to orchestrator for an LSP/hylla-search check.
- 1.u.3 Whether axis (g) Phase 1 / Phase 2 product-phase split should land as a SPEC invariant or be deferred. Per `RESEARCH_VISION_DISTILLATION.md:371` "Conflict: Hylla's Phase 1 Electron app requires Phase 2 `stil-solid` shell components" — the vision research itself flags this as needing orchestrator-side reconciliation. Routes to dev / orch.
- 1.u.4 Whether axes (i) license-permanence and (j) profit-sharing-data-model rise to SPEC §1 hard invariants or stay descriptive. Per the research file's "Implication for the rebuild" subsections both are framed as falsifiable; orchestrator decision needed.

## TL;DR

- T1 SPEC §2 functional inventory has multiple factual fabrications: subcommands list invents `chat`/`dql`/`graphs`/`runs`/`task`/`version` and misses `llm-config`/`history *`/`interactive`; root flags are wrong (no `--log-format`/`--no-color`/`--json`/`--quiet`/`--verbose` exist); TOML sections invent `[core]`/`[update]`/`[bootstrap]` and miss `[dgraph]`/`[cli]`/`[lsp]`/`[ingest]`; env-vars invent `HYLLA_GRAPH_*` and `HYLLA_PROVIDER_*`; TUI screen IDs invent `setup`/`graph_select`/`mcp`/`inspect_version`/`delete` and miss `chat-setup`/`repo-delete`/`llm-config`/`readme`/`env-entry`. Findings 1-5, severity high.
- T2 Four `RESEARCH_VISION_DISTILLATION.md` axes — (e) per-ecosystem workspace linking, (g) product-phase split, (i) license-permanence, (j) profit-sharing-data-model — are neither cited in SPEC nor explicitly deferred in §11. SKETCH §7.4 + §7.12 violation. Finding 6, severity high.
- T3 Minor precision drifts: `StoragePort` 38 vs 39 methods, `Logger` 10 vs 9 methods (Finding 7); per-line `AddTool` breakdown unverified (Finding 10); `dgraph.NewStorage` constructor inventory has internal drift (Finding 8).
- T4 All 4 dev-LOCKED §5 decisions (graph-depth lighter-touch / chat schema-rewriting / config-mutation exclusion / sibling-defer auto-resolved) and all 6 DROP_1 §8 LOCKED decisions (dot-style names / tier names / shadow auto_cleanup default / mutation tool names / schema-rewriting / both flags + env vars) carry forward correctly. PASS on every dev-LOCKED + DROP_1-LOCKED point.
- T5 Capability-axis disambiguation (5-axis tuple vs 5-class capability) is correctly structured per droplet 2.3 R2/R3 falsification fixes. Edge contract fields (relation_kind / algo_provenance / confidence / version_start+end) all named. Polyglot adapter shape (Grammar / StructuralMapper / EnrichmentHooks / RefResolver) all named. `ta` correctly framed as reference not consumer. `research/` directory correctly named. PASS on structural design.
- T6 Verdict: **fail** with surgical revision path. After §2 inventory rewrite + axis-coverage decision + minor precision fixes, the SPEC supports SKETCH §7 acceptance criteria. The structural design is sound; the surface inventory needs literal-from-research correction.
