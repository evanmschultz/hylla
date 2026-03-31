// Package embeddings provides tests for embedding-only workflows.
package embeddings

import (
	"context"
	"strings"
	"testing"
	"time"

	memoryledger "github.com/evanmschultz/hylla/internal/adapters/ledger/memory"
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
	blockInputs      map[string]core.EnrichmentInput
	packageInputs    map[string]core.EnrichmentInput
	projectInputs    map[string]core.EnrichmentInput
	previousSnapshot int64
	snapshots        map[string]core.EnrichmentSnapshot
	updates          []core.EnrichmentUpdate
}

// PreviousSnapshot returns the configured previous snapshot for tests.
func (s *stubStorage) PreviousSnapshot(_ context.Context, _ core.ArtifactRef, _ int64) (int64, error) {
	return s.previousSnapshot, nil
}

// LoadBlockEnrichmentInputs returns stubbed block inputs.
func (s *stubStorage) LoadBlockEnrichmentInputs(_ context.Context, _ core.ArtifactRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return s.blockInputs, nil
}

// LoadPackageEnrichmentInputs returns stubbed package inputs.
func (s *stubStorage) LoadPackageEnrichmentInputs(_ context.Context, _ core.ArtifactRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return s.packageInputs, nil
}

// LoadProjectEnrichmentInputs returns stubbed project inputs.
func (s *stubStorage) LoadProjectEnrichmentInputs(_ context.Context, _ core.ArtifactRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return s.projectInputs, nil
}

// LookupEnrichmentSnapshots returns configured snapshots for copy-forward tests.
func (s *stubStorage) LookupEnrichmentSnapshots(_ context.Context, _ core.ArtifactRef, ids []string, _ int64, _ core.EnrichmentNodeType) (map[string]core.EnrichmentSnapshot, error) {
	results := make(map[string]core.EnrichmentSnapshot, len(ids))
	for _, id := range ids {
		snapshot, ok := s.snapshots[id]
		if ok {
			results[id] = snapshot
		}
	}
	return results, nil
}

// WriteEnrichment captures updates for assertions.
func (s *stubStorage) WriteEnrichment(_ context.Context, updates []core.EnrichmentUpdate) error {
	s.updates = append(s.updates, updates...)
	return nil
}

