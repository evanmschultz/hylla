// Package node provides the service-layer facade for single-node reads. It is
// a thin pass-through over [ports.StoragePort.ReadNode] and owns no storage
// logic of its own — hexagonal boundaries are enforced by depending only on
// the port interface, never on any concrete adapter.
//
// Consumers that need to read a node by artifact ref and node ID should depend
// on the [Node] interface declared here; the concrete implementation is
// obtained via [New].
//
// Authoritative source: SPEC §3.2.10 service-layer packages; §1.1.5 hexagonal
// architecture; §8.3 thin consumers over services.
package node

import (
	"context"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// Node is the service-layer contract for reading a single graph node. Callers
// depend on this interface, not on the concrete [service] struct, so that the
// storage backend can be swapped or faked in tests without altering call sites.
//
// Read returns [ports.ErrArtifactNotFound] when the requested node is absent
// from the store — it never returns (ports.Node{}, nil) for a missing node per
// the SPEC §2.10 fail-loud invariant.
type Node interface {
	// Read fetches the single node identified by (ref, id) from the storage
	// backend. It delegates directly to [ports.StoragePort.ReadNode] and
	// propagates its return values without modification. ctx is forwarded to
	// the adapter; ref scopes the lookup to a specific artifact and branch;
	// id is the stable node identifier within that scope.
	Read(ctx context.Context, ref core.ArtifactRef, id string) (ports.Node, error)
}

// service is the unexported concrete implementation of [Node]. It holds a
// single dependency — the [ports.StoragePort] to which all operations are
// delegated. The struct is intentionally minimal: no caching, no retries, no
// business logic. Higher-level policies belong in a caller-supplied wrapper or
// middleware layer, not here.
type service struct {
	// storage is the hexagonal port through which node reads are issued.
	// Injected by [New] and never mutated after construction.
	storage ports.StoragePort
}

// New constructs a [Node] service backed by the supplied [ports.StoragePort].
// The constructor accepts the port interface so any conforming implementation
// (the DGraph adapter, [ports.FakeStorage] in tests, etc.) can be injected
// without import coupling.
func New(storage ports.StoragePort) Node {
	return &service{storage: storage}
}

// Read implements [Node]. It is a direct pass-through to
// [ports.StoragePort.ReadNode]: the ctx, ref, and id arguments are forwarded
// unchanged, and the returned node and error are propagated without
// modification. No caching, validation, or transformation occurs here — those
// concerns belong at the adapter or caller boundary respectively.
func (s *service) Read(ctx context.Context, ref core.ArtifactRef, id string) (ports.Node, error) {
	return s.storage.ReadNode(ctx, ref, id)
}
