// Package core holds language-agnostic domain types shared across services.
package core

import "time"

// SnapshotEntry captures a single snapshot ledger entry for one recorded branch snapshot.
type SnapshotEntry struct {
	SnapshotInt int64  `json:"snapshot_int,omitempty"` // SnapshotInt is the explicit ingest snapshot number recorded.
	VersionInt  int64  `json:"version_int,omitempty"`  // VersionInt is the legacy snapshot number field retained for backward decode compatibility.
	Commit      string `json:"commit"`                 // Commit is the git commit hash associated with the snapshot.
	Timestamp   int64  `json:"timestamp"`              // Timestamp is the UNIX timestamp when the snapshot was activated.
}

// SnapshotDescriptorEntry captures descriptive metadata observed for one ingested snapshot.
type SnapshotDescriptorEntry struct {
	SnapshotInt      int64  `json:"snapshot_int,omitempty"`       // SnapshotInt is the explicit ingest snapshot number recorded.
	VersionInt       int64  `json:"version_int,omitempty"`        // VersionInt is the semver ordinal associated with the snapshot when known.
	Commit           string `json:"commit"`                       // Commit is the git commit hash associated with the snapshot.
	CommitTimestamp  int64  `json:"commit_timestamp,omitempty"`   // CommitTimestamp is the git committer UNIX timestamp associated with the snapshot.
	VersionSemverStr string `json:"version_semver_str,omitempty"` // VersionSemverStr is the canonical semver string associated with VersionInt.
	LatestTag        string `json:"latest_tag"`                   // LatestTag is the latest reachable tag observed for the snapshot.
	LatestRelease    string `json:"latest_release"`               // LatestRelease is the latest release tag observed for the snapshot.
	ModuleVersion    string `json:"module_version"`               // ModuleVersion is the module version observed for the snapshot.
	GitDescribe      string `json:"git_describe"`                 // GitDescribe is the git describe output observed for the snapshot.
	Timestamp        int64  `json:"timestamp"`                    // Timestamp is the UNIX timestamp when the tuple was recorded.
}

// RepoProjectSnapshot captures one versioned project snapshot linked from repo metadata.
type RepoProjectSnapshot struct {
	ID               string // ID is the stable project node identifier.
	ArtifactRef      string // ArtifactRef is the artifact branch containing this project snapshot.
	Branch           string // Branch is the git branch recorded for the snapshot.
	SnapshotStart    int64  // SnapshotStart is the ingest snapshot where this project node became active.
	SnapshotEnd      int64  // SnapshotEnd is the ingest snapshot where this project node stopped being active.
	VersionStart     int64  // VersionStart is the semver ordinal where this project node became active.
	VersionEnd       int64  // VersionEnd is the semver ordinal where this project node stopped being active.
	VersionSemverStr string // VersionSemverStr is the canonical semver string associated with VersionStart when known.
	VersionTimestamp int64  // VersionTimestamp is the commit timestamp associated with the start of this project snapshot row.
	LatestCommit     string // LatestCommit is the newest commit known to still belong to this project snapshot row.
}

// SnapshotValue returns the explicit snapshot number, falling back to the legacy version_int field.
func (e SnapshotEntry) SnapshotValue() int64 {
	if e.SnapshotInt > 0 {
		return e.SnapshotInt
	}
	return e.VersionInt
}

// SnapshotValue returns the explicit snapshot number for one descriptor.
//
// Legacy descriptors stored the snapshot number in version_int before snapshot_int
// existed. New descriptors always write snapshot_int and reserve version_int for the
// semver ordinal, so the fallback only applies when no explicit semver string or
// commit timestamp was recorded.
func (e SnapshotDescriptorEntry) SnapshotValue() int64 {
	if e.SnapshotInt > 0 {
		return e.SnapshotInt
	}
	if e.VersionSemverStr != "" || e.CommitTimestamp > 0 {
		return 0
	}
	return e.VersionInt
}

