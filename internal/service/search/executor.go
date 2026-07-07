package search

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/internal/service/normalize"
)

// Service executes typed search operations against a StoragePort. It is a
// hexagonal-architecture service type whose single dependency is injected at
// construction time. It does not perform enrichment validation — callers
// (typically the CLI or MCP handler layer) are responsible for calling
// ensureQueryMetadata / ensureVectorMetadata before passing sensitive fields
// such as "summary" to the search methods.
type Service struct {
	storage ports.StoragePort
}

// NewService returns a Service backed by the given StoragePort.
func NewService(storage ports.StoragePort) *Service {
	return &Service{storage: storage}
}

// ValidateSearchNodeType returns nil when nodeType is one of the four recognised
// search node types ("block", "package", "project", "any") and an error otherwise.
// Input is lower-cased and whitespace-trimmed before comparison.
//
// This is a byte-for-byte semantic port of validateSearchNodeType in
// internal/cli/mcp_tools.go; symbol visibility is the only change.
func ValidateSearchNodeType(nodeType string) error {
	switch strings.ToLower(strings.TrimSpace(nodeType)) {
	case "block", "package", "project", "any":
		return nil
	default:
		return fmt.Errorf("unknown node_type %q", nodeType)
	}
}

// DgraphTypeForSearch maps a search node_type name to the canonical Dgraph type
// string used in DQL queries. Unknown values default to "code.Block".
//
// This is a byte-for-byte semantic port of dgraphTypeForSearch in
// internal/cli/mcp_tools.go; symbol visibility is the only change.
func DgraphTypeForSearch(nodeType string) string {
	switch nodeType {
	case "package":
		return "code.Package"
	case "project":
		return "code.Project"
	default:
		return "code.Block"
	}
}

// EmbeddingPredicate maps a vector-embedding field name to its Dgraph predicate
// name. Unknown values default to "docstring_embedding".
//
// This is a byte-for-byte semantic port of embeddingPredicate in
// internal/cli/mcp_tools.go; symbol visibility is the only change.
func EmbeddingPredicate(field string) string {
	switch field {
	case "summary":
		return "summary_embedding"
	case "content":
		return "content_embedding"
	default:
		return "docstring_embedding"
	}
}

// NormalizeKeywordFields validates and canonicalises a caller-supplied field
// selection for keyword search. When fields is empty it returns scope-aware
// defaults: artifact-scoped searches include "summary"; non-scoped searches
// omit it. Duplicate values are silently dropped. An unrecognised field value
// returns an error; an empty result after deduplication also returns an error.
//
// This is a byte-for-byte semantic port of normalizeKeywordFields in
// internal/cli/mcp_tools.go; symbol visibility is the only change.
func NormalizeKeywordFields(fields []string, artifactScoped bool) ([]string, error) {
	if len(fields) == 0 {
		if artifactScoped {
			return []string{"summary", "docstring", "content"}, nil
		}
		return []string{"docstring", "content"}, nil
	}
	seen := map[string]struct{}{}
	normalized := make([]string, 0, len(fields))
	for _, field := range fields {
		field = strings.ToLower(strings.TrimSpace(field))
		switch field {
		case "summary", "docstring", "content":
			if _, ok := seen[field]; ok {
				continue
			}
			seen[field] = struct{}{}
			normalized = append(normalized, field)
		default:
			return nil, fmt.Errorf("unknown field %q", field)
		}
	}
	if len(normalized) == 0 {
		return nil, fmt.Errorf("fields are empty")
	}
	return normalized, nil
}

// TrimOuterBraces removes one leading "{" and one trailing "}" from a DQL
// query block string, trimming surrounding whitespace after each operation.
// It is used to inline per-type sub-queries into a combined "any"-mode query.
//
// This is a byte-for-byte semantic port of trimOuterBraces in
// internal/cli/mcp_search.go; symbol visibility is the only change.
func TrimOuterBraces(query string) string {
	query = strings.TrimSpace(query)
	query = strings.TrimPrefix(query, "{")
	query = strings.TrimSuffix(query, "}")
	return strings.TrimSpace(query)
}

