# Sibling-repo consumer contracts research (Droplet 2.3 deliverable)

Per `SKETCH.md §5.3` brief (refined by plan-QA Round 2). Captures, per consumer, both the **current call shape** (what the consumer calls Hylla today on the current tree) and the **target call shape** (what it should call after the rebuild). One `##` section per consumer (sentinel-grep-stable for `SKETCH.md §7.5` + `§7.12`). Six labeled fields per section: Current call shape / Target call shape / Surface consumed / Scope binding expected / Capability classification needed / Data shape returned.

**Hylla is pre-MVP.** This document deliberately uses "rebuild" / "current tree" / "redesigned" / "the new tree" / "the foundation" — never successor-framing.

## Scope at a glance

Five priority-chain consumers, in build-order (per dev decision recorded in `SKETCH.md §1.5` + `§5.3` + `§8.8`):

1. `stil-swift` — Swift app. Greenfield skeleton (README + LICENSE only). No Hylla integration today.
2. Bubbletea TUI consumer chain — `lykta` (greenfield Go TUI styling adapter) **plus the current `internal/cli/tui/` surface** (consumer-contract baseline; must keep working).
3. solid/astro electron + web — third in build-order chronologically; **architectural primary UI** for non-developer reach per `hylla-project.md:146` + `hylla-architecture.md §1.1`. Both framings captured.
4. `tillsyn` — orchestrator-side stdio-MCP-consumer integration (Tillsyn dispatches subagents whose `tools_allow` may include Hylla MCP).
5. `ta` — markdown parsing reference, **not a Hylla consumer** (does not import Hylla). Captured for completeness.

Skip-list (skim-only, no load-bearing current-tree consumer surfaced): `ro-vim`, `laslig`, `research`. None deferred for `SKETCH.md §8.6` dev judgment.

**Surface vocabulary used below.** Hylla currently exposes three external surfaces in committed code: (a) the `hylla` CLI binary's subcommands (`hylla mcp`, `hylla inspect`, `hylla update`, `hylla dgraph:*`, etc.), (b) an MCP server invoked via `hylla mcp`, and (c) the Bubble Tea TUI in `internal/cli/tui/` consuming an in-process Go `Service` interface. **Three transport states for the MCP surface (b)**: (1) **current** — streamable HTTP only per `internal/cli/mcp.go:23-31` (`mcpOptions.Transport string` defaults to `streamablehttp` per `mcp.go:78,86-90`; `serve` at `mcp.go:146-158` only ever calls `httpServer.Start(listenAddr)`); (2) **DROP_1 interim** — streamable HTTP + stdio coexistence per DROP_1 SKETCH §1 (Drop 2 adds stdio alongside HTTP for back-compat; both transports serve the same handlers); (3) **rebuild target** — stdio only, HTTP dropped per `GDD_IDEA.md §2.3` + `SKETCH.md §1.2`. There is **no HTTP+WS API in the committed code today** — `hylla-project.md:127` describes one as architectural intent, but it does not exist on the current tree.

---

## stil-swift — Swift app (FE consumer 1)

**Current call shape**: none — `stil-swift/main/` is a greenfield skeleton. Repo contains only `README.md` (29 lines) and `LICENSE`. No Swift code, no `Package.swift`, no Hylla import. The repo does not call Hylla today through any surface.

**Target call shape**: per `hylla-architecture.md §1.1` + `hylla-architecture.md §9.1` Day-1–2 scaffolding, `stil-swift` itself is a **design-system token + binding adapter**, not a Hylla data consumer. The actual Hylla-calling Swift surface in the rebuild's roadmap is the future `hylla-electron`-equivalent for Apple platforms (Phase 1 has no Apple Hylla app on the roadmap; per `hylla-architecture.md §1.3`, only `tillsyn`, `ro-email`, `ro-browse`, and the existing `hylla` Go binary are products today). What Swift apps that DO call Hylla in the future will need:

- A native Swift MCP-stdio client wrapping `mcp-swift-sdk`-equivalent (community SDKs exist; the rebuild names but does not vendor a specific client) that spawns the local `hylla mcp` binary and speaks the post-DROP_1 `tools_allow`-gated tool set.
- For hosted-corpus access: an HTTPS + bearer-token client against `hylla-cloud-auth`'s `POST /v1/auth/validate` + the hosted Hylla API endpoints (the future HTTP+WS API named in `hylla-project.md:127` and gated by the auth boundary in `hylla-planning/hylla-cloud-auth.md`).
- For the **architectural primary UI** framing per `hylla-project.md:146`, the Apple-native Hylla app (deferred per `hylla-architecture.md §2`) consumes Hylla via local stdio MCP for local mode + HTTPS-to-hylla-cloud-auth + hosted-Hylla-HTTP for hosted mode — same call shape as the Electron entry described below, just SwiftUI/Combine instead of Solid/Astro.

**Surface consumed**:

- Current: none.
- Target (local mode): Hylla stdio MCP via spawned `hylla mcp` child process (post-rebuild stdio transport, not the current streamable-HTTP one). Token allowlist gated by per-spawn capability config per DROP_1 §5.
- Target (hosted mode): `hylla-cloud-auth` HTTPS endpoints + hosted-Hylla HTTP API (the latter is rebuild-target greenfield).
- Token + binding contract: `stil/dist/tokens.json` + `stil/dist/bindings/baseline.json` consumed at build time per `stil-swift` README. Drift = compile error per `hylla-architecture.md §7.2`. Not a Hylla data surface, but a Stil-platform-tier contract `stil-swift` enforces.

**Scope binding expected**: per-call. The rebuild's stdio MCP carries scope binding in the tool-call payload (DROP_1 §5 axis 3 — scope-binding axis). For local mode, the scope is the user's local Hylla graph registry as configured in the stdio child's environment. For hosted mode, the bearer-token-validated account scopes access via `hylla-cloud-auth`. Neither is implemented in committed Swift code today — both are SPEC §8 / SPEC §9 concerns for the rebuild.

**Capability classification needed**:

