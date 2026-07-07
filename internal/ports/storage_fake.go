// Package ports declares the rebuild's language-agnostic port interfaces.
// See types.go for the DTO types used by these interfaces.
package ports

import (
	"context"
	"sync"

	"github.com/evanmschultz/hylla/internal/core"
)

// UpsertArtifactCall records a single UpsertArtifact invocation on FakeStorage.
// It captures the ArtifactRef and ArtifactMeta passed by the caller.
type UpsertArtifactCall struct {
	// Ref is the ArtifactRef passed to UpsertArtifact.
	Ref core.ArtifactRef

	// Meta is the ArtifactMeta passed to UpsertArtifact.
	Meta ArtifactMeta
}

// ReadNodeCall records a single ReadNode invocation on FakeStorage. It captures
// the ArtifactRef and node ID passed by the caller.
type ReadNodeCall struct {
	// Ref is the ArtifactRef passed to ReadNode.
	Ref core.ArtifactRef

	// ID is the node ID passed to ReadNode.
	ID string
}

// ReadArtifactCall records a single ReadArtifact invocation on FakeStorage.
// It captures the ArtifactRef passed by the caller.
type ReadArtifactCall struct {
	// Ref is the ArtifactRef passed to ReadArtifact.
	Ref core.ArtifactRef
}

// DeleteNodesByFilePathCall records a single DeleteNodesByFilePath invocation
// on FakeStorage. It captures the ArtifactRef and the file-path set passed by
// the caller so incremental-re-ingest tests can assert exactly which files were
// evicted.
type DeleteNodesByFilePathCall struct {
	// Ref is the ArtifactRef passed to DeleteNodesByFilePath.
	Ref core.ArtifactRef

	// FilePaths is the file-path set passed to DeleteNodesByFilePath. Stored
	// as a copy so a later mutation of the caller's slice does not retroactively
	// change the recorded call.
	FilePaths []string
}

