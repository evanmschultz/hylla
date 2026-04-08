// Package dgraph exercises the Dgraph storage adapter with integration-heavy tests.
package dgraph

import (
	"context"
	"encoding/json"
	"net/url"
	"reflect"
	"sort"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// testArtifactRefs returns the main, feature, and temporary artifact refs used in round-trip coverage tests.
func testArtifactRefs() (core.ArtifactRef, core.ArtifactRef, core.ArtifactRef) {
	main := core.ArtifactRef{ArtifactID: "github.com/example/project/mod", Branch: "main"}
	feature := core.ArtifactRef{ArtifactID: main.ArtifactID, Branch: "feature/demo"}
	temp := core.ArtifactRef{ArtifactID: main.ArtifactID, Branch: "temp/run"}
	return main, feature, temp
}

// testStorage builds a Storage adapter around the integration-test Dgraph client.
func testStorage(t *testing.T) (context.Context, *Storage) {
	t.Helper()

	ctx, client := startDgraph(t)
	storage := &Storage{
		addr:   "unused",
		schema: loadSchema(t),
		client: client,
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("InstallSchema: %v", err)
	}
	return ctx, storage
}

// testMetadata constructs activation metadata for the provided artifact ref and snapshot.
func testMetadata(ref core.ArtifactRef, snapshot int64, commit string, when time.Time) core.ArtifactMetadata {
	return core.ArtifactMetadata{
		SourceID:             "github.com/example/project",
		SourceKind:           core.SourceKindGitRepo,
		SourceURL:            "https://github.com/example/project.git",
		ArtifactRef:          ref,
		ArtifactKind:         core.ArtifactKindGoModule,
		Language:             core.LanguageGo,
		ArtifactSubpath:      "mod",
		CurrentSnapshot:      snapshot,
		SnapshotLedger:       []core.SnapshotEntry{{VersionInt: 8, Commit: "c8", Timestamp: when.Add(-time.Hour).Unix()}, {VersionInt: snapshot, Commit: commit, Timestamp: when.Unix()}},
		IngestSnapshot:       snapshot,
		IngestSnapshotLedger: []core.SnapshotEntry{{VersionInt: 8, Commit: "c8", Timestamp: when.Add(-time.Hour).Unix()}, {VersionInt: snapshot, Commit: commit, Timestamp: when.Unix()}},
		SnapshotDescriptors: []core.SnapshotDescriptorEntry{
			{VersionInt: 8, Commit: "c8", LatestTag: "mod/v1.2.2", LatestRelease: "mod/v1.2.2", ModuleVersion: "mod/v1.2.2", GitDescribe: "mod/v1.2.2-0-gc8", Timestamp: when.Add(-time.Hour).Unix()},
			{VersionInt: snapshot, Commit: commit, LatestTag: "mod/v1.2.3", LatestRelease: "mod/v1.2.3", ModuleVersion: "mod/v1.2.3", GitDescribe: "mod/v1.2.3-0-g" + commit, Timestamp: when.Unix()},
		},
		LastProcessedCommit:  commit,
		TargetCommit:         commit,
		LastProcessedTag:     "mod/v1.2.3",
		LastStructuralCommit: commit,
		LastEmbeddingCommit:  commit,
		LastEnrichmentCommit: commit,
		LatestTag:            "mod/v1.2.3",
		LatestRelease:        "mod/v1.2.3",
		ModuleVersion:        "mod/v1.2.3",
		GitDescribe:          "mod/v1.2.3-0-g" + commit,
		ReadmeMarkdown:       "# Example\n\nPrimary readme.",
		TopLevelMarkdownDocs: `{"ARCHITECTURE.md":"Architecture notes."}`,
		ProcessedAt:          when,
		IngestVersion:        "test-ingest",
		SchemaRev:            "schema-v1",
		EnrichmentModels:     `{"summary":"gpt-test"}`,
		EmbeddingModel:       "text-embedding-3-large",
		EnrichmentMode:       "full_enrichment",
		SummaryAvailable:     true,
		EmbeddingMode:        "chunk_average",
		EnrichmentStatus:     core.EnrichmentStatusComplete,
		EnrichmentStartedAt:  when.Add(-5 * time.Minute),
		EnrichmentEndedAt:    when,
	}
}

// testIndex constructs a branch index for the provided artifact.
func testIndex(ref core.ArtifactRef, when time.Time) core.ArtifactIndex {
	return core.ArtifactIndex{
		SourceID:        "github.com/example/project",
		SourceKind:      core.SourceKindGitRepo,
		SourceURL:       "https://github.com/example/project.git",
		ArtifactID:      ref.ArtifactID,
		ArtifactKind:    core.ArtifactKindGoModule,
		Language:        core.LanguageGo,
		ArtifactSubpath: "mod",
		DefaultBranch:   ref.Branch,
		UpdatedAt:       when,
		Branches: []core.ArtifactIndexBranch{
			{ArtifactRef: ref, CurrentSnapshot: 10, LastProcessedCommit: "c10", TargetCommit: "c10", UpdatedAt: when},
		},
	}
}

// TestStorage_UpsertLLMCallRecords_PersistsAcrossDeleteBranch verifies dedicated call history survives branch deletion.
func TestStorage_UpsertLLMCallRecords_PersistsAcrossDeleteBranch(t *testing.T) {
	ctx, storage := testStorage(t)
	_, featureRef, _ := testArtifactRefs()
	recordedAt := time.Date(2026, 3, 31, 21, 0, 0, 0, time.UTC)
	record := core.LLMCallRecord{
		CallKey:        "run-1:embedding:1",
		ArtifactRef:    featureRef,
		RunID:          "run-1",
		Operation:      core.LLMOperationEmbedding,
		ProviderType:   "openai",
		ProviderRef:    "openai/default",
		ModelRequested: "text-embedding-3-small",
		ModelReported:  "text-embedding-3-small",
		RequestID:      "req-1",
		OperationTelemetry: core.LLMResponseTelemetry{
			Operation:      "embedding",
			PricingMode:    "per_million_tokens",
			PricingVersion: "schema:1@test",
			CostSource:     core.CostSourceComputed,
			Usage: core.UsageTotals{
				InputTokens:         120,
				TotalTokens:         120,
				EstimatedInputCount: 5,
			},
			Costs: core.CostTotals{
				EstimatedUSD: 0.0012,
			},
		},
		TargetNodeType: core.EnrichmentNodeBlock,
		TargetIDs:      []string{"block/a", "block/b"},
		RecordedAt:     recordedAt,
	}
	if err := storage.UpsertLLMCallRecords(ctx, []core.LLMCallRecord{record}); err != nil {
		t.Fatalf("UpsertLLMCallRecords: %v", err)
	}
	record.TargetIDs = []string{"block/z"}
	record.OperationTelemetry.Costs.EstimatedUSD = 0.0099
	if err := storage.UpsertLLMCallRecords(ctx, []core.LLMCallRecord{record}); err != nil {
		t.Fatalf("UpsertLLMCallRecords(update): %v", err)
	}
	raw, err := storage.Query(ctx, `{
		calls(func: eq(artifact_ref, "github.com/example/project/mod@feature/demo")) @filter(type(llm.Call) AND eq(call_key, "run-1:embedding:1")) {
			call_key
			target_ids
			estimated_cost_usd
		}
	}`, nil)
	if err != nil {
		t.Fatalf("Query llm calls: %v", err)
	}
	var before struct {
		Calls []struct {
			CallKey          string   `json:"call_key"`
			TargetIDs        []string `json:"target_ids"`
			EstimatedCostUSD float64  `json:"estimated_cost_usd"`
		} `json:"calls"`
	}
	if err := json.Unmarshal(raw, &before); err != nil {
		t.Fatalf("decode llm calls before delete: %v", err)
	}
	if len(before.Calls) != 1 {
		t.Fatalf("expected one llm call row, got %d", len(before.Calls))
	}
	if !reflect.DeepEqual(before.Calls[0].TargetIDs, []string{"block/z"}) {
		t.Fatalf("target_ids = %v, want [block/z]", before.Calls[0].TargetIDs)
	}
	if before.Calls[0].EstimatedCostUSD != 0.0099 {
		t.Fatalf("estimated_cost_usd = %v, want 0.0099", before.Calls[0].EstimatedCostUSD)
	}
	if err := storage.DeleteBranch(ctx, featureRef); err != nil {
		t.Fatalf("DeleteBranch: %v", err)
	}
	raw, err = storage.Query(ctx, `{
		calls(func: eq(artifact_ref, "github.com/example/project/mod@feature/demo")) @filter(type(llm.Call) AND eq(call_key, "run-1:embedding:1")) {
			call_key
		}
	}`, nil)
	if err != nil {
		t.Fatalf("Query llm calls after delete: %v", err)
	}
	var after struct {
		Calls []struct {
			CallKey string `json:"call_key"`
		} `json:"calls"`
	}
	if err := json.Unmarshal(raw, &after); err != nil {
		t.Fatalf("decode llm calls after delete: %v", err)
	}
	if len(after.Calls) != 1 || after.Calls[0].CallKey != "run-1:embedding:1" {
		t.Fatalf("expected llm call history to survive DeleteBranch, got %+v", after.Calls)
	}
}

// oldStructuralBatch builds the first structural snapshot for the artifact lifecycle test.
func oldStructuralBatch(ref core.ArtifactRef) core.StructuralBatch {
	return core.StructuralBatch{
		Projects: []core.Project{
			{
				ID:                     "proj",
				SourceID:               "github.com/example/project",
				SourceKind:             core.SourceKindGitRepo,
				ArtifactRef:            ref,
				ArtifactKind:           core.ArtifactKindGoModule,
				Language:               core.LanguageGo,
				CodeUnitKind:           core.CodeUnitKindProject,
				Version:                core.VersionInterval{Start: 8, End: maxInt64Value},
				IntroducedVersion:      8,
				IntroducedCommit:       "c8",
				DefinitionVersionStart: 8,
				DefinitionVersionEnd:   maxInt64Value,
				DefinitionCommitStart:  "c8",
				DefinitionCommitEnd:    "",
				LatestCommit:           "c8",
				RunID:                  "run-8",
				GoVersion:              "go1.26.0",
				SummaryContextIDs:      []string{"pkg/main"},
				SummaryChildContextIDs: []string{"pkg/main"},
				Docstring:              "project doc",
			},
		},
		Packages: []core.Package{
			{
				ID:                     "pkg/main",
				ParentID:               "proj",
				SourceID:               "github.com/example/project",
				SourceKind:             core.SourceKindGitRepo,
				ArtifactRef:            ref,
				ArtifactKind:           core.ArtifactKindGoModule,
				Language:               core.LanguageGo,
				CodeUnitKind:           core.CodeUnitKindPackage,
				Version:                core.VersionInterval{Start: 8, End: maxInt64Value},
				IntroducedVersion:      8,
				IntroducedCommit:       "c8",
				DefinitionVersionStart: 8,
				DefinitionVersionEnd:   maxInt64Value,
				DefinitionCommitStart:  "c8",
				LatestCommit:           "c8",
				RunID:                  "run-8",
				SummaryContextIDs:      []string{"block/funcF", "pkg/empty"},
				SummaryChildContextIDs: []string{"block/funcF"},
				SummaryDepPackageIDs:   []string{"pkg/empty"},
				DepsPackage:            []string{"pkg/empty"},
				DepsPackageVersions:    map[string]string{"pkg/empty": "v1.2.3"},
				Docstring:              "package main doc",
			},
			{
				ID:                     "pkg/empty",
				ParentID:               "proj",
				SourceID:               "github.com/example/project",
				SourceKind:             core.SourceKindGitRepo,
				ArtifactRef:            ref,
				ArtifactKind:           core.ArtifactKindGoModule,
				Language:               core.LanguageGo,
				CodeUnitKind:           core.CodeUnitKindPackage,
				Version:                core.VersionInterval{Start: 8, End: maxInt64Value},
				IntroducedVersion:      8,
				IntroducedCommit:       "c8",
				DefinitionVersionStart: 8,
				DefinitionVersionEnd:   maxInt64Value,
				DefinitionCommitStart:  "c8",
				LatestCommit:           "c8",
				RunID:                  "run-8",
				Docstring:              "empty package doc",
			},
		},
		Blocks: []core.Block{
			{
				ID:                      "block/typeT",
				ParentID:                "pkg/main",
				SourceID:                "github.com/example/project",
				SourceKind:              core.SourceKindGitRepo,
				ArtifactRef:             ref,
				ArtifactKind:            core.ArtifactKindGoModule,
				Language:                core.LanguageGo,
				CodeUnitKind:            core.CodeUnitKindStruct,
				Kind:                    core.BlockKindStruct,
				Visibility:              core.VisibilityPublic,
				Version:                 core.VersionInterval{Start: 8, End: maxInt64Value},
				IntroducedVersion:       8,
				IntroducedCommit:        "c8",
				DefinitionVersionStart:  8,
				DefinitionVersionEnd:    maxInt64Value,
				DefinitionCommitStart:   "c8",
				LatestCommit:            "c8",
				RunID:                   "run-8",
				FilePath:                "type_t.go",
				SummaryContextIDs:       []string{"block/funcF"},
				SummaryDepProjectIDs:    []string{"block/funcF"},
				SummaryDepStdlibIDs:     []string{"fmt"},
				SummaryDepThirdPartyIDs: []string{"github.com/third/dependency"},
				Content:                 "type T struct{}",
				Docstring:               "T docs",
				ExternalDocs:            map[string]string{"fmt": "fmt docs"},
			},
			{
				ID:                     "block/valueV",
				ParentID:               "pkg/main",
				SourceID:               "github.com/example/project",
				SourceKind:             core.SourceKindGitRepo,
				ArtifactRef:            ref,
				ArtifactKind:           core.ArtifactKindGoModule,
				Language:               core.LanguageGo,
				CodeUnitKind:           core.CodeUnitKindVariable,
				Kind:                   core.BlockKindVar,
				Visibility:             core.VisibilityPrivate,
				Version:                core.VersionInterval{Start: 8, End: maxInt64Value},
				IntroducedVersion:      8,
				IntroducedCommit:       "c8",
				DefinitionVersionStart: 8,
				DefinitionVersionEnd:   maxInt64Value,
				DefinitionCommitStart:  "c8",
				LatestCommit:           "c8",
				RunID:                  "run-8",
				FilePath:               "values.go",
				SummaryContextIDs:      []string{"block/typeT"},
				SummaryDepProjectIDs:   []string{"block/typeT"},
				Content:                "var V T",
				Docstring:              "V docs",
			},
			{
				ID:                      "block/funcF",
				ParentID:                "pkg/main",
				SourceID:                "github.com/example/project",
				SourceKind:              core.SourceKindGitRepo,
				ArtifactRef:             ref,
				ArtifactKind:            core.ArtifactKindGoModule,
				Language:                core.LanguageGo,
				CodeUnitKind:            core.CodeUnitKindFunction,
				Kind:                    core.BlockKindFunc,
				Visibility:              core.VisibilityPublic,
				Version:                 core.VersionInterval{Start: 8, End: maxInt64Value},
				IntroducedVersion:       8,
				IntroducedCommit:        "c8",
				DefinitionVersionStart:  8,
				DefinitionVersionEnd:    maxInt64Value,
				DefinitionCommitStart:   "c8",
				LatestCommit:            "c8",
				RunID:                   "run-8",
				FilePath:                "values.go",
				SummaryContextIDs:       []string{"block/valueV"},
				SummaryDepProjectIDs:    []string{"block/valueV"},
				SummaryDepStdlibIDs:     []string{"fmt"},
				SummaryDepThirdPartyIDs: []string{"github.com/third/dependency"},
				Content:                 "func F() { _ = V }",
				Docstring:               "F docs",
				DepsProject:             []string{"block/valueV"},
				DepsThirdParty:          []string{"github.com/third/dependency"},
				DepsStdlib:              []string{"fmt"},
				DepsThirdPartyVersions:  map[string]string{"github.com/third/dependency": "v1.2.3"},
				DepsStdlibVersions:      map[string]string{"fmt": "go1.26.0"},
				DependencyRelationsProject: map[string][]core.DependencyRelation{
					"block/valueV": {core.RelationReads},
				},
				DependencyRelationsThirdParty: map[string][]core.DependencyRelation{
					"github.com/third/dependency": {core.RelationCalls},
				},
				DependencyRelationsStdlib: map[string][]core.DependencyRelation{
					"fmt": {core.RelationCalls},
				},
				ExternalDocs: map[string]string{"github.com/third/dependency": "third-party docs"},
			},
		},
		ContainsEdges: []core.ContainsEdge{
			{ParentID: "proj", ChildID: "pkg/main"},
			{ParentID: "proj", ChildID: "pkg/empty"},
			{ParentID: "pkg/main", ChildID: "block/typeT"},
			{ParentID: "pkg/main", ChildID: "block/valueV"},
			{ParentID: "pkg/main", ChildID: "block/funcF"},
		},
		BlockDependencies:   []core.DependencyEdge{{FromID: "block/funcF", ToID: "block/valueV", Line: 12, Column: 3}},
		DefinesValueEdges:   []core.DefinesValueEdge{{FromID: "block/valueV", ToID: "block/typeT"}},
		PackageDependencies: []core.PackageDependencyEdge{{FromID: "pkg/main", ToID: "pkg/empty", ModuleVersion: "v1.2.3"}},
	}
}

// newStructuralBatch builds the second structural snapshot for the artifact lifecycle test.
func newStructuralBatch(ref core.ArtifactRef) core.StructuralBatch {
	batch := oldStructuralBatch(ref)
	batch.Projects[0].Version = core.VersionInterval{Start: 10, End: maxInt64Value}
	batch.Projects[0].DefinitionVersionStart = 10
	batch.Projects[0].LatestCommit = "c10"
	batch.Projects[0].RunID = "run-10"
	batch.Packages[0].Version = core.VersionInterval{Start: 10, End: maxInt64Value}
	batch.Packages[0].DefinitionVersionStart = 10
	batch.Packages[0].LatestCommit = "c10"
	batch.Packages[0].RunID = "run-10"
	batch.Packages[1].Version = core.VersionInterval{Start: 10, End: maxInt64Value}
	batch.Packages[1].DefinitionVersionStart = 10
	batch.Packages[1].LatestCommit = "c10"
	batch.Packages[1].RunID = "run-10"
	for i := range batch.Blocks {
		batch.Blocks[i].Version = core.VersionInterval{Start: 10, End: maxInt64Value}
		batch.Blocks[i].DefinitionVersionStart = 10
		batch.Blocks[i].LatestCommit = "c10"
		batch.Blocks[i].RunID = "run-10"
	}
	batch.Blocks[2].Content = "func F() { fmt.Println(V) }"
	batch.Blocks[2].Build = core.BuildLabels{Goos: []string{"darwin"}, Goarch: []string{"arm64"}, Tags: []string{"integration"}}
	return batch
}

// tempRunBatch builds a minimal staged batch used to exercise DeleteRun.
func tempRunBatch(ref core.ArtifactRef) core.StructuralBatch {
	return core.StructuralBatch{
		Projects: []core.Project{{
			ID:                     "temp/proj",
			SourceID:               "github.com/example/project",
			SourceKind:             core.SourceKindGitRepo,
			ArtifactRef:            ref,
			ArtifactKind:           core.ArtifactKindGoModule,
			Language:               core.LanguageGo,
			CodeUnitKind:           core.CodeUnitKindProject,
			Version:                core.VersionInterval{Start: 12, End: maxInt64Value},
			IntroducedVersion:      12,
			IntroducedCommit:       "c12",
			DefinitionVersionStart: 12,
			DefinitionVersionEnd:   maxInt64Value,
			DefinitionCommitStart:  "c12",
			LatestCommit:           "c12",
			RunID:                  "run-temp",
		}},
		Packages: []core.Package{{
			ID:                     "temp/pkg",
			ParentID:               "temp/proj",
			SourceID:               "github.com/example/project",
			SourceKind:             core.SourceKindGitRepo,
			ArtifactRef:            ref,
			ArtifactKind:           core.ArtifactKindGoModule,
			Language:               core.LanguageGo,
			CodeUnitKind:           core.CodeUnitKindPackage,
			Version:                core.VersionInterval{Start: 12, End: maxInt64Value},
			IntroducedVersion:      12,
			IntroducedCommit:       "c12",
			DefinitionVersionStart: 12,
			DefinitionVersionEnd:   maxInt64Value,
			DefinitionCommitStart:  "c12",
			LatestCommit:           "c12",
			RunID:                  "run-temp",
		}},
		Blocks: []core.Block{{
			ID:                     "temp/block",
			ParentID:               "temp/pkg",
			SourceID:               "github.com/example/project",
			SourceKind:             core.SourceKindGitRepo,
			ArtifactRef:            ref,
			ArtifactKind:           core.ArtifactKindGoModule,
			Language:               core.LanguageGo,
			CodeUnitKind:           core.CodeUnitKindFunction,
			Kind:                   core.BlockKindFunc,
			Visibility:             core.VisibilityPublic,
			Version:                core.VersionInterval{Start: 12, End: maxInt64Value},
			IntroducedVersion:      12,
			IntroducedCommit:       "c12",
			DefinitionVersionStart: 12,
			DefinitionVersionEnd:   maxInt64Value,
			DefinitionCommitStart:  "c12",
			LatestCommit:           "c12",
			RunID:                  "run-temp",
			FilePath:               "temp.go",
			Content:                "func Temp() {}",
		}},
		ContainsEdges: []core.ContainsEdge{{ParentID: "temp/proj", ChildID: "temp/pkg"}, {ParentID: "temp/pkg", ChildID: "temp/block"}},
	}
}

// mustLookupBlockMetadata loads block metadata for the requested IDs and fails the test on error.
func mustLookupBlockMetadata(t *testing.T, ctx context.Context, storage *Storage, ref core.ArtifactRef, ids ...string) map[string]core.NodeMetadata {
	t.Helper()
	got, err := storage.LookupBlocks(ctx, ref, ids)
	if err != nil {
		t.Fatalf("LookupBlocks(%v): %v", ids, err)
	}
	return got
}

// mustQueryRunIDs returns run_id values scoped to the artifact ref.
func mustQueryRunIDs(t *testing.T, ctx context.Context, storage *Storage, ref core.ArtifactRef) []string {
	t.Helper()
	raw, err := storage.Query(ctx, `{
		q(func: eq(artifact_ref, "`+artifactRefValue(ref)+`")) @filter((type(code.Project) OR type(code.Package) OR type(code.Block)) AND `+artifactBranchFilter(ref)+`) {
			run_id
		}
	}`, nil)
	if err != nil {
		t.Fatalf("Query run ids: %v", err)
	}
	var result struct {
		Q []struct {
			RunID string `json:"run_id"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("Unmarshal run ids: %v", err)
	}
	runIDs := make([]string, 0, len(result.Q))
	for _, row := range result.Q {
		runIDs = append(runIDs, row.RunID)
	}
	return runIDs
}

// TestStorage_RoundTripLifecycle exercises structural, activation, enrichment, and branch lifecycle flows.
func TestStorage_RoundTripLifecycle(t *testing.T) {
	ctx, storage := testStorage(t)
	mainRef, featureRef, tempRef := testArtifactRefs()
	now := time.Now().UTC().Round(time.Second)

	metadata := testMetadata(mainRef, 10, "c10", now)
	if err := storage.UpsertArtifactMetadata(ctx, metadata); err != nil {
		t.Fatalf("UpsertArtifactMetadata: %v", err)
	}
	loadedMetadata, ok, err := storage.LoadArtifactMetadata(ctx, mainRef)
	if err != nil {
		t.Fatalf("LoadArtifactMetadata: %v", err)
	}
	if !ok {
		t.Fatalf("LoadArtifactMetadata returned ok=false")
	}
	if loadedMetadata.ArtifactRef != metadata.ArtifactRef || loadedMetadata.SourceID != metadata.SourceID || loadedMetadata.ArtifactKind != metadata.ArtifactKind {
		t.Fatalf("loaded metadata mismatch: %+v", loadedMetadata)
	}
	if loadedMetadata.ReadmeMarkdown != metadata.ReadmeMarkdown || loadedMetadata.TopLevelMarkdownDocs != metadata.TopLevelMarkdownDocs {
		t.Fatalf("loaded repo-doc metadata mismatch: %+v", loadedMetadata)
	}
	if len(loadedMetadata.SnapshotDescriptors) != len(metadata.SnapshotDescriptors) {
		t.Fatalf("snapshot descriptors len = %d, want %d", len(loadedMetadata.SnapshotDescriptors), len(metadata.SnapshotDescriptors))
	}
	previous, err := storage.PreviousSnapshot(ctx, mainRef, 10)
	if err != nil {
		t.Fatalf("PreviousSnapshot: %v", err)
	}
	if previous != 8 {
		t.Fatalf("PreviousSnapshot() = %d, want 8", previous)
	}

	index := testIndex(mainRef, now)
	if err := storage.UpsertArtifactIndex(ctx, index); err != nil {
		t.Fatalf("UpsertArtifactIndex: %v", err)
	}
	loadedIndex, ok, err := storage.LoadArtifactIndex(ctx, mainRef.ArtifactID)
	if err != nil {
		t.Fatalf("LoadArtifactIndex: %v", err)
	}
	if !ok {
		t.Fatalf("LoadArtifactIndex returned ok=false")
	}
	if loadedIndex.ArtifactID != index.ArtifactID || loadedIndex.SourceID != index.SourceID || loadedIndex.ArtifactSubpath != index.ArtifactSubpath {
		t.Fatalf("loaded index mismatch: %+v", loadedIndex)
	}

	if err := storage.WriteStructural(ctx, oldStructuralBatch(mainRef)); err != nil {
		t.Fatalf("WriteStructural old batch: %v", err)
	}
	if err := storage.CloseProjects(ctx, mainRef, []string{"proj"}, 9, 9, 0, 10); err != nil {
		t.Fatalf("CloseProjects: %v", err)
	}
	if err := storage.ClosePackages(ctx, mainRef, []string{"pkg/main", "pkg/empty"}, 9, 9, 0, 10); err != nil {
		t.Fatalf("ClosePackages: %v", err)
	}
	if err := storage.CloseBlocks(ctx, mainRef, []string{"block/typeT", "block/valueV", "block/funcF"}, 9, 9, 0, 10); err != nil {
		t.Fatalf("CloseBlocks: %v", err)
	}
	if err := storage.CloseBlocksDefinition(ctx, mainRef, []string{"block/funcF"}, 9, 9, "c9", 0, 10); err != nil {
		t.Fatalf("CloseBlocksDefinition: %v", err)
	}
	if err := storage.WriteStructural(ctx, newStructuralBatch(mainRef)); err != nil {
		t.Fatalf("WriteStructural new batch: %v", err)
	}

	projectMeta, err := storage.LookupProjects(ctx, mainRef, []string{"proj"})
	if err != nil {
		t.Fatalf("LookupProjects: %v", err)
	}
	if projectMeta["proj"].LatestCommit != "c10" {
		t.Fatalf("project latest commit = %q, want c10", projectMeta["proj"].LatestCommit)
	}
	assertCommitMembership(t, projectMeta["proj"].CommitMembership, "c10")
	projectIntroduced, err := storage.LookupProjectsIntroduced(ctx, mainRef, []string{"proj"})
	if err != nil {
		t.Fatalf("LookupProjectsIntroduced: %v", err)
	}
	if projectIntroduced["proj"].IntroducedVersion != 8 {
		t.Fatalf("project introduced version = %d, want 8", projectIntroduced["proj"].IntroducedVersion)
	}
	packageMeta, err := storage.LookupPackages(ctx, mainRef, []string{"pkg/main"})
	if err != nil {
		t.Fatalf("LookupPackages: %v", err)
	}
	if packageMeta["pkg/main"].LatestCommit != "c10" {
		t.Fatalf("package latest commit = %q, want c10", packageMeta["pkg/main"].LatestCommit)
	}
	assertCommitMembership(t, packageMeta["pkg/main"].CommitMembership, "c10")
	packageIntroduced, err := storage.LookupPackagesIntroduced(ctx, mainRef, []string{"pkg/main"})
	if err != nil {
		t.Fatalf("LookupPackagesIntroduced: %v", err)
	}
	if packageIntroduced["pkg/main"].IntroducedVersion != 8 {
		t.Fatalf("package introduced version = %d, want 8", packageIntroduced["pkg/main"].IntroducedVersion)
	}
	blockMeta := mustLookupBlockMetadata(t, ctx, storage, mainRef, "block/funcF")
	if blockMeta["block/funcF"].DefinitionVersionStart != 10 {
		t.Fatalf("block definition start = %d, want 10", blockMeta["block/funcF"].DefinitionVersionStart)
	}
	assertCommitMembership(t, blockMeta["block/funcF"].CommitMembership, "c10")
	blockIntroduced, err := storage.LookupBlocksIntroduced(ctx, mainRef, []string{"block/funcF"})
	if err != nil {
		t.Fatalf("LookupBlocksIntroduced: %v", err)
	}
	if blockIntroduced["block/funcF"].IntroducedVersion != 8 {
		t.Fatalf("block introduced version = %d, want 8", blockIntroduced["block/funcF"].IntroducedVersion)
	}

	packageIDs, err := storage.PackageIDsForFilePaths(ctx, mainRef, []string{"values.go", "missing.go"})
	if err != nil {
		t.Fatalf("PackageIDsForFilePaths: %v", err)
	}
	if !reflect.DeepEqual(packageIDs, []string{"pkg/main"}) {
		t.Fatalf("PackageIDsForFilePaths() = %v, want [pkg/main]", packageIDs)
	}
	projectIDs, err := storage.ProjectIDsForPackageIDs(ctx, mainRef, []string{"pkg/main", "pkg/empty"})
	if err != nil {
		t.Fatalf("ProjectIDsForPackageIDs: %v", err)
	}
	if !reflect.DeepEqual(projectIDs, []string{"proj"}) {
		t.Fatalf("ProjectIDsForPackageIDs() = %v, want [proj]", projectIDs)
	}
	emptyPackages, err := storage.EmptyPackageIDs(ctx, mainRef, []string{"pkg/main", "pkg/empty"})
	if err != nil {
		t.Fatalf("EmptyPackageIDs: %v", err)
	}
	if !reflect.DeepEqual(emptyPackages, []string{"pkg/empty"}) {
		t.Fatalf("EmptyPackageIDs() = %v, want [pkg/empty]", emptyPackages)
	}

	blockInputs, err := storage.LoadBlockEnrichmentInputs(ctx, mainRef, []string{"block/funcF"}, 10)
	if err != nil {
		t.Fatalf("LoadBlockEnrichmentInputs: %v", err)
	}
	if got := blockInputs["block/funcF"]; got.ID != "block/funcF" || got.NodeType != core.EnrichmentNodeBlock || len(got.ChildIDs) != 0 || len(got.DepsStdlib) != 1 || len(got.DepsThirdParty) != 1 {
		t.Fatalf("unexpected block input: %+v", got)
	}
	packageInputs, err := storage.LoadPackageEnrichmentInputs(ctx, mainRef, []string{"pkg/main"}, 10)
	if err != nil {
		t.Fatalf("LoadPackageEnrichmentInputs: %v", err)
	}
	if got := packageInputs["pkg/main"]; got.NodeType != core.EnrichmentNodePackage || len(got.ChildIDs) != 3 || !reflect.DeepEqual(got.DepsPackage, []string{"pkg/empty"}) {
		t.Fatalf("unexpected package input: %+v", got)
	}
	projectInputs, err := storage.LoadProjectEnrichmentInputs(ctx, mainRef, []string{"proj"}, 10)
	if err != nil {
		t.Fatalf("LoadProjectEnrichmentInputs: %v", err)
	}
	if got := projectInputs["proj"]; got.NodeType != core.EnrichmentNodeProject || len(got.ChildIDs) != 2 {
		t.Fatalf("unexpected project input: %+v", got)
	}

	updates := []core.EnrichmentUpdate{
		{
			SourceID:              metadata.SourceID,
			ArtifactRef:           mainRef,
			ID:                    "block/funcF",
			NodeType:              core.EnrichmentNodeBlock,
			VersionStart:          10,
			Summary:               "Function F prints V.",
			SummaryEmbedding:      []float32{0.1, 0.2},
			ContentEmbedding:      []float32{0.3, 0.4},
			DocstringEmbedding:    []float32{0.5, 0.6},
			SummaryContextIDs:     []string{"block/valueV"},
			DocstringAccuracy:     core.DocstringAccuracyAccurate,
			DocstringCompleteness: core.DocstringCompletenessComplete,
			ImportantComments:     []core.ImportantComment{{Type: core.ImportantCommentTodo, Text: "follow up", Line: 7}},
			ImportantCommentTypes: []string{string(core.ImportantCommentTodo)},
			Enriched:              true,
			EnrichedAt:            now,
			EnrichmentModel:       core.EnrichmentModel{Provider: "openai", Interface: "api", Model: "gpt-test"},
			EnrichmentRunID:       "enrich-1",
		},
		{
			SourceID:              metadata.SourceID,
			ArtifactRef:           mainRef,
			ID:                    "pkg/main",
			NodeType:              core.EnrichmentNodePackage,
			VersionStart:          10,
			Summary:               "Main package summary.",
			SummaryEmbedding:      []float32{1, 2},
			ContentEmbedding:      []float32{3, 4},
			DocstringEmbedding:    []float32{5, 6},
			SummaryContextIDs:     []string{"block/funcF", "pkg/empty"},
			DocstringAccuracy:     core.DocstringAccuracyPartiallyAccurate,
			DocstringCompleteness: core.DocstringCompletenessPartial,
			Enriched:              true,
			EnrichedAt:            now,
			EnrichmentModel:       core.EnrichmentModel{Provider: "openai", Interface: "api", Model: "gpt-test"},
			EnrichmentRunID:       "enrich-1",
		},
		{
			SourceID:              metadata.SourceID,
			ArtifactRef:           mainRef,
			ID:                    "proj",
			NodeType:              core.EnrichmentNodeProject,
			VersionStart:          10,
			Summary:               "Project summary.",
			SummaryEmbedding:      []float32{7, 8},
			ContentEmbedding:      []float32{9, 10},
			DocstringEmbedding:    []float32{11, 12},
			SummaryContextIDs:     []string{"pkg/main"},
			DocstringAccuracy:     core.DocstringAccuracyNotApplicable,
			DocstringCompleteness: core.DocstringCompletenessNotApplicable,
			Enriched:              true,
			EnrichedAt:            now,
			EnrichmentModel:       core.EnrichmentModel{Provider: "openai", Interface: "api", Model: "gpt-test"},
			EnrichmentRunID:       "enrich-1",
		},
	}
	if err := storage.WriteEnrichment(ctx, updates); err != nil {
		t.Fatalf("WriteEnrichment: %v", err)
	}
	blockSnapshots, err := storage.LookupEnrichmentSnapshots(ctx, mainRef, []string{"block/funcF"}, 10, core.EnrichmentNodeBlock)
	if err != nil {
		t.Fatalf("LookupEnrichmentSnapshots block: %v", err)
	}
	if got := blockSnapshots["block/funcF"]; got.Summary != "Function F prints V." || len(got.ImportantComments) != 1 || got.DocstringAccuracy != core.DocstringAccuracyAccurate {
		t.Fatalf("unexpected block snapshot: %+v", got)
	}
	packageSnapshots, err := storage.LookupEnrichmentSnapshots(ctx, mainRef, []string{"pkg/main"}, 10, core.EnrichmentNodePackage)
	if err != nil {
		t.Fatalf("LookupEnrichmentSnapshots package: %v", err)
	}
	if got := packageSnapshots["pkg/main"]; got.Summary != "Main package summary." || got.DocstringCompleteness != core.DocstringCompletenessPartial {
		t.Fatalf("unexpected package snapshot: %+v", got)
	}
	projectSnapshots, err := storage.LookupEnrichmentSnapshots(ctx, mainRef, []string{"proj"}, 10, core.EnrichmentNodeProject)
	if err != nil {
		t.Fatalf("LookupEnrichmentSnapshots project: %v", err)
	}
	if got := projectSnapshots["proj"]; got.Summary != "Project summary." || !got.Enriched {
		t.Fatalf("unexpected project snapshot: %+v", got)
	}

	if err := storage.ClearRunID(ctx, mainRef, "run-10"); err != nil {
		t.Fatalf("ClearRunID: %v", err)
	}
	for _, runID := range mustQueryRunIDs(t, ctx, storage, mainRef) {
		if runID == "run-10" {
			t.Fatalf("expected run-10 to be cleared, got %q", runID)
		}
	}

	if err := storage.CopyBranch(ctx, mainRef, featureRef); err != nil {
		t.Fatalf("CopyBranch: %v", err)
	}
	featureMetadata := testMetadata(featureRef, 10, "c10", now)
	if err := storage.UpsertArtifactMetadata(ctx, featureMetadata); err != nil {
		t.Fatalf("UpsertArtifactMetadata(feature): %v", err)
	}
	featureBlocks := mustLookupBlockMetadata(t, ctx, storage, featureRef, "block/funcF")
	if featureBlocks["block/funcF"].LatestCommit != "c10" {
		t.Fatalf("feature block latest commit = %q, want c10", featureBlocks["block/funcF"].LatestCommit)
	}
	assertCommitMembership(t, featureBlocks["block/funcF"].CommitMembership, "c10")
	featureLoaded, err := storage.LoadOpenStructuralBatch(ctx, featureRef, []string{"block/funcF"}, []string{"pkg/main"}, []string{"proj"})
	if err != nil {
		t.Fatalf("LoadOpenStructuralBatch(feature): %v", err)
	}
	if !reflect.DeepEqual(featureLoaded.Projects[0].SummaryContextIDs, []string{"pkg/main"}) {
		t.Fatalf("feature project summary_context_ids = %v, want [pkg/main]", featureLoaded.Projects[0].SummaryContextIDs)
	}
	if !reflect.DeepEqual(featureLoaded.Packages[0].SummaryDepPackageIDs, []string{"pkg/empty"}) {
		t.Fatalf("feature package summary_dep_package_ids = %v, want [pkg/empty]", featureLoaded.Packages[0].SummaryDepPackageIDs)
	}
	if !reflect.DeepEqual(featureLoaded.Blocks[0].SummaryDepStdlibIDs, []string{"fmt"}) {
		t.Fatalf("feature block summary_dep_stdlib_ids = %v, want [fmt]", featureLoaded.Blocks[0].SummaryDepStdlibIDs)
	}
	if err := storage.DeleteBranch(ctx, featureRef); err != nil {
		t.Fatalf("DeleteBranch(feature): %v", err)
	}
	featureBlocks = mustLookupBlockMetadata(t, ctx, storage, featureRef, "block/funcF")
	if len(featureBlocks) != 0 {
		t.Fatalf("expected feature blocks to be deleted, got %+v", featureBlocks)
	}
	if _, ok, err := storage.LoadArtifactMetadata(ctx, featureRef); err != nil {
		t.Fatalf("LoadArtifactMetadata(feature after delete): %v", err)
	} else if ok {
		t.Fatalf("expected feature metadata to be deleted")
	}

	if err := storage.WriteStructural(ctx, tempRunBatch(tempRef)); err != nil {
		t.Fatalf("WriteStructural temp batch: %v", err)
	}
	if err := storage.DeleteRun(ctx, tempRef, "run-temp"); err != nil {
		t.Fatalf("DeleteRun: %v", err)
	}
	if got := mustLookupBlockMetadata(t, ctx, storage, tempRef, "temp/block"); len(got) != 0 {
		t.Fatalf("expected temp run nodes deleted, got %+v", got)
	}

	if err := storage.CloseFilePaths(ctx, mainRef, []string{"values.go", "type_t.go"}, 11, 11, 0); err != nil {
		t.Fatalf("CloseFilePaths: %v", err)
	}
	if err := storage.CloseFilePathsDefinition(ctx, mainRef, []string{"values.go", "type_t.go"}, 11, 11, "c11", 0); err != nil {
		t.Fatalf("CloseFilePathsDefinition: %v", err)
	}
	emptyPackages, err = storage.EmptyPackageIDs(ctx, mainRef, []string{"pkg/main", "pkg/empty"})
	if err != nil {
		t.Fatalf("EmptyPackageIDs after closing files: %v", err)
	}
	sort.Strings(emptyPackages)
	if !reflect.DeepEqual(emptyPackages, []string{"pkg/empty", "pkg/main"}) {
		t.Fatalf("EmptyPackageIDs after closing files = %v, want [pkg/empty pkg/main]", emptyPackages)
	}
	if err := storage.ClosePackages(ctx, mainRef, []string{"pkg/main", "pkg/empty"}, 11, 11, 0, 0); err != nil {
		t.Fatalf("ClosePackages final: %v", err)
	}
	emptyProjects, err := storage.EmptyProjectIDs(ctx, mainRef, []string{"proj"})
	if err != nil {
		t.Fatalf("EmptyProjectIDs: %v", err)
	}
	if !reflect.DeepEqual(emptyProjects, []string{"proj"}) {
		t.Fatalf("EmptyProjectIDs() = %v, want [proj]", emptyProjects)
	}

	if err := storage.DeleteArtifactIndex(ctx, mainRef.ArtifactID); err != nil {
		t.Fatalf("DeleteArtifactIndex: %v", err)
	}
	if _, ok, err := storage.LoadArtifactIndex(ctx, mainRef.ArtifactID); err != nil {
		t.Fatalf("LoadArtifactIndex after delete: %v", err)
	} else if ok {
		t.Fatalf("expected artifact index to be deleted")
	}
}

// TestClientAndHelperUtilities exercises client validation and pure helper behavior.
func TestClientAndHelperUtilities(t *testing.T) {
	t.Parallel()

	t.Run("Open validation", func(t *testing.T) {
		t.Parallel()
		if _, err := Open(""); err == nil || !strings.Contains(err.Error(), "address is empty") {
			t.Fatalf("Open(empty) error = %v, want address is empty", err)
		}
		if _, err := Open("http://localhost:9080"); err == nil || !strings.Contains(err.Error(), "invalid scheme") {
			t.Fatalf("Open(http) error = %v, want invalid scheme", err)
		}
		if _, err := Open("localhost"); err == nil || !strings.Contains(err.Error(), "host must include port") {
			t.Fatalf("Open(no port) error = %v, want host must include port", err)
		}
	})

	t.Run("buildClientOptions validation", func(t *testing.T) {
		t.Parallel()
		if _, err := buildClientOptions(nil); err == nil || !strings.Contains(err.Error(), "nil") {
			t.Fatalf("buildClientOptions(nil) error = %v, want nil", err)
		}
		parsed := mustParseDgraphURL(t, "dgraph://localhost:9080?apikey=a&bearertoken=b")
		if _, err := buildClientOptions(parsed); err == nil || !strings.Contains(err.Error(), "both apikey and bearertoken") {
			t.Fatalf("buildClientOptions(conflict) error = %v, want conflict", err)
		}
		parsed = mustParseDgraphURL(t, "dgraph://localhost:9080?sslmode=bogus")
		if _, err := buildClientOptions(parsed); err == nil || !strings.Contains(err.Error(), "invalid SSL mode") {
			t.Fatalf("buildClientOptions(sslmode) error = %v, want invalid SSL mode", err)
		}
		parsed = mustParseDgraphURL(t, "dgraph://localhost:9080?namespace=nope")
		if _, err := buildClientOptions(parsed); err == nil || !strings.Contains(err.Error(), "invalid namespace ID") {
			t.Fatalf("buildClientOptions(namespace) error = %v, want invalid namespace ID", err)
		}
		parsed = mustParseDgraphURL(t, "dgraph://useronly@localhost:9080")
		if _, err := buildClientOptions(parsed); err == nil || !strings.Contains(err.Error(), "username and password") {
			t.Fatalf("buildClientOptions(acl creds) error = %v, want username and password", err)
		}
		parsed = mustParseDgraphURL(t, "dgraph://user:pass@localhost:9080?sslmode=disable&namespace=7")
		if opts, err := buildClientOptions(parsed); err != nil || len(opts) == 0 {
			t.Fatalf("buildClientOptions(valid) = (%d, %v), want non-empty options and nil", len(opts), err)
		}
	})

	t.Run("client close nil safety", func(t *testing.T) {
		t.Parallel()
		var client *Client
		if err := client.Close(); err != nil {
			t.Fatalf("(*Client)(nil).Close() = %v, want nil", err)
		}
		if err := (&Client{}).Close(); err != nil {
			t.Fatalf("(&Client{}).Close() = %v, want nil", err)
		}
	})

	t.Run("storage and helper utilities", func(t *testing.T) {
		t.Parallel()
		if _, err := NewStorage("", "schema"); err == nil || !strings.Contains(err.Error(), "address is empty") {
			t.Fatalf("NewStorage(empty) error = %v, want address is empty", err)
		}
		storage, err := NewStorage("localhost:9080", " schema ")
		if err != nil {
			t.Fatalf("NewStorage(valid): %v", err)
		}
		if storage.schema != "schema" {
			t.Fatalf("storage.schema = %q, want schema", storage.schema)
		}
		if err := storage.Close(); err != nil {
			t.Fatalf("Storage.Close() = %v, want nil", err)
		}
		if err := (*Storage)(nil).Close(); err != nil {
			t.Fatalf("(*Storage)(nil).Close() = %v, want nil", err)
		}

		ref := core.ArtifactRef{ArtifactID: "artifact", Branch: "main"}
		if got := artifactRefValue(ref); got != "artifact@main" {
			t.Fatalf("artifactRefValue() = %q, want artifact@main", got)
		}
		if got := sourceRefValue("source", "main"); got != "source@main" {
			t.Fatalf("sourceRefValue() = %q, want source@main", got)
		}
		if got := artifactBranchFilter(ref); got != `eq(branch, "main")` {
			t.Fatalf("artifactBranchFilter() = %q, want eq(branch, \"main\")", got)
		}
		if got := joinFilterClauses("a", "", "b"); got != "a AND b" {
			t.Fatalf("joinFilterClauses() = %q, want a AND b", got)
		}
		if got := formatFacets(true, true, 2, 3); got != " (async=true, deferred=true, line=2, col=3)" {
			t.Fatalf("formatFacets() = %q", got)
		}
		if got := formatPackageFacets("v1.2.3"); got != ` (module_version="v1.2.3")` {
			t.Fatalf("formatPackageFacets() = %q", got)
		}
		if got := sanitizeIDs([]string{" a ", "", "b"}); !reflect.DeepEqual(got, []string{"a", "b"}) {
			t.Fatalf("sanitizeIDs() = %v, want [a b]", got)
		}
		if got := uniqueStrings([]string{" a ", "a", "b", ""}); !reflect.DeepEqual(got, []string{"a", "b"}) {
			t.Fatalf("uniqueStrings() = %v, want [a b]", got)
		}
		if got := buildFilePathFilter([]string{" a.go ", "b.go"}); got != `eq(file_path, "a.go") OR eq(file_path, "b.go")` {
			t.Fatalf("buildFilePathFilter() = %q", got)
		}
		rowsWithHits := []struct {
			ID   string `json:"id"`
			Hits int64  `json:"hits"`
		}{{ID: "a", Hits: 1}, {ID: "", Hits: 1}, {ID: "a", Hits: 2}, {ID: "b", Hits: 0}}
		if got := idsWithCount(rowsWithHits); !reflect.DeepEqual(got, []string{"a"}) {
			t.Fatalf("idsWithCount() = %v, want [a]", got)
		}
		rowsWithZero := []struct {
			ID    string `json:"id"`
			Count int64  `json:"count"`
		}{{ID: "a", Count: 0}, {ID: "a", Count: 0}, {ID: "b", Count: 1}}
		if got := idsWithZero(rowsWithZero); !reflect.DeepEqual(got, []string{"a"}) {
			t.Fatalf("idsWithZero() = %v, want [a]", got)
		}
		if got := chunkStrings([]string{"a", "b", "c"}, 2); !reflect.DeepEqual(got, [][]string{{"a", "b"}, {"c"}}) {
			t.Fatalf("chunkStrings() = %v, want [[a b] [c]]", got)
		}
		if got := buildIDFilter([]string{"a", "b"}); got != `eq(id, "a") OR eq(id, "b")` {
			t.Fatalf("buildIDFilter() = %q", got)
		}
		if got := uidSubject("0x1"); got != "<0x1>" {
			t.Fatalf("uidSubject() = %q, want <0x1>", got)
		}

		builder := &strings.Builder{}
		writeType(builder, "_:a", "code.Block")
		writeArtifactIdentity(builder, "_:a", ref)
		writeString(builder, "_:a", "predicate", "value")
		writeStrings(builder, "_:a", "list", []string{"one", "two"})
		if err := writeJSON(builder, "_:a", "json", map[string]string{"k": "v"}); err != nil {
			t.Fatalf("writeJSON(map): %v", err)
		}
		if err := writeJSON(builder, "_:a", "relations", map[string][]core.DependencyRelation{"fmt": {core.RelationCalls}}); err != nil {
			t.Fatalf("writeJSON(relations): %v", err)
		}
		writeInt(builder, "_:a", "number", 4)
		writeBool(builder, "_:a", "flag", true)
		writeDeletePredicate(builder, "_:a", "flag")
		writeTime(builder, "_:a", "when", time.Unix(0, 0).UTC())
		if err := writeVector(builder, "_:a", "vector", []float32{1.5, 2.5}); err != nil {
			t.Fatalf("writeVector(): %v", err)
		}
		out := builder.String()
		for _, want := range []string{"<dgraph.type>", "<artifact_ref>", "<predicate>", "<list>", "<json>", "<relations>", "<number>", "<flag>", "<when>", "<vector>"} {
			if !strings.Contains(out, want) {
				t.Fatalf("builder output missing %q in %q", want, out)
			}
		}
		if got := float64To32([]float64{1.25, 2.5}); !reflect.DeepEqual(got, []float32{1.25, 2.5}) {
			t.Fatalf("float64To32() = %v, want [1.25 2.5]", got)
		}
	})
}

// mustParseDgraphURL parses a Dgraph connection string for helper tests.
func mustParseDgraphURL(t *testing.T, raw string) *url.URL {
	t.Helper()
	parsed, err := url.Parse(raw)
	if err != nil {
		t.Fatalf("url.Parse(%q): %v", raw, err)
	}
	return parsed
}
