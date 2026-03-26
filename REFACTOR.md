# Hylla Refactor Plan (Core + Components + Pakets)

Status: 2026-02-21 (working draft)

## North Star

- Core Hylla install must support remote, retrieval-first workflows immediately.
- Local graph ingest and language support must be modular and installable/removable without refactoring core.
- TUI, CLI, and MCP must always know what capabilities are available and fail with actionable, structured errors.

## Terminology (Locked)

- `component`: smallest installable Hylla capability unit (usually one binary or service capability).
- `paket`: user-facing bundle of components.
- `core paket`: required paket with the main `hylla` binary and baseline runtime.
- `capability`: named feature exposed by installed components (for example `retrieve.query`, `ingest.lang.go`).
- `components manager`: core runtime subsystem that installs, updates, removes, validates, and inventories components.

## Confirmed Product Decisions

- Hylla is remote-first and consume-first.
- Graph retrieval and graph management are separate surfaces.
- `hylla` remains TUI-first by default.
- CLI mode is explicit via subcommands/flags; headless/no-TUI mode is required for cloud use.
- TUI code stays in the core binary.
- Core must work even when no ingest/language pakets are installed.
- Local ingest capabilities are optional add-ons.
- Each language is a separate binary/component. Never combine two languages in one binary.
- Go is the first language paket.
- Homebrew installs/upgrades core; Hylla manages optional components/pakets.
- `brew upgrade hylla` updates core plus component manifests; installed components then update independently to latest compatible versions.
- Component versions are independent (no lockstep version numbers).
- External tools (`git`, Docker, etc.) are required only for workflows that need them.
- Source topology for this refactor is one repository and one Go module.
- Runtime/distribution topology is multi-binary via components/pakets.
- Local MCP transport remains stateless.
- User-facing MCP surfaces are two:
  - `remote MCP` (Hylla-managed, auth-protected).
  - `local-dev MCP` (user-managed for local graph/dev workflows).
- Any optional local remote-proxy/bridge is an implementation detail, not a third product surface.
- Local MCP tool exposure is selected at MCP startup (TUI/CLI) via presets/groups.
- Running multiple local MCP endpoints with different tool profiles is the default strategy for reducing agent context load.
- Managed remote MCP is a separate surface (not user-managed locally) and exposes a limited remote-first toolset.
- MCP-native dynamic discovery/update support is in scope now:
  - `tools/list` pagination support.
  - `notifications/tools/list_changed` when effective tool availability changes.
- Tool visibility is not authorization; tool call authorization/capability enforcement happens server-side at call time.
- Client compatibility fallback is required:
  - clients with live refresh support benefit immediately from dynamic updates,
  - clients without live refresh still work via startup/reconnect tool discovery.
- TUI framework migration will be phased (no big-bang cutover).
- Huh is a transitional dependency and is targeted for full removal from runtime paths.

## API Layer Rule (Locked)

- Endpoint/business logic lives in shared API-client components.
- MCP, TUI, CLI, and internal graph flows call the same API-client logic.
- Retrieval API client and management API client are separate surfaces/components.
- Retrieval MCP and management MCP must not duplicate endpoint logic; they call the API layer.

## Core Paket Scope (Required)

The `core paket` always includes:

- Main `hylla` binary with TUI + CLI routing.
- Retrieval API client logic.
- Local MCP runtime/launcher with profile-based tool exposure.
- Remote auth/session handling.
- Component inventory + manifest validation.
- Capability registry and command gating.
- Shared error/telemetry/logging contracts.

The `core paket` explicitly excludes:

- Local graph ingest execution.
- Language parsers/resolvers.
- Management MCP for graph creation/mutation.

## Optional Pakets and Components

- `ingest paket` (optional):
  - Local ingest orchestrator.
  - Management API client + management MCP.
  - LLM triage/review orchestration for uncertain file inclusion.
- `go paket` (optional):
  - Go language runtime component.
  - Tree-sitter Go grammar + query pack.
  - Go semantic resolver integration (`gopls`/`go/packages` logic).
  - Go-adjacent format components as separate components (`tmpl`, `json`, `yaml`, `toml`, `sql`, `proto`, `openapi`, Docker/CI formats as needed).
- Future language pakets follow the same pattern and can reuse format components.

## Supported Installation Profiles (Target)

- Profile A: `core` only.
  - Supports remote retrieval and local retrieval-only MCP profiles.
- Profile B: `core` + `ingest`.
  - Supports graph management operations, but only for installed language components.
