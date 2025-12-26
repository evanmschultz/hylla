package logger

import (
	"io"

	"github.com/charmbracelet/log"

	"github.com/evanmschultz/hylla/internal/ports"
)

// Logger adapts charmbracelet/log to the ports.Logger interface.
type Logger struct {
	inner *log.Logger
}

// New creates a new Logger writing to the provided writer.
func New(w io.Writer) *Logger {
	return &Logger{inner: log.New(w)}
}

func (l *Logger) Debug(msg string, keyvals ...any) {
	l.inner.Debug(msg, keyvals...)
}

func (l *Logger) Info(msg string, keyvals ...any) {
	l.inner.Info(msg, keyvals...)
}

func (l *Logger) Warn(msg string, keyvals ...any) {
	l.inner.Warn(msg, keyvals...)
}

func (l *Logger) Error(msg string, keyvals ...any) {
	l.inner.Error(msg, keyvals...)
}

func (l *Logger) With(keyvals ...any) ports.Logger {
	return &Logger{inner: l.inner.With(keyvals...)}
}
