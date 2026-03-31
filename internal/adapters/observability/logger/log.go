// Package logger provides a default logging adapter for Hylla.
package logger

import (
	"io"
	"time"

	"github.com/charmbracelet/lipgloss"
	"github.com/charmbracelet/log"
	"github.com/muesli/termenv"

	"github.com/evanmschultz/hylla/internal/ports"
)

var (
	logColorDebug = lipgloss.Color("63")
	logColorInfo  = lipgloss.Color("86")
	logColorWarn  = lipgloss.Color("192")
	logColorErr   = lipgloss.Color("204")
	logColorScope = lipgloss.Color("75")
	logColorRef   = lipgloss.Color("79")
	logColorRun   = lipgloss.Color("141")
)

// Logger adapts a concrete logger to the ports.Logger interface for DI wiring.
type Logger struct {
	inner *log.Logger
}

// New constructs the default logger for the CLI and development workflows.
func New(w io.Writer) *Logger {
	inner := log.NewWithOptions(w, log.Options{
		ReportTimestamp: true,
		TimeFormat:      time.RFC3339,
		Level:           log.InfoLevel,
		Prefix:          "hylla",
	})
	return &Logger{inner: inner}
}

// Debug logs a debug-level message.
func (l *Logger) Debug(msg string, keyvals ...any) {
	l.inner.Helper()
	l.inner.Debug(msg, keyvals...)
}

// Info logs an info-level message.
func (l *Logger) Info(msg string, keyvals ...any) {
	l.inner.Helper()
	l.inner.Info(msg, keyvals...)
}

// Warn logs a warning-level message.
func (l *Logger) Warn(msg string, keyvals ...any) {
	l.inner.Helper()
	l.inner.Warn(msg, keyvals...)
}

// Error logs an error-level message.
func (l *Logger) Error(msg string, keyvals ...any) {
	l.inner.Helper()
	l.inner.Error(msg, keyvals...)
}

// With returns a derived logger carrying structured context.
func (l *Logger) With(keyvals ...any) ports.Logger {
	return &Logger{inner: l.inner.With(keyvals...)}
}

// SetLevel updates the logging verbosity at runtime.
func (l *Logger) SetLevel(level ports.LogLevel) {
	if l == nil || l.inner == nil {
		return
	}
	l.inner.SetLevel(toCharmLevel(level))
}

// SetReportTimestamp toggles timestamp reporting for log output.
func (l *Logger) SetReportTimestamp(enabled bool) {
	if l == nil || l.inner == nil {
		return
	}
	l.inner.SetReportTimestamp(enabled)
}

// SetReportCaller toggles caller reporting for log output.
func (l *Logger) SetReportCaller(enabled bool) {
	if l == nil || l.inner == nil {
		return
	}
	l.inner.SetReportCaller(enabled)
}

// SetTimeFormat updates the timestamp format when timestamps are enabled.
func (l *Logger) SetTimeFormat(layout string) {
	if l == nil || l.inner == nil {
		return
	}
	l.inner.SetTimeFormat(layout)
}

// SetPrefix updates the prefix printed ahead of each log line.
func (l *Logger) SetPrefix(prefix string) {
	if l == nil || l.inner == nil {
		return
	}
	l.inner.SetPrefix(prefix)
}

// SetColorProfile forces the output color profile for text formatter rendering.
func (l *Logger) SetColorProfile(profile termenv.Profile) {
	if l == nil || l.inner == nil {
		return
	}
	l.inner.SetColorProfile(profile)
}

// SetProcessLogStyles applies the process-log-specific palette used by TUI process views.
func (l *Logger) SetProcessLogStyles() {
	if l == nil || l.inner == nil {
		return
	}
	l.inner.SetStyles(ProcessLogStyles())
}

// toCharmLevel maps port log levels to Charmbracelet log levels.
func toCharmLevel(level ports.LogLevel) log.Level {
	switch level {
	case ports.LogLevelDebug:
		return log.DebugLevel
	case ports.LogLevelWarn:
		return log.WarnLevel
	case ports.LogLevelError:
		return log.ErrorLevel
	case ports.LogLevelFatal:
		return log.FatalLevel
	case ports.LogLevelInfo:
		fallthrough
	default:
		return log.InfoLevel
	}
}

