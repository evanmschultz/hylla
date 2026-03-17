// Package cli provides tests for ingest planning helpers.
package cli

import (
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestDiffHasGoChanges verifies Go source changes are detected.
func TestDiffHasGoChanges(t *testing.T) {
	cases := []struct {
		name string
		diff core.Diff
		want bool
	}{
		{
			name: "go add",
			diff: core.Diff{Changes: []core.DiffChange{{Path: "main.go", Kind: core.DiffChangeAdd}}},
			want: true,
		},
		{
			name: "non-go modify",
			diff: core.Diff{Changes: []core.DiffChange{{Path: "README.md", Kind: core.DiffChangeModify}}},
			want: false,
		},
		{
			name: "rename go file",
			diff: core.Diff{Changes: []core.DiffChange{{Path: "new.go", OldPath: "old.go", Kind: core.DiffChangeRename}}},
			want: true,
		},
		{
			name: "delete go file",
			diff: core.Diff{Changes: []core.DiffChange{{Path: "gone.go", Kind: core.DiffChangeDelete}}},
			want: true,
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got := diffHasGoChanges(tc.diff)
			if got != tc.want {
				t.Fatalf("diffHasGoChanges() = %v, want %v", got, tc.want)
			}
		})
	}
}

// TestResolveDiffBaseCommit_SelectsLatestAncestor verifies ancestry-based base selection for forward updates.
func TestResolveDiffBaseCommit_SelectsLatestAncestor(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo, first, second, third := gitRepoWithThreeCommits(t)
	metadata := core.ArtifactMetadata{
		LastStructuralCommit: strings.TrimSpace(second),
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 1, Commit: strings.TrimSpace(first)},
			{VersionInt: 2, Commit: strings.TrimSpace(second)},
		},
	}
	base, err := resolveDiffBaseCommit(context.Background(), repo, strings.TrimSpace(third), metadata)
	if err != nil {
		t.Fatalf("resolveDiffBaseCommit: %v", err)
	}
	if base != strings.TrimSpace(second) {
		t.Fatalf("resolveDiffBaseCommit() = %q, want %q", base, strings.TrimSpace(second))
	}
}

// TestResolveDiffBaseCommit_SemverTaggedUpdate verifies semver-tag-driven updates reuse the tagged ingest base.
func TestResolveDiffBaseCommit_SemverTaggedUpdate(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo, first, _, third := gitRepoWithThreeCommits(t)
	if _, err := runGit(context.Background(), repo, "tag", "v1.0.0", strings.TrimSpace(first)); err != nil {
		t.Fatalf("git tag v1.0.0: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "v1.1.0", strings.TrimSpace(third)); err != nil {
		t.Fatalf("git tag v1.1.0: %v", err)
	}
	baseCommit, err := resolveCommitHash(context.Background(), repo, "v1.0.0")
	if err != nil {
		t.Fatalf("resolve base tag: %v", err)
	}
	targetCommit, err := resolveCommitHash(context.Background(), repo, "v1.1.0")
	if err != nil {
		t.Fatalf("resolve target tag: %v", err)
	}
	metadata := core.ArtifactMetadata{
		LastStructuralCommit: baseCommit,
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 1, Commit: baseCommit},
		},
	}
	base, err := resolveDiffBaseCommit(context.Background(), repo, targetCommit, metadata)
	if err != nil {
		t.Fatalf("resolveDiffBaseCommit: %v", err)
	}
	if base != baseCommit {
		t.Fatalf("resolveDiffBaseCommit() = %q, want %q", base, baseCommit)
	}
}

// TestResolveDiffBaseCommit_SelectsLatestPriorAncestorForBackfill verifies backfill updates pick the newest prior ingested ancestor.
func TestResolveDiffBaseCommit_SelectsLatestPriorAncestorForBackfill(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo, first, second, third := gitRepoWithThreeCommits(t)
	metadata := core.ArtifactMetadata{
		LastStructuralCommit: strings.TrimSpace(third),
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 1, Commit: strings.TrimSpace(first)},
			{VersionInt: 3, Commit: strings.TrimSpace(third)},
		},
	}
	base, err := resolveDiffBaseCommit(context.Background(), repo, strings.TrimSpace(second), metadata)
	if err != nil {
		t.Fatalf("resolveDiffBaseCommit: %v", err)
	}
	if base != strings.TrimSpace(first) {
		t.Fatalf("resolveDiffBaseCommit() = %q, want %q", base, strings.TrimSpace(first))
	}
}

