// Package dgraph provides tests for pure storage and enrichment helpers.
package dgraph

import (
	"encoding/json"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestStorageHelperFunctions verifies string-building and normalization helpers.
func TestStorageHelperFunctions(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	if got := artifactRefValue(ref); got != "example.com/mod@main" {
		t.Fatalf("artifactRefValue() = %q, want %q", got, "example.com/mod@main")
	}
	if got := sourceRefValue("example.com/source", "main"); got != "example.com/source@main" {
		t.Fatalf("sourceRefValue() = %q, want %q", got, "example.com/source@main")
	}
	if got := sourceRefValue("example.com/source", ""); got != "example.com/source" {
		t.Fatalf("sourceRefValue() = %q, want %q", got, "example.com/source")
	}
	if got := artifactBranchFilter(ref); got != `eq(branch, "main")` {
		t.Fatalf("artifactBranchFilter() = %q", got)
	}
	if got := artifactBranchFilter(core.ArtifactRef{ArtifactID: "example.com/mod"}); got != "" {
		t.Fatalf("artifactBranchFilter(empty branch) = %q, want empty", got)
	}
	if got := joinFilterClauses("", " type(code.Block) ", "eq(id, \"x\")"); got != `type(code.Block) AND eq(id, "x")` {
		t.Fatalf("joinFilterClauses() = %q", got)
	}
	if got := formatFacets(true, true, 12, 3); got != " (async=true, deferred=true, line=12, col=3)" {
		t.Fatalf("formatFacets() = %q", got)
	}
	if got := formatPackageFacets("v1.2.3"); got != ` (module_version="v1.2.3")` {
		t.Fatalf("formatPackageFacets() = %q", got)
	}
	if got := sanitizeIDs([]string{" a ", "", "b"}); len(got) != 2 || got[0] != "a" || got[1] != "b" {
		t.Fatalf("sanitizeIDs() = %#v", got)
	}
	if got := uniqueStrings([]string{" a ", "a", "", "b", "b"}); len(got) != 2 || got[0] != "a" || got[1] != "b" {
		t.Fatalf("uniqueStrings() = %#v", got)
	}
	if got := buildFilePathFilter([]string{" a.go ", "", "b.go"}); got != `eq(file_path, "a.go") OR eq(file_path, "b.go")` {
		t.Fatalf("buildFilePathFilter() = %q", got)
	}
	if got := buildIDFilter([]string{"a", "b"}); got != `eq(id, "a") OR eq(id, "b")` {
		t.Fatalf("buildIDFilter() = %q", got)
	}
	if got := uidSubject("0x1"); got != "<0x1>" {
		t.Fatalf("uidSubject() = %q", got)
	}
	if got := uidSubject("<0x1>"); got != "<0x1>" {
		t.Fatalf("uidSubject(existing) = %q", got)
	}
	if got := chunkStrings([]string{"a", "b", "c"}, 2); len(got) != 2 || len(got[0]) != 2 || len(got[1]) != 1 {
		t.Fatalf("chunkStrings() = %#v", got)
	}
	if got := chunkStrings([]string{"a"}, 0); got != nil {
		t.Fatalf("chunkStrings(size=0) = %#v, want nil", got)
	}
}

// TestStorageWriterHelpers verifies N-Quad writer helpers emit stable output.
func TestStorageWriterHelpers(t *testing.T) {
	t.Parallel()

	var builder strings.Builder
	writeType(&builder, "_:n1", "code.Block")
	writeArtifactIdentity(&builder, "_:n1", core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"})
	writeString(&builder, "_:n1", "id", "block")
	writeStrings(&builder, "_:n1", "labels", []string{"a", "b"})
	writeInt(&builder, "_:n1", "version_start", 7)
	writeBool(&builder, "_:n1", "internal", true)
	writeTime(&builder, "_:n1", "enriched_at", time.Unix(10, 0).UTC())
	writeDeletePredicate(&builder, "<0x1>", "summary")
	if err := writeJSON(&builder, "_:n1", "payload", map[string]string{"k": "v"}); err != nil {
		t.Fatalf("writeJSON: %v", err)
	}
	if err := writeVector(&builder, "_:n1", "summary_embedding", []float32{1.5, 2.5}); err != nil {
		t.Fatalf("writeVector: %v", err)
	}
	got := builder.String()
	for _, want := range []string{
		`_:n1 <dgraph.type> "code.Block" .`,
		`_:n1 <artifact_ref> "example.com/mod@main" .`,
		`_:n1 <id> "block" .`,
		`_:n1 <labels> "a" .`,
		`_:n1 <version_start> "7" .`,
		`_:n1 <internal> "true" .`,
		`_:n1 <payload> "{\"k\":\"v\"}" .`,
		`_:n1 <summary_embedding> "[1.5,2.5]" .`,
		`<0x1> <summary> * .`,
	} {
		if !strings.Contains(got, want) {
			t.Fatalf("writer output missing %q in:\n%s", want, got)
		}
	}

	if err := writeJSON(&builder, "_:n1", "bad", make(chan int)); err == nil {
		t.Fatalf("expected writeJSON marshal failure")
	}
}

// TestCountHelpers verifies count-based ID filters honor zero/non-zero semantics.
func TestCountHelpers(t *testing.T) {
	t.Parallel()

	rowsWithCount := []struct {
		ID   string `json:"id"`
		Hits int64  `json:"hits"`
	}{
		{ID: "a", Hits: 1},
		{ID: " ", Hits: 2},
		{ID: "a", Hits: 3},
		{ID: "b", Hits: 0},
	}
	if got := idsWithCount(rowsWithCount); len(got) != 1 || got[0] != "a" {
		t.Fatalf("idsWithCount() = %#v", got)
	}

	rowsWithZero := []struct {
		ID    string `json:"id"`
		Count int64  `json:"count"`
	}{
		{ID: "a", Count: 0},
		{ID: " ", Count: 0},
		{ID: "a", Count: 0},
		{ID: "b", Count: 1},
	}
	if got := idsWithZero(rowsWithZero); len(got) != 1 || got[0] != "a" {
		t.Fatalf("idsWithZero() = %#v", got)
	}
}

// TestEnrichmentHelperFunctions verifies pure enrichment helper behavior.
func TestEnrichmentHelperFunctions(t *testing.T) {
	t.Parallel()

	if got, err := dgraphTypeForNode(core.EnrichmentNodeBlock); err != nil || got != "code.Block" {
		t.Fatalf("dgraphTypeForNode(block) = %q, %v", got, err)
	}
	if _, err := dgraphTypeForNode(core.EnrichmentNodeType("mystery")); err == nil {
		t.Fatalf("expected unknown node type error")
	}

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	query := buildEnrichmentQuery(ref, []string{"a", "", "b"}, 7, "code.Block", []string{"id", "summary"})
	for _, want := range []string{
		`func: eq(artifact_ref, "example.com/mod@main")`,
		`type(code.Block)`,
		`eq(branch, "main")`,
		`le(version_start, 7) AND ge(version_end, 7)`,
		`eq(id, "a") OR eq(id, "b")`,
		`summary`,
	} {
		if !strings.Contains(query, want) {
			t.Fatalf("buildEnrichmentQuery() missing %q in:\n%s", want, query)
		}
	}

	depsRaw, err := json.Marshal(map[string][]core.DependencyRelation{
		"fmt": {core.RelationCalls},
		"os":  {core.RelationReads},
	})
	if err != nil {
		t.Fatalf("json.Marshal dependency relations: %v", err)
	}
	keys, err := parseDependencyRelationKeys(string(depsRaw))
	if err != nil {
		t.Fatalf("parseDependencyRelationKeys: %v", err)
	}
	if len(keys) != 2 || keys[0] != "fmt" || keys[1] != "os" {
		t.Fatalf("parseDependencyRelationKeys() = %#v", keys)
	}
	if got, err := parseDependencyRelationKeys(""); err != nil || got != nil {
		t.Fatalf("parseDependencyRelationKeys(empty) = %#v, %v", got, err)
	}

	blockRaw := []byte(`{"nodes":[{"id":"block","block_kind":"func","parent_id":"pkg","receiver_type_id":"recv","scc_id":"scc","level":2,"go_version":"1.25.0","content":"func Block() {}","docstring":"block docs","external_docs":"{\"dep\":\"docs\"}","deps_project":["project/block"],"summary_context_ids":["project/block"],"summary_child_context_ids":["child-a"],"summary_dep_project_ids":["project/block"],"summary_dep_stdlib_ids":["fmt"],"summary_dep_third_party_ids":["github.com/acme/lib"],"deps_third_party_versions":"{\"github.com/acme/lib\":\"v1.2.3\"}","deps_stdlib_versions":"{\"fmt\":\"1.25.0\"}","dependency_relations_stdlib":"{\"fmt\":[\"calls\"]}","dependency_relations_third_party":"{\"github.com/acme/lib\":[\"calls\"]}","code.contains":[{"id":"child-a"},{"id":"child-b"}]}]}`)
	blockInputs, err := decodeBlockInputs(blockRaw, 11, map[string][]string{"block": {"child-a", "child-b"}})
	if err != nil {
		t.Fatalf("decodeBlockInputs: %v", err)
	}
	block := blockInputs["block"]
	if block.ID != "block" || block.VersionStart != 11 || block.GoVersion != "1.25.0" || len(block.ChildIDs) != 2 || len(block.ExternalDocs) != 1 || len(block.DepsStdlib) != 1 || len(block.DepsThirdParty) != 1 || block.DepsThirdPartyVersions["github.com/acme/lib"] != "v1.2.3" || len(block.SummaryContextIDs) != 1 || len(block.SummaryDepStdlibIDs) != 1 || len(block.SummaryDepThirdPartyIDs) != 1 {
		t.Fatalf("decodeBlockInputs() = %#v", block)
	}
	if _, err := decodeBlockInputs([]byte(`{"nodes":[{"id":"block","external_docs":"{"}]}`), 1, nil); err == nil {
		t.Fatalf("expected decodeBlockInputs external_docs error")
	}

	containerRaw := []byte(`{"nodes":[{"id":"pkg","parent_id":"project","summary_context_ids":["child","dep/pkg"],"summary_child_context_ids":["child"],"summary_dep_package_ids":["dep/pkg"],"go_version":"1.26.0","docstring":"pkg docs","deps_package":["dep/pkg"],"deps_package_versions":"{\"dep/pkg\":\"v2.0.0\"}","code.contains":[{"id":"child"}]}]}`)
	containerInputs, err := decodeContainerInputs(containerRaw, 5, core.EnrichmentNodePackage, map[string][]string{"pkg": {"child"}})
	if err != nil {
		t.Fatalf("decodeContainerInputs: %v", err)
	}
	container := containerInputs["pkg"]
	if container.ID != "pkg" || container.ParentID != "project" || container.GoVersion != "1.26.0" || len(container.ChildIDs) != 1 || len(container.DepsPackage) != 1 || container.DepsPackageVersions["dep/pkg"] != "v2.0.0" || container.NodeType != core.EnrichmentNodePackage || len(container.SummaryContextIDs) != 2 || len(container.SummaryChildContextIDs) != 1 || len(container.SummaryDepPackageIDs) != 1 {
		t.Fatalf("decodeContainerInputs() = %#v", container)
	}

	commentJSON, err := json.Marshal([]core.ImportantComment{{Type: core.ImportantCommentTodo, Text: "later"}})
	if err != nil {
		t.Fatalf("json.Marshal: %v", err)
	}
	snapshotRaw := []byte(`{"nodes":[{"id":"block","summary":"summary","summary_embedding":[1.25],"content_embedding":[2.5],"docstring_embedding":[3.75],"summary_context_ids":["ctx"],"docstring_accuracy":"accurate","docstring_completeness":"complete","important_comments":` + strconv.Quote(string(commentJSON)) + `,"important_comment_types":["todo"],"enriched":true,"enriched_at":"2026-03-17T00:00:00Z","enrichment_model":"{\"model\":\"gpt\"}","enrichment_run_id":"run-1"}]}`)
	snapshots, err := decodeSnapshots(snapshotRaw)
	if err != nil {
		t.Fatalf("decodeSnapshots: %v", err)
	}
	snapshot := snapshots["block"]
	if snapshot.ID != "block" || len(snapshot.SummaryEmbedding) != 1 || len(snapshot.ImportantComments) != 1 || snapshot.EnrichmentRunID != "run-1" {
		t.Fatalf("decodeSnapshots() = %#v", snapshot)
	}
	if _, err := decodeSnapshots([]byte(`{"nodes":[{"id":"block","important_comments":"{"}]}`)); err == nil {
		t.Fatalf("expected decodeSnapshots important_comments error")
	}

	uidQuery := buildUIDQuery(ref, []string{"a", "", "b"}, 9, "code.Block")
	for _, want := range []string{
		`func: eq(artifact_ref, "example.com/mod@main")`,
		`type(code.Block)`,
		`eq(branch, "main")`,
		`eq(id, "a") OR eq(id, "b")`,
		`uid`,
	} {
		if !strings.Contains(uidQuery, want) {
			t.Fatalf("buildUIDQuery() missing %q in:\n%s", want, uidQuery)
		}
	}

	if got := float64To32([]float64{1.5, 2.5}); len(got) != 2 || got[0] != float32(1.5) || got[1] != float32(2.5) {
		t.Fatalf("float64To32() = %#v", got)
	}
}
