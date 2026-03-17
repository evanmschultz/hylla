// Package enrichment provides unit tests for the enrichment service.
package enrichment

import (
	"context"
	"fmt"
	"io"
	"testing"
	"time"

	applogger "github.com/evanmschultz/hylla/internal/adapters/observability/logger"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/resources/prompts"
)

// stubStorage implements storage dependencies for enrichment unit tests.
type stubStorage struct {
	ports.StoragePort
	blockInputs      map[string]core.EnrichmentInput
	packageInputs    map[string]core.EnrichmentInput
	projectInputs    map[string]core.EnrichmentInput
	previousSnapshot int64
	updates          []core.EnrichmentUpdate
	snapshots        map[string]core.EnrichmentSnapshot
	writeErrors      []error
	writeCalls       int
}

// LoadBlockEnrichmentInputs returns block inputs for unit tests.
func (s *stubStorage) LoadBlockEnrichmentInputs(_ context.Context, _ core.ArtifactRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return s.blockInputs, nil
}

// LoadPackageEnrichmentInputs returns package inputs for unit tests.
func (s *stubStorage) LoadPackageEnrichmentInputs(_ context.Context, _ core.ArtifactRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return s.packageInputs, nil
}

// LoadProjectEnrichmentInputs returns project inputs for unit tests.
func (s *stubStorage) LoadProjectEnrichmentInputs(_ context.Context, _ core.ArtifactRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return s.projectInputs, nil
}

// PreviousSnapshot returns the configured previous snapshot value.
func (s *stubStorage) PreviousSnapshot(_ context.Context, _ core.ArtifactRef, _ int64) (int64, error) {
	return s.previousSnapshot, nil
}

// WriteEnrichment records enrichment updates for assertions.
func (s *stubStorage) WriteEnrichment(_ context.Context, updates []core.EnrichmentUpdate) error {
	s.writeCalls++
	if len(s.writeErrors) > 0 {
		err := s.writeErrors[0]
		s.writeErrors = s.writeErrors[1:]
		if err != nil {
			return err
		}
	}
	s.updates = append(s.updates, updates...)
	return nil
}

// LookupEnrichmentSnapshots returns configured snapshots for unit tests.
func (s *stubStorage) LookupEnrichmentSnapshots(_ context.Context, _ core.ArtifactRef, ids []string, _ int64, _ core.EnrichmentNodeType) (map[string]core.EnrichmentSnapshot, error) {
	results := make(map[string]core.EnrichmentSnapshot, len(ids))
	for _, id := range ids {
		if snap, ok := s.snapshots[id]; ok {
			results[id] = snap
		}
	}
	return results, nil
}

// stubLedger implements ledger dependencies for enrichment unit tests.
type stubLedger struct {
	tasks     map[string]core.IngestTask
	updates   []core.IngestTaskUpdate
	latest    core.IngestTask
	latestOk  bool
	latestErr error
}

// CreateTasks stores tasks for unit tests.
func (l *stubLedger) CreateTasks(_ context.Context, tasks []core.IngestTask) error {
	if l.tasks == nil {
		l.tasks = make(map[string]core.IngestTask, len(tasks))
	}
	for _, task := range tasks {
		l.tasks[task.TargetID] = task
	}
	return nil
}

// UpdateTask updates task status for unit tests.
func (l *stubLedger) UpdateTask(_ context.Context, update core.IngestTaskUpdate) error {
	task, ok := l.tasks[update.TargetID]
	if !ok {
		return nil
	}
	task.Status = update.Status
	task.Attempts = update.Attempts
	task.Error = update.Error
	task.InputDigest = update.InputDigest
	task.UpdatedAt = update.UpdatedAt
	l.tasks[update.TargetID] = task
	l.updates = append(l.updates, update)
	return nil
}

