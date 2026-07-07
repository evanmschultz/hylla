package search

import (
	"encoding/json"

	"github.com/evanmschultz/hylla/internal/service/normalize"
)

// SearchNode captures the common node fields returned from search queries.
// It is a byte-for-byte semantic port of searchNode in internal/cli/mcp_search.go.
type SearchNode struct {
	ID          string `json:"id"`
	ArtifactRef string `json:"artifact_ref"`
	Branch      string `json:"branch,omitempty"`
	ParentID    string `json:"parent_id,omitempty"`
	FilePath    string `json:"file_path,omitempty"`
	BlockKind   string `json:"block_kind,omitempty"`
	TailSymbol  string `json:"tail_symbol,omitempty"`
	Visibility  string `json:"visibility,omitempty"`
	Internal    bool   `json:"internal,omitempty"`
	IsTest      bool   `json:"is_test,omitempty"`
	Docstring   string `json:"docstring,omitempty"`
	Summary     string `json:"summary,omitempty"`
	NodeType    string `json:"node_type"`
}

// SearchHit captures a node hit and the search source metadata.
// Source is typed as normalize.SearchSource rather than a re-declared local type
// so that callers can compare directly against normalize.SearchSourceKeyword and
// normalize.SearchSourceVector without an import cycle.
type SearchHit struct {
	Node        SearchNode
	Source      normalize.SearchSource
	Rank        int
	SourceLimit int
}

// SearchResultMetadata summarizes dedupe and ranking information for a merged result.
type SearchResultMetadata struct {
	Sources   map[string]int `json:"sources"`
	Ranks     map[string]int `json:"ranks"`
	Score     int            `json:"score"`
	TotalHits int            `json:"total_hits"`
}

// SearchResult captures a deduped search node with metadata.
type SearchResult struct {
	ID          string               `json:"id"`
	ArtifactRef string               `json:"artifact_ref"`
	Branch      string               `json:"branch,omitempty"`
	ParentID    string               `json:"parent_id,omitempty"`
	FilePath    string               `json:"file_path,omitempty"`
	BlockKind   string               `json:"block_kind,omitempty"`
	TailSymbol  string               `json:"tail_symbol,omitempty"`
	Visibility  string               `json:"visibility,omitempty"`
	Internal    bool                 `json:"internal,omitempty"`
	IsTest      bool                 `json:"is_test,omitempty"`
	Docstring   string               `json:"docstring,omitempty"`
	Summary     string               `json:"summary,omitempty"`
	NodeType    string               `json:"node_type"`
	Metadata    SearchResultMetadata `json:"metadata"`
}

// SearchResponseMeta describes the executed search parameters returned to callers.
type SearchResponseMeta struct {
	Sources        []string `json:"sources"`
	Limit          int      `json:"limit"`
	NodeType       string   `json:"node_type"`
	VisibilityMode string   `json:"visibility_mode,omitempty"`
	TestMode       string   `json:"test_mode,omitempty"`
	InternalMode   string   `json:"internal_mode,omitempty"`
	IDSearchMode   string   `json:"id_search_mode,omitempty"`
	ArtifactRef    string   `json:"artifact_ref,omitempty"`
	Branch         string   `json:"branch,omitempty"`
	Snapshot       int64    `json:"snapshot,omitempty"`
	KeywordFields  []string `json:"keyword_fields,omitempty"`
	VectorField    string   `json:"vector_field,omitempty"`
	Deduped        int      `json:"deduped"`
}

// SearchEnvelope wraps search responses with metadata and raw Dgraph payloads.
type SearchEnvelope struct {
	GraphRef  string                     `json:"graph_ref"`
	Results   []SearchResult             `json:"results"`
	Search    SearchResponseMeta         `json:"search"`
	Response  json.RawMessage            `json:"response,omitempty"`
	Responses map[string]json.RawMessage `json:"responses,omitempty"`
}

// SearchExecution captures a single search execution result including the raw
// Dgraph response and the decoded ranked hits.
// Source is typed as normalize.SearchSource (E1 mitigation from sub-drop 1.0b).
type SearchExecution struct {
	Source         normalize.SearchSource
	Raw            json.RawMessage
	Hits           []SearchHit
	NodeType       string
	KeywordFields  []string
	VectorField    string
	VisibilityMode string
	TestMode       string
	InternalMode   string
	IDSearchMode   string
}
