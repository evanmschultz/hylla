// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import tea "github.com/charmbracelet/bubbletea"

func pushScreenCmd(screen screen) tea.Cmd {
	return func() tea.Msg {
		return pushScreenMsg{screen: screen}
	}
}

func replaceScreenCmd(screen screen) tea.Cmd {
	return func() tea.Msg {
		return replaceScreenMsg{screen: screen}
	}
}

func openModalCmd(modal *modal) tea.Cmd {
	return func() tea.Msg {
		return openModalMsg{modal: modal}
	}
}

func popScreenCmd() tea.Cmd {
	return func() tea.Msg {
		return popScreenMsg{}
	}
}