// ListTasks returns tasks that match the requested statuses.
func (l *stubLedger) ListTasks(_ context.Context, _ core.ArtifactRef, _ int64, statuses []core.IngestTaskStatus) ([]core.IngestTask, error) {
	if len(statuses) == 0 {
		return nil, nil
	}
	allowed := make(map[core.IngestTaskStatus]struct{}, len(statuses))
	for _, status := range statuses {
		allowed[status] = struct{}{}
	}
	matches := make([]core.IngestTask, 0, len(l.tasks))
	for _, task := range l.tasks {
		if _, ok := allowed[task.Status]; ok {
			matches = append(matches, task)
		}
	}
	return matches, nil
}

// GetTask returns the requested task when present.
func (l *stubLedger) GetTask(_ context.Context, _ core.ArtifactRef, targetID string, _ int64) (core.IngestTask, bool, error) {
	task, ok := l.tasks[targetID]
	return task, ok, nil
}

// LatestTask reports no prior tasks for unit tests.
func (l *stubLedger) LatestTask(_ context.Context, _ core.ArtifactRef, _ string, _ int64) (core.IngestTask, bool, error) {
	return l.latest, l.latestOk, l.latestErr
}

// newUnitService constructs a service with in-memory stubs for unit tests.
func newUnitService(t *testing.T, storage *stubStorage, ledger *stubLedger) *Service {
	t.Helper()

	templates, err := prompts.NewTemplateStore()
	if err != nil {
		t.Fatalf("templates: %v", err)
	}

	service, err := NewService(storage, ledger, &flakyEnricher{failCount: 0}, &flakyEnricher{failCount: 0}, templates, applogger.New(io.Discard))
	if err != nil {
		t.Fatalf("new service: %v", err)
	}
	service.tokens = stubTokenCounter{}
	return service
}

