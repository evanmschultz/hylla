// Package structural tests stdlib doc extraction helpers.
package structural

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// TestLoadStdlibDocs_FmtPrintln verifies stdlib docs include fmt.Println.
func TestLoadStdlibDocs_FmtPrintln(t *testing.T) {
	docs, err := loadStdlibDocs("fmt", "")
	if err != nil {
		t.Fatalf("load stdlib docs: %v", err)
	}
	doc := strings.TrimSpace(docs["fmt/Println"])
	if doc == "" {
		t.Fatalf("expected fmt/Println docs, got %v", docs)
	}
}

// TestFileCache_StdlibDoc verifies the file cache returns stdlib docs by key.
func TestFileCache_StdlibDoc(t *testing.T) {
	cache := newFileCache(nil, nil, nil, nil)
	doc := strings.TrimSpace(cache.StdlibDoc("fmt", "fmt/Println", ""))
	if doc == "" {
		t.Fatalf("expected stdlib docs for fmt/Println, got empty")
	}
}

// TestLoadStdlibDocs_UsesRequestedToolchainGOROOT verifies stdlib docs resolve through the requested toolchain GOROOT.
func TestLoadStdlibDocs_UsesRequestedToolchainGOROOT(t *testing.T) {
	original := lookupStdlibGOROOT
	t.Cleanup(func() {
		lookupStdlibGOROOT = original
	})

	goroot := t.TempDir()
	pkgDir := filepath.Join(goroot, "src", "fmt")
	if err := os.MkdirAll(pkgDir, 0o755); err != nil {
		t.Fatalf("MkdirAll: %v", err)
	}
	source := `package fmt

// Println writes toolchain-specific output.
func Println(...any) {}
`
	if err := os.WriteFile(filepath.Join(pkgDir, "print.go"), []byte(source), 0o600); err != nil {
		t.Fatalf("WriteFile: %v", err)
	}
	lookupStdlibGOROOT = func(goVersion string) (string, error) {
		if goVersion != "1.99.0" {
			t.Fatalf("goVersion = %q, want 1.99.0", goVersion)
		}
		return goroot, nil
	}

	docs, err := loadStdlibDocs("fmt", "1.99.0")
	if err != nil {
		t.Fatalf("load stdlib docs: %v", err)
	}
	if got := strings.TrimSpace(docs["fmt/Println"]); got != "Println writes toolchain-specific output." {
		t.Fatalf("fmt/Println doc = %q", got)
	}
}
