// Package logger provides a default logging adapter for Hylla.
package logger

import (
	"io"
	"time"

	"github.com/charmbracelet/log"
	"github.com/muesli/termenv"

	"github.com/evanmschultz/hylla/internal/ports"
)

// Logger adapts a concrete logger to the ports.Logger interface for DI wiring.
type Logger struct {
	inner *log.Logger
}

// New constructs the default logger for the CLI and development workflows.
func New(w io.Writer) *Logger {
	return &Logger{
		inner: log.NewWithOptions(w, log.Options{
			ReportTimestamp: true,
			TimeFormat:      time.RFC3339,
			Level:           log.InfoLevel,
			Prefix:          "hylla",
		}),
	}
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
