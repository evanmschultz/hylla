package dgraph

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"sync"
	"sync/atomic"
	"testing"

	"github.com/dgraph-io/dgo/v250/protos/api"
	"github.com/evanmschultz/hylla/internal/batch"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// makeValidNodeN returns a NodeCore-valid code.* Node with a unique node id
// suffix so tests can distinguish items in Succeeded / Failed slices. Reuses
// the same Kind ↔ Ext-pointer invariants as node_test.go's makeValidNode.
func makeValidNodeN(suffix string) ports.Node {
	return ports.Node{
		Core: ports.NodeCore{
			ID: "func.Hello-" + suffix,
			ArtifactRef: core.ArtifactRef{
				ArtifactID: "github.com/example/repo",
				Branch:     "main",
			},
			Version: core.Version{Start: 1, End: core.OpenVersionEnd},
			Kind:    "code.Block",
		},
		CodeExt: &ports.CodeNodeExt{
			PackageImportPath: "github.com/example/repo/pkg",
			LanguageID:        "go",
		},
	}
}

// makeValidEdgeN returns a Validate-passing Edge with a SourceNodeID suffix so
// tests can correlate items in Succeeded / Failed slices. Reuses the baseline
// shape from edge_test.go's makeValidEdge per droplet_11_4 AC A10 (no
// redefinition of `validEdge`).
func makeValidEdgeN(suffix string) ports.Edge {
	e := makeValidEdge()
	e.SourceNodeID = "src-" + suffix
	return e
}

// TestWriteNodes_ClosedAdapter_ReturnsErrClosedBeforeValidationAndEmpty locks
// AC A2: checkOpen is the FIRST executable statement, BEFORE empty-slice
// handling AND BEFORE validation. A nil slice + closed adapter must surface
// errClosed (NOT the empty-slice short-circuit's nil return).
func TestWriteNodes_ClosedAdapter_ReturnsErrClosedBeforeValidationAndEmpty(t *testing.T) {
	t.Parallel()

	a := &Adapter{cfg: Config{PoolSize: 2}}
	a.closed.Store(true)

	if err := a.WriteNodes(context.Background(), nil); !errors.Is(err, errClosed) {
		t.Fatalf("closed-adapter WriteNodes(nil) = %v, want errClosed (NOT nil from empty-slice path)", err)
	}

	if err := a.WriteNodes(context.Background(), []ports.Node{makeValidNodeN("a")}); !errors.Is(err, errClosed) {
		t.Fatalf("closed-adapter WriteNodes([valid]) = %v, want errClosed", err)
	}
}

// TestWriteNodes_NilReceiver_ReturnsErrClosed routes a nil *Adapter through
// checkOpen without panicking, matching the WriteNode nil-safety contract.
func TestWriteNodes_NilReceiver_ReturnsErrClosed(t *testing.T) {
	t.Parallel()

	var a *Adapter
	err := a.WriteNodes(context.Background(), []ports.Node{makeValidNodeN("nil")})
	if !errors.Is(err, errClosed) {
		t.Fatalf("nil-receiver WriteNodes = %v, want errClosed", err)
	}
}

// TestWriteNodes_EmptySlice_ReturnsNilAfterOpenGuard verifies the empty-slice
// short-circuit fires only when the adapter is open. Open + nil/empty slice
// must return nil with zero validations and zero writes attempted.
func TestWriteNodes_EmptySlice_ReturnsNilAfterOpenGuard(t *testing.T) {
	t.Parallel()

	a := &Adapter{cfg: Config{PoolSize: 2}}

	if err := a.WriteNodes(context.Background(), nil); err != nil {
		t.Fatalf("open-adapter WriteNodes(nil) = %v, want nil", err)
	}
	if err := a.WriteNodes(context.Background(), []ports.Node{}); err != nil {
		t.Fatalf("open-adapter WriteNodes([]) = %v, want nil", err)
	}
}