// ArtifactMetadata captures activation state for a repo branch.
type ArtifactMetadata struct {
	SourceID             string                    // SourceID identifies the source container for this artifact.
	SourceKind           SourceKind                // SourceKind identifies the source container type.
	SourceURL            string                    // SourceURL records the canonical clone/browse URL when known.
	ArtifactRef          ArtifactRef               // ArtifactRef scopes metadata to an artifact branch.
	ArtifactKind         ArtifactKind              // ArtifactKind identifies the versioned/importable unit type.
	Language             Language                  // Language identifies the primary source language for the artifact.
	ArtifactSubpath      string                    // ArtifactSubpath records the artifact directory relative to the source root.
	UpdatePolicy         *ArtifactUpdatePolicy     // UpdatePolicy records how this lineage should advance during future update operations.
	CurrentSnapshot      int64                     // CurrentSnapshot is the latest activated snapshot number.
	SnapshotLedger       []SnapshotEntry           // SnapshotLedger records known branch snapshots in order.
	IngestSnapshot       int64                     // IngestSnapshot is the latest structural ingest snapshot number.
	IngestSnapshotLedger []SnapshotEntry           // IngestSnapshotLedger records structural ingest snapshots in order.
	SnapshotDescriptors  []SnapshotDescriptorEntry // SnapshotDescriptors records per-snapshot descriptive tuples captured during ingest.
	RepoProjectSnapshots []RepoProjectSnapshot     // RepoProjectSnapshots enumerates versioned project roots linked from this repo lineage.
	LastProcessedCommit  string                    // LastProcessedCommit is the last commit activated for this branch.
	TargetCommit         string                    // TargetCommit is the commit currently targeted for activation.
	LastProcessedTag     string                    // LastProcessedTag is the last tag activated for this branch, when applicable.
	LastStructuralCommit string                    // LastStructuralCommit is the latest commit ingested structurally.
	LastEmbeddingCommit  string                    // LastEmbeddingCommit is the latest commit ingested for embeddings-only.
	LastEnrichmentCommit string                    // LastEnrichmentCommit is the latest commit ingested for full enrichment.
	LatestTag            string                    // LatestTag is the latest reachable release tag at ingest time.
	LatestRelease        string                    // LatestRelease is the latest GitHub release tag at ingest time.
	ModuleVersion        string                    // ModuleVersion is the Go module version for the ingested commit.
	GitDescribe          string                    // GitDescribe is the git describe output for the ingested commit.
	ReadmeMarkdown       string                    // ReadmeMarkdown stores the top-level README markdown used for project-summary context.
	TopLevelMarkdownDocs string                    // TopLevelMarkdownDocs stores JSON-encoded top-level markdown docs used for project-summary context.
	ProcessedAt          time.Time                 // ProcessedAt is the timestamp of the last activation.
	IngestVersion        string                    // IngestVersion records the ingest pipeline version.
	SchemaRev            string                    // SchemaRev records the schema revision used during ingest.
	EnrichmentModels     string                    // EnrichmentModels records summary model selections as JSON.
	EmbeddingModel       string                    // EmbeddingModel records the embedding model selection.
	EnrichmentMode       string                    // EnrichmentMode selects structural_only|embeddings_only|full_enrichment.
	SummaryAvailable     bool                      // SummaryAvailable reports whether summaries exist for this artifact_ref.
	EmbeddingMode        string                    // EmbeddingMode reports the embedding mode used for this artifact_ref.
	EnrichmentStatus     EnrichmentStatus          // EnrichmentStatus reports the latest enrichment lifecycle state.
	EnrichmentError      string                    // EnrichmentError records the last enrichment failure message.
	EnrichmentStartedAt  time.Time                 // EnrichmentStartedAt marks when the latest enrichment run began.
	EnrichmentEndedAt    time.Time                 // EnrichmentEndedAt marks when the latest enrichment run ended.
	LLMCostSummary       string                    // LLMCostSummary stores a JSON-encoded latest-run and lineage LLM cost rollup.
}

// ArtifactIndexBranch captures the activation index for a single branch.
type ArtifactIndexBranch struct {
	ArtifactRef         ArtifactRef // ArtifactRef identifies the branch being indexed.
	CurrentSnapshot     int64       // CurrentSnapshot is the latest activated snapshot number.
	LastProcessedCommit string      // LastProcessedCommit is the latest activated commit hash.
	TargetCommit        string      // TargetCommit is the branch target commit at activation time.
	UpdatedAt           time.Time   // UpdatedAt is when this branch entry was last updated.
}

// ArtifactIndex captures activation index data for a repository.
type ArtifactIndex struct {
	SourceID        string                // SourceID identifies the source container shared by this artifact.
	SourceKind      SourceKind            // SourceKind identifies the source container type.
	SourceURL       string                // SourceURL records the canonical source URL when known.
	ArtifactID      string                // ArtifactID is the artifact identifier used across branches.
	ArtifactKind    ArtifactKind          // ArtifactKind identifies the versioned/importable unit type.
	Language        Language              // Language identifies the primary source language.
	ArtifactSubpath string                // ArtifactSubpath records the artifact directory relative to the source root.
	DefaultBranch   string                // DefaultBranch is the preferred branch for clients.
	UpdatedAt       time.Time             // UpdatedAt is when the index was last refreshed.
	Branches        []ArtifactIndexBranch // Branches enumerates activation state per branch.
}
