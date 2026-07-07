package artifact

import (
	"context"
	"fmt"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// ---------------------------------------------------------------------------
// BuildListMetadataQuery
// ---------------------------------------------------------------------------

// TestBuildListMetadataQuery_Format verifies the query contains the required
// type predicate and the supplied limit value.
func TestBuildListMetadataQuery_Format(t *testing.T) {
	t.Parallel()
	got := BuildListMetadataQuery(50)
	if !strings.Contains(got, "type(artifact.Metadata)") {
		t.Errorf("expected output to contain type(artifact.Metadata), got:\n%s", got)
	}
	if !strings.Contains(got, "first: 50") {
		t.Errorf("expected output to contain first: 50, got:\n%s", got)
	}
}

// TestBuildListMetadataQuery_LimitSubstituted verifies limit substitution for several values.
func TestBuildListMetadataQuery_LimitSubstituted(t *testing.T) {
	t.Parallel()
	tests := []struct {
		limit int
		want  string
	}{
		{1, "first: 1"},
		{200, "first: 200"},
	}
	for _, tc := range tests {
		tc := tc
		t.Run(fmt.Sprintf("limit=%d", tc.limit), func(t *testing.T) {
			t.Parallel()
			got := BuildListMetadataQuery(tc.limit)
			if !strings.Contains(got, tc.want) {
				t.Errorf("BuildListMetadataQuery(%d) missing %q in:\n%s", tc.limit, tc.want, got)
			}
		})
	}
}

// ---------------------------------------------------------------------------
// BuildListProjectFallbackQuery
// ---------------------------------------------------------------------------

// TestBuildListProjectFallbackQuery_Format verifies type clause, limit, and filter.
func TestBuildListProjectFallbackQuery_Format(t *testing.T) {
	t.Parallel()
	got := BuildListProjectFallbackQuery(20)
	if !strings.Contains(got, "type(code.Project)") {
		t.Errorf("expected output to contain type(code.Project), got:\n%s", got)
	}
	if !strings.Contains(got, "first: 20") {
		t.Errorf("expected output to contain first: 20, got:\n%s", got)
	}
	if !strings.Contains(got, "@filter(") {
		t.Errorf("expected output to contain @filter(, got:\n%s", got)
	}
}

// ---------------------------------------------------------------------------
// artifactBranchKey (package-private — tested here by package access)
// ---------------------------------------------------------------------------

// TestArtifactBranchKey_Separates verifies distinct inputs produce distinct keys.
func TestArtifactBranchKey_Separates(t *testing.T) {
	t.Parallel()
	k1 := artifactBranchKey("github.com/foo/bar", "main")
	k2 := artifactBranchKey("github.com/foo/bar", "feat")
	k3 := artifactBranchKey("github.com/foo/bar2", "main")
	if k1 == k2 {
		t.Error("different branches should produce different keys")
	}
	if k1 == k3 {
		t.Error("different repos should produce different keys")
	}
}

// TestArtifactBranchKey_TrimsWhitespace verifies leading/trailing spaces are normalised.
func TestArtifactBranchKey_TrimsWhitespace(t *testing.T) {
	t.Parallel()
	k1 := artifactBranchKey("  a  ", "  b  ")
	k2 := artifactBranchKey("a", "b")
	if k1 != k2 {
		t.Errorf("expected trimmed keys to be equal: %q vs %q", k1, k2)
	}
}

// ---------------------------------------------------------------------------
// decodeListMetadata (package-private)
// ---------------------------------------------------------------------------

// TestDecodeListMetadata_EmptyInput verifies nil input returns nil without error.
func TestDecodeListMetadata_EmptyInput(t *testing.T) {
	t.Parallel()
	items, err := decodeListMetadata(nil)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(items) != 0 {
		t.Errorf("expected empty slice, got %d items", len(items))
	}
}

// TestDecodeListMetadata_ParsesRows verifies core fields are populated and Source is set.
func TestDecodeListMetadata_ParsesRows(t *testing.T) {
	t.Parallel()
	raw := []byte(`{"repos":[{"artifact_ref":"github.com/foo/bar","branch":"main","source_url":"https://example.com","enrichment_mode":"full_enrichment"}]}`)
	items, err := decodeListMetadata(raw)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(items) != 1 {
		t.Fatalf("expected 1 item, got %d", len(items))
	}
	item := items[0]
	if item.ArtifactRef != "github.com/foo/bar" {
		t.Errorf("ArtifactRef: got %q, want %q", item.ArtifactRef, "github.com/foo/bar")
	}
	if item.Branch != "main" {
		t.Errorf("Branch: got %q, want %q", item.Branch, "main")
	}
	if item.Source != "artifact.Metadata" {
		t.Errorf("Source: got %q, want %q", item.Source, "artifact.Metadata")
	}
	if item.SourceURL != "https://example.com" {
		t.Errorf("SourceURL: got %q, want %q", item.SourceURL, "https://example.com")
	}
}

// TestDecodeListMetadata_ParsesNestedDataWrapper verifies the {"data":{"repos":[...]}} wrapper path.
func TestDecodeListMetadata_ParsesNestedDataWrapper(t *testing.T) {
	t.Parallel()
	raw := []byte(`{"data":{"repos":[{"artifact_ref":"github.com/a/b","branch":"main"}]}}`)
	items, err := decodeListMetadata(raw)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(items) != 1 {
		t.Fatalf("expected 1 item, got %d", len(items))
	}
	if items[0].ArtifactRef != "github.com/a/b" {
		t.Errorf("ArtifactRef: got %q, want %q", items[0].ArtifactRef, "github.com/a/b")
	}
}

// TestDecodeListMetadata_DeduplicatesRows verifies duplicate artifact_ref+branch pairs are collapsed.
func TestDecodeListMetadata_DeduplicatesRows(t *testing.T) {
	t.Parallel()
	raw := []byte(`{"repos":[` +
		`{"artifact_ref":"github.com/foo/bar","branch":"main"},` +
		`{"artifact_ref":"github.com/foo/bar","branch":"main"},` +
		`{"artifact_ref":"github.com/foo/bar","branch":"feat"}` +
		`]}`)
	items, err := decodeListMetadata(raw)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(items) != 2 {
		t.Errorf("expected 2 deduplicated items, got %d", len(items))
	}
}

// TestDecodeListMetadata_SkipsEmptyArtifactRef verifies rows with blank artifact_ref are dropped.
func TestDecodeListMetadata_SkipsEmptyArtifactRef(t *testing.T) {
	t.Parallel()
	raw := []byte(`{"repos":[{"artifact_ref":"","branch":"main"},{"artifact_ref":"github.com/a/b","branch":"main"}]}`)
	items, err := decodeListMetadata(raw)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(items) != 1 {
		t.Errorf("expected 1 item (empty ref skipped), got %d", len(items))
	}
}

// TestDecodeListMetadata_ErrorOnQueryErrors verifies DQL errors payload surfaces as an error.
func TestDecodeListMetadata_ErrorOnQueryErrors(t *testing.T) {
	t.Parallel()
	raw := []byte(`{"errors":[{"message":"some dgraph error"}]}`)
	_, err := decodeListMetadata(raw)
	if err == nil {
		t.Fatal("expected error for DQL errors payload, got nil")
	}
}

// TestDecodeListMetadata_DecodesLLMCostSummary verifies a non-zero cost summary JSON is decoded.
// The JSON must match core.LLMCostSummary shape: {"latest_run":{...},"lineage":{...}}.
// Using summary_calls=1 in latest_run makes IsZero() return false so the pointer is non-nil.
func TestDecodeListMetadata_DecodesLLMCostSummary(t *testing.T) {
	t.Parallel()
	summaryJSON := `{"latest_run":{"summary_calls":1}}`
	raw := []byte(fmt.Sprintf(`{"repos":[{"artifact_ref":"github.com/a/b","branch":"main","llm_cost_summary":%q}]}`, summaryJSON))
	items, err := decodeListMetadata(raw)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(items) != 1 {
		t.Fatalf("expected 1 item, got %d", len(items))
	}
	if items[0].LLMCostSummary == nil {
		t.Error("expected non-nil LLMCostSummary")
	}
}

// ---------------------------------------------------------------------------
// decodeProjectFallback (package-private)
// ---------------------------------------------------------------------------

// TestDecodeProjectFallback_EmptyInput verifies nil input returns nil without error.
func TestDecodeProjectFallback_EmptyInput(t *testing.T) {
	t.Parallel()
	items, err := decodeProjectFallback(nil)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(items) != 0 {
		t.Errorf("expected empty slice, got %d items", len(items))
	}
}

// TestDecodeProjectFallback_ParsesRefs verifies ArtifactRef, Branch, Source are set correctly.
func TestDecodeProjectFallback_ParsesRefs(t *testing.T) {
	t.Parallel()
	raw := []byte(`{"projects":[{"artifact_ref":"github.com/foo/bar","branch":"main"}]}`)
	items, err := decodeProjectFallback(raw)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(items) != 1 {
		t.Fatalf("expected 1 item, got %d", len(items))
	}
	item := items[0]
	if item.ArtifactRef != "github.com/foo/bar" {
		t.Errorf("ArtifactRef: got %q, want %q", item.ArtifactRef, "github.com/foo/bar")
	}
	if item.Branch != "main" {
		t.Errorf("Branch: got %q, want %q", item.Branch, "main")
	}
	if item.Source != "code.Project" {
		t.Errorf("Source: got %q, want %q", item.Source, "code.Project")
	}
}

// TestDecodeProjectFallback_ParsesNestedDataWrapper verifies the {"data":{"projects":[...]}} path.
func TestDecodeProjectFallback_ParsesNestedDataWrapper(t *testing.T) {
	t.Parallel()
	raw := []byte(`{"data":{"projects":[{"artifact_ref":"github.com/a/b","branch":"feat"}]}}`)
	items, err := decodeProjectFallback(raw)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(items) != 1 {
		t.Fatalf("expected 1 item, got %d", len(items))
	}
	if items[0].Branch != "feat" {
		t.Errorf("Branch: got %q, want %q", items[0].Branch, "feat")
	}
}

// TestDecodeProjectFallback_DeduplicatesRows verifies duplicate artifact+branch pairs are collapsed.
func TestDecodeProjectFallback_DeduplicatesRows(t *testing.T) {
	t.Parallel()
	raw := []byte(`{"projects":[` +
		`{"artifact_ref":"github.com/a/b","branch":"main"},` +
		`{"artifact_ref":"github.com/a/b","branch":"main"},` +
		`{"artifact_ref":"github.com/a/b","branch":"feat"}` +
		`]}`)
	items, err := decodeProjectFallback(raw)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(items) != 2 {
		t.Errorf("expected 2 deduplicated items, got %d", len(items))
	}
}

// TestDecodeProjectFallback_SkipsEmptyArtifactRef verifies blank refs are dropped.
func TestDecodeProjectFallback_SkipsEmptyArtifactRef(t *testing.T) {
	t.Parallel()
	raw := []byte(`{"projects":[{"artifact_ref":"","branch":"main"},{"artifact_ref":"github.com/a/b","branch":"main"}]}`)
	items, err := decodeProjectFallback(raw)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(items) != 1 {
		t.Errorf("expected 1 item (empty ref skipped), got %d", len(items))
	}
}

// TestDecodeProjectFallback_ErrorOnQueryErrors verifies DQL errors payload surfaces as error.
func TestDecodeProjectFallback_ErrorOnQueryErrors(t *testing.T) {
	t.Parallel()
	raw := []byte(`{"errors":[{"message":"dgraph error"}]}`)
	_, err := decodeProjectFallback(raw)
	if err == nil {
		t.Fatal("expected error for DQL errors payload, got nil")
	}
}

// ---------------------------------------------------------------------------
// queryMetadataRows (package-private)
// ---------------------------------------------------------------------------

// TestQueryMetadataRows_NilStorageReturnsError verifies nil storage is rejected.
func TestQueryMetadataRows_NilStorageReturnsError(t *testing.T) {
	t.Parallel()
	_, err := queryMetadataRows(context.Background(), nil, "query")
	if err == nil {
		t.Fatal("expected error when storage is nil")
	}
}

// TestQueryMetadataRows_StorageErrorPropagates verifies Query errors bubble up.
func TestQueryMetadataRows_StorageErrorPropagates(t *testing.T) {
	t.Parallel()
	st := &stubStorage{queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
		return nil, fmt.Errorf("storage fail")
	}}
	_, err := queryMetadataRows(context.Background(), st, "query")
	if err == nil {
		t.Fatal("expected storage error to propagate")
	}
	if !strings.Contains(err.Error(), "storage fail") {
		t.Errorf("expected error to mention storage fail, got: %v", err)
	}
}

