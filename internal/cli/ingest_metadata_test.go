// Package cli provides tests for ingest metadata helpers.
package cli

import (
	"context"
	"encoding/json"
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
	entry := core.SnapshotEntry{SnapshotInt: 2, VersionInt: 2, Commit: "abc123"}
	meta, err := updateRepoIngestMetadata(context.Background(), storage, repoRef, repoIngestUpdate{
		UpdatePolicy:         &core.ArtifactUpdatePolicy{Mode: core.ArtifactUpdateModeStableRelease, SelectorKind: core.ArtifactUpdateSelectorKindVersionTag, SelectorValue: "v1.2.3"},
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
	if len(meta.SnapshotLedger) != 1 {
		t.Fatalf("expected snapshot ledger entry")
	}
	if len(meta.SnapshotDescriptors) != 1 {
		t.Fatalf("expected snapshot descriptor entry")
	}
	if meta.SnapshotDescriptors[0].SnapshotInt != 2 || meta.SnapshotDescriptors[0].Commit != "abc123" {
		t.Fatalf("unexpected snapshot descriptor: %+v", meta.SnapshotDescriptors[0])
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
	if storage.upsertRepoMetadata.UpdatePolicy == nil || storage.upsertRepoMetadata.UpdatePolicy.Mode != core.ArtifactUpdateModeStableRelease {
		t.Fatalf("expected update policy to be stored, got %+v", storage.upsertRepoMetadata.UpdatePolicy)
	}
}

// TestUpdateRepoIngestMetadata_BackfillPreservesCurrentDescriptor verifies historical ingests do not clobber active branch metadata.
func TestUpdateRepoIngestMetadata_BackfillPreservesCurrentDescriptor(t *testing.T) {
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	storage := &stubStorage{
		loadRepoMetadata: core.ArtifactMetadata{
			ArtifactRef:     repoRef,
			CurrentSnapshot: 3,
			LatestTag:       "v0.3.0",
			LatestRelease:   "v0.3.0",
			ModuleVersion:   "v0.3.0",
			GitDescribe:     "v0.3.0-0-gcurrent",
			SnapshotLedger: []core.SnapshotEntry{
				{SnapshotInt: 3, VersionInt: 3, Commit: "current", Timestamp: 3},
			},
			SnapshotDescriptors: []core.SnapshotDescriptorEntry{
				{SnapshotInt: 3, VersionInt: 3, Commit: "current", LatestTag: "v0.3.0", LatestRelease: "v0.3.0", ModuleVersion: "v0.3.0", GitDescribe: "v0.3.0-0-gcurrent", Timestamp: 3},
			},
		},
		loadRepoMetadataOK: true,
	}

	_, err := updateRepoIngestMetadata(context.Background(), storage, repoRef, repoIngestUpdate{
		Snapshot:             2,
		LedgerEntry:          &core.SnapshotEntry{SnapshotInt: 2, VersionInt: 2, Commit: "old"},
		LastStructuralCommit: "old",
		LatestTag:            "v0.1.0",
		LatestRelease:        "v0.1.0",
		ModuleVersion:        "v0.1.0",
		GitDescribe:          "v0.1.0-0-gold",
	})
	if err != nil {
		t.Fatalf("updateRepoIngestMetadata: %v", err)
	}

	if storage.upsertRepoMetadata.LatestTag != "v0.3.0" {
		t.Fatalf("latest tag = %q, want active tag v0.3.0", storage.upsertRepoMetadata.LatestTag)
	}
	if storage.upsertRepoMetadata.ModuleVersion != "v0.3.0" {
		t.Fatalf("module version = %q, want active version v0.3.0", storage.upsertRepoMetadata.ModuleVersion)
	}
	if storage.upsertRepoMetadata.GitDescribe != "v0.3.0-0-gcurrent" {
		t.Fatalf("git describe = %q, want active describe v0.3.0-0-gcurrent", storage.upsertRepoMetadata.GitDescribe)
	}
	if len(storage.upsertRepoMetadata.SnapshotDescriptors) != 2 {
		t.Fatalf("expected two snapshot descriptors, got %d", len(storage.upsertRepoMetadata.SnapshotDescriptors))
	}
	if storage.upsertRepoMetadata.SnapshotDescriptors[0].SnapshotInt != 2 {
		t.Fatalf("expected backfill descriptor to be recorded, got %+v", storage.upsertRepoMetadata.SnapshotDescriptors)
	}
	if len(storage.upsertRepoMetadata.SnapshotLedger) != 2 {
		t.Fatalf("expected backfill snapshot ledger entry, got %+v", storage.upsertRepoMetadata.SnapshotLedger)
	}
	if storage.upsertRepoMetadata.SnapshotLedger[0].SnapshotValue() != 2 {
		t.Fatalf("expected backfill snapshot ledger to include snapshot 2, got %+v", storage.upsertRepoMetadata.SnapshotLedger)
	}
}

// TestUpdateRepoIngestMetadata_RepoSummaryDocsLoadedClearsStaleDocs verifies explicit repo-doc reloads can clear stale markdown context.
func TestUpdateRepoIngestMetadata_RepoSummaryDocsLoadedClearsStaleDocs(t *testing.T) {
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	storage := &stubStorage{
		loadRepoMetadata: core.ArtifactMetadata{
			ArtifactRef:          repoRef,
			ReadmeMarkdown:       "old readme",
			TopLevelMarkdownDocs: `{"ARCHITECTURE.md":"old"}`,
		},
		loadRepoMetadataOK: true,
	}

	if _, err := updateRepoIngestMetadata(context.Background(), storage, repoRef, repoIngestUpdate{
		RepoSummaryDocsLoaded: true,
		ReadmeMarkdown:        "",
		TopLevelMarkdownDocs:  "",
	}); err != nil {
		t.Fatalf("updateRepoIngestMetadata: %v", err)
	}
	if storage.upsertRepoMetadata.ReadmeMarkdown != "" {
		t.Fatalf("expected ReadmeMarkdown to clear, got %q", storage.upsertRepoMetadata.ReadmeMarkdown)
	}
	if storage.upsertRepoMetadata.TopLevelMarkdownDocs != "" {
		t.Fatalf("expected TopLevelMarkdownDocs to clear, got %q", storage.upsertRepoMetadata.TopLevelMarkdownDocs)
	}
}

// TestBuildStructuralIngestMetadataUpdate verifies inspect and MCP share the same structural metadata-touch payload.
func TestBuildStructuralIngestMetadataUpdate(t *testing.T) {
	identity := artifactIdentity{
		SourceID:        "source-id",
		SourceKind:      core.SourceKindGitRepo,
		SourceURL:       "https://github.com/acme/repo",
		ArtifactKind:    core.ArtifactKindGoModule,
		ArtifactSubpath: "subdir",
		Language:        core.LanguageGo,
	}
	policy := &core.ArtifactUpdatePolicy{Mode: core.ArtifactUpdateModeFloatingBranch, SelectorKind: core.ArtifactUpdateSelectorKindBranchHead, SelectorValue: "main"}
	versionInfo := RepoVersionInfo{
		LatestTag:     "v1.2.3",
		LatestRelease: "v1.2.2",
		ModuleVersion: "v1.2.3",
		GitDescribe:   "v1.2.3-1-gabc1234",
	}
	update := buildStructuralIngestMetadataUpdate(identity, policy, 7, "abc123", versionInfo)
	if update.SourceID != identity.SourceID || update.SourceKind != identity.SourceKind || update.SourceURL != identity.SourceURL {
		t.Fatalf("unexpected source fields: %+v", update)
	}
	if update.ArtifactKind != identity.ArtifactKind || update.ArtifactSubpath != identity.ArtifactSubpath || update.Language != identity.Language {
		t.Fatalf("unexpected artifact fields: %+v", update)
	}
	if update.UpdatePolicy == nil || update.UpdatePolicy.Mode != policy.Mode || update.UpdatePolicy.SelectorValue != policy.SelectorValue {
		t.Fatalf("unexpected update policy: %+v", update.UpdatePolicy)
	}
	if update.Snapshot != 7 {
		t.Fatalf("expected snapshot 7, got %d", update.Snapshot)
	}
	if update.LedgerEntry == nil || update.LedgerEntry.SnapshotValue() != 7 || update.LedgerEntry.Commit != "abc123" {
		t.Fatalf("unexpected ledger entry: %+v", update.LedgerEntry)
	}
	if update.LastStructuralCommit != "abc123" {
		t.Fatalf("expected last structural commit, got %q", update.LastStructuralCommit)
	}
	if update.LatestTag != versionInfo.LatestTag || update.LatestRelease != versionInfo.LatestRelease {
		t.Fatalf("unexpected version info: %+v", update)
	}
	if update.ModuleVersion != versionInfo.ModuleVersion || update.GitDescribe != versionInfo.GitDescribe {
		t.Fatalf("unexpected version strings: %+v", update)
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

// TestUpdateRepoEnrichmentMetadata_PersistsLLMCallRecords verifies durable call records are written alongside rollups.
func TestUpdateRepoEnrichmentMetadata_PersistsLLMCallRecords(t *testing.T) {
	now := time.Date(2026, 3, 31, 20, 0, 0, 0, time.UTC)
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	storage := &stubStorage{
		loadRepoMetadata:   core.ArtifactMetadata{ArtifactRef: repoRef},
		loadRepoMetadataOK: true,
	}
	call := core.LLMCallRecord{
		CallKey:        "run-1:embedding:1",
		ArtifactRef:    repoRef,
		RunID:          "run-1",
		Operation:      core.LLMOperationEmbedding,
		ProviderType:   "openai",
		ModelRequested: "text-embedding-3-small",
		OperationTelemetry: core.LLMResponseTelemetry{
			Operation:  "embedding",
			CostSource: core.CostSourceComputed,
			Usage: core.UsageTotals{
				InputTokens:         42,
				TotalTokens:         42,
				EstimatedInputCount: 3,
			},
			Costs: core.CostTotals{
				EstimatedUSD: 0.00084,
			},
		},
		TargetNodeType: core.EnrichmentNodeBlock,
		TargetIDs:      []string{"block/a", "block/b"},
		RecordedAt:     now,
	}
	_, err := updateRepoEnrichmentMetadata(context.Background(), storage, repoRef, repoEnrichmentUpdate{
		Mode:           core.EnrichmentModeEmbeddingsOnly,
		EmbeddingModel: "text-embedding-3-small",
		RunCostTotals: &core.RunCostTotals{
			RunID:             "run-1",
			EmbeddingCalls:    1,
			SummaryFailures:   2,
			EmbeddingFailures: 1,
			EnrichmentTargets: 7,
			Reused:            3,
			DurationMS:        3210,
			Usage:             call.OperationTelemetry.Usage,
			Costs:             call.OperationTelemetry.Costs,
			UpdatedAt:         now,
		},
		CallRecords: []core.LLMCallRecord{call},
		Status:      core.EnrichmentStatusComplete,
		StartedAt:   now.Add(-time.Minute),
		EndedAt:     now,
	})
	if err != nil {
		t.Fatalf("updateRepoEnrichmentMetadata: %v", err)
	}
	if len(storage.upsertLLMCallRecords) != 1 {
		t.Fatalf("expected one llm call record write, got %d", len(storage.upsertLLMCallRecords))
	}
	if storage.upsertLLMCallRecords[0].CallKey != call.CallKey {
		t.Fatalf("call key = %q, want %q", storage.upsertLLMCallRecords[0].CallKey, call.CallKey)
	}
	if storage.upsertRepoMetadata.LLMCostSummary == "" {
		t.Fatalf("expected llm cost summary to be stored")
	}
	var summary core.LLMCostSummary
	if err := json.Unmarshal([]byte(storage.upsertRepoMetadata.LLMCostSummary), &summary); err != nil {
		t.Fatalf("decode llm cost summary: %v", err)
	}
	if summary.LatestRun.SummaryFailures != 2 {
		t.Fatalf("latest summary failures = %d, want 2", summary.LatestRun.SummaryFailures)
	}
	if summary.LatestRun.EmbeddingFailures != 1 {
		t.Fatalf("latest embedding failures = %d, want 1", summary.LatestRun.EmbeddingFailures)
	}
	if summary.LatestRun.EnrichmentTargets != 7 {
		t.Fatalf("latest enrichment targets = %d, want 7", summary.LatestRun.EnrichmentTargets)
	}
	if summary.LatestRun.DurationMS != 3210 {
		t.Fatalf("latest duration = %d, want 3210", summary.LatestRun.DurationMS)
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