- **Read** — primary need. Apple-native Hylla consumers query the graph (search / refs.find / graph.nav / node.full / artifact.overview) + read the cross-artifact-graph + concept/category edges. Per DROP_1 §5 axis 4 — capability-classification "read" tools.
- **Mutation** — secondary. The Apple-native Hylla app per `hylla-project.md:146` (primary UI, non-developer audience) eventually allows users to add concept connections, rate connection quality, and manage their local graph. Mutation tools would be capability-classified "mutation" — DROP_1 §5 axis 4.
- **Ingest** — tertiary. Power users may trigger `hylla.ingest`-equivalent calls. Capability-classified "ingest" — most-restricted under DROP_1's capability axis.

**Data shape returned**: structured JSON over MCP — same shape Tillsyn's headless-`claude` subagents already see today. Per the current `internal/cli/mcp_tools.go` enumeration: `SearchResponse`, `ArtifactOverviewResponse`, `NodeFullResponse`, `RefsFindResponse`, `GraphNavResponse`, `RepoMetadata`, `RunListResponse`, `RunGetResponse`, plus `IngestResponse` for ingest calls and `TaskGet` for ingest progress polling. The Swift client maps these to native Swift Codable structs at the SDK boundary; SwiftUI views consume the resulting models.

---

## Bubbletea TUI consumer chain — lykta + current internal/cli/tui (FE consumer 2)

This is the **TUI consumer chain**. Two distinct surfaces are entangled here per `SKETCH.md §5.3` brief; this section deliberately splits them so the consumer-contract baseline (current `internal/cli/tui/`) is preserved while the redesigned-TUI target is captured separately.

### Current-tree TUI surface (`hylla/internal/cli/tui/`) — consumer-contract baseline (must preserve)

**Current call shape**: in-process Go `Service` interface. `internal/cli/tui/service.go:14-99` defines `Service interface` exposing **42 methods** that the TUI's Bubble Tea models call directly. Full enumeration grouped by capability class (see "Capability classification needed" below for the 5-axis taxonomy this enumeration drives):

**Read / discovery (23 methods)** — query state without writing:
1. `Config() core.Config` — resolved configuration (`service.go:16`).
2. `GraphList(ctx) ([]GraphOption, error)` — selectable graph targets for explorer + setup (`service.go:18`).
3. `ListDgraphContainers(ctx) ([]DgraphContainer, error)` — DGraph Docker container status (`service.go:20`).
4. `DgraphDefaults() DgraphStartOptions` — default Dgraph Docker settings (`service.go:24`).
5. `DgraphGraphOptions(ctx) ([]GraphOption, error)` — selectable Dgraph graph targets (`service.go:26`).
6. `MCPGraphOptions(ctx) ([]GraphOption, error)` — selectable MCP graph targets (`service.go:28`).
7. `MCPInstances() []MCPInstance` — current MCP server instances (`service.go:36`).
8. `InspectInstances() []InspectInstance` — current ingest instances (`service.go:40`).
9. `ResolveSourceVersion(ctx, plan) (RepoVersionOptions, error)` — branch-scoped version metadata for local-Git-or-GitHub source (`service.go:50`).
10. `ResolveSourceCommits(ctx, plan, limit) ([]RepoCommitOption, error)` — branch-scoped commit picker options (`service.go:52`).
11. `ResolveRepoVersion(ctx, repoURL, runID, branch) (RepoVersionOptions, error)` — branch-scoped GitHub-source version metadata (`service.go:54`).
12. `ResolveRepoCommits(ctx, repoURL, runID, branch, limit) ([]RepoCommitOption, error)` — branch-scoped GitHub commit picker options (`service.go:56`).
13. `ArtifactList(ctx, req) (ArtifactListResponse, error)` — typed artifact rows (`service.go:58`).
14. `ArtifactOverview(ctx, req) (ArtifactOverviewResponse, error)` — typed artifact overview payload (`service.go:60`).
15. `NodeFull(ctx, req) (NodeFullResponse, error)` — typed node expansion payload (`service.go:62`).
16. `RefsFind(ctx, req) (RefsFindResponse, error)` — typed references payload (`service.go:64`).
17. `GraphNav(ctx, req) (GraphNavResponse, error)` — typed graph traversal payload (`service.go:66`).
18. `SearchGraph(ctx, req) (SearchResponse, error)` — phrase-first graph search (`service.go:68`).
19. `RepoDeleteOptions(ctx) ([]RepoDeleteOption, error)` — selectable artifacts for delete flow (`service.go:70`).
20. `RepoDeletePreview(ctx, repoID) (RepoDeletePreview, error)` — branch/index details for delete confirmation (`service.go:72`).
21. `UpdateArtifactOptions(ctx) ([]UpdateArtifactOption, error)` — selectable update targets (`service.go:78`).
22. `EnvPath() (string, error)` — path to Hylla env file (`service.go:92`).
23. `ReadEnvFile() (map[string]string, error)` — current env file entries (`service.go:94`).

(The deliberate sub-grouping above renumbers within the read class to keep grep stability; the count for the capability tally is the discrete-method count, not the bullet number.) Read-class total: **23 methods**.

**Artifact-mutation (4 methods)** — destructive changes to ingested graph artifacts:
- `DeleteRepoBranch(ctx, repoID, branch) error` (`service.go:74`).
- `DeleteRepo(ctx, repoID) error` (`service.go:76`).
- `StartUpdateArtifacts(ctx, req) (*InspectInstance, error)` — launches background update run (`service.go:80`).
- `UpdateArtifacts(ctx, req) error` — synchronous batch update (`service.go:82`).

**Ingest-lifecycle (8 methods)** — start / stop / dismiss long-running graph-population processes:
- `StartDgraph(ctx, opts) error` — launches Dgraph Docker container (`service.go:22`).
- `StartMCP(ctx, opts) (*MCPInstance, error)` — launches MCP server child process (`service.go:30`).
- `StopMCP(ctx, id) error` (`service.go:32`).
- `DismissMCP(ctx, id) error` — removes terminal MCP instance from process list (`service.go:34`).
- `StartInspect(ctx, plan) (*InspectInstance, error)` — launches ingest run (`service.go:42`).
- `StartInspectBatch(ctx, plan) (*InspectInstance, error)` — launches one parent + N children for multi-module batch ingest (`service.go:44`).
- `StopInspect(ctx, id) error` (`service.go:46`).
- `DismissInspect(ctx, id) error` (`service.go:48`).

