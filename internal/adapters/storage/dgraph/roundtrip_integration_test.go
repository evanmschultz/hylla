// Package dgraph exercises storage adapter round-trips against a live Dgraph instance.
package dgraph

import (
	"context"
	"encoding/json"
	"fmt"
	"slices"
	"sort"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// equalStringSlices reports whether two string slices match exactly in order.
func equalStringSlices(got []string, want []string) bool {
	got = append([]string(nil), got...)
	want = append([]string(nil), want...)
	slices.Sort(got)
	slices.Sort(want)
	return slices.Equal(got, want)
}

// TestStorage_RoundTrip_MetadataStructuralAndEnrichment verifies the adapter round-trips core storage flows.
func TestStorage_RoundTrip_MetadataStructuralAndEnrichment(t *testing.T) {
	ctx, client := startDgraph(t)
	storage := newRoundTripStorage(t, ctx, client)

	ref := core.ArtifactRef{ArtifactID: "github.com/acme/mod", Branch: "main"}
	versionOne := int64(1)
	versionThree := int64(3)
	now := time.Date(2026, 3, 17, 0, 0, 0, 0, time.UTC)

	batchOne := structuralFixtureBatch(ref, versionOne, "run-1")
	if err := storage.WriteStructural(ctx, batchOne); err != nil {
		t.Fatalf("WriteStructural(v1): %v", err)
	}
	batchThree := structuralFixtureBatch(ref, versionThree, "")
	if err := storage.WriteStructural(ctx, batchThree); err != nil {
		t.Fatalf("WriteStructural(v3): %v", err)
	}

	metadata := core.ArtifactMetadata{
		SourceID:        "github.com/acme/source",
		SourceKind:      core.SourceKindGitRepo,
		SourceURL:       "https://github.com/acme/mod.git",
		ArtifactRef:     ref,
		ArtifactKind:    core.ArtifactKindGoModule,
		Language:        core.LanguageGo,
		ArtifactSubpath: ".",
		UpdatePolicy: &core.ArtifactUpdatePolicy{
			Mode:            core.ArtifactUpdateModeStableRelease,
			SelectorKind:    core.ArtifactUpdateSelectorKindVersionTag,
			SelectorValue:   "v0.3.0",
			TrackedBranch:   ref.Branch,
			AllowPrerelease: false,
		},
		CurrentSnapshot:      versionThree,
		SnapshotLedger:       []core.SnapshotEntry{{VersionInt: versionOne, Commit: "c1", Timestamp: now.Unix()}, {VersionInt: versionThree, Commit: "c3", Timestamp: now.Add(time.Minute).Unix()}},
		IngestSnapshot:       versionThree,
		IngestSnapshotLedger: []core.SnapshotEntry{{VersionInt: versionOne, Commit: "c1", Timestamp: now.Unix()}, {VersionInt: versionThree, Commit: "c3", Timestamp: now.Add(time.Minute).Unix()}},
		SnapshotDescriptors: []core.SnapshotDescriptorEntry{
			{VersionInt: versionOne, Commit: "c1", LatestTag: "v0.1.0", LatestRelease: "v0.1.0", ModuleVersion: "v0.1.0", GitDescribe: "v0.1.0-0-gc1", Timestamp: now.Unix()},
			{VersionInt: versionThree, Commit: "c3", LatestTag: "v0.3.0", LatestRelease: "v0.3.0", ModuleVersion: "v0.3.0", GitDescribe: "v0.3.0-0-gc3", Timestamp: now.Add(time.Minute).Unix()},
		},
		LastProcessedCommit:  "c3",
		TargetCommit:         "c3",
		LastProcessedTag:     "v0.3.0",
		LastStructuralCommit: "c3",
		LastEmbeddingCommit:  "c3",
		LastEnrichmentCommit: "c3",
		LatestTag:            "v0.3.0",
		LatestRelease:        "v0.3.0",
		ModuleVersion:        "v0.3.0",
		GitDescribe:          "v0.3.0-0-gc3",
		ReadmeMarkdown:       "# Example\n\nProject readme.",
		TopLevelMarkdownDocs: `{"ARCHITECTURE.md":"Architecture notes."}`,
		ProcessedAt:          now,
		IngestVersion:        "1",
		SchemaRev:            "rev-1",
		EnrichmentModels:     `{"summary":"gpt-5"}`,
		EmbeddingModel:       "text-embedding-3-large",
		EnrichmentMode:       "full_enrichment",
		SummaryAvailable:     true,
		EmbeddingMode:        "summary_and_content",
		EnrichmentStatus:     core.EnrichmentStatusComplete,
		EnrichmentError:      "",
		EnrichmentStartedAt:  now,
		EnrichmentEndedAt:    now.Add(2 * time.Minute),
	}
	if err := storage.UpsertArtifactMetadata(ctx, metadata); err != nil {
		t.Fatalf("UpsertArtifactMetadata: %v", err)
	}

	index := core.ArtifactIndex{
		SourceID:        metadata.SourceID,
		SourceKind:      metadata.SourceKind,
		SourceURL:       metadata.SourceURL,
		ArtifactID:      ref.ArtifactID,
		ArtifactKind:    metadata.ArtifactKind,
		Language:        metadata.Language,
		ArtifactSubpath: metadata.ArtifactSubpath,
		DefaultBranch:   ref.Branch,
		UpdatedAt:       now,
		Branches: []core.ArtifactIndexBranch{
			{
				ArtifactRef:         ref,
				CurrentSnapshot:     versionThree,
				LastProcessedCommit: "c3",
				TargetCommit:        "c3",
				UpdatedAt:           now,
			},
		},
	}
	if err := storage.UpsertArtifactIndex(ctx, index); err != nil {
		t.Fatalf("UpsertArtifactIndex: %v", err)
	}

	loadedMetadata, ok, err := storage.LoadArtifactMetadata(ctx, ref)
	if err != nil {
		t.Fatalf("LoadArtifactMetadata: %v", err)
	}
	if !ok {
		t.Fatalf("expected metadata to be present")
	}
	if loadedMetadata.SourceID != metadata.SourceID || loadedMetadata.ArtifactKind != metadata.ArtifactKind || loadedMetadata.CurrentSnapshot != versionThree {
		t.Fatalf("LoadArtifactMetadata() = %#v", loadedMetadata)
	}
	if len(loadedMetadata.SnapshotDescriptors) != 2 {
		t.Fatalf("expected snapshot descriptors to round-trip, got %#v", loadedMetadata.SnapshotDescriptors)
	}
	if loadedMetadata.ReadmeMarkdown != metadata.ReadmeMarkdown || loadedMetadata.TopLevelMarkdownDocs != metadata.TopLevelMarkdownDocs {
		t.Fatalf("expected repo-doc metadata to round-trip, got %#v", loadedMetadata)
	}
	if loadedMetadata.UpdatePolicy == nil || loadedMetadata.UpdatePolicy.Mode != core.ArtifactUpdateModeStableRelease {
		t.Fatalf("expected update policy to round-trip, got %#v", loadedMetadata.UpdatePolicy)
	}

	loadedIndex, ok, err := storage.LoadArtifactIndex(ctx, ref.ArtifactID)
	if err != nil {
		t.Fatalf("LoadArtifactIndex: %v", err)
	}
	if !ok {
		t.Fatalf("expected index to be present")
	}
	if loadedIndex.SourceID != metadata.SourceID || loadedIndex.DefaultBranch != ref.Branch || len(loadedIndex.Branches) != 1 {
		t.Fatalf("LoadArtifactIndex() = %#v", loadedIndex)
	}

	projects, err := storage.LookupProjects(ctx, ref, []string{"project:github.com/acme/mod"})
	if err != nil {
		t.Fatalf("LookupProjects: %v", err)
	}
	projectMeta := projects["project:github.com/acme/mod"]
	if projectMeta.IntroducedVersion != versionOne || projectMeta.DefinitionVersionStart != versionThree {
		t.Fatalf("LookupProjects() = %#v", projectMeta)
	}
	packages, err := storage.LookupPackages(ctx, ref, []string{"github.com/acme/mod/pkg", "github.com/acme/mod/internal/empty"})
	if err != nil {
		t.Fatalf("LookupPackages: %v", err)
	}
	if len(packages) != 2 {
		t.Fatalf("LookupPackages() len = %d, want 2", len(packages))
	}
	blocks, err := storage.LookupBlocks(ctx, ref, []string{"github.com/acme/mod/pkg/Thing", "github.com/acme/mod/pkg/Thing.String"})
	if err != nil {
		t.Fatalf("LookupBlocks: %v", err)
	}
	if len(blocks) != 2 {
		t.Fatalf("LookupBlocks() len = %d, want 2", len(blocks))
	}

	introduced, err := storage.LookupBlocksIntroduced(ctx, ref, []string{"github.com/acme/mod/pkg/Thing"})
	if err != nil {
		t.Fatalf("LookupBlocksIntroduced: %v", err)
	}
	if introduced["github.com/acme/mod/pkg/Thing"].IntroducedVersion != versionOne {
		t.Fatalf("LookupBlocksIntroduced() = %#v", introduced)
	}

	previous, err := storage.PreviousSnapshot(ctx, ref, 4)
	if err != nil {
		t.Fatalf("PreviousSnapshot(metadata): %v", err)
	}
	if previous != versionThree {
		t.Fatalf("PreviousSnapshot(metadata) = %d, want %d", previous, versionThree)
	}

	blockInputs, err := storage.LoadBlockEnrichmentInputs(ctx, ref, []string{"github.com/acme/mod/pkg/Thing"}, versionThree)
	if err != nil {
		t.Fatalf("LoadBlockEnrichmentInputs: %v", err)
	}
	blockInput := blockInputs["github.com/acme/mod/pkg/Thing"]
	if len(blockInput.DepsProject) != 1 {
		t.Fatalf("LoadBlockEnrichmentInputs() = %#v", blockInputs)
	}
	if got, want := blockInput.SummaryContextIDs, []string{"github.com/acme/mod/pkg/Thing.String"}; !equalStringSlices(got, want) {
		t.Fatalf("block summary_context_ids = %v, want %v", got, want)
	}
	if got, want := blockInput.SummaryDepStdlibIDs, []string{"fmt"}; !equalStringSlices(got, want) {
		t.Fatalf("block summary_dep_stdlib_ids = %v, want %v", got, want)
	}
	if got, want := blockInput.SummaryDepThirdPartyIDs, []string{"github.com/acme/lib"}; !equalStringSlices(got, want) {
		t.Fatalf("block summary_dep_third_party_ids = %v, want %v", got, want)
	}
	packageInputs, err := storage.LoadPackageEnrichmentInputs(ctx, ref, []string{"github.com/acme/mod/pkg"}, versionThree)
	if err != nil {
		t.Fatalf("LoadPackageEnrichmentInputs: %v", err)
	}
	packageInput := packageInputs["github.com/acme/mod/pkg"]
	if len(packageInput.ChildIDs) != 2 || len(packageInput.DepsPackage) == 0 {
		t.Fatalf("LoadPackageEnrichmentInputs() = %#v", packageInputs)
	}
	if got, want := packageInput.SummaryChildContextIDs, []string{"github.com/acme/mod/pkg/Thing", "github.com/acme/mod/pkg/Thing.String"}; !equalStringSlices(got, want) {
		t.Fatalf("package summary_child_context_ids = %v, want %v", got, want)
	}
	if got, want := packageInput.SummaryDepPackageIDs, []string{"github.com/acme/mod/internal/empty"}; !equalStringSlices(got, want) {
		t.Fatalf("package summary_dep_package_ids = %v, want %v", got, want)
	}
	projectInputs, err := storage.LoadProjectEnrichmentInputs(ctx, ref, []string{"project:github.com/acme/mod"}, versionThree)
	if err != nil {
		t.Fatalf("LoadProjectEnrichmentInputs: %v", err)
	}
	projectInput := projectInputs["project:github.com/acme/mod"]
	if len(projectInput.ChildIDs) != 2 {
		t.Fatalf("LoadProjectEnrichmentInputs() = %#v", projectInputs)
	}
	if got, want := projectInput.SummaryChildContextIDs, []string{"github.com/acme/mod/pkg"}; !equalStringSlices(got, want) {
		t.Fatalf("project summary_child_context_ids = %v, want %v", got, want)
	}
	if got, want := projectInput.SummaryDepPackageIDs, []string{"github.com/acme/mod/internal/empty"}; !equalStringSlices(got, want) {
		t.Fatalf("project summary_dep_package_ids = %v, want %v", got, want)
	}

	updates := []core.EnrichmentUpdate{
		{
			ArtifactRef:           ref,
			ID:                    "project:github.com/acme/mod",
			NodeType:              core.EnrichmentNodeProject,
			VersionStart:          versionThree,
			Summary:               "Project summary.",
			SummaryEmbedding:      []float32{1, 2},
			ContentEmbedding:      []float32{3, 4},
			DocstringEmbedding:    []float32{5, 6},
			SummaryContextIDs:     []string{"pkg"},
			DocstringAccuracy:     core.DocstringAccuracyAccurate,
			DocstringCompleteness: core.DocstringCompletenessComplete,
			ImportantComments:     []core.ImportantComment{{Type: core.ImportantCommentTodo, Text: "todo"}},
			ImportantCommentTypes: []string{string(core.ImportantCommentTodo)},
			Enriched:              true,
			EnrichedAt:            now.Add(3 * time.Minute),
			EnrichmentModel:       core.EnrichmentModel{Provider: "openai", Model: "gpt-5-mini"},
			EnrichmentRunID:       "enrich-1",
		},
		{
			ArtifactRef:           ref,
			ID:                    "github.com/acme/mod/pkg",
			NodeType:              core.EnrichmentNodePackage,
			VersionStart:          versionThree,
			Summary:               "Package summary.",
			SummaryEmbedding:      []float32{1, 1},
			ContentEmbedding:      []float32{2, 2},
			DocstringEmbedding:    []float32{3, 3},
			SummaryContextIDs:     []string{"thing"},
			DocstringAccuracy:     core.DocstringAccuracyAccurate,
			DocstringCompleteness: core.DocstringCompletenessComplete,
			Enriched:              true,
			EnrichedAt:            now.Add(4 * time.Minute),
			EnrichmentModel:       core.EnrichmentModel{Provider: "openai", Model: "gpt-5-mini"},
			EnrichmentRunID:       "enrich-1",
		},
		{
			ArtifactRef:           ref,
			ID:                    "github.com/acme/mod/pkg/Thing",
			NodeType:              core.EnrichmentNodeBlock,
			VersionStart:          versionThree,
			Summary:               "Thing summary.",
			SummaryEmbedding:      []float32{8, 9},
			ContentEmbedding:      []float32{10, 11},
			DocstringEmbedding:    []float32{12, 13},
			SummaryContextIDs:     []string{"thing-string"},
			DocstringAccuracy:     core.DocstringAccuracyAccurate,
			DocstringCompleteness: core.DocstringCompletenessComplete,
			ImportantComments:     []core.ImportantComment{{Type: core.ImportantCommentWarning, Text: "warn"}},
			ImportantCommentTypes: []string{string(core.ImportantCommentWarning)},
			Enriched:              true,
			EnrichedAt:            now.Add(5 * time.Minute),
			EnrichmentModel:       core.EnrichmentModel{Provider: "openai", Model: "gpt-5-mini"},
			EnrichmentRunID:       "enrich-1",
		},
	}
	if err := storage.WriteEnrichment(ctx, updates); err != nil {
		t.Fatalf("WriteEnrichment: %v", err)
	}

	snapshots, err := storage.LookupEnrichmentSnapshots(ctx, ref, []string{"github.com/acme/mod/pkg/Thing"}, versionThree, core.EnrichmentNodeBlock)
	if err != nil {
		t.Fatalf("LookupEnrichmentSnapshots: %v", err)
	}
	snapshot := snapshots["github.com/acme/mod/pkg/Thing"]
	if snapshot.Summary != "Thing summary." || !snapshot.Enriched || len(snapshot.SummaryEmbedding) != 2 {
		t.Fatalf("LookupEnrichmentSnapshots() = %#v", snapshot)
	}
}

// TestStorage_UpsertArtifactMetadata_ClearsOptionalFields verifies empty metadata values delete stale predicates.
func TestStorage_UpsertArtifactMetadata_ClearsOptionalFields(t *testing.T) {
	ctx, client := startDgraph(t)
	storage := newRoundTripStorage(t, ctx, client)

	ref := core.ArtifactRef{ArtifactID: "github.com/acme/mod", Branch: "main"}
	now := time.Date(2026, 3, 20, 0, 0, 0, 0, time.UTC)
	metadata := core.ArtifactMetadata{
		SourceID:     "github.com/acme/source",
		SourceKind:   core.SourceKindGitRepo,
		SourceURL:    "https://github.com/acme/mod.git",
		ArtifactRef:  ref,
		ArtifactKind: core.ArtifactKindGoModule,
		Language:     core.LanguageGo,
		UpdatePolicy: &core.ArtifactUpdatePolicy{
			Mode:          core.ArtifactUpdateModeFloatingBranch,
			SelectorKind:  core.ArtifactUpdateSelectorKindBranchHead,
			SelectorValue: "main",
			TrackedBranch: "main",
		},
		CurrentSnapshot:      1,
		IngestSnapshot:       1,
		LastStructuralCommit: "c1",
		LatestTag:            "v0.1.0",
		ModuleVersion:        "v0.1.0",
		GitDescribe:          "v0.1.0-0-gc1",
		EmbeddingModel:       "text-embedding-3-large",
		EnrichmentMode:       core.EnrichmentModeFull,
		EnrichmentStatus:     core.EnrichmentStatusFailed,
		EnrichmentError:      "context canceled",
		EnrichmentStartedAt:  now.Add(-time.Minute),
		EnrichmentEndedAt:    now,
	}
	if err := storage.UpsertArtifactMetadata(ctx, metadata); err != nil {
		t.Fatalf("UpsertArtifactMetadata(initial): %v", err)
	}

	metadata.EnrichmentStatus = core.EnrichmentStatusComplete
	metadata.EnrichmentError = ""
	metadata.EmbeddingModel = ""
	metadata.EnrichmentMode = ""
	metadata.EnrichmentEndedAt = time.Time{}
	metadata.UpdatePolicy = nil
	if err := storage.UpsertArtifactMetadata(ctx, metadata); err != nil {
		t.Fatalf("UpsertArtifactMetadata(clear): %v", err)
	}

	loaded, ok, err := storage.LoadArtifactMetadata(ctx, ref)
	if err != nil {
		t.Fatalf("LoadArtifactMetadata: %v", err)
	}
	if !ok {
		t.Fatalf("expected metadata to exist")
	}
	if loaded.EnrichmentError != "" {
		t.Fatalf("expected enrichment_error to clear, got %q", loaded.EnrichmentError)
	}
	if loaded.EmbeddingModel != "" {
		t.Fatalf("expected embedding_model to clear, got %q", loaded.EmbeddingModel)
	}
	if loaded.EnrichmentMode != "" {
		t.Fatalf("expected enrichment_mode to clear, got %q", loaded.EnrichmentMode)
	}
	if !loaded.EnrichmentEndedAt.IsZero() {
		t.Fatalf("expected enrichment_ended_at to clear, got %v", loaded.EnrichmentEndedAt)
	}
	if loaded.UpdatePolicy != nil {
		t.Fatalf("expected update_policy to clear, got %#v", loaded.UpdatePolicy)
	}
}

// TestStorage_WriteStructural_MaterializesExistingExternalPackageDependencies verifies cross-artifact package edges link to open provider packages.
func TestStorage_WriteStructural_MaterializesExistingExternalPackageDependencies(t *testing.T) {
	ctx, client := startDgraph(t)
	storage := newRoundTripStorage(t, ctx, client)

	providerRef := core.ArtifactRef{ArtifactID: "github.com/acme/provider", Branch: "main"}
	if err := storage.WriteStructural(ctx, structuralFixtureBatch(providerRef, 1, "provider-run")); err != nil {
		t.Fatalf("WriteStructural(provider): %v", err)
	}

	consumerRef := core.ArtifactRef{ArtifactID: "github.com/acme/consumer", Branch: "main"}
	consumerProjectID := "project:" + consumerRef.ArtifactID
	consumerPackageID := consumerRef.ArtifactID + "/pkg"
	consumerBatch := core.StructuralBatch{
		Projects: []core.Project{{
			ID:           consumerProjectID,
			SourceID:     "github.com/acme/consumer",
			SourceKind:   core.SourceKindGitRepo,
			ArtifactRef:  consumerRef,
			ArtifactKind: core.ArtifactKindGoModule,
			Language:     core.LanguageGo,
			CodeUnitKind: core.CodeUnitKindProject,
			Version:      core.VersionInterval{Start: 1, End: maxInt64Value},
		}},
		Packages: []core.Package{{
			ID:           consumerPackageID,
			ParentID:     consumerProjectID,
			SourceID:     "github.com/acme/consumer",
			SourceKind:   core.SourceKindGitRepo,
			ArtifactRef:  consumerRef,
			ArtifactKind: core.ArtifactKindGoModule,
			Language:     core.LanguageGo,
			CodeUnitKind: core.CodeUnitKindPackage,
			Version:      core.VersionInterval{Start: 1, End: maxInt64Value},
			ModulePath:   consumerRef.ArtifactID,
		}},
		ContainsEdges: []core.ContainsEdge{{ParentID: consumerProjectID, ChildID: consumerPackageID}},
		PackageDependencies: []core.PackageDependencyEdge{{
			FromID:        consumerPackageID,
			ToID:          providerRef.ArtifactID + "/pkg",
			ModuleVersion: "v0.1.0",
		}},
	}
	if err := storage.WriteStructural(ctx, consumerBatch); err != nil {
		t.Fatalf("WriteStructural(consumer): %v", err)
	}

	count := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q)) {
			count: count(~code.depends_on_package @filter(eq(artifact_ref, %q) AND eq(branch, %q)))
		}
	}`, providerRef.String(), providerRef.Branch, providerRef.ArtifactID+"/pkg", consumerRef.String(), consumerRef.Branch))
	if count != 1 {
		t.Fatalf("expected one reverse package dependency, got %d", count)
	}
}

// TestStorage_WriteStructural_MaterializesDeferredExternalPackageDependencies verifies provider ingests backfill package edges for already-open consumers.
func TestStorage_WriteStructural_MaterializesDeferredExternalPackageDependencies(t *testing.T) {
	ctx, client := startDgraph(t)
	storage := newRoundTripStorage(t, ctx, client)

	providerRef := core.ArtifactRef{ArtifactID: "github.com/acme/provider", Branch: "main"}
	consumerRef := core.ArtifactRef{ArtifactID: "github.com/acme/consumer", Branch: "main"}
	consumerProjectID := "project:" + consumerRef.ArtifactID
	consumerPackageID := consumerRef.ArtifactID + "/pkg"
	consumerBlockID := consumerPackageID + "/UseProvider"
	consumerBatch := core.StructuralBatch{
		Projects: []core.Project{{
			ID:           consumerProjectID,
			SourceID:     "github.com/acme/consumer",
			SourceKind:   core.SourceKindGitRepo,
			ArtifactRef:  consumerRef,
			ArtifactKind: core.ArtifactKindGoModule,
			Language:     core.LanguageGo,
			CodeUnitKind: core.CodeUnitKindProject,
			Version:      core.VersionInterval{Start: 1, End: maxInt64Value},
		}},
		Packages: []core.Package{{
			ID:           consumerPackageID,
			ParentID:     consumerProjectID,
			SourceID:     "github.com/acme/consumer",
			SourceKind:   core.SourceKindGitRepo,
			ArtifactRef:  consumerRef,
			ArtifactKind: core.ArtifactKindGoModule,
			Language:     core.LanguageGo,
			CodeUnitKind: core.CodeUnitKindPackage,
			Version:      core.VersionInterval{Start: 1, End: maxInt64Value},
			ModulePath:   consumerRef.ArtifactID,
		}},
		Blocks: []core.Block{{
			ID:             consumerBlockID,
			ParentID:       consumerPackageID,
			SourceID:       "github.com/acme/consumer",
			SourceKind:     core.SourceKindGitRepo,
			ArtifactRef:    consumerRef,
			ArtifactKind:   core.ArtifactKindGoModule,
			Language:       core.LanguageGo,
			CodeUnitKind:   core.BlockKindFunc.CodeUnitKind(),
			Version:        core.VersionInterval{Start: 1, End: maxInt64Value},
			Kind:           core.BlockKindFunc,
			FilePath:       "pkg/use_provider.go",
			DepsThirdParty: []string{providerRef.ArtifactID + "/pkg"},
		}},
		ContainsEdges: []core.ContainsEdge{
			{ParentID: consumerProjectID, ChildID: consumerPackageID},
			{ParentID: consumerPackageID, ChildID: consumerBlockID},
		},
		PackageDependencies: []core.PackageDependencyEdge{{
			FromID:        consumerPackageID,
			ToID:          providerRef.ArtifactID + "/pkg",
			ModuleVersion: "v0.1.0",
		}},
	}
	if err := storage.WriteStructural(ctx, consumerBatch); err != nil {
		t.Fatalf("WriteStructural(consumer): %v", err)
	}

	if err := storage.WriteStructural(ctx, structuralFixtureBatch(providerRef, 1, "provider-run")); err != nil {
		t.Fatalf("WriteStructural(provider): %v", err)
	}

	count := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q)) {
			count: count(~code.depends_on_package @filter(eq(artifact_ref, %q) AND eq(branch, %q)))
		}
	}`, providerRef.String(), providerRef.Branch, providerRef.ArtifactID+"/pkg", consumerRef.String(), consumerRef.Branch))
	if count != 1 {
		t.Fatalf("expected one reverse package dependency after provider ingest, got %d", count)
	}
}