// TestQueryMetadataRows_ParsesResult verifies decoded items are returned on success.
func TestQueryMetadataRows_ParsesResult(t *testing.T) {
	t.Parallel()
	raw := []byte(`{"repos":[{"artifact_ref":"github.com/a/b","branch":"main"}]}`)
	st := &stubStorage{queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
		return raw, nil
	}}
	items, err := queryMetadataRows(context.Background(), st, "query")
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(items) != 1 {
		t.Fatalf("expected 1 item, got %d", len(items))
	}
}

// ---------------------------------------------------------------------------
// ArtifactListItem struct field count = 21
// ---------------------------------------------------------------------------

// TestArtifactListItem_FieldCount asserts all 21 documented fields exist by
// constructing a literal with every field set. Any addition or removal causes
// a compile error here, making the check zero-cost at runtime.
func TestArtifactListItem_FieldCount(t *testing.T) {
	t.Parallel()
	_ = ArtifactListItem{
		ArtifactRef:          "ref",
		Branch:               "main",
		CurrentSnapshot:      1,
		IngestSnapshot:       2,
		LLMCostSummary:       (*core.LLMCostSummary)(nil),
		LatestTag:            "v1.0.0",
		LatestRelease:        "v1.0.0",
		SourceURL:            "https://example.com",
		ArtifactSubpath:      "sub",
		TargetCommit:         "abc",
		LastProcessedCommit:  "def",
		LastProcessedTag:     "v0.9",
		LastStructuralCommit: "ghi",
		ModuleVersion:        "v1",
		GitDescribe:          "v1-3-gabcdef",
		UpdatePolicy:         "latest",
		EnrichmentMode:       "full",
		EnrichmentStatus:     "done",
		SummaryAvailable:     true,
		ProcessedAt:          "2024-01-01T00:00:00Z",
		Source:               "artifact.Metadata",
	}
}

