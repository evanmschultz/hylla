// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"testing"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/huh"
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
	if !matchesBackKey(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("b")}) {
		t.Fatalf("expected back key match")
	}
	if !matchesQuitKey(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune("q")}) {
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
	screen := newChatScreen(service, newChatStore()).(*chatScreen)
	session := &chatSession{ID: "chat-01", Kind: chatKindGraph, GraphRefs: []string{"local"}, Provider: "openai", Model: "gpt-4o-mini"}
	cmd := screen.requestCompletion(session, "hello")
	if cmd == nil {
		t.Fatalf("expected request completion cmd")
	}
	_ = cmd()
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