// TestStorage_WriteStructural_ResolvesHistoricalExternalPackageDependencies verifies historical consumers bind to the provider row active at the same snapshot.
func TestStorage_WriteStructural_ResolvesHistoricalExternalPackageDependencies(t *testing.T) {
	ctx, client := startDgraph(t)
	storage := newRoundTripStorage(t, ctx, client)

	providerRef := core.ArtifactRef{ArtifactID: "github.com/acme/provider", Branch: "main"}
	providerProjectID := "project:" + providerRef.ArtifactID
	providerPackageID := providerRef.ArtifactID + "/pkg"
	providerEmptyPackageID := providerRef.ArtifactID + "/internal/empty"
	providerTypeID := providerPackageID + "/Thing"
	providerMethodID := providerPackageID + "/Thing.String"
	if err := storage.WriteStructural(ctx, structuralFixtureBatch(providerRef, 2, "provider-v2")); err != nil {
		t.Fatalf("WriteStructural(provider v2): %v", err)
	}
	if err := storage.CloseBlocks(ctx, providerRef, []string{providerTypeID, providerMethodID}, 2, 2, 0, 3); err != nil {
		t.Fatalf("CloseBlocks(provider v2): %v", err)
	}
	if err := storage.ClosePackages(ctx, providerRef, []string{providerPackageID, providerEmptyPackageID}, 2, 2, 0, 3); err != nil {
		t.Fatalf("ClosePackages(provider v2): %v", err)
	}
	if err := storage.CloseProjects(ctx, providerRef, []string{providerProjectID}, 2, 2, 0, 3); err != nil {
		t.Fatalf("CloseProjects(provider v2): %v", err)
	}
	if err := storage.WriteStructural(ctx, structuralFixtureBatch(providerRef, 3, "provider-v3")); err != nil {
		t.Fatalf("WriteStructural(provider v3): %v", err)
	}

	consumerRef := core.ArtifactRef{ArtifactID: "github.com/acme/consumer", Branch: "main"}
	consumerProjectID := "project:" + consumerRef.ArtifactID
	consumerPackageID := consumerRef.ArtifactID + "/pkg"
	consumerBatch := core.StructuralBatch{
		Projects: []core.Project{{
			ID:           consumerProjectID,
			SourceID:     "github.com/acme/consumer",
			SourceKind:   core.SourceKindGitRepo,
			ArtifactRef:  consumerRef,
			ArtifactKind: core.ArtifactKindGoModule,
			Language:     core.LanguageGo,
			CodeUnitKind: core.CodeUnitKindProject,
			Version:      core.VersionInterval{Start: 2, End: maxInt64Value},
		}},
		Packages: []core.Package{{
			ID:           consumerPackageID,
			ParentID:     consumerProjectID,
			SourceID:     "github.com/acme/consumer",
			SourceKind:   core.SourceKindGitRepo,
			ArtifactRef:  consumerRef,
			ArtifactKind: core.ArtifactKindGoModule,
			Language:     core.LanguageGo,
			CodeUnitKind: core.CodeUnitKindPackage,
			Version:      core.VersionInterval{Start: 2, End: maxInt64Value},
			ModulePath:   consumerRef.ArtifactID,
		}},
		ContainsEdges: []core.ContainsEdge{{ParentID: consumerProjectID, ChildID: consumerPackageID}},
		PackageDependencies: []core.PackageDependencyEdge{{
			FromID:        consumerPackageID,
			ToID:          providerPackageID,
			ModuleVersion: "v0.2.0",
		}},
	}
	if err := storage.WriteStructural(ctx, consumerBatch); err != nil {
		t.Fatalf("WriteStructural(consumer v2): %v", err)
	}

	v2Count := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)) {
			count: count(~code.depends_on_package @filter(eq(artifact_ref, %q) AND eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)))
		}
	}`, providerRef.String(), providerRef.Branch, providerPackageID, consumerRef.String(), consumerRef.Branch, consumerPackageID))
	if v2Count != 1 {
		t.Fatalf("expected consumer v2 to point to provider v2, got %d", v2Count)
	}
	v3Count := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 3)) {
			count: count(~code.depends_on_package @filter(eq(artifact_ref, %q) AND eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)))
		}
	}`, providerRef.String(), providerRef.Branch, providerPackageID, consumerRef.String(), consumerRef.Branch, consumerPackageID))
	if v3Count != 0 {
		t.Fatalf("expected consumer v2 not to point to provider v3, got %d", v3Count)
	}
}