- Profile C: `core` + `ingest` + `go`.
  - Supports Go local ingest + retrieval + management.
- Profile D: `core` + `ingest` + multiple language pakets.
  - Supports mixed-language ingest based on installed capabilities.

## MCP Endpoint and Tool-Profile Strategy (Locked for Refactor)

- Treat local and remote MCP as separate surfaces with separate operational models.
- Use a shared protocol contract across both surfaces, but keep operational/security boundaries distinct.
- Local MCP (user-managed, TUI/CLI launched):
  - Uses stateless Streamable HTTP.
  - Requires tool-profile selection at server creation time.
  - Supports sensible presets for quick startup plus explicit group selection for advanced users.
  - Expected pattern for context control is multiple endpoints, each with intentionally narrow tool scope.
- Remote MCP (managed service, not locally launched by users):
  - Exposed by Hylla-managed infrastructure.
  - May be consumed directly by clients or through an optional local bridge/proxy, but remains one remote MCP surface in product docs.
  - Default toolset is intentionally limited to remote-safe retrieval and lightweight intake actions (for example repo-add requests).
  - Does not require local TUI orchestration.
- Dynamic tool-catalog behavior (required in this refactor):
  - `tools/list` must support pagination for large catalogs.
  - Servers must emit `notifications/tools/list_changed` when effective tool sets change (deploy rollout, config/profile change, auth/capability change).
  - Stateless mode must return deterministic tool visibility based on request context (profile/auth/capabilities), without requiring sticky session state.
  - If a client does not react to live list-changed notifications, behavior remains correct on reconnect/startup `tools/list`.
- Security/correctness requirement:
  - Tool filtering in `tools/list` reduces noise but is not a security boundary.
  - Every `tools/call` must re-check auth/capability/dependency gates and return structured actionable errors on denial/missing prerequisites.
- Local preset intent (minimum required set):
  - `retrieval-min`: read/query/navigation tools only.
  - `retrieval-plus`: retrieval-min + repo/graph discovery helpers.
  - `dev-local`: retrieval + ingest/management tools when required pakets are installed.
  - `custom`: explicit group selection.
- Tool groups must map to capability contracts so unavailable pakets/deps fail with structured actionable errors.
- TUI and CLI MCP creation flows must expose:
  - preset shortcuts,
  - custom group selection,
  - clear warnings when selected groups depend on missing pakets or external deps.
- Documentation requirement:
  - Clearly recommend multiple MCP endpoints for context-window control.
  - Provide concrete examples of endpoint profiles (for example one retrieval-only endpoint and one local-dev endpoint).
  - Clarify that remote managed MCP is a separate surface from local MCP instances.

## Codebase Topology (Locked for Refactor)

- Hylla remains a single repository as the source of truth for core, ingest, MCP, and language components.
- Hylla remains a single Go module for this refactor horizon.
- Multiple runtime binaries are built from `cmd/...`; each binary maps to a component capability surface.
- Components/pakets are runtime packaging and capability units, not automatic Go module boundaries.
- Shared implementation stays in `internal/...` packages to keep refactors cheap and prevent accidental public API lock-in.
- Public package surfaces are introduced only when external compatibility guarantees are intentional and resourced.
- Cross-component contracts are expressed through explicit interfaces/capability manifests, not implicit package coupling.
- Package boundaries must stay acyclic and capability-oriented so language/runtime additions do not force core rewrites.

## Module and Repository Split Policy (Future, Not Default)

- Default policy: do not split into multiple modules or repos during this refactor unless split triggers are met.
- Valid split triggers:
  - Separate ownership/governance with different review/release control needs.
  - Distinct security/compliance boundaries that require isolated CI, secrets, or access controls.
  - Stable external API surface that needs independent semantic versioning and compatibility policy.
  - Persistent dependency/version conflicts that cannot be resolved cleanly inside one module.
  - Distinct lifecycle/SLA requirements where one subsystem must ship independently of core cadence.
- Non-triggers (not enough reason alone):
  - Binary count growth.
  - Assumed future scale without current operational pain.
  - Preference for conceptual neatness without measurable maintenance gain.
- If a split trigger appears, require an explicit design decision record before splitting:
  - Define ownership boundary.
  - Define compatibility contract.
  - Define release and rollback process.
  - Define CI/test and support cost delta.
  - Define migration plan for existing users/components.

## Architecture Refactor Target

### 1) Keep adapters only at stable infrastructure boundaries

