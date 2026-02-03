// Package cli provides tests for the CLI runner.
package cli

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestRunner_Run_PreflightError verifies preflight failures are surfaced.
func TestRunner_Run_PreflightError(t *testing.T) {
	originalPath := os.Getenv("PATH")
	t.Setenv("PATH", "")
	t.Cleanup(func() { _ = os.Setenv("PATH", originalPath) })

	runner := &Runner{logger: &stubLogger{}, storage: nil, config: core.DefaultConfig()}
	if err := runner.Run(contextBackground(), []string{"inspect"}); err == nil {
		t.Fatalf("expected preflight error")
	}
}

// TestRunner_Run_UnknownCommand verifies unknown command handling.
func TestRunner_Run_UnknownCommand(t *testing.T) {
	pathDir := t.TempDir()
	goplsPath := filepath.Join(pathDir, "gopls")
	if err := os.WriteFile(goplsPath, []byte(""), 0o700); err != nil {
		t.Fatalf("write gopls: %v", err)
	}
	originalPath := os.Getenv("PATH")
	t.Setenv("PATH", pathDir)
	t.Cleanup(func() { _ = os.Setenv("PATH", originalPath) })

	runner := &Runner{logger: &stubLogger{}, storage: nil, config: core.DefaultConfig()}
	if err := runner.Run(contextBackground(), []string{"unknown"}); err == nil {
		t.Fatalf("expected unknown command error")
	}
}

// TestRunner_Run_NoArgs verifies empty args return nil when preflight passes.
func TestRunner_Run_NoArgs(t *testing.T) {
	pathDir := t.TempDir()
	goplsPath := filepath.Join(pathDir, "gopls")
	if err := os.WriteFile(goplsPath, []byte(""), 0o700); err != nil {
		t.Fatalf("write gopls: %v", err)
	}
	originalPath := os.Getenv("PATH")
	t.Setenv("PATH", pathDir)
	t.Cleanup(func() { _ = os.Setenv("PATH", originalPath) })

	runner := &Runner{logger: &stubLogger{}, storage: nil, config: core.DefaultConfig()}
	if err := runner.Run(contextBackground(), []string{}); err != nil {
		t.Fatalf("expected nil error, got %v", err)
	}
}

// TestNewRunner verifies runner construction.
func TestNewRunner(t *testing.T) {
	logger := &stubLogger{}
	config := core.DefaultConfig()
	runner := NewRunner(logger, nil, config, "", GlobalOptions{})
	if runner == nil {
		t.Fatalf("expected runner")
	}
	if runner.logger != logger {
		t.Fatalf("expected logger to be set")
	}
	if runner.config.Ingest.EnrichmentMode != config.Ingest.EnrichmentMode {
		t.Fatalf("expected config to be set")
	}
}
