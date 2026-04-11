// Package enrichment orchestrates LLM summaries and embeddings after structural ingest.
package enrichment

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"path"
	"runtime"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ingest/costing"
	"github.com/evanmschultz/hylla/internal/ingest/poststructural"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/resources/llm"
	"github.com/evanmschultz/hylla/resources/prompts"
)

// Service coordinates enrichment for structural nodes.
type Service struct {
	storage    ports.StoragePort
	ledger     ports.LedgerPort
	summarizer ports.EnrichmentPort
	embedder   ports.EnrichmentPort
	templates  *prompts.TemplateStore
	logger     ports.Logger
	tokens     tokenCounter // tokens counts prompt tokens for budget enforcement.
	schema     core.StructuredOutputSchema
	schemaText string
	allowlist  llm.StructuredModelAllowlist // allowlist is the process-start fallback snapshot.
}

const (
	// retryBaseDelay sets the initial delay for enrichment retries.
	retryBaseDelay = 500 * time.Millisecond
	// retryMaxDelay caps the exponential backoff delay for retries.
	retryMaxDelay = 10 * time.Second
	// writeRetryBaseDelay sets the initial delay for retried enrichment writes.
	writeRetryBaseDelay = 250 * time.Millisecond
	// writeRetryMaxDelay caps the exponential backoff delay for retried enrichment writes.
	writeRetryMaxDelay = 2 * time.Second
	// writeRetryAttempts bounds retries for transient enrichment write conflicts.
	writeRetryAttempts = 4
	// enrichmentSummarySource labels completion when a fresh summary was generated.
	enrichmentSummarySource = "summary"
	// enrichmentReusedSource labels completion when prior enrichment payloads were reused.
	enrichmentReusedSource = "enrichment_reused"
	// enrichmentSummaryDegradedSource labels completion when one node had to continue without a generated summary.
	enrichmentSummaryDegradedSource = "summary_degraded"
)

// Request configures an enrichment run for a snapshot.
type Request struct {
	ArtifactRef             core.ArtifactRef             // ArtifactRef scopes the enrichment run.
	RunID                   string                       // RunID tags this enrichment run.
	VersionStart            int64                        // VersionStart is the snapshot to enrich.
	BlockIDs                []string                     // BlockIDs narrows embeddings-only runs to explicit block targets when provided.
	PackageIDs              []string                     // PackageIDs narrows embeddings-only runs to explicit package targets when provided.
	ProjectIDs              []string                     // ProjectIDs narrows embeddings-only runs to explicit project targets when provided.
	SummaryProvider         string                       // SummaryProvider identifies the summary vendor.
	SummaryInterface        string                       // SummaryInterface identifies the provider interface.
	SummaryVersion          string                       // SummaryVersion captures the model version.
	SummaryModel            string                       // SummaryModel selects the summarization model.
	SummaryMaxTokens        int                          // SummaryMaxTokens caps summary output tokens.
	SummaryTemperature      float64                      // SummaryTemperature controls sampling.
	SummaryRetryMax         int                          // SummaryRetryMax overrides provider retries (0 uses default, negative disables).
	SummaryBudgetCalls      int                          // SummaryBudgetCalls caps summary calls per run when set.
	EmbeddingModel          string                       // EmbeddingModel selects the embedding model.
	EmbeddingDimensions     int                          // EmbeddingDimensions sets vector size when supported.
	EmbeddingRetryMax       int                          // EmbeddingRetryMax overrides provider retries (0 uses default, negative disables).
	EmbeddingBudgetCalls    int                          // EmbeddingBudgetCalls caps embedding calls per run when set.
	EmbeddingBudgetInputs   int                          // EmbeddingBudgetInputs caps total embedding inputs per run when set.
	EmbeddingMaxInputTokens int                          // EmbeddingMaxInputTokens caps one provider input before oversize handling.
	EmbeddingChunkTokens    int                          // EmbeddingChunkTokens targets chunk size for oversized inputs.
	EmbeddingOversizePolicy core.EmbeddingOversizePolicy // EmbeddingOversizePolicy selects chunk_average|truncate|skip behavior.
	Timeout                 time.Duration                // Timeout bounds provider calls.
	Progress                core.ProgressReporter        // Progress reports enrichment progress updates when configured.
}

// CreateTasksRequest describes the tasks to seed after structural ingest.
type CreateTasksRequest struct {
	ArtifactRef  core.ArtifactRef // ArtifactRef scopes the ingest tasks.
	RunID        string           // RunID ties tasks to a run.
	VersionStart int64            // VersionStart is the snapshot to enrich.
	BlockIDs     []string         // BlockIDs lists block IDs to enrich.
	PackageIDs   []string         // PackageIDs lists package IDs to enrich.
	ProjectIDs   []string         // ProjectIDs lists project IDs to enrich.
}

// NewService builds an enrichment service with required dependencies.
func NewService(storage ports.StoragePort, ledger ports.LedgerPort, summarizer ports.EnrichmentPort, embedder ports.EnrichmentPort, templates *prompts.TemplateStore, allowlist llm.StructuredModelAllowlist, logger ports.Logger) (*Service, error) {
	if storage == nil {
		return nil, fmt.Errorf("storage port is nil")
	}
	if ledger == nil {
		return nil, fmt.Errorf("ledger port is nil")
	}
	if embedder == nil {
		return nil, fmt.Errorf("embedding enrichment port is nil")
	}
	schema := summarySchema()
	schemaText, err := summarySchemaText(schema)
	if err != nil {
		return nil, err
	}
	return &Service{
		storage:    storage,
		ledger:     ledger,
		summarizer: summarizer,
		embedder:   embedder,
		templates:  templates,
		logger:     ensureLogger(logger),
		tokens:     newTiktokenCounter(),
		schema:     schema,
		schemaText: schemaText,
		allowlist:  allowlist,
	}, nil
}

// currentAllowlist returns the latest runtime allowlist, falling back to the process snapshot on loader failure.
func (s *Service) currentAllowlist() llm.StructuredModelAllowlist {
	if s == nil {
		return llm.StructuredModelAllowlist{}
	}
	allowlist, err := llm.LoadStructuredModelAllowlist()
	if err == nil && len(allowlist.Models) > 0 {
		return allowlist
	}
	return s.allowlist
}

// CreateTasks seeds ingest tasks after a successful structural run.
func (s *Service) CreateTasks(ctx context.Context, req CreateTasksRequest) error {
	if s == nil {
		return fmt.Errorf("service is nil")
	}
	return poststructural.SeedTasks(ctx, s.ledger, poststructural.TaskSeedRequest{
		ArtifactRef:  req.ArtifactRef,
		RunID:        req.RunID,
		VersionStart: req.VersionStart,
		BlockIDs:     req.BlockIDs,
		PackageIDs:   req.PackageIDs,
		ProjectIDs:   req.ProjectIDs,
	})
}

// Run executes enrichment for pending, structural_done, or degraded tasks.
func (s *Service) Run(ctx context.Context, req Request) (core.LLMRunReport, error) {
	if s == nil {
		return core.LLMRunReport{}, fmt.Errorf("service is nil")
	}
	if err := s.validateSummaryDependencies(); err != nil {
		return core.LLMRunReport{}, err
	}
	if req.ArtifactRef.ArtifactID == "" || req.VersionStart == 0 {
		return core.LLMRunReport{}, fmt.Errorf("artifact_ref or version_start is empty")
	}
	tasks, err := s.ledger.ListTasks(ctx, req.ArtifactRef, req.VersionStart, []core.IngestTaskStatus{
		core.IngestTaskPending,
		core.IngestTaskStructuralDone,
		core.IngestTaskDegraded,
	})
	if err != nil {
		return core.LLMRunReport{}, err
	}
	if len(tasks) == 0 {
		s.logger.Info("enrichment run skipped", "artifact_ref", req.ArtifactRef.String(), "run_id", req.RunID, "ingest_snapshot", req.VersionStart)
		return core.LLMRunReport{}, nil
	}
	s.logger.Info("enrichment run starting", "artifact_ref", req.ArtifactRef.String(), "run_id", req.RunID, "ingest_snapshot", req.VersionStart, "tasks", len(tasks))
	taskIDs := uniqueTaskIDs(tasks)

	blockInputs, err := s.storage.LoadBlockEnrichmentInputs(ctx, req.ArtifactRef, taskIDs, req.VersionStart)
	if err != nil {
		return core.LLMRunReport{}, err
	}
	packageInputs, err := s.storage.LoadPackageEnrichmentInputs(ctx, req.ArtifactRef, taskIDs, req.VersionStart)
	if err != nil {
		return core.LLMRunReport{}, err
	}
	projectInputs, err := s.storage.LoadProjectEnrichmentInputs(ctx, req.ArtifactRef, taskIDs, req.VersionStart)
	if err != nil {
		return core.LLMRunReport{}, err
	}
	artifactMetadata, _, err := s.storage.LoadArtifactMetadata(ctx, req.ArtifactRef)
	if err != nil {
		return core.LLMRunReport{}, err
	}

	taskByID := mapTasksByID(tasks)
	blockTaskIDs := mapKeySet(blockInputs)
	packageTaskIDs := mapKeySet(packageInputs)
	projectTaskIDs := mapKeySet(projectInputs)
	if err := verifyTaskCoverage(taskByID, blockTaskIDs, packageTaskIDs, projectTaskIDs); err != nil {
		return core.LLMRunReport{}, err
	}

	blockGroups, blockWorkByID := buildBlockGroups(blockInputs, blockTaskIDs)
	packageWorkByID := prefixWorkIDs(packageTaskIDs, "pkg:")

	workItems := make(map[string]*workItem)
	for _, group := range blockGroups {
		workItems[group.ID] = group
	}
	for id, input := range packageInputs {
		item := newContainerWorkItem("pkg:"+id, core.EnrichmentNodePackage, input)
		workItems[item.ID] = item
	}
	for id, input := range projectInputs {
		item := newContainerWorkItem("proj:"+id, core.EnrichmentNodeProject, input)
		if artifactMetadata.ArtifactRef.ArtifactID != "" {
			metaCopy := artifactMetadata
			item.RepoMetadata = &metaCopy
		}
		workItems[item.ID] = item
	}

	for _, item := range workItems {
		switch item.NodeType {
		case core.EnrichmentNodeBlock:
			assignBlockDependencies(item, blockWorkByID, blockTaskIDs)
		case core.EnrichmentNodePackage:
			assignPackageDependencies(item, blockWorkByID, blockTaskIDs, packageWorkByID, packageTaskIDs)
		case core.EnrichmentNodeProject:
			assignProjectDependencies(item, packageWorkByID, packageTaskIDs)
		}
	}

	externalSummaries, err := s.loadExternalSummaries(ctx, req.ArtifactRef, req.VersionStart, workItems, blockTaskIDs, packageTaskIDs)
	if err != nil {
		return core.LLMRunReport{}, err
	}

	previousSnapshot, err := s.storage.PreviousSnapshot(ctx, req.ArtifactRef, req.VersionStart)
	if err != nil {
		return core.LLMRunReport{}, err
	}

	runStartedAt := time.Now().UTC()
	budget := newBudgetState(req)
	counts, err := s.runScheduler(ctx, req, workItems, taskByID, externalSummaries, previousSnapshot, budget)
	if err != nil {
		return budget.report(), err
	}
	runEndedAt := time.Now().UTC()
	budget.recordRunOutcomes(req, len(workItems), counts, runEndedAt.Sub(runStartedAt), runEndedAt)
	fields := []any{
		"artifact_ref", req.ArtifactRef.String(),
		"run_id", req.RunID,
		"ingest_snapshot", req.VersionStart,
		"enrichment_targets", len(workItems),
		"summarized", counts.summarized,
		"enrichment_reused", counts.reused,
		"degraded", counts.degradedWrites,
		"summary_calls", budget.totals.SummaryCalls,
		"embedding_calls", budget.totals.EmbeddingCalls,
		"summary_failures", budget.totals.SummaryFailures,
		"embedding_failures", budget.totals.EmbeddingFailures,
		"invalid_summary_payloads", budget.totals.InvalidSummaryPayloads,
		"duration_ms", budget.totals.DurationMS,
		"estimated_cost_usd", budget.totals.Costs.EstimatedUSD,
		"provider_reported_cost_usd", budget.totals.Costs.ProviderReportedUSD,
		"reconciled_cost_usd", budget.totals.Costs.ReconciledUSD,
		"usage_input_tokens", budget.totals.Usage.InputTokens,
		"usage_output_tokens", budget.totals.Usage.OutputTokens,
		"usage_total_tokens", budget.totals.Usage.TotalTokens,
		"usage_cache_read_tokens", budget.totals.Usage.CacheReadTokens,
		"usage_cache_write_tokens", budget.totals.Usage.CacheWriteTokens,
		"usage_reasoning_tokens", budget.totals.Usage.ReasoningTokens,
	}
	fields = appendRunCompletionTelemetryFields(fields, "summary", budget.latestSummaryTelemetry)
	fields = appendRunCompletionTelemetryFields(fields, "embedding", budget.latestEmbeddingTelemetry)
	s.logger.Info("enrichment run completed", fields...)
	return budget.report(), nil
}

// validateSummaryDependencies verifies the dependencies required for summary-capable runs.
func (s *Service) validateSummaryDependencies() error {
	if s == nil {
		return fmt.Errorf("service is nil")
	}
	if s.summarizer == nil {
		return fmt.Errorf("summary enrichment port is nil")
	}
	if s.templates == nil {
		return fmt.Errorf("template store is nil")
	}
	return nil
}

// workItem groups tasks and dependencies for enrichment scheduling.
type workItem struct {
	ID                            string                  // ID is the scheduler identifier.
	NodeType                      core.EnrichmentNodeType // NodeType distinguishes block/package/project.
	BlockKind                     core.BlockKind          // BlockKind is the block kind for block groups.
	BlockIDs                      []string                // BlockIDs are members of an SCC group.
	Inputs                        []core.EnrichmentInput  // Inputs provide structural data.
	SummaryContextIDs             []string                // SummaryContextIDs is the canonical persisted merged internal summary-context selection.
	ChildContextIDs               []string                // ChildContextIDs captures selected internal child context used by prompts.
	DependencyContextIDs          []string                // DependencyContextIDs captures selected internal dependency context used by prompts.
	StdlibContextIDs              []string                // StdlibContextIDs captures selected stdlib external-doc context used by block prompts.
	ThirdPartyContextIDs          []string                // ThirdPartyContextIDs captures selected third-party external-doc context used by block prompts.
	CandidateChildContextIDs      []string                // CandidateChildContextIDs records raw structural child candidates before persisted selection is applied.
	CandidateDependencyContextIDs []string                // CandidateDependencyContextIDs records raw structural dependency candidates before persisted selection is applied.
	CandidateStdlibContextIDs     []string                // CandidateStdlibContextIDs records raw stdlib dependency candidates before persisted selection is applied.
	CandidateThirdPartyContextIDs []string                // CandidateThirdPartyContextIDs records raw third-party dependency candidates before persisted selection is applied.
	RepoMetadata                  *core.ArtifactMetadata  // RepoMetadata carries repo-level summary context for project work items.
	Deps                          []string                // Deps lists prerequisite work IDs.
}