// TestStorage_WriteStructural_MaterializesHistoricalDeferredExternalPackageDependencies verifies reverse-order provider backfills repair historical consumers at the matching snapshot.
func TestStorage_WriteStructural_MaterializesHistoricalDeferredExternalPackageDependencies(t *testing.T) {
	ctx, client := startDgraph(t)
	storage := newRoundTripStorage(t, ctx, client)

	providerRef := core.ArtifactRef{ArtifactID: "github.com/acme/provider", Branch: "main"}
	providerPackageID := providerRef.ArtifactID + "/pkg"
	if err := storage.WriteStructural(ctx, structuralFixtureBatch(providerRef, 3, "provider-v3")); err != nil {
		t.Fatalf("WriteStructural(provider v3): %v", err)
	}

	consumerRef := core.ArtifactRef{ArtifactID: "github.com/acme/consumer", Branch: "main"}
	consumerProjectID := "project:" + consumerRef.ArtifactID
	consumerPackageID := consumerRef.ArtifactID + "/pkg"
	consumerBlockID := consumerPackageID + "/UseProvider"
	consumerBatch := core.StructuralBatch{
		Projects: []core.Project{{
			ID:           consumerProjectID,
			SourceID:     "github.com/acme/consumer",
			SourceKind:   core.SourceKindGitRepo,
			ArtifactRef:  consumerRef,
			ArtifactKind: core.ArtifactKindGoModule,
			Language:     core.LanguageGo,
			CodeUnitKind: core.CodeUnitKindProject,
			Version:      core.VersionInterval{Start: 2, End: maxInt64Value},
		}},
		Packages: []core.Package{{
			ID:           consumerPackageID,
			ParentID:     consumerProjectID,
			SourceID:     "github.com/acme/consumer",
			SourceKind:   core.SourceKindGitRepo,
			ArtifactRef:  consumerRef,
			ArtifactKind: core.ArtifactKindGoModule,
			Language:     core.LanguageGo,
			CodeUnitKind: core.CodeUnitKindPackage,
			Version:      core.VersionInterval{Start: 2, End: maxInt64Value},
			ModulePath:   consumerRef.ArtifactID,
		}},
		Blocks: []core.Block{{
			ID:             consumerBlockID,
			ParentID:       consumerPackageID,
			SourceID:       "github.com/acme/consumer",
			SourceKind:     core.SourceKindGitRepo,
			ArtifactRef:    consumerRef,
			ArtifactKind:   core.ArtifactKindGoModule,
			Language:       core.LanguageGo,
			CodeUnitKind:   core.BlockKindFunc.CodeUnitKind(),
			Version:        core.VersionInterval{Start: 2, End: maxInt64Value},
			Kind:           core.BlockKindFunc,
			FilePath:       "pkg/use_provider.go",
			DepsThirdParty: []string{providerPackageID},
		}},
		ContainsEdges: []core.ContainsEdge{
			{ParentID: consumerProjectID, ChildID: consumerPackageID},
			{ParentID: consumerPackageID, ChildID: consumerBlockID},
		},
		PackageDependencies: []core.PackageDependencyEdge{{
			FromID:        consumerPackageID,
			ToID:          providerPackageID,
			ModuleVersion: "v0.2.0",
		}},
	}
	if err := storage.WriteStructural(ctx, consumerBatch); err != nil {
		t.Fatalf("WriteStructural(consumer v2): %v", err)
	}

	v3CountBefore := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 3)) {
			count: count(~code.depends_on_package @filter(eq(artifact_ref, %q) AND eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)))
		}
	}`, providerRef.String(), providerRef.Branch, providerPackageID, consumerRef.String(), consumerRef.Branch, consumerPackageID))
	if v3CountBefore != 0 {
		t.Fatalf("expected consumer v2 not to bind to provider v3 before historical backfill, got %d", v3CountBefore)
	}

	if err := storage.WriteStructural(ctx, structuralFixtureBatch(providerRef, 2, "provider-v2")); err != nil {
		t.Fatalf("WriteStructural(provider v2): %v", err)
	}

	v2Count := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)) {
			count: count(~code.depends_on_package @filter(eq(artifact_ref, %q) AND eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)))
		}
	}`, providerRef.String(), providerRef.Branch, providerPackageID, consumerRef.String(), consumerRef.Branch, consumerPackageID))
	if v2Count != 1 {
		t.Fatalf("expected historical provider backfill to repair consumer v2 edge, got %d", v2Count)
	}
	v3CountAfter := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 3)) {
			count: count(~code.depends_on_package @filter(eq(artifact_ref, %q) AND eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)))
		}
	}`, providerRef.String(), providerRef.Branch, providerPackageID, consumerRef.String(), consumerRef.Branch, consumerPackageID))
	if v3CountAfter != 0 {
		t.Fatalf("expected historical provider backfill not to leave consumer v2 on provider v3, got %d", v3CountAfter)
	}
}

// TestStorage_WriteStructural_ReconcilesStaleOlderProviderEdges verifies later provider history repairs consumer rows that initially bound to an older still-open provider row.
func TestStorage_WriteStructural_ReconcilesStaleOlderProviderEdges(t *testing.T) {
	ctx, client := startDgraph(t)
	storage := newRoundTripStorage(t, ctx, client)

	providerRef := core.ArtifactRef{ArtifactID: "github.com/acme/provider", Branch: "main"}
	providerProjectID := "project:" + providerRef.ArtifactID
	providerPackageID := providerRef.ArtifactID + "/pkg"
	providerEmptyPackageID := providerRef.ArtifactID + "/internal/empty"
	providerTypeID := providerPackageID + "/Thing"
	providerMethodID := providerPackageID + "/Thing.String"
	if err := storage.WriteStructural(ctx, structuralFixtureBatch(providerRef, 1, "provider-v1")); err != nil {
		t.Fatalf("WriteStructural(provider v1): %v", err)
	}

	consumerRef := core.ArtifactRef{ArtifactID: "github.com/acme/consumer", Branch: "main"}
	consumerProjectID := "project:" + consumerRef.ArtifactID
	consumerPackageID := consumerRef.ArtifactID + "/pkg"
	consumerBatch := core.StructuralBatch{
		Projects: []core.Project{{
			ID:           consumerProjectID,
			SourceID:     "github.com/acme/consumer",
			SourceKind:   core.SourceKindGitRepo,
			ArtifactRef:  consumerRef,
			ArtifactKind: core.ArtifactKindGoModule,
			Language:     core.LanguageGo,
			CodeUnitKind: core.CodeUnitKindProject,
			Version:      core.VersionInterval{Start: 2, End: 2},
		}},
		Packages: []core.Package{{
			ID:           consumerPackageID,
			ParentID:     consumerProjectID,
			SourceID:     "github.com/acme/consumer",
			SourceKind:   core.SourceKindGitRepo,
			ArtifactRef:  consumerRef,
			ArtifactKind: core.ArtifactKindGoModule,
			Language:     core.LanguageGo,
			CodeUnitKind: core.CodeUnitKindPackage,
			Version:      core.VersionInterval{Start: 2, End: 2},
			ModulePath:   consumerRef.ArtifactID,
		}},
		ContainsEdges: []core.ContainsEdge{{ParentID: consumerProjectID, ChildID: consumerPackageID}},
		PackageDependencies: []core.PackageDependencyEdge{{
			FromID:        consumerPackageID,
			ToID:          providerPackageID,
			ModuleVersion: "v0.2.0",
		}},
	}
	if err := storage.WriteStructural(ctx, consumerBatch); err != nil {
		t.Fatalf("WriteStructural(consumer v2): %v", err)
	}

	consumerV2ToProviderV1Before := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)) {
			count: count(code.depends_on_package @filter(eq(id, %q) AND eq(version_start, 1)))
		}
	}`, consumerRef.String(), consumerRef.Branch, consumerPackageID, providerPackageID))
	if consumerV2ToProviderV1Before != 1 {
		t.Fatalf("expected consumer v2 to bind to the only open provider row initially, got %d", consumerV2ToProviderV1Before)
	}

	if err := storage.CloseBlocks(ctx, providerRef, []string{providerTypeID, providerMethodID}, 1, 1, 0, 2); err != nil {
		t.Fatalf("CloseBlocks(provider v1): %v", err)
	}
	if err := storage.ClosePackages(ctx, providerRef, []string{providerPackageID, providerEmptyPackageID}, 1, 1, 0, 2); err != nil {
		t.Fatalf("ClosePackages(provider v1): %v", err)
	}
	if err := storage.CloseProjects(ctx, providerRef, []string{providerProjectID}, 1, 1, 0, 2); err != nil {
		t.Fatalf("CloseProjects(provider v1): %v", err)
	}
	if err := storage.WriteStructural(ctx, structuralFixtureBatch(providerRef, 2, "provider-v2")); err != nil {
		t.Fatalf("WriteStructural(provider v2): %v", err)
	}
	if err := storage.CloseBlocks(ctx, providerRef, []string{providerTypeID, providerMethodID}, 2, 2, 0, 3); err != nil {
		t.Fatalf("CloseBlocks(provider v2): %v", err)
	}
	if err := storage.ClosePackages(ctx, providerRef, []string{providerPackageID, providerEmptyPackageID}, 2, 2, 0, 3); err != nil {
		t.Fatalf("ClosePackages(provider v2): %v", err)
	}
	if err := storage.CloseProjects(ctx, providerRef, []string{providerProjectID}, 2, 2, 0, 3); err != nil {
		t.Fatalf("CloseProjects(provider v2): %v", err)
	}
	if err := storage.WriteStructural(ctx, structuralFixtureBatch(providerRef, 3, "provider-v3")); err != nil {
		t.Fatalf("WriteStructural(provider v3): %v", err)
	}

	consumerV2Total := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)) {
			count: count(code.depends_on_package @filter(eq(id, %q)))
		}
	}`, consumerRef.String(), consumerRef.Branch, consumerPackageID, providerPackageID))
	if consumerV2Total != 1 {
		t.Fatalf("expected consumer v2 to keep exactly one provider edge after reconciliation, got %d", consumerV2Total)
	}
	consumerV2ToProviderV1After := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)) {
			count: count(code.depends_on_package @filter(eq(id, %q) AND eq(version_start, 1)))
		}
	}`, consumerRef.String(), consumerRef.Branch, consumerPackageID, providerPackageID))
	if consumerV2ToProviderV1After != 0 {
		t.Fatalf("expected stale provider v1 edge to be removed, got %d", consumerV2ToProviderV1After)
	}
	consumerV2ToProviderV2 := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)) {
			count: count(code.depends_on_package @filter(eq(id, %q) AND eq(version_start, 2)))
		}
	}`, consumerRef.String(), consumerRef.Branch, consumerPackageID, providerPackageID))
	if consumerV2ToProviderV2 != 1 {
		t.Fatalf("expected consumer v2 to point to provider v2 after reconciliation, got %d", consumerV2ToProviderV2)
	}
	consumerV2ToProviderV3 := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)) {
			count: count(code.depends_on_package @filter(eq(id, %q) AND eq(version_start, 3)))
		}
	}`, consumerRef.String(), consumerRef.Branch, consumerPackageID, providerPackageID))
	if consumerV2ToProviderV3 != 0 {
		t.Fatalf("expected consumer v2 not to point to provider v3, got %d", consumerV2ToProviderV3)
	}
}

