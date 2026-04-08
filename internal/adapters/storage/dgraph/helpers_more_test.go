// Package dgraph exercises helper logic for the Dgraph storage adapter.
package dgraph

import (
	"context"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestNewStorage_ValidationTrimmed verifies storage construction rejects invalid input and trims values.
func TestNewStorage_ValidationTrimmed(t *testing.T) {
	t.Parallel()

	if _, err := NewStorage("", "type Example {}"); err == nil {
		t.Fatalf("expected empty address validation error")
	}

	storage, err := NewStorage("localhost:9080", "type Example {}")
	if err != nil {
		t.Fatalf("NewStorage: %v", err)
	}
	if storage.addr != "localhost:9080" {
		t.Fatalf("storage addr = %q, want localhost:9080", storage.addr)
	}
	if storage.schema != "type Example {}" {
		t.Fatalf("storage schema = %q, want canonical schema", storage.schema)
	}
}

// TestSchemaHelpers_Validation verifies schema helpers validate inputs and trim file contents.
func TestSchemaHelpers_Validation(t *testing.T) {
	t.Parallel()

	if _, err := NewSchemaInstaller(nil, "type Example {}"); err == nil {
		t.Fatalf("expected nil setter validation error")
	}
	if _, err := NewSchemaInstaller(schemaSetterFunc(func(context.Context, string) error { return nil }), ""); err == nil {
		t.Fatalf("expected empty schema validation error")
	}
	if _, err := LoadSchemaFile(""); err == nil {
		t.Fatalf("expected empty path validation error")
	}

	tmpDir := t.TempDir()
	schemaPath := filepath.Join(tmpDir, "schema.dql")
	if err := os.WriteFile(schemaPath, []byte("  type Example {}  "), 0o600); err != nil {
		t.Fatalf("write schema file: %v", err)
	}
	schema, err := LoadSchemaFile(schemaPath)
	if err != nil {
		t.Fatalf("LoadSchemaFile: %v", err)
	}
	if schema != "type Example {}" {
		t.Fatalf("LoadSchemaFile() = %q, want trimmed schema", schema)
	}
}

// TestBuildClientOptions_Validation verifies connection-string validation and supported option shapes.
func TestBuildClientOptions_Validation(t *testing.T) {
	t.Parallel()

	if _, err := buildClientOptions(nil); err == nil {
		t.Fatalf("expected nil parsed-url error")
	}

	tests := []struct {
		name    string
		rawURL  string
		wantErr string
	}{
		{
			name:    "conflicting auth",
			rawURL:  "dgraph://localhost:9080?apikey=a&bearertoken=b",
			wantErr: "both apikey and bearertoken",
		},
		{
			name:    "invalid ssl mode",
			rawURL:  "dgraph://localhost:9080?sslmode=bogus",
			wantErr: "invalid SSL mode",
		},
		{
			name:    "invalid namespace",
			rawURL:  "dgraph://localhost:9080?namespace=abc",
			wantErr: "invalid namespace ID",
		},
		{
			name:    "missing password",
			rawURL:  "dgraph://user@localhost:9080",
			wantErr: "both username and password must be provided",
		},
	}
	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()

			parsed, err := url.Parse(tc.rawURL)
			if err != nil {
				t.Fatalf("url.Parse: %v", err)
			}
			if _, err := buildClientOptions(parsed); err == nil || !strings.Contains(err.Error(), tc.wantErr) {
				t.Fatalf("buildClientOptions() error = %v, want substring %q", err, tc.wantErr)
			}
		})
	}

	for _, rawURL := range []string{
		"dgraph://localhost:9080",
		"dgraph://localhost:9080?sslmode=require&apikey=abc",
		"dgraph://user:pass@localhost:9080?sslmode=verify-ca&namespace=9",
	} {
		parsed, err := url.Parse(rawURL)
		if err != nil {
			t.Fatalf("url.Parse(%q): %v", rawURL, err)
		}
		if _, err := buildClientOptions(parsed); err != nil {
			t.Fatalf("buildClientOptions(%q): %v", rawURL, err)
		}
	}
}

