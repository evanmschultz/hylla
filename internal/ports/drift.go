// Package ports declares the rebuild's language-agnostic port interfaces.
// See types.go for the package-level doc comment.
//
// This file declares the DriftChecker port and its associated DTO types. The
// cross-surface drift check is Hylla's "vuln JOIN" differentiator: it finds
// vulnerabilities that only appear when you JOIN dependency surfaces (manifest
// vs lockfile). Keeping DriftChecker isolated from StoragePort avoids rippling
// method additions to every StoragePort implementer.
package ports

import (
	"context"

	"github.com/evanmschultz/hylla/internal/core"
)

// DriftKind is the classification of a dependency-surface drift finding. It
// identifies *why* the manifest and lockfile disagree for a given module, so
// callers can route each finding to the appropriate remediation step.
type DriftKind string

const (
	// DriftVersionMismatch is the drift kind for a module pinned to different
	// versions on the manifest surface versus the lock surface. For example,
	// go.mod declares "require github.com/foo/bar v1.2.0" but go.sum contains
	// an entry for "github.com/foo/bar v1.3.1". This mismatch is the most
	// common drift signal and frequently indicates an out-of-sync lockfile.
	DriftVersionMismatch DriftKind = "version-mismatch"

	// DriftMissingLock is the drift kind for a module declared in the manifest
	// but absent from the lockfile. For example, go.mod declares a dependency
	// that does not appear in go.sum. This usually means the lockfile was not
	// regenerated after the manifest was edited.
	DriftMissingLock DriftKind = "missing-lock"

	// DriftOrphanLock is the drift kind for a module present in the lockfile
	// but absent from the manifest. For example, an entry in go.sum that no
	// require directive in go.mod references. Orphan lock entries are harmless
	// but indicate stale lockfile content that should be pruned.
	DriftOrphanLock DriftKind = "orphan-lock"
)

// DriftFinding is a single cross-surface discrepancy discovered by joining
// manifest dep nodes against lock dep nodes for the same artifact. Each finding
// names the module, the ecosystem it belongs to, the versions observed on each
// surface, and the classification of the discrepancy.
//
// The ManifestVersion and LockVersion fields use empty string to represent
// "absent" — a DriftMissingLock finding has a non-empty ManifestVersion and an
// empty LockVersion; a DriftOrphanLock finding has the reverse.
type DriftFinding struct {
	// Module is the canonical module path or package name for the dependency
	// that drifted (e.g. "github.com/foo/bar"). Mirrors DepNodeExt.Name.
	Module string

	// Ecosystem is the package ecosystem this module belongs to
	// (e.g. "go", "npm"). Mirrors DepNodeExt.Ecosystem.
	Ecosystem string

	// ManifestVersion is the version string observed on the "manifest" dep
	// surface. Empty string means the module is absent from the manifest
	// (DriftOrphanLock case).
	ManifestVersion string

	// LockVersion is the version string observed on the "lock" dep surface.
	// Empty string means the module is absent from the lockfile
	// (DriftMissingLock case).
	LockVersion string

	// Kind classifies the discrepancy: one of DriftVersionMismatch,
	// DriftMissingLock, or DriftOrphanLock.
	Kind DriftKind
}

// DriftChecker is the port for cross-surface dependency drift detection. It
// JOINs dep.* nodes from the "manifest" surface against dep.* nodes from the
// "lock" surface for the same artifact, surfacing discrepancies as DriftFinding
// values.
//
// This is the predicate nothing else in the graph catches: a vulnerability that
// only materialises when a module is pinned to different versions across surfaces
// (e.g. go.mod says v1.2.0, go.sum contains v1.3.1) is invisible to per-surface
// analysis. DriftChecker makes that JOIN explicit and queryable.
//
// DriftChecker is intentionally separate from StoragePort — adding it to
// StoragePort would require every implementer (FakeStorage, DGraph adapter, any
// future adapter) to implement drift detection logic, conflating the storage
// concern with the drift-analysis concern. Implementers of DriftChecker can be
// composed alongside a StoragePort without coupling the two interfaces.
//
// The scope gate mirrors the (artifact_id, branch) mandatory pair enforced
// throughout StoragePort: both ref.ArtifactID and ref.Branch MUST be non-empty.
// An empty ArtifactID OR empty Branch is a fail-loud validation error per
// [[fail-loud-always]] — an unscoped or branch-less drift query would scan
// the wrong set of dep nodes (or the entire graph), violating §1.1.16.
type DriftChecker interface {
	// DepDrift returns all cross-surface drift findings for the artifact
	// identified by ref. Both ref.ArtifactID and ref.Branch must be
	// non-empty; either being empty is a fail-loud validation error. The
	// returned slice is empty (non-nil) when no drift is detected — a nil
	// return is treated equivalently by callers. Returns an error when the
	// underlying graph query fails or when the scope gate is violated.
	DepDrift(ctx context.Context, ref core.ArtifactRef) ([]DriftFinding, error)
}
