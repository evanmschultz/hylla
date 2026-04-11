// Package enrichment provides unit tests for the enrichment service.
package enrichment

import (
	"context"
	"fmt"
	"io"
	"strings"
	"sync"
	"testing"
	"time"

	applogger "github.com/evanmschultz/hylla/internal/adapters/observability/logger"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/resources/prompts"
)

// stubStorage implements storage dependencies for enrichment unit tests.
type stubStorage struct {
	mu sync.Mutex
	ports.StoragePort
	blockInputs             map[string]core.EnrichmentInput
	blockInputsBySnapshot   map[int64]map[string]core.EnrichmentInput
	packageInputs           map[string]core.EnrichmentInput
	packageInputsBySnapshot map[int64]map[string]core.EnrichmentInput
	projectInputs           map[string]core.EnrichmentInput
	projectInputsBySnapshot map[int64]map[string]core.EnrichmentInput
	artifactMetadata        core.ArtifactMetadata
	artifactMetadataOK      bool
	artifactMetadataErr     error
	previousSnapshot        int64
	updates                 []core.EnrichmentUpdate
	snapshots               map[string]core.EnrichmentSnapshot
	snapshotLookupSizes     []int
	writeErrors             []error
	writeCalls              int
	writeStarted            chan string
	blockWriteForIDs        map[string]chan struct{}
	failOnConcurrentWrite   bool
	concurrentWrites        int
	maxConcurrentWrites     int
}

// LoadBlockEnrichmentInputs returns block inputs for unit tests.
func (s *stubStorage) LoadBlockEnrichmentInputs(_ context.Context, _ core.ArtifactRef, _ []string, snapshot int64) (map[string]core.EnrichmentInput, error) {
	if inputs, ok := s.blockInputsBySnapshot[snapshot]; ok {
		return inputs, nil
	}
	return s.blockInputs, nil
}

// LoadPackageEnrichmentInputs returns package inputs for unit tests.
func (s *stubStorage) LoadPackageEnrichmentInputs(_ context.Context, _ core.ArtifactRef, _ []string, snapshot int64) (map[string]core.EnrichmentInput, error) {
	if inputs, ok := s.packageInputsBySnapshot[snapshot]; ok {
		return inputs, nil
	}
	return s.packageInputs, nil
}

// LoadProjectEnrichmentInputs returns project inputs for unit tests.
func (s *stubStorage) LoadProjectEnrichmentInputs(_ context.Context, _ core.ArtifactRef, _ []string, snapshot int64) (map[string]core.EnrichmentInput, error) {
	if inputs, ok := s.projectInputsBySnapshot[snapshot]; ok {
		return inputs, nil
	}
	return s.projectInputs, nil
}

// LoadArtifactMetadata returns configured artifact metadata for unit tests.
func (s *stubStorage) LoadArtifactMetadata(_ context.Context, _ core.ArtifactRef) (core.ArtifactMetadata, bool, error) {
	if s.artifactMetadataErr != nil {
		return core.ArtifactMetadata{}, false, s.artifactMetadataErr
	}
	return s.artifactMetadata, s.artifactMetadataOK, nil
}

// PreviousSnapshot returns the configured previous snapshot value.
func (s *stubStorage) PreviousSnapshot(_ context.Context, _ core.ArtifactRef, _ int64) (int64, error) {
	return s.previousSnapshot, nil
}

// WriteEnrichment records enrichment updates for assertions.
func (s *stubStorage) WriteEnrichment(_ context.Context, updates []core.EnrichmentUpdate) error {
	id := ""
	if len(updates) > 0 {
		id = updates[0].ID
	}
	s.mu.Lock()
	s.writeCalls++
	if s.failOnConcurrentWrite && s.concurrentWrites > 0 {
		s.mu.Unlock()
		return fmt.Errorf("concurrent write detected")
	}
	s.concurrentWrites++
	if s.concurrentWrites > s.maxConcurrentWrites {
		s.maxConcurrentWrites = s.concurrentWrites
	}
	var nextErr error
	if len(s.writeErrors) > 0 {
		nextErr = s.writeErrors[0]
		s.writeErrors = s.writeErrors[1:]
	}
	writeStarted := s.writeStarted
	gate := s.blockWriteForIDs[id]
	s.mu.Unlock()

	if writeStarted != nil {
		select {
		case writeStarted <- id:
		default:
		}
	}
	if gate != nil {
		<-gate
	}

	s.mu.Lock()
	defer s.mu.Unlock()
	s.concurrentWrites--
	if nextErr != nil {
		return nextErr
	}
	s.updates = append(s.updates, updates...)
	return nil
}

// UpsertLLMCallRecords is a no-op for enrichment service unit tests.
func (s *stubStorage) UpsertLLMCallRecords(context.Context, []core.LLMCallRecord) error {
	return nil
}

// LookupEnrichmentSnapshots returns configured snapshots for unit tests.
func (s *stubStorage) LookupEnrichmentSnapshots(_ context.Context, _ core.ArtifactRef, ids []string, _ int64, _ core.EnrichmentNodeType) (map[string]core.EnrichmentSnapshot, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.snapshotLookupSizes = append(s.snapshotLookupSizes, len(ids))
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
	mu                     sync.Mutex
	tasks                  map[string]core.IngestTask
	updates                []core.IngestTaskUpdate
	latest                 core.IngestTask
	latestOk               bool
	latestErr              error
	latestByID             map[string]core.IngestTask
	failOnConcurrentUpdate bool
	concurrentUpdates      int
	maxConcurrentUpdates   int
}

// CreateTasks stores tasks for unit tests.
func (l *stubLedger) CreateTasks(_ context.Context, tasks []core.IngestTask) error {
	l.mu.Lock()
	defer l.mu.Unlock()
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
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.failOnConcurrentUpdate && l.concurrentUpdates > 0 {
		return fmt.Errorf("concurrent task update detected")
	}
	l.concurrentUpdates++
	if l.concurrentUpdates > l.maxConcurrentUpdates {
		l.maxConcurrentUpdates = l.concurrentUpdates
	}
	defer func() {
		l.concurrentUpdates--
	}()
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
	l.mu.Lock()
	defer l.mu.Unlock()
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
	l.mu.Lock()
	defer l.mu.Unlock()
	task, ok := l.tasks[targetID]
	return task, ok, nil
}

// LatestTask reports the configured prior task for one target ID during copy-forward checks.
func (l *stubLedger) LatestTask(_ context.Context, _ core.ArtifactRef, targetID string, _ int64) (core.IngestTask, bool, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.latestByID != nil {
		if task, ok := l.latestByID[targetID]; ok {
			return task, true, l.latestErr
		}
	}
	return l.latest, l.latestOk, l.latestErr
}

// recordedLogEntry captures one structured log call for assertions.
type recordedLogEntry struct {
	level   string
	message string
	fields  map[string]any
}

// recordingLogger records structured log entries for unit tests.
type recordingLogger struct {
	mu      sync.Mutex
	level   ports.LogLevel
	entries []recordedLogEntry
}

// Debug records one debug-level log call.
func (l *recordingLogger) Debug(message string, keyvals ...any) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.entries = append(l.entries, newRecordedLogEntry("debug", message, keyvals...))
}

// Info records one info-level log call.
func (l *recordingLogger) Info(message string, keyvals ...any) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.entries = append(l.entries, newRecordedLogEntry("info", message, keyvals...))
}

// Warn records one warn-level log call.
func (l *recordingLogger) Warn(message string, keyvals ...any) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.entries = append(l.entries, newRecordedLogEntry("warn", message, keyvals...))
}

// Error records one error-level log call.
func (l *recordingLogger) Error(message string, keyvals ...any) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.entries = append(l.entries, newRecordedLogEntry("error", message, keyvals...))
}

// With returns the same logger for chained contexts in unit tests.
func (l *recordingLogger) With(_ ...any) ports.Logger { return l }

// SetLevel updates the current log level.
func (l *recordingLogger) SetLevel(level ports.LogLevel) { l.level = level }

// SetReportTimestamp is a no-op for compatibility with the logger interface.
func (l *recordingLogger) SetReportTimestamp(_ bool) {}

// SetReportCaller is a no-op for compatibility with the logger interface.
func (l *recordingLogger) SetReportCaller(_ bool) {}

// SetTimeFormat is a no-op for compatibility with the logger interface.
func (l *recordingLogger) SetTimeFormat(_ string) {}

// SetPrefix is a no-op for compatibility with the logger interface.
func (l *recordingLogger) SetPrefix(_ string) {}

// count returns how many log entries match one level/message pair.
func (l *recordingLogger) count(level string, message string) int {
	l.mu.Lock()
	defer l.mu.Unlock()
	count := 0
	for _, entry := range l.entries {
		if strings.EqualFold(strings.TrimSpace(entry.level), strings.TrimSpace(level)) && strings.TrimSpace(entry.message) == strings.TrimSpace(message) {
			count++
		}
	}
	return count
}

// find returns the first log entry that matches one level/message pair.
func (l *recordingLogger) find(level string, message string) (recordedLogEntry, bool) {
	l.mu.Lock()
	defer l.mu.Unlock()
	for _, entry := range l.entries {
		if strings.EqualFold(strings.TrimSpace(entry.level), strings.TrimSpace(level)) && strings.TrimSpace(entry.message) == strings.TrimSpace(message) {
			return entry, true
		}
	}
	return recordedLogEntry{}, false
}

// newRecordedLogEntry builds one structured log entry from alternating key/value pairs.
func newRecordedLogEntry(level string, message string, keyvals ...any) recordedLogEntry {
	fields := make(map[string]any, len(keyvals)/2)
	for i := 0; i+1 < len(keyvals); i += 2 {
		key, ok := keyvals[i].(string)
		if !ok {
			continue
		}
		fields[key] = keyvals[i+1]
	}
	return recordedLogEntry{
		level:   strings.TrimSpace(level),
		message: strings.TrimSpace(message),
		fields:  fields,
	}
}

// newUnitService constructs a service with in-memory stubs for unit tests.
func newUnitService(t *testing.T, storage *stubStorage, ledger *stubLedger) *Service {
	t.Helper()

	return newUnitServiceWithLogger(t, storage, ledger, applogger.New(io.Discard))
}

