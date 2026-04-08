// Package dgraph exercises the Dgraph storage adapter end to end and through its
// pure helper functions so coverage stays aligned with adapter complexity.
package dgraph

import (
	"context"
	"encoding/json"
	"net/url"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// testStorage provisions a storage adapter backed by the package's Dgraph test container.
func newCoverageStorage(t *testing.T) (context.Context, *Storage) {
	t.Helper()

	ctx, client := startDgraph(t)
	storage := &Storage{
		schema: loadSchema(t),
		client: client,
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("InstallSchema: %v", err)
	}
	t.Cleanup(func() {
		if err := storage.Close(); err != nil {
			t.Fatalf("Close: %v", err)
		}
	})
	return ctx, storage
}

// seedStructuralBatch returns a small structural graph that exercises package relationships.
func seedCoverageStructuralBatch(repoRef core.ArtifactRef, runID string) core.StructuralBatch {
	projectID := repoRef.ArtifactID + "/project"
	packageID := repoRef.ArtifactID + "/pkg"
	functionID := repoRef.ArtifactID + "/pkg/Example"
	typeID := repoRef.ArtifactID + "/pkg/Thing"
	return core.StructuralBatch{
		Projects: []core.Project{
			{
				ID:                     projectID,
				SourceID:               "github.com/example/source",
				SourceKind:             core.SourceKindGitRepo,
				ArtifactRef:            repoRef,
				ArtifactKind:           core.ArtifactKindGoModule,
				Language:               core.LanguageGo,
				CodeUnitKind:           core.CodeUnitKindProject,
				Version:                core.VersionInterval{Start: 1, End: maxInt64Value},
				IntroducedVersion:      1,
				IntroducedCommit:       "commit-1",
				DefinitionVersionStart: 1,
				DefinitionVersionEnd:   maxInt64Value,
				DefinitionCommitStart:  "commit-1",
				LatestCommit:           "commit-1",
				RunID:                  runID,
				GoVersion:              "go1.26.0",
				Docstring:              "project docs",
			},
		},
		Packages: []core.Package{
			{
				ID:                     packageID,
				ParentID:               projectID,
				SourceID:               "github.com/example/source",
				SourceKind:             core.SourceKindGitRepo,
				ArtifactRef:            repoRef,
				ArtifactKind:           core.ArtifactKindGoModule,
				Language:               core.LanguageGo,
				CodeUnitKind:           core.CodeUnitKindPackage,
				Version:                core.VersionInterval{Start: 1, End: maxInt64Value},
				IntroducedVersion:      1,
				IntroducedCommit:       "commit-1",
				DefinitionVersionStart: 1,
				DefinitionVersionEnd:   maxInt64Value,
				DefinitionCommitStart:  "commit-1",
				LatestCommit:           "commit-1",
				RunID:                  runID,
				Build:                  core.BuildLabels{Goos: []string{"darwin"}, Goarch: []string{"arm64"}, Tags: []string{"integration"}},
				ModulePath:             repoRef.ArtifactID,
				Docstring:              "package docs",
			},
		},
		Blocks: []core.Block{
			{
				ID:                            functionID,
				ParentID:                      packageID,
				SourceID:                      "github.com/example/source",
				SourceKind:                    core.SourceKindGitRepo,
				ArtifactRef:                   repoRef,
				ArtifactKind:                  core.ArtifactKindGoModule,
				Language:                      core.LanguageGo,
				CodeUnitKind:                  core.CodeUnitKindFunction,
				Version:                       core.VersionInterval{Start: 1, End: maxInt64Value},
				IntroducedVersion:             1,
				IntroducedCommit:              "commit-1",
				DefinitionVersionStart:        1,
				DefinitionVersionEnd:          maxInt64Value,
				DefinitionCommitStart:         "commit-1",
				LatestCommit:                  "commit-1",
				RunID:                         runID,
				Kind:                          core.BlockKindFunc,
				Visibility:                    core.VisibilityPublic,
				FilePath:                      "pkg/example.go",
				Content:                       "func Example() string { return \"ok\" }",
				Docstring:                     "Example returns ok.",
				SCCID:                         "scc-1",
				SCCSize:                       1,
				Level:                         1,
				DepsProject:                   []string{typeID},
				DepsThirdParty:                []string{"github.com/charmbracelet/log"},
				DepsStdlib:                    []string{"fmt"},
				DepsThirdPartyVersions:        map[string]string{"github.com/charmbracelet/log": "v0.4.0"},
				DepsStdlibVersions:            map[string]string{"fmt": "go1.26.0"},
				DependencyRelationsProject:    map[string][]core.DependencyRelation{typeID: {core.RelationUsesType}},
				DependencyRelationsThirdParty: map[string][]core.DependencyRelation{"github.com/charmbracelet/log": {core.RelationCalls}},
				DependencyRelationsStdlib:     map[string][]core.DependencyRelation{"fmt": {core.RelationCalls}},
				ExternalDocs:                  map[string]string{"fmt": "fmt package docs"},
			},
			{
				ID:                            typeID,
				ParentID:                      packageID,
				SourceID:                      "github.com/example/source",
				SourceKind:                    core.SourceKindGitRepo,
				ArtifactRef:                   repoRef,
				ArtifactKind:                  core.ArtifactKindGoModule,
				Language:                      core.LanguageGo,
				CodeUnitKind:                  core.CodeUnitKindStruct,
				Version:                       core.VersionInterval{Start: 1, End: maxInt64Value},
				IntroducedVersion:             1,
				IntroducedCommit:              "commit-1",
				DefinitionVersionStart:        1,
				DefinitionVersionEnd:          maxInt64Value,
				DefinitionCommitStart:         "commit-1",
				LatestCommit:                  "commit-1",
				RunID:                         runID,
				Kind:                          core.BlockKindStruct,
				Visibility:                    core.VisibilityPublic,
				FilePath:                      "pkg/types.go",
				Content:                       "type Thing struct{}",
				Docstring:                     "Thing is a test struct.",
				SCCID:                         "scc-2",
				SCCSize:                       1,
				Level:                         2,
				DependencyRelationsProject:    map[string][]core.DependencyRelation{},
				DependencyRelationsThirdParty: map[string][]core.DependencyRelation{},
				DependencyRelationsStdlib:     map[string][]core.DependencyRelation{},
				ExternalDocs:                  map[string]string{},
			},
		},
		ContainsEdges: []core.ContainsEdge{
			{ParentID: projectID, ChildID: packageID},
			{ParentID: packageID, ChildID: functionID},
			{ParentID: packageID, ChildID: typeID},
			{ParentID: functionID, ChildID: typeID},
		},
		BlockDependencies: []core.DependencyEdge{
			{FromID: functionID, ToID: typeID, Async: true, Line: 7, Column: 2},
		},
	}
}

// assertIDs compares slices while preserving user-meaningful order.
func assertIDs(t *testing.T, got []string, want ...string) {
	t.Helper()
	if len(got) != len(want) {
		t.Fatalf("len(ids) = %d, want %d (%v)", len(got), len(want), got)
	}
	for i := range want {
		if got[i] != want[i] {
			t.Fatalf("ids[%d] = %q, want %q (all=%v)", i, got[i], want[i], got)
		}
	}
}

// TestClientHelpers validates nil-client guards and connection-string parsing.
func TestClientHelpers(t *testing.T) {
	t.Parallel()

	if _, err := Open(""); err == nil {
		t.Fatalf("Open with empty address should fail")
	}
	if _, err := Open("http://localhost:9080"); err == nil {
		t.Fatalf("Open with non-dgraph scheme should fail")
	}
	if _, err := Open("dgraph://localhost"); err == nil {
		t.Fatalf("Open without port should fail")
	}

	parsed, err := url.Parse("dgraph://localhost:9080?sslmode=require&namespace=42")
	if err != nil {
		t.Fatalf("url.Parse: %v", err)
	}
	if _, err := buildClientOptions(parsed); err != nil {
		t.Fatalf("buildClientOptions(require): %v", err)
	}

	parsed, err = url.Parse("dgraph://user:pass@localhost:9080?apikey=a&bearertoken=b")
	if err != nil {
		t.Fatalf("url.Parse conflicting auth: %v", err)
	}
	if _, err := buildClientOptions(parsed); err == nil {
		t.Fatalf("buildClientOptions should reject conflicting auth")
	}

	parsed, err = url.Parse("dgraph://user@localhost:9080")
	if err != nil {
		t.Fatalf("url.Parse incomplete acl: %v", err)
	}
	if _, err := buildClientOptions(parsed); err == nil {
		t.Fatalf("buildClientOptions should reject incomplete acl credentials")
	}

	parsed, err = url.Parse("dgraph://localhost:9080?sslmode=bogus")
	if err != nil {
		t.Fatalf("url.Parse ssl: %v", err)
	}
	if _, err := buildClientOptions(parsed); err == nil {
		t.Fatalf("buildClientOptions should reject invalid sslmode")
	}

	parsed, err = url.Parse("dgraph://localhost:9080?namespace=bad")
	if err != nil {
		t.Fatalf("url.Parse namespace: %v", err)
	}
	if _, err := buildClientOptions(parsed); err == nil {
		t.Fatalf("buildClientOptions should reject invalid namespace")
	}

	var client *Client
	if err := client.Close(); err != nil {
		t.Fatalf("nil Close: %v", err)
	}
	if err := client.SetSchema(context.Background(), "type Example {}"); err == nil {
		t.Fatalf("nil SetSchema should fail")
	}
	if _, err := client.Query(context.Background(), "{}"); err == nil {
		t.Fatalf("nil Query should fail")
	}
	if _, err := client.QueryWithVars(context.Background(), "{}", map[string]string{"$id": "x"}); err == nil {
		t.Fatalf("nil QueryWithVars should fail")
	}
	if err := client.MutateNQuads(context.Background(), "_:n <id> \"x\" ."); err == nil {
		t.Fatalf("nil MutateNQuads should fail")
	}
	if err := client.DeleteNQuads(context.Background(), "_:n <id> \"x\" ."); err == nil {
		t.Fatalf("nil DeleteNQuads should fail")
	}
}

// TestStoragePureHelpers covers helper functions that shape DQL and RDF payloads.
func TestStoragePureHelpers(t *testing.T) {
	t.Parallel()

	if got := artifactRefValue(core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}); got != "example.com/mod@main" {
		t.Fatalf("artifactRefValue() = %q", got)
	}
	if got := sourceRefValue("github.com/example/source", "main"); got != "github.com/example/source@main" {
		t.Fatalf("sourceRefValue() = %q", got)
	}
	if got := artifactBranchFilter(core.ArtifactRef{}); got != "" {
		t.Fatalf("artifactBranchFilter(empty) = %q", got)
	}
	if got := artifactBranchFilter(core.ArtifactRef{Branch: "dev"}); got != `eq(branch, "dev")` {
		t.Fatalf("artifactBranchFilter(branch) = %q", got)
	}
	if got := joinFilterClauses("type(code.Block)", "", "eq(branch, \"main\")"); got != `type(code.Block) AND eq(branch, "main")` {
		t.Fatalf("joinFilterClauses() = %q", got)
	}

	builder := &strings.Builder{}
	writeType(builder, "_:n1", "code.Block")
	writeArtifactIdentity(builder, "_:n1", core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"})
	writeString(builder, "_:n1", "id", "block")
	writeStrings(builder, "_:n1", "tag", []string{"a", "", "b"})
	if err := writeJSON(builder, "_:n1", "external_docs", map[string]string{"fmt": "docs"}); err != nil {
		t.Fatalf("writeJSON(map): %v", err)
	}
	if err := writeJSON(builder, "_:n1", "relations", map[string][]core.DependencyRelation{"fmt": {core.RelationCalls}}); err != nil {
		t.Fatalf("writeJSON(relations): %v", err)
	}
	writeInt(builder, "_:n1", "version_start", 1)
	writeBool(builder, "_:n1", "internal", true)
	if got := builder.String(); !strings.Contains(got, `<artifact_ref> "example.com/mod@main"`) || !strings.Contains(got, `<version_start> "1"`) {
		t.Fatalf("builder output missing expected triples: %s", got)
	}
	if err := writeJSON(builder, "_:n1", "noop", map[string]string{}); err != nil {
		t.Fatalf("writeJSON(empty map) = %v", err)
	}

	if got := formatFacets(true, true, 7, 3); got != " (async=true, deferred=true, line=7, col=3)" {
		t.Fatalf("formatFacets() = %q", got)
	}
	if got := formatPackageFacets("v1.2.3"); got != ` (module_version="v1.2.3")` {
		t.Fatalf("formatPackageFacets() = %q", got)
	}
	assertIDs(t, sanitizeIDs([]string{" a ", "", "b"}), "a", "b")
	assertIDs(t, uniqueStrings([]string{" a ", "a", "", "b", "b"}), "a", "b")
	if got := chunkStrings([]string{"a", "b", "c"}, 2); len(got) != 2 || len(got[1]) != 1 {
		t.Fatalf("chunkStrings() = %#v", got)
	}
	if got := buildFilePathFilter([]string{"a.go", "", "b.go"}); got != `eq(file_path, "a.go") OR eq(file_path, "b.go")` {
		t.Fatalf("buildFilePathFilter() = %q", got)
	}
	if got := buildIDFilter([]string{"a", "b"}); got != `eq(id, "a") OR eq(id, "b")` {
		t.Fatalf("buildIDFilter() = %q", got)
	}
	if got := uidSubject("0x1"); got != "<0x1>" {
		t.Fatalf("uidSubject() = %q", got)
	}
	if got := uidSubject("<0x2>"); got != "<0x2>" {
		t.Fatalf("uidSubject(wrapped) = %q", got)
	}

	rowsWithHits := []struct {
		ID   string `json:"id"`
		Hits int64  `json:"hits"`
	}{
		{ID: "a", Hits: 1},
		{ID: "a", Hits: 2},
		{ID: "b", Hits: 0},
	}
	assertIDs(t, idsWithCount(rowsWithHits), "a")
	rowsWithZero := []struct {
		ID    string `json:"id"`
		Count int64  `json:"count"`
	}{
		{ID: "a", Count: 0},
		{ID: "b", Count: 1},
		{ID: "a", Count: 0},
	}
	assertIDs(t, idsWithZero(rowsWithZero), "a")
}

// TestEnrichmentPureHelpers validates enrichment query construction and snapshot decoding.
func TestEnrichmentPureHelpers(t *testing.T) {
	t.Parallel()

	if got, err := dgraphTypeForNode(core.EnrichmentNodeBlock); err != nil || got != "code.Block" {
		t.Fatalf("dgraphTypeForNode(block) = %q, %v", got, err)
	}
	if _, err := dgraphTypeForNode("unknown"); err == nil {
		t.Fatalf("dgraphTypeForNode should reject unknown types")
	}

	query := buildEnrichmentQuery(
		core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"},
		[]string{"block-a", "", "block-b"},
		3,
		"code.Block",
		[]string{"id", "content"},
	)
	if !strings.Contains(query, `eq(artifact_ref, "example.com/mod@main")`) || !strings.Contains(query, `le(version_start, 3) AND ge(version_end, 3)`) {
		t.Fatalf("buildEnrichmentQuery() missing scope: %s", query)
	}
	uidQuery := buildUIDQuery(core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}, []string{"a", "b"}, 4, "code.Block")
	if !strings.Contains(uidQuery, `eq(id, "a") OR eq(id, "b")`) {
		t.Fatalf("buildUIDQuery() missing ids: %s", uidQuery)
	}

	depsRaw, err := json.Marshal(map[string][]core.DependencyRelation{
		"fmt":            {core.RelationCalls},
		"github.com/x/y": {core.RelationCalls},
	})
	if err != nil {
		t.Fatalf("json.Marshal dependency relations: %v", err)
	}
	deps, err := parseDependencyRelationKeys(string(depsRaw))
	if err != nil {
		t.Fatalf("parseDependencyRelationKeys: %v", err)
	}
	assertIDs(t, deps, "fmt", "github.com/x/y")
	if _, err := parseDependencyRelationKeys("{"); err == nil {
		t.Fatalf("parseDependencyRelationKeys should fail on bad json")
	}

	rawBlock := []byte(`{
		"nodes": [{
			"id": "block-a",
			"block_kind": "func",
			"parent_id": "pkg",
			"receiver_type_id": "recv",
			"scc_id": "scc",
			"level": 2,
			"go_version": "1.26.0",
			"content": "func Example() {}",
			"docstring": "docs",
			"external_docs": "{\"fmt\":\"fmt docs\"}",
			"deps_project": ["dep"],
			"summary_context_ids": ["dep"],
			"summary_child_context_ids": ["child"],
			"summary_dep_project_ids": ["dep"],
			"summary_dep_stdlib_ids": ["fmt"],
			"summary_dep_third_party_ids": ["github.com/charmbracelet/log"],
			"deps_third_party_versions": "{\"github.com/charmbracelet/log\":\"v1.2.3\"}",
			"deps_stdlib_versions": "{\"fmt\":\"1.26.0\"}",
			"dependency_relations_stdlib": "{\"fmt\":[\"calls\"]}",
			"dependency_relations_third_party": "{\"github.com/charmbracelet/log\":[\"calls\"]}",
			"code.contains": [{"id":"child"}]
		}]
	}`)
	blockInputs, err := decodeBlockInputs(rawBlock, 8, map[string][]string{"block-a": {"child"}})
	if err != nil {
		t.Fatalf("decodeBlockInputs: %v", err)
	}
	blockInput := blockInputs["block-a"]
	if blockInput.VersionStart != 8 || blockInput.GoVersion != "1.26.0" || blockInput.ExternalDocs["fmt"] != "fmt docs" || blockInput.DepsThirdPartyVersions["github.com/charmbracelet/log"] != "v1.2.3" || len(blockInput.SummaryDepStdlibIDs) != 1 || len(blockInput.SummaryDepThirdPartyIDs) != 1 {
		t.Fatalf("decodeBlockInputs() = %+v", blockInput)
	}
	assertIDs(t, blockInput.ChildIDs, "child")
	assertIDs(t, blockInput.DepsStdlib, "fmt")
	assertIDs(t, blockInput.DepsThirdParty, "github.com/charmbracelet/log")

	rawContainer := []byte(`{"nodes":[{"id":"pkg","parent_id":"proj","summary_context_ids":["child","dep/pkg"],"summary_child_context_ids":["child"],"summary_dep_package_ids":["dep/pkg"],"go_version":"1.26.0","docstring":"docs","deps_package_versions":"{\"dep/pkg\":\"v2.1.0\"}","code.contains":[{"id":"child"}]}]}`)
	containerInputs, err := decodeContainerInputs(rawContainer, 5, core.EnrichmentNodePackage, map[string][]string{"pkg": {"child"}})
	if err != nil {
		t.Fatalf("decodeContainerInputs: %v", err)
	}
	container := containerInputs["pkg"]
	if container.ParentID != "proj" || container.VersionStart != 5 || container.GoVersion != "1.26.0" || container.DepsPackageVersions["dep/pkg"] != "v2.1.0" || len(container.SummaryDepPackageIDs) != 1 {
		t.Fatalf("decodeContainerInputs() = %+v", container)
	}
	assertIDs(t, container.ChildIDs, "child")

	rawSnapshots := []byte(`{
		"nodes": [{
			"id": "block-a",
			"summary": "summary",
			"summary_embedding": [1, 2],
			"content_embedding": [3, 4],
			"docstring_embedding": [5, 6],
			"summary_context_ids": ["ctx-1"],
			"docstring_accuracy": "accurate",
			"docstring_completeness": "complete",
			"important_comments": "[{\"type\":\"todo\",\"text\":\"todo\"}]",
			"important_comment_types": ["todo"],
			"enriched": true,
			"enriched_at": "2026-03-17T00:00:00Z",
			"enrichment_model": "{\"model\":\"gpt\"}",
			"enrichment_run_id": "run-1"
		}]
	}`)
	snapshots, err := decodeSnapshots(rawSnapshots)
	if err != nil {
		t.Fatalf("decodeSnapshots: %v", err)
	}
	snapshot := snapshots["block-a"]
	if snapshot.Summary != "summary" || len(snapshot.SummaryEmbedding) != 2 || snapshot.EnrichmentRunID != "run-1" {
		t.Fatalf("decodeSnapshots() = %+v", snapshot)
	}

	builder := &strings.Builder{}
	if err := writeVector(builder, "_:n1", "summary_embedding", []float32{1, 2}); err != nil {
		t.Fatalf("writeVector: %v", err)
	}
	writeTime(builder, "_:n1", "enriched_at", time.Date(2026, 3, 17, 0, 0, 0, 0, time.UTC))
	writeDeletePredicate(builder, "_:n1", "summary_context_ids")
	if got := builder.String(); !strings.Contains(got, `<summary_embedding> "[1,2]"`) || !strings.Contains(got, `<summary_context_ids> *`) {
		t.Fatalf("builder output missing enrichment helpers: %s", got)
	}
	if got := float64To32([]float64{1.5, 2.5}); len(got) != 2 || got[0] != float32(1.5) {
		t.Fatalf("float64To32() = %#v", got)
	}
}