// summaryContextIDs returns the canonical selected summary-context identifiers for one work item.
func (w *workItem) summaryContextIDs() []string {
	if w == nil {
		return nil
	}
	return uniqueSorted(w.SummaryContextIDs)
}

// budgetState tracks summary and embedding budgets for a single run.
type budgetState struct {
	mu                       sync.Mutex                // mu guards concurrent budget accounting during one run.
	summaryCalls             int                       // summaryCalls tracks completed summary calls.
	embedCalls               int                       // embedCalls tracks completed embedding calls.
	embedInputs              int                       // embedInputs tracks total embedding inputs.
	summaryLimit             int                       // summaryLimit caps summary calls when set.
	embedLimit               int                       // embedLimit caps embedding calls when set.
	embedInputMax            int                       // embedInputMax caps total embedding inputs when set.
	totals                   core.RunCostTotals        // totals aggregates provider usage and cost for the run.
	calls                    []core.LLMCallRecord      // calls captures successful provider calls observed during the run.
	callSeq                  int                       // callSeq produces stable per-run call keys.
	latestSummaryTelemetry   core.LLMResponseTelemetry // latestSummaryTelemetry keeps the latest successful summary-call metadata for run-complete logs.
	latestEmbeddingTelemetry core.LLMResponseTelemetry // latestEmbeddingTelemetry keeps the latest successful embedding-call metadata for run-complete logs.
}

// runOutcomeCounts tracks how one enrichment run finished across work items.
type runOutcomeCounts struct {
	summarized     int // summarized counts fresh summary-producing work items.
	reused         int // reused counts prior-snapshot work items that did not need fresh LLM output.
	degradedWrites int // degradedWrites counts fresh writes that completed without a structured summary.
}

// completionProgress captures one operator-visible completion count.
type completionProgress struct {
	Completed int // Completed is the number of finished work items or tasks.
	Total     int // Total is the total number of work items or tasks in the run.
}

// runTaskState guards task metadata updates during one concurrent enrichment run.
type runTaskState struct {
	mu    sync.Mutex
	tasks map[string]core.IngestTask
}

// schedulerJob captures one ready work item plus the compact context snapshot it needs.
type schedulerJob struct {
	id               string
	item             *workItem
	completedContext map[string]string
	externalContext  map[string]string
	progress         completionProgress
	previousSnapshot int64
}

// taskPersistenceMode describes how one completed work item should update its tracked tasks.
type taskPersistenceMode string

const (
	// taskPersistenceNone means the completed work item has no task mutation to apply.
	taskPersistenceNone taskPersistenceMode = ""
	// taskPersistenceEnriched marks task rows enriched after a successful or reused persistence write.
	taskPersistenceEnriched taskPersistenceMode = "enriched"
	// taskPersistenceDegraded marks task rows degraded after a structured-summary fallback.
	taskPersistenceDegraded taskPersistenceMode = "degraded"
	// taskPersistenceFailed marks task rows failed after a fatal work-item error.
	taskPersistenceFailed taskPersistenceMode = "failed"
)

// taskPersistencePlan captures the task mutation side effects for one completed work item.
type taskPersistencePlan struct {
	mode         taskPersistenceMode
	ids          []string
	digest       string
	errorMessage string
	attempts     map[string]int
	now          time.Time
}

// empty reports whether the plan has no task updates to apply.
func (p taskPersistencePlan) empty() bool {
	return p.mode == taskPersistenceNone || len(p.ids) == 0
}

// persistencePlan captures the serialized write side effects for one work item.
type persistencePlan struct {
	updates        []core.EnrichmentUpdate
	nodeType       core.EnrichmentNodeType
	nodeID         string
	onSuccess      taskPersistencePlan
	onWriteFailure taskPersistencePlan
	logIDs         []string
	logSummary     string
}

// empty reports whether the plan has no persistence side effects to apply.
func (p persistencePlan) empty() bool {
	return len(p.updates) == 0 && p.onSuccess.empty() && p.onWriteFailure.empty()
}

// schedulerResult reports one computed work item back to the dispatcher before persistence.
type schedulerResult struct {
	id        string
	item      *workItem
	progress  completionProgress
	summaries map[string]string
	source    string
	persist   persistencePlan
	runErr    error
	err       error
}

// schedulerPersistedResult reports one persisted work item back to the dispatcher.
type schedulerPersistedResult struct {
	result schedulerResult
	err    error
}

