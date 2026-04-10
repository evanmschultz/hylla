// Package cli provides tests for search aggregation helpers.
package cli

import (
	"context"
	"encoding/json"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/mark3labs/mcp-go/mcp"
)

// TestMergeSearchHits_DedupMetadata verifies dedupe metadata and scoring.
func TestMergeSearchHits_DedupMetadata(t *testing.T) {
	hits := []searchHit{
		{
			Node:        searchNode{ID: "id1", ArtifactRef: "repo@main", NodeType: "block"},
			Source:      searchSourceKeyword,
			Rank:        1,
			SourceLimit: 5,
		},
		{
			Node:        searchNode{ID: "id1", ArtifactRef: "repo@main", NodeType: "block"},
			Source:      searchSourceVector,
			Rank:        2,
			SourceLimit: 5,
		},
		{
			Node:        searchNode{ID: "id2", ArtifactRef: "repo@main", NodeType: "block"},
			Source:      searchSourceVector,
			Rank:        1,
			SourceLimit: 5,
		},
	}
	results, deduped := mergeSearchHits(hits, 10)
	if deduped != 1 {
		t.Fatalf("expected deduped=1, got %d", deduped)
	}
	if len(results) != 2 {
		t.Fatalf("expected 2 results, got %d", len(results))
	}
	var merged searchResult
	for _, result := range results {
		if result.ID == "id1" {
			merged = result
		}
	}
	if merged.ID == "" {
		t.Fatalf("expected merged id1 result")
	}
	if merged.Metadata.Sources["keyword"] != 1 || merged.Metadata.Sources["vector"] != 1 {
		t.Fatalf("expected source counts to include keyword+vector")
	}
	if merged.Metadata.TotalHits != 2 {
		t.Fatalf("expected total_hits=2, got %d", merged.Metadata.TotalHits)
	}
	if merged.Metadata.Score == 0 {
		t.Fatalf("expected non-zero score")
	}
}

// TestHandleSearch_Hybrid verifies hybrid search executes and dedupes results.
func TestHandleSearch_Hybrid(t *testing.T) {
	storage := &stubStorage{
		queryResponses: [][]byte{
			[]byte(`{"data":{"results":[{"id":"id1","artifact_ref":"repo@main","docstring":"alpha"}]}}`),
			[]byte(`{"data":{"results":[{"id":"id1","artifact_ref":"repo@main","docstring":"alpha"},{"id":"id2","artifact_ref":"repo@main","docstring":"beta"}]}}`),
		},
		loadRepoMetadata:   core.ArtifactMetadata{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"}, EmbeddingMode: core.EmbeddingModeContentDocstring},
		loadRepoMetadataOK: true,
	}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"artifact_ref": "repo@main",
				"search_types": []string{"keyword", "vector"},
				"query":        "alpha",
				"fields":       []string{"content"},
				"field":        "content",
				"vector":       []float32{0.1, 0.2},
				"node_type":    "block",
				"limit":        5,
			},
		},
	}
	result, err := server.handleSearch(context.Background(), req)
	if err != nil {
		t.Fatalf("handleSearch: %v", err)
	}
	var response searchEnvelope
	decodeToolJSON(t, result, &response)
	if response.GraphRef != "local" {
		t.Fatalf("expected graph_ref local, got %q", response.GraphRef)
	}
	if len(response.Results) != 2 {
		t.Fatalf("expected 2 results, got %d", len(response.Results))
	}
	if len(response.Search.Sources) != 2 {
		t.Fatalf("expected two sources, got %v", response.Search.Sources)
	}
	if response.Search.Deduped != 1 {
		t.Fatalf("expected deduped=1, got %d", response.Search.Deduped)
	}
}

// TestHandleSearch_HybridFiltersArtifactLeaks verifies scoped searches drop leaked artifact hits.
func TestHandleSearch_HybridFiltersArtifactLeaks(t *testing.T) {
	storage := &stubStorage{
		queryResponses: [][]byte{
			[]byte(`{"data":{"results":[{"id":"id1","artifact_ref":"repo@main","branch":"main","docstring":"alpha"},{"id":"leak-keyword","artifact_ref":"other@main","branch":"main","docstring":"alpha"}]}}`),
			[]byte(`{"data":{"results":[{"id":"id1","artifact_ref":"repo@main","branch":"main","docstring":"alpha"},{"id":"leak-vector","artifact_ref":"other@main","branch":"main","docstring":"beta"}]}}`),
		},
		loadRepoMetadata:   core.ArtifactMetadata{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"}, EmbeddingMode: core.EmbeddingModeContentDocstring},
		loadRepoMetadataOK: true,
	}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"artifact_ref": "repo@main",
				"search_types": []string{"keyword", "vector"},
				"query":        "alpha",
				"fields":       []string{"content"},
				"field":        "content",
				"vector":       []float32{0.1, 0.2},
				"node_type":    "block",
				"limit":        5,
			},
		},
	}
	result, err := server.handleSearch(context.Background(), req)
	if err != nil {
		t.Fatalf("handleSearch: %v", err)
	}
	var response searchEnvelope
	decodeToolJSON(t, result, &response)
	if len(response.Results) != 1 {
		t.Fatalf("expected 1 scoped result, got %d: %#v", len(response.Results), response.Results)
	}
	if response.Results[0].ArtifactRef != "repo@main" {
		t.Fatalf("expected repo@main result, got %q", response.Results[0].ArtifactRef)
	}
	rawKeyword := string(response.Responses[string(searchSourceKeyword)])
	rawVector := string(response.Responses[string(searchSourceVector)])
	if strings.Contains(rawKeyword, "leak-keyword") || strings.Contains(rawKeyword, "other@main") {
		t.Fatalf("expected keyword raw payload to be filtered, got %s", rawKeyword)
	}
	if strings.Contains(rawVector, "leak-vector") || strings.Contains(rawVector, "other@main") {
		t.Fatalf("expected vector raw payload to be filtered, got %s", rawVector)
	}
}

