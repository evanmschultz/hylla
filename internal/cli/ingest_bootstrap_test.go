// Package cli provides tests for branch bootstrap helpers.
package cli

import (
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestOrderedBootstrapBranches_DefaultMainMasterPriority verifies branch source ordering uses default/main/master precedence.
func TestOrderedBootstrapBranches_DefaultMainMasterPriority(t *testing.T) {
	t.Parallel()
	index := core.ArtifactIndex{
		DefaultBranch: "develop",
		Branches: []core.ArtifactIndexBranch{
			{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "feature/x"}},
			{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"}},
			{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "master"}},
			{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "develop"}},
			{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "feature/x"}},
		},
	}
	got := orderedBootstrapBranches(index, "feature/y")
	want := []string{"develop", "main", "master", "feature/x"}
	if len(got) != len(want) {
		t.Fatalf("ordered branches len = %d, want %d (%v)", len(got), len(want), got)
	}
	for i := range want {
		if got[i] != want[i] {
			t.Fatalf("ordered branches[%d] = %q, want %q (%v)", i, got[i], want[i], got)
		}
	}
}

// TestSelectBootstrapSourceBranch_PicksNearestPrior verifies source selection picks the closest compatible prior ancestor baseline.
func TestSelectBootstrapSourceBranch_PicksNearestPrior(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repoRoot, first, second, third, fourth := gitRepoWithFourCommits(t)
	index := core.ArtifactIndex{
		DefaultBranch: "main",
		Branches: []core.ArtifactIndexBranch{
			{ArtifactRef: core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "main"}},
			{ArtifactRef: core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "release/old"}},
		},
	}
	storage := &stubStorage{
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			"example.com/repo@main": {
				metadata: core.ArtifactMetadata{
					ArtifactRef:          core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "main"},
					LastStructuralCommit: third,
					IngestSnapshotLedger: []core.SnapshotEntry{{VersionInt: 1, Commit: first}, {VersionInt: 2, Commit: second}, {VersionInt: 3, Commit: third}},
				},
				ok: true,
			},
			"example.com/repo@release/old": {
				metadata: core.ArtifactMetadata{
					ArtifactRef:          core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "release/old"},
					LastStructuralCommit: first,
					IngestSnapshotLedger: []core.SnapshotEntry{{VersionInt: 1, Commit: first}},
				},
				ok: true,
			},
		},
	}
	sourceRef, baseCommit, exactCommit, found, err := selectBootstrapSourceBranch(
		context.Background(),
		repoRoot,
		storage,
		index,
		core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "feature/new"},
		fourth,
	)
	if err != nil {
		t.Fatalf("selectBootstrapSourceBranch: %v", err)
	}
	if !found {
		t.Fatalf("expected compatible source branch")
	}
	if exactCommit {
		t.Fatalf("expected prior-ancestor selection, got exact-commit selection")
	}
	if sourceRef.Branch != "main" {
		t.Fatalf("source branch = %q, want main", sourceRef.Branch)
	}
	if baseCommit != third {
		t.Fatalf("base commit = %q, want %q", baseCommit, third)
	}
}

// TestSelectBootstrapSourceBranch_AllowsSourceAheadWithPriorAncestor verifies bootstrap can choose a source branch whose head is ahead of target when the source ledger contains a prior ancestor baseline.
func TestSelectBootstrapSourceBranch_AllowsSourceAheadWithPriorAncestor(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repoRoot, first, second, third, fourth := gitRepoWithFourCommits(t)
	index := core.ArtifactIndex{
		DefaultBranch: "main",
		Branches: []core.ArtifactIndexBranch{
			{ArtifactRef: core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "main"}},
			{ArtifactRef: core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "release/compatible"}},
		},
	}
	storage := &stubStorage{
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			"example.com/repo@main": {
				metadata: core.ArtifactMetadata{
					ArtifactRef:          core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "main"},
					LastStructuralCommit: fourth,
					IngestSnapshotLedger: []core.SnapshotEntry{{VersionInt: 1, Commit: first}, {VersionInt: 2, Commit: second}, {VersionInt: 3, Commit: third}, {VersionInt: 4, Commit: fourth}},
				},
				ok: true,
			},
			"example.com/repo@release/compatible": {
				metadata: core.ArtifactMetadata{
					ArtifactRef:          core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "release/compatible"},
					LastStructuralCommit: second,
					IngestSnapshotLedger: []core.SnapshotEntry{{VersionInt: 1, Commit: first}, {VersionInt: 2, Commit: second}},
				},
				ok: true,
			},
		},
	}
	sourceRef, baseCommit, exactCommit, found, err := selectBootstrapSourceBranch(
		context.Background(),
		repoRoot,
		storage,
		index,
		core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "feature/new"},
		third,
	)
	if err != nil {
		t.Fatalf("selectBootstrapSourceBranch: %v", err)
	}
	if !found {
		t.Fatalf("expected compatible source branch")
	}
	if exactCommit {
		t.Fatalf("expected prior-ancestor selection, got exact-commit selection")
	}
	if sourceRef.Branch != "main" {
		t.Fatalf("source branch = %q, want main", sourceRef.Branch)
	}
	if baseCommit != second {
		t.Fatalf("base commit = %q, want %q", baseCommit, second)
	}
}