// TestWriteNodes_AtomicValidationFailure_ZeroWrites covers AC A3 + A8: the
// first invalid node halts the batch with a validate-shaped error, no
// *batch.Result is returned (validation is atomic, not partial-failure), and
// no goroutines fan out (no panic on nil client).
func TestWriteNodes_AtomicValidationFailure_ZeroWrites(t *testing.T) {
	t.Parallel()

	a := &Adapter{cfg: Config{PoolSize: 4}}
	bad := makeValidNodeN("b")
	bad.Core.Kind = "" // triggers NodeCore.Validate failure

	nodes := []ports.Node{
		makeValidNodeN("a"),
		bad,
		makeValidNodeN("c"),
	}

	err := a.WriteNodes(context.Background(), nodes)
	if err == nil {
		t.Fatal("expected validation error, got nil")
	}
	if !strings.Contains(err.Error(), "dgraph: WriteNodes: validate item 1:") {
		t.Fatalf("error = %q, want prefix 'dgraph: WriteNodes: validate item 1:'", err.Error())
	}

	var asResult *batch.Result[ports.Node]
	if errors.As(err, &asResult) {
		t.Fatalf("validation failure should NOT round-trip as *batch.Result, got %#v", asResult)
	}
}

// TestWriteNodes_ContextCancelled_RecordsCtxErrPerFailure covers the
// cancellation-aware semaphore acquire branch for WriteNodes: a pre-cancelled
// ctx forces every goroutine's select to observe ctx.Done() first, recording
// each item as a Failure carrying ctx.Err(). The fan-out never touches the
// nil dgo client because the cancellation branch returns before sem acquire
// succeeds. AC A4 + A5 + A8: ctx.Done() respected internally, partial-failure
// returns as *batch.Result[ports.Node].
func TestWriteNodes_ContextCancelled_RecordsCtxErrPerFailure(t *testing.T) {
	t.Parallel()

	a := &Adapter{cfg: Config{PoolSize: 1}}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()

	nodes := []ports.Node{
		makeValidNodeN("a"),
		makeValidNodeN("b"),
		makeValidNodeN("c"),
	}

	err := a.WriteNodes(ctx, nodes)
	if err == nil {
		t.Fatal("expected partial-failure error from cancelled-ctx fan-out, got nil")
	}

	var got *batch.Result[ports.Node]
	if !errors.As(err, &got) {
		t.Fatalf("errors.As did not extract *batch.Result[ports.Node]: err = %v", err)
	}
	if got == nil {
		t.Fatal("errors.As populated nil *Result")
	}
	if len(got.Failed) == 0 {
		t.Fatal("Failed is empty on cancelled context, want all-fail")
	}
	if len(got.Succeeded) != 0 {
		t.Errorf("Succeeded len = %d, want 0 (all goroutines should observe ctx.Done())", len(got.Succeeded))
	}
	for i, f := range got.Failed {
		if f.Err == nil {
			t.Errorf("Failed[%d].Err is nil", i)
		}
		if !errors.Is(f.Err, context.Canceled) {
			t.Errorf("Failed[%d].Err = %v, want errors.Is(_, context.Canceled)", i, f.Err)
		}
		if f.Item.Core.ID == "" {
			t.Errorf("Failed[%d].Item.Core.ID is empty (input not retained)", i)
		}
	}
}

// TestWriteNodes_PartialFailure_TxnFactoryAllError exercises the post-
// validation fan-out path with an injected txnFactory whose Mutate always
// errors. Verifies that the per-item WriteNode errors collect into a
// *batch.Result[ports.Node] error round-tripping via errors.As, with no
// successes recorded. AC A5 + A8: errors.As round-trip for the Node result.
func TestWriteNodes_PartialFailure_TxnFactoryAllError(t *testing.T) {
	t.Parallel()

	a := &Adapter{
		cfg:        Config{PoolSize: 2},
		txnFactory: func() dgraphTxn { return newConcurrentFakeTxn(nil, errors.New("boom")) },
	}
	nodes := []ports.Node{
		makeValidNodeN("a"),
		makeValidNodeN("b"),
		makeValidNodeN("c"),
	}

	err := a.WriteNodes(context.Background(), nodes)
	if err == nil {
		t.Fatal("expected partial-failure error, got nil")
	}

	var got *batch.Result[ports.Node]
	if !errors.As(err, &got) {
		t.Fatalf("errors.As did not extract *batch.Result[ports.Node]: err = %v", err)
	}
	if len(got.Succeeded) != 0 {
		t.Errorf("Succeeded len = %d, want 0", len(got.Succeeded))
	}
	if len(got.Failed) != 3 {
		t.Fatalf("Failed len = %d, want 3", len(got.Failed))
	}
	for i, f := range got.Failed {
		if f.Err == nil {
			t.Errorf("Failed[%d].Err is nil", i)
		}
		if !strings.Contains(f.Err.Error(), "boom") {
			t.Errorf("Failed[%d].Err = %v, want underlying 'boom' preserved", i, f.Err)
		}
	}
}