// FakeStorage is a configurable test double for StoragePort. It is safe to use
// in package ports (not ports_test) so that service-layer test packages can
// import it directly without a circular dependency. Tests set per-method
// behavior knobs before calling the corresponding method; the fake returns them
// verbatim.
//
// Validation behavior: Write* methods call node.Core.Validate(&node) or
// edge.Validate() BEFORE recording the call. Validation failure short-circuits
// the call — the input is NOT recorded and the error is returned. This mirrors
// the SPEC §2.10 fail-loud invariants that both FakeStorage and the DGraph
// adapter (DROP_11) must enforce.
//
// Batch all-or-nothing: WriteNodes and WriteEdges validate every item first; if
// any item fails validation, zero writes are committed (no partial recording).
// Only after all items pass validation are they recorded and the configured
// WriteNodesErr / WriteEdgesErr returned.
//
// Concurrent-safety: all methods hold mu.Lock() before mutating Calls slices or
// CloseCalled. FakeStorage is safe to use across goroutines per §1.1.17.
//
// Zero-value behavior: all Err knobs default nil (success path). Callers that
// need error returns must set the appropriate Err field before the call. No
// silent coercion occurs.
//
// Authoritative source: SPEC §2.10 "Rebuild StoragePort specification".
type FakeStorage struct {
	// Behavior knobs — set by tests to control return values.

	// UpsertArtifactErr is returned by UpsertArtifact. Nil means success.
	UpsertArtifactErr error

	// DeleteArtifactErr is returned by DeleteArtifact. Nil means success.
	DeleteArtifactErr error

	// DeleteNodesByFilePathErr is returned by DeleteNodesByFilePath after the
	// empty-path no-op short-circuit. Nil means success. When non-nil the call
	// is still recorded (the failure is a storage error, not a no-op).
	DeleteNodesByFilePathErr error

	// WriteNodeErr is returned by WriteNode after validation passes. Nil means
	// success. If WriteNodeErr is non-nil, the call is still recorded (validation
	// passed; the failure is a storage error, not a validation error).
	WriteNodeErr error

	// WriteNodesErr is returned by WriteNodes after all validations pass. Nil
	// means success for the entire batch. If WriteNodesErr is non-nil, all
	// inputs are still recorded (validation passed). Callers that need to test
	// partial-success handling should set WriteNodesErr to a
	// *batch.Result[Node] value per SPEC §2.10.
	WriteNodesErr error

	// WriteEdgeErr is returned by WriteEdge after validation passes. Nil means
	// success. If WriteEdgeErr is non-nil, the call is still recorded.
	WriteEdgeErr error

	// WriteEdgesErr is returned by WriteEdges after all validations pass. Nil
	// means success for the entire batch. Callers that need to test
	// partial-success handling should set WriteEdgesErr to a
	// *batch.Result[Edge] value per SPEC §2.10.
	WriteEdgesErr error

	// ReadNodeResult is returned by ReadNode when ReadNodeErr is nil.
	ReadNodeResult Node

	// ReadNodeErr is returned by ReadNode. If non-nil, ReadNode returns
	// (Node{}, ReadNodeErr). Set to ErrArtifactNotFound to exercise the
	// sentinel-error path; errors.Is(err, ErrArtifactNotFound) will return true.
	ReadNodeErr error

	// ReadArtifactResult is returned by ReadArtifact when ReadArtifactErr is nil.
	ReadArtifactResult ArtifactMeta

	// ReadArtifactErr is returned by ReadArtifact. If non-nil, ReadArtifact
	// returns (ArtifactMeta{}, ReadArtifactErr). Set to ErrArtifactNotFound to
	// exercise the sentinel-error path; errors.Is(err, ErrArtifactNotFound) will
	// return true.
	ReadArtifactErr error

	// QueryNodesResult is returned by QueryNodes when QueryNodesErr is nil.
	QueryNodesResult []Node

	// QueryNodesErr is returned by QueryNodes. Nil means success.
	QueryNodesErr error

	// QueryEdgesResult is returned by QueryEdges when QueryEdgesErr is nil and
	// the QueryEdgesSeq has been exhausted (or was never set). The result is
	// returned verbatim — no filtering is applied. Set this field to the exact
	// slice the test expects the caller to receive for the single-call case.
	QueryEdgesResult []Edge

	// QueryEdgesSeq is a per-call recorded sequence of preset responses for
	// multi-call scenarios (e.g. Neighbors "both", which fires an out-query
	// followed by an in-query). Each QueryEdges call consumes the next element
	// in order: call 0 returns QueryEdgesSeq[0], call 1 returns QueryEdgesSeq[1],
	// and so on. Once all elements are consumed the fallback is QueryEdgesResult.
	// Purely positional — no branching on q.SourceNodeID / q.TargetNodeID /
	// q.RelationKind. Set each element to the exact slice the caller should see
	// for that call position.
	QueryEdgesSeq [][]Edge

	// QueryEdgesErr is returned by QueryEdges. Nil means success.
	QueryEdgesErr error

	// Artifacts is returned by ListArtifacts when ListArtifactsErr is nil.
	// Set this field to the exact refs the test expects; ListArtifacts returns
	// it verbatim. A nil Artifacts field returns a non-nil empty slice (absence
	// is not an error per the StoragePort contract).
	Artifacts []core.ArtifactRef

	// ListArtifactsErr is returned by ListArtifacts. Nil means success.
	ListArtifactsErr error

	// CloseErr is returned by Close. Nil means success.
	CloseErr error

	// Call recording — inspect after the call to assert what was received.

	// UpsertArtifactCalls records every UpsertArtifact invocation. Each entry
	// captures the Ref and Meta passed by the caller.
	UpsertArtifactCalls []UpsertArtifactCall

	// DeleteArtifactCalls records every DeleteArtifact invocation in order.
	DeleteArtifactCalls []core.ArtifactRef

	// DeleteNodesByFilePathCalls records every DeleteNodesByFilePath invocation
	// in order, EXCEPT empty-path no-op calls which short-circuit before
	// recording (mirroring the real adapter's empty-slice no-op). Each entry
	// captures the Ref and a copy of the FilePaths set.
	DeleteNodesByFilePathCalls []DeleteNodesByFilePathCall

	// WriteNodeCalls records every node that passed validation in WriteNode.
	// Nodes that fail validation are NOT recorded.
	WriteNodeCalls []Node

	// WriteNodesCalls records every batch of nodes that passed full validation in
	// WriteNodes. Each element is a copy of the nodes slice from one invocation.
	// Batches with any validation failure are NOT recorded.
	WriteNodesCalls [][]Node

	// WriteEdgeCalls records every edge that passed validation in WriteEdge.
	// Edges that fail validation are NOT recorded.
	WriteEdgeCalls []Edge

	// WriteEdgesCalls records every batch of edges that passed full validation in
	// WriteEdges. Each element is a copy of the edges slice from one invocation.
	// Batches with any validation failure are NOT recorded.
	WriteEdgesCalls [][]Edge

	// ReadNodeCalls records every ReadNode invocation in order. The call is
	// always recorded regardless of whether ReadNodeErr is set.
	ReadNodeCalls []ReadNodeCall

	// ReadArtifactCalls records every ReadArtifact invocation in order. The call
	// is always recorded regardless of whether ReadArtifactErr is set.
	ReadArtifactCalls []ReadArtifactCall

	// QueryNodesCalls records every QueryNodes invocation in order. The call is
	// always recorded regardless of whether QueryNodesErr is set.
	QueryNodesCalls []NodeQuery

	// QueryEdgesCalls records every QueryEdges invocation in order. The call is
	// always recorded regardless of whether QueryEdgesErr is set.
	QueryEdgesCalls []EdgeQuery

	// ListArtifactsCalled is the count of ListArtifacts() invocations.
	ListArtifactsCalled int

	// CloseCalled is the count of Close() invocations.
	CloseCalled int

	// mu protects all Calls slices, CloseCalled, and queryEdgesCallIdx for
	// concurrent access.
	mu sync.Mutex

	// queryEdgesCallIdx is the index of the next QueryEdgesSeq element to hand
	// out. It advances on each QueryEdges call that finds a non-nil QueryEdgesSeq.
	queryEdgesCallIdx int
}

