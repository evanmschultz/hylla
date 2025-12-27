// Package ports defines the interfaces that decouple core behavior from adapters.
package ports

// Logger defines the minimal structured logging surface needed across the app.
type Logger interface {
	Debug(msg string, keyvals ...any)
	Info(msg string, keyvals ...any)
	Warn(msg string, keyvals ...any)
	Error(msg string, keyvals ...any)
	With(keyvals ...any) Logger
}
