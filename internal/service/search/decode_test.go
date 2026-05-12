package search

import (
	"encoding/json"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/service/normalize"
)

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

func makeRaw(t *testing.T, data any) []byte {
	t.Helper()
	b, err := json.Marshal(data)
	if err != nil {
		t.Fatalf("makeRaw: %v", err)
	}
	return b
}

func wrapData(t *testing.T, data any) []byte {
	t.Helper()
	outer := map[string]any{"data": data}
	return makeRaw(t, outer)
}

func wrapResults(t *testing.T, results []map[string]any) []byte {
	t.Helper()
	return wrapData(t, map[string]any{"results": results})
}

// ---------------------------------------------------------------------------
// FilterSearchHitsByRepoRef
// ---------------------------------------------------------------------------

func TestFilterSearchHitsByRepoRef_EmptyRepoRef_ReturnsAll(t *testing.T) {
	t.Parallel()
	hits := []SearchHit{
		{Node: SearchNode{ID: "a", ArtifactRef: "github.com/foo/bar@main", Branch: "main"}},
		{Node: SearchNode{ID: "b", ArtifactRef: "github.com/baz/qux@main", Branch: "main"}},
	}
	got := FilterSearchHitsByRepoRef(hits, core.ArtifactRef{})
	if len(got) != 2 {
		t.Fatalf("want 2 hits, got %d", len(got))
	}
}

func TestFilterSearchHitsByRepoRef_MatchingArtifactID_FiltersOthers(t *testing.T) {
	t.Parallel()
	ref := core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: "main"}
	hits := []SearchHit{
		{Node: SearchNode{ID: "a", ArtifactRef: "github.com/foo/bar@main", Branch: "main"}},
		{Node: SearchNode{ID: "b", ArtifactRef: "github.com/baz/qux@main", Branch: "main"}},
	}
	got := FilterSearchHitsByRepoRef(hits, ref)
	if len(got) != 1 {
		t.Fatalf("want 1 hit, got %d", len(got))
	}
	if got[0].Node.ID != "a" {
		t.Errorf("want hit 'a', got %q", got[0].Node.ID)
	}
}

func TestFilterSearchHitsByRepoRef_NoBranchFilter_AllBranchesPass(t *testing.T) {
	t.Parallel()
	// repoRef.String() == "github.com/foo/bar" (no branch suffix when Branch is empty).
	// Dgraph stores artifact_ref as "github.com/foo/bar" (without the @branch suffix),
	// so node.ArtifactRef must equal repoRef.String() for a match.
	ref := core.ArtifactRef{ArtifactID: "github.com/foo/bar"}
	hits := []SearchHit{
		{Node: SearchNode{ID: "a", ArtifactRef: "github.com/foo/bar", Branch: "main"}},
		{Node: SearchNode{ID: "b", ArtifactRef: "github.com/foo/bar", Branch: "dev"}},
	}
	got := FilterSearchHitsByRepoRef(hits, ref)
	if len(got) != 2 {
		t.Fatalf("want 2 hits (both match artifact, no branch filter), got %d", len(got))
	}
}

// ---------------------------------------------------------------------------
// FilterSearchRawByRepoRef
// ---------------------------------------------------------------------------

func TestFilterSearchRawByRepoRef_EmptyRepoRef_ReturnsUnchanged(t *testing.T) {
	t.Parallel()
	raw := []byte(`{"results":[{"id":"a"}]}`)
	got, err := FilterSearchRawByRepoRef(raw, core.ArtifactRef{})
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if string(got) != string(raw) {
		t.Errorf("want unchanged, got %s", got)
	}
}

func TestFilterSearchRawByRepoRef_EmptyRaw_ReturnsEmpty(t *testing.T) {
	t.Parallel()
	got, err := FilterSearchRawByRepoRef(nil, core.ArtifactRef{ArtifactID: "github.com/foo/bar"})
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if got != nil {
		t.Errorf("want nil, got %v", got)
	}
}

