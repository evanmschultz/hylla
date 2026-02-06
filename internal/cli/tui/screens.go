// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import tea "github.com/charmbracelet/bubbletea"

// screenID identifies a UI screen.
type screenID string

const (
	screenMainMenu  screenID = "main-menu"
	screenChatMenu  screenID = "chat-menu"
	screenChat      screenID = "chat"
	screenInspect   screenID = "inspect"
	screenMCP       screenID = "mcp"
	screenDgraph    screenID = "dgraph"
	screenStatus    screenID = "status"
	screenLLMConfig screenID = "llm-config"
	screenReadme    screenID = "readme"
	screenLogs      screenID = "logs"
	screenWork      screenID = "work"
	screenEnvEntry  screenID = "env-entry"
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
