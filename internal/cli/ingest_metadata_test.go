// Package cli provides tests for ingest metadata helpers.
package cli

import (
	"context"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestUpdateRepoIngestMetadata verifies ingest metadata updates are persisted.
func TestUpdateRepoIngestMetadata(t *testing.T) {
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	storage := &stubStorage{
		loadRepoMetadata:   core.ArtifactMetadata{ArtifactRef: repoRef},
		loadRepoMetadataOK: true,
	}
	entry := core.SnapshotEntry{VersionInt: 2, Commit: "abc123"}
	meta, err := updateRepoIngestMetadata(context.Background(), storage, repoRef, repoIngestUpdate{
		Snapshot:             2,
		LedgerEntry:          &entry,
		LastStructuralCommit: "abc123",
		LatestTag:            "v1.2.3",
		LatestRelease:        "v1.2.2",
		ModuleVersion:        "v1.2.3",
		GitDescribe:          "v1.2.3-1-gabc1234",
	})
	if err != nil {
		t.Fatalf("updateRepoIngestMetadata: %v", err)
	}
	if meta.IngestSnapshot != 2 {
		t.Fatalf("expected ingest snapshot 2, got %d", meta.IngestSnapshot)
	}
	if len(meta.IngestSnapshotLedger) != 1 {
		t.Fatalf("expected ingest ledger entry")
	}
	if storage.upsertRepoMetadata.LastStructuralCommit != "abc123" {
		t.Fatalf("expected last structural commit to be stored")
	}
	if storage.upsertRepoMetadata.LatestTag != "v1.2.3" {
		t.Fatalf("expected latest tag to be stored")
	}
	if storage.upsertRepoMetadata.LatestRelease != "v1.2.2" {
		t.Fatalf("expected latest release to be stored")
	}
	if storage.upsertRepoMetadata.ModuleVersion != "v1.2.3" {
		t.Fatalf("expected module version to be stored")
	}
	if storage.upsertRepoMetadata.GitDescribe != "v1.2.3-1-gabc1234" {
		t.Fatalf("expected git describe to be stored")
	}
}

// TestResolveEnrichmentIDs_Fallback verifies snapshot ID lookup when batch is empty.
func TestResolveEnrichmentIDs_Fallback(t *testing.T) {
	storage := &stubStorage{
		queryResponse: []byte(`{"data":{"blocks":[{"id":"b1"}],"packages":[{"id":"p1"}],"projects":[{"id":"proj1"}]}}`),
	}
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	blockIDs, packageIDs, projectIDs, err := resolveEnrichmentIDs(context.Background(), storage, repoRef, 7, core.StructuralBatch{}, true)
	if err != nil {
		t.Fatalf("resolveEnrichmentIDs: %v", err)
	}
	if len(blockIDs) != 1 || blockIDs[0] != "b1" {
		t.Fatalf("unexpected block IDs: %v", blockIDs)
	}
	if len(packageIDs) != 1 || packageIDs[0] != "p1" {
		t.Fatalf("unexpected package IDs: %v", packageIDs)
	}
	if len(projectIDs) != 1 || projectIDs[0] != "proj1" {
		t.Fatalf("unexpected project IDs: %v", projectIDs)
	}
	if storage.lastQuery == "" {
		t.Fatalf("expected snapshot query to run")
	}
}

// TestUpdateRepoEnrichmentMetadata_CompleteFull verifies full enrichment updates metadata.
func TestUpdateRepoEnrichmentMetadata_CompleteFull(t *testing.T) {
	now := time.Date(2026, 2, 5, 12, 0, 0, 0, time.UTC)
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	storage := &stubStorage{
		loadRepoMetadata:   core.ArtifactMetadata{ArtifactRef: repoRef},
		loadRepoMetadataOK: true,
	}
	model := core.EnrichmentModel{
		Provider:    "openai",
		Interface:   "api",
		Model:       "gpt-4o",
		Version:     "2024-08-06",
		Temperature: 0.2,
	}
	meta, err := updateRepoEnrichmentMetadata(context.Background(), storage, repoRef, repoEnrichmentUpdate{
		Mode:           core.EnrichmentModeFull,
		Model:          &model,
		EmbeddingModel: "embed-model",
		Status:         core.EnrichmentStatusComplete,
		StartedAt:      now.Add(-time.Minute),
		EndedAt:        now,
	})
	if err != nil {
		t.Fatalf("updateRepoEnrichmentMetadata: %v", err)
	}
	if meta.EnrichmentMode != core.EnrichmentModeFull {
		t.Fatalf("expected enrichment mode to be full")
	}
	if !meta.SummaryAvailable {
		t.Fatalf("expected summaries to be available")
	}
	if meta.EmbeddingMode != core.EmbeddingModeSummaryContentDocstring {
		t.Fatalf("expected embedding mode summary_content_docstring, got %s", meta.EmbeddingMode)
	}
	if storage.upsertRepoMetadata.EmbeddingModel != "embed-model" {
		t.Fatalf("expected embedding model to be stored")
	}
	if storage.upsertRepoMetadata.EnrichmentModels == "" {
		t.Fatalf("expected enrichment model metadata to be stored")
	}
	if storage.upsertRepoMetadata.EnrichmentError != "" {
		t.Fatalf("expected enrichment error to be cleared")
	}
	if storage.upsertRepoMetadata.EnrichmentEndedAt.IsZero() {
		t.Fatalf("expected enrichment ended at to be set")
	}
}

// TestUpsertSnapshotLedger_AssignsTimestamp verifies timestamps are applied when missing.
func TestUpsertSnapshotLedger_AssignsTimestamp(t *testing.T) {
	entry := core.SnapshotEntry{VersionInt: 1, Commit: "abc123"}
	ledger := upsertSnapshotLedger(nil, entry)
	if len(ledger) != 1 {
		t.Fatalf("expected ledger entry, got %d", len(ledger))
	}
	if ledger[0].Timestamp == 0 {
		t.Fatalf("expected timestamp to be set")
	}
	if ledger[0].Commit != "abc123" {
		t.Fatalf("expected commit to be preserved")
	}
}
