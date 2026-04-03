// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"bytes"
	"context"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
	"time"

	"github.com/charmbracelet/bubbles/list"
	"github.com/charmbracelet/bubbles/spinner"
	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/x/exp/teatest"
)

var ansiEscapePattern = regexp.MustCompile(`\x1b\[[0-9;?]*[A-Za-z]`)

// TestProcessListMatchesItems_StableRows verifies stable process rows do not force pointless sidebar rebuilds.
func TestProcessListMatchesItems_StableRows(t *testing.T) {
	t.Parallel()

	buffer := &stubLogBuffer{content: "logs"}
	current := []list.Item{
		processListItem{kind: "ingest", id: "inspect-01", title: "Ingest inspect-01 (running)", status: "running", logFilePath: "/tmp/inspect.log", logs: buffer},
	}
	next := []list.Item{
		processListItem{kind: "ingest", id: "inspect-01", title: "Ingest inspect-01 (running)", status: "running", logFilePath: "/tmp/inspect.log", logs: buffer},
	}

	if !processListMatchesItems(current, next) {
		t.Fatalf("expected stable process rows to compare equal")
	}
}

// TestProcessListMatchesItems_LogBufferChange verifies the stable-row fast path still notices live buffer swaps.
func TestProcessListMatchesItems_LogBufferChange(t *testing.T) {
	t.Parallel()

	current := []list.Item{
		processListItem{kind: "ingest", id: "inspect-01", title: "Ingest inspect-01 (running)", status: "running", logFilePath: "/tmp/inspect.log", logs: &stubLogBuffer{content: "first"}},
	}
	next := []list.Item{
		processListItem{kind: "ingest", id: "inspect-01", title: "Ingest inspect-01 (running)", status: "running", logFilePath: "/tmp/inspect.log", logs: &stubLogBuffer{content: "second"}},
	}

	if processListMatchesItems(current, next) {
		t.Fatalf("expected distinct log buffers to compare unequal")
	}
}

// TestSameScreenInstance_PointerIdentity verifies app-level sizing logic can detect same-screen updates without forcing invalidation.
func TestSameScreenInstance_PointerIdentity(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	first := newChatScreen(service, newChatStore()).(*chatScreen)
	second := newChatScreen(service, newChatStore()).(*chatScreen)

	if !sameScreenInstance(first, first) {
		t.Fatalf("expected same pointer instance to compare equal")
	}
	if sameScreenInstance(first, second) {
		t.Fatalf("expected distinct chat screens to compare unequal")
	}
	if sameScreenInstance(first, nil) {
		t.Fatalf("expected non-nil and nil screens to compare unequal")
	}
}

// TestShouldInvalidateScreenSize_SkipsChatOnly verifies same-instance chat updates avoid redundant invalidation while other screens still redraw fully.
func TestShouldInvalidateScreenSize_SkipsChatOnly(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	chat := newChatScreen(service, newChatStore()).(*chatScreen)
	update := newUpdateScreen(service).(*updateScreen)

	if shouldInvalidateScreenSize(chat, chat) {
		t.Fatalf("expected same chat screen instance to skip invalidation")
	}
	if !shouldInvalidateScreenSize(update, update) {
		t.Fatalf("expected same non-chat screen instance to keep invalidation")
	}
	if !shouldInvalidateScreenSize(chat, update) {
		t.Fatalf("expected different screen instances to invalidate")
	}
}