// ---------------------------------------------------------------------------
// ExecuteList
// ---------------------------------------------------------------------------

// TestExecuteList_UsesMetadataPath verifies the primary metadata path returns items
// with Source="artifact.Metadata".
func TestExecuteList_UsesMetadataPath(t *testing.T) {
	t.Parallel()
	raw := []byte(`{"repos":[{"artifact_ref":"github.com/a/b","branch":"main"}]}`)
	st := &stubStorage{queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
		return raw, nil
	}}
	items, err := ExecuteList(context.Background(), st, 50)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(items) != 1 {
		t.Fatalf("expected 1 item, got %d", len(items))
	}
	if items[0].Source != "artifact.Metadata" {
		t.Errorf("Source: got %q, want artifact.Metadata", items[0].Source)
	}
}

// TestExecuteList_FallsBackToProjectWhenMetadataEmpty verifies that an empty
// metadata result triggers the fallback query with Source="code.Project".
func TestExecuteList_FallsBackToProjectWhenMetadataEmpty(t *testing.T) {
	t.Parallel()
	callCount := 0
	st := &stubStorage{queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
		callCount++
		if callCount == 1 {
			// Primary metadata query: empty.
			return []byte(`{"repos":[]}`), nil
		}
		// Fallback projects query.
		return []byte(`{"projects":[{"artifact_ref":"github.com/a/b","branch":"main"}]}`), nil
	}}
	items, err := ExecuteList(context.Background(), st, 50)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(items) != 1 {
		t.Fatalf("expected 1 item from fallback, got %d", len(items))
	}
	if items[0].Source != "code.Project" {
		t.Errorf("Source: got %q, want code.Project", items[0].Source)
	}
}

