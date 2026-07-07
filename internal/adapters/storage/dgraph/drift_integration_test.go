//go:build integration

// Package dgraph_test — drift_integration_test.go proves the cross-surface
// dep-drift JOIN against a real DGraph testcontainer. It writes dep.Module
// nodes exhibiting all three DriftKind variants, calls Adapter.DepDrift, and
// asserts the exact DriftFinding set.
//
// This is the authoritative proof that the DQL query + Go-side grouping
// correctly identifies DriftVersionMismatch, DriftMissingLock, and
// DriftOrphanLock across the manifest and lock dep surfaces.
//
// Shares the package-level TestMain / sharedDgraphEndpoint / requireIntegration
// / newAdapter helpers from integration_test.go.
//
// Authoritative source: ports/drift.go DriftChecker interface; Hylla
// vuln-JOIN differentiator (MEMORY: Hylla vuln = the JOIN not the scan).
package dgraph_test

import (
	"context"
	"sort"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// depNode is a helper that constructs a dep.Module ports.Node with the given
// DepNodeExt fields, using the supplied artifactRef, nodeID, and versionStart.
// The Kind is always "dep.Module" — the only dep sub-kind used by go.mod / go.sum
// ingestion in the current schema.
func depNode(ref core.ArtifactRef, nodeID string, versionStart int64, ext ports.DepNodeExt) ports.Node {
	return ports.Node{
		Core: ports.NodeCore{
			ID:          nodeID,
			ArtifactRef: ref,
			Version:     core.Version{Start: versionStart, End: core.OpenVersionEnd},
			Kind:        "dep.Module",
		},
		DepExt: &ext,
	}
}

// TestIntegration_DepDrift_AllThreeKinds writes dep.Module nodes covering all
// three DriftKind variants and asserts DepDrift returns exactly the expected
// DriftFinding set.
//
// Scenario:
//
//	Module "github.com/a/mismatch": manifest has v1.2.0, lock has v1.3.1
//	  → DriftVersionMismatch
//
//	Module "github.com/b/missing": manifest declares v2.0.0, no lock entry
//	  → DriftMissingLock
//
//	Module "github.com/c/orphan": lock carries v0.9.0, no manifest entry
//	  → DriftOrphanLock
//
//	Module "github.com/d/clean": manifest and lock both at v3.0.0
//	  → no finding (versions match)
//
// The test proves the cross-surface DQL query + Go-side JOIN correctly
// categorises every dep node and returns a deterministic finding set.
func TestIntegration_DepDrift_AllThreeKinds(t *testing.T) {
	requireIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	a := newAdapter(ctx, t, sharedDgraphEndpoint)

	ref := core.ArtifactRef{
		ArtifactID: "github.com/example/drift-all-three",
		Branch:     "main",
	}
	if err := a.UpsertArtifact(ctx, ref, ports.ArtifactMeta{
		IngestTimestamp: time.Now().UTC(),
	}); err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}

	// --- Write dep nodes covering all three drift scenarios ---

	// DriftVersionMismatch: manifest v1.2.0 vs lock v1.3.1.
	if err := a.WriteNode(ctx, depNode(ref, "dep-mismatch-manifest", 1, ports.DepNodeExt{
		Name:      "github.com/a/mismatch",
		Version:   "v1.2.0",
		Surface:   "manifest",
		Ecosystem: "go",
	})); err != nil {
		t.Fatalf("WriteNode mismatch-manifest: %v", err)
	}
	if err := a.WriteNode(ctx, depNode(ref, "dep-mismatch-lock", 1, ports.DepNodeExt{
		Name:      "github.com/a/mismatch",
		Version:   "v1.3.1",
		Surface:   "lock",
		Ecosystem: "go",
	})); err != nil {
		t.Fatalf("WriteNode mismatch-lock: %v", err)
	}

	// DriftMissingLock: manifest only, no lock entry.
	if err := a.WriteNode(ctx, depNode(ref, "dep-missing-manifest", 1, ports.DepNodeExt{
		Name:      "github.com/b/missing",
		Version:   "v2.0.0",
		Surface:   "manifest",
		Ecosystem: "go",
	})); err != nil {
		t.Fatalf("WriteNode missing-manifest: %v", err)
	}

	// DriftOrphanLock: lock only, no manifest entry.
	if err := a.WriteNode(ctx, depNode(ref, "dep-orphan-lock", 1, ports.DepNodeExt{
		Name:      "github.com/c/orphan",
		Version:   "v0.9.0",
		Surface:   "lock",
		Ecosystem: "go",
	})); err != nil {
		t.Fatalf("WriteNode orphan-lock: %v", err)
	}

	// No drift: manifest and lock both at v3.0.0 — should produce NO finding.
	if err := a.WriteNode(ctx, depNode(ref, "dep-clean-manifest", 1, ports.DepNodeExt{
		Name:      "github.com/d/clean",
		Version:   "v3.0.0",
		Surface:   "manifest",
		Ecosystem: "go",
	})); err != nil {
		t.Fatalf("WriteNode clean-manifest: %v", err)
	}
	if err := a.WriteNode(ctx, depNode(ref, "dep-clean-lock", 1, ports.DepNodeExt{
		Name:      "github.com/d/clean",
		Version:   "v3.0.0",
		Surface:   "lock",
		Ecosystem: "go",
	})); err != nil {
		t.Fatalf("WriteNode clean-lock: %v", err)
	}

	// --- Call DepDrift and assert the exact finding set ---

	findings, err := a.DepDrift(ctx, ref)
	if err != nil {
		t.Fatalf("DepDrift: %v", err)
	}

	// Expected: exactly 3 findings (one per drift kind); the clean module
	// produces no finding because both surfaces carry v3.0.0.
	wantFindings := []ports.DriftFinding{
		{
			Module:          "github.com/a/mismatch",
			Ecosystem:       "go",
			ManifestVersion: "v1.2.0",
			LockVersion:     "v1.3.1",
			Kind:            ports.DriftVersionMismatch,
		},
		{
			Module:          "github.com/b/missing",
			Ecosystem:       "go",
			ManifestVersion: "v2.0.0",
			LockVersion:     "",
			Kind:            ports.DriftMissingLock,
		},
		{
			Module:          "github.com/c/orphan",
			Ecosystem:       "go",
			ManifestVersion: "",
			LockVersion:     "v0.9.0",
			Kind:            ports.DriftOrphanLock,
		},
	}

	// Sort expected slice by the same (Module, Kind) key the implementation uses.
	sort.Slice(wantFindings, func(i, j int) bool {
		if wantFindings[i].Module != wantFindings[j].Module {
			return wantFindings[i].Module < wantFindings[j].Module
		}
		return string(wantFindings[i].Kind) < string(wantFindings[j].Kind)
	})

	if len(findings) != len(wantFindings) {
		t.Fatalf("DepDrift: got %d findings, want %d; got: %+v", len(findings), len(wantFindings), findings)
	}
	for i, got := range findings {
		want := wantFindings[i]
		if got != want {
			t.Errorf("DepDrift findings[%d]: got %+v, want %+v", i, got, want)
		}
	}
}