// TestAppUpdate_EnterFromProcessesRestoresExplorerViewport verifies same-instance workspace transitions still resize explorer panes correctly.
func TestAppUpdate_EnterFromProcessesRestoresExplorerViewport(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	service.graphListFn = func() ([]GraphOption, error) {
		return []GraphOption{{Name: "local", Label: "local"}}, nil
	}
	service.artifactListFn = func(req ArtifactListRequest) (ArtifactListResponse, error) {
		return ArtifactListResponse{
			GraphRefs: req.GraphRefs,
			Artifacts: []ArtifactListItem{{
				GraphRef:    "local",
				ArtifactRef: "github.com/acme/project",
				Branch:      "main",
			}},
		}, nil
	}
	service.mcpInstances = []MCPInstance{{
		ID:     "mcp-1",
		Status: "running",
		Logs:   &stubLogBuffer{content: "mcp logs"},
	}}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	workspace, ok := app.screen.(*chatScreen)
	if !ok {
		t.Fatalf("screen = %T, want *chatScreen", app.screen)
	}
	workspace.SetSize(120, 32)
	workspace.selectProcess("mcp", "mcp-1")
	workspace.setFocus(chatFocusChats)
	if workspace.view != workspaceViewProcessLogs {
		t.Fatalf("workspace view = %v, want process logs", workspace.view)
	}
	session := app.store.activeSession()
	if session == nil || session.Explorer == nil {
		t.Fatalf("expected active explorer session")
	}
	explorer := session.Explorer
	explorer.width = 0
	explorer.height = 0

	_, cmd := app.Update(tea.KeyMsg{Type: tea.KeyEnter})
	if cmd != nil {
		runAppCmd(t, app, cmd, 0)
	}

	if workspace.view != workspaceViewConversation {
		t.Fatalf("workspace view = %v, want conversation", workspace.view)
	}
	if explorer.width == 0 || explorer.height == 0 {
		t.Fatalf("expected explorer viewport to be sized after same-instance enter transition, got %dx%d", explorer.width, explorer.height)
	}
}