Adapters should exist for:

- Storage backends.
- Git transport.
- LLM provider transport.
- Observability/logging sinks.
- Component transport/runtime execution (single generic adapter).

Language-specific logic should not live in core adapter/port surfaces. It belongs inside installable language components.

Post-structural execution follow-up:

- `embeddings_only` and `full_enrichment` must share one processor-owned logging/progress contract.
- completed/total semantics, `INFO` vs `DEBUG` policy, and process-log formatting must be mode-agnostic.
- mode-specific branches should only define work outputs/outcomes, not independent logging/counting behavior.
- investigate and fix the TUI process-log pane scrolling regression in ingest/update views; recent dogfooding shows the log view no longer scrolls correctly, so the pane/input wiring needs a focused follow-up.

### 2) Replace Go-shaped ports with capability-driven component contracts

Current core ports are Go-coupled. Refactor to generic component contracts that expose capabilities.
Every ingest-related component must declare:

- Provided capabilities.
- Required capabilities/components.
- Required external tools (with version constraints).
- Supported OS/arch.
- Health-check behavior.
- Component API compatibility range.

### 3) Use out-of-process component execution

To support macOS/Linux/Windows and independent component versions:

- Components run as separate processes.
- Core communicates through a stable transport contract.
- Do not use Go `plugin` as the primary extension mechanism.

## Capability Registry and Routing (Must-Have)

At startup, core does:

1. Discover installed component manifests.
2. Verify signatures/checksums and compatibility.
3. Build capability graph.
4. Expose capability state to TUI/CLI/MCP.
5. Run lightweight health checks on-demand for required capabilities.

Command behavior:

- Commands declare required capabilities.
- If capability is missing/unhealthy/outdated, command is blocked before execution.
- Retrieval-only commands never require ingest capabilities or local-ingest external deps.
- Ingest commands require ingest/language capabilities and their external deps.

## Error and Logging Contract (Must-Have)

All surfaces (TUI/CLI/MCP) consume the same structured failure shape:

- `error_code`
- `message`
- `required_capabilities`
- `missing_components`
- `missing_external_deps`
- `suggested_actions`
- `can_continue_without_unsupported_files`
- `correlation_id`

Required behavior:

- TUI: modal with install/update/skip/cancel actions.
- CLI: readable text by default, structured output option for automation.
- MCP: strict machine-readable error payload for agent follow-up.
- Logs always include capability + component + version + `correlation_id`.

## Component Lifecycle and Update Behavior

### Install/update

- Core checks installed component versions against manifest at launch.
- Default UX: prompt to update outdated components on each launch (configurable).
- Updates are compatibility-aware (component API version range must match core).
- If update fails, rollback to last known good component version.

### External dependencies

- Checked only when a workflow needs them.
- Missing/unsupported versions produce actionable guidance.
- Retrieval workflows must not be blocked by missing local-ingest deps.

### Uninstall/cleanup

- Use OS-default user paths with override.
- Uninstall removes component binaries and orphaned metadata safely.
- Keep logs/cache cleanup explicit and reversible.
- Reference-count shared assets to avoid breaking other components.

## Ingestion File Selection and LLM Triage (Must-Have)

### Deterministic first, LLM for uncertainty

1. Installed components classify files deterministically.
2. Files with low confidence or unresolved linkage become `uncertain`.
3. LLM triage reviews uncertain files with repo + graph context.
4. LLM returns include/exclude + confidence + rationale.

### User/agent interaction

- Modes in config:
  - `strict`: always require explicit review for uncertain files.
  - `assist`: prompt only below threshold.
  - `auto`: LLM decides and logs rationale/confidence.
- TUI ingestion includes built-in chat review flow.
- MCP ingestion returns uncertainty decisions for agent action.
- Users can persist choices in config (including "do not ask again" style behavior).
- TUI must support safe TOML config discovery/editing for these controls.

### Missing language component behavior

If repo contains files requiring a missing component:

- Core reports missing component/paket.
- Offer install now, skip unsupported files, or cancel run.
- If user chooses skip, ingest continues only for supported files and records a warning artifact.

### Docs ingestion dependency

This triage system is a prerequisite for docs ingestion.
The same uncertainty/review pipeline must be reusable for:

- code file inclusion now.
- docs-to-code linking and community/cluster inference later.

## Tree-sitter Strategy (Extensibility Constraint)

