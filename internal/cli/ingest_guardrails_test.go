// Package cli provides tests for ingest guardrails.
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

// TestSummarizeGitStatus verifies status summaries are compact.
func TestSummarizeGitStatus(t *testing.T) {
	t.Parallel()
	status := " M main.go\n?? new.go\n D old.go"
	summary := summarizeGitStatus(status, 2)
	if summary == "" {
		t.Fatalf("expected non-empty summary")
	}
	if summary == status {
		t.Fatalf("expected summary to be compact")
	}
}

// TestEnsureCleanWorktree_Clean verifies clean worktrees pass guardrails.
func TestEnsureCleanWorktree_Clean(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	if err := ensureCleanWorktree(context.Background(), repo); err != nil {
		t.Fatalf("expected clean worktree, got %v", err)
	}
}

// TestEnsureCleanWorktree_BareRepositoryAllowed verifies bare repos skip dirty-worktree guardrails.
func TestEnsureCleanWorktree_BareRepositoryAllowed(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := filepath.Join(t.TempDir(), "origin.git")
	if _, err := runGit(context.Background(), filepath.Dir(repo), "init", "--bare", repo); err != nil {
		t.Fatalf("git init --bare: %v", err)
	}
	if err := ensureCleanWorktree(context.Background(), repo); err != nil {
		t.Fatalf("expected bare repository to skip dirty-worktree guardrails, got %v", err)
	}
}

// TestEnsureCleanWorktree_DirtyDisallowed verifies dirty worktrees fail.
func TestEnsureCleanWorktree_DirtyDisallowed(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	if err := os.WriteFile(filepath.Join(repo, "dirty.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write dirty file: %v", err)
	}
	if err := ensureCleanWorktree(context.Background(), repo); err == nil {
		t.Fatalf("expected dirty worktree error")
	}
}

// TestEnsureCommitMonotonic_SameCommit verifies identical commits fail.
func TestEnsureCommitMonotonic_SameCommit(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo, first, _ := gitRepoWithTwoCommits(t)
	if err := ensureCommitMonotonic(context.Background(), repo, "structural_only", first, first); err == nil {
		t.Fatalf("expected same-commit error")
	}
}

// TestEnsureCommitMonotonic_Backfill verifies ancestor backfill commits are allowed.
func TestEnsureCommitMonotonic_Backfill(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo, first, second := gitRepoWithTwoCommits(t)
	if err := ensureCommitMonotonic(context.Background(), repo, "structural_only", second, first); err != nil {
		t.Fatalf("expected ancestor backfill commit to pass, got %v", err)
	}
}

// TestEnsureCommitMonotonic_Forward verifies forward commits pass.
func TestEnsureCommitMonotonic_Forward(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo, first, second := gitRepoWithTwoCommits(t)
	if err := ensureCommitMonotonic(context.Background(), repo, "structural_only", first, second); err != nil {
		t.Fatalf("expected forward commit, got %v", err)
	}
}

