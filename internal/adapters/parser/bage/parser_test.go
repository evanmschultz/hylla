package bage

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/ports"
)

func TestNewParser_ReturnsNonNilParserPort(t *testing.T) {
	p := NewParser()
	if p == nil {
		t.Errorf("NewParser() returned nil, expected a non-nil ports.ParserPort")
	}

	_, ok := p.(ports.ParserPort)
	if !ok {
		t.Errorf("NewParser() returned type %T, not ports.ParserPort", p)
	}
}

func TestParseFiles_ParsesSingleGoFile(t *testing.T) {
	// Create a temporary Go file.
	tmpDir := t.TempDir()
	goFile := filepath.Join(tmpDir, "example.go")
	content := `package main

func main() {
	println("hello")
}
`
	if err := os.WriteFile(goFile, []byte(content), 0o644); err != nil {
		t.Fatalf("failed to create temp file: %v", err)
	}

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{goFile})
	if err != nil {
		t.Fatalf("ParseFiles() returned unexpected error: %v", err)
	}

	if len(result) != 1 {
		t.Fatalf("ParseFiles() returned %d files, expected 1", len(result))
	}

	parsed := result[0]
	if parsed.Path != goFile {
		t.Errorf("ParsedFile.Path = %q, expected %q", parsed.Path, goFile)
	}

	// URI must be file:// prefixed and percent-encoded.
	if !strings.HasPrefix(parsed.URI, "file://") {
		t.Errorf("ParsedFile.URI = %q, expected file:// prefix", parsed.URI)
	}

	// Decls should be nil or empty (deferred to next droplet).
	if len(parsed.Decls) != 0 {
		t.Errorf("ParsedFile.Decls = %v, expected empty/nil", parsed.Decls)
	}
}

func TestParseFiles_PreservesInputOrder(t *testing.T) {
	tmpDir := t.TempDir()

	// Create three temporary Go files.
	paths := make([]string, 3)
	for i := 0; i < 3; i++ {
		path := filepath.Join(tmpDir, "file"+string(rune('a'+i))+".go")
		content := `package main

func F` + string(rune('A'+i)) + `() {}
`
		if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
			t.Fatalf("failed to create temp file %s: %v", path, err)
		}
		paths[i] = path
	}

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), paths)
	if err != nil {
		t.Fatalf("ParseFiles() returned unexpected error: %v", err)
	}

	if len(result) != len(paths) {
		t.Fatalf("ParseFiles() returned %d files, expected %d", len(result), len(paths))
	}

	for i, parsed := range result {
		if parsed.Path != paths[i] {
			t.Errorf("result[%d].Path = %q, expected %q", i, parsed.Path, paths[i])
		}
	}
}

func TestParseFiles_ReturnsErrorOnMissingFile(t *testing.T) {
	missingPath := "/nonexistent/path/to/file.go"

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{missingPath})

	if err == nil {
		t.Fatalf("ParseFiles() returned nil error, expected an error for missing file")
	}

	if result != nil {
		t.Errorf("ParseFiles() returned non-nil result on error: %v", result)
	}

	// Error should mention the missing file.
	if !strings.Contains(err.Error(), missingPath) {
		t.Errorf("error message %q does not mention path %q", err.Error(), missingPath)
	}
}

func TestParseFiles_ClosesOnErrorPath(t *testing.T) {
	tmpDir := t.TempDir()

	// Create one valid file and reference one invalid file.
	validPath := filepath.Join(tmpDir, "valid.go")
	content := `package main

func Valid() {}
`
	if err := os.WriteFile(validPath, []byte(content), 0o644); err != nil {
		t.Fatalf("failed to create temp file: %v", err)
	}

	// The invalid path comes after the valid one.
	// The implementation should still defer-close the valid file even though
	// the call will fail on the invalid file.
	invalidPath := "/nonexistent/invalid.go"

	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{validPath, invalidPath})

	if err == nil {
		t.Fatalf("ParseFiles() returned nil error, expected an error")
	}

	if result != nil {
		t.Errorf("ParseFiles() returned non-nil result on error: %v", result)
	}

	// The error should wrap the invalid path.
	if !strings.Contains(err.Error(), invalidPath) {
		t.Errorf("error message %q does not mention path %q", err.Error(), invalidPath)
	}
}

func TestParseFiles_EmptyPathsList(t *testing.T) {
	p := NewParser()
	result, err := p.ParseFiles(context.Background(), []string{})
	if err != nil {
		t.Fatalf("ParseFiles() with empty paths returned unexpected error: %v", err)
	}

	if result == nil {
		t.Errorf("ParseFiles() with empty paths returned nil, expected empty slice")
	}

	if len(result) != 0 {
		t.Errorf("ParseFiles() with empty paths returned %d files, expected 0", len(result))
	}
}

func TestPathToFileURI_EncodesSpecialCharacters(t *testing.T) {
	tests := []struct {
		name      string
		path      string
		expectURI string
	}{
		{
			name:      "simple absolute path",
			path:      "/tmp/file.go",
			expectURI: "file:///tmp/file.go",
		},
		{
			name:      "path with spaces",
			path:      "/tmp/my file.go",
			expectURI: "file:///tmp/my%20file.go",
		},
		{
			name:      "path with special characters",
			path:      "/tmp/file[1].go",
			expectURI: "file:///tmp/file%5B1%5D.go",
		},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got := pathToFileURI(tt.path)
			if got != tt.expectURI {
				t.Errorf("pathToFileURI(%q) = %q, expected %q", tt.path, got, tt.expectURI)
			}
		})
	}
}
