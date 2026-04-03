// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// resolveEnrichmentIDs returns block, package, and project IDs for enrichment.
func resolveEnrichmentIDs(ctx context.Context, storage ports.StoragePort, repoRef core.ArtifactRef, snapshot int64, batch core.StructuralBatch, allowSnapshotFallback bool) ([]string, []string, []string, error) {
	blockIDs, packageIDs, projectIDs := affectedBatchIDs(batch)
	if len(blockIDs)+len(packageIDs)+len(projectIDs) > 0 {
		return blockIDs, packageIDs, projectIDs, nil
	}
	if !allowSnapshotFallback {
		return nil, nil, nil, nil
	}
	if snapshot == 0 {
		return nil, nil, nil, fmt.Errorf("snapshot is empty")
	}
	return listIDsAtSnapshot(ctx, storage, repoRef, snapshot)
}

// affectedBatchIDs returns the rewrite/affected node IDs from one structural batch.
func affectedBatchIDs(batch core.StructuralBatch) ([]string, []string, []string) {
	return uniqueBlockIDs(batch.Blocks), uniquePackageIDs(batch.Packages), uniqueProjectIDs(batch.Projects)
}

// batchIDs preserves the legacy helper name for tests while routing through the shared affected-set helper.
func batchIDs(batch core.StructuralBatch) ([]string, []string, []string) {
	return affectedBatchIDs(batch)
}

// listIDsAtSnapshot fetches all IDs for the snapshot.
func listIDsAtSnapshot(ctx context.Context, storage ports.StoragePort, repoRef core.ArtifactRef, snapshot int64) ([]string, []string, []string, error) {
	if storage == nil {
		return nil, nil, nil, fmt.Errorf("storage is nil")
	}
	if repoRef.ArtifactID == "" {
		return nil, nil, nil, fmt.Errorf("artifact_ref is empty")
	}
	if snapshot == 0 {
		return nil, nil, nil, fmt.Errorf("snapshot is empty")
	}
	filter := fmt.Sprintf(
		"eq(artifact_ref, %q) AND ((le(snapshot_start, %d) AND ge(snapshot_end, %d)) OR (NOT has(snapshot_start) AND le(version_start, %d) AND ge(version_end, %d)))",
		strings.TrimSpace(repoRef.String()),
		snapshot,
		snapshot,
		snapshot,
		snapshot,
	)
	if branch := strings.TrimSpace(repoRef.Branch); branch != "" {
		filter = fmt.Sprintf("%s AND eq(branch, %q)", filter, branch)
	}
	query := fmt.Sprintf(`{
  blocks(func: type(code.Block)) @filter(%s) { id }
  packages(func: type(code.Package)) @filter(%s) { id }
  projects(func: type(code.Project)) @filter(%s) { id }
}`, filter, filter, filter)
	raw, err := storage.Query(ctx, query, nil)
	if err != nil {
		return nil, nil, nil, err
	}
	var envelope struct {
		Data json.RawMessage `json:"data"`
	}
	if err := json.Unmarshal(raw, &envelope); err == nil && len(envelope.Data) > 0 {
		raw = envelope.Data
	}
	var result struct {
		Blocks   []idRecord `json:"blocks"`
		Packages []idRecord `json:"packages"`
		Projects []idRecord `json:"projects"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		return nil, nil, nil, fmt.Errorf("decode snapshot ids: %w", err)
	}
	return extractIDs(result.Blocks), extractIDs(result.Packages), extractIDs(result.Projects), nil
}

// idRecord captures an ID payload for DQL decoding.
type idRecord struct {
	ID string `json:"id"`
}

// extractIDs collects IDs from a list of structs.
func extractIDs(entries []idRecord) []string {
	ids := make([]string, 0, len(entries))
	seen := make(map[string]struct{}, len(entries))
	for _, entry := range entries {
		id := strings.TrimSpace(entry.ID)
		if id == "" {
			continue
		}
		if _, ok := seen[id]; ok {
			continue
		}
		seen[id] = struct{}{}
		ids = append(ids, id)
	}
	return ids
}
