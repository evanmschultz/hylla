// Package cli provides fixture-backed ingest plan tests.
package cli

import (
	"context"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/testutil"
)

// TestResolveDiffBaseCommit_FixtureSemverRange verifies semver-tag updates choose the prior semver commit as diff base.
func TestResolveDiffBaseCommit_FixtureSemverRange(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping fixture ingest-plan test in short mode")
	}
	repoRoot := testutil.FixtureRepoPath(t, "hylla-fixture-go")
	from := testutil.FixtureRevParse(t, repoRoot, "v0.4.0")
	to := testutil.FixtureRevParse(t, repoRoot, "v0.5.0")
	metadata := core.ArtifactMetadata{
		LastStructuralCommit: from,
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 4, Commit: from},
		},
	}
	base, err := resolveDiffBaseCommit(context.Background(), repoRoot, to, metadata)
	if err != nil {
		t.Fatalf("resolveDiffBaseCommit: %v", err)
	}
	if base != from {
		t.Fatalf("resolveDiffBaseCommit() = %q, want %q", base, from)
	}
}

// TestResolveDiffBaseCommit_FixtureHashAfterSemver verifies hash-only updates after a semver tag diff against the tagged commit.
func TestResolveDiffBaseCommit_FixtureHashAfterSemver(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping fixture ingest-plan test in short mode")
	}
	repoRoot := testutil.FixtureRepoPath(t, "hylla-fixture-go")
	tagCommit := testutil.FixtureRevParse(t, repoRoot, "v0.5.0")
	target := testutil.FixtureRevParse(t, repoRoot, "HEAD")
	metadata := core.ArtifactMetadata{
		LastStructuralCommit: tagCommit,
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 5, Commit: tagCommit},
		},
	}
	base, err := resolveDiffBaseCommit(context.Background(), repoRoot, target, metadata)
	if err != nil {
		t.Fatalf("resolveDiffBaseCommit: %v", err)
	}
	if base != tagCommit {
		t.Fatalf("resolveDiffBaseCommit() = %q, want %q", base, tagCommit)
	}
}

// TestResolveDiffBaseCommit_FixtureBackfill verifies backfill ingests choose the newest prior ingested ancestor as diff base.
func TestResolveDiffBaseCommit_FixtureBackfill(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping fixture ingest-plan test in short mode")
	}
	repoRoot := testutil.FixtureRepoPath(t, "hylla-fixture-go")
	ancestor := testutil.FixtureRevParse(t, repoRoot, "v0.4.0")
	head := testutil.FixtureRevParse(t, repoRoot, "HEAD")
	target := testutil.FixtureRevParse(t, repoRoot, "v0.5.0")
	metadata := core.ArtifactMetadata{
		LastStructuralCommit: head,
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 4, Commit: ancestor},
			{VersionInt: 6, Commit: head},
		},
	}
	base, err := resolveDiffBaseCommit(context.Background(), repoRoot, target, metadata)
	if err != nil {
		t.Fatalf("resolveDiffBaseCommit: %v", err)
	}
	if base != ancestor {
		t.Fatalf("resolveDiffBaseCommit() = %q, want %q", base, ancestor)
	}
}
