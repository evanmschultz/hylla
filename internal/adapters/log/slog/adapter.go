// Package slogadapter provides a ports.Logger implementation backed by Go's
// stdlib log/slog package. It is the default production logger for the Hylla
// rebuild (SPEC §2.9, §1.1.19). The package name is slogadapter rather than
// slog to avoid shadowing the "log/slog" import within the same file.
//
// Deferred handlers (TUIHandler, file-rotating, MCP-capture) are explicitly out
// of scope for this package — they land in their respective surface drops
// (SPEC §2.9, DROP_6 PLAN.md §Notes Decision 6).
package slogadapter

import (
	"log/slog"
	"os"

	"github.com/evanmschultz/hylla-next/internal/ports"
)

// Adapter wraps a *slog.Logger and satisfies the ports.Logger interface. All
// five interface methods delegate directly to the embedded slog.Logger so
// structured key-value pairs, source attribution, and level filtering are
// handled by slog's built-in handler pipeline.
//
// Adapter is safe for concurrent use by multiple goroutines — slog.Logger
// itself provides that guarantee.
type Adapter struct {
	inner *slog.Logger
}

// New constructs a production slog-backed Logger from cfg. The cfg fields map
// to slog handler options as follows:
//
//   - cfg.Level → slog.HandlerOptions.Level (verbosity gate; zero value is
//     slog.LevelInfo which matches slog's default).
//   - cfg.AddSource → slog.HandlerOptions.AddSource (emit file:line per record).
//   - cfg.Output → destination writer for the text handler. If nil, os.Stderr
//     is used. This is the only sanctioned nil-to-default coercion in the
//     adapter — all other zero values pass through as-is (SPEC §2.9,
//     DROP_6 PLAN.md §Notes Decision 4, [[fail-loud-always]] exception).
//   - cfg.Component → if non-empty, bound as a "component" attribute on the
//     base logger so every record emitted by this Adapter includes the
//     component label without the caller repeating it.
//
// New never returns an error because all inputs are validated by type (slog
// accepts any io.Writer and any slog.Level). Future constructor variants that
// open files or dial network sinks will return error; this variant does not.
func New(cfg ports.LoggerConfig) *Adapter {
	out := cfg.Output
	if out == nil {
		// Sanctioned silent coercion: nil Output → os.Stderr. Documented here
		// and in LoggerConfig.Output Godoc. All other zero-value fields pass
		// through without coercion (SPEC §2.9 + [[fail-loud-always]] exception).
		out = os.Stderr
	}

	opts := &slog.HandlerOptions{
		Level:     cfg.Level,
		AddSource: cfg.AddSource,
	}
	h := slog.NewTextHandler(out, opts)
	inner := slog.New(h)

	if cfg.Component != "" {
		// Bind the component label as a permanent default attribute so every
		// record emitted by this logger includes it without caller repetition.
		inner = inner.With("component", cfg.Component)
	}

	return &Adapter{inner: inner}
}

// Debug logs msg at DEBUG level with optional structured key-value pairs.
// Records are silently dropped if the handler's level gate is above DEBUG.
func (a *Adapter) Debug(msg string, keyvals ...any) {
	a.inner.Debug(msg, keyvals...)
}

// Info logs msg at INFO level with optional structured key-value pairs.
func (a *Adapter) Info(msg string, keyvals ...any) {
	a.inner.Info(msg, keyvals...)
}

// Warn logs msg at WARN level with optional structured key-value pairs.
func (a *Adapter) Warn(msg string, keyvals ...any) {
	a.inner.Warn(msg, keyvals...)
}

// Error logs msg at ERROR level with optional structured key-value pairs.
func (a *Adapter) Error(msg string, keyvals ...any) {
	a.inner.Error(msg, keyvals...)
}

// With returns a new ports.Logger with keyvals bound as permanent default
// attributes. All subsequent log calls on the returned Logger include these
// attributes without the caller needing to repeat them. The original Adapter
// is not modified. Multiple With calls accumulate — each call appends to the
// existing attribute set rather than replacing it.
func (a *Adapter) With(keyvals ...any) ports.Logger {
	return &Adapter{inner: a.inner.With(keyvals...)}
}
