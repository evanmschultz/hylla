package gogit

import (
	"context"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/go-git/go-git/v5"
	"github.com/go-git/go-git/v5/plumbing"
	"github.com/go-git/go-git/v5/plumbing/object"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestClient_Diff_RenameCopy verifies rename and copy detection.
func TestClient_Diff_RenameCopy(t *testing.T) {
	repoDir := t.TempDir()
	repo := initRepo(t, repoDir)

	writeFile(t, repoDir, "a.go", "package main\n\nfunc Run() {}\n")
	hash1 := commitAll(t, repo, "first commit")

	if err := os.Rename(filepath.Join(repoDir, "a.go"), filepath.Join(repoDir, "b.go")); err != nil {
		t.Fatalf("rename file: %v", err)
	}
	writeFile(t, repoDir, "c.go", "package main\n\nfunc Run() {}\n")
	hash2 := commitAll(t, repo, "second commit")

	client := New()
	diff, err := client.Diff(context.Background(), repoDir, hash1.String(), hash2.String())
	if err != nil {
		t.Fatalf("diff: %v", err)
	}

	changes := changeIndex(diff.Changes)
	assertChange(t, changes, "b.go", core.DiffChangeRename, "a.go", false)
	assertChange(t, changes, "c.go", core.DiffChangeCopy, "a.go", true)
}

// TestClient_Diff_RenameModify verifies rename detection with content changes.
func TestClient_Diff_RenameModify(t *testing.T) {
	repoDir := t.TempDir()
	repo := initRepo(t, repoDir)

	writeFile(t, repoDir, "a.go", "package main\n\nfunc Run() {}\n")
	hash1 := commitAll(t, repo, "first commit")

	if err := os.Rename(filepath.Join(repoDir, "a.go"), filepath.Join(repoDir, "b.go")); err != nil {
		t.Fatalf("rename file: %v", err)
	}
	writeFile(t, repoDir, "b.go", "package main\n\nfunc Run() {}\n\nfunc Extra() {}\n")
	hash2 := commitAll(t, repo, "second commit")

	client := New()
	diff, err := client.Diff(context.Background(), repoDir, hash1.String(), hash2.String())
	if err != nil {
		t.Fatalf("diff: %v", err)
	}

	changes := changeIndex(diff.Changes)
	assertChange(t, changes, "b.go", core.DiffChangeRename, "a.go", true)
}

// initRepo initializes a git repository for testing.
func initRepo(t *testing.T, dir string) *git.Repository {
	t.Helper()

	repo, err := git.PlainInit(dir, false)
	if err != nil {
		t.Fatalf("init repo: %v", err)
	}
	writeFile(t, dir, "go.mod", "module example.com/test\n\ngo 1.24.0\n")
	return repo
}

// writeFile writes a file with the given content.
func writeFile(t *testing.T, dir, name, content string) {
	t.Helper()

	path := filepath.Join(dir, name)
	if err := os.WriteFile(path, []byte(content), 0o600); err != nil {
		t.Fatalf("write file: %v", err)
	}
}

// commitAll stages all files and commits them.
func commitAll(t *testing.T, repo *git.Repository, message string) plumbing.Hash {
	t.Helper()

	worktree, err := repo.Worktree()
	if err != nil {
		t.Fatalf("worktree: %v", err)
	}
	if err := worktree.AddWithOptions(&git.AddOptions{All: true}); err != nil {
		t.Fatalf("add: %v", err)
	}
	hash, err := worktree.Commit(message, &git.CommitOptions{
		Author: &object.Signature{
			Name:  "Hylla Test",
			Email: "hylla@example.com",
			When:  time.Now(),
		},
	})
	if err != nil {
		t.Fatalf("commit: %v", err)
	}
	return hash
}

// changeIndex indexes diff changes by path.
func changeIndex(changes []core.DiffChange) map[string]core.DiffChange {
	index := make(map[string]core.DiffChange, len(changes))
	for _, change := range changes {
		index[change.Path] = change
	}
	return index
}

// assertChange verifies a diff change matches expectation.
func assertChange(t *testing.T, changes map[string]core.DiffChange, path string, kind core.DiffChangeKind, oldPath string, contentChanged bool) {
	t.Helper()

	change, ok := changes[path]
	if !ok {
		t.Fatalf("expected change for %q", path)
	}
	if change.Kind != kind {
		t.Fatalf("expected %q kind %q, got %q", path, kind, change.Kind)
	}
	if change.OldPath != oldPath {
		t.Fatalf("expected %q old path %q, got %q", path, oldPath, change.OldPath)
	}
	if change.ContentChanged != contentChanged {
		t.Fatalf("expected %q content changed %t, got %t", path, contentChanged, change.ContentChanged)
	}
}
