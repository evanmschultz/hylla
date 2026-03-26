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
	Choice    string
	// KeepOpen keeps the modal visible after dispatching the result.
	KeepOpen bool
	// Selection reports the active menu index when the result was emitted.
	Selection int
}

// modalKind identifies the interactive behavior of one modal instance.
type modalKind int

const (
	// modalKindConfirm renders confirm/cancel actions.
	modalKindConfirm modalKind = iota
	// modalKindError renders a single acknowledgment action.
	modalKindError
	// modalKindMenu renders a selectable list of actions.
	modalKindMenu
)

// modalOption describes one selectable action in a menu-style modal.
type modalOption struct {
	Label string
	Value string
}

// modal presents confirmation, error, or menu interactions.
type modal struct {
	id            string
	title         string
	body          []string
	kind          modalKind
	confirmLabel  string
	cancelLabel   string
	selection     int
	options       []modalOption
	filterEnabled bool
	filterQuery   string
	filtered      []modalOption
}

// newConfirmModal builds a confirmation modal.
func newConfirmModal(title string, body []string, confirmLabel string, cancelLabel string, id string) *modal {
	return &modal{
		id:           id,
		title:        strings.TrimSpace(title),
		body:         body,
		kind:         modalKindConfirm,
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
		kind:         modalKindError,
		confirmLabel: "OK",
		cancelLabel:  "",
		selection:    0,
	}
}

// newMenuModal builds a selectable menu modal.
func newMenuModal(title string, body []string, options []modalOption, id string) *modal {
	filtered := make([]modalOption, 0, len(options))
	for _, option := range options {
		label := strings.TrimSpace(option.Label)
		value := strings.TrimSpace(option.Value)
		if label == "" || value == "" {
			continue
		}
		filtered = append(filtered, modalOption{Label: label, Value: value})
	}
	return &modal{
		id:        id,
		title:     strings.TrimSpace(title),
		body:      body,
		kind:      modalKindMenu,
		selection: 0,
		options:   filtered,
	}
}

// newMenuModalWithSelection builds a selectable menu modal with an initial selection.
func newMenuModalWithSelection(title string, body []string, options []modalOption, id string, selection int) *modal {
	m := newMenuModal(title, body, options, id)
	if m == nil || len(m.options) == 0 {
		return m
	}
	if selection < 0 {
		selection = 0
	}
	if selection >= len(m.options) {
		selection = len(m.options) - 1
	}
	m.selection = selection
	return m
}

// newFilterMenuModal builds a selectable menu modal with interactive fzf-style filtering.
func newFilterMenuModal(title string, body []string, options []modalOption, id string) *modal {
	m := newMenuModal(title, body, options, id)
	if m == nil {
		return nil
	}
	m.filterEnabled = true
	m.applyFilter()
	return m
}

// Update processes input for the modal.
func (m *modal) Update(msg tea.Msg) (*modal, tea.Cmd) {
	if m == nil {
		return m, nil
	}
	switch msg := msg.(type) {
	case tea.KeyMsg:
		switch m.kind {
		case modalKindMenu:
			return m.updateMenu(msg)
		case modalKindConfirm, modalKindError:
			return m.updateConfirm(msg)
		default:
			return m, nil
		}
	}
	return m, nil
}

// updateConfirm handles key input for confirm/error modal variants.
func (m *modal) updateConfirm(msg tea.KeyMsg) (*modal, tea.Cmd) {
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
	return m, nil
}

// updateMenu handles key input for menu modals.
func (m *modal) updateMenu(msg tea.KeyMsg) (*modal, tea.Cmd) {
	if m.filterEnabled && m.handleFilterInput(msg) {
		return m, nil
	}
	options := m.menuOptions()
	switch msg.String() {
	case "up", "k":
		if m.selection > 0 {
			m.selection--
		}
	case "down", "j":
		if m.selection < len(options)-1 {
			m.selection++
		}
	case " ", "space":
		if m.id == modalIDLogsFilterSettings || m.id == modalIDExplorerSettings {
			if len(options) == 0 || m.selection < 0 || m.selection >= len(options) {
				return m, nil
			}
			choice := strings.TrimSpace(options[m.selection].Value)
			keepOpen := true
			if m.id == modalIDExplorerSettings && choice == "explorer-settings:done" {
				keepOpen = false
			}
			return m, func() tea.Msg {
				return modalResultMsg{
					ID:        m.id,
					Confirmed: true,
					Choice:    choice,
					KeepOpen:  keepOpen,
					Selection: m.selection,
				}
			}
		}
	case "enter":
		if m.id == modalIDLogsFilterSettings {
			return m, func() tea.Msg {
				return modalResultMsg{
					ID:        m.id,
					Confirmed: true,
					Choice:    "logs-filter:apply",
					Selection: m.selection,
				}
			}
		}
		if len(options) == 0 || m.selection < 0 || m.selection >= len(options) {
			return m, nil
		}
		choice := strings.TrimSpace(options[m.selection].Value)
		return m, func() tea.Msg {
			return modalResultMsg{
				ID:        m.id,
				Confirmed: true,
				Choice:    choice,
				Selection: m.selection,
			}
		}
	case "esc":
		return m, func() tea.Msg {
			return modalResultMsg{ID: m.id, Confirmed: false, Selection: m.selection}
		}
	}
	return m, nil
}

