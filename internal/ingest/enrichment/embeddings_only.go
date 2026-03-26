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

type embeddingsOnlyOutcome string

const (
	embeddingsOnlyOutcomeEmbedded    embeddingsOnlyOutcome = "embedded"
	embeddingsOnlyOutcomeCopyForward embeddingsOnlyOutcome = "copy_forward"
	embeddingsOnlyOutcomeReembedded  embeddingsOnlyOutcome = "reembedded"
	embeddingsOnlyOutcomeSkipped     embeddingsOnlyOutcome = "skipped"
)

// RunEmbeddingsOnly executes the task-aware embeddings-only pipeline for one snapshot.
func (s *Service) RunEmbeddingsOnly(ctx context.Context, req Request) error {
	if s == nil {
		return fmt.Errorf("service is nil")
	}
	if req.ArtifactRef.ArtifactID == "" || req.VersionStart == 0 {
		return fmt.Errorf("artifact_ref or version_start is empty")
	}
	if strings.TrimSpace(req.EmbeddingModel) == "" {
		return fmt.Errorf("embedding model is empty")
	}

	tasks, err := poststructural.ListRunnableTasks(ctx, s.ledger, req.ArtifactRef, req.VersionStart)
	if err != nil {
		return err
	}
	selectedIDs := selectedEmbeddingsOnlyIDs(req)
	if len(selectedIDs) > 0 {
		tasks = filterTasksBySelectedIDs(tasks, selectedIDs)
	}
	if len(tasks) == 0 {
		s.logger.Info("embedding run skipped", "artifact_ref", req.ArtifactRef.String(), "run_id", req.RunID, "ingest_snapshot", req.VersionStart)
		return nil
	}

	taskIDs := poststructural.UniqueTaskIDs(tasks)
	currentBlocks, currentPackages, currentProjects, err := s.loadEnrichmentInputs(ctx, req.ArtifactRef, taskIDs, req.VersionStart)
	if err != nil {
		return err
	}
	taskByID := poststructural.MapTasksByID(tasks)
	if err := verifyTaskCoverage(taskByID, mapKeySet(currentBlocks), mapKeySet(currentPackages), mapKeySet(currentProjects)); err != nil {
		return err
	}

	previousSnapshot, err := poststructural.ResolvePreviousSnapshot(ctx, s.storage, req.ArtifactRef, req.VersionStart)
	if err != nil {
		return err
	}
	previousBlocks, previousPackages, previousProjects := map[string]core.EnrichmentInput{}, map[string]core.EnrichmentInput{}, map[string]core.EnrichmentInput{}
	blockSnapshots, packageSnapshots, projectSnapshots := map[string]core.EnrichmentSnapshot{}, map[string]core.EnrichmentSnapshot{}, map[string]core.EnrichmentSnapshot{}
	if previousSnapshot != 0 {
		previousBlocks, previousPackages, previousProjects, err = s.loadEnrichmentInputs(ctx, req.ArtifactRef, taskIDs, previousSnapshot)
		if err != nil {
			return err
		}
		blockSnapshots, packageSnapshots, projectSnapshots, err = s.loadEnrichmentSnapshots(ctx, req.ArtifactRef, previousSnapshot, currentBlocks, currentPackages, currentProjects)
		if err != nil {
			return err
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
	copyForwarded := 0
	reembedded := 0
	skipped := 0
	for _, id := range taskIDs {
		var outcome embeddingsOnlyOutcome
		var currentInput core.EnrichmentInput
		switch {
		case currentBlocks[id].ID != "":
			currentInput = currentBlocks[id]
			outcome, err = s.processEmbeddingsOnlyInput(ctx, req, taskByID, currentInput, previousBlocks[id], blockSnapshots[id], previousSnapshot, budget)
			if err != nil {
				return err
			}
		case currentPackages[id].ID != "":
			currentInput = currentPackages[id]
			outcome, err = s.processEmbeddingsOnlyInput(ctx, req, taskByID, currentInput, previousPackages[id], packageSnapshots[id], previousSnapshot, budget)
			if err != nil {
				return err
			}
		case currentProjects[id].ID != "":
			currentInput = currentProjects[id]
			outcome, err = s.processEmbeddingsOnlyInput(ctx, req, taskByID, currentInput, previousProjects[id], projectSnapshots[id], previousSnapshot, budget)
			if err != nil {
				return err
			}
		default:
			return fmt.Errorf("missing enrichment input for task %s", id)
		}
		progress := completionProgress{Completed: completed + 1, Total: total}
		s.logEmbeddingsOnlyCompleted(req, currentInput, outcome, progress)
		switch outcome {
		case embeddingsOnlyOutcomeEmbedded:
			embedded++
		case embeddingsOnlyOutcomeCopyForward:
			copyForwarded++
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

	s.logger.Info("embedding run completed", "artifact_ref", req.ArtifactRef.String(), "run_id", req.RunID, "ingest_snapshot", req.VersionStart, "tasks", total, "embedded", embedded, "copy_forwarded", copyForwarded, "reembedded", reembedded, "skipped", skipped)
	return nil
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

// processEmbeddingsOnlyInput applies copy-forward or fresh embedding work for one task input.
func (s *Service) processEmbeddingsOnlyInput(ctx context.Context, req Request, tasks map[string]core.IngestTask, currentInput, previousInput core.EnrichmentInput, previousSnapshot core.EnrichmentSnapshot, previousSnapshotStart int64, budget *budgetState) (embeddingsOnlyOutcome, error) {
	digest, err := embeddingsOnlyInputDigest(currentInput)
	if err != nil {
		return "", err
	}
	now := time.Now().UTC()
	shouldCopyForward, err := poststructural.ShouldCopyForward(ctx, s.ledger, req.ArtifactRef, []string{currentInput.ID}, req.VersionStart, digest, previousSnapshotStart)
	if err != nil {
		return "", err
	}
	if (shouldCopyForward || unchangedForEmbeddingsOnly(currentInput, previousInput)) && previousSnapshot.ID != "" {
		if err := s.copyForwardEmbeddingsOnly(ctx, req, tasks, currentInput, previousSnapshot, digest, now); err != nil {
			return "", err
		}
		return embeddingsOnlyOutcomeCopyForward, nil
	}
	if !embeddingsOnlyInputRequiresWrite(currentInput) {
		if err := s.markTasksEnriched(ctx, []string{currentInput.ID}, tasks, digest, now); err != nil {
			return "", err
		}
		return embeddingsOnlyOutcomeSkipped, nil
	}
	update, err := s.buildEmbeddingsOnlyUpdate(ctx, req, currentInput, budget, now)
	if err != nil {
		_ = s.markTaskFailed(ctx, currentInput.ID, tasks, tasks[currentInput.ID].Attempts+1, err)
		return "", err
	}
	if err := s.writeEnrichmentWithRetry(ctx, req, []core.EnrichmentUpdate{update}, currentInput.NodeType, currentInput.ID); err != nil {
		_ = s.markTaskFailed(ctx, currentInput.ID, tasks, tasks[currentInput.ID].Attempts+1, err)
		return "", err
	}
	if err := s.markTasksEnriched(ctx, []string{currentInput.ID}, tasks, digest, now); err != nil {
		return "", err
	}
	if previousSnapshot.ID == "" {
		return embeddingsOnlyOutcomeEmbedded, nil
	}
	return embeddingsOnlyOutcomeReembedded, nil
}

// copyForwardEmbeddingsOnly reuses a prior snapshot for an unchanged embeddings-only task.
func (s *Service) copyForwardEmbeddingsOnly(ctx context.Context, req Request, tasks map[string]core.IngestTask, input core.EnrichmentInput, snapshot core.EnrichmentSnapshot, digest string, now time.Time) error {
	update := poststructural.BuildCopyForwardUpdate(snapshot, poststructural.CopyForwardUpdateRequest{
		ArtifactRef:            req.ArtifactRef,
		ID:                     input.ID,
		NodeType:               input.NodeType,
		VersionStart:           req.VersionStart,
		RunID:                  req.RunID,
		Model:                  enrichmentModel(req),
		PreserveSummaryContext: true,
		Enriched:               snapshot.Enriched,
		EnrichedAt:             now,
	})
	if err := s.writeEnrichmentWithRetry(ctx, req, []core.EnrichmentUpdate{update}, input.NodeType, input.ID); err != nil {
		_ = s.markTaskFailed(ctx, input.ID, tasks, tasks[input.ID].Attempts+1, err)
		return err
	}
	return s.markTasksEnriched(ctx, []string{input.ID}, tasks, digest, now)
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
	result, err := s.embedWithRetry(ctx, req, parts, budget, []any{
		"node_type", input.NodeType,
		"node_id", input.ID,
	})
	if err != nil {
		return core.EnrichmentUpdate{}, err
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
	return poststructural.InputDigest(input.NodeType, input.BlockKind, embeddingsOnlyDigestTemplate, strings.TrimSpace(input.Content), strings.TrimSpace(input.Docstring), nil, nil)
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