// TestEnsureCommitMonotonic_Diverged verifies diverged branch commits fail.
func TestEnsureCommitMonotonic_Diverged(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo, first, second := gitRepoWithTwoCommits(t)
	mainBranch, _, err := gitMetadata(context.Background(), repo)
	if err != nil {
		t.Fatalf("git metadata: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "checkout", "-b", "other", first); err != nil {
		t.Fatalf("git checkout branch: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repo, "other.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write other file: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "add", "other.go"); err != nil {
		t.Fatalf("git add other: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "commit", "-m", "other"); err != nil {
		t.Fatalf("git commit other: %v", err)
	}
	otherCommit, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse other: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "checkout", strings.TrimSpace(mainBranch)); err != nil {
		t.Fatalf("git checkout %s: %v", strings.TrimSpace(mainBranch), err)
	}
	err = ensureCommitMonotonic(context.Background(), repo, "structural_only", strings.TrimSpace(second), strings.TrimSpace(otherCommit))
	if err == nil {
		t.Fatalf("expected diverged lineage error")
	}
}

// TestIsBackfillCommit_Forward verifies forward commits are not classified as backfill.
func TestIsBackfillCommit_Forward(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo, first, second := gitRepoWithTwoCommits(t)
	backfill, err := isBackfillCommit(context.Background(), repo, first, second)
	if err != nil {
		t.Fatalf("isBackfillCommit: %v", err)
	}
	if backfill {
		t.Fatalf("expected forward commit to not be classified as backfill")
	}
}

// TestIsBackfillCommit_Backfill verifies ancestor commits are classified as backfill.
func TestIsBackfillCommit_Backfill(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo, first, second := gitRepoWithTwoCommits(t)
	backfill, err := isBackfillCommit(context.Background(), repo, second, first)
	if err != nil {
		t.Fatalf("isBackfillCommit: %v", err)
	}
	if !backfill {
		t.Fatalf("expected ancestor commit to be classified as backfill")
	}
}

// TestIsBackfillCommit_Diverged verifies diverged commits return an error.
func TestIsBackfillCommit_Diverged(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo, first, second := gitRepoWithTwoCommits(t)
	mainBranch, _, err := gitMetadata(context.Background(), repo)
	if err != nil {
		t.Fatalf("git metadata: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "checkout", "-b", "other", first); err != nil {
		t.Fatalf("git checkout branch: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repo, "other.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write other file: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "add", "other.go"); err != nil {
		t.Fatalf("git add other: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "commit", "-m", "other"); err != nil {
		t.Fatalf("git commit other: %v", err)
	}
	otherCommit, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse other: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "checkout", strings.TrimSpace(mainBranch)); err != nil {
		t.Fatalf("git checkout %s: %v", strings.TrimSpace(mainBranch), err)
	}
	if _, err := isBackfillCommit(context.Background(), repo, strings.TrimSpace(second), strings.TrimSpace(otherCommit)); err == nil {
		t.Fatalf("expected diverged lineage error")
	}
}

// TestEnsureCommitNotInIngestLedger_Hit verifies previously ingested commits are rejected.
func TestEnsureCommitNotInIngestLedger_Hit(t *testing.T) {
	t.Parallel()
	ledger := []core.SnapshotEntry{
		{VersionInt: 1, Commit: "abc1234"},
		{VersionInt: 2, Commit: "def5678"},
	}
	if err := ensureCommitNotInIngestLedger("full_enrichment", ledger, "abc1234"); err == nil {
		t.Fatalf("expected duplicate-ingest error")
	}
}

// TestEnsureCommitNotInIngestLedger_Miss verifies unseen commits pass.
func TestEnsureCommitNotInIngestLedger_Miss(t *testing.T) {
	t.Parallel()
	ledger := []core.SnapshotEntry{
		{VersionInt: 1, Commit: "abc1234"},
	}
	if err := ensureCommitNotInIngestLedger("full_enrichment", ledger, "def5678"); err != nil {
		t.Fatalf("expected unseen commit to pass, got %v", err)
	}
}

// TestDuplicateCommitRefreshSnapshot_FullComplete verifies completed full-enrichment commits refresh metadata instead of failing duplicate guardrails.
func TestDuplicateCommitRefreshSnapshot_FullComplete(t *testing.T) {
	t.Parallel()
	metadata := core.ArtifactMetadata{
		IngestSnapshot:       2,
		LastStructuralCommit: "def5678",
		LastEnrichmentCommit: "def5678",
		EnrichmentStatus:     core.EnrichmentStatusComplete,
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 1, Commit: "abc1234"},
			{VersionInt: 2, Commit: "def5678"},
		},
	}
	snapshot, ok := duplicateCommitRefreshSnapshot(metadata, core.EnrichmentModeFull, "def5678")
	if !ok {
		t.Fatalf("expected duplicate full-enrichment commit to refresh metadata")
	}
	if snapshot != 2 {
		t.Fatalf("snapshot = %d, want 2", snapshot)
	}
}

// TestDuplicateCommitRefreshSnapshot_HistoricalFullCommitRejected verifies historical full-enrichment commits are not treated as refresh-only no-ops.
func TestDuplicateCommitRefreshSnapshot_HistoricalFullCommitRejected(t *testing.T) {
	t.Parallel()
	metadata := core.ArtifactMetadata{
		IngestSnapshot:       2,
		LastStructuralCommit: "def5678",
		LastEnrichmentCommit: "def5678",
		EnrichmentStatus:     core.EnrichmentStatusComplete,
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 1, Commit: "abc1234"},
			{VersionInt: 2, Commit: "def5678"},
		},
	}
	if _, ok := duplicateCommitRefreshSnapshot(metadata, core.EnrichmentModeFull, "abc1234"); ok {
		t.Fatalf("expected historical duplicate full-enrichment commit to remain blocked")
	}
}