// TestTryBootstrapBranchBaseline_AppliesCopy verifies bootstrap copies a selected source branch into the target branch.
func TestTryBootstrapBranchBaseline_AppliesCopy(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repoRoot, first, _, third, fourth := gitRepoWithFourCommits(t)
	targetRef := core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "feature/new"}
	storage := &stubStorage{
		loadRepoIndexByRepoID: map[string]stubRepoIndexRecord{
			targetRef.ArtifactID: {
				index: core.ArtifactIndex{
					ArtifactID:    targetRef.ArtifactID,
					DefaultBranch: "main",
					Branches:      []core.ArtifactIndexBranch{{ArtifactRef: core.ArtifactRef{ArtifactID: targetRef.ArtifactID, Branch: "main"}}},
				},
				ok: true,
			},
		},
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			"example.com/repo@main": {
				metadata: core.ArtifactMetadata{
					ArtifactRef:          core.ArtifactRef{ArtifactID: targetRef.ArtifactID, Branch: "main"},
					CurrentSnapshot:      3,
					IngestSnapshot:       3,
					LastStructuralCommit: third,
					IngestSnapshotLedger: []core.SnapshotEntry{{VersionInt: 1, Commit: first}, {VersionInt: 3, Commit: third}},
				},
				ok: true,
			},
		},
	}
	result, err := tryBootstrapBranchBaseline(context.Background(), repoRoot, storage, "", &stubLogger{}, targetRef, fourth, false)
	if err != nil {
		t.Fatalf("tryBootstrapBranchBaseline: %v", err)
	}
	if !result.Applied {
		t.Fatalf("expected bootstrap to apply")
	}
	if result.SourceRef.Branch != "main" {
		t.Fatalf("source branch = %q, want main", result.SourceRef.Branch)
	}
	if len(storage.copyBranchCalls) != 1 {
		t.Fatalf("expected one copy branch call, got %d", len(storage.copyBranchCalls))
	}
	if storage.copyBranchCalls[0].targetRef.String() != targetRef.String() {
		t.Fatalf("copy target = %q, want %q", storage.copyBranchCalls[0].targetRef.String(), targetRef.String())
	}
}

// TestTryBootstrapBranchBaseline_ExactCommitCopy verifies bootstrap marks exact commit copies when target commit already exists in source lineage.
func TestTryBootstrapBranchBaseline_ExactCommitCopy(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repoRoot, first, _, _, targetCommit := gitRepoWithFourCommits(t)
	targetRef := core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "feature/new"}
	storage := &stubStorage{
		loadRepoIndexByRepoID: map[string]stubRepoIndexRecord{
			targetRef.ArtifactID: {
				index: core.ArtifactIndex{
					ArtifactID:    targetRef.ArtifactID,
					DefaultBranch: "main",
					Branches:      []core.ArtifactIndexBranch{{ArtifactRef: core.ArtifactRef{ArtifactID: targetRef.ArtifactID, Branch: "main"}}},
				},
				ok: true,
			},
		},
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			"example.com/repo@main": {
				metadata: core.ArtifactMetadata{
					ArtifactRef:          core.ArtifactRef{ArtifactID: targetRef.ArtifactID, Branch: "main"},
					CurrentSnapshot:      4,
					IngestSnapshot:       4,
					LastStructuralCommit: targetCommit,
					IngestSnapshotLedger: []core.SnapshotEntry{{VersionInt: 1, Commit: first}, {VersionInt: 4, Commit: targetCommit}},
				},
				ok: true,
			},
		},
	}
	result, err := tryBootstrapBranchBaseline(context.Background(), repoRoot, storage, "", &stubLogger{}, targetRef, targetCommit, false)
	if err != nil {
		t.Fatalf("tryBootstrapBranchBaseline: %v", err)
	}
	if !result.Applied {
		t.Fatalf("expected bootstrap to apply")
	}
	if !result.ExactCommitCopy {
		t.Fatalf("expected exact commit copy")
	}
}

// TestTryBootstrapBranchBaseline_SkipsWhenMetadataExists verifies bootstrap is skipped for branches that already have metadata.
func TestTryBootstrapBranchBaseline_SkipsWhenMetadataExists(t *testing.T) {
	t.Parallel()
	result, err := tryBootstrapBranchBaseline(
		context.Background(),
		".",
		&stubStorage{},
		"",
		&stubLogger{},
		core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "main"},
		"abc1234",
		true,
	)
	if err != nil {
		t.Fatalf("tryBootstrapBranchBaseline: %v", err)
	}
	if result.Applied {
		t.Fatalf("expected bootstrap to be skipped")
	}
}

// gitRepoWithFourCommits creates a linear git history and returns four commit hashes.
func gitRepoWithFourCommits(t *testing.T) (string, string, string, string, string) {
	t.Helper()
	repoRoot := t.TempDir()
	if _, err := runGit(context.Background(), repoRoot, "init"); err != nil {
		t.Fatalf("git init: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), []byte("module example.com/repo\n\ngo 1.25\n"), 0o644); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), []byte("package main\n\nfunc main() {}\n"), 0o644); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "go.mod", "main.go"); err != nil {
		t.Fatalf("git add initial: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "first"); err != nil {
		t.Fatalf("git commit first: %v", err)
	}
	first, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse first: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "second.go"), []byte("package main\n"), 0o644); err != nil {
		t.Fatalf("write second.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "second.go"); err != nil {
		t.Fatalf("git add second.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "second"); err != nil {
		t.Fatalf("git commit second: %v", err)
	}
	second, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse second: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "third.go"), []byte("package main\n"), 0o644); err != nil {
		t.Fatalf("write third.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "third.go"); err != nil {
		t.Fatalf("git add third.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "third"); err != nil {
		t.Fatalf("git commit third: %v", err)
	}
	third, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse third: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "fourth.go"), []byte("package main\n"), 0o644); err != nil {
		t.Fatalf("write fourth.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "fourth.go"); err != nil {
		t.Fatalf("git add fourth.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "fourth"); err != nil {
		t.Fatalf("git commit fourth: %v", err)
	}
	fourth, err := runGit(context.Background(), repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse fourth: %v", err)
	}
	return repoRoot, first, second, third, fourth
}
