package ports

import (
	"context"
	"sync"
)

// FakeEnrichmentPort is the in-package test double for EnrichmentPort. It is
// concurrency-safe so the §7.1 ready-queue scheduler can drive it from a worker
// pool, and it records every Enrich call (in completion order) so tests can
// assert dispatch ORDER, concurrency, and SCC-collapse behavior.
//
// Behavior is configured via exported fields:
//   - AvailableErr: returned by Available (nil = backend wired).
//   - EnrichFunc: optional per-call hook; when set it is invoked (after the
//     call is recorded) and its result returned, letting tests inject delays,
//     observe concurrency, or fail a specific node. When nil, Enrich returns a
//     deterministic summary derived from the unit's representative node ID.
//
// Recorded state is read via the accessor methods, which take the same lock the
// recording path uses.
type FakeEnrichmentPort struct {
	AvailableErr error
	EnrichFunc   func(ctx context.Context, nc NodeContext) (EnrichResult, error)

	mu       sync.Mutex
	calls    []NodeContext // every Enrich call, in completion-record order.
	inFlight int           // current concurrent Enrich calls.
	maxPar   int           // high-water mark of concurrent Enrich calls.
}

// Available reports backend availability, returning the configured AvailableErr
// (nil by default — a zero-value fake is "available").
func (f *FakeEnrichmentPort) Available(ctx context.Context) error {
	return f.AvailableErr
}

// Enrich records the call, tracks concurrency, and returns either the
// EnrichFunc result (if configured) or a deterministic summary derived from the
// representative node ID.
func (f *FakeEnrichmentPort) Enrich(ctx context.Context, nc NodeContext) (EnrichResult, error) {
	f.mu.Lock()
	f.calls = append(f.calls, nc)
	f.inFlight++
	if f.inFlight > f.maxPar {
		f.maxPar = f.inFlight
	}
	f.mu.Unlock()

	defer func() {
		f.mu.Lock()
		f.inFlight--
		f.mu.Unlock()
	}()

	if f.EnrichFunc != nil {
		return f.EnrichFunc(ctx, nc)
	}
	return EnrichResult{
		Summary:    "summary:" + nc.Node.Core.ID,
		Provenance: "fake-enrich@test@v0",
	}, nil
}

// Calls returns a copy of the recorded Enrich calls in completion-record order.
func (f *FakeEnrichmentPort) Calls() []NodeContext {
	f.mu.Lock()
	defer f.mu.Unlock()
	out := make([]NodeContext, len(f.calls))
	copy(out, f.calls)
	return out
}

// CallCount returns the number of Enrich calls recorded.
func (f *FakeEnrichmentPort) CallCount() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return len(f.calls)
}

// MaxParallel returns the observed high-water mark of concurrent Enrich calls.
// Tests use it to assert that independent dep-graph branches dispatch
// concurrently (NOT level-serial) per §1.1.17(c).
func (f *FakeEnrichmentPort) MaxParallel() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.maxPar
}

// CalledIDs returns the representative node ID of each recorded call, in
// completion-record order, for convenient ordering assertions.
func (f *FakeEnrichmentPort) CalledIDs() []string {
	f.mu.Lock()
	defer f.mu.Unlock()
	out := make([]string, len(f.calls))
	for i, c := range f.calls {
		out[i] = c.Node.Core.ID
	}
	return out
}
