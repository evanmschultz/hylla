// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"strings"

	"github.com/charmbracelet/lipgloss"
	"github.com/charmbracelet/log"

	hyllalogger "github.com/evanmschultz/hylla/internal/adapters/observability/logger"
)

var (
	colorPrimary = lipgloss.AdaptiveColor{Light: "#1F3FB3", Dark: "#8EA6FF"}
	colorMuted   = lipgloss.AdaptiveColor{Light: "#5C6173", Dark: "#8A8EA3"}
	colorBorder  = lipgloss.AdaptiveColor{Light: "#A7ABC0", Dark: "#4A4E64"}
	colorAccent  = lipgloss.AdaptiveColor{Light: "#0F6B57", Dark: "#57D7BD"}
	logStyles    = hyllalogger.ProcessLogStyles()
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

// subtleStyle renders de-emphasized inline metadata.
func subtleStyle() lipgloss.Style {
	return logStyles.Key
}

// errorStyle renders error-oriented inline labels.
func errorStyle() lipgloss.Style {
	return processLogValueStyle("err")
}

// processLogLevelStyle renders one compact process-log level token.
func processLogLevelStyle(level string) lipgloss.Style {
	switch level {
	case "DEBU":
		style := logStyles.Levels[log.DebugLevel]
		return style.SetString(strings.ToUpper(log.DebugLevel.String()))
	case "WARN":
		style := logStyles.Levels[log.WarnLevel]
		return style.SetString(strings.ToUpper(log.WarnLevel.String()))
	case "ERRO", "FATA":
		if level == "FATA" {
			style := logStyles.Levels[log.FatalLevel]
			return style.SetString(strings.ToUpper(log.FatalLevel.String()))
		}
		style := logStyles.Levels[log.ErrorLevel]
		return style.SetString(strings.ToUpper(log.ErrorLevel.String()))
	case "INFO":
		fallthrough
	default:
		style := logStyles.Levels[log.InfoLevel]
		return style.SetString(strings.ToUpper(log.InfoLevel.String()))
	}
}

// processLogCountStyle renders one compact count token.
func processLogCountStyle(key string) lipgloss.Style {
	switch key {
	case "fail":
		return processLogValueStyle("failed")
	case "run":
		return processLogValueStyle("running")
	case "stop":
		return processLogValueStyle("stopped")
	case "pend":
		return processLogValueStyle("pending")
	case "done", "total":
		fallthrough
	default:
		return processLogValueStyle("completed")
	}
}

// processLogArtifactStyle renders compact artifact/module identity tokens.
func processLogArtifactStyle() lipgloss.Style {
	return processLogValueStyle("artifact_id")
}

// processLogRefStyle renders compact ref/version identity tokens.
func processLogRefStyle() lipgloss.Style {
	return processLogValueStyle("selected_ref")
}

// processLogRunStyle renders compact run/child identity tokens.
func processLogRunStyle() lipgloss.Style {
	return processLogValueStyle("run_id")
}

// processLogMetaKeyStyle renders one compact metadata key token.
func processLogMetaKeyStyle(key string) lipgloss.Style {
	switch key {
	case "err":
		return errorStyle()
	case "run_id", "child_id", "commit":
		return processLogKeyStyle(key)
	case "source", "target",
		"summary_provider_type", "summary_provider_ref",
		"embedding_provider_type", "embedding_provider_ref",
		"provider_type", "provider_ref":
		return processLogKeyStyle(key)
	case "method", "rpc_method", "path", "status", "phase", "snapshot", "ingest_snapshot", "tasks", "work_items", "pid", "id",
		"summary_calls", "embedding_calls",
		"usage_input_tokens", "usage_output_tokens", "usage_total_tokens", "usage_cache_read_tokens", "usage_cache_write_tokens", "usage_reasoning_tokens":
		return processLogKeyStyle(key)
	case "summary_model_requested", "summary_model_reported",
		"embedding_model_requested", "embedding_model_reported",
		"model_requested", "model_reported",
		"summary_pricing_mode", "summary_pricing_version",
		"embedding_pricing_mode", "embedding_pricing_version",
		"pricing_mode", "pricing_version",
		"estimated_cost_usd", "provider_reported_cost_usd", "reconciled_cost_usd",
		"summary_cost_source", "embedding_cost_source", "cost_source":
		return processLogKeyStyle(key)
	default:
		return subtleStyle().Bold(true)
	}
}

// processLogMetaValueStyle renders one compact metadata value token.
func processLogMetaValueStyle(key string) lipgloss.Style {
	switch key {
	case "err":
		return errorStyle()
	case "run_id", "child_id", "commit":
		return processLogValueStyle(key)
	case "source", "target",
		"summary_provider_type", "summary_provider_ref",
		"embedding_provider_type", "embedding_provider_ref",
		"provider_type", "provider_ref":
		return processLogValueStyle(key)
	case "method", "rpc_method", "path", "status", "phase", "snapshot", "ingest_snapshot", "tasks", "work_items", "pid", "id",
		"summary_calls", "embedding_calls",
		"usage_input_tokens", "usage_output_tokens", "usage_total_tokens", "usage_cache_read_tokens", "usage_cache_write_tokens", "usage_reasoning_tokens",
		"summary_model_requested", "summary_model_reported",
		"embedding_model_requested", "embedding_model_reported",
		"model_requested", "model_reported",
		"summary_pricing_mode", "summary_pricing_version",
		"embedding_pricing_mode", "embedding_pricing_version",
		"pricing_mode", "pricing_version",
		"estimated_cost_usd", "provider_reported_cost_usd", "reconciled_cost_usd",
		"summary_cost_source", "embedding_cost_source", "cost_source":
		return processLogValueStyle(key)
	default:
		return subtleStyle()
	}
}

// processLogPrefixStyle renders compact process-prefix tokens.
func processLogPrefixStyle() lipgloss.Style {
	return logStyles.Prefix
}

// processLogKeyStyle reuses the shared raw process-log key palette for compact rendering.
func processLogKeyStyle(key string) lipgloss.Style {
	if style, ok := logStyles.Keys[key]; ok {
		return style
	}
	return logStyles.Key
}

// processLogValueStyle reuses the shared raw process-log value palette for compact rendering.
func processLogValueStyle(key string) lipgloss.Style {
	if style, ok := logStyles.Values[key]; ok {
		return style
	}
	return logStyles.Value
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

// screenFrameStyle renders a consistent frame around single-pane screens.
func screenFrameStyle() lipgloss.Style {
	return lipgloss.NewStyle().
		Border(lipgloss.RoundedBorder()).
		BorderForeground(colorBorder).
		Padding(0, 1)
}

// paneFrameStyle renders bordered sections (chat panes, sidebars, logs).
func paneFrameStyle(active bool) lipgloss.Style {
	style := lipgloss.NewStyle().
		Border(lipgloss.RoundedBorder()).
		BorderForeground(colorBorder).
		Padding(0, 1)
	if active {
		style = style.BorderForeground(colorPrimary)
	}
	return style
}

// screenFrameSize returns horizontal and vertical frame costs for single-pane screens.
func screenFrameSize() (int, int) {
	style := screenFrameStyle()
	return style.GetHorizontalFrameSize(), style.GetVerticalFrameSize()
}

// screenFrameContentWidth converts outer screen width into usable inner content width.
func screenFrameContentWidth(width int) int {
	frameWidth, _ := screenFrameSize()
	contentWidth := width - frameWidth
	if contentWidth < 1 {
		return 1
	}
	return contentWidth
}

// screenFrameContentHeight converts outer screen height into usable inner content height.
func screenFrameContentHeight(height int) int {
	_, frameHeight := screenFrameSize()
	contentHeight := height - frameHeight
	if contentHeight < 1 {
		return 1
	}
	return contentHeight
}
