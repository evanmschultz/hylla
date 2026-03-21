// Package cli wires CLI commands to application services.
package cli

import "github.com/evanmschultz/hylla/internal/ports"

// teeLogger fans out structured log events to two logger destinations.
type teeLogger struct {
	primary ports.Logger
	mirror  ports.Logger
}

// newTeeLogger builds one logger that writes to both inputs while tolerating nils.
func newTeeLogger(primary ports.Logger, mirror ports.Logger) ports.Logger {
	switch {
	case primary == nil:
		return mirror
	case mirror == nil:
		return primary
	default:
		return &teeLogger{primary: primary, mirror: mirror}
	}
}

// Debug logs a debug-level message to both logger destinations.
func (l *teeLogger) Debug(msg string, keyvals ...any) {
	if l == nil {
		return
	}
	if l.primary != nil {
		l.primary.Debug(msg, keyvals...)
	}
	if l.mirror != nil {
		l.mirror.Debug(msg, keyvals...)
	}
}

// Info logs an info-level message to both logger destinations.
func (l *teeLogger) Info(msg string, keyvals ...any) {
	if l == nil {
		return
	}
	if l.primary != nil {
		l.primary.Info(msg, keyvals...)
	}
	if l.mirror != nil {
		l.mirror.Info(msg, keyvals...)
	}
}

// Warn logs a warning-level message to both logger destinations.
func (l *teeLogger) Warn(msg string, keyvals ...any) {
	if l == nil {
		return
	}
	if l.primary != nil {
		l.primary.Warn(msg, keyvals...)
	}
	if l.mirror != nil {
		l.mirror.Warn(msg, keyvals...)
	}
}

// Error logs an error-level message to both logger destinations.
func (l *teeLogger) Error(msg string, keyvals ...any) {
	if l == nil {
		return
	}
	if l.primary != nil {
		l.primary.Error(msg, keyvals...)
	}
	if l.mirror != nil {
		l.mirror.Error(msg, keyvals...)
	}
}

// With derives one logger carrying the additional structured context.
func (l *teeLogger) With(keyvals ...any) ports.Logger {
	if l == nil {
		return nil
	}
	var primary ports.Logger
	if l.primary != nil {
		primary = l.primary.With(keyvals...)
	}
	var mirror ports.Logger
	if l.mirror != nil {
		mirror = l.mirror.With(keyvals...)
	}
	return newTeeLogger(primary, mirror)
}

// SetLevel updates the logging verbosity for both logger destinations.
func (l *teeLogger) SetLevel(level ports.LogLevel) {
	if l == nil {
		return
	}
	if l.primary != nil {
		l.primary.SetLevel(level)
	}
	if l.mirror != nil {
		l.mirror.SetLevel(level)
	}
}

// SetReportTimestamp toggles timestamp reporting for both logger destinations.
func (l *teeLogger) SetReportTimestamp(enabled bool) {
	if l == nil {
		return
	}
	if l.primary != nil {
		l.primary.SetReportTimestamp(enabled)
	}
	if l.mirror != nil {
		l.mirror.SetReportTimestamp(enabled)
	}
}

// SetReportCaller toggles caller reporting for both logger destinations.
func (l *teeLogger) SetReportCaller(enabled bool) {
	if l == nil {
		return
	}
	if l.primary != nil {
		l.primary.SetReportCaller(enabled)
	}
	if l.mirror != nil {
		l.mirror.SetReportCaller(enabled)
	}
}

// SetTimeFormat updates the timestamp layout for both logger destinations.
func (l *teeLogger) SetTimeFormat(layout string) {
	if l == nil {
		return
	}
	if l.primary != nil {
		l.primary.SetTimeFormat(layout)
	}
	if l.mirror != nil {
		l.mirror.SetTimeFormat(layout)
	}
}

// SetPrefix updates the rendered prefix for both logger destinations.
func (l *teeLogger) SetPrefix(prefix string) {
	if l == nil {
		return
	}
	if l.primary != nil {
		l.primary.SetPrefix(prefix)
	}
	if l.mirror != nil {
		l.mirror.SetPrefix(prefix)
	}
}
