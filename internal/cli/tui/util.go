// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"strconv"
	"strings"

	"github.com/charmbracelet/lipgloss"
)

// overlay centers the modal on the screen.
func overlay(_ string, modal string, width, height int) string {
	if modal == "" {
		return ""
	}
	if width <= 0 || height <= 0 {
		return modal
	}
	return lipgloss.Place(width, height, lipgloss.Center, lipgloss.Center, modal)
}

// trimTrailingWhitespaceLines removes trailing blank lines from a view.
func trimTrailingWhitespaceLines(view string) string {
	lines := strings.Split(view, "\n")
	last := len(lines)
	for last > 0 {
		if strings.TrimSpace(lines[last-1]) != "" {
			break
		}
		last--
	}
	if last == len(lines) {
		return view
	}
	if last == 0 {
		return ""
	}
	return strings.Join(lines[:last], "\n")
}

// trimLeadingWhitespaceLines removes leading blank lines from a view.
func trimLeadingWhitespaceLines(view string) string {
	lines := strings.Split(view, "\n")
	first := 0
	for first < len(lines) {
		if strings.TrimSpace(lines[first]) != "" {
			break
		}
		first++
	}
	if first == 0 {
		return view
	}
	if first >= len(lines) {
		return ""
	}
	return strings.Join(lines[first:], "\n")
}

// parsePort parses a port number from a string.
func parsePort(value string) int {
	value = strings.TrimSpace(value)
	if value == "" {
		return 0
	}
	port, err := strconv.Atoi(value)
	if err != nil || port <= 0 {
		return 0
	}
	return port
}
