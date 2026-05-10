// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"fmt"
	"net"
	"reflect"
	"sort"
	"strconv"
	"strings"

	"github.com/charmbracelet/bubbles/spinner"
	"github.com/charmbracelet/bubbles/viewport"
	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/lipgloss"
	"github.com/evanmschultz/hylla/internal/core"
)

const (
	// modalIDQuit confirms process shutdown and app exit.
	modalIDQuit = "quit"
	// modalIDHomeMenu hosts global navigation and quick actions.
	modalIDHomeMenu = "home-menu"
	// modalIDStartupPrereq hosts launch-time runtime setup actions.
	modalIDStartupPrereq = "startup-prereq"
	// modalIDConfirmAutoPort confirms a proposed MCP auto-port override.
	modalIDConfirmAutoPort = "confirm-auto-port"
)

const (
	// appOuterInset keeps rendered panes off terminal edges to avoid clipped borders.
	appOuterInset = 2
	// graphExplorerSessionID is the reserved singleton session ID for the always-present explorer.
	graphExplorerSessionID = "chat-explorer"
)

const (
	// homeChoiceNewGraphExplorer opens the singleton graph explorer session.
	homeChoiceNewGraphExplorer = "home:new-graph-explorer"
	// homeChoiceNewGraphDefault starts one graph chat using config/runtime defaults.
	homeChoiceNewGraphDefault = "home:new-graph-default"
	// homeChoiceNewGraphCustom opens the graph chat custom setup flow.
	homeChoiceNewGraphCustom = "home:new-graph-custom"
	// homeChoiceNewGettingStarted starts one getting-started chat.
	homeChoiceNewGettingStarted = "home:new-getting-started"
	// homeChoiceStartBothDefault starts Dgraph then MCP with defaults.
	homeChoiceStartBothDefault = "home:start-both-default"
	// homeChoiceStartDgraphDefault starts only Dgraph with defaults.
	homeChoiceStartDgraphDefault = "home:start-dgraph-default"
	// homeChoiceStartMCPDefault starts only MCP with defaults.
	homeChoiceStartMCPDefault = "home:start-mcp-default"
	// homeChoiceOpenInspect opens the ingest setup screen.
	homeChoiceOpenInspect = "home:open-inspect"
	// homeChoiceOpenUpdate opens the ingested-source update manager.
	homeChoiceOpenUpdate = "home:open-update"
	// homeChoiceOpenRepoDelete opens the artifact deletion flow.
	homeChoiceOpenRepoDelete = "home:open-repo-delete"
	// homeChoiceOpenMCP opens process management in the unified workspace.
	homeChoiceOpenMCP = "home:open-mcp"
	// homeChoiceOpenDgraph opens the Dgraph setup screen.
	homeChoiceOpenDgraph = "home:open-dgraph"
	// homeChoiceOpenStatus opens process status/logs in the unified workspace.
	homeChoiceOpenStatus = "home:open-status"
	// homeChoiceOpenLLM opens the LLM config report screen.
	homeChoiceOpenLLM = "home:open-llm"
	// homeChoiceOpenEnv opens API key management in the env entry screen.
	homeChoiceOpenEnv = "home:open-env"
	// homeChoiceOpenReadme opens the embedded README viewer.
	homeChoiceOpenReadme = "home:open-readme"
	// homeChoiceDisableStartup disables home-modal auto-open on startup.
	homeChoiceDisableStartup = "home:disable-startup"
	// homeChoiceQuit opens exit confirmation.
	homeChoiceQuit = "home:quit"
)

const (
	// prereqChoiceStartBothDefault starts Dgraph then MCP from launch setup.
	prereqChoiceStartBothDefault = "prereq:start-both-default"
	// prereqChoiceStartDgraphDefault starts Dgraph defaults from launch setup.
	prereqChoiceStartDgraphDefault = "prereq:start-dgraph-default"
	// prereqChoiceStartMCPDefault starts MCP defaults from launch setup.
	prereqChoiceStartMCPDefault = "prereq:start-mcp-default"
	// prereqChoiceSkip skips launch prereq setup.
	prereqChoiceSkip = "prereq:skip"
	// prereqChoiceDisableStartup disables launch prereq setup.
	prereqChoiceDisableStartup = "prereq:disable-startup"
)

// pendingAutoPortStart stores one deferred default runtime start awaiting confirmation.
type pendingAutoPortStart struct {
	IncludeDgraph bool
	ListenAddr    string
}

// selectWorkspaceProcessMsg asks the workspace to focus one process log stream.
type selectWorkspaceProcessMsg struct {
	Kind string
	ID   string
}

// selectWorkspaceProcessCmd selects one process log stream in the workspace view.
func selectWorkspaceProcessCmd(kind string, id string) tea.Cmd {
	return func() tea.Msg {
		return selectWorkspaceProcessMsg{Kind: strings.TrimSpace(kind), ID: strings.TrimSpace(id)}
	}
}

// showWorkspaceMsg requests that the shell activate the unified workspace screen.
type showWorkspaceMsg struct {
	// ClearHistory removes stale pushed screens when jumping back to workspace.
	ClearHistory bool
}

// showWorkspaceCmd activates the unified workspace screen.
func showWorkspaceCmd(clearHistory bool) tea.Cmd {
	return func() tea.Msg {
		return showWorkspaceMsg{ClearHistory: clearHistory}
	}
}

// openWorkspaceManageMsg asks the workspace to open one manage modal.
type openWorkspaceManageMsg struct {
	Target string
}

// openWorkspaceManageCmd opens workspace manage modals after ensuring workspace is active.
func openWorkspaceManageCmd(target string) tea.Cmd {
	return func() tea.Msg {
		return openWorkspaceManageMsg{Target: strings.TrimSpace(target)}
	}
}

// showWorkspaceStatusMsg asks the workspace to show the process status/logs view.
type showWorkspaceStatusMsg struct{}

// showWorkspaceStatusCmd routes Home "View running instances" into workspace process logs.
func showWorkspaceStatusCmd() tea.Cmd {
	return func() tea.Msg { return showWorkspaceStatusMsg{} }
}

