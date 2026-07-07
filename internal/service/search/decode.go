package search

import (
	"encoding/json"
	"fmt"
	"sort"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/service/normalize"
)

// FilterSearchHitsByRepoRef hard-limits search results to the requested artifact scope.
// When repoRef.ArtifactID is empty all hits are returned unchanged.
// This is a byte-for-byte semantic port of filterSearchHitsByRepoRef in
// internal/cli/mcp_search.go.
func FilterSearchHitsByRepoRef(hits []SearchHit, repoRef core.ArtifactRef) []SearchHit {
	if strings.TrimSpace(repoRef.ArtifactID) == "" {
		return hits
	}
	scoped := make([]SearchHit, 0, len(hits))
	for _, hit := range hits {
		if !matchesSearchRepoRef(hit.Node, repoRef) {
			continue
		}
		scoped = append(scoped, hit)
	}
	return scoped
}

// FilterSearchRawByRepoRef strips leaked artifact rows from returned raw payloads.
// When raw is empty or repoRef.ArtifactID is empty the input is returned unchanged.
// This is a byte-for-byte semantic port of filterSearchRawByRepoRef in
// internal/cli/mcp_search.go.
func FilterSearchRawByRepoRef(raw []byte, repoRef core.ArtifactRef) ([]byte, error) {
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

// DecodeSearchHits decodes Dgraph search responses into ranked hits.
// When nodeType is "any" the response is expected to contain multi-root fields
// (blocks, packages, projects); otherwise a single "results" root is expected.
// This is a byte-for-byte semantic port of decodeSearchHits in
// internal/cli/mcp_search.go.
func DecodeSearchHits(raw []byte, nodeType string, source normalize.SearchSource, limit int) ([]SearchHit, error) {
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

// MergeSearchHits dedupes hits by (artifact_ref, branch, id) composite key and
// produces ranked results sorted by score descending, then total hits descending,
// then ID ascending. maxResults of 0 returns all results.
// This is a byte-for-byte semantic port of mergeSearchHits in
// internal/cli/mcp_search.go.
func MergeSearchHits(hits []SearchHit, maxResults int) ([]SearchResult, int) {
	byID := make(map[string]*SearchResult, len(hits))
	for _, hit := range hits {
		id := strings.TrimSpace(hit.Node.ID)
		if id == "" {
			continue
		}
		key := repoBranchIDKey(hit.Node.ArtifactRef, hit.Node.Branch, hit.Node.ID)
		result, ok := byID[key]
		if !ok {
			result = &SearchResult{
				ID:          hit.Node.ID,
				ArtifactRef: hit.Node.ArtifactRef,
				Branch:      hit.Node.Branch,
				ParentID:    hit.Node.ParentID,
				FilePath:    hit.Node.FilePath,
				BlockKind:   hit.Node.BlockKind,
				TailSymbol:  hit.Node.TailSymbol,
				Visibility:  hit.Node.Visibility,
				Internal:    hit.Node.Internal,
				IsTest:      hit.Node.IsTest,
				Docstring:   hit.Node.Docstring,
				Summary:     hit.Node.Summary,
				NodeType:    hit.Node.NodeType,
				Metadata: SearchResultMetadata{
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
		result.Metadata.Score += ScoreFromRank(hit.Rank, hit.SourceLimit)
	}
	results := make([]SearchResult, 0, len(byID))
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

// ScoreFromRank converts a rank into a weighted score.
// A rank of 1 with a limit of N yields a score of N; a rank equal to the limit
// yields a score of 1. Ranks beyond the limit or non-positive inputs yield 0.
// This is a byte-for-byte semantic port of scoreFromRank in
// internal/cli/mcp_search.go.
func ScoreFromRank(rank int, limit int) int {
	if rank <= 0 || limit <= 0 {
		return 0
	}
	score := limit - rank + 1
	if score < 0 {
		return 0
	}
	return score
}

// SummarizeRaw truncates raw payloads for inclusion in error messages.
// When max is 0 an empty string is returned.
// This is a byte-for-byte semantic port of summarizeRaw in
// internal/cli/mcp_search.go.
func SummarizeRaw(raw []byte, max int) string {
	if max <= 0 {
		return ""
	}
	text := strings.TrimSpace(string(raw))
	if len(text) <= max {
		return text
	}
	return text[:max] + "…"
}

// ---------------------------------------------------------------------------
// Unexported helpers
// ---------------------------------------------------------------------------

// decodeSearchHitsAny decodes multi-root search responses where the Dgraph
// response contains separate blocks, packages, and projects fields.
func decodeSearchHitsAny(raw []byte, source normalize.SearchSource, limit int) ([]SearchHit, error) {
	var payload struct {
		Blocks   []SearchNode `json:"blocks"`
		Packages []SearchNode `json:"packages"`
		Projects []SearchNode `json:"projects"`
	}
	if err := decodeSearchPayload(raw, &payload); err != nil {
		return nil, err
	}
	hits := make([]SearchHit, 0, len(payload.Blocks)+len(payload.Packages)+len(payload.Projects))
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

// decodeSearchNodes decodes a single-root search response with a "results" field.
func decodeSearchNodes(raw []byte) ([]SearchNode, error) {
	var payload struct {
		Results []SearchNode `json:"results"`
	}
	if err := decodeSearchPayload(raw, &payload); err != nil {
		return nil, err
	}
	return payload.Results, nil
}

// decodeSearchPayload unmarshals the Dgraph response data payload, unwrapping
// the outer data envelope when present and surfacing any Dgraph-reported errors.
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
			return fmt.Errorf("search response is empty (raw=%s)", SummarizeRaw(raw, 200))
		}
		return nil
	}
	if err := json.Unmarshal(envelope.Data, target); err != nil {
		return fmt.Errorf("decode search data: %w", err)
	}
	return nil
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
		node := SearchNode{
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

// matchesSearchRepoRef reports whether a decoded search node belongs to the
// requested artifact scope.
func matchesSearchRepoRef(node SearchNode, repoRef core.ArtifactRef) bool {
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

// nestedMap returns a nested object when it exists and is a JSON object.
func nestedMap(payload map[string]any, key string) map[string]any {
	if payload == nil {
		return nil
	}
	nested, _ := payload[key].(map[string]any)
	return nested
}

// stringAnyField returns one string field from a decoded generic JSON object,
// trimming surrounding whitespace.
func stringAnyField(fields map[string]any, key string) string {
	if fields == nil {
		return ""
	}
	value, _ := fields[key].(string)
	return strings.TrimSpace(value)
}

// buildSearchHits converts ordered nodes into ranked search hits.
func buildSearchHits(nodes []SearchNode, source normalize.SearchSource, limit int) []SearchHit {
	hits := make([]SearchHit, 0, len(nodes))
	for i, node := range nodes {
		hits = append(hits, SearchHit{
			Node:        node,
			Source:      source,
			Rank:        i + 1,
			SourceLimit: limit,
		})
	}
	return hits
}

// repoBranchIDKey returns a stable dedupe key for scoped node IDs.
func repoBranchIDKey(repoRef string, branch string, id string) string {
	return strings.TrimSpace(repoRef) + "\x00" + strings.TrimSpace(branch) + "\x00" + strings.TrimSpace(id)
}