// NewFakeStorage returns a zero-valued FakeStorage ready for use as a
// StoragePort. All Err knobs default nil (success path); set them in tests to
// control return values.
func NewFakeStorage() *FakeStorage { return &FakeStorage{} }

// Compile-time assertion that *FakeStorage satisfies StoragePort.
var _ StoragePort = (*FakeStorage)(nil)

// UpsertArtifact implements StoragePort. It records the call and returns
// UpsertArtifactErr. Parameters ctx, ref, and meta are intentionally ignored
// beyond recording — this is a test double, not a real adapter.
func (f *FakeStorage) UpsertArtifact(_ context.Context, ref core.ArtifactRef, meta ArtifactMeta) error {
	f.mu.Lock()
	f.UpsertArtifactCalls = append(f.UpsertArtifactCalls, UpsertArtifactCall{Ref: ref, Meta: meta})
	f.mu.Unlock()
	return f.UpsertArtifactErr
}

// DeleteArtifact implements StoragePort. It records the call and returns
// DeleteArtifactErr. The ctx and ref parameters are intentionally ignored
// beyond recording — this is a test double, not a real adapter.
func (f *FakeStorage) DeleteArtifact(_ context.Context, ref core.ArtifactRef) error {
	f.mu.Lock()
	f.DeleteArtifactCalls = append(f.DeleteArtifactCalls, ref)
	f.mu.Unlock()
	return f.DeleteArtifactErr
}

// DeleteNodesByFilePath implements StoragePort. An empty filePaths slice is a
// no-op: it returns nil WITHOUT recording a call, mirroring the real adapter's
// empty-set short-circuit so incremental-re-ingest tests assert on the same
// surface. A non-empty call is recorded (with a defensive copy of the path set)
// and DeleteNodesByFilePathErr is returned. The ctx and ref are intentionally
// ignored beyond recording — this is a test double, not a real adapter.
func (f *FakeStorage) DeleteNodesByFilePath(_ context.Context, ref core.ArtifactRef, filePaths []string) error {
	if len(filePaths) == 0 {
		return nil
	}
	cp := make([]string, len(filePaths))
	copy(cp, filePaths)
	f.mu.Lock()
	f.DeleteNodesByFilePathCalls = append(f.DeleteNodesByFilePathCalls, DeleteNodesByFilePathCall{Ref: ref, FilePaths: cp})
	f.mu.Unlock()
	return f.DeleteNodesByFilePathErr
}

