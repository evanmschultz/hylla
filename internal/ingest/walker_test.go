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
