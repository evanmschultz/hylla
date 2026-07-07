// Package artifact provides tests for the typed artifact service surface.
package artifact

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// stubStorage implements only the Query method for test purposes.
type stubStorage struct {
	queryFn func(ctx context.Context, query string, vars map[string]string) ([]byte, error)
}

func (s *stubStorage) InstallSchema(_ context.Context) error { return nil }
func (s *stubStorage) Query(ctx context.Context, query string, vars map[string]string) ([]byte, error) {
	if s.queryFn != nil {
		return s.queryFn(ctx, query, vars)
	}
	return nil, nil
}

func (s *stubStorage) WriteStructural(_ context.Context, _ core.StructuralBatch) error { return nil }

func (s *stubStorage) LookupProjects(_ context.Context, _ core.ArtifactRef, _ []string) (map[string]core.NodeMetadata, error) {
	return nil, nil
}

func (s *stubStorage) LookupProjectsIntroduced(_ context.Context, _ core.ArtifactRef, _ []string) (map[string]core.NodeMetadata, error) {
	return nil, nil
}

func (s *stubStorage) PreviousSnapshot(_ context.Context, _ core.ArtifactRef, _ int64) (int64, error) {
	return 0, nil
}

func (s *stubStorage) LookupPackages(_ context.Context, _ core.ArtifactRef, _ []string) (map[string]core.NodeMetadata, error) {
	return nil, nil
}

func (s *stubStorage) LookupPackagesIntroduced(_ context.Context, _ core.ArtifactRef, _ []string) (map[string]core.NodeMetadata, error) {
	return nil, nil
}

func (s *stubStorage) PackageIDsForFilePaths(_ context.Context, _ core.ArtifactRef, _ []string) ([]string, error) {
	return nil, nil
}

func (s *stubStorage) EmptyPackageIDs(_ context.Context, _ core.ArtifactRef, _ []string) ([]string, error) {
	return nil, nil
}

func (s *stubStorage) ProjectIDsForPackageIDs(_ context.Context, _ core.ArtifactRef, _ []string) ([]string, error) {
	return nil, nil
}

func (s *stubStorage) EmptyProjectIDs(_ context.Context, _ core.ArtifactRef, _ []string) ([]string, error) {
	return nil, nil
}

func (s *stubStorage) LookupBlocks(_ context.Context, _ core.ArtifactRef, _ []string) (map[string]core.NodeMetadata, error) {
	return nil, nil
}

func (s *stubStorage) LookupBlocksIntroduced(_ context.Context, _ core.ArtifactRef, _ []string) (map[string]core.NodeMetadata, error) {
	return nil, nil
}

func (s *stubStorage) LoadOpenStructuralBatch(_ context.Context, _ core.ArtifactRef, _ []string, _ []string, _ []string) (core.StructuralBatch, error) {
	return core.StructuralBatch{}, nil
}

func (s *stubStorage) TouchOpenStructuralMetadata(_ context.Context, _ core.ArtifactRef, _ string, _ []string, _ []string, _ []string) (int, int, int, error) {
	return 0, 0, 0, nil
}

func (s *stubStorage) CloseProjects(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ int64, _ int64) error {
	return nil
}

func (s *stubStorage) CloseProjectsDefinition(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ string, _ int64, _ int64) error {
	return nil
}

func (s *stubStorage) ClosePackages(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ int64, _ int64) error {
	return nil
}

func (s *stubStorage) ClosePackagesDefinition(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ string, _ int64, _ int64) error {
	return nil
}

func (s *stubStorage) CloseBlocks(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ int64, _ int64) error {
	return nil
}

func (s *stubStorage) CloseBlocksDefinition(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ string, _ int64, _ int64) error {
	return nil
}

func (s *stubStorage) DeleteRun(_ context.Context, _ core.ArtifactRef, _ string) error { return nil }

func (s *stubStorage) CloseFilePaths(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ int64) error {
	return nil
}

func (s *stubStorage) CloseFilePathsDefinition(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ string, _ int64) error {
	return nil
}

func (s *stubStorage) WriteEnrichment(_ context.Context, _ []core.EnrichmentUpdate) error {
	return nil
}

func (s *stubStorage) LoadBlockEnrichmentInputs(_ context.Context, _ core.ArtifactRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return nil, nil
}

func (s *stubStorage) LoadPackageEnrichmentInputs(_ context.Context, _ core.ArtifactRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return nil, nil
}