// TestResolveDiffBaseCommit_SelectsNewestPriorAncestorAcrossMultipleCandidates verifies the resolver picks the nearest prior ingested ancestor when multiple ancestors are available.
func TestResolveDiffBaseCommit_SelectsNewestPriorAncestorAcrossMultipleCandidates(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo, first, second, third := gitRepoWithThreeCommits(t)
	if err := os.WriteFile(filepath.Join(repo, "fourth.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write fourth.go: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "add", "fourth.go"); err != nil {
		t.Fatalf("git add fourth.go: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "commit", "-m", "fourth"); err != nil {
		t.Fatalf("git commit fourth: %v", err)
	}
	fourth, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse fourth: %v", err)
	}

	metadata := core.ArtifactMetadata{
		LastStructuralCommit: strings.TrimSpace(fourth),
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 1, Commit: strings.TrimSpace(first)},
			{VersionInt: 2, Commit: strings.TrimSpace(second)},
			{VersionInt: 4, Commit: strings.TrimSpace(fourth)},
		},
	}
	base, err := resolveDiffBaseCommit(context.Background(), repo, strings.TrimSpace(third), metadata)
	if err != nil {
		t.Fatalf("resolveDiffBaseCommit: %v", err)
	}
	if base != strings.TrimSpace(second) {
		t.Fatalf("resolveDiffBaseCommit() = %q, want %q", base, strings.TrimSpace(second))
	}
}

// TestResolveDiffBaseCommit_BackfillWithoutPriorAncestorUsesNewestDescendant verifies historical backfills diff from the newest ingested descendant when no prior ancestor exists.
func TestResolveDiffBaseCommit_BackfillWithoutPriorAncestorUsesNewestDescendant(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo, _, second, third := gitRepoWithThreeCommits(t)
	metadata := core.ArtifactMetadata{
		LastStructuralCommit: strings.TrimSpace(third),
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 3, Commit: strings.TrimSpace(third)},
		},
	}
	base, err := resolveDiffBaseCommit(context.Background(), repo, strings.TrimSpace(second), metadata)
	if err != nil {
		t.Fatalf("resolveDiffBaseCommit: %v", err)
	}
	if base != strings.TrimSpace(third) {
		t.Fatalf("expected newest descendant base commit %q, got %q", strings.TrimSpace(third), base)
	}
}

// TestPlanStructuralIngest_BackfillWithoutPriorAncestorUsesReverseDiff verifies planning uses reverse diffing when backfilling an older snapshot from a newer ingested head.
func TestPlanStructuralIngest_BackfillWithoutPriorAncestorUsesReverseDiff(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo, _, second, third := gitRepoWithThreeCommits(t)
	metadata := core.ArtifactMetadata{
		ArtifactRef:          core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "main"},
		IngestSnapshot:       3,
		LastStructuralCommit: strings.TrimSpace(third),
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 3, Commit: strings.TrimSpace(third)},
		},
	}
	plan, err := planStructuralIngest(
		context.Background(),
		repo,
		core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "main"},
		strings.TrimSpace(second),
		metadata,
		&stubStorage{},
		&stubDiffClient{diff: core.Diff{Changes: []core.DiffChange{{Path: "third.go", Kind: core.DiffChangeDelete}}}},
	)
	if err != nil {
		t.Fatalf("planStructuralIngest: %v", err)
	}
	if !plan.RunStructural {
		t.Fatalf("expected structural backfill to run")
	}
	if plan.FromRev != strings.TrimSpace(third) {
		t.Fatalf("expected reverse diff base commit %q, got %q", strings.TrimSpace(third), plan.FromRev)
	}
	if plan.Snapshot != 4 || plan.VersionStart != 4 {
		t.Fatalf("expected next snapshot/version_start 4, got snapshot=%d version_start=%d", plan.Snapshot, plan.VersionStart)
	}
}