// showStartupExplorerMsg asks the app shell to restore the singleton explorer after startup work completes.
type showStartupExplorerMsg struct{}

// showStartupExplorerCmd restores the startup workspace with the singleton explorer active.
func showStartupExplorerCmd() tea.Cmd {
	return func() tea.Msg { return showStartupExplorerMsg{} }
}

// createWorkspaceChatMsg asks the app shell to create a chat from workspace/manage flows.
type createWorkspaceChatMsg struct {
	Kind   chatKind
	Custom bool
}

// createWorkspaceChatCmd starts a default or custom chat flow from workspace manage actions.
func createWorkspaceChatCmd(kind chatKind, custom bool) tea.Cmd {
	return func() tea.Msg {
		return createWorkspaceChatMsg{Kind: kind, Custom: custom}
	}
}

// startupPrereqState captures runtime availability checks used for launch prompts.
type startupPrereqState struct {
	HasDgraph bool
	HasMCP    bool
}

// App is the root Bubble Tea model for the Hylla TUI.
type App struct {
	service         Service
	ctx             context.Context
	screen          screen
	history         []screen
	modal           *modal
	width           int
	height          int
	quitting        bool
	getStarted      string
	store           *chatStore
	startupShowHome bool
	sizedWidth      int
	sizedHeight     int
	appliedHeight   int
	// chatScreen mirrors the most-recently opened workspace screen so background
	// chat worker messages can still be consumed while another screen is active.
	chatScreen *chatScreen
	// pendingAutoPort stores deferred runtime startup metadata awaiting confirmation.
	pendingAutoPort *pendingAutoPortStart
}

// invalidateScreenSize forces the next sizing pass to reapply dimensions.
func (a *App) invalidateScreenSize() {
	if a == nil {
		return
	}
	a.sizedWidth = 0
	a.sizedHeight = 0
	a.appliedHeight = 0
}

// NewApp constructs a TUI App.
func NewApp(ctx context.Context, service Service) (*App, error) {
	if ctx == nil {
		ctx = context.Background()
	}
	getStarted, err := loadGettingStartedMarkdown()
	if err != nil {
		return nil, err
	}
	store := newChatStore()
	workspace := newChatScreen(service, store)
	app := &App{
		service:         service,
		ctx:             ctx,
		screen:          workspace,
		getStarted:      getStarted,
		store:           store,
		startupShowHome: startupPreferenceHome(service),
	}
	app.rememberChatScreen(workspace)
	app.ensureStartupExplorerSession()
	prereq := detectStartupPrereqs(ctx, service)
	if startupPreferencePrereq(service) && (!prereq.HasDgraph || !prereq.HasMCP) {
		app.modal = newStartupPrereqModal(prereq)
		return app, nil
	}
	if app.startupShowHome {
		app.modal = newHomeMenuModal(true)
	}
	return app, nil
}

// Run executes the Bubble Tea program.
func (a *App) Run() error {
	// Cell-motion mouse support keeps viewport wheel scrolling available across
	// the explorer, chat transcripts, and process logs.
	program := tea.NewProgram(a, tea.WithAltScreen(), tea.WithMouseCellMotion())
	_, err := program.Run()
	if err != nil {
		return err
	}
	if a.quitting {
		fmt.Println("Hylla exited cleanly.")
	}
	return nil
}

// Init initializes the Bubble Tea model.
func (a *App) Init() tea.Cmd {
	if a == nil || a.screen == nil {
		return nil
	}
	return tea.Batch(a.screen.Init(), tea.WindowSize())
}

