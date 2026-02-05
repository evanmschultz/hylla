// Package cli provides tests for inspect helper functions.
package cli

import (
	"os"
	"path/filepath"
	"testing"
)

// TestModulePathFromGoMod_Missing verifies missing module line errors.
func TestModulePathFromGoMod_Missing(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "go.mod"), []byte("go 1.25\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if _, err := modulePathFromGoMod(root); err == nil {
		t.Fatalf("expected module path error")
	}
}

// TestFileExists verifies file existence checks.
func TestFileExists(t *testing.T) {
	root := t.TempDir()
	path := filepath.Join(root, "file.txt")
	if err := os.WriteFile(path, []byte("ok"), 0o600); err != nil {
		t.Fatalf("write file: %v", err)
	}
	if !fileExists(path) {
		t.Fatalf("expected file to exist")
	}
	if fileExists(filepath.Join(root, "missing.txt")) {
		t.Fatalf("expected missing file to return false")
	}
}