// TestResolveDiffBaseCommit_Diverged verifies diverged commits fail with a lineage error.
func TestResolveDiffBaseCommit_Diverged(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo, first, second, _ := gitRepoWithThreeCommits(t)
	mainBranch, _, err := gitMetadata(context.Background(), repo)
	if err != nil {
		t.Fatalf("git metadata: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "checkout", "-b", "other", strings.TrimSpace(first)); err != nil {
		t.Fatalf("git checkout other: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repo, "other.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write other.go: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "add", "other.go"); err != nil {
		t.Fatalf("git add other.go: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "commit", "-m", "other"); err != nil {
		t.Fatalf("git commit other: %v", err)
	}
	otherCommit, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse other: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "checkout", strings.TrimSpace(mainBranch)); err != nil {
		t.Fatalf("git checkout main: %v", err)
	}
	metadata := core.ArtifactMetadata{
		LastStructuralCommit: strings.TrimSpace(second),
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 1, Commit: strings.TrimSpace(first)},
			{VersionInt: 2, Commit: strings.TrimSpace(second)},
		},
	}
	if _, err := resolveDiffBaseCommit(context.Background(), repo, strings.TrimSpace(otherCommit), metadata); err == nil {
		t.Fatalf("expected diverged lineage error")
	}
}

// TestPlanStructuralIngest_NoGoChanges verifies no-op diffs keep the current snapshot.
func TestPlanStructuralIngest_NoGoChanges(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo, first, second, third := gitRepoWithThreeCommits(t)
	metadata := core.ArtifactMetadata{
		ArtifactRef:          core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "main"},
		IngestSnapshot:       2,
		LastStructuralCommit: strings.TrimSpace(second),
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 1, Commit: strings.TrimSpace(first)},
			{VersionInt: 2, Commit: strings.TrimSpace(second)},
		},
	}
	diffClient := &stubDiffClient{
		diff: core.Diff{
			Changes: []core.DiffChange{
				{Path: "README.md", Kind: core.DiffChangeModify},
			},
		},
	}
	plan, err := planStructuralIngest(
		context.Background(),
		repo,
		core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "main"},
		strings.TrimSpace(third),
		metadata,
		&stubStorage{},
		diffClient,
	)
	if err != nil {
		t.Fatalf("planStructuralIngest: %v", err)
	}
	if plan.RunStructural {
		t.Fatalf("expected structural ingest to be skipped")
	}
	if plan.Snapshot != 2 || plan.VersionStart != 2 {
		t.Fatalf("expected snapshot/version_start to stay at 2, got snapshot=%d version_start=%d", plan.Snapshot, plan.VersionStart)
	}
	if plan.FromRev != strings.TrimSpace(second) {
		t.Fatalf("from_rev = %q, want %q", plan.FromRev, strings.TrimSpace(second))
	}
}

// stubDiffClient captures diff requests for ingest-plan tests.
type stubDiffClient struct {
	diff core.Diff
	err  error
}

// Diff returns the configured diff response.
func (s *stubDiffClient) Diff(_ context.Context, _ string, _ string, _ string) (core.Diff, error) {
	if s.err != nil {
		return core.Diff{}, s.err
	}
	return s.diff, nil
}

// gitRepoWithThreeCommits creates three linear commits and returns their hashes.
func gitRepoWithThreeCommits(t *testing.T) (string, string, string, string) {
	t.Helper()
	repo, first, second := gitRepoWithTwoCommits(t)
	if err := os.WriteFile(filepath.Join(repo, "third.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write third.go: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "add", "third.go"); err != nil {
		t.Fatalf("git add third.go: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "commit", "-m", "third"); err != nil {
		t.Fatalf("git commit third: %v", err)
	}
	third, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse third: %v", err)
	}
	return repo, strings.TrimSpace(first), strings.TrimSpace(second), strings.TrimSpace(third)
}
