// Package cli provides tests for git helpers.
package cli

import (
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

// TestGitMetadata verifies git metadata retrieval in a temporary repo.
func TestGitMetadata(t *testing.T) {
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repo := t.TempDir()
	ctx := context.Background()

	if _, err := runGit(ctx, repo, "init"); err != nil {
		t.Fatalf("git init: %v", err)
	}
	if _, err := runGit(ctx, repo, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGit(ctx, repo, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
	filePath := filepath.Join(repo, "main.go")
	if err := os.WriteFile(filePath, []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write file: %v", err)
	}
	if _, err := runGit(ctx, repo, "add", "main.go"); err != nil {
		t.Fatalf("git add: %v", err)
	}
	if _, err := runGit(ctx, repo, "commit", "-m", "init"); err != nil {
		t.Fatalf("git commit: %v", err)
	}

	branch, commit, err := gitMetadata(ctx, repo)
	if err != nil {
		t.Fatalf("git metadata: %v", err)
	}
	if strings.TrimSpace(branch) == "" || strings.TrimSpace(commit) == "" {
		t.Fatalf("expected branch and commit, got %q %q", branch, commit)
	}
}