(Ingest-lifecycle total: **8 methods** — the `StartMCP`/`StopMCP`/`DismissMCP` triple is structurally a *process-lifecycle* surface but classifies under ingest-lifecycle in the rebuild taxonomy because launching an MCP server populates / serves graph state and is gated identically to ingest-tier capability.)

**Config-mutation (3 methods) — NEW CAPABILITY AXIS** — writes to user config / env files (NOT artifact data):
- `SetUpdatePolicy(ctx, req) error` — persists explicit update policy selection for an ingested lineage (`service.go:84`).
- `UpsertEnvEntry(key, value) error` — writes an env var to the env file (`service.go:96`).
- `SaveTUISettings(ctx, patch) error` — persists TUI settings into `config.toml` (`service.go:98`).

**Why this is a distinct capability axis**: artifact-mutation changes ingested graph data; config-mutation changes the **user's local Hylla configuration** (env files, `config.toml`, lineage policies). Different durable state, different blast radius, different scope-binding semantics. Round 1 of this deliverable collapsed both into a single "Mutation" class — falsification CE5 flagged that as a structural error. The rebuild's capability-tier axis (per `GDD_IDEA.md §3.1`) carries `scoped-edit` for graph mutation; **a separate config-mutation tier (or sub-axis) is required** for tools that write the consumer's local Hylla config rather than the artifact graph. SPEC §5 must absorb this.

**Chat / LLM-completion (4 methods) — NEW CAPABILITY AXIS** — outbound LLM dispatch through Hylla:
- `MCPChatCompletion(ctx, req) (string, error)` — runs graph chat through one or more running MCP servers (`service.go:38`).
- `LLMConfigReport(ctx) (string, error)` — resolved LLM config report (`service.go:86`).
- `SearchContext(ctx, req) ([]SearchResult, error)` — keyword search for chat context (`service.go:88`).
- `ChatCompletion(ctx, req) (string, error)` — chat completion with the configured provider (`service.go:90`).

**Why this is a distinct capability axis**: chat / LLM-completion is **not** Read (it produces LLM output, not graph rows), **not** Mutation (it doesn't write artifact or config state), **not** Ingest (it doesn't populate the graph). It is an **outbound LLM call that consumes graph context and emits free-form text**. Per the rebuild's primitives-not-policy invariant (`GDD_IDEA.md §2.1`), Hylla's MCP today exposes graph primitives but not chat primitives — `ChatCompletion` and `MCPChatCompletion` live on the in-process `Service` interface and bypass MCP entirely. SPEC §5 must decide between three structurally-coherent options: **(a) extend capability tiers** — add chat as a new tier (e.g. `scoped-chat`) above `scoped-edit`, exposing chat primitives via MCP with their function-callback fields somehow shimmed; **(b) MCP-exposure exclusion** — keep chat on the in-process Go boundary, never advertise via MCP, force consumers to wire LLM dispatch outside Hylla; **(c) schema-rewriting variant** per `GDD_IDEA.md §3.1` axis 5 — strip the function-callback fields (`Stream func(string)`, `Progress func(MCPChatProgress)`), replace with MCP-native `progressToken` + `notifications/progress` events, expose chat primitives via MCP with the rewritten shape. Option (c) is consistent with the rebuild's existing schema-rewriting commitment for scope binding (DROP_1 §8.5 LOCKED). This deliverable surfaces the three options; it does not resolve the choice.

**Total count: 42 methods**, classified across 5 axes (Read 23 + Artifact-Mutation 4 + Ingest-Lifecycle 8 + Config-Mutation 3 + Chat-LLM 4). Cross-reference: `internal/cli/tui/service.go:14-99` end-to-end.

The TUI does **NOT** use the MCP protocol to talk to Hylla. It bypasses the MCP layer and consumes the same underlying `core` services + `ports` adapters via the Go interface. MCP is one of the TUI's outputs (it can launch MCP server children via `StartMCP`), not its input.

**Target call shape**: SPEC.md §3 must classify the entire `Service` interface (all 42 methods) as "carry forward as-is" / "redesign keeping contract" / "drop entirely" per `SKETCH.md §7.13`. The cleanest target shape per the rebuild's hexagonal-architecture invariant + the redesigned-TUI lykta-styling pass is:

- **Service interface contract carries forward** at the boundary level (all 42 methods), but the implementing service moves behind explicit `internal/ports/*` interfaces so the TUI is one of N consumers (alongside CLI, future Apple-native, future Electron). Today the TUI's `Service` is a thin façade over `Runner`; tomorrow it should sit on the same hex boundary the MCP server uses.
- **Streamable-HTTP MCP transport drops entirely.** The TUI never used HTTP MCP itself, but it **launched HTTP MCP children** (`StartMCP`). Post-rebuild the TUI launches stdio MCP children only.
- **Capability axes carried into the redesigned hex boundary**: Read / Artifact-Mutation / Ingest-Lifecycle / Config-Mutation / Chat-LLM. **The 5 capability axes named here are ORTHOGONAL TO and DISTINCT FROM `GDD_IDEA.md §3.1`'s 5-axis dynamic-config tuple (Transport / Tool list / Scope binding / Capability tier / Shadow graph).** Same number, different concept: this deliverable's axes are *capability classes the surface methods belong to*; `GDD_IDEA.md §3.1`'s axes are *dynamic-config knobs the consumer composes per spawn*. SPEC §5 must absorb both without conflating them — this deliverable's classification informs the rebuild's capability-tier model (which today carries 3 tiers `scoped-read` / `scoped-edit` / `full` per DROP_1 §8.2 LOCKED and needs to grow to cover Config-Mutation + Chat-LLM); `GDD_IDEA.md §3.1`'s tuple stays the per-spawn dynamic-config contract.
- **Chat primitives may move OFF the in-process Service interface** if SPEC §5 decides Hylla's MCP exposes graph-only. In that case the TUI's chat surface becomes a TUI-internal LLM client wired to Hylla's graph primitives + an external LLM provider, rather than a Hylla-owned service method.
- **Lykta styling pass overlays the existing screens** — same data flow, redesigned visual language. Per `hylla-architecture.md §2.2` Phase 2.

**Surface consumed**:

