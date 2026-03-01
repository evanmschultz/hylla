// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"os"
	"strings"
	"time"

	tea "github.com/charmbracelet/bubbletea"
)

// logTickMsg triggers periodic refreshes for process-log updates in workspace mode.
type logTickMsg time.Time

// logTick schedules the next periodic process-log refresh tick.
func logTick() tea.Cmd {
	return tea.Tick(250*time.Millisecond, func(t time.Time) tea.Msg {
		return logTickMsg(t)
	})
}

// defaultMCPListenAddr returns the deterministic default listen address for MCP startup.
func defaultMCPListenAddr() string {
	if override := strings.TrimSpace(os.Getenv("HYLLA_TUI_DEFAULT_MCP_LISTEN_ADDR")); override != "" {
		return override
	}
	// Keep defaults deterministic so local tooling can rely on a stable endpoint.
	return ":7389"
}

// hyllaASCIIBanner returns the standard Hylla ASCII banner for branded views.
func hyllaASCIIBanner() string {
	return ` _   _       _ _
| | | |_   _| | | __ _
| |_| | | | | | |/ _  |
|  _  | |_| | | | (_| |
|_| |_|\__, |_|_|\__,_|
       |___/
`
}