// TestWriteNodes_FullSuccess_ReturnsNil verifies the all-success fan-out
// path returns nil per batch.Result godoc: callers MUST NOT receive a
// *Result with empty Failed. Uses a concurrent-safe fakeTxn that succeeds
// for every node.
func TestWriteNodes_FullSuccess_ReturnsNil(t *testing.T) {
	t.Parallel()

	a := &Adapter{
		cfg:        Config{PoolSize: 3},
		txnFactory: func() dgraphTxn { return newConcurrentFakeTxn([]byte(`{"rows":[]}`), nil) },
	}
	nodes := []ports.Node{
		makeValidNodeN("a"),
		makeValidNodeN("b"),
		makeValidNodeN("c"),
	}

	if err := a.WriteNodes(context.Background(), nodes); err != nil {
		t.Fatalf("WriteNodes all-success = %v, want nil", err)
	}
}

// TestWriteNodes_PoolSizeZero_DefaultsToOne verifies the defensive default in
// poolCapacity(): a hand-constructed Adapter without PoolSize set still makes
// progress. We rely on the ctx-cancel partial-failure path so the test does
// not depend on a live txn surface.
func TestWriteNodes_PoolSizeZero_DefaultsToOne(t *testing.T) {
	t.Parallel()

	a := &Adapter{} // cfg.PoolSize == 0
	ctx, cancel := context.WithCancel(context.Background())
	cancel()

	nodes := []ports.Node{makeValidNodeN("a"), makeValidNodeN("b")}
	err := a.WriteNodes(ctx, nodes)
	if err == nil {
		t.Fatal("expected partial-failure error, got nil")
	}
	var got *batch.Result[ports.Node]
	if !errors.As(err, &got) {
		t.Fatalf("errors.As did not extract *batch.Result[ports.Node]: err = %v", err)
	}
	if len(got.Failed) != 2 {
		t.Fatalf("Failed len = %d, want 2", len(got.Failed))
	}
}

// TestWriteEdges_ClosedAdapter_ReturnsErrClosedBeforeValidation locks droplet
// 11_4 A2: checkOpen is the FIRST executable statement, BEFORE empty-slice
// handling AND BEFORE validation. We pass a nil slice + closed adapter; if
// the empty-slice short-circuit fired first the caller would see nil, but
// the contract demands errClosed.
func TestWriteEdges_ClosedAdapter_ReturnsErrClosedBeforeValidation(t *testing.T) {
	t.Parallel()

	a := &Adapter{cfg: Config{PoolSize: 2}}
	a.closed.Store(true)

	err := a.WriteEdges(context.Background(), nil)
	if !errors.Is(err, errClosed) {
		t.Fatalf("closed-adapter WriteEdges(nil) = %v, want errClosed (NOT nil from empty-slice path)", err)
	}

	err = a.WriteEdges(context.Background(), []ports.Edge{makeValidEdgeN("a"), makeValidEdgeN("b")})
	if !errors.Is(err, errClosed) {
		t.Fatalf("closed-adapter WriteEdges([valid]) = %v, want errClosed", err)
	}
}

// TestWriteEdges_NilReceiver_ReturnsErrClosed routes a nil *Adapter receiver
// through checkOpen rather than panicking.
func TestWriteEdges_NilReceiver_ReturnsErrClosed(t *testing.T) {
	t.Parallel()

	var a *Adapter
	err := a.WriteEdges(context.Background(), []ports.Edge{makeValidEdgeN("nil")})
	if !errors.Is(err, errClosed) {
		t.Fatalf("nil-receiver WriteEdges = %v, want errClosed", err)
	}
}

// TestWriteEdges_EmptySlice_ReturnsNilAfterOpenGuard verifies the empty-slice
// short-circuit fires only when the adapter is open. Open + nil slice => nil.
func TestWriteEdges_EmptySlice_ReturnsNilAfterOpenGuard(t *testing.T) {
	t.Parallel()

	a := &Adapter{cfg: Config{PoolSize: 2}}

	if err := a.WriteEdges(context.Background(), nil); err != nil {
		t.Fatalf("open-adapter WriteEdges(nil) = %v, want nil", err)
	}
	if err := a.WriteEdges(context.Background(), []ports.Edge{}); err != nil {
		t.Fatalf("open-adapter WriteEdges([]) = %v, want nil", err)
	}
}

