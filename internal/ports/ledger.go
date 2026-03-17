// Package ports defines the interfaces that decouple core behavior from adapters.
package ports

import (
	"context"

	"github.com/evanmschultz/hylla/internal/core"
)

// LedgerPort persists ingest tasks and supports crash-safe resume.
type LedgerPort interface {
	// CreateTasks persists the provided tasks in the ledger.
	CreateTasks(ctx context.Context, tasks []core.IngestTask) error
	// UpdateTask updates mutable fields for a task identified by artifact_ref, target_id, and version_start.
	UpdateTask(ctx context.Context, update core.IngestTaskUpdate) error
	// ListTasks returns tasks matching the provided statuses for an artifact_ref/version_start scope.
	ListTasks(ctx context.Context, artifactRef core.ArtifactRef, versionStart int64, statuses []core.IngestTaskStatus) ([]core.IngestTask, error)
	// GetTask returns the task for the exact target/version combo.
	GetTask(ctx context.Context, artifactRef core.ArtifactRef, targetID string, versionStart int64) (core.IngestTask, bool, error)
	// LatestTask returns the most recent task for a target before the provided version_start.
	LatestTask(ctx context.Context, artifactRef core.ArtifactRef, targetID string, beforeVersionStart int64) (core.IngestTask, bool, error)
}
