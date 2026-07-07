// Package artifact provides tests for the artifact metadata normalizer and executor.
package artifact

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// metadataTestStorage embeds stubStorage and overrides LoadArtifactMetadata
// so tests can inject arbitrary return values without touching overview_test.go.
type metadataTestStorage struct {
	*stubStorage
	loadFn func(ctx context.Context, ref core.ArtifactRef) (core.ArtifactMetadata, bool, error)
}

func (m *metadataTestStorage) LoadArtifactMetadata(ctx context.Context, ref core.ArtifactRef) (core.ArtifactMetadata, bool, error) {
	if m.loadFn != nil {
		return m.loadFn(ctx, ref)
	}
	return core.ArtifactMetadata{}, false, nil
}

// TestNormalizeMetadataItem_AllFieldsPopulated verifies that every string field is
// trimmed, every non-zero timestamp is formatted as RFC3339Nano UTC, and a
// non-empty LLMCostSummary is decoded into the structured pointer.
func TestNormalizeMetadataItem_AllFieldsPopulated(t *testing.T) {
	t.Parallel()

	now := time.Date(2026, 5, 11, 12, 0, 0, 500, time.UTC)
	costJSON := `{"latest_run":{"summary_calls":1,"usage":{"input_tokens":10,"output_tokens":5}}}`

	metadata := core.ArtifactMetadata{
		ArtifactRef:          core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"},
		SourceURL:            " https://github.com/example/repo  ",
		ArtifactSubpath:      " sub/path ",
		CurrentSnapshot:      42,
		IngestSnapshot:       7,
		TargetCommit:         " abc123 ",
		LastProcessedCommit:  " def456 ",
		LastProcessedTag:     " v1.0.0 ",
		LastStructuralCommit: " str789 ",
		LastEmbeddingCommit:  " emb012 ",
		LastEnrichmentCommit: " enr345 ",
		LatestTag:            " v2.0.0 ",
		LatestRelease:        " v2.0.0 ",
		ModuleVersion:        " v2.0.0 ",
		GitDescribe:          " v2.0.0-5-gabcdef ",
		EnrichmentMode:       " full_enrichment ",
		SummaryAvailable:     true,
		EmbeddingMode:        " text-embedding-3-small ",
		EnrichmentStatus:     core.EnrichmentStatus("completed"),
		EnrichmentError:      " some error ",
		EnrichmentModels:     ` {"summary":"gpt-4"} `,
		EmbeddingModel:       " text-embedding-3-small ",
		EnrichmentStartedAt:  now,
		EnrichmentEndedAt:    now.Add(time.Minute),
		ProcessedAt:          now.Add(2 * time.Minute),
		LLMCostSummary:       costJSON,
	}

	item, err := NormalizeMetadataItem(metadata)
	if err != nil {
		t.Fatalf("NormalizeMetadataItem returned unexpected error: %v", err)
	}

	// Verify ArtifactRef string form.
	if want := "github.com/example/repo@main"; item.ArtifactRef != want {
		t.Errorf("ArtifactRef = %q, want %q", item.ArtifactRef, want)
	}
	if item.Branch != "main" {
		t.Errorf("Branch = %q, want %q", item.Branch, "main")
	}

	// Verify snapshot integers.
	if item.CurrentSnapshot != 42 {
		t.Errorf("CurrentSnapshot = %d, want 42", item.CurrentSnapshot)
	}
	if item.IngestSnapshot != 7 {
		t.Errorf("IngestSnapshot = %d, want 7", item.IngestSnapshot)
	}

	// Verify trimmed string fields.
	checkTrimmed := []struct {
		name string
		got  string
		want string
	}{
		{"SourceURL", item.SourceURL, "https://github.com/example/repo"},
		{"ArtifactSubpath", item.ArtifactSubpath, "sub/path"},
		{"TargetCommit", item.TargetCommit, "abc123"},
		{"LastProcessedCommit", item.LastProcessedCommit, "def456"},
		{"LastProcessedTag", item.LastProcessedTag, "v1.0.0"},
		{"LastStructuralCommit", item.LastStructuralCommit, "str789"},
		{"LastEmbeddingCommit", item.LastEmbeddingCommit, "emb012"},
		{"LastEnrichmentCommit", item.LastEnrichmentCommit, "enr345"},
		{"LatestTag", item.LatestTag, "v2.0.0"},
		{"LatestRelease", item.LatestRelease, "v2.0.0"},
		{"ModuleVersion", item.ModuleVersion, "v2.0.0"},
		{"GitDescribe", item.GitDescribe, "v2.0.0-5-gabcdef"},
		{"EnrichmentMode", item.EnrichmentMode, "full_enrichment"},
		{"EmbeddingMode", item.EmbeddingMode, "text-embedding-3-small"},
		{"EnrichmentStatus", item.EnrichmentStatus, "completed"},
		{"EnrichmentError", item.EnrichmentError, "some error"},
		{"EmbeddingModel", item.EmbeddingModel, "text-embedding-3-small"},
	}
	for _, tc := range checkTrimmed {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if tc.got != tc.want {
				t.Errorf("%s = %q, want %q", tc.name, tc.got, tc.want)
			}
		})
	}

	// Verify SummaryAvailable passthrough.
	if !item.SummaryAvailable {
		t.Error("SummaryAvailable = false, want true")
	}

	// Verify timestamp formatting.
	wantStarted := now.UTC().Format(time.RFC3339Nano)
	if item.EnrichmentStartedAt != wantStarted {
		t.Errorf("EnrichmentStartedAt = %q, want %q", item.EnrichmentStartedAt, wantStarted)
	}
	wantEnded := now.Add(time.Minute).UTC().Format(time.RFC3339Nano)
	if item.EnrichmentEndedAt != wantEnded {
		t.Errorf("EnrichmentEndedAt = %q, want %q", item.EnrichmentEndedAt, wantEnded)
	}
	wantProcessed := now.Add(2 * time.Minute).UTC().Format(time.RFC3339Nano)
	if item.ProcessedAt != wantProcessed {
		t.Errorf("ProcessedAt = %q, want %q", item.ProcessedAt, wantProcessed)
	}

	// Verify LLMCostSummary decoded.
	if item.LLMCostSummary == nil {
		t.Fatal("LLMCostSummary = nil, want non-nil decoded struct")
	}
	if item.LLMCostSummary.LatestRun.SummaryCalls != 1 {
		t.Errorf("LLMCostSummary.LatestRun.SummaryCalls = %d, want 1", item.LLMCostSummary.LatestRun.SummaryCalls)
	}
}