// KeywordSearch executes a keyword (inverted-index) search against the backing
// store and returns a SearchExecution containing the raw Dgraph response and
// the decoded ranked hits. It is the typed service-layer equivalent of
// mcpServer.executeKeywordSearch without enrichment availability checks —
// callers remain responsible for calling ensureQueryMetadata before requesting
// the "summary" field.
//
// includeSummary is derived internally from the normalised fields slice so that
// callers cannot pass a mismatched pair (F-3 mitigation). When "summary" is
// present in fields and repoRef carries no artifact_id, an error is returned
// because summary queries require artifact scope.
func (s *Service) KeywordSearch(
	ctx context.Context,
	repoRef core.ArtifactRef,
	snapshot int64,
	query string,
	fields []string,
	visibilityMode,
	testMode,
	internalMode,
	idSearchMode,
	nodeType string,
	limit int,
) (SearchExecution, error) {
	var err error
	fields, err = NormalizeKeywordFields(fields, repoRef.ArtifactID != "")
	if err != nil {
		return SearchExecution{}, err
	}
	includeSummary := normalize.ContainsString(fields, "summary")
	if includeSummary {
		if repoRef.ArtifactID == "" {
			return SearchExecution{}, fmt.Errorf("artifact_ref is required when searching summaries")
		}
	}
	filter, err := BuildKeywordFilter(fields, query, idSearchMode)
	if err != nil {
		return SearchExecution{}, err
	}
	if err := ValidateSearchNodeType(nodeType); err != nil {
		return SearchExecution{}, err
	}
	modeFilter := SearchModeFilter(nodeType, visibilityMode, testMode, internalMode)

	var raw []byte
	if nodeType == "any" {
		blocksQuery := KeywordSearchQuery("code.Block", filter, SearchModeFilter("block", visibilityMode, testMode, internalMode), repoRef, snapshot, limit, includeSummary)
		packagesQuery := KeywordSearchQuery("code.Package", filter, SearchModeFilter("package", visibilityMode, testMode, internalMode), repoRef, snapshot, limit, includeSummary)
		projectsQuery := KeywordSearchQuery("code.Project", filter, SearchModeFilter("project", visibilityMode, testMode, internalMode), repoRef, snapshot, limit, includeSummary)
		combinedQuery := fmt.Sprintf(
			"{\n  %s\n  %s\n  %s\n}",
			TrimOuterBraces(strings.Replace(blocksQuery, "results(func: type(code.Block)", "blocks(func: type(code.Block)", 1)),
			TrimOuterBraces(strings.Replace(packagesQuery, "results(func: type(code.Package)", "packages(func: type(code.Package)", 1)),
			TrimOuterBraces(strings.Replace(projectsQuery, "results(func: type(code.Project)", "projects(func: type(code.Project)", 1)),
		)
		raw, err = s.storage.Query(ctx, combinedQuery, nil)
	} else {
		singleQuery := KeywordSearchQuery(DgraphTypeForSearch(nodeType), filter, modeFilter, repoRef, snapshot, limit, includeSummary)
		raw, err = s.storage.Query(ctx, singleQuery, nil)
	}
	if err != nil {
		return SearchExecution{}, err
	}
	filteredRaw, err := FilterSearchRawByRepoRef(raw, repoRef)
	if err != nil {
		return SearchExecution{}, err
	}
	hits, err := DecodeSearchHits(filteredRaw, nodeType, normalize.SearchSourceKeyword, limit)
	if err != nil {
		return SearchExecution{}, err
	}
	hits = FilterSearchHitsByRepoRef(hits, repoRef)
	return SearchExecution{
		Source:         normalize.SearchSourceKeyword,
		Raw:            json.RawMessage(filteredRaw),
		Hits:           hits,
		NodeType:       nodeType,
		KeywordFields:  fields,
		VisibilityMode: EffectiveSearchVisibilityMode(visibilityMode, testMode),
		TestMode:       NormalizeSearchTestMode(testMode),
		InternalMode:   NormalizeSearchInternalMode(internalMode),
		IDSearchMode:   NormalizeSearchIDMode(idSearchMode),
	}, nil
}

