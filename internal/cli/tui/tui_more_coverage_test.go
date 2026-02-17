// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"fmt"
	"strings"
	"testing"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/huh"
	"github.com/charmbracelet/lipgloss"
)

// TestInspectVersionScreen_CustomAndConfirm covers custom ref and confirm flows.
func TestInspectVersionScreen_CustomAndConfirm(t *testing.T) {
	service := newStubServiceForTUI(t)
	info := RepoVersionOptions{Versioned: true, LatestRelease: "v0.1.0", LatestSemver: "v0.1.0"}
	screen := newInspectVersionScreen(service, InspectPlan{RepoURL: "https://github.com/org/repo.git"}, info, "v0.1.0", true).(*inspectVersionScreen)

	screen.step = inspectVersionCustomRef
	screen.buildForm()
	screen.customRef = "main"
	screen.form.State = huh.StateCompleted
	screen.Update(nil)

	screen.step = inspectVersionConfirm
	screen.useLatest = true
	screen.buildForm()
	screen.form.State = huh.StateCompleted
	screen.Update(nil)

	screen.resetForm()
}

// TestHandleGitHubPlan_Workflow exercises version resolution work functions.
func TestHandleGitHubPlan_Workflow(t *testing.T) {
	service := newStubServiceForTUI(t)
	service.resolveVersionFn = func(_, runID string) (RepoVersionOptions, error) {
		return RepoVersionOptions{RunID: runID, LatestRelease: "v0.1.0", LatestSemver: "v0.1.0", Versioned: true}, nil
	}
	screen := newInspectScreen(service).(*inspectScreen)
	cmd := screen.handleGitHubPlan(InspectPlan{RepoURL: "https://github.com/org/repo.git", RunID: "run-1"})
	if cmd == nil {
		t.Fatalf("expected command")
	}
	msg := cmd()
	push, ok := msg.(pushScreenMsg)
	if !ok {
		t.Fatalf("expected push screen msg")
	}
	work, ok := push.screen.(*workScreen)
	if !ok {
		t.Fatalf("expected work screen")
	}
	workCmd := work.Init()
	if workCmd == nil {
		t.Fatalf("expected work cmd")
	}
	workMsg := workCmd()
	work.Update(workMsg)
}

// TestKeyMatchers verifies back and quit key helpers.
func TestKeyMatchers(t *testing.T) {
	if !matchesBackKey(tea.KeyMsg{Type: tea.KeyEsc}) {
		t.Fatalf("expected back key match")
	}
	if !matchesQuitKey(tea.KeyMsg{Type: tea.KeyCtrlC}) {
		t.Fatalf("expected quit key match")
	}
}

// TestMenuScreen_ID verifies menu screen identity.
func TestMenuScreen_ID(t *testing.T) {
	screen := &menuScreen{id: screenMainMenu}
	if screen.ID() != screenMainMenu {
		t.Fatalf("expected main menu id")
	}
}

// TestMCPScreen_StartMCP verifies explicit MCP start helper.
func TestMCPScreen_StartMCP(t *testing.T) {
	service := newStubServiceForTUI(t)
	screen := newMCPScreen(service).(*mcpScreen)
	if _, err := screen.startMCP(); err != nil {
		t.Fatalf("startMCP: %v", err)
	}
}

// TestRequestedRefFromPlan covers requested ref selection helper.
func TestRequestedRefFromPlan(t *testing.T) {
	ref, isVersion := requestedRefFromPlan(InspectPlan{Ref: "main"})
	if ref != "main" || isVersion {
		t.Fatalf("expected ref main")
	}
	ref, isVersion = requestedRefFromPlan(InspectPlan{Version: "v0.1.0"})
	if ref != "v0.1.0" || !isVersion {
		t.Fatalf("expected version v0.1.0")
	}
}

// TestChatStore_SetActive verifies chat store selection updates.
func TestChatStore_SetActive(t *testing.T) {
	store := newChatStore()
	store.add(&chatSession{ID: "chat-01"})
	store.add(&chatSession{ID: "chat-02"})
	store.setActive(0)
	if store.activeSession().ID != "chat-01" {
		t.Fatalf("expected chat-01 active")
	}
	store.setActive(1)
	if store.activeSession().ID != "chat-02" {
		t.Fatalf("expected chat-02 active")
	}
}

