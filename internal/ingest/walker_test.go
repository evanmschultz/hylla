package ingest

import (
	"os"
	"path/filepath"
	"testing"
)

func TestWalkRepo_CollectsSourceSkipsNoise(t *testing.T) {
	root := t.TempDir()
	mustWrite(t, filepath.Join(root, "a.go"), "package a\n")
	mustWrite(t, filepath.Join(root, "sub", "b.py"), "x = 1\n")
	mustWrite(t, filepath.Join(root, "vendor", "v.go"), "package v\n")
	mustWrite(t, filepath.Join(root, "node_modules", "n.js"), "1\n")
	mustWrite(t, filepath.Join(root, ".git", "config"), "x\n")
	mustWrite(t, filepath.Join(root, ".cache", "c.go"), "package c\n")
	mustWrite(t, filepath.Join(root, "data.bin"), "binary\n")

	files, err := WalkRepo(root)
	if err != nil {
		t.Fatalf("WalkRepo: %v", err)
	}

	gotBases := map[string]bool{}
	for _, f := range files {
		gotBases[filepath.Base(f)] = true
	}
	if !gotBases["a.go"] || !gotBases["b.py"] {
		t.Fatalf("expected a.go and b.py; got %v", files)
	}
	for _, banned := range []string{"v.go", "n.js", "config", "c.go", "data.bin"} {
		if gotBases[banned] {
			t.Fatalf("walker included noise file %q; got %v", banned, files)
		}
	}
}

func TestWalkRepo_DeterministicSortedOrder(t *testing.T) {
	root := t.TempDir()
	mustWrite(t, filepath.Join(root, "z.go"), "package z\n")
	mustWrite(t, filepath.Join(root, "a.go"), "package a\n")
	mustWrite(t, filepath.Join(root, "m.go"), "package m\n")

	files, err := WalkRepo(root)
	if err != nil {
		t.Fatalf("WalkRepo: %v", err)
	}
	for i := 1; i < len(files); i++ {
		if files[i-1] > files[i] {
			t.Fatalf("not sorted: %v", files)
		}
	}
	if len(files) != 3 {
		t.Fatalf("got %d files, want 3", len(files))
	}
}

func TestWalkRepo_AbsolutePaths(t *testing.T) {
	root := t.TempDir()
	mustWrite(t, filepath.Join(root, "a.go"), "package a\n")
	files, err := WalkRepo(root)
	if err != nil {
		t.Fatalf("WalkRepo: %v", err)
	}
	if len(files) != 1 || !filepath.IsAbs(files[0]) {
		t.Fatalf("expected one absolute path; got %v", files)
	}
}

func TestWalkRepo_NonExistentRoot_Errors(t *testing.T) {
	if _, err := WalkRepo(filepath.Join(t.TempDir(), "does-not-exist")); err == nil {
		t.Fatalf("expected error for missing root")
	}
}

// TestWalkRepo_MarkdownExtension_Collected is a regression test for the bug where
// .markdown files were silently dropped by the walker because langIDForPath had
// no ".markdown" case and returned "", causing the walker's langIDForPath != ""
// filter to exclude them. After the fix, .markdown files must be collected.
func TestWalkRepo_MarkdownExtension_Collected(t *testing.T) {
	root := t.TempDir()
	mustWrite(t, filepath.Join(root, "guide.markdown"), "# Guide\n\nhello\n")
	mustWrite(t, filepath.Join(root, "README.md"), "# README\n")
	mustWrite(t, filepath.Join(root, "foo.go"), "package foo\n")

	files, err := WalkRepo(root)
	if err != nil {
		t.Fatalf("WalkRepo: %v", err)
	}

	bases := make(map[string]bool, len(files))
	for _, f := range files {
		bases[filepath.Base(f)] = true
	}

	if !bases["guide.markdown"] {
		t.Errorf(".markdown file not collected by walker; got files: %v", files)
	}
	if !bases["README.md"] {
		t.Errorf(".md file unexpectedly missing; got files: %v", files)
	}
	if !bases["foo.go"] {
		t.Errorf(".go file unexpectedly missing; got files: %v", files)
	}
}

// TestWalkRepo_DepManifestFiles_Collected is the production-gap regression test
// for the bug where go.mod and go.sum were silently skipped by the walker because
// neither file has a langIDForPath result, isDocPath result, nor isLoaderPath
// result. After the fix (isDepManifestPath added to the collect condition) both
// files must appear in the WalkRepo result so the runner can route them to
// BuildDeps.
func TestWalkRepo_DepManifestFiles_Collected(t *testing.T) {
	root := t.TempDir()
	mustWrite(t, filepath.Join(root, "go.mod"), "module github.com/example/repo\n\ngo 1.21\n")
	mustWrite(t, filepath.Join(root, "go.sum"), "github.com/example/dep v1.0.0 h1:xxx=\n")
	mustWrite(t, filepath.Join(root, "main.go"), "package main\n")
	// Verify nested go.mod/go.sum are also collected (monorepo submodule scenario).
	mustWrite(t, filepath.Join(root, "sub", "go.mod"), "module github.com/example/sub\n\ngo 1.21\n")

	files, err := WalkRepo(root)
	if err != nil {
		t.Fatalf("WalkRepo: %v", err)
	}

	bases := make(map[string]int, len(files))
	for _, f := range files {
		bases[filepath.Base(f)]++
	}

	if bases["go.mod"] < 2 {
		t.Errorf("expected at least 2 go.mod files (root + sub); got %d; files: %v", bases["go.mod"], files)
	}
	if bases["go.sum"] != 1 {
		t.Errorf("expected 1 go.sum file; got %d; files: %v", bases["go.sum"], files)
	}
	if bases["main.go"] != 1 {
		t.Errorf("expected 1 main.go file; got %d; files: %v", bases["main.go"], files)
	}
}

func TestWalkRepo_FileAsRoot_Errors(t *testing.T) {
	root := t.TempDir()
	f := filepath.Join(root, "a.go")
	if err := os.WriteFile(f, []byte("package a\n"), 0o644); err != nil {
		t.Fatalf("write: %v", err)
	}
	if _, err := WalkRepo(f); err == nil {
		t.Fatalf("expected error when root is a file")
	}
}
