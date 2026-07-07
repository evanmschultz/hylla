// Package artifact provides the service-layer facade for artifact metadata reads.
// It is a thin pass-through over [ports.StoragePort.ReadArtifact] and owns no
// storage logic of its own — hexagonal boundaries are enforced by depending only
// on the port interface, never on any concrete adapter.
//
// Consumers that need to read artifact metadata by artifact ref should depend on
// the [Artifact] interface declared here; the concrete implementation is obtained
// via [New].
//
// Authoritative source: SPEC §3.2.10 service-layer packages; §1.1.5 hexagonal
// architecture; §3.1.1 ArtifactRef as foundation key.
package artifact

import (
	"context"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// Artifact is the service-layer contract for reading artifact metadata. Callers
// depend on this interface, not on the concrete [service] struct, so that the
// storage backend can be swapped or faked in tests without altering call sites.
//
// Get returns [ports.ErrArtifactNotFound] when the requested artifact is absent
// from the store — it never returns (ports.ArtifactMeta{}, nil) for a missing
// artifact per the SPEC §2.10 fail-loud invariant.
//
// List returns all distinct artifact refs that have at least one ingested node
// in the store. An empty store returns an empty (non-nil) slice and nil error —
// absence of artifacts is not an error condition (mirrors the
// [ports.StoragePort.ListArtifacts] contract).
type Artifact interface {
	// Get fetches the metadata record for the artifact identified by ref from
	// the storage backend. It delegates directly to
	// [ports.StoragePort.ReadArtifact] and propagates its return values without
	// modification. ctx is forwarded to the adapter; ref scopes the lookup to a
	// specific artifact and branch.
	Get(ctx context.Context, ref core.ArtifactRef) (ports.ArtifactMeta, error)

	// List returns the distinct (artifact_id, branch) refs that have at least
	// one ingested node in the store. It delegates directly to
	// [ports.StoragePort.ListArtifacts] and propagates its return values without
	// modification. ctx is forwarded to the adapter. An empty store returns an
	// empty (non-nil) slice and nil error — absence of artifacts is not an error
	// condition per the [ports.StoragePort.ListArtifacts] contract.
	List(ctx context.Context) ([]core.ArtifactRef, error)
}

// service is the unexported concrete implementation of [Artifact]. It holds a
// single dependency — the [ports.StoragePort] to which all operations are
// delegated. The struct is intentionally minimal: no caching, no retries, no
// business logic. Higher-level policies belong in a caller-supplied wrapper or
// middleware layer, not here.
type service struct {
	// storage is the hexagonal port through which artifact reads are issued.
	// Injected by [New] and never mutated after construction.
	storage ports.StoragePort
}

// Compile-time assertion: *service must satisfy the Artifact interface. This
// line fails at build time if the method set drifts from the interface
// declaration, providing immediate feedback without requiring a test run.
var _ Artifact = (*service)(nil)

// New constructs an [Artifact] service backed by the supplied [ports.StoragePort].
// The constructor accepts the port interface so any conforming implementation
// (the DGraph adapter, [ports.FakeStorage] in tests, etc.) can be injected
// without import coupling.
//
// storage must not be nil. Passing nil causes New to panic so that misconfigured
// dependency graphs are caught at startup rather than producing opaque
// nil-pointer dereferences at query time (per the [[fail-loud-always]] rule in
// CLAUDE.md, mirroring the search.New contract).
func New(storage ports.StoragePort) Artifact {
	if storage == nil {
		panic("artifact.New: storage must not be nil")
	}
	return &service{storage: storage}
}

// Get implements [Artifact]. It is a direct pass-through to
// [ports.StoragePort.ReadArtifact]: the ctx and ref arguments are forwarded
// unchanged, and the returned ArtifactMeta and error are propagated without
// modification. No caching, validation, or transformation occurs here — those
// concerns belong at the adapter or caller boundary respectively.
func (s *service) Get(ctx context.Context, ref core.ArtifactRef) (ports.ArtifactMeta, error) {
	return s.storage.ReadArtifact(ctx, ref)
}

// List implements [Artifact]. It is a direct pass-through to
// [ports.StoragePort.ListArtifacts]: ctx is forwarded unchanged, and the
// returned slice and error are propagated without modification. An empty store
// returns an empty (non-nil) slice and nil error per the port contract —
// callers must not treat an empty slice as an error.
func (s *service) List(ctx context.Context) ([]core.ArtifactRef, error) {
	return s.storage.ListArtifacts(ctx)
}
