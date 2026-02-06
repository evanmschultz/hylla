# Hylla TUI Chat Worklog

Date: 2026-02-05

This file is the single task log + research notebook for the upcoming TUI chat refactor (per user request; not using PHASE_*.md).

**Goal**
- Build a full Bubble Tea TUI that supports chat (multiple sessions), markdown rendering, embedded README viewing, and robust navigation/modals across every screen.
- Integrate LLM selection per chat and per ingest, with `.hylla/.env` support and explicit error modals when keys are missing.

**Decisions/Constraints (confirmed)**
- Markdown rendering: use `glamour`.
- First-run modal appears only once; user can start either chat kind at any time via menu; default highlighted option is “Chat with a graph.”
- Chat with graph requires at least one Dgraph instance; “Get started” chat uses README + system prompt without graphs.
- Model selection is per chat and per ingestion (overrides config like CLI flags).
- Env precedence: CLI flags > OS env > `.hylla/.env` > TOML config > defaults.
- API keys must **not** be in TOML. If present, fail with a clear error modal.
- Chat resume UX: main menu → Chat → Start / Resume. Resume shows a sidebar list of chats.
- README: embed in binary (no internet required).
- Every screen supports navigation/back and help bindings; errors and quit confirmations are modals.

## Research Notes

**Context7 (authoritative library docs)**
- `/charmbracelet/bubbletea`: update/view, key handling, `tea.WindowSizeMsg`, altscreen, `tea.Batch` for concurrent commands.
- `/charmbracelet/huh`: embed `huh.Form` as `tea.Model`, handle form state + completion.
- `/charmbracelet/glamour`: `glamour.NewTermRenderer` with `WithAutoStyle`, `WithWordWrap`, and reusing renderer.

**Local .tmp references (Charm examples/code)**
- Bubble Tea chat example: `./.tmp/bubbletea/examples/chat/main.go` (viewport + textarea chat loop).
- Viewport sizing + scroll: `./.tmp/bubbletea/examples/pager/main.go`.
- Glamour + viewport rendering: `./.tmp/bubbletea/examples/glamour/main.go` (adjust width for borders/padding).
- Key help layout: `./.tmp/bubbletea/examples/help/main.go` (bubbles/help + key map).
- Bubbles viewport API: `./.tmp/bubbles/viewport/viewport.go`.
- Huh inside Bubble Tea: `./.tmp/huh/examples/bubbletea/main.go`.
- Fang error styling reference: `./.tmp/fang/example/main.go` (for error wording/formatting only; TUI will use modals).
- Glow internals (reference only): `./.tmp/glow/ui/`.
- Lipgloss styling patterns: `./.tmp/lipgloss/README.md`.

## Architecture Sketch

**Core idea**: Replace the current “Huh-only” interactive flow with a single Bubble Tea app that owns all screens, modals, and running process views. Huh forms are embedded within Bubble Tea screens for structured input. All screens share a global keymap and navigation layer.

Planned major components (package names tentative):
- `internal/cli/tui` (new): top-level model, routing/state, global keymap, modal overlay, common layout helpers.
- `internal/cli/tui_menu.go`: main menu + chat menu + status/menu routing.
- `internal/cli/tui_chat.go`: chat model(s), sidebar, viewport, markdown rendering, LLM integration.
- `internal/cli/tui_readme.go`: embedded README viewer (glamour + viewport).
- `internal/cli/tui_logs.go`: log viewport for MCP/ingest/dgraph output.
- `internal/cli/tui_modals.go`: confirm and error modals (quit, close chat, missing key, validation errors).

Existing files likely to change:
- `internal/cli/menu.go` (replace with TUI entry or thin wrapper to launch Bubble Tea app).
- `internal/cli/interactive_session.go` (move session state into the TUI model; keep runner wiring).
- `internal/cli/interactive_status.go` (fold into TUI status screen).
- `internal/cli/mcp_log_view.go` (either reuse or fold into unified log view).
- `internal/cli/errors.go` (transition from Fang-style CLI errors to TUI modal errors where applicable).

## Planned Work Items (Todo)

1. **Audit current interactive flow**
   - Map existing menu flows and the runner API surface.
   - Identify minimal adapter layer to keep CLI flags operational while using the TUI.

2. **TUI foundation**
   - Create Bubble Tea root model with routing between screens.
   - Add global keymap and consistent help footer (using `bubbles/help`).
   - Add modal overlay system (error + confirm) with focus capture.

3. **Chat system**
   - Implement chat sessions with viewport + textarea input (based on `bubbletea/examples/chat`).
   - Maintain sidebar list of chats; allow switching, closing (confirm modal), and starting new chats.
   - For “Get started” chat, bootstrap system prompt with embedded README + guidance.

