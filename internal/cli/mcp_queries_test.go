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
	filter := latestVersionFilter()
	expect := fmt.Sprintf("eq(version_end, %d)", openVersionEnd)
	if filter != expect {
		t.Fatalf("expected %q, got %q", expect, filter)
	}
}

// TestBuildGraphNavQuery_Depth verifies recurse depth translation and filters.
func TestBuildGraphNavQuery_Depth(t *testing.T) {
	repoRef := core.RepoRef{RepoID: "repo", Branch: "main"}
	query := buildGraphNavQuery("code.depends_on", false, repoRef, "node", 5, 1)
	if !strings.Contains(query, "depth: 2") {
		t.Fatalf("expected recurse depth 2, got %s", query)
	}
	if !strings.Contains(query, repoRef.String()) {
		t.Fatalf("expected repo_ref filter, got %s", query)
	}
}

// TestBuildNodeFullQuery_IncludesDefinesValueOf verifies node_full exposes defines_value_of.
func TestBuildNodeFullQuery_IncludesDefinesValueOf(t *testing.T) {
	repoRef := core.RepoRef{RepoID: "repo", Branch: "main"}
	query := buildNodeFullQuery(repoRef, "node", 3)
	if !strings.Contains(query, "defines_value_of") {
		t.Fatalf("expected defines_value_of in query, got %s", query)
	}
	if !strings.Contains(query, repoRef.String()) {
		t.Fatalf("expected repo_ref filter, got %s", query)
	}
}

// TestBuildRepoOverviewQuery_Metadata verifies repo overview includes ingest metadata.
func TestBuildRepoOverviewQuery_Metadata(t *testing.T) {
	repoRef := core.RepoRef{RepoID: "repo", Branch: "main"}
	query := buildRepoOverviewQuery(repoRef, 1, false)
	if !strings.Contains(query, "ingest_snapshot") {
		t.Fatalf("expected ingest_snapshot field, got %s", query)
	}
	if !strings.Contains(query, "last_structural_commit") {
		t.Fatalf("expected last_structural_commit field, got %s", query)
	}
}
