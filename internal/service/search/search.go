// Package search implements the search service layer. It provides a thin
// pass-through over the storage port's QueryNodes method, keeping the caller
// free from direct storage-adapter imports. Per SPEC §3.2.10 the service layer
// must not import any concrete adapter package; all storage access flows through
// the ports.StoragePort interface.
package search

import (
	"context"

	"github.com/evanmschultz/hylla/internal/ports"
)

// Search is the service interface for node search operations. It exposes exactly
// one method — NodesByQuery — which callers use to retrieve nodes matching a
// scoped query. Keeping the interface at one method follows the smallest-concrete-
// design principle from CLAUDE.md: no abstraction for hypothetical future
// variation until two concrete uses require it.
//
// Consumers should program against this interface rather than the concrete
// *service type so dependency injection remains straightforward.
type Search interface {
	// NodesByQuery returns the nodes that match q within its scoped artifact ref.
	// It is a direct delegate to StoragePort.QueryNodes; the service layer adds no
	// query transformation. Returns a nil slice and an error if the storage adapter
	// fails.
	NodesByQuery(ctx context.Context, q ports.NodeQuery) ([]ports.Node, error)
}

// service is the unexported concrete implementation of Search. It holds a single
// dependency — the storage port — injected at construction time via New.
//
// Keeping the struct unexported enforces that callers work through the Search
// interface, which is the canonical hexagonal boundary (SPEC §1.1.5).
type service struct {
	// storage is the storage port used to satisfy NodesByQuery calls. It must
	// not be nil; New panics if a nil value is passed.
	storage ports.StoragePort
}

// Compile-time assertion: *service must satisfy the Search interface. This line
// fails at build time if the method set drifts from the interface declaration,
// providing immediate feedback without requiring a test run.
var _ Search = (*service)(nil)

// New constructs a new Search service backed by the provided StoragePort. The
// returned value implements the Search interface; callers should use that
// interface rather than the concrete type.
//
// storage must not be nil. Passing nil causes New to panic so that
// misconfigured dependency graphs are caught at startup rather than silently
// producing nil-pointer dereferences at query time (per the [[fail-loud-always]]
// rule in CLAUDE.md).
func New(storage ports.StoragePort) Search {
	if storage == nil {
		panic("search.New: storage must not be nil")
	}
	return &service{storage: storage}
}

// NodesByQuery delegates the query directly to the underlying StoragePort. It
// applies no transformation to the input or output: whatever the storage adapter
// returns (nodes or error) is forwarded verbatim to the caller. Scope filtering
// per §1.1.16 is enforced by the adapter, not this layer.
//
// Errors from the adapter are returned wrapped so that callers can inspect them
// with errors.Is / errors.As without losing type information.
func (s *service) NodesByQuery(ctx context.Context, q ports.NodeQuery) ([]ports.Node, error) {
	nodes, err := s.storage.QueryNodes(ctx, q)
	if err != nil {
		return nil, err
	}
	return nodes, nil
}