// TestStorageActivationRoundTrip verifies metadata and index lifecycle behavior against a live Dgraph.
func TestStorageActivationRoundTrip(t *testing.T) {
	ctx, storage := newCoverageStorage(t)

	repoRef := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	metadata := core.ArtifactMetadata{
		SourceID:             "github.com/example/source",
		SourceKind:           core.SourceKindGitRepo,
		SourceURL:            "https://github.com/example/source.git",
		ArtifactRef:          repoRef,
		ArtifactKind:         core.ArtifactKindGoModule,
		Language:             core.LanguageGo,
		ArtifactSubpath:      "subdir",
		CurrentSnapshot:      7,
		SnapshotLedger:       []core.SnapshotEntry{{VersionInt: 3, Commit: "a", Timestamp: 10}, {VersionInt: 7, Commit: "b", Timestamp: 11}},
		IngestSnapshot:       8,
		IngestSnapshotLedger: []core.SnapshotEntry{{VersionInt: 5, Commit: "c", Timestamp: 12}, {VersionInt: 8, Commit: "d", Timestamp: 13}},
		LastProcessedCommit:  "deadbeef",
		TargetCommit:         "feedface",
		LastProcessedTag:     "v1.2.3",
		LastStructuralCommit: "struct-commit",
		LastEmbeddingCommit:  "embed-commit",
		LastEnrichmentCommit: "enrich-commit",
		LatestTag:            "v1.2.4",
		LatestRelease:        "v1.2.4",
		ModuleVersion:        "v1.2.4",
		GitDescribe:          "v1.2.4-0-gdeadbeef",
		ProcessedAt:          time.Date(2026, 3, 17, 0, 0, 0, 0, time.UTC),
		IngestVersion:        "ingest-v1",
		SchemaRev:            "schema-v1",
		EnrichmentModels:     `{"summary":"gpt-5-mini"}`,
		EmbeddingModel:       "text-embedding-3-large",
		EnrichmentMode:       "full_enrichment",
		SummaryAvailable:     true,
		EmbeddingMode:        "chunk_average",
		EnrichmentStatus:     core.EnrichmentStatusComplete,
		EnrichmentError:      "",
		EnrichmentStartedAt:  time.Date(2026, 3, 16, 23, 0, 0, 0, time.UTC),
		EnrichmentEndedAt:    time.Date(2026, 3, 16, 23, 5, 0, 0, time.UTC),
	}
	if err := storage.UpsertArtifactMetadata(ctx, metadata); err != nil {
		t.Fatalf("UpsertArtifactMetadata: %v", err)
	}
	loadedMetadata, ok, err := storage.LoadArtifactMetadata(ctx, repoRef)
	if err != nil {
		t.Fatalf("LoadArtifactMetadata: %v", err)
	}
	if !ok {
		t.Fatalf("LoadArtifactMetadata should find inserted metadata")
	}
	if loadedMetadata.ArtifactRef != repoRef || loadedMetadata.IngestSnapshot != 8 || loadedMetadata.EmbeddingMode != "chunk_average" {
		t.Fatalf("loaded metadata = %+v", loadedMetadata)
	}

	previous, err := storage.PreviousSnapshot(ctx, repoRef, 9)
	if err != nil {
		t.Fatalf("PreviousSnapshot: %v", err)
	}
	if previous != 8 {
		t.Fatalf("PreviousSnapshot() = %d, want 8", previous)
	}

	index := core.ArtifactIndex{
		SourceID:        metadata.SourceID,
		SourceKind:      metadata.SourceKind,
		SourceURL:       metadata.SourceURL,
		ArtifactID:      repoRef.ArtifactID,
		ArtifactKind:    metadata.ArtifactKind,
		Language:        metadata.Language,
		ArtifactSubpath: metadata.ArtifactSubpath,
		DefaultBranch:   "main",
		UpdatedAt:       time.Date(2026, 3, 17, 1, 0, 0, 0, time.UTC),
		Branches: []core.ArtifactIndexBranch{
			{ArtifactRef: repoRef, CurrentSnapshot: 7, LastProcessedCommit: "deadbeef", TargetCommit: "feedface", UpdatedAt: time.Date(2026, 3, 17, 1, 0, 0, 0, time.UTC)},
		},
	}
	if err := storage.UpsertArtifactIndex(ctx, index); err != nil {
		t.Fatalf("UpsertArtifactIndex: %v", err)
	}
	loadedIndex, ok, err := storage.LoadArtifactIndex(ctx, repoRef.ArtifactID)
	if err != nil {
		t.Fatalf("LoadArtifactIndex: %v", err)
	}
	if !ok {
		t.Fatalf("LoadArtifactIndex should find inserted index")
	}
	if loadedIndex.ArtifactID != repoRef.ArtifactID || loadedIndex.DefaultBranch != "main" || len(loadedIndex.Branches) != 1 {
		t.Fatalf("loaded index = %+v", loadedIndex)
	}

	if err := storage.DeleteArtifactIndex(ctx, repoRef.ArtifactID); err != nil {
		t.Fatalf("DeleteArtifactIndex: %v", err)
	}
	if _, ok, err := storage.LoadArtifactIndex(ctx, repoRef.ArtifactID); err != nil || ok {
		t.Fatalf("LoadArtifactIndex after delete = ok:%v err:%v", ok, err)
	}
}

