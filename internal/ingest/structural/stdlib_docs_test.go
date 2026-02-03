// Package structural tests stdlib doc extraction helpers.
package structural

import (
	"strings"
	"testing"
)

// TestLoadStdlibDocs_FmtPrintln verifies stdlib docs include fmt.Println.
func TestLoadStdlibDocs_FmtPrintln(t *testing.T) {
	docs, err := loadStdlibDocs("fmt")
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
	doc := strings.TrimSpace(cache.StdlibDoc("fmt", "fmt/Println"))
	if doc == "" {
		t.Fatalf("expected stdlib docs for fmt/Println, got empty")
	}
}
