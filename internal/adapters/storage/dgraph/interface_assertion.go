// Package dgraph — interface_assertion.go declares the compile-time assertion
// that *Adapter satisfies ports.StoragePort. Per droplet_11_6 acceptance
// criterion A1 (updated by droplet_16_2) this single-line var-declaration locks
// the StoragePort surface (UpsertArtifact, DeleteArtifact, WriteNode,
// WriteNodes, WriteEdge, WriteEdges, ReadNode, ReadArtifact, QueryNodes,
// QueryEdges, ListArtifacts, DeleteNodesByFilePath, Close)
// at build time: any future drift between *Adapter's method set and
// ports.StoragePort breaks `mage check` before any test runs.
//
// The assertion deliberately lives in its own production file (NOT inside
// any *_test.go) so the build-time check fires under every build mode, not
// only when tests are compiled. Per droplet_11_6 root CE-3 absorption the
// closed-flag ripple does NOT live here; the lifecycle scaffolding is in
// client.go and per-method guards land in node.go / edge.go / batch.go /
// query.go / artifact.go.
//
// Authoritative source: SPEC §2.10 StoragePort 13-method surface; CLAUDE.md
// hexagonal architecture invariant; droplet_11_6 AC A1; droplet_16_2 AC A6.
package dgraph

import "github.com/evanmschultz/hylla/internal/ports"

// _ asserts at compile time that *Adapter satisfies ports.StoragePort. Drift
// between the adapter's exported method set and the 13-method StoragePort
// interface (e.g. a renamed parameter, a removed method, a new
// ports.StoragePort method not yet implemented here) surfaces as a build error
// rather than a runtime type-assertion panic in service-layer wiring. Per
// droplet_11_6 AC A1; updated to 13-method surface by droplet_16_2.
var _ ports.StoragePort = (*Adapter)(nil)

// _ asserts at compile time that *Adapter satisfies ports.DriftChecker. This
// ensures the DepDrift method signature stays aligned with the port interface
// so wiring in cmd/hylla/serve.go (type assertion to ports.DriftChecker) fails
// at build time rather than silently omitting the hylla_vuln_drift tool at
// runtime. Both assertions live here so all interface contracts are auditable in
// one place.
var _ ports.DriftChecker = (*Adapter)(nil)
