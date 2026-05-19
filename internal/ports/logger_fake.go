// Package ports declares the rebuild's language-agnostic port interfaces.
// See types.go for the DTO types used by these interfaces.
package ports

// FakeLogCall records a single log method invocation on FakeLogger. It
// captures the level (as a string matching the method name), the message, and
// any additional key-value pairs passed by the caller.
type FakeLogCall struct {
	// Level is the log level string matching the method that was called:
	// "DEBUG", "INFO", "WARN", or "ERROR".
	Level string

	// Msg is the message string passed to the log method.
	Msg string

	// Keyvals are the variadic key-value pairs passed to the log method.
	// Nil when the caller passed no keyvals.
	Keyvals []any
}

// FakeLogger is a configurable test double for the Logger port. It records
// every log method invocation in its Calls slice, allowing callers to assert
// on what was logged and at what level. It is safe to use in package ports (not
// ports_test) so that service-layer test packages can import it directly without
// a circular dependency.
//
// Zero-value behaviour: all log methods succeed without panicking and record
// their calls in Calls. No output is produced. This is explicit and expected —
// callers that need to assert logged output must inspect Calls after the call.
//
// With semantics (Impl A — isolated Calls per child): FakeLogger.With returns a
// NEW *FakeLogger whose Calls slice is independent of the parent's Calls slice.
// Calls made through a With-derived logger are recorded ONLY in that logger's
// own Calls; the parent's Calls is never mutated by calls through a child. The
// child's WithAttrs accumulates the parent's attrs plus the new keyvals (merged,
// not overwritten), reflecting the structured context chain.
type FakeLogger struct {
	// Calls is the slice of log method invocations recorded on this logger.
	// Each call to Debug, Info, Warn, or Error appends one FakeLogCall entry.
	// Calls through a With-derived child are NOT recorded here (Impl A
	// isolation — see type-level doc).
	Calls []FakeLogCall

	// WithAttrs holds the key-value pairs bound to this logger via With. When
	// this logger was returned by a With call, WithAttrs contains all attrs
	// accumulated across the With chain (parent attrs prepended, new attrs
	// appended). Service-package tests can inspect WithAttrs to verify that
	// structured context was threaded correctly.
	WithAttrs []any
}

// Debug implements Logger. It appends a FakeLogCall with Level "DEBUG" to
// Calls. keyvals are stored verbatim; nil when no keyvals were passed.
func (f *FakeLogger) Debug(msg string, keyvals ...any) {
	f.Calls = append(f.Calls, FakeLogCall{Level: "DEBUG", Msg: msg, Keyvals: keyvals})
}

// Info implements Logger. It appends a FakeLogCall with Level "INFO" to
// Calls. keyvals are stored verbatim; nil when no keyvals were passed.
func (f *FakeLogger) Info(msg string, keyvals ...any) {
	f.Calls = append(f.Calls, FakeLogCall{Level: "INFO", Msg: msg, Keyvals: keyvals})
}

// Warn implements Logger. It appends a FakeLogCall with Level "WARN" to
// Calls. keyvals are stored verbatim; nil when no keyvals were passed.
func (f *FakeLogger) Warn(msg string, keyvals ...any) {
	f.Calls = append(f.Calls, FakeLogCall{Level: "WARN", Msg: msg, Keyvals: keyvals})
}

// Error implements Logger. It appends a FakeLogCall with Level "ERROR" to
// Calls. keyvals are stored verbatim; nil when no keyvals were passed.
func (f *FakeLogger) Error(msg string, keyvals ...any) {
	f.Calls = append(f.Calls, FakeLogCall{Level: "ERROR", Msg: msg, Keyvals: keyvals})
}

// With implements Logger. It returns a NEW *FakeLogger (as a Logger interface
// value) with WithAttrs pre-populated from the accumulated chain: the parent's
// existing WithAttrs are prepended and keyvals are appended. The parent's own
// Calls and WithAttrs fields are never modified (Impl A isolation). The
// returned logger's Calls slice starts empty and is independent of the parent's.
func (f *FakeLogger) With(keyvals ...any) Logger {
	merged := make([]any, len(f.WithAttrs)+len(keyvals))
	copy(merged, f.WithAttrs)
	copy(merged[len(f.WithAttrs):], keyvals)
	return &FakeLogger{WithAttrs: merged}
}
