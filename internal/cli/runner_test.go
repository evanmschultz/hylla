// Package cli provides tests for the CLI runner.
package cli

import (
	"context"
	"errors"
	"flag"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/cli/tui"
	"github.com/evanmschultz/hylla/internal/core"
)

// newRunnerTestConfig returns a runner config that keeps runtime metadata disabled for isolated unit tests.
func newRunnerTestConfig() core.Config {
	config := core.DefaultConfig()
	config.Metadata.Enabled = boolPtr(false)
	return config
}

// TestRunner_Run_PreflightError verifies preflight failures are surfaced.
func TestRunner_Run_PreflightError(t *testing.T) {
	originalPath := os.Getenv("PATH")
	t.Setenv("PATH", "")
	t.Cleanup(func() { _ = os.Setenv("PATH", originalPath) })

	runner := &Runner{logger: &stubLogger{}, storage: nil, config: newRunnerTestConfig()}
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
	gitPath := filepath.Join(pathDir, "git")
	if err := os.WriteFile(gitPath, []byte(""), 0o700); err != nil {
		t.Fatalf("write git: %v", err)
	}
	originalPath := os.Getenv("PATH")
	t.Setenv("PATH", pathDir)
	t.Cleanup(func() { _ = os.Setenv("PATH", originalPath) })

	runner := &Runner{logger: &stubLogger{}, storage: nil, config: newRunnerTestConfig()}
	if err := runner.Run(contextBackground(), []string{"unknown"}); err == nil {
		t.Fatalf("expected unknown command error")
	}
}

// TestRunner_Run_NoArgs verifies empty args attempt interactive mode.
func TestRunner_Run_NoArgs(t *testing.T) {
	pathDir := t.TempDir()
	goplsPath := filepath.Join(pathDir, "gopls")
	if err := os.WriteFile(goplsPath, []byte(""), 0o700); err != nil {
		t.Fatalf("write gopls: %v", err)
	}
	gitPath := filepath.Join(pathDir, "git")
	if err := os.WriteFile(gitPath, []byte(""), 0o700); err != nil {
		t.Fatalf("write git: %v", err)
	}
	originalPath := os.Getenv("PATH")
	t.Setenv("PATH", pathDir)
	t.Cleanup(func() { _ = os.Setenv("PATH", originalPath) })
	originalRunInteractive := runInteractiveApp
	called := false
	runInteractiveApp = func(_ context.Context, _ tui.Service) error {
		called = true
		return errors.New("interactive stub")
	}
	t.Cleanup(func() { runInteractiveApp = originalRunInteractive })

	runner := &Runner{logger: &stubLogger{}, storage: nil, config: newRunnerTestConfig()}
	err := runner.Run(contextBackground(), []string{})
	if err == nil {
		t.Fatalf("expected interactive error from stubbed run")
	}
	if !strings.Contains(err.Error(), "interactive stub") {
		t.Fatalf("expected stubbed interactive error, got %v", err)
	}
	if !called {
		t.Fatalf("expected interactive runner to be called")
	}
}

// TestRunner_Run_Help verifies help requests do not error.
func TestRunner_Run_Help(t *testing.T) {
	pathDir := t.TempDir()
	goplsPath := filepath.Join(pathDir, "gopls")
	if err := os.WriteFile(goplsPath, []byte(""), 0o700); err != nil {
		t.Fatalf("write gopls: %v", err)
	}
	gitPath := filepath.Join(pathDir, "git")
	if err := os.WriteFile(gitPath, []byte(""), 0o700); err != nil {
		t.Fatalf("write git: %v", err)
	}
	originalPath := os.Getenv("PATH")
	t.Setenv("PATH", pathDir)
	t.Cleanup(func() { _ = os.Setenv("PATH", originalPath) })

	runner := &Runner{logger: &stubLogger{}, storage: nil, config: newRunnerTestConfig()}
	if err := runner.Run(contextBackground(), []string{"--help"}); err != nil && !errors.Is(err, flag.ErrHelp) {
		t.Fatalf("expected nil help error, got %v", err)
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