- Tree-sitter is parser-first for most languages, but not mandatory for every language.
- Core must not hardcode any grammar.
- Each language component ships its own grammar + query pack and advertises support via manifest.
- Format components (`tmpl`, etc.) can map files to parent language components or expose standalone parsing capability.
- Semantic stages (definitions/references/types) are optional per component and capability-declared.

## TUI Stack Migration (Bubble Tea/Bubbles/Lip Gloss v2 + Huh Removal)

### Current TUI dependency state (2026-02-21 snapshot)

- Mixed stack in-tree:
  - `charm.land/lipgloss/v2` already used in CLI error rendering.
  - Most TUI code still imports `github.com/charmbracelet/bubbletea`, `github.com/charmbracelet/bubbles`, and `github.com/charmbracelet/lipgloss`.
  - TUI and interactive flows currently depend heavily on `github.com/charmbracelet/huh`.
- Current footprint (approximate, repository scan):
  - Bubble Tea imports in `internal/cli` + `internal/cli/tui`: 23 files.
  - Bubbles imports: 9 files.
  - Lip Gloss v1 imports: 6 files.
  - Huh usage sites (`huh.`): ~391.
  - Files importing Huh: 14.

### Why Huh was adopted

- Rapid delivery of multi-step forms/wizards without writing large custom state machines.
- Declarative `Input`/`Select`/`Confirm` UX reduced implementation time for setup and config flows.
- Good default form behavior for TUI-first workflows.

### Why we are phasing Huh out

- Huh is the primary blocker/risk point for full TUI stack migration to the v2 module family.
- It adds an abstraction layer that limits custom interaction control in complex flows.
- We want one consistent interactive layer (Bubble Tea + Bubbles) to reduce framework coupling.
- Long-term maintainability and migration speed improve when forms use first-party Bubbles components directly.

### Pros and cons of migrating now

Pros:

- Better alignment with current Charm v2 direction and terminal I/O model.
- More explicit control over input/output/background/color handling in terminal and remote/SSH contexts.
- Cleaner long-term architecture by removing mixed v1/v2 runtime dependencies.

Cons:

- Bubble Tea/Bubbles/Lip Gloss v2 are still in prerelease channels (RC/beta as of this date).
- Huh v2 is not yet a stable tagged release, increasing integration risk if retained.
- Migration touches many interactive surfaces and test fixtures, so churn is non-trivial.

### Decision and execution approach

- Decision: remove Huh from Hylla runtime paths in phases.
- Decision: avoid a one-shot migration; keep behavior stable while replacing the form layer.
- Decision: preserve existing keybindings and user flow semantics during migration.

### Phased plan (locked direction)

Phase 1: isolate form interactions behind Hylla-owned interfaces.

- Introduce internal form abstractions so screens do not depend directly on Huh APIs.
- Preserve current UX while reducing direct coupling.

Phase 2: replace Huh flows with Bubbles-native implementations.

- Migrate `inspect`, `inspect version`, `dgraph`, env entry, and interactive menu/status forms first.
- Keep chat and process management behaviors unchanged from user perspective.

Phase 3: complete TUI API migration to Bubble Tea/Bubbles/Lip Gloss v2.

- Move imports to `charm.land/*/v2`.
- Update model/view contracts and message handling where required.
- Remove remaining v1-only assumptions and compatibility shims.

Phase 4: decommission Huh dependency.

- Remove Huh imports from runtime code.
- Keep only temporary test helpers if needed during transition; then remove.
- Drop Huh from `go.mod` once runtime is clean.

Phase 5: hardening and regression validation.

- Re-run TUI functional coverage and VHS scenario coverage.
- Validate cross-OS behavior (macOS/Linux/Windows) in CI.
- Confirm no user-visible regressions in setup, inspect, chat, and process management flows.

### Huh decommission acceptance criteria

- No runtime package imports `github.com/charmbracelet/huh`.
- TUI/CLI interactive flows preserve existing behavior and keybindings.
- Bubble Tea/Bubbles/Lip Gloss module usage is internally consistent (no mixed-runtime v1/v2 split in TUI path).
- All TUI/MCP/CLI interaction tests and VHS coverage pass for migrated flows.

## Known Go-Coupled Code That Must Be Refactored

These are concrete places where core is currently Go-specific and must move behind component/capability boundaries.

### Port and adapter coupling

- `internal/ports/parser.go:13`
- `internal/ports/lsp.go:13`
- `internal/adapters/parser/treesitter/parser.go:13`
- `internal/adapters/parser/treesitter/parser.go:36`
- `internal/adapters/lsp/gopls/client.go:418`