func TestFilterSearchRawByRepoRef_Filters_Results(t *testing.T) {
	t.Parallel()
	ref := core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: "main"}
	raw := makeRaw(t, map[string]any{
		"results": []map[string]any{
			{"id": "a", "artifact_ref": "github.com/foo/bar@main", "branch": "main"},
			{"id": "b", "artifact_ref": "github.com/baz/qux@main", "branch": "main"},
		},
	})
	got, err := FilterSearchRawByRepoRef(raw, ref)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	var out map[string]any
	if err := json.Unmarshal(got, &out); err != nil {
		t.Fatalf("unmarshal: %v", err)
	}
	results, _ := out["results"].([]any)
	if len(results) != 1 {
		t.Fatalf("want 1 result, got %d", len(results))
	}
}

func TestFilterSearchRawByRepoRef_InvalidJSON_ReturnsError(t *testing.T) {
	t.Parallel()
	ref := core.ArtifactRef{ArtifactID: "github.com/foo/bar"}
	_, err := FilterSearchRawByRepoRef([]byte(`not json`), ref)
	if err == nil {
		t.Fatal("want error for invalid JSON, got nil")
	}
}

// ---------------------------------------------------------------------------
// DecodeSearchHits
// ---------------------------------------------------------------------------

func TestDecodeSearchHits_SingleRoot_ReturnsHits(t *testing.T) {
	t.Parallel()
	nodes := []map[string]any{
		{"id": "a", "artifact_ref": "github.com/foo/bar@main", "node_type": "block"},
		{"id": "b", "artifact_ref": "github.com/foo/bar@main", "node_type": "block"},
	}
	raw := wrapResults(t, nodes)
	hits, err := DecodeSearchHits(raw, "block", normalize.SearchSourceKeyword, 10)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(hits) != 2 {
		t.Fatalf("want 2 hits, got %d", len(hits))
	}
	if hits[0].Node.NodeType != "block" {
		t.Errorf("want NodeType 'block', got %q", hits[0].Node.NodeType)
	}
	if hits[0].Source != normalize.SearchSourceKeyword {
		t.Errorf("want source keyword, got %q", hits[0].Source)
	}
	if hits[0].Rank != 1 {
		t.Errorf("want rank 1, got %d", hits[0].Rank)
	}
	if hits[1].Rank != 2 {
		t.Errorf("want rank 2, got %d", hits[1].Rank)
	}
}

func TestDecodeSearchHits_AnyNodeType_DecodesMultiRoot(t *testing.T) {
	t.Parallel()
	data := map[string]any{
		"blocks":   []map[string]any{{"id": "b1", "artifact_ref": "r"}},
		"packages": []map[string]any{{"id": "p1", "artifact_ref": "r"}},
		"projects": []map[string]any{{"id": "pr1", "artifact_ref": "r"}},
	}
	raw := wrapData(t, data)
	hits, err := DecodeSearchHits(raw, "any", normalize.SearchSourceVector, 5)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(hits) != 3 {
		t.Fatalf("want 3 hits (1 block + 1 package + 1 project), got %d", len(hits))
	}
	nodeTypes := map[string]bool{}
	for _, h := range hits {
		nodeTypes[h.Node.NodeType] = true
	}
	for _, nt := range []string{"block", "package", "project"} {
		if !nodeTypes[nt] {
			t.Errorf("missing node_type %q in hits", nt)
		}
	}
}

func TestDecodeSearchHits_InvalidJSON_ReturnsError(t *testing.T) {
	t.Parallel()
	_, err := DecodeSearchHits([]byte(`not json`), "block", normalize.SearchSourceKeyword, 10)
	if err == nil {
		t.Fatal("want error for invalid JSON, got nil")
	}
}

func TestDecodeSearchHits_WithErrors_ReturnsError(t *testing.T) {
	t.Parallel()
	raw := makeRaw(t, map[string]any{
		"errors": []map[string]any{{"message": "something went wrong"}},
	})
	_, err := DecodeSearchHits(raw, "block", normalize.SearchSourceKeyword, 10)
	if err == nil {
		t.Fatal("want error, got nil")
	}
	if !strings.Contains(err.Error(), "something went wrong") {
		t.Errorf("want error to mention the message, got %q", err.Error())
	}
}

// ---------------------------------------------------------------------------
// MergeSearchHits
// ---------------------------------------------------------------------------

