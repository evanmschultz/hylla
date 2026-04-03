// Package dgraph provides integration tests for the storage adapter.
package dgraph

import (
	"context"
	"encoding/json"
	"fmt"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/testutil"
)

// integrationIDs captures the structural IDs seeded for integration tests.
type integrationIDs struct {
	projectID      string
	emptyProjectID string
	packageID      string
	emptyPackageID string
	funcBlockID    string
	constBlockID   string
	typeBlockID    string
}

// newTestStorage provisions a Dgraph-backed storage adapter with schema installed.
func newTestStorage(t *testing.T) (context.Context, *Client, *Storage) {
	t.Helper()

	ctx, addr := testutil.StartDgraphContainer(t, dgraphImage)
	client, err := openWithRetry(ctx, addr, 30*time.Second)
	if err != nil {
		t.Fatalf("openWithRetry: %v", err)
	}
	t.Cleanup(func() {
		_ = client.Close()
	})
	schema := loadSchema(t)

	storage, err := NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("NewStorage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("InstallSchema: %v", err)
	}
	t.Cleanup(func() {
		_ = storage.Close()
	})

	return ctx, client, storage
}

// seedStructuralBatch builds a compact but fully linked structural batch for one artifact ref.
func seedStructuralBatch(ref core.ArtifactRef, runID string, versionStart int64, versionEnd int64) (core.StructuralBatch, integrationIDs) {
	ids := integrationIDs{
		projectID:      ref.ArtifactID + "/project",
		emptyProjectID: ref.ArtifactID + "/project-empty",
		packageID:      ref.ArtifactID + "/pkg",
		emptyPackageID: ref.ArtifactID + "/pkg-empty",
		funcBlockID:    ref.ArtifactID + "/Func",
		constBlockID:   ref.ArtifactID + "/Const",
		typeBlockID:    ref.ArtifactID + "/Thing",
	}

	return core.StructuralBatch{
		Projects: []core.Project{
			{
				ID:                     ids.projectID,
				SourceID:               "github.com/acme/source",
				SourceKind:             core.SourceKindGitRepo,
				ArtifactRef:            ref,
				ArtifactKind:           core.ArtifactKindGoModule,
				Language:               core.LanguageGo,
				CodeUnitKind:           core.CodeUnitKindProject,
				Version:                core.VersionInterval{Start: versionStart, End: versionEnd},
				IntroducedVersion:      versionStart,
				IntroducedCommit:       "c1",
				DefinitionVersionStart: versionStart,
				DefinitionVersionEnd:   versionEnd,
				DefinitionCommitStart:  "c1",
				DefinitionCommitEnd:    "c1",
				LatestCommit:           "c1",
				RunID:                  runID,
				GoVersion:              "1.26.0",
				Docstring:              "Project docs.",
			},
			{
				ID:                     ids.emptyProjectID,
				SourceID:               "github.com/acme/source",
				SourceKind:             core.SourceKindGitRepo,
				ArtifactRef:            ref,
				ArtifactKind:           core.ArtifactKindGoModule,
				Language:               core.LanguageGo,
				CodeUnitKind:           core.CodeUnitKindProject,
				Version:                core.VersionInterval{Start: versionStart, End: versionEnd},
				IntroducedVersion:      versionStart,
				IntroducedCommit:       "c1",
				DefinitionVersionStart: versionStart,
				DefinitionVersionEnd:   versionEnd,
				DefinitionCommitStart:  "c1",
				DefinitionCommitEnd:    "c1",
				LatestCommit:           "c1",
				RunID:                  runID,
				GoVersion:              "1.26.0",
				Docstring:              "Empty project docs.",
			},
		},
		Packages: []core.Package{
			{
				ID:                     ids.packageID,
				ParentID:               ids.projectID,
				SourceID:               "github.com/acme/source",
				SourceKind:             core.SourceKindGitRepo,
				ArtifactRef:            ref,
				ArtifactKind:           core.ArtifactKindGoModule,
				Language:               core.LanguageGo,
				CodeUnitKind:           core.CodeUnitKindPackage,
				Version:                core.VersionInterval{Start: versionStart, End: versionEnd},
				IntroducedVersion:      versionStart,
				IntroducedCommit:       "c1",
				DefinitionVersionStart: versionStart,
				DefinitionVersionEnd:   versionEnd,
				DefinitionCommitStart:  "c1",
				DefinitionCommitEnd:    "c1",
				LatestCommit:           "c1",
				RunID:                  runID,
				Docstring:              "Package docs.",
			},
			{
				ID:                     ids.emptyPackageID,
				ParentID:               ids.emptyProjectID,
				SourceID:               "github.com/acme/source",
				SourceKind:             core.SourceKindGitRepo,
				ArtifactRef:            ref,
				ArtifactKind:           core.ArtifactKindGoModule,
				Language:               core.LanguageGo,
				CodeUnitKind:           core.CodeUnitKindPackage,
				Version:                core.VersionInterval{Start: versionStart, End: versionEnd},
				IntroducedVersion:      versionStart,
				IntroducedCommit:       "c1",
				DefinitionVersionStart: versionStart,
				DefinitionVersionEnd:   versionEnd,
				DefinitionCommitStart:  "c1",
				DefinitionCommitEnd:    "c1",
				LatestCommit:           "c1",
				RunID:                  runID,
				Docstring:              "Empty package docs.",
			},
		},
		Blocks: []core.Block{
			{
				ID:                     ids.funcBlockID,
				ParentID:               ids.packageID,
				SourceID:               "github.com/acme/source",
				SourceKind:             core.SourceKindGitRepo,
				ArtifactRef:            ref,
				ArtifactKind:           core.ArtifactKindGoModule,
				Language:               core.LanguageGo,
				CodeUnitKind:           core.CodeUnitKindFunction,
				Version:                core.VersionInterval{Start: versionStart, End: versionEnd},
				IntroducedVersion:      versionStart,
				IntroducedCommit:       "c1",
				DefinitionVersionStart: versionStart,
				DefinitionVersionEnd:   versionEnd,
				DefinitionCommitStart:  "c1",
				DefinitionCommitEnd:    "c1",
				LatestCommit:           "c1",
				RunID:                  runID,
				Kind:                   core.BlockKindFunc,
				Visibility:             core.VisibilityPublic,
				FilePath:               "/repo/main.go",
				Content:                "func Func() {}",
				Docstring:              "Func docs.",
				SCCID:                  "scc-1",
				SCCSize:                2,
				Level:                  1,
			},
			{
				ID:                     ids.constBlockID,
				ParentID:               ids.packageID,
				SourceID:               "github.com/acme/source",
				SourceKind:             core.SourceKindGitRepo,
				ArtifactRef:            ref,
				ArtifactKind:           core.ArtifactKindGoModule,
				Language:               core.LanguageGo,
				CodeUnitKind:           core.CodeUnitKindConstant,
				Version:                core.VersionInterval{Start: versionStart, End: versionEnd},
				IntroducedVersion:      versionStart,
				IntroducedCommit:       "c1",
				DefinitionVersionStart: versionStart,
				DefinitionVersionEnd:   versionEnd,
				DefinitionCommitStart:  "c1",
				DefinitionCommitEnd:    "c1",
				LatestCommit:           "c1",
				RunID:                  runID,
				Kind:                   core.BlockKindConst,
				Visibility:             core.VisibilityPrivate,
				FilePath:               "/repo/main.go",
				Content:                "const Const = Thing(1)",
				Docstring:              "Const docs.",
			},
			{
				ID:                     ids.typeBlockID,
				ParentID:               ids.packageID,
				SourceID:               "github.com/acme/source",
				SourceKind:             core.SourceKindGitRepo,
				ArtifactRef:            ref,
				ArtifactKind:           core.ArtifactKindGoModule,
				Language:               core.LanguageGo,
				CodeUnitKind:           core.CodeUnitKindStruct,
				Version:                core.VersionInterval{Start: versionStart, End: versionEnd},
				IntroducedVersion:      versionStart,
				IntroducedCommit:       "c1",
				DefinitionVersionStart: versionStart,
				DefinitionVersionEnd:   versionEnd,
				DefinitionCommitStart:  "c1",
				DefinitionCommitEnd:    "c1",
				LatestCommit:           "c1",
				RunID:                  runID,
				Kind:                   core.BlockKindStruct,
				Visibility:             core.VisibilityPublic,
				FilePath:               "/repo/types.go",
				Content:                "type Thing struct{}",
				Docstring:              "Thing docs.",
			},
		},
		ContainsEdges: []core.ContainsEdge{
			{ParentID: ids.projectID, ChildID: ids.packageID},
			{ParentID: ids.emptyProjectID, ChildID: ids.emptyPackageID},
			{ParentID: ids.packageID, ChildID: ids.funcBlockID},
			{ParentID: ids.packageID, ChildID: ids.constBlockID},
			{ParentID: ids.packageID, ChildID: ids.typeBlockID},
		},
		BlockDependencies: []core.DependencyEdge{
			{FromID: ids.funcBlockID, ToID: ids.constBlockID, Async: true, Deferred: false, Line: 12, Column: 4},
		},
		DefinesValueEdges: []core.DefinesValueEdge{
			{FromID: ids.constBlockID, ToID: ids.typeBlockID},
		},
		PackageDependencies: []core.PackageDependencyEdge{
			{FromID: ids.packageID, ToID: ids.emptyPackageID, ModuleVersion: "v1.2.3"},
		},
	}, ids
}