// TestChatSetupScreen_View verifies view rendering for setup screens.
func TestChatSetupScreen_View(t *testing.T) {
	screen := newChatSetup(newStubServiceForTUI(t), newChatStore(), chatKindGettingStarted, "guide").(*chatSetupScreen)
	if screen.View() == "" {
		t.Fatalf("expected view output")
	}
}

// TestChatScreen_Help verifies chat help output is populated.
func TestChatScreen_Help(t *testing.T) {
	screen := newChatScreen(newStubServiceForTUI(t), newChatStore()).(*chatScreen)
	if screen.Help() == "" {
		t.Fatalf("expected help output")
	}
}

// TestInspectScreen_SetSize verifies no-op size handling.
func TestInspectScreen_SetSize(t *testing.T) {
	screen := newInspectScreen(newStubServiceForTUI(t)).(*inspectScreen)
	screen.SetSize(80, 24)
}

// TestContextHelpers covers chat context builder.
func TestContextHelpers(t *testing.T) {
	session := &chatSession{Kind: chatKindGettingStarted, Guide: "guide"}
	if buildChatPrompt(session, "hello", nil) == "" {
		t.Fatalf("expected prompt")
	}
}

// TestMarkdownScreen_Update covers markdown screen update handling.
func TestMarkdownScreen_Update(t *testing.T) {
	screen := newMarkdownScreen(screenReadme, "Title", "# Hello").(*markdownScreen)
	screen.Update(tea.WindowSizeMsg{Width: 80, Height: 24})
}

// TestLogScreen_Help verifies log screen help output.
func TestLogScreen_Help(t *testing.T) {
	screen := newLogScreen("Logs", &stubLogBuffer{}, nil, nil).(*logScreen)
	if screen.Help() == "" {
		t.Fatalf("expected help output")
	}
}

// TestDgraphUnavailableError_Type verifies error construction.
func TestDgraphUnavailableError_Type(t *testing.T) {
	err := NewDgraphUnavailableError("")
	if err == nil {
		t.Fatalf("expected error")
	}
	_ = err.Error()
}

// TestChatAuth_MissingProvider verifies auth guard errors.
func TestChatAuth_MissingProvider(t *testing.T) {
	screen := newChatScreen(newStubServiceForTUI(t), newChatStore()).(*chatScreen)
	err := screen.ensureChatAuth(&chatSession{Provider: "missing"})
	if err == nil {
		t.Fatalf("expected auth error")
	}
}

// TestGraphOptionHelpers covers graph option filtering.
func TestGraphOptionHelpers(t *testing.T) {
	options := dedupeGraphOptions([]GraphOption{
		{Name: "local", Addr: "localhost:9080"},
		{Name: "local", Addr: "localhost:9080"},
	})
	if len(options) != 1 {
		t.Fatalf("expected deduped options")
	}
}

// TestViewportDefault verifies viewport helpers.
func TestViewportDefault(t *testing.T) {
	if defaultViewport().Width != 0 {
		t.Fatalf("expected default viewport")
	}
}

// TestChatCompletion_Request guards ensure chat request path.
func TestChatCompletion_Request(t *testing.T) {
	service := newStubServiceForTUI(t)
	service.config.Chat.MaxTokens = 12000
	called := false
	service.mcpChatFn = func(req MCPChatRequest) (string, error) {
		called = true
		if len(req.InstanceIDs) != 1 || req.InstanceIDs[0] != "mcp-1" {
			t.Fatalf("instance ids = %#v, want [mcp-1]", req.InstanceIDs)
		}
		if req.MaxTokens != 12000 {
			t.Fatalf("max tokens = %d, want %d", req.MaxTokens, 12000)
		}
		return "ok", nil
	}
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	session := &chatSession{ID: "chat-01", Kind: chatKindGraph, MCPServers: []string{"mcp-1"}, GraphRefs: []string{"local"}, Provider: "openai", Model: "gpt-4o-mini"}
	cmd := screen.requestCompletion(session, "hello")
	if cmd == nil {
		t.Fatalf("expected request completion cmd")
	}
	msg := cmd()
	batch, ok := msg.(tea.BatchMsg)
	if !ok {
		t.Fatalf("expected tea.BatchMsg, got %T", msg)
	}
	for _, command := range batch {
		if command == nil {
			continue
		}
		_ = command()
	}
	if !called {
		t.Fatalf("expected MCP chat completion call")
	}
}