// Update handles Bubble Tea messages.
func (a *App) Update(msg tea.Msg) (tea.Model, tea.Cmd) {
	if a == nil {
		return a, nil
	}
	switch msg := msg.(type) {
	case tea.WindowSizeMsg:
		a.width = msg.Width
		a.height = msg.Height
		if a.chatScreen != nil {
			a.chatScreen.logDebug("tui window resized", "width", msg.Width, "height", msg.Height)
		}
		a.applyScreenSize()
	case pushScreenMsg:
		if msg.screen != nil {
			a.pushScreen(msg.screen)
			if a.screen != nil {
				return a, a.screen.Init()
			}
		}
		return a, nil
	case replaceScreenMsg:
		if msg.screen != nil {
			a.screen = msg.screen
			a.rememberChatScreen(msg.screen)
			a.invalidateScreenSize()
			a.applyScreenSize()
			return a, a.screen.Init()
		}
		return a, nil
	case popScreenMsg:
		a.popScreen()
		return a, nil
	case openModalMsg:
		if msg.modal != nil {
			a.modal = msg.modal
		}
		return a, nil
	case modalResultMsg:
		return a.handleModalResult(msg)
	case showWorkspaceMsg:
		a.activateWorkspace(msg.ClearHistory)
		return a, nil
	case openWorkspaceManageMsg:
		workspace := a.activateWorkspace(false)
		if workspace == nil {
			return a, nil
		}
		workspace.syncLists()
		switch strings.TrimSpace(msg.Target) {
		case "chats":
			workspace.setFocus(chatFocusChats)
			a.modal = workspace.newManageChatsModal()
		case "processes":
			workspace.setFocus(chatFocusProcesses)
			a.modal = workspace.newManageProcessesModal()
		default:
			a.modal = workspace.newManageRootModal()
		}
		return a, nil
	case showWorkspaceStatusMsg:
		workspace := a.activateWorkspace(false)
		if workspace == nil {
			return a, nil
		}
		workspace.syncLists()
		workspace.setFocus(chatFocusProcesses)
		fallbackKind := ""
		fallbackID := ""
		for _, item := range workspace.procList.Items() {
			process, ok := item.(processListItem)
			if !ok || strings.TrimSpace(process.id) == "" {
				continue
			}
			if fallbackID == "" {
				fallbackKind = process.kind
				fallbackID = process.id
			}
			if processRowActionForItem(process) != processRowActionStop {
				continue
			}
			workspace.selectProcess(process.kind, process.id)
			return a, nil
		}
		if fallbackID != "" {
			workspace.selectProcess(fallbackKind, fallbackID)
		}
		return a, nil
	case showStartupExplorerMsg:
		if _, err := a.ensureGraphExplorerSession(); err != nil {
			return a, openModalCmd(newErrorModal("Unable to start graph explorer", []string{err.Error()}, "startup-graph-explorer"))
		}
		workspace := a.activateWorkspace(false)
		if workspace == nil {
			return a, nil
		}
		workspace.syncLists()
		workspace.activateConversation()
		workspace.setFocus(chatFocusExplorerList)
		workspace.ensureViewport()
		return a, nil
	case createWorkspaceChatMsg:
		if msg.Custom {
			return a, pushScreenCmd(newChatSetup(a.service, a.store, msg.Kind, a.getStarted))
		}
		if err := a.createDefaultChat(msg.Kind); err != nil {
			title := "Unable to start chat"
			switch msg.Kind {
			case chatKindGraph:
				title = "Unable to start graph chat"
			case chatKindGraphExplorer:
				title = "Unable to start graph explorer"
			}
			return a, openModalCmd(newErrorModal(title, []string{err.Error()}, "workspace-chat-create"))
		}
		return a, showWorkspaceCmd(false)
	case selectWorkspaceProcessMsg:
		workspace := a.activateWorkspace(true)
		if workspace != nil {
			workspace.syncLists()
			workspace.selectProcess(msg.Kind, msg.ID)
		}
		return a, nil
	}
	if cmd, handled := a.routeBackgroundChatMessage(msg); handled {
		return a, cmd
	}

	if key, ok := msg.(tea.KeyMsg); ok && matchesQuitKey(key) {
		// Allow Ctrl+C to force-quit even when a modal is visible.
		if a.modal == nil {
			a.modal = newConfirmModal(
				"Exit Hylla?",
				[]string{"Any running MCP servers will be stopped."},
				"Exit",
				"Cancel",
				modalIDQuit,
			)
			return a, nil
		}
		a.modal = nil
		a.stopAllMCP()
		a.quitting = true
		return a, tea.Quit
	}

	if a.modal != nil {
		if _, ok := msg.(tea.KeyMsg); ok {
			var cmd tea.Cmd
			a.modal, cmd = a.modal.Update(msg)
			return a, cmd
		}
	}

	if key, ok := msg.(tea.KeyMsg); ok {
		if matchesHomeKey(key) {
			a.modal = newHomeMenuModal(false)
			return a, nil
		}
		if matchesHelpKey(key) && canOpenShortcutModal(a.screen) {
			a.modal = newShortcutModal(a.screen)
			return a, nil
		}
		if matchesBackKey(key) {
			if handler, ok := a.screen.(backKeyHandler); ok && handler != nil {
				if cmd, handled := handler.HandleBack(); handled {
					return a, cmd
				}
			}
			a.popScreen()
			return a, nil
		}
	}

	if a.screen == nil {
		return a, nil
	}
	nextScreen, cmd := a.screen.Update(msg)
	if nextScreen != nil {
		if shouldInvalidateScreenSize(a.screen, nextScreen) {
			a.invalidateScreenSize()
		}
		a.screen = nextScreen
		a.applyScreenSize()
	}
	return a, cmd
}

// View renders the current UI.
func (a *App) View() string {
	if a == nil || a.screen == nil {
		return ""
	}
	view := trimTrailingWhitespaceLines(a.screen.View())
	help := a.screen.Help()
	helpLines := helpHeight(help)
	if header := renderAppHeader(a.width, a.height, helpLines); header != "" {
		view = header + "\n\n" + view
	}
	if help != "" {
		view = view + "\n\n" + help
	}
	view = applyOuterInset(view, a.width, a.height)
	if a.modal != nil {
		view = overlay(view, a.modal.View(), a.width, a.height)
	}
	return view
}

// pushScreen pushes one screen onto app navigation history.
func (a *App) pushScreen(next screen) {
	if a.screen != nil {
		a.history = append(a.history, a.screen)
	}
	a.screen = next
	a.rememberChatScreen(next)
	a.invalidateScreenSize()
	a.applyScreenSize()
}

// popScreen returns to the previous screen when history is available.
func (a *App) popScreen() {
	if len(a.history) == 0 {
		return
	}
	last := a.history[len(a.history)-1]
	a.history = a.history[:len(a.history)-1]
	a.screen = last
	a.rememberChatScreen(last)
	a.invalidateScreenSize()
	a.applyScreenSize()
}

// rememberChatScreen persists the latest chat screen for background message routing.
func (a *App) rememberChatScreen(target screen) {
	if a == nil {
		return
	}
	chat, ok := target.(*chatScreen)
	if !ok || chat == nil {
		return
	}
	a.chatScreen = chat
}

// chatScreenFromScreen returns the active workspace model when available.
func (a *App) chatScreenFromScreen() (*chatScreen, bool) {
	if a == nil {
		return nil, false
	}
	chat, ok := a.screen.(*chatScreen)
	if ok && chat != nil {
		return chat, true
	}
	if a.chatScreen != nil {
		return a.chatScreen, true
	}
	return nil, false
}

// activateWorkspace ensures the unified workspace is the visible screen.
func (a *App) activateWorkspace(clearHistory bool) *chatScreen {
	if a == nil {
		return nil
	}
	if clearHistory {
		a.history = nil
	}
	if workspace, ok := a.screen.(*chatScreen); ok && workspace != nil {
		workspace.syncLists()
		workspace.syncComposerForActiveSession()
		workspace.ensureViewport()
		return workspace
	}
	if a.chatScreen != nil {
		a.screen = a.chatScreen
		a.invalidateScreenSize()
		a.applyScreenSize()
		a.chatScreen.syncLists()
		a.chatScreen.syncComposerForActiveSession()
		a.chatScreen.ensureViewport()
		return a.chatScreen
	}
	screen := newChatScreen(a.service, a.store)
	workspace, ok := screen.(*chatScreen)
	if !ok || workspace == nil {
		return nil
	}
	a.screen = workspace
	a.rememberChatScreen(workspace)
	a.invalidateScreenSize()
	a.applyScreenSize()
	workspace.syncLists()
	workspace.syncComposerForActiveSession()
	workspace.ensureViewport()
	return workspace
}