// TestOpen_Validation verifies address parsing fails fast on malformed connection strings.
func TestOpen_Validation(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name    string
		addr    string
		wantErr string
	}{
		{name: "empty", addr: "", wantErr: "address is empty"},
		{name: "bad scheme", addr: "http://localhost:9080", wantErr: "invalid scheme"},
		{name: "missing port", addr: "dgraph://localhost", wantErr: "host must include port"},
	}
	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()

			if _, err := Open(tc.addr); err == nil || !strings.Contains(err.Error(), tc.wantErr) {
				t.Fatalf("Open(%q) error = %v, want substring %q", tc.addr, err, tc.wantErr)
			}
		})
	}
}

// TestStorageFormattingHelpers verifies structural helper functions emit canonical predicates and filters.
func TestStorageFormattingHelpers(t *testing.T) {
	t.Parallel()

	var builder strings.Builder
	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	writeType(&builder, "_:n1", "code.Block")
	writeArtifactIdentity(&builder, "_:n1", ref)
	writeString(&builder, "_:n1", "field", "value")
	writeStrings(&builder, "_:n1", "list", []string{"one", "two"})
	if err := writeJSON(&builder, "_:n1", "json", map[string]string{"k": "v"}); err != nil {
		t.Fatalf("writeJSON: %v", err)
	}
	writeInt(&builder, "_:n1", "version_start", 7)
	writeBool(&builder, "_:n1", "enriched", true)
	if err := writeVector(&builder, "_:n1", "summary_embedding", []float32{1.25, 2.5}); err != nil {
		t.Fatalf("writeVector: %v", err)
	}
	writeTime(&builder, "_:n1", "enriched_at", time.Unix(1700000000, 123).UTC())
	writeDeletePredicate(&builder, "<0x1>", "summary_context_ids")

	got := builder.String()
	for _, want := range []string{
		"_:n1 <dgraph.type> \"code.Block\" .",
		"_:n1 <artifact_id> \"example.com/mod\" .",
		"_:n1 <artifact_ref> \"example.com/mod@main\" .",
		"_:n1 <field> \"value\" .",
		"_:n1 <list> \"one\" .",
		"_:n1 <json> \"{\\\"k\\\":\\\"v\\\"}\" .",
		"_:n1 <version_start> \"7\" .",
		"_:n1 <enriched> \"true\" .",
		"_:n1 <summary_embedding> \"[1.25,2.5]\" .",
		"<0x1> <summary_context_ids> * .",
	} {
		if !strings.Contains(got, want) {
			t.Fatalf("formatted output missing %q in %q", want, got)
		}
	}

	if artifactRefValue(ref) != "example.com/mod@main" {
		t.Fatalf("artifactRefValue() mismatch")
	}
	if sourceRefValue("github.com/acme/source", "dev") != "github.com/acme/source@dev" {
		t.Fatalf("sourceRefValue() mismatch for branch")
	}
	if sourceRefValue("github.com/acme/source", "") != "github.com/acme/source" {
		t.Fatalf("sourceRefValue() mismatch for branchless source")
	}
	if artifactBranchFilter(ref) != `eq(branch, "main")` {
		t.Fatalf("artifactBranchFilter() mismatch")
	}
	if joinFilterClauses("", "eq(branch, \"main\")", "type(code.Block)") != `eq(branch, "main") AND type(code.Block)` {
		t.Fatalf("joinFilterClauses() mismatch")
	}
	if formatFacets(true, true, 4, 9) != " (async=true, deferred=true, line=4, col=9)" {
		t.Fatalf("formatFacets() mismatch")
	}
	if formatPackageFacets("v1.2.3") != ` (module_version="v1.2.3")` {
		t.Fatalf("formatPackageFacets() mismatch")
	}
	if buildFilePathFilter([]string{"", "a.go", "b.go"}) != `eq(file_path, "a.go") OR eq(file_path, "b.go")` {
		t.Fatalf("buildFilePathFilter() mismatch")
	}
	if buildIDFilter([]string{"one", "two"}) != `eq(id, "one") OR eq(id, "two")` {
		t.Fatalf("buildIDFilter() mismatch")
	}
	if uidSubject("0x9") != "<0x9>" || uidSubject("<0x8>") != "<0x8>" {
		t.Fatalf("uidSubject() mismatch")
	}
}

