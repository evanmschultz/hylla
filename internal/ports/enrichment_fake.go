package ports

import (
	"context"
	"sync"
	"time"
)

// FakeEnrichmentPort is the in-package test double for EnrichmentPort. It is
// concurrency-safe so the §7.1 ready-queue scheduler can drive it from a worker
// pool, and it records every Enrich call (in dispatch order) so tests can
// assert dispatch ORDER, concurrency, and SCC-collapse behavior.
//
// Behavior is configured via exported fields:
//   - AvailableErr: returned by Available (nil = backend wired).
//   - Summary: the constant Summary string returned by every Enrich call.
//     Defaults to "enriched" when the zero value is non-empty; callers that
//     need a non-empty default should set this explicitly.
//   - Err: returned by every Enrich call (nil by default).
//   - Delay: how long Enrich sleeps before returning, acting as a timing
//     fixture that exercises the scheduler's concurrency paths. Sleep is
//     ctx-cancellable; Delay is constant DATA, not behavioral simulation.
//
// Recorded state is read via the accessor methods, which take the same lock the
// recording path uses.
type FakeEnrichmentPort struct {
	AvailableErr error
	Summary      string
	Err          error
	Delay        time.Duration

	mu       sync.Mutex
	calls    []NodeContext // every Enrich call, in dispatch-record order.
	inFlight int           // current concurrent Enrich calls.
	maxPar   int           // high-water mark of concurrent Enrich calls.
}

// Available reports backend availability, returning the configured AvailableErr
// (nil by default — a zero-value fake is "available").
func (f *FakeEnrichmentPort) Available(ctx context.Context) error {
	return f.AvailableErr
}

// Enrich records the call, tracks concurrency, sleeps for the preset Delay
// (ctx-cancellable), then returns the constant Summary and Err. It never
// inspects nc to derive the return value.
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

	if f.Delay > 0 {
		select {
		case <-time.After(f.Delay):
		case <-ctx.Done():
			return EnrichResult{}, ctx.Err()
		}
	}

	return EnrichResult{
		Summary:    f.Summary,
		Provenance: "fake-enrich@test@v0",
	}, f.Err
}

// Calls returns a copy of the recorded Enrich calls in dispatch-record order.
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
// dispatch-record order, for convenient ordering assertions.
func (f *FakeEnrichmentPort) CalledIDs() []string {
	f.mu.Lock()
	defer f.mu.Unlock()
	out := make([]string, len(f.calls))
	for i, c := range f.calls {
		out[i] = c.Node.Core.ID
	}
	return out
}