// routeBackgroundChatMessage dispatches chat worker messages even when chat is not visible.
func (a *App) routeBackgroundChatMessage(msg tea.Msg) (tea.Cmd, bool) {
	if a == nil || a.chatScreen == nil {
		return nil, false
	}
	switch msg.(type) {
	case chatResponseMsg, explorerResponseMsg, chatWorkerEventMsg, chatWorkerClosedMsg, chatStreamTickMsg:
		_, cmd := a.chatScreen.Update(msg)
		return cmd, true
	case logTickMsg:
		// Keep process-log polling alive while users inspect non-workspace screens.
		_, cmd := a.chatScreen.Update(msg)
		return cmd, true
	case spinner.TickMsg:
		// Keep spinner animation alive for pending chats while users inspect other screens.
		if !a.chatScreen.hasPendingSession() {
			return nil, false
		}
		_, cmd := a.chatScreen.Update(msg)
		return cmd, true
	default:
		return nil, false
	}
}

// applyScreenSize keeps room for the footer help line so pane borders stay visible.
func (a *App) applyScreenSize() {
	if a == nil || a.screen == nil {
		return
	}
	contentWidth, contentHeight := appContentSize(a.width, a.height)
	helpLines := helpHeight(a.screen.Help())
	availableHeight := contentHeight - helpLines - appHeaderReservedRows(a.width, a.height, helpLines)
	if availableHeight < 1 {
		availableHeight = 1
	}
	if a.sizedWidth == contentWidth && a.sizedHeight == contentHeight && a.appliedHeight == availableHeight {
		return
	}
	a.screen.SetSize(contentWidth, availableHeight)
	a.sizedWidth = contentWidth
	a.sizedHeight = contentHeight
	a.appliedHeight = availableHeight
}

// helpHeight returns the vertical rows consumed by rendered footer help.
func helpHeight(helpText string) int {
	helpText = strings.TrimSpace(helpText)
	if helpText == "" {
		return 0
	}
	// App.View inserts one spacer row before the help text.
	return strings.Count(helpText, "\n") + 2
}

// appOuterInsetSize returns the symmetric terminal gutter for rendered screens.
func appOuterInsetSize(width int, height int) int {
	if width <= appOuterInset*2 || height <= appOuterInset*2 {
		return 0
	}
	return appOuterInset
}

// appContentSize maps terminal size to inner renderable screen dimensions.
func appContentSize(width int, height int) (int, int) {
	inset := appOuterInsetSize(width, height)
	innerWidth := width - inset*2
	innerHeight := height - inset*2
	if innerWidth < 1 {
		innerWidth = 1
	}
	if innerHeight < 1 {
		innerHeight = 1
	}
	return innerWidth, innerHeight
}

// applyOuterInset renders one symmetric outer gutter around the app content.
func applyOuterInset(view string, width int, height int) string {
	inset := appOuterInsetSize(width, height)
	if inset <= 0 {
		return view
	}
	return lipgloss.NewStyle().Padding(inset, inset).Render(view)
}

// handleModalResult routes modal outcomes to app-level or screen-level handlers.
func (a *App) handleModalResult(msg modalResultMsg) (tea.Model, tea.Cmd) {
	if !msg.KeepOpen {
		a.modal = nil
	}
	switch msg.ID {
	case modalIDQuit:
		if msg.Confirmed {
			a.stopAllMCP()
			a.quitting = true
			return a, tea.Quit
		}
		return a, nil
	case modalIDHomeMenu:
		return a.handleHomeMenuChoice(msg)
	case modalIDStartupPrereq:
		return a.handleStartupPrereqChoice(msg)
	case modalIDConfirmAutoPort:
		return a.handleAutoPortConfirmation(msg)
	}
	if a.screen == nil {
		return a, nil
	}
	nextScreen, cmd := a.screen.Update(msg)
	if nextScreen != nil {
		if shouldInvalidateScreenSize(a.screen, nextScreen) {
			a.invalidateScreenSize()
		}
		a.screen = nextScreen
		a.applyScreenSize()
	}
	return a, cmd
}

// shouldInvalidateScreenSize reports whether one screen transition needs a full size invalidation.
func shouldInvalidateScreenSize(current screen, next screen) bool {
	if !sameScreenInstance(current, next) {
		return true
	}
	_, keepChatHot := next.(*chatScreen)
	return !keepChatHot
}

// sameScreenInstance reports whether two screen interfaces point at the same concrete instance.
func sameScreenInstance(left screen, right screen) bool {
	if left == nil || right == nil {
		return left == right
	}
	leftValue := reflect.ValueOf(left)
	rightValue := reflect.ValueOf(right)
	if !leftValue.IsValid() || !rightValue.IsValid() {
		return !leftValue.IsValid() && !rightValue.IsValid()
	}
	if leftValue.Type() != rightValue.Type() {
		return false
	}
	if leftValue.Kind() == reflect.Pointer && rightValue.Kind() == reflect.Pointer {
		return leftValue.Pointer() == rightValue.Pointer()
	}
	if leftValue.Type().Comparable() {
		return left == right
	}
	return false
}

