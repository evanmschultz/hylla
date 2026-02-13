// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import "github.com/charmbracelet/lipgloss"

var (
	colorPrimary = lipgloss.AdaptiveColor{Light: "#1F3FB3", Dark: "#8EA6FF"}
	colorMuted   = lipgloss.AdaptiveColor{Light: "#5C6173", Dark: "#8A8EA3"}
	colorBorder  = lipgloss.AdaptiveColor{Light: "#A7ABC0", Dark: "#4A4E64"}
	colorAccent  = lipgloss.AdaptiveColor{Light: "#5A36C0", Dark: "#C38BFF"}
)

// titleStyle renders prominent screen titles.
func titleStyle() lipgloss.Style {
	return lipgloss.NewStyle().Foreground(colorPrimary).Bold(true)
}

// introStyle renders concise section intros.
func introStyle() lipgloss.Style {
	return lipgloss.NewStyle().Foreground(lipgloss.AdaptiveColor{Light: "#1F2430", Dark: "#E5E7F3"})
}

// bulletStyle renders explanatory bullet text.
func bulletStyle() lipgloss.Style {
	return lipgloss.NewStyle().Foreground(colorMuted)
}

// hintStyle renders secondary help text blocks.
func hintStyle() lipgloss.Style {
	return lipgloss.NewStyle().Foreground(colorMuted).Italic(true)
}

// selectedOptionStyle renders active menu/list options.
func selectedOptionStyle() lipgloss.Style {
	return lipgloss.NewStyle().Foreground(colorPrimary).Bold(true)
}

// plainOptionStyle renders inactive menu/list options.
func plainOptionStyle() lipgloss.Style {
	return lipgloss.NewStyle().Foreground(lipgloss.AdaptiveColor{Light: "#202535", Dark: "#DEE1F0"})
}

// dividerStyle renders vertical and horizontal separators.
func dividerStyle() lipgloss.Style {
	return lipgloss.NewStyle().Foreground(colorBorder)
}

// modalBorderStyle renders modal frames.
func modalBorderStyle() lipgloss.Style {
	return lipgloss.NewStyle().Border(lipgloss.RoundedBorder()).BorderForeground(colorBorder).Padding(1, 2)
}

// modalActionStyle renders selected modal actions.
func modalActionStyle(active bool) lipgloss.Style {
	style := lipgloss.NewStyle().Padding(0, 1).Foreground(colorAccent)
	if active {
		return style.Reverse(true).Bold(true)
	}
	return style
}
