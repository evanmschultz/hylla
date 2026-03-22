// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import tea "github.com/charmbracelet/bubbletea"

// screenID identifies a UI screen.
type screenID string

const (
	screenChat       screenID = "chat"
	screenChatSetup  screenID = "chat-setup"
	screenInspect    screenID = "inspect"
	screenUpdate     screenID = "update"
	screenRepoDelete screenID = "repo-delete"
	screenDgraph     screenID = "dgraph"
	screenLLMConfig  screenID = "llm-config"
	screenReadme     screenID = "readme"
	screenWork       screenID = "work"
	screenEnvEntry   screenID = "env-entry"
)

// screen is the shared interface for UI screens.
type screen interface {
	ID() screenID
	Init() tea.Cmd
	Update(msg tea.Msg) (screen, tea.Cmd)
	View() string
	Help() string
	SetSize(width, height int)
}

// backKeyHandler allows screens to consume Esc for intra-screen back navigation.
type backKeyHandler interface {
	// HandleBack consumes one back action and returns any follow-up command.
	// It returns handled=false when app-level navigation should pop history instead.
	HandleBack() (cmd tea.Cmd, handled bool)
}

// pushScreenMsg requests pushing a new screen onto the navigation stack.
type pushScreenMsg struct {
	screen screen
}

// replaceScreenMsg requests replacing the current screen.
type replaceScreenMsg struct {
	screen screen
}

// popScreenMsg requests popping back to the previous screen.
type popScreenMsg struct{}

// openModalMsg requests opening a modal dialog.
type openModalMsg struct {
	modal *modal
}