// VectorSearch executes a vector-similarity (ANN) search against the backing
// store and returns a SearchExecution containing the raw Dgraph response and
// the decoded ranked hits. It is the typed service-layer equivalent of
// mcpServer.executeVectorSearch without embedding computation or enrichment
// availability checks — callers supply a pre-computed vector and are
// responsible for calling ensureVectorMetadata before invoking this method.
//
// An empty vector is rejected with an error so that callers receive an explicit
// failure rather than silently receiving zero results.
func (s *Service) VectorSearch(
	ctx context.Context,
	repoRef core.ArtifactRef,
	snapshot int64,
	field string,
	vector []float32,
	visibilityMode,
	testMode,
	internalMode,
	nodeType string,
	limit int,
) (SearchExecution, error) {
	if repoRef.ArtifactID == "" {
		return SearchExecution{}, fmt.Errorf("artifact_ref is required for vector search")
	}
	if len(vector) == 0 {
		return SearchExecution{}, fmt.Errorf("vector is required")
	}
	if err := ValidateSearchNodeType(nodeType); err != nil {
		return SearchExecution{}, err
	}
	predicate := EmbeddingPredicate(field)
	modeFilter := SearchModeFilter(nodeType, visibilityMode, testMode, internalMode)
	var (
		raw []byte
		err error
	)
	if nodeType == "any" {
		blockRoot, buildErr := BuildVectorSearchRoot("blocks", "code.Block", predicate, SearchModeFilter("block", visibilityMode, testMode, internalMode), repoRef, snapshot, limit, vector)
		if buildErr != nil {
			return SearchExecution{}, buildErr
		}
		packageRoot, buildErr := BuildVectorSearchRoot("packages", "code.Package", predicate, SearchModeFilter("package", visibilityMode, testMode, internalMode), repoRef, snapshot, limit, vector)
		if buildErr != nil {
			return SearchExecution{}, buildErr
		}
		projectRoot, buildErr := BuildVectorSearchRoot("projects", "code.Project", predicate, SearchModeFilter("project", visibilityMode, testMode, internalMode), repoRef, snapshot, limit, vector)
		if buildErr != nil {
			return SearchExecution{}, buildErr
		}
		combinedQuery := fmt.Sprintf("{\n  %s\n  %s\n  %s\n}", blockRoot, packageRoot, projectRoot)
		raw, err = s.storage.Query(ctx, combinedQuery, nil)
		if err != nil {
			return SearchExecution{}, err
		}
	} else {
		dgraphType := DgraphTypeForSearch(nodeType)
		builtQuery, buildErr := BuildVectorSearchQuery(dgraphType, predicate, modeFilter, repoRef, snapshot, limit, vector)
		if buildErr != nil {
			return SearchExecution{}, buildErr
		}
		raw, err = s.storage.Query(ctx, builtQuery, nil)
		if err != nil {
			return SearchExecution{}, err
		}
	}
	filteredRaw, err := FilterSearchRawByRepoRef(raw, repoRef)
	if err != nil {
		return SearchExecution{}, err
	}
	hits, err := DecodeSearchHits(filteredRaw, nodeType, normalize.SearchSourceVector, limit)
	if err != nil {
		return SearchExecution{}, err
	}
	hits = FilterSearchHitsByRepoRef(hits, repoRef)
	return SearchExecution{
		Source:         normalize.SearchSourceVector,
		Raw:            json.RawMessage(filteredRaw),
		Hits:           hits,
		NodeType:       nodeType,
		VectorField:    field,
		VisibilityMode: EffectiveSearchVisibilityMode(visibilityMode, testMode),
		TestMode:       NormalizeSearchTestMode(testMode),
		InternalMode:   NormalizeSearchInternalMode(internalMode),
	}, nil
}

// RawDQL executes a guardrailed DQL pass-through query against the backing
// store. The vars map is accepted in either raw or $-prefixed form; keys are
// normalised to $-prefixed form before being forwarded to storage.Query.
// This method does not perform enrichment checks or DQL query validation —
// those are the caller's responsibility.
func (s *Service) RawDQL(ctx context.Context, query string, vars map[string]string) (json.RawMessage, error) {
	normalised := normalizeDQLVarsLocal(vars)
	raw, err := s.storage.Query(ctx, query, normalised)
	if err != nil {
		return nil, err
	}
	return json.RawMessage(raw), nil
}

// normalizeDQLVarsLocal ensures DQL variable keys use the $-prefixed form.
// It is a private copy of normalizeDQLVars from internal/cli/mcp_queries.go;
// it is inlined here per N.3.3 (the CLI function's only caller is handleDQLQuery).
func normalizeDQLVarsLocal(vars map[string]string) map[string]string {
	if len(vars) == 0 {
		return nil
	}
	normalized := make(map[string]string, len(vars))
	for key, value := range vars {
		key = strings.TrimSpace(key)
		if key == "" {
			continue
		}
		if !strings.HasPrefix(key, "$") {
			key = "$" + key
		}
		normalized[key] = value
	}
	if len(normalized) == 0 {
		return nil
	}
	return normalized
}
