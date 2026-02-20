// Package cli provides tests for ingest guardrails.
package cli

import (
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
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

// TestEnsureCommitMonotonic_Behind verifies behind commits fail.
func TestEnsureCommitMonotonic_Behind(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo, first, second := gitRepoWithTwoCommits(t)
	if err := ensureCommitMonotonic(context.Background(), repo, "structural_only", second, first); err == nil {
		t.Fatalf("expected behind-commit error")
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

// initGitRepo initializes a git repo with a single commit for guardrail tests.
func initGitRepo(t *testing.T) string {
	t.Helper()

	repo := t.TempDir()
	if _, err := runGit(context.Background(), repo, "init"); err != nil {
		t.Fatalf("git init: %v", err)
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
