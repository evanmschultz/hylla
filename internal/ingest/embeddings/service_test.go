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

// progressRecorder captures progress updates for assertions.
type progressRecorder struct {
	updates []core.ProgressUpdate
}

// Report records the progress update.
func (p *progressRecorder) Report(update core.ProgressUpdate) {
	p.updates = append(p.updates, update)
}

// errorEmbedder fails all embedding requests for testing.
type errorEmbedder struct{}

// Embed returns an error for testing error handling.
func (errorEmbedder) Embed(_ context.Context, _ core.EmbeddingRequest) (core.EmbeddingResult, error) {
	return core.EmbeddingResult{}, context.Canceled
}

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

// TestService_Run_EmbedsPackageAndProject verifies package/project embeddings are written.
func TestService_Run_EmbedsPackageAndProject(t *testing.T) {
	storage := &stubStorage{
		packageInputs: map[string]core.EnrichmentInput{
			"pkg": {
				ID:        "pkg",
				NodeType:  core.EnrichmentNodePackage,
				Docstring: "package doc",
			},
		},
		projectInputs: map[string]core.EnrichmentInput{
			"proj": {
				ID:        "proj",
				NodeType:  core.EnrichmentNodeProject,
				Docstring: "project doc",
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
		PackageIDs:     []string{"pkg"},
		ProjectIDs:     []string{"proj"},
		EmbeddingModel: "embed",
	}
	if err := service.Run(context.Background(), req); err != nil {
		t.Fatalf("run: %v", err)
	}
	if len(storage.updates) != 2 {
		t.Fatalf("expected two updates, got %d", len(storage.updates))
	}
}

// TestService_Run_ProgressReporter verifies progress updates are emitted.
func TestService_Run_ProgressReporter(t *testing.T) {
	storage := &stubStorage{
		blockInputs: map[string]core.EnrichmentInput{
			"b1": {
				ID:        "b1",
				NodeType:  core.EnrichmentNodeBlock,
				Content:   "content",
				Docstring: "doc",
			},
			"b2": {
				ID:       "b2",
				NodeType: core.EnrichmentNodeBlock,
			},
		},
	}
	recorder := &progressRecorder{}
	service, err := NewService(storage, stubEmbedder{}, stubLogger{})
	if err != nil {
		t.Fatalf("new service: %v", err)
	}
	req := Request{
		RepoRef:        core.RepoRef{RepoID: "repo", Branch: "main"},
		VersionStart:   1,
		BlockIDs:       []string{"b1", "b2"},
		EmbeddingModel: "embed",
		Progress:       recorder.Report,
	}
	if err := service.Run(context.Background(), req); err != nil {
		t.Fatalf("run: %v", err)
	}
	if len(recorder.updates) == 0 {
		t.Fatalf("expected progress updates")
	}
	last := recorder.updates[len(recorder.updates)-1]
	if last.Total != 1 {
		t.Fatalf("expected total 1, got %d", last.Total)
	}
	if last.Completed != 1 {
		t.Fatalf("expected completed 1, got %d", last.Completed)
	}
	if last.Phase != core.ProgressPhaseEmbeddings {
		t.Fatalf("expected embeddings phase, got %q", last.Phase)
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

// TestService_Run_MissingEmbeddingModel verifies required embedding model validation.
func TestService_Run_MissingEmbeddingModel(t *testing.T) {
	service, err := NewService(&stubStorage{}, stubEmbedder{}, stubLogger{})
	if err != nil {
		t.Fatalf("new service: %v", err)
	}
	req := Request{
		RepoRef:      core.RepoRef{RepoID: "repo", Branch: "main"},
		VersionStart: 1,
	}
	if err := service.Run(context.Background(), req); err == nil {
		t.Fatalf("expected missing embedding model error")
	}
}

// TestService_Run_EmbedderError verifies errors propagate from the embedder.
func TestService_Run_EmbedderError(t *testing.T) {
	storage := &stubStorage{
		blockInputs: map[string]core.EnrichmentInput{
			"b1": {ID: "b1", NodeType: core.EnrichmentNodeBlock, Content: "content"},
		},
	}
	service, err := NewService(storage, errorEmbedder{}, stubLogger{})
	if err != nil {
		t.Fatalf("new service: %v", err)
	}
	req := Request{
		RepoRef:        core.RepoRef{RepoID: "repo", Branch: "main"},
		VersionStart:   1,
		BlockIDs:       []string{"b1"},
		EmbeddingModel: "embed",
	}
	if err := service.Run(context.Background(), req); err == nil {
		t.Fatalf("expected embedder error")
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