// handleHomeMenuChoice executes one home-modal action.
func (a *App) handleHomeMenuChoice(msg modalResultMsg) (tea.Model, tea.Cmd) {
	if !msg.Confirmed {
		return a, nil
	}
	switch strings.TrimSpace(msg.Choice) {
	case homeChoiceNewGraphExplorer:
		if err := a.openGraphExplorer(); err != nil {
			return a, openModalCmd(newErrorModal("Unable to start graph explorer", []string{err.Error()}, "home-graph-explorer"))
		}
		return a, a.ensureWorkspaceVisibleCmd()
	case homeChoiceNewGraphDefault:
		if err := a.createDefaultChat(chatKindGraph); err != nil {
			return a, openModalCmd(newErrorModal("Unable to start graph chat", []string{err.Error()}, "home-graph-default"))
		}
		return a, a.ensureWorkspaceVisibleCmd()
	case homeChoiceNewGraphCustom:
		return a, pushScreenCmd(newChatSetup(a.service, a.store, chatKindGraph, a.getStarted))
	case homeChoiceNewGettingStarted:
		if err := a.createDefaultChat(chatKindGettingStarted); err != nil {
			return a, openModalCmd(newErrorModal("Unable to start chat", []string{err.Error()}, "home-guide-default"))
		}
		return a, a.ensureWorkspaceVisibleCmd()
	case homeChoiceStartBothDefault:
		return a, a.startDefaultMCPWithAutoPort(true)
	case homeChoiceStartDgraphDefault:
		return a, a.startDefaultDgraphCmd()
	case homeChoiceStartMCPDefault:
		return a, a.startDefaultMCPWithAutoPort(false)
	case homeChoiceOpenInspect:
		return a, pushScreenCmd(newInspectScreen(a.service))
	case homeChoiceOpenUpdate:
		return a, pushScreenCmd(newUpdateScreen(a.service))
	case homeChoiceOpenRepoDelete:
		return a, pushScreenCmd(newRepoDeleteScreen(a.service))
	case homeChoiceOpenMCP:
		return a, openWorkspaceManageCmd("processes")
	case homeChoiceOpenDgraph:
		return a, pushScreenCmd(newDgraphScreen(a.service))
	case homeChoiceOpenStatus:
		return a, showWorkspaceStatusCmd()
	case homeChoiceOpenLLM:
		return a, pushScreenCmd(newLLMConfigScreen(a.service))
	case homeChoiceOpenEnv:
		return a, pushScreenCmd(newEnvEntryScreen(a.service))
	case homeChoiceOpenReadme:
		return a, pushScreenCmd(newReadmeScreen(a.service))
	case homeChoiceDisableStartup:
		disabled := false
		if err := a.service.SaveTUISettings(a.ctx, TUISettingsPatch{ShowHomeOnStartup: &disabled}); err != nil {
			return a, openModalCmd(newErrorModal("Unable to save setting", []string{err.Error()}, "home-disable-save"))
		}
		return a, openModalCmd(newErrorModal("Startup updated", []string{"Home modal will no longer open automatically."}, "home-disable-done"))
	case homeChoiceQuit:
		return a, openModalCmd(newConfirmModal(
			"Exit Hylla?",
			[]string{"Any running MCP servers will be stopped."},
			"Exit",
			"Cancel",
			modalIDQuit,
		))
	default:
		return a, nil
	}
}

// handleStartupPrereqChoice executes one launch prereq action.
func (a *App) handleStartupPrereqChoice(msg modalResultMsg) (tea.Model, tea.Cmd) {
	if !msg.Confirmed {
		if a.startupShowHome {
			a.modal = newHomeMenuModal(false)
		}
		return a, nil
	}
	switch strings.TrimSpace(msg.Choice) {
	case prereqChoiceStartBothDefault:
		return a, a.startDefaultMCPWithAutoPort(true)
	case prereqChoiceStartDgraphDefault:
		return a, a.startDefaultDgraphCmd()
	case prereqChoiceStartMCPDefault:
		return a, a.startDefaultMCPWithAutoPort(false)
	case prereqChoiceDisableStartup:
		disabled := false
		if err := a.service.SaveTUISettings(a.ctx, TUISettingsPatch{ShowPrereqSetupOnStartup: &disabled}); err != nil {
			return a, openModalCmd(newErrorModal("Unable to save setting", []string{err.Error()}, "prereq-disable-save"))
		}
		return a, openModalCmd(newErrorModal("Startup updated", []string{"Prereq setup modal will no longer open automatically."}, "prereq-disable-done"))
	case prereqChoiceSkip:
		if a.startupShowHome {
			a.modal = newHomeMenuModal(false)
		}
		return a, nil
	default:
		return a, nil
	}
}

// handleAutoPortConfirmation continues deferred startup after auto-port confirmation.
func (a *App) handleAutoPortConfirmation(msg modalResultMsg) (tea.Model, tea.Cmd) {
	pending := a.pendingAutoPort
	a.pendingAutoPort = nil
	if !msg.Confirmed || pending == nil {
		return a, nil
	}
	return a, a.startDefaultMCPWithListen(pending.IncludeDgraph, pending.ListenAddr)
}

// startDefaultDgraphCmd starts one Dgraph container using service defaults.
func (a *App) startDefaultDgraphCmd() tea.Cmd {
	if a == nil || a.service == nil {
		return openModalCmd(newErrorModal("Unable to start Dgraph", []string{"TUI service is unavailable."}, "dgraph-default-service"))
	}
	defaults := a.service.DgraphDefaults()
	work := func() (tea.Cmd, error) {
		if err := a.service.StartDgraph(a.ctx, defaults); err != nil {
			return nil, err
		}
		return nil, nil
	}
	return pushScreenCmd(newWorkScreen("Starting Dgraph", "Launching default container...", work))
}

// startDefaultMCPWithAutoPort resolves a safe listen address and starts defaults.
func (a *App) startDefaultMCPWithAutoPort(includeDgraph bool) tea.Cmd {
	if a == nil || a.service == nil {
		return openModalCmd(newErrorModal("Unable to start MCP", []string{"TUI service is unavailable."}, "mcp-default-service"))
	}
	listenAddr := defaultMCPListenAddr()
	resolved, changed, err := a.resolveDefaultMCPListenAddr(listenAddr)
	if err != nil {
		return openModalCmd(newErrorModal("Unable to resolve MCP listen address", []string{err.Error()}, "mcp-default-listen"))
	}
	if changed && a.service.Config().TUI.AutoPortConfirmation() {
		a.pendingAutoPort = &pendingAutoPortStart{
			IncludeDgraph: includeDgraph,
			ListenAddr:    resolved,
		}
		return openModalCmd(newConfirmModal(
			"Default port is in use",
			[]string{
				fmt.Sprintf("Requested MCP listen address %s is busy.", listenAddr),
				fmt.Sprintf("Use auto-selected address %s instead?", resolved),
			},
			"Use suggested port",
			"Cancel",
			modalIDConfirmAutoPort,
		))
	}
	return a.startDefaultMCPWithListen(includeDgraph, resolved)
}