// TestDuplicateCommitRefreshSnapshot_StructuralOnlyLatest verifies structural duplicate refresh is limited to the latest structural commit.
func TestDuplicateCommitRefreshSnapshot_StructuralOnlyLatest(t *testing.T) {
	t.Parallel()
	metadata := core.ArtifactMetadata{
		IngestSnapshot:       3,
		LastStructuralCommit: "def5678",
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 1, Commit: "abc1234"},
			{VersionInt: 3, Commit: "def5678"},
		},
	}
	snapshot, ok := duplicateCommitRefreshSnapshot(metadata, core.EnrichmentModeStructuralOnly, "def5678")
	if !ok {
		t.Fatalf("expected latest structural duplicate commit to refresh metadata")
	}
	if snapshot != 3 {
		t.Fatalf("snapshot = %d, want 3", snapshot)
	}
	if _, ok := duplicateCommitRefreshSnapshot(metadata, core.EnrichmentModeStructuralOnly, "abc1234"); ok {
		t.Fatalf("expected historical structural duplicate commit to remain blocked")
	}
}

// TestResumeSnapshotForIncompleteFullEnrichment_AllowsLatestIncomplete verifies incomplete full enrichment runs resume on the latest structural commit.
func TestResumeSnapshotForIncompleteFullEnrichment_AllowsLatestIncomplete(t *testing.T) {
	t.Parallel()
	metadata := core.ArtifactMetadata{
		IngestSnapshot:       3,
		LastStructuralCommit: "def5678",
		LastEnrichmentCommit: "abc1234",
		EnrichmentStatus:     core.EnrichmentStatusRunning,
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 1, Commit: "abc1234"},
			{VersionInt: 3, Commit: "def5678"},
		},
	}
	snapshot, ok := resumeSnapshotForIncompleteFullEnrichment(metadata, core.EnrichmentModeFull, "def5678")
	if !ok {
		t.Fatalf("expected resume to be allowed")
	}
	if snapshot != 3 {
		t.Fatalf("resume snapshot = %d, want 3", snapshot)
	}
}

// TestResumeSnapshotForIncompleteFullEnrichment_BlocksHistoricalCommit verifies historical duplicate commits are not treated as resumable.
func TestResumeSnapshotForIncompleteFullEnrichment_BlocksHistoricalCommit(t *testing.T) {
	t.Parallel()
	metadata := core.ArtifactMetadata{
		IngestSnapshot:       3,
		LastStructuralCommit: "def5678",
		EnrichmentStatus:     core.EnrichmentStatusRunning,
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 1, Commit: "abc1234"},
			{VersionInt: 3, Commit: "def5678"},
		},
	}
	if _, ok := resumeSnapshotForIncompleteFullEnrichment(metadata, core.EnrichmentModeFull, "abc1234"); ok {
		t.Fatalf("expected historical commit to remain blocked")
	}
}

// TestResumeSnapshotForIncompleteFullEnrichment_BlocksComplete verifies fully completed enrichment commits are not resumed.
func TestResumeSnapshotForIncompleteFullEnrichment_BlocksComplete(t *testing.T) {
	t.Parallel()
	metadata := core.ArtifactMetadata{
		IngestSnapshot:       3,
		LastStructuralCommit: "def5678",
		LastEnrichmentCommit: "def5678",
		EnrichmentStatus:     core.EnrichmentStatusComplete,
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 3, Commit: "def5678"},
		},
	}
	if _, ok := resumeSnapshotForIncompleteFullEnrichment(metadata, core.EnrichmentModeFull, "def5678"); ok {
		t.Fatalf("expected completed commit to stay blocked")
	}
}