func (s *stubStorage) LoadProjectEnrichmentInputs(_ context.Context, _ core.ArtifactRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return nil, nil
}

func (s *stubStorage) LookupEnrichmentSnapshots(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ core.EnrichmentNodeType) (map[string]core.EnrichmentSnapshot, error) {
	return nil, nil
}

func (s *stubStorage) LoadArtifactMetadata(_ context.Context, _ core.ArtifactRef) (core.ArtifactMetadata, bool, error) {
	return core.ArtifactMetadata{}, false, nil
}

func (s *stubStorage) UpsertArtifactMetadata(_ context.Context, _ core.ArtifactMetadata) error {
	return nil
}

func (s *stubStorage) LoadArtifactIndex(_ context.Context, _ string) (core.ArtifactIndex, bool, error) {
	return core.ArtifactIndex{}, false, nil
}

func (s *stubStorage) UpsertArtifactIndex(_ context.Context, _ core.ArtifactIndex) error {
	return nil
}
func (s *stubStorage) DeleteArtifactIndex(_ context.Context, _ string) error { return nil }
func (s *stubStorage) ClearRunID(_ context.Context, _ core.ArtifactRef, _ string) error {
	return nil
}

func (s *stubStorage) CopyBranch(_ context.Context, _ core.ArtifactRef, _ core.ArtifactRef) error {
	return nil
}
func (s *stubStorage) DeleteBranch(_ context.Context, _ core.ArtifactRef) error { return nil }

// TestBuildOverviewQuery_Metadata verifies DQL output includes expected filter clauses and metadata fields.
func TestBuildOverviewQuery_Metadata(t *testing.T) {
	t.Parallel()
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	query := BuildOverviewQuery(repoRef, 7, 10, false)
	for _, want := range []string{
		`eq(artifact_ref, "repo@main")`,
		`eq(branch, "main")`,
		"@filter(",
		"ingest_snapshot",
		"llm_cost_summary",
		"snapshot_ledger",
		"last_structural_commit",
	} {
		if !strings.Contains(query, want) {
			t.Errorf("BuildOverviewQuery missing %q in output", want)
		}
	}
	// The standalone "summary" field (not summary_available or llm_cost_summary) should be absent.
	// Check that no line contains exactly "summary" as a standalone field.
	for _, line := range strings.Split(query, "\n") {
		trimmed := strings.TrimSpace(line)
		if trimmed == "summary" {
			t.Errorf("BuildOverviewQuery should not contain standalone 'summary' field when includeSummary=false, got line: %q", line)
		}
	}
}

// TestBuildOverviewQuery_WithSummary verifies includeSummary=true adds the summary field.
func TestBuildOverviewQuery_WithSummary(t *testing.T) {
	t.Parallel()
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	query := BuildOverviewQuery(repoRef, 7, 10, true)
	if !strings.Contains(query, "summary") {
		t.Errorf("BuildOverviewQuery with includeSummary=true should contain 'summary', got:\n%s", query)
	}
}

// TestBuildOverviewQuery_ProjectSnapshotsNoDuplicateFields verifies the nested project_snapshots
// block does not contain duplicate field names. Mirrors TestBuildRepoOverviewQuery_ProjectSnapshotsAvoidDuplicateFields.
func TestBuildOverviewQuery_ProjectSnapshotsNoDuplicateFields(t *testing.T) {
	t.Parallel()
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	query := BuildOverviewQuery(repoRef, 7, 1, true)
	projectSnapshotSection := strings.SplitN(strings.SplitN(query, "project_snapshots: repo_project_snapshots", 2)[1], "  }\n  projects", 2)[0]
	if strings.Contains(projectSnapshotSection, "@filter(") {
		t.Fatalf("expected nested project snapshots to avoid active snapshot filtering, got %s", query)
	}
	for _, field := range []string{"id", "artifact_ref", "branch", "latest_commit", "version_start", "version_end"} {
		if got := strings.Count(projectSnapshotSection, "\n      "+field+"\n"); got != 1 {
			t.Fatalf("nested project snapshots field %q count = %d, want 1 in query %s", field, got, query)
		}
	}
	projectSection := strings.SplitN(strings.SplitN(query, "projects(func: type(code.Project)", 2)[1], "  packages", 2)[0]
	for _, field := range []string{"id", "artifact_ref", "branch", "latest_commit", "version_start", "version_end"} {
		if !strings.Contains(projectSection, field) {
			t.Fatalf("expected top-level projects to include %q, got %s", field, query)
		}
	}
}

