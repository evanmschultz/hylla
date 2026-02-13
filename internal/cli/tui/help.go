// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"strings"

	"github.com/charmbracelet/bubbles/help"
	"github.com/charmbracelet/bubbles/key"
)

// helpKeyMap adapts key bindings for the bubbles help model.
type helpKeyMap struct {
	bindings []key.Binding
}

// ShortHelp returns the single-line help bindings.
func (h helpKeyMap) ShortHelp() []key.Binding {
	return h.bindings
}

// FullHelp returns the full help bindings.
func (h helpKeyMap) FullHelp() [][]key.Binding {
	return [][]key.Binding{h.bindings}
}

// renderHelpLine builds a one-line help string using Charm defaults.
func renderHelpLine(width int, bindings ...key.Binding) string {
	if len(bindings) == 0 {
		return ""
	}
	model := help.New()
	if width > 0 {
		model.Width = width
	}
	return strings.TrimSpace(model.View(helpKeyMap{bindings: bindings}))
}
