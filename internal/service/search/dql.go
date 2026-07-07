// Package search provides typed search operations against the Hylla graph store.
// It exposes DQL query builders and mode-filter helpers extracted from the CLI
// layer so that callers outside the CLI can compose and execute searches without
// importing internal/cli.
package search

import (
	"encoding/json"
	"fmt"
	"strconv"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/service/scope"
)

// vectorSearchScopedOversampleFactor is the multiplier applied to the candidate
// limit when artifact-scoped vector search is performed. Over-sampling improves
// recall when post-filtering (repo-scope + snapshot) reduces the candidate pool.
const vectorSearchScopedOversampleFactor = 10

// Search mode constants — these are search-domain internal values used only
// within this package to normalise caller-supplied mode strings.
const (
	searchVisibilityModePublicOnly     = "public_only"
	searchVisibilityModeIncludePrivate = "include_private"

	searchTestModeHideTests    = "hide_tests"
	searchTestModeIncludeTests = "include_tests"

	searchInternalModeIncludeInternal = "include_internal"
	searchInternalModeOnlyInternal    = "only_internal"
	searchInternalModeExcludeInternal = "exclude_internal"

	searchIDSearchModeTailSymbol  = "tail_symbol"
	searchIDSearchModeExactFullID = "exact_full_id"
)

// NormalizeSearchVisibilityMode resolves the requested visibility search mode
// to a canonical string. Unknown values default to public_only so that callers
// cannot accidentally broaden result visibility by passing an arbitrary string.
func NormalizeSearchVisibilityMode(value string) string {
	switch strings.TrimSpace(value) {
	case searchVisibilityModeIncludePrivate:
		return searchVisibilityModeIncludePrivate
	default:
		return searchVisibilityModePublicOnly
	}
}

// EffectiveSearchVisibilityMode applies cross-mode visibility rules shared by
// MCP and TUI search callers. When testMode requests include_tests the
// effective visibility is always include_private, regardless of the caller-supplied
// visibilityMode, because test files are necessarily internal.
func EffectiveSearchVisibilityMode(visibilityMode string, testMode string) string {
	if NormalizeSearchTestMode(testMode) == searchTestModeIncludeTests {
		return searchVisibilityModeIncludePrivate
	}
	return NormalizeSearchVisibilityMode(visibilityMode)
}

// NormalizeSearchTestMode resolves the requested test search mode to a canonical
// string. Unknown values default to hide_tests so that test files are excluded
// by default.
func NormalizeSearchTestMode(value string) string {
	switch strings.TrimSpace(value) {
	case searchTestModeIncludeTests:
		return searchTestModeIncludeTests
	default:
		return searchTestModeHideTests
	}
}

// NormalizeSearchInternalMode resolves the requested internal-package search mode
// to a canonical string. Unknown values default to include_internal so that
// internal packages are visible by default.
func NormalizeSearchInternalMode(value string) string {
	switch strings.TrimSpace(value) {
	case searchInternalModeOnlyInternal:
		return searchInternalModeOnlyInternal
	case searchInternalModeExcludeInternal:
		return searchInternalModeExcludeInternal
	default:
		return searchInternalModeIncludeInternal
	}
}

// NormalizeSearchIDMode resolves the requested ID-search mode to a canonical
// string. Unknown values default to tail_symbol so that short symbol names work
// naturally without callers needing to specify the mode explicitly.
func NormalizeSearchIDMode(value string) string {
	switch strings.TrimSpace(value) {
	case searchIDSearchModeExactFullID:
		return searchIDSearchModeExactFullID
	default:
		return searchIDSearchModeTailSymbol
	}
}

// searchVisibilityFilter returns the visibility filter clause for the requested
// mode. Returns "" when private content should be visible so that callers can
// safely pass the result to JoinFilterClauses without generating an empty clause.
func searchVisibilityFilter(visibilityMode string, testMode string) string {
	if EffectiveSearchVisibilityMode(visibilityMode, testMode) == searchVisibilityModeIncludePrivate {
		return ""
	}
	return `eq(visibility, "public")`
}