// WriteNode implements StoragePort. It calls node.Core.Validate(&node) first
// per SPEC §2.10 fail-loud invariants. If validation fails, the call is NOT
// recorded and the validation error is returned immediately. If validation
// passes, the node is recorded and WriteNodeErr is returned.
func (f *FakeStorage) WriteNode(_ context.Context, node Node) error {
	if err := node.Core.Validate(&node); err != nil {
		return err
	}
	f.mu.Lock()
	f.WriteNodeCalls = append(f.WriteNodeCalls, node)
	f.mu.Unlock()
	return f.WriteNodeErr
}

// WriteNodes implements StoragePort. It validates every node via
// node.Core.Validate(&node) in a first pass per SPEC §2.10 all-or-nothing
// semantics. If any node fails validation, zero nodes are recorded and the
// validation error is returned. Only after all validations pass are the nodes
// recorded and WriteNodesErr returned.
func (f *FakeStorage) WriteNodes(_ context.Context, nodes []Node) error {
	// First pass: validate all nodes before recording any.
	for i := range nodes {
		if err := nodes[i].Core.Validate(&nodes[i]); err != nil {
			return err
		}
	}
	// All validations passed — record the batch and return the configured error.
	batch := make([]Node, len(nodes))
	copy(batch, nodes)
	f.mu.Lock()
	f.WriteNodesCalls = append(f.WriteNodesCalls, batch)
	f.mu.Unlock()
	return f.WriteNodesErr
}

// WriteEdge implements StoragePort. It calls edge.Validate() first per SPEC
// §2.10 fail-loud invariants. If validation fails, the call is NOT recorded and
// the validation error is returned immediately. If validation passes, the edge
// is recorded and WriteEdgeErr is returned.
func (f *FakeStorage) WriteEdge(_ context.Context, edge Edge) error {
	if err := edge.Validate(); err != nil {
		return err
	}
	f.mu.Lock()
	f.WriteEdgeCalls = append(f.WriteEdgeCalls, edge)
	f.mu.Unlock()
	return f.WriteEdgeErr
}

// WriteEdges implements StoragePort. It validates every edge via edge.Validate()
// in a first pass per SPEC §2.10 all-or-nothing semantics. If any edge fails
// validation, zero edges are recorded and the validation error is returned. Only
// after all validations pass are the edges recorded and WriteEdgesErr returned.
func (f *FakeStorage) WriteEdges(_ context.Context, edges []Edge) error {
	// First pass: validate all edges before recording any.
	for i := range edges {
		if err := edges[i].Validate(); err != nil {
			return err
		}
	}
	// All validations passed — record the batch and return the configured error.
	batch := make([]Edge, len(edges))
	copy(batch, edges)
	f.mu.Lock()
	f.WriteEdgesCalls = append(f.WriteEdgesCalls, batch)
	f.mu.Unlock()
	return f.WriteEdgesErr
}

// ReadNode implements StoragePort. It always records the call, then returns
// (ReadNodeResult, nil) when ReadNodeErr is nil, or (Node{}, ReadNodeErr) when
// ReadNodeErr is non-nil. Set ReadNodeErr = ErrArtifactNotFound to exercise the
// sentinel-error path; callers can use errors.Is(err, ErrArtifactNotFound).
func (f *FakeStorage) ReadNode(_ context.Context, ref core.ArtifactRef, id string) (Node, error) {
	f.mu.Lock()
	f.ReadNodeCalls = append(f.ReadNodeCalls, ReadNodeCall{Ref: ref, ID: id})
	f.mu.Unlock()
	if f.ReadNodeErr != nil {
		return Node{}, f.ReadNodeErr
	}
	return f.ReadNodeResult, nil
}