- Current: in-process Go `Service` interface (`internal/cli/tui/service.go:14`). Not a wire protocol; it is a Go-method-call seam.
- Current (transitive): `internal/core/`, `internal/ports/*`, `internal/ingest/*` services that `Service` delegates to. Plus the user's `~/.hylla/` env file + `config.toml` for the Config-Mutation axis (which writes to disk, not just to Go memory).
- Target: same `Service`-shaped boundary + (per `hylla-architecture.md §2.2`) lykta-styled rendering layer + Charm v2 `bubbletea/v2` + `lipgloss/v2` runtime.

**Scope binding expected**: per-graph-target for read/mutation/ingest axes — the TUI tracks the selected graph (via `GraphList` + the `graph_ref` parameter on most service methods) and per-call the operation binds to that graph. **Config-mutation has a different scope**: per-user (env file is `~/.hylla/.env`-shaped per `service.go:91-94`; `config.toml` is the user's Hylla config). **Chat-LLM has yet another scope**: per-provider (`ProviderRef` on `ChatRequest`) + per-running-MCP-instance (`InstanceIDs` on `MCPChatRequest`). There is no per-user / per-actor scope today — this is single-user local-machine software — but the per-axis scope variation is itself the input SPEC §5 needs to model the dynamic-config tuple's scope-binding axis correctly.

**Capability classification needed** (5 axes, derived from the full enumeration above):

- **Read** (23 methods) — config inquiry + graph discovery + explorer drill-down + branch/commit/version resolution + env inspection. The capability-tier default (`scoped-read` per `GDD_IDEA.md §3.1`) covers this axis cleanly.
- **Artifact-Mutation** (4 methods) — `DeleteRepo`, `DeleteRepoBranch`, `StartUpdateArtifacts`, `UpdateArtifacts`. Destructive / state-changing on the graph; gated by `scoped-edit` tier per `GDD_IDEA.md §3.1`.
- **Ingest-Lifecycle** (8 methods) — DGraph + MCP + Inspect process management. Per `GDD_IDEA.md §3.1` `full` tier covers `hylla.ingest`; the rebuild needs to decide whether DGraph/MCP child-process management lives at this same tier or above it (DGraph startup is structurally a privileged operation — Docker socket access).
- **Config-Mutation** (3 methods) — `SetUpdatePolicy`, `UpsertEnvEntry`, `SaveTUISettings`. **NOT covered by the existing `scoped-edit` tier** because that tier gates artifact-graph mutation. Config-mutation writes the user's local Hylla config; SPEC §5 must add a fourth capability tier (or a sub-axis on `scoped-edit`) for this. The TUI runs at the dev's-laptop trust level so unrestricted in practice today, but the rebuild's MCP-exposed surface (per consumer like Tillsyn) must NOT inadvertently expose config-mutation at `scoped-edit`.
- **Chat-LLM-Completion** (4 methods) — `MCPChatCompletion`, `ChatCompletion`, `LLMConfigReport`, `SearchContext`. **NOT covered by Read/Mutation/Ingest** — outbound LLM dispatch is its own structural class. SPEC §5 must decide whether Hylla's MCP exposes chat primitives at all; today they live only on the in-process `Service` interface and are TUI-only.

**Data shape returned**: typed Go structs. `GraphOption`, `DgraphContainer`, `MCPInstance`, `InspectInstance`, `ArtifactListResponse`, `ArtifactOverviewResponse`, `NodeFullResponse`, `RefsFindResponse`, `GraphNavResponse`, `SearchResponse`, `RepoDeletePreview`, `UpdateArtifactOption`, `RepoVersionOptions`, `RepoCommitOption`, `MCPChatRequest`/`MCPChatProgress` (chat-axis), `ChatRequest` (chat-axis), `TUISettingsPatch` (config-mutation axis), `UpdatePolicyRequest` (config-mutation axis). Each is a public Go type defined under `internal/cli/tui/` or imported from `internal/core/`. None of these structs cross a wire today; they are in-process Go values. The Chat-LLM axis carries function-typed fields (`Stream func(string)`, `Progress func(MCPChatProgress)`) per `service.go:177-179` + `service.go:903-906` — these are not serializable as-is. The MCP protocol does provide native streaming-progress primitives (`progressToken` field on the request + `notifications/progress` server-to-client events) that can replace function callbacks at the wire boundary; the chat axis can port to MCP via schema-rewriting (option (c) of the SPEC §5 decision in the capability-axis section above) rather than being categorically excluded.

### Lykta — Charm v2 styling adapter (Stil → Go TUI components)

**Current call shape**: none. `lykta/main/` is a greenfield skeleton — README + LICENSE only, no Go code, no `go.mod`. **Lykta itself never calls Hylla** — per `lykta-project.md` lines 7–15 + lines 73–96, lykta is a token + binding + component adapter from Stil to Charm v2 bubbletea, not a Hylla data consumer. The "Hylla TUI" on top of lykta is a *future* product that consumes both.

**Target call shape**: lykta is a transitive consumer of Hylla through the future Hylla TUI (per `hylla-architecture.md §1.1`: *"`lykta` — Go TUI adapter for stil. Consumed by Tillsyn TUI and (future) Hylla TUI."*). The future Hylla TUI's call shape is the redesigned `internal/cli/tui/Service` boundary above + a lykta-import for visual rendering. Concretely:

- Future Hylla TUI imports `lykta/pane`, `lykta/list`, `lykta/input`, `lykta/feedback`, `lykta/behavior` for rendering primitives — composing them inside its own bubbletea v2 program.
- Future Hylla TUI calls Hylla's hex-boundary services (the rebuild target of today's `Service` interface) for data.
- lykta itself stays a pure styling/component layer; data flow is Hylla-TUI ↔ Hylla-services, never lykta ↔ Hylla.

**Surface consumed**:

- Current: none (lykta is greenfield).
- Target (lykta itself): `stil/dist/tokens.json` + `stil/dist/bindings/baseline.json` consumed at lykta build time per `lykta-project.md` § "How Lykta Connects to Stil". Tokens generated to `lykta/tokens/*.go`; bindings generated to `lykta/bindings/*.go`.
- Target (future Hylla TUI on top of lykta): same as the current-tree TUI's `Service` interface, redesigned per the hex-boundary target above.

