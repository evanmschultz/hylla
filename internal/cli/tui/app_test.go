// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"bytes"
	"context"
	"os"
	"path/filepath"
	"testing"
	"time"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/x/exp/teatest"
)

// TestNewApp_FirstRun verifies the first-run modal is shown.
func TestNewApp_FirstRun(t *testing.T) {
	dir := t.TempDir()
	service := &stubService{envPath: filepath.Join(dir, ".env")}
	app, err := NewApp(context.TODO(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	if app.modal == nil || app.modal.id != "first-run" {
		t.Fatalf("expected first-run modal")
	}
}

// TestAppQuitStopsMCP verifies quit stops running MCP servers.
func TestAppQuitStopsMCP(t *testing.T) {
	calls := 0
	service := &stubService{
		envPath:      filepath.Join(t.TempDir(), ".env"),
		mcpInstances: []MCPInstance{{ID: "mcp-1"}},
		stopMCPFn: func(id string) error {
			if id == "mcp-1" {
				calls++
			}
			return nil
		},
	}
	app, err := NewApp(context.TODO(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	_, _ = app.handleModalResult(modalResultMsg{ID: "quit", Confirmed: true})
	if !app.quitting {
		t.Fatalf("expected quitting to be true")
	}
	if calls != 1 {
		t.Fatalf("expected stop to be called, got %d", calls)
	}
}

// TestAppRun_QuitsWithTeatest verifies Bubble Tea runtime testing with teatest helpers.
func TestAppRun_QuitsWithTeatest(t *testing.T) {
	service := newStubServiceForTUI(t)
	sentinel := filepath.Join(filepath.Dir(service.envPath), ".first_run_seen")
	if err := os.WriteFile(sentinel, []byte("seen\n"), 0o600); err != nil {
		t.Fatalf("write sentinel: %v", err)
	}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	tm := newTeatestModel(t, app)
	teatest.WaitFor(
		t,
		tm.Output(),
		func(out []byte) bool {
			return bytes.Contains(out, []byte("Hylla"))
		},
		teatest.WithDuration(2*time.Second),
		teatest.WithCheckInterval(20*time.Millisecond),
	)
	if err := tm.Quit(); err != nil {
		t.Fatalf("Quit: %v", err)
	}
	tm.WaitFinished(t, teatest.WithFinalTimeout(teatestTimeout))
}

// TestAppUpdate_PushScreenInitializesNewScreen verifies push navigation initializes the new screen.
func TestAppUpdate_PushScreenInitializesNewScreen(t *testing.T) {
	app, err := NewApp(context.Background(), &stubService{envPath: filepath.Join(t.TempDir(), ".env")})
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	_, _ = app.Update(tea.WindowSizeMsg{Width: 100, Height: 30})

	target := &initProbeScreen{}
	_, cmd := app.Update(pushScreenMsg{screen: target})
	if cmd == nil {
		t.Fatalf("expected init command from pushed screen")
	}
	if target.initCalls != 1 {
		t.Fatalf("init calls = %d, want 1", target.initCalls)
	}
	if _, ok := cmd().(initProbeMsg); !ok {
		t.Fatalf("expected initProbeMsg")
	}
}

// TestAppUpdate_ReplaceScreenInitializesNewScreen verifies replace navigation initializes the new screen.
func TestAppUpdate_ReplaceScreenInitializesNewScreen(t *testing.T) {
	app, err := NewApp(context.Background(), &stubService{envPath: filepath.Join(t.TempDir(), ".env")})
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	_, _ = app.Update(tea.WindowSizeMsg{Width: 100, Height: 30})

	target := &initProbeScreen{}
	_, cmd := app.Update(replaceScreenMsg{screen: target})
	if cmd == nil {
		t.Fatalf("expected init command from replaced screen")
	}
	if target.initCalls != 1 {
		t.Fatalf("init calls = %d, want 1", target.initCalls)
	}
	if _, ok := cmd().(initProbeMsg); !ok {
		t.Fatalf("expected initProbeMsg")
	}
}

// initProbeMsg is emitted by initProbeScreen.Init for navigation-init tests.
type initProbeMsg struct{}

// initProbeScreen records Init invocations for navigation lifecycle assertions.
type initProbeScreen struct {
	initCalls int
}

// ID returns the synthetic screen id used in probe tests.
func (s *initProbeScreen) ID() screenID { return screenWork }

// Init records invocation and returns a test message command.
func (s *initProbeScreen) Init() tea.Cmd {
	s.initCalls++
	return func() tea.Msg { return initProbeMsg{} }
}

// Update returns the same screen without issuing commands.
func (s *initProbeScreen) Update(tea.Msg) (screen, tea.Cmd) { return s, nil }

// View renders static probe text.
func (s *initProbeScreen) View() string { return "probe" }

// Help returns an empty probe help line.
func (s *initProbeScreen) Help() string { return "" }

// SetSize is a no-op for probe tests.
func (s *initProbeScreen) SetSize(_, _ int) {}