// TestService_Run_UnitProgress verifies progress updates without Docker dependencies.
func TestService_Run_UnitProgress(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(1)

	storage := &stubStorage{
		blockInputs: map[string]core.EnrichmentInput{
			"block": {
				ID:        "block",
				NodeType:  core.EnrichmentNodeBlock,
				BlockKind: core.BlockKindFunc,
				Content:   "func Hello() {}",
				Docstring: "Hello doc.",
			},
		},
		packageInputs: map[string]core.EnrichmentInput{
			"pkg": {
				ID:        "pkg",
				NodeType:  core.EnrichmentNodePackage,
				Docstring: "Package doc.",
			},
		},
	}

	ledger := &stubLedger{}
	now := time.Now().UTC()
	if err := ledger.CreateTasks(context.Background(), []core.IngestTask{
		{
			ArtifactRef:  ref,
			NodeDomain:   "code",
			TargetID:     "block",
			VersionStart: versionStart,
			RunID:        "run-1",
			Status:       core.IngestTaskStructuralDone,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
		{
			ArtifactRef:  ref,
			NodeDomain:   "code",
			TargetID:     "pkg",
			VersionStart: versionStart,
			RunID:        "run-1",
			Status:       core.IngestTaskStructuralDone,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
	}); err != nil {
		t.Fatalf("create tasks: %v", err)
	}

	recorder := &progressRecorder{}
	service := newUnitService(t, storage, ledger)

	req := Request{
		ArtifactRef:         ref,
		RunID:               "run-1",
		VersionStart:        versionStart,
		SummaryProvider:     "openai",
		SummaryInterface:    "unit",
		SummaryVersion:      "v1",
		SummaryModel:        "gpt-4o-mini-2024-07-18",
		SummaryMaxTokens:    64,
		SummaryTemperature:  0.2,
		EmbeddingModel:      "test-embed",
		EmbeddingDimensions: 3,
		Timeout:             5 * time.Second,
		Progress:            recorder.Report,
	}

	if err := service.Run(context.Background(), req); err != nil {
		t.Fatalf("run enrichment: %v", err)
	}

	if len(storage.updates) == 0 {
		t.Fatalf("expected enrichment updates")
	}
	if len(recorder.updates) == 0 {
		t.Fatalf("expected progress updates")
	}
	last := recorder.updates[len(recorder.updates)-1]
	if last.Completed != last.Total {
		t.Fatalf("expected progress to complete, got %d/%d", last.Completed, last.Total)
	}
	if last.Phase != core.ProgressPhaseEnrichment {
		t.Fatalf("expected enrichment phase, got %q", last.Phase)
	}
}

// TestWriteEnrichmentWithRetry_RetriesAbortedTransactions verifies transient Dgraph aborts are retried.
func TestWriteEnrichmentWithRetry_RetriesAbortedTransactions(t *testing.T) {
	t.Parallel()

	service := newUnitService(t, &stubStorage{
		writeErrors: []error{
			fmt.Errorf("write enrichment: mutate: Transaction has been aborted. Please retry"),
			nil,
		},
	}, &stubLedger{})
	req := Request{ArtifactRef: core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}, RunID: "run-1"}
	updates := []core.EnrichmentUpdate{{
		ArtifactRef:  req.ArtifactRef,
		ID:           "block",
		NodeType:     core.EnrichmentNodeBlock,
		VersionStart: 1,
		Summary:      "summary",
	}}

	storage := service.storage.(*stubStorage)
	if err := service.writeEnrichmentWithRetry(context.Background(), req, updates, core.EnrichmentNodeBlock, "block"); err != nil {
		t.Fatalf("writeEnrichmentWithRetry: %v", err)
	}
	if storage.writeCalls != 2 {
		t.Fatalf("write calls = %d, want 2", storage.writeCalls)
	}
	if len(storage.updates) != 1 {
		t.Fatalf("updates len = %d, want 1", len(storage.updates))
	}
}

// TestWriteEnrichmentWithRetry_NonRetryable verifies permanent write failures do not loop.
func TestWriteEnrichmentWithRetry_NonRetryable(t *testing.T) {
	t.Parallel()

	service := newUnitService(t, &stubStorage{
		writeErrors: []error{fmt.Errorf("write enrichment: permission denied")},
	}, &stubLedger{})
	req := Request{ArtifactRef: core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}, RunID: "run-1"}
	updates := []core.EnrichmentUpdate{{
		ArtifactRef:  req.ArtifactRef,
		ID:           "block",
		NodeType:     core.EnrichmentNodeBlock,
		VersionStart: 1,
		Summary:      "summary",
	}}

	storage := service.storage.(*stubStorage)
	if err := service.writeEnrichmentWithRetry(context.Background(), req, updates, core.EnrichmentNodeBlock, "block"); err == nil {
		t.Fatalf("expected non-retryable error")
	}
	if storage.writeCalls != 1 {
		t.Fatalf("write calls = %d, want 1", storage.writeCalls)
	}
}

// TestIsRetryableEnrichmentWriteError_PleaseRetryOnly verifies generic please-retry text does not trigger write retries.
func TestIsRetryableEnrichmentWriteError_PleaseRetryOnly(t *testing.T) {
	t.Parallel()

	if isRetryableEnrichmentWriteError(fmt.Errorf("upstream says please retry later")) {
		t.Fatalf("expected generic please-retry text to stay non-retryable")
	}
}

// TestService_CreateTasks verifies tasks are seeded from IDs.
func TestService_CreateTasks(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	ledger := &stubLedger{}
	service := newUnitService(t, &stubStorage{}, ledger)

	req := CreateTasksRequest{
		ArtifactRef:  ref,
		RunID:        "run-1",
		VersionStart: 1,
		BlockIDs:     []string{"block"},
		PackageIDs:   []string{"pkg"},
		ProjectIDs:   []string{"proj"},
	}

	if err := service.CreateTasks(context.Background(), req); err != nil {
		t.Fatalf("create tasks: %v", err)
	}
	if len(ledger.tasks) != 3 {
		t.Fatalf("expected 3 tasks, got %d", len(ledger.tasks))
	}
}