// TestStorage_WriteStructural_ReconcilesClosedHistoricalPackageDependencyEdges verifies later consumer snapshots repair stale provider edges on closed historical rows.
func TestStorage_WriteStructural_ReconcilesClosedHistoricalPackageDependencyEdges(t *testing.T) {
	ctx, client := startDgraph(t)
	storage := newRoundTripStorage(t, ctx, client)

	providerRef := core.ArtifactRef{ArtifactID: "github.com/acme/provider", Branch: "main"}
	providerPackageID := providerRef.ArtifactID + "/pkg"
	if err := storage.WriteStructural(ctx, structuralFixtureBatch(providerRef, 2, "provider-v2")); err != nil {
		t.Fatalf("WriteStructural(provider v2): %v", err)
	}

	consumerRef := core.ArtifactRef{ArtifactID: "github.com/acme/consumer", Branch: "main"}
	consumerPackageID := consumerRef.ArtifactID + "/pkg"
	consumerBlockID := consumerPackageID + "/UseProvider"
	consumerV2 := core.StructuralBatch{
		Packages: []core.Package{{
			ID:           consumerPackageID,
			SourceID:     "github.com/acme/consumer",
			SourceKind:   core.SourceKindGitRepo,
			ArtifactRef:  consumerRef,
			ArtifactKind: core.ArtifactKindGoModule,
			Language:     core.LanguageGo,
			CodeUnitKind: core.CodeUnitKindPackage,
			Version:      core.VersionInterval{Start: 2, End: maxInt64Value},
			ModulePath:   consumerRef.ArtifactID,
		}},
		Blocks: []core.Block{{
			ID:             consumerBlockID,
			ParentID:       consumerPackageID,
			SourceID:       "github.com/acme/consumer",
			SourceKind:     core.SourceKindGitRepo,
			ArtifactRef:    consumerRef,
			ArtifactKind:   core.ArtifactKindGoModule,
			Language:       core.LanguageGo,
			CodeUnitKind:   core.BlockKindFunc.CodeUnitKind(),
			Version:        core.VersionInterval{Start: 2, End: maxInt64Value},
			Kind:           core.BlockKindFunc,
			FilePath:       "pkg/use_provider.go",
			DepsThirdParty: []string{providerPackageID},
		}},
		ContainsEdges: []core.ContainsEdge{{ParentID: consumerPackageID, ChildID: consumerBlockID}},
		PackageDependencies: []core.PackageDependencyEdge{{
			FromID:        consumerPackageID,
			ToID:          providerPackageID,
			ModuleVersion: "v0.2.0",
		}},
	}
	if err := storage.WriteStructural(ctx, consumerV2); err != nil {
		t.Fatalf("WriteStructural(consumer v2): %v", err)
	}
	if err := storage.WriteStructural(ctx, structuralFixtureBatch(providerRef, 3, "provider-v3")); err != nil {
		t.Fatalf("WriteStructural(provider v3): %v", err)
	}
	if err := storage.CloseBlocks(ctx, consumerRef, []string{consumerBlockID}, 2, 2, 0, 3); err != nil {
		t.Fatalf("CloseBlocks(consumer v2): %v", err)
	}
	if err := storage.ClosePackages(ctx, consumerRef, []string{consumerPackageID}, 2, 2, 0, 3); err != nil {
		t.Fatalf("ClosePackages(consumer v2): %v", err)
	}

	consumerV3 := core.StructuralBatch{
		Packages: []core.Package{{
			ID:           consumerPackageID,
			SourceID:     "github.com/acme/consumer",
			SourceKind:   core.SourceKindGitRepo,
			ArtifactRef:  consumerRef,
			ArtifactKind: core.ArtifactKindGoModule,
			Language:     core.LanguageGo,
			CodeUnitKind: core.CodeUnitKindPackage,
			Version:      core.VersionInterval{Start: 3, End: maxInt64Value},
			ModulePath:   consumerRef.ArtifactID,
		}},
		Blocks: []core.Block{{
			ID:             consumerBlockID,
			ParentID:       consumerPackageID,
			SourceID:       "github.com/acme/consumer",
			SourceKind:     core.SourceKindGitRepo,
			ArtifactRef:    consumerRef,
			ArtifactKind:   core.ArtifactKindGoModule,
			Language:       core.LanguageGo,
			CodeUnitKind:   core.BlockKindFunc.CodeUnitKind(),
			Version:        core.VersionInterval{Start: 3, End: maxInt64Value},
			Kind:           core.BlockKindFunc,
			FilePath:       "pkg/use_provider.go",
			DepsThirdParty: []string{providerPackageID},
		}},
		ContainsEdges: []core.ContainsEdge{{ParentID: consumerPackageID, ChildID: consumerBlockID}},
		PackageDependencies: []core.PackageDependencyEdge{{
			FromID:        consumerPackageID,
			ToID:          providerPackageID,
			ModuleVersion: "v0.3.0",
		}},
	}
	if err := storage.WriteStructural(ctx, consumerV3); err != nil {
		t.Fatalf("WriteStructural(consumer v3): %v", err)
	}

	consumerV2Total := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)) {
			count: count(code.depends_on_package @filter(eq(id, %q)))
		}
	}`, consumerRef.String(), consumerRef.Branch, consumerPackageID, providerPackageID))
	if consumerV2Total != 1 {
		t.Fatalf("expected consumer v2 to keep exactly one provider edge after reconciliation, got %d", consumerV2Total)
	}
	consumerV2ToProviderV2 := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)) {
			count: count(code.depends_on_package @filter(eq(id, %q) AND eq(version_start, 2)))
		}
	}`, consumerRef.String(), consumerRef.Branch, consumerPackageID, providerPackageID))
	if consumerV2ToProviderV2 != 1 {
		t.Fatalf("expected consumer v2 to point to provider v2 only, got %d", consumerV2ToProviderV2)
	}
	consumerV2ToProviderV3 := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)) {
			count: count(code.depends_on_package @filter(eq(id, %q) AND eq(version_start, 3)))
		}
	}`, consumerRef.String(), consumerRef.Branch, consumerPackageID, providerPackageID))
	if consumerV2ToProviderV3 != 0 {
		t.Fatalf("expected consumer v2 not to retain provider v3 after reconciliation, got %d", consumerV2ToProviderV3)
	}
	consumerV3ToProviderV3 := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 3)) {
			count: count(code.depends_on_package @filter(eq(id, %q) AND eq(version_start, 3)))
		}
	}`, consumerRef.String(), consumerRef.Branch, consumerPackageID, providerPackageID))
	if consumerV3ToProviderV3 != 1 {
		t.Fatalf("expected consumer v3 to point to provider v3, got %d", consumerV3ToProviderV3)
	}
}