// TestWriteEdges_AtomicValidationFailure_ZeroWrites covers droplet_11_4 A3 +
// A8: validation fails atomically — the first invalid item halts the batch,
// no per-item *batch.Result is returned (validation errors are not partial-
// failure events), and no goroutines are launched.
func TestWriteEdges_AtomicValidationFailure_ZeroWrites(t *testing.T) {
	t.Parallel()

	a := &Adapter{cfg: Config{PoolSize: 4}}
	edges := []ports.Edge{
		makeValidEdgeN("a"),
		// Empty SourceNodeID isolates the validate-on-source-node-id
		// invariant. ArtifactRef is populated so the test does NOT
		// short-circuit on the R3 ArtifactRef.ArtifactID guard that fires
		// before SourceNodeID in Edge.Validate.
		{
			TargetNodeID:   "t",
			RelationKind:   "r",
			AlgoProvenance: "p",
			AlgoConfidence: 0.5,
			ArtifactRef: core.ArtifactRef{
				ArtifactID: "github.com/example/repo",
				Branch:     "main",
			},
			ConfidenceTier: ports.EXTRACTED,
		},
		makeValidEdgeN("c"),
	}

	err := a.WriteEdges(context.Background(), edges)
	if err == nil {
		t.Fatal("expected validation error, got nil")
	}
	if !strings.Contains(err.Error(), "dgraph: WriteEdges: validate item 1:") {
		t.Fatalf("error = %q, want prefix 'dgraph: WriteEdges: validate item 1:'", err.Error())
	}

	var asResult *batch.Result[ports.Edge]
	if errors.As(err, &asResult) {
		t.Fatalf("validation failure should NOT round-trip as *batch.Result, got %#v", asResult)
	}
}

// TestWriteEdges_PartialFailure_RoundTripsBatchResultEdge is the canonical
// AC A7 + CE-5 lock: on partial-failure the error round-trips through
// `errors.As(err, &target *batch.Result[ports.Edge])`.
//
// All-valid edges fed into an open Adapter with nil client. Every fan-out
// call to WriteEdge passes Validate, then fails on the nil-client guard
// inside WriteEdge — accumulating as *batch.Result[ports.Edge]{Failed: [...]}.
func TestWriteEdges_PartialFailure_RoundTripsBatchResultEdge(t *testing.T) {
	t.Parallel()

	a := &Adapter{cfg: Config{PoolSize: 3}}
	edges := []ports.Edge{makeValidEdgeN("a"), makeValidEdgeN("b"), makeValidEdgeN("c")}

	err := a.WriteEdges(context.Background(), edges)
	if err == nil {
		t.Fatal("expected partial-failure error, got nil")
	}

	var got *batch.Result[ports.Edge]
	if !errors.As(err, &got) {
		t.Fatalf("errors.As did not extract *batch.Result[ports.Edge]: err = %v", err)
	}
	if got == nil {
		t.Fatal("errors.As populated nil *Result")
	}
	if len(got.Succeeded) != 0 {
		t.Errorf("Succeeded len = %d, want 0 (all-fail path), got %v", len(got.Succeeded), got.Succeeded)
	}
	if len(got.Failed) != 3 {
		t.Fatalf("Failed len = %d, want 3", len(got.Failed))
	}
	for i, f := range got.Failed {
		if f.Err == nil {
			t.Errorf("Failed[%d].Err is nil", i)
		}
		if !errors.Is(f.Err, errClientNotInitialized) {
			t.Errorf("Failed[%d].Err = %v, want errors.Is(_, errClientNotInitialized)", i, f.Err)
		}
		if f.Item.SourceNodeID == "" {
			t.Errorf("Failed[%d].Item.SourceNodeID is empty (input not retained)", i)
		}
	}
	if !errors.Is(err, errClientNotInitialized) {
		t.Error("errors.Is(err, errClientNotInitialized) = false; want true via Unwrap chain")
	}
}