// ReadArtifact implements StoragePort. It always records the call, then returns
// (ReadArtifactResult, nil) when ReadArtifactErr is nil, or
// (ArtifactMeta{}, ReadArtifactErr) when ReadArtifactErr is non-nil. Set
// ReadArtifactErr = ErrArtifactNotFound to exercise the sentinel-error path;
// callers can use errors.Is(err, ErrArtifactNotFound).
func (f *FakeStorage) ReadArtifact(_ context.Context, ref core.ArtifactRef) (ArtifactMeta, error) {
	f.mu.Lock()
	f.ReadArtifactCalls = append(f.ReadArtifactCalls, ReadArtifactCall{Ref: ref})
	f.mu.Unlock()
	if f.ReadArtifactErr != nil {
		return ArtifactMeta{}, f.ReadArtifactErr
	}
	return f.ReadArtifactResult, nil
}

// QueryNodes implements StoragePort. It records the query and returns
// (QueryNodesResult, nil) when QueryNodesErr is nil, or (nil, QueryNodesErr)
// when QueryNodesErr is non-nil. The fake does not filter by q — it returns the
// configured result verbatim. The query is recorded for test assertion.
func (f *FakeStorage) QueryNodes(_ context.Context, q NodeQuery) ([]Node, error) {
	f.mu.Lock()
	f.QueryNodesCalls = append(f.QueryNodesCalls, q)
	f.mu.Unlock()
	if f.QueryNodesErr != nil {
		return nil, f.QueryNodesErr
	}
	return f.QueryNodesResult, nil
}

// QueryEdges implements StoragePort. It records the query and returns
// (result, nil) when QueryEdgesErr is nil, or (nil, QueryEdgesErr) when
// QueryEdgesErr is non-nil. The result is determined purely by call position:
// if QueryEdgesSeq is non-empty and the current call index has an entry, that
// entry is returned and the index advances; once exhausted (or if QueryEdgesSeq
// is nil), the fallback is QueryEdgesResult. No filtering on q fields is applied
// — filtering by SourceNodeID / TargetNodeID / RelationKind is a storage
// semantic exercised by the real DGraph integration tests, not this double.
func (f *FakeStorage) QueryEdges(_ context.Context, q EdgeQuery) ([]Edge, error) {
	f.mu.Lock()
	f.QueryEdgesCalls = append(f.QueryEdgesCalls, q)
	var result []Edge
	if len(f.QueryEdgesSeq) > 0 && f.queryEdgesCallIdx < len(f.QueryEdgesSeq) {
		result = f.QueryEdgesSeq[f.queryEdgesCallIdx]
		f.queryEdgesCallIdx++
	} else {
		result = f.QueryEdgesResult
	}
	f.mu.Unlock()
	if f.QueryEdgesErr != nil {
		return nil, f.QueryEdgesErr
	}
	return result, nil
}

// ListArtifacts implements StoragePort. It increments ListArtifactsCalled,
// returns (nil, ListArtifactsErr) when ListArtifactsErr is non-nil, and
// otherwise returns the Artifacts preset field verbatim. A nil Artifacts field
// returns a non-nil empty slice so callers see the "absence is not an error"
// contract without needing an explicit initialisation in every test. Set
// Artifacts directly to the refs the test expects; deduplication and
// derivation from stored nodes are storage semantics exercised by the real
// DGraph integration tests (TestIntegration_ListArtifacts_ReturnsDistinctRefs),
// not this double.
func (f *FakeStorage) ListArtifacts(_ context.Context) ([]core.ArtifactRef, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.ListArtifactsCalled++
	if f.ListArtifactsErr != nil {
		return nil, f.ListArtifactsErr
	}
	if f.Artifacts == nil {
		return []core.ArtifactRef{}, nil
	}
	return f.Artifacts, nil
}

// Close implements StoragePort. It increments CloseCalled and returns CloseErr.
func (f *FakeStorage) Close() error {
	f.mu.Lock()
	f.CloseCalled++
	f.mu.Unlock()
	return f.CloseErr
}
