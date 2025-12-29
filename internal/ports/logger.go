// Package ports defines the interfaces that decouple core behavior from adapters.
package ports

// LogLevel describes the supported log verbosity levels.
type LogLevel int

const (
	// LogLevelDebug enables verbose diagnostics.
	LogLevelDebug LogLevel = iota
	// LogLevelInfo enables standard informational logging.
	LogLevelInfo
	// LogLevelWarn enables warning-level logging.
	LogLevelWarn
	// LogLevelError enables error-level logging.
	LogLevelError
	// LogLevelFatal enables fatal-level logging.
	LogLevelFatal
)

// Logger defines the minimal structured logging surface needed across the app.
type Logger interface {
	// Debug logs a debug-level message.
	Debug(msg string, keyvals ...any)
	// Info logs an info-level message.
	Info(msg string, keyvals ...any)
	// Warn logs a warning-level message.
	Warn(msg string, keyvals ...any)
	// Error logs an error-level message.
	Error(msg string, keyvals ...any)
	// With returns a logger with additional structured context.
	With(keyvals ...any) Logger
	// SetLevel updates the logging verbosity.
	SetLevel(level LogLevel)
	// SetReportTimestamp toggles timestamp emission.
	SetReportTimestamp(enabled bool)
	// SetReportCaller toggles caller reporting.
	SetReportCaller(enabled bool)
	// SetTimeFormat sets the timestamp layout string.
	SetTimeFormat(layout string)
	// SetPrefix changes the log line prefix.
	SetPrefix(prefix string)
}
