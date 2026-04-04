// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// repoIngestUpdate captures structural ingest metadata updates.
type repoIngestUpdate struct {
	SourceID              string                     // SourceID identifies the source container for this artifact.
	SourceKind            core.SourceKind            // SourceKind identifies the source container type.
	SourceURL             string                     // SourceURL records the canonical source URL when known.
	ArtifactKind          core.ArtifactKind          // ArtifactKind identifies the importable artifact type.
	ArtifactSubpath       string                     // ArtifactSubpath records the artifact directory under the source root.
	Language              core.Language              // Language identifies the primary source language.
	UpdatePolicy          *core.ArtifactUpdatePolicy // UpdatePolicy records persisted lineage tracking behavior when known.
	Snapshot              int64                      // Snapshot is the latest structural snapshot number.
	LedgerEntry           *core.SnapshotEntry        // LedgerEntry records the snapshot ledger update.
	CommitTimestamp       int64                      // CommitTimestamp is the git committer UNIX timestamp associated with the ingest commit.
	VersionOrdinal        int64                      // VersionOrdinal is the deterministic semver ordinal for the ingested commit when known.
	VersionSemverStr      string                     // VersionSemverStr is the canonical semver string for the ingested commit when known.
	LastStructuralCommit  string                     // LastStructuralCommit is the latest structural commit hash.
	LastEmbeddingCommit   string                     // LastEmbeddingCommit is the latest embeddings-only commit hash.
	LastEnrichmentCommit  string                     // LastEnrichmentCommit is the latest full enrichment commit hash.
	LatestTag             string                     // LatestTag is the latest reachable git tag at ingest time.
	LatestRelease         string                     // LatestRelease is the latest GitHub release tag at ingest time.
	ModuleVersion         string                     // ModuleVersion is the Go module version for the ingested commit.
	GitDescribe           string                     // GitDescribe is the git describe output for the ingested commit.
	RepoSummaryDocsLoaded bool                       // RepoSummaryDocsLoaded reports whether repo-doc fields were loaded intentionally for this update.
	ReadmeMarkdown        string                     // ReadmeMarkdown stores README markdown for project-summary context.
	TopLevelMarkdownDocs  string                     // TopLevelMarkdownDocs stores JSON-encoded top-level docs for project-summary context.
}

// repoEnrichmentUpdate captures artifact metadata changes after enrichment attempts.
type repoEnrichmentUpdate struct {
	Mode           string                // Mode selects the ingest enrichment mode.
	Model          *core.EnrichmentModel // Model records summary model provenance when available.
	EmbeddingModel string                // EmbeddingModel records the embedding model name.
	RunCostTotals  *core.RunCostTotals   // RunCostTotals records latest-run usage and cost rollups when available.
	CallRecords    []core.LLMCallRecord  // CallRecords records successful provider calls for durable cost/accounting persistence.
	LLMCostSummary string                // LLMCostSummary records the JSON-encoded latest-run and lineage cost rollups when available.
	Status         core.EnrichmentStatus // Status records the enrichment lifecycle state.
	Error          error                 // Error records the failure causing a failed status.
	StartedAt      time.Time             // StartedAt records when the run began.
	EndedAt        time.Time             // EndedAt records when the run finished.
}

