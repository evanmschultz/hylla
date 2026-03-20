// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"sort"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// searchSource labels the origin of a search hit.
type searchSource string

const (
	// searchSourceKeyword marks keyword search results.
	searchSourceKeyword searchSource = "keyword"
	// searchSourceVector marks vector search results.
	searchSourceVector searchSource = "vector"
)

// searchNode captures the common node fields returned from search queries.
type searchNode struct {
	ID          string `json:"id"`
	ArtifactRef string `json:"artifact_ref"`
	Branch      string `json:"branch,omitempty"`
	ParentID    string `json:"parent_id,omitempty"`
	FilePath    string `json:"file_path,omitempty"`
	BlockKind   string `json:"block_kind,omitempty"`
	Docstring   string `json:"docstring,omitempty"`
	Summary     string `json:"summary,omitempty"`
	NodeType    string `json:"node_type"`
}

// searchHit captures a node hit and the search source metadata.
type searchHit struct {
	Node        searchNode
	Source      searchSource
	Rank        int
	SourceLimit int
}

// searchResultMetadata summarizes dedupe and ranking information.
type searchResultMetadata struct {
	Sources   map[string]int `json:"sources"`
	Ranks     map[string]int `json:"ranks"`
	Score     int            `json:"score"`
	TotalHits int            `json:"total_hits"`
}

// searchResult captures a deduped search node with metadata.
type searchResult struct {
	ID          string               `json:"id"`
	ArtifactRef string               `json:"artifact_ref"`
	Branch      string               `json:"branch,omitempty"`
	ParentID    string               `json:"parent_id,omitempty"`
	FilePath    string               `json:"file_path,omitempty"`
	BlockKind   string               `json:"block_kind,omitempty"`
	Docstring   string               `json:"docstring,omitempty"`
	Summary     string               `json:"summary,omitempty"`
	NodeType    string               `json:"node_type"`
	Metadata    searchResultMetadata `json:"metadata"`
}

// searchResponseMeta describes the executed search parameters.
type searchResponseMeta struct {
	Sources       []string `json:"sources"`
	Limit         int      `json:"limit"`
	NodeType      string   `json:"node_type"`
	ArtifactRef   string   `json:"artifact_ref,omitempty"`
	Branch        string   `json:"branch,omitempty"`
	KeywordFields []string `json:"keyword_fields,omitempty"`
	VectorField   string   `json:"vector_field,omitempty"`
	Deduped       int      `json:"deduped"`
}

// searchEnvelope wraps search responses with metadata and raw Dgraph payloads.
type searchEnvelope struct {
	GraphRef  string                     `json:"graph_ref"`
	Results   []searchResult             `json:"results"`
	Search    searchResponseMeta         `json:"search"`
	Response  json.RawMessage            `json:"response,omitempty"`
	Responses map[string]json.RawMessage `json:"responses,omitempty"`
}

// searchExecution captures a single search execution.
type searchExecution struct {
	Source        searchSource
	Raw           json.RawMessage
	Hits          []searchHit
	NodeType      string
	KeywordFields []string
	VectorField   string
}

// executeKeywordSearch runs keyword search and returns hits plus raw response.
func (s *mcpServer) executeKeywordSearch(
	ctx context.Context,
	graph *graphTarget,
	storage ports.StoragePort,
	repoRef core.ArtifactRef,
	snapshot int64,
	query string,
	fields []string,
	nodeType string,
	limit int,
) (searchExecution, error) {
	fields, err := normalizeKeywordFields(fields)
	if err != nil {
		return searchExecution{}, err
	}
	includeSummary := containsString(fields, "summary")
	if includeSummary {
		if repoRef.ArtifactID == "" {
			return searchExecution{}, fmt.Errorf("artifact_ref is required when searching summaries")
		}
		if err := s.ensureQueryMetadata(ctx, graph, repoRef, queryNeeds{Summary: true}); err != nil {
			return searchExecution{}, err
		}
	}
	filter, err := buildKeywordFilter(fields, query)
	if err != nil {
		return searchExecution{}, err
	}
	if err := validateSearchNodeType(nodeType); err != nil {
		return searchExecution{}, err
	}

	var raw []byte
	if nodeType == "any" {
		filterClause := filter
		if repoRef.ArtifactID != "" {
			filterClause = fmt.Sprintf("%s AND %s AND (%s)", repoScopeFilter(repoRef), snapshotVersionFilter(snapshot), filter)
		}
		summaryField := ""
		if includeSummary {
			summaryField = " summary"
		}
		query := fmt.Sprintf(`{
  blocks(func: type(code.Block), first: %d) @filter(%s) {
    id artifact_ref branch parent_id file_path block_kind docstring%s
  }
  packages(func: type(code.Package), first: %d) @filter(%s) {
    id artifact_ref branch parent_id docstring%s
  }
  projects(func: type(code.Project), first: %d) @filter(%s) {
    id artifact_ref branch docstring%s
  }
}`, limit, filterClause, summaryField, limit, filterClause, summaryField, limit, filterClause, summaryField)
		raw, err = storage.Query(ctx, query, nil)
	} else {
		query := keywordSearchQuery(dgraphTypeForSearch(nodeType), filter, repoRef, snapshot, limit, includeSummary)
		raw, err = storage.Query(ctx, query, nil)
	}
	if err != nil {
		return searchExecution{}, err
	}
	filteredRaw, err := filterSearchRawByRepoRef(raw, repoRef)
	if err != nil {
		return searchExecution{}, err
	}
	hits, err := decodeSearchHits(filteredRaw, nodeType, searchSourceKeyword, limit)
	if err != nil {
		return searchExecution{}, err
	}
	hits = filterSearchHitsByRepoRef(hits, repoRef)
	return searchExecution{
		Source:        searchSourceKeyword,
		Raw:           json.RawMessage(filteredRaw),
		Hits:          hits,
		NodeType:      nodeType,
		KeywordFields: fields,
	}, nil
}