**Scope binding expected**: not lykta's concern — lykta has no scope. The future Hylla TUI's scope binding mirrors the current-tree TUI's per-graph-target binding.

**Capability classification needed**: not lykta's concern. The future Hylla TUI's capability classifications mirror the current-tree TUI's full 5-axis taxonomy: Read + Artifact-Mutation + Ingest-Lifecycle + Config-Mutation + Chat-LLM (per the current-tree TUI's per-axis enumeration above).

**Data shape returned**: lykta returns rendered terminal cells (lipgloss-styled strings + bubbletea models). The future Hylla TUI returns the same typed Go structs the current-tree TUI returns — lykta does not change Hylla's data shape.

---

## solid/astro electron + web (FE consumer 3 — build-order; architectural primary UI per hylla-project.md:146)

**Both framings captured per `SKETCH.md §1.5` + `§8.8`**: build-order chronologically third (Swift → bubbletea TUI → Electron+web), but architecturally the **primary UI for non-developer reach** per `hylla-project.md:146` (*"Electron desktop app — primary UI. Designed for non-developers: researchers, students, knowledge workers..."*) and `hylla-architecture.md §2.2` Phase 2 scope.

**Current call shape**: none — multiple-fronted greenfield. The relevant repos:

- `stil-solid/main/` — greenfield skeleton (README + LICENSE only). Per its README: *"Skeleton. To be scaffolded fresh from the same Astro 5 + Solid setup as `stil/main` once `stil`'s visual language and binding vocabulary are settled."* No Solid components yet, no Hylla integration code.
- `stil/main/` — Astro showcase + token build pipeline + Stil components (BottomTabs, Button, MailRow, NavRail, RightAside, Sidebar, Topbar, etc.). **Not a Hylla consumer** — `stil` is the design-system source of truth, not an app calling Hylla. Confirmed via `package.json`: only `astro`, `tsx`, `typescript` as devDeps; no Hylla SDK.
- No `hylla-electron` repo / no `hylla-website` repo with Hylla calls visible at this time. Per `hylla-architecture.md §3` Repo Layout, both are **NEW** repos planned but not yet on disk.

**Target call shape**: per `hylla-project.md:121–129` architecture stack + `hylla-architecture.md §2.2` Phase 2 + `hylla-cloud-auth.md`:

- **Local mode** — Electron preload spawns `hylla mcp` as a stdio child (post-rebuild stdio-only) + an internal IPC bridge to render Solid components. The Electron preload script is the Node-side MCP client. Solid islands consume MCP tool results via the bridge. Tauri or Electron native wrapper is the choice (`hylla-architecture.md §5.3` mentions a `bridge-protocol.json` typed-message contract for native↔web bridge calls).
- **Hosted mode** — Solid components call hosted Hylla's HTTP+WS API (greenfield; not in current tree) gated by `hylla-cloud-auth`'s bearer tokens. `POST /v1/auth/validate` on every API call per `hylla-cloud-auth.md` line 41.
- **Web (`hylla-website`)** — non-developer-facing marketing + sign-in + account management surface. Calls only `hylla-cloud-auth` for account / billing / API-key flows (no Hylla data calls); the connection-discovery UI lives behind a sign-in and routes through hosted-Hylla. Per `hylla-architecture.md §1.2` `hylla-website` is tooling-tier; its Hylla call shape is auth-only.

**Surface consumed**:

- Current: none.
- Target (Electron local mode): Hylla stdio MCP via spawned `hylla mcp` child + bridge-protocol-typed messages between Electron preload and Solid renderer per `hylla-architecture.md §5.3`.
- Target (Electron hosted mode): hosted Hylla HTTP+WS API + `hylla-cloud-auth` HTTPS endpoints (`POST /v1/auth/validate`, `POST /v1/usage/record`, `GET /v1/account/usage`).
- Target (`hylla-website` web): `hylla-cloud-auth` HTTPS endpoints only (sign-in, billing, API-key management; no Hylla data surface).

**Scope binding expected**:

- Electron local mode: per-call, scope = local Hylla graph registry the stdio child resolves from `~/.hylla/config.toml`.
- Electron hosted mode + `hylla-website`: per-account, scope bound by the bearer-token issued by `hylla-cloud-auth`. Account-level rate limits per `hylla-cloud-auth.md` line 86 ("Rate Limiting") apply at the auth-boundary, not at the Hylla call site.

**Capability classification needed**:

- **Read** — primary, pervasive. Connection-discovery UI is search-heavy (`hylla.search`, `hylla.search.keyword`, `hylla.search.vector`, `hylla.refs.find`, `hylla.graph.nav`, `hylla.node.full`, `hylla.artifact.overview`). Per `hylla-project.md` § Connection Discovery Hypothesis, this is the user's primary interaction.
- **Mutation** — community refinement. Per `hylla-project.md` § Continuously Refining Graph + § Community-Driven Connection Refinement, users rate connections, suggest weights, flag stale claims. Mutation tools (graph-edit per DROP_1 §4 capability surface) needed.
- **Ingest** — power-user-only in the Electron app; not exposed to non-developer audience for the primary UI. Hosted-Hylla users do not ingest at all (corpus is Hylla-Inc-managed); local-Hylla power users do.

**Data shape returned**: structured JSON over MCP (local) or HTTP/JSON (hosted), mapped to Solid signals + Astro frontmatter. Same payload shapes as the current-tree MCP (`SearchResponse`, `ArtifactOverviewResponse`, etc.) on local; hosted adds rate-limit headers + `X-Usage-Units` per `hylla-cloud-auth.md`. Stil-themed rendering via stil-solid components consuming `tokens.json` at build time + `bindings/baseline.json` at runtime for keyboard nav.

---

## tillsyn — orchestrator-side stdio-MCP-consumer (FE consumer 4)