// TestNormalizeOverviewPayload_PassthroughWhenEmpty verifies empty input is returned unchanged.
func TestNormalizeOverviewPayload_PassthroughWhenEmpty(t *testing.T) {
	t.Parallel()
	got, err := NormalizeOverviewPayload(nil)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if got != nil {
		t.Fatalf("expected nil passthrough, got %v", got)
	}

	empty := []byte{}
	got, err = NormalizeOverviewPayload(empty)
	if err != nil {
		t.Fatalf("unexpected error for empty slice: %v", err)
	}
	if len(got) != 0 {
		t.Fatalf("expected empty passthrough, got %v", got)
	}
}

// TestNormalizeOverviewPayload_DecodesNestedCostJSON verifies escaped JSON llm_cost_summary
// strings are decoded into structured objects.
func TestNormalizeOverviewPayload_DecodesNestedCostJSON(t *testing.T) {
	t.Parallel()

	costJSON := `{"latest_run":{"summary_calls":1,"usage":{"input_tokens":100,"output_tokens":50}}}`
	raw, err := json.Marshal(map[string]any{
		"metadata": []any{
			map[string]any{
				"artifact_ref":     "repo@main",
				"llm_cost_summary": costJSON,
			},
		},
	})
	if err != nil {
		t.Fatalf("marshal test input: %v", err)
	}
	got, err := NormalizeOverviewPayload(raw)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	var result map[string]any
	if err := json.Unmarshal(got, &result); err != nil {
		t.Fatalf("unmarshal result: %v", err)
	}
	metadata, ok := result["metadata"].([]any)
	if !ok || len(metadata) == 0 {
		t.Fatalf("expected metadata array in result")
	}
	row, ok := metadata[0].(map[string]any)
	if !ok {
		t.Fatalf("expected metadata row to be a map")
	}
	costVal, ok := row["llm_cost_summary"]
	if !ok {
		t.Fatalf("expected llm_cost_summary key in result row")
	}
	if _, ok := costVal.(map[string]any); !ok {
		t.Fatalf("expected llm_cost_summary to be decoded as object, got %T", costVal)
	}
}

// TestNormalizeOverviewPayload_DeletesZeroCostEntry verifies that a valid-JSON but zero-value
// llm_cost_summary string is removed from the row.
func TestNormalizeOverviewPayload_DeletesZeroCostEntry(t *testing.T) {
	t.Parallel()
	// An LLMCostSummary that json.Unmarshal produces but whose IsZero() returns true.
	zeroCostJSON := `{}`
	raw, err := json.Marshal(map[string]any{
		"metadata": []any{
			map[string]any{
				"artifact_ref":     "repo@main",
				"llm_cost_summary": zeroCostJSON,
			},
		},
	})
	if err != nil {
		t.Fatalf("marshal test input: %v", err)
	}
	got, err := NormalizeOverviewPayload(raw)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	var result map[string]any
	if err := json.Unmarshal(got, &result); err != nil {
		t.Fatalf("unmarshal result: %v", err)
	}
	metadata := result["metadata"].([]any)
	row := metadata[0].(map[string]any)
	if _, ok := row["llm_cost_summary"]; ok {
		t.Fatalf("expected llm_cost_summary to be deleted for zero-value, but it is present")
	}
}

// TestDecodeStoredLLMCostSummary_EmptyInput verifies empty/whitespace returns (nil, nil).
func TestDecodeStoredLLMCostSummary_EmptyInput(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name  string
		input string
	}{
		{"empty", ""},
		{"spaces", "   "},
		{"tab", "\t"},
	} {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got, err := decodeStoredLLMCostSummary(tc.input)
			if err != nil {
				t.Fatalf("unexpected error for %q: %v", tc.input, err)
			}
			if got != nil {
				t.Fatalf("expected nil for empty input %q, got %v", tc.input, got)
			}
		})
	}
}

// TestDecodeStoredLLMCostSummary_ValidJSON verifies a populated cost JSON is decoded.
func TestDecodeStoredLLMCostSummary_ValidJSON(t *testing.T) {
	t.Parallel()
	costJSON := `{"latest_run":{"summary_calls":1,"usage":{"input_tokens":10,"output_tokens":5}}}`
	got, err := decodeStoredLLMCostSummary(costJSON)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if got == nil {
		t.Fatal("expected non-nil LLMCostSummary for valid JSON")
	}
}

