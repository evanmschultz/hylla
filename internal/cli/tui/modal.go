// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"strings"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/lipgloss"
)

// modalResultMsg communicates a modal decision to the app.
type modalResultMsg struct {
	ID        string
	Confirmed bool
}

// modal presents a simple confirmation or error dialog.
type modal struct {
	id           string
	title        string
	body         []string
	confirmLabel string
	cancelLabel  string
	selection    int
}

// newConfirmModal builds a confirmation modal.
func newConfirmModal(title string, body []string, confirmLabel string, cancelLabel string, id string) *modal {
	return &modal{
		id:           id,
		title:        strings.TrimSpace(title),
		body:         body,
		confirmLabel: confirmLabel,
		cancelLabel:  cancelLabel,
		selection:    0,
	}
}

// newErrorModal builds an error modal with a single action.
func newErrorModal(title string, body []string, id string) *modal {
	return &modal{
		id:           id,
		title:        strings.TrimSpace(title),
		body:         body,
		confirmLabel: "OK",
		cancelLabel:  "",
		selection:    0,
	}
}

// Update processes input for the modal.
func (m *modal) Update(msg tea.Msg) (*modal, tea.Cmd) {
	if m == nil {
		return m, nil
	}
	switch msg := msg.(type) {
	case tea.KeyMsg:
		switch msg.String() {
		case "left", "h", "up", "k":
			if m.cancelLabel != "" {
				m.selection = 0
			}
		case "right", "l", "down", "j":
			if m.cancelLabel != "" {
				m.selection = 1
			}
		case "enter":
			confirmed := true
			if m.cancelLabel != "" && m.selection == 1 {
				confirmed = false
			}
			return m, func() tea.Msg {
				return modalResultMsg{ID: m.id, Confirmed: confirmed}
			}
		case "esc":
			if m.cancelLabel != "" {
				return m, func() tea.Msg {
					return modalResultMsg{ID: m.id, Confirmed: false}
				}
			}
		}
	}
	return m, nil
}

// View renders the modal.
func (m *modal) View() string {
	if m == nil {
		return ""
	}
	titleStyle := lipgloss.NewStyle().Bold(true)
	bodyStyle := lipgloss.NewStyle()
	buttonStyle := lipgloss.NewStyle().Padding(0, 1)
	activeButton := buttonStyle.Reverse(true)

	var lines []string
	if m.title != "" {
		lines = append(lines, titleStyle.Render(m.title))
	}
	for _, line := range m.body {
		if strings.TrimSpace(line) == "" {
			lines = append(lines, "")
			continue
		}
		lines = append(lines, bodyStyle.Render(line))
	}

	var buttons []string
	if m.confirmLabel != "" {
		style := buttonStyle
		if m.selection == 0 {
			style = activeButton
		}
		buttons = append(buttons, style.Render(m.confirmLabel))
	}
	if m.cancelLabel != "" {
		style := buttonStyle
		if m.selection == 1 {
			style = activeButton
		}
		buttons = append(buttons, style.Render(m.cancelLabel))
	}
	lines = append(lines, "")
	lines = append(lines, lipgloss.JoinHorizontal(lipgloss.Center, buttons...))

	box := lipgloss.NewStyle().
		Border(lipgloss.RoundedBorder()).
		Padding(1, 2).
		Render(strings.Join(lines, "\n"))
	return box
}
