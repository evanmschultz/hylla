// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import tea "github.com/charmbracelet/bubbletea"

func matchesBackKey(msg tea.KeyMsg) bool {
	switch msg.String() {
	case "b", "esc":
		return true
	default:
		return false
	}
}

func matchesQuitKey(msg tea.KeyMsg) bool {
	switch msg.String() {
	case "q", "ctrl+c":
		return true
	default:
		return false
	}
}