// executeVectorSearch runs vector search and returns hits plus raw response.
func (s *mcpServer) executeVectorSearch(
	ctx context.Context,
	graph *graphTarget,
	storage ports.StoragePort,
	repoRef core.ArtifactRef,
	snapshot int64,
	field string,
	vector []float32,
	queryText string,
	embeddingModel string,
	nodeType string,
	limit int,
) (searchExecution, error) {
	if repoRef.ArtifactID == "" {
		return searchExecution{}, fmt.Errorf("artifact_ref is required for vector search")
	}
	if err := s.ensureVectorMetadata(ctx, graph, repoRef, field); err != nil {
		return searchExecution{}, err
	}
	if len(vector) == 0 && strings.TrimSpace(queryText) == "" {
		return searchExecution{}, fmt.Errorf("vector or query_text is required")
	}
	if len(vector) == 0 {
		embedded, err := s.embedQueryText(ctx, strings.TrimSpace(queryText), embeddingModel)
		if err != nil {
			return searchExecution{}, err
		}
		vector = embedded
	}
	if err := validateSearchNodeType(nodeType); err != nil {
		return searchExecution{}, err
	}
	predicate := embeddingPredicate(field)
	var raw []byte
	if nodeType == "any" {
		blockRoot, err := buildVectorSearchRoot("blocks", "code.Block", predicate, repoRef, snapshot, limit, vector)
		if err != nil {
			return searchExecution{}, err
		}
		packageRoot, err := buildVectorSearchRoot("packages", "code.Package", predicate, repoRef, snapshot, limit, vector)
		if err != nil {
			return searchExecution{}, err
		}
		projectRoot, err := buildVectorSearchRoot("projects", "code.Project", predicate, repoRef, snapshot, limit, vector)
		if err != nil {
			return searchExecution{}, err
		}
		query := fmt.Sprintf("{\n  %s\n  %s\n  %s\n}", blockRoot, packageRoot, projectRoot)
		raw, err = storage.Query(ctx, query, nil)
		if err != nil {
			return searchExecution{}, err
		}
	} else {
		dgraphType := dgraphTypeForSearch(nodeType)
		query, err := buildVectorSearchQuery(dgraphType, predicate, repoRef, snapshot, limit, vector)
		if err != nil {
			return searchExecution{}, err
		}
		raw, err = storage.Query(ctx, query, nil)
		if err != nil {
			return searchExecution{}, err
		}
	}
	filteredRaw, err := filterSearchRawByRepoRef(raw, repoRef)
	if err != nil {
		return searchExecution{}, err
	}
	hits, err := decodeSearchHits(filteredRaw, nodeType, searchSourceVector, limit)
	if err != nil {
		return searchExecution{}, err
	}
	hits = filterSearchHitsByRepoRef(hits, repoRef)
	return searchExecution{
		Source:      searchSourceVector,
		Raw:         json.RawMessage(filteredRaw),
		Hits:        hits,
		NodeType:    nodeType,
		VectorField: field,
	}, nil
}

// filterSearchHitsByRepoRef hard-limits search results to the requested artifact scope.
func filterSearchHitsByRepoRef(hits []searchHit, repoRef core.ArtifactRef) []searchHit {
	if strings.TrimSpace(repoRef.ArtifactID) == "" {
		return hits
	}
	scoped := make([]searchHit, 0, len(hits))
	for _, hit := range hits {
		if !matchesSearchRepoRef(hit.Node, repoRef) {
			continue
		}
		scoped = append(scoped, hit)
	}
	return scoped
}