// searchTestFilter returns the test filter clause for the requested mode.
// Returns "" when tests should be included.
func searchTestFilter(mode string) string {
	if NormalizeSearchTestMode(mode) == searchTestModeIncludeTests {
		return ""
	}
	return `NOT eq(is_test, true)`
}

// searchInternalFilter returns the internal-package filter clause for the
// requested mode. Returns "" for include_internal (the default) so that no
// extra DQL clause is emitted when all packages are wanted.
func searchInternalFilter(mode string) string {
	switch NormalizeSearchInternalMode(mode) {
	case searchInternalModeOnlyInternal:
		return `eq(internal, true)`
	case searchInternalModeExcludeInternal:
		return `NOT eq(internal, true)`
	default:
		return ""
	}
}

// SearchModeFilter combines visibility, test, and internal filters for one node
// type into a single DQL filter expression. Project nodes are exempt from
// visibility/test/internal filtering because they have no visibility, is_test,
// or internal predicates in the schema.
func SearchModeFilter(nodeType string, visibilityMode string, testMode string, internalMode string) string {
	clauses := make([]string, 0, 3)
	if strings.TrimSpace(nodeType) != "project" {
		if clause := searchVisibilityFilter(visibilityMode, testMode); clause != "" {
			clauses = append(clauses, clause)
		}
		if clause := searchTestFilter(testMode); clause != "" {
			clauses = append(clauses, clause)
		}
		if clause := searchInternalFilter(internalMode); clause != "" {
			clauses = append(clauses, clause)
		}
	}
	return scope.JoinFilterClauses(clauses...)
}

// BuildIDSearchFilter returns the ID-search clause for the requested mode.
// An empty or whitespace-only query returns an error because an empty ID filter
// would match every node in the graph.
func BuildIDSearchFilter(mode string, query string) (string, error) {
	query = strings.TrimSpace(query)
	if query == "" {
		return "", fmt.Errorf("query is empty")
	}
	switch NormalizeSearchIDMode(mode) {
	case searchIDSearchModeExactFullID:
		return fmt.Sprintf(`eq(id, %q)`, query), nil
	default:
		return fmt.Sprintf(`anyofterms(tail_symbol, %q)`, query), nil
	}
}

// BuildKeywordFilter constructs an anyofterms OR filter across fields plus
// optional ID matching. The idSearchMode controls whether the ID clause uses
// tail_symbol anyofterms or exact eq(id, ...) matching. An empty or
// whitespace-only query returns an error.
func BuildKeywordFilter(fields []string, query string, idSearchMode string) (string, error) {
	query = strings.TrimSpace(query)
	if query == "" {
		return "", fmt.Errorf("query is empty")
	}
	clauses := make([]string, 0, len(fields)+1)
	if idClause, err := BuildIDSearchFilter(idSearchMode, query); err == nil && strings.TrimSpace(idClause) != "" {
		clauses = append(clauses, idClause)
	} else if err != nil {
		return "", err
	}
	quoted := strconv.Quote(query)
	for _, field := range fields {
		field = strings.TrimSpace(field)
		if field == "" {
			continue
		}
		clauses = append(clauses, fmt.Sprintf("anyofterms(%s, %s)", field, quoted))
	}
	if len(clauses) == 0 {
		return "", fmt.Errorf("fields are empty")
	}
	return strings.Join(clauses, " OR "), nil
}

