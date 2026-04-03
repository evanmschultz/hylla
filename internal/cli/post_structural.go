// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"strings"

	dgraphledger "github.com/evanmschultz/hylla/internal/adapters/ledger/dgraph"
	dgraphstore "github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ingest/enrichment"
	"github.com/evanmschultz/hylla/internal/ingest/structural"
	"github.com/evanmschultz/hylla/internal/ports"
)

// runEmbeddingsOnlyWithSharedPostStructuralForCLI is overrideable in tests so inspect/MCP wiring can be verified without opening a real ledger client.
var runEmbeddingsOnlyWithSharedPostStructuralForCLI = runEmbeddingsOnlyWithSharedPostStructural

// buildStructuralIngestMetadataUpdate assembles the shared metadata-touch payload after structural write and close.
func buildStructuralIngestMetadataUpdate(identity artifactIdentity, updatePolicy *core.ArtifactUpdatePolicy, snapshot int64, commit string, versionInfo RepoVersionInfo) repoIngestUpdate {
	update := repoIngestUpdate{
		SourceID:             identity.SourceID,
		SourceKind:           identity.SourceKind,
		SourceURL:            identity.SourceURL,
		ArtifactKind:         identity.ArtifactKind,
		ArtifactSubpath:      identity.ArtifactSubpath,
		Language:             identity.Language,
		UpdatePolicy:         updatePolicy,
		Snapshot:             snapshot,
		LastStructuralCommit: strings.TrimSpace(commit),
		CommitTimestamp:      versionInfo.CommitTimestamp,
		LatestTag:            versionInfo.LatestTag,
		LatestRelease:        versionInfo.LatestRelease,
		ModuleVersion:        versionInfo.ModuleVersion,
		GitDescribe:          versionInfo.GitDescribe,
		VersionOrdinal:       versionInfo.VersionOrdinal,
		VersionSemverStr:     versionInfo.VersionSemverStr,
	}
	if snapshot > 0 || strings.TrimSpace(commit) != "" {
		update.LedgerEntry = &core.SnapshotEntry{
			SnapshotInt: snapshot,
			Commit:      strings.TrimSpace(commit),
		}
	}
	return update
}

// runEmbeddingsOnlyWithSharedPostStructural routes embeddings-only through the shared task-aware enrichment service so unchanged nodes copy forward and changed nodes only refresh embeddings.
func runEmbeddingsOnlyWithSharedPostStructural(ctx context.Context, storage ports.StoragePort, dgraphAddr string, logger ports.Logger, config core.Config, req structural.Request, embeddingModel string, blockIDs, packageIDs, projectIDs []string, progress core.ProgressReporter) (core.LLMRunReport, error) {
	if storage == nil {
		return core.LLMRunReport{}, fmt.Errorf("storage is nil")
	}
	if logger == nil {
		return core.LLMRunReport{}, fmt.Errorf("logger is nil")
	}

	factory := newProviderFactory(logger, config)
	embeddingRef, err := resolveEmbeddingProviderRef(config)
	if err != nil {
		return core.LLMRunReport{}, err
	}
	embedder, _, err := factory.buildRegistryProvider(embeddingRef, true)
	if err != nil {
		return core.LLMRunReport{}, err
	}
	if strings.TrimSpace(dgraphAddr) == "" {
		return core.LLMRunReport{}, fmt.Errorf("dgraph address is empty")
	}

	ledgerClient, err := dgraphstore.Open(dgraphAddr)
	if err != nil {
		return core.LLMRunReport{}, fmt.Errorf("ledger client: %w", err)
	}
	defer func() {
		_ = ledgerClient.Close()
	}()

	ledger, err := dgraphledger.NewLedger(ledgerClient)
	if err != nil {
		return core.LLMRunReport{}, fmt.Errorf("ledger: %w", err)
	}
	allowlist := loadStructuredModelAllowlistFallback(logger)
	service, err := enrichment.NewService(storage, ledger, nil, embedder, nil, allowlist, logger)
	if err != nil {
		return core.LLMRunReport{}, fmt.Errorf("enrichment service: %w", err)
	}
	if err := service.CreateTasks(ctx, enrichment.CreateTasksRequest{
		ArtifactRef:  req.ArtifactRef,
		RunID:        req.RunID,
		VersionStart: req.Snapshot.Start,
		BlockIDs:     blockIDs,
		PackageIDs:   packageIDs,
		ProjectIDs:   projectIDs,
	}); err != nil {
		return core.LLMRunReport{}, fmt.Errorf("create enrichment tasks: %w", err)
	}
	return service.RunEmbeddingsOnly(ctx, enrichment.Request{
		ArtifactRef:             req.ArtifactRef,
		RunID:                   req.RunID,
		VersionStart:            req.Snapshot.Start,
		BlockIDs:                blockIDs,
		PackageIDs:              packageIDs,
		ProjectIDs:              projectIDs,
		EmbeddingModel:          embeddingModel,
		EmbeddingDimensions:     config.Embedding.Dimensions,
		EmbeddingRetryMax:       config.Embedding.RetryMax,
		EmbeddingBudgetCalls:    config.Embedding.BudgetCalls,
		EmbeddingBudgetInputs:   config.Embedding.BudgetInputs,
		EmbeddingMaxInputTokens: config.Embedding.MaxInputTokens,
		EmbeddingChunkTokens:    config.Embedding.ChunkTokens,
		EmbeddingOversizePolicy: config.Embedding.OversizePolicy,
		Timeout:                 resolveTimeout(config),
		Progress:                progress,
	})
}