// TestExecuteOverview_CallsStorageAndNormalize verifies the executor wires query and normalization.
func TestExecuteOverview_CallsStorageAndNormalize(t *testing.T) {
	t.Parallel()
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}

	costJSON := `{"latest_run":{"summary_calls":1,"usage":{"input_tokens":1,"output_tokens":1}}}`
	storageResponse, err := json.Marshal(map[string]any{
		"metadata": []any{
			map[string]any{
				"artifact_ref":     "repo@main",
				"llm_cost_summary": costJSON,
			},
		},
	})
	if err != nil {
		t.Fatalf("marshal stub response: %v", err)
	}

	storage := &stubStorage{
		queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
			return storageResponse, nil
		},
	}

	result, err := ExecuteOverview(context.Background(), storage, repoRef, 0, 10, false)
	if err != nil {
		t.Fatalf("ExecuteOverview: %v", err)
	}
	if len(result) == 0 {
		t.Fatal("expected non-empty result")
	}
	var parsed map[string]any
	if err := json.Unmarshal(result, &parsed); err != nil {
		t.Fatalf("unmarshal result: %v", err)
	}
	metadata := parsed["metadata"].([]any)
	row := metadata[0].(map[string]any)
	if _, ok := row["llm_cost_summary"].(map[string]any); !ok {
		t.Fatalf("expected llm_cost_summary to be decoded object, got %T", row["llm_cost_summary"])
	}
}

// TestNormalizeOverviewPayload_NestedDataBlock verifies the nested "data" block is also normalized.
func TestNormalizeOverviewPayload_NestedDataBlock(t *testing.T) {
	t.Parallel()
	costJSON := `{"latest_run":{"summary_calls":1,"usage":{"input_tokens":10,"output_tokens":5}}}`
	raw, err := json.Marshal(map[string]any{
		"data": map[string]any{
			"metadata": []any{
				map[string]any{
					"artifact_ref":     "repo@main",
					"llm_cost_summary": costJSON,
				},
			},
		},
	})
	if err != nil {
		t.Fatalf("marshal test input: %v", err)
	}
	got, err := NormalizeOverviewPayload(raw)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	var result map[string]any
	if err := json.Unmarshal(got, &result); err != nil {
		t.Fatalf("unmarshal result: %v", err)
	}
	dataBlock := result["data"].(map[string]any)
	metadata := dataBlock["metadata"].([]any)
	row := metadata[0].(map[string]any)
	if _, ok := row["llm_cost_summary"].(map[string]any); !ok {
		t.Fatalf("expected nested data.metadata llm_cost_summary to be decoded object, got %T", row["llm_cost_summary"])
	}
}

// TestNormalizeOverviewPayload_InvalidJSON verifies an unmarshal error is wrapped and returned.
func TestNormalizeOverviewPayload_InvalidJSON(t *testing.T) {
	t.Parallel()
	_, err := NormalizeOverviewPayload([]byte(`not-json`))
	if err == nil {
		t.Fatal("expected error for invalid JSON input")
	}
}

// TestNormalizeOverviewPayload_DecodesNestedCostJSON_ErrorPath verifies that invalid JSON in
// llm_cost_summary returns a wrapped error.
func TestNormalizeOverviewPayload_DecodesNestedCostJSON_ErrorPath(t *testing.T) {
	t.Parallel()
	raw, err := json.Marshal(map[string]any{
		"metadata": []any{
			map[string]any{
				"artifact_ref":     "repo@main",
				"llm_cost_summary": `{invalid-json}`,
			},
		},
	})
	if err != nil {
		t.Fatalf("marshal test input: %v", err)
	}
	_, err = NormalizeOverviewPayload(raw)
	if err == nil {
		t.Fatal("expected error for invalid llm_cost_summary JSON")
	}
}

// TestExecuteOverview_StorageError verifies wrapped error on storage failure.
func TestExecuteOverview_StorageError(t *testing.T) {
	t.Parallel()
	repoRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	storage := &stubStorage{
		queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
			return nil, fmt.Errorf("storage unavailable")
		},
	}
	_, err := ExecuteOverview(context.Background(), storage, repoRef, 0, 10, false)
	if err == nil {
		t.Fatal("expected error from storage failure")
	}
	if !strings.Contains(err.Error(), "storage unavailable") {
		t.Errorf("expected wrapped storage error, got %v", err)
	}
}