// TestIntegration_DepDrift_EmptyArtifactID verifies that an empty ArtifactID
// is rejected with a fail-loud error before any network call is issued.
func TestIntegration_DepDrift_EmptyArtifactID(t *testing.T) {
	requireIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
	defer cancel()

	a := newAdapter(ctx, t, sharedDgraphEndpoint)

	_, err := a.DepDrift(ctx, core.ArtifactRef{ArtifactID: "", Branch: "main"})
	if err == nil {
		t.Fatal("DepDrift with empty ArtifactID: got nil error, want fail-loud validation error")
	}
}

// TestIntegration_DepDrift_EmptyBranch verifies that an empty Branch is
// rejected with a fail-loud error before any network call is issued.
func TestIntegration_DepDrift_EmptyBranch(t *testing.T) {
	requireIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
	defer cancel()

	a := newAdapter(ctx, t, sharedDgraphEndpoint)

	_, err := a.DepDrift(ctx, core.ArtifactRef{ArtifactID: "github.com/example/some-repo", Branch: ""})
	if err == nil {
		t.Fatal("DepDrift with empty Branch: got nil error, want fail-loud validation error")
	}
}

// TestIntegration_DepDrift_CrossBranchIsolation proves the branch filter: a dep
// node written on branch "dev" at a DIFFERENT version must NOT appear in the
// "main" branch's drift report. This is the critical regression guard for
// §1.1.16 cross-branch contamination — without eq(branch,$br) in the DQL, a
// multi-branch artifact's "dev" dep rows would pollute "main" findings.
func TestIntegration_DepDrift_CrossBranchIsolation(t *testing.T) {
	requireIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	a := newAdapter(ctx, t, sharedDgraphEndpoint)

	const artifactID = "github.com/example/drift-cross-branch"

	mainRef := core.ArtifactRef{ArtifactID: artifactID, Branch: "main"}
	devRef := core.ArtifactRef{ArtifactID: artifactID, Branch: "dev"}

	// Register both branch artifacts so WriteNode accepts the ArtifactRef.
	for _, ref := range []core.ArtifactRef{mainRef, devRef} {
		if err := a.UpsertArtifact(ctx, ref, ports.ArtifactMeta{
			IngestTimestamp: time.Now().UTC(),
		}); err != nil {
			t.Fatalf("UpsertArtifact %s/%s: %v", ref.ArtifactID, ref.Branch, err)
		}
	}

	// Write a mismatch on branch "main": manifest v1.0.0, lock v1.1.0.
	if err := a.WriteNode(ctx, depNode(mainRef, "cb-main-manifest", 1, ports.DepNodeExt{
		Name:      "github.com/shared/mod",
		Version:   "v1.0.0",
		Surface:   "manifest",
		Ecosystem: "go",
	})); err != nil {
		t.Fatalf("WriteNode main-manifest: %v", err)
	}
	if err := a.WriteNode(ctx, depNode(mainRef, "cb-main-lock", 1, ports.DepNodeExt{
		Name:      "github.com/shared/mod",
		Version:   "v1.1.0",
		Surface:   "lock",
		Ecosystem: "go",
	})); err != nil {
		t.Fatalf("WriteNode main-lock: %v", err)
	}

	// Write a DIFFERENT version of the same module on branch "dev" — manifest and
	// lock both at v2.0.0 (no drift on dev). If the branch filter is missing, the
	// "dev" rows would join into the "main" grouping and corrupt the finding.
	if err := a.WriteNode(ctx, depNode(devRef, "cb-dev-manifest", 1, ports.DepNodeExt{
		Name:      "github.com/shared/mod",
		Version:   "v2.0.0",
		Surface:   "manifest",
		Ecosystem: "go",
	})); err != nil {
		t.Fatalf("WriteNode dev-manifest: %v", err)
	}
	if err := a.WriteNode(ctx, depNode(devRef, "cb-dev-lock", 1, ports.DepNodeExt{
		Name:      "github.com/shared/mod",
		Version:   "v2.0.0",
		Surface:   "lock",
		Ecosystem: "go",
	})); err != nil {
		t.Fatalf("WriteNode dev-lock: %v", err)
	}

	// DepDrift for branch "main" must return exactly one finding:
	// DriftVersionMismatch between v1.0.0 (manifest) and v1.1.0 (lock).
	// The "dev" rows (both v2.0.0) must NOT appear, and must not suppress the
	// "main" mismatch by injecting extra rows into the grouping.
	findings, err := a.DepDrift(ctx, mainRef)
	if err != nil {
		t.Fatalf("DepDrift(main): %v", err)
	}

	if len(findings) != 1 {
		t.Fatalf("DepDrift(main): got %d findings, want 1; got: %+v", len(findings), findings)
	}
	f := findings[0]
	if f.Kind != ports.DriftVersionMismatch {
		t.Errorf("findings[0].Kind = %q, want %q", f.Kind, ports.DriftVersionMismatch)
	}
	if f.ManifestVersion != "v1.0.0" {
		t.Errorf("findings[0].ManifestVersion = %q, want v1.0.0", f.ManifestVersion)
	}
	if f.LockVersion != "v1.1.0" {
		t.Errorf("findings[0].LockVersion = %q, want v1.1.0", f.LockVersion)
	}
}