// TestNormalizeMetadataItem_ZeroTimestampsOmitted verifies that zero-value time.Time
// fields produce empty strings in the output (not the zero-time formatted value).
func TestNormalizeMetadataItem_ZeroTimestampsOmitted(t *testing.T) {
	t.Parallel()

	metadata := core.ArtifactMetadata{
		ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"},
		// EnrichmentStartedAt, EnrichmentEndedAt, ProcessedAt are zero (default).
	}

	item, err := NormalizeMetadataItem(metadata)
	if err != nil {
		t.Fatalf("NormalizeMetadataItem returned unexpected error: %v", err)
	}

	if item.EnrichmentStartedAt != "" {
		t.Errorf("EnrichmentStartedAt = %q for zero time, want empty string", item.EnrichmentStartedAt)
	}
	if item.EnrichmentEndedAt != "" {
		t.Errorf("EnrichmentEndedAt = %q for zero time, want empty string", item.EnrichmentEndedAt)
	}
	if item.ProcessedAt != "" {
		t.Errorf("ProcessedAt = %q for zero time, want empty string", item.ProcessedAt)
	}
}

// TestNormalizeMetadataItem_EmptyCostSummary verifies that an empty LLMCostSummary
// string in ArtifactMetadata results in a nil LLMCostSummary pointer in the output.
func TestNormalizeMetadataItem_EmptyCostSummary(t *testing.T) {
	t.Parallel()

	for _, tc := range []struct {
		name string
		raw  string
	}{
		{"empty_string", ""},
		{"whitespace_only", "   "},
		{"zero_json", "{}"},
	} {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			metadata := core.ArtifactMetadata{
				ArtifactRef:    core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"},
				LLMCostSummary: tc.raw,
			}
			item, err := NormalizeMetadataItem(metadata)
			if err != nil {
				t.Fatalf("NormalizeMetadataItem returned unexpected error: %v", err)
			}
			if item.LLMCostSummary != nil {
				t.Errorf("LLMCostSummary = %v for empty/zero input %q, want nil", item.LLMCostSummary, tc.raw)
			}
		})
	}
}