// TestStorageCollectionHelpers verifies slice-normalization helpers keep canonical ordering and filtering.
func TestStorageCollectionHelpers(t *testing.T) {
	t.Parallel()

	if got := sanitizeIDs([]string{" one ", "", "two"}); len(got) != 2 || got[0] != "one" || got[1] != "two" {
		t.Fatalf("sanitizeIDs() = %#v", got)
	}
	if got := uniqueStrings([]string{" one ", "two", "one", "", "two"}); len(got) != 2 || got[0] != "one" || got[1] != "two" {
		t.Fatalf("uniqueStrings() = %#v", got)
	}
	chunks := chunkStrings([]string{"a", "b", "c", "d", "e"}, 2)
	if len(chunks) != 3 || len(chunks[2]) != 1 || chunks[2][0] != "e" {
		t.Fatalf("chunkStrings() = %#v", chunks)
	}
	if chunkStrings([]string{"a"}, 0) != nil {
		t.Fatalf("chunkStrings() should return nil for zero size")
	}

	rowsWithCount := []struct {
		ID   string `json:"id"`
		Hits int64  `json:"hits"`
	}{
		{ID: "one", Hits: 2},
		{ID: "two", Hits: 0},
		{ID: "one", Hits: 1},
	}
	if got := idsWithCount(rowsWithCount); len(got) != 1 || got[0] != "one" {
		t.Fatalf("idsWithCount() = %#v", got)
	}

	rowsWithZero := []struct {
		ID    string `json:"id"`
		Count int64  `json:"count"`
	}{
		{ID: "one", Count: 0},
		{ID: "two", Count: 1},
		{ID: "one", Count: 0},
	}
	if got := idsWithZero(rowsWithZero); len(got) != 1 || got[0] != "one" {
		t.Fatalf("idsWithZero() = %#v", got)
	}

	if got := float64To32([]float64{1.25, 2.5}); len(got) != 2 || got[0] != float32(1.25) || got[1] != float32(2.5) {
		t.Fatalf("float64To32() = %#v", got)
	}
}