### Global preflight coupling

- `internal/cli/runner.go:47`
- `internal/cli/preflight.go:15`
- `internal/cli/preflight.go:18`

### CLI/MCP ingest wiring duplication + Go assumptions

- `internal/cli/inspect.go:280`
- `internal/cli/inspect.go:299`
- `internal/cli/inspect.go:304`
- `internal/cli/inspect.go:529`
- `internal/cli/inspect.go:549`
- `internal/cli/inspect.go:622`
- `internal/cli/mcp_ingest.go:321`
- `internal/cli/mcp_ingest.go:340`
- `internal/cli/mcp_ingest.go:345`

### Hardcoded `.go` discovery and diff filters

- `internal/ingest/structural/runner.go:71`
- `internal/ingest/structural/runner.go:99`
- `internal/ingest/structural/runner.go:137`
- `internal/ingest/structural/runner.go:212`
- `internal/ingest/structural/fileset.go:108`
- `internal/ingest/structural/fileset.go:183`
- `internal/cli/ingest_plan.go:81`
- `internal/cli/ingest_plan.go:85`

### Go module/toolchain assumptions in shared flow

- `internal/ingest/structural/fileset.go:225`
- `internal/ingest/structural/type_index.go:17`
- `internal/ingest/structural/type_index.go:235`
- `internal/ingest/structural/moduleinfo.go:17`
- `internal/lang/go/relations.go:20`

Requirement: run a complete repository audit for additional hardcoded language gates and move all of them behind component discovery/capability logic.

## Edge Cases and Required Behavior (Acceptance Matrix)

- Core-only install: retrieval/TUI/MCP retrieval works with zero ingest components.
- Headless cloud runtime: `hylla` can run without TUI interaction and without TTY.
- Missing ingest paket: ingest entrypoints block with actionable install options.
- Missing language component in mixed-language repo: offer install/skip/cancel.
- Missing external tool for selected ingest capability: block only that workflow.
- Outdated component: prompt update; allow deferred choice per policy/config.
- Incompatible component API version: hard block component usage with rollback guidance.
- Interrupted update/install: auto-recover to last known good state.
- Offline mode with required update unavailable: allow non-dependent workflows.
- Multiple Hylla processes updating simultaneously: prevent corruption with update locking.
- User chooses skip unsupported files: run succeeds with explicit partial-ingest warnings.
- MCP/agent workflow: uncertainty and missing-component decisions are always machine-readable.
- Brew upgrade with non-matching component versions: system remains valid if compatibility checks pass.
- Uninstall paket: remove only unreferenced components and preserve shared dependencies.

## Cross-OS Test and Release Requirements

- Build/test matrix for macOS, Linux, and Windows in CI.
- Include smoke tests for each installation profile (A-D).
- Add scenario tests for capability-missing, component-outdated, and external-dep-missing paths in TUI/CLI/MCP.
- Test component install/update rollback paths on every OS.
- Keep local macOS development flow simple; rely on CI for authoritative non-mac validation.

## CI and Test Strategy (Monomodule + Multi-Binary)

- Keep monomodule developer ergonomics while scaling CI by scope and confidence tiers.
- PR fast path (required on every PR):
  - Run lint/format/static checks.
  - Run tests for changed packages and directly impacted dependents.
  - Build impacted binaries from `cmd/...`.
  - Run focused capability smoke tests for touched component surfaces.
- Extended path (scheduled and pre-release):
  - Full repository tests across all packages.
  - Full binary build matrix for macOS/Linux/Windows.
  - Integration scenarios for retrieval-only, ingest-enabled, and mixed-component installs.
  - Update/install/rollback scenario coverage.
- Release gate (must pass before shipping):
  - Full cross-OS matrix.
  - Full TUI/CLI/MCP critical-path validation.
  - Component compatibility and manifest verification.
- CI optimization rules:
  - Use package/test result caching aggressively.
  - Partition long suites by package/component domain.
  - Keep deterministic tests in required fast path; keep expensive full-suite coverage in scheduled/release tiers.
- Testing policy objective:
  - Avoid making every PR pay full matrix cost.
  - Preserve confidence for component interoperability through scheduled and release-level full coverage.

## Refactor Workstreams and Definition of Done

### Workstream A: capability and component runtime foundation

Done when:

- Core discovers installed components and builds capability graph.
- Command routing is capability-gated across TUI/CLI/MCP.
- Structured error contract is used end-to-end.