func TestMergeSearchHits_Deduplication_MergesOnKey(t *testing.T) {
	t.Parallel()
	node := SearchNode{ID: "a", ArtifactRef: "github.com/foo/bar@main", Branch: "main", NodeType: "block"}
	hits := []SearchHit{
		{Node: node, Source: normalize.SearchSourceKeyword, Rank: 1, SourceLimit: 10},
		{Node: node, Source: normalize.SearchSourceVector, Rank: 2, SourceLimit: 10},
	}
	results, deduped := MergeSearchHits(hits, 100)
	if len(results) != 1 {
		t.Fatalf("want 1 deduped result, got %d", len(results))
	}
	if deduped != 1 {
		t.Errorf("want 1 deduped, got %d", deduped)
	}
	if results[0].Metadata.TotalHits != 2 {
		t.Errorf("want TotalHits=2, got %d", results[0].Metadata.TotalHits)
	}
}

func TestMergeSearchHits_MaxResults_Truncates(t *testing.T) {
	t.Parallel()
	hits := []SearchHit{
		{Node: SearchNode{ID: "a", ArtifactRef: "r", NodeType: "block"}, Source: normalize.SearchSourceKeyword, Rank: 1, SourceLimit: 10},
		{Node: SearchNode{ID: "b", ArtifactRef: "r", NodeType: "block"}, Source: normalize.SearchSourceKeyword, Rank: 2, SourceLimit: 10},
		{Node: SearchNode{ID: "c", ArtifactRef: "r", NodeType: "block"}, Source: normalize.SearchSourceKeyword, Rank: 3, SourceLimit: 10},
	}
	results, _ := MergeSearchHits(hits, 2)
	if len(results) != 2 {
		t.Fatalf("want 2 results (truncated), got %d", len(results))
	}
}

func TestMergeSearchHits_EmptyIDsSkipped(t *testing.T) {
	t.Parallel()
	hits := []SearchHit{
		{Node: SearchNode{ID: "", ArtifactRef: "r", NodeType: "block"}, Source: normalize.SearchSourceKeyword, Rank: 1, SourceLimit: 10},
		{Node: SearchNode{ID: "b", ArtifactRef: "r", NodeType: "block"}, Source: normalize.SearchSourceKeyword, Rank: 2, SourceLimit: 10},
	}
	results, _ := MergeSearchHits(hits, 100)
	if len(results) != 1 {
		t.Fatalf("want 1 result (empty ID skipped), got %d", len(results))
	}
}

func TestMergeSearchHits_SortsByScore(t *testing.T) {
	t.Parallel()
	// Rank 1 = higher score than rank 3
	hits := []SearchHit{
		{Node: SearchNode{ID: "a", ArtifactRef: "r", NodeType: "block"}, Source: normalize.SearchSourceKeyword, Rank: 3, SourceLimit: 10},
		{Node: SearchNode{ID: "b", ArtifactRef: "r", NodeType: "block"}, Source: normalize.SearchSourceKeyword, Rank: 1, SourceLimit: 10},
	}
	results, _ := MergeSearchHits(hits, 100)
	if len(results) != 2 {
		t.Fatalf("want 2 results, got %d", len(results))
	}
	if results[0].ID != "b" {
		t.Errorf("want 'b' (rank 1, higher score) first, got %q", results[0].ID)
	}
}

// ---------------------------------------------------------------------------
// ScoreFromRank
// ---------------------------------------------------------------------------

func TestScoreFromRank_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name  string
		rank  int
		limit int
		want  int
	}{
		{"rank1_limit10", 1, 10, 10},
		{"rank10_limit10", 10, 10, 1},
		{"rank11_limit10_clampZero", 11, 10, 0},
		{"zeroRank_returnsZero", 0, 10, 0},
		{"zeroLimit_returnsZero", 1, 0, 0},
		{"negativeRank_returnsZero", -1, 10, 0},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := ScoreFromRank(tc.rank, tc.limit)
			if got != tc.want {
				t.Errorf("ScoreFromRank(%d,%d) = %d, want %d", tc.rank, tc.limit, got, tc.want)
			}
		})
	}
}

// ---------------------------------------------------------------------------
// SummarizeRaw
// ---------------------------------------------------------------------------

func TestSummarizeRaw_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name string
		raw  string
		max  int
		want string
	}{
		{"short_passthrough", "hello", 100, "hello"},
		{"exact_passthrough", "hello", 5, "hello"},
		{"truncated_appendsEllipsis", "hello world", 5, "hello…"},
		{"zeroMax_returnsEmpty", "hello", 0, ""},
		{"empty_returnsEmpty", "", 10, ""},
		{"whitespace_trimmed", "  hi  ", 100, "hi"},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := SummarizeRaw([]byte(tc.raw), tc.max)
			if got != tc.want {
				t.Errorf("SummarizeRaw(%q,%d) = %q, want %q", tc.raw, tc.max, got, tc.want)
			}
		})
	}
}