// newUnitServiceWithLogger constructs a service with an explicit test logger.
func newUnitServiceWithLogger(t *testing.T, storage *stubStorage, ledger *stubLedger, logger ports.Logger) *Service {
	t.Helper()

	templates, err := prompts.NewTemplateStore()
	if err != nil {
		t.Fatalf("templates: %v", err)
	}

	service, err := NewService(storage, ledger, &flakyEnricher{failCount: 0}, &flakyEnricher{failCount: 0}, templates, testStructuredModelAllowlist(), logger)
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

	if _, err := service.Run(context.Background(), req); err != nil {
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

// TestService_Run_BlockPromptUsesPersistedSelectedExternalContext verifies block prompts use selected external-doc context instead of raw dependency candidates.
func TestService_Run_BlockPromptUsesPersistedSelectedExternalContext(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(1)
	storage := &stubStorage{
		blockInputs: map[string]core.EnrichmentInput{
			"block": {
				ID:                      "block",
				NodeType:                core.EnrichmentNodeBlock,
				BlockKind:               core.BlockKindFunc,
				Content:                 "func Run() {}",
				Docstring:               "Run doc.",
				ExternalDocs:            map[string]string{"fmt/Println": "fmt docs", "testing/T.Helper": "testing docs", "github.com/acme/prod/Fn": "prod docs", "github.com/acme/testhelper/Helper": "test helper docs"},
				DepsStdlib:              []string{"fmt", "testing"},
				DepsThirdParty:          []string{"github.com/acme/prod", "github.com/acme/testhelper"},
				DepsThirdPartyVersions:  map[string]string{"github.com/acme/prod": "v1.2.3", "github.com/acme/testhelper": "v9.9.9"},
				SummaryDepStdlibIDs:     []string{"fmt"},
				SummaryDepThirdPartyIDs: []string{"github.com/acme/prod"},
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
	logger := &recordingLogger{}
	enricher := &recordingEnricher{}
	service := newUnitServiceWithLogger(t, storage, ledger, logger)
	service.summarizer = enricher
	service.embedder = enricher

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
		EmbeddingModel:      "text-embedding-3-small",
		EmbeddingDimensions: 3,
		Timeout:             5 * time.Second,
	}

	if _, err := service.Run(context.Background(), req); err != nil {
		t.Fatalf("run enrichment: %v", err)
	}
	if len(enricher.summaryRequests) != 1 {
		t.Fatalf("expected one summary request, got %d", len(enricher.summaryRequests))
	}
	prompt := enricher.summaryRequests[0].Prompt
	if !strings.Contains(prompt, "fmt docs") || !strings.Contains(prompt, "prod docs") {
		t.Fatalf("expected selected external docs in prompt, got %q", prompt)
	}
	if strings.Contains(prompt, "testing docs") || strings.Contains(prompt, "test helper docs") {
		t.Fatalf("expected filtered external docs to stay out of prompt, got %q", prompt)
	}
	entry, ok := logger.find("debug", "enrichment block prompt context prepared")
	if !ok {
		t.Fatalf("expected prompt context log, got %#v", logger.entries)
	}
	if got := entry.fields["candidate_external_doc_stdlib_ids"]; got != 2 {
		t.Fatalf("candidate_external_doc_stdlib_ids = %#v, want 2", got)
	}
	if got := entry.fields["selected_external_doc_stdlib_ids"]; got != 1 {
		t.Fatalf("selected_external_doc_stdlib_ids = %#v, want 1", got)
	}
	if got := entry.fields["candidate_external_doc_third_party_ids"]; got != 2 {
		t.Fatalf("candidate_external_doc_third_party_ids = %#v, want 2", got)
	}
	if got := entry.fields["selected_external_doc_third_party_ids"]; got != 1 {
		t.Fatalf("selected_external_doc_third_party_ids = %#v, want 1", got)
	}
}

// TestService_Run_BlockSelectedExternalContextChangeBreaksCopyForwardReuse verifies policy-only selected external context changes invalidate reuse.
func TestService_Run_BlockSelectedExternalContextChangeBreaksCopyForwardReuse(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(2)
	oldInput := core.EnrichmentInput{
		ID:                      "block",
		NodeType:                core.EnrichmentNodeBlock,
		BlockKind:               core.BlockKindFunc,
		Content:                 "func Run() {}",
		Docstring:               "Run doc.",
		ExternalDocs:            map[string]string{"github.com/acme/prod/Fn": "prod docs", "github.com/acme/testhelper/Helper": "test helper docs"},
		DepsThirdParty:          []string{"github.com/acme/prod", "github.com/acme/testhelper"},
		DepsThirdPartyVersions:  map[string]string{"github.com/acme/prod": "v1.2.3", "github.com/acme/testhelper": "v9.9.9"},
		SummaryDepThirdPartyIDs: []string{"github.com/acme/prod", "github.com/acme/testhelper"},
	}
	oldExternalDocs := buildPromptExternalDocs(oldInput.ExternalDocs, dependencySetsFromIDs(nil, oldInput.SummaryDepThirdPartyIDs), true, true)
	oldDigest, err := InputDigest(core.EnrichmentNodeBlock, core.BlockKindFunc, string(core.BlockKindFunc), oldInput.Content, oldInput.Docstring, nil, oldExternalDocs, blockVersionContext([]core.EnrichmentInput{oldInput}))
	if err != nil {
		t.Fatalf("old digest: %v", err)
	}

	currentInput := oldInput
	currentInput.SummaryDepThirdPartyIDs = []string{"github.com/acme/prod"}
	storage := &stubStorage{
		blockInputs: map[string]core.EnrichmentInput{
			"block": currentInput,
		},
		previousSnapshot: 1,
		snapshots: map[string]core.EnrichmentSnapshot{
			"block": {
				ID:               "block",
				Summary:          "stale summary",
				SummaryEmbedding: []float32{1, 2},
			},
		},
	}
	ledger := &stubLedger{
		latestByID: map[string]core.IngestTask{
			"block": {
				ArtifactRef:  ref,
				TargetID:     "block",
				VersionStart: 1,
				InputDigest:  oldDigest,
			},
		},
	}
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
	enricher := &recordingEnricher{}
	service := newUnitServiceWithLogger(t, storage, ledger, &recordingLogger{})
	service.summarizer = enricher
	service.embedder = enricher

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
		EmbeddingModel:      "text-embedding-3-small",
		EmbeddingDimensions: 3,
		Timeout:             5 * time.Second,
	}

	if _, err := service.Run(context.Background(), req); err != nil {
		t.Fatalf("run enrichment: %v", err)
	}
	if len(enricher.summaryRequests) != 1 {
		t.Fatalf("expected one fresh summary request after selected external context changed, got %d", len(enricher.summaryRequests))
	}
	if len(storage.updates) == 0 {
		t.Fatalf("expected enrichment updates to be written")
	}
	if got := storage.updates[0].Summary; got != "summary" {
		t.Fatalf("expected fresh summary write, got %q", got)
	}
}

// TestService_Run_UsesChildSummariesAndRepoDocsInPrompts verifies package/project summaries receive the intended higher-level context.
func TestService_Run_UsesChildSummariesAndRepoDocsInPrompts(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(1)
	storage := &stubStorage{
		blockInputs: map[string]core.EnrichmentInput{
			"example.com/mod/pkg/Child": {
				ID:                      "example.com/mod/pkg/Child",
				NodeType:                core.EnrichmentNodeBlock,
				BlockKind:               core.BlockKindFunc,
				Content:                 "func Child() {}",
				Docstring:               "Child doc.",
				GoVersion:               "go1.26.0",
				SummaryDepThirdPartyIDs: []string{"github.com/acme/widget"},
				DepsThirdPartyVersions:  map[string]string{"github.com/acme/widget": "v1.2.3"},
			},
			"example.com/mod/dep/Helper": {
				ID:                      "example.com/mod/dep/Helper",
				NodeType:                core.EnrichmentNodeBlock,
				BlockKind:               core.BlockKindFunc,
				Content:                 "func Helper() {}",
				Docstring:               "Helper doc.",
				GoVersion:               "go1.26.0",
				SummaryDepThirdPartyIDs: []string{"github.com/acme/widget"},
				DepsThirdPartyVersions:  map[string]string{"github.com/acme/widget": "v1.2.3"},
			},
		},
		packageInputs: map[string]core.EnrichmentInput{
			"example.com/mod/pkg": {
				ID:                     "example.com/mod/pkg",
				NodeType:               core.EnrichmentNodePackage,
				Docstring:              "Package pkg doc.",
				GoVersion:              "go1.26.0",
				ChildIDs:               []string{"example.com/mod/pkg/Child"},
				SummaryContextIDs:      []string{"example.com/mod/pkg/Child"},
				SummaryChildContextIDs: []string{"example.com/mod/pkg/Child"},
				DepsPackage:            []string{"example.com/mod/dep"},
				DepsPackageVersions:    map[string]string{"example.com/mod/dep": "v0.9.0"},
			},
			"example.com/mod/dep": {
				ID:                     "example.com/mod/dep",
				NodeType:               core.EnrichmentNodePackage,
				Docstring:              "Package dep doc.",
				GoVersion:              "go1.26.0",
				ChildIDs:               []string{"example.com/mod/dep/Helper"},
				SummaryContextIDs:      []string{"example.com/mod/dep/Helper"},
				SummaryChildContextIDs: []string{"example.com/mod/dep/Helper"},
				DepsPackageVersions:    map[string]string{"example.com/mod/dep": "v0.9.0"},
			},
			"example.com/ext/pkg": {
				ID:                  "example.com/ext/pkg",
				NodeType:            core.EnrichmentNodePackage,
				Docstring:           "External package doc.",
				GoVersion:           "go1.26.0",
				DepsPackageVersions: map[string]string{"example.com/ext/pkg": "v1.1.0"},
			},
		},
		projectInputs: map[string]core.EnrichmentInput{
			"project:example.com/mod": {
				ID:                     "project:example.com/mod",
				NodeType:               core.EnrichmentNodeProject,
				GoVersion:              "go1.26.0",
				ChildIDs:               []string{"example.com/mod/pkg", "example.com/mod/dep"},
				SummaryContextIDs:      []string{"example.com/mod/dep", "example.com/mod/pkg"},
				SummaryChildContextIDs: []string{"example.com/mod/pkg", "example.com/mod/dep"},
				DepsPackage:            []string{"example.com/ext/pkg"},
				DepsPackageVersions:    map[string]string{"example.com/ext/pkg": "v1.1.0", "example.com/mod/pkg": "v0.9.0", "example.com/mod/dep": "v0.9.0"},
			},
		},
		snapshots: map[string]core.EnrichmentSnapshot{
			"example.com/ext/pkg": {Summary: "summary"},
		},
		artifactMetadata: core.ArtifactMetadata{
			ArtifactRef:          ref,
			CurrentSnapshot:      versionStart,
			LatestTag:            "v1.2.3",
			LatestRelease:        "v1.2.3",
			ModuleVersion:        "v1.2.3",
			GitDescribe:          "v1.2.3-0-gdeadbeef",
			LastProcessedCommit:  "deadbeef",
			ReadmeMarkdown:       "# Example\n\nExample project overview.",
			TopLevelMarkdownDocs: `{"ARCHITECTURE.md":"Architecture summary."}`,
		},
		artifactMetadataOK: true,
	}

	ledger := &stubLedger{}
	now := time.Now().UTC()
	if err := ledger.CreateTasks(context.Background(), []core.IngestTask{
		{ArtifactRef: ref, NodeDomain: "code", TargetID: "example.com/mod/pkg/Child", VersionStart: versionStart, RunID: "run-1", Status: core.IngestTaskStructuralDone, CreatedAt: now, UpdatedAt: now},
		{ArtifactRef: ref, NodeDomain: "code", TargetID: "example.com/mod/dep/Helper", VersionStart: versionStart, RunID: "run-1", Status: core.IngestTaskStructuralDone, CreatedAt: now, UpdatedAt: now},
		{ArtifactRef: ref, NodeDomain: "code", TargetID: "example.com/mod/pkg", VersionStart: versionStart, RunID: "run-1", Status: core.IngestTaskStructuralDone, CreatedAt: now, UpdatedAt: now},
		{ArtifactRef: ref, NodeDomain: "code", TargetID: "example.com/mod/dep", VersionStart: versionStart, RunID: "run-1", Status: core.IngestTaskStructuralDone, CreatedAt: now, UpdatedAt: now},
		{ArtifactRef: ref, NodeDomain: "code", TargetID: "example.com/ext/pkg", VersionStart: versionStart, RunID: "run-1", Status: core.IngestTaskStructuralDone, CreatedAt: now, UpdatedAt: now},
		{ArtifactRef: ref, NodeDomain: "code", TargetID: "project:example.com/mod", VersionStart: versionStart, RunID: "run-1", Status: core.IngestTaskStructuralDone, CreatedAt: now, UpdatedAt: now},
	}); err != nil {
		t.Fatalf("create tasks: %v", err)
	}

	templates, err := prompts.NewTemplateStore()
	if err != nil {
		t.Fatalf("templates: %v", err)
	}
	enricher := &recordingEnricher{}
	service, err := NewService(storage, ledger, enricher, enricher, templates, testStructuredModelAllowlist(), applogger.New(io.Discard))
	if err != nil {
		t.Fatalf("new service: %v", err)
	}
	service.tokens = stubTokenCounter{}

	req := Request{
		ArtifactRef:         ref,
		RunID:               "run-1",
		VersionStart:        versionStart,
		SummaryProvider:     "openai",
		SummaryInterface:    "unit",
		SummaryVersion:      "v1",
		SummaryModel:        "gpt-4o-mini-2024-07-18",
		SummaryMaxTokens:    64,
		SummaryTemperature:  0.0,
		EmbeddingModel:      "test-embed",
		EmbeddingDimensions: 3,
		Timeout:             5 * time.Second,
	}

	if _, err := service.Run(context.Background(), req); err != nil {
		t.Fatalf("run enrichment: %v", err)
	}

	var packagePrompt string
	var projectPrompt string
	var blockPrompt string
	for _, summaryReq := range enricher.summaryRequests {
		if strings.Contains(summaryReq.Prompt, "You are summarizing a Go func.\nID: example.com/mod/pkg/Child\n") {
			blockPrompt = summaryReq.Prompt
		}
		if strings.Contains(summaryReq.Prompt, "You are summarizing a package.\nID: example.com/mod/pkg\n") {
			packagePrompt = summaryReq.Prompt
		}
		if strings.Contains(summaryReq.Prompt, "You are summarizing a project.\nID: project:example.com/mod\n") {
			projectPrompt = summaryReq.Prompt
		}
	}
	if !containsAll(packagePrompt, []string{
		"Focus:",
		"Version context:",
		"go_version: go1.26.0",
		"Child summaries:",
		"- example.com/mod/pkg/Child: summary",
	}) {
		t.Fatalf("package prompt missing child context:\n%s", packagePrompt)
	}
	for _, part := range []string{
		"Direct package dependency summaries:",
		"- example.com/mod/dep: summary",
		"package:example.com/mod/dep: v0.9.0",
	} {
		if strings.Contains(packagePrompt, part) {
			t.Fatalf("package prompt should omit dependency summary/version context %q:\n%s", part, packagePrompt)
		}
	}
	if !containsAll(projectPrompt, []string{
		"Focus:",
		"Version context:",
		"go_version: go1.26.0",
		"Repo metadata:",
		"artifact_ref: example.com/mod@main",
		"latest_tag: v1.2.3",
		"Repo docs:",
		"README.md:",
		"Example project overview.",
		"ARCHITECTURE.md:",
		"Architecture summary.",
		"Child package summaries:",
		"- example.com/mod/pkg: summary",
	}) {
		t.Fatalf("project prompt missing repo/doc context:\n%s", projectPrompt)
	}
	for _, part := range []string{
		"Direct package dependency summaries:",
		"- example.com/ext/pkg: summary",
		"package:example.com/ext/pkg: v1.1.0",
	} {
		if strings.Contains(projectPrompt, part) {
			t.Fatalf("project prompt should omit dependency summary/version context %q:\n%s", part, projectPrompt)
		}
	}
	if !containsAll(blockPrompt, []string{
		"Focus:",
		"Source:",
		"Docstring (supporting context only):",
		"Version context:",
		"go_version: go1.26.0",
		"third_party:github.com/acme/widget: v1.2.3",
	}) {
		t.Fatalf("block prompt missing version/docstring context:\n%s", blockPrompt)
	}
}

// TestService_ReportProgress_LogsDebugWithoutReporter verifies progress logs stay debug-level when no explicit reporter is attached.
func TestService_ReportProgress_LogsDebugWithoutReporter(t *testing.T) {
	t.Parallel()

	logger := &recordingLogger{}
	service := newUnitServiceWithLogger(t, &stubStorage{}, &stubLedger{}, logger)

	service.reportProgress(Request{}, core.ProgressUpdate{
		Phase:     core.ProgressPhaseEmbeddings,
		Completed: 2,
		Total:     5,
		Message:   "embeddings 2/5",
	})

	if logger.count("info", "enrichment progress") != 0 {
		t.Fatalf("expected no info-level progress logs, got %#v", logger.entries)
	}
	if logger.count("debug", "enrichment progress") != 1 {
		t.Fatalf("expected one debug-level progress log, got %#v", logger.entries)
	}
}

// TestService_ReportProgress_ThrottlesLargeRuns verifies debug progress logs stay coarse for large runs.
func TestService_ReportProgress_ThrottlesLargeRuns(t *testing.T) {
	t.Parallel()

	logger := &recordingLogger{}
	service := newUnitServiceWithLogger(t, &stubStorage{}, &stubLedger{}, logger)

	for completed := 0; completed <= 60; completed++ {
		service.reportProgress(Request{}, core.ProgressUpdate{
			Phase:     core.ProgressPhaseEmbeddings,
			Completed: completed,
			Total:     60,
			Message:   fmt.Sprintf("embeddings %d/60", completed),
		})
	}

	if logger.count("debug", "enrichment progress") != 7 {
		t.Fatalf("debug progress count = %d, want 7", logger.count("debug", "enrichment progress"))
	}
}

// TestService_Run_LogsOutcomeSummary verifies full enrichment logs concise run counts and keeps progress out of info.
func TestService_Run_LogsOutcomeSummary(t *testing.T) {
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
		Status:       core.IngestTaskStructuralDone,
		CreatedAt:    now,
		UpdatedAt:    now,
	}}); err != nil {
		t.Fatalf("create tasks: %v", err)
	}
	logger := &recordingLogger{}
	service := newUnitServiceWithLogger(t, storage, ledger, logger)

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
		EmbeddingModel:      "text-embedding-3-small",
		EmbeddingDimensions: 3,
		Timeout:             5 * time.Second,
	}

	if _, err := service.Run(context.Background(), req); err != nil {
		t.Fatalf("run enrichment: %v", err)
	}
	if logger.count("info", "enrichment progress") != 0 {
		t.Fatalf("expected no info-level progress logs, got %#v", logger.entries)
	}
	nodeEntry, ok := logger.find("info", "enrichment node completed")
	if !ok {
		t.Fatalf("expected summary node completion log, got %#v", logger.entries)
	}
	if got := nodeEntry.fields["source"]; got != enrichmentSummarySource {
		t.Fatalf("source = %#v, want %q", got, enrichmentSummarySource)
	}
	if got := nodeEntry.fields["completed"]; got != 1 {
		t.Fatalf("completed = %#v, want 1", got)
	}
	if got := nodeEntry.fields["total"]; got != 1 {
		t.Fatalf("total = %#v, want 1", got)
	}
	entry, ok := logger.find("info", "enrichment run completed")
	if !ok {
		t.Fatalf("expected run-completed info log, got %#v", logger.entries)
	}
	if got := entry.fields["summarized"]; got != 1 {
		t.Fatalf("summarized = %#v, want 1", got)
	}
	if got := entry.fields["enrichment_reused"]; got != 0 {
		t.Fatalf("enrichment_reused = %#v, want 0", got)
	}
	if got := entry.fields["degraded"]; got != 0 {
		t.Fatalf("degraded = %#v, want 0", got)
	}
	if got := entry.fields["summary_calls"]; got != 1 {
		t.Fatalf("summary_calls = %#v, want 1", got)
	}
	if got := entry.fields["embedding_calls"]; got != 1 {
		t.Fatalf("embedding_calls = %#v, want 1", got)
	}
	if got := entry.fields["summary_failures"]; got != 0 {
		t.Fatalf("summary_failures = %#v, want 0", got)
	}
	if got := entry.fields["embedding_failures"]; got != 0 {
		t.Fatalf("embedding_failures = %#v, want 0", got)
	}
	if got := entry.fields["invalid_summary_payloads"]; got != 0 {
		t.Fatalf("invalid_summary_payloads = %#v, want 0", got)
	}
	if got := entry.fields["summary_provider_type"]; got != "openai" {
		t.Fatalf("summary_provider_type = %#v, want %q", got, "openai")
	}
	if got := entry.fields["embedding_provider_type"]; got != "openai" {
		t.Fatalf("embedding_provider_type = %#v, want %q", got, "openai")
	}
	if got := entry.fields["summary_model_reported"]; got != "gpt-4o-mini-2024-07-18" {
		t.Fatalf("summary_model_reported = %#v", got)
	}
	if got := entry.fields["embedding_model_reported"]; got != "text-embedding-3-small" {
		t.Fatalf("embedding_model_reported = %#v", got)
	}
}

