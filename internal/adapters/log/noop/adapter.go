// Package noop provides a no-operation Logger adapter that silently discards
// all log output. It satisfies the ports.Logger interface without writing
// anything anywhere.
//
// Use this adapter in tests where log noise would obscure test output, or in
// quiet-mode operation where callers explicitly want no logging. Silently
// discarding messages IS the design intent for this adapter — it is not a case
// of silent default coercion or fail-quiet behaviour (per [[fail-loud-always]]).
// The choice of whether to use a NoOp logger vs. a real adapter is made by the
// caller at construction time, not by this package.
package noop

import "github.com/evanmschultz/hylla-next/internal/ports"

// Compile-time assertion: *Adapter must satisfy ports.Logger.
var _ ports.Logger = (*Adapter)(nil)

// Adapter is a no-operation Logger. It has no fields because it does not store,
// route, or buffer any log output. All method calls are silently discarded.
// Adapter is safe for concurrent use by multiple goroutines.
type Adapter struct{}

// New returns a new no-operation Logger. The constructor is zero-argument
// because there is nothing to configure for an adapter that discards all
// output.
func New() *Adapter {
	return &Adapter{}
}

// Debug silently discards the log message. It satisfies ports.Logger.Debug.
func (a Adapter) Debug(_ string, _ ...any) {}

// Info silently discards the log message. It satisfies ports.Logger.Info.
func (a Adapter) Info(_ string, _ ...any) {}

// Warn silently discards the log message. It satisfies ports.Logger.Warn.
func (a Adapter) Warn(_ string, _ ...any) {}

// Error silently discards the log message. It satisfies ports.Logger.Error.
func (a Adapter) Error(_ string, _ ...any) {}

// With returns a new Adapter. Because all output is discarded, binding
// additional structured attributes has no observable effect — With-chaining
// is also a no-op. The returned Logger satisfies ports.Logger and may be
// called without panic.
func (a Adapter) With(_ ...any) ports.Logger {
	return &Adapter{}
}
