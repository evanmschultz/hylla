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
func planStructuralIngest(ctx context.Context, repoRoot string, repoRef core.ArtifactRef, commit string, metadata core.ArtifactMetadata, storage ports.StoragePort, diffClient ports.GitDiffPort) (structuralPlan, error) {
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
	baseCommit, err := resolveDiffBaseCommit(ctx, repoRoot, plan.ToRev, metadata)
	if err != nil {
		return structuralPlan{}, err
	}
	if baseCommit == "" {
		plan.RunStructural = true
		plan.Snapshot = latestSnapshot + 1
		plan.VersionStart = plan.Snapshot
		return plan, nil
	}
	if diffClient == nil {
		return structuralPlan{}, fmt.Errorf("diff client is nil")
	}
	plan.FromRev = baseCommit
	plan.Diff, err = diffClient.Diff(ctx, repoRoot, baseCommit, plan.ToRev)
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

// resolveDiffBaseCommit picks the nearest ingested revision that can scope structural diffing for one target commit.
func resolveDiffBaseCommit(ctx context.Context, repoRoot string, targetCommit string, metadata core.ArtifactMetadata) (string, error) {
	targetCommit = strings.TrimSpace(targetCommit)
	if targetCommit == "" {
		return "", fmt.Errorf("target commit is empty")
	}
	lastCommit := strings.TrimSpace(metadata.LastStructuralCommit)
	if lastCommit != "" && lastCommit != targetCommit {
		lastAncestor, err := gitIsAncestor(ctx, repoRoot, lastCommit, targetCommit)
		if err != nil {
			return "", err
		}
		targetAncestor, err := gitIsAncestor(ctx, repoRoot, targetCommit, lastCommit)
		if err != nil {
			return "", err
		}
		if !lastAncestor && !targetAncestor {
			return "", fmt.Errorf("target commit %s diverges from last structural commit %s", targetCommit, lastCommit)
		}
	}
	candidates := ingestLedgerCandidates(metadata)
	if len(candidates) == 0 {
		return "", nil
	}
	for _, candidate := range candidates {
		if candidate == targetCommit {
			continue
		}
		ancestor, err := gitIsAncestor(ctx, repoRoot, candidate, targetCommit)
		if err != nil {
			return "", err
		}
		if ancestor {
			return candidate, nil
		}
	}
	for _, candidate := range candidates {
		if candidate == targetCommit {
			continue
		}
		descendant, err := gitIsAncestor(ctx, repoRoot, targetCommit, candidate)
		if err != nil {
			return "", err
		}
		if descendant {
			return candidate, nil
		}
	}
	return "", nil
}

// ingestLedgerCandidates returns unique ingest commit candidates from newest to oldest.
func ingestLedgerCandidates(metadata core.ArtifactMetadata) []string {
	candidates := make([]string, 0, len(metadata.IngestSnapshotLedger)+1)
	seen := make(map[string]struct{}, len(metadata.IngestSnapshotLedger)+1)
	add := func(commit string) {
		commit = strings.TrimSpace(commit)
		if commit == "" {
			return
		}
		if _, ok := seen[commit]; ok {
			return
		}
		seen[commit] = struct{}{}
		candidates = append(candidates, commit)
	}
	add(metadata.LastStructuralCommit)
	for i := len(metadata.IngestSnapshotLedger) - 1; i >= 0; i-- {
		add(metadata.IngestSnapshotLedger[i].Commit)
	}
	return candidates
}

// latestIngestSnapshot resolves the latest structural snapshot for a repo.
func latestIngestSnapshot(ctx context.Context, storage ports.StoragePort, repoRef core.ArtifactRef, metadata core.ArtifactMetadata) (int64, error) {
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