// matchesSearchRepoRef reports whether a decoded search node belongs to the requested artifact scope.
func matchesSearchRepoRef(node searchNode, repoRef core.ArtifactRef) bool {
	if strings.TrimSpace(repoRef.ArtifactID) == "" {
		return true
	}
	if strings.TrimSpace(node.ArtifactRef) != repoRef.String() {
		return false
	}
	if strings.TrimSpace(repoRef.Branch) == "" {
		return true
	}
	return strings.TrimSpace(node.Branch) == "" || strings.TrimSpace(node.Branch) == strings.TrimSpace(repoRef.Branch)
}

// filterSearchRawByRepoRef strips leaked artifact rows from returned raw payloads.
func filterSearchRawByRepoRef(raw []byte, repoRef core.ArtifactRef) ([]byte, error) {
	if len(raw) == 0 || strings.TrimSpace(repoRef.ArtifactID) == "" {
		return raw, nil
	}
	var payload map[string]any
	if err := json.Unmarshal(raw, &payload); err != nil {
		return nil, fmt.Errorf("decode search raw payload: %w", err)
	}
	for _, container := range []map[string]any{payload, nestedMap(payload, "data")} {
		if container == nil {
			continue
		}
		for _, key := range []string{"results", "blocks", "packages", "projects"} {
			container[key] = filterSearchNodeList(container[key], repoRef)
		}
	}
	filtered, err := json.Marshal(payload)
	if err != nil {
		return nil, fmt.Errorf("encode search raw payload: %w", err)
	}
	return filtered, nil
}

// nestedMap returns a nested object when it exists and is a JSON object.
func nestedMap(payload map[string]any, key string) map[string]any {
	if payload == nil {
		return nil
	}
	nested, _ := payload[key].(map[string]any)
	return nested
}

// filterSearchNodeList removes leaked rows from a decoded search-node array.
func filterSearchNodeList(value any, repoRef core.ArtifactRef) any {
	nodes, ok := value.([]any)
	if !ok {
		return value
	}
	filtered := make([]any, 0, len(nodes))
	for _, item := range nodes {
		nodeMap, ok := item.(map[string]any)
		if !ok {
			continue
		}
		node := searchNode{
			ArtifactRef: stringAnyField(nodeMap, "artifact_ref"),
			Branch:      stringAnyField(nodeMap, "branch"),
		}
		if !matchesSearchRepoRef(node, repoRef) {
			continue
		}
		filtered = append(filtered, item)
	}
	return filtered
}

// stringAnyField returns one string field from a decoded generic JSON object.
func stringAnyField(fields map[string]any, key string) string {
	if fields == nil {
		return ""
	}
	value, _ := fields[key].(string)
	return strings.TrimSpace(value)
}

// decodeSearchHits decodes Dgraph search responses into ranked hits.
func decodeSearchHits(raw []byte, nodeType string, source searchSource, limit int) ([]searchHit, error) {
	if nodeType == "any" {
		return decodeSearchHitsAny(raw, source, limit)
	}
	nodes, err := decodeSearchNodes(raw)
	if err != nil {
		return nil, err
	}
	for i := range nodes {
		nodes[i].NodeType = nodeType
	}
	return buildSearchHits(nodes, source, limit), nil
}

// decodeSearchHitsAny decodes multi-root search responses.
func decodeSearchHitsAny(raw []byte, source searchSource, limit int) ([]searchHit, error) {
	var payload struct {
		Blocks   []searchNode `json:"blocks"`
		Packages []searchNode `json:"packages"`
		Projects []searchNode `json:"projects"`
	}
	if err := decodeSearchPayload(raw, &payload); err != nil {
		return nil, err
	}
	hits := make([]searchHit, 0, len(payload.Blocks)+len(payload.Packages)+len(payload.Projects))
	for i := range payload.Blocks {
		payload.Blocks[i].NodeType = "block"
	}
	for i := range payload.Packages {
		payload.Packages[i].NodeType = "package"
	}
	for i := range payload.Projects {
		payload.Projects[i].NodeType = "project"
	}
	hits = append(hits, buildSearchHits(payload.Blocks, source, limit)...)
	hits = append(hits, buildSearchHits(payload.Packages, source, limit)...)
	hits = append(hits, buildSearchHits(payload.Projects, source, limit)...)
	return hits, nil
}