// ---------------------------------------------------------------------------
// Internal helpers (exercised via exported functions above, but test boundary
// cases explicitly where useful)
// ---------------------------------------------------------------------------

func TestNestedMap_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	t.Run("nil_payload", func(t *testing.T) {
		t.Parallel()
		if got := nestedMap(nil, "key"); got != nil {
			t.Errorf("want nil, got %v", got)
		}
	})
	t.Run("missing_key", func(t *testing.T) {
		t.Parallel()
		m := map[string]any{"other": "value"}
		if got := nestedMap(m, "key"); got != nil {
			t.Errorf("want nil, got %v", got)
		}
	})
	t.Run("non_map_value", func(t *testing.T) {
		t.Parallel()
		m := map[string]any{"key": "not-a-map"}
		if got := nestedMap(m, "key"); got != nil {
			t.Errorf("want nil for non-map value, got %v", got)
		}
	})
	t.Run("present_key", func(t *testing.T) {
		t.Parallel()
		inner := map[string]any{"a": 1}
		m := map[string]any{"key": inner}
		got := nestedMap(m, "key")
		if got == nil {
			t.Fatal("want non-nil")
		}
		if got["a"] != 1 {
			t.Errorf("want inner map, got %v", got)
		}
	})
}

func TestStringAnyField_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name   string
		fields map[string]any
		key    string
		want   string
	}{
		{"nil_fields", nil, "k", ""},
		{"missing_key", map[string]any{"other": "v"}, "k", ""},
		{"non_string_value", map[string]any{"k": 42}, "k", ""},
		{"present_string", map[string]any{"k": "  hello  "}, "k", "hello"},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := stringAnyField(tc.fields, tc.key)
			if got != tc.want {
				t.Errorf("stringAnyField(%v,%q) = %q, want %q", tc.fields, tc.key, got, tc.want)
			}
		})
	}
}

func TestRepoBranchIDKey_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name   string
		repo   string
		branch string
		id     string
		want   string
	}{
		{"all_present", "github.com/foo/bar@main", "main", "abc", "github.com/foo/bar@main\x00main\x00abc"},
		{"empty_branch", "github.com/foo/bar@main", "", "abc", "github.com/foo/bar@main\x00\x00abc"},
		{"whitespace_trimmed", "  r  ", "  b  ", "  i  ", "r\x00b\x00i"},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := repoBranchIDKey(tc.repo, tc.branch, tc.id)
			if got != tc.want {
				t.Errorf("repoBranchIDKey = %q, want %q", got, tc.want)
			}
		})
	}
}

func TestMatchesSearchRepoRef_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name string
		node SearchNode
		ref  core.ArtifactRef
		want bool
	}{
		{
			"empty_ref_matches_all",
			SearchNode{ArtifactRef: "github.com/foo/bar@main", Branch: "main"},
			core.ArtifactRef{},
			true,
		},
		{
			"matching_artifact_and_branch",
			SearchNode{ArtifactRef: "github.com/foo/bar@main", Branch: "main"},
			core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: "main"},
			true,
		},
		{
			"mismatched_artifact_ref",
			SearchNode{ArtifactRef: "github.com/baz/qux@main", Branch: "main"},
			core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: "main"},
			false,
		},
		{
			// repoRef.String() == "github.com/foo/bar" when Branch is empty.
			// node.ArtifactRef must equal that string for a match.
			"matching_artifact_no_branch_filter",
			SearchNode{ArtifactRef: "github.com/foo/bar", Branch: "dev"},
			core.ArtifactRef{ArtifactID: "github.com/foo/bar"},
			true,
		},
		{
			"mismatched_branch",
			SearchNode{ArtifactRef: "github.com/foo/bar@main", Branch: "dev"},
			core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: "main"},
			false,
		},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := matchesSearchRepoRef(tc.node, tc.ref)
			if got != tc.want {
				t.Errorf("matchesSearchRepoRef = %v, want %v", got, tc.want)
			}
		})
	}
}