// TestIntegration_DepNode_RoundTrip writes a dep.Module node and reads it back
// via ReadNode, asserting all four DepExt fields survive the WriteNode →
// ReadNode round-trip losslessly.
func TestIntegration_DepNode_RoundTrip(t *testing.T) {
	requireIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	a := newAdapter(ctx, t, sharedDgraphEndpoint)

	ref := core.ArtifactRef{
		ArtifactID: "github.com/example/dep-roundtrip",
		Branch:     "main",
	}
	if err := a.UpsertArtifact(ctx, ref, ports.ArtifactMeta{
		IngestTimestamp: time.Now().UTC(),
	}); err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}

	want := ports.DepNodeExt{
		Name:      "github.com/example/dep",
		Version:   "v1.4.2",
		Surface:   "manifest",
		Ecosystem: "go",
	}
	n := depNode(ref, "dep-rt-1", 1, want)
	if err := a.WriteNode(ctx, n); err != nil {
		t.Fatalf("WriteNode: %v", err)
	}

	got, err := a.ReadNode(ctx, ref, "dep-rt-1")
	if err != nil {
		t.Fatalf("ReadNode: %v", err)
	}
	if got.DepExt == nil {
		t.Fatalf("ReadNode: DepExt is nil, want non-nil")
	}
	if *got.DepExt != want {
		t.Fatalf("ReadNode: DepExt = %+v, want %+v", *got.DepExt, want)
	}
}