// TestService_CopyForwardBlocks verifies copy-forward logic for block groups.
func TestService_CopyForwardBlocks(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	storage := &stubStorage{
		snapshots: map[string]core.EnrichmentSnapshot{
			"block": {ID: "block", Summary: "previous"},
		},
	}
	ledger := &stubLedger{
		tasks: map[string]core.IngestTask{
			"block": {
				ArtifactRef:  ref,
				TargetID:     "block",
				VersionStart: 1,
				Status:       core.IngestTaskStructuralDone,
			},
		},
	}
	service := newUnitService(t, storage, ledger)

	item := &workItem{
		BlockIDs: []string{"block"},
		Inputs: []core.EnrichmentInput{
			{ID: "block"},
		},
	}
	req := Request{ArtifactRef: ref, RunID: "run-1", VersionStart: 1}
	summary, err := service.copyForwardBlocks(context.Background(), req, item, ledger.tasks, "digest", nil, 1, time.Now().UTC())
	if err != nil {
		t.Fatalf("copy forward blocks: %v", err)
	}
	if summary["block"] != "previous" {
		t.Fatalf("expected previous summary")
	}
	if ledger.tasks["block"].Status != core.IngestTaskEnriched {
		t.Fatalf("expected enriched task status")
	}
}

// TestService_CopyForwardContainer verifies copy-forward logic for containers.
func TestService_CopyForwardContainer(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	storage := &stubStorage{
		snapshots: map[string]core.EnrichmentSnapshot{
			"pkg": {ID: "pkg", Summary: "previous"},
		},
	}
	ledger := &stubLedger{
		tasks: map[string]core.IngestTask{
			"pkg": {
				ArtifactRef:  ref,
				TargetID:     "pkg",
				VersionStart: 1,
				Status:       core.IngestTaskStructuralDone,
			},
		},
	}
	service := newUnitService(t, storage, ledger)

	item := &workItem{
		NodeType: core.EnrichmentNodePackage,
		Inputs: []core.EnrichmentInput{
			{ID: "pkg"},
		},
	}
	req := Request{ArtifactRef: ref, RunID: "run-1", VersionStart: 1}
	summary, err := service.copyForwardContainer(context.Background(), req, item, "pkg", ledger.tasks, "digest", nil, 1, time.Now().UTC())
	if err != nil {
		t.Fatalf("copy forward container: %v", err)
	}
	if summary["pkg"] != "previous" {
		t.Fatalf("expected previous summary")
	}
	if ledger.tasks["pkg"].Status != core.IngestTaskEnriched {
		t.Fatalf("expected enriched task status")
	}
}

// TestService_MarkFailures verifies failure marking updates ledger tasks.
func TestService_MarkFailures(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	ledger := &stubLedger{
		tasks: map[string]core.IngestTask{
			"block": {
				ArtifactRef:  ref,
				TargetID:     "block",
				VersionStart: 1,
				Status:       core.IngestTaskStructuralDone,
			},
		},
	}
	service := newUnitService(t, &stubStorage{}, ledger)

	if err := service.markTaskFailed(context.Background(), "block", ledger.tasks, 2, context.DeadlineExceeded); err != nil {
		t.Fatalf("mark task failed: %v", err)
	}
	if ledger.tasks["block"].Error == "" {
		t.Fatalf("expected error to be recorded")
	}
	if err := service.markGroupFailed(context.Background(), []string{"block"}, ledger.tasks, context.DeadlineExceeded); err != nil {
		t.Fatalf("mark group failed: %v", err)
	}
}

// summaryFailureEnricher returns an invalid structured summary payload for degradation tests.
type summaryFailureEnricher struct{}