// TestResumeSnapshotForIncompleteFullEnrichment_NonFullMode verifies non-full modes never enter resume behavior.
func TestResumeSnapshotForIncompleteFullEnrichment_NonFullMode(t *testing.T) {
	t.Parallel()
	metadata := core.ArtifactMetadata{
		IngestSnapshot:       3,
		LastStructuralCommit: "def5678",
		EnrichmentStatus:     core.EnrichmentStatusRunning,
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 3, Commit: "def5678"},
		},
	}
	if _, ok := resumeSnapshotForIncompleteFullEnrichment(metadata, core.EnrichmentModeStructuralOnly, "def5678"); ok {
		t.Fatalf("expected structural mode to skip resume behavior")
	}
}

// TestGitLatestTag_None verifies empty tag results when none exist.
func TestGitLatestTag_None(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	tag, err := gitLatestTag(context.Background(), repo)
	if err != nil {
		t.Fatalf("gitLatestTag: %v", err)
	}
	if tag != "" {
		t.Fatalf("expected empty tag, got %q", tag)
	}
}

// TestGitLatestTag_WithTag verifies tags are detected.
func TestGitLatestTag_WithTag(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initGitRepo(t)
	if _, err := runGit(context.Background(), repo, "tag", "v0.1.0"); err != nil {
		t.Fatalf("git tag: %v", err)
	}
	tag, err := gitLatestTag(context.Background(), repo)
	if err != nil {
		t.Fatalf("gitLatestTag: %v", err)
	}
	if tag != "v0.1.0" {
		t.Fatalf("expected tag v0.1.0, got %q", tag)
	}
}

// TestResolveModuleAwareLatestTags_RootAndNested verifies latest-tag resolution respects nested module prefixes on one branch.
func TestResolveModuleAwareLatestTags_RootAndNested(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := initNestedModuleGitRepo(t)
	if _, err := runGit(context.Background(), repo, "tag", "v0.1.0"); err != nil {
		t.Fatalf("git tag v0.1.0: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "codec/v0.1.0"); err != nil {
		t.Fatalf("git tag codec/v0.1.0: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "tag", "x/clock/v0.1.0"); err != nil {
		t.Fatalf("git tag x/clock/v0.1.0: %v", err)
	}

	rootTag, rootSemver, err := resolveModuleAwareLatestTags(context.Background(), repo, repo, "main")
	if err != nil {
		t.Fatalf("resolveModuleAwareLatestTags root: %v", err)
	}
	if rootTag != "v0.1.0" || rootSemver != "v0.1.0" {
		t.Fatalf("root tags = (%q, %q), want (v0.1.0, v0.1.0)", rootTag, rootSemver)
	}

	codecRoot := filepath.Join(repo, "codec")
	codecTag, codecSemver, err := resolveModuleAwareLatestTags(context.Background(), repo, codecRoot, "main")
	if err != nil {
		t.Fatalf("resolveModuleAwareLatestTags codec: %v", err)
	}
	if codecTag != "codec/v0.1.0" || codecSemver != "codec/v0.1.0" {
		t.Fatalf("codec tags = (%q, %q), want (codec/v0.1.0, codec/v0.1.0)", codecTag, codecSemver)
	}

	clockRoot := filepath.Join(repo, "x", "clock")
	clockTag, clockSemver, err := resolveModuleAwareLatestTags(context.Background(), repo, clockRoot, "main")
	if err != nil {
		t.Fatalf("resolveModuleAwareLatestTags x/clock: %v", err)
	}
	if clockTag != "x/clock/v0.1.0" || clockSemver != "x/clock/v0.1.0" {
		t.Fatalf("x/clock tags = (%q, %q), want (x/clock/v0.1.0, x/clock/v0.1.0)", clockTag, clockSemver)
	}
}

// TestVerifyExplicitBranchStructuralCommit_SkipsEmptyBranch verifies non-explicit branch runs bypass the explicit branch guardrail.
func TestVerifyExplicitBranchStructuralCommit_SkipsEmptyBranch(t *testing.T) {
	t.Parallel()

	if err := verifyExplicitBranchStructuralCommit(context.Background(), &stubStorage{}, core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "main"}, "", "abc1234"); err != nil {
		t.Fatalf("verifyExplicitBranchStructuralCommit: %v", err)
	}
}

// TestVerifyExplicitBranchStructuralCommit_MismatchFails verifies explicit branch ingests fail when persisted metadata does not match the resolved target commit.
func TestVerifyExplicitBranchStructuralCommit_MismatchFails(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "feature/bootstrap"}
	storage := &stubStorage{
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			ref.String(): {
				metadata: core.ArtifactMetadata{
					ArtifactRef:          ref,
					LastStructuralCommit: "main1234",
				},
				ok: true,
			},
		},
	}
	err := verifyExplicitBranchStructuralCommit(context.Background(), storage, ref, ref.Branch, "branch5678")
	if err == nil || !strings.Contains(err.Error(), "metadata commit mismatch") {
		t.Fatalf("expected metadata mismatch error, got %v", err)
	}
}