// updateRepoIngestMetadata applies ingest metadata changes to storage.
func updateRepoIngestMetadata(ctx context.Context, storage ports.StoragePort, repoRef core.ArtifactRef, update repoIngestUpdate) (core.ArtifactMetadata, error) {
	if storage == nil {
		return core.ArtifactMetadata{}, fmt.Errorf("storage is nil")
	}
	metadata, _, err := storage.LoadArtifactMetadata(ctx, repoRef)
	if err != nil {
		return core.ArtifactMetadata{}, err
	}
	if metadata.ArtifactRef.ArtifactID == "" {
		metadata.ArtifactRef = repoRef
	}
	if strings.TrimSpace(update.SourceID) != "" {
		metadata.SourceID = strings.TrimSpace(update.SourceID)
	}
	if update.SourceKind != "" {
		metadata.SourceKind = update.SourceKind
	}
	if strings.TrimSpace(update.SourceURL) != "" {
		metadata.SourceURL = strings.TrimSpace(update.SourceURL)
	}
	if update.ArtifactKind != "" {
		metadata.ArtifactKind = update.ArtifactKind
	}
	if strings.TrimSpace(update.ArtifactSubpath) != "" {
		metadata.ArtifactSubpath = strings.TrimSpace(update.ArtifactSubpath)
	}
	if update.Language != "" {
		metadata.Language = update.Language
	}
	if update.UpdatePolicy != nil {
		metadata.UpdatePolicy = update.UpdatePolicy.Clone()
	}
	if update.Snapshot > 0 {
		metadata.IngestSnapshot = update.Snapshot
	}
	if update.LedgerEntry != nil {
		metadata.SnapshotLedger = upsertSnapshotLedger(metadata.SnapshotLedger, *update.LedgerEntry)
		metadata.IngestSnapshotLedger = upsertSnapshotLedger(metadata.IngestSnapshotLedger, *update.LedgerEntry)
	}
	if descriptor, ok := snapshotDescriptorFromUpdate(update); ok {
		metadata.SnapshotDescriptors = upsertSnapshotDescriptors(metadata.SnapshotDescriptors, descriptor)
		if shouldPromoteIngestDescriptor(metadata, update.Snapshot) {
			metadata = applySnapshotDescriptor(metadata, descriptor)
		}
	}
	if strings.TrimSpace(update.LastStructuralCommit) != "" {
		metadata.LastStructuralCommit = strings.TrimSpace(update.LastStructuralCommit)
	}
	if strings.TrimSpace(update.LastEmbeddingCommit) != "" {
		metadata.LastEmbeddingCommit = strings.TrimSpace(update.LastEmbeddingCommit)
	}
	if strings.TrimSpace(update.LastEnrichmentCommit) != "" {
		metadata.LastEnrichmentCommit = strings.TrimSpace(update.LastEnrichmentCommit)
	}
	if update.RepoSummaryDocsLoaded {
		metadata.ReadmeMarkdown = strings.TrimSpace(update.ReadmeMarkdown)
		metadata.TopLevelMarkdownDocs = strings.TrimSpace(update.TopLevelMarkdownDocs)
	}
	if err := storage.UpsertArtifactMetadata(ctx, metadata); err != nil {
		return core.ArtifactMetadata{}, err
	}
	return metadata, nil
}

// updateRepoEnrichmentMetadata applies enrichment metadata changes to storage.
func updateRepoEnrichmentMetadata(ctx context.Context, storage ports.StoragePort, repoRef core.ArtifactRef, update repoEnrichmentUpdate) (core.ArtifactMetadata, error) {
	if storage == nil {
		return core.ArtifactMetadata{}, fmt.Errorf("storage is nil")
	}
	metadata, _, err := storage.LoadArtifactMetadata(ctx, repoRef)
	if err != nil {
		return core.ArtifactMetadata{}, err
	}
	if metadata.ArtifactRef.ArtifactID == "" {
		metadata.ArtifactRef = repoRef
	}
	if strings.TrimSpace(update.Mode) != "" {
		metadata.EnrichmentMode = update.Mode
	}
	if update.Status != "" {
		metadata.EnrichmentStatus = update.Status
		if update.Status == core.EnrichmentStatusRunning {
			metadata.EnrichmentEndedAt = time.Time{}
		}
	}
	if update.Error != nil {
		metadata.EnrichmentError = update.Error.Error()
	} else if update.Status != "" {
		metadata.EnrichmentError = ""
	}
	if !update.StartedAt.IsZero() {
		metadata.EnrichmentStartedAt = update.StartedAt
	}
	if !update.EndedAt.IsZero() {
		metadata.EnrichmentEndedAt = update.EndedAt
	}
	switch update.Status {
	case core.EnrichmentStatusComplete:
		switch update.Mode {
		case core.EnrichmentModeFull:
			metadata.SummaryAvailable = true
			metadata.EmbeddingMode = core.EmbeddingModeSummaryContentDocstring
		case core.EnrichmentModeEmbeddingsOnly:
			metadata.SummaryAvailable = false
			metadata.EmbeddingMode = core.EmbeddingModeContentDocstring
		default:
			metadata.SummaryAvailable = false
			metadata.EmbeddingMode = core.EmbeddingModeNone
		}
	default:
		metadata.SummaryAvailable = false
		metadata.EmbeddingMode = core.EmbeddingModeNone
	}
	if strings.TrimSpace(update.EmbeddingModel) != "" || update.Mode == core.EnrichmentModeStructuralOnly {
		metadata.EmbeddingModel = update.EmbeddingModel
	}
	if len(update.CallRecords) > 0 {
		if writer, ok := storage.(ports.LLMCallLedgerWriter); ok {
			if err := writer.UpsertLLMCallRecords(ctx, update.CallRecords); err != nil {
				return core.ArtifactMetadata{}, err
			}
		}
	}
	if update.RunCostTotals != nil {
		llmCostSummary, err := mergeLLMCostSummary(metadata.LLMCostSummary, *update.RunCostTotals, update.EndedAt)
		if err != nil {
			return core.ArtifactMetadata{}, err
		}
		metadata.LLMCostSummary = llmCostSummary
	}
	if strings.TrimSpace(update.LLMCostSummary) != "" {
		metadata.LLMCostSummary = strings.TrimSpace(update.LLMCostSummary)
	}
	if update.Model != nil {
		raw, err := json.Marshal(update.Model)
		if err != nil {
			return core.ArtifactMetadata{}, fmt.Errorf("marshal enrichment model: %w", err)
		}
		metadata.EnrichmentModels = string(raw)
	} else if update.Status != core.EnrichmentStatusComplete || update.Mode != core.EnrichmentModeFull {
		metadata.EnrichmentModels = ""
	}
	if err := storage.UpsertArtifactMetadata(ctx, metadata); err != nil {
		return core.ArtifactMetadata{}, err
	}
	return metadata, nil
}