4. **LLM integration + model selection**
   - Build model picker from embedded `structured_models.json` per provider.
   - Enforce key presence; if missing, show error modal and block LLM actions.
   - Support per-chat model selection and per-ingest overrides.

5. **README viewer**
   - Embed README via `go:embed` and render through `glamour` inside a viewport.
   - Add navigation/back keys and help line.

6. **Process/log views**
   - Move MCP and ingest logs into unified viewport screens with navigation.
   - Allow logs to remain visible while navigating to other screens.

7. **Dgraph/MCP selection UX**
   - Add menu actions for: start Dgraph, run MCP, ingest, view status.
   - Require active Dgraph for MCP/ingest; show modal if missing and route back.
   - Support selecting one or more Dgraph instances when starting MCP/chat.

8. **.env handling + config guardrails**
   - Load `.hylla/.env` and enforce precedence order.
   - Add validation error if API keys are found in TOML.

9. **Docs + tests**
   - Update `docs/README_NOTES.md`, `ARCHITECTURE.md`, `AGILE_PLAN.md` for new TUI/chat, `.env`, and limitations.
   - Add/adjust `just test-pkg` tests for touched packages; ensure coverage >= 70%.

## Open Questions (to resolve before implementation)
- Confirm which keybindings should be global for back vs quit (e.g., `b`/`esc` vs `q`).
- Confirm any preferred default style/theme for the TUI and chat panes.
- Confirm desired default model per provider when multiple are available.

## Next Step (pending approval)
- Wait for “go ahead” before modifying code. Once approved: begin with TUI foundation and chat model scaffolding.

## Package Structure Decision (2026-02-05)

**Decision**: Place new TUI/chat implementation in `internal/cli/tui` as a separate package.

**Rationale**
- Avoid further growth of `internal/cli` while keeping a minimal refactor.
- Keep Cobra/Fang wiring in `internal/cli`, but move all Bubble Tea/Huh/Glamour code into `internal/cli/tui`.
- Introduce a small interface (implemented by `*cli.Runner`) so the TUI depends on an adapter, not on CLI internals.

**Future Refactor Path (hex‑aligned)**
- Move `internal/cli/tui` → `internal/adapters/tui`.
- Move the TUI interface into `internal/ports` (or `internal/app`).
- Rehome `Runner` logic into an application service layer, leaving CLI and TUI as thin adapters.

## Hexagonal-Friendly Actions (do now)

These are explicit steps we will take **now** to reduce future refactor cost while avoiding a full CLI refactor:

- Define a small, stable TUI service interface (in `internal/cli/tui`) that `*cli.Runner` implements.
- Keep all Bubble Tea/Huh/Glamour UI state and rendering logic out of `internal/cli` and inside `internal/cli/tui`.
- Avoid importing `internal/cli` from deeper layers; only TUI imports the interface and `core` types it needs.
- Keep domain decisions (LLM selection rules, env precedence, repo metadata rules) in existing core/app logic; TUI orchestrates only.
- Centralize TUI navigation and modal behavior in shared helpers to avoid cross-file coupling.
- Isolate process management (MCP, ingest, Dgraph) behind the interface so the TUI can be moved to `internal/adapters/tui` later with minimal edits.

These items are intended to make the later refactor (TUI → `internal/adapters/tui`, interface → `internal/ports`) mostly mechanical.

## Additional Requirement Notes (2026-02-05)

- **Spinner/working state**: starting MCP server or Dgraph Docker should show an in‑TUI spinner and status text so users know work is in progress. This should be part of the TUI flow (not just logs).
- **Preferred model/provider config**: add a config field for preferred LLM provider/model for chat defaults; update example config + parsing logic.
- **Embedded README for chat**: include a small embedded README/quickstart for the “Getting started with Hylla” chat prompt; replace with full README at ship time.
- **.env entry UI**: TUI must allow writing `.hylla/.env` and, if env vars are already present in the process env, ask whether to use them.

---

## Implementation Progress

- [x] TUI package scaffolding (`internal/cli/tui`) and runner adapter.
- [x] Config updates: chat defaults + `.hylla/.env` load + API key TOML guard.
- [x] Chat system (sessions, sidebar, viewport, markdown rendering).
- [x] Embedded README viewer and get-started chat prompt.
- [x] Modal system (errors, confirmations, quit, close chat).
- [x] Spinner screens for long-running operations.
- [x] TUI screens for Dgraph/MCP/Inspect/Status + log views.
- [x] Dgraph selection/availability polish (filter non-Dgraph, running containers only, clearer errors).
- [x] Form reset + navigation fixes for error states (avoid stuck completed forms).
- [ ] Docs updates + tests (`just test-pkg`).
