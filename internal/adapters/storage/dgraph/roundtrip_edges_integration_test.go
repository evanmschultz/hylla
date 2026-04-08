// Package dgraph exercises structural edge resolution against a live Dgraph instance.
package dgraph

import (
	"fmt"
	"reflect"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestStorage_WriteStructural_ResolvesOmittedStructuralEndpoints verifies omitted current-snapshot endpoints still resolve for structural edges.
func TestStorage_WriteStructural_ResolvesOmittedStructuralEndpoints(t *testing.T) {
	ctx, client := startDgraph(t)
	storage := newRoundTripStorage(t, ctx, client)

	ref := core.ArtifactRef{ArtifactID: "github.com/acme/mod", Branch: "main"}
	if err := storage.WriteStructural(ctx, structuralFixtureBatch(ref, 1, "run-1")); err != nil {
		t.Fatalf("WriteStructural(v1): %v", err)
	}

	projectOldID := "project:" + ref.ArtifactID
	packageOldID := ref.ArtifactID + "/pkg"
	typeID := packageOldID + "/Thing"
	projectNewID := projectOldID + "/next"
	packageNewID := packageOldID + "/next"
	blockFromOmittedParentID := packageOldID + "/newThing"
	blockFromNewParentID := packageNewID + "/newThing"
	blockFromOmittedBlockParentID := typeID + "/childValue"

	batch := core.StructuralBatch{
		Projects: []core.Project{{
			ID:           projectNewID,
			SourceID:     "github.com/acme/source",
			SourceKind:   core.SourceKindGitRepo,
			ArtifactRef:  ref,
			ArtifactKind: core.ArtifactKindGoModule,
			Language:     core.LanguageGo,
			CodeUnitKind: core.CodeUnitKindProject,
			Version:      core.VersionInterval{Start: 2, End: maxInt64Value},
			LatestCommit: "c2",
			RunID:        "run-2",
			Docstring:    "Project docs next.",
		}},
		Packages: []core.Package{{
			ID:           packageNewID,
			ParentID:     projectNewID,
			SourceID:     "github.com/acme/source",
			SourceKind:   core.SourceKindGitRepo,
			ArtifactRef:  ref,
			ArtifactKind: core.ArtifactKindGoModule,
			Language:     core.LanguageGo,
			CodeUnitKind: core.CodeUnitKindPackage,
			Version:      core.VersionInterval{Start: 2, End: maxInt64Value},
			LatestCommit: "c2",
			RunID:        "run-2",
			ModulePath:   ref.ArtifactID,
			Docstring:    "Package docs next.",
		}},
		Blocks: []core.Block{
			{
				ID:             blockFromOmittedParentID,
				ParentID:       packageOldID,
				SourceID:       "github.com/acme/source",
				SourceKind:     core.SourceKindGitRepo,
				ArtifactRef:    ref,
				ArtifactKind:   core.ArtifactKindGoModule,
				Language:       core.LanguageGo,
				CodeUnitKind:   core.CodeUnitKindFunction,
				Version:        core.VersionInterval{Start: 2, End: maxInt64Value},
				Kind:           core.BlockKindFunc,
				Visibility:     core.VisibilityPublic,
				FilePath:       "pkg/new_thing.go",
				LatestCommit:   "c2",
				RunID:          "run-2",
				Content:        "func NewThing() {}",
				Docstring:      "NewThing docs.",
				DepsProject:    []string{typeID},
				DepsThirdParty: []string{"github.com/acme/lib"},
				DepsStdlib:     []string{"fmt"},
				Build:          core.BuildLabels{Goos: []string{"darwin"}, Goarch: []string{"arm64"}, Tags: []string{"integration"}},
				ExternalDocs:   map[string]string{"github.com/acme/lib": "Lib docs."},
			},
			{
				ID:           blockFromNewParentID,
				ParentID:     packageNewID,
				SourceID:     "github.com/acme/source",
				SourceKind:   core.SourceKindGitRepo,
				ArtifactRef:  ref,
				ArtifactKind: core.ArtifactKindGoModule,
				Language:     core.LanguageGo,
				CodeUnitKind: core.CodeUnitKindFunction,
				Version:      core.VersionInterval{Start: 2, End: maxInt64Value},
				Kind:         core.BlockKindFunc,
				Visibility:   core.VisibilityPublic,
				FilePath:     "pkg/new_child.go",
				LatestCommit: "c2",
				RunID:        "run-2",
				Content:      "func NewChild() {}",
				Docstring:    "NewChild docs.",
			},
			{
				ID:           blockFromOmittedBlockParentID,
				ParentID:     typeID,
				SourceID:     "github.com/acme/source",
				SourceKind:   core.SourceKindGitRepo,
				ArtifactRef:  ref,
				ArtifactKind: core.ArtifactKindGoModule,
				Language:     core.LanguageGo,
				CodeUnitKind: core.CodeUnitKindVariable,
				Version:      core.VersionInterval{Start: 2, End: maxInt64Value},
				Kind:         core.BlockKindVar,
				Visibility:   core.VisibilityPrivate,
				FilePath:     "pkg/new_child_value.go",
				LatestCommit: "c2",
				RunID:        "run-2",
				Content:      "var childValue = 1",
				Docstring:    "childValue docs.",
			},
		},
		ContainsEdges: []core.ContainsEdge{
			{ParentID: projectNewID, ChildID: packageOldID},
			{ParentID: projectNewID, ChildID: packageNewID},
			{ParentID: packageOldID, ChildID: blockFromOmittedParentID},
			{ParentID: packageNewID, ChildID: blockFromNewParentID},
			{ParentID: typeID, ChildID: blockFromOmittedBlockParentID},
		},
		BlockDependencies: []core.DependencyEdge{{
			FromID: blockFromOmittedParentID,
			ToID:   typeID,
			Line:   13,
			Column: 5,
		}},
		DefinesValueEdges: []core.DefinesValueEdge{{
			FromID: blockFromOmittedParentID,
			ToID:   typeID,
		}},
	}
	if err := storage.WriteStructural(ctx, batch); err != nil {
		t.Fatalf("WriteStructural(v2): %v", err)
	}

	projectToPackageCount := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 1)) {
			count: count(~code.contains @filter(eq(artifact_ref, %q) AND eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)))
		}
	}`, ref.String(), ref.Branch, packageOldID, ref.String(), ref.Branch, projectNewID))
	if projectToPackageCount != 1 {
		t.Fatalf("expected new project to link to existing package, got %d", projectToPackageCount)
	}

	packageToBlockCount := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)) {
			count: count(~code.contains @filter(eq(artifact_ref, %q) AND eq(branch, %q) AND eq(id, %q) AND eq(version_start, 1)))
		}
	}`, ref.String(), ref.Branch, blockFromOmittedParentID, ref.String(), ref.Branch, packageOldID))
	if packageToBlockCount != 1 {
		t.Fatalf("expected existing package to link to new block, got %d", packageToBlockCount)
	}

	inBatchCount := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)) {
			count: count(~code.contains @filter(eq(artifact_ref, %q) AND eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)))
		}
	}`, ref.String(), ref.Branch, blockFromNewParentID, ref.String(), ref.Branch, packageNewID))
	if inBatchCount != 1 {
		t.Fatalf("expected in-batch contains edge to remain intact, got %d", inBatchCount)
	}

	blockParentCount := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)) {
			count: count(~code.contains @filter(eq(artifact_ref, %q) AND eq(branch, %q) AND eq(id, %q) AND eq(version_start, 1)))
		}
	}`, ref.String(), ref.Branch, blockFromOmittedBlockParentID, ref.String(), ref.Branch, typeID))
	if blockParentCount != 1 {
		t.Fatalf("expected existing block parent to link to new child, got %d", blockParentCount)
	}

	depCount := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 1)) {
			count: count(~code.depends_on @filter(eq(artifact_ref, %q) AND eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)))
		}
	}`, ref.String(), ref.Branch, typeID, ref.String(), ref.Branch, blockFromOmittedParentID))
	if depCount != 1 {
		t.Fatalf("expected dependency edge to resolve to existing target, got %d", depCount)
	}

	definesCount := queryCount(t, client, fmt.Sprintf(`{
		q(func: eq(artifact_ref, %q)) @filter(eq(branch, %q) AND eq(id, %q) AND eq(version_start, 1)) {
			count: count(~code.defines_value_of @filter(eq(artifact_ref, %q) AND eq(branch, %q) AND eq(id, %q) AND eq(version_start, 2)))
		}
	}`, ref.String(), ref.Branch, typeID, ref.String(), ref.Branch, blockFromOmittedParentID))
	if definesCount != 1 {
		t.Fatalf("expected defines_value_of edge to resolve to existing target, got %d", definesCount)
	}
}

// TestStorage_LoadOpenStructuralBatch_LoadsOpenRowsAndEdges verifies materialization reads the current open structural world with outgoing edges.
func TestStorage_LoadOpenStructuralBatch_LoadsOpenRowsAndEdges(t *testing.T) {
	ctx, client := startDgraph(t)
	storage := newRoundTripStorage(t, ctx, client)

	ref := core.ArtifactRef{ArtifactID: "github.com/acme/open-batch", Branch: "main"}
	batch := structuralFixtureBatch(ref, 1, "run-open")
	if err := storage.WriteStructural(ctx, batch); err != nil {
		t.Fatalf("WriteStructural(v1): %v", err)
	}

	projectID := "project:" + ref.ArtifactID
	packageID := ref.ArtifactID + "/pkg"
	emptyPackageID := ref.ArtifactID + "/internal/empty"
	typeID := packageID + "/Thing"
	methodID := packageID + "/Thing.String"

	loaded, err := storage.LoadOpenStructuralBatch(ctx, ref, []string{typeID, methodID}, []string{packageID}, []string{projectID})
	if err != nil {
		t.Fatalf("LoadOpenStructuralBatch: %v", err)
	}

	if len(loaded.Projects) != 1 || loaded.Projects[0].ID != projectID {
		t.Fatalf("projects = %+v, want %q", loaded.Projects, projectID)
	}
	if loaded.Projects[0].TailSymbol != "open-batch" {
		t.Fatalf("project tail symbol = %q, want open-batch", loaded.Projects[0].TailSymbol)
	}
	if loaded.Projects[0].GoVersion != "1.26.1" {
		t.Fatalf("project go version = %q, want 1.26.1", loaded.Projects[0].GoVersion)
	}
	if !reflect.DeepEqual(loaded.Projects[0].SummaryContextIDs, []string{emptyPackageID, packageID}) {
		t.Fatalf("project summary_context_ids = %v, want [%s %s]", loaded.Projects[0].SummaryContextIDs, emptyPackageID, packageID)
	}
	if !reflect.DeepEqual(loaded.Projects[0].SummaryDepPackageIDs, []string{emptyPackageID}) {
		t.Fatalf("project summary_dep_package_ids = %v, want [%s]", loaded.Projects[0].SummaryDepPackageIDs, emptyPackageID)
	}
	if len(loaded.Packages) != 1 || loaded.Packages[0].ID != packageID {
		t.Fatalf("packages = %+v, want %q", loaded.Packages, packageID)
	}
	if loaded.Packages[0].TailSymbol != "pkg" {
		t.Fatalf("package tail symbol = %q, want pkg", loaded.Packages[0].TailSymbol)
	}
	if loaded.Packages[0].GoVersion != "1.26.1" {
		t.Fatalf("package go version = %q, want 1.26.1", loaded.Packages[0].GoVersion)
	}
	if !reflect.DeepEqual(loaded.Packages[0].SummaryDepPackageIDs, []string{emptyPackageID}) {
		t.Fatalf("package summary_dep_package_ids = %v, want [%s]", loaded.Packages[0].SummaryDepPackageIDs, emptyPackageID)
	}
	if len(loaded.Blocks) != 2 {
		t.Fatalf("blocks = %+v, want 2 rows", loaded.Blocks)
	}
	for _, block := range loaded.Blocks {
		if block.GoVersion != "1.26.1" {
			t.Fatalf("block %+v missing go version 1.26.1", block)
		}
		if block.ID == typeID && block.TailSymbol != "Thing" {
			t.Fatalf("type tail symbol = %q, want Thing", block.TailSymbol)
		}
		if block.ID == methodID && block.TailSymbol != "Thing.String" {
			t.Fatalf("method tail symbol = %q, want Thing.String", block.TailSymbol)
		}
		if block.ID == methodID {
			if !reflect.DeepEqual(block.SummaryContextIDs, []string{typeID}) {
				t.Fatalf("method summary_context_ids = %v, want [%s]", block.SummaryContextIDs, typeID)
			}
			if !reflect.DeepEqual(block.SummaryDepStdlibIDs, []string{"fmt"}) {
				t.Fatalf("method summary_dep_stdlib_ids = %v, want [fmt]", block.SummaryDepStdlibIDs)
			}
			if !reflect.DeepEqual(block.SummaryDepThirdPartyIDs, []string{"github.com/acme/lib"}) {
				t.Fatalf("method summary_dep_third_party_ids = %v, want [github.com/acme/lib]", block.SummaryDepThirdPartyIDs)
			}
		}
	}
	if len(loaded.ContainsEdges) != 4 {
		t.Fatalf("contains edges = %+v, want 4 outgoing edges", loaded.ContainsEdges)
	}
	if len(loaded.PackageDependencies) != 1 {
		t.Fatalf("package dependencies = %+v, want 1 outgoing edge", loaded.PackageDependencies)
	}
	if loaded.PackageDependencies[0].FromID != packageID || loaded.PackageDependencies[0].ToID != emptyPackageID {
		t.Fatalf("package dependency = %+v, want %q -> %q", loaded.PackageDependencies[0], packageID, emptyPackageID)
	}
	if loaded.PackageDependencies[0].ModuleVersion != "v1.2.3" {
		t.Fatalf("package dependency module version = %+v, want v1.2.3", loaded.PackageDependencies[0])
	}
	if len(loaded.BlockDependencies) != 1 {
		t.Fatalf("block dependencies = %+v, want 1 outgoing edge", loaded.BlockDependencies)
	}
	if loaded.BlockDependencies[0].FromID != methodID || loaded.BlockDependencies[0].ToID != typeID {
		t.Fatalf("block dependency = %+v, want %q -> %q", loaded.BlockDependencies[0], methodID, typeID)
	}
	if !loaded.BlockDependencies[0].Async || !loaded.BlockDependencies[0].Deferred || loaded.BlockDependencies[0].Line != 9 || loaded.BlockDependencies[0].Column != 3 {
		t.Fatalf("block dependency facets = %+v, want async=true deferred=true line=9 column=3", loaded.BlockDependencies[0])
	}
	if len(loaded.DefinesValueEdges) != 1 {
		t.Fatalf("defines_value_of edges = %+v, want 1 outgoing edge", loaded.DefinesValueEdges)
	}
	if loaded.DefinesValueEdges[0].FromID != methodID || loaded.DefinesValueEdges[0].ToID != typeID {
		t.Fatalf("defines_value_of edge = %+v, want %q -> %q", loaded.DefinesValueEdges[0], methodID, typeID)
	}
}
