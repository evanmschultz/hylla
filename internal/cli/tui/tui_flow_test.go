// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"path/filepath"
	"testing"
	"time"

	"github.com/charmbracelet/bubbles/spinner"
	"github.com/charmbracelet/bubbles/viewport"
	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/huh"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestApp_UpdateAndView exercises the app update loop and view rendering.
func TestApp_UpdateAndView(t *testing.T) {
	service := newStubServiceForTUI(t)
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	_ = app.Init()
	app.Update(tea.WindowSizeMsg{Width: 80, Height: 24})
	app.Update(pushScreenMsg{screen: newChatMenu(service, newChatStore(), "guide")})
	app.Update(popScreenMsg{})
	app.Update(openModalMsg{modal: newConfirmModal("Exit?", []string{"Confirm"}, "Yes", "No", "quit")})
	if app.View() == "" {
		t.Fatalf("expected view output")
	}
	_, _ = app.handleModalResult(modalResultMsg{ID: "first-run", Confirmed: true})
	_, _ = app.handleModalResult(modalResultMsg{ID: "quit", Confirmed: true})
}

// TestChatScreen_SubmitMessageFlow exercises chat screen rendering and message flow.
func TestChatScreen_SubmitMessageFlow(t *testing.T) {
	service := newStubServiceForTUI(t)
	service.searchFn = func(req SearchRequest) ([]SearchResult, error) {
		return []SearchResult{{GraphRef: "local", FilePath: "main.go", Docstring: "hello"}}, nil
	}
	service.chatFn = func(req ChatRequest) (string, error) {
		return "response", nil
	}
	store := newChatStore()
	store.add(&chatSession{
		ID:         "chat-01",
		Kind:       chatKindGraph,
		MCPServers: []string{"mcp-1"},
		GraphRefs:  []string{"local"},
		Provider:   "openai",
		Model:      "gpt-4o-mini",
		Viewport:   defaultViewport(),
	})
	store.setActive(0)
	screen := newChatScreen(service, store).(*chatScreen)
	_ = screen.ID()
	_ = screen.Init()
	_ = screen.Help()
	screen.SetSize(80, 24)
	screen.textarea.SetValue("Hello")
	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if cmd == nil {
		t.Fatalf("expected submit cmd")
	}
	msg := cmd()
	processCmdMsg(t, screen, msg, 0)
	for i := 0; i < 12; i++ {
		screen.Update(chatStreamTickMsg{})
	}
	if view := screen.View(); view == "" {
		t.Fatalf("expected view content")
	}
	session := store.activeSession()
	if session == nil || len(session.Messages) < 2 {
		t.Fatalf("expected user and assistant messages")
	}
	screen.closeActive()
}

// TestChatSetupScreen_GraphFlow exercises the chat setup step transitions.
func TestChatSetupScreen_GraphFlow(t *testing.T) {
	service := newStubServiceForTUI(t)
	store := newChatStore()
	screen := newChatSetup(service, store, chatKindGraph, "guide").(*chatSetupScreen)
	_ = screen.ID()
	_ = screen.Init()
	_ = screen.Help()
	screen.SetSize(80, 24)
	_ = screen.View()
	screen.buildForm()
	screen.providerRef = "openai"
	screen.form.State = huh.StateCompleted
	screen.Update(nil)
	screen.model = "custom"
	screen.customModel = "gpt-4o-mini"
	screen.form.State = huh.StateCompleted
	screen.Update(nil)
	screen.mcpServers = []string{"mcp-1"}
	screen.form.State = huh.StateCompleted
	screen.Update(nil)
	screen.resetForm()
	if store.count() == 0 {
		t.Fatalf("expected chat to be created")
	}
}

// TestInspectScreen_StartInspect exercises the inspect screen submit flow.
func TestInspectScreen_StartInspect(t *testing.T) {
	service := newStubServiceForTUI(t)
	screen := newInspectScreen(service).(*inspectScreen)
	_ = screen.ID()
	_ = screen.Init()
	_ = screen.Help()
	screen.SetSize(80, 24)
	screen.source = "local"
	screen.repoDir = "/tmp"
	screen.graphRef = "local"
	screen.enrich = false
	screen.form.State = huh.StateCompleted
	screen.Update(nil)
	_ = screen.View()
}

// TestInspectVersionScreen_SelectHead exercises version selection.
func TestInspectVersionScreen_SelectHead(t *testing.T) {
	service := newStubServiceForTUI(t)
	info := RepoVersionOptions{Versioned: true, LatestRelease: "v0.1.0", LatestSemver: "v0.1.0"}
	screen := newInspectVersionScreen(service, InspectPlan{RepoURL: "https://github.com/org/repo.git"}, info, "", false).(*inspectVersionScreen)
	_ = screen.ID()
	_ = screen.Init()
	_ = screen.Help()
	screen.SetSize(80, 24)
	screen.choice = "head"
	screen.form.State = huh.StateCompleted
	screen.Update(nil)
	_ = screen.View()
}

// TestMCPScreen_Start exercises MCP screen submission.
func TestMCPScreen_Start(t *testing.T) {
	service := newStubServiceForTUI(t)
	service.mcpOptions = []GraphOption{{Name: "local", Label: "local (dgraph localhost:9080)"}}
	screen := newMCPScreen(service).(*mcpScreen)
	_ = screen.ID()
	_ = screen.Init()
	_ = screen.Help()
	screen.SetSize(80, 24)
	screen.graphRefs = []string{"local"}
	screen.graphCount = 1
	screen.form.State = huh.StateCompleted
	screen.Update(nil)
	_ = screen.View()
}

