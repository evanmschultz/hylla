// Package tui provides the Bubble Tea-driven interactive UI and explorer workflow for Hylla.
package tui

import (
	"fmt"
	"strings"
	"time"

	progressv2 "charm.land/bubbles/v2/progress"
	lipglossv2 "charm.land/lipgloss/v2"
)

const (
	// processProgressBarWidth keeps the runtime progress bar compact inside the process sidebar.
	processProgressBarWidth = 12
)

var (
	processProgressMetaStyle = lipglossv2.NewStyle().Foreground(lipglossv2.Color("#9AA5CE"))
	processProgressETAStyle  = lipglossv2.NewStyle().Foreground(lipglossv2.Color("#7DCFFF"))
	processProgressBar       = progressv2.New(
		progressv2.WithWidth(processProgressBarWidth),
		progressv2.WithDefaultBlend(),
		progressv2.WithScaled(true),
		progressv2.WithoutPercentage(),
	)
)

// renderInspectProgressDescription renders one compact progress line for the process sidebar.
func renderInspectProgressDescription(instance InspectInstance) string {
	if instance.Total <= 0 {
		return ""
	}
	progress := instance.Progress
	if progress < 0 {
		progress = 0
	}
	if progress > instance.Total {
		progress = instance.Total
	}
	percent := 0.0
	if instance.Total > 0 {
		percent = float64(progress) / float64(instance.Total)
	}
	bar := processProgressBar.ViewAs(percent)
	parts := []string{
		bar,
		processProgressMetaStyle.Render(fmt.Sprintf("%d/%d", progress, instance.Total)),
	}
	if eta := inspectProgressETA(instance.StartedAt, instance.UpdatedAt, progress, instance.Total); eta != "" {
		parts = append(parts, processProgressETAStyle.Render("eta "+eta))
	}
	if message := strings.TrimSpace(instance.ProgressMessage); message != "" {
		parts = append(parts, processProgressMetaStyle.Render(message))
	}
	return strings.TrimSpace(strings.Join(parts, " "))
}

// inspectProgressETA estimates the remaining runtime from elapsed time and current progress.
func inspectProgressETA(startedAt time.Time, updatedAt time.Time, progress int, total int) string {
	if progress <= 0 || total <= 0 || progress >= total {
		return ""
	}
	if startedAt.IsZero() {
		return ""
	}
	end := updatedAt
	if end.IsZero() {
		end = time.Now().UTC()
	}
	if end.Before(startedAt) {
		return ""
	}
	elapsed := end.Sub(startedAt)
	if elapsed <= 0 {
		return ""
	}
	remaining := total - progress
	if remaining <= 0 {
		return ""
	}
	eta := time.Duration(float64(elapsed) * (float64(remaining) / float64(progress)))
	return shortProcessProgressDuration(eta)
}

// shortProcessProgressDuration formats one ETA for compact sidebar display.
func shortProcessProgressDuration(value time.Duration) string {
	if value <= 0 {
		return ""
	}
	if value < time.Minute {
		return "<1m"
	}
	if value < time.Hour {
		return fmt.Sprintf("%dm", int(value.Round(time.Minute)/time.Minute))
	}
	hours := int(value / time.Hour)
	minutes := int((value % time.Hour).Round(time.Minute) / time.Minute)
	if minutes == 60 {
		hours++
		minutes = 0
	}
	if minutes == 0 {
		return fmt.Sprintf("%dh", hours)
	}
	return fmt.Sprintf("%dh%dm", hours, minutes)
}
