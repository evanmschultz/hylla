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
func (s *stubStorage) LoadBlockEnrichmentInputs(_ context.Context, _ core.RepoRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return s.blockInputs, nil
}

// LoadPackageEnrichmentInputs returns package inputs for unit tests.
func (s *stubStorage) LoadPackageEnrichmentInputs(_ context.Context, _ core.RepoRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return s.packageInputs, nil
}

// LoadProjectEnrichmentInputs returns project inputs for unit tests.
func (s *stubStorage) LoadProjectEnrichmentInputs(_ context.Context, _ core.RepoRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return s.projectInputs, nil
}

// PreviousSnapshot returns the configured previous snapshot value.
func (s *stubStorage) PreviousSnapshot(_ context.Context, _ core.RepoRef, _ int64) (int64, error) {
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
func (s *stubStorage) LookupEnrichmentSnapshots(_ context.Context, _ core.RepoRef, ids []string, _ int64, _ core.EnrichmentNodeType) (map[string]core.EnrichmentSnapshot, error) {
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
func (l *stubLedger) ListTasks(_ context.Context, _ core.RepoRef, _ int64, statuses []core.IngestTaskStatus) ([]core.IngestTask, error) {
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
func (l *stubLedger) GetTask(_ context.Context, _ core.RepoRef, targetID string, _ int64) (core.IngestTask, bool, error) {
	task, ok := l.tasks[targetID]
	return task, ok, nil
}

// LatestTask reports no prior tasks for unit tests.
func (l *stubLedger) LatestTask(_ context.Context, _ core.RepoRef, _ string, _ int64) (core.IngestTask, bool, error) {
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
	ref := core.RepoRef{RepoID: "example.com/mod", Branch: "main"}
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
			RepoRef:      ref,
			NodeDomain:   "code",
			TargetID:     "block",
			VersionStart: versionStart,
			RunID:        "run-1",
			Status:       core.IngestTaskStructuralDone,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
		{
			RepoRef:      ref,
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
		RepoRef:             ref,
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
	req := Request{RepoRef: core.RepoRef{RepoID: "example.com/mod", Branch: "main"}, RunID: "run-1"}
	updates := []core.EnrichmentUpdate{{
		RepoRef:      req.RepoRef,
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
	req := Request{RepoRef: core.RepoRef{RepoID: "example.com/mod", Branch: "main"}, RunID: "run-1"}
	updates := []core.EnrichmentUpdate{{
		RepoRef:      req.RepoRef,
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
	ref := core.RepoRef{RepoID: "example.com/mod", Branch: "main"}
	ledger := &stubLedger{}
	service := newUnitService(t, &stubStorage{}, ledger)

	req := CreateTasksRequest{
		RepoRef:      ref,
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
	ref := core.RepoRef{RepoID: "example.com/mod", Branch: "main"}
	storage := &stubStorage{
		snapshots: map[string]core.EnrichmentSnapshot{
			"block": {ID: "block", Summary: "previous"},
		},
	}
	ledger := &stubLedger{
		tasks: map[string]core.IngestTask{
			"block": {
				RepoRef:      ref,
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
	req := Request{RepoRef: ref, RunID: "run-1", VersionStart: 1}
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
	ref := core.RepoRef{RepoID: "example.com/mod", Branch: "main"}
	storage := &stubStorage{
		snapshots: map[string]core.EnrichmentSnapshot{
			"pkg": {ID: "pkg", Summary: "previous"},
		},
	}
	ledger := &stubLedger{
		tasks: map[string]core.IngestTask{
			"pkg": {
				RepoRef:      ref,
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
	req := Request{RepoRef: ref, RunID: "run-1", VersionStart: 1}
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
	ref := core.RepoRef{RepoID: "example.com/mod", Branch: "main"}
	ledger := &stubLedger{
		tasks: map[string]core.IngestTask{
			"block": {
				RepoRef:      ref,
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
