// Package logger provides a default logging adapter for Hylla.
package logger

import (
	"io"

	"github.com/charmbracelet/log"

	"github.com/evanmschultz/hylla/internal/ports"
)

// Logger adapts a concrete logger to the ports.Logger interface for DI wiring.
type Logger struct {
	inner *log.Logger
}

// New constructs the default logger for the CLI and development workflows.
func New(w io.Writer) *Logger {
	return &Logger{inner: log.New(w)}
}

// Debug logs a debug-level message.
func (l *Logger) Debug(msg string, keyvals ...any) {
	l.inner.Debug(msg, keyvals...)
}

// Info logs an info-level message.
func (l *Logger) Info(msg string, keyvals ...any) {
	l.inner.Info(msg, keyvals...)
}

// Warn logs a warning-level message.
func (l *Logger) Warn(msg string, keyvals ...any) {
	l.inner.Warn(msg, keyvals...)
}

// Error logs an error-level message.
func (l *Logger) Error(msg string, keyvals ...any) {
	l.inner.Error(msg, keyvals...)
}

// With returns a derived logger carrying structured context.
func (l *Logger) With(keyvals ...any) ports.Logger {
	return &Logger{inner: l.inner.With(keyvals...)}
}
