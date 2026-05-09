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

**Surface vocabulary used below.** Hylla currently exposes three external surfaces in committed code: (a) the `hylla` CLI binary's subcommands (`hylla mcp`, `hylla inspect`, `hylla update`, `hylla dgraph:*`, etc.), (b) the stdio MCP server invoked via `hylla mcp` — which today still rides on **streamable HTTP transport** per `internal/cli/mcp.go:25` and is targeted for stdio-only after rebuild per `SKETCH.md §1.2`, and (c) the Bubble Tea TUI in `internal/cli/tui/` consuming an in-process Go `Service` interface. There is **no HTTP+WS API in the committed code today** — `hylla-project.md:127` describes one as architectural intent, but it does not exist on the current tree.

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

**Current call shape**: in-process Go `Service` interface. `internal/cli/tui/service.go:13–80+` defines `Service interface` exposing ~30 methods that the TUI's Bubble Tea models call directly. Selected entries:

- `Config() core.Config` — resolved configuration.
- `GraphList(ctx) ([]GraphOption, error)` — selectable graph targets.
- `ListDgraphContainers(ctx) ([]DgraphContainer, error)` + `StartDgraph(ctx, opts) error` — local DGraph Docker lifecycle.
- `StartMCP(ctx, opts) (*MCPInstance, error)` + `StopMCP` + `DismissMCP` + `MCPInstances()` — child MCP server process management. The TUI is itself an MCP-server-launcher.
- `MCPChatCompletion(ctx, req) (string, error)` — the TUI runs graph chat through one or more running MCP servers.
- `StartInspect`, `StartInspectBatch`, `StopInspect`, `DismissInspect`, `InspectInstances()` — ingest run lifecycle.
- `ResolveSourceVersion`, `ResolveSourceCommits`, `ResolveRepoVersion`, `ResolveRepoCommits` — branch + commit picker resolution against local Git or GitHub remote.
- `ArtifactList`, `ArtifactOverview`, `NodeFull`, `RefsFind`, `GraphNav`, `SearchGraph` — explorer drill-down surfaces.
- `RepoDeleteOptions`, `RepoDeletePreview`, `DeleteRepoBranch`, `DeleteRepo` — artifact deletion lifecycle.
- `UpdateArtifactOptions`, `StartUpdateArtifacts` — update flow.

The TUI does **NOT** use the MCP protocol to talk to Hylla. It bypasses the MCP layer and consumes the same underlying `core` services + `ports` adapters via the Go interface. MCP is one of the TUI's outputs (it can launch MCP server children), not its input.

**Target call shape**: SPEC.md §3 must classify the entire `Service` interface as "carry forward as-is" / "redesign keeping contract" / "drop entirely" per `SKETCH.md §7.13`. The cleanest target shape per the rebuild's hexagonal-architecture invariant + the redesigned-TUI lykta-styling pass is:

- **Service interface contract carries forward** at the boundary level (the methods named above), but the implementing service moves behind explicit `internal/ports/*` interfaces so the TUI is one of N consumers (alongside CLI, future Apple-native, future Electron). Today the TUI's `Service` is a thin façade over `Runner`; tomorrow it should sit on the same hex boundary the MCP server uses.
- **Streamable-HTTP MCP transport drops entirely.** The TUI never used HTTP MCP itself, but it **launched HTTP MCP children** (`StartMCP`). Post-rebuild the TUI launches stdio MCP children only.
- **Lykta styling pass overlays the existing screens** — same data flow, redesigned visual language. Per `hylla-architecture.md §2.2` Phase 2.

**Surface consumed**:

- Current: in-process Go `Service` interface (`internal/cli/tui/service.go:13`). Not a wire protocol; it is a Go-method-call seam.
- Current (transitive): `internal/core/`, `internal/ports/*`, `internal/ingest/*` services that `Service` delegates to.
- Target: same `Service`-shaped boundary + (per `hylla-architecture.md §2.2`) lykta-styled rendering layer + Charm v2 `bubbletea/v2` + `lipgloss/v2` runtime.