// TestWriteEdges_ContextCancelled_RecordsCtxErrPerFailure covers the
// cancellation-aware semaphore acquire branch: a pre-cancelled ctx forces
// every goroutine's select to observe ctx.Done() first, recording each item
// as a Failure carrying ctx.Err().
func TestWriteEdges_ContextCancelled_RecordsCtxErrPerFailure(t *testing.T) {
	t.Parallel()

	a := &Adapter{cfg: Config{PoolSize: 1}}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()

	edges := []ports.Edge{makeValidEdgeN("a"), makeValidEdgeN("b"), makeValidEdgeN("c")}

	err := a.WriteEdges(ctx, edges)
	if err == nil {
		t.Fatal("expected error from cancelled-ctx fan-out, got nil")
	}

	var got *batch.Result[ports.Edge]
	if !errors.As(err, &got) {
		t.Fatalf("errors.As did not extract *batch.Result[ports.Edge]: err = %v", err)
	}
	if len(got.Failed) == 0 {
		t.Fatal("Failed is empty on cancelled context, want all-fail")
	}
	for i, f := range got.Failed {
		if f.Err == nil {
			t.Errorf("Failed[%d].Err is nil", i)
		}
	}
}

// TestWriteEdges_FullSuccess_ReturnsNil verifies the all-success fan-out
// path returns nil (no *Result on zero failures). Uses a concurrent-safe
// fakeTxn returning an empty edge-existence lookup payload.
//
// R3 (2026-05-22): WriteEdge now reads scope directly from edge.ArtifactRef
// (no source-node lookup) so the pre-mutate query response only needs to
// surface any existing edge_version_start rows — an empty `existing` array
// means "no forward-only conflict" and the per-item mutation proceeds.
func TestWriteEdges_FullSuccess_ReturnsNil(t *testing.T) {
	t.Parallel()

	scopeJSON := []byte(`{
	  "existing": []
	}`)
	a := &Adapter{
		cfg:        Config{PoolSize: 3},
		txnFactory: func() dgraphTxn { return newConcurrentFakeTxn(scopeJSON, nil) },
	}
	edges := []ports.Edge{makeValidEdgeN("a"), makeValidEdgeN("b"), makeValidEdgeN("c")}

	if err := a.WriteEdges(context.Background(), edges); err != nil {
		t.Fatalf("WriteEdges all-success = %v, want nil", err)
	}
}

// TestWriteEdges_PoolSizeZero_DefaultsToOne covers the defensive default:
// a hand-constructed Adapter without PoolSize set must still make progress.
// We rely on the nil-client partial-failure path to observe progress.
func TestWriteEdges_PoolSizeZero_DefaultsToOne(t *testing.T) {
	t.Parallel()

	a := &Adapter{} // cfg.PoolSize == 0
	edges := []ports.Edge{makeValidEdgeN("a"), makeValidEdgeN("b")}

	err := a.WriteEdges(context.Background(), edges)
	if err == nil {
		t.Fatal("expected nil-client partial-failure error, got nil")
	}

	var got *batch.Result[ports.Edge]
	if !errors.As(err, &got) {
		t.Fatalf("errors.As did not extract *batch.Result[ports.Edge]: err = %v", err)
	}
	if len(got.Failed) != 2 {
		t.Fatalf("Failed len = %d, want 2", len(got.Failed))
	}
}

// TestWriteEdges_PartialFailureErrorMessage_ContainsCount confirms the
// embedded *batch.Result.Error() message follows the "batch: N/M items
// failed" format inherited from internal/batch.
func TestWriteEdges_PartialFailureErrorMessage_ContainsCount(t *testing.T) {
	t.Parallel()

	a := &Adapter{cfg: Config{PoolSize: 2}}
	edges := []ports.Edge{makeValidEdgeN("a"), makeValidEdgeN("b")}

	err := a.WriteEdges(context.Background(), edges)
	if err == nil {
		t.Fatal("expected partial-failure error, got nil")
	}
	if !strings.Contains(err.Error(), "batch: 2/2 items failed") {
		t.Fatalf("err.Error() = %q, want substring 'batch: 2/2 items failed'", err.Error())
	}
}

// TestWriteNodes_PartialFailureErrorMessage_ContainsCount confirms the same
// embedded *batch.Result.Error() format applies to the Node partial-failure
// surface.
func TestWriteNodes_PartialFailureErrorMessage_ContainsCount(t *testing.T) {
	t.Parallel()

	a := &Adapter{cfg: Config{PoolSize: 2}}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()

	nodes := []ports.Node{makeValidNodeN("a"), makeValidNodeN("b")}

	err := a.WriteNodes(ctx, nodes)
	if err == nil {
		t.Fatal("expected partial-failure error, got nil")
	}
	if !strings.Contains(err.Error(), "batch: 2/2 items failed") {
		t.Fatalf("err.Error() = %q, want substring 'batch: 2/2 items failed'", err.Error())
	}
}