// TestContextSearchWithMissingService covers nil service handling.
func TestContextSearchWithMissingService(t *testing.T) {
	screen := &chatScreen{}
	cmd := screen.requestCompletion(&chatSession{ID: "chat-01"}, "hello")
	if cmd != nil {
		t.Fatalf("expected nil cmd for missing service")
	}
}

// TestServiceSearchContext_NoGraphs covers search handling with default graph.
func TestServiceSearchContext_NoGraphs(t *testing.T) {
	service := newStubServiceForTUI(t)
	_, _ = service.SearchContext(context.Background(), SearchRequest{})
}

// TestChatScreen_StreamTick ensures streamed assistant responses append incrementally.
func TestChatScreen_StreamTick(t *testing.T) {
	service := newStubServiceForTUI(t)
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Provider: "openai",
		Model:    "gpt-4o-mini",
		Viewport: defaultViewport(),
	})
	screen.store.setActiveByID("chat-01")
	screen.SetSize(100, 30)
	cmd := screen.handleChatResponse(chatResponseMsg{SessionID: "chat-01", Response: "streamed reply"})
	if cmd == nil {
		t.Fatalf("expected stream tick command")
	}
	for i := 0; i < 8; i++ {
		_, _ = screen.Update(chatStreamTickMsg{})
	}
	session := screen.store.sessionByID("chat-01")
	if session == nil {
		t.Fatalf("expected chat session")
	}
	if len(session.Messages) == 0 {
		t.Fatalf("expected assistant message")
	}
	last := session.Messages[len(session.Messages)-1]
	if last.Role != "assistant" {
		t.Fatalf("expected assistant role, got %q", last.Role)
	}
	if last.Content == "" {
		t.Fatalf("expected streamed content")
	}
}

// TestChatScreen_EmptyResponse opens an actionable error modal for empty provider output.
func TestChatScreen_EmptyResponse(t *testing.T) {
	service := newStubServiceForTUI(t)
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Provider: "openai",
		Model:    "gpt-4o-mini",
		Viewport: defaultViewport(),
	})
	cmd := screen.handleChatResponse(chatResponseMsg{SessionID: "chat-01", Response: "   "})
	if cmd == nil {
		t.Fatalf("expected modal command")
	}
	msg := cmd()
	modalMsg, ok := msg.(openModalMsg)
	if !ok {
		t.Fatalf("expected openModalMsg, got %T", msg)
	}
	if modalMsg.modal == nil || modalMsg.modal.id != "chat-empty" {
		t.Fatalf("expected chat-empty modal, got %#v", modalMsg.modal)
	}
	session := screen.store.sessionByID("chat-01")
	if session == nil {
		t.Fatalf("expected chat session")
	}
	if len(session.Messages) != 0 {
		t.Fatalf("expected no assistant message for empty response")
	}
}

// TestChatScreen_WorkerProgress ensures MCP worker progress updates chat status.
func TestChatScreen_WorkerProgress(t *testing.T) {
	service := newStubServiceForTUI(t)
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Provider: "openai",
		Model:    "gpt-4o-mini",
		Viewport: defaultViewport(),
		Pending:  true,
	})
	cmd := screen.handleChatWorkerEvent(chatWorkerEventMsg{
		SessionID: "chat-01",
		Event: chatWorkerEvent{
			Kind:     chatWorkerEventProgress,
			Progress: "Step 1/8: planning tool actions",
		},
	})
	if cmd != nil {
		_ = cmd()
	}
	session := screen.store.sessionByID("chat-01")
	if session == nil {
		t.Fatalf("expected chat session")
	}
	if session.PendingStatus == "" {
		t.Fatalf("expected pending status")
	}
	if len(session.PendingSteps) != 1 {
		t.Fatalf("pending steps len = %d, want 1", len(session.PendingSteps))
	}
}

