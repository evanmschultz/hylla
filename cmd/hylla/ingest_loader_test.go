package main

import (
	"os"
	"path/filepath"
	"testing"
)

// TestNewPDFDocLoader verifies that newPDFDocLoader can be constructed from a
// plain filesystem directory (no Docker, no live DGraph required): it creates
// the blob directory under blobDir and returns a non-nil *pdfium.Loader. The
// pdfium WebAssembly pool initialises synchronously in process, so the test is
// hermetic and fast. The loader is closed on return to release the WASM pool.
func TestNewPDFDocLoader(t *testing.T) {
	blobDir := filepath.Join(t.TempDir(), "blobs")

	loader, err := newPDFDocLoader(blobDir)
	if err != nil {
		t.Fatalf("newPDFDocLoader(%q) = %v, want nil error", blobDir, err)
	}
	if loader == nil {
		t.Fatal("newPDFDocLoader returned nil loader, want non-nil")
	}
	t.Cleanup(func() {
		if cerr := loader.Close(); cerr != nil {
			t.Errorf("loader.Close() = %v, want nil", cerr)
		}
	})

	// The blob store directory must exist after newPDFDocLoader returns — the
	// fs.NewStore call within newPDFDocLoader creates it via MkdirAll.
	if info, err := os.Stat(blobDir); err != nil {
		t.Errorf("blob dir %q not created: %v", blobDir, err)
	} else if !info.IsDir() {
		t.Errorf("blob dir %q is not a directory", blobDir)
	}
}

// TestNewPDFDocLoader_EmptyBlobDir verifies that newPDFDocLoader rejects an
// empty blobDir string fail-loud rather than silently creating a root-relative
// or CWD-relative blob store. This exercises the fs.NewStore empty-root guard.
func TestNewPDFDocLoader_EmptyBlobDir(t *testing.T) {
	loader, err := newPDFDocLoader("")
	if err == nil {
		t.Fatal("newPDFDocLoader(\"\") = nil error, want failure on empty blobDir")
	}
	if loader != nil {
		_ = loader.Close()
		t.Error("newPDFDocLoader(\"\") returned non-nil loader on failure")
	}
}