// Summarize returns a syntactically valid but semantically empty structured payload.
func (summaryFailureEnricher) Summarize(_ context.Context, req core.SummaryRequest) (core.SummaryResult, error) {
	return core.SummaryResult{
		Text:  `{"summary":"","docstring_accuracy":"","docstring_completeness":"","important_comments":[]}`,
		Model: req.Model,
	}, nil
}

// Embed returns an empty result for degradation tests.
func (summaryFailureEnricher) Embed(_ context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error) {
	return core.EmbeddingResult{Vectors: make([][]float32, len(req.Inputs)), Model: req.Model}, nil
}

// recordingEnricher captures embedding requests for oversize tests.
type recordingEnricher struct {
	requests []core.EmbeddingRequest
}

// Summarize returns a stable structured payload for embedding tests.
func (r *recordingEnricher) Summarize(_ context.Context, req core.SummaryRequest) (core.SummaryResult, error) {
	return core.SummaryResult{
		Text:  `{"summary":"summary","docstring_accuracy":"not_applicable","docstring_completeness":"not_applicable","important_comments":[]}`,
		Model: req.Model,
	}, nil
}

// Embed records requests and returns deterministic vectors for assertions.
func (r *recordingEnricher) Embed(_ context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error) {
	r.requests = append(r.requests, req)
	vectors := make([][]float32, 0, len(req.Inputs))
	for _, input := range req.Inputs {
		vectors = append(vectors, []float32{float32(len(input)), 1})
	}
	return core.EmbeddingResult{Vectors: vectors, Model: req.Model}, nil
}

// TestService_Run_DegradesStructuredSummaryFailures_Unit verifies one bad structured summary does not abort the artifact run.
func TestService_Run_DegradesStructuredSummaryFailures_Unit(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(1)
	storage := &stubStorage{
		blockInputs: map[string]core.EnrichmentInput{
			"block": {
				ID:        "block",
				NodeType:  core.EnrichmentNodeBlock,
				BlockKind: core.BlockKindFunc,
				Content:   "func Hello() {}",
				Docstring: "Hello doc.",
			},
		},
	}
	ledger := &stubLedger{}
	now := time.Now().UTC()
	if err := ledger.CreateTasks(context.Background(), []core.IngestTask{{
		ArtifactRef:  ref,
		NodeDomain:   "code",
		TargetID:     "block",
		VersionStart: versionStart,
		RunID:        "run-1",
		Status:       core.IngestTaskStructuralDone,
		CreatedAt:    now,
		UpdatedAt:    now,
	}}); err != nil {
		t.Fatalf("create tasks: %v", err)
	}
	service := newUnitService(t, storage, ledger)
	service.summarizer = summaryFailureEnricher{}
	service.embedder = summaryFailureEnricher{}
	req := Request{
		ArtifactRef:      ref,
		RunID:            "run-1",
		VersionStart:     versionStart,
		SummaryProvider:  "openai",
		SummaryModel:     "gpt-4o-mini-2024-07-18",
		SummaryMaxTokens: 64,
		EmbeddingModel:   "test-embed",
		Timeout:          5 * time.Second,
	}
	if err := service.Run(context.Background(), req); err != nil {
		t.Fatalf("run enrichment: %v", err)
	}
	if len(storage.updates) != 1 {
		t.Fatalf("expected one degraded update, got %d", len(storage.updates))
	}
	update := storage.updates[0]
	if update.Enriched {
		t.Fatalf("expected degraded update to be marked unenriched")
	}
	if update.Summary != "" {
		t.Fatalf("expected degraded summary to stay empty")
	}
	task := ledger.tasks["block"]
	if task.Status != core.IngestTaskDegraded {
		t.Fatalf("expected degraded task to remain retryable, got %s", task.Status)
	}
	if task.Error == "" {
		t.Fatalf("expected degraded task error to be recorded")
	}
	if task.InputDigest != "" {
		t.Fatalf("expected degraded task digest to remain empty")
	}
}