// task returns one tracked task snapshot.
func (r *runTaskState) task(id string) (core.IngestTask, bool) {
	if r == nil {
		return core.IngestTask{}, false
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	task, ok := r.tasks[id]
	return task, ok
}

// storeTask writes one updated task snapshot back into the run-local map.
func (r *runTaskState) storeTask(task core.IngestTask) {
	if r == nil || strings.TrimSpace(task.TargetID) == "" {
		return
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	r.tasks[task.TargetID] = task
}

// mark records one status transition for the provided task IDs.
func (r *runTaskState) mark(ctx context.Context, ledger ports.LedgerPort, ids []string, status core.IngestTaskStatus, digest string, errorMessage string, now time.Time) error {
	if r == nil {
		return fmt.Errorf("run task state is nil")
	}
	if ledger == nil {
		return fmt.Errorf("ledger is nil")
	}
	for _, id := range ids {
		task, ok := r.task(id)
		if !ok {
			return fmt.Errorf("task not found for %s", id)
		}
		update := core.IngestTaskUpdate{
			ArtifactRef:  task.ArtifactRef,
			TargetID:     task.TargetID,
			VersionStart: task.VersionStart,
			Status:       status,
			Attempts:     task.Attempts + 1,
			Error:        errorMessage,
			InputDigest:  digest,
			UpdatedAt:    now,
		}
		if err := ledger.UpdateTask(ctx, update); err != nil {
			return err
		}
		task.Status = status
		task.Attempts = update.Attempts
		task.Error = errorMessage
		task.InputDigest = digest
		task.UpdatedAt = now
		r.storeTask(task)
	}
	return nil
}

// failureTaskPlan builds one failed-task persistence plan from the current in-run task state.
func failureTaskPlan(tasks *runTaskState, ids []string, err error, now time.Time) taskPersistencePlan {
	if tasks == nil || len(ids) == 0 || err == nil {
		return taskPersistencePlan{}
	}
	attempts := make(map[string]int, len(ids))
	plannedIDs := make([]string, 0, len(ids))
	for _, id := range ids {
		task, ok := tasks.task(id)
		if !ok {
			continue
		}
		attempts[id] = task.Attempts + 1
		plannedIDs = append(plannedIDs, id)
	}
	if len(plannedIDs) == 0 {
		return taskPersistencePlan{}
	}
	return taskPersistencePlan{
		mode:         taskPersistenceFailed,
		ids:          plannedIDs,
		errorMessage: err.Error(),
		attempts:     attempts,
		now:          now,
	}
}

// add records one work-item completion source into the aggregate counts.
func (c *runOutcomeCounts) add(source string) {
	switch strings.TrimSpace(source) {
	case enrichmentSummarySource:
		c.summarized++
	case enrichmentReusedSource:
		c.reused++
	case enrichmentSummaryDegradedSource:
		c.degradedWrites++
	}
}

// newBudgetState initializes budget tracking from the request.
func newBudgetState(req Request) *budgetState {
	return &budgetState{
		summaryLimit:  req.SummaryBudgetCalls,
		embedLimit:    req.EmbeddingBudgetCalls,
		embedInputMax: req.EmbeddingBudgetInputs,
	}
}

// chargeSummary records a summary call against the budget.
func (b *budgetState) chargeSummary() error {
	if b == nil {
		return nil
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.summaryLimit > 0 && b.summaryCalls >= b.summaryLimit {
		return fmt.Errorf("summary call budget exceeded: used %d of %d summary calls; increase enrichment.budget_calls or reduce enrichment.retry_max", b.summaryCalls, b.summaryLimit)
	}
	b.summaryCalls++
	return nil
}

// chargeEmbedding records an embedding call against the budget.
func (b *budgetState) chargeEmbedding(inputs int) error {
	if b == nil {
		return nil
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.embedLimit > 0 && b.embedCalls >= b.embedLimit {
		return fmt.Errorf("embedding budget exceeded")
	}
	if b.embedInputMax > 0 && b.embedInputs+inputs > b.embedInputMax {
		return fmt.Errorf("embedding input budget exceeded")
	}
	b.embedCalls++
	b.embedInputs += inputs
	return nil
}

// report returns the latest-run totals plus the successful provider call records observed during the run.
func (b *budgetState) report() core.LLMRunReport {
	if b == nil {
		return core.LLMRunReport{}
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	report := core.LLMRunReport{
		LatestRun: b.totals,
	}
	if len(b.calls) > 0 {
		report.Calls = append([]core.LLMCallRecord(nil), b.calls...)
	}
	return report
}

// recordSummaryCall records one successful summary call with aggregate totals and a stable call record.
func (b *budgetState) recordSummaryCall(req Request, telemetry core.LLMResponseTelemetry, nodeType core.EnrichmentNodeType, targetIDs []string, now time.Time) {
	if b == nil || !telemetry.HasData() {
		return
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	b.totals.AddSummaryCall(req.RunID, telemetry, now)
	b.latestSummaryTelemetry = telemetry
	b.recordCall(req, core.LLMOperationSummary, telemetry, nodeType, targetIDs, now)
}

// recordEmbeddingCall records one successful embedding call with aggregate totals and a stable call record.
func (b *budgetState) recordEmbeddingCall(req Request, telemetry core.LLMResponseTelemetry, nodeType core.EnrichmentNodeType, targetIDs []string, now time.Time) {
	if b == nil || !telemetry.HasData() {
		return
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	b.totals.AddEmbeddingCall(req.RunID, telemetry, now)
	b.latestEmbeddingTelemetry = telemetry
	b.recordCall(req, core.LLMOperationEmbedding, telemetry, nodeType, targetIDs, now)
}

// recordSummaryFailure records one failed summary attempt for the latest run.
func (b *budgetState) recordSummaryFailure(req Request, now time.Time) {
	if b == nil {
		return
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	b.totals.AddSummaryFailure(req.RunID, now)
}

// recordEmbeddingFailure records one failed embedding attempt for the latest run.
func (b *budgetState) recordEmbeddingFailure(req Request, now time.Time) {
	if b == nil {
		return
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	b.totals.AddEmbeddingFailure(req.RunID, now)
}

// recordInvalidSummaryPayload records one invalid structured-summary response for the latest run.
func (b *budgetState) recordInvalidSummaryPayload(req Request, now time.Time) {
	if b == nil {
		return
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	b.totals.AddInvalidSummaryPayload(req.RunID, now)
}

// recordRunOutcomes records aggregate run counts and duration for the latest run.
func (b *budgetState) recordRunOutcomes(req Request, targets int, counts runOutcomeCounts, duration time.Duration, now time.Time) {
	if b == nil {
		return
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	b.totals.SetRunOutcomes(req.RunID, targets, counts.summarized, counts.reused, counts.degradedWrites, duration, now)
}

// appendRunCompletionTelemetryFields appends stable provider/model/pricing metadata for one run-complete log.
func appendRunCompletionTelemetryFields(fields []any, prefix string, telemetry core.LLMResponseTelemetry) []any {
	prefix = strings.TrimSpace(prefix)
	if prefix == "" || !telemetry.HasData() {
		return fields
	}
	if value := strings.TrimSpace(telemetry.ProviderType); value != "" {
		fields = append(fields, prefix+"_provider_type", value)
	}
	if value := strings.TrimSpace(telemetry.ProviderRef); value != "" {
		fields = append(fields, prefix+"_provider_ref", value)
	}
	if value := strings.TrimSpace(telemetry.ModelRequested); value != "" {
		fields = append(fields, prefix+"_model_requested", value)
	}
	if value := strings.TrimSpace(telemetry.ModelReported); value != "" {
		fields = append(fields, prefix+"_model_reported", value)
	}
	if telemetry.CostSource != "" {
		fields = append(fields, prefix+"_cost_source", telemetry.CostSource)
	}
	if value := strings.TrimSpace(telemetry.PricingMode); value != "" {
		fields = append(fields, prefix+"_pricing_mode", value)
	}
	if value := strings.TrimSpace(telemetry.PricingVersion); value != "" {
		fields = append(fields, prefix+"_pricing_version", value)
	}
	return fields
}

// recordCall appends one successful provider call record to the run report.
func (b *budgetState) recordCall(req Request, operation core.LLMOperation, telemetry core.LLMResponseTelemetry, nodeType core.EnrichmentNodeType, targetIDs []string, now time.Time) {
	if b == nil || !telemetry.HasData() {
		return
	}
	b.callSeq++
	b.calls = append(b.calls, core.LLMCallRecord{
		CallKey:            buildLLMCallKey(req.RunID, operation, b.callSeq),
		ArtifactRef:        req.ArtifactRef,
		RunID:              req.RunID,
		Operation:          operation,
		ProviderType:       strings.TrimSpace(telemetry.ProviderType),
		ProviderRef:        strings.TrimSpace(telemetry.ProviderRef),
		ModelRequested:     strings.TrimSpace(telemetry.ModelRequested),
		ModelReported:      strings.TrimSpace(telemetry.ModelReported),
		RequestID:          strings.TrimSpace(telemetry.RequestID),
		OperationTelemetry: telemetry,
		TargetNodeType:     nodeType,
		TargetIDs:          append([]string(nil), targetIDs...),
		RecordedAt:         now,
	})
}

// buildLLMCallKey returns one stable per-run call identifier.
func buildLLMCallKey(runID string, operation core.LLMOperation, seq int) string {
	prefix := strings.TrimSpace(runID)
	if prefix == "" {
		prefix = "run"
	}
	return fmt.Sprintf("%s:%s:%04d", prefix, operation, seq)
}

// logLLMCall records one successful provider call with normalized cost and usage fields.
func (s *Service) logLLMCall(req Request, operation core.LLMOperation, telemetry core.LLMResponseTelemetry, nodeType core.EnrichmentNodeType, targetIDs []string, now time.Time) {
	if s == nil || s.logger == nil || !telemetry.HasData() {
		return
	}
	s.logger.Info(
		"llm call completed",
		"artifact_ref", req.ArtifactRef.String(),
		"run_id", req.RunID,
		"operation", operation,
		"provider_type", strings.TrimSpace(telemetry.ProviderType),
		"provider_ref", strings.TrimSpace(telemetry.ProviderRef),
		"model_requested", strings.TrimSpace(telemetry.ModelRequested),
		"model_reported", strings.TrimSpace(telemetry.ModelReported),
		"request_id", strings.TrimSpace(telemetry.RequestID),
		"target_node_type", nodeType,
		"target_ids", strings.Join(targetIDs, ","),
		"cost_source", telemetry.CostSource,
		"estimated_cost_usd", telemetry.Costs.EstimatedUSD,
		"provider_reported_cost_usd", telemetry.Costs.ProviderReportedUSD,
		"reconciled_cost_usd", telemetry.Costs.ReconciledUSD,
		"usage_input_tokens", telemetry.Usage.InputTokens,
		"usage_output_tokens", telemetry.Usage.OutputTokens,
		"usage_total_tokens", telemetry.Usage.TotalTokens,
		"usage_cache_read_tokens", telemetry.Usage.CacheReadTokens,
		"usage_cache_write_tokens", telemetry.Usage.CacheWriteTokens,
		"usage_reasoning_tokens", telemetry.Usage.ReasoningTokens,
		"recorded_at", now,
	)
}

// newContainerWorkItem builds a work item for a package or project.
func newContainerWorkItem(id string, nodeType core.EnrichmentNodeType, input core.EnrichmentInput) *workItem {
	rawChildContextIDs := uniqueSorted(input.ChildIDs)
	rawDependencyContextIDs := uniqueSorted(input.DepsPackage)
	summaryContextIDs := uniqueSorted(input.SummaryChildContextIDs)
	selectedChildContextIDs := uniqueSorted(input.SummaryChildContextIDs)
	return &workItem{
		ID:                            id,
		NodeType:                      nodeType,
		Inputs:                        []core.EnrichmentInput{input},
		SummaryContextIDs:             summaryContextIDs,
		ChildContextIDs:               selectedChildContextIDs,
		CandidateChildContextIDs:      rawChildContextIDs,
		CandidateDependencyContextIDs: rawDependencyContextIDs,
	}
}

// buildBlockGroups groups block inputs into SCC work items based on structural SCC IDs.
func buildBlockGroups(inputs map[string]core.EnrichmentInput, taskIDs map[string]struct{}) ([]*workItem, map[string]string) {
	groups := make(map[string]*workItem)
	blockToWork := make(map[string]string)
	parentByID := buildParentByID(inputs)
	depGraph := buildProjectDepGraph(inputs, taskIDs)
	ancestorCache := make(map[string]map[string]struct{}, len(inputs))
	for id, input := range inputs {
		if _, ok := taskIDs[id]; !ok {
			continue
		}
		sccID := strings.TrimSpace(input.SCCID)
		if sccID == "" {
			sccID = "solo:" + id
		}
		workID := "scc:" + sccID
		group := groups[workID]
		if group == nil {
			group = &workItem{
				ID:       workID,
				NodeType: core.EnrichmentNodeBlock,
			}
			groups[workID] = group
		}
		group.BlockIDs = append(group.BlockIDs, id)
		group.Inputs = append(group.Inputs, input)
		blockToWork[id] = workID
	}
	list := make([]*workItem, 0, len(groups))
	for _, group := range groups {
		sort.Slice(group.Inputs, func(i, j int) bool {
			return group.Inputs[i].ID < group.Inputs[j].ID
		})
		sort.Strings(group.BlockIDs)
		group.BlockKind = resolveGroupBlockKind(group.Inputs)
		candidateChildren, candidateDeps := buildGroupContextSets(group.Inputs, blockToWork, taskIDs, group.ID, parentByID, depGraph, ancestorCache)
		group.SummaryContextIDs = selectedSummaryContextIDs(group.Inputs)
		group.ChildContextIDs = collectSelectedContextIDs(group.Inputs, func(input core.EnrichmentInput) []string {
			return input.SummaryChildContextIDs
		})
		group.DependencyContextIDs = collectSelectedContextIDs(group.Inputs, func(input core.EnrichmentInput) []string {
			return input.SummaryDepProjectIDs
		})
		group.StdlibContextIDs = collectSelectedContextIDs(group.Inputs, func(input core.EnrichmentInput) []string {
			return input.SummaryDepStdlibIDs
		})
		group.ThirdPartyContextIDs = collectSelectedContextIDs(group.Inputs, func(input core.EnrichmentInput) []string {
			return input.SummaryDepThirdPartyIDs
		})
		candidateExternalDeps := collectDependencySets(group.Inputs)
		group.CandidateChildContextIDs = candidateChildren
		group.CandidateDependencyContextIDs = candidateDeps
		group.CandidateStdlibContextIDs = mapKeysSorted(candidateExternalDeps.Stdlib)
		group.CandidateThirdPartyContextIDs = mapKeysSorted(candidateExternalDeps.ThirdParty)
		list = append(list, group)
	}
	return list, blockToWork
}

// selectedSummaryContextIDs returns the stable persisted internal summary-context IDs from one input group.
func selectedSummaryContextIDs(inputs []core.EnrichmentInput) []string {
	return collectSelectedContextIDs(inputs, func(input core.EnrichmentInput) []string {
		return input.SummaryContextIDs
	})
}

// collectSelectedContextIDs returns one stable merged split-context selection from grouped enrichment inputs.
func collectSelectedContextIDs(inputs []core.EnrichmentInput, selector func(core.EnrichmentInput) []string) []string {
	selected := make([]string, 0)
	for _, input := range inputs {
		selected = append(selected, selector(input)...)
	}
	return uniqueSorted(selected)
}

// assignBlockDependencies populates prerequisites for a block work item.
func assignBlockDependencies(item *workItem, blockWorkByID map[string]string, taskIDs map[string]struct{}) {
	if item == nil {
		return
	}
	deps := make(map[string]struct{})
	for _, id := range item.summaryContextIDs() {
		if _, ok := taskIDs[id]; !ok {
			continue
		}
		if workID := blockWorkByID[id]; workID != "" && workID != item.ID {
			deps[workID] = struct{}{}
		}
	}
	item.Deps = mapKeysSorted(deps)
}

// assignPackageDependencies populates prerequisites for package work items across child blocks and direct package deps.
func assignPackageDependencies(item *workItem, blockWorkByID map[string]string, blockTaskIDs map[string]struct{}, packageWorkByID map[string]string, packageTaskIDs map[string]struct{}) {
	if item == nil || len(item.Inputs) == 0 {
		return
	}
	deps := make(map[string]struct{})
	for _, contextID := range item.summaryContextIDs() {
		if _, ok := blockTaskIDs[contextID]; ok {
			if workID := blockWorkByID[contextID]; workID != "" && workID != item.ID {
				deps[workID] = struct{}{}
			}
			continue
		}
		if _, ok := packageTaskIDs[contextID]; ok {
			if workID := packageWorkByID[contextID]; workID != "" && workID != item.ID {
				deps[workID] = struct{}{}
			}
		}
	}
	item.Deps = mapKeysSorted(deps)
}

// assignProjectDependencies populates prerequisites for project work items from direct package children.
func assignProjectDependencies(item *workItem, packageWorkByID map[string]string, packageTaskIDs map[string]struct{}) {
	if item == nil || len(item.Inputs) == 0 {
		return
	}
	deps := make(map[string]struct{})
	for _, contextID := range item.summaryContextIDs() {
		if _, ok := packageTaskIDs[contextID]; !ok {
			continue
		}
		if workID := packageWorkByID[contextID]; workID != "" && workID != item.ID {
			deps[workID] = struct{}{}
		}
	}
	item.Deps = mapKeysSorted(deps)
}

// loadExternalSummaries preloads summaries for context IDs outside the task set.
func (s *Service) loadExternalSummaries(ctx context.Context, repoRef core.ArtifactRef, snapshot int64, workItems map[string]*workItem, blockTaskIDs, packageTaskIDs map[string]struct{}) (map[string]string, error) {
	blockIDs := make(map[string]struct{})
	packageIDs := make(map[string]struct{})
	for _, item := range workItems {
		switch item.NodeType {
		case core.EnrichmentNodeBlock:
			for _, id := range item.summaryContextIDs() {
				if _, ok := blockTaskIDs[id]; ok {
					continue
				}
				blockIDs[id] = struct{}{}
			}
		case core.EnrichmentNodePackage:
			for _, id := range item.ChildContextIDs {
				if _, ok := blockTaskIDs[id]; ok {
					continue
				}
				blockIDs[id] = struct{}{}
			}
			for _, id := range item.DependencyContextIDs {
				if _, ok := packageTaskIDs[id]; ok {
					continue
				}
				packageIDs[id] = struct{}{}
			}
		case core.EnrichmentNodeProject:
			for _, id := range item.ChildContextIDs {
				if _, ok := packageTaskIDs[id]; ok {
					continue
				}
				packageIDs[id] = struct{}{}
			}
			for _, id := range item.DependencyContextIDs {
				if _, ok := packageTaskIDs[id]; ok {
					continue
				}
				packageIDs[id] = struct{}{}
			}
		}
	}
	external := make(map[string]string)
	if len(blockIDs) > 0 {
		ids := mapKeys(blockIDs)
		snapshots, err := s.storage.LookupEnrichmentSnapshots(ctx, repoRef, ids, snapshot, core.EnrichmentNodeBlock)
		if err != nil {
			return nil, err
		}
		for id, snap := range snapshots {
			external[id] = snap.Summary
		}
	}
	if len(packageIDs) > 0 {
		ids := mapKeys(packageIDs)
		snapshots, err := s.storage.LookupEnrichmentSnapshots(ctx, repoRef, ids, snapshot, core.EnrichmentNodePackage)
		if err != nil {
			return nil, err
		}
		for id, snap := range snapshots {
			external[id] = snap.Summary
		}
	}
	return external, nil
}

// runScheduler performs dependency-ready enrichment until completion.
func (s *Service) runScheduler(ctx context.Context, req Request, workItems map[string]*workItem, tasks map[string]core.IngestTask, externalSummaries map[string]string, previousSnapshot int64, budget *budgetState) (runOutcomeCounts, error) {
	var counts runOutcomeCounts
	total := len(workItems)
	if total > 0 {
		s.reportProgress(req, core.ProgressUpdate{
			Phase:     core.ProgressPhaseEnrichment,
			Completed: 0,
			Total:     total,
			Message:   fmt.Sprintf("%s 0/%d", core.ProgressPhaseEnrichment, total),
		})
	}
	depCounts := make(map[string]int)
	dependents := make(map[string][]string)
	for id, item := range workItems {
		depCounts[id] = len(item.Deps)
		for _, dep := range item.Deps {
			dependents[dep] = append(dependents[dep], id)
		}
	}
	ready := make([]string, 0)
	for id, count := range depCounts {
		if count == 0 {
			ready = append(ready, id)
		}
	}
	sort.Strings(ready)

	taskState := &runTaskState{tasks: tasks}
	workerCount := defaultEnrichmentWorkerCount(total)
	runCtx, cancel := context.WithCancel(ctx)
	defer cancel()
	jobs := make(chan schedulerJob)
	results := make(chan schedulerResult, workerCount)
	persistJobs := make(chan schedulerResult, workerCount)
	persisted := make(chan schedulerPersistedResult, workerCount)
	var workers sync.WaitGroup
	for i := 0; i < workerCount; i++ {
		workers.Add(1)
		go func() {
			defer workers.Done()
			for job := range jobs {
				result, err := s.processItem(runCtx, req, job.item, taskState, job.completedContext, job.externalContext, job.progress, job.previousSnapshot, budget)
				result.id = job.id
				result.item = job.item
				result.progress = job.progress
				select {
				case results <- schedulerResult{
					id:        result.id,
					item:      result.item,
					progress:  result.progress,
					summaries: result.summaries,
					source:    result.source,
					persist:   result.persist,
					runErr:    result.runErr,
					err:       err,
				}:
				case <-runCtx.Done():
					return
				}
			}
		}()
	}
	defer func() {
		close(jobs)
		workers.Wait()
	}()
	var persistence sync.WaitGroup
	persistence.Add(1)
	go func() {
		defer persistence.Done()
		for result := range persistJobs {
			err := s.persistWorkResult(runCtx, req, result, taskState)
			select {
			case persisted <- schedulerPersistedResult{result: result, err: err}:
			case <-runCtx.Done():
				return
			}
		}
	}()
	defer func() {
		close(persistJobs)
		persistence.Wait()
	}()

	completed := make(map[string]string)
	processed := make(map[string]struct{}, total)
	inFlight := 0
	persisting := 0
	completedCount := 0
	for completedCount < total {
		for inFlight < workerCount && len(ready) > 0 {
			currentID := ready[0]
			ready = ready[1:]
			item := workItems[currentID]
			if item == nil {
				continue
			}
			contextIDs := dispatchContextIDs(item)
			progress := completionProgress{Completed: completedCount + inFlight + 1, Total: total}
			job := schedulerJob{
				id:               currentID,
				item:             item,
				completedContext: availableContextMap(contextIDs, completed),
				externalContext:  availableContextMap(contextIDs, externalSummaries),
				progress:         progress,
				previousSnapshot: previousSnapshot,
			}
			select {
			case jobs <- job:
				inFlight++
			case <-runCtx.Done():
				return counts, runCtx.Err()
			}
		}
		if inFlight == 0 && persisting == 0 {
			break
		}
		select {
		case result := <-results:
			inFlight--
			if result.err != nil {
				cancel()
				return counts, result.err
			}
			if result.runErr != nil && result.persist.empty() {
				cancel()
				return counts, result.runErr
			}
			select {
			case persistJobs <- result:
				persisting++
			case <-runCtx.Done():
				return counts, runCtx.Err()
			}
		case ack := <-persisted:
			persisting--
			if ack.err != nil {
				cancel()
				return counts, ack.err
			}
			if ack.result.runErr != nil {
				cancel()
				return counts, ack.result.runErr
			}
			processed[ack.result.id] = struct{}{}
			completedCount++
			counts.add(ack.result.source)
			s.reportProgress(req, core.ProgressUpdate{
				Phase:     core.ProgressPhaseEnrichment,
				Completed: completedCount,
				Total:     total,
				Message:   fmt.Sprintf("%s %d/%d", core.ProgressPhaseEnrichment, completedCount, total),
			})
			for id, summary := range ack.result.summaries {
				completed[id] = summary
			}
			for _, dependent := range dependents[ack.result.id] {
				depCounts[dependent]--
				if depCounts[dependent] == 0 {
					ready = append(ready, dependent)
				}
			}
			sort.Strings(ready)
		case <-runCtx.Done():
			return counts, runCtx.Err()
		}
	}
	if completedCount != total {
		stalled := unprocessedWorkItems(workItems, processed)
		stalledErr := fmt.Errorf("enrichment scheduler stalled: completed %d of %d work items", completedCount, total)
		for _, item := range stalled {
			if item == nil {
				continue
			}
			unresolved := missingDeps(item.Deps, processed)
			message := "enrichment stalled; unresolved deps"
			if len(unresolved) > 0 {
				message = fmt.Sprintf("%s: %s", message, strings.Join(unresolved, ", "))
			}
			itemErr := fmt.Errorf("%s", message)
			switch item.NodeType {
			case core.EnrichmentNodeBlock:
				_ = s.markGroupFailed(ctx, item.BlockIDs, taskState, itemErr)
			case core.EnrichmentNodePackage, core.EnrichmentNodeProject:
				if len(item.Inputs) == 0 {
					continue
				}
				task, _ := taskState.task(item.Inputs[0].ID)
				_ = s.markTaskFailed(ctx, item.Inputs[0].ID, taskState, task.Attempts+1, itemErr)
			}
		}
		return counts, stalledErr
	}
	return counts, nil
}

// defaultEnrichmentWorkerCount returns the automatic in-flight work cap for one repo run.
func defaultEnrichmentWorkerCount(total int) int {
	if total <= 1 {
		return total
	}
	workers := runtime.GOMAXPROCS(0) * 8
	if workers < 8 {
		workers = 8
	}
	if workers > 32 {
		workers = 32
	}
	if total < workers {
		return total
	}
	return workers
}

// dispatchContextIDs returns the union of selected summary inputs needed by one work item.
func dispatchContextIDs(item *workItem) []string {
	if item == nil {
		return nil
	}
	contextIDs := make([]string, 0, len(item.summaryContextIDs())+len(item.ChildContextIDs))
	contextIDs = append(contextIDs, item.summaryContextIDs()...)
	contextIDs = append(contextIDs, item.ChildContextIDs...)
	return uniqueSorted(contextIDs)
}

// processItem summarizes a single work item and prepares one serialized persistence plan.
func (s *Service) processItem(ctx context.Context, req Request, item *workItem, tasks *runTaskState, completed, external map[string]string, progress completionProgress, previousSnapshot int64, budget *budgetState) (schedulerResult, error) {
	if item == nil {
		return schedulerResult{}, fmt.Errorf("work item is nil")
	}
	summaryContextIDs := item.summaryContextIDs()
	context := buildContextMap(summaryContextIDs, completed, external)
	childContext := buildContextMap(item.ChildContextIDs, completed, external)
	s.logContextSelection(req, item, completed, external, context)
	switch item.NodeType {
	case core.EnrichmentNodeBlock:
		return s.processBlockGroup(ctx, req, item, tasks, context, summaryContextIDs, progress, previousSnapshot, budget)
	case core.EnrichmentNodePackage, core.EnrichmentNodeProject:
		return s.processContainer(ctx, req, item, tasks, context, childContext, summaryContextIDs, progress, previousSnapshot, budget)
	default:
		return schedulerResult{}, fmt.Errorf("unsupported node type: %s", item.NodeType)
	}
}

// processBlockGroup summarizes a block SCC group and prepares serialized persistence updates.
func (s *Service) processBlockGroup(ctx context.Context, req Request, item *workItem, tasks *runTaskState, context map[string]string, summaryContextIDs []string, progress completionProgress, previousSnapshot int64, budget *budgetState) (schedulerResult, error) {
	content, externalDocstrings := groupContentAndDocs(item.Inputs)
	docstring := groupDocstrings(item.Inputs)
	selectedDeps := dependencySetsFromIDs(item.StdlibContextIDs, item.ThirdPartyContextIDs)
	promptResult, err := s.buildBlockPromptWithBudget(ctx, req, item, content, docstring, context, externalDocstrings, selectedDeps)
	if err != nil {
		now := time.Now().UTC()
		return schedulerResult{
			id:       item.ID,
			item:     item,
			progress: progress,
			runErr:   err,
			persist: persistencePlan{
				onSuccess: failureTaskPlan(tasks, item.BlockIDs, err, now),
			},
		}, nil
	}
	s.logger.Debug(
		"enrichment block prompt context prepared",
		"artifact_ref", req.ArtifactRef.String(),
		"run_id", req.RunID,
		"work_id", item.ID,
		"block_kind", item.BlockKind,
		"selected_summary_context_ids", len(summaryContextIDs),
		"digest_context_ids", len(context),
		"version_context_ids", len(blockVersionContext(item.Inputs)),
		"candidate_external_doc_stdlib_ids", len(item.CandidateStdlibContextIDs),
		"candidate_external_doc_third_party_ids", len(item.CandidateThirdPartyContextIDs),
		"selected_external_doc_stdlib_ids", len(item.StdlibContextIDs),
		"selected_external_doc_third_party_ids", len(item.ThirdPartyContextIDs),
		"loaded_external_doc_stdlib_ids", countPromptContextMatches(promptResult.ExternalDocs, selectedDeps.Stdlib),
		"loaded_external_doc_third_party_ids", countPromptContextMatches(promptResult.ExternalDocs, selectedDeps.ThirdParty),
		"loaded_external_doc_ids", len(promptResult.ExternalDocs),
	)
	templateName := string(item.BlockKind)
	digest, err := InputDigest(core.EnrichmentNodeBlock, item.BlockKind, templateName, content, docstring, context, promptResult.ExternalDocs, blockVersionContext(item.Inputs))
	if err != nil {
		return schedulerResult{}, err
	}
	shouldCopy, err := s.shouldCopyForward(ctx, item.BlockIDs, tasks, digest, previousSnapshot)
	if err != nil {
		return schedulerResult{}, err
	}
	now := time.Now().UTC()
	if shouldCopy {
		return s.copyForwardBlocks(ctx, req, item, tasks, digest, summaryContextIDs, progress, previousSnapshot, now)
	}

	summary, payloadAccuracy, payloadCompleteness, importantComments, summaryEmbedding, contentEmbeddings, docstringEmbeddings, err := s.summarizeBlocks(ctx, req, promptResult.Prompt, item, budget)
	if err != nil {
		if isStructuredSummaryFailure(err) {
			return s.degradeBlockGroup(ctx, req, item, tasks, digest, summaryContextIDs, progress, err, now, budget)
		}
		return schedulerResult{
			id:       item.ID,
			item:     item,
			progress: progress,
			runErr:   err,
			persist: persistencePlan{
				onSuccess: failureTaskPlan(tasks, item.BlockIDs, err, now),
			},
		}, nil
	}
	payloadAccuracy, payloadCompleteness = enforceDocstringEvaluation(docstring, payloadAccuracy, payloadCompleteness)
	importantComments = filterImportantCommentsBySource(importantComments, content, docstring)
	commentTypes := importantCommentTypes(importantComments)
	updates := make([]core.EnrichmentUpdate, 0, len(item.Inputs))
	summaryByID := make(map[string]string, len(item.Inputs))
	for i, input := range item.Inputs {
		summaryByID[input.ID] = summary
		docAccuracy, docCompleteness := enforceDocstringEvaluation(input.Docstring, payloadAccuracy, payloadCompleteness)
		update := core.EnrichmentUpdate{
			ArtifactRef:           req.ArtifactRef,
			ID:                    input.ID,
			NodeType:              core.EnrichmentNodeBlock,
			VersionStart:          req.VersionStart,
			Summary:               summary,
			SummaryEmbedding:      summaryEmbedding,
			ContentEmbedding:      contentEmbeddings[i],
			DocstringEmbedding:    docstringEmbeddings[i],
			SummaryContextIDs:     summaryContextIDs,
			DocstringAccuracy:     docAccuracy,
			DocstringCompleteness: docCompleteness,
			ImportantComments:     importantComments,
			ImportantCommentTypes: commentTypes,
			Enriched:              true,
			EnrichedAt:            now,
			EnrichmentModel:       enrichmentModel(req),
			EnrichmentRunID:       req.RunID,
		}
		updates = append(updates, update)
	}
	return schedulerResult{
		id:        item.ID,
		item:      item,
		progress:  progress,
		summaries: summaryByID,
		source:    enrichmentSummarySource,
		persist: persistencePlan{
			updates:        updates,
			nodeType:       item.NodeType,
			nodeID:         strings.Join(item.BlockIDs, ","),
			onSuccess:      taskPersistencePlan{mode: taskPersistenceEnriched, ids: append([]string(nil), item.BlockIDs...), digest: digest, now: now},
			onWriteFailure: failureTaskPlan(tasks, item.BlockIDs, fmt.Errorf("write enrichment failed"), now),
			logIDs:         append([]string(nil), item.BlockIDs...),
			logSummary:     summary,
		},
	}, nil
}

// processContainer summarizes a package/project and prepares serialized persistence updates.
func (s *Service) processContainer(ctx context.Context, req Request, item *workItem, tasks *runTaskState, context map[string]string, childContext map[string]string, summaryContextIDs []string, progress completionProgress, previousSnapshot int64, budget *budgetState) (schedulerResult, error) {
	if len(item.Inputs) != 1 {
		return schedulerResult{}, fmt.Errorf("container work item missing input")
	}
	input := item.Inputs[0]
	projectDocs := projectPromptDocs(item.RepoMetadata)
	s.logger.Debug(
		"enrichment container prompt context prepared",
		"artifact_ref", req.ArtifactRef.String(),
		"run_id", req.RunID,
		"work_id", item.ID,
		"node_type", item.NodeType,
		"node_id", input.ID,
		"selected_summary_context_ids", len(summaryContextIDs),
		"selected_child_context_ids", len(childContext),
		"selected_dependency_context_ids", len(item.DependencyContextIDs),
		"digest_context_ids", len(context),
		"version_context_ids", len(containerVersionContext(input)),
		"loaded_external_doc_ids", len(projectDocs),
	)
	templateName := string(item.NodeType)
	digest, err := InputDigest(item.NodeType, "", templateName, "", input.Docstring, context, projectDocs, containerVersionContext(input))
	if err != nil {
		return schedulerResult{}, err
	}
	task, _ := tasks.task(input.ID)
	shouldCopy, err := poststructural.ShouldCopyForward(ctx, s.ledger, req.ArtifactRef, []string{input.ID}, req.VersionStart, digest, previousSnapshot)
	if err != nil {
		return schedulerResult{}, err
	}
	if shouldCopy {
		return s.copyForwardContainer(ctx, req, item, input.ID, tasks, digest, summaryContextIDs, progress, previousSnapshot, time.Now().UTC())
	}

	prompt := buildContainerPrompt(item.NodeType, input.ID, input.Docstring, s.schemaText, containerVersionContext(input), childContext, item.RepoMetadata)
	payload, summaryEmbedding, docstringEmbedding, err := s.summarizeContainer(ctx, req, prompt, input.Docstring, item.NodeType, input.ID, budget)
	if err != nil {
		if isStructuredSummaryFailure(err) {
			return s.degradeContainer(ctx, req, item, tasks, digest, summaryContextIDs, progress, err, time.Now().UTC(), budget)
		}
		return schedulerResult{
			id:       item.ID,
			item:     item,
			progress: progress,
			runErr:   err,
			persist: persistencePlan{
				onSuccess: taskPersistencePlan{
					mode:         taskPersistenceFailed,
					ids:          []string{input.ID},
					errorMessage: err.Error(),
					attempts:     map[string]int{input.ID: task.Attempts + 1},
					now:          time.Now().UTC(),
				},
			},
		}, nil
	}
	docAccuracy, docCompleteness := enforceDocstringEvaluation(input.Docstring, payload.DocstringAccuracy, payload.DocstringCompleteness)
	importantComments := filterImportantCommentsBySource(payload.ImportantComments, input.Docstring)
	update := core.EnrichmentUpdate{
		ArtifactRef:           req.ArtifactRef,
		ID:                    input.ID,
		NodeType:              item.NodeType,
		VersionStart:          req.VersionStart,
		Summary:               payload.Summary,
		SummaryEmbedding:      summaryEmbedding,
		DocstringEmbedding:    docstringEmbedding,
		SummaryContextIDs:     summaryContextIDs,
		DocstringAccuracy:     docAccuracy,
		DocstringCompleteness: docCompleteness,
		ImportantComments:     importantComments,
		ImportantCommentTypes: importantCommentTypes(importantComments),
		Enriched:              true,
		EnrichedAt:            time.Now().UTC(),
		EnrichmentModel:       enrichmentModel(req),
		EnrichmentRunID:       req.RunID,
	}
	return schedulerResult{
		id:        item.ID,
		item:      item,
		progress:  progress,
		summaries: map[string]string{input.ID: payload.Summary},
		source:    enrichmentSummarySource,
		persist: persistencePlan{
			updates:        []core.EnrichmentUpdate{update},
			nodeType:       item.NodeType,
			nodeID:         input.ID,
			onSuccess:      taskPersistencePlan{mode: taskPersistenceEnriched, ids: []string{input.ID}, digest: digest, now: update.EnrichedAt},
			onWriteFailure: failureTaskPlan(tasks, []string{input.ID}, fmt.Errorf("write enrichment failed"), update.EnrichedAt),
			logIDs:         []string{input.ID},
			logSummary:     payload.Summary,
		},
	}, nil
}

// degradeBlockGroup records a degraded block-group completion after a structured summary failure.
func (s *Service) degradeBlockGroup(ctx context.Context, req Request, item *workItem, tasks *runTaskState, digest string, summaryContextIDs []string, progress completionProgress, cause error, now time.Time, budget *budgetState) (schedulerResult, error) {
	logFields := []any{
		"node_type", item.NodeType,
		"block_kind", item.BlockKind,
		"block_ids", strings.Join(item.BlockIDs, ","),
	}
	inputs := make([]string, 0, len(item.Inputs)*2)
	contentIndex := make([]int, len(item.Inputs))
	docIndex := make([]int, len(item.Inputs))
	for i, input := range item.Inputs {
		contentIndex[i] = len(inputs)
		inputs = append(inputs, input.Content)
	}
	for i, input := range item.Inputs {
		if strings.TrimSpace(input.Docstring) == "" {
			docIndex[i] = -1
			continue
		}
		docIndex[i] = len(inputs)
		inputs = append(inputs, input.Docstring)
	}
	embedResult, err := s.embedWithRetry(ctx, req, inputs, budget, logFields, item.NodeType, item.BlockIDs)
	if err != nil {
		return schedulerResult{
			id:       item.ID,
			item:     item,
			progress: progress,
			runErr:   err,
			persist: persistencePlan{
				onSuccess: failureTaskPlan(tasks, item.BlockIDs, err, time.Now().UTC()),
			},
		}, nil
	}
	updates := make([]core.EnrichmentUpdate, 0, len(item.Inputs))
	summaryByID := make(map[string]string, len(item.Inputs))
	for i, input := range item.Inputs {
		summaryByID[input.ID] = ""
		docAccuracy, docCompleteness := enforceDocstringEvaluation(input.Docstring, core.DocstringAccuracyUnknown, core.DocstringCompletenessUnknown)
		updates = append(updates, core.EnrichmentUpdate{
			ArtifactRef:           req.ArtifactRef,
			ID:                    input.ID,
			NodeType:              core.EnrichmentNodeBlock,
			VersionStart:          req.VersionStart,
			Summary:               "",
			SummaryEmbedding:      nil,
			ContentEmbedding:      pickVector(embedResult.Vectors, contentIndex[i]),
			DocstringEmbedding:    pickVector(embedResult.Vectors, docIndex[i]),
			SummaryContextIDs:     summaryContextIDs,
			DocstringAccuracy:     docAccuracy,
			DocstringCompleteness: docCompleteness,
			ImportantComments:     nil,
			ImportantCommentTypes: nil,
			Enriched:              false,
			EnrichedAt:            now,
			EnrichmentModel:       enrichmentModel(req),
			EnrichmentRunID:       req.RunID,
		})
	}
	return schedulerResult{
		id:        item.ID,
		item:      item,
		progress:  progress,
		summaries: summaryByID,
		source:    enrichmentSummaryDegradedSource,
		persist: persistencePlan{
			updates:        updates,
			nodeType:       item.NodeType,
			nodeID:         strings.Join(item.BlockIDs, ","),
			onSuccess:      taskPersistencePlan{mode: taskPersistenceDegraded, ids: append([]string(nil), item.BlockIDs...), digest: digest, errorMessage: cause.Error(), now: now},
			onWriteFailure: failureTaskPlan(tasks, item.BlockIDs, fmt.Errorf("write enrichment failed"), now),
			logIDs:         append([]string(nil), item.BlockIDs...),
			logSummary:     "",
		},
	}, nil
}

// degradeContainer records a degraded package/project completion after a structured summary failure.
func (s *Service) degradeContainer(ctx context.Context, req Request, item *workItem, tasks *runTaskState, digest string, summaryContextIDs []string, progress completionProgress, cause error, now time.Time, budget *budgetState) (schedulerResult, error) {
	if len(item.Inputs) != 1 {
		return schedulerResult{}, fmt.Errorf("container work item missing input")
	}
	input := item.Inputs[0]
	logFields := []any{
		"node_type", item.NodeType,
		"node_id", input.ID,
	}
	inputs := make([]string, 0, 1)
	docIndex := -1
	if strings.TrimSpace(input.Docstring) != "" {
		docIndex = len(inputs)
		inputs = append(inputs, input.Docstring)
	}
	embedResult, err := s.embedWithRetry(ctx, req, inputs, budget, logFields, item.NodeType, []string{input.ID})
	if err != nil {
		return schedulerResult{
			id:       item.ID,
			item:     item,
			progress: progress,
			runErr:   err,
			persist: persistencePlan{
				onSuccess: failureTaskPlan(tasks, []string{input.ID}, err, time.Now().UTC()),
			},
		}, nil
	}
	docAccuracy, docCompleteness := enforceDocstringEvaluation(input.Docstring, core.DocstringAccuracyUnknown, core.DocstringCompletenessUnknown)
	update := core.EnrichmentUpdate{
		ArtifactRef:           req.ArtifactRef,
		ID:                    input.ID,
		NodeType:              item.NodeType,
		VersionStart:          req.VersionStart,
		Summary:               "",
		SummaryEmbedding:      nil,
		DocstringEmbedding:    pickVector(embedResult.Vectors, docIndex),
		SummaryContextIDs:     summaryContextIDs,
		DocstringAccuracy:     docAccuracy,
		DocstringCompleteness: docCompleteness,
		ImportantComments:     nil,
		ImportantCommentTypes: nil,
		Enriched:              false,
		EnrichedAt:            now,
		EnrichmentModel:       enrichmentModel(req),
		EnrichmentRunID:       req.RunID,
	}
	return schedulerResult{
		id:        item.ID,
		item:      item,
		progress:  progress,
		summaries: map[string]string{input.ID: ""},
		source:    enrichmentSummaryDegradedSource,
		persist: persistencePlan{
			updates:        []core.EnrichmentUpdate{update},
			nodeType:       item.NodeType,
			nodeID:         input.ID,
			onSuccess:      taskPersistencePlan{mode: taskPersistenceDegraded, ids: []string{input.ID}, digest: digest, errorMessage: cause.Error(), now: now},
			onWriteFailure: failureTaskPlan(tasks, []string{input.ID}, fmt.Errorf("write enrichment failed"), now),
			logIDs:         []string{input.ID},
			logSummary:     "",
		},
	}, nil
}

// buildBlockPrompt renders the block template using current context.
func (s *Service) buildBlockPrompt(item *workItem, content string, docstring string, versionContext map[string]string, context map[string]string, externalDocs map[string]string) (string, error) {
	data := prompts.PromptData{
		ID:             strings.Join(item.BlockIDs, ", "),
		BlockKind:      blockKindLabel(item.BlockKind, item.Inputs),
		Content:        content,
		Docstring:      docstring,
		VersionContext: sortedPromptContext(versionContext),
		Context:        sortedPromptContext(context),
		ExternalDocs:   sortedPromptContext(externalDocs),
		Identifiers:    blockIdentifierHints(item.BlockIDs),
		SummarySchema:  s.schemaText,
	}
	return s.templates.RenderBlockPrompt(string(item.BlockKind), data)
}

// promptBudgetResult captures the prompt output and sizing data.
type promptBudgetResult struct {
	Prompt       string            // Prompt is the rendered block prompt text.
	ExternalDocs map[string]string // ExternalDocs is the finalized external docstring map.
	TokenCount   int               // TokenCount is the prompt token count.
}

// buildBlockPromptWithBudget renders a block prompt and enforces context window sizing.
func (s *Service) buildBlockPromptWithBudget(ctx context.Context, req Request, item *workItem, content string, docstring string, context map[string]string, externalDocstrings map[string]string, deps dependencySets) (promptBudgetResult, error) {
	if s == nil {
		return promptBudgetResult{}, fmt.Errorf("service is nil")
	}
	contextWindow, err := s.contextWindowForRequest(req)
	if err != nil {
		return promptBudgetResult{}, err
	}
	limit, err := promptTokenLimit(contextWindow)
	if err != nil {
		return promptBudgetResult{}, err
	}
	versionContext := blockVersionContext(item.Inputs)
	stages := []struct {
		includeStdlibDocs     bool
		includeThirdPartyDocs bool
		label                 string
	}{
		{includeStdlibDocs: true, includeThirdPartyDocs: true, label: "full"},
		{includeStdlibDocs: false, includeThirdPartyDocs: true, label: "no_stdlib_docstrings"},
		{includeStdlibDocs: false, includeThirdPartyDocs: false, label: "no_third_party_docstrings"},
	}
	for index, stage := range stages {
		externalDocs := buildPromptExternalDocs(externalDocstrings, deps, stage.includeStdlibDocs, stage.includeThirdPartyDocs)
		prompt, err := s.buildBlockPrompt(item, content, docstring, versionContext, context, externalDocs)
		if err != nil {
			return promptBudgetResult{}, err
		}
		tokenCount, err := s.countPromptTokens(req.SummaryModel, prompt)
		if err != nil {
			return promptBudgetResult{}, err
		}
		if tokenCount <= limit {
			return promptBudgetResult{Prompt: prompt, ExternalDocs: externalDocs, TokenCount: tokenCount}, nil
		}
		if index < len(stages)-1 {
			s.logger.Warn(
				"prompt budget exceeded; trimming external docstrings",
				"stage", stage.label,
				"token_count", tokenCount,
				"token_limit", limit,
				"context_window", contextWindow,
				"node_type", item.NodeType,
				"block_kind", item.BlockKind,
				"block_ids", strings.Join(item.BlockIDs, ","),
			)
		}
	}
	externalDocs := buildPromptExternalDocs(externalDocstrings, deps, false, false)
	prompt, err := s.buildBlockPrompt(item, content, docstring, versionContext, context, externalDocs)
	if err != nil {
		return promptBudgetResult{}, err
	}
	tokenCount, err := s.countPromptTokens(req.SummaryModel, prompt)
	if err != nil {
		return promptBudgetResult{}, err
	}
	limitErr := fmt.Errorf("prompt tokens %d exceed %d (70%% of context window %d) after trimming stdlib and third-party docstrings", tokenCount, limit, contextWindow)
	s.recordPromptBudgetFailure(ctx, req, item, prompt, limitErr)
	return promptBudgetResult{}, limitErr
}

// contextWindowForRequest resolves the configured context window for a summary request.
func (s *Service) contextWindowForRequest(req Request) (int, error) {
	model := strings.TrimSpace(req.SummaryModel)
	if model == "" {
		return 0, fmt.Errorf("summary model is empty")
	}
	providerType := strings.TrimSpace(req.SummaryProvider)
	if providerType == "" {
		return 0, fmt.Errorf("summary provider is empty")
	}
	entry, ok := llm.MatchStructuredModel(providerType, model, s.currentAllowlist())
	if !ok {
		return 0, fmt.Errorf("summary model %q (provider_type %q) is not allowlisted", model, providerType)
	}
	if entry.ContextWindow <= 0 {
		return 0, fmt.Errorf("summary model %q (provider_type %q) missing context window", model, providerType)
	}
	return entry.ContextWindow, nil
}

// countPromptTokens returns the prompt token count using the configured counter.
func (s *Service) countPromptTokens(model string, prompt string) (int, error) {
	if s == nil || s.tokens == nil {
		return 0, fmt.Errorf("token counter is nil")
	}
	return s.tokens.CountTokens(model, prompt)
}

// recordPromptBudgetFailure writes a failure artifact for prompt budget violations.
func (s *Service) recordPromptBudgetFailure(ctx context.Context, req Request, item *workItem, prompt string, err error) {
	if err == nil || item == nil || len(item.BlockIDs) == 0 {
		return
	}
	nodeID := item.BlockIDs[0]
	artifact := buildSummaryFailureArtifact(req, core.EnrichmentNodeBlock, nodeID, item.BlockKind, prompt, "", err, s.schemaText)
	if artifact == nil {
		return
	}
	artifactPath, writeErr := writeSummaryFailureArtifact(summaryFailureArtifactDir, *artifact)
	if writeErr != nil {
		s.logger.Warn("failed to write summary failure artifact", "error", writeErr, "node_id", nodeID)
		return
	}
	s.logger.Warn("wrote summary failure artifact", "path", artifactPath, "node_id", nodeID)
}

// summarizeBlocks runs summary and embedding generation for a block group.
func (s *Service) summarizeBlocks(ctx context.Context, req Request, prompt string, item *workItem, budget *budgetState) (string, core.DocstringAccuracy, core.DocstringCompleteness, []core.ImportantComment, []float32, [][]float32, [][]float32, error) {
	logFields := []any{
		"node_type", item.NodeType,
		"block_kind", item.BlockKind,
		"block_ids", strings.Join(item.BlockIDs, ","),
	}
	blockLabel := strings.Join(item.BlockIDs, ",")
	payload, err := s.summarizeStructured(ctx, req, prompt, budget, logFields, item.NodeType, blockLabel, item.BlockKind)
	if err != nil {
		return "", core.DocstringAccuracyUnknown, core.DocstringCompletenessUnknown, nil, nil, nil, nil, err
	}
	inputs := make([]string, 0, 1+len(item.Inputs)*2)
	contentIndex := make([]int, len(item.Inputs))
	docIndex := make([]int, len(item.Inputs))
	inputs = append(inputs, payload.Summary)
	for i, input := range item.Inputs {
		contentIndex[i] = len(inputs)
		inputs = append(inputs, input.Content)
	}
	for i, input := range item.Inputs {
		if strings.TrimSpace(input.Docstring) == "" {
			docIndex[i] = -1
			continue
		}
		docIndex[i] = len(inputs)
		inputs = append(inputs, input.Docstring)
	}
	embedResult, err := s.embedWithRetry(ctx, req, inputs, budget, logFields, item.NodeType, item.BlockIDs)
	if err != nil {
		return "", core.DocstringAccuracyUnknown, core.DocstringCompletenessUnknown, nil, nil, nil, nil, err
	}
	summaryEmbedding := pickVector(embedResult.Vectors, 0)
	contentEmbeddings := make([][]float32, len(item.Inputs))
	docstringEmbeddings := make([][]float32, len(item.Inputs))
	for i := range item.Inputs {
		contentEmbeddings[i] = pickVector(embedResult.Vectors, contentIndex[i])
		if docIndex[i] >= 0 {
			docstringEmbeddings[i] = pickVector(embedResult.Vectors, docIndex[i])
		}
	}
	return payload.Summary, payload.DocstringAccuracy, payload.DocstringCompleteness, payload.ImportantComments, summaryEmbedding, contentEmbeddings, docstringEmbeddings, nil
}

// summarizeContainer runs summary and embedding generation for a package/project.
func (s *Service) summarizeContainer(ctx context.Context, req Request, prompt string, docstring string, nodeType core.EnrichmentNodeType, nodeID string, budget *budgetState) (summaryPayload, []float32, []float32, error) {
	logFields := []any{
		"node_type", nodeType,
		"node_id", nodeID,
	}
	payload, err := s.summarizeStructured(ctx, req, prompt, budget, logFields, nodeType, nodeID, "")
	if err != nil {
		return summaryPayload{}, nil, nil, err
	}
	inputs := []string{payload.Summary}
	docIndex := -1
	if strings.TrimSpace(docstring) != "" {
		docIndex = len(inputs)
		inputs = append(inputs, docstring)
	}
	embedResult, err := s.embedWithRetry(ctx, req, inputs, budget, logFields, nodeType, []string{nodeID})
	if err != nil {
		return summaryPayload{}, nil, nil, err
	}
	summaryEmbedding := pickVector(embedResult.Vectors, 0)
	var docstringEmbedding []float32
	if docIndex >= 0 {
		docstringEmbedding = pickVector(embedResult.Vectors, docIndex)
	}
	return payload, summaryEmbedding, docstringEmbedding, nil
}

// summarizeStructured requests a structured summary with retries and fallback.
func (s *Service) summarizeStructured(ctx context.Context, req Request, prompt string, budget *budgetState, logFields []any, nodeType core.EnrichmentNodeType, nodeID string, blockKind core.BlockKind) (summaryPayload, error) {
	attempts := retryAttempts(req.SummaryRetryMax)
	var lastErr error
	var artifact *summaryFailureArtifact
	baseFields := []any{
		"artifact_ref", req.ArtifactRef.String(),
		"run_id", req.RunID,
		"summary_provider", req.SummaryProvider,
		"summary_model", req.SummaryModel,
	}
	fields := append(baseFields, logFields...)
	for attempt := 1; attempt <= attempts; attempt++ {
		if attempt > 1 {
			delay := retryDelay(attempt, retryBaseDelay, retryMaxDelay)
			s.logger.Warn("structured summary retrying", append(fields, "attempt", attempt, "backoff", delay, "error", lastErr)...)
			if err := sleepWithContext(ctx, delay); err != nil {
				return summaryPayload{}, err
			}
		}
		if err := budget.chargeSummary(); err != nil {
			return summaryPayload{}, err
		}
		result, err := s.summarizer.Summarize(ctx, core.SummaryRequest{
			Model:       req.SummaryModel,
			Prompt:      prompt,
			Timeout:     req.Timeout,
			MaxTokens:   req.SummaryMaxTokens,
			Temperature: req.SummaryTemperature,
			RetryMax:    req.SummaryRetryMax,
			Schema:      &s.schema,
		})
		if err != nil {
			lastErr = err
			artifact = buildSummaryFailureArtifact(req, nodeType, nodeID, blockKind, prompt, "", err, s.schemaText)
			budget.recordSummaryFailure(req, time.Now().UTC())
			s.logger.Warn("structured summary request failed", append(fields, "attempt", attempt, "error", err)...)
			continue
		}
		result.Telemetry, err = costing.ApplyPricingEstimate(result.Telemetry)
		if err != nil {
			lastErr = err
			budget.recordSummaryFailure(req, time.Now().UTC())
			s.logger.Warn("structured summary cost calculation failed", append(fields, "attempt", attempt, "error", err)...)
			continue
		}
		recordedAt := time.Now().UTC()
		budget.recordSummaryCall(req, result.Telemetry, nodeType, []string{nodeID}, recordedAt)
		s.logLLMCall(req, core.LLMOperationSummary, result.Telemetry, nodeType, []string{nodeID}, recordedAt)
		payload, err := parseSummaryPayload(result.Text)
		if err == nil {
			err = validateStructuredSummaryPayload(nodeType, payload)
		}
		if err == nil {
			return payload, nil
		}
		lastErr = err
		now := time.Now().UTC()
		budget.recordSummaryFailure(req, now)
		budget.recordInvalidSummaryPayload(req, now)
		artifact = buildSummaryFailureArtifact(req, nodeType, nodeID, blockKind, prompt, result.Text, err, s.schemaText)
		s.logger.Warn("invalid structured summary payload", append(fields, "attempt", attempt, "error", err)...)
	}
	if lastErr != nil {
		if artifact != nil {
			if path, err := writeSummaryFailureArtifact(summaryFailureArtifactDir, *artifact); err != nil {
				s.logger.Warn("failed to write summary failure artifact", append(fields, "error", err)...)
			} else {
				s.logger.Warn("wrote summary failure artifact", append(fields, "path", path)...)
			}
		}
		return summaryPayload{}, summaryFailureError{cause: fmt.Errorf("structured summary failed: %w", lastErr)}
	}
	return summaryPayload{}, summaryFailureError{cause: fmt.Errorf("structured summary failed with no response")}
}

// embedWithRetry runs embeddings with exponential backoff between attempts.
func (s *Service) embedWithRetry(ctx context.Context, req Request, inputs []string, budget *budgetState, logFields []any, nodeType core.EnrichmentNodeType, targetIDs []string) (core.EmbeddingResult, error) {
	attempts := retryAttempts(req.EmbeddingRetryMax)
	var lastErr error
	fields := append([]any{
		"artifact_ref", req.ArtifactRef.String(),
		"run_id", req.RunID,
		"embedding_model", req.EmbeddingModel,
	}, logFields...)
	resolvedInputs, plans, err := s.prepareEmbeddingInputs(req, inputs, fields)
	if err != nil {
		return core.EmbeddingResult{}, err
	}
	if len(resolvedInputs) == 0 {
		return core.EmbeddingResult{Model: req.EmbeddingModel, Vectors: make([][]float32, len(inputs))}, nil
	}
	for attempt := 1; attempt <= attempts; attempt++ {
		if attempt > 1 {
			delay := retryDelay(attempt, retryBaseDelay, retryMaxDelay)
			s.logger.Warn("embedding retrying", append(fields, "attempt", attempt, "backoff", delay, "error", lastErr)...)
			if err := sleepWithContext(ctx, delay); err != nil {
				return core.EmbeddingResult{}, err
			}
		}
		if err := budget.chargeEmbedding(len(resolvedInputs)); err != nil {
			return core.EmbeddingResult{}, err
		}
		result, err := s.embedder.Embed(ctx, core.EmbeddingRequest{
			Model:      req.EmbeddingModel,
			Inputs:     resolvedInputs,
			Dimensions: req.EmbeddingDimensions,
			Timeout:    req.Timeout,
			RetryMax:   req.EmbeddingRetryMax,
		})
		if err != nil {
			lastErr = err
			budget.recordEmbeddingFailure(req, time.Now().UTC())
			s.logger.Warn("embedding request failed", append(fields, "attempt", attempt, "error", err)...)
			continue
		}
		result.Telemetry, err = costing.ApplyPricingEstimate(result.Telemetry)
		if err != nil {
			lastErr = err
			budget.recordEmbeddingFailure(req, time.Now().UTC())
			s.logger.Warn("embedding cost calculation failed", append(fields, "attempt", attempt, "error", err)...)
			continue
		}
		recordedAt := time.Now().UTC()
		budget.recordEmbeddingCall(req, result.Telemetry, nodeType, targetIDs, recordedAt)
		s.logLLMCall(req, core.LLMOperationEmbedding, result.Telemetry, nodeType, targetIDs, recordedAt)
		combined, err := combineResolvedEmbeddings(result, plans)
		if err != nil {
			return core.EmbeddingResult{}, err
		}
		return combined, nil
	}
	if lastErr != nil {
		return core.EmbeddingResult{}, lastErr
	}
	return core.EmbeddingResult{}, fmt.Errorf("embedding failed with no response")
}

// summaryFailureError marks a structured summary failure that can degrade one node and continue the run.
type summaryFailureError struct {
	cause error
}

// Error returns the wrapped error string.
func (e summaryFailureError) Error() string {
	if e.cause == nil {
		return "structured summary failed"
	}
	return e.cause.Error()
}

// Unwrap exposes the wrapped failure cause.
func (e summaryFailureError) Unwrap() error {
	return e.cause
}

// isStructuredSummaryFailure reports whether the error can degrade one node and continue the artifact run.
func isStructuredSummaryFailure(err error) bool {
	var target summaryFailureError
	return errors.As(err, &target)
}

// prepareEmbeddingInputs resolves logical embedding inputs into provider-sized inputs.
func (s *Service) prepareEmbeddingInputs(req Request, inputs []string, logFields []any) ([]string, []embeddingInputPlan, error) {
	if s == nil {
		return nil, nil, fmt.Errorf("service is nil")
	}
	counter := s.tokens
	if counter == nil {
		counter = newTiktokenCounter()
		s.tokens = counter
	}
	prepared := make([]string, 0, len(inputs))
	plans := make([]embeddingInputPlan, len(inputs))
	for idx, input := range inputs {
		plan, originalTokens, err := prepareEmbeddingInput(counter, req.EmbeddingModel, input, req.EmbeddingMaxInputTokens, req.EmbeddingChunkTokens, req.EmbeddingOversizePolicy)
		if err != nil {
			return nil, nil, err
		}
		if originalTokens > normalizeMaxInputTokens(req.EmbeddingMaxInputTokens) {
			s.logOversizedEmbeddingInput(req, idx, originalTokens, plan, logFields)
		}
		if len(plan.Resolved) == 0 {
			continue
		}
		prepared = append(prepared, plan.Resolved...)
		plans[idx] = plan
	}
	return prepared, plans, nil
}

// logOversizedEmbeddingInput records how one oversized embedding input was handled.
func (s *Service) logOversizedEmbeddingInput(req Request, index int, originalTokens int, plan embeddingInputPlan, logFields []any) {
	if s == nil || s.logger == nil {
		return
	}
	policy := normalizeOversizePolicy(req.EmbeddingOversizePolicy)
	message := "embedding input chunked"
	switch {
	case len(plan.Resolved) == 0:
		message = "embedding input skipped"
	case policy == core.EmbeddingOversizePolicyTruncate:
		message = "embedding input truncated"
	case len(plan.Resolved) == 1:
		message = "embedding input truncated"
	}
	fields := append([]any{
		"embedding_model", req.EmbeddingModel,
		"input_index", index,
		"original_tokens", originalTokens,
		"resolved_inputs", len(plan.Resolved),
		"oversize_policy", policy,
	}, logFields...)
	s.logger.Warn(message, fields...)
}

// combineResolvedEmbeddings collapses provider-sized embeddings back into logical input vectors.
func combineResolvedEmbeddings(result core.EmbeddingResult, plans []embeddingInputPlan) (core.EmbeddingResult, error) {
	offset := 0
	vectors := make([][]float32, len(plans))
	for idx, plan := range plans {
		switch len(plan.Resolved) {
		case 0:
			vectors[idx] = nil
		case 1:
			if offset >= len(result.Vectors) {
				return core.EmbeddingResult{}, fmt.Errorf("embedding provider returned too few vectors")
			}
			vectors[idx] = cloneVector(result.Vectors[offset])
			offset++
		default:
			if offset+len(plan.Resolved) > len(result.Vectors) {
				return core.EmbeddingResult{}, fmt.Errorf("embedding provider returned too few vectors")
			}
			combined, err := combineEmbeddingVectors(result.Vectors[offset:offset+len(plan.Resolved)], plan.Weights)
			if err != nil {
				return core.EmbeddingResult{}, err
			}
			vectors[idx] = combined
			offset += len(plan.Resolved)
		}
	}
	if offset != len(result.Vectors) {
		return core.EmbeddingResult{}, fmt.Errorf("embedding provider returned unexpected vector count")
	}
	return core.EmbeddingResult{Model: result.Model, Vectors: vectors, Telemetry: result.Telemetry}, nil
}

// retryAttempts returns the number of attempts based on retry settings.
func retryAttempts(retryMax int) int {
	if retryMax <= 0 {
		return 1
	}
	return retryMax + 1
}

// retryDelay computes the exponential backoff delay for a retry attempt.
func retryDelay(attempt int, base, max time.Duration) time.Duration {
	if attempt <= 1 {
		return 0
	}
	delay := base
	for i := 2; i < attempt; i++ {
		if delay >= max {
			return max
		}
		delay *= 2
	}
	if delay > max {
		return max
	}
	return delay
}

// sleepWithContext pauses for the delay or returns early if the context ends.
func sleepWithContext(ctx context.Context, delay time.Duration) error {
	if delay <= 0 {
		return nil
	}
	timer := time.NewTimer(delay)
	defer timer.Stop()
	select {
	case <-ctx.Done():
		return ctx.Err()
	case <-timer.C:
		return nil
	}
}

// writeEnrichmentWithRetry retries transient Dgraph conflicts while persisting enrichment updates.
func (s *Service) writeEnrichmentWithRetry(ctx context.Context, req Request, updates []core.EnrichmentUpdate, nodeType core.EnrichmentNodeType, nodeID string) error {
	if s == nil {
		return fmt.Errorf("service is nil")
	}
	var lastErr error
	fields := []any{
		"artifact_ref", req.ArtifactRef.String(),
		"run_id", req.RunID,
		"node_type", nodeType,
		"node_id", nodeID,
	}
	for attempt := 1; attempt <= writeRetryAttempts; attempt++ {
		if attempt > 1 {
			delay := retryDelay(attempt, writeRetryBaseDelay, writeRetryMaxDelay)
			s.logger.Warn("enrichment write retrying", append(fields, "attempt", attempt, "backoff", delay, "error", lastErr)...)
			if err := sleepWithContext(ctx, delay); err != nil {
				return err
			}
		}
		if err := s.storage.WriteEnrichment(ctx, updates); err != nil {
			lastErr = err
			if !isRetryableEnrichmentWriteError(err) || attempt == writeRetryAttempts {
				return err
			}
			continue
		}
		return nil
	}
	if lastErr != nil {
		return lastErr
	}
	return fmt.Errorf("write enrichment failed with no response")
}

// isRetryableEnrichmentWriteError reports whether an enrichment write failed with a transient Dgraph conflict.
func isRetryableEnrichmentWriteError(err error) bool {
	if err == nil {
		return false
	}
	msg := strings.ToLower(err.Error())
	return strings.Contains(msg, "transaction has been aborted")
}

// persistWorkResult applies one completed work item's serialized write side effects.
func (s *Service) persistWorkResult(ctx context.Context, req Request, result schedulerResult, tasks *runTaskState) error {
	if s == nil {
		return fmt.Errorf("service is nil")
	}
	plan := result.persist
	if len(plan.updates) > 0 {
		if err := s.writeEnrichmentWithRetry(ctx, req, plan.updates, plan.nodeType, plan.nodeID); err != nil {
			if !plan.onWriteFailure.empty() {
				_ = s.applyTaskPersistencePlan(ctx, tasks, plan.onWriteFailure)
			}
			return err
		}
	}
	if err := s.applyTaskPersistencePlan(ctx, tasks, plan.onSuccess); err != nil {
		return err
	}
	if result.source == enrichmentSummaryDegradedSource && result.item != nil {
		s.logger.Warn("structured summary degraded", "artifact_ref", req.ArtifactRef.String(), "run_id", req.RunID, "node_type", result.item.NodeType, "work_id", result.item.ID)
	}
	if result.source != "" {
		s.logEnrichmentCompleted(req, result.item, result.source, plan.logIDs, plan.logSummary, result.progress)
	}
	return nil
}

// applyTaskPersistencePlan applies one serialized task-update plan.
func (s *Service) applyTaskPersistencePlan(ctx context.Context, tasks *runTaskState, plan taskPersistencePlan) error {
	if plan.empty() {
		return nil
	}
	switch plan.mode {
	case taskPersistenceEnriched:
		return s.markTasksEnriched(ctx, plan.ids, tasks, plan.digest, plan.now)
	case taskPersistenceDegraded:
		return tasks.mark(ctx, s.ledger, plan.ids, core.IngestTaskDegraded, "", plan.errorMessage, plan.now)
	case taskPersistenceFailed:
		for _, id := range plan.ids {
			attempts, ok := plan.attempts[id]
			if !ok {
				task, taskOK := tasks.task(id)
				if !taskOK {
					continue
				}
				attempts = task.Attempts + 1
			}
			if err := s.markTaskFailed(ctx, id, tasks, attempts, fmt.Errorf("%s", plan.errorMessage)); err != nil {
				return err
			}
		}
	}
	return nil
}

// copyForwardBlocks reuses summaries and embeddings from a previous snapshot.
func (s *Service) copyForwardBlocks(ctx context.Context, req Request, item *workItem, tasks *runTaskState, digest string, summaryContextIDs []string, progress completionProgress, previousSnapshot int64, now time.Time) (schedulerResult, error) {
	snapshots, err := s.storage.LookupEnrichmentSnapshots(ctx, req.ArtifactRef, item.BlockIDs, previousSnapshot, core.EnrichmentNodeBlock)
	if err != nil {
		return schedulerResult{}, err
	}
	updates := make([]core.EnrichmentUpdate, 0, len(item.Inputs))
	summaryByID := make(map[string]string, len(item.Inputs))
	for _, input := range item.Inputs {
		snap, ok := snapshots[input.ID]
		if !ok {
			return schedulerResult{}, fmt.Errorf("missing snapshot for %s", input.ID)
		}
		summaryByID[input.ID] = snap.Summary
		update := poststructural.BuildCopyForwardUpdate(snap, poststructural.CopyForwardUpdateRequest{
			ArtifactRef:       req.ArtifactRef,
			ID:                input.ID,
			NodeType:          core.EnrichmentNodeBlock,
			VersionStart:      req.VersionStart,
			RunID:             req.RunID,
			Model:             enrichmentModel(req),
			SummaryContextIDs: summaryContextIDs,
			Enriched:          true,
			EnrichedAt:        now,
		})
		updates = append(updates, update)
	}
	logSummary := ""
	if len(item.BlockIDs) > 0 {
		logSummary = summaryByID[item.BlockIDs[0]]
	}
	return schedulerResult{
		id:        item.ID,
		item:      item,
		progress:  progress,
		summaries: summaryByID,
		source:    enrichmentReusedSource,
		persist: persistencePlan{
			updates:        updates,
			nodeType:       item.NodeType,
			nodeID:         strings.Join(item.BlockIDs, ","),
			onSuccess:      taskPersistencePlan{mode: taskPersistenceEnriched, ids: append([]string(nil), item.BlockIDs...), digest: digest, now: now},
			onWriteFailure: failureTaskPlan(tasks, item.BlockIDs, fmt.Errorf("write enrichment failed"), now),
			logIDs:         append([]string(nil), item.BlockIDs...),
			logSummary:     logSummary,
		},
	}, nil
}

// copyForwardContainer reuses summary data from a previous snapshot.
func (s *Service) copyForwardContainer(ctx context.Context, req Request, item *workItem, id string, tasks *runTaskState, digest string, summaryContextIDs []string, progress completionProgress, previousSnapshot int64, now time.Time) (schedulerResult, error) {
	snapshots, err := s.storage.LookupEnrichmentSnapshots(ctx, req.ArtifactRef, []string{id}, previousSnapshot, item.NodeType)
	if err != nil {
		return schedulerResult{}, err
	}
	snap, ok := snapshots[id]
	if !ok {
		return schedulerResult{}, fmt.Errorf("missing snapshot for %s", id)
	}
	update := poststructural.BuildCopyForwardUpdate(snap, poststructural.CopyForwardUpdateRequest{
		ArtifactRef:       req.ArtifactRef,
		ID:                id,
		NodeType:          item.NodeType,
		VersionStart:      req.VersionStart,
		RunID:             req.RunID,
		Model:             enrichmentModel(req),
		SummaryContextIDs: summaryContextIDs,
		Enriched:          true,
		EnrichedAt:        now,
	})
	return schedulerResult{
		id:        item.ID,
		item:      item,
		progress:  progress,
		summaries: map[string]string{id: snap.Summary},
		source:    enrichmentReusedSource,
		persist: persistencePlan{
			updates:        []core.EnrichmentUpdate{update},
			nodeType:       item.NodeType,
			nodeID:         id,
			onSuccess:      taskPersistencePlan{mode: taskPersistenceEnriched, ids: []string{id}, digest: digest, now: now},
			onWriteFailure: failureTaskPlan(tasks, []string{id}, fmt.Errorf("write enrichment failed"), now),
			logIDs:         []string{id},
			logSummary:     snap.Summary,
		},
	}, nil
}

// logEnrichmentCompleted reports per-node completion to correlate with progress updates.
func (s *Service) logEnrichmentCompleted(req Request, item *workItem, source string, ids []string, summary string, progress completionProgress) {
	if s == nil || item == nil {
		return
	}
	summaryChars := len(strings.TrimSpace(summary))
	fields := []any{
		"artifact_ref", req.ArtifactRef.String(),
		"run_id", req.RunID,
		"node_type", item.NodeType,
		"work_id", item.ID,
		"source", source,
		"summary_chars", summaryChars,
	}
	if progress.Total > 0 {
		fields = append(fields, "completed", progress.Completed, "total", progress.Total)
	}
	if item.NodeType == core.EnrichmentNodeBlock {
		fields = append(fields, "block_kind", item.BlockKind, "block_ids", strings.Join(ids, ","))
	} else if len(ids) > 0 {
		fields = append(fields, "node_id", ids[0])
	}
	s.logCompletion("enrichment node completed", source == enrichmentSummarySource, fields...)
}

// logEmbeddingsOnlyCompleted reports one embeddings-only node completion with level chosen by freshness.
func (s *Service) logEmbeddingsOnlyCompleted(req Request, input core.EnrichmentInput, outcome embeddingsOnlyOutcome, progress completionProgress) {
	if s == nil || input.ID == "" {
		return
	}
	fields := []any{
		"artifact_ref", req.ArtifactRef.String(),
		"run_id", req.RunID,
		"node_type", input.NodeType,
		"node_id", input.ID,
		"source", string(outcome),
	}
	if progress.Total > 0 {
		fields = append(fields, "completed", progress.Completed, "total", progress.Total)
	}
	s.logCompletion("embedding node completed", outcome == embeddingsOnlyOutcomeEmbedded || outcome == embeddingsOnlyOutcomeReembedded, fields...)
}

// logCompletion writes one structured completion message at info or debug level.
func (s *Service) logCompletion(message string, info bool, fields ...any) {
	if s == nil {
		return
	}
	if info {
		s.logger.Info(message, fields...)
		return
	}
	s.logger.Debug(message, fields...)
}

// shouldCopyForward checks whether all tasks in a block group match the digest.
func (s *Service) shouldCopyForward(ctx context.Context, blockIDs []string, tasks *runTaskState, digest string, previousSnapshot int64) (bool, error) {
	if len(blockIDs) == 0 {
		return false, nil
	}
	task, ok := tasks.task(blockIDs[0])
	if !ok {
		return false, fmt.Errorf("task not found for %s", blockIDs[0])
	}
	return poststructural.ShouldCopyForward(ctx, s.ledger, task.ArtifactRef, blockIDs, task.VersionStart, digest, previousSnapshot)
}

// markTasksEnriched updates ledger tasks as enriched.
func (s *Service) markTasksEnriched(ctx context.Context, ids []string, tasks *runTaskState, digest string, now time.Time) error {
	return tasks.mark(ctx, s.ledger, ids, core.IngestTaskEnriched, digest, "", now)
}

// markTaskFailed updates ledger task error state.
func (s *Service) markTaskFailed(ctx context.Context, id string, tasks *runTaskState, attempts int, err error) error {
	task, ok := tasks.task(id)
	if !ok {
		return fmt.Errorf("task not found for %s", id)
	}
	update := core.IngestTaskUpdate{
		ArtifactRef:  task.ArtifactRef,
		TargetID:     task.TargetID,
		VersionStart: task.VersionStart,
		Status:       task.Status,
		Attempts:     attempts,
		Error:        err.Error(),
		InputDigest:  task.InputDigest,
		UpdatedAt:    time.Now().UTC(),
	}
	if err := s.ledger.UpdateTask(ctx, update); err != nil {
		return err
	}
	task.Attempts = update.Attempts
	task.Error = update.Error
	task.UpdatedAt = update.UpdatedAt
	tasks.storeTask(task)
	return nil
}

// markGroupFailed records an error for each block in a group.
func (s *Service) markGroupFailed(ctx context.Context, blockIDs []string, tasks *runTaskState, err error) error {
	for _, id := range blockIDs {
		task, ok := tasks.task(id)
		if !ok || task.TargetID == "" {
			continue
		}
		if updateErr := s.markTaskFailed(ctx, id, tasks, task.Attempts+1, err); updateErr != nil {
			return updateErr
		}
	}
	return nil
}

// logContextSelection records candidate-vs-selected summary-context counts before prompt assembly.
func (s *Service) logContextSelection(req Request, item *workItem, completed, external, context map[string]string) {
	if s == nil || item == nil {
		return
	}
	completedCount, externalCount, missingCount := loadedContextCounts(item.summaryContextIDs(), completed, external)
	selectedOther := len(item.summaryContextIDs()) - len(item.ChildContextIDs) - len(item.DependencyContextIDs)
	if selectedOther < 0 {
		selectedOther = 0
	}
	fields := []any{
		"artifact_ref", req.ArtifactRef.String(),
		"run_id", req.RunID,
		"work_id", item.ID,
		"node_type", item.NodeType,
		"candidate_child_context_ids", len(item.CandidateChildContextIDs),
		"candidate_dependency_context_ids", len(item.CandidateDependencyContextIDs),
		"candidate_context_ids", len(item.CandidateChildContextIDs) + len(item.CandidateDependencyContextIDs),
		"selected_summary_context_ids", len(item.summaryContextIDs()),
		"selected_child_context_ids", len(item.ChildContextIDs),
		"selected_dependency_context_ids", len(item.DependencyContextIDs),
		"candidate_external_doc_stdlib_ids", len(item.CandidateStdlibContextIDs),
		"candidate_external_doc_third_party_ids", len(item.CandidateThirdPartyContextIDs),
		"selected_external_doc_stdlib_ids", len(item.StdlibContextIDs),
		"selected_external_doc_third_party_ids", len(item.ThirdPartyContextIDs),
		"selected_other_context_ids", selectedOther,
		"digest_context_ids", len(context),
		"loaded_completed_context_ids", completedCount,
		"loaded_external_context_ids", externalCount,
		"missing_context_ids", missingCount,
	}
	if item.NodeType == core.EnrichmentNodeBlock {
		fields = append(fields, "block_kind", item.BlockKind, "block_ids", strings.Join(item.BlockIDs, ","))
	} else if len(item.Inputs) > 0 {
		fields = append(fields, "node_id", item.Inputs[0].ID)
	}
	s.logger.Debug("enrichment summary context selected", fields...)
}

// buildContextMap builds a map of context IDs to summary strings.
func buildContextMap(contextIDs []string, completed, external map[string]string) map[string]string {
	context := make(map[string]string)
	for _, id := range contextIDs {
		if summary, ok := completed[id]; ok {
			context[id] = summary
			continue
		}
		if summary, ok := external[id]; ok {
			context[id] = summary
			continue
		}
		context[id] = ""
	}
	return context
}

// availableContextMap returns only resolved context entries for the requested IDs.
func availableContextMap(contextIDs []string, source map[string]string) map[string]string {
	context := make(map[string]string)
	for _, id := range uniqueSorted(contextIDs) {
		if summary, ok := source[id]; ok {
			context[id] = summary
		}
	}
	return context
}

// loadedContextCounts reports how many selected context IDs resolve from completed summaries, external summaries, or remain missing.
func loadedContextCounts(contextIDs []string, completed, external map[string]string) (int, int, int) {
	completedCount := 0
	externalCount := 0
	missingCount := 0
	for _, id := range uniqueSorted(contextIDs) {
		if _, ok := completed[id]; ok {
			completedCount++
			continue
		}
		if _, ok := external[id]; ok {
			externalCount++
			continue
		}
		missingCount++
	}
	return completedCount, externalCount, missingCount
}

// dependencySetsFromIDs converts selected stdlib and third-party dependency IDs into prompt dependency sets.
func dependencySetsFromIDs(stdlibIDs, thirdPartyIDs []string) dependencySets {
	sets := dependencySets{
		Stdlib:     make(map[string]struct{}, len(stdlibIDs)),
		ThirdParty: make(map[string]struct{}, len(thirdPartyIDs)),
	}
	for _, id := range stdlibIDs {
		id = strings.TrimSpace(id)
		if id == "" {
			continue
		}
		sets.Stdlib[id] = struct{}{}
	}
	for _, id := range thirdPartyIDs {
		id = strings.TrimSpace(id)
		if id == "" {
			continue
		}
		sets.ThirdParty[id] = struct{}{}
	}
	return sets
}

// countPromptContextMatches reports how many prompt context entries belong to one dependency-set family.
func countPromptContextMatches(values map[string]string, deps map[string]struct{}) int {
	if len(values) == 0 || len(deps) == 0 {
		return 0
	}
	count := 0
	for key := range values {
		if docKeyMatchesDependency(key, deps) {
			count++
		}
	}
	return count
}

// blockVersionContext collects stable version-sensitive prompt inputs for one block work item.
func blockVersionContext(inputs []core.EnrichmentInput) map[string]string {
	if len(inputs) == 0 {
		return nil
	}
	values := make(map[string]string)
	for _, input := range inputs {
		setVersionContextValue(values, "go_version", input.GoVersion)
		selectedThirdParty := make(map[string]struct{}, len(input.SummaryDepThirdPartyIDs))
		for _, dep := range input.SummaryDepThirdPartyIDs {
			dep = strings.TrimSpace(dep)
			if dep == "" {
				continue
			}
			selectedThirdParty[dep] = struct{}{}
		}
		for dep, version := range input.DepsThirdPartyVersions {
			if _, ok := selectedThirdParty[strings.TrimSpace(dep)]; !ok {
				continue
			}
			setVersionContextValue(values, "third_party:"+strings.TrimSpace(dep), version)
		}
	}
	if len(values) == 0 {
		return nil
	}
	return values
}

// containerVersionContext collects stable version-sensitive prompt inputs for one package or project.
func containerVersionContext(input core.EnrichmentInput) map[string]string {
	values := make(map[string]string)
	setVersionContextValue(values, "go_version", input.GoVersion)
	if len(values) == 0 {
		return nil
	}
	return values
}

// setVersionContextValue records one trimmed version-context entry when present.
func setVersionContextValue(values map[string]string, key, value string) {
	if values == nil {
		return
	}
	key = strings.TrimSpace(key)
	value = strings.TrimSpace(value)
	if key == "" || value == "" {
		return
	}
	if _, exists := values[key]; exists {
		return
	}
	values[key] = value
}

// unprocessedWorkItems returns work items that were never processed by the scheduler.
func unprocessedWorkItems(workItems map[string]*workItem, processed map[string]struct{}) []*workItem {
	if len(workItems) == 0 {
		return nil
	}
	ids := make([]string, 0, len(workItems))
	for id := range workItems {
		if _, ok := processed[id]; ok {
			continue
		}
		ids = append(ids, id)
	}
	if len(ids) == 0 {
		return nil
	}
	sort.Strings(ids)
	out := make([]*workItem, 0, len(ids))
	for _, id := range ids {
		out = append(out, workItems[id])
	}
	return out
}

// missingDeps collects unresolved dependency IDs for a work item.
func missingDeps(deps []string, processed map[string]struct{}) []string {
	if len(deps) == 0 {
		return nil
	}
	missing := make(map[string]struct{})
	for _, dep := range deps {
		if dep == "" {
			continue
		}
		if _, ok := processed[dep]; ok {
			continue
		}
		missing[dep] = struct{}{}
	}
	if len(missing) == 0 {
		return nil
	}
	keys := make([]string, 0, len(missing))
	for dep := range missing {
		keys = append(keys, dep)
	}
	sort.Strings(keys)
	return keys
}

// sortedPromptContext converts a summary map into a stable list.
func sortedPromptContext(values map[string]string) []prompts.PromptContext {
	items := make([]prompts.PromptContext, 0, len(values))
	for id, summary := range values {
		items = append(items, prompts.PromptContext{ID: id, Summary: summary})
	}
	sort.Slice(items, func(i, j int) bool {
		return items[i].ID < items[j].ID
	})
	return items
}

// blockIdentifierHints collects symbol names from block IDs for prompt anchoring.
func blockIdentifierHints(ids []string) []string {
	if len(ids) == 0 {
		return nil
	}
	seen := make(map[string]struct{}, len(ids))
	out := make([]string, 0, len(ids))
	for _, id := range ids {
		name := strings.TrimSpace(path.Base(id))
		if name == "" || name == "." || name == "/" {
			continue
		}
		if _, ok := seen[name]; ok {
			continue
		}
		seen[name] = struct{}{}
		out = append(out, name)
	}
	sort.Strings(out)
	return out
}

// groupContentAndDocs merges content and external docstrings for a block group.
func groupContentAndDocs(inputs []core.EnrichmentInput) (string, map[string]string) {
	var parts []string
	combinedDocs := make(map[string]string)
	for _, input := range inputs {
		if strings.TrimSpace(input.Content) != "" {
			parts = append(parts, fmt.Sprintf("ID: %s\n%s", input.ID, input.Content))
		}
		for id, doc := range input.ExternalDocs {
			if strings.TrimSpace(doc) == "" {
				continue
			}
			if _, ok := combinedDocs[id]; !ok {
				combinedDocs[id] = doc
			}
		}
	}
	return strings.Join(parts, "\n\n"), combinedDocs
}

// groupDocstrings merges docstrings for a block SCC group into a prompt-friendly string.
func groupDocstrings(inputs []core.EnrichmentInput) string {
	if len(inputs) == 0 {
		return ""
	}
	if len(inputs) == 1 {
		return strings.TrimSpace(inputs[0].Docstring)
	}
	parts := make([]string, 0, len(inputs))
	for _, input := range inputs {
		doc := strings.TrimSpace(input.Docstring)
		if doc == "" {
			continue
		}
		parts = append(parts, fmt.Sprintf("ID: %s\n%s", input.ID, doc))
	}
	return strings.Join(parts, "\n\n")
}

// buildContainerPrompt renders a package or project prompt.
func buildContainerPrompt(nodeType core.EnrichmentNodeType, id string, docstring string, schemaText string, versionContext map[string]string, childContext map[string]string, metadata *core.ArtifactMetadata) string {
	if nodeType == core.EnrichmentNodeProject {
		return buildProjectPrompt(id, docstring, schemaText, versionContext, childContext, metadata)
	}
	return buildPackagePrompt(id, docstring, schemaText, versionContext, childContext)
}

// buildPackagePrompt renders a package summary prompt.
func buildPackagePrompt(id string, docstring string, schemaText string, versionContext map[string]string, childContext map[string]string) string {
	var builder strings.Builder
	fmt.Fprintf(&builder, "You are summarizing a %s.\n", core.EnrichmentNodePackage)
	fmt.Fprintf(&builder, "ID: %s\n\n", id)
	fmt.Fprintf(&builder, "Focus:\n- Explain what this package does, why it exists, and how it fits into the module.\n- Treat the package docstring, version context, and child summaries as supporting context only.\n- Prefer behavior, responsibilities, and boundaries over repeating identifiers.\n- Return one substantive package summary, not meta text about summarizing.\n- Do not output placeholder text such as \"placeholder\" or wrapper phrases such as \"package summary wrapper call\".\n\n")
	fmt.Fprintf(&builder, "Docstring (supporting context only):\n")
	if strings.TrimSpace(docstring) == "" {
		fmt.Fprintf(&builder, "(none)\n\n")
	} else {
		fmt.Fprintf(&builder, "%s\n\n", strings.TrimSpace(docstring))
	}
	writePromptContextSection(&builder, "Version context", versionContext)
	fmt.Fprintf(&builder, "\n")
	writePromptContextSection(&builder, "Child summaries", childContext)
	appendSummaryFormat(&builder, schemaText)
	return strings.TrimSpace(builder.String())
}

// buildProjectPrompt renders a project summary prompt using repo-level context plus selected package summaries.
func buildProjectPrompt(id string, docstring string, schemaText string, versionContext map[string]string, childContext map[string]string, metadata *core.ArtifactMetadata) string {
	var builder strings.Builder
	fmt.Fprintf(&builder, "You are summarizing a %s.\n", core.EnrichmentNodeProject)
	fmt.Fprintf(&builder, "ID: %s\n\n", id)
	fmt.Fprintf(&builder, "Focus:\n- Explain what this repository-level project does, why it exists, and how its major packages fit together.\n- Treat the project docstring, version context, repo metadata, repo docs, and child package summaries as supporting context only.\n- Prefer repository docs and child package summaries when they disagree with the docstring.\n- The subject is the repository/project as a whole, not any single child package.\n- Do not describe the root package, package main, Mage tasks, or one helper package as if it were the whole project.\n- Do not output placeholder text or wrapper phrases.\n\n")
	fmt.Fprintf(&builder, "Project docstring (supporting context only):\n")
	if strings.TrimSpace(docstring) == "" {
		fmt.Fprintf(&builder, "(none)\n\n")
	} else {
		fmt.Fprintf(&builder, "%s\n\n", strings.TrimSpace(docstring))
	}
	writePromptContextSection(&builder, "Version context", versionContext)
	fmt.Fprintf(&builder, "\n")
	fmt.Fprintf(&builder, "Repo metadata:\n")
	writeProjectMetadataContext(&builder, metadata)
	fmt.Fprintf(&builder, "\nRepo docs:\n")
	writeProjectDocContext(&builder, metadata)
	fmt.Fprintf(&builder, "\n")
	writePromptContextSection(&builder, "Child package summaries", childContext)
	appendSummaryFormat(&builder, schemaText)
	return strings.TrimSpace(builder.String())
}

// appendSummaryFormat writes the shared summary output rules and examples.
func appendSummaryFormat(builder *strings.Builder, schemaText string) {
	fmt.Fprintf(builder, "\nSummary requirements:\n- Describe the node's behavior, intent, and system role.\n- Mention at least one identifier only when it improves clarity.\n- Use exact identifier spelling from the supplied context.\n- Do not describe the schema.\n\n")
	fmt.Fprintf(builder, "Output rules:\n- Return ONLY a valid JSON object that matches this schema.\n- Do not include any other text or the schema itself.\n- Do not return placeholder text, wrapper text, or progress/meta commentary.\n- Use ONLY these enum values:\n  - docstring_accuracy: accurate, partially_accurate, inaccurate, not_applicable\n  - docstring_completeness: complete, partial, missing, not_applicable\n  - important_comments[].type: todo, fixme, deprecated, warning, note, other\n- Do NOT include line/col fields in important_comments.\n- docstring_accuracy/docstring_completeness must evaluate the docstring against the supplied summaries and repo context; do not infer from identifier names.\n- Only use not_applicable for docstring fields when the docstring is empty.\n- important_comments must quote TODO/FIXME/DEPRECATED/WARNING/NOTE text that appears verbatim in the Docstring. Do not invent or paraphrase comments.\n- If there are no important comments, return an empty array.\n\n")
	fmt.Fprintf(builder, "Examples (valid JSON):\n{\n  \"summary\": \"Explains what the code does in 1-2 sentences.\",\n  \"docstring_accuracy\": \"not_applicable\",\n  \"docstring_completeness\": \"not_applicable\",\n  \"important_comments\": []\n}\n{\n  \"summary\": \"Summarizes the behavior and mentions an identifier.\",\n  \"docstring_accuracy\": \"accurate\",\n  \"docstring_completeness\": \"partial\",\n  \"important_comments\": [\n    {\"type\": \"todo\", \"text\": \"Add retry handling\"}\n  ]\n}\n\n")
	fmt.Fprintf(builder, "Schema:\n%s", schemaText)
}

// projectPromptDocs returns repo-doc strings that should invalidate enrichment reuse when they change.
func projectPromptDocs(metadata *core.ArtifactMetadata) map[string]string {
	if metadata == nil {
		return nil
	}
	docs := make(map[string]string)
	if readme := strings.TrimSpace(metadata.ReadmeMarkdown); readme != "" {
		docs["README.md"] = readme
	}
	for name, body := range decodeTopLevelMarkdownDocs(metadata.TopLevelMarkdownDocs) {
		if strings.TrimSpace(body) == "" {
			continue
		}
		docs[name] = body
	}
	if summary := projectMetadataContextSummary(metadata); summary != "" {
		docs["_artifact_metadata"] = summary
	}
	if len(docs) == 0 {
		return nil
	}
	return docs
}

// writeProjectMetadataContext renders key repo metadata used to orient the project summary.
func writeProjectMetadataContext(builder *strings.Builder, metadata *core.ArtifactMetadata) {
	if metadata == nil {
		fmt.Fprintf(builder, "(none)\n")
		return
	}
	rows := []string{
		formatProjectMetadataRow("artifact_ref", metadata.ArtifactRef.String()),
		formatProjectMetadataRow("current_snapshot", int64String(metadata.CurrentSnapshot)),
		formatProjectMetadataRow("target_commit", metadata.TargetCommit),
		formatProjectMetadataRow("latest_tag", metadata.LatestTag),
		formatProjectMetadataRow("latest_release", metadata.LatestRelease),
		formatProjectMetadataRow("module_version", metadata.ModuleVersion),
		formatProjectMetadataRow("git_describe", metadata.GitDescribe),
		formatProjectMetadataRow("last_processed_commit", metadata.LastProcessedCommit),
		formatProjectMetadataRow("last_structural_commit", metadata.LastStructuralCommit),
	}
	wrote := false
	for _, row := range rows {
		if row == "" {
			continue
		}
		wrote = true
		fmt.Fprintf(builder, "- %s\n", row)
	}
	if !wrote {
		fmt.Fprintf(builder, "(none)\n")
	}
}

// writeProjectDocContext renders README and selected top-level docs for project-summary prompts.
func writeProjectDocContext(builder *strings.Builder, metadata *core.ArtifactMetadata) {
	if metadata == nil {
		fmt.Fprintf(builder, "(none)\n")
		return
	}
	wrote := false
	if readme := strings.TrimSpace(metadata.ReadmeMarkdown); readme != "" {
		wrote = true
		fmt.Fprintf(builder, "README.md:\n%s\n", readme)
	}
	topDocs := decodeTopLevelMarkdownDocs(metadata.TopLevelMarkdownDocs)
	if len(topDocs) > 0 {
		names := make([]string, 0, len(topDocs))
		for name := range topDocs {
			names = append(names, name)
		}
		sort.Strings(names)
		for _, name := range names {
			body := strings.TrimSpace(topDocs[name])
			if body == "" {
				continue
			}
			wrote = true
			fmt.Fprintf(builder, "\n%s:\n%s\n", name, body)
		}
	}
	if !wrote {
		fmt.Fprintf(builder, "(none)\n")
	}
}

// writePromptContextSection renders a stable prompt section for version or summary context entries.
func writePromptContextSection(builder *strings.Builder, title string, values map[string]string) {
	fmt.Fprintf(builder, "%s:\n", title)
	if len(values) == 0 {
		fmt.Fprintf(builder, "(none)\n")
		return
	}
	items := sortedPromptContext(values)
	for _, item := range items {
		fmt.Fprintf(builder, "- %s: %s\n", item.ID, item.Summary)
	}
}

// decodeTopLevelMarkdownDocs decodes JSON-encoded top-level markdown docs.
func decodeTopLevelMarkdownDocs(raw string) map[string]string {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return nil
	}
	decoded := make(map[string]string)
	if err := json.Unmarshal([]byte(raw), &decoded); err != nil {
		return nil
	}
	return decoded
}

// projectMetadataContextSummary builds one stable digest string for repo metadata prompt context.
func projectMetadataContextSummary(metadata *core.ArtifactMetadata) string {
	if metadata == nil {
		return ""
	}
	parts := []string{
		formatProjectMetadataRow("artifact_ref", metadata.ArtifactRef.String()),
		formatProjectMetadataRow("current_snapshot", int64String(metadata.CurrentSnapshot)),
		formatProjectMetadataRow("target_commit", metadata.TargetCommit),
		formatProjectMetadataRow("latest_tag", metadata.LatestTag),
		formatProjectMetadataRow("latest_release", metadata.LatestRelease),
		formatProjectMetadataRow("module_version", metadata.ModuleVersion),
		formatProjectMetadataRow("git_describe", metadata.GitDescribe),
		formatProjectMetadataRow("last_processed_commit", metadata.LastProcessedCommit),
		formatProjectMetadataRow("last_structural_commit", metadata.LastStructuralCommit),
	}
	clean := make([]string, 0, len(parts))
	for _, part := range parts {
		if part != "" {
			clean = append(clean, part)
		}
	}
	return strings.Join(clean, "\n")
}

// formatProjectMetadataRow renders one non-empty metadata row.
func formatProjectMetadataRow(label string, value string) string {
	label = strings.TrimSpace(label)
	value = strings.TrimSpace(value)
	if label == "" || value == "" {
		return ""
	}
	return label + ": " + value
}

// int64String renders positive int64 values for prompt metadata context.
func int64String(value int64) string {
	if value <= 0 {
		return ""
	}
	return fmt.Sprintf("%d", value)
}

// ensureLogger defaults to a no-op logger when none is provided.
func ensureLogger(logger ports.Logger) ports.Logger {
	if logger == nil {
		return &noopLogger{}
	}
	return logger
}

// noopLogger implements ports.Logger without emitting logs.
type noopLogger struct{}

// Debug logs a debug-level message.
func (n *noopLogger) Debug(msg string, keyvals ...any) {}

// Info logs an info-level message.
func (n *noopLogger) Info(msg string, keyvals ...any) {}

// Warn logs a warning-level message.
func (n *noopLogger) Warn(msg string, keyvals ...any) {}

// Error logs an error-level message.
func (n *noopLogger) Error(msg string, keyvals ...any) {}

// With returns a derived no-op logger.
func (n *noopLogger) With(keyvals ...any) ports.Logger { return n }

// SetLevel ignores log level updates.
func (n *noopLogger) SetLevel(level ports.LogLevel) {}

// SetReportTimestamp ignores timestamp reporting updates.
func (n *noopLogger) SetReportTimestamp(enabled bool) {}

// SetReportCaller ignores caller reporting updates.
func (n *noopLogger) SetReportCaller(enabled bool) {}

// SetTimeFormat ignores time format updates.
func (n *noopLogger) SetTimeFormat(layout string) {}

// SetPrefix ignores prefix updates.
func (n *noopLogger) SetPrefix(prefix string) {}

// enrichmentModel builds a provenance struct from request settings.
func enrichmentModel(req Request) core.EnrichmentModel {
	return core.EnrichmentModel{
		Provider:    req.SummaryProvider,
		Interface:   req.SummaryInterface,
		Model:       req.SummaryModel,
		Version:     req.SummaryVersion,
		Temperature: req.SummaryTemperature,
	}
}

// uniqueTaskIDs returns a stable list of task target IDs.
func uniqueTaskIDs(tasks []core.IngestTask) []string {
	seen := make(map[string]struct{})
	var ids []string
	for _, task := range tasks {
		if _, ok := seen[task.TargetID]; ok {
			continue
		}
		seen[task.TargetID] = struct{}{}
		ids = append(ids, task.TargetID)
	}
	sort.Strings(ids)
	return ids
}

// mapTasksByID maps tasks by target ID.
func mapTasksByID(tasks []core.IngestTask) map[string]core.IngestTask {
	out := make(map[string]core.IngestTask)
	for _, task := range tasks {
		out[task.TargetID] = task
	}
	return out
}

// mapKeySet converts a map's keys into a string set.
func mapKeySet[T any](values map[string]T) map[string]struct{} {
	if len(values) == 0 {
		return map[string]struct{}{}
	}
	set := make(map[string]struct{}, len(values))
	for key := range values {
		if strings.TrimSpace(key) == "" {
			continue
		}
		set[key] = struct{}{}
	}
	return set
}

// mapKeys returns the keys of a string-set map.
func mapKeys(m map[string]struct{}) []string {
	keys := make([]string, 0, len(m))
	for key := range m {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	return keys
}

// mapKeysSorted returns sorted keys for a dependency set.
func mapKeysSorted(m map[string]struct{}) []string {
	keys := make([]string, 0, len(m))
	for key := range m {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	return keys
}

// prefixWorkIDs builds work IDs for container tasks.
func prefixWorkIDs(ids map[string]struct{}, prefix string) map[string]string {
	out := make(map[string]string)
	for id := range ids {
		out[id] = prefix + id
	}
	return out
}

// uniqueSorted deduplicates and sorts a string slice.
func uniqueSorted(values []string) []string {
	if len(values) == 0 {
		return nil
	}
	seen := make(map[string]struct{}, len(values))
	for _, value := range values {
		if strings.TrimSpace(value) == "" {
			continue
		}
		seen[value] = struct{}{}
	}
	keys := make([]string, 0, len(seen))
	for key := range seen {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	return keys
}

// verifyTaskCoverage ensures each task ID maps to exactly one node type.
func verifyTaskCoverage(tasks map[string]core.IngestTask, blocks, packages, projects map[string]struct{}) error {
	for id := range tasks {
		_, isBlock := blocks[id]
		_, isPackage := packages[id]
		_, isProject := projects[id]
		if isBlock || isPackage || isProject {
			continue
		}
		return fmt.Errorf("task target not found in storage: %s", id)
	}
	return nil
}

// pickVector returns a vector by index, or nil if missing.
func pickVector(vectors [][]float32, index int) []float32 {
	if index < 0 || index >= len(vectors) {
		return nil
	}
	return vectors[index]
}
