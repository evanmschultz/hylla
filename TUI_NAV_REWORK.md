# TUI Navigation + Chat Fixes (Emmy Comparison)

Date: 2026-02-06

## Goals
- Make chat input reliable (no key conflicts, no escape sequence junk in input).
- Use Charm-standard navigation and styling (list, help, focus rules).
- Keep changes scoped to `internal/cli/tui` without refactoring unrelated logic.

## Emmy References
- Dependency versions:
  - `.tmp/emmy/go.mod` (Bubble Tea v1.3.5, Bubbles v0.21.0, Lip Gloss v1.1.0; x packages pinned to a single commit).
  - Note: Hylla already uses Bubble Tea v1.3.6 and Bubbles v0.21.x; only adjust if required by API changes.
- Focus routing:
  - `.tmp/emmy/internal/ui/model.go`:
    - `focusedPanel` with `PanelSidebar`/`PanelChat`.
    - Global keys: `tab` for focus switch, `ctrl+c` for quit.
    - Route keys to sidebar or terminal based on focus.
- Sidebar list patterns:
  - `.tmp/emmy/internal/ui/sidebar/list.go`:
    - Focus-aware list navigation.
    - Selection and hover messages.
- Input vs nav mode concept:
  - `.tmp/emmy/internal/vt/terminal.go`:
    - `ModeInput` vs `ModeNav` for viewport scrolling.

## Current Hylla Findings
- Global key interception:
  - `internal/cli/tui/app.go`: `matchesBackKey` + `matchesQuitKey` fire before screen Update.
  - `internal/cli/tui/keys.go`: back uses `b`/`esc`, quit uses `q`/`ctrl+c`.
  - Result: typing `b`/`q` fails inside chat input.
- Chat screen navigation:
  - `internal/cli/tui/chat.go` uses hard-coded help text with `b/q/x`.
  - Sidebar is custom text, not a `bubbles/list`.
- Glamour rendering:
  - `internal/cli/tui/chat.go` uses `glamour.WithAutoStyle()` which triggers OSC 11 background queries; escape response appears in input.

## Plan (Checklist)
- [x] Remove global back/quit key handling (`b`, `q`) in `internal/cli/tui/app.go`/`internal/cli/tui/keys.go`; keep `ctrl+c` as the only global quit.
- [x] Introduce focus routing in chat:
  - Use `tab`/`shift+tab` to move focus between sidebar list, chat viewport, and input.
  - Route keys to focused component only.
- [x] Replace custom sidebar rendering with `bubbles/list` for chats + processes.
  - Use default list delegate to match Charm standard look.
- [x] Update help text to use `bubbles/help` or built-in list help (Charm standard layout).
- [x] Replace `glamour.WithAutoStyle()` with explicit standard style (no background query).
- [x] Add a visual separator between sidebar and chat pane using lipgloss borders.
- [x] Add chat pending spinner + incremental assistant rendering while waiting/completing.
- [x] Add TUI/adapter debug logs for chat request lifecycle and viewport rendering.
- [x] Fix graph-selection default preselect to avoid modal loops when one graph is available.
- [x] Add VHS menu-path screenshot coverage harness (`internal/cli/tui/testdata/vhs/menu_coverage.tape` + `TestTUIVHS_MenuCoverage`).
- [ ] Update tests in `internal/cli/tui` to keep coverage >= 70% and keep behavior documented.

## Progress Log
- 2026-02-06: Plan drafted with Emmy references and current findings.
- 2026-02-06: Started implementation (key binding cleanup, help rendering helper, chat sidebar/list layout refactor in progress).
- 2026-02-06: `just test-pkg ./internal/cli/tui` failed due to missing `go.sum` entry for `github.com/sahilm/fuzzy` (bubbles/list dependency). Needs `go get github.com/charmbracelet/bubbles/list@v0.21.1-0.20250623103423-23b8fd6302d7`.
- 2026-02-06: `go get github.com/sahilm/fuzzy` run (by user) to update go.sum; `just test-pkg ./internal/cli/tui` now passes at 70.3% coverage.
- 2026-02-06: `just check-llm` completed successfully (includes gofmt, vet, lint, tests, and build).
- 2026-02-06: Added graph multi-select validation and updated help hints to show space toggling; enabled Huh help/errors for graph selection.
- 2026-02-06: `just test-pkg ./internal/cli/tui` rerun after graph selection fixes; coverage 70.3%.
- 2026-02-06: `just check-llm` rerun after graph selection fixes; checks passed.
- 2026-02-06: Added CLI/TUI file logging support (`--log-file`, `HYLLA_LOG_FILE`, `[cli].log_file`) and teed TUI process buffers into the shared log file.
- 2026-02-06: Added chat pending spinner and incremental assistant rendering in `internal/cli/tui/chat.go`.
- 2026-02-06: Added adapter-level debug logs for chat context hits and completion response previews in `internal/cli/tui_adapter.go`.
- 2026-02-06: Fixed graph chat setup default selection to preselect first graph to prevent repeated “Select a graph” modal loops.
- 2026-02-06: Added VHS-driven screenshot test harness for TUI menu flows (`internal/cli/tui/vhs_test.go`, `internal/cli/tui/testdata/vhs/menu_coverage.tape`).
- 2026-02-07: Upgraded VHS harness to scenario-based coverage with runtime flow (`runtime_coverage.tape`) and per-scenario artifact directories.
- 2026-02-07: Graph chat now gates on running MCP servers and selects MCP instances in setup (`MCP selection` screen).