// handleFilterInput applies search-query input for filter-enabled modal menus.
func (m *modal) handleFilterInput(msg tea.KeyMsg) bool {
	if m == nil || !m.filterEnabled {
		return false
	}
	switch msg.Type {
	case tea.KeyBackspace, tea.KeyCtrlH, tea.KeyDelete:
		if m.filterQuery == "" {
			return true
		}
		runes := []rune(m.filterQuery)
		if len(runes) == 0 {
			return true
		}
		m.filterQuery = string(runes[:len(runes)-1])
		m.applyFilter()
		return true
	case tea.KeyCtrlU:
		if m.filterQuery == "" {
			return true
		}
		m.filterQuery = ""
		m.applyFilter()
		return true
	case tea.KeyRunes:
		if len(msg.Runes) == 0 {
			return false
		}
		m.filterQuery += string(msg.Runes)
		m.applyFilter()
		return true
	default:
		return false
	}
}

// applyFilter refreshes filtered menu rows from the current query.
func (m *modal) applyFilter() {
	if m == nil {
		return
	}
	if !m.filterEnabled {
		m.filtered = nil
		m.clampSelection()
		return
	}
	query := strings.TrimSpace(m.filterQuery)
	filtered := make([]modalOption, 0, len(m.options))
	if query == "" {
		filtered = append(filtered, m.options...)
	} else {
		for _, option := range m.options {
			if modalOptionMatchesFilter(option, query) {
				filtered = append(filtered, option)
			}
		}
	}
	m.filtered = filtered
	m.clampSelection()
}

// clampSelection keeps menu cursor position within the active option bounds.
func (m *modal) clampSelection() {
	if m == nil {
		return
	}
	options := m.menuOptions()
	if len(options) == 0 {
		m.selection = 0
		return
	}
	if m.selection < 0 {
		m.selection = 0
	}
	if m.selection >= len(options) {
		m.selection = len(options) - 1
	}
}

// menuOptions returns the currently visible options for menu rendering/selection.
func (m *modal) menuOptions() []modalOption {
	if m == nil {
		return nil
	}
	if m.filterEnabled {
		return m.filtered
	}
	return m.options
}

// modalOptionMatchesFilter reports whether one menu option satisfies the search query.
func modalOptionMatchesFilter(option modalOption, query string) bool {
	label := strings.TrimSpace(option.Label)
	value := strings.TrimSpace(option.Value)
	if fzfLikeQueryMatch(label, query) {
		return true
	}
	if value != "" && value != label && fzfLikeQueryMatch(value, query) {
		return true
	}
	return fzfLikeQueryMatch(strings.TrimSpace(label+" "+value), query)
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
	switch m.kind {
	case modalKindMenu:
		options := m.menuOptions()
		if m.filterEnabled {
			lines = append(lines, "")
			filterLine := "Search: " + m.filterQuery
			if strings.TrimSpace(m.filterQuery) == "" {
				filterLine = "Search: "
			}
			lines = append(lines, hintStyle().Render(filterLine))
		}
		if len(options) > 0 {
			lines = append(lines, "")
		}
		for idx, option := range options {
			cursor := " "
			style := plainOptionStyle()
			if idx == m.selection {
				cursor = ">"
				style = selectedOptionStyle()
			}
			lines = append(lines, style.Render(cursor+" "+option.Label))
		}
		if len(options) == 0 && m.filterEnabled {
			lines = append(lines, plainOptionStyle().Render("  No matching options"))
		}
		hint := "enter select  •  esc cancel"
		if m.id == modalIDLogsFilterSettings || m.id == modalIDExplorerSettings {
			hint = "space toggle  •  enter apply  •  esc cancel"
		} else if m.filterEnabled {
			hint = "type to filter  •  ↑/↓ move  •  enter select  •  esc cancel"
		}
		lines = append(lines, "", hintStyle().Render(hint))
	default:
		var buttons []string
		if m.confirmLabel != "" {
			buttons = append(buttons, modalActionStyle(m.selection == 0).Render(m.confirmLabel))
		}
		if m.cancelLabel != "" {
			buttons = append(buttons, modalActionStyle(m.selection == 1).Render(m.cancelLabel))
		}
		lines = append(lines, "")
		lines = append(lines, lipgloss.JoinHorizontal(lipgloss.Center, buttons...))
	}
	box := modalBorderStyle().Render(strings.Join(lines, "\n"))
	return box
}
