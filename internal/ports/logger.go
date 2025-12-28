// Package ports defines the interfaces that decouple core behavior from adapters.
package ports

// LogLevel describes the supported log verbosity levels.
type LogLevel int

const (
	LogLevelDebug LogLevel = iota
	LogLevelInfo
	LogLevelWarn
	LogLevelError
	LogLevelFatal
)

// Logger defines the minimal structured logging surface needed across the app.
type Logger interface {
	Debug(msg string, keyvals ...any)
	Info(msg string, keyvals ...any)
	Warn(msg string, keyvals ...any)
	Error(msg string, keyvals ...any)
	With(keyvals ...any) Logger
	SetLevel(level LogLevel)
	SetReportTimestamp(enabled bool)
	SetReportCaller(enabled bool)
	SetTimeFormat(layout string)
	SetPrefix(prefix string)
}
