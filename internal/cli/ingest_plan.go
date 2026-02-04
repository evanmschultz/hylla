// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"path/filepath"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// structuralPlan captures the structural ingest plan for a repo snapshot.
type structuralPlan struct {
	LatestSnapshot int64
	Snapshot       int64
	VersionStart   int64
	FromRev        string
	ToRev          string
	Diff           core.Diff
	HasGoChanges   bool
	RunStructural  bool
}

// planStructuralIngest determines whether structural ingest should run and at which snapshot.
func planStructuralIngest(ctx context.Context, repoRoot string, repoRef core.RepoRef, commit string, metadata core.RepoMetadata, storage ports.StoragePort, diffClient ports.GitDiffPort) (structuralPlan, error) {
	latestSnapshot, err := latestIngestSnapshot(ctx, storage, repoRef, metadata)
	if err != nil {
		return structuralPlan{}, err
	}
	plan := structuralPlan{
		LatestSnapshot: latestSnapshot,
		Snapshot:       latestSnapshot,
		VersionStart:   latestSnapshot,
		ToRev:          strings.TrimSpace(commit),
	}
	lastCommit := strings.TrimSpace(metadata.LastStructuralCommit)
	if lastCommit == "" {
		plan.RunStructural = true
		plan.Snapshot = latestSnapshot + 1
		plan.VersionStart = plan.Snapshot
		return plan, nil
	}
	if diffClient == nil {
		return structuralPlan{}, fmt.Errorf("diff client is nil")
	}
	plan.FromRev = lastCommit
	plan.Diff, err = diffClient.Diff(ctx, repoRoot, lastCommit, plan.ToRev)
	if err != nil {
		return structuralPlan{}, err
	}
	plan.HasGoChanges = diffHasGoChanges(plan.Diff)
	if !plan.HasGoChanges {
		plan.RunStructural = false
		return plan, nil
	}
	plan.RunStructural = true
	plan.Snapshot = latestSnapshot + 1
	plan.VersionStart = plan.Snapshot
	return plan, nil
}

// latestIngestSnapshot resolves the latest structural snapshot for a repo.
func latestIngestSnapshot(ctx context.Context, storage ports.StoragePort, repoRef core.RepoRef, metadata core.RepoMetadata) (int64, error) {
	if storage == nil {
		return 0, fmt.Errorf("storage is nil")
	}
	if metadata.IngestSnapshot > 0 {
		return metadata.IngestSnapshot, nil
	}
	return storage.PreviousSnapshot(ctx, repoRef, maxInt64())
}

// diffHasGoChanges reports whether the diff contains Go source changes.
func diffHasGoChanges(diff core.Diff) bool {
	for _, change := range diff.Changes {
		path := strings.TrimSpace(change.Path)
		oldPath := strings.TrimSpace(change.OldPath)
		if change.Kind == core.DiffChangeDelete || change.Kind == core.DiffChangeRename {
			if oldPath != "" && filepath.Ext(oldPath) == ".go" {
				return true
			}
		}
		if path != "" && filepath.Ext(path) == ".go" {
			return true
		}
	}
	return false
}
