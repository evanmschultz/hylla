package structural

import (
	"os"
	"path/filepath"
	"testing"
)

// TestParseGoMod verifies module path and version extraction from go.mod.
func TestParseGoMod(t *testing.T) {
	dir := t.TempDir()
	content := `module example.com/test

go 1.25.0

require (
	github.com/other/x v1.2.3
)

replace github.com/local/mod => ../local/mod
`
	path := filepath.Join(dir, "go.mod")
	if err := os.WriteFile(path, []byte(content), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}

	modulePath, goVersion, versions, err := parseGoMod(path)
	if err != nil {
		t.Fatalf("parse go.mod: %v", err)
	}
	if modulePath != "example.com/test" {
		t.Fatalf("expected module path %q, got %q", "example.com/test", modulePath)
	}
	if goVersion != "1.25.0" {
		t.Fatalf("expected go version %q, got %q", "1.25.0", goVersion)
	}
	if versions["github.com/other/x"] != "v1.2.3" {
		t.Fatalf("expected module version %q, got %q", "v1.2.3", versions["github.com/other/x"])
	}
	if versions["github.com/local/mod"] != localModuleVersion {
		t.Fatalf("expected local module version %q, got %q", localModuleVersion, versions["github.com/local/mod"])
	}
}
