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
			return m, func() tea.Msg {
				return modalResultMsg{ID: m.id, Confirmed: true}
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
	titleTextStyle := titleStyle()
	bodyStyle := introStyle()

	var lines []string
	if m.title != "" {
		lines = append(lines, titleTextStyle.Render(m.title))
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
		buttons = append(buttons, modalActionStyle(m.selection == 0).Render(m.confirmLabel))
	}
	if m.cancelLabel != "" {
		buttons = append(buttons, modalActionStyle(m.selection == 1).Render(m.cancelLabel))
	}
	lines = append(lines, "")
	lines = append(lines, lipgloss.JoinHorizontal(lipgloss.Center, buttons...))

	box := modalBorderStyle().Render(strings.Join(lines, "\n"))
	return box
}
