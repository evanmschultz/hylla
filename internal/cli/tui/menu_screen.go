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
		return "↑/↓ move • enter select • q quit"
	}
	return "↑/↓ move • enter select • b back • q quit"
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
		lines = append(lines, m.title)
	}
	if intro := strings.TrimSpace(m.intro); intro != "" {
		if len(lines) > 0 {
			lines = append(lines, "")
		}
		lines = append(lines, intro)
	}
	if len(m.bullets) > 0 {
		lines = append(lines, "")
		lines = append(lines, m.bullets...)
	}
	if hint := strings.TrimSpace(m.hint); hint != "" {
		lines = append(lines, "")
		lines = append(lines, hint)
	}
	lines = append(lines, "")
	for i, option := range m.options {
		cursor := " "
		if i == m.cursor {
			cursor = ">"
		}
		lines = append(lines, fmt.Sprintf("%s %s", cursor, option.Label))
	}
	return strings.Join(lines, "\n")
}