// TestHandleSearch_UsesExplicitSnapshot verifies callers can override active-snapshot search history.
func TestHandleSearch_UsesExplicitSnapshot(t *testing.T) {
	storage := &stubStorage{
		queryResponse: []byte(`{"data":{"results":[{"id":"id1","artifact_ref":"repo@main","docstring":"alpha"}]}}`),
		loadRepoMetadata: core.ArtifactMetadata{
			ArtifactRef:     core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
			EmbeddingMode:   core.EmbeddingModeContentDocstring,
			CurrentSnapshot: 9,
			IngestSnapshot:  9,
		},
		loadRepoMetadataOK: true,
	}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"artifact_ref": "repo@main",
				"query":        "alpha",
				"fields":       []string{"content"},
				"node_type":    "block",
				"limit":        5,
				"snapshot":     7,
			},
		},
	}
	result, err := server.handleKeywordSearch(context.Background(), req)
	if err != nil {
		t.Fatalf("handleKeywordSearch: %v", err)
	}
	var response searchEnvelope
	decodeToolJSON(t, result, &response)
	if response.Search.Snapshot != 7 {
		t.Fatalf("Search.Snapshot = %d, want 7", response.Search.Snapshot)
	}
	if !strings.Contains(storage.lastQuery, "le(snapshot_start, 7)") {
		t.Fatalf("lastQuery = %q, want explicit snapshot filter", storage.lastQuery)
	}
}

// TestHandleSearch_DefaultsToActiveSnapshot verifies omission still loads the active snapshot.
func TestHandleSearch_DefaultsToActiveSnapshot(t *testing.T) {
	storage := &stubStorage{
		queryResponse: []byte(`{"data":{"results":[{"id":"id1","artifact_ref":"repo@main","docstring":"alpha"}]}}`),
		loadRepoMetadata: core.ArtifactMetadata{
			ArtifactRef:     core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
			EmbeddingMode:   core.EmbeddingModeContentDocstring,
			CurrentSnapshot: 9,
			IngestSnapshot:  9,
		},
		loadRepoMetadataOK: true,
	}
	server := newTestMCPServer(storage)
	req := mcp.CallToolRequest{
		Params: mcp.CallToolParams{
			Arguments: map[string]any{
				"artifact_ref": "repo@main",
				"query":        "alpha",
				"fields":       []string{"content"},
				"node_type":    "block",
				"limit":        5,
			},
		},
	}
	result, err := server.handleKeywordSearch(context.Background(), req)
	if err != nil {
		t.Fatalf("handleKeywordSearch: %v", err)
	}
	var response searchEnvelope
	decodeToolJSON(t, result, &response)
	if response.Search.Snapshot != 9 {
		t.Fatalf("Search.Snapshot = %d, want 9", response.Search.Snapshot)
	}
	if !strings.Contains(storage.lastQuery, "le(snapshot_start, 9)") {
		t.Fatalf("lastQuery = %q, want active snapshot filter", storage.lastQuery)
	}
}

// TestDecodeSearchHitsAny verifies multi-root search decoding.
func TestDecodeSearchHitsAny(t *testing.T) {
	raw := []byte(`{"data":{"blocks":[{"id":"b1","artifact_ref":"repo@main"}],"packages":[{"id":"p1","artifact_ref":"repo@main"}],"projects":[{"id":"proj1","artifact_ref":"repo@main"}]}}`)
	hits, err := decodeSearchHitsAny(raw, searchSourceKeyword, 10)
	if err != nil {
		t.Fatalf("decodeSearchHitsAny: %v", err)
	}
	if len(hits) != 3 {
		t.Fatalf("expected 3 hits, got %d", len(hits))
	}
	for _, hit := range hits {
		if hit.Node.NodeType == "" {
			t.Fatalf("expected node_type to be populated")
		}
	}
}

// TestSummarizeRaw verifies raw payload truncation behavior.
func TestSummarizeRaw(t *testing.T) {
	short := summarizeRaw([]byte("ok"), 10)
	if short != "ok" {
		t.Fatalf("expected full string, got %q", short)
	}
	empty := summarizeRaw([]byte("ignored"), 0)
	if empty != "" {
		t.Fatalf("expected empty string, got %q", empty)
	}
	long := summarizeRaw([]byte("abcdefghijklmnopqrstuvwxyz"), 5)
	if !strings.HasSuffix(long, "…") {
		t.Fatalf("expected ellipsis suffix, got %q", long)
	}
}

// TestFilterSearchRawByRepoRef verifies raw payload filtering keeps only scoped artifacts.
func TestFilterSearchRawByRepoRef(t *testing.T) {
	t.Parallel()
	raw := []byte(`{"data":{"results":[{"id":"in","artifact_ref":"repo@main","branch":"main"},{"id":"out","artifact_ref":"other@main","branch":"main"}]}}`)
	filtered, err := filterSearchRawByRepoRef(raw, core.ArtifactRef{ArtifactID: "repo", Branch: "main"})
	if err != nil {
		t.Fatalf("filterSearchRawByRepoRef: %v", err)
	}
	var payload map[string]any
	if err := json.Unmarshal(filtered, &payload); err != nil {
		t.Fatalf("unmarshal filtered payload: %v", err)
	}
	data := payload["data"].(map[string]any)
	results := data["results"].([]any)
	if len(results) != 1 {
		t.Fatalf("expected one scoped result, got %#v", results)
	}
	row := results[0].(map[string]any)
	if row["id"] != "in" {
		t.Fatalf("expected in-scope row, got %#v", row)
	}
}
