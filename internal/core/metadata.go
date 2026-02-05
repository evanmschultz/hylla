// Package core holds language-agnostic domain types shared across services.
package core

import "time"

// SnapshotEntry captures a single snapshot ledger entry for activation metadata.
type SnapshotEntry struct {
	VersionInt int64  // VersionInt is the snapshot/version number recorded.
	Commit     string // Commit is the git commit hash associated with the snapshot.
	Timestamp  int64  // Timestamp is the UNIX timestamp when the snapshot was activated.
}

// RepoMetadata captures activation state for a repo branch.
type RepoMetadata struct {
	RepoRef              RepoRef          // RepoRef scopes metadata to a repo branch.
	CurrentSnapshot      int64            // CurrentSnapshot is the latest activated snapshot number.
	SnapshotLedger       []SnapshotEntry  // SnapshotLedger records activated snapshots in order.
	IngestSnapshot       int64            // IngestSnapshot is the latest structural ingest snapshot number.
	IngestSnapshotLedger []SnapshotEntry  // IngestSnapshotLedger records structural ingest snapshots in order.
	LastProcessedCommit  string           // LastProcessedCommit is the last commit activated for this branch.
	TargetCommit         string           // TargetCommit is the commit currently targeted for activation.
	LastProcessedTag     string           // LastProcessedTag is the last tag activated for this branch, when applicable.
	LastStructuralCommit string           // LastStructuralCommit is the latest commit ingested structurally.
	LastEmbeddingCommit  string           // LastEmbeddingCommit is the latest commit ingested for embeddings-only.
	LastEnrichmentCommit string           // LastEnrichmentCommit is the latest commit ingested for full enrichment.
	LatestTag            string           // LatestTag is the latest reachable release tag at ingest time.
	LatestRelease        string           // LatestRelease is the latest GitHub release tag at ingest time.
	ModuleVersion        string           // ModuleVersion is the Go module version for the ingested commit.
	GitDescribe          string           // GitDescribe is the git describe output for the ingested commit.
	ProcessedAt          time.Time        // ProcessedAt is the timestamp of the last activation.
	IngestVersion        string           // IngestVersion records the ingest pipeline version.
	SchemaRev            string           // SchemaRev records the schema revision used during ingest.
	EnrichmentModels     string           // EnrichmentModels records summary model selections as JSON.
	EmbeddingModel       string           // EmbeddingModel records the embedding model selection.
	EnrichmentMode       string           // EnrichmentMode selects structural_only|embeddings_only|full_enrichment.
	SummaryAvailable     bool             // SummaryAvailable reports whether summaries exist for this repo_ref.
	EmbeddingMode        string           // EmbeddingMode reports the embedding mode used for this repo_ref.
	EnrichmentStatus     EnrichmentStatus // EnrichmentStatus reports the latest enrichment lifecycle state.
	EnrichmentError      string           // EnrichmentError records the last enrichment failure message.
	EnrichmentStartedAt  time.Time        // EnrichmentStartedAt marks when the latest enrichment run began.
	EnrichmentEndedAt    time.Time        // EnrichmentEndedAt marks when the latest enrichment run ended.
}

// RepoIndexBranch captures the activation index for a single branch.
type RepoIndexBranch struct {
	RepoRef             RepoRef   // RepoRef identifies the branch being indexed.
	CurrentSnapshot     int64     // CurrentSnapshot is the latest activated snapshot number.
	LastProcessedCommit string    // LastProcessedCommit is the latest activated commit hash.
	TargetCommit        string    // TargetCommit is the branch target commit at activation time.
	UpdatedAt           time.Time // UpdatedAt is when this branch entry was last updated.
}

// RepoIndex captures activation index data for a repository.
type RepoIndex struct {
	RepoID        string            // RepoID is the repository identifier used across branches.
	DefaultBranch string            // DefaultBranch is the preferred branch for clients.
	UpdatedAt     time.Time         // UpdatedAt is when the index was last refreshed.
	Branches      []RepoIndexBranch // Branches enumerates activation state per branch.
}
