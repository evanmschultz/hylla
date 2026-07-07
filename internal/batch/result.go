// Package batch declares the canonical partial-failure outcome type for any
// operation that takes N inputs, attempts each, and reports per-item
// success/failure independently.
//
// Use Result[T] as the wrapped-error return for any batch port method. The
// rebuild StoragePort uses it for WriteNodes / WriteEdges; future
// AlgorithmRegistry RegisterMany, enrichment bulk inserts, provenance batch
// writes, and document-ingest pipelines all share the same shape via the
// type parameter.
//
// Callers MUST NOT construct *Result when no failures occurred — the nil
// error return signals full success. Returning a *Result with empty Failed
// is a fail-loud violation per SPEC §2.10 silent-precedence prohibition.
package batch

import "fmt"

// Result is the canonical partial-failure batch outcome carrying the items
// that succeeded and per-item Failure records for those that did not. It
// implements the `error` interface so callers can return *Result[T] directly
// where an error is expected, and use errors.As to extract the structured
// payload.
//
// Semantics:
//   - len(Failed) == 0: callers MUST NOT return a *Result; return nil.
//   - len(Succeeded) == 0 && len(Failed) > 0: total failure.
//   - len(Succeeded) > 0 && len(Failed) > 0: partial success — retry
//     drives off Failed only.
//
// Each Failure pairs the original input T with the per-item error so the
// caller can retry exactly the failed items without re-deriving identity
// from indices or zero-value sentinels.
type Result[T any] struct {
	// Succeeded lists the inputs whose per-item operation committed
	// successfully. Empty slice signals total failure when Failed is
	// non-empty.
	Succeeded []T

	// Failed lists the per-item failures with original input retained for
	// retry. Always non-empty when a *Result is returned as an error per the
	// package-level fail-loud rule.
	Failed []Failure[T]
}

// Failure pairs an input item with the per-item error explaining why a
// batch op could not complete it. Item retains the original T so callers
// can retry without re-derivation. Err is always non-nil for a Failure
// that appears in a Result.Failed slice.
type Failure[T any] struct {
	// Item is the original input that failed. Callers retry exactly this
	// value rather than re-deriving identity from indices or zero-value
	// sentinels.
	Item T

	// Err is the per-item error explaining the failure. Always non-nil for
	// a Failure stored in Result.Failed.
	Err error
}

// Error formats the batch outcome for logs and error chains. Returns the
// empty string when Failed is empty (callers MUST NOT construct a *Result
// without failures, per Result's godoc — but Error still degrades safely
// rather than panicking).
func (r *Result[T]) Error() string {
	if len(r.Failed) == 0 {
		return ""
	}
	total := len(r.Succeeded) + len(r.Failed)
	return fmt.Sprintf("batch: %d/%d items failed", len(r.Failed), total)
}

// Unwrap surfaces per-item failure errors so errors.Is / errors.As can
// walk the chain to any sentinel returned by an individual item. Returns
// a fresh slice (no aliasing of internal storage) so callers can iterate
// safely.
func (r *Result[T]) Unwrap() []error {
	out := make([]error, len(r.Failed))
	for i, f := range r.Failed {
		out[i] = f.Err
	}
	return out
}