// TestExecuteList_DoesNotMergePrimaryAndFallback verifies that when metadata is
// empty the result is purely the fallback (replace semantics, not merge).
func TestExecuteList_DoesNotMergePrimaryAndFallback(t *testing.T) {
	t.Parallel()
	callCount := 0
	st := &stubStorage{queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
		callCount++
		if callCount == 1 {
			return []byte(`{"repos":[]}`), nil
		}
		return []byte(`{"projects":[{"artifact_ref":"github.com/a/b","branch":"main"},{"artifact_ref":"github.com/c/d","branch":"feat"}]}`), nil
	}}
	items, err := ExecuteList(context.Background(), st, 50)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(items) != 2 {
		t.Errorf("expected 2 items from fallback-replace, got %d", len(items))
	}
	for _, item := range items {
		if item.Source != "code.Project" {
			t.Errorf("expected all items to have Source=code.Project, got %q", item.Source)
		}
	}
}

// TestExecuteList_SortsByThreeTuple verifies the result is sorted by
// (ArtifactRef, Branch, Source) in ascending order.
func TestExecuteList_SortsByThreeTuple(t *testing.T) {
	t.Parallel()
	raw := []byte(`{"repos":[` +
		`{"artifact_ref":"github.com/z/z","branch":"main"},` +
		`{"artifact_ref":"github.com/a/a","branch":"feat"},` +
		`{"artifact_ref":"github.com/a/a","branch":"main"}` +
		`]}`)
	st := &stubStorage{queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
		return raw, nil
	}}
	items, err := ExecuteList(context.Background(), st, 50)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(items) != 3 {
		t.Fatalf("expected 3 items, got %d", len(items))
	}
	// Expected order after 3-tuple sort:
	// (github.com/a/a, feat, artifact.Metadata)
	// (github.com/a/a, main, artifact.Metadata)
	// (github.com/z/z, main, artifact.Metadata)
	if items[0].ArtifactRef != "github.com/a/a" || items[0].Branch != "feat" {
		t.Errorf("items[0]: got (%s,%s), want (github.com/a/a,feat)", items[0].ArtifactRef, items[0].Branch)
	}
	if items[1].ArtifactRef != "github.com/a/a" || items[1].Branch != "main" {
		t.Errorf("items[1]: got (%s,%s), want (github.com/a/a,main)", items[1].ArtifactRef, items[1].Branch)
	}
	if items[2].ArtifactRef != "github.com/z/z" {
		t.Errorf("items[2]: got %s, want github.com/z/z", items[2].ArtifactRef)
	}
}