Tillsyn is **not a direct Hylla data consumer** in its own product surface (TUI / Electron / Capacitor mobile / MCP-server-mode all talk to the local Tillsyn daemon over HTTP+WS, not to Hylla). Tillsyn's relationship to Hylla is **transitive**: Tillsyn dispatches headless `claude` (and future `codex`) subagents during the cascade, and those subagents call Hylla MCP for code-understanding. **Current state**: Tillsyn's per-spawn `<bundle>/plugin/.mcp.json` writes ONLY a Tillsyn-MCP self-registration entry — Hylla is **not** registered by Tillsyn's dispatcher. Per `tillsyn/main/internal/app/dispatcher/cli_claude/render/render.go:217-219` (verbatim comment): *"Hylla awareness is deliberately omitted per F.7.10: Hylla is dev-local, not part of Tillsyn's shipped cascade."* Hylla is registered out-of-band at user-scope `~/.claude/plugins/` Path B per the dev's environment, not by Tillsyn's tree. **Target state** (rebuild + Tillsyn dogfood): Tillsyn's per-spawn `<bundle>/plugin/.mcp.json` + `<bundle>/plugin/settings.json` will write Hylla MCP entries when the dev's `agents.toml` declares Hylla access — Drop 4c.6/4c.7/4c.8 (Tillsyn side) lands the per-kind `tools_allow` plumbing; DROP_1 §5 (Hylla side) lands the dynamic-config receiver.

**Current call shape**: indirect. Tillsyn does not invoke Hylla directly from its Go code. The current-tree integration is:

