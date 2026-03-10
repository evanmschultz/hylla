// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"strings"
	"testing"
	"time"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/x/exp/golden"
	"github.com/charmbracelet/x/exp/teatest"
)

const (
	// goldenWaitDuration bounds render polling for deterministic teatest snapshots.
	goldenWaitDuration = 2 * time.Second
	// goldenCheckInterval controls render polling cadence for snapshot readiness.
	goldenCheckInterval = 20 * time.Millisecond
)

// TestAppGolden_StartupHomeModal snapshots the startup home modal rendering.
func TestAppGolden_StartupHomeModal(t *testing.T) {
	t.Parallel()
	app := newGoldenTestApp(t)
	assertAppGoldenSnapshot(t, app, "enter select  •  esc cancel")
}

// TestAppGolden_WorkspaceNoChats snapshots the workspace view before any chats exist.
func TestAppGolden_WorkspaceNoChats(t *testing.T) {
	t.Parallel()
	app := newGoldenTestApp(t)
	app = applyAppMsg(t, app, modalResultMsg{ID: modalIDHomeMenu, Confirmed: false})
	assertAppGoldenSnapshot(t, app, "enter send • tab next pane")
}

// TestAppGolden_WorkspaceProcessLogs snapshots the workspace process-log viewport.
func TestAppGolden_WorkspaceProcessLogs(t *testing.T) {
	t.Parallel()
	app := newGoldenTestApp(t)
	app = applyAppMsg(t, app, modalResultMsg{ID: modalIDHomeMenu, Confirmed: true, Choice: homeChoiceOpenStatus})
	assertAppGoldenSnapshot(t, app, "↑/↓ scroll • / filter logs")
}

// TestAppGolden_ManageProcessesModal snapshots the workspace manage-processes modal overlay.
func TestAppGolden_ManageProcessesModal(t *testing.T) {
	t.Parallel()
	app := newGoldenTestApp(t)
	app = applyAppMsg(t, app, modalResultMsg{ID: modalIDHomeMenu, Confirmed: true, Choice: homeChoiceOpenMCP})
	assertAppGoldenSnapshot(t, app, "Stop process: MCP mcp-1 (running)")
}

// TestAppGolden_ManageProcessesModal_NoProcesses snapshots process management when no rows exist.
func TestAppGolden_ManageProcessesModal_NoProcesses(t *testing.T) {
	t.Parallel()
	app := newGoldenTestAppNoProcesses(t)
	app = applyAppMsg(t, app, modalResultMsg{ID: modalIDHomeMenu, Confirmed: true, Choice: homeChoiceOpenMCP})
	assertAppGoldenSnapshot(t, app, "enter select  •  esc cancel")
}

// newGoldenTestApp constructs one deterministic app instance for golden snapshots.
func newGoldenTestApp(t *testing.T) *App {
	t.Helper()
	service := newStubServiceForTUI(t)
	service.inspectInstances = []InspectInstance{
		{
			ID:     "inspect-1",
			Status: "completed",
			Logs:   &stubLogBuffer{content: "inspect logs"},
		},
	}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	_, _ = app.Update(teaWindowSizeForGolden())
	return app
}

// newGoldenTestAppNoProcesses constructs one deterministic app instance without process rows.
func newGoldenTestAppNoProcesses(t *testing.T) *App {
	t.Helper()
	service := newStubServiceForTUI(t)
	service.mcpInstances = nil
	service.inspectInstances = nil
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	_, _ = app.Update(teaWindowSizeForGolden())
	return app
}

// applyAppMsg routes one message through App.Update and applies resulting commands.
func applyAppMsg(t *testing.T, app *App, msg tea.Msg) *App {
	t.Helper()
	model, cmd := app.Update(msg)
	nextApp, ok := model.(*App)
	if !ok || nextApp == nil {
		t.Fatalf("Update model = %T, want *App", model)
	}
	runAppCmd(t, nextApp, cmd, 0)
	return nextApp
}

// teaWindowSizeForGolden returns the fixed terminal size used by golden tests.
func teaWindowSizeForGolden() tea.WindowSizeMsg {
	return tea.WindowSizeMsg{
		Width:  teatestWidth,
		Height: teatestHeight,
	}
}

// assertAppGoldenSnapshot runs one app model under teatest and asserts its final view.
func assertAppGoldenSnapshot(t *testing.T, app *App, waitFor string) {
	t.Helper()
	tm := newTeatestModel(t, app)
	snapshot := ""
	teatest.WaitFor(
		t,
		tm.Output(),
		func(out []byte) bool {
			rendered := string(out)
			if !strings.Contains(rendered, waitFor) {
				return false
			}
			snapshot = rendered
			return true
		},
		teatest.WithDuration(goldenWaitDuration),
		teatest.WithCheckInterval(goldenCheckInterval),
	)
	if strings.TrimSpace(snapshot) == "" {
		t.Fatalf("snapshot output was empty")
	}
	if err := tm.Quit(); err != nil {
		t.Fatalf("Quit: %v", err)
	}
	golden.RequireEqual(t, normalizeGoldenView(snapshot))
}

// normalizeGoldenView removes ANSI control sequences and normalizes trailing newlines.
func normalizeGoldenView(view string) string {
	normalized := stripANSI(view)
	normalized = strings.ReplaceAll(normalized, "\r\n", "\n")
	normalized = strings.ReplaceAll(normalized, "\r", "")
	normalized = trimTrailingWhitespaceLines(normalized)
	return strings.TrimRight(normalized, "\n") + "\n"
}
