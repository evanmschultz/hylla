// Package artifact provides typed artifact service executors and DQL query builders
// for the artifact overview, metadata, and list MCP tool surfaces. No internal/cli
// types appear in any exported function signature.
package artifact

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/internal/service/scope"
)

// BuildOverviewQuery returns the DQL query string for the artifact overview tool.
// It assembles metadata, project_snapshots, projects, packages, and blocks
// sections scoped to the given repoRef and snapshot. When includeSummary is
// true, a summary field is added to every per-node field list.
func BuildOverviewQuery(repoRef core.ArtifactRef, snapshot int64, limit int, includeSummary bool) string {
	fields := []string{"id", "artifact_ref", "branch", "docstring"}
	if includeSummary {
		fields = append(fields, "summary")
	}
	projectOverviewFieldsList := append(append([]string{}, fields...), "latest_commit", "version_start", "version_end", "version_semver_str", "version_timestamp", "snapshot_start", "snapshot_end")
	projectFields := strings.Join(projectOverviewFieldsList, "\n    ")
	projectSnapshotFields := strings.Join(projectOverviewFieldsList, "\n      ")
	packageFields := strings.Join(append(fields, "parent_id", "version_start", "version_end", "version_semver_str", "version_timestamp", "snapshot_start", "snapshot_end"), "\n    ")
	blockFields := strings.Join(append(fields, "file_path", "block_kind", "version_start", "version_end", "version_semver_str", "version_timestamp", "snapshot_start", "snapshot_end"), "\n    ")
	filter := scope.JoinFilterClauses(scope.RepoScopeFilter(repoRef), scope.SnapshotVersionFilter(snapshot))
	metadataFilter := scope.JoinFilterClauses("type(artifact.Metadata)", scope.RepoBranchFilter(repoRef))
	return fmt.Sprintf(`{
  metadata(func: eq(artifact_ref, %q)) @filter(%s) {
    source_id
    source_kind
    artifact_ref
    artifact_kind
    branch
    language
    current_snapshot
    snapshot_ledger
    ingest_snapshot
    ingest_snapshot_ledger
    snapshot_descriptors
    source_url
    artifact_subpath
    target_commit
    last_processed_commit
    last_processed_tag
    last_structural_commit
    last_embedding_commit
    last_enrichment_commit
    latest_tag
    latest_release
    module_version
    git_describe
    update_policy
    enrichment_mode
    summary_available
    embedding_mode
    enrichment_status
    enrichment_error
    enrichment_started_at
    enrichment_ended_at
    enrichment_models
    ingest_version
    schema_rev
    llm_cost_summary
    embedding_model
    processed_at
    project_snapshots: repo_project_snapshots (first: %d, orderdesc: version_timestamp) {
%s
    }
  }
  projects(func: type(code.Project), first: %d) @filter(%s) {
    %s
  }
  packages(func: type(code.Package), first: %d) @filter(%s) {
    %s
  }
  blocks(func: type(code.Block), first: %d) @filter(%s) {
    %s
  }
}`, scope.RepoRefValue(repoRef), metadataFilter, limit, indentForNestedField(projectSnapshotFields), limit, filter, projectFields, limit, filter, packageFields, limit, filter, blockFields)
}

// NormalizeOverviewPayload rewrites overview metadata so encoded cost rollups
// are returned as structured JSON instead of a nested JSON string.
// Returns raw unchanged when it is empty.
func NormalizeOverviewPayload(raw []byte) ([]byte, error) {
	if len(raw) == 0 {
		return raw, nil
	}
	var payload map[string]any
	if err := json.Unmarshal(raw, &payload); err != nil {
		return nil, fmt.Errorf("decode artifact overview response: %w", err)
	}
	if err := normalizeOverviewPayloadMap(payload); err != nil {
		return nil, err
	}
	normalized, err := json.Marshal(payload)
	if err != nil {
		return nil, fmt.Errorf("marshal artifact overview response: %w", err)
	}
	return normalized, nil
}

// ExecuteOverview runs the artifact overview DQL query and returns a normalized
// JSON payload. It calls storage.Query with BuildOverviewQuery, then normalizes
// the result via NormalizeOverviewPayload.
func ExecuteOverview(ctx context.Context, storage ports.StoragePort, repoRef core.ArtifactRef, snapshot int64, limit int, includeSummary bool) (json.RawMessage, error) {
	raw, err := storage.Query(ctx, BuildOverviewQuery(repoRef, snapshot, limit, includeSummary), nil)
	if err != nil {
		return nil, fmt.Errorf("execute artifact overview query: %w", err)
	}
	normalized, err := NormalizeOverviewPayload(raw)
	if err != nil {
		return nil, err
	}
	return json.RawMessage(normalized), nil
}

// normalizeOverviewPayloadMap updates top-level and nested data payloads in place.
func normalizeOverviewPayloadMap(payload map[string]any) error {
	if len(payload) == 0 {
		return nil
	}
	if err := normalizeOverviewMetadataRows(payload); err != nil {
		return err
	}
	if nested, ok := payload["data"].(map[string]any); ok {
		if err := normalizeOverviewMetadataRows(nested); err != nil {
			return err
		}
	}
	return nil
}

// normalizeOverviewMetadataRows upgrades overview metadata rows with decoded cost summaries.
func normalizeOverviewMetadataRows(container map[string]any) error {
	rows, ok := container["metadata"].([]any)
	if !ok {
		return nil
	}
	for _, rowValue := range rows {
		row, ok := rowValue.(map[string]any)
		if !ok {
			continue
		}
		rawSummary, ok := row["llm_cost_summary"].(string)
		if !ok || strings.TrimSpace(rawSummary) == "" {
			continue
		}
		summary, err := decodeStoredLLMCostSummary(rawSummary)
		if err != nil {
			return fmt.Errorf("decode artifact overview llm cost summary: %w", err)
		}
		if summary == nil {
			delete(row, "llm_cost_summary")
			continue
		}
		row["llm_cost_summary"] = summary
	}
	return nil
}

// decodeStoredLLMCostSummary parses one stored metadata rollup into a structured value.
// Returns (nil, nil) for empty or whitespace-only input.
// Shared by overview (1.2.1), metadata (1.2.2), and list (1.2.3) normalizers;
// all live in the same internal/service/artifact package.
func decodeStoredLLMCostSummary(raw string) (*core.LLMCostSummary, error) {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return nil, nil
	}
	summary := &core.LLMCostSummary{}
	if err := json.Unmarshal([]byte(raw), summary); err != nil {
		return nil, err
	}
	if summary.IsZero() {
		return nil, nil
	}
	return summary, nil
}

// indentForNestedField shifts one block of DQL fields for nested object selection.
// Each non-empty line is prefixed with six spaces (one DQL nesting level).
func indentForNestedField(value string) string {
	value = strings.TrimSpace(value)
	if value == "" {
		return ""
	}
	lines := strings.Split(value, "\n")
	for idx, line := range lines {
		lines[idx] = "      " + strings.TrimSpace(line)
	}
	return strings.Join(lines, "\n")
}