// TestStorage_ClosureAndDeletionFlows verifies close helpers, run cleanup, and previous-snapshot fallback behavior.
func TestStorage_ClosureAndDeletionFlows(t *testing.T) {
	ctx, client := startDgraph(t)
	storage := newRoundTripStorage(t, ctx, client)

	ref := core.ArtifactRef{ArtifactID: "github.com/acme/mod", Branch: "main"}
	versionStart := int64(1)
	if err := storage.WriteStructural(ctx, structuralFixtureBatch(ref, versionStart, "run-delete")); err != nil {
		t.Fatalf("WriteStructural: %v", err)
	}

	if ids, err := storage.PackageIDsForFilePaths(ctx, ref, []string{"pkg/thing.go"}); err != nil {
		t.Fatalf("PackageIDsForFilePaths: %v", err)
	} else if len(ids) != 1 || ids[0] != "github.com/acme/mod/pkg" {
		t.Fatalf("PackageIDsForFilePaths() = %#v", ids)
	}
	if ids, err := storage.EmptyPackageIDs(ctx, ref, []string{"github.com/acme/mod/internal/empty", "github.com/acme/mod/pkg"}); err != nil {
		t.Fatalf("EmptyPackageIDs: %v", err)
	} else if len(ids) != 1 || ids[0] != "github.com/acme/mod/internal/empty" {
		t.Fatalf("EmptyPackageIDs() = %#v", ids)
	}
	if ids, err := storage.ProjectIDsForPackageIDs(ctx, ref, []string{"github.com/acme/mod/pkg"}); err != nil {
		t.Fatalf("ProjectIDsForPackageIDs: %v", err)
	} else if len(ids) != 1 || ids[0] != "project:github.com/acme/mod" {
		t.Fatalf("ProjectIDsForPackageIDs() = %#v", ids)
	}

	if err := storage.ClearRunID(ctx, ref, "run-delete"); err != nil {
		t.Fatalf("ClearRunID: %v", err)
	}
	if count := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(run_id, "run-delete") AND (type(code.Project) OR type(code.Package) OR type(code.Block))) {
			count(uid)
		}
	}`, ref.String(), ref.Branch)); count != 0 {
		t.Fatalf("expected run_id to be cleared, found %d nodes", count)
	}

	if err := storage.CloseFilePathsDefinition(ctx, ref, []string{"pkg/thing.go"}, 4, 4, "c4", 0); err != nil {
		t.Fatalf("CloseFilePathsDefinition: %v", err)
	}
	if err := storage.CloseFilePaths(ctx, ref, []string{"pkg/thing.go"}, 4, 4, 0); err != nil {
		t.Fatalf("CloseFilePaths: %v", err)
	}
	if got := queryNodeField(t, client, ref, "github.com/acme/mod/pkg/Thing", "snapshot_end"); got != "4" {
		t.Fatalf("CloseFilePaths snapshot_end = %q, want 4", got)
	}
	if got := queryNodeField(t, client, ref, "github.com/acme/mod/pkg/Thing", "definition_commit_end"); got != "c4" {
		t.Fatalf("CloseFilePathsDefinition definition_commit_end = %q, want c4", got)
	}

	if err := storage.CloseBlocks(ctx, ref, []string{"github.com/acme/mod/pkg/Thing.String"}, 5, 5, 0, 10); err != nil {
		t.Fatalf("CloseBlocks: %v", err)
	}
	if err := storage.CloseBlocksDefinition(ctx, ref, []string{"github.com/acme/mod/pkg/Thing.String"}, 5, 5, "c5", 0, 10); err != nil {
		t.Fatalf("CloseBlocksDefinition: %v", err)
	}
	if err := storage.ClosePackages(ctx, ref, []string{"github.com/acme/mod/pkg", "github.com/acme/mod/internal/empty"}, 6, 6, 0, 10); err != nil {
		t.Fatalf("ClosePackages: %v", err)
	}
	if err := storage.ClosePackagesDefinition(ctx, ref, []string{"github.com/acme/mod/pkg"}, 6, 6, "c6", 0, 10); err != nil {
		t.Fatalf("ClosePackagesDefinition: %v", err)
	}
	if ids, err := storage.EmptyProjectIDs(ctx, ref, []string{"project:github.com/acme/mod"}); err != nil {
		t.Fatalf("EmptyProjectIDs: %v", err)
	} else if len(ids) != 1 || ids[0] != "project:github.com/acme/mod" {
		t.Fatalf("EmptyProjectIDs() = %#v", ids)
	}
	if err := storage.CloseProjects(ctx, ref, []string{"project:github.com/acme/mod"}, 7, 7, 0, 10); err != nil {
		t.Fatalf("CloseProjects: %v", err)
	}
	if err := storage.CloseProjectsDefinition(ctx, ref, []string{"project:github.com/acme/mod"}, 7, 7, "c7", 0, 10); err != nil {
		t.Fatalf("CloseProjectsDefinition: %v", err)
	}

	stagedRef := core.ArtifactRef{ArtifactID: "github.com/acme/mod", Branch: "stage"}
	if err := storage.WriteStructural(ctx, structuralFixtureBatch(stagedRef, 2, "run-gc")); err != nil {
		t.Fatalf("WriteStructural(stage): %v", err)
	}
	if err := storage.DeleteRun(ctx, stagedRef, "run-gc"); err != nil {
		t.Fatalf("DeleteRun: %v", err)
	}
	if count := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q)) { count(uid) }
	}`, stagedRef.String(), stagedRef.Branch)); count != 0 {
		t.Fatalf("expected staged run to be deleted, found %d nodes", count)
	}

	previous, err := storage.PreviousSnapshot(ctx, ref, 8)
	if err != nil {
		t.Fatalf("PreviousSnapshot(data): %v", err)
	}
	if previous != versionStart {
		t.Fatalf("PreviousSnapshot(data) = %d, want %d", previous, versionStart)
	}
}