**Scope binding expected**: per-graph-target. The TUI tracks the selected graph (via `GraphList` + the `graph_ref` parameter on most service methods) and per-call the operation binds to that graph. There is no per-user / per-actor scope today — this is single-user local-machine software.

**Capability classification needed**:

- **Read** — explorer drill-down (`ArtifactList`, `ArtifactOverview`, `NodeFull`, `RefsFind`, `GraphNav`, `SearchGraph`).
- **Mutation** — artifact deletion (`DeleteRepo`, `DeleteRepoBranch`).
- **Ingest** — `StartInspect`, `StartInspectBatch`, `StartUpdateArtifacts`. The TUI is the dev's primary entrypoint for ingest. Per the rebuild's capability axis (DROP_1 §5 axis 4) ingest is the most-restricted; the TUI runs at the dev's-laptop trust level so unrestricted in practice.

**Data shape returned**: typed Go structs. `GraphOption`, `DgraphContainer`, `MCPInstance`, `InspectInstance`, `ArtifactListResponse`, `ArtifactOverviewResponse`, `NodeFullResponse`, `RefsFindResponse`, `GraphNavResponse`, `SearchResponse`, `RepoDeletePreview`, `UpdateArtifactOption`, `RepoVersionOptions`, `RepoCommitOption`. Each is a public Go type defined under `internal/cli/tui/` or imported from `internal/core/`. None of these structs cross a wire today; they are in-process Go values.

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

**Capability classification needed**: not lykta's concern. The future Hylla TUI's capability classifications mirror the current-tree TUI's (read + mutation + ingest).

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

Tillsyn is **not a direct Hylla data consumer** in its own product surface (TUI / Electron / Capacitor mobile / MCP-server-mode all talk to the local Tillsyn daemon over HTTP+WS, not to Hylla). Tillsyn's relationship to Hylla is **transitive**: Tillsyn dispatches headless `claude` (and future `codex`) subagents during the cascade, and those subagents call Hylla MCP for code-understanding. Tillsyn's Hylla integration is the per-spawn `<bundle>/plugin/.mcp.json` + `<bundle>/plugin/settings.json` Tillsyn writes when the dev's `agents.toml` declares Hylla MCP server access.

**Current call shape**: indirect. Tillsyn does not invoke Hylla directly from its Go code. The current-tree integration is:

1. Dev installs Hylla MCP at the system level (`~/.claude/plugins/` Path B per `tillsyn/main/SPAWN_PIPELINE.md` § Two Plugin Paths) OR registers it in their per-spawn bundle via `agents.toml`.
2. Tillsyn dispatches a subagent. The subagent's spawn bundle includes a `.mcp.json` declaring `mcp__hylla__*` tools the subagent may call.
3. Subagent calls `hylla.search`, `hylla.node.full`, `hylla.refs.find`, `hylla.graph.nav`, etc. via stdio MCP to a `hylla mcp` child process the dispatcher (or Claude itself) spawns.
4. Subagent returns findings into Tillsyn via its `till.comment` / closing-comment surface, including a `## Hylla Feedback` section per `tillsyn/main/HYLLA_FEEDBACK.md`.

Concrete current-tree Tillsyn-as-Hylla-orchestrator artifacts:

- `tillsyn/main/HYLLA_FEEDBACK.md` (38 lines) — running log of Hylla ergonomics feedback aggregated drop-end by Tillsyn's closeout role from every subagent's `## Hylla Feedback` closing section.
- `tillsyn/main/HYLLA_REFINEMENTS.md` (46 lines) — append-only log of Hylla product issues found during Tillsyn cascade work. Drop 0 entry catalogs concrete current-call-shape friction (import-name keyword search misses, `field` vs `fields` schema asymmetry, semantic-query data-carrier flood) — **this is the strongest signal in the whole sibling-repo audit of real-world Hylla call-shape pain**.
- `tillsyn/main/HYLLA_WIKI.md` — Tillsyn's living best-practices snapshot for Hylla query hygiene (sibling to project-side `CLAUDE.md` § "Hylla Query Hygiene").
- `tillsyn/main/internal/templates/builtin/default-go.toml` — agent-binding scaffold; per-kind `tools = []` is the placeholder; the per-kind MCP allow-list lands in Drop 4c.6 / 4c.7 / 4c.8 per `tillsyn/main/workflow/drop_4c_6/SKETCH.md` v2.8.4 wave decomposition.