// TestChatScreen_WorkerDelta ensures streamed deltas append to an assistant draft while pending.
func TestChatScreen_WorkerDelta(t *testing.T) {
	service := newStubServiceForTUI(t)
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Provider: "openai",
		Model:    "gpt-4o-mini",
		Viewport: defaultViewport(),
		Messages: []chatMessage{
			{Role: "user", Content: "hello"},
		},
		Pending: true,
	})
	_ = screen.handleChatWorkerEvent(chatWorkerEventMsg{
		SessionID: "chat-01",
		Event: chatWorkerEvent{
			Kind:  chatWorkerEventDelta,
			Delta: "streamed",
		},
	})
	session := screen.store.sessionByID("chat-01")
	if session == nil {
		t.Fatalf("expected chat session")
	}
	if !session.PendingStreamed {
		t.Fatalf("expected pending streamed flag")
	}
	if len(session.Messages) < 2 {
		t.Fatalf("expected assistant draft message")
	}
	last := session.Messages[len(session.Messages)-1]
	if last.Role != "assistant" {
		t.Fatalf("expected assistant role, got %q", last.Role)
	}
	if last.Content != "streamed" {
		t.Fatalf("assistant content = %q, want %q", last.Content, "streamed")
	}
}

// TestChatScreen_HandleResponse_AfterWorkerDelta ensures final responses overwrite streamed drafts without local tick animation.
func TestChatScreen_HandleResponse_AfterWorkerDelta(t *testing.T) {
	service := newStubServiceForTUI(t)
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Provider: "openai",
		Model:    "gpt-4o-mini",
		Viewport: defaultViewport(),
		Messages: []chatMessage{
			{Role: "user", Content: "hello"},
			{Role: "assistant", Content: "stre"},
		},
		Pending:         true,
		PendingStreamed: true,
	})
	cmd := screen.handleChatResponse(chatResponseMsg{SessionID: "chat-01", Response: "streamed reply"})
	if cmd != nil {
		t.Fatalf("expected no stream-tick command after worker deltas")
	}
	session := screen.store.sessionByID("chat-01")
	if session == nil {
		t.Fatalf("expected chat session")
	}
	last := session.Messages[len(session.Messages)-1]
	if last.Content != "streamed reply" {
		t.Fatalf("assistant content = %q, want %q", last.Content, "streamed reply")
	}
}

// TestChatScreen_RenderHeightStableWithPendingRows verifies progress rows don't grow the chat pane height.
func TestChatScreen_RenderHeightStableWithPendingRows(t *testing.T) {
	service := newStubServiceForTUI(t)
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	screen.store.add(&chatSession{
		ID:       "chat-01",
		Title:    "Graph chat",
		Provider: "openai",
		Model:    "gpt-4o-mini",
		Viewport: defaultViewport(),
		Messages: []chatMessage{
			{Role: "user", Content: "hello"},
			{Role: "assistant", Content: "world"},
		},
	})
	screen.store.setActiveByID("chat-01")
	screen.SetSize(120, 32)
	session := screen.store.sessionByID("chat-01")
	if session == nil {
		t.Fatalf("expected chat session")
	}
	screen.ensureViewportForSession(session)
	screen.renderSession(session)
	baseHeight := lipgloss.Height(screen.renderChat(session))
	session.Pending = true
	session.PendingStatus = "Step 1/8: planning tool actions"
	session.PendingSteps = []string{
		"Step 1/8: planning tool actions",
		"Step 1/8: executing 2 tool call(s)",
		"Step 1/8: completed mcp-01.hylla.graph.list",
	}
	screen.ensureViewportForSession(session)
	screen.renderSession(session)
	pendingHeight := lipgloss.Height(screen.renderChat(session))
	if pendingHeight != baseHeight {
		t.Fatalf("chat height changed with pending rows: got %d, want %d", pendingHeight, baseHeight)
	}
}

// TestBuildChatPrompt_NoDuplicateTrailingUser verifies the latest user turn is not duplicated.
func TestBuildChatPrompt_NoDuplicateTrailingUser(t *testing.T) {
	session := &chatSession{
		Kind: chatKindGraph,
		Messages: []chatMessage{
			{Role: "user", Content: "hello"},
		},
	}
	prompt := buildChatPrompt(session, "hello", nil)
	if strings.Count(prompt, "User: hello") != 1 {
		t.Fatalf("expected one trailing user turn, got prompt: %q", prompt)
	}
}