// ProcessLogStyles returns the shared raw log palette used by CLI and TUI process logs.
func ProcessLogStyles() *log.Styles {
	styles := log.DefaultStyles()
	styles.Keys["err"] = lipgloss.NewStyle().Foreground(logColorErr).Bold(true)
	styles.Values["err"] = lipgloss.NewStyle().Foreground(logColorErr).Bold(true)

	for _, key := range []string{
		"source",
		"target",
		"source_id",
		"artifact_id",
		"artifact_ref",
		"repo_id",
		"repo_label",
		"summary_provider_type",
		"summary_provider_ref",
		"embedding_provider_type",
		"embedding_provider_ref",
		"provider_type",
		"provider_ref",
	} {
		styles.Keys[key] = lipgloss.NewStyle().Foreground(logColorScope).Bold(true)
		styles.Values[key] = lipgloss.NewStyle().Foreground(logColorScope).Bold(true)
	}

	for _, key := range []string{
		"version",
		"selected_ref",
		"summary_model_requested",
		"summary_model_reported",
		"embedding_model_requested",
		"embedding_model_reported",
		"model_requested",
		"model_reported",
		"summary_pricing_mode",
		"summary_pricing_version",
		"embedding_pricing_mode",
		"embedding_pricing_version",
		"pricing_mode",
		"pricing_version",
	} {
		styles.Keys[key] = lipgloss.NewStyle().Foreground(logColorRef).Bold(true)
		styles.Values[key] = lipgloss.NewStyle().Foreground(logColorRef).Bold(true)
	}

	for _, key := range []string{
		"child_id",
		"run_id",
		"commit",
		"work_id",
	} {
		styles.Keys[key] = lipgloss.NewStyle().Foreground(logColorRun).Bold(true)
		styles.Values[key] = lipgloss.NewStyle().Foreground(logColorRun).Bold(true)
	}

	for _, key := range []string{"snapshot", "ingest_snapshot", "node_type", "phase", "method", "rpc_method", "path", "status", "id", "pid"} {
		styles.Keys[key] = lipgloss.NewStyle().Foreground(logColorDebug).Bold(true)
		styles.Values[key] = lipgloss.NewStyle().Foreground(logColorDebug).Bold(true)
	}
	for _, key := range []string{
		"summary_calls",
		"embedding_calls",
		"usage_input_tokens",
		"usage_output_tokens",
		"usage_total_tokens",
		"usage_cache_read_tokens",
		"usage_cache_write_tokens",
		"usage_reasoning_tokens",
	} {
		styles.Keys[key] = lipgloss.NewStyle().Foreground(logColorDebug).Bold(true)
		styles.Values[key] = lipgloss.NewStyle().Foreground(logColorDebug).Bold(true)
	}
	for _, key := range []string{
		"estimated_cost_usd",
		"provider_reported_cost_usd",
		"reconciled_cost_usd",
		"summary_cost_source",
		"embedding_cost_source",
		"cost_source",
	} {
		styles.Keys[key] = lipgloss.NewStyle().Foreground(logColorInfo).Bold(true)
		styles.Values[key] = lipgloss.NewStyle().Foreground(logColorInfo).Bold(true)
	}

	for _, key := range []string{"finished", "completed"} {
		styles.Keys[key] = lipgloss.NewStyle().Foreground(logColorInfo).Bold(true)
		styles.Values[key] = lipgloss.NewStyle().Foreground(logColorInfo).Bold(true)
	}
	for _, key := range []string{"running", "total"} {
		styles.Keys[key] = lipgloss.NewStyle().Foreground(logColorRef).Bold(true)
		styles.Values[key] = lipgloss.NewStyle().Foreground(logColorRef).Bold(true)
	}
	for _, key := range []string{"failed"} {
		styles.Keys[key] = lipgloss.NewStyle().Foreground(logColorErr).Bold(true)
		styles.Values[key] = lipgloss.NewStyle().Foreground(logColorErr).Bold(true)
	}
	for _, key := range []string{"stopped", "pending", "warn"} {
		styles.Keys[key] = lipgloss.NewStyle().Foreground(logColorWarn).Bold(true)
		styles.Values[key] = lipgloss.NewStyle().Foreground(logColorWarn).Bold(true)
	}
	return styles
}
