// Package cli provides tests for ingest repo identity helpers.
package cli

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestResolveRepoID_PrefersModulePath verifies module paths win over source-derived repo IDs.
func TestResolveRepoID_PrefersModulePath(t *testing.T) {
	t.Parallel()
	repo := t.TempDir()
	if err := os.WriteFile(filepath.Join(repo, "go.mod"), []byte("module example.com/module/repo\n\ngo 1.26\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	got := resolveRepoID(repo, "", "github.com/example/repo", &stubLogger{})
	if got != "example.com/module/repo" {
		t.Fatalf("resolveRepoID() = %q, want %q", got, "example.com/module/repo")
	}
}

// TestResolveRepoBranch_DefaultBranch verifies detached heads reuse repo index default branch.
func TestResolveRepoBranch_DefaultBranch(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		loadRepoIndex:   core.RepoIndex{RepoID: "example.com/repo", DefaultBranch: "main"},
		loadRepoIndexOK: true,
	}
	got, err := resolveRepoBranch(context.Background(), storage, "example.com/repo", "", "HEAD", &stubLogger{})
	if err != nil {
		t.Fatalf("resolveRepoBranch: %v", err)
	}
	if got != "main" {
		t.Fatalf("resolveRepoBranch() = %q, want %q", got, "main")
	}
}

// TestResolveRepoBranch_PrefersExplicit verifies explicit branch overrides are preserved.
func TestResolveRepoBranch_PrefersExplicit(t *testing.T) {
	t.Parallel()
	got, err := resolveRepoBranch(context.Background(), &stubStorage{}, "example.com/repo", "release", "HEAD", &stubLogger{})
	if err != nil {
		t.Fatalf("resolveRepoBranch: %v", err)
	}
	if got != "release" {
		t.Fatalf("resolveRepoBranch() = %q, want %q", got, "release")
	}
}

// TestResolveCommitHash_ResolvesHead verifies empty commit-ish resolves to HEAD hash.
func TestResolveCommitHash_ResolvesHead(t *testing.T) {
	t.Parallel()
	repo := initGitRepo(t)
	want, err := runGit(context.Background(), repo, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse HEAD: %v", err)
	}
	got, err := resolveCommitHash(context.Background(), repo, "")
	if err != nil {
		t.Fatalf("resolveCommitHash: %v", err)
	}
	if got != strings.TrimSpace(want) {
		t.Fatalf("resolveCommitHash() = %q, want %q", got, strings.TrimSpace(want))
	}
}

// TestResolveCommitHash_ResolvesSemverTag verifies semver tags resolve to their tagged commit hashes.
func TestResolveCommitHash_ResolvesSemverTag(t *testing.T) {
	t.Parallel()
	repo, first, _ := gitRepoWithTwoCommits(t)
	if _, err := runGit(context.Background(), repo, "tag", "v1.0.0", first); err != nil {
		t.Fatalf("git tag v1.0.0: %v", err)
	}
	got, err := resolveCommitHash(context.Background(), repo, "v1.0.0")
	if err != nil {
		t.Fatalf("resolveCommitHash: %v", err)
	}
	if got != strings.TrimSpace(first) {
		t.Fatalf("resolveCommitHash() = %q, want %q", got, strings.TrimSpace(first))
	}
}
