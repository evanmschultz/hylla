// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"bytes"
	"context"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/charmbracelet/bubbles/spinner"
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

// TestAppUpdate_ChatWorkerProgress_RoutesWhileOffscreen ensures progress events are still consumed when chat is not visible.
func TestAppUpdate_ChatWorkerProgress_RoutesWhileOffscreen(t *testing.T) {
	service := newStubServiceForTUI(t)
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	app.modal = nil
	chat := newChatScreen(service, app.store).(*chatScreen)
	_, cmd := app.Update(pushScreenMsg{screen: chat})
	if cmd != nil {
		_ = cmd()
	}
	app.store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Provider: "openai",
		Model:    "gpt-5-mini",
		Viewport: defaultViewport(),
		Pending:  true,
	})
	other := &initProbeScreen{}
	_, cmd = app.Update(pushScreenMsg{screen: other})
	if cmd != nil {
		_ = cmd()
	}
	if app.screen != other {
		t.Fatalf("expected active screen to be off-chat target")
	}
	_, cmd = app.Update(chatWorkerEventMsg{
		SessionID: "chat-01",
		Stream:    make(chan chatWorkerEvent),
		Event: chatWorkerEvent{
			Kind:     chatWorkerEventProgress,
			Progress: "Step 1: planning tool actions",
		},
	})
	if cmd == nil {
		t.Fatalf("expected command to continue worker event consumption")
	}
	session := app.store.sessionByID("chat-01")
	if session == nil {
		t.Fatalf("expected chat session")
	}
	if session.PendingStatus == "" {
		t.Fatalf("expected pending status to be updated offscreen")
	}
}

// TestAppUpdate_ChatWorkerDone_RoutesWhileOffscreen ensures final responses apply when users are on another screen.
func TestAppUpdate_ChatWorkerDone_RoutesWhileOffscreen(t *testing.T) {
	service := newStubServiceForTUI(t)
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	app.modal = nil
	chat := newChatScreen(service, app.store).(*chatScreen)
	_, cmd := app.Update(pushScreenMsg{screen: chat})
	if cmd != nil {
		_ = cmd()
	}
	app.store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Provider: "openai",
		Model:    "gpt-5-mini",
		Viewport: defaultViewport(),
		Messages: []chatMessage{
			{Role: "user", Content: "question"},
			{Role: "assistant", Content: "par"},
		},
		Pending:         true,
		PendingStreamed: true,
	})
	other := &initProbeScreen{}
	_, cmd = app.Update(pushScreenMsg{screen: other})
	if cmd != nil {
		_ = cmd()
	}
	_, cmd = app.Update(chatWorkerEventMsg{
		SessionID: "chat-01",
		Event: chatWorkerEvent{
			Kind:     chatWorkerEventDone,
			Response: "final answer",
		},
	})
	if cmd != nil {
		_ = cmd()
	}
	session := app.store.sessionByID("chat-01")
	if session == nil {
		t.Fatalf("expected chat session")
	}
	if session.Pending {
		t.Fatalf("expected pending to clear after offscreen completion")
	}
	if len(session.Messages) == 0 {
		t.Fatalf("expected chat history")
	}
	last := session.Messages[len(session.Messages)-1]
	if last.Role != "assistant" || last.Content != "final answer" {
		t.Fatalf("assistant message = %#v, want final answer", last)
	}
}

// TestAppUpdate_ChatSpinnerTick_RoutesWhileOffscreen ensures pending chat spinner ticks keep running offscreen.
func TestAppUpdate_ChatSpinnerTick_RoutesWhileOffscreen(t *testing.T) {
	service := newStubServiceForTUI(t)
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	app.modal = nil
	chat := newChatScreen(service, app.store).(*chatScreen)
	_, cmd := app.Update(pushScreenMsg{screen: chat})
	if cmd != nil {
		_ = cmd()
	}
	app.store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Provider: "openai",
		Model:    "gpt-5-mini",
		Viewport: defaultViewport(),
		Pending:  true,
	})
	other := &initProbeScreen{}
	_, cmd = app.Update(pushScreenMsg{screen: other})
	if cmd != nil {
		_ = cmd()
	}
	_, cmd = app.Update(spinner.TickMsg{})
	if cmd == nil {
		t.Fatalf("expected spinner tick command while chat is pending offscreen")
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