// startDefaultMCPWithListen starts MCP defaults, optionally starting Dgraph first.
func (a *App) startDefaultMCPWithListen(includeDgraph bool, listenAddr string) tea.Cmd {
	title := "Starting MCP"
	message := "Launching default MCP server..."
	if includeDgraph {
		title = "Starting Dgraph + MCP"
		message = "Launching default runtime services..."
	}
	work := func() (tea.Cmd, error) {
		if includeDgraph {
			if err := a.service.StartDgraph(a.ctx, a.service.DgraphDefaults()); err != nil {
				return nil, err
			}
		}
		graphRefs, err := a.defaultMCPGraphRefs()
		if err != nil {
			return nil, err
		}
		instance, err := a.service.StartMCP(a.ctx, MCPOptions{
			ListenAddr: strings.TrimSpace(listenAddr),
			Endpoint:   "/mcp",
			GraphRefs:  graphRefs,
		})
		if err != nil {
			return nil, err
		}
		if instance == nil || strings.TrimSpace(instance.ID) == "" {
			return nil, fmt.Errorf("mcp startup returned no running instance")
		}
		return a.returnToStartupExplorerCmd(), nil
	}
	return pushScreenCmd(newWorkScreen(title, message, work))
}

// returnToStartupExplorerCmd restores the startup workspace with the singleton explorer active.
func (a *App) returnToStartupExplorerCmd() tea.Cmd {
	return tea.Batch(
		popScreenCmd(),
		showStartupExplorerCmd(),
	)
}

// createDefaultChat creates one chat session from current defaults without setup prompts.
func (a *App) createDefaultChat(kind chatKind) error {
	if a == nil || a.store == nil || a.service == nil {
		return fmt.Errorf("chat service is unavailable")
	}
	if kind == chatKindGraphExplorer {
		if _, err := a.ensureGraphExplorerSession(); err != nil {
			return err
		}
		if workspace, ok := a.chatScreenFromScreen(); ok {
			workspace.syncLists()
			workspace.ensureViewport()
			workspace.activateConversation()
			workspace.setFocus(chatFocusExplorerList)
		}
		return nil
	}
	provider, model := defaultChatProviderModel(a.service.Config())
	if provider == "" || model == "" {
		return fmt.Errorf("chat defaults are not configured")
	}
	session := &chatSession{
		Provider: provider,
		Model:    model,
		Kind:     kind,
		Guide:    a.getStarted,
		Viewport: viewportOrDefault(),
	}
	if kind == chatKindGraph {
		instance, err := chooseDefaultMCPInstance(a.service.Config(), a.service.MCPInstances())
		if err != nil {
			return err
		}
		session.MCPServers = []string{instance.ID}
		session.GraphRefs = append([]string{}, instance.GraphRefs...)
		if len(session.GraphRefs) == 0 && strings.TrimSpace(a.service.Config().MCP.DefaultGraph) != "" {
			session.GraphRefs = []string{strings.TrimSpace(a.service.Config().MCP.DefaultGraph)}
		}
		session.Title = fmt.Sprintf("Graph chat (%s)", strings.TrimSpace(instance.ID))
	} else {
		session.Title = "Getting started"
	}
	a.store.nextID++
	session.ID = fmt.Sprintf("chat-%02d", a.store.nextID)
	a.store.add(session)
	if workspace, ok := a.chatScreenFromScreen(); ok {
		workspace.syncLists()
		workspace.ensureViewport()
		workspace.activateConversation()
		workspace.setFocus(chatFocusInput)
	}
	return nil
}

// ensureStartupExplorerSession preloads the singleton graph explorer when startup prerequisites are satisfied.
func (a *App) ensureStartupExplorerSession() {
	if a == nil {
		return
	}
	if _, err := a.ensureGraphExplorerSession(); err != nil {
		return
	}
	workspace, ok := a.chatScreenFromScreen()
	if !ok || workspace == nil {
		return
	}
	workspace.activateConversation()
	workspace.setFocus(chatFocusExplorerList)
	workspace.syncLists()
	workspace.ensureViewport()
}

// ensureGraphExplorerSession creates or reuses the singleton graph explorer session.
func (a *App) ensureGraphExplorerSession() (*chatSession, error) {
	if a == nil || a.store == nil || a.service == nil {
		return nil, fmt.Errorf("graph explorer service is unavailable")
	}
	if existing := a.store.sessionByKind(chatKindGraphExplorer); existing != nil {
		a.store.setActiveByID(existing.ID)
		return existing, nil
	}
	session, err := a.newGraphExplorerSession()
	if err != nil {
		return nil, err
	}
	session.ID = graphExplorerSessionID
	a.store.add(session)
	if workspace, ok := a.chatScreenFromScreen(); ok {
		workspace.syncLists()
		workspace.ensureViewport()
	}
	return session, nil
}