// TestService_Run_PackageUsesPersistedSelectedContext verifies package prompts use persisted selected child context instead of the raw candidate set.
func TestService_Run_PackageUsesPersistedSelectedContext(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(2)
	input := core.EnrichmentInput{
		ID:                     "example.com/mod/pkg",
		NodeType:               core.EnrichmentNodePackage,
		Docstring:              "Package docs.",
		GoVersion:              "1.26.1",
		ChildIDs:               []string{"example.com/mod/pkg/Public", "example.com/mod/pkg/privateHelper", "example.com/mod/pkg/TestOnly"},
		DepsPackage:            []string{"example.com/dep/pkg", "example.com/mod/internal/support"},
		SummaryContextIDs:      []string{"example.com/mod/pkg/Public"},
		SummaryChildContextIDs: []string{"example.com/mod/pkg/Public"},
	}
	oldContext := map[string]string{
		"example.com/mod/pkg/TestOnly":      "test child summary",
		"example.com/mod/pkg/privateHelper": "private child summary",
	}
	oldDigest, err := InputDigest(core.EnrichmentNodePackage, "", string(core.EnrichmentNodePackage), "", input.Docstring, oldContext, nil, containerVersionContext(input))
	if err != nil {
		t.Fatalf("old digest: %v", err)
	}
	storage := &stubStorage{
		packageInputs: map[string]core.EnrichmentInput{
			input.ID: input,
		},
		previousSnapshot: 1,
		snapshots: map[string]core.EnrichmentSnapshot{
			"example.com/mod/pkg/Public": {ID: "example.com/mod/pkg/Public", Summary: "public child summary"},
		},
	}
	ledger := &stubLedger{
		latestByID: map[string]core.IngestTask{
			input.ID: {
				ArtifactRef:  ref,
				TargetID:     input.ID,
				VersionStart: 1,
				Status:       core.IngestTaskEnriched,
				InputDigest:  oldDigest,
			},
		},
	}
	now := time.Now().UTC()
	if err := ledger.CreateTasks(context.Background(), []core.IngestTask{{
		ArtifactRef:  ref,
		NodeDomain:   "code",
		TargetID:     input.ID,
		VersionStart: versionStart,
		RunID:        "run-1",
		Status:       core.IngestTaskStructuralDone,
		CreatedAt:    now,
		UpdatedAt:    now,
	}}); err != nil {
		t.Fatalf("create tasks: %v", err)
	}
	recorder := &recordingEnricher{}
	logger := &recordingLogger{}
	service := newUnitServiceWithLogger(t, storage, ledger, logger)
	service.summarizer = recorder
	service.embedder = recorder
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
		EmbeddingModel:      "text-embedding-3-small",
		EmbeddingDimensions: 3,
		Timeout:             5 * time.Second,
	}

	if _, err := service.Run(context.Background(), req); err != nil {
		t.Fatalf("run enrichment: %v", err)
	}
	if len(recorder.summaryRequests) != 1 {
		t.Fatalf("summary requests = %d, want 1 fresh summary after digest mismatch", len(recorder.summaryRequests))
	}
	prompt := recorder.summaryRequests[0].Prompt
	if !strings.Contains(prompt, "public child summary") {
		t.Fatalf("prompt missing selected child summary: %q", prompt)
	}
	if strings.Contains(prompt, "private child summary") || strings.Contains(prompt, "test child summary") {
		t.Fatalf("prompt included filtered package context: %q", prompt)
	}
	if strings.Contains(prompt, "package:example.com/dep/pkg:") {
		t.Fatalf("prompt included dependency package version context: %q", prompt)
	}
	if len(storage.snapshotLookupSizes) != 1 || storage.snapshotLookupSizes[0] != 1 {
		t.Fatalf("snapshot lookup sizes = %v, want [1] for selected child context only", storage.snapshotLookupSizes)
	}
	entry, ok := logger.find("debug", "enrichment summary context selected")
	if !ok {
		t.Fatalf("expected selected-context debug log, got %#v", logger.entries)
	}
	if got := entry.fields["candidate_child_context_ids"]; got != 3 {
		t.Fatalf("candidate_child_context_ids = %#v, want 3", got)
	}
	if got := entry.fields["candidate_dependency_context_ids"]; got != 2 {
		t.Fatalf("candidate_dependency_context_ids = %#v, want 2", got)
	}
	if got := entry.fields["selected_child_context_ids"]; got != 1 {
		t.Fatalf("selected_child_context_ids = %#v, want 1", got)
	}
	if got := entry.fields["selected_dependency_context_ids"]; got != 0 {
		t.Fatalf("selected_dependency_context_ids = %#v, want 0", got)
	}
	if got := entry.fields["selected_summary_context_ids"]; got != 1 {
		t.Fatalf("selected_summary_context_ids = %#v, want 1", got)
	}
	if len(storage.updates) != 1 {
		t.Fatalf("updates = %d, want 1", len(storage.updates))
	}
	if got := storage.updates[0].SummaryContextIDs; len(got) != 1 || got[0] != "example.com/mod/pkg/Public" {
		t.Fatalf("written summary_context_ids = %v, want selected child context", got)
	}
}