// TestStorage_CopyBranchAndDeleteBranch verifies branch copy and delete preserve node identity semantics.
func TestStorage_CopyBranchAndDeleteBranch(t *testing.T) {
	ctx, client := startDgraph(t)
	storage := newRoundTripStorage(t, ctx, client)

	source := core.ArtifactRef{ArtifactID: "github.com/acme/mod", Branch: "main"}
	target := core.ArtifactRef{ArtifactID: "github.com/acme/mod", Branch: "feature"}
	now := time.Date(2026, 3, 17, 1, 0, 0, 0, time.UTC)

	if err := storage.WriteStructural(ctx, structuralFixtureBatch(source, 3, "")); err != nil {
		t.Fatalf("WriteStructural(source): %v", err)
	}
	sourceProjects, err := storage.LookupProjects(ctx, source, []string{"project:" + source.ArtifactID})
	if err != nil {
		t.Fatalf("LookupProjects(source): %v", err)
	}
	assertCommitMembership(t, sourceProjects["project:"+source.ArtifactID].CommitMembership, "c3")
	sourcePackages, err := storage.LookupPackages(ctx, source, []string{source.ArtifactID + "/pkg"})
	if err != nil {
		t.Fatalf("LookupPackages(source): %v", err)
	}
	assertCommitMembership(t, sourcePackages[source.ArtifactID+"/pkg"].CommitMembership, "c3")
	sourceBlocks, err := storage.LookupBlocks(ctx, source, []string{source.ArtifactID + "/pkg/Thing"})
	if err != nil {
		t.Fatalf("LookupBlocks(source): %v", err)
	}
	assertCommitMembership(t, sourceBlocks[source.ArtifactID+"/pkg/Thing"].CommitMembership, "c3")
	if err := storage.WriteEnrichment(ctx, []core.EnrichmentUpdate{{
		ArtifactRef:           source,
		ID:                    "github.com/acme/mod/pkg/Thing",
		NodeType:              core.EnrichmentNodeBlock,
		VersionStart:          3,
		Summary:               "summary",
		SummaryEmbedding:      []float32{1, 2},
		ContentEmbedding:      []float32{3, 4},
		DocstringEmbedding:    []float32{5, 6},
		SummaryContextIDs:     []string{"ctx"},
		DocstringAccuracy:     core.DocstringAccuracyAccurate,
		DocstringCompleteness: core.DocstringCompletenessComplete,
		ImportantComments:     []core.ImportantComment{{Type: core.ImportantCommentTodo, Text: "todo"}},
		ImportantCommentTypes: []string{string(core.ImportantCommentTodo)},
		Enriched:              true,
		EnrichedAt:            now,
		EnrichmentModel:       core.EnrichmentModel{Provider: "openai", Model: "gpt-5-mini"},
		EnrichmentRunID:       "enrich-copy",
	}}); err != nil {
		t.Fatalf("WriteEnrichment(source): %v", err)
	}
	if err := storage.UpsertArtifactMetadata(ctx, core.ArtifactMetadata{
		SourceID:            "github.com/acme/source",
		SourceKind:          core.SourceKindGitRepo,
		SourceURL:           "https://github.com/acme/mod.git",
		ArtifactRef:         source,
		ArtifactKind:        core.ArtifactKindGoModule,
		Language:            core.LanguageGo,
		ArtifactSubpath:     ".",
		CurrentSnapshot:     3,
		SnapshotLedger:      []core.SnapshotEntry{{VersionInt: 3, Commit: "c3", Timestamp: now.Unix()}},
		LastProcessedCommit: "c3",
		TargetCommit:        "c3",
		ProcessedAt:         now,
		EnrichmentStatus:    core.EnrichmentStatusComplete,
		EnrichmentStartedAt: now,
		EnrichmentEndedAt:   now.Add(time.Minute),
		EmbeddingModel:      "embed",
		EnrichmentModels:    `{"summary":"gpt-5-mini"}`,
		EnrichmentMode:      "full_enrichment",
		SummaryAvailable:    true,
		EmbeddingMode:       "summary_and_content",
	}); err != nil {
		t.Fatalf("UpsertArtifactMetadata(source): %v", err)
	}
	if err := storage.UpsertArtifactIndex(ctx, core.ArtifactIndex{
		SourceID:      "github.com/acme/source",
		SourceKind:    core.SourceKindGitRepo,
		SourceURL:     "https://github.com/acme/mod.git",
		ArtifactID:    source.ArtifactID,
		ArtifactKind:  core.ArtifactKindGoModule,
		Language:      core.LanguageGo,
		DefaultBranch: source.Branch,
		UpdatedAt:     now,
		Branches: []core.ArtifactIndexBranch{{
			ArtifactRef:         source,
			CurrentSnapshot:     3,
			LastProcessedCommit: "c3",
			TargetCommit:        "c3",
			UpdatedAt:           now,
		}},
	}); err != nil {
		t.Fatalf("UpsertArtifactIndex(source): %v", err)
	}

	if err := storage.CopyBranch(ctx, source, target); err != nil {
		t.Fatalf("CopyBranch: %v", err)
	}
	if count := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND (type(code.Project) OR type(code.Package) OR type(code.Block))) {
			count(uid)
		}
	}`, target.String(), target.Branch)); count != 5 {
		t.Fatalf("expected copied code nodes, found %d", count)
	}
	if got := queryNodeField(t, client, target, "github.com/acme/mod/pkg/Thing", "source_ref"); got != "github.com/acme/source@feature" {
		t.Fatalf("copied source_ref = %q, want github.com/acme/source@feature", got)
	}
	targetProjects, err := storage.LookupProjects(ctx, target, []string{"project:" + source.ArtifactID})
	if err != nil {
		t.Fatalf("LookupProjects(target): %v", err)
	}
	assertCommitMembership(t, targetProjects["project:"+source.ArtifactID].CommitMembership, "c3")
	targetPackages, err := storage.LookupPackages(ctx, target, []string{source.ArtifactID + "/pkg"})
	if err != nil {
		t.Fatalf("LookupPackages(target): %v", err)
	}
	assertCommitMembership(t, targetPackages[source.ArtifactID+"/pkg"].CommitMembership, "c3")
	targetBlocks, err := storage.LookupBlocks(ctx, target, []string{source.ArtifactID + "/pkg/Thing"})
	if err != nil {
		t.Fatalf("LookupBlocks(target): %v", err)
	}
	assertCommitMembership(t, targetBlocks[source.ArtifactID+"/pkg/Thing"].CommitMembership, "c3")
	targetSnapshots, err := storage.LookupEnrichmentSnapshots(ctx, target, []string{"github.com/acme/mod/pkg/Thing"}, 3, core.EnrichmentNodeBlock)
	if err != nil {
		t.Fatalf("LookupEnrichmentSnapshots(target): %v", err)
	}
	if targetSnapshots["github.com/acme/mod/pkg/Thing"].Summary != "summary" {
		t.Fatalf("expected copied enrichment snapshot, got %#v", targetSnapshots)
	}

	if err := storage.DeleteBranch(ctx, target); err != nil {
		t.Fatalf("DeleteBranch: %v", err)
	}
	if count := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q)) { count(uid) }
	}`, target.String(), target.Branch)); count != 0 {
		t.Fatalf("expected target branch to be deleted, found %d nodes", count)
	}
}

