// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"path/filepath"
	"testing"

	"github.com/charmbracelet/bubbles/spinner"
	"github.com/charmbracelet/bubbles/viewport"
	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/huh"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/resources/llm"
)

// TestApp_UpdateAndView exercises the app update loop and view rendering.
func TestApp_UpdateAndView(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	_ = app.Init()
	app.Update(tea.WindowSizeMsg{Width: 80, Height: 24})
	app.Update(pushScreenMsg{screen: newChatSetup(service, newChatStore(), chatKindGraph, "guide")})
	app.Update(popScreenMsg{})
	app.Update(openModalMsg{modal: newConfirmModal("Exit?", []string{"Confirm"}, "Yes", "No", "quit")})
	if app.View() == "" {
		t.Fatalf("expected view output")
	}
	_, _ = app.handleModalResult(modalResultMsg{ID: modalIDHomeMenu, Confirmed: false})
	_, _ = app.handleModalResult(modalResultMsg{ID: "quit", Confirmed: true})
}

// TestChatScreen_SubmitMessageFlow exercises chat screen rendering and message flow.
func TestChatScreen_SubmitMessageFlow(t *testing.T) {
	t.Parallel()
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

// TestChatScreen_SubmitExplorerMessageFlow exercises graph explorer search submission and result rendering.
func TestChatScreen_SubmitExplorerMessageFlow(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.searchGraphFn = func(req SearchRequest) (SearchResponse, error) {
		return SearchResponse{
			GraphRefs: req.GraphRefs,
			Results: []SearchResult{{
				GraphRef:    "local",
				ID:          "node-1",
				NodeType:    "block",
				ArtifactRef: "github.com/acme/project",
				Branch:      "main",
				FilePath:    "main.go",
				Summary:     "handles explorer search",
			}},
		}, nil
	}
	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: newGraphExplorerState([]string{"local"}, "local"),
		Viewport: defaultViewport(),
	})
	store.setActive(0)
	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusInput)
	screen.textarea.SetValue("explorer phrase")

	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if cmd == nil {
		t.Fatalf("expected explorer submit cmd")
	}
	msg := cmd()
	processCmdMsg(t, screen, msg, 0)

	session := store.activeSession()
	if session == nil || session.Explorer == nil {
		t.Fatalf("expected active explorer session")
	}
	if session.Explorer.lastQuery != "explorer phrase" {
		t.Fatalf("last query = %q", session.Explorer.lastQuery)
	}
	if len(session.Explorer.searchResults) != 1 {
		t.Fatalf("expected one explorer search result")
	}
	if view := screen.View(); view == "" {
		t.Fatalf("expected explorer view content")
	}
}

// TestChatScreen_SubmitExplorerMessageFlow_UsesSelectedArtifactScope verifies artifact-required explorer searches adopt the selected row scope.
func TestChatScreen_SubmitExplorerMessageFlow_UsesSelectedArtifactScope(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	var gotReq SearchRequest
	service.searchGraphFn = func(req SearchRequest) (SearchResponse, error) {
		gotReq = req
		return SearchResponse{
			GraphRefs: req.GraphRefs,
			Results: []SearchResult{{
				GraphRef:    firstGraphRef(req.GraphRefs),
				ID:          "node-1",
				NodeType:    "block",
				ArtifactRef: req.ArtifactRef,
				Branch:      req.Branch,
				FilePath:    "main.go",
				Summary:     "artifact scoped explorer search",
			}},
		}, nil
	}

	explorer := newGraphExplorerState([]string{"local"}, "local")
	explorer.setArtifacts(ArtifactListResponse{
		Artifacts: []ArtifactListItem{{
			GraphRef:    "local",
			ArtifactRef: "github.com/acme/project",
			Branch:      "main",
		}},
	})
	explorer.cycleSearchMode()

	store := newChatStore()
	store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: defaultViewport(),
	})
	store.setActive(0)

	screen := newChatScreen(service, store).(*chatScreen)
	screen.SetSize(100, 30)
	screen.setFocus(chatFocusInput)
	screen.textarea.SetValue("vector phrase")

	_, cmd := screen.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if cmd == nil {
		t.Fatalf("expected explorer submit cmd")
	}
	processCmdMsg(t, screen, cmd(), 0)

	if gotReq.ArtifactRef != "github.com/acme/project" {
		t.Fatalf("ArtifactRef = %q, want selected artifact scope", gotReq.ArtifactRef)
	}
	if gotReq.Branch != "main" {
		t.Fatalf("Branch = %q, want main", gotReq.Branch)
	}
	if len(gotReq.SearchTypes) != 1 || gotReq.SearchTypes[0] != "vector" {
		t.Fatalf("SearchTypes = %#v, want vector only", gotReq.SearchTypes)
	}
}

// TestChatSetupScreen_GraphFlow exercises the chat setup step transitions.
func TestChatSetupScreen_GraphFlow(t *testing.T) {
	t.Parallel()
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
	t.Parallel()
	service := newStubServiceForTUI(t)
	screen := newInspectScreen(service).(*inspectScreen)
	_ = screen.ID()
	_ = screen.Init()
	_ = screen.Help()
	screen.SetSize(80, 24)
	screen.source = "local"
	screen.repoDir = "/tmp"
	screen.graphRef = "local"
	screen.enrichmentMode = core.EnrichmentModeStructuralOnly
	screen.form.State = huh.StateCompleted
	screen.Update(nil)
	_ = screen.View()
}

// TestInspectVersionScreen_SelectCommit exercises commit selection.
func TestInspectVersionScreen_SelectCommit(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	info := RepoVersionOptions{
		Versioned:     false,
		DefaultBranch: "main",
		BranchOptions: []RepoBranchOption{{Name: "main", Display: "main (default)"}},
		CommitOptions: []RepoCommitOption{{Hash: "abc1234", Display: "abc1234 latest"}},
	}
	screen := newInspectVersionScreen(service, InspectPlan{SourceURL: "https://github.com/org/repo.git"}, info, "", false).(*inspectVersionScreen)
	_ = screen.ID()
	_ = screen.Init()
	_ = screen.Help()
	screen.SetSize(80, 24)
	screen.choice = "main"
	screen.form.State = huh.StateCompleted
	screen.Update(nil)
	screen.commitChoice = "commit:abc1234"
	screen.form.State = huh.StateCompleted
	screen.Update(nil)
	_ = screen.View()
}

// TestDgraphScreen_Start exercises the Dgraph start flow.
func TestDgraphScreen_Start(t *testing.T) {
	t.Parallel()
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

// TestWorkScreen exercises work screen update flow.
func TestWorkScreen(t *testing.T) {
	t.Parallel()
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
	t.Parallel()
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
	allowlist, err := llm.LoadStructuredModelAllowlist()
	if err != nil {
		t.Fatalf("load structured model allowlist: %v", err)
	}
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
		config:           config,
		structuredModels: allowlist,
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