func mergeLLMCostSummary(existing string, latest core.RunCostTotals, endedAt time.Time) (string, error) {
	summary := core.LLMCostSummary{}
	if strings.TrimSpace(existing) != "" {
		if err := json.Unmarshal([]byte(existing), &summary); err != nil {
			return "", fmt.Errorf("decode llm cost summary: %w", err)
		}
	}
	if latest.UpdatedAt.IsZero() && !endedAt.IsZero() {
		latest.UpdatedAt = endedAt
	}
	if summary.LatestRun.RunID != "" && summary.LatestRun.RunID == latest.RunID {
		summary.LatestRun = latest
		if summary.Lineage.IsZero() {
			summary.Lineage = latest
		}
	} else {
		summary.LatestRun = latest
		summary.Lineage = summary.Lineage.AddTotals(latest)
		if !latest.UpdatedAt.IsZero() {
			summary.Lineage.UpdatedAt = latest.UpdatedAt
		}
	}
	raw, err := json.Marshal(summary)
	if err != nil {
		return "", fmt.Errorf("marshal llm cost summary: %w", err)
	}
	return string(raw), nil
}

// lastCommitForMode returns the last successful commit for the ingest mode.
func lastCommitForMode(metadata core.ArtifactMetadata, mode string) string {
	switch mode {
	case core.EnrichmentModeEmbeddingsOnly:
		return metadata.LastEmbeddingCommit
	case core.EnrichmentModeFull:
		return metadata.LastEnrichmentCommit
	default:
		return metadata.LastStructuralCommit
	}
}

// upsertSnapshotLedger adds a snapshot entry if the commit is not already recorded.
func upsertSnapshotLedger(ledger []core.SnapshotEntry, entry core.SnapshotEntry) []core.SnapshotEntry {
	entry.Commit = strings.TrimSpace(entry.Commit)
	if entry.Commit == "" {
		return ledger
	}
	if entry.Timestamp == 0 {
		entry.Timestamp = time.Now().UTC().Unix()
	}
	for _, existing := range ledger {
		if existing.Commit == entry.Commit {
			return ledger
		}
	}
	ledger = append(ledger, entry)
	sort.SliceStable(ledger, func(i, j int) bool {
		if ledger[i].SnapshotValue() != ledger[j].SnapshotValue() {
			return ledger[i].SnapshotValue() < ledger[j].SnapshotValue()
		}
		return ledger[i].Timestamp < ledger[j].Timestamp
	})
	return ledger
}