// TestStorage_TouchOpenStructuralMetadata_UpdatesWholeArtifactWhenIDsOmitted verifies whole-artifact metadata touches update every open row without creating new structural rows.
func TestStorage_TouchOpenStructuralMetadata_UpdatesWholeArtifactWhenIDsOmitted(t *testing.T) {
	ctx, client := startDgraph(t)
	storage := newRoundTripStorage(t, ctx, client)

	ref := core.ArtifactRef{ArtifactID: "github.com/acme/mod", Branch: "main"}
	projectID := "project:" + ref.ArtifactID
	packageID := ref.ArtifactID + "/pkg"
	blockID := ref.ArtifactID + "/pkg/Thing"
	if err := storage.WriteStructural(ctx, structuralFixtureBatch(ref, 3, "run-touch")); err != nil {
		t.Fatalf("WriteStructural: %v", err)
	}
	for _, id := range []string{projectID, packageID, blockID} {
		uid := queryNodeField(t, client, ref, id, "uid")
		if uid == "" {
			t.Fatalf("expected uid for %q before tail-symbol delete", id)
		}
		if err := client.DeleteNQuads(ctx, fmt.Sprintf("%s <tail_symbol> * .", uidSubject(uid))); err != nil {
			t.Fatalf("DeleteNQuads(%q): %v", id, err)
		}
		if got := queryNodeField(t, client, ref, id, "tail_symbol"); got != "" {
			t.Fatalf("tail_symbol for %q after delete = %q, want empty", id, got)
		}
	}
	projectCount, packageCount, blockCount, err := storage.TouchOpenStructuralMetadata(ctx, ref, "c4", nil, nil, nil)
	if err != nil {
		t.Fatalf("TouchOpenStructuralMetadata: %v", err)
	}
	if projectCount != 1 || packageCount != 2 || blockCount != 2 {
		t.Fatalf("touch counts = (%d,%d,%d), want (1,2,2)", projectCount, packageCount, blockCount)
	}

	projects, err := storage.LookupProjects(ctx, ref, []string{projectID})
	if err != nil {
		t.Fatalf("LookupProjects: %v", err)
	}
	assertCommitMembership(t, projects[projectID].CommitMembership, "c3", "c4")
	if projects[projectID].LatestCommit != "c4" {
		t.Fatalf("project latest commit = %q, want c4", projects[projectID].LatestCommit)
	}
	if got := queryNodeField(t, client, ref, projectID, "tail_symbol"); got != "mod" {
		t.Fatalf("project tail symbol = %q, want mod", got)
	}
	packages, err := storage.LookupPackages(ctx, ref, []string{packageID, ref.ArtifactID + "/internal/empty"})
	if err != nil {
		t.Fatalf("LookupPackages: %v", err)
	}
	assertCommitMembership(t, packages[packageID].CommitMembership, "c3", "c4")
	if packages[packageID].LatestCommit != "c4" {
		t.Fatalf("package latest commit = %q, want c4", packages[packageID].LatestCommit)
	}
	if got := queryNodeField(t, client, ref, packageID, "tail_symbol"); got != "pkg" {
		t.Fatalf("package tail symbol = %q, want pkg", got)
	}
	assertCommitMembership(t, packages[ref.ArtifactID+"/internal/empty"].CommitMembership, "c3", "c4")
	if packages[ref.ArtifactID+"/internal/empty"].LatestCommit != "c4" {
		t.Fatalf("empty package latest commit = %q, want c4", packages[ref.ArtifactID+"/internal/empty"].LatestCommit)
	}
	blocks, err := storage.LookupBlocks(ctx, ref, []string{blockID})
	if err != nil {
		t.Fatalf("LookupBlocks: %v", err)
	}
	assertCommitMembership(t, blocks[blockID].CommitMembership, "c3", "c4")
	if blocks[blockID].LatestCommit != "c4" {
		t.Fatalf("block latest commit = %q, want c4", blocks[blockID].LatestCommit)
	}
	if got := queryNodeField(t, client, ref, blockID, "tail_symbol"); got != "Thing" {
		t.Fatalf("block tail symbol = %q, want Thing", got)
	}
	blocks, err = storage.LookupBlocks(ctx, ref, []string{ref.ArtifactID + "/pkg/Thing.String"})
	if err != nil {
		t.Fatalf("LookupBlocks(method): %v", err)
	}
	assertCommitMembership(t, blocks[ref.ArtifactID+"/pkg/Thing.String"].CommitMembership, "c3", "c4")
	if blocks[ref.ArtifactID+"/pkg/Thing.String"].LatestCommit != "c4" {
		t.Fatalf("method latest commit = %q, want c4", blocks[ref.ArtifactID+"/pkg/Thing.String"].LatestCommit)
	}
}

// newRoundTripStorage constructs a schema-installed storage adapter for round-trip integration tests.
func newRoundTripStorage(t *testing.T, ctx context.Context, client *Client) *Storage {
	t.Helper()

	storage, err := NewStorage("localhost:9080", loadSchema(t))
	if err != nil {
		t.Fatalf("NewStorage: %v", err)
	}
	storage.client = client
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("InstallSchema: %v", err)
	}
	return storage
}