// TestVerifyExplicitBranchStructuralCommit_MatchPasses verifies explicit branch ingests accept matching persisted structural metadata.
func TestVerifyExplicitBranchStructuralCommit_MatchPasses(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "feature/bootstrap"}
	storage := &stubStorage{
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			ref.String(): {
				metadata: core.ArtifactMetadata{
					ArtifactRef:          ref,
					LastStructuralCommit: "branch5678",
				},
				ok: true,
			},
		},
	}
	if err := verifyExplicitBranchStructuralCommit(context.Background(), storage, ref, ref.Branch, "branch5678"); err != nil {
		t.Fatalf("verifyExplicitBranchStructuralCommit: %v", err)
	}
}

// initGitRepo initializes a git repo with a single commit for guardrail tests.
func initGitRepo(t *testing.T) string {
	t.Helper()

	repo := t.TempDir()
	if _, err := runGit(context.Background(), repo, "init", "-b", "main"); err != nil {
		if _, fallbackErr := runGit(context.Background(), repo, "init"); fallbackErr != nil {
			t.Fatalf("git init: %v", err)
		}
		if _, fallbackErr := runGit(context.Background(), repo, "branch", "-m", "main"); fallbackErr != nil {
			t.Fatalf("git branch -m main fallback: %v", fallbackErr)
		}
	}
	if _, err := runGit(context.Background(), repo, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repo, "main.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write main file: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "add", "main.go"); err != nil {
		t.Fatalf("git add: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "commit", "-m", "init"); err != nil {
		t.Fatalf("git commit: %v", err)
	}
	return repo
}

// gitRepoWithTwoCommits initializes a repo and returns the first and second commit hashes.
func gitRepoWithTwoCommits(t *testing.T) (string, string, string) {
	t.Helper()

	repo := initGitRepo(t)
	first, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repo, "second.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write second file: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "add", "second.go"); err != nil {
		t.Fatalf("git add: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "commit", "-m", "second"); err != nil {
		t.Fatalf("git commit second: %v", err)
	}
	second, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse second: %v", err)
	}
	return repo, strings.TrimSpace(first), strings.TrimSpace(second)
}

// initNestedModuleGitRepo initializes a git repo containing root and nested Go modules for module-aware tag tests.
func initNestedModuleGitRepo(t *testing.T) string {
	t.Helper()

	repo := initGitRepo(t)
	files := map[string]string{
		"go.mod":           "module github.com/acme/project\n\ngo 1.26.0\n",
		"codec/go.mod":     "module github.com/acme/project/codec\n\ngo 1.26.0\n",
		"x/clock/go.mod":   "module github.com/acme/project/x/clock\n\ngo 1.26.0\n",
		"codec/codec.go":   "package codec\n",
		"x/clock/clock.go": "package clock\n",
	}
	for path, contents := range files {
		fullPath := filepath.Join(repo, path)
		if err := os.MkdirAll(filepath.Dir(fullPath), 0o700); err != nil {
			t.Fatalf("mkdir %s: %v", path, err)
		}
		if err := os.WriteFile(fullPath, []byte(contents), 0o600); err != nil {
			t.Fatalf("write %s: %v", path, err)
		}
	}
	if _, err := runGit(context.Background(), repo, "add", "go.mod", "codec/go.mod", "codec/codec.go", "x/clock/go.mod", "x/clock/clock.go"); err != nil {
		t.Fatalf("git add nested modules: %v", err)
	}
	if _, err := runGit(context.Background(), repo, "commit", "-m", "add nested modules"); err != nil {
		t.Fatalf("git commit nested modules: %v", err)
	}
	return repo
}