// UpsertLLMCallRecords is a no-op for embedding service tests.
func (s *stubStorage) UpsertLLMCallRecords(context.Context, []core.LLMCallRecord) error {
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

// recordingEmbedder captures embedding requests for oversize tests.
type recordingEmbedder struct {
	requests []core.EmbeddingRequest
	vectorFn func(input string) []float32
}

// Embed records the request and returns deterministic vectors for assertions.
func (r *recordingEmbedder) Embed(_ context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error) {
	r.requests = append(r.requests, req)
	vectors := make([][]float32, 0, len(req.Inputs))
	for _, input := range req.Inputs {
		vector := []float32{float32(len(input)), 1}
		if r.vectorFn != nil {
			vector = r.vectorFn(input)
		}
		vectors = append(vectors, vector)
	}
	return core.EmbeddingResult{Vectors: vectors, Model: req.Model}, nil
}

// stubEmbeddingTokenCounter supplies deterministic token counts for oversize tests.
type stubEmbeddingTokenCounter struct {
	counts map[string]int
}

// CountTokens returns the configured token count or falls back to the input length.
func (s stubEmbeddingTokenCounter) CountTokens(_ string, text string) (int, error) {
	if count, ok := s.counts[text]; ok {
		return count, nil
	}
	if text == "" {
		return 0, nil
	}
	return len(text), nil
}

// newTestService constructs an embeddings service with an in-memory ledger.
func newTestService(t *testing.T, storage *stubStorage, embedder Embedder) (*Service, *memoryledger.Ledger) {
	t.Helper()

	ledger := memoryledger.NewLedger()
	service, err := NewService(storage, ledger, embedder, stubLogger{})
	if err != nil {
		t.Fatalf("new service: %v", err)
	}
	return service, ledger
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
	service, _ := newTestService(t, storage, stubEmbedder{})
	req := Request{
		ArtifactRef:    core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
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
	service, _ := newTestService(t, storage, stubEmbedder{})
	req := Request{
		ArtifactRef:    core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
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
	service, _ := newTestService(t, storage, stubEmbedder{})
	req := Request{
		ArtifactRef:    core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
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
	service, _ := newTestService(t, storage, stubEmbedder{})
	req := Request{
		ArtifactRef:          core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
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
	service, _ := newTestService(t, &stubStorage{}, stubEmbedder{})
	req := Request{
		ArtifactRef:  core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
		VersionStart: 1,
	}
	if err := service.Run(context.Background(), req); err == nil {
		t.Fatalf("expected missing embedding model error")
	}
}

// TestService_Run_ChunksOversizedEmbeddingInputs verifies oversized inputs are chunked and recombined into one stored vector.
func TestService_Run_ChunksOversizedEmbeddingInputs(t *testing.T) {
	storage := &stubStorage{
		blockInputs: map[string]core.EnrichmentInput{
			"b1": {
				ID:       "b1",
				NodeType: core.EnrichmentNodeBlock,
				Content:  "alpha beta gamma delta",
			},
		},
	}
	embedder := &recordingEmbedder{
		vectorFn: func(input string) []float32 { return []float32{float32(len(input)), 1} },
	}
	service, _ := newTestService(t, storage, embedder)
	service.tokens = stubEmbeddingTokenCounter{counts: map[string]int{
		"alpha beta gamma delta": 12,
		"alpha beta":             6,
		"gamma delta":            6,
	}}
	req := Request{
		ArtifactRef:             core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
		VersionStart:            1,
		BlockIDs:                []string{"b1"},
		EmbeddingModel:          "embed",
		EmbeddingMaxInputTokens: 8,
		EmbeddingChunkTokens:    6,
		EmbeddingOversizePolicy: core.EmbeddingOversizePolicyChunkAverage,
	}
	if err := service.Run(context.Background(), req); err != nil {
		t.Fatalf("run: %v", err)
	}
	if len(embedder.requests) != 1 {
		t.Fatalf("expected one provider request, got %d", len(embedder.requests))
	}
	if got := embedder.requests[0].Inputs; len(got) < 2 {
		t.Fatalf("unexpected provider inputs: %v", got)
	}
	if len(storage.updates) != 1 {
		t.Fatalf("expected one update, got %d", len(storage.updates))
	}
	vector := storage.updates[0].ContentEmbedding
	if len(vector) != 2 {
		t.Fatalf("expected 2-d combined vector, got %v", vector)
	}
	if vector[0] == 0 || vector[1] == 0 {
		t.Fatalf("expected weighted average to keep both chunk contributions, got %v", vector)
	}
}

// TestService_Run_SkipsOversizedEmbeddingInputs verifies skip policy avoids oversized upstream calls.
func TestService_Run_SkipsOversizedEmbeddingInputs(t *testing.T) {
	storage := &stubStorage{
		blockInputs: map[string]core.EnrichmentInput{
			"b1": {
				ID:       "b1",
				NodeType: core.EnrichmentNodeBlock,
				Content:  "oversized content",
			},
		},
	}
	embedder := &recordingEmbedder{}
	service, _ := newTestService(t, storage, embedder)
	service.tokens = stubEmbeddingTokenCounter{counts: map[string]int{"oversized content": 20}}
	req := Request{
		ArtifactRef:             core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
		VersionStart:            1,
		BlockIDs:                []string{"b1"},
		EmbeddingModel:          "embed",
		EmbeddingMaxInputTokens: 8,
		EmbeddingOversizePolicy: core.EmbeddingOversizePolicySkip,
	}
	if err := service.Run(context.Background(), req); err != nil {
		t.Fatalf("run: %v", err)
	}
	if len(embedder.requests) != 0 {
		t.Fatalf("expected no provider calls for skipped oversized input, got %d", len(embedder.requests))
	}
	if len(storage.updates) != 1 {
		t.Fatalf("expected one update, got %d", len(storage.updates))
	}
	if storage.updates[0].ContentEmbedding != nil {
		t.Fatalf("expected skipped content embedding to remain nil")
	}
}

// TestCombineResolvedEmbeddings_MismatchedVectors verifies recombination rejects invalid provider responses.
func TestCombineResolvedEmbeddings_MismatchedVectors(t *testing.T) {
	_, err := combineResolvedEmbeddings(core.EmbeddingResult{Vectors: [][]float32{{1, 0}}}, []embeddingInputPlan{{Resolved: []string{"a", "b"}, Weights: []int{1, 1}}})
	if err == nil {
		t.Fatalf("expected mismatch error")
	}
	if got := err.Error(); got == "" {
		t.Fatalf("expected mismatch error text")
	}
}

// TestCombineResolvedEmbeddings_MismatchedVectorWidths verifies chunk recombination rejects width mismatches.
func TestCombineResolvedEmbeddings_MismatchedVectorWidths(t *testing.T) {
	t.Parallel()

	_, err := combineResolvedEmbeddings(core.EmbeddingResult{
		Vectors: [][]float32{{1, 0}, {1, 0, 2}},
	}, []embeddingInputPlan{{Resolved: []string{"a", "b"}, Weights: []int{1, 1}}})
	if err == nil {
		t.Fatalf("expected width mismatch error")
	}
	if !strings.Contains(err.Error(), "mismatched vector dimensions") {
		t.Fatalf("error = %q", err.Error())
	}
}

// TestService_Run_EmbedderError verifies errors propagate from the embedder.
func TestService_Run_EmbedderError(t *testing.T) {
	storage := &stubStorage{
		blockInputs: map[string]core.EnrichmentInput{
			"b1": {ID: "b1", NodeType: core.EnrichmentNodeBlock, Content: "content"},
		},
	}
	service, _ := newTestService(t, storage, errorEmbedder{})
	req := Request{
		ArtifactRef:    core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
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
	service, ledger := newTestService(t, storage, stubEmbedder{})
	req := Request{
		ArtifactRef:    core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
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
	task, ok, err := ledger.GetTask(context.Background(), req.ArtifactRef, "b1", req.VersionStart)
	if err != nil {
		t.Fatalf("get task: %v", err)
	}
	if !ok {
		t.Fatalf("expected task to be created")
	}
	if task.Status != core.IngestTaskEnriched {
		t.Fatalf("expected empty input task to be marked enriched, got %s", task.Status)
	}
}

// TestService_Run_CopyForwardsUnchangedInputs verifies unchanged nodes reuse prior snapshots without new embedding calls.
func TestService_Run_CopyForwardsUnchangedInputs(t *testing.T) {
	storage := &stubStorage{
		blockInputs: map[string]core.EnrichmentInput{
			"b1": {
				ID:        "b1",
				NodeType:  core.EnrichmentNodeBlock,
				BlockKind: core.BlockKindFunc,
				Content:   "func Copy() {}",
				Docstring: "copy doc",
			},
		},
		previousSnapshot: 1,
		snapshots: map[string]core.EnrichmentSnapshot{
			"b1": {
				ID:                 "b1",
				Summary:            "prior summary",
				ContentEmbedding:   []float32{1, 2},
				DocstringEmbedding: []float32{3, 4},
				SummaryContextIDs:  []string{"ctx-1"},
				Enriched:           true,
			},
		},
	}
	embedder := &recordingEmbedder{}
	service, ledger := newTestService(t, storage, embedder)
	req := Request{
		ArtifactRef:    core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
		RunID:          "run-copy",
		VersionStart:   2,
		BlockIDs:       []string{"b1"},
		EmbeddingModel: "embed",
	}
	digest, err := service.inputDigest(storage.blockInputs["b1"], "func Copy() {}", "copy doc")
	if err != nil {
		t.Fatalf("inputDigest: %v", err)
	}
	now := time.Now().UTC()
	if err := ledger.CreateTasks(context.Background(), []core.IngestTask{{
		ArtifactRef:  req.ArtifactRef,
		NodeDomain:   "code",
		TargetID:     "b1",
		VersionStart: 1,
		RunID:        "run-prev",
		Status:       core.IngestTaskEnriched,
		InputDigest:  digest,
		CreatedAt:    now,
		UpdatedAt:    now,
	}}); err != nil {
		t.Fatalf("CreateTasks: %v", err)
	}
	if err := service.Run(context.Background(), req); err != nil {
		t.Fatalf("run: %v", err)
	}
	if len(embedder.requests) != 0 {
		t.Fatalf("expected no embedding requests, got %d", len(embedder.requests))
	}
	if len(storage.updates) != 1 {
		t.Fatalf("expected one copied-forward update, got %d", len(storage.updates))
	}
	update := storage.updates[0]
	if update.Summary != "prior summary" {
		t.Fatalf("expected summary copy-forward, got %q", update.Summary)
	}
	if len(update.ContentEmbedding) != 2 || update.ContentEmbedding[0] != 1 {
		t.Fatalf("expected prior content embedding, got %v", update.ContentEmbedding)
	}
	if len(update.SummaryContextIDs) != 1 || update.SummaryContextIDs[0] != "ctx-1" {
		t.Fatalf("expected prior summary context ids, got %v", update.SummaryContextIDs)
	}
	task, ok, err := ledger.GetTask(context.Background(), req.ArtifactRef, "b1", req.VersionStart)
	if err != nil {
		t.Fatalf("GetTask: %v", err)
	}
	if !ok {
		t.Fatalf("expected current task")
	}
	if task.Status != core.IngestTaskEnriched {
		t.Fatalf("expected current task enriched, got %s", task.Status)
	}
	if task.InputDigest != digest {
		t.Fatalf("expected copied digest %q, got %q", digest, task.InputDigest)
	}
}
