// Package cli provides tests for ingest temp directory helpers.
package cli

import (
	"path/filepath"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestResolveIngestTempBase_Absolute verifies absolute overrides are preserved.
func TestResolveIngestTempBase_Absolute(t *testing.T) {
	config := core.DefaultConfig()
	config.Ingest.TempDir = filepath.Join(string(filepath.Separator), "tmp", "hylla")
	got := resolveIngestTempBase(config)
	if got != filepath.Join(string(filepath.Separator), "tmp", "hylla") {
		t.Fatalf("expected absolute temp dir, got %q", got)
	}
}

// TestResolveIngestTempBase_Relative verifies relative paths resolve via config.
func TestResolveIngestTempBase_Relative(t *testing.T) {
	root := t.TempDir()
	config := core.DefaultConfig()
	config.Ingest.TempDir = filepath.Join("tmp", "hylla")
	config.Meta.ConfigPath = filepath.Join(root, "config.toml")
	got := resolveIngestTempBase(config)
	want := filepath.Join(root, "tmp", "hylla")
	if got != want {
		t.Fatalf("expected %q, got %q", want, got)
	}
}

// TestDefaultIngestTempBase verifies the default base ends with hylla.
func TestDefaultIngestTempBase(t *testing.T) {
	got := defaultIngestTempBase()
	if strings.TrimSpace(got) == "" {
		t.Fatalf("expected non-empty default temp base")
	}
	if !strings.HasSuffix(got, filepath.Join("", "hylla")) {
		t.Fatalf("expected default to end with hylla, got %q", got)
	}
}
