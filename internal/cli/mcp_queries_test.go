// Package cli provides tests for MCP query helpers.
package cli

import (
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestDetectQueryNeeds_SummaryEmbedding verifies summary requirements are detected.
func TestDetectQueryNeeds_SummaryEmbedding(t *testing.T) {
	query := `{ q(func: has(id), first: 1) { summary_embedding } }`
	needs := detectQueryNeeds(query)
	if !needs.SummaryEmbedding || !needs.Summary {
		t.Fatalf("expected summary + summary embedding requirements")
	}
}

// TestBuildKeywordFilter_EmptyQuery verifies empty queries are rejected.
func TestBuildKeywordFilter_EmptyQuery(t *testing.T) {
	if _, err := buildKeywordFilter([]string{"content"}, ""); err == nil {
		t.Fatalf("expected empty query error")
	}
}

// TestBuildRepoOverviewQuery_IncludesSummary verifies summary inclusion.
func TestBuildRepoOverviewQuery_IncludesSummary(t *testing.T) {
	query := buildRepoOverviewQuery(core.RepoRef{RepoID: "repo", Branch: "main"}, 1, true)
	if !strings.Contains(query, "summary") {
		t.Fatalf("expected summary field in query")
	}
	if !strings.Contains(query, "version_end") {
		t.Fatalf("expected version_end filter in query")
	}
}

// TestBuildVectorSearchQuery_EmptyVector verifies empty vectors are rejected.
func TestBuildVectorSearchQuery_EmptyVector(t *testing.T) {
	if _, err := buildVectorSearchQuery("code.Block", "content_embedding", core.RepoRef{RepoID: "repo", Branch: "main"}, 1, nil); err == nil {
		t.Fatalf("expected vector error")
	}
}

// TestParseRepoRef validates repo_ref parsing.
func TestParseRepoRef(t *testing.T) {
	ref, err := parseRepoRef("repo@main")
	if err != nil {
		t.Fatalf("parseRepoRef: %v", err)
	}
	if ref.RepoID != "repo" || ref.Branch != "main" {
		t.Fatalf("unexpected repo ref: %#v", ref)
	}
	if _, err := parseRepoRef(""); err == nil {
		t.Fatalf("expected empty repo_ref error")
	}
}

// TestNormalizeLimit verifies limit defaults and caps.
func TestNormalizeLimit(t *testing.T) {
	limit, err := normalizeLimit(0, 5, 10)
	if err != nil {
		t.Fatalf("normalizeLimit default: %v", err)
	}
	if limit != 5 {
		t.Fatalf("expected default limit 5, got %d", limit)
	}
	if _, err := normalizeLimit(11, 5, 10); err == nil {
		t.Fatalf("expected limit cap error")
	}
}

// TestNormalizeDQLVars verifies variable normalization.
func TestNormalizeDQLVars(t *testing.T) {
	vars := normalizeDQLVars(map[string]string{
		"limit":  "10",
		"$skip":  "2",
		"  ":     "ignore",
		"offset": "3",
	})
	if vars["$limit"] != "10" || vars["$skip"] != "2" || vars["$offset"] != "3" {
		t.Fatalf("unexpected normalized vars: %#v", vars)
	}
}

// TestKeywordSearchQuery verifies search query construction.
func TestKeywordSearchQuery(t *testing.T) {
	repoRef := core.RepoRef{RepoID: "repo", Branch: "main"}
	query := keywordSearchQuery("code.Block", "anyofterms(content, \"x\")", repoRef, 2)
	if !strings.Contains(query, "type(code.Block)") || !strings.Contains(query, repoRef.String()) {
		t.Fatalf("expected repo filter in query")
	}
	if !strings.Contains(query, "version_end") {
		t.Fatalf("expected version_end filter in query")
	}
}

// TestBuildFindReferencesQuery verifies inbound/outbound edge selection.
func TestBuildFindReferencesQuery(t *testing.T) {
	repoRef := core.RepoRef{RepoID: "repo", Branch: "main"}
	query := buildFindReferencesQuery("code.depends_on", true, repoRef, "id", 2)
	if !strings.Contains(query, "~code.depends_on") {
		t.Fatalf("expected inbound edge in query")
	}
	if !strings.Contains(query, "version_end") {
		t.Fatalf("expected version_end filter in query")
	}
}

// TestBuildGraphNavQuery verifies graph nav query construction.
func TestBuildGraphNavQuery(t *testing.T) {
	repoRef := core.RepoRef{RepoID: "repo", Branch: "main"}
	query := buildGraphNavQuery("code.contains", false, repoRef, "id", 1, 2)
	if !strings.Contains(query, "code.contains") {
		t.Fatalf("expected edge in query")
	}
	if !strings.Contains(query, "depth: 3") {
		t.Fatalf("expected depth to include root and two hops")
	}
	if !strings.Contains(query, "version_end") {
		t.Fatalf("expected version_end filter in query")
	}
}

// TestBuildNodeFullQuery verifies node expansion query construction.
func TestBuildNodeFullQuery(t *testing.T) {
	repoRef := core.RepoRef{RepoID: "repo", Branch: "main"}
	query := buildNodeFullQuery(repoRef, "id", 3)
	if !strings.Contains(query, "expand(_all_)") {
		t.Fatalf("expected expand(_all_) in query")
	}
	if !strings.Contains(query, "version_end") {
		t.Fatalf("expected version_end filter in query")
	}
}

// TestQueryNeeds_RequiresMetadata verifies metadata requirement detection.
func TestQueryNeeds_RequiresMetadata(t *testing.T) {
	needs := queryNeeds{Summary: true}
	if !needs.requiresMetadata() {
		t.Fatalf("expected metadata requirement to be true")
	}
}