// TestNormalizeMetadataItem_InvalidCostJSON verifies that malformed LLMCostSummary JSON
// returns an error.
func TestNormalizeMetadataItem_InvalidCostJSON(t *testing.T) {
	t.Parallel()

	metadata := core.ArtifactMetadata{
		ArtifactRef:    core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"},
		LLMCostSummary: `{not valid json`,
	}
	_, err := NormalizeMetadataItem(metadata)
	if err == nil {
		t.Fatal("NormalizeMetadataItem expected error for malformed JSON, got nil")
	}
}

// TestExecuteMetadata_Found verifies that a found metadata row is normalized and returned.
func TestExecuteMetadata_Found(t *testing.T) {
	t.Parallel()

	repoRef := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	stored := core.ArtifactMetadata{
		ArtifactRef:    repoRef,
		EnrichmentMode: "full_enrichment",
	}
	storage := &metadataTestStorage{
		stubStorage: &stubStorage{},
		loadFn: func(_ context.Context, ref core.ArtifactRef) (core.ArtifactMetadata, bool, error) {
			return stored, true, nil
		},
	}

	item, err := ExecuteMetadata(context.Background(), storage, repoRef)
	if err != nil {
		t.Fatalf("ExecuteMetadata returned unexpected error: %v", err)
	}
	if item.ArtifactRef != "github.com/example/repo@main" {
		t.Errorf("ArtifactRef = %q, want %q", item.ArtifactRef, "github.com/example/repo@main")
	}
	if item.EnrichmentMode != "full_enrichment" {
		t.Errorf("EnrichmentMode = %q, want %q", item.EnrichmentMode, "full_enrichment")
	}
}

// TestExecuteMetadata_NotFound verifies that a missing artifact returns a wrapped error.
func TestExecuteMetadata_NotFound(t *testing.T) {
	t.Parallel()

	repoRef := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	storage := &metadataTestStorage{
		stubStorage: &stubStorage{},
		loadFn: func(_ context.Context, _ core.ArtifactRef) (core.ArtifactMetadata, bool, error) {
			return core.ArtifactMetadata{}, false, nil
		},
	}

	_, err := ExecuteMetadata(context.Background(), storage, repoRef)
	if err == nil {
		t.Fatal("ExecuteMetadata expected error for not-found artifact, got nil")
	}
}

// TestExecuteMetadata_StorageError verifies that a storage error is propagated.
func TestExecuteMetadata_StorageError(t *testing.T) {
	t.Parallel()

	repoRef := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	storageErr := errors.New("storage unavailable")
	storage := &metadataTestStorage{
		stubStorage: &stubStorage{},
		loadFn: func(_ context.Context, _ core.ArtifactRef) (core.ArtifactMetadata, bool, error) {
			return core.ArtifactMetadata{}, false, storageErr
		},
	}

	_, err := ExecuteMetadata(context.Background(), storage, repoRef)
	if err == nil {
		t.Fatal("ExecuteMetadata expected error for storage error, got nil")
	}
	if !errors.Is(err, storageErr) {
		t.Errorf("ExecuteMetadata error = %v, want to wrap %v", err, storageErr)
	}
}
