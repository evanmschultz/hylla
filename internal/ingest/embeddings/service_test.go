// Package embeddings provides tests for embedding-only workflows.
package embeddings

import (
	"context"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// stubEmbedder implements the Embedder interface for tests.
type stubEmbedder struct{}

// Embed returns deterministic vectors for testing.
func (s stubEmbedder) Embed(_ context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error) {
	vectors := make([][]float32, len(req.Inputs))
	for i := range req.Inputs {
		vectors[i] = []float32{float32(len(req.Inputs[i]))}
	}
	return core.EmbeddingResult{Vectors: vectors, Model: req.Model}, nil
}

// stubStorage implements the Storage interface for tests.
type stubStorage struct {
	blockInputs   map[string]core.EnrichmentInput
	packageInputs map[string]core.EnrichmentInput
	projectInputs map[string]core.EnrichmentInput
	updates       []core.EnrichmentUpdate
}

// LoadBlockEnrichmentInputs returns stubbed block inputs.
func (s *stubStorage) LoadBlockEnrichmentInputs(_ context.Context, _ core.RepoRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return s.blockInputs, nil
}

// LoadPackageEnrichmentInputs returns stubbed package inputs.
func (s *stubStorage) LoadPackageEnrichmentInputs(_ context.Context, _ core.RepoRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return s.packageInputs, nil
}

// LoadProjectEnrichmentInputs returns stubbed project inputs.
func (s *stubStorage) LoadProjectEnrichmentInputs(_ context.Context, _ core.RepoRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return s.projectInputs, nil
}

// WriteEnrichment captures updates for assertions.
func (s *stubStorage) WriteEnrichment(_ context.Context, updates []core.EnrichmentUpdate) error {
	s.updates = append(s.updates, updates...)
	return nil
}

// stubLogger is a minimal logger for tests.
type stubLogger struct{}

// Debug logs a debug-level message.
func (stubLogger) Debug(string, ...any) {}

// Info logs an info-level message.
func (stubLogger) Info(string, ...any) {}

// Warn logs a warning-level message.
func (stubLogger) Warn(string, ...any) {}

// Error logs an error-level message.
func (stubLogger) Error(string, ...any) {}

// With returns a logger with additional context.
func (stubLogger) With(...any) ports.Logger { return stubLogger{} }

// SetLevel updates the log level.
func (stubLogger) SetLevel(ports.LogLevel) {}

// SetReportTimestamp toggles timestamp emission.
func (stubLogger) SetReportTimestamp(bool) {}

// SetReportCaller toggles caller reporting.
func (stubLogger) SetReportCaller(bool) {}

// SetTimeFormat sets the timestamp layout.
func (stubLogger) SetTimeFormat(string) {}

// SetPrefix changes the log line prefix.
func (stubLogger) SetPrefix(string) {}

// TestService_Run_EmbedsContentAndDocstring verifies embeddings are written.
func TestService_Run_EmbedsContentAndDocstring(t *testing.T) {
	storage := &stubStorage{
		blockInputs: map[string]core.EnrichmentInput{
			"b1": {
				ID:        "b1",
				NodeType:  core.EnrichmentNodeBlock,
				Content:   "content",
				Docstring: "doc",
			},
		},
	}
	service, err := NewService(storage, stubEmbedder{}, stubLogger{})
	if err != nil {
		t.Fatalf("new service: %v", err)
	}
	req := Request{
		RepoRef:        core.RepoRef{RepoID: "repo", Branch: "main"},
		VersionStart:   1,
		BlockIDs:       []string{"b1"},
		EmbeddingModel: "embed",
	}
	if err := service.Run(context.Background(), req); err != nil {
		t.Fatalf("run: %v", err)
	}
	if len(storage.updates) != 1 {
		t.Fatalf("expected one update, got %d", len(storage.updates))
	}
	update := storage.updates[0]
	if len(update.ContentEmbedding) == 0 || len(update.DocstringEmbedding) == 0 {
		t.Fatalf("expected embeddings to be populated")
	}
	if update.Summary != "" {
		t.Fatalf("expected summary to remain empty")
	}
}

// TestService_Run_BudgetExceeded verifies call budgets are enforced.
func TestService_Run_BudgetExceeded(t *testing.T) {
	storage := &stubStorage{
		blockInputs: map[string]core.EnrichmentInput{
			"b1": {ID: "b1", NodeType: core.EnrichmentNodeBlock, Content: "a"},
			"b2": {ID: "b2", NodeType: core.EnrichmentNodeBlock, Content: "b"},
		},
	}
	service, err := NewService(storage, stubEmbedder{}, stubLogger{})
	if err != nil {
		t.Fatalf("new service: %v", err)
	}
	req := Request{
		RepoRef:              core.RepoRef{RepoID: "repo", Branch: "main"},
		VersionStart:         1,
		BlockIDs:             []string{"b1", "b2"},
		EmbeddingModel:       "embed",
		EmbeddingBudgetCalls: 1,
	}
	if err := service.Run(context.Background(), req); err == nil {
		t.Fatalf("expected budget error")
	}
}

// TestService_Run_SkipsEmptyInputs verifies empty inputs are ignored.
func TestService_Run_SkipsEmptyInputs(t *testing.T) {
	storage := &stubStorage{
		blockInputs: map[string]core.EnrichmentInput{
			"b1": {ID: "b1", NodeType: core.EnrichmentNodeBlock},
		},
	}
	service, err := NewService(storage, stubEmbedder{}, stubLogger{})
	if err != nil {
		t.Fatalf("new service: %v", err)
	}
	req := Request{
		RepoRef:        core.RepoRef{RepoID: "repo", Branch: "main"},
		VersionStart:   1,
		BlockIDs:       []string{"b1"},
		EmbeddingModel: "embed",
	}
	if err := service.Run(context.Background(), req); err != nil {
		t.Fatalf("run: %v", err)
	}
	if len(storage.updates) != 0 {
		t.Fatalf("expected no updates, got %d", len(storage.updates))
	}
}
