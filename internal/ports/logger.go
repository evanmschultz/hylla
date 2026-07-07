// Package ports declares the rebuild's language-agnostic port interfaces and
// their corresponding configuration types. See types.go for the package-level
// doc comment.
package ports

import (
	"io"
	"log/slog"
)

// Logger is the observability port for all structured logging within Hylla's
// service layer. It is the exclusive logging surface for service-package code;
// no service file imports a concrete adapter package directly (SPEC §1.1.5,
// §3.1.4).
//
// The interface models Go's stdlib log/slog API with a reduced, opinionated
// surface: five methods only. Verbosity level is expressed by method name
// (Debug, Info, Warn, Error) rather than a level parameter; structured context
// is added via variadic key-value pairs following slog's "keyvals ...any"
// convention. SPEC §2.9 is the normative reference; SPEC §1.1.19 mandates that
// the concrete adapter is backed by stdlib log/slog with no third-party logger
// dependency.
//
// Logger implementations must be safe for concurrent use by multiple goroutines.
type Logger interface {
	// Debug logs a message at DEBUG level. keyvals are zero or more alternating
	// key-value pairs added as structured attributes to the log record.
	Debug(msg string, keyvals ...any)

	// Info logs a message at INFO level. keyvals are zero or more alternating
	// key-value pairs added as structured attributes to the log record.
	Info(msg string, keyvals ...any)

	// Warn logs a message at WARN level. keyvals are zero or more alternating
	// key-value pairs added as structured attributes to the log record.
	Warn(msg string, keyvals ...any)

	// Error logs a message at ERROR level. keyvals are zero or more alternating
	// key-value pairs added as structured attributes to the log record.
	Error(msg string, keyvals ...any)

	// With returns a new Logger with keyvals bound as default structured
	// attributes. All subsequent log calls on the returned Logger include these
	// attributes without the caller needing to repeat them. The original Logger
	// is not modified. Callers may chain multiple With calls; each call appends
	// to — not replaces — the accumulated attributes.
	With(keyvals ...any) Logger
}

// LoggerConfig holds construction-time settings for a Logger adapter. It is
// consumed by adapter constructors (e.g. the slog adapter's New function) and
// is NOT exposed through the Logger interface itself — callers interact with a
// fully-constructed Logger and never read back LoggerConfig fields at runtime.
//
// This mirrors the pattern of moving runtime-setter methods (SetLevel,
// SetPrefix, SetReportCaller, etc.) from the port interface into a
// construction-time config struct, per SPEC §2.4 and §2.9.
type LoggerConfig struct {
	// Level is the minimum log level that the adapter will emit. Messages below
	// this level are silently dropped. Uses stdlib slog.Level values directly
	// (slog.LevelDebug, slog.LevelInfo, slog.LevelWarn, slog.LevelError).
	// Zero value is slog.LevelInfo (Go's default for slog handlers).
	Level slog.Level

	// Output is the writer that the adapter sends log output to. If nil, the
	// adapter defaults to os.Stderr. The coercion from nil to os.Stderr happens
	// in the adapter constructor, not in this struct — LoggerConfig never
	// reads or modifies Output itself.
	Output io.Writer

	// AddSource controls whether the adapter adds the log call's source file
	// and line number to each log record. When true, each record includes a
	// "source" attribute with file:line information. Corresponds to
	// slog.HandlerOptions.AddSource.
	AddSource bool

	// Component is an optional label identifying the subsystem or component
	// that owns this logger instance (e.g. "ingest", "enrichment", "mcp").
	// When non-empty, the adapter binds this value as a default "component"
	// attribute on every log record, equivalent to calling
	// logger.With("component", cfg.Component) at construction time.
	Component string
}
