// Package cli provides tests for MCP query builders.
package cli

import (
	"fmt"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestLatestVersionFilter verifies open version filtering uses the sentinel value.
func TestLatestVersionFilter(t *testing.T) {
	t.Parallel()
	filter := latestVersionFilter()
	expect := fmt.Sprintf("(eq(snapshot_end, %d) OR (NOT has(snapshot_end) AND eq(version_end, %d)))", openVersionEnd, openVersionEnd)
	if filter != expect {
		t.Fatalf("expected %q, got %q", expect, filter)
	}
}

// TestSnapshotVersionFilter verifies active snapshot filtering uses an interval expression.
func TestSnapshotVersionFilter(t *testing.T) {
	t.Parallel()
	if got := snapshotVersionFilter(7); got != "((le(snapshot_start, 7) AND ge(snapshot_end, 7)) OR (NOT has(snapshot_start) AND le(version_start, 7) AND ge(version_end, 7)))" {
		t.Fatalf("snapshotVersionFilter(7) = %q", got)
	}
	if got := snapshotVersionFilter(0); got != latestVersionFilter() {
		t.Fatalf("snapshotVersionFilter(0) = %q", got)
	}
}

// TestSearchModeFilter_ProjectSkipsVisibility verifies project searches remain eligible in the default public-only mode.
func TestSearchModeFilter_ProjectSkipsVisibility(t *testing.T) {
	t.Parallel()
	filter := searchModeFilter("project", searchVisibilityModePublicOnly, searchTestModeHideTests, searchInternalModeIncludeInternal)
	if strings.Contains(filter, `visibility`) {
		t.Fatalf("expected project search filter to skip visibility gating, got %q", filter)
	}
	if strings.Contains(filter, `is_test`) {
		t.Fatalf("expected project search filter to skip test gating, got %q", filter)
	}
	if strings.Contains(filter, `internal`) {
		t.Fatalf("expected project search filter to skip internal gating, got %q", filter)
	}
}

// TestSearchModeFilter_IncludeTestsForcesIncludePrivate verifies test-inclusive search also removes the public-only visibility gate.
func TestSearchModeFilter_IncludeTestsForcesIncludePrivate(t *testing.T) {
	t.Parallel()

	filter := searchModeFilter("block", searchVisibilityModePublicOnly, searchTestModeIncludeTests, searchInternalModeIncludeInternal)
	if strings.Contains(filter, `visibility`) {
		t.Fatalf("expected include_tests to widen visibility, got %q", filter)
	}
}

// TestBuildGraphNavQuery_Depth verifies recurse depth translation and filters.
func TestBuildGraphNavQuery_Depth(t *testing.T) {
	t.Parallel()
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	query := buildGraphNavQuery("code.depends_on", false, repoRef, "github.com/acme/repo", 7, traversalScopeArtifact, "node", 5, 1)
	if !strings.Contains(query, "depth: 2") {
		t.Fatalf("expected recurse depth 2, got %s", query)
	}
	if !strings.Contains(query, `eq(artifact_ref, "repo@main")`) {
		t.Fatalf("expected artifact_ref filter, got %s", query)
	}
	if !strings.Contains(query, `eq(branch, "main")`) {
		t.Fatalf("expected artifact_ref filter, got %s", query)
	}
}

// TestBuildNodeFullQuery_IncludesDefinesValueOf verifies node_full exposes defines_value_of.
func TestBuildNodeFullQuery_IncludesDefinesValueOf(t *testing.T) {
	t.Parallel()
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	query := buildNodeFullQuery(repoRef, "github.com/acme/repo", 7, traversalScopeArtifact, "node", 3)
	if !strings.Contains(query, "defines_value_of") {
		t.Fatalf("expected defines_value_of in query, got %s", query)
	}
	if !strings.Contains(query, `eq(artifact_ref, "repo@main")`) {
		t.Fatalf("expected artifact_ref filter, got %s", query)
	}
	if !strings.Contains(query, `eq(branch, "main")`) {
		t.Fatalf("expected artifact_ref filter, got %s", query)
	}
}

// TestBuildFindReferencesQuery_SourceTraversalScope verifies source-scoped refs widen traversal but keep root scoping.
func TestBuildFindReferencesQuery_SourceTraversalScope(t *testing.T) {
	t.Parallel()
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	query := buildFindReferencesQuery("code.depends_on", true, repoRef, "github.com/acme/repo", 7, traversalScopeSource, "node", 3)
	if !strings.Contains(query, `root(func: eq(id, "node"), first: 1) @filter(eq(artifact_ref, "repo@main") AND eq(branch, "main") AND ((le(snapshot_start, 7) AND ge(snapshot_end, 7)) OR (NOT has(snapshot_start) AND le(version_start, 7) AND ge(version_end, 7))))`) {
		t.Fatalf("expected root artifact filter, got %s", query)
	}
	if !strings.Contains(query, `refs: ~code.depends_on (first: 3) @filter(eq(source_id, "github.com/acme/repo") AND eq(branch, "main") AND ((le(snapshot_start, 7) AND ge(snapshot_end, 7)) OR (NOT has(snapshot_start) AND le(version_start, 7) AND ge(version_end, 7))))`) {
		t.Fatalf("expected source traversal filter, got %s", query)
	}
}

// TestBuildFindReferencesQuery_GlobalTraversalScope verifies inbound package refs honor the selected snapshot even when traversal widens globally.
func TestBuildFindReferencesQuery_GlobalTraversalScope(t *testing.T) {
	t.Parallel()
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	query := buildFindReferencesQuery("code.depends_on_package", true, repoRef, "github.com/acme/repo", 7, traversalScopeGlobal, "node", 3)
	if !strings.Contains(query, `refs: ~code.depends_on_package (first: 3) @filter(((le(snapshot_start, 7) AND ge(snapshot_end, 7)) OR (NOT has(snapshot_start) AND le(version_start, 7) AND ge(version_end, 7))))`) {
		t.Fatalf("expected global inbound package refs to honor snapshot filters, got %s", query)
	}
}

// TestBuildGraphNavQuery_GlobalTraversalScope verifies global traversal drops artifact filters but still honors the selected snapshot.
func TestBuildGraphNavQuery_GlobalTraversalScope(t *testing.T) {
	t.Parallel()
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	query := buildGraphNavQuery("code.contains", false, repoRef, "github.com/acme/repo", 7, traversalScopeGlobal, "node", 5, 1)
	if strings.Contains(query, `code.contains @filter(eq(artifact_ref, "repo@main")`) {
		t.Fatalf("expected global traversal to avoid artifact-scoped edge filtering, got %s", query)
	}
	if !strings.Contains(query, `code.contains @filter(((le(snapshot_start, 7) AND ge(snapshot_end, 7)) OR (NOT has(snapshot_start) AND le(version_start, 7) AND ge(version_end, 7))))`) {
		t.Fatalf("expected global traversal to honor snapshot filters, got %s", query)
	}
}

// TestBuildNodeFullQuery_SourceTraversalScope verifies reverse edges honor source-scoped traversal.
func TestBuildNodeFullQuery_SourceTraversalScope(t *testing.T) {
	t.Parallel()
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	query := buildNodeFullQuery(repoRef, "github.com/acme/repo", 7, traversalScopeSource, "node", 3)
	if !strings.Contains(query, `callers_pkg: ~code.depends_on_package (first: 3) @filter(eq(source_id, "github.com/acme/repo") AND eq(branch, "main") AND ((le(snapshot_start, 7) AND ge(snapshot_end, 7)) OR (NOT has(snapshot_start) AND le(version_start, 7) AND ge(version_end, 7))))`) {
		t.Fatalf("expected source-scoped callers_pkg filter, got %s", query)
	}
}

// TestBuildRepoOverviewQuery_Metadata verifies repo overview includes ingest metadata.
func TestBuildRepoOverviewQuery_Metadata(t *testing.T) {
	t.Parallel()
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	query := buildRepoOverviewQuery(repoRef, 7, 1, false)
	if !strings.Contains(query, "ingest_snapshot") {
		t.Fatalf("expected ingest_snapshot field, got %s", query)
	}
	if !strings.Contains(query, "snapshot_ledger") {
		t.Fatalf("expected snapshot_ledger field, got %s", query)
	}
	if !strings.Contains(query, "last_structural_commit") {
		t.Fatalf("expected last_structural_commit field, got %s", query)
	}
	if !strings.Contains(query, "latest_release") {
		t.Fatalf("expected latest_release field, got %s", query)
	}
	if !strings.Contains(query, "module_version") {
		t.Fatalf("expected module_version field, got %s", query)
	}
	if !strings.Contains(query, "snapshot_descriptors") {
		t.Fatalf("expected snapshot_descriptors field, got %s", query)
	}
	if !strings.Contains(query, "source_id") || !strings.Contains(query, "artifact_kind") || !strings.Contains(query, "language") || !strings.Contains(query, "ingest_version") || !strings.Contains(query, "schema_rev") {
		t.Fatalf("expected expanded metadata fields, got %s", query)
	}
	if !strings.Contains(query, "llm_cost_summary") {
		t.Fatalf("expected llm_cost_summary field, got %s", query)
	}
}

// TestBuildRepoOverviewQuery_ProjectSnapshotsAvoidDuplicateFields verifies nested project snapshots do not repeat scalar fields.
func TestBuildRepoOverviewQuery_ProjectSnapshotsAvoidDuplicateFields(t *testing.T) {
	t.Parallel()
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	query := buildRepoOverviewQuery(repoRef, 7, 1, true)
	projectSnapshotSection := strings.SplitN(strings.SplitN(query, "project_snapshots: repo_project_snapshots", 2)[1], "  }\n  projects", 2)[0]
	if strings.Contains(projectSnapshotSection, "@filter(") {
		t.Fatalf("expected nested project snapshots to avoid active snapshot filtering, got %s", query)
	}
	for _, field := range []string{"id", "artifact_ref", "branch", "latest_commit", "version_start", "version_end"} {
		if got := strings.Count(projectSnapshotSection, "\n      "+field+"\n"); got != 1 {
			t.Fatalf("nested project snapshots field %q count = %d, want 1 in query %s", field, got, query)
		}
	}
	projectSection := strings.SplitN(strings.SplitN(query, "projects(func: type(code.Project)", 2)[1], "  packages", 2)[0]
	for _, field := range []string{"id", "artifact_ref", "branch", "latest_commit", "version_start", "version_end"} {
		if !strings.Contains(projectSection, field) {
			t.Fatalf("expected top-level projects to include %q, got %s", field, query)
		}
	}
}

// TestBuildVectorSearchQuery_TypeFilter verifies vector search roots enforce the requested node type.
func TestBuildVectorSearchQuery_TypeFilter(t *testing.T) {
	t.Parallel()
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	query, err := buildVectorSearchQuery("code.Block", "summary_embedding", "", repoRef, 7, 5, []float32{0.1, 0.2})
	if err != nil {
		t.Fatalf("buildVectorSearchQuery: %v", err)
	}
	if !strings.Contains(query, "@filter(type(code.Block)") {
		t.Fatalf("expected type filter in vector query, got %s", query)
	}
	if !strings.Contains(query, `eq(artifact_ref, "repo@main")`) {
		t.Fatalf("expected artifact_ref scope in vector query, got %s", query)
	}
	if !strings.Contains(query, `eq(branch, "main")`) {
		t.Fatalf("expected branch scope in vector query, got %s", query)
	}
	if !strings.Contains(query, `le(snapshot_start, 7) AND ge(snapshot_end, 7)`) {
		t.Fatalf("expected snapshot scope in vector query, got %s", query)
	}
	if !strings.Contains(query, `similar_to(summary_embedding, 50`) {
		t.Fatalf("expected vector predicate in query, got %s", query)
	}
}

// TestBuildVectorSearchQuery_UnscopedLimit verifies unscoped vector roots preserve the requested limit.
func TestBuildVectorSearchQuery_UnscopedLimit(t *testing.T) {
	t.Parallel()
	query, err := buildVectorSearchQuery("code.Block", "summary_embedding", "", core.ArtifactRef{}, 7, 5, []float32{0.1, 0.2})
	if err != nil {
		t.Fatalf("buildVectorSearchQuery: %v", err)
	}
	if !strings.Contains(query, `similar_to(summary_embedding, 5`) {
		t.Fatalf("expected unscoped query to keep the requested limit, got %s", query)
	}
}

// TestNormalizeDQLVars verifies variable normalization adds $ prefix.
func TestNormalizeDQLVars(t *testing.T) {
	t.Parallel()
	input := map[string]string{
		"foo":  "1",
		"$bar": "2",
		"   ":  "3",
	}
	normalized := normalizeDQLVars(input)
	if normalized == nil {
		t.Fatalf("expected normalized vars")
	}
	if _, ok := normalized["$foo"]; !ok {
		t.Fatalf("expected $foo key")
	}
	if _, ok := normalized["$bar"]; !ok {
		t.Fatalf("expected $bar key")
	}
	if _, ok := normalized["   "]; ok {
		t.Fatalf("expected blank key to be skipped")
	}
}

// TestNormalizeDQLVars_Empty verifies empty inputs return nil.
func TestNormalizeDQLVars_Empty(t *testing.T) {
	t.Parallel()
	if got := normalizeDQLVars(nil); got != nil {
		t.Fatalf("expected nil for empty vars")
	}
	if got := normalizeDQLVars(map[string]string{}); got != nil {
		t.Fatalf("expected nil for empty map")
	}
}

// TestParseRepoRef verifies artifact_ref parsing.
func TestParseRepoRef(t *testing.T) {
	t.Parallel()
	ref, err := parseArtifactRef("github.com/acme/foo@main")
	if err != nil {
		t.Fatalf("parse repo ref: %v", err)
	}
	if ref.ArtifactID != "github.com/acme/foo" || ref.Branch != "main" {
		t.Fatalf("unexpected ref: %+v", ref)
	}
	if _, err := parseArtifactRef(""); err == nil {
		t.Fatalf("expected empty artifact_ref error")
	}
	if _, err := parseArtifactRef("@main"); err == nil {
		t.Fatalf("expected empty repo id error")
	}
}
