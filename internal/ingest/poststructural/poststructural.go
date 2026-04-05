// Package poststructural centralizes task and prior-enrichment reuse helpers shared by post-structural ingest modes.
package poststructural

import (
	"context"
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// Storage defines the snapshot lookups needed for post-structural enrichment-reuse checks.
type Storage interface {
	// PreviousSnapshot resolves the prior snapshot for the artifact.
	PreviousSnapshot(ctx context.Context, artifactRef core.ArtifactRef, currentStart int64) (int64, error)
	// LookupEnrichmentSnapshots loads prior enrichment snapshots for the requested nodes.
	LookupEnrichmentSnapshots(ctx context.Context, artifactRef core.ArtifactRef, ids []string, snapshot int64, nodeType core.EnrichmentNodeType) (map[string]core.EnrichmentSnapshot, error)
}

// TaskSeedRequest describes the ledger tasks created after structural ingest.
type TaskSeedRequest struct {
	// ArtifactRef scopes the ingest tasks.
	ArtifactRef core.ArtifactRef
	// RunID ties tasks to the ingest run.
	RunID string
	// VersionStart is the snapshot represented by the tasks.
	VersionStart int64
	// BlockIDs lists block nodes to process.
	BlockIDs []string
	// PackageIDs lists package nodes to process.
	PackageIDs []string
	// ProjectIDs lists project nodes to process.
	ProjectIDs []string
}

// CopyForwardUpdateRequest describes how to reuse a prior enrichment payload on the current lineage row.
//
// The historical name is kept for now because callers still use CopyForward* APIs, but
// this request does not imply structural row duplication or historical row mutation.
type CopyForwardUpdateRequest struct {
	// ArtifactRef scopes the reused update.
	ArtifactRef core.ArtifactRef
	// ID identifies the node being copied forward.
	ID string
	// NodeType labels the node kind.
	NodeType core.EnrichmentNodeType
	// VersionStart is the target snapshot for the copied-forward update.
	VersionStart int64
	// RunID ties the copied-forward update to the current run.
	RunID string
	// Model records the current run provenance.
	Model core.EnrichmentModel
	// SummaryContextIDs replaces the prior snapshot context IDs when provided.
	SummaryContextIDs []string
	// PreserveSummaryContext keeps the prior snapshot context IDs when no override is supplied.
	PreserveSummaryContext bool
	// Enriched records whether the new update should be marked enriched.
	Enriched bool
	// EnrichedAt timestamps the copied-forward completion.
	EnrichedAt time.Time
}

var runnableStatuses = []core.IngestTaskStatus{
	core.IngestTaskPending,
	core.IngestTaskStructuralDone,
	core.IngestTaskDegraded,
}

// SeedTasks persists structural-done tasks for the provided node IDs.
func SeedTasks(ctx context.Context, ledger ports.LedgerPort, req TaskSeedRequest) error {
	if ledger == nil {
		return fmt.Errorf("ledger is nil")
	}
	if req.ArtifactRef.ArtifactID == "" || req.VersionStart == 0 {
		return fmt.Errorf("artifact_ref or version_start is empty")
	}
	now := time.Now().UTC()
	tasks := make([]core.IngestTask, 0, len(req.BlockIDs)+len(req.PackageIDs)+len(req.ProjectIDs))
	appendTasks := func(ids []string) {
		for _, id := range ids {
			id = strings.TrimSpace(id)
			if id == "" {
				continue
			}
			tasks = append(tasks, core.IngestTask{
				ArtifactRef:  req.ArtifactRef,
				NodeDomain:   "code",
				TargetID:     id,
				VersionStart: req.VersionStart,
				RunID:        req.RunID,
				Status:       core.IngestTaskStructuralDone,
				CreatedAt:    now,
				UpdatedAt:    now,
			})
		}
	}
	appendTasks(req.BlockIDs)
	appendTasks(req.PackageIDs)
	appendTasks(req.ProjectIDs)
	return ledger.CreateTasks(ctx, tasks)
}

// ListRunnableTasks returns tasks eligible for post-structural processing.
func ListRunnableTasks(ctx context.Context, ledger ports.LedgerPort, artifactRef core.ArtifactRef, versionStart int64) ([]core.IngestTask, error) {
	if ledger == nil {
		return nil, fmt.Errorf("ledger is nil")
	}
	return ledger.ListTasks(ctx, artifactRef, versionStart, runnableStatuses)
}

// UniqueTaskIDs returns sorted, de-duplicated target IDs from a task set.
func UniqueTaskIDs(tasks []core.IngestTask) []string {
	set := make(map[string]struct{}, len(tasks))
	for _, task := range tasks {
		if strings.TrimSpace(task.TargetID) == "" {
			continue
		}
		set[task.TargetID] = struct{}{}
	}
	ids := make([]string, 0, len(set))
	for id := range set {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	return ids
}

// MapTasksByID returns the latest task keyed by target ID for one snapshot.
func MapTasksByID(tasks []core.IngestTask) map[string]core.IngestTask {
	mapped := make(map[string]core.IngestTask, len(tasks))
	for _, task := range tasks {
		if strings.TrimSpace(task.TargetID) == "" {
			continue
		}
		mapped[task.TargetID] = task
	}
	return mapped
}

// ResolvePreviousSnapshot loads the previous snapshot for prior-enrichment reuse decisions.
func ResolvePreviousSnapshot(ctx context.Context, storage Storage, artifactRef core.ArtifactRef, versionStart int64) (int64, error) {
	if storage == nil {
		return 0, fmt.Errorf("storage is nil")
	}
	return storage.PreviousSnapshot(ctx, artifactRef, versionStart)
}

// ShouldCopyForward reports whether every ID can reuse prior enrichment because the latest prior digest still matches.
func ShouldCopyForward(ctx context.Context, ledger ports.LedgerPort, artifactRef core.ArtifactRef, ids []string, versionStart int64, digest string, previousSnapshot int64) (bool, error) {
	if previousSnapshot == 0 {
		return false, nil
	}
	if ledger == nil {
		return false, fmt.Errorf("ledger is nil")
	}
	for _, id := range ids {
		id = strings.TrimSpace(id)
		if id == "" {
			continue
		}
		prev, ok, err := ledger.LatestTask(ctx, artifactRef, id, versionStart)
		if err != nil {
			return false, err
		}
		if !ok || prev.InputDigest != digest {
			return false, nil
		}
	}
	return true, nil
}

// LoadSnapshots returns prior snapshots for the requested nodes at one snapshot boundary.
func LoadSnapshots(ctx context.Context, storage Storage, artifactRef core.ArtifactRef, ids []string, snapshot int64, nodeType core.EnrichmentNodeType) (map[string]core.EnrichmentSnapshot, error) {
	if storage == nil {
		return nil, fmt.Errorf("storage is nil")
	}
	return storage.LookupEnrichmentSnapshots(ctx, artifactRef, ids, snapshot, nodeType)
}

// BuildCopyForwardUpdate reuses a prior enrichment payload for the current lineage row.
func BuildCopyForwardUpdate(snapshot core.EnrichmentSnapshot, req CopyForwardUpdateRequest) core.EnrichmentUpdate {
	summaryContextIDs := snapshot.SummaryContextIDs
	if req.SummaryContextIDs != nil {
		summaryContextIDs = req.SummaryContextIDs
	} else if !req.PreserveSummaryContext {
		summaryContextIDs = nil
	}
	return core.EnrichmentUpdate{
		ArtifactRef:           req.ArtifactRef,
		ID:                    req.ID,
		NodeType:              req.NodeType,
		VersionStart:          req.VersionStart,
		Summary:               snapshot.Summary,
		SummaryEmbedding:      snapshot.SummaryEmbedding,
		ContentEmbedding:      snapshot.ContentEmbedding,
		DocstringEmbedding:    snapshot.DocstringEmbedding,
		SummaryContextIDs:     summaryContextIDs,
		DocstringAccuracy:     snapshot.DocstringAccuracy,
		DocstringCompleteness: snapshot.DocstringCompleteness,
		ImportantComments:     snapshot.ImportantComments,
		ImportantCommentTypes: snapshot.ImportantCommentTypes,
		Enriched:              req.Enriched,
		EnrichedAt:            req.EnrichedAt,
		EnrichmentModel:       req.Model,
		EnrichmentRunID:       req.RunID,
	}
}

// MarkTasks updates task status, attempts, digest, and error state for one snapshot.
func MarkTasks(ctx context.Context, ledger ports.LedgerPort, tasks map[string]core.IngestTask, ids []string, status core.IngestTaskStatus, digest string, errorMessage string, now time.Time) error {
	if ledger == nil {
		return fmt.Errorf("ledger is nil")
	}
	for _, id := range ids {
		task, ok := tasks[id]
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
		tasks[id] = task
	}
	return nil
}
