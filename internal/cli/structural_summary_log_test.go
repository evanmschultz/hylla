// Package cli provides tests for structural summary logging helpers.
package cli

import (
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ingest/structural"
	"github.com/evanmschultz/hylla/internal/ports"
)

// structuredRecordedEntry captures one structured log call for assertions.
type structuredRecordedEntry struct {
	level   string
	message string
	keyvals []any
}

// structuredRecordingLogger captures structured log messages emitted during tests.
type structuredRecordingLogger struct {
	level   ports.LogLevel
	entries []structuredRecordedEntry
}

// Debug records one debug-level message.
func (l *structuredRecordingLogger) Debug(message string, keyvals ...any) {
	l.entries = append(l.entries, structuredRecordedEntry{level: "debug", message: strings.TrimSpace(message), keyvals: append([]any(nil), keyvals...)})
}

// Info records one info-level message.
func (l *structuredRecordingLogger) Info(message string, keyvals ...any) {
	l.entries = append(l.entries, structuredRecordedEntry{level: "info", message: strings.TrimSpace(message), keyvals: append([]any(nil), keyvals...)})
}

// Warn records one warn-level message.
func (l *structuredRecordingLogger) Warn(message string, keyvals ...any) {
	l.entries = append(l.entries, structuredRecordedEntry{level: "warn", message: strings.TrimSpace(message), keyvals: append([]any(nil), keyvals...)})
}

// Error records one error-level message.
func (l *structuredRecordingLogger) Error(message string, keyvals ...any) {
	l.entries = append(l.entries, structuredRecordedEntry{level: "error", message: strings.TrimSpace(message), keyvals: append([]any(nil), keyvals...)})
}

// With returns the same logger for chained test logging.
func (l *structuredRecordingLogger) With(...any) ports.Logger { return l }

// SetLevel updates the current log level.
func (l *structuredRecordingLogger) SetLevel(level ports.LogLevel) { l.level = level }

// SetReportTimestamp is a no-op for test compatibility.
func (l *structuredRecordingLogger) SetReportTimestamp(bool) {}

// SetReportCaller is a no-op for test compatibility.
func (l *structuredRecordingLogger) SetReportCaller(bool) {}

// SetTimeFormat is a no-op for test compatibility.
func (l *structuredRecordingLogger) SetTimeFormat(string) {}

// SetPrefix is a no-op for test compatibility.
func (l *structuredRecordingLogger) SetPrefix(string) {}

// value returns the structured value stored for one key in an entry.
func (e structuredRecordedEntry) value(key string) any {
	for i := 0; i+1 < len(e.keyvals); i += 2 {
		candidate, ok := e.keyvals[i].(string)
		if ok && candidate == key {
			return e.keyvals[i+1]
		}
	}
	return nil
}

// findMessage returns the first entry with the requested message.
func (l *structuredRecordingLogger) findMessage(message string) (structuredRecordedEntry, bool) {
	for _, entry := range l.entries {
		if entry.message == strings.TrimSpace(message) {
			return entry, true
		}
	}
	return structuredRecordedEntry{}, false
}

// TestLogStructuralMaterializationSummary_ReportsSplitCounts verifies the helper keeps metadata and reopen counts distinct.
func TestLogStructuralMaterializationSummary_ReportsSplitCounts(t *testing.T) {
	t.Parallel()

	logger := &structuredRecordingLogger{}
	summary := structural.MaterializationSummary{
		Observed:          structural.BatchCounts{Blocks: 2000, Packages: 10, Projects: 1},
		MetadataTouched:   structural.BatchCounts{Blocks: 5186, Packages: 28, Projects: 1},
		Persisted:         structural.BatchCounts{Blocks: 1459, Packages: 21, Projects: 1},
		MetadataOnly:      structural.BatchCounts{Blocks: 3727, Packages: 7, Projects: 0},
		DefinitionChanged: structural.BatchCounts{Blocks: 59},
	}

	logStructuralMaterializationSummary(logger, core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"}, "inspect-update-run", summary)

	if len(logger.entries) != 1 {
		t.Fatalf("entry count = %d, want 1", len(logger.entries))
	}
	entry := logger.entries[0]
	if entry.level != "info" {
		t.Fatalf("level = %q, want info", entry.level)
	}
	if entry.message != "structural scope ready" {
		t.Fatalf("message = %q", entry.message)
	}
	if got := entry.value("artifact_ref"); got != "github.com/evanmschultz/hylla@main" {
		t.Fatalf("artifact_ref = %#v", got)
	}
	if got := entry.value("run_id"); got != "inspect-update-run" {
		t.Fatalf("run_id = %#v", got)
	}
	if got := entry.value("metadata_touched"); got != 5215 {
		t.Fatalf("metadata_touched = %#v, want 5215", got)
	}
	if got := entry.value("rows_reopened"); got != 1481 {
		t.Fatalf("rows_reopened = %#v, want 1481", got)
	}
	if got := entry.value("metadata_only"); got != 3734 {
		t.Fatalf("metadata_only = %#v, want 3734", got)
	}
	if got := entry.value("definition_changed"); got != 59 {
		t.Fatalf("definition_changed = %#v, want 59", got)
	}
}

// TestRunInspectWithOptions_LogsTouchedStructuralCounts verifies inspect logs storage-backed metadata touch counts rather than parser-only observed counts.
func TestRunInspectWithOptions_LogsTouchedStructuralCounts(t *testing.T) {
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skip("gopls not available")
	}
	t.Cleanup(swapDgraphReachabilityCheckForTest(func(_ context.Context, _ string) error { return nil }))

	repoRoot := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), []byte("module example.com/repo\n\ngo 1.26.0\n"), 0o644); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), []byte("package main\n\nfunc main() {}\n"), 0o644); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "init"); err != nil {
		t.Fatalf("git init: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "add", "go.mod", "main.go"); err != nil {
		t.Fatalf("git add: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "commit", "-m", "init"); err != nil {
		t.Fatalf("git commit: %v", err)
	}
	if _, err := runGit(context.Background(), repoRoot, "branch", "-M", "main"); err != nil {
		t.Fatalf("git branch -M main: %v", err)
	}

	logger := &structuredRecordingLogger{}
	storage := &stubStorage{
		touchOpenStructuralMetadataProjects: 1,
		touchOpenStructuralMetadataPackages: 1,
		touchOpenStructuralMetadataBlocks:   2,
	}
	runner := &Runner{logger: logger, storage: storage, config: core.DefaultConfig()}
	if err := runner.runInspectWithOptions(context.Background(), inspectOptions{
		SourceDir:      repoRoot,
		ArtifactID:     "example.com/repo",
		Branch:         "main",
		Interactive:    false,
		EnrichmentMode: core.EnrichmentModeStructuralOnly,
	}); err != nil {
		t.Fatalf("runInspectWithOptions: %v", err)
	}

	entry, ok := logger.findMessage("structural scope ready")
	if !ok {
		t.Fatalf("expected structural scope log entry, got %#v", logger.entries)
	}
	if got := entry.value("metadata_touched"); got != 4 {
		t.Fatalf("metadata_touched = %#v, want 4", got)
	}
	if got := entry.value("rows_reopened"); got != 3 {
		t.Fatalf("rows_reopened = %#v, want 3", got)
	}
	if got := entry.value("metadata_only"); got != 1 {
		t.Fatalf("metadata_only = %#v, want 1", got)
	}
}
