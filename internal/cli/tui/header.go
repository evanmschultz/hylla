// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"strings"

	"github.com/charmbracelet/lipgloss"
)

const (
	// appHeaderBoxLineCount is the fixed number of lines used by the HYLLA box mark.
	appHeaderBoxLineCount = 3
	// appHeaderRuleLineCount is the number of separator lines rendered under the HYLLA box mark.
	appHeaderRuleLineCount = 1
	// appHeaderGapLineCount is the blank spacer line inserted between the header and screen body.
	appHeaderGapLineCount = 1
	// appHeaderMinBodyRows is the minimum non-header content height required to keep panes usable.
	appHeaderMinBodyRows = 21
)

const (
	// appHeaderTopLine is the top edge of the shared HYLLA box mark.
	appHeaderTopLine = "┌───────┐"
	// appHeaderMiddleLine is the centered HYLLA label inside the shared box mark.
	appHeaderMiddleLine = "│ HYLLA │"
	// appHeaderBottomLine is the bottom edge of the shared HYLLA box mark.
	appHeaderBottomLine = "└───────┘"
)

// appHeaderVisible reports whether current terminal dimensions can afford the shared non-modal header.
func appHeaderVisible(terminalWidth int, terminalHeight int, helpLines int) bool {
	_, contentHeight := appContentSize(terminalWidth, terminalHeight)
	bodyRows := contentHeight - helpLines - appHeaderBoxLineCount - appHeaderRuleLineCount - appHeaderGapLineCount
	return bodyRows >= appHeaderMinBodyRows
}

// appHeaderReservedRows returns the number of rows consumed by the shared header and its body spacer.
func appHeaderReservedRows(terminalWidth int, terminalHeight int, helpLines int) int {
	if !appHeaderVisible(terminalWidth, terminalHeight, helpLines) {
		return 0
	}
	return appHeaderBoxLineCount + appHeaderRuleLineCount + appHeaderGapLineCount
}

// renderAppHeader builds the left-aligned non-modal header when terminal height allows it.
func renderAppHeader(terminalWidth int, terminalHeight int, helpLines int) string {
	if !appHeaderVisible(terminalWidth, terminalHeight, helpLines) {
		return ""
	}
	contentWidth, _ := appContentSize(terminalWidth, terminalHeight)
	minRuleWidth := lipgloss.Width(appHeaderTopLine)
	if contentWidth < minRuleWidth {
		contentWidth = minRuleWidth
	}
	rule := strings.Repeat("─", contentWidth)
	return dividerStyle().Render(strings.Join(
		[]string{
			appHeaderTopLine,
			appHeaderMiddleLine,
			appHeaderBottomLine,
			rule,
		},
		"\n",
	))
}