// TestBuildChatPrompt_IncludesEntireHistory verifies all prior chat turns are preserved in the prompt.
func TestBuildChatPrompt_IncludesEntireHistory(t *testing.T) {
	session := &chatSession{
		Kind: chatKindGraph,
		Messages: []chatMessage{
			{Role: "user", Content: "first question"},
			{Role: "assistant", Content: "first answer"},
			{Role: "user", Content: "second question"},
			{Role: "assistant", Content: "second answer"},
		},
	}
	prompt := buildChatPrompt(session, "third question", nil)
	for _, expected := range []string{
		"User: first question",
		"Assistant: first answer",
		"User: second question",
		"Assistant: second answer",
		"User: third question",
	} {
		if !strings.Contains(prompt, expected) {
			t.Fatalf("prompt missing history line %q: %q", expected, prompt)
		}
	}
}

// TestChatFailureDetails_ObjectModeError verifies chat failure guidance for structured output parser errors.
func TestChatFailureDetails_ObjectModeError(t *testing.T) {
	lines := chatFailureDetails(fmt.Errorf("graph chat tool loop failed: failed to parse object: no tool call generated"))
	if len(lines) < 3 {
		t.Fatalf("expected detailed guidance lines, got %#v", lines)
	}
	if !strings.Contains(lines[1], "structured output") {
		t.Fatalf("expected structured output guidance, got %#v", lines)
	}
	if !strings.Contains(lines[2], "object_mode") {
		t.Fatalf("expected object_mode guidance, got %#v", lines)
	}
}

// TestChatFailureDetails_ContextWindowError verifies explicit context window guidance for token-limit failures.
func TestChatFailureDetails_ContextWindowError(t *testing.T) {
	lines := chatFailureDetails(fmt.Errorf("graph chat tool loop failed: provider context window exceeded: maximum context length reached"))
	if len(lines) < 3 {
		t.Fatalf("expected context window guidance, got %#v", lines)
	}
	if !strings.Contains(strings.ToLower(lines[1]), "context/token window") {
		t.Fatalf("expected context window guidance line, got %#v", lines)
	}
}

// TestMCPScreen_ManageAction routes to the status screen when running MCP instances exist.
func TestMCPScreen_ManageAction(t *testing.T) {
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{{
		ID:         "mcp-1",
		ListenAddr: ":8090",
		Endpoint:   "/mcp",
		Status:     "running",
	}}
	screen := newMCPScreen(service).(*mcpScreen)
	screen.action = mcpActionManage
	screen.form.State = huh.StateCompleted
	_, cmd := screen.Update(nil)
	if cmd == nil {
		t.Fatalf("expected command")
	}
	msg := cmd()
	batch, ok := msg.(tea.BatchMsg)
	if !ok {
		t.Fatalf("expected batch message, got %T", msg)
	}
	foundStatusPush := false
	for _, command := range batch {
		if command == nil {
			continue
		}
		commandMsg := command()
		pushMsg, ok := commandMsg.(pushScreenMsg)
		if !ok {
			continue
		}
		if _, ok := pushMsg.screen.(*statusScreen); ok {
			foundStatusPush = true
		}
	}
	if !foundStatusPush {
		t.Fatalf("expected push to status screen")
	}
}

// TestChatSetupScreen_GraphDefaultSelection ensures a single graph is preselected.
func TestChatSetupScreen_GraphDefaultSelection(t *testing.T) {
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{{ID: "mcp-1", ListenAddr: ":8090", Endpoint: "/mcp", GraphRefs: []string{"local"}}}
	screen := newChatSetup(service, newChatStore(), chatKindGraph, "guide").(*chatSetupScreen)
	screen.step = 2
	screen.buildGraphForm()
	if len(screen.mcpServers) != 1 {
		t.Fatalf("mcp servers len = %d, want 1", len(screen.mcpServers))
	}
	if screen.mcpServers[0] != "mcp-1" {
		t.Fatalf("mcp server = %q, want %q", screen.mcpServers[0], "mcp-1")
	}
}