// TestStorageStructuralAndEnrichmentLifecycle verifies structural writes, closures, and enrichment round-trips.
func TestStorageStructuralAndEnrichmentLifecycle(t *testing.T) {
	ctx, storage := newCoverageStorage(t)

	repoRef := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	batch := seedCoverageStructuralBatch(repoRef, "run-1")
	if err := storage.WriteStructural(ctx, batch); err != nil {
		t.Fatalf("WriteStructural: %v", err)
	}

	if _, err := storage.Query(ctx, `{ q(func: eq(artifact_ref, "example.com/mod@main")) { id } }`, nil); err != nil {
		t.Fatalf("Query: %v", err)
	}

	projects, err := storage.LookupProjects(ctx, repoRef, []string{"example.com/mod/project"})
	if err != nil {
		t.Fatalf("LookupProjects: %v", err)
	}
	if projects["example.com/mod/project"].IntroducedVersion != 1 {
		t.Fatalf("LookupProjects() = %+v", projects)
	}
	packages, err := storage.LookupPackages(ctx, repoRef, []string{"example.com/mod/pkg"})
	if err != nil {
		t.Fatalf("LookupPackages: %v", err)
	}
	if packages["example.com/mod/pkg"].DefinitionVersionStart != 1 {
		t.Fatalf("LookupPackages() = %+v", packages)
	}
	blocks, err := storage.LookupBlocks(ctx, repoRef, []string{"example.com/mod/pkg/Example", "example.com/mod/pkg/Thing"})
	if err != nil {
		t.Fatalf("LookupBlocks: %v", err)
	}
	if len(blocks) != 2 {
		t.Fatalf("LookupBlocks() len = %d", len(blocks))
	}
	introducedBlocks, err := storage.LookupBlocksIntroduced(ctx, repoRef, []string{"example.com/mod/pkg/Example", "example.com/mod/pkg/Thing"})
	if err != nil {
		t.Fatalf("LookupBlocksIntroduced: %v", err)
	}
	if introducedBlocks["example.com/mod/pkg/Thing"].IntroducedCommit != "commit-1" {
		t.Fatalf("LookupBlocksIntroduced() = %+v", introducedBlocks)
	}

	previous, err := storage.PreviousSnapshot(ctx, repoRef, 2)
	if err != nil {
		t.Fatalf("PreviousSnapshot data fallback: %v", err)
	}
	if previous != 1 {
		t.Fatalf("PreviousSnapshot(data) = %d, want 1", previous)
	}

	pathPackages, err := storage.PackageIDsForFilePaths(ctx, repoRef, []string{"pkg/example.go"})
	if err != nil {
		t.Fatalf("PackageIDsForFilePaths: %v", err)
	}
	assertIDs(t, pathPackages, "example.com/mod/pkg")

	projectIDs, err := storage.ProjectIDsForPackageIDs(ctx, repoRef, []string{"example.com/mod/pkg"})
	if err != nil {
		t.Fatalf("ProjectIDsForPackageIDs: %v", err)
	}
	assertIDs(t, projectIDs, "example.com/mod/project")

	if empty, err := storage.EmptyPackageIDs(ctx, repoRef, []string{"example.com/mod/pkg"}); err != nil || len(empty) != 0 {
		t.Fatalf("EmptyPackageIDs before close = %v, %v", empty, err)
	}

	if err := storage.CloseFilePathsDefinition(ctx, repoRef, []string{"pkg/example.go"}, 4, 4, "commit-def", 0); err != nil {
		t.Fatalf("CloseFilePathsDefinition: %v", err)
	}
	raw, err := storage.Query(ctx, `{
		q(func: eq(artifact_ref, "example.com/mod@main")) @filter(type(code.Block) AND eq(id, "example.com/mod/pkg/Example")) {
			definition_version_end
			definition_commit_end
		}
	}`, nil)
	if err != nil {
		t.Fatalf("Query definition closure: %v", err)
	}
	var definitionResult struct {
		Q []struct {
			DefinitionVersionEnd int64  `json:"definition_version_end"`
			DefinitionCommitEnd  string `json:"definition_commit_end"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &definitionResult); err != nil {
		t.Fatalf("json.Unmarshal definitionResult: %v", err)
	}
	if len(definitionResult.Q) != 1 || definitionResult.Q[0].DefinitionVersionEnd != 4 || definitionResult.Q[0].DefinitionCommitEnd != "commit-def" {
		t.Fatalf("definition closure result = %+v", definitionResult.Q)
	}

	if err := storage.CloseFilePaths(ctx, repoRef, []string{"pkg/types.go"}, 3, 3, 0); err != nil {
		t.Fatalf("CloseFilePaths: %v", err)
	}
	if err := storage.CloseBlocks(ctx, repoRef, []string{"example.com/mod/pkg/Example"}, 3, 3, 0, 0); err != nil {
		t.Fatalf("CloseBlocks: %v", err)
	}
	emptyPackages, err := storage.EmptyPackageIDs(ctx, repoRef, []string{"example.com/mod/pkg"})
	if err != nil {
		t.Fatalf("EmptyPackageIDs after close: %v", err)
	}
	assertIDs(t, emptyPackages, "example.com/mod/pkg")

	if err := storage.ClosePackagesDefinition(ctx, repoRef, []string{"example.com/mod/pkg"}, 6, 6, "pkg-def", 0, 0); err != nil {
		t.Fatalf("ClosePackagesDefinition: %v", err)
	}
	if err := storage.ClosePackages(ctx, repoRef, []string{"example.com/mod/pkg"}, 3, 3, 0, 0); err != nil {
		t.Fatalf("ClosePackages: %v", err)
	}
	emptyProjects, err := storage.EmptyProjectIDs(ctx, repoRef, []string{"example.com/mod/project"})
	if err != nil {
		t.Fatalf("EmptyProjectIDs: %v", err)
	}
	assertIDs(t, emptyProjects, "example.com/mod/project")

	if err := storage.CloseProjectsDefinition(ctx, repoRef, []string{"example.com/mod/project"}, 7, 7, "proj-def", 0, 0); err != nil {
		t.Fatalf("CloseProjectsDefinition: %v", err)
	}
	if err := storage.CloseProjects(ctx, repoRef, []string{"example.com/mod/project"}, 3, 3, 0, 0); err != nil {
		t.Fatalf("CloseProjects: %v", err)
	}

	repoRef = core.ArtifactRef{ArtifactID: "example.com/mod2", Branch: "main"}
	batch = seedCoverageStructuralBatch(repoRef, "run-2")
	if err := storage.WriteStructural(ctx, batch); err != nil {
		t.Fatalf("WriteStructural second batch: %v", err)
	}

	blockInputs, err := storage.LoadBlockEnrichmentInputs(ctx, repoRef, []string{"example.com/mod2/pkg/Example"}, 1)
	if err != nil {
		t.Fatalf("LoadBlockEnrichmentInputs: %v", err)
	}
	if got := blockInputs["example.com/mod2/pkg/Example"]; got.ParentID != "example.com/mod2/pkg" || got.ChildIDs[0] != "example.com/mod2/pkg/Thing" {
		t.Fatalf("LoadBlockEnrichmentInputs() = %+v", got)
	}
	packageInputs, err := storage.LoadPackageEnrichmentInputs(ctx, repoRef, []string{"example.com/mod2/pkg"}, 1)
	if err != nil {
		t.Fatalf("LoadPackageEnrichmentInputs: %v", err)
	}
	if len(packageInputs["example.com/mod2/pkg"].ChildIDs) != 2 {
		t.Fatalf("LoadPackageEnrichmentInputs() = %+v", packageInputs["example.com/mod2/pkg"])
	}
	projectInputs, err := storage.LoadProjectEnrichmentInputs(ctx, repoRef, []string{"example.com/mod2/project"}, 1)
	if err != nil {
		t.Fatalf("LoadProjectEnrichmentInputs: %v", err)
	}
	if len(projectInputs["example.com/mod2/project"].ChildIDs) != 1 {
		t.Fatalf("LoadProjectEnrichmentInputs() = %+v", projectInputs["example.com/mod2/project"])
	}

	updates := []core.EnrichmentUpdate{
		{
			SourceID:              "github.com/example/source",
			ArtifactRef:           repoRef,
			ID:                    "example.com/mod2/pkg/Example",
			NodeType:              core.EnrichmentNodeBlock,
			VersionStart:          1,
			Summary:               "Example summary",
			SummaryEmbedding:      []float32{1, 2},
			ContentEmbedding:      []float32{3, 4},
			DocstringEmbedding:    []float32{5, 6},
			SummaryContextIDs:     []string{"ctx-1"},
			DocstringAccuracy:     core.DocstringAccuracyAccurate,
			DocstringCompleteness: core.DocstringCompletenessComplete,
			ImportantComments:     []core.ImportantComment{{Type: core.ImportantCommentTodo, Text: "todo"}},
			ImportantCommentTypes: []string{"todo"},
			Enriched:              true,
			EnrichedAt:            time.Date(2026, 3, 17, 2, 0, 0, 0, time.UTC),
			EnrichmentModel:       core.EnrichmentModel{Provider: "openai", Interface: "api", Model: "gpt-5-mini"},
			EnrichmentRunID:       "enrich-1",
		},
		{
			SourceID:              "github.com/example/source",
			ArtifactRef:           repoRef,
			ID:                    "example.com/mod2/pkg",
			NodeType:              core.EnrichmentNodePackage,
			VersionStart:          1,
			Summary:               "Package summary",
			SummaryEmbedding:      []float32{1, 1},
			ContentEmbedding:      []float32{2, 2},
			DocstringEmbedding:    []float32{3, 3},
			DocstringAccuracy:     core.DocstringAccuracyAccurate,
			DocstringCompleteness: core.DocstringCompletenessComplete,
			Enriched:              true,
			EnrichedAt:            time.Date(2026, 3, 17, 2, 1, 0, 0, time.UTC),
			EnrichmentModel:       core.EnrichmentModel{Provider: "openai", Interface: "api", Model: "gpt-5-mini"},
			EnrichmentRunID:       "enrich-1",
		},
		{
			SourceID:              "github.com/example/source",
			ArtifactRef:           repoRef,
			ID:                    "example.com/mod2/project",
			NodeType:              core.EnrichmentNodeProject,
			VersionStart:          1,
			Summary:               "Project summary",
			SummaryEmbedding:      []float32{9, 9},
			ContentEmbedding:      []float32{8, 8},
			DocstringEmbedding:    []float32{7, 7},
			DocstringAccuracy:     core.DocstringAccuracyAccurate,
			DocstringCompleteness: core.DocstringCompletenessComplete,
			Enriched:              true,
			EnrichedAt:            time.Date(2026, 3, 17, 2, 2, 0, 0, time.UTC),
			EnrichmentModel:       core.EnrichmentModel{Provider: "openai", Interface: "api", Model: "gpt-5-mini"},
			EnrichmentRunID:       "enrich-1",
		},
	}
	if err := storage.WriteEnrichment(ctx, updates); err != nil {
		t.Fatalf("WriteEnrichment: %v", err)
	}
	snapshots, err := storage.LookupEnrichmentSnapshots(ctx, repoRef, []string{"example.com/mod2/pkg/Example"}, 1, core.EnrichmentNodeBlock)
	if err != nil {
		t.Fatalf("LookupEnrichmentSnapshots: %v", err)
	}
	if got := snapshots["example.com/mod2/pkg/Example"]; got.Summary != "Example summary" || got.EnrichmentRunID != "enrich-1" {
		t.Fatalf("LookupEnrichmentSnapshots() = %+v", got)
	}

	if err := storage.ClearRunID(ctx, repoRef, "run-2"); err != nil {
		t.Fatalf("ClearRunID: %v", err)
	}
	raw, err = storage.Query(ctx, `{
		q(func: eq(artifact_ref, "example.com/mod2@main")) @filter(eq(run_id, "run-2")) { uid }
	}`, nil)
	if err != nil {
		t.Fatalf("Query cleared run ids: %v", err)
	}
	var cleared struct {
		Q []struct {
			UID string `json:"uid"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &cleared); err != nil {
		t.Fatalf("json.Unmarshal cleared: %v", err)
	}
	if len(cleared.Q) != 0 {
		t.Fatalf("run ids should be cleared, got %+v", cleared.Q)
	}
}

// TestStorageBranchCopyAndDelete verifies branch cloning, branch deletion, and run deletion.
func TestStorageBranchCopyAndDelete(t *testing.T) {
	ctx, storage := newCoverageStorage(t)

	sourceRef := core.ArtifactRef{ArtifactID: "example.com/mod3", Branch: "main"}
	targetRef := core.ArtifactRef{ArtifactID: "example.com/mod3", Branch: "feature"}
	if err := storage.WriteStructural(ctx, seedCoverageStructuralBatch(sourceRef, "run-copy")); err != nil {
		t.Fatalf("WriteStructural: %v", err)
	}
	if err := storage.WriteEnrichment(ctx, []core.EnrichmentUpdate{{
		SourceID:              "github.com/example/source",
		ArtifactRef:           sourceRef,
		ID:                    "example.com/mod3/pkg/Example",
		NodeType:              core.EnrichmentNodeBlock,
		VersionStart:          1,
		Summary:               "copied summary",
		SummaryEmbedding:      []float32{1, 2},
		ContentEmbedding:      []float32{3, 4},
		DocstringEmbedding:    []float32{5, 6},
		DocstringAccuracy:     core.DocstringAccuracyAccurate,
		DocstringCompleteness: core.DocstringCompletenessComplete,
		Enriched:              true,
		EnrichedAt:            time.Date(2026, 3, 17, 3, 0, 0, 0, time.UTC),
		EnrichmentModel:       core.EnrichmentModel{Provider: "openai", Interface: "api", Model: "gpt-5-mini"},
		EnrichmentRunID:       "copy-enrich",
	}}); err != nil {
		t.Fatalf("WriteEnrichment: %v", err)
	}

	if err := storage.CopyBranch(ctx, sourceRef, targetRef); err != nil {
		t.Fatalf("CopyBranch: %v", err)
	}
	targetBlocks, err := storage.LookupBlocks(ctx, targetRef, []string{"example.com/mod3/pkg/Example"})
	if err != nil {
		t.Fatalf("LookupBlocks(target): %v", err)
	}
	if len(targetBlocks) != 1 {
		t.Fatalf("LookupBlocks(target) = %+v", targetBlocks)
	}
	targetSnapshots, err := storage.LookupEnrichmentSnapshots(ctx, targetRef, []string{"example.com/mod3/pkg/Example"}, 1, core.EnrichmentNodeBlock)
	if err != nil {
		t.Fatalf("LookupEnrichmentSnapshots(target): %v", err)
	}
	if targetSnapshots["example.com/mod3/pkg/Example"].Summary != "copied summary" {
		t.Fatalf("LookupEnrichmentSnapshots(target) = %+v", targetSnapshots["example.com/mod3/pkg/Example"])
	}

	if err := storage.DeleteBranch(ctx, targetRef); err != nil {
		t.Fatalf("DeleteBranch: %v", err)
	}
	if blocks, err := storage.LookupBlocks(ctx, targetRef, []string{"example.com/mod3/pkg/Example"}); err != nil || len(blocks) != 0 {
		t.Fatalf("LookupBlocks(target after delete) = %+v, %v", blocks, err)
	}

	deleteRunRef := core.ArtifactRef{ArtifactID: "example.com/mod4", Branch: "main"}
	if err := storage.WriteStructural(ctx, seedCoverageStructuralBatch(deleteRunRef, "run-delete")); err != nil {
		t.Fatalf("WriteStructural(delete run): %v", err)
	}
	if err := storage.DeleteRun(ctx, deleteRunRef, "run-delete"); err != nil {
		t.Fatalf("DeleteRun: %v", err)
	}
	if blocks, err := storage.LookupBlocks(ctx, deleteRunRef, []string{"example.com/mod4/pkg/Example"}); err != nil || len(blocks) != 0 {
		t.Fatalf("LookupBlocks(after DeleteRun) = %+v, %v", blocks, err)
	}
}