// snapshotDescriptorFromUpdate builds a descriptor tuple when ingest metadata includes descriptive fields.
func snapshotDescriptorFromUpdate(update repoIngestUpdate) (core.SnapshotDescriptorEntry, bool) {
	descriptor := core.SnapshotDescriptorEntry{
		SnapshotInt:      update.Snapshot,
		VersionInt:       update.VersionOrdinal,
		Commit:           snapshotDescriptorCommit(update),
		CommitTimestamp:  update.CommitTimestamp,
		VersionSemverStr: strings.TrimSpace(update.VersionSemverStr),
		LatestTag:        strings.TrimSpace(update.LatestTag),
		LatestRelease:    strings.TrimSpace(update.LatestRelease),
		ModuleVersion:    strings.TrimSpace(update.ModuleVersion),
		GitDescribe:      strings.TrimSpace(update.GitDescribe),
	}
	if descriptor.SnapshotInt <= 0 || descriptor.Commit == "" {
		return core.SnapshotDescriptorEntry{}, false
	}
	if descriptor.LatestTag == "" && descriptor.LatestRelease == "" && descriptor.ModuleVersion == "" && descriptor.GitDescribe == "" && descriptor.VersionSemverStr == "" {
		return core.SnapshotDescriptorEntry{}, false
	}
	descriptor.Timestamp = time.Now().UTC().Unix()
	return descriptor, true
}

// snapshotDescriptorCommit resolves the descriptive tuple commit for any ingest mode.
func snapshotDescriptorCommit(update repoIngestUpdate) string {
	if update.LedgerEntry != nil {
		if trimmed := strings.TrimSpace(update.LedgerEntry.Commit); trimmed != "" {
			return trimmed
		}
	}
	for _, candidate := range []string{update.LastStructuralCommit, update.LastEmbeddingCommit, update.LastEnrichmentCommit} {
		if trimmed := strings.TrimSpace(candidate); trimmed != "" {
			return trimmed
		}
	}
	return ""
}

// upsertSnapshotDescriptors inserts or updates a per-snapshot descriptive tuple.
func upsertSnapshotDescriptors(entries []core.SnapshotDescriptorEntry, entry core.SnapshotDescriptorEntry) []core.SnapshotDescriptorEntry {
	entry.Commit = strings.TrimSpace(entry.Commit)
	if entry.SnapshotValue() <= 0 || entry.Commit == "" {
		return entries
	}
	if entry.Timestamp == 0 {
		entry.Timestamp = time.Now().UTC().Unix()
	}
	for i := range entries {
		if entries[i].SnapshotValue() == entry.SnapshotValue() {
			entries[i] = entry
			sort.SliceStable(entries, func(left, right int) bool {
				if entries[left].SnapshotValue() != entries[right].SnapshotValue() {
					return entries[left].SnapshotValue() < entries[right].SnapshotValue()
				}
				return entries[left].Timestamp < entries[right].Timestamp
			})
			return entries
		}
	}
	entries = append(entries, entry)
	sort.SliceStable(entries, func(left, right int) bool {
		if entries[left].SnapshotValue() != entries[right].SnapshotValue() {
			return entries[left].SnapshotValue() < entries[right].SnapshotValue()
		}
		return entries[left].Timestamp < entries[right].Timestamp
	})
	return entries
}

// shouldPromoteIngestDescriptor reports whether ingest-time metadata should become branch-facing metadata.
func shouldPromoteIngestDescriptor(metadata core.ArtifactMetadata, snapshot int64) bool {
	if snapshot <= 0 {
		return false
	}
	if metadata.CurrentSnapshot == 0 {
		return true
	}
	return metadata.CurrentSnapshot == snapshot
}

// applySnapshotDescriptor copies a stored descriptor into branch-facing metadata fields.
func applySnapshotDescriptor(metadata core.ArtifactMetadata, descriptor core.SnapshotDescriptorEntry) core.ArtifactMetadata {
	metadata.LatestTag = descriptor.LatestTag
	metadata.LatestRelease = descriptor.LatestRelease
	metadata.ModuleVersion = descriptor.ModuleVersion
	metadata.GitDescribe = descriptor.GitDescribe
	return metadata
}
