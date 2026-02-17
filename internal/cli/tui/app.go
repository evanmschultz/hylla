// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"strings"

	"github.com/charmbracelet/bubbles/spinner"
	tea "github.com/charmbracelet/bubbletea"
)

// App is the root Bubble Tea model for the Hylla TUI.
type App struct {
	service    Service
	ctx        context.Context
	screen     screen
	history    []screen
	modal      *modal
	width      int
	height     int
	quitting   bool
	firstRun   bool
	sentinel   string
	getStarted string
	store      *chatStore
	// chatScreen mirrors the most-recently opened chat screen so background
	// chat worker messages can still be consumed while another screen is active.
	chatScreen *chatScreen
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
	sentinel, firstRun := resolveFirstRunSentinel(service)
	app := &App{
		service:    service,
		ctx:        ctx,
		screen:     newMainMenu(service, store, getStarted),
		firstRun:   firstRun,
		sentinel:   sentinel,
		getStarted: getStarted,
		store:      store,
	}
	if app.firstRun {
		app.modal = newConfirmModal(
			"First time in Hylla?",
			[]string{
				"Do you want to chat about getting started with Hylla?",
			},
			"Yes, start chat",
			"No, skip for now",
			"first-run",
		)
	}
	return app, nil
}

// Run executes the Bubble Tea program.
func (a *App) Run() error {
	// Mouse reporting is intentionally disabled to avoid leaking terminal mouse
	// escape mode when interactive runs are interrupted.
	program := tea.NewProgram(a, tea.WithAltScreen())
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
				"quit",
			)
			return a, nil
		}
		a.modal = nil
		a.stopAllMCP()
		a.quitting = true
		return a, tea.Quit
	}

	if a.modal != nil {
		var cmd tea.Cmd
		a.modal, cmd = a.modal.Update(msg)
		return a, cmd
	}

	if key, ok := msg.(tea.KeyMsg); ok {
		if matchesHelpKey(key) && canOpenShortcutModal(a.screen) {
			a.modal = newShortcutModal(a.screen)
			return a, nil
		}
		if matchesBackKey(key) {
			a.popScreen()
			return a, nil
		}
	}

	if a.screen == nil {
		return a, nil
	}
	nextScreen, cmd := a.screen.Update(msg)
	if nextScreen != nil {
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
	if help != "" {
		view = view + "\n\n" + help
	}
	if a.modal != nil {
		view = overlay(view, a.modal.View(), a.width, a.height)
	}
	return view
}

func (a *App) pushScreen(next screen) {
	if a.screen != nil {
		a.history = append(a.history, a.screen)
	}
	a.screen = next
	a.rememberChatScreen(next)
	a.applyScreenSize()
}

func (a *App) popScreen() {
	if len(a.history) == 0 {
		return
	}
	last := a.history[len(a.history)-1]
	a.history = a.history[:len(a.history)-1]
	a.screen = last
	a.rememberChatScreen(last)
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

// routeBackgroundChatMessage dispatches chat worker messages even when chat is not visible.
func (a *App) routeBackgroundChatMessage(msg tea.Msg) (tea.Cmd, bool) {
	if a == nil || a.chatScreen == nil {
		return nil, false
	}
	switch msg.(type) {
	case chatResponseMsg, chatWorkerEventMsg, chatWorkerClosedMsg, chatStreamTickMsg:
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
	a.screen.SetSize(a.width, a.height)
	helpLines := helpHeight(a.screen.Help())
	availableHeight := a.height - helpLines
	if availableHeight < 1 {
		availableHeight = 1
	}
	if availableHeight == a.height {
		return
	}
	a.screen.SetSize(a.width, availableHeight)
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

func (a *App) handleModalResult(msg modalResultMsg) (tea.Model, tea.Cmd) {
	if msg.ID == "first-run" {
		a.modal = nil
		a.markFirstRunSeen()
		if msg.Confirmed {
			return a, pushScreenCmd(newChatSetup(a.service, a.store, chatKindGettingStarted, a.getStarted))
		}
		return a, nil
	}
	if msg.ID == "quit" {
		a.modal = nil
		if msg.Confirmed {
			a.stopAllMCP()
			a.quitting = true
			return a, tea.Quit
		}
		return a, nil
	}
	if msg.ID == "close-chat" {
		a.modal = nil
		if msg.Confirmed {
			if screen, ok := a.screen.(*chatScreen); ok {
				screen.closeActive()
				return a, nil
			}
		}
		return a, nil
	}
	a.modal = nil
	return a, nil
}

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

func (a *App) markFirstRunSeen() {
	if strings.TrimSpace(a.sentinel) == "" {
		return
	}
	_ = os.MkdirAll(filepath.Dir(a.sentinel), 0o755)
	_ = os.WriteFile(a.sentinel, []byte("seen\n"), 0o600)
}

func resolveFirstRunSentinel(service Service) (string, bool) {
	if service == nil {
		return "", false
	}
	envPath, err := service.EnvPath()
	if err != nil {
		return "", false
	}
	base := filepath.Dir(envPath)
	sentinel := filepath.Join(base, ".first_run_seen")
	if fileExists(sentinel) {
		return sentinel, false
	}
	return sentinel, true
}