### Workstream B: remove Go assumptions from core orchestration

Done when:

- Shared ingest orchestration is language-agnostic.
- Global preflight no longer hard-requires Go tooling.
- All known hardcoded `.go` and `go.mod` discovery logic is moved or capability-gated.

### Workstream C: paket/component manager

Done when:

- Install/update/remove/list/status flows exist and are safe.
- Manifest signature/checksum validation and rollback are implemented.
- `brew upgrade hylla` + runtime component updates work coherently.

### Workstream D: LLM uncertainty + review pipeline

Done when:

- `strict|assist|auto` modes are implemented with config persistence.
- TUI and MCP both support uncertainty resolution.
- Missing component and skip-path behavior is deterministic and logged.

### Workstream E: go paket as first migrated language

Done when:

- Go ingest runs entirely through the component boundary.
- Core has no direct dependency on Go parser/LSP DTOs.
- Mixed supported/unsupported files behave per the acceptance matrix.

### Workstream F: TUI stack migration + Huh decommission

Done when:

- All runtime TUI flows run without Huh.
- TUI interactive forms are implemented with Hylla-owned abstractions over Bubbles primitives.
- Bubble Tea/Bubbles/Lip Gloss usage is version-family consistent for the TUI runtime path.
- Existing TUI behavior (menus, setup, inspect, chat, logs, shortcuts) is preserved and covered by tests/VHS.

### Workstream G: MCP profile-scoped tool exposure

Done when:

- Local MCP creation (TUI/CLI) supports preset and custom tool-profile selection.
- Stateless local MCP mode remains the default and is validated end-to-end.
- Running multiple local MCP endpoints with different profiles is documented and covered by scenario tests.
- Remote MCP is documented as a separate surface with limited default tool scope.
- MCP `tools/list` pagination is implemented and validated for large tool catalogs.
- MCP `notifications/tools/list_changed` emission is implemented for effective tool-catalog changes.
- Compatibility fallback is validated:
  - clients with live refresh update in-session,
  - clients without live refresh recover correctly on reconnect/startup.
- Server-side `tools/call` authorization/capability checks are enforced independent of list visibility.
- Missing capability/paket/dependency behavior for selected tool groups returns structured actionable errors.

## Open Decisions (Need Final Lock)

- User-facing command defaults:
  - `hylla paket ...` for bundle workflows.
  - `hylla component ...` for advanced low-level operations.
- Exact per-OS default paths for:
  - config
  - component binaries
  - mutable component cache/state
- Default update prompt behavior:
  - always-on prompt at launch (current preference), with explicit config override.
- Optional hardened build profile:
  - default shipping keeps TUI included.
  - optional build tag to strip TUI for minimal server images is non-default.
- v2 timing policy for TUI framework dependencies:
  - adopt prerelease versions now for faster convergence,
  - or pin migration branch until the next stable release line.

## Roadmap / Possible Future: Advanced Adaptive Tool Selection

This section covers only post-refactor adaptive enhancements beyond the locked baseline above.

- Baseline already in this refactor:
  - profile-scoped endpoints,
  - MCP-native dynamic list/update support (`tools/list` pagination + `tools/list_changed`),
  - deterministic compatibility fallback for non-live-refresh clients.
- Future scope (not baseline):
  - intent-driven progressive tool reveal and client-orchestrated discovery flows,
  - optional per-session adaptive tool planning layers on top of stateless profile baselines,
  - deeper client-specific deferred-loading integrations when standards/client behavior become stable.
- Future path to make MCP lighter and more adaptive (post-refactor):
  - Keep startup minimal with profile-scoped endpoints and dynamic list/update baseline.
  - Add telemetry on tool discovery payload sizes and planner prompt/tool-catalog token cost.
  - Evaluate opt-in adaptive modes only after profile-scoped endpoints are stable:
    - progressive tool reveal by intent/group,
    - hybrid static+adaptive strategy with deterministic fallback,
    - client compatibility fallback when live tool refresh is not supported.
  - If adaptive mode is introduced later, keep static profile endpoints as the guaranteed baseline.
  - At implementation kickoff for adaptive/deferred loading, re-run standards/adoption research (MCP spec + major MCP clients, including Codex/OpenAI and Anthropic) and only adopt paths that are demonstrably common and production-stable at that time.

---

This document is the working contract for the refactor. New code should only be added if it reinforces this component/capability architecture and does not reintroduce language-specific behavior into core.
