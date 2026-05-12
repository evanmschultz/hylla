// Package artifact provides typed artifact service executors for the artifact
// metadata MCP tool surface. No internal/cli types appear in any exported
// function signature.
package artifact

import (
	"context"
	"fmt"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// ArtifactMetadataItem captures one normalized artifact metadata row for direct
// MCP lookup. All fields correspond exactly to the stored artifact activation
// record; timestamps are formatted as RFC3339Nano UTC strings and the
// LLMCostSummary is decoded from its stored JSON form into a structured pointer.
type ArtifactMetadataItem struct {
	// ArtifactRef is the artifact-level identifier.
	ArtifactRef string `json:"artifact_ref"`
	// Branch is the git branch for this row.
	Branch string `json:"branch,omitempty"`
	// CurrentSnapshot is the activated snapshot number.
	CurrentSnapshot int64 `json:"current_snapshot,omitempty"`
	// IngestSnapshot is the latest structural snapshot.
	IngestSnapshot int64 `json:"ingest_snapshot,omitempty"`
	// SourceURL is the canonical source URL when known.
	SourceURL string `json:"source_url,omitempty"`
	// ArtifactSubpath is the artifact path relative to the source root.
	ArtifactSubpath string `json:"artifact_subpath,omitempty"`
	// TargetCommit is the currently targeted commit hash.
	TargetCommit string `json:"target_commit,omitempty"`
	// LastProcessedCommit is the last activated commit hash.
	LastProcessedCommit string `json:"last_processed_commit,omitempty"`
	// LastProcessedTag is the last activated tag, when applicable.
	LastProcessedTag string `json:"last_processed_tag,omitempty"`
	// LastStructuralCommit is the latest structurally ingested commit.
	LastStructuralCommit string `json:"last_structural_commit,omitempty"`
	// LastEmbeddingCommit is the latest embeddings-only commit.
	LastEmbeddingCommit string `json:"last_embedding_commit,omitempty"`
	// LastEnrichmentCommit is the latest full-enrichment commit.
	LastEnrichmentCommit string `json:"last_enrichment_commit,omitempty"`
	// LatestTag is the latest reachable git tag.
	LatestTag string `json:"latest_tag,omitempty"`
	// LatestRelease is the latest GitHub release tag.
	LatestRelease string `json:"latest_release,omitempty"`
	// ModuleVersion is the module version observed at ingest time.
	ModuleVersion string `json:"module_version,omitempty"`
	// GitDescribe is the git describe output observed at ingest time.
	GitDescribe string `json:"git_describe,omitempty"`
	// EnrichmentMode reports structural_only|embeddings_only|full_enrichment.
	EnrichmentMode string `json:"enrichment_mode,omitempty"`
	// SummaryAvailable reports whether summaries are available.
	SummaryAvailable bool `json:"summary_available,omitempty"`
	// EmbeddingMode reports the embedding mode used for this artifact.
	EmbeddingMode string `json:"embedding_mode,omitempty"`
	// EnrichmentStatus reports the latest enrichment lifecycle state.
	EnrichmentStatus string `json:"enrichment_status,omitempty"`
	// EnrichmentError records the last enrichment failure message.
	EnrichmentError string `json:"enrichment_error,omitempty"`
	// EnrichmentStartedAt marks when the latest enrichment run began.
	EnrichmentStartedAt string `json:"enrichment_started_at,omitempty"`
	// EnrichmentEndedAt marks when the latest enrichment run ended.
	EnrichmentEndedAt string `json:"enrichment_ended_at,omitempty"`
	// EnrichmentModels records summary model selections as JSON.
	EnrichmentModels string `json:"enrichment_models,omitempty"`
	// EmbeddingModel records the embedding model selection.
	EmbeddingModel string `json:"embedding_model,omitempty"`
	// ProcessedAt is the latest ingest timestamp.
	ProcessedAt string `json:"processed_at,omitempty"`
	// LLMCostSummary is the decoded latest-run and lineage cost rollup.
	LLMCostSummary *core.LLMCostSummary `json:"llm_cost_summary,omitempty"`
}

// NormalizeMetadataItem converts stored artifact metadata into one stable MCP
// response object. String fields are trimmed of surrounding whitespace;
// non-zero timestamps are formatted as RFC3339Nano UTC strings; the stored
// LLMCostSummary JSON string is decoded into a structured pointer (nil when
// absent or zero-valued).
func NormalizeMetadataItem(metadata core.ArtifactMetadata) (ArtifactMetadataItem, error) {
	item := ArtifactMetadataItem{
		ArtifactRef:          metadata.ArtifactRef.String(),
		Branch:               strings.TrimSpace(metadata.ArtifactRef.Branch),
		CurrentSnapshot:      metadata.CurrentSnapshot,
		IngestSnapshot:       metadata.IngestSnapshot,
		SourceURL:            strings.TrimSpace(metadata.SourceURL),
		ArtifactSubpath:      strings.TrimSpace(metadata.ArtifactSubpath),
		TargetCommit:         strings.TrimSpace(metadata.TargetCommit),
		LastProcessedCommit:  strings.TrimSpace(metadata.LastProcessedCommit),
		LastProcessedTag:     strings.TrimSpace(metadata.LastProcessedTag),
		LastStructuralCommit: strings.TrimSpace(metadata.LastStructuralCommit),
		LastEmbeddingCommit:  strings.TrimSpace(metadata.LastEmbeddingCommit),
		LastEnrichmentCommit: strings.TrimSpace(metadata.LastEnrichmentCommit),
		LatestTag:            strings.TrimSpace(metadata.LatestTag),
		LatestRelease:        strings.TrimSpace(metadata.LatestRelease),
		ModuleVersion:        strings.TrimSpace(metadata.ModuleVersion),
		GitDescribe:          strings.TrimSpace(metadata.GitDescribe),
		EnrichmentMode:       strings.TrimSpace(metadata.EnrichmentMode),
		SummaryAvailable:     metadata.SummaryAvailable,
		EmbeddingMode:        strings.TrimSpace(metadata.EmbeddingMode),
		EnrichmentStatus:     strings.TrimSpace(string(metadata.EnrichmentStatus)),
		EnrichmentError:      strings.TrimSpace(metadata.EnrichmentError),
		EnrichmentModels:     strings.TrimSpace(metadata.EnrichmentModels),
		EmbeddingModel:       strings.TrimSpace(metadata.EmbeddingModel),
	}
	if !metadata.EnrichmentStartedAt.IsZero() {
		item.EnrichmentStartedAt = metadata.EnrichmentStartedAt.UTC().Format(time.RFC3339Nano)
	}
	if !metadata.EnrichmentEndedAt.IsZero() {
		item.EnrichmentEndedAt = metadata.EnrichmentEndedAt.UTC().Format(time.RFC3339Nano)
	}
	if !metadata.ProcessedAt.IsZero() {
		item.ProcessedAt = metadata.ProcessedAt.UTC().Format(time.RFC3339Nano)
	}
	if strings.TrimSpace(metadata.LLMCostSummary) != "" {
		summary, err := decodeStoredLLMCostSummary(metadata.LLMCostSummary)
		if err != nil {
			return ArtifactMetadataItem{}, fmt.Errorf("decode llm cost summary for %s: %w", metadata.ArtifactRef.String(), err)
		}
		item.LLMCostSummary = summary
	}
	return item, nil
}

// ExecuteMetadata loads activation metadata for the given artifact reference
// and returns a normalized ArtifactMetadataItem. Returns a wrapped error when
// the artifact is not found or when storage fails.
func ExecuteMetadata(ctx context.Context, storage ports.StoragePort, repoRef core.ArtifactRef) (ArtifactMetadataItem, error) {
	metadata, ok, err := storage.LoadArtifactMetadata(ctx, repoRef)
	if err != nil {
		return ArtifactMetadataItem{}, fmt.Errorf("load artifact metadata for %s: %w", repoRef.String(), err)
	}
	if !ok {
		return ArtifactMetadataItem{}, fmt.Errorf("artifact metadata not found for %s", repoRef.String())
	}
	return NormalizeMetadataItem(metadata)
}