// TestNewApp_HomeModal verifies the startup home modal is shown when prereqs are ready.
func TestNewApp_HomeModal(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	service := &stubService{
		envPath:       filepath.Join(dir, ".env"),
		dgraphOptions: []GraphOption{{Name: "local", Label: "local"}},
		mcpInstances: []MCPInstance{
			{ID: "mcp-1", Status: "running", Logs: &stubLogBuffer{content: "mcp logs"}},
		},
	}
	app, err := NewApp(context.TODO(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	if app.modal == nil || app.modal.id != modalIDHomeMenu {
		t.Fatalf("expected startup home modal")
	}
	if app.modal == nil || !bytes.Contains([]byte(app.modal.View()), []byte("_   _")) {
		t.Fatalf("expected home modal to include Hylla ASCII branding")
	}
}

// TestNewApp_PreloadsGraphExplorer verifies startup keeps the singleton explorer session present in the workspace store.
func TestNewApp_PreloadsGraphExplorer(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	service.graphListFn = func() ([]GraphOption, error) {
		return []GraphOption{{Name: "local", Label: "local"}}, nil
	}
	service.artifactListFn = func(req ArtifactListRequest) (ArtifactListResponse, error) {
		return ArtifactListResponse{
			GraphRefs: req.GraphRefs,
			Artifacts: []ArtifactListItem{{
				GraphRef:    "local",
				ArtifactRef: "github.com/acme/project",
				Branch:      "main",
			}},
		}, nil
	}

	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}

	session := app.store.sessionByID(graphExplorerSessionID)
	if session == nil || session.Kind != chatKindGraphExplorer || session.Explorer == nil {
		t.Fatalf("expected preloaded graph explorer session, got %#v", session)
	}
	if app.store.nextID != 0 {
		t.Fatalf("nextID = %d, want 0 because explorer uses a reserved session id", app.store.nextID)
	}
	workspace, ok := app.screen.(*chatScreen)
	if !ok || workspace == nil {
		t.Fatalf("screen = %T, want *chatScreen", app.screen)
	}
	if app.store.activeSession() == nil || app.store.activeSession().ID != graphExplorerSessionID {
		t.Fatalf("active session = %#v, want preloaded explorer", app.store.activeSession())
	}
	if workspace.focus != chatFocusExplorerList {
		t.Fatalf("workspace focus = %v, want %v", workspace.focus, chatFocusExplorerList)
	}
}

// TestNewApp_PreloadsGraphExplorer_WithStartupPrereq verifies the singleton explorer still exists when startup prereq setup opens first.
func TestNewApp_PreloadsGraphExplorer_WithStartupPrereq(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	service.mcpInstances = nil
	service.graphListFn = func() ([]GraphOption, error) {
		return []GraphOption{{Name: "local", Label: "local"}}, nil
	}
	service.artifactListFn = func(req ArtifactListRequest) (ArtifactListResponse, error) {
		return ArtifactListResponse{
			GraphRefs: req.GraphRefs,
			Artifacts: []ArtifactListItem{{
				GraphRef:    "local",
				ArtifactRef: "github.com/acme/project",
				Branch:      "main",
			}},
		}, nil
	}

	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	if app.modal == nil || app.modal.id != modalIDStartupPrereq {
		t.Fatalf("expected startup prereq modal, got %#v", app.modal)
	}
	session := app.store.sessionByID(graphExplorerSessionID)
	if session == nil || session.Kind != chatKindGraphExplorer || session.Explorer == nil {
		t.Fatalf("expected preloaded graph explorer session under prereq modal, got %#v", session)
	}
	if app.store.activeSession() == nil || app.store.activeSession().ID != graphExplorerSessionID {
		t.Fatalf("active session = %#v, want preloaded explorer", app.store.activeSession())
	}
}

// TestAppUpdate_OpenWorkspaceManageProcesses verifies Home manage action stays in workspace shell.
func TestAppUpdate_OpenWorkspaceManageProcesses(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{{ID: "mcp-1", Status: "running", Logs: &stubLogBuffer{content: "mcp logs"}}}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	app.modal = nil
	_, cmd := app.handleHomeMenuChoice(modalResultMsg{ID: modalIDHomeMenu, Confirmed: true, Choice: homeChoiceOpenMCP})
	runAppCmd(t, app, cmd, 0)
	if _, ok := app.screen.(*chatScreen); !ok {
		t.Fatalf("expected workspace screen to stay active")
	}
	if app.modal == nil || app.modal.id != "manage-processes" {
		t.Fatalf("expected manage-processes modal")
	}
}

// TestAppUpdate_OpenRepoDelete verifies Home remove action opens the repo delete screen.
func TestAppUpdate_OpenRepoDelete(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.repoDeleteOptionsFn = func() ([]RepoDeleteOption, error) {
		return []RepoDeleteOption{{ArtifactID: "github.com/acme/project", Display: "acme/project", BranchCount: 2, DefaultBranch: "main"}}, nil
	}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	app.modal = nil
	_, cmd := app.handleHomeMenuChoice(modalResultMsg{ID: modalIDHomeMenu, Confirmed: true, Choice: homeChoiceOpenRepoDelete})
	runAppCmd(t, app, cmd, 0)
	if _, ok := app.screen.(*repoDeleteScreen); !ok {
		t.Fatalf("expected repo delete screen, got %T", app.screen)
	}
}

// TestAppUpdate_OpenUpdateScreen verifies Home update action opens the update-management screen.
func TestAppUpdate_OpenUpdateScreen(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.updateArtifactOptionsFn = func() ([]UpdateArtifactOption, error) {
		return []UpdateArtifactOption{
			{TargetID: "github.com/acme/project@main", Display: "acme/project@main", Selectable: true},
		}, nil
	}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	app.modal = nil
	_, cmd := app.handleHomeMenuChoice(modalResultMsg{ID: modalIDHomeMenu, Confirmed: true, Choice: homeChoiceOpenUpdate})
	runAppCmd(t, app, cmd, 0)
	if _, ok := app.screen.(*updateScreen); !ok {
		t.Fatalf("expected update screen, got %T", app.screen)
	}
}

// TestAppUpdate_BackFromRepoDeleteConfirm verifies app-level Esc routes through the repo delete back handler before popping history.
func TestAppUpdate_BackFromRepoDeleteConfirm(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.repoDeleteOptionsFn = func() ([]RepoDeleteOption, error) {
		return []RepoDeleteOption{{ArtifactID: "github.com/acme/project", Display: "acme/project", BranchCount: 2, DefaultBranch: "main"}}, nil
	}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	app.modal = nil
	repoDelete := newRepoDeleteScreen(service).(*repoDeleteScreen)
	repoDelete.phase = repoDeletePhaseConfirm
	repoDelete.preview = RepoDeletePreview{ArtifactID: "github.com/acme/project"}

	_, cmd := app.Update(pushScreenMsg{screen: repoDelete})
	runAppCmd(t, app, cmd, 0)
	_, cmd = app.Update(tea.KeyMsg{Type: tea.KeyEsc})
	runAppCmd(t, app, cmd, 0)

	screen, ok := app.screen.(*repoDeleteScreen)
	if !ok {
		t.Fatalf("expected repo delete screen to remain active, got %T", app.screen)
	}
	if screen.phase != repoDeletePhaseScopePicker {
		t.Fatalf("phase = %v, want scope picker", screen.phase)
	}
}

// TestAppUpdate_ShowWorkspaceStatus verifies Home status action routes to workspace process logs.
func TestAppUpdate_ShowWorkspaceStatus(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{{ID: "mcp-1", Status: "running", Logs: &stubLogBuffer{content: "mcp logs"}}}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	app.modal = nil
	_, cmd := app.handleHomeMenuChoice(modalResultMsg{ID: modalIDHomeMenu, Confirmed: true, Choice: homeChoiceOpenStatus})
	runAppCmd(t, app, cmd, 0)
	workspace, ok := app.screen.(*chatScreen)
	if !ok {
		t.Fatalf("expected workspace screen to stay active")
	}
	if workspace.view != workspaceViewProcessLogs {
		t.Fatalf("expected workspace process logs view")
	}
	if workspace.activeProcessID != "mcp-1" {
		t.Fatalf("expected active process mcp-1, got %q", workspace.activeProcessID)
	}
}

// TestAppUpdate_ShowWorkspaceStatus_PrefersActiveRows verifies status routing prefers active rows over terminal rows.
func TestAppUpdate_ShowWorkspaceStatus_PrefersActiveRows(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{{ID: "mcp-1", Status: "stopped", Logs: &stubLogBuffer{content: "mcp logs"}}}
	service.inspectInstances = []InspectInstance{{ID: "inspect-1", Status: "running", Logs: &stubLogBuffer{content: "inspect logs"}}}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	app.modal = nil
	_, cmd := app.handleHomeMenuChoice(modalResultMsg{ID: modalIDHomeMenu, Confirmed: true, Choice: homeChoiceOpenStatus})
	runAppCmd(t, app, cmd, 0)
	workspace, ok := app.screen.(*chatScreen)
	if !ok {
		t.Fatalf("expected workspace screen to stay active")
	}
	if workspace.view != workspaceViewProcessLogs {
		t.Fatalf("expected workspace process logs view")
	}
	if workspace.activeProcessKind != "ingest" || workspace.activeProcessID != "inspect-1" {
		t.Fatalf("expected active running process ingest inspect-1, got %s %s", workspace.activeProcessKind, workspace.activeProcessID)
	}
}

// TestApp_ReturnToStartupExplorerCmd_RestoresExplorer verifies startup completion restores the explorer workspace instead of forcing process logs.
func TestApp_ReturnToStartupExplorerCmd_RestoresExplorer(t *testing.T) {
	t.Parallel()

	service := newStubServiceForTUI(t)
	service.graphListFn = func() ([]GraphOption, error) {
		return []GraphOption{{Name: "local", Label: "local"}}, nil
	}
	service.artifactListFn = func(req ArtifactListRequest) (ArtifactListResponse, error) {
		return ArtifactListResponse{
			GraphRefs: req.GraphRefs,
			Artifacts: []ArtifactListItem{{
				GraphRef:    "local",
				ArtifactRef: "github.com/acme/project",
				Branch:      "main",
			}},
		}, nil
	}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	workspace, ok := app.screen.(*chatScreen)
	if !ok {
		t.Fatalf("screen = %T, want *chatScreen", app.screen)
	}
	app.history = []screen{workspace}
	app.screen = newWorkScreen("Starting MCP", "Launching default MCP server...", func() (tea.Cmd, error) {
		return nil, nil
	})
	runAppCmd(t, app, app.returnToStartupExplorerCmd(), 0)

	workspace, ok = app.screen.(*chatScreen)
	if !ok {
		t.Fatalf("screen = %T, want *chatScreen", app.screen)
	}
	if workspace.view != workspaceViewConversation {
		t.Fatalf("workspace view = %v, want conversation", workspace.view)
	}
	if workspace.focus != chatFocusExplorerList {
		t.Fatalf("workspace focus = %v, want %v", workspace.focus, chatFocusExplorerList)
	}
	if app.store.activeSession() == nil || app.store.activeSession().ID != graphExplorerSessionID {
		t.Fatalf("active session = %#v, want explorer session", app.store.activeSession())
	}
}

// TestAppUpdate_CreateWorkspaceChat verifies app-level chat creation messages work for manage actions.
func TestAppUpdate_CreateWorkspaceChat(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{
		{ID: "mcp-1", Status: "running", GraphRefs: []string{"local"}, Logs: &stubLogBuffer{content: "mcp logs"}},
	}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	app.modal = nil
	_, cmd := app.Update(createWorkspaceChatMsg{Kind: chatKindGraph, Custom: false})
	runAppCmd(t, app, cmd, 0)
	if app.store.count() == 0 {
		t.Fatalf("expected a chat session to be created")
	}
	if _, ok := app.screen.(*chatScreen); !ok {
		t.Fatalf("expected workspace screen active")
	}
}

// TestAppUpdate_CreateWorkspaceExplorer verifies app-level explorer creation messages work for workspace actions.
func TestAppUpdate_CreateWorkspaceExplorer(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.graphListFn = func() ([]GraphOption, error) {
		return []GraphOption{{Name: "local", Label: "local"}}, nil
	}
	service.artifactListFn = func(req ArtifactListRequest) (ArtifactListResponse, error) {
		return ArtifactListResponse{
			GraphRefs: req.GraphRefs,
			Artifacts: []ArtifactListItem{{GraphRef: "local", ArtifactRef: "github.com/acme/project", Branch: "main"}},
		}, nil
	}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	app.modal = nil
	_, cmd := app.Update(createWorkspaceChatMsg{Kind: chatKindGraphExplorer, Custom: false})
	runAppCmd(t, app, cmd, 0)
	session := app.store.activeSession()
	if session == nil || session.Kind != chatKindGraphExplorer || session.Explorer == nil {
		t.Fatalf("expected an explorer session to be created")
	}
	if len(session.Explorer.artifacts) != 1 {
		t.Fatalf("expected explorer artifacts to be preloaded")
	}
	screen, ok := app.screen.(*chatScreen)
	if !ok {
		t.Fatalf("expected workspace screen active")
	}
	if screen.focus != chatFocusExplorerList {
		t.Fatalf("focus = %v, want explorer list", screen.focus)
	}
}

// TestAppUpdate_CreateWorkspaceExplorer_ReusesExisting verifies graph explorer stays singleton across repeated open requests.
func TestAppUpdate_CreateWorkspaceExplorer_ReusesExisting(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.graphListFn = func() ([]GraphOption, error) {
		return []GraphOption{{Name: "local", Label: "local"}}, nil
	}
	service.artifactListFn = func(req ArtifactListRequest) (ArtifactListResponse, error) {
		return ArtifactListResponse{
			GraphRefs: req.GraphRefs,
			Artifacts: []ArtifactListItem{{GraphRef: "local", ArtifactRef: "github.com/acme/project", Branch: "main"}},
		}, nil
	}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	app.modal = nil
	_, cmd := app.Update(createWorkspaceChatMsg{Kind: chatKindGraphExplorer, Custom: false})
	runAppCmd(t, app, cmd, 0)
	first := app.store.activeSession()
	if first == nil {
		t.Fatalf("expected explorer session")
	}
	_, cmd = app.Update(createWorkspaceChatMsg{Kind: chatKindGraphExplorer, Custom: false})
	runAppCmd(t, app, cmd, 0)
	if app.store.count() != 1 {
		t.Fatalf("session count = %d, want 1 explorer session", app.store.count())
	}
	second := app.store.activeSession()
	if second == nil || second.ID != first.ID {
		t.Fatalf("expected explorer session %q to be reused, got %#v", first.ID, second)
	}
}

// TestAppQuitStopsMCP verifies quit stops running MCP servers.
func TestAppQuitStopsMCP(t *testing.T) {
	t.Parallel()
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
	t.Parallel()
	service := newStubServiceForTUI(t)
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	tm := newTeatestModel(t, app)
	teatest.WaitFor(
		t,
		tm.Output(),
		func(out []byte) bool {
			return bytes.Contains(out, []byte("Home"))
		},
		teatest.WithDuration(2*time.Second),
		teatest.WithCheckInterval(20*time.Millisecond),
	)
	if err := tm.Quit(); err != nil {
		t.Fatalf("Quit: %v", err)
	}
	tm.WaitFinished(t, teatest.WithFinalTimeout(teatestTimeout))
}

// TestAppApplyScreenSize_UsesInsetContentRect verifies screen sizing respects symmetric outer inset and help rows.
func TestAppApplyScreenSize_UsesInsetContentRect(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	app.modal = nil

	_, _ = app.Update(tea.WindowSizeMsg{Width: 100, Height: 32})

	workspace, ok := app.screen.(*chatScreen)
	if !ok || workspace == nil {
		t.Fatalf("expected chat workspace screen")
	}
	expectedWidth, expectedHeight := appContentSize(100, 32)
	helpLines := helpHeight(workspace.Help())
	expectedHeight -= helpLines + appHeaderReservedRows(100, 32, helpLines)
	if expectedHeight < 1 {
		expectedHeight = 1
	}
	if workspace.width != expectedWidth {
		t.Fatalf("workspace width = %d, want %d", workspace.width, expectedWidth)
	}
	if workspace.height != expectedHeight {
		t.Fatalf("workspace height = %d, want %d", workspace.height, expectedHeight)
	}
}

// TestAppView_SharedHeaderVisible verifies non-modal screens render the shared HYLLA header when terminal height allows it.
func TestAppView_SharedHeaderVisible(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	app.modal = nil
	_, _ = app.Update(tea.WindowSizeMsg{Width: 90, Height: 36})

	view := stripANSI(app.View())
	if !strings.Contains(view, appHeaderTopLine) {
		t.Fatalf("expected shared header top line")
	}
	if !strings.Contains(view, appHeaderMiddleLine) {
		t.Fatalf("expected shared header middle line")
	}
	if !strings.Contains(view, appHeaderBottomLine) {
		t.Fatalf("expected shared header bottom line")
	}
	if strings.Contains(view, "─────-") {
		t.Fatalf("expected continuous box-line glyphs without mixed hyphen separators")
	}
}

// TestAppView_SharedHeaderHiddenForShortTerminal verifies header suppression when the remaining pane height would be cramped.
func TestAppView_SharedHeaderHiddenForShortTerminal(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	app.modal = nil
	_, _ = app.Update(tea.WindowSizeMsg{
		Width:  90,
		Height: 30,
	})

	view := stripANSI(app.View())
	if strings.Contains(view, appHeaderTopLine) {
		t.Fatalf("did not expect shared header when terminal height is below threshold")
	}
}

// TestAppView_ModalOverlayExcludesSharedHeader verifies modal renders stay independent from non-modal header chrome.
func TestAppView_ModalOverlayExcludesSharedHeader(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	app.modal = newConfirmModal("Exit?", []string{"Confirm"}, "Yes", "No", "quit")
	_, _ = app.Update(tea.WindowSizeMsg{Width: 90, Height: 28})

	view := stripANSI(app.View())
	if strings.Contains(view, appHeaderTopLine) {
		t.Fatalf("did not expect shared non-modal header while modal overlay is active")
	}
}

// TestAppView_OuterInsetTeatest verifies runtime output keeps borders/help away from terminal edges.
func TestAppView_OuterInsetTeatest(t *testing.T) {
	t.Parallel()
	service := newStubServiceForTUI(t)
	service.mcpInstances = []MCPInstance{
		{ID: "mcp-01", Status: "running", Logs: &stubLogBuffer{content: "mcp logs", changed: true}},
	}
	app, err := NewApp(context.Background(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	app.modal = nil

	tm := newTeatestModel(t, app)
	teatest.WaitFor(
		t,
		tm.Output(),
		func(out []byte) bool {
			return bytes.Contains(out, []byte("Explorer"))
		},
		teatest.WithDuration(2*time.Second),
		teatest.WithCheckInterval(20*time.Millisecond),
	)
	if err := tm.Quit(); err != nil {
		t.Fatalf("Quit: %v", err)
	}
	model := tm.FinalModel(t, teatest.WithFinalTimeout(teatestTimeout))
	finalApp, ok := model.(*App)
	if !ok || finalApp == nil {
		t.Fatalf("final model = %T, want *App", model)
	}

	view := stripANSI(finalApp.View())
	lines := strings.Split(view, "\n")
	if len(lines) < 3 {
		t.Fatalf("expected multiline app view, got %d lines", len(lines))
	}
	if strings.TrimSpace(lines[0]) != "" {
		t.Fatalf("expected top outer gutter row, got %q", lines[0])
	}

	var borderLine string
	for _, line := range lines {
		if strings.ContainsAny(line, "╭┌") {
			borderLine = line
			break
		}
	}
	if borderLine == "" {
		t.Fatalf("expected at least one pane border line in view")
	}
	if !strings.HasPrefix(borderLine, " ") {
		t.Fatalf("expected left outer gutter before pane border, got %q", borderLine)
	}

	helpLine := ""
	for _, line := range lines {
		if strings.Contains(line, "tab next pane") || strings.Contains(line, "/ search") {
			helpLine = line
			break
		}
	}
	if helpLine == "" {
		t.Fatalf("expected footer help line in view")
	}
	if !strings.HasPrefix(helpLine, " ") {
		t.Fatalf("expected left outer gutter before help line, got %q", helpLine)
	}
}

// TestAppUpdate_PushScreenInitializesNewScreen verifies push navigation initializes the new screen.
func TestAppUpdate_PushScreenInitializesNewScreen(t *testing.T) {
	t.Parallel()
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
	t.Parallel()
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

// TestAppUpdate_NonKeyMessagesReachScreenWhileModalOpen verifies modal overlays do not swallow background screen messages.
func TestAppUpdate_NonKeyMessagesReachScreenWhileModalOpen(t *testing.T) {
	t.Parallel()
	app, err := NewApp(context.Background(), &stubService{envPath: filepath.Join(t.TempDir(), ".env")})
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	screen := newUpdateScreen(newStubServiceForTUI(t)).(*updateScreen)
	app.screen = screen
	app.modal = newErrorModal("Done", []string{"Saved."}, "saved")

	_, cmd := app.Update(updateOptionsLoadedMsg{
		options: []UpdateArtifactOption{
			{TargetID: "github.com/acme/project@main", Display: "acme/project@main", Mode: "pinned", ActionClass: "no-op", Reason: "pinned policy"},
		},
	})
	if cmd != nil {
		t.Fatalf("did not expect modal command for background load message")
	}
	if screen.loading {
		t.Fatalf("expected update screen load message to be processed under modal overlay")
	}
	if len(screen.options) != 1 {
		t.Fatalf("len(screen.options) = %d, want 1", len(screen.options))
	}
}

// TestAppUpdate_BackOnWorkScreenStaysPut verifies Esc does not pop an in-flight work screen out of the navigation stack.
func TestAppUpdate_BackOnWorkScreenStaysPut(t *testing.T) {
	t.Parallel()
	app, err := NewApp(context.Background(), &stubService{envPath: filepath.Join(t.TempDir(), ".env")})
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	work := newWorkScreen("Work", "Doing work...", func() (tea.Cmd, error) { return nil, nil }).(*workScreen)
	app.screen = work
	app.history = []screen{&initProbeScreen{}}
	app.modal = nil

	_, cmd := app.Update(tea.KeyMsg{Type: tea.KeyEsc})
	runAppCmd(t, app, cmd, 0)

	if app.screen != work {
		t.Fatalf("expected work screen to remain active, got %T", app.screen)
	}
	if app.modal == nil || app.modal.id != "work-running" {
		t.Fatalf("expected task-running modal, got %#v", app.modal)
	}
}

// TestAppUpdate_ChatWorkerProgress_RoutesWhileOffscreen ensures progress events are still consumed when chat is not visible.
func TestAppUpdate_ChatWorkerProgress_RoutesWhileOffscreen(t *testing.T) {
	t.Parallel()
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
	t.Parallel()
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
	t.Parallel()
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

// TestAppUpdate_LogTick_RoutesWhileOffscreen ensures process-log polling continues when workspace is hidden.
func TestAppUpdate_LogTick_RoutesWhileOffscreen(t *testing.T) {
	t.Parallel()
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
	other := &initProbeScreen{}
	_, cmd = app.Update(pushScreenMsg{screen: other})
	if cmd != nil {
		_ = cmd()
	}
	_, cmd = app.Update(logTickMsg(time.Now()))
	if cmd == nil {
		t.Fatalf("expected log tick command while chat is offscreen")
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

// runAppCmd recursively feeds returned command messages back through app.Update.
func runAppCmd(t *testing.T, app *App, cmd tea.Cmd, depth int) {
	t.Helper()
	if cmd == nil {
		return
	}
	if depth > 24 {
		t.Fatalf("command recursion exceeded")
	}
	msg := cmd()
	if msg == nil {
		return
	}
	if batch, ok := msg.(tea.BatchMsg); ok {
		for _, next := range batch {
			runAppCmd(t, app, next, depth+1)
		}
		return
	}
	_, next := app.Update(msg)
	runAppCmd(t, app, next, depth+1)
}

// stripANSI removes ANSI color/control sequences from rendered views used by assertions.
func stripANSI(view string) string {
	return ansiEscapePattern.ReplaceAllString(view, "")
}