// newGraphExplorerSession builds one explorer session from the current graph registry and artifact inventory.
func (a *App) newGraphExplorerSession() (*chatSession, error) {
	if a == nil || a.service == nil {
		return nil, fmt.Errorf("graph explorer service is unavailable")
	}
	options, err := a.service.GraphList(a.ctx)
	if err != nil {
		return nil, err
	}
	options = dedupeGraphOptions(options)
	graphRefs := make([]string, 0, len(options))
	for _, option := range options {
		name := strings.TrimSpace(option.Name)
		if name == "" {
			continue
		}
		graphRefs = append(graphRefs, name)
	}
	if len(graphRefs) == 0 {
		return nil, fmt.Errorf("no graph refs available; start Dgraph first")
	}
	defaultGraph := strings.TrimSpace(a.service.Config().MCP.DefaultGraph)
	if defaultGraph != "" {
		found := false
		for _, graphRef := range graphRefs {
			if graphRef == defaultGraph {
				found = true
				break
			}
		}
		if !found {
			defaultGraph = ""
		}
	}
	if defaultGraph == "" {
		defaultGraph = graphRefs[0]
	}
	explorer := newGraphExplorerState(graphRefs, defaultGraph)
	artifacts, err := a.service.ArtifactList(a.ctx, ArtifactListRequest{
		GraphRefs: explorer.graphScopeRefs(),
		Limit:     50,
	})
	if err != nil {
		return nil, err
	}
	explorer.setArtifacts(artifacts)
	session := &chatSession{
		Title:    "Explorer",
		Kind:     chatKindGraphExplorer,
		Explorer: explorer,
		Viewport: viewportOrDefault(),
	}
	return session, nil
}

// openGraphExplorer opens the singleton graph explorer and focuses its list pane.
func (a *App) openGraphExplorer() error {
	if _, err := a.ensureGraphExplorerSession(); err != nil {
		return err
	}
	workspace, ok := a.chatScreenFromScreen()
	if !ok || workspace == nil {
		return nil
	}
	workspace.activateConversation()
	workspace.setFocus(chatFocusExplorerList)
	workspace.syncLists()
	workspace.ensureViewport()
	return nil
}

// ensureWorkspaceVisibleCmd returns to workspace when another screen is active.
func (a *App) ensureWorkspaceVisibleCmd() tea.Cmd {
	if _, ok := a.screen.(*chatScreen); ok {
		return nil
	}
	return showWorkspaceCmd(false)
}

// defaultMCPGraphRefs resolves the preferred default graph selection for MCP startup.
func (a *App) defaultMCPGraphRefs() ([]string, error) {
	if a == nil || a.service == nil {
		return nil, fmt.Errorf("tui service is unavailable")
	}
	options, err := a.service.MCPGraphOptions(a.ctx)
	if err != nil {
		return nil, err
	}
	if len(options) == 0 {
		return nil, fmt.Errorf("no running Dgraph graphs detected; start Dgraph first")
	}
	values := map[string]struct{}{}
	names := make([]string, 0, len(options))
	for _, option := range options {
		name := strings.TrimSpace(option.Name)
		if name == "" {
			continue
		}
		if _, ok := values[name]; ok {
			continue
		}
		values[name] = struct{}{}
		names = append(names, name)
	}
	if len(names) == 0 {
		return nil, fmt.Errorf("no selectable graph refs were returned")
	}
	sort.Strings(names)
	preferred := strings.TrimSpace(a.service.Config().MCP.DefaultGraph)
	if preferred != "" {
		if _, ok := values[preferred]; ok {
			return []string{preferred}, nil
		}
	}
	return []string{names[0]}, nil
}

// resolveDefaultMCPListenAddr proposes a free listen address for MCP defaults.
func (a *App) resolveDefaultMCPListenAddr(listenAddr string) (string, bool, error) {
	listenAddr = strings.TrimSpace(listenAddr)
	if listenAddr == "" {
		listenAddr = defaultMCPListenAddr()
	}
	host, port, err := parseListenAddressPort(listenAddr)
	if err != nil {
		return "", false, err
	}
	for attempt := 0; attempt < 40; attempt++ {
		candidatePort := port + attempt
		candidate := ":" + strconv.Itoa(candidatePort)
		if host != "" && host != "0.0.0.0" {
			candidate = net.JoinHostPort(host, strconv.Itoa(candidatePort))
		}
		if isKnownRunningMCPOnListen(a.service.MCPInstances(), candidate) {
			continue
		}
		if isListenAddrFree(host, candidatePort) {
			return candidate, candidatePort != port, nil
		}
	}
	return "", false, fmt.Errorf("unable to find a free MCP listen port near %d", port)
}

// stopAllMCP stops all currently running MCP instances known to the TUI session.
func (a *App) stopAllMCP() {
	if a == nil || a.service == nil {
		return
	}
	for _, instance := range a.service.MCPInstances() {
		if strings.TrimSpace(instance.ID) == "" {
			continue
		}
		_ = a.service.StopMCP(a.ctx, instance.ID)
	}
}

// newHomeMenuModal builds the global home/command modal.
func newHomeMenuModal(showStartupToggle bool) *modal {
	options := []modalOption{
		{Label: "Open graph explorer", Value: homeChoiceNewGraphExplorer},
		{Label: "New graph chat (defaults)", Value: homeChoiceNewGraphDefault},
		{Label: "New graph chat (custom)", Value: homeChoiceNewGraphCustom},
		{Label: "New getting started chat", Value: homeChoiceNewGettingStarted},
		{Label: "Start Dgraph + MCP (defaults)", Value: homeChoiceStartBothDefault},
		{Label: "Start Dgraph (defaults)", Value: homeChoiceStartDgraphDefault},
		{Label: "Start MCP (defaults)", Value: homeChoiceStartMCPDefault},
		{Label: "Ingest a source (inspect)", Value: homeChoiceOpenInspect},
		{Label: "Update ingested artifact data", Value: homeChoiceOpenUpdate},
		{Label: "Remove ingested artifact data", Value: homeChoiceOpenRepoDelete},
		{Label: "Manage processes (workspace)", Value: homeChoiceOpenMCP},
		{Label: "Start Dgraph (custom)", Value: homeChoiceOpenDgraph},
		{Label: "View running instances (workspace)", Value: homeChoiceOpenStatus},
		{Label: "Print LLM config", Value: homeChoiceOpenLLM},
		{Label: "Manage API keys", Value: homeChoiceOpenEnv},
		{Label: "View README", Value: homeChoiceOpenReadme},
	}
	if showStartupToggle {
		options = append(options, modalOption{Label: "Don't show this on startup", Value: homeChoiceDisableStartup})
	}
	options = append(options, modalOption{Label: "Exit", Value: homeChoiceQuit})
	body := []string{}
	body = append(body, strings.Split(strings.TrimRight(hyllaASCIIBanner(), "\n"), "\n")...)
	body = append(body, "Global navigation and quick actions.", "Press enter to choose an action.")
	return newMenuModal(
		"Home",
		body,
		options,
		modalIDHomeMenu,
	)
}