1. Dev installs Hylla MCP at the system level (`~/.claude/plugins/` Path B per `tillsyn/main/SPAWN_PIPELINE.md` § Two Plugin Paths) OR registers it in their per-spawn bundle via `agents.toml`.
2. Tillsyn dispatches a subagent. The subagent's spawn bundle includes a `.mcp.json` declaring `mcp__hylla__*` tools the subagent may call.
3. Subagent calls `hylla.search`, `hylla.node.full`, `hylla.refs.find`, `hylla.graph.nav`, etc. via MCP. **Transport-layer caveat**: `hylla mcp` today serves **streamable-HTTP only** (per `internal/cli/mcp.go:23-31` + `mcp.go:78`) — it is not a stdio MCP server in current state. So a Tillsyn-spawned subagent reaching Hylla MCP today either (a) calls Hylla over HTTP if the dispatcher started `hylla mcp` as a daemon and the subagent's MCP client speaks streamable-HTTP, or (b) fails to connect if the subagent's `.mcp.json` declares stdio transport (the typical Claude Code `.mcp.json` shape). DROP_1's Drop 2 adds stdio alongside HTTP; the rebuild (per `GDD_IDEA.md §2.3`) drops HTTP entirely and serves stdio only. **Today**: Tillsyn's bare-root + `tillsyn/main/` checkouts contain no Hylla `.mcp.json` registration that this audit could locate (no `.mcp.json` file under `tillsyn/main/.claude/` or `tillsyn/main/.tillsyn/` was found by the directory-listing pass — Hylla is registered at the dev's user-scope `~/.claude/plugins/` Path B, outside Tillsyn's tree). Concretely the active orchestrator session running THIS drop has Hylla MCP wired through user-scope plugins (the conversation's `mcp__hylla__*` tool surface is live), so Hylla *is* being consumed in real time; the Tillsyn-dispatched headless variant of the same wiring depends on the dev's environment, not on anything in `tillsyn/main/`.
4. Subagent returns findings into Tillsyn via its `till.comment` / closing-comment surface, including a `## Hylla Feedback` section per `tillsyn/main/HYLLA_FEEDBACK.md`.

Concrete current-tree Tillsyn-as-Hylla-orchestrator artifacts:

- `tillsyn/main/HYLLA_FEEDBACK.md` (38 lines) — running log of Hylla ergonomics feedback aggregated drop-end by Tillsyn's closeout role from every subagent's `## Hylla Feedback` closing section.
- `tillsyn/main/HYLLA_REFINEMENTS.md` (46 lines) — append-only log of Hylla product issues found during Tillsyn cascade work. **Drop 0 entry surfaces five distinct concerns** — this is the strongest signal in the whole sibling-repo audit of real-world Hylla call-shape pain, and each concern maps to a different SPEC section so dropping any one drops a different rebuild axis:
  1. **Import-name queries miss.** `hylla_search_keyword` for `"glamour"` returned 0 results across `content`/`summary`/`docstring` (`tillsyn/main/HYLLA_REFINEMENTS.md:21`). Refinement candidate: imports facet + qualified-ident tokenization (`HYLLA_REFINEMENTS.md:33-35`). → SPEC §5 capability surface (does the rebuild's MCP need a literal-import-lookup tool / facet?).
  2. **`field` vs `fields` schema asymmetry.** `hylla_search` (hybrid) takes `field` (singular); `hylla_search_keyword` takes `fields` (plural); error messages don't name the parameter (`HYLLA_REFINEMENTS.md:22,28`). Refinement candidate: schema cleanup (`HYLLA_REFINEMENTS.md:37`). → SPEC §5 schema-rewriting axis.
  3. **Semantic-query data-carrier flood.** Conceptually-correct queries like `"markdown render"` get drowned by data-carrier symbols (`CreateCommentInput`, `MarkdownDocument`, etc.) when the project has heavy markdown-data surface (`HYLLA_REFINEMENTS.md:23,29`). Refinement candidate: behavior-vs-data-carrier ranking bias (`HYLLA_REFINEMENTS.md:36`). → SPEC §5 search-ranking semantics.
  4. **Net-cost finding — strictly worse than Grep.** Verbatim from `tillsyn/main/HYLLA_REFINEMENTS.md:30`: *"3 Hylla calls + 1 schema error vs. 1 Grep call. For library-name lookups, Hylla was strictly worse than Grep."* This is a quantitative result, not a sub-finding — Hylla's design choice (semantic-tokenization-first indexing) has a known regime where it loses to literal-string `grep` on token-cost-per-useful-result. → **SPEC §5 must commit the rebuild's MCP to measurably beat raw Grep on the library-name-lookup axis** (or else accept that Grep wins this regime by design and document the consumer-side fallback contract). The rebuild's primitives-not-policy invariant from `GDD_IDEA.md §2.1` does not exempt Hylla from beating the dev's actual command-line baseline.
  5. **Local-overlay dirty-mode refinement.** Verbatim from `tillsyn/main/HYLLA_REFINEMENTS.md:39`: *"Hylla is always one drop behind (ingest lags push). A local-overlay mode that reads uncommitted / untracked files and merges them into search results would cut the 'Hylla is stale for my current diff' friction."* This is a structurally different friction class than (1)-(4) — temporal-staleness rather than indexing-quality. → **SPEC §3 functional invariants**: does the rebuild ship a dirty-overlay path? **SPEC §5.5 (`GDD_IDEA.md` shadow-graph pattern)**: shadow graphs already model "uncommitted work as a separate graph" — but the Drop 0 ask is for a *zero-config* dirty-overlay against `main`, not a deliberately-spawned shadow. The two patterns may converge or stay distinct; SPEC must decide explicitly.
- `tillsyn/main/HYLLA_WIKI.md` — Tillsyn's living best-practices snapshot for Hylla query hygiene (sibling to project-side `CLAUDE.md` § "Hylla Query Hygiene").
- `tillsyn/main/internal/templates/builtin/default-go.toml` — agent-binding scaffold; per-kind `tools = []` is the placeholder; the per-kind MCP allow-list lands in Drop 4c.6 / 4c.7 / 4c.8 per `tillsyn/main/workflow/drop_4c_6/SKETCH.md` v2.8.4 wave decomposition.

**Target call shape**: same indirect mechanism, with a richer per-spawn capability tuple per the rebuild's DROP_1 §5 capability axis. Target shape:

- Dev's `agents.toml` declares per-cascade-kind a Hylla capability tuple: `tools_allow = ["mcp__hylla__hylla_search", "mcp__hylla__hylla_node_full", ...]`, plus Hylla-specific scope (`graph_ref`, `internal_mode`, `visibility_mode`, `test_mode`).
- Tillsyn's dispatcher writes the per-spawn `.mcp.json` registering Hylla MCP as a stdio child (post-rebuild stdio-only). The `command` line is `hylla mcp` (or a configurable env-overridable spawn). Tillsyn's `settings.json` carries the `tools_allow` allowlist.
- Hylla MCP child boots with the capability tuple (read-only by default; no mutation; no ingest; gated per DROP_1 §4 capability-named tool buckets).
- Subagent runs; calls only the allowlisted tools; returns findings + `## Hylla Feedback` to Tillsyn.

The per-spawn dynamic capability binding is **the dynamic-stdio-MCP-spawning capability** named in `SKETCH.md §4.5` — Tillsyn is its first real consumer. Tillsyn's Drop 4c.6/4c.7/4c.8 lands this on the Tillsyn side; the Hylla side lands the dynamic-config receiver in DROP_1 §5 / §6.

**Surface consumed**:

- Current: Hylla MCP via **streamable-HTTP transport** at the protocol layer (current transport per `internal/cli/mcp.go:23-31,78` — stdio is DROP_1 Drop 2 deliverable, not current state), invoked by Claude-the-subagent inside a Tillsyn-managed bundle. The bundle's `.mcp.json` registers Hylla; `settings.json` allowlists Hylla tools. The user-scope `~/.claude/plugins/` Path B installation is the typical install path; `tillsyn/main/` itself contains no `.mcp.json` registering Hylla (verified by directory-listing pass — no such file under `tillsyn/main/.claude/` or `tillsyn/main/.tillsyn/`).
- Target: same plumbing, post-rebuild **stdio-only** transport (HTTP dropped per `GDD_IDEA.md §2.3`), with explicit per-spawn 5-axis capability tuple gating (transport + tool list + scope binding + capability tier + shadow graph per `GDD_IDEA.md §3.1`) which Hylla tools the subagent may call.

**Scope binding expected**: per-spawn. Each subagent spawn carries its own capability tuple. Different cascade kinds get different tools (research kinds get search + nav; build kinds get search + node.full + refs.find; QA kinds get the full read surface). Drop 4c.6/4c.7/4c.8 lands the per-kind `tools_allow` plumbing on the Tillsyn side; DROP_1 §5 lands the Hylla side that interprets the capability tuple.

**Capability classification needed**:

- **Read** — primary, pervasive. All cascade roles (research / planner / builder / QA) call read-only Hylla tools to understand committed code. Per Tillsyn's `HYLLA_REFINEMENTS.md` Drop 0, this IS the dominant call shape today.
- **Mutation** — none today; not anticipated. Tillsyn's subagents are not Hylla graph editors.
- **Ingest** — none today; one possible future workflow (a Tillsyn drop-end hook calls `hylla.ingest` to refresh Hylla after the drop pushes). Currently the orchestrator triggers ingest manually per Hylla project `CLAUDE.md` rule.

**Data shape returned**: structured JSON over MCP — the canonical Hylla response shapes consumed by Tillsyn-dispatched Claude-the-subagent. Same payloads as current `internal/cli/mcp_tools.go` returns. Tillsyn parses none of this directly; it flows through Claude's tool-result handling, gets summarized by the agent into the action-item completion comment, and lands in Tillsyn's SQLite via `till.comment` / metadata. The `## Hylla Feedback` section in the closing comment is the Tillsyn-aware piece — Tillsyn aggregates these into `HYLLA_FEEDBACK.md` at drop-end.

---

## ta — markdown parsing reference, not a Hylla consumer (FE consumer 5)

`ta` is on the priority chain per `SKETCH.md §5.3(5)` because dev cited it as the markdown-parsing reference (*"look at ta for how we are 'parsing' md's"* per `SKETCH.md §3.4`). It is **not a Hylla consumer** in any direction: `ta`'s `go.mod` does not import `github.com/evanmschultz/hylla`, and `ta`'s product is itself an independent stdio MCP server exposing a structured-database view of Markdown + TOML files via its own tool surface.

**Current call shape**: none. `ta/main/go.mod` (60 lines, full read) confirms: zero Hylla dependency. `ta` imports `charm.land/bubbletea/v2`, `charm.land/lipgloss/v2`, `github.com/mark3labs/mcp-go`, `github.com/odvcencio/gotreesitter v0.15.1`, `github.com/yuin/goldmark`, `github.com/pelletier/go-toml/v2`, `github.com/spf13/cobra` — a TUI + MCP + tree-sitter + markdown stack, but no Hylla SDK / no Hylla MCP client.

**Target call shape**: none. `ta` is not a target Hylla consumer in the rebuild's roadmap either. Its inclusion in the priority chain is as a **reference** for two specific design axes the Hylla rebuild absorbs:

- **Polyglot tree-sitter ingestion** (SPEC §6 / `SKETCH.md §4.6`). `ta` already uses `gotreesitter` for its markdown scanner. The Hylla rebuild's polyglot ingestion can study `ta`'s schema-driven scanner — `ta/internal/backend/md/Backend` (struct, schema-driven Markdown scanner) + `ta/internal/backend/md/scanATX` (the stack-machine scanner) — for polyglot adapter design.
- **MCP server tool design** (SPEC §5 / `SKETCH.md §4.5`). `ta` exposes 7 stdio MCP tools (`get`, `list_sections`, `create`, `update`, `delete`, `search`, `schema`) with a `path`-pinned project model + per-call schema validation. Hylla's rebuild MCP can study `ta`'s capability shape (read vs mutation tools sharply separated; per-call validation gates; per-project `path` argument).

**Surface consumed**:

- Current: none — `ta` does not consume Hylla.
- Target: none — `ta` is a sibling reference, not a Hylla consumer.

**Scope binding expected**: N/A — no Hylla calls.

**Capability classification needed**: N/A — no Hylla calls.

**Data shape returned**: N/A — no Hylla calls. For the `ta`-as-reference role, the data shape that matters is `ta`'s OWN tool responses (which Hylla's rebuild MCP design can mirror): structured JSON with field-level validation errors as first-class structured payloads, project-`path`-pinned per-call scope, and `id`-prefix scoping that mirrors the markdown-section-as-record semantics. Per `ta/main/README.md` lines 110–127.

---

## Skip-list audit summary

Per `SKETCH.md §5.3` brief + `SKETCH.md §3.4` skip-list (`ro-vim`, `laslig`, `research`):

- `ro-vim` — bare-repo on disk at `/Users/evanschultz/Documents/Code/hylla/ro-vim/`. Not currently a Hylla consumer (vim engine target is the `hylla-vim` repo per `hylla-architecture.md §1.1` after rename — and that one is consumed by ro-email + ro-browse + hylla-play, not by Hylla itself). No load-bearing current-tree Hylla consumer relationship surfaced.
- `laslig` — Hylla **imports** laslig as its CLI rendering library per project `CLAUDE.md` § "Tech Stack" (*"`github.com/evanmschultz/laslig` for non-TUI durable human-facing output"*). Direction is Hylla→laslig, not laslig→Hylla. Not a Hylla consumer.
- `research` — directory under `/Users/evanschultz/Documents/Code/hylla/research/`. Contains exactly one file: **`hylla_research_engineering_proposal.md`** (42 KB, dated 2026‑01‑23). NOT `ro-project.md` — Round 1 of this deliverable misidentified the file (CE2 falsification finding); `ro-project.md` lives in `hylla-planning/ro-project.md`, not `research/`. The actual file is a *research + engineering proposal for Hylla itself* — abstract describes Hylla as a *"living multi-domain knowledge graph designed to accelerate cross-disciplinary discovery"* (line 11), §1 covers motivation + goals for the same Hylla project this drop is rebuilding, §2 positions Hylla relative to GraphRAG + KG-guided RAG + hierarchical code-graph summarization. **It is NOT a Hylla consumer** — it does not import Hylla, run Hylla, or call any Hylla surface; it is itself a *design document for Hylla*. **Rebuild-relevance for SPEC §8 dev judgment per `SKETCH.md §8.6`**: this proposal predates DROP_1's SKETCH and may carry vocabulary, formal-model details, or motivation framing that DROP_2's SPEC §1-§4 should align with or deliberately diverge from. Surfaced here so the orchestrator can decide whether to cite it directly in SPEC §1 mission framing or hold it as a separate dev-review input. Not a load-bearing current-tree consumer; the "Not a Hylla consumer" verdict survives independently of the file misidentification corrected here.

No additional current-tree consumer surfaced for `SKETCH.md §8.6` dev judgment.

---

## TL;DR — consumer matrix

| Consumer | Current call shape | Target call shape | Build-order |
|---|---|---|---|
| stil-swift | none (greenfield) | indirect — adapter, not data consumer; future Apple-native Hylla app calls Hylla stdio MCP + hosted Hylla HTTP via hylla-cloud-auth | 1st chronologically |
| lykta + current-tree TUI | current `internal/cli/tui/Service` Go interface (**42 methods** across 5 capability axes: Read 23 / Artifact-Mutation 4 / Ingest-Lifecycle 8 / Config-Mutation 3 / Chat-LLM 4); lykta is greenfield | redesigned `Service` boundary on hex-architecture; lykta-styled rendering pass; stdio MCP only on launched children; SPEC §5 must extend capability-tier model to cover Config-Mutation + Chat-LLM as distinct axes | 2nd chronologically |
| solid/astro electron + web | none (greenfield repos: stil-solid skeleton, stil showcase non-Hylla, no hylla-electron / hylla-website on disk) | Electron local: stdio MCP via spawned `hylla mcp` + bridge-protocol; Electron hosted: HTTPS to hosted Hylla + hylla-cloud-auth; hylla-website: hylla-cloud-auth only (no Hylla data calls) | 3rd chronologically; **architectural primary UI** per hylla-project.md:146 |
| tillsyn | indirect — Tillsyn dispatches subagents whose `.mcp.json` registers Hylla MCP; current Hylla MCP transport is **streamable-HTTP only** per `internal/cli/mcp.go:23-31,78` (stdio is DROP_1 Drop 2 deliverable, not current state); Hylla is registered at user-scope `~/.claude/plugins/` Path B, not inside `tillsyn/main/`; the active Hylla MCP this drop's orchestrator session uses is the same wiring | same plumbing, post-rebuild **stdio-only** transport (HTTP dropped per `GDD_IDEA.md §2.3`), dynamic per-spawn 5-axis capability tuple per `GDD_IDEA.md §3.1` | always — orchestrator dogfooder, not a build-order entry |
| ta | none — `ta` is not a Hylla consumer | none — reference for polyglot tree-sitter ingestion (SPEC §6) and MCP tool design (SPEC §5), not a target consumer | N/A |