// TestService_Run_RetriesDegradedTasks verifies degraded tasks stay eligible for later successful enrichment.
func TestService_Run_RetriesDegradedTasks(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(1)
	storage := &stubStorage{
		blockInputs: map[string]core.EnrichmentInput{
			"block": {
				ID:        "block",
				NodeType:  core.EnrichmentNodeBlock,
				BlockKind: core.BlockKindFunc,
				Content:   "func Hello() {}",
				Docstring: "Hello doc.",
			},
		},
	}
	ledger := &stubLedger{}
	now := time.Now().UTC()
	if err := ledger.CreateTasks(context.Background(), []core.IngestTask{{
		ArtifactRef:  ref,
		NodeDomain:   "code",
		TargetID:     "block",
		VersionStart: versionStart,
		RunID:        "run-1",
		Status:       core.IngestTaskDegraded,
		Error:        "structured summary degraded",
		CreatedAt:    now,
		UpdatedAt:    now,
	}}); err != nil {
		t.Fatalf("create tasks: %v", err)
	}
	service := newUnitService(t, storage, ledger)
	service.summarizer = &recordingEnricher{}
	service.embedder = &recordingEnricher{}
	req := Request{
		ArtifactRef:      ref,
		RunID:            "run-1",
		VersionStart:     versionStart,
		SummaryProvider:  "openai",
		SummaryModel:     "gpt-4o-mini-2024-07-18",
		SummaryMaxTokens: 64,
		EmbeddingModel:   "test-embed",
		Timeout:          5 * time.Second,
	}
	if err := service.Run(context.Background(), req); err != nil {
		t.Fatalf("run enrichment: %v", err)
	}
	task := ledger.tasks["block"]
	if task.Status != core.IngestTaskEnriched {
		t.Fatalf("expected degraded task to become enriched, got %s", task.Status)
	}
	if task.Error != "" {
		t.Fatalf("expected retry to clear error, got %q", task.Error)
	}
	if task.InputDigest == "" {
		t.Fatalf("expected retry to record input digest")
	}
}

// TestService_EmbedWithRetry_ChunksOversizedInputs verifies oversized embedding inputs are chunked and recombined.
func TestService_EmbedWithRetry_ChunksOversizedInputs(t *testing.T) {
	service := newUnitService(t, &stubStorage{}, &stubLedger{})
	recorder := &recordingEnricher{}
	service.embedder = recorder
	service.tokens = stubTokenCounter{countFn: func(_ string, text string) (int, error) {
		switch text {
		case "alpha beta gamma delta":
			return 12, nil
		case "alpha beta":
			return 6, nil
		case "gamma delta":
			return 6, nil
		default:
			return len(text), nil
		}
	}}
	req := Request{
		ArtifactRef:             core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"},
		RunID:                   "run-1",
		EmbeddingModel:          "test-embed",
		EmbeddingMaxInputTokens: 8,
		EmbeddingChunkTokens:    6,
		EmbeddingOversizePolicy: core.EmbeddingOversizePolicyChunkAverage,
	}
	result, err := service.embedWithRetry(context.Background(), req, []string{"alpha beta gamma delta"}, newBudgetState(req), []any{"node_id", "block"})
	if err != nil {
		t.Fatalf("embedWithRetry: %v", err)
	}
	if len(recorder.requests) != 1 {
		t.Fatalf("expected one provider request, got %d", len(recorder.requests))
	}
	if got := recorder.requests[0].Inputs; len(got) < 2 {
		t.Fatalf("unexpected provider inputs: %v", got)
	}
	if len(result.Vectors) != 1 || len(result.Vectors[0]) != 2 {
		t.Fatalf("expected one recombined vector, got %v", result.Vectors)
	}
	if result.Vectors[0][0] == 0 || result.Vectors[0][1] == 0 {
		t.Fatalf("expected recombined vector to retain both chunk contributions, got %v", result.Vectors[0])
	}
}