// TestEnrichmentDecoders verifies enrichment helper queries and decoders preserve the expected shape.
func TestEnrichmentDecoders(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "example.com/mod", Branch: "main"}
	query := buildEnrichmentQuery(ref, []string{"block/id"}, 3, "code.Block", []string{"id", "content"})
	if !strings.Contains(query, `eq(artifact_ref, "example.com/mod@main")`) {
		t.Fatalf("buildEnrichmentQuery() missing artifact_ref: %q", query)
	}
	if !strings.Contains(query, `eq(branch, "main")`) {
		t.Fatalf("buildEnrichmentQuery() missing branch filter: %q", query)
	}

	blockInputs, err := decodeBlockInputs([]byte(`{
		"nodes":[
			{
				"id":"block/id",
				"block_kind":"func",
				"parent_id":"pkg/id",
				"receiver_type_id":"recv/id",
				"scc_id":"scc-1",
				"level":3,
				"go_version":"1.26.0",
				"content":"func Hello() {}",
				"docstring":"Hello docs.",
				"external_docs":"{\"dep\":\"doc\"}",
				"deps_project":["project/dep"],
				"summary_context_ids":["project/dep"],
				"summary_child_context_ids":["child/id"],
				"summary_dep_project_ids":["project/dep"],
				"summary_dep_stdlib_ids":["fmt"],
				"summary_dep_third_party_ids":["github.com/acme/lib"],
				"deps_third_party_versions":"{\"github.com/acme/lib\":\"v2.0.0\"}",
				"deps_stdlib_versions":"{\"fmt\":\"1.26.0\"}",
				"dependency_relations_stdlib":"{\"fmt\":[\"calls\"]}",
				"dependency_relations_third_party":"{\"github.com/acme/lib\":[\"uses_type\"]}",
				"code.contains":[{"id":"child/id"}]
			}
		]
	}`), 7, map[string][]string{"block/id": {"child/id"}})
	if err != nil {
		t.Fatalf("decodeBlockInputs: %v", err)
	}
	block := blockInputs["block/id"]
	if block.ID != "block/id" || block.NodeType != core.EnrichmentNodeBlock || block.GoVersion != "1.26.0" || len(block.ChildIDs) != 1 || block.DepsStdlib[0] != "fmt" || block.DepsThirdPartyVersions["github.com/acme/lib"] != "v2.0.0" || len(block.SummaryDepStdlibIDs) != 1 || len(block.SummaryDepThirdPartyIDs) != 1 {
		t.Fatalf("decodeBlockInputs() = %#v", block)
	}

	containerInputs, err := decodeContainerInputs([]byte(`{
		"nodes":[{"id":"pkg/id","parent_id":"project/id","summary_context_ids":["block/id","dep/pkg"],"summary_child_context_ids":["block/id"],"summary_dep_package_ids":["dep/pkg"],"go_version":"1.26.0","docstring":"Pkg docs.","deps_package_versions":"{\"dep/pkg\":\"v3.0.0\"}","code.contains":[{"id":"block/id"}]}]
	}`), 9, core.EnrichmentNodePackage, map[string][]string{"pkg/id": {"block/id"}})
	if err != nil {
		t.Fatalf("decodeContainerInputs: %v", err)
	}
	container := containerInputs["pkg/id"]
	if container.NodeType != core.EnrichmentNodePackage || container.ParentID != "project/id" || container.GoVersion != "1.26.0" || container.DepsPackageVersions["dep/pkg"] != "v3.0.0" || len(container.ChildIDs) != 1 || len(container.SummaryDepPackageIDs) != 1 {
		t.Fatalf("decodeContainerInputs() = %#v", container)
	}

	snapshots, err := decodeSnapshots([]byte(`{
		"nodes":[
			{
				"id":"block/id",
				"summary":"summary",
				"summary_embedding":[1.5,2.5],
				"content_embedding":[3.5],
				"docstring_embedding":[4.5],
				"summary_context_ids":["ctx-1"],
				"docstring_accuracy":"accurate",
				"docstring_completeness":"complete",
				"important_comments":"[{\"type\":\"todo\",\"text\":\"todo\"}]",
				"important_comment_types":["todo"],
				"enriched":true,
				"enriched_at":"2026-03-17T00:00:00Z",
				"enrichment_model":"{\"model\":\"x\"}",
				"enrichment_run_id":"run-1"
			}
		]
	}`))
	if err != nil {
		t.Fatalf("decodeSnapshots: %v", err)
	}
	snapshot := snapshots["block/id"]
	if snapshot.Summary != "summary" || !snapshot.Enriched || len(snapshot.SummaryEmbedding) != 2 || len(snapshot.ImportantComments) != 1 {
		t.Fatalf("decodeSnapshots() = %#v", snapshot)
	}

	if got, err := parseDependencyRelationKeys(`{"fmt":["calls"],"github.com/acme/lib":["uses_type"]}`); err != nil || len(got) != 2 || got[0] != "fmt" {
		t.Fatalf("parseDependencyRelationKeys() = %#v, %v", got, err)
	}
	if _, err := parseDependencyRelationKeys("{"); err == nil {
		t.Fatalf("expected parseDependencyRelationKeys malformed JSON error")
	}
	if uidQuery := buildUIDQuery(ref, []string{"a", "b"}, 5, "code.Block"); !strings.Contains(uidQuery, `ge(version_end, 5)`) {
		t.Fatalf("buildUIDQuery() missing snapshot filter: %q", uidQuery)
	}
	if _, err := dgraphTypeForNode("bad"); err == nil {
		t.Fatalf("expected dgraphTypeForNode validation error")
	}
}