// decodeSearchNodes decodes a single-root search response.
func decodeSearchNodes(raw []byte) ([]searchNode, error) {
	var payload struct {
		Results []searchNode `json:"results"`
	}
	if err := decodeSearchPayload(raw, &payload); err != nil {
		return nil, err
	}
	return payload.Results, nil
}

// decodeSearchPayload unmarshals the Dgraph response data payload.
func decodeSearchPayload(raw []byte, target any) error {
	var envelope struct {
		Data   json.RawMessage `json:"data"`
		Errors []struct {
			Message string `json:"message"`
		} `json:"errors"`
	}
	if err := json.Unmarshal(raw, &envelope); err != nil {
		return fmt.Errorf("decode search envelope: %w", err)
	}
	if len(envelope.Errors) > 0 {
		return fmt.Errorf("search query error: %s", strings.TrimSpace(envelope.Errors[0].Message))
	}
	if len(envelope.Data) == 0 {
		if err := json.Unmarshal(raw, target); err != nil {
			return fmt.Errorf("search response is empty (raw=%s)", summarizeRaw(raw, 200))
		}
		return nil
	}
	if err := json.Unmarshal(envelope.Data, target); err != nil {
		return fmt.Errorf("decode search data: %w", err)
	}
	return nil
}

// buildSearchHits converts ordered nodes into ranked search hits.
func buildSearchHits(nodes []searchNode, source searchSource, limit int) []searchHit {
	hits := make([]searchHit, 0, len(nodes))
	for i, node := range nodes {
		hits = append(hits, searchHit{
			Node:        node,
			Source:      source,
			Rank:        i + 1,
			SourceLimit: limit,
		})
	}
	return hits
}

// mergeSearchHits dedupes hits and produces ranked results.
func mergeSearchHits(hits []searchHit, maxResults int) ([]searchResult, int) {
	byID := make(map[string]*searchResult, len(hits))
	for _, hit := range hits {
		id := strings.TrimSpace(hit.Node.ID)
		if id == "" {
			continue
		}
		key := repoBranchIDKey(hit.Node.ArtifactRef, hit.Node.Branch, hit.Node.ID)
		result, ok := byID[key]
		if !ok {
			result = &searchResult{
				ID:          hit.Node.ID,
				ArtifactRef: hit.Node.ArtifactRef,
				Branch:      hit.Node.Branch,
				ParentID:    hit.Node.ParentID,
				FilePath:    hit.Node.FilePath,
				BlockKind:   hit.Node.BlockKind,
				Docstring:   hit.Node.Docstring,
				Summary:     hit.Node.Summary,
				NodeType:    hit.Node.NodeType,
				Metadata: searchResultMetadata{
					Sources: map[string]int{},
					Ranks:   map[string]int{},
				},
			}
			byID[key] = result
		}
		source := string(hit.Source)
		result.Metadata.Sources[source]++
		result.Metadata.TotalHits++
		if rank, exists := result.Metadata.Ranks[source]; !exists || hit.Rank < rank {
			result.Metadata.Ranks[source] = hit.Rank
		}
		result.Metadata.Score += scoreFromRank(hit.Rank, hit.SourceLimit)
	}
	results := make([]searchResult, 0, len(byID))
	for _, result := range byID {
		results = append(results, *result)
	}
	sort.Slice(results, func(i, j int) bool {
		if results[i].Metadata.Score != results[j].Metadata.Score {
			return results[i].Metadata.Score > results[j].Metadata.Score
		}
		if results[i].Metadata.TotalHits != results[j].Metadata.TotalHits {
			return results[i].Metadata.TotalHits > results[j].Metadata.TotalHits
		}
		return results[i].ID < results[j].ID
	})
	if maxResults > 0 && len(results) > maxResults {
		results = results[:maxResults]
	}
	deduped := 0
	if len(hits) > len(byID) {
		deduped = len(hits) - len(byID)
	}
	return results, deduped
}

// repoBranchIDKey returns a stable dedupe key for scoped node IDs.
func repoBranchIDKey(repoRef string, branch string, id string) string {
	return strings.TrimSpace(repoRef) + "\x00" + strings.TrimSpace(branch) + "\x00" + strings.TrimSpace(id)
}

// scoreFromRank converts a rank into a weighted score.
func scoreFromRank(rank int, limit int) int {
	if rank <= 0 || limit <= 0 {
		return 0
	}
	score := limit - rank + 1
	if score < 0 {
		return 0
	}
	return score
}

// summarizeRaw truncates raw payloads for error messages.
func summarizeRaw(raw []byte, max int) string {
	if max <= 0 {
		return ""
	}
	text := strings.TrimSpace(string(raw))
	if len(text) <= max {
		return text
	}
	return text[:max] + "…"
}