// TestService_Run_BlockUsesPersistedSelectedExternalDocs verifies block prompts use persisted selected stdlib and third-party context instead of raw dependency unions.
func TestService_Run_BlockUsesPersistedSelectedExternalDocs(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(1)
	storage := &stubStorage{
		blockInputs: map[string]core.EnrichmentInput{
			"example.com/mod/pkg/Run": {
				ID:                      "example.com/mod/pkg/Run",
				NodeType:                core.EnrichmentNodeBlock,
				BlockKind:               core.BlockKindFunc,
				Content:                 "func Run() { fmt.Println(\"ok\") }",
				Docstring:               "Run executes the command.",
				GoVersion:               "1.26.1",
				ExternalDocs:            map[string]string{"fmt": "fmt docs", "testing": "testing docs", "github.com/acme/lib": "third-party docs", "github.com/acme/testkit": "testkit docs"},
				DepsStdlib:              []string{"fmt", "testing"},
				DepsThirdParty:          []string{"github.com/acme/lib", "github.com/acme/testkit"},
				SummaryDepStdlibIDs:     []string{"fmt"},
				SummaryDepThirdPartyIDs: []string{"github.com/acme/lib"},
			},
		},
	}
	ledger := &stubLedger{}
	now := time.Now().UTC()
	if err := ledger.CreateTasks(context.Background(), []core.IngestTask{{
		ArtifactRef:  ref,
		NodeDomain:   "code",
		TargetID:     "example.com/mod/pkg/Run",
		VersionStart: versionStart,
		RunID:        "run-1",
		Status:       core.IngestTaskStructuralDone,
		CreatedAt:    now,
		UpdatedAt:    now,
	}}); err != nil {
		t.Fatalf("create tasks: %v", err)
	}
	recorder := &recordingEnricher{}
	logger := &recordingLogger{}
	service := newUnitServiceWithLogger(t, storage, ledger, logger)
	service.summarizer = recorder
	service.embedder = recorder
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
		EmbeddingModel:      "text-embedding-3-small",
		EmbeddingDimensions: 3,
		Timeout:             5 * time.Second,
	}

	if _, err := service.Run(context.Background(), req); err != nil {
		t.Fatalf("run enrichment: %v", err)
	}
	if len(recorder.summaryRequests) != 1 {
		t.Fatalf("summary requests = %d, want 1", len(recorder.summaryRequests))
	}
	prompt := recorder.summaryRequests[0].Prompt
	if !strings.Contains(prompt, "fmt docs") || !strings.Contains(prompt, "third-party docs") {
		t.Fatalf("prompt missing selected external docs: %q", prompt)
	}
	if strings.Contains(prompt, "testing docs") || strings.Contains(prompt, "testkit docs") {
		t.Fatalf("prompt included filtered external docs: %q", prompt)
	}
	selectionEntry, ok := logger.find("debug", "enrichment summary context selected")
	if !ok {
		t.Fatalf("expected selected-context debug log, got %#v", logger.entries)
	}
	if got := selectionEntry.fields["candidate_external_doc_stdlib_ids"]; got != 2 {
		t.Fatalf("candidate_external_doc_stdlib_ids = %#v, want 2", got)
	}
	if got := selectionEntry.fields["candidate_external_doc_third_party_ids"]; got != 2 {
		t.Fatalf("candidate_external_doc_third_party_ids = %#v, want 2", got)
	}
	if got := selectionEntry.fields["selected_external_doc_stdlib_ids"]; got != 1 {
		t.Fatalf("selected_external_doc_stdlib_ids = %#v, want 1", got)
	}
	if got := selectionEntry.fields["selected_external_doc_third_party_ids"]; got != 1 {
		t.Fatalf("selected_external_doc_third_party_ids = %#v, want 1", got)
	}
	promptEntry, ok := logger.find("debug", "enrichment block prompt context prepared")
	if !ok {
		t.Fatalf("expected block prompt context log, got %#v", logger.entries)
	}
	if got := promptEntry.fields["loaded_external_doc_stdlib_ids"]; got != 1 {
		t.Fatalf("loaded_external_doc_stdlib_ids = %#v, want 1", got)
	}
	if got := promptEntry.fields["loaded_external_doc_third_party_ids"]; got != 1 {
		t.Fatalf("loaded_external_doc_third_party_ids = %#v, want 1", got)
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
	logger := &recordingLogger{}
	service := newUnitServiceWithLogger(t, storage, ledger, logger)

	item := &workItem{
		BlockIDs: []string{"block"},
		Inputs: []core.EnrichmentInput{
			{ID: "block"},
		},
	}
	req := Request{ArtifactRef: ref, RunID: "run-1", VersionStart: 1}
	taskState := &runTaskState{tasks: ledger.tasks}
	result, err := service.copyForwardBlocks(context.Background(), req, item, taskState, "digest", nil, completionProgress{Completed: 1, Total: 1}, 1, time.Now().UTC())
	if err != nil {
		t.Fatalf("copy forward blocks: %v", err)
	}
	if err := service.persistWorkResult(context.Background(), req, result, taskState); err != nil {
		t.Fatalf("persist copy forward blocks: %v", err)
	}
	if result.source != enrichmentReusedSource {
		t.Fatalf("reused source = %q, want %q", result.source, enrichmentReusedSource)
	}
	if result.summaries["block"] != "previous" {
		t.Fatalf("expected previous summary")
	}
	if ledger.tasks["block"].Status != core.IngestTaskEnriched {
		t.Fatalf("expected enriched task status")
	}
	if logger.count("info", "enrichment node completed") != 0 {
		t.Fatalf("expected reused node logs to stay out of info, got %#v", logger.entries)
	}
	if logger.count("debug", "enrichment node completed") != 1 {
		t.Fatalf("expected one debug reused node log, got %#v", logger.entries)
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
	logger := &recordingLogger{}
	service := newUnitServiceWithLogger(t, storage, ledger, logger)

	item := &workItem{
		NodeType: core.EnrichmentNodePackage,
		Inputs: []core.EnrichmentInput{
			{ID: "pkg"},
		},
	}
	req := Request{ArtifactRef: ref, RunID: "run-1", VersionStart: 1}
	taskState := &runTaskState{tasks: ledger.tasks}
	result, err := service.copyForwardContainer(context.Background(), req, item, "pkg", taskState, "digest", nil, completionProgress{Completed: 1, Total: 1}, 1, time.Now().UTC())
	if err != nil {
		t.Fatalf("copy forward container: %v", err)
	}
	if err := service.persistWorkResult(context.Background(), req, result, taskState); err != nil {
		t.Fatalf("persist copy forward container: %v", err)
	}
	if result.source != enrichmentReusedSource {
		t.Fatalf("reused source = %q, want %q", result.source, enrichmentReusedSource)
	}
	if result.summaries["pkg"] != "previous" {
		t.Fatalf("expected previous summary")
	}
	if ledger.tasks["pkg"].Status != core.IngestTaskEnriched {
		t.Fatalf("expected enriched task status")
	}
	if logger.count("info", "enrichment node completed") != 0 {
		t.Fatalf("expected copy-forward node logs to stay out of info, got %#v", logger.entries)
	}
	if logger.count("debug", "enrichment node completed") != 1 {
		t.Fatalf("expected one debug copy-forward node log, got %#v", logger.entries)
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
	taskState := &runTaskState{tasks: ledger.tasks}

	if err := service.markTaskFailed(context.Background(), "block", taskState, 2, context.DeadlineExceeded); err != nil {
		t.Fatalf("mark task failed: %v", err)
	}
	if ledger.tasks["block"].Error == "" {
		t.Fatalf("expected error to be recorded")
	}
	if err := service.markGroupFailed(context.Background(), []string{"block"}, taskState, context.DeadlineExceeded); err != nil {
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

// recordingEnricher captures summary and embedding requests for prompt/context assertions.
type recordingEnricher struct {
	mu              sync.Mutex
	summaryRequests []core.SummaryRequest
	requests        []core.EmbeddingRequest
}

// Summarize returns a stable structured payload for embedding tests.
func (r *recordingEnricher) Summarize(_ context.Context, req core.SummaryRequest) (core.SummaryResult, error) {
	r.mu.Lock()
	r.summaryRequests = append(r.summaryRequests, req)
	r.mu.Unlock()
	return core.SummaryResult{
		Text:  `{"summary":"summary","docstring_accuracy":"not_applicable","docstring_completeness":"not_applicable","important_comments":[]}`,
		Model: req.Model,
		Telemetry: core.LLMResponseTelemetry{
			ProviderType:   "openai",
			ProviderRef:    "openai/default",
			ModelRequested: req.Model,
			ModelReported:  req.Model,
			Operation:      "completion",
			Usage: core.UsageTotals{
				InputTokens:  48,
				OutputTokens: 12,
				TotalTokens:  60,
			},
		},
	}, nil
}

// Embed records requests and returns deterministic vectors for assertions.
func (r *recordingEnricher) Embed(_ context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error) {
	r.mu.Lock()
	r.requests = append(r.requests, req)
	r.mu.Unlock()
	vectors := make([][]float32, 0, len(req.Inputs))
	for _, input := range req.Inputs {
		vectors = append(vectors, []float32{float32(len(input)), 1})
	}
	return core.EmbeddingResult{
		Vectors: vectors,
		Model:   req.Model,
		Telemetry: core.LLMResponseTelemetry{
			ProviderType:   "openai",
			ProviderRef:    "openai/default",
			ModelRequested: req.Model,
			ModelReported:  req.Model,
			Operation:      "embedding",
			Usage: core.UsageTotals{
				InputTokens:         int64(len(req.Inputs) * 24),
				TotalTokens:         int64(len(req.Inputs) * 24),
				EstimatedInputCount: int64(len(req.Inputs)),
			},
		},
	}, nil
}

// schedulerProbeEnricher records summary start events and can block selected prompts until released.
type schedulerProbeEnricher struct {
	started chan string
	release map[string]chan struct{}
}

// Summarize emits one start event keyed by prompt content and optionally blocks until release.
func (s *schedulerProbeEnricher) Summarize(_ context.Context, req core.SummaryRequest) (core.SummaryResult, error) {
	target := ""
	for _, candidate := range []string{"SlowLeaf", "FastLeaf", "ParentFast", "ParentSlow"} {
		if strings.Contains(req.Prompt, candidate) {
			target = candidate
			break
		}
	}
	if strings.TrimSpace(target) != "" {
		select {
		case s.started <- target:
		default:
		}
		if gate := s.release[target]; gate != nil {
			<-gate
		}
	}
	return core.SummaryResult{
		Text:  fmt.Sprintf(`{"summary":"%s summary","docstring_accuracy":"not_applicable","docstring_completeness":"not_applicable","important_comments":[]}`, strings.ToLower(target)),
		Model: req.Model,
		Telemetry: core.LLMResponseTelemetry{
			ProviderType:   "openai",
			ProviderRef:    "openai/default",
			ModelRequested: req.Model,
			ModelReported:  req.Model,
			Operation:      "completion",
			Usage:          core.UsageTotals{InputTokens: 32, OutputTokens: 8, TotalTokens: 40},
		},
	}, nil
}

// Embed returns deterministic vectors for scheduler concurrency tests.
func (s *schedulerProbeEnricher) Embed(_ context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error) {
	vectors := make([][]float32, 0, len(req.Inputs))
	for _, input := range req.Inputs {
		vectors = append(vectors, []float32{float32(len(input)), 1})
	}
	return core.EmbeddingResult{
		Vectors: vectors,
		Model:   req.Model,
		Telemetry: core.LLMResponseTelemetry{
			ProviderType:   "openai",
			ProviderRef:    "openai/default",
			ModelRequested: req.Model,
			ModelReported:  req.Model,
			Operation:      "embedding",
			Usage:          core.UsageTotals{InputTokens: int64(len(req.Inputs) * 16), TotalTokens: int64(len(req.Inputs) * 16)},
		},
	}, nil
}

// TestService_RunScheduler_AdvancesReadyBranchesIndependently verifies one fast branch can progress while an unrelated branch remains blocked.
func TestService_RunScheduler_AdvancesReadyBranchesIndependently(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	now := time.Now().UTC()
	tasks := map[string]core.IngestTask{
		"slow":       {ArtifactRef: ref, NodeDomain: "code", TargetID: "slow", VersionStart: 1, RunID: "run-1", Status: core.IngestTaskStructuralDone, CreatedAt: now, UpdatedAt: now},
		"fast":       {ArtifactRef: ref, NodeDomain: "code", TargetID: "fast", VersionStart: 1, RunID: "run-1", Status: core.IngestTaskStructuralDone, CreatedAt: now, UpdatedAt: now},
		"parentFast": {ArtifactRef: ref, NodeDomain: "code", TargetID: "parentFast", VersionStart: 1, RunID: "run-1", Status: core.IngestTaskStructuralDone, CreatedAt: now, UpdatedAt: now},
		"parentSlow": {ArtifactRef: ref, NodeDomain: "code", TargetID: "parentSlow", VersionStart: 1, RunID: "run-1", Status: core.IngestTaskStructuralDone, CreatedAt: now, UpdatedAt: now},
	}
	workItems := map[string]*workItem{
		"slow": {
			ID:        "slow",
			NodeType:  core.EnrichmentNodeBlock,
			BlockKind: core.BlockKindFunc,
			BlockIDs:  []string{"slow"},
			Inputs: []core.EnrichmentInput{{
				ID:        "slow",
				NodeType:  core.EnrichmentNodeBlock,
				BlockKind: core.BlockKindFunc,
				Content:   "func SlowLeaf() {}",
				Docstring: "Slow leaf.",
			}},
		},
		"fast": {
			ID:        "fast",
			NodeType:  core.EnrichmentNodeBlock,
			BlockKind: core.BlockKindFunc,
			BlockIDs:  []string{"fast"},
			Inputs: []core.EnrichmentInput{{
				ID:        "fast",
				NodeType:  core.EnrichmentNodeBlock,
				BlockKind: core.BlockKindFunc,
				Content:   "func FastLeaf() {}",
				Docstring: "Fast leaf.",
			}},
		},
		"parentFast": {
			ID:                "parentFast",
			NodeType:          core.EnrichmentNodeBlock,
			BlockKind:         core.BlockKindFunc,
			BlockIDs:          []string{"parentFast"},
			SummaryContextIDs: []string{"fast"},
			Deps:              []string{"fast"},
			Inputs: []core.EnrichmentInput{{
				ID:                "parentFast",
				NodeType:          core.EnrichmentNodeBlock,
				BlockKind:         core.BlockKindFunc,
				Content:           "func ParentFast() {}",
				Docstring:         "Parent fast.",
				SummaryContextIDs: []string{"fast"},
			}},
		},
		"parentSlow": {
			ID:                "parentSlow",
			NodeType:          core.EnrichmentNodeBlock,
			BlockKind:         core.BlockKindFunc,
			BlockIDs:          []string{"parentSlow"},
			SummaryContextIDs: []string{"slow"},
			Deps:              []string{"slow"},
			Inputs: []core.EnrichmentInput{{
				ID:                "parentSlow",
				NodeType:          core.EnrichmentNodeBlock,
				BlockKind:         core.BlockKindFunc,
				Content:           "func ParentSlow() {}",
				Docstring:         "Parent slow.",
				SummaryContextIDs: []string{"slow"},
			}},
		},
	}

	service := newUnitService(t, &stubStorage{}, &stubLedger{})
	probe := &schedulerProbeEnricher{
		started: make(chan string, 8),
		release: map[string]chan struct{}{
			"SlowLeaf": make(chan struct{}),
		},
	}
	service.summarizer = probe
	service.embedder = probe
	req := Request{
		ArtifactRef:      ref,
		RunID:            "run-1",
		VersionStart:     1,
		SummaryProvider:  "openai",
		SummaryModel:     "gpt-5-mini",
		SummaryMaxTokens: 64,
		EmbeddingModel:   "test-embed",
		Timeout:          5 * time.Second,
	}

	done := make(chan error, 1)
	go func() {
		_, err := service.runScheduler(context.Background(), req, workItems, tasks, nil, 0, newBudgetState(req))
		done <- err
	}()

	waitForProbeStarts(t, probe.started, "SlowLeaf", "FastLeaf")
	waitForProbeStarts(t, probe.started, "ParentFast")
	assertProbeNotStarted(t, probe.started, "ParentSlow")
	close(probe.release["SlowLeaf"])
	waitForProbeStarts(t, probe.started, "ParentSlow")

	select {
	case err := <-done:
		if err != nil {
			t.Fatalf("runScheduler error: %v", err)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("runScheduler did not complete")
	}
}

// TestService_RunScheduler_WaitsForPersistenceBeforeUnlockingDependents verifies dependents do not start until prerequisite persistence succeeds.
func TestService_RunScheduler_WaitsForPersistenceBeforeUnlockingDependents(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	now := time.Now().UTC()
	tasks := map[string]core.IngestTask{
		"fast":       {ArtifactRef: ref, NodeDomain: "code", TargetID: "fast", VersionStart: 1, RunID: "run-1", Status: core.IngestTaskStructuralDone, CreatedAt: now, UpdatedAt: now},
		"parentFast": {ArtifactRef: ref, NodeDomain: "code", TargetID: "parentFast", VersionStart: 1, RunID: "run-1", Status: core.IngestTaskStructuralDone, CreatedAt: now, UpdatedAt: now},
	}
	workItems := map[string]*workItem{
		"fast": {
			ID:        "fast",
			NodeType:  core.EnrichmentNodeBlock,
			BlockKind: core.BlockKindFunc,
			BlockIDs:  []string{"fast"},
			Inputs: []core.EnrichmentInput{{
				ID:        "fast",
				NodeType:  core.EnrichmentNodeBlock,
				BlockKind: core.BlockKindFunc,
				Content:   "func FastLeaf() {}",
				Docstring: "Fast leaf.",
			}},
		},
		"parentFast": {
			ID:                "parentFast",
			NodeType:          core.EnrichmentNodeBlock,
			BlockKind:         core.BlockKindFunc,
			BlockIDs:          []string{"parentFast"},
			SummaryContextIDs: []string{"fast"},
			Deps:              []string{"fast"},
			Inputs: []core.EnrichmentInput{{
				ID:                "parentFast",
				NodeType:          core.EnrichmentNodeBlock,
				BlockKind:         core.BlockKindFunc,
				Content:           "func ParentFast() {}",
				Docstring:         "Parent fast.",
				SummaryContextIDs: []string{"fast"},
			}},
		},
	}

	releaseWrite := make(chan struct{})
	storage := &stubStorage{
		writeStarted:     make(chan string, 4),
		blockWriteForIDs: map[string]chan struct{}{"fast": releaseWrite},
	}
	service := newUnitService(t, storage, &stubLedger{})
	probe := &schedulerProbeEnricher{started: make(chan string, 4)}
	service.summarizer = probe
	service.embedder = probe
	req := Request{
		ArtifactRef:      ref,
		RunID:            "run-1",
		VersionStart:     1,
		SummaryProvider:  "openai",
		SummaryModel:     "gpt-5-mini",
		SummaryMaxTokens: 64,
		EmbeddingModel:   "test-embed",
		Timeout:          5 * time.Second,
	}

	done := make(chan error, 1)
	go func() {
		_, err := service.runScheduler(context.Background(), req, workItems, tasks, nil, 0, newBudgetState(req))
		done <- err
	}()

	waitForProbeStarts(t, probe.started, "FastLeaf")
	waitForWriteStart(t, storage.writeStarted, "fast")
	assertProbeNotStarted(t, probe.started, "ParentFast")
	close(releaseWrite)
	waitForProbeStarts(t, probe.started, "ParentFast")

	select {
	case err := <-done:
		if err != nil {
			t.Fatalf("runScheduler error: %v", err)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("runScheduler did not complete")
	}
}

// TestService_RunScheduler_SerializesPersistence verifies concurrent compute does not issue overlapping writes.
func TestService_RunScheduler_SerializesPersistence(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	now := time.Now().UTC()
	tasks := map[string]core.IngestTask{
		"a": {ArtifactRef: ref, NodeDomain: "code", TargetID: "a", VersionStart: 1, RunID: "run-1", Status: core.IngestTaskStructuralDone, CreatedAt: now, UpdatedAt: now},
		"b": {ArtifactRef: ref, NodeDomain: "code", TargetID: "b", VersionStart: 1, RunID: "run-1", Status: core.IngestTaskStructuralDone, CreatedAt: now, UpdatedAt: now},
	}
	workItems := map[string]*workItem{
		"a": {
			ID:        "a",
			NodeType:  core.EnrichmentNodeBlock,
			BlockKind: core.BlockKindFunc,
			BlockIDs:  []string{"a"},
			Inputs:    []core.EnrichmentInput{{ID: "a", NodeType: core.EnrichmentNodeBlock, BlockKind: core.BlockKindFunc, Content: "func Alpha() {}", Docstring: "Alpha."}},
		},
		"b": {
			ID:        "b",
			NodeType:  core.EnrichmentNodeBlock,
			BlockKind: core.BlockKindFunc,
			BlockIDs:  []string{"b"},
			Inputs:    []core.EnrichmentInput{{ID: "b", NodeType: core.EnrichmentNodeBlock, BlockKind: core.BlockKindFunc, Content: "func Beta() {}", Docstring: "Beta."}},
		},
	}

	releaseWrite := make(chan struct{})
	storage := &stubStorage{
		writeStarted:          make(chan string, 4),
		blockWriteForIDs:      map[string]chan struct{}{"a": releaseWrite},
		failOnConcurrentWrite: true,
	}
	service := newUnitService(t, storage, &stubLedger{})
	probe := &schedulerProbeEnricher{started: make(chan string, 4)}
	service.summarizer = probe
	service.embedder = probe
	req := Request{
		ArtifactRef:      ref,
		RunID:            "run-1",
		VersionStart:     1,
		SummaryProvider:  "openai",
		SummaryModel:     "gpt-5-mini",
		SummaryMaxTokens: 64,
		EmbeddingModel:   "test-embed",
		Timeout:          5 * time.Second,
	}

	done := make(chan error, 1)
	go func() {
		_, err := service.runScheduler(context.Background(), req, workItems, tasks, nil, 0, newBudgetState(req))
		done <- err
	}()

	waitForWriteStart(t, storage.writeStarted, "a")
	assertNoWriteStart(t, storage.writeStarted, "b")
	close(releaseWrite)

	select {
	case err := <-done:
		if err != nil {
			t.Fatalf("runScheduler error: %v", err)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("runScheduler did not complete")
	}
	if storage.maxConcurrentWrites != 1 {
		t.Fatalf("max concurrent writes = %d, want 1", storage.maxConcurrentWrites)
	}
}

// waitForProbeStarts waits until every expected scheduler probe event is observed.
func waitForProbeStarts(t *testing.T, started <-chan string, expected ...string) {
	t.Helper()
	remaining := make(map[string]struct{}, len(expected))
	for _, want := range expected {
		remaining[want] = struct{}{}
	}
	timer := time.NewTimer(2 * time.Second)
	defer timer.Stop()
	for len(remaining) > 0 {
		select {
		case got := <-started:
			delete(remaining, got)
		case <-timer.C:
			t.Fatalf("timed out waiting for starts: %v", mapKeysSorted(remaining))
		}
	}
}

// assertProbeNotStarted verifies one probe event does not appear within a short timeout.
func assertProbeNotStarted(t *testing.T, started <-chan string, unwanted string) {
	t.Helper()
	timer := time.NewTimer(200 * time.Millisecond)
	defer timer.Stop()
	for {
		select {
		case got := <-started:
			if got == unwanted {
				t.Fatalf("unexpected start event %q", got)
			}
		case <-timer.C:
			return
		}
	}
}

// waitForWriteStart waits until the expected storage write begins.
func waitForWriteStart(t *testing.T, started <-chan string, expected string) {
	t.Helper()
	timer := time.NewTimer(2 * time.Second)
	defer timer.Stop()
	for {
		select {
		case got := <-started:
			if got == expected {
				return
			}
		case <-timer.C:
			t.Fatalf("timed out waiting for write start %q", expected)
		}
	}
}

// assertNoWriteStart verifies another write does not begin while the expected blocked write is still in progress.
func assertNoWriteStart(t *testing.T, started <-chan string, unwanted string) {
	t.Helper()
	timer := time.NewTimer(200 * time.Millisecond)
	defer timer.Stop()
	for {
		select {
		case got := <-started:
			if got == unwanted {
				t.Fatalf("unexpected write start %q", got)
			}
		case <-timer.C:
			return
		}
	}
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
	if _, err := service.Run(context.Background(), req); err != nil {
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

// sequentialSummaryEnricher replays summary responses in order for retry-path tests.
type sequentialSummaryEnricher struct {
	mu              sync.Mutex
	summaryRequests []core.SummaryRequest
	requests        []core.EmbeddingRequest
	summaryResults  []core.SummaryResult
}

// Summarize returns the next queued summary response for retry-path tests.
func (s *sequentialSummaryEnricher) Summarize(_ context.Context, req core.SummaryRequest) (core.SummaryResult, error) {
	s.mu.Lock()
	s.summaryRequests = append(s.summaryRequests, req)
	if len(s.summaryResults) == 0 {
		s.mu.Unlock()
		return core.SummaryResult{
			Text:  `{"summary":"summary","docstring_accuracy":"not_applicable","docstring_completeness":"not_applicable","important_comments":[]}`,
			Model: req.Model,
		}, nil
	}
	result := s.summaryResults[0]
	s.summaryResults = s.summaryResults[1:]
	s.mu.Unlock()
	if strings.TrimSpace(result.Model) == "" {
		result.Model = req.Model
	}
	return result, nil
}

// Embed returns deterministic vectors for retry-path tests.
func (s *sequentialSummaryEnricher) Embed(_ context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error) {
	s.mu.Lock()
	s.requests = append(s.requests, req)
	s.mu.Unlock()
	vectors := make([][]float32, 0, len(req.Inputs))
	for _, input := range req.Inputs {
		vectors = append(vectors, []float32{float32(len(input)), 1})
	}
	return core.EmbeddingResult{
		Vectors: vectors,
		Model:   req.Model,
		Telemetry: core.LLMResponseTelemetry{
			ProviderType:   "openai",
			ModelRequested: req.Model,
			ModelReported:  req.Model,
			Usage: core.UsageTotals{
				InputTokens:         int64(len(req.Inputs) * 24),
				TotalTokens:         int64(len(req.Inputs) * 24),
				EstimatedInputCount: int64(len(req.Inputs)),
			},
		},
	}, nil
}

// TestService_Run_ProjectPromptIncludesRepoContext verifies project summaries use repo docs and metadata in addition to child package summaries.
func TestService_Run_ProjectPromptIncludesRepoContext(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(2)
	storage := &stubStorage{
		projectInputs: map[string]core.EnrichmentInput{
			"project:example.com/mod": {
				ID:                     "project:example.com/mod",
				NodeType:               core.EnrichmentNodeProject,
				Docstring:              "",
				ChildIDs:               []string{"pkg"},
				SummaryContextIDs:      []string{"pkg"},
				SummaryChildContextIDs: []string{"pkg"},
			},
		},
		snapshots: map[string]core.EnrichmentSnapshot{
			"pkg": {
				ID:      "pkg",
				Summary: "summary",
			},
		},
		artifactMetadata: core.ArtifactMetadata{
			ArtifactRef:          ref,
			CurrentSnapshot:      versionStart,
			LatestTag:            "v0.2.0",
			ModuleVersion:        "v0.2.0",
			GitDescribe:          "v0.2.0-0-gdeadbeef",
			LastProcessedCommit:  "deadbeef",
			ReadmeMarkdown:       "# Example\n\nThis project is a TUI product.",
			TopLevelMarkdownDocs: `{"ARCHITECTURE.md":"Architecture notes."}`,
		},
		artifactMetadataOK: true,
	}
	ledger := &stubLedger{}
	now := time.Now().UTC()
	if err := ledger.CreateTasks(context.Background(), []core.IngestTask{{
		ArtifactRef:  ref,
		NodeDomain:   "code",
		TargetID:     "project:example.com/mod",
		VersionStart: versionStart,
		RunID:        "run-1",
		Status:       core.IngestTaskStructuralDone,
		CreatedAt:    now,
		UpdatedAt:    now,
	}}); err != nil {
		t.Fatalf("create tasks: %v", err)
	}

	service := newUnitService(t, storage, ledger)
	enricher := &recordingEnricher{}
	service.summarizer = enricher
	service.embedder = enricher
	req := Request{
		ArtifactRef:      ref,
		RunID:            "run-1",
		VersionStart:     versionStart,
		SummaryProvider:  "openai",
		SummaryModel:     "gpt-5-mini",
		SummaryMaxTokens: 64,
		EmbeddingModel:   "test-embed",
		Timeout:          5 * time.Second,
	}
	if _, err := service.Run(context.Background(), req); err != nil {
		t.Fatalf("run enrichment: %v", err)
	}

	found := ""
	for _, request := range enricher.summaryRequests {
		if strings.Contains(request.Prompt, "You are summarizing a project.") {
			found = request.Prompt
			break
		}
	}
	if found == "" {
		t.Fatalf("expected project prompt to be captured")
	}
	for _, part := range []string{
		"Repo metadata:",
		"latest_tag: v0.2.0",
		"README.md:",
		"This project is a TUI product.",
		"ARCHITECTURE.md:",
		"Architecture notes.",
		"Child package summaries:",
		"- pkg: summary",
		"The subject is the repository/project as a whole",
		"Do not describe the root package",
	} {
		if !strings.Contains(found, part) {
			t.Fatalf("project prompt missing %q:\n%s", part, found)
		}
	}
}

// TestService_Run_ContainerRetriesPlaceholderSummary verifies low-information container summaries retry before accept.
func TestService_Run_ContainerRetriesPlaceholderSummary(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(4)
	storage := &stubStorage{
		packageInputs: map[string]core.EnrichmentInput{
			"example.com/mod/pkg": {
				ID:                     "example.com/mod/pkg",
				NodeType:               core.EnrichmentNodePackage,
				Docstring:              "Package docs.",
				GoVersion:              "1.26.2",
				SummaryContextIDs:      []string{"example.com/mod/pkg/Public"},
				SummaryChildContextIDs: []string{"example.com/mod/pkg/Public"},
			},
		},
		snapshots: map[string]core.EnrichmentSnapshot{
			"example.com/mod/pkg/Public": {ID: "example.com/mod/pkg/Public", Summary: "public child summary"},
		},
	}
	ledger := &stubLedger{}
	now := time.Now().UTC()
	if err := ledger.CreateTasks(context.Background(), []core.IngestTask{{
		ArtifactRef:  ref,
		NodeDomain:   "code",
		TargetID:     "example.com/mod/pkg",
		VersionStart: versionStart,
		RunID:        "run-1",
		Status:       core.IngestTaskStructuralDone,
		CreatedAt:    now,
		UpdatedAt:    now,
	}}); err != nil {
		t.Fatalf("create tasks: %v", err)
	}

	recorder := &sequentialSummaryEnricher{
		summaryResults: []core.SummaryResult{
			{
				Text:  `{"summary":"placeholder","docstring_accuracy":"not_applicable","docstring_completeness":"not_applicable","important_comments":[]}`,
				Model: "gpt-5-mini",
				Telemetry: core.LLMResponseTelemetry{
					ProviderType:   "openai",
					ModelRequested: "gpt-5-mini",
					ModelReported:  "gpt-5-mini",
					Usage:          core.UsageTotals{InputTokens: 100, OutputTokens: 10, TotalTokens: 110},
				},
			},
			{
				Text:  `{"summary":"Coordinates the public package surface for the module.","docstring_accuracy":"not_applicable","docstring_completeness":"not_applicable","important_comments":[]}`,
				Model: "gpt-5-mini",
				Telemetry: core.LLMResponseTelemetry{
					ProviderType:   "openai",
					ModelRequested: "gpt-5-mini",
					ModelReported:  "gpt-5-mini",
					Usage:          core.UsageTotals{InputTokens: 120, OutputTokens: 20, TotalTokens: 140},
				},
			},
		},
	}
	logger := &recordingLogger{}
	service := newUnitServiceWithLogger(t, storage, ledger, logger)
	service.summarizer = recorder
	service.embedder = recorder
	req := Request{
		ArtifactRef:      ref,
		RunID:            "run-1",
		VersionStart:     versionStart,
		SummaryProvider:  "openai",
		SummaryModel:     "gpt-5-mini",
		SummaryMaxTokens: 64,
		SummaryRetryMax:  1,
		EmbeddingModel:   "text-embedding-3-small",
		Timeout:          5 * time.Second,
	}

	if _, err := service.Run(context.Background(), req); err != nil {
		t.Fatalf("run enrichment: %v", err)
	}
	if len(recorder.summaryRequests) != 2 {
		t.Fatalf("summary requests = %d, want 2", len(recorder.summaryRequests))
	}
	if len(storage.updates) != 1 {
		t.Fatalf("updates = %d, want 1", len(storage.updates))
	}
	if got := storage.updates[0].Summary; got != "Coordinates the public package surface for the module." {
		t.Fatalf("summary = %q", got)
	}
	entry, ok := logger.find("info", "enrichment run completed")
	if !ok {
		t.Fatalf("expected run-completed info log, got %#v", logger.entries)
	}
	if got := entry.fields["summary_calls"]; got != 2 {
		t.Fatalf("summary_calls = %#v, want 2", got)
	}
	if got := entry.fields["summary_failures"]; got != 1 {
		t.Fatalf("summary_failures = %#v, want 1", got)
	}
	if got := entry.fields["invalid_summary_payloads"]; got != 1 {
		t.Fatalf("invalid_summary_payloads = %#v, want 1", got)
	}
}

// TestService_Run_PackagePromptOmitsDependencySummaries verifies package summaries stay focused on child summaries.
func TestService_Run_PackagePromptOmitsDependencySummaries(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(3)
	storage := &stubStorage{
		packageInputs: map[string]core.EnrichmentInput{
			"pkg/main": {
				ID:          "pkg/main",
				NodeType:    core.EnrichmentNodePackage,
				Docstring:   "Main package doc.",
				DepsPackage: []string{"pkg/dep"},
			},
		},
		snapshots: map[string]core.EnrichmentSnapshot{
			"pkg/dep": {
				ID:      "pkg/dep",
				Summary: "summary",
			},
		},
	}
	ledger := &stubLedger{}
	now := time.Now().UTC()
	if err := ledger.CreateTasks(context.Background(), []core.IngestTask{{
		ArtifactRef:  ref,
		NodeDomain:   "code",
		TargetID:     "pkg/main",
		VersionStart: versionStart,
		RunID:        "run-1",
		Status:       core.IngestTaskStructuralDone,
		CreatedAt:    now,
		UpdatedAt:    now,
	}}); err != nil {
		t.Fatalf("create tasks: %v", err)
	}

	service := newUnitService(t, storage, ledger)
	enricher := &recordingEnricher{}
	service.summarizer = enricher
	service.embedder = enricher
	req := Request{
		ArtifactRef:      ref,
		RunID:            "run-1",
		VersionStart:     versionStart,
		SummaryProvider:  "openai",
		SummaryModel:     "gpt-5-mini",
		SummaryMaxTokens: 64,
		EmbeddingModel:   "test-embed",
		Timeout:          5 * time.Second,
	}
	if _, err := service.Run(context.Background(), req); err != nil {
		t.Fatalf("run enrichment: %v", err)
	}

	found := ""
	for _, request := range enricher.summaryRequests {
		if strings.Contains(request.Prompt, "ID: pkg/main") {
			found = request.Prompt
			break
		}
	}
	if found == "" {
		t.Fatalf("expected target package prompt to be captured")
	}
	for _, part := range []string{
		"Child summaries:",
		"(none)",
	} {
		if !strings.Contains(found, part) {
			t.Fatalf("package prompt missing %q:\n%s", part, found)
		}
	}
	for _, part := range []string{
		"Direct package dependency summaries:",
		"- pkg/dep: summary",
	} {
		if strings.Contains(found, part) {
			t.Fatalf("package prompt should omit dependency summaries %q:\n%s", part, found)
		}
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
	if _, err := service.Run(context.Background(), req); err != nil {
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

// TestService_RunEmbeddingsOnly_CopyForwardsUnchangedNodes verifies embeddings-only runs reuse prior snapshots when the embeddable text is unchanged.
func TestService_RunEmbeddingsOnly_CopyForwardsUnchangedNodes(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(2)
	storage := &stubStorage{
		blockInputsBySnapshot: map[int64]map[string]core.EnrichmentInput{
			1: {
				"block": {
					ID:        "block",
					NodeType:  core.EnrichmentNodeBlock,
					BlockKind: core.BlockKindFunc,
					Content:   "func Hello() {}",
					Docstring: "Hello doc.",
				},
			},
			2: {
				"block": {
					ID:        "block",
					NodeType:  core.EnrichmentNodeBlock,
					BlockKind: core.BlockKindFunc,
					Content:   "func Hello() {}",
					Docstring: "Hello doc.",
				},
			},
		},
		previousSnapshot: 1,
		snapshots: map[string]core.EnrichmentSnapshot{
			"block": {
				ID:                 "block",
				Summary:            "previous summary",
				ContentEmbedding:   []float32{1, 2},
				DocstringEmbedding: []float32{3, 4},
				SummaryContextIDs:  []string{"ctx"},
				Enriched:           true,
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
	recorder := &recordingEnricher{}
	logger := &recordingLogger{}
	service := newUnitServiceWithLogger(t, storage, ledger, logger)
	service.embedder = recorder
	req := Request{
		ArtifactRef:      ref,
		RunID:            "run-1",
		VersionStart:     versionStart,
		SummaryProvider:  "openai",
		SummaryInterface: "unit",
		SummaryModel:     "text-embedding-3-small",
		SummaryVersion:   "v1",
		EmbeddingModel:   "text-embedding-3-small",
		Timeout:          5 * time.Second,
	}

	if _, err := service.RunEmbeddingsOnly(context.Background(), req); err != nil {
		t.Fatalf("run embeddings only: %v", err)
	}
	if len(recorder.requests) != 0 {
		t.Fatalf("expected copy-forward without embed calls, got %d requests", len(recorder.requests))
	}
	if len(storage.updates) != 1 {
		t.Fatalf("expected one copied-forward update, got %d", len(storage.updates))
	}
	update := storage.updates[0]
	if update.Summary != "previous summary" {
		t.Fatalf("expected prior summary to copy forward, got %q", update.Summary)
	}
	if len(update.SummaryContextIDs) != 1 || update.SummaryContextIDs[0] != "ctx" {
		t.Fatalf("expected prior summary context IDs to be preserved, got %v", update.SummaryContextIDs)
	}
	if ledger.tasks["block"].Status != core.IngestTaskEnriched {
		t.Fatalf("expected task to be marked enriched, got %s", ledger.tasks["block"].Status)
	}
	if logger.count("info", "embedding node completed") != 0 {
		t.Fatalf("expected reused embeddings logs to stay out of info, got %#v", logger.entries)
	}
	if logger.count("debug", "embedding node completed") != 1 {
		t.Fatalf("expected one debug-level reused embedding log, got %#v", logger.entries)
	}
	entry, ok := logger.find("info", "embedding run completed")
	if !ok {
		t.Fatalf("expected embeddings run completion log, got %#v", logger.entries)
	}
	if got := entry.fields["enrichment_reused"]; got != 1 {
		t.Fatalf("enrichment_reused = %#v, want 1", got)
	}
	if got := entry.fields["embedded"]; got != 0 {
		t.Fatalf("embedded = %#v, want 0", got)
	}
	if got := entry.fields["reembedded"]; got != 0 {
		t.Fatalf("reembedded = %#v, want 0", got)
	}
	if got := entry.fields["embedding_calls"]; got != 0 {
		t.Fatalf("embedding_calls = %#v, want 0", got)
	}
}

// TestService_RunEmbeddingsOnly_BatchesReusedWrites verifies unchanged embeddings-only rows share one enrichment write call.
func TestService_RunEmbeddingsOnly_BatchesReusedWrites(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(2)
	storage := &stubStorage{
		blockInputsBySnapshot: map[int64]map[string]core.EnrichmentInput{
			1: {
				"block-a": {
					ID:        "block-a",
					NodeType:  core.EnrichmentNodeBlock,
					BlockKind: core.BlockKindFunc,
					Content:   "func A() {}",
					Docstring: "A doc.",
				},
				"block-b": {
					ID:        "block-b",
					NodeType:  core.EnrichmentNodeBlock,
					BlockKind: core.BlockKindFunc,
					Content:   "func B() {}",
					Docstring: "B doc.",
				},
			},
			2: {
				"block-a": {
					ID:        "block-a",
					NodeType:  core.EnrichmentNodeBlock,
					BlockKind: core.BlockKindFunc,
					Content:   "func A() {}",
					Docstring: "A doc.",
				},
				"block-b": {
					ID:        "block-b",
					NodeType:  core.EnrichmentNodeBlock,
					BlockKind: core.BlockKindFunc,
					Content:   "func B() {}",
					Docstring: "B doc.",
				},
			},
		},
		previousSnapshot: 1,
		snapshots: map[string]core.EnrichmentSnapshot{
			"block-a": {
				ID:               "block-a",
				Summary:          "summary a",
				SummaryEmbedding: []float32{1, 2},
			},
			"block-b": {
				ID:               "block-b",
				Summary:          "summary b",
				SummaryEmbedding: []float32{3, 4},
			},
		},
	}
	ledger := &stubLedger{}
	now := time.Now().UTC()
	if err := ledger.CreateTasks(context.Background(), []core.IngestTask{
		{
			ArtifactRef:  ref,
			NodeDomain:   "code",
			TargetID:     "block-a",
			VersionStart: versionStart,
			RunID:        "run-1",
			Status:       core.IngestTaskStructuralDone,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
		{
			ArtifactRef:  ref,
			NodeDomain:   "code",
			TargetID:     "block-b",
			VersionStart: versionStart,
			RunID:        "run-1",
			Status:       core.IngestTaskStructuralDone,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
	}); err != nil {
		t.Fatalf("create tasks: %v", err)
	}
	logger := &recordingLogger{}
	service := newUnitServiceWithLogger(t, storage, ledger, logger)
	service.embedder = &recordingEnricher{}
	req := Request{
		ArtifactRef:    ref,
		RunID:          "run-1",
		VersionStart:   versionStart,
		SummaryModel:   "text-embedding-3-small",
		SummaryVersion: "v1",
		EmbeddingModel: "text-embedding-3-small",
		Timeout:        5 * time.Second,
	}

	if _, err := service.RunEmbeddingsOnly(context.Background(), req); err != nil {
		t.Fatalf("run embeddings only: %v", err)
	}
	if storage.writeCalls != 1 {
		t.Fatalf("write calls = %d, want 1 batched reused write", storage.writeCalls)
	}
	if len(storage.updates) != 2 {
		t.Fatalf("updates = %d, want 2", len(storage.updates))
	}
	if logger.count("debug", "embedding node completed") != 2 {
		t.Fatalf("expected two debug-level reused completion logs, got %#v", logger.entries)
	}
}

// TestService_RunEmbeddingsOnly_EmbedsInitialSnapshot verifies first-snapshot embeddings-only runs log fresh embedding writes without claiming reuse.
func TestService_RunEmbeddingsOnly_EmbedsInitialSnapshot(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(1)
	storage := &stubStorage{
		blockInputsBySnapshot: map[int64]map[string]core.EnrichmentInput{
			1: {
				"block": {
					ID:        "block",
					NodeType:  core.EnrichmentNodeBlock,
					BlockKind: core.BlockKindFunc,
					Content:   "func Hello() {}",
					Docstring: "Hello doc.",
				},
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
	recorder := &recordingEnricher{}
	logger := &recordingLogger{}
	service := newUnitServiceWithLogger(t, storage, ledger, logger)
	service.embedder = recorder
	req := Request{
		ArtifactRef:      ref,
		RunID:            "run-1",
		VersionStart:     versionStart,
		SummaryProvider:  "openai",
		SummaryInterface: "unit",
		SummaryModel:     "text-embedding-3-small",
		SummaryVersion:   "v1",
		EmbeddingModel:   "text-embedding-3-small",
		Timeout:          5 * time.Second,
	}

	if _, err := service.RunEmbeddingsOnly(context.Background(), req); err != nil {
		t.Fatalf("run embeddings only: %v", err)
	}
	if len(recorder.requests) != 1 {
		t.Fatalf("expected one embed request, got %d", len(recorder.requests))
	}
	if len(storage.updates) != 1 {
		t.Fatalf("expected one fresh update, got %d", len(storage.updates))
	}
	update := storage.updates[0]
	if update.Summary != "" {
		t.Fatalf("expected stale summary to be cleared, got %q", update.Summary)
	}
	if update.SummaryEmbedding != nil {
		t.Fatalf("expected summary embedding to be cleared, got %v", update.SummaryEmbedding)
	}
	if len(update.ContentEmbedding) == 0 {
		t.Fatalf("expected regenerated content embedding")
	}
	if ledger.tasks["block"].Status != core.IngestTaskEnriched {
		t.Fatalf("expected task to be marked enriched, got %s", ledger.tasks["block"].Status)
	}
	if ledger.tasks["block"].InputDigest == "" {
		t.Fatalf("expected embeddings-only digest to be recorded")
	}
	if logger.count("info", "embedding node completed") != 1 {
		t.Fatalf("expected one info-level fresh embedding log, got %#v", logger.entries)
	}
	if logger.count("debug", "embedding node completed") != 0 {
		t.Fatalf("expected no debug-level copy-forward embedding log, got %#v", logger.entries)
	}
	nodeEntry, ok := logger.find("info", "embedding node completed")
	if !ok {
		t.Fatalf("expected embeddings node completion log, got %#v", logger.entries)
	}
	if got := nodeEntry.fields["source"]; got != "embedded" {
		t.Fatalf("source = %#v, want %q", got, "embedded")
	}
	if got := nodeEntry.fields["completed"]; got != 1 {
		t.Fatalf("completed = %#v, want 1", got)
	}
	if got := nodeEntry.fields["total"]; got != 1 {
		t.Fatalf("total = %#v, want 1", got)
	}
	entry, ok := logger.find("info", "embedding run completed")
	if !ok {
		t.Fatalf("expected embeddings run completion log, got %#v", logger.entries)
	}
	if got := entry.fields["embedded"]; got != 1 {
		t.Fatalf("embedded = %#v, want 1", got)
	}
	if got := entry.fields["reembedded"]; got != 0 {
		t.Fatalf("reembedded = %#v, want 0", got)
	}
	if got := entry.fields["embedding_calls"]; got != 1 {
		t.Fatalf("embedding_calls = %#v, want 1", got)
	}
	if got := entry.fields["embedding_provider_type"]; got != "openai" {
		t.Fatalf("embedding_provider_type = %#v, want %q", got, "openai")
	}
	if got := entry.fields["embedding_model_reported"]; got != "text-embedding-3-small" {
		t.Fatalf("embedding_model_reported = %#v", got)
	}
}

// TestService_RunEmbeddingsOnly_ReembedsChangedNodes verifies embeddings-only runs only regenerate embeddings for changed inputs.
func TestService_RunEmbeddingsOnly_ReembedsChangedNodes(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(2)
	storage := &stubStorage{
		blockInputsBySnapshot: map[int64]map[string]core.EnrichmentInput{
			1: {
				"block": {
					ID:        "block",
					NodeType:  core.EnrichmentNodeBlock,
					BlockKind: core.BlockKindFunc,
					Content:   "func Hello() {}",
					Docstring: "Hello doc.",
				},
			},
			2: {
				"block": {
					ID:        "block",
					NodeType:  core.EnrichmentNodeBlock,
					BlockKind: core.BlockKindFunc,
					Content:   "func Hello(name string) {}",
					Docstring: "Hello doc.",
				},
			},
		},
		previousSnapshot: 1,
		snapshots: map[string]core.EnrichmentSnapshot{
			"block": {
				ID:               "block",
				Summary:          "stale summary",
				SummaryEmbedding: []float32{9, 9},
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
	recorder := &recordingEnricher{}
	logger := &recordingLogger{}
	service := newUnitServiceWithLogger(t, storage, ledger, logger)
	service.embedder = recorder
	req := Request{
		ArtifactRef:      ref,
		RunID:            "run-1",
		VersionStart:     versionStart,
		SummaryProvider:  "openai",
		SummaryInterface: "unit",
		SummaryModel:     "text-embedding-3-small",
		SummaryVersion:   "v1",
		EmbeddingModel:   "text-embedding-3-small",
		Timeout:          5 * time.Second,
	}

	if _, err := service.RunEmbeddingsOnly(context.Background(), req); err != nil {
		t.Fatalf("run embeddings only: %v", err)
	}
	if len(recorder.requests) != 1 {
		t.Fatalf("expected one embed request, got %d", len(recorder.requests))
	}
	if len(storage.updates) != 1 {
		t.Fatalf("expected one fresh update, got %d", len(storage.updates))
	}
	update := storage.updates[0]
	if update.Summary != "" {
		t.Fatalf("expected stale summary to be cleared, got %q", update.Summary)
	}
	if update.SummaryEmbedding != nil {
		t.Fatalf("expected summary embedding to be cleared, got %v", update.SummaryEmbedding)
	}
	if len(update.ContentEmbedding) == 0 {
		t.Fatalf("expected regenerated content embedding")
	}
	if ledger.tasks["block"].Status != core.IngestTaskEnriched {
		t.Fatalf("expected task to be marked enriched, got %s", ledger.tasks["block"].Status)
	}
	if ledger.tasks["block"].InputDigest == "" {
		t.Fatalf("expected embeddings-only digest to be recorded")
	}
	if logger.count("info", "embedding node completed") != 1 {
		t.Fatalf("expected one info-level fresh embedding log, got %#v", logger.entries)
	}
	if logger.count("debug", "embedding node completed") != 0 {
		t.Fatalf("expected no debug-level copy-forward embedding log, got %#v", logger.entries)
	}
	entry, ok := logger.find("info", "embedding run completed")
	if !ok {
		t.Fatalf("expected embeddings run completion log, got %#v", logger.entries)
	}
	if got := entry.fields["embedded"]; got != 0 {
		t.Fatalf("embedded = %#v, want 0", got)
	}
	if got := entry.fields["enrichment_reused"]; got != 0 {
		t.Fatalf("enrichment_reused = %#v, want 0", got)
	}
	if got := entry.fields["reembedded"]; got != 1 {
		t.Fatalf("reembedded = %#v, want 1", got)
	}
	if got := entry.fields["embedding_calls"]; got != 1 {
		t.Fatalf("embedding_calls = %#v, want 1", got)
	}
	if got := entry.fields["embedding_provider_type"]; got != "openai" {
		t.Fatalf("embedding_provider_type = %#v, want %q", got, "openai")
	}
}

// TestService_RunEmbeddingsOnly_SelectedIDsIgnoreStaleTasks verifies explicit target IDs prevent stale runnable tasks from being completed accidentally.
func TestService_RunEmbeddingsOnly_SelectedIDsIgnoreStaleTasks(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	versionStart := int64(2)
	storage := &stubStorage{
		blockInputsBySnapshot: map[int64]map[string]core.EnrichmentInput{
			2: {
				"selected": {
					ID:        "selected",
					NodeType:  core.EnrichmentNodeBlock,
					BlockKind: core.BlockKindFunc,
					Content:   "func Selected() {}",
				},
				"stale": {
					ID:        "stale",
					NodeType:  core.EnrichmentNodeBlock,
					BlockKind: core.BlockKindFunc,
					Content:   "func Stale() {}",
				},
			},
		},
	}
	ledger := &stubLedger{}
	now := time.Now().UTC()
	if err := ledger.CreateTasks(context.Background(), []core.IngestTask{
		{
			ArtifactRef:  ref,
			NodeDomain:   "code",
			TargetID:     "selected",
			VersionStart: versionStart,
			RunID:        "run-1",
			Status:       core.IngestTaskStructuralDone,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
		{
			ArtifactRef:  ref,
			NodeDomain:   "code",
			TargetID:     "stale",
			VersionStart: versionStart,
			RunID:        "old-run",
			Status:       core.IngestTaskStructuralDone,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
	}); err != nil {
		t.Fatalf("create tasks: %v", err)
	}
	recorder := &recordingEnricher{}
	service := newUnitService(t, storage, ledger)
	service.embedder = recorder
	req := Request{
		ArtifactRef:    ref,
		RunID:          "run-1",
		VersionStart:   versionStart,
		BlockIDs:       []string{"selected"},
		SummaryModel:   "text-embedding-3-small",
		EmbeddingModel: "text-embedding-3-small",
		Timeout:        5 * time.Second,
	}

	if _, err := service.RunEmbeddingsOnly(context.Background(), req); err != nil {
		t.Fatalf("run embeddings only: %v", err)
	}
	if len(storage.updates) != 1 || storage.updates[0].ID != "selected" {
		t.Fatalf("expected only selected target to update, got %#v", storage.updates)
	}
	if ledger.tasks["selected"].Status != core.IngestTaskEnriched {
		t.Fatalf("expected selected task to complete, got %s", ledger.tasks["selected"].Status)
	}
	if ledger.tasks["stale"].Status != core.IngestTaskStructuralDone {
		t.Fatalf("expected stale task to remain untouched, got %s", ledger.tasks["stale"].Status)
	}
}

// TestService_LoadSnapshotsChunked verifies embeddings-only snapshot reuse batches lookups below the configured limit.
func TestService_LoadSnapshotsChunked(t *testing.T) {
	t.Parallel()

	storage := &stubStorage{snapshots: map[string]core.EnrichmentSnapshot{}}
	service := newUnitService(t, storage, &stubLedger{})
	ids := make([]string, 0, embeddingsOnlySnapshotLookupBatchSize+7)
	for i := 0; i < embeddingsOnlySnapshotLookupBatchSize+7; i++ {
		id := fmt.Sprintf("block-%03d", i)
		ids = append(ids, id)
		storage.snapshots[id] = core.EnrichmentSnapshot{ID: id}
	}

	snapshots, err := service.loadSnapshotsChunked(context.Background(), core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}, ids, 1, core.EnrichmentNodeBlock)
	if err != nil {
		t.Fatalf("loadSnapshotsChunked: %v", err)
	}
	if len(snapshots) != len(ids) {
		t.Fatalf("expected %d snapshots, got %d", len(ids), len(snapshots))
	}
	if len(storage.snapshotLookupSizes) < 2 {
		t.Fatalf("expected multiple snapshot lookup calls, got %v", storage.snapshotLookupSizes)
	}
	for _, size := range storage.snapshotLookupSizes {
		if size > embeddingsOnlySnapshotLookupBatchSize {
			t.Fatalf("lookup batch size %d exceeded limit %d", size, embeddingsOnlySnapshotLookupBatchSize)
		}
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
	result, err := service.embedWithRetry(context.Background(), req, []string{"alpha beta gamma delta"}, newBudgetState(req), []any{"node_id", "block"}, core.EnrichmentNodeBlock, []string{"block"})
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