// TestDgraphScreen_Start exercises the Dgraph start flow.
func TestDgraphScreen_Start(t *testing.T) {
	service := newStubServiceForTUI(t)
	screen := newDgraphScreen(service).(*dgraphScreen)
	_ = screen.ID()
	_ = screen.Init()
	_ = screen.Help()
	screen.SetSize(80, 24)
	screen.form.State = huh.StateCompleted
	screen.Update(nil)
	_ = screen.View()
}

// TestStatusScreen_ViewLogs exercises status screen actions.
func TestStatusScreen_ViewLogs(t *testing.T) {
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{{ID: "mcp-1", Status: "running", Logs: &stubLogBuffer{content: "mcp logs"}}}
	service.inspectInstances = []InspectInstance{{ID: "inspect-1", Status: "running", Logs: &stubLogBuffer{content: "ingest logs"}}}
	screen := newStatusScreen(service).(*statusScreen)
	_ = screen.ID()
	_ = screen.Init()
	_ = screen.Help()
	screen.SetSize(80, 24)
	screen.action = statusViewLog
	screen.selectedID = "mcp-1"
	screen.form.State = huh.StateCompleted
	screen.Update(nil)
	screen.action = statusViewIngest
	screen.selectedIngestID = "inspect-1"
	screen.form.State = huh.StateCompleted
	screen.Update(nil)
	_ = screen.View()
}

// TestEnvEntryScreen_UseExisting exercises env entry prompts.
func TestEnvEntryScreen_UseExisting(t *testing.T) {
	service := newStubServiceForTUI(t)
	t.Setenv("HYLLA_TEST_KEY", "token")
	screen := newEnvEntryScreen(service).(*envEntryScreen)
	_ = screen.ID()
	_ = screen.Init()
	_ = screen.Help()
	screen.SetSize(80, 24)
	screen.keyName = "HYLLA_TEST_KEY"
	screen.form.State = huh.StateCompleted
	screen.Update(nil)
	screen.useEnv = true
	screen.form.State = huh.StateCompleted
	screen.Update(nil)
	screen.step = 2
	screen.buildValueForm()
	_ = screen.View()
}

// TestLogAndWorkScreens exercises log and work screen updates.
func TestLogAndWorkScreens(t *testing.T) {
	logs := &stubLogBuffer{content: "logs", changed: true}
	done := make(chan error, 1)
	done <- nil
	screen := newLogScreen("Logs", logs, done, func() error { return nil }).(*logScreen)
	_ = screen.ID()
	_ = screen.Init()
	_ = screen.Help()
	screen.SetSize(80, 20)
	screen.Update(logTickMsg(time.Now()))
	screen.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("s")})
	_ = screen.View()

	work := newWorkScreen("Work", "Doing work...", func() (tea.Cmd, error) { return nil, nil }).(*workScreen)
	_ = work.ID()
	_ = work.Help()
	work.SetSize(80, 20)
	cmd := work.Init()
	if cmd == nil {
		t.Fatalf("expected work cmd")
	}
	msg := cmd()
	work.Update(msg)
	_ = work.View()
}

// TestMarkdownScreens exercises markdown rendering screens.
func TestMarkdownScreens(t *testing.T) {
	markdown := newMarkdownScreen(screenReadme, "Title", "# Hello").(*markdownScreen)
	_ = markdown.ID()
	_ = markdown.Init()
	_ = markdown.Help()
	markdown.SetSize(80, 20)
	markdown.Update(tea.WindowSizeMsg{Width: 80, Height: 20})
	_ = markdown.View()
	_ = newReadmeScreen(newStubServiceForTUI(t)).View()
	_ = newLLMConfigScreen(newStubServiceForTUI(t)).View()
}

// newStubServiceForTUI builds a stub service with provider config for tests.
func newStubServiceForTUI(t *testing.T) *stubService {
	t.Helper()
	config := core.Config{
		Providers: core.ProviderRegistry{
			"openai": {
				Type:      "openai",
				APIKeyEnv: "OPENAI_API_KEY",
				SkipAuth:  true,
			},
		},
		Chat: core.ChatConfig{
			ProviderRef: "openai",
			Model:       "gpt-4o-mini",
			MaxTokens:   core.DefaultChatMaxTokens,
		},
		Enrichment: core.EnrichmentConfig{
			ProviderRef: "openai",
			Model:       "gpt-4o-mini",
		},
		Embedding: core.EmbeddingConfig{
			ProviderRef: "openai",
			Model:       "text-embedding-3-small",
		},
	}
	return &stubService{
		config: config,
		mcpInstances: []MCPInstance{
			{
				ID:         "mcp-1",
				ListenAddr: ":8090",
				Endpoint:   "/mcp",
				GraphRefs:  []string{"local"},
				Status:     "running",
				Logs:       &stubLogBuffer{content: "mcp logs"},
			},
		},
		envPath: filepath.Join(t.TempDir(), ".env"),
	}
}

// defaultViewport creates a basic viewport for chat sessions.
func defaultViewport() viewport.Model {
	return viewport.New(0, 0)
}

// processCmdMsg applies command output, including batched command messages.
func processCmdMsg(t *testing.T, screen *chatScreen, msg tea.Msg, depth int) {
	t.Helper()
	if depth > 32 {
		return
	}
	switch batch := msg.(type) {
	case tea.BatchMsg:
		for _, cmd := range batch {
			if cmd == nil {
				continue
			}
			next := cmd()
			if _, ok := next.(spinner.TickMsg); ok {
				continue
			}
			processCmdMsg(t, screen, next, depth+1)
		}
	default:
		_, next := screen.Update(msg)
		if next != nil {
			nextMsg := next()
			if _, ok := nextMsg.(spinner.TickMsg); ok {
				return
			}
			processCmdMsg(t, screen, nextMsg, depth+1)
		}
	}
}