// structuralFixtureBatch returns a broad structural batch that exercises most write paths.
func structuralFixtureBatch(ref core.ArtifactRef, versionStart int64, runID string) core.StructuralBatch {
	projectID := "project:" + ref.ArtifactID
	packageID := ref.ArtifactID + "/pkg"
	emptyPackageID := ref.ArtifactID + "/internal/empty"
	typeID := packageID + "/Thing"
	methodID := packageID + "/Thing.String"

	return core.StructuralBatch{
		Projects: []core.Project{{
			ID:                     projectID,
			SourceID:               "github.com/acme/source",
			SourceKind:             core.SourceKindGitRepo,
			ArtifactRef:            ref,
			ArtifactKind:           core.ArtifactKindGoModule,
			Language:               core.LanguageGo,
			CodeUnitKind:           core.CodeUnitKindProject,
			Version:                core.VersionInterval{Start: versionStart, End: maxInt64Value},
			IntroducedVersion:      1,
			IntroducedCommit:       "c1",
			DefinitionVersionStart: versionStart,
			DefinitionVersionEnd:   maxInt64Value,
			DefinitionCommitStart:  fmt.Sprintf("c%d", versionStart),
			DefinitionCommitEnd:    fmt.Sprintf("c%d", versionStart),
			LatestCommit:           fmt.Sprintf("c%d", versionStart),
			RunID:                  runID,
			GoVersion:              "1.26.1",
			SummaryContextIDs:      []string{emptyPackageID, packageID},
			SummaryChildContextIDs: []string{packageID},
			SummaryDepPackageIDs:   []string{emptyPackageID},
			Docstring:              "Project docs.",
		}},
		Packages: []core.Package{
			{
				ID:                     packageID,
				ParentID:               projectID,
				SourceID:               "github.com/acme/source",
				SourceKind:             core.SourceKindGitRepo,
				ArtifactRef:            ref,
				ArtifactKind:           core.ArtifactKindGoModule,
				Language:               core.LanguageGo,
				CodeUnitKind:           core.CodeUnitKindPackage,
				Version:                core.VersionInterval{Start: versionStart, End: maxInt64Value},
				IntroducedVersion:      1,
				IntroducedCommit:       "c1",
				DefinitionVersionStart: versionStart,
				DefinitionVersionEnd:   maxInt64Value,
				DefinitionCommitStart:  fmt.Sprintf("c%d", versionStart),
				DefinitionCommitEnd:    fmt.Sprintf("c%d", versionStart),
				LatestCommit:           fmt.Sprintf("c%d", versionStart),
				RunID:                  runID,
				Build:                  core.BuildLabels{Goos: []string{"darwin"}, Goarch: []string{"arm64"}, Tags: []string{"integration"}},
				GoVersion:              "1.26.1",
				ModulePath:             ref.ArtifactID,
				SummaryContextIDs:      []string{emptyPackageID, methodID, typeID},
				SummaryChildContextIDs: []string{methodID, typeID},
				SummaryDepPackageIDs:   []string{emptyPackageID},
				Docstring:              "Package docs.",
			},
			{
				ID:                     emptyPackageID,
				ParentID:               projectID,
				SourceID:               "github.com/acme/source",
				SourceKind:             core.SourceKindGitRepo,
				ArtifactRef:            ref,
				ArtifactKind:           core.ArtifactKindGoModule,
				Language:               core.LanguageGo,
				CodeUnitKind:           core.CodeUnitKindPackage,
				Version:                core.VersionInterval{Start: versionStart, End: maxInt64Value},
				IntroducedVersion:      1,
				IntroducedCommit:       "c1",
				DefinitionVersionStart: versionStart,
				DefinitionVersionEnd:   maxInt64Value,
				DefinitionCommitStart:  fmt.Sprintf("c%d", versionStart),
				DefinitionCommitEnd:    fmt.Sprintf("c%d", versionStart),
				LatestCommit:           fmt.Sprintf("c%d", versionStart),
				RunID:                  runID,
				Internal:               true,
				GoVersion:              "1.26.1",
				ModulePath:             ref.ArtifactID,
				Docstring:              "Empty package docs.",
			},
		},
		Blocks: []core.Block{
			{
				ID:                            typeID,
				ParentID:                      packageID,
				SourceID:                      "github.com/acme/source",
				SourceKind:                    core.SourceKindGitRepo,
				ArtifactRef:                   ref,
				ArtifactKind:                  core.ArtifactKindGoModule,
				Language:                      core.LanguageGo,
				CodeUnitKind:                  core.CodeUnitKindStruct,
				Version:                       core.VersionInterval{Start: versionStart, End: maxInt64Value},
				IntroducedVersion:             1,
				IntroducedCommit:              "c1",
				DefinitionVersionStart:        versionStart,
				DefinitionVersionEnd:          maxInt64Value,
				DefinitionCommitStart:         fmt.Sprintf("c%d", versionStart),
				DefinitionCommitEnd:           fmt.Sprintf("c%d", versionStart),
				LatestCommit:                  fmt.Sprintf("c%d", versionStart),
				RunID:                         runID,
				GoVersion:                     "1.26.1",
				Kind:                          core.BlockKindStruct,
				Visibility:                    core.VisibilityPublic,
				FilePath:                      "pkg/thing.go",
				SummaryContextIDs:             []string{methodID},
				SummaryDepProjectIDs:          []string{methodID},
				SummaryDepStdlibIDs:           []string{"fmt"},
				SummaryDepThirdPartyIDs:       []string{"github.com/acme/lib"},
				SCCID:                         "scc-1",
				SCCSize:                       2,
				Level:                         1,
				DepsProject:                   []string{methodID},
				DepsThirdParty:                []string{"github.com/acme/lib"},
				DepsStdlib:                    []string{"fmt"},
				DepsThirdPartyVersions:        map[string]string{"github.com/acme/lib": "v1.2.3"},
				DepsStdlibVersions:            map[string]string{"fmt": "go1.26.1"},
				DependencyRelationsProject:    map[string][]core.DependencyRelation{methodID: {core.RelationUsesType}},
				DependencyRelationsThirdParty: map[string][]core.DependencyRelation{"github.com/acme/lib": {core.RelationCalls}},
				DependencyRelationsStdlib:     map[string][]core.DependencyRelation{"fmt": {core.RelationCalls}},
				Build:                         core.BuildLabels{Goos: []string{"darwin"}, Goarch: []string{"arm64"}, Tags: []string{"integration"}},
				Content:                       "type Thing struct{}",
				Docstring:                     "Thing docs.",
				ExternalDocs:                  map[string]string{"github.com/acme/lib": "Lib docs."},
			},
			{
				ID:                            methodID,
				ParentID:                      packageID,
				SourceID:                      "github.com/acme/source",
				SourceKind:                    core.SourceKindGitRepo,
				ArtifactRef:                   ref,
				ArtifactKind:                  core.ArtifactKindGoModule,
				Language:                      core.LanguageGo,
				CodeUnitKind:                  core.CodeUnitKindMethod,
				Version:                       core.VersionInterval{Start: versionStart, End: maxInt64Value},
				IntroducedVersion:             1,
				IntroducedCommit:              "c1",
				DefinitionVersionStart:        versionStart,
				DefinitionVersionEnd:          maxInt64Value,
				DefinitionCommitStart:         fmt.Sprintf("c%d", versionStart),
				DefinitionCommitEnd:           fmt.Sprintf("c%d", versionStart),
				LatestCommit:                  fmt.Sprintf("c%d", versionStart),
				RunID:                         runID,
				GoVersion:                     "1.26.1",
				Kind:                          core.BlockKindMethod,
				Visibility:                    core.VisibilityPublic,
				FilePath:                      "pkg/thing.go",
				ReceiverTypeID:                typeID,
				SummaryContextIDs:             []string{typeID},
				SummaryDepProjectIDs:          []string{typeID},
				SummaryDepStdlibIDs:           []string{"fmt"},
				SummaryDepThirdPartyIDs:       []string{"github.com/acme/lib"},
				SCCID:                         "scc-1",
				SCCSize:                       2,
				Level:                         2,
				DepsProject:                   []string{typeID},
				DepsThirdParty:                []string{"github.com/acme/lib"},
				DepsStdlib:                    []string{"fmt"},
				DepsThirdPartyVersions:        map[string]string{"github.com/acme/lib": "v1.2.3"},
				DepsStdlibVersions:            map[string]string{"fmt": "go1.26.1"},
				DependencyRelationsProject:    map[string][]core.DependencyRelation{typeID: {core.RelationUsesType}},
				DependencyRelationsThirdParty: map[string][]core.DependencyRelation{"github.com/acme/lib": {core.RelationCalls}},
				DependencyRelationsStdlib:     map[string][]core.DependencyRelation{"fmt": {core.RelationCalls}},
				Build:                         core.BuildLabels{Goos: []string{"darwin"}, Goarch: []string{"arm64"}, Tags: []string{"integration"}},
				Content:                       "func (Thing) String() string { return fmt.Sprint(\"thing\") }",
				Docstring:                     "String docs.",
				ExternalDocs:                  map[string]string{"fmt": "Fmt docs."},
			},
		},
		ContainsEdges: []core.ContainsEdge{
			{ParentID: projectID, ChildID: packageID},
			{ParentID: projectID, ChildID: emptyPackageID},
			{ParentID: packageID, ChildID: typeID},
			{ParentID: packageID, ChildID: methodID},
		},
		BlockDependencies: []core.DependencyEdge{
			{FromID: methodID, ToID: typeID, Async: true, Deferred: true, Line: 9, Column: 3},
		},
		DefinesValueEdges: []core.DefinesValueEdge{
			{FromID: methodID, ToID: typeID},
		},
		PackageDependencies: []core.PackageDependencyEdge{
			{FromID: packageID, ToID: emptyPackageID, ModuleVersion: "v1.2.3"},
		},
	}
}

// queryCount executes a count query and returns the first count(uid) result.
func queryCount(t *testing.T, client *Client, query string) int {
	t.Helper()

	raw, err := client.Query(context.Background(), query)
	if err != nil {
		t.Fatalf("queryCount query: %v", err)
	}
	var result struct {
		Q []struct {
			Count int `json:"count"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("queryCount decode: %v", err)
	}
	if len(result.Q) == 0 {
		return 0
	}
	return result.Q[0].Count
}

// queryNodeField returns one scalar field for a node identified by artifact_ref and id.
func queryNodeField(t *testing.T, client *Client, ref core.ArtifactRef, id string, field string) string {
	t.Helper()

	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q), orderdesc: version_start, first: 1) @filter(eq(branch, %q) AND eq(id, %q)) {
			%s
		}
	}`, ref.String(), ref.Branch, id, field)
	raw, err := client.Query(context.Background(), query)
	if err != nil {
		t.Fatalf("queryNodeField query: %v", err)
	}
	var result struct {
		Q []map[string]any `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("queryNodeField decode: %v", err)
	}
	if len(result.Q) == 0 {
		return ""
	}
	value := result.Q[0][field]
	switch typed := value.(type) {
	case string:
		return typed
	case float64:
		return fmt.Sprintf("%.0f", typed)
	default:
		return ""
	}
}

// assertCommitMembership verifies a commit membership slice matches the expected commits regardless of order.
func assertCommitMembership(t *testing.T, got []string, want ...string) {
	t.Helper()

	got = append([]string(nil), got...)
	want = append([]string(nil), want...)
	sort.Strings(got)
	sort.Strings(want)
	if len(got) != len(want) {
		t.Fatalf("commit membership = %#v, want %#v", got, want)
	}
	for i := range got {
		if got[i] != want[i] {
			t.Fatalf("commit membership = %#v, want %#v", got, want)
		}
	}
}