// TestExecuteList_TruncatesToLimit verifies the result is truncated to the supplied limit.
func TestExecuteList_TruncatesToLimit(t *testing.T) {
	t.Parallel()
	raw := []byte(`{"repos":[` +
		`{"artifact_ref":"github.com/a/a","branch":"main"},` +
		`{"artifact_ref":"github.com/b/b","branch":"main"},` +
		`{"artifact_ref":"github.com/c/c","branch":"main"}` +
		`]}`)
	st := &stubStorage{queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
		return raw, nil
	}}
	items, err := ExecuteList(context.Background(), st, 2)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if len(items) != 2 {
		t.Errorf("expected truncation to 2, got %d", len(items))
	}
}

// TestExecuteList_NilStorageReturnsError verifies nil storage produces an error.
func TestExecuteList_NilStorageReturnsError(t *testing.T) {
	t.Parallel()
	_, err := ExecuteList(context.Background(), nil, 50)
	if err == nil {
		t.Fatal("expected error when storage is nil")
	}
}

// TestExecuteList_FallbackStorageErrorPropagates verifies that a storage error
// on the fallback query is surfaced to the caller.
func TestExecuteList_FallbackStorageErrorPropagates(t *testing.T) {
	t.Parallel()
	callCount := 0
	st := &stubStorage{queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
		callCount++
		if callCount == 1 {
			return []byte(`{"repos":[]}`), nil
		}
		return nil, fmt.Errorf("fallback fail")
	}}
	_, err := ExecuteList(context.Background(), st, 50)
	if err == nil {
		t.Fatal("expected fallback error to propagate")
	}
	if !strings.Contains(err.Error(), "fallback fail") {
		t.Errorf("expected error to mention fallback fail, got: %v", err)
	}
}