// TestWriteNodes_PoolBoundsConcurrency verifies that the buffered semaphore
// caps concurrent in-flight WriteNode invocations at cfg.PoolSize. The
// injected fakeTxn measures concurrency inside Mutate (where the WriteNode
// goroutine actually holds the semaphore slot) and asserts the high-water
// mark never exceeds PoolSize.
func TestWriteNodes_PoolBoundsConcurrency(t *testing.T) {
	t.Parallel()

	const poolSize = 2
	const items = 8

	var (
		active  atomic.Int32
		highest atomic.Int32
	)
	bumpHighest := func(cur int32) {
		for {
			h := highest.Load()
			if cur <= h || highest.CompareAndSwap(h, cur) {
				return
			}
		}
	}

	a := &Adapter{
		cfg: Config{PoolSize: poolSize},
		txnFactory: func() dgraphTxn {
			return &concurrencyTrackingTxn{
				onMutate: func() {
					cur := active.Add(1)
					bumpHighest(cur)
					// Brief spin so concurrent goroutines have a chance to overlap.
					for i := 0; i < 1000; i++ {
						_ = i
					}
					active.Add(-1)
				},
			}
		},
	}

	nodes := make([]ports.Node, items)
	for i := range nodes {
		nodes[i] = makeValidNodeN(fmt.Sprintf("%d", i))
	}

	if err := a.WriteNodes(context.Background(), nodes); err != nil {
		t.Fatalf("WriteNodes = %v, want nil", err)
	}

	if got := highest.Load(); got > poolSize {
		t.Errorf("observed %d concurrent Mutate calls; semaphore should bound at PoolSize=%d", got, poolSize)
	}
}

// concurrentFakeTxn is a concurrent-safe dgraphTxn used by batch fan-out tests.
// The existing node_test.go fakeTxn races under -race when WriteNodes /
// WriteEdges fan out across multiple goroutines (its int counters and
// mutate-slice append are unsynchronized). concurrentFakeTxn protects all
// mutable state with a mutex so the fan-out tests pass under -race while
// keeping the assertions test-readable.
type concurrentFakeTxn struct {
	mu        sync.Mutex
	queryJSON []byte
	mutateErr error
}

func newConcurrentFakeTxn(queryJSON []byte, mutateErr error) *concurrentFakeTxn {
	return &concurrentFakeTxn{queryJSON: queryJSON, mutateErr: mutateErr}
}

func (f *concurrentFakeTxn) QueryWithVars(_ context.Context, _ string, _ map[string]string) (*api.Response, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return &api.Response{Json: f.queryJSON}, nil
}

func (f *concurrentFakeTxn) Mutate(_ context.Context, _ *api.Mutation) (*api.Response, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.mutateErr != nil {
		return nil, f.mutateErr
	}
	return &api.Response{}, nil
}

func (f *concurrentFakeTxn) Do(_ context.Context, _ *api.Request) (*api.Response, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return &api.Response{}, nil
}

func (f *concurrentFakeTxn) Discard(_ context.Context) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	return nil
}

// concurrencyTrackingTxn invokes onMutate inside Mutate so the
// PoolBoundsConcurrency test can measure the high-water mark of concurrent
// in-flight Mutate calls (which is where each fan-out goroutine is actually
// holding the semaphore slot). QueryWithVars returns an empty rows response
// so forward-only checks permit the insert.
type concurrencyTrackingTxn struct {
	onMutate func()
}

func (f *concurrencyTrackingTxn) QueryWithVars(_ context.Context, _ string, _ map[string]string) (*api.Response, error) {
	return &api.Response{Json: []byte(`{"rows":[]}`)}, nil
}

func (f *concurrencyTrackingTxn) Mutate(_ context.Context, _ *api.Mutation) (*api.Response, error) {
	if f.onMutate != nil {
		f.onMutate()
	}
	return &api.Response{}, nil
}

func (f *concurrencyTrackingTxn) Do(_ context.Context, _ *api.Request) (*api.Response, error) {
	return &api.Response{}, nil
}

func (f *concurrencyTrackingTxn) Discard(_ context.Context) error {
	return nil
}