// fetchScalar fetches one string or int field from the first matching row.
func fetchScalar[T any](t *testing.T, client *Client, query string, field string) T {
	t.Helper()

	raw, err := client.Query(context.Background(), query)
	if err != nil {
		t.Fatalf("client.Query: %v", err)
	}
	var result map[string][]map[string]any
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("json.Unmarshal: %v", err)
	}
	rows := result["q"]
	if len(rows) == 0 {
		var zero T
		return zero
	}
	value, ok := rows[0][field]
	if !ok {
		var zero T
		return zero
	}
	typed, ok := value.(T)
	if !ok {
		t.Fatalf("field %q type = %T", field, value)
	}
	return typed
}

// countNodesForRef returns the count of code nodes under one artifact ref.
func countNodesForRef(t *testing.T, client *Client, ref core.ArtifactRef) int {
	t.Helper()

	query := fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter((type(code.Project) OR type(code.Package) OR type(code.Block)) AND %s) {
			count(uid)
		}
	}`, ref.String(), artifactBranchFilter(ref))
	return int(fetchScalar[float64](t, client, query, "count"))
}

// TestStorage_IntegrationRoundTrips verifies structural, enrichment, and activation adapter behavior against real Dgraph.
func TestStorage_IntegrationRoundTrips(t *testing.T) {
	ctx, client, storage := newTestStorage(t)

	t.Run("StructuralLifecycle", func(t *testing.T) {
		ref := core.ArtifactRef{ArtifactID: "example.com/structural", Branch: "main"}
		batch, ids := seedStructuralBatch(ref, "run-1", 3, maxInt64Value)
		if err := storage.WriteStructural(ctx, batch); err != nil {
			t.Fatalf("WriteStructural: %v", err)
		}

		if projects, err := storage.LookupProjects(ctx, ref, []string{ids.projectID, ids.emptyProjectID}); err != nil || len(projects) != 2 {
			t.Fatalf("LookupProjects() = %#v, %v", projects, err)
		}
		if packages, err := storage.LookupPackages(ctx, ref, []string{ids.packageID, ids.emptyPackageID}); err != nil || len(packages) != 2 {
			t.Fatalf("LookupPackages() = %#v, %v", packages, err)
		}
		if blocks, err := storage.LookupBlocks(ctx, ref, []string{ids.funcBlockID, ids.constBlockID, ids.typeBlockID}); err != nil || len(blocks) != 3 {
			t.Fatalf("LookupBlocks() = %#v, %v", blocks, err)
		}
		if projects, err := storage.LookupProjectsIntroduced(ctx, ref, []string{ids.projectID}); err != nil || projects[ids.projectID].IntroducedVersion != 3 {
			t.Fatalf("LookupProjectsIntroduced() = %#v, %v", projects, err)
		}
		if packages, err := storage.LookupPackagesIntroduced(ctx, ref, []string{ids.packageID}); err != nil || packages[ids.packageID].IntroducedVersion != 3 {
			t.Fatalf("LookupPackagesIntroduced() = %#v, %v", packages, err)
		}
		if blocks, err := storage.LookupBlocksIntroduced(ctx, ref, []string{ids.funcBlockID}); err != nil || blocks[ids.funcBlockID].IntroducedVersion != 3 {
			t.Fatalf("LookupBlocksIntroduced() = %#v, %v", blocks, err)
		}
		if got, err := storage.PackageIDsForFilePaths(ctx, ref, []string{"/repo/main.go"}); err != nil || len(got) != 1 || got[0] != ids.packageID {
			t.Fatalf("PackageIDsForFilePaths() = %#v, %v", got, err)
		}
		if got, err := storage.EmptyPackageIDs(ctx, ref, []string{ids.packageID, ids.emptyPackageID}); err != nil || len(got) != 1 || got[0] != ids.emptyPackageID {
			t.Fatalf("EmptyPackageIDs() = %#v, %v", got, err)
		}
		if got, err := storage.ProjectIDsForPackageIDs(ctx, ref, []string{ids.packageID, ids.emptyPackageID}); err != nil || len(got) != 2 {
			t.Fatalf("ProjectIDsForPackageIDs() = %#v, %v", got, err)
		}
		if got, err := storage.EmptyProjectIDs(ctx, ref, []string{ids.projectID, ids.emptyProjectID}); err != nil || len(got) != 0 {
			t.Fatalf("EmptyProjectIDs() = %#v, %v", got, err)
		}

		nextBatch := core.StructuralBatch{
			Blocks: []core.Block{{
				ID:                     ref.ArtifactID + "/Future",
				ParentID:               ids.packageID,
				SourceID:               "github.com/acme/source",
				SourceKind:             core.SourceKindGitRepo,
				ArtifactRef:            ref,
				ArtifactKind:           core.ArtifactKindGoModule,
				Language:               core.LanguageGo,
				CodeUnitKind:           core.CodeUnitKindFunction,
				Version:                core.VersionInterval{Start: 5, End: maxInt64Value},
				IntroducedVersion:      5,
				IntroducedCommit:       "c5",
				DefinitionVersionStart: 5,
				DefinitionVersionEnd:   maxInt64Value,
				DefinitionCommitStart:  "c5",
				DefinitionCommitEnd:    "c5",
				LatestCommit:           "c5",
				RunID:                  "run-2",
				Kind:                   core.BlockKindFunc,
				Visibility:             core.VisibilityPublic,
				FilePath:               "/repo/future.go",
				Content:                "func Future() {}",
			}},
		}
		if err := storage.WriteStructural(ctx, nextBatch); err != nil {
			t.Fatalf("WriteStructural(nextBatch): %v", err)
		}
		if got, err := storage.PreviousSnapshot(ctx, ref, 6); err != nil || got != 5 {
			t.Fatalf("PreviousSnapshot() = %d, %v", got, err)
		}

		if err := storage.CloseBlocks(ctx, ref, []string{ids.funcBlockID}, 8, 8, 0, 9); err != nil {
			t.Fatalf("CloseBlocks: %v", err)
		}
		if err := storage.CloseBlocksDefinition(ctx, ref, []string{ids.constBlockID}, 8, 8, "c8", 0, 9); err != nil {
			t.Fatalf("CloseBlocksDefinition: %v", err)
		}
		if err := storage.ClosePackages(ctx, ref, []string{ids.emptyPackageID}, 8, 8, 0, 9); err != nil {
			t.Fatalf("ClosePackages: %v", err)
		}
		if err := storage.CloseProjects(ctx, ref, []string{ids.emptyProjectID}, 8, 8, 0, 9); err != nil {
			t.Fatalf("CloseProjects: %v", err)
		}
		if err := storage.CloseFilePaths(ctx, ref, []string{"/repo/types.go"}, 8, 8, 0); err != nil {
			t.Fatalf("CloseFilePaths: %v", err)
		}
		if err := storage.CloseFilePathsDefinition(ctx, ref, []string{"/repo/main.go"}, 8, 8, "c8", 0); err != nil {
			t.Fatalf("CloseFilePathsDefinition: %v", err)
		}

		blockVersionEnd := fetchScalar[float64](t, client, fmt.Sprintf(`{
			q(func: eq(artifact_ref, %q)) @filter(type(code.Block) AND %s AND eq(id, %q)) {
				snapshot_end
			}
		}`, ref.String(), artifactBranchFilter(ref), ids.funcBlockID), "snapshot_end")
		if int64(blockVersionEnd) != 8 {
			t.Fatalf("func block snapshot_end = %v, want 8", blockVersionEnd)
		}
		definitionEnd := fetchScalar[float64](t, client, fmt.Sprintf(`{
			q(func: eq(artifact_ref, %q)) @filter(type(code.Block) AND %s AND eq(id, %q)) {
				definition_version_end
			}
		}`, ref.String(), artifactBranchFilter(ref), ids.constBlockID), "definition_version_end")
		if int64(definitionEnd) != 8 {
			t.Fatalf("const block definition_version_end = %v, want 8", definitionEnd)
		}

		stagedRef := core.ArtifactRef{ArtifactID: "example.com/staged", Branch: "main"}
		stagedBatch, _ := seedStructuralBatch(stagedRef, "staged-run", 1, maxInt64Value)
		if err := storage.WriteStructural(ctx, stagedBatch); err != nil {
			t.Fatalf("WriteStructural(staged): %v", err)
		}
		if err := storage.DeleteRun(ctx, stagedRef, "staged-run"); err != nil {
			t.Fatalf("DeleteRun: %v", err)
		}
		if count := countNodesForRef(t, client, stagedRef); count != 0 {
			t.Fatalf("DeleteRun left %d nodes, want 0", count)
		}
	})

	t.Run("EnrichmentRoundTrip", func(t *testing.T) {
		ref := core.ArtifactRef{ArtifactID: "example.com/enrichment", Branch: "main"}
		batch, ids := seedStructuralBatch(ref, "run-enrich", 4, maxInt64Value)
		if err := storage.WriteStructural(ctx, batch); err != nil {
			t.Fatalf("WriteStructural: %v", err)
		}

		blockInputs, err := storage.LoadBlockEnrichmentInputs(ctx, ref, []string{ids.funcBlockID}, 4)
		if err != nil {
			t.Fatalf("LoadBlockEnrichmentInputs: %v", err)
		}
		if input := blockInputs[ids.funcBlockID]; input.ID != ids.funcBlockID || len(input.ChildIDs) != 0 {
			t.Fatalf("block input = %#v", input)
		}
		packageInputs, err := storage.LoadPackageEnrichmentInputs(ctx, ref, []string{ids.packageID}, 4)
		if err != nil {
			t.Fatalf("LoadPackageEnrichmentInputs: %v", err)
		}
		if input := packageInputs[ids.packageID]; len(input.ChildIDs) != 3 {
			t.Fatalf("package input = %#v", input)
		}
		projectInputs, err := storage.LoadProjectEnrichmentInputs(ctx, ref, []string{ids.projectID}, 4)
		if err != nil {
			t.Fatalf("LoadProjectEnrichmentInputs: %v", err)
		}
		if input := projectInputs[ids.projectID]; len(input.ChildIDs) != 1 {
			t.Fatalf("project input = %#v", input)
		}

		now := time.Now().UTC()
		updates := []core.EnrichmentUpdate{
			{
				SourceID:              "github.com/acme/source",
				ArtifactRef:           ref,
				ID:                    ids.funcBlockID,
				NodeType:              core.EnrichmentNodeBlock,
				VersionStart:          4,
				Summary:               "Block summary",
				SummaryEmbedding:      []float32{1, 2},
				ContentEmbedding:      []float32{3, 4},
				DocstringEmbedding:    []float32{5, 6},
				SummaryContextIDs:     []string{"ctx-a"},
				DocstringAccuracy:     core.DocstringAccuracyAccurate,
				DocstringCompleteness: core.DocstringCompletenessComplete,
				ImportantComments:     []core.ImportantComment{{Type: core.ImportantCommentTodo, Text: "later"}},
				ImportantCommentTypes: []string{"todo"},
				Enriched:              true,
				EnrichedAt:            now,
				EnrichmentModel:       core.EnrichmentModel{Provider: "openai", Model: "gpt-test"},
				EnrichmentRunID:       "run-enrich",
			},
			{
				SourceID:              "github.com/acme/source",
				ArtifactRef:           ref,
				ID:                    ids.packageID,
				NodeType:              core.EnrichmentNodePackage,
				VersionStart:          4,
				Summary:               "Package summary",
				SummaryEmbedding:      []float32{7, 8},
				ContentEmbedding:      []float32{9, 10},
				DocstringAccuracy:     core.DocstringAccuracyPartiallyAccurate,
				DocstringCompleteness: core.DocstringCompletenessPartial,
				Enriched:              true,
				EnrichedAt:            now,
				EnrichmentModel:       core.EnrichmentModel{Provider: "openai", Model: "gpt-test"},
				EnrichmentRunID:       "run-enrich",
			},
			{
				SourceID:              "github.com/acme/source",
				ArtifactRef:           ref,
				ID:                    ids.projectID,
				NodeType:              core.EnrichmentNodeProject,
				VersionStart:          4,
				Summary:               "Project summary",
				SummaryEmbedding:      []float32{11, 12},
				ContentEmbedding:      []float32{13, 14},
				DocstringAccuracy:     core.DocstringAccuracyNotApplicable,
				DocstringCompleteness: core.DocstringCompletenessNotApplicable,
				Enriched:              true,
				EnrichedAt:            now,
				EnrichmentModel:       core.EnrichmentModel{Provider: "openai", Model: "gpt-test"},
				EnrichmentRunID:       "run-enrich",
			},
		}
		if err := storage.WriteEnrichment(ctx, updates); err != nil {
			t.Fatalf("WriteEnrichment: %v", err)
		}

		blockSnapshots, err := storage.LookupEnrichmentSnapshots(ctx, ref, []string{ids.funcBlockID}, 4, core.EnrichmentNodeBlock)
		if err != nil {
			t.Fatalf("LookupEnrichmentSnapshots(block): %v", err)
		}
		if snapshot := blockSnapshots[ids.funcBlockID]; snapshot.Summary != "Block summary" || len(snapshot.ImportantComments) != 1 || snapshot.EnrichmentRunID != "run-enrich" {
			t.Fatalf("block snapshot = %#v", snapshot)
		}
		packageSnapshots, err := storage.LookupEnrichmentSnapshots(ctx, ref, []string{ids.packageID}, 4, core.EnrichmentNodePackage)
		if err != nil {
			t.Fatalf("LookupEnrichmentSnapshots(package): %v", err)
		}
		if snapshot := packageSnapshots[ids.packageID]; snapshot.Summary != "Package summary" {
			t.Fatalf("package snapshot = %#v", snapshot)
		}
		projectSnapshots, err := storage.LookupEnrichmentSnapshots(ctx, ref, []string{ids.projectID}, 4, core.EnrichmentNodeProject)
		if err != nil {
			t.Fatalf("LookupEnrichmentSnapshots(project): %v", err)
		}
		if snapshot := projectSnapshots[ids.projectID]; snapshot.Summary != "Project summary" {
			t.Fatalf("project snapshot = %#v", snapshot)
		}
	})

	t.Run("ActivationRoundTrip", func(t *testing.T) {
		source := core.ArtifactRef{ArtifactID: "example.com/activation", Branch: "main"}
		target := core.ArtifactRef{ArtifactID: "example.com/activation", Branch: "dev"}
		batch, ids := seedStructuralBatch(source, "run-copy", 6, maxInt64Value)
		if err := storage.WriteStructural(ctx, batch); err != nil {
			t.Fatalf("WriteStructural: %v", err)
		}

		now := time.Now().UTC()
		metadata := core.ArtifactMetadata{
			SourceID:             "github.com/acme/source",
			SourceKind:           core.SourceKindGitRepo,
			SourceURL:            "https://github.com/acme/source.git",
			ArtifactRef:          source,
			ArtifactKind:         core.ArtifactKindGoModule,
			Language:             core.LanguageGo,
			ArtifactSubpath:      ".",
			CurrentSnapshot:      6,
			SnapshotLedger:       []core.SnapshotEntry{{VersionInt: 6, Commit: "c6", Timestamp: now.Unix()}},
			LastProcessedCommit:  "c6",
			TargetCommit:         "c6",
			LastProcessedTag:     "v0.6.0",
			ProcessedAt:          now,
			IngestVersion:        "test",
			SchemaRev:            "v1",
			EnrichmentModels:     `{"summary":"gpt-test"}`,
			EmbeddingModel:       "text-embedding-3-small",
			EnrichmentMode:       "full_enrichment",
			SummaryAvailable:     true,
			EmbeddingMode:        "content_docstring",
			EnrichmentStatus:     core.EnrichmentStatusComplete,
			EnrichmentStartedAt:  now,
			EnrichmentEndedAt:    now,
			LastStructuralCommit: "c6",
			LastEmbeddingCommit:  "c6",
			LastEnrichmentCommit: "c6",
			LatestTag:            "v0.6.0",
			LatestRelease:        "v0.6.0",
			ModuleVersion:        "v0.6.0",
			GitDescribe:          "v0.6.0",
		}
		if err := storage.UpsertArtifactMetadata(ctx, metadata); err != nil {
			t.Fatalf("UpsertArtifactMetadata: %v", err)
		}
		index := core.ArtifactIndex{
			SourceID:        metadata.SourceID,
			SourceKind:      metadata.SourceKind,
			SourceURL:       metadata.SourceURL,
			ArtifactID:      source.ArtifactID,
			ArtifactKind:    core.ArtifactKindGoModule,
			Language:        core.LanguageGo,
			ArtifactSubpath: ".",
			DefaultBranch:   source.Branch,
			UpdatedAt:       now,
			Branches: []core.ArtifactIndexBranch{{
				ArtifactRef:         source,
				CurrentSnapshot:     6,
				LastProcessedCommit: "c6",
				TargetCommit:        "c6",
				UpdatedAt:           now,
			}},
		}
		if err := storage.UpsertArtifactIndex(ctx, index); err != nil {
			t.Fatalf("UpsertArtifactIndex: %v", err)
		}

		loadedMetadata, ok, err := storage.LoadArtifactMetadata(ctx, source)
		if err != nil || !ok || loadedMetadata.ArtifactRef.String() != source.String() || loadedMetadata.SourceID != metadata.SourceID {
			t.Fatalf("LoadArtifactMetadata() = %#v, %v, %v", loadedMetadata, ok, err)
		}
		loadedIndex, ok, err := storage.LoadArtifactIndex(ctx, source.ArtifactID)
		if err != nil || !ok || loadedIndex.DefaultBranch != "main" || len(loadedIndex.Branches) != 1 {
			t.Fatalf("LoadArtifactIndex() = %#v, %v, %v", loadedIndex, ok, err)
		}

		if err := storage.ClearRunID(ctx, source, "run-copy"); err != nil {
			t.Fatalf("ClearRunID: %v", err)
		}
		runID := fetchScalar[string](t, client, fmt.Sprintf(`{
			q(func: eq(artifact_ref, %q)) @filter(type(code.Block) AND %s AND eq(id, %q)) {
				run_id
			}
		}`, source.String(), artifactBranchFilter(source), ids.funcBlockID), "run_id")
		if runID != "" {
			t.Fatalf("expected cleared run_id, got %q", runID)
		}

		if err := storage.CopyBranch(ctx, source, target); err != nil {
			t.Fatalf("CopyBranch: %v", err)
		}
		if count := countNodesForRef(t, client, target); count == 0 {
			t.Fatalf("expected copied target nodes")
		}

		if err := storage.DeleteBranch(ctx, target); err != nil {
			t.Fatalf("DeleteBranch: %v", err)
		}
		if count := countNodesForRef(t, client, target); count != 0 {
			t.Fatalf("DeleteBranch left %d target nodes", count)
		}

		if err := storage.DeleteArtifactIndex(ctx, source.ArtifactID); err != nil {
			t.Fatalf("DeleteArtifactIndex: %v", err)
		}
		if _, ok, err := storage.LoadArtifactIndex(ctx, source.ArtifactID); err != nil || ok {
			t.Fatalf("expected deleted artifact index, got ok=%v err=%v", ok, err)
		}
	})
}