**Target call shape**: same indirect mechanism, with a richer per-spawn capability tuple per the rebuild's DROP_1 §5 capability axis. Target shape:

- Dev's `agents.toml` declares per-cascade-kind a Hylla capability tuple: `tools_allow = ["mcp__hylla__hylla_search", "mcp__hylla__hylla_node_full", ...]`, plus Hylla-specific scope (`graph_ref`, `internal_mode`, `visibility_mode`, `test_mode`).
- Tillsyn's dispatcher writes the per-spawn `.mcp.json` registering Hylla MCP as a stdio child (post-rebuild stdio-only). The `command` line is `hylla mcp` (or a configurable env-overridable spawn). Tillsyn's `settings.json` carries the `tools_allow` allowlist.
- Hylla MCP child boots with the capability tuple (read-only by default; no mutation; no ingest; gated per DROP_1 §4 capability-named tool buckets).
- Subagent runs; calls only the allowlisted tools; returns findings + `## Hylla Feedback` to Tillsyn.

The per-spawn dynamic capability binding is **the dynamic-stdio-MCP-spawning capability** named in `SKETCH.md §4.5` — Tillsyn is its first real consumer. Tillsyn's Drop 4c.6/4c.7/4c.8 lands this on the Tillsyn side; the Hylla side lands the dynamic-config receiver in DROP_1 §5 / §6.

**Surface consumed**:

- Current: Hylla stdio MCP via streamable-HTTP transport at the protocol layer (today's transport per `internal/cli/mcp.go:25`), invoked by Claude-the-subagent inside a Tillsyn-managed bundle. The bundle's `.mcp.json` registers Hylla; `settings.json` allowlists Hylla tools.
- Target: same plumbing, post-rebuild stdio-only transport, with explicit per-spawn capability tuple gating which Hylla tools the subagent may call.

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
- `research` — directory under `/Users/evanschultz/Documents/Code/hylla/research/`. Per the listing, contains only a single file `ro-project.md` — a planning doc, not a code repo. Not a Hylla consumer.

No additional current-tree consumer surfaced for `SKETCH.md §8.6` dev judgment.

---

## TL;DR — consumer matrix

| Consumer | Current call shape | Target call shape | Build-order |
|---|---|---|---|
| stil-swift | none (greenfield) | indirect — adapter, not data consumer; future Apple-native Hylla app calls Hylla stdio MCP + hosted Hylla HTTP via hylla-cloud-auth | 1st chronologically |
| lykta + current-tree TUI | current `internal/cli/tui/Service` Go interface (~30 methods); lykta is greenfield | redesigned `Service` boundary on hex-architecture; lykta-styled rendering pass; stdio MCP only on launched children | 2nd chronologically |
| solid/astro electron + web | none (greenfield repos: stil-solid skeleton, stil showcase non-Hylla, no hylla-electron / hylla-website on disk) | Electron local: stdio MCP via spawned `hylla mcp` + bridge-protocol; Electron hosted: HTTPS to hosted Hylla + hylla-cloud-auth; hylla-website: hylla-cloud-auth only (no Hylla data calls) | 3rd chronologically; **architectural primary UI** per hylla-project.md:146 |
| tillsyn | indirect — Tillsyn dispatches subagents whose `.mcp.json` registers Hylla; subagents call Hylla stdio MCP via streamable-HTTP transport today | same plumbing, post-rebuild stdio-only transport, dynamic per-spawn capability tuple per DROP_1 §5 | always — orchestrator dogfooder, not a build-order entry |
| ta | none — `ta` is not a Hylla consumer | none — reference for polyglot tree-sitter ingestion (SPEC §6) and MCP tool design (SPEC §5), not a target consumer | N/A |