// KeywordSearchQuery builds a DQL query for keyword search. When repoRef
// carries a non-empty ArtifactID the query is scoped to that artifact and
// snapshot; otherwise it targets the latest-version nodes across the whole
// graph. An empty modeFilter or queryFilter is silently skipped so callers
// can pass "" to omit those clauses.
func KeywordSearchQuery(nodeType string, queryFilter string, modeFilter string, repoRef core.ArtifactRef, snapshot int64, limit int, includeSummary bool) string {
	typeFilter := ""
	clauses := []string{}
	if repoRef.ArtifactID != "" {
		clauses = append(clauses, scope.RepoScopeFilter(repoRef), scope.SnapshotVersionFilter(snapshot))
	} else {
		clauses = append(clauses, scope.LatestVersionFilter())
	}
	if strings.TrimSpace(modeFilter) != "" {
		clauses = append(clauses, modeFilter)
	}
	if strings.TrimSpace(queryFilter) != "" {
		clauses = append(clauses, "("+queryFilter+")")
	}
	typeFilter = fmt.Sprintf(" @filter(%s)", scope.JoinFilterClauses(clauses...))
	summaryField := ""
	if includeSummary {
		summaryField = "\n    summary"
	}
	return fmt.Sprintf(`{
  results(func: type(%s), first: %d)%s {
    id
    artifact_ref
    branch
    parent_id
    file_path
    block_kind
    tail_symbol
    visibility
    internal
    is_test
    docstring
%s
  }
}`, nodeType, limit, typeFilter, summaryField)
}

// BuildVectorSearchQuery builds a full DQL query for vector similarity search.
// It wraps a single BuildVectorSearchRoot block named "results" in a top-level
// DQL block. Returns an error if the vector is empty or node type is blank.
func BuildVectorSearchQuery(nodeType string, predicate string, modeFilter string, repoRef core.ArtifactRef, snapshot int64, limit int, vector []float32) (string, error) {
	root, err := BuildVectorSearchRoot("results", nodeType, predicate, modeFilter, repoRef, snapshot, limit, vector)
	if err != nil {
		return "", err
	}
	return fmt.Sprintf("{\n  %s\n}", root), nil
}

// BuildVectorSearchRoot builds a single root block for vector similarity search.
// rootName is the DQL result set name (e.g. "results", "summary_results").
// When repoRef carries a non-empty ArtifactID the candidate limit is expanded
// by vectorSearchScopedOversampleFactor to improve recall after post-filtering.
// Returns an error if vector is empty or nodeType is blank.
func BuildVectorSearchRoot(rootName string, nodeType string, predicate string, modeFilter string, repoRef core.ArtifactRef, snapshot int64, limit int, vector []float32) (string, error) {
	if len(vector) == 0 {
		return "", fmt.Errorf("vector is empty")
	}
	nodeType = strings.TrimSpace(nodeType)
	if nodeType == "" {
		return "", fmt.Errorf("node type is empty")
	}
	raw, err := json.Marshal(vector)
	if err != nil {
		return "", fmt.Errorf("marshal vector: %w", err)
	}
	vectorLiteral := fmt.Sprintf("\"%s\"", string(raw))
	typeFilter := fmt.Sprintf("type(%s)", nodeType)
	filter := ""
	candidateLimit := limit
	clauses := []string{typeFilter}
	if repoRef.ArtifactID != "" {
		candidateLimit = VectorSearchCandidateLimit(limit, true)
		clauses = append(clauses, scope.RepoScopeFilter(repoRef), scope.SnapshotVersionFilter(snapshot))
	} else {
		clauses = append(clauses, scope.LatestVersionFilter())
	}
	if strings.TrimSpace(modeFilter) != "" {
		clauses = append(clauses, modeFilter)
	}
	filter = fmt.Sprintf(" @filter(%s)", scope.JoinFilterClauses(clauses...))
	return fmt.Sprintf(`%s(func: similar_to(%s, %d, %s))%s {
    id
    artifact_ref
    branch
    parent_id
    file_path
    block_kind
    tail_symbol
    visibility
    internal
    is_test
    docstring
    summary
  }`, rootName, predicate, candidateLimit, vectorLiteral, filter), nil
}

// VectorSearchCandidateLimit expands ANN candidate counts when artifact scoping
// is applied. Scoping post-filters the ANN result set, which reduces recall if
// the raw limit is used — over-sampling by vectorSearchScopedOversampleFactor
// compensates. Non-positive limits are returned unchanged.
func VectorSearchCandidateLimit(limit int, scoped bool) int {
	if limit <= 0 {
		return limit
	}
	if !scoped {
		return limit
	}
	return limit * vectorSearchScopedOversampleFactor
}
