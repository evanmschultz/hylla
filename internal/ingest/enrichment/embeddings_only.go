// Package enrichment orchestrates LLM summaries and embeddings after structural ingest.
package enrichment

import (
	"context"
	"fmt"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ingest/poststructural"
)

const embeddingsOnlyDigestTemplate = "embeddings_only"

const embeddingsOnlySnapshotLookupBatchSize = 64

// embeddingsOnlyReuseWriteBatchSize bounds one Dgraph mutation worth of reused embeddings-only updates.
const embeddingsOnlyReuseWriteBatchSize = 128

type embeddingsOnlyOutcome string

const (
	embeddingsOnlyOutcomeEmbedded   embeddingsOnlyOutcome = "embedded"
	embeddingsOnlyOutcomeReused     embeddingsOnlyOutcome = "enrichment_reused"
	embeddingsOnlyOutcomeReembedded embeddingsOnlyOutcome = "reembedded"
	embeddingsOnlyOutcomeSkipped    embeddingsOnlyOutcome = "skipped"
)

// RunEmbeddingsOnly executes the task-aware embeddings-only pipeline for one snapshot.
func (s *Service) RunEmbeddingsOnly(ctx context.Context, req Request) (core.LLMRunReport, error) {
	if s == nil {
		return core.LLMRunReport{}, fmt.Errorf("service is nil")
	}
	if req.ArtifactRef.ArtifactID == "" || req.VersionStart == 0 {
		return core.LLMRunReport{}, fmt.Errorf("artifact_ref or version_start is empty")
	}
	if strings.TrimSpace(req.EmbeddingModel) == "" {
		return core.LLMRunReport{}, fmt.Errorf("embedding model is empty")
	}

	tasks, err := poststructural.ListRunnableTasks(ctx, s.ledger, req.ArtifactRef, req.VersionStart)
	if err != nil {
		return core.LLMRunReport{}, err
	}
	selectedIDs := selectedEmbeddingsOnlyIDs(req)
	if len(selectedIDs) > 0 {
		tasks = filterTasksBySelectedIDs(tasks, selectedIDs)
	}
	if len(tasks) == 0 {
		s.logger.Info("embedding run skipped", "artifact_ref", req.ArtifactRef.String(), "run_id", req.RunID, "ingest_snapshot", req.VersionStart)
		return core.LLMRunReport{}, nil
	}

	taskIDs := poststructural.UniqueTaskIDs(tasks)
	currentBlocks, currentPackages, currentProjects, err := s.loadEnrichmentInputs(ctx, req.ArtifactRef, taskIDs, req.VersionStart)
	if err != nil {
		return core.LLMRunReport{}, err
	}
	taskByID := poststructural.MapTasksByID(tasks)
	taskState := &runTaskState{tasks: taskByID}
	if err := verifyTaskCoverage(taskByID, mapKeySet(currentBlocks), mapKeySet(currentPackages), mapKeySet(currentProjects)); err != nil {
		return core.LLMRunReport{}, err
	}

	previousSnapshot, err := poststructural.ResolvePreviousSnapshot(ctx, s.storage, req.ArtifactRef, req.VersionStart)
	if err != nil {
		return core.LLMRunReport{}, err
	}
	previousBlocks, previousPackages, previousProjects := map[string]core.EnrichmentInput{}, map[string]core.EnrichmentInput{}, map[string]core.EnrichmentInput{}
	blockSnapshots, packageSnapshots, projectSnapshots := map[string]core.EnrichmentSnapshot{}, map[string]core.EnrichmentSnapshot{}, map[string]core.EnrichmentSnapshot{}
	if previousSnapshot != 0 {
		previousBlocks, previousPackages, previousProjects, err = s.loadEnrichmentInputs(ctx, req.ArtifactRef, taskIDs, previousSnapshot)
		if err != nil {
			return core.LLMRunReport{}, err
		}
		blockSnapshots, packageSnapshots, projectSnapshots, err = s.loadEnrichmentSnapshots(ctx, req.ArtifactRef, previousSnapshot, currentBlocks, currentPackages, currentProjects)
		if err != nil {
			return core.LLMRunReport{}, err
		}
	}

	total := len(taskIDs)
	s.logger.Info("embedding run starting", "artifact_ref", req.ArtifactRef.String(), "run_id", req.RunID, "ingest_snapshot", req.VersionStart, "tasks", total)
	s.reportProgress(req, core.ProgressUpdate{
		Phase:     core.ProgressPhaseEmbeddings,
		Completed: 0,
		Total:     total,
		Message:   fmt.Sprintf("%s 0/%d", core.ProgressPhaseEmbeddings, total),
	})

	budget := newBudgetState(req)
	completed := 0
	embedded := 0
	reused := 0
	reembedded := 0
	skipped := 0
	type pendingEmbeddingsOnlyReuse struct {
		input  core.EnrichmentInput
		update core.EnrichmentUpdate
		digest string
	}
	pendingReused := make([]pendingEmbeddingsOnlyReuse, 0, embeddingsOnlyReuseWriteBatchSize)
	recordCompletion := func(input core.EnrichmentInput, outcome embeddingsOnlyOutcome) {
		progress := completionProgress{Completed: completed + 1, Total: total}
		s.logEmbeddingsOnlyCompleted(req, input, outcome, progress)
		switch outcome {
		case embeddingsOnlyOutcomeEmbedded:
			embedded++
		case embeddingsOnlyOutcomeReused:
			reused++
		case embeddingsOnlyOutcomeReembedded:
			reembedded++
		case embeddingsOnlyOutcomeSkipped:
			skipped++
		}
		completed++
		s.reportProgress(req, core.ProgressUpdate{
			Phase:     core.ProgressPhaseEmbeddings,
			Completed: completed,
			Total:     total,
			Message:   fmt.Sprintf("%s %d/%d", core.ProgressPhaseEmbeddings, completed, total),
		})
	}
	flushPendingReused := func() error {
		if len(pendingReused) == 0 {
			return nil
		}
		updates := make([]core.EnrichmentUpdate, 0, len(pendingReused))
		ids := make([]string, 0, len(pendingReused))
		for _, pending := range pendingReused {
			updates = append(updates, pending.update)
			ids = append(ids, pending.input.ID)
		}
		if err := s.writeEnrichmentWithRetry(ctx, req, updates, "", strings.Join(ids, ",")); err != nil {
			for _, pending := range pendingReused {
				task, _ := taskState.task(pending.input.ID)
				_ = s.markTaskFailed(ctx, pending.input.ID, taskState, task.Attempts+1, err)
			}
			return err
		}
		for _, pending := range pendingReused {
			if err := s.markTasksEnriched(ctx, []string{pending.input.ID}, taskState, pending.digest, pending.update.EnrichedAt); err != nil {
				return err
			}
			recordCompletion(pending.input, embeddingsOnlyOutcomeReused)
		}
		pendingReused = pendingReused[:0]
		return nil
	}
	for _, id := range taskIDs {
		var currentInput core.EnrichmentInput
		var previousInput core.EnrichmentInput
		var previousEnrichmentSnapshot core.EnrichmentSnapshot
		switch {
		case currentBlocks[id].ID != "":
			currentInput = currentBlocks[id]
			previousInput = previousBlocks[id]
			previousEnrichmentSnapshot = blockSnapshots[id]
		case currentPackages[id].ID != "":
			currentInput = currentPackages[id]
			previousInput = previousPackages[id]
			previousEnrichmentSnapshot = packageSnapshots[id]
		case currentProjects[id].ID != "":
			currentInput = currentProjects[id]
			previousInput = previousProjects[id]
			previousEnrichmentSnapshot = projectSnapshots[id]
		default:
			return core.LLMRunReport{}, fmt.Errorf("missing enrichment input for task %s", id)
		}
		digest, err := embeddingsOnlyInputDigest(currentInput)
		if err != nil {
			return core.LLMRunReport{}, err
		}
		now := time.Now().UTC()
		shouldCopyForward, err := poststructural.ShouldCopyForward(ctx, s.ledger, req.ArtifactRef, []string{currentInput.ID}, req.VersionStart, digest, previousSnapshot)
		if err != nil {
			return core.LLMRunReport{}, err
		}
		if (shouldCopyForward || unchangedForEmbeddingsOnly(currentInput, previousInput)) && previousEnrichmentSnapshot.ID != "" {
			update := poststructural.BuildCopyForwardUpdate(previousEnrichmentSnapshot, poststructural.CopyForwardUpdateRequest{
				ArtifactRef:            req.ArtifactRef,
				ID:                     currentInput.ID,
				NodeType:               currentInput.NodeType,
				VersionStart:           req.VersionStart,
				RunID:                  req.RunID,
				Model:                  enrichmentModel(req),
				PreserveSummaryContext: true,
				Enriched:               previousEnrichmentSnapshot.Enriched,
				EnrichedAt:             now,
			})
			pendingReused = append(pendingReused, pendingEmbeddingsOnlyReuse{
				input:  currentInput,
				update: update,
				digest: digest,
			})
			if len(pendingReused) >= embeddingsOnlyReuseWriteBatchSize {
				if err := flushPendingReused(); err != nil {
					return budget.report(), err
				}
			}
			continue
		}
		if err := flushPendingReused(); err != nil {
			return budget.report(), err
		}
		if !embeddingsOnlyInputRequiresWrite(currentInput) {
			if err := s.markTasksEnriched(ctx, []string{currentInput.ID}, taskState, digest, now); err != nil {
				return budget.report(), err
			}
			recordCompletion(currentInput, embeddingsOnlyOutcomeSkipped)
			continue
		}
		update, err := s.buildEmbeddingsOnlyUpdate(ctx, req, currentInput, budget, now)
		if err != nil {
			task, _ := taskState.task(currentInput.ID)
			_ = s.markTaskFailed(ctx, currentInput.ID, taskState, task.Attempts+1, err)
			return budget.report(), err
		}
		if err := s.writeEnrichmentWithRetry(ctx, req, []core.EnrichmentUpdate{update}, currentInput.NodeType, currentInput.ID); err != nil {
			task, _ := taskState.task(currentInput.ID)
			_ = s.markTaskFailed(ctx, currentInput.ID, taskState, task.Attempts+1, err)
			return budget.report(), err
		}
		if err := s.markTasksEnriched(ctx, []string{currentInput.ID}, taskState, digest, now); err != nil {
			return budget.report(), err
		}
		outcome := embeddingsOnlyOutcomeReembedded
		if previousEnrichmentSnapshot.ID == "" {
			outcome = embeddingsOnlyOutcomeEmbedded
		}
		recordCompletion(currentInput, outcome)
	}
	if err := flushPendingReused(); err != nil {
		return budget.report(), err
	}

	fields := []any{
		"artifact_ref", req.ArtifactRef.String(),
		"run_id", req.RunID,
		"ingest_snapshot", req.VersionStart,
		"enrichment_targets", total,
		"embedded", embedded,
		"enrichment_reused", reused,
		"reembedded", reembedded,
		"skipped", skipped,
		"embedding_calls", budget.totals.EmbeddingCalls,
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
	fields = appendRunCompletionTelemetryFields(fields, "embedding", budget.latestEmbeddingTelemetry)
	s.logger.Info("embedding run completed", fields...)
	return budget.report(), nil
}

// loadEnrichmentInputs loads block, package, and project inputs for one snapshot.
func (s *Service) loadEnrichmentInputs(ctx context.Context, artifactRef core.ArtifactRef, ids []string, snapshot int64) (map[string]core.EnrichmentInput, map[string]core.EnrichmentInput, map[string]core.EnrichmentInput, error) {
	blockInputs, err := s.storage.LoadBlockEnrichmentInputs(ctx, artifactRef, ids, snapshot)
	if err != nil {
		return nil, nil, nil, err
	}
	packageInputs, err := s.storage.LoadPackageEnrichmentInputs(ctx, artifactRef, ids, snapshot)
	if err != nil {
		return nil, nil, nil, err
	}
	projectInputs, err := s.storage.LoadProjectEnrichmentInputs(ctx, artifactRef, ids, snapshot)
	if err != nil {
		return nil, nil, nil, err
	}
	return blockInputs, packageInputs, projectInputs, nil
}

// loadEnrichmentSnapshots loads prior snapshots for the current task sets.
func (s *Service) loadEnrichmentSnapshots(ctx context.Context, artifactRef core.ArtifactRef, snapshot int64, blockInputs, packageInputs, projectInputs map[string]core.EnrichmentInput) (map[string]core.EnrichmentSnapshot, map[string]core.EnrichmentSnapshot, map[string]core.EnrichmentSnapshot, error) {
	blockSnapshots := make(map[string]core.EnrichmentSnapshot)
	if len(blockInputs) > 0 {
		var err error
		blockSnapshots, err = s.loadSnapshotsChunked(ctx, artifactRef, mapKeys(mapKeySet(blockInputs)), snapshot, core.EnrichmentNodeBlock)
		if err != nil {
			return nil, nil, nil, err
		}
	}
	packageSnapshots := make(map[string]core.EnrichmentSnapshot)
	if len(packageInputs) > 0 {
		var err error
		packageSnapshots, err = s.loadSnapshotsChunked(ctx, artifactRef, mapKeys(mapKeySet(packageInputs)), snapshot, core.EnrichmentNodePackage)
		if err != nil {
			return nil, nil, nil, err
		}
	}
	projectSnapshots := make(map[string]core.EnrichmentSnapshot)
	if len(projectInputs) > 0 {
		var err error
		projectSnapshots, err = s.loadSnapshotsChunked(ctx, artifactRef, mapKeys(mapKeySet(projectInputs)), snapshot, core.EnrichmentNodeProject)
		if err != nil {
			return nil, nil, nil, err
		}
	}
	return blockSnapshots, packageSnapshots, projectSnapshots, nil
}

// loadSnapshotsChunked loads prior snapshots in bounded chunks to avoid oversized Dgraph gRPC responses.
func (s *Service) loadSnapshotsChunked(ctx context.Context, artifactRef core.ArtifactRef, ids []string, snapshot int64, nodeType core.EnrichmentNodeType) (map[string]core.EnrichmentSnapshot, error) {
	if len(ids) == 0 {
		return map[string]core.EnrichmentSnapshot{}, nil
	}
	out := make(map[string]core.EnrichmentSnapshot, len(ids))
	for start := 0; start < len(ids); start += embeddingsOnlySnapshotLookupBatchSize {
		end := start + embeddingsOnlySnapshotLookupBatchSize
		if end > len(ids) {
			end = len(ids)
		}
		chunk, err := poststructural.LoadSnapshots(ctx, s.storage, artifactRef, ids[start:end], snapshot, nodeType)
		if err != nil {
			return nil, err
		}
		for id, snapshot := range chunk {
			out[id] = snapshot
		}
	}
	return out, nil
}

// buildEmbeddingsOnlyUpdate generates the fresh embedding update for one changed input.
func (s *Service) buildEmbeddingsOnlyUpdate(ctx context.Context, req Request, input core.EnrichmentInput, budget *budgetState, now time.Time) (core.EnrichmentUpdate, error) {
	parts := make([]string, 0, 2)
	content := strings.TrimSpace(input.Content)
	docstring := strings.TrimSpace(input.Docstring)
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
	recordedCalls := budget.totals.EmbeddingCalls
	result, err := s.embedWithRetry(ctx, req, parts, budget, []any{
		"node_type", input.NodeType,
		"node_id", input.ID,
	}, input.NodeType, []string{input.ID})
	if err != nil {
		return core.EnrichmentUpdate{}, err
	}
	if result.Telemetry.HasData() && budget.totals.EmbeddingCalls == recordedCalls {
		recordedAt := time.Now().UTC()
		budget.recordEmbeddingCall(req, result.Telemetry, input.NodeType, []string{input.ID}, recordedAt)
		s.logLLMCall(req, core.LLMOperationEmbedding, result.Telemetry, input.NodeType, []string{input.ID}, recordedAt)
	}
	docstringAccuracy := core.DocstringAccuracyUnknown
	docstringCompleteness := core.DocstringCompletenessUnknown
	if docstring == "" {
		docstringAccuracy = core.DocstringAccuracyNotApplicable
		docstringCompleteness = core.DocstringCompletenessNotApplicable
	}
	return core.EnrichmentUpdate{
		ArtifactRef:           req.ArtifactRef,
		ID:                    input.ID,
		NodeType:              input.NodeType,
		VersionStart:          req.VersionStart,
		Summary:               "",
		SummaryEmbedding:      nil,
		ContentEmbedding:      pickVector(result.Vectors, contentIndex),
		DocstringEmbedding:    pickVector(result.Vectors, docIndex),
		SummaryContextIDs:     nil,
		DocstringAccuracy:     docstringAccuracy,
		DocstringCompleteness: docstringCompleteness,
		ImportantComments:     nil,
		ImportantCommentTypes: nil,
		Enriched:              false,
		EnrichedAt:            now,
		EnrichmentModel:       enrichmentModel(req),
		EnrichmentRunID:       req.RunID,
	}, nil
}

// embeddingsOnlyInputDigest computes the digest used to detect unchanged embedding inputs.
func embeddingsOnlyInputDigest(input core.EnrichmentInput) (string, error) {
	return poststructural.InputDigest(input.NodeType, input.BlockKind, embeddingsOnlyDigestTemplate, strings.TrimSpace(input.Content), strings.TrimSpace(input.Docstring), nil, nil, nil)
}

// unchangedForEmbeddingsOnly reports whether the embeddable text is unchanged between snapshots.
func unchangedForEmbeddingsOnly(currentInput, previousInput core.EnrichmentInput) bool {
	if previousInput.ID == "" {
		return false
	}
	currentDigest, err := embeddingsOnlyInputDigest(currentInput)
	if err != nil {
		return false
	}
	previousDigest, err := embeddingsOnlyInputDigest(previousInput)
	if err != nil {
		return false
	}
	return currentDigest == previousDigest
}

// embeddingsOnlyInputRequiresWrite reports whether one input needs fresh content/docstring embeddings.
func embeddingsOnlyInputRequiresWrite(input core.EnrichmentInput) bool {
	return strings.TrimSpace(input.Content) != "" || strings.TrimSpace(input.Docstring) != ""
}

// selectedEmbeddingsOnlyIDs returns the explicit target IDs for embeddings-only runs when provided.
func selectedEmbeddingsOnlyIDs(req Request) map[string]struct{} {
	selected := make(map[string]struct{})
	for _, id := range req.BlockIDs {
		if strings.TrimSpace(id) == "" {
			continue
		}
		selected[id] = struct{}{}
	}
	for _, id := range req.PackageIDs {
		if strings.TrimSpace(id) == "" {
			continue
		}
		selected[id] = struct{}{}
	}
	for _, id := range req.ProjectIDs {
		if strings.TrimSpace(id) == "" {
			continue
		}
		selected[id] = struct{}{}
	}
	return selected
}

// filterTasksBySelectedIDs narrows runnable tasks to the currently selected target IDs.
func filterTasksBySelectedIDs(tasks []core.IngestTask, selected map[string]struct{}) []core.IngestTask {
	if len(selected) == 0 {
		return tasks
	}
	filtered := make([]core.IngestTask, 0, len(tasks))
	for _, task := range tasks {
		if _, ok := selected[task.TargetID]; !ok {
			continue
		}
		filtered = append(filtered, task)
	}
	return filtered
}
