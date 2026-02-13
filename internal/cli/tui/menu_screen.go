// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"fmt"
	"strings"

	tea "github.com/charmbracelet/bubbletea"
)

// menuOption describes a selectable menu action.
type menuOption struct {
	Label    string
	LabelFn  func() string
	Selected func() tea.Cmd
}

// menuScreen renders a basic selection menu with descriptions.
type menuScreen struct {
	id          screenID
	title       string
	intro       string
	bullets     []string
	hint        string
	options     []menuOption
	cursor      int
	help        string
	width       int
	height      int
	hideBackKey bool
}

func (m *menuScreen) ID() screenID {
	return m.id
}

func (m *menuScreen) Init() tea.Cmd {
	return nil
}

func (m *menuScreen) SetSize(width, height int) {
	m.width = width
	m.height = height
}

func (m *menuScreen) Help() string {
	if m.help != "" {
		return m.help
	}
	if m.hideBackKey {
		return renderHelpLine(m.width, keyUpDownMove, keyEnterSelect, keyCtrlCQuit)
	}
	return renderHelpLine(m.width, keyUpDownMove, keyEnterSelect, keyEscBack, keyCtrlCQuit)
}

func (m *menuScreen) Update(msg tea.Msg) (screen, tea.Cmd) {
	switch msg := msg.(type) {
	case tea.KeyMsg:
		switch msg.String() {
		case "up", "k":
			if m.cursor > 0 {
				m.cursor--
			}
		case "down", "j":
			if m.cursor < len(m.options)-1 {
				m.cursor++
			}
		case "enter":
			if m.cursor >= 0 && m.cursor < len(m.options) {
				if m.options[m.cursor].Selected != nil {
					return m, m.options[m.cursor].Selected()
				}
			}
		}
	}
	return m, nil
}

func (m *menuScreen) View() string {
	var lines []string
	if strings.TrimSpace(m.title) != "" {
		lines = append(lines, titleStyle().Render(m.title))
	}
	if intro := strings.TrimSpace(m.intro); intro != "" {
		if len(lines) > 0 {
			lines = append(lines, "")
		}
		lines = append(lines, introStyle().Render(intro))
	}
	if len(m.bullets) > 0 {
		lines = append(lines, "")
		for _, bullet := range m.bullets {
			lines = append(lines, bulletStyle().Render(bullet))
		}
	}
	if hint := strings.TrimSpace(m.hint); hint != "" {
		lines = append(lines, "")
		lines = append(lines, hintStyle().Render(hint))
	}
	lines = append(lines, "")
	for i, option := range m.options {
		cursor := " "
		style := plainOptionStyle()
		if i == m.cursor {
			cursor = ">"
			style = selectedOptionStyle()
		}
		lines = append(lines, style.Render(fmt.Sprintf("%s %s", cursor, option.label())))
	}
	return strings.Join(lines, "\n")
}

// label resolves a menu option label, preferring a dynamic function when present.
func (m menuOption) label() string {
	if m.LabelFn != nil {
		if value := strings.TrimSpace(m.LabelFn()); value != "" {
			return value
		}
	}
	return m.Label
}
