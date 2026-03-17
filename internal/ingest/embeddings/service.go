// Package embeddings runs embedding-only enrichment workflows.
package embeddings

import (
	"context"
	"fmt"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// Storage defines the storage operations required for embedding-only runs.
type Storage interface {
	// LoadBlockEnrichmentInputs returns block inputs for embedding generation.
	LoadBlockEnrichmentInputs(ctx context.Context, repoRef core.ArtifactRef, ids []string, snapshot int64) (map[string]core.EnrichmentInput, error)
	// LoadPackageEnrichmentInputs returns package inputs for embedding generation.
	LoadPackageEnrichmentInputs(ctx context.Context, repoRef core.ArtifactRef, ids []string, snapshot int64) (map[string]core.EnrichmentInput, error)
	// LoadProjectEnrichmentInputs returns project inputs for embedding generation.
	LoadProjectEnrichmentInputs(ctx context.Context, repoRef core.ArtifactRef, ids []string, snapshot int64) (map[string]core.EnrichmentInput, error)
	// WriteEnrichment persists embedding updates.
	WriteEnrichment(ctx context.Context, updates []core.EnrichmentUpdate) error
}

// Embedder defines the embedding provider surface used by this service.
type Embedder interface {
	// Embed generates embeddings for the provided inputs.
	Embed(ctx context.Context, req core.EmbeddingRequest) (core.EmbeddingResult, error)
}

// Service orchestrates embedding-only runs.
type Service struct {
	storage  Storage      // storage persists embedding updates.
	embedder Embedder     // embedder produces embeddings.
	logger   ports.Logger // logger reports embed lifecycle events.
	tokens   tokenCounter // tokens sizes embedding inputs before provider calls.
}

const (
	// retryBaseDelay sets the initial delay for embedding retries.
	retryBaseDelay = 500 * time.Millisecond
	// retryMaxDelay caps the exponential backoff delay for retries.
	retryMaxDelay = 10 * time.Second
)

// Request describes an embedding-only run for a snapshot.
type Request struct {
	ArtifactRef             core.ArtifactRef             // ArtifactRef scopes the embedding run.
	RunID                   string                       // RunID tags the embedding run.
	VersionStart            int64                        // VersionStart is the snapshot to embed.
	BlockIDs                []string                     // BlockIDs lists block IDs to embed.
	PackageIDs              []string                     // PackageIDs lists package IDs to embed.
	ProjectIDs              []string                     // ProjectIDs lists project IDs to embed.
	EmbeddingModel          string                       // EmbeddingModel selects the embedding model.
	EmbeddingDimensions     int                          // EmbeddingDimensions selects embedding size when supported.
	EmbeddingRetryMax       int                          // EmbeddingRetryMax overrides provider retries.
	EmbeddingBudgetCalls    int                          // EmbeddingBudgetCalls caps embedding API calls.
	EmbeddingBudgetInputs   int                          // EmbeddingBudgetInputs caps total embedding inputs.
	EmbeddingMaxInputTokens int                          // EmbeddingMaxInputTokens caps one provider input before oversize handling.
	EmbeddingChunkTokens    int                          // EmbeddingChunkTokens targets chunk size for oversized inputs.
	EmbeddingOversizePolicy core.EmbeddingOversizePolicy // EmbeddingOversizePolicy selects chunk_average|truncate|skip behavior.
	Timeout                 time.Duration                // Timeout bounds provider calls.
	Progress                core.ProgressReporter        // Progress reports embedding-only progress updates when configured.
}

// NewService constructs an embedding-only service.
func NewService(storage Storage, embedder Embedder, logger ports.Logger) (*Service, error) {
	if storage == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	if embedder == nil {
		return nil, fmt.Errorf("embedder is nil")
	}
	if logger == nil {
		return nil, fmt.Errorf("logger is nil")
	}
	return &Service{storage: storage, embedder: embedder, logger: logger, tokens: newTiktokenCounter()}, nil
}

// Run executes the embedding-only workflow for the requested nodes.
func (s *Service) Run(ctx context.Context, req Request) error {
	if s == nil {
		return fmt.Errorf("service is nil")
	}
	if req.ArtifactRef.ArtifactID == "" || req.VersionStart == 0 {
		return fmt.Errorf("artifact_ref or version_start is empty")
	}
	if strings.TrimSpace(req.EmbeddingModel) == "" {
		return fmt.Errorf("embedding model is empty")
	}

	budget := newEmbeddingBudget(req)
	updates := make([]core.EnrichmentUpdate, 0, len(req.BlockIDs)+len(req.PackageIDs)+len(req.ProjectIDs))
	s.logger.Info("embedding run starting", "artifact_ref", req.ArtifactRef.String(), "run_id", req.RunID, "ingest_snapshot", req.VersionStart)

	var blockInputs map[string]core.EnrichmentInput
	var packageInputs map[string]core.EnrichmentInput
	var projectInputs map[string]core.EnrichmentInput
	if len(req.BlockIDs) > 0 {
		inputs, err := s.storage.LoadBlockEnrichmentInputs(ctx, req.ArtifactRef, req.BlockIDs, req.VersionStart)
		if err != nil {
			return err
		}
		blockInputs = inputs
	}
	if len(req.PackageIDs) > 0 {
		inputs, err := s.storage.LoadPackageEnrichmentInputs(ctx, req.ArtifactRef, req.PackageIDs, req.VersionStart)
		if err != nil {
			return err
		}
		packageInputs = inputs
	}
	if len(req.ProjectIDs) > 0 {
		inputs, err := s.storage.LoadProjectEnrichmentInputs(ctx, req.ArtifactRef, req.ProjectIDs, req.VersionStart)
		if err != nil {
			return err
		}
		projectInputs = inputs
	}

	total := countEmbeddableInputs(blockInputs) + countEmbeddableInputs(packageInputs) + countEmbeddableInputs(projectInputs)
	if total == 0 {
		s.logger.Info("embedding run skipped", "artifact_ref", req.ArtifactRef.String(), "run_id", req.RunID, "ingest_snapshot", req.VersionStart)
		return nil
	}
	tracker := newProgressTracker(total)
	s.reportProgress(req, core.ProgressUpdate{
		Phase:     core.ProgressPhaseEmbeddings,
		Completed: 0,
		Total:     total,
		Message:   fmt.Sprintf("%s 0/%d", core.ProgressPhaseEmbeddings, total),
	})

	if len(blockInputs) > 0 {
		blockUpdates, err := s.embedInputs(ctx, req, blockInputs, budget, tracker)
		if err != nil {
			return err
		}
		updates = append(updates, blockUpdates...)
	}
	if len(packageInputs) > 0 {
		packageUpdates, err := s.embedInputs(ctx, req, packageInputs, budget, tracker)
		if err != nil {
			return err
		}
		updates = append(updates, packageUpdates...)
	}
	if len(projectInputs) > 0 {
		projectUpdates, err := s.embedInputs(ctx, req, projectInputs, budget, tracker)
		if err != nil {
			return err
		}
		updates = append(updates, projectUpdates...)
	}
	if len(updates) == 0 {
		return nil
	}
	if err := s.storage.WriteEnrichment(ctx, updates); err != nil {
		return err
	}
	s.logger.Info("embedding run completed", "artifact_ref", req.ArtifactRef.String(), "run_id", req.RunID, "ingest_snapshot", req.VersionStart, "updates", len(updates))
	return nil
}

// embedInputs generates embeddings for a map of enrichment inputs.
func (s *Service) embedInputs(ctx context.Context, req Request, inputs map[string]core.EnrichmentInput, budget *embeddingBudget, tracker *progressTracker) ([]core.EnrichmentUpdate, error) {
	updates := make([]core.EnrichmentUpdate, 0, len(inputs))
	for _, input := range inputs {
		update, ok, err := s.embedInput(ctx, req, input, budget)
		if err != nil {
			return nil, err
		}
		if ok {
			updates = append(updates, update)
			s.advanceProgress(req, tracker)
		}
	}
	return updates, nil
}

// embedInput performs embedding generation for a single node.
func (s *Service) embedInput(ctx context.Context, req Request, input core.EnrichmentInput, budget *embeddingBudget) (core.EnrichmentUpdate, bool, error) {
	content := strings.TrimSpace(input.Content)
	docstring := strings.TrimSpace(input.Docstring)
	if content == "" && docstring == "" {
		return core.EnrichmentUpdate{}, false, nil
	}
	parts := make([]string, 0, 2)
	contentIndex := -1
	if content != "" {
		contentIndex = len(parts)
		parts = append(parts, content)
	}
	docIndex := -1
	if docstring != "" {
		docIndex = len(parts)
		parts = append(parts, docstring)
	}
	result, err := s.embedWithRetry(ctx, req, parts, budget, []any{
		"node_type", input.NodeType,
		"node_id", input.ID,
	})
	if err != nil {
		return core.EnrichmentUpdate{}, false, err
	}
	contentEmbedding := pickVector(result.Vectors, contentIndex)
	docstringEmbedding := pickVector(result.Vectors, docIndex)
	docstringAccuracy := core.DocstringAccuracyUnknown
	docstringCompleteness := core.DocstringCompletenessUnknown
	if docstring == "" {
		docstringAccuracy = core.DocstringAccuracyNotApplicable
		docstringCompleteness = core.DocstringCompletenessNotApplicable
	}
	update := core.EnrichmentUpdate{
		ArtifactRef:           req.ArtifactRef,
		ID:                    input.ID,
		NodeType:              input.NodeType,
		VersionStart:          req.VersionStart,
		Summary:               "",
		SummaryEmbedding:      nil,
		ContentEmbedding:      contentEmbedding,
		DocstringEmbedding:    docstringEmbedding,
		DocstringAccuracy:     docstringAccuracy,
		DocstringCompleteness: docstringCompleteness,
		Enriched:              false,
		EnrichmentModel:       core.EnrichmentModel{Model: req.EmbeddingModel},
		EnrichmentRunID:       req.RunID,
	}
	return update, true, nil
}

// embedWithRetry runs embedding calls with exponential backoff between attempts.
func (s *Service) embedWithRetry(ctx context.Context, req Request, inputs []string, budget *embeddingBudget, logFields []any) (core.EmbeddingResult, error) {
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
		if err := budget.consume(len(resolvedInputs)); err != nil {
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
			s.logger.Warn("embedding request failed", append(fields, "attempt", attempt, "error", err)...)
			continue
		}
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
	return core.EmbeddingResult{Model: result.Model, Vectors: vectors}, nil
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

// pickVector safely returns the vector at index when available.
func pickVector(vectors [][]float32, idx int) []float32 {
	if idx < 0 || idx >= len(vectors) {
		return nil
	}
	return vectors[idx]
}

// embeddingBudget tracks embedding call limits.
type embeddingBudget struct {
	limitCalls      bool // limitCalls enforces call budgets.
	limitInputs     bool // limitInputs enforces input budgets.
	remainingCalls  int  // remainingCalls tracks available calls.
	remainingInputs int  // remainingInputs tracks available inputs.
}

// newEmbeddingBudget initializes embedding call limits from the request.
func newEmbeddingBudget(req Request) *embeddingBudget {
	return &embeddingBudget{
		limitCalls:      req.EmbeddingBudgetCalls > 0,
		limitInputs:     req.EmbeddingBudgetInputs > 0,
		remainingCalls:  req.EmbeddingBudgetCalls,
		remainingInputs: req.EmbeddingBudgetInputs,
	}
}

// consume decrements remaining budget and errors when limits are exceeded.
func (b *embeddingBudget) consume(inputs int) error {
	if b == nil {
		return nil
	}
	if b.limitCalls {
		if b.remainingCalls <= 0 {
			return fmt.Errorf("embedding budget calls exceeded")
		}
		b.remainingCalls--
	}
	if b.limitInputs {
		if inputs > b.remainingInputs {
			return fmt.Errorf("embedding budget inputs exceeded")
		}
		b.remainingInputs -= inputs
	}
	return nil
}

// progressTracker keeps embedding progress totals and counters.
type progressTracker struct {
	total     int
	completed int
}

// newProgressTracker initializes a tracker for the total work items.
func newProgressTracker(total int) *progressTracker {
	return &progressTracker{total: total}
}

// advanceProgress increments progress and emits a progress update.
func (s *Service) advanceProgress(req Request, tracker *progressTracker) {
	if tracker == nil || tracker.total <= 0 {
		return
	}
	tracker.completed++
	s.reportProgress(req, core.ProgressUpdate{
		Phase:     core.ProgressPhaseEmbeddings,
		Completed: tracker.completed,
		Total:     tracker.total,
		Message:   fmt.Sprintf("%s %d/%d", core.ProgressPhaseEmbeddings, tracker.completed, tracker.total),
	})
}

// reportProgress emits embedding progress updates through the configured reporter.
func (s *Service) reportProgress(req Request, update core.ProgressUpdate) {
	if s == nil {
		return
	}
	if update.Phase == "" {
		update.Phase = core.ProgressPhaseEmbeddings
	}
	if update.Total <= 0 {
		return
	}
	if strings.TrimSpace(update.Message) == "" {
		update.Message = fmt.Sprintf("%s %d/%d", update.Phase, update.Completed, update.Total)
	}
	if req.Progress != nil {
		req.Progress(update)
		s.logger.Debug("embedding progress", "phase", update.Phase, "completed", update.Completed, "total", update.Total, "message", update.Message)
		return
	}
	s.logger.Info("embedding progress", "phase", update.Phase, "completed", update.Completed, "total", update.Total, "message", update.Message)
}

// countEmbeddableInputs returns the number of inputs with content or docstrings.
func countEmbeddableInputs(inputs map[string]core.EnrichmentInput) int {
	total := 0
	for _, input := range inputs {
		if strings.TrimSpace(input.Content) != "" || strings.TrimSpace(input.Docstring) != "" {
			total++
		}
	}
	return total
}
