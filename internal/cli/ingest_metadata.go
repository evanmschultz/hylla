// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// repoIngestUpdate captures structural ingest metadata updates.
type repoIngestUpdate struct {
	Snapshot             int64               // Snapshot is the latest structural snapshot number.
	LedgerEntry          *core.SnapshotEntry // LedgerEntry records the snapshot ledger update.
	LastStructuralCommit string              // LastStructuralCommit is the latest structural commit hash.
	LastEmbeddingCommit  string              // LastEmbeddingCommit is the latest embeddings-only commit hash.
	LastEnrichmentCommit string              // LastEnrichmentCommit is the latest full enrichment commit hash.
	LatestTag            string              // LatestTag is the latest reachable git tag at ingest time.
	LatestRelease        string              // LatestRelease is the latest GitHub release tag at ingest time.
	ModuleVersion        string              // ModuleVersion is the Go module version for the ingested commit.
	GitDescribe          string              // GitDescribe is the git describe output for the ingested commit.
}

// updateRepoIngestMetadata applies ingest metadata changes to storage.
func updateRepoIngestMetadata(ctx context.Context, storage ports.StoragePort, repoRef core.RepoRef, update repoIngestUpdate) (core.RepoMetadata, error) {
	if storage == nil {
		return core.RepoMetadata{}, fmt.Errorf("storage is nil")
	}
	metadata, _, err := storage.LoadRepoMetadata(ctx, repoRef)
	if err != nil {
		return core.RepoMetadata{}, err
	}
	if metadata.RepoRef.RepoID == "" {
		metadata.RepoRef = repoRef
	}
	if update.Snapshot > 0 {
		metadata.IngestSnapshot = update.Snapshot
	}
	if update.LedgerEntry != nil {
		metadata.IngestSnapshotLedger = upsertSnapshotLedger(metadata.IngestSnapshotLedger, *update.LedgerEntry)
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
	if strings.TrimSpace(update.LatestTag) != "" {
		metadata.LatestTag = strings.TrimSpace(update.LatestTag)
	}
	if strings.TrimSpace(update.LatestRelease) != "" {
		metadata.LatestRelease = strings.TrimSpace(update.LatestRelease)
	}
	if strings.TrimSpace(update.ModuleVersion) != "" {
		metadata.ModuleVersion = strings.TrimSpace(update.ModuleVersion)
	}
	if strings.TrimSpace(update.GitDescribe) != "" {
		metadata.GitDescribe = strings.TrimSpace(update.GitDescribe)
	}
	if err := storage.UpsertRepoMetadata(ctx, metadata); err != nil {
		return core.RepoMetadata{}, err
	}
	return metadata, nil
}

// lastCommitForMode returns the last successful commit for the ingest mode.
func lastCommitForMode(metadata core.RepoMetadata, mode string) string {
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
		if ledger[i].VersionInt != ledger[j].VersionInt {
			return ledger[i].VersionInt < ledger[j].VersionInt
		}
		return ledger[i].Timestamp < ledger[j].Timestamp
	})
	return ledger
}
