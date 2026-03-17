// Package core holds language-agnostic domain types shared across services.
package core

import "time"

// IngestTaskStatus labels the lifecycle stage of an ingest task.
type IngestTaskStatus string

const (
	// IngestTaskPending means a task is created but not yet ready to enrich.
	IngestTaskPending IngestTaskStatus = "pending"
	// IngestTaskStructuralDone means structural ingest finished for the node.
	IngestTaskStructuralDone IngestTaskStatus = "structural_done"
	// IngestTaskDegraded means enrichment completed with degraded output that should remain retryable.
	IngestTaskDegraded IngestTaskStatus = "degraded"
	// IngestTaskEnriched means enrichment completed successfully for the node.
	IngestTaskEnriched IngestTaskStatus = "enriched"
)

// IngestTask tracks enrichment state for a node at a specific version snapshot.
type IngestTask struct {
	UID          string           // UID is the backing store identifier.
	SourceID     string           // SourceID identifies the source container for the target artifact.
	ArtifactRef  ArtifactRef      // ArtifactRef scopes the task to an artifact branch.
	NodeDomain   string           // NodeDomain identifies the domain (code|docs|paper).
	TargetID     string           // TargetID is the stable node ID to enrich.
	VersionStart int64            // VersionStart is the snapshot this task represents.
	RunID        string           // RunID ties the task to a specific ingest run.
	Status       IngestTaskStatus // Status is the current lifecycle state.
	Attempts     int              // Attempts counts enrichment tries.
	Error        string           // Error stores the last enrichment error.
	InputDigest  string           // InputDigest is the SHA of content + context inputs.
	CreatedAt    time.Time        // CreatedAt is when the task was first persisted.
	UpdatedAt    time.Time        // UpdatedAt is when the task was last updated.
}

// IngestTaskUpdate captures mutable fields for updating a task.
type IngestTaskUpdate struct {
	SourceID     string           // SourceID identifies the source container for the target artifact.
	ArtifactRef  ArtifactRef      // ArtifactRef scopes the task to an artifact branch.
	TargetID     string           // TargetID is the stable node ID to enrich.
	VersionStart int64            // VersionStart is the snapshot this task represents.
	Status       IngestTaskStatus // Status is the updated lifecycle state.
	Attempts     int              // Attempts counts enrichment tries.
	Error        string           // Error stores the last enrichment error.
	InputDigest  string           // InputDigest is the SHA of content + context inputs.
	UpdatedAt    time.Time        // UpdatedAt is when the task was last updated.
}