// newStartupPrereqModal builds the launch-time setup prompt.
func newStartupPrereqModal(state startupPrereqState) *modal {
	body := []string{"Runtime setup assistant"}
	if !state.HasDgraph {
		body = append(body, "- Dgraph: not running")
	} else {
		body = append(body, "- Dgraph: running")
	}
	if !state.HasMCP {
		body = append(body, "- MCP: not running")
	} else {
		body = append(body, "- MCP: running")
	}
	body = append(body, "", "Choose a quick setup path or skip for now.")
	return newMenuModal(
		"Startup setup",
		body,
		[]modalOption{
			{Label: "Start Dgraph + MCP (defaults)", Value: prereqChoiceStartBothDefault},
			{Label: "Start Dgraph (defaults)", Value: prereqChoiceStartDgraphDefault},
			{Label: "Start MCP (defaults)", Value: prereqChoiceStartMCPDefault},
			{Label: "Skip for now", Value: prereqChoiceSkip},
			{Label: "Don't show this again", Value: prereqChoiceDisableStartup},
		},
		modalIDStartupPrereq,
	)
}

// startupPreferenceHome resolves launch-time home modal preference from config.
func startupPreferenceHome(service Service) bool {
	if service == nil {
		return true
	}
	return service.Config().TUI.HomeOnStartup()
}

// startupPreferencePrereq resolves launch-time prereq prompt preference from config.
func startupPreferencePrereq(service Service) bool {
	if service == nil {
		return true
	}
	return service.Config().TUI.PrereqSetupOnStartup()
}

// detectStartupPrereqs probes launch-time runtime dependencies for quick setup prompts.
func detectStartupPrereqs(ctx context.Context, service Service) startupPrereqState {
	state := startupPrereqState{}
	if service == nil {
		return state
	}
	graphs, err := service.DgraphGraphOptions(ctx)
	if err == nil && len(graphs) > 0 {
		state.HasDgraph = true
	}
	state.HasMCP = len(service.MCPInstances()) > 0
	return state
}

// defaultChatProviderModel resolves default chat provider/model from config fallback order.
func defaultChatProviderModel(config core.Config) (string, string) {
	provider := strings.TrimSpace(config.Chat.ProviderRef)
	if provider == "" {
		provider = strings.TrimSpace(config.Enrichment.ProviderRef)
	}
	model := strings.TrimSpace(config.Chat.Model)
	if model == "" {
		model = strings.TrimSpace(config.Enrichment.Model)
	}
	return provider, model
}

// chooseDefaultMCPInstance picks the preferred running MCP server for default graph chat.
func chooseDefaultMCPInstance(config core.Config, instances []MCPInstance) (MCPInstance, error) {
	if len(instances) == 0 {
		return MCPInstance{}, fmt.Errorf("no running MCP server found; start one first")
	}
	sort.Slice(instances, func(i, j int) bool {
		return strings.TrimSpace(instances[i].ID) < strings.TrimSpace(instances[j].ID)
	})
	defaultGraph := strings.TrimSpace(config.MCP.DefaultGraph)
	for _, instance := range instances {
		for _, graphRef := range instance.GraphRefs {
			if strings.TrimSpace(graphRef) == strings.TrimSpace(defaultGraph) && defaultGraph != "" {
				return instance, nil
			}
		}
	}
	return instances[0], nil
}

// parseListenAddressPort extracts host/port from listen address inputs like :7389 or 127.0.0.1:7389.
func parseListenAddressPort(listenAddr string) (string, int, error) {
	listenAddr = strings.TrimSpace(listenAddr)
	if listenAddr == "" {
		return "", 0, fmt.Errorf("listen address is required")
	}
	if strings.HasPrefix(listenAddr, ":") {
		port, err := strconv.Atoi(strings.TrimPrefix(listenAddr, ":"))
		if err != nil || port <= 0 {
			return "", 0, fmt.Errorf("invalid listen port %q", listenAddr)
		}
		return "127.0.0.1", port, nil
	}
	host, portString, err := net.SplitHostPort(listenAddr)
	if err != nil {
		return "", 0, fmt.Errorf("invalid listen address %q", listenAddr)
	}
	port, err := strconv.Atoi(portString)
	if err != nil || port <= 0 {
		return "", 0, fmt.Errorf("invalid listen port %q", listenAddr)
	}
	if strings.TrimSpace(host) == "" || host == "0.0.0.0" {
		host = "127.0.0.1"
	}
	return host, port, nil
}

// isListenAddrFree reports whether one host/port pair can be bound immediately.
func isListenAddrFree(host string, port int) bool {
	if port <= 0 {
		return false
	}
	listener, err := net.Listen("tcp", net.JoinHostPort(host, strconv.Itoa(port)))
	if err != nil {
		return false
	}
	_ = listener.Close()
	return true
}

// isKnownRunningMCPOnListen reports whether a candidate listen address matches a running MCP instance.
func isKnownRunningMCPOnListen(instances []MCPInstance, listenAddr string) bool {
	targetHost, targetPort, err := parseListenAddressPort(listenAddr)
	if err != nil {
		return false
	}
	for _, instance := range instances {
		host, port, parseErr := parseListenAddressPort(instance.ListenAddr)
		if parseErr != nil {
			continue
		}
		if host == targetHost && port == targetPort {
			return true
		}
	}
	return false
}

// viewportOrDefault allocates a zeroed viewport model for newly created sessions.
func viewportOrDefault() viewport.Model {
	return viewport.New(0, 0)
}
