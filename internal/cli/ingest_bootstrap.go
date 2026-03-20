// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"sort"
	"strconv"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ingest/activation"
	"github.com/evanmschultz/hylla/internal/ports"
)

// branchBootstrapResult captures one branch-bootstrap selection outcome.
type branchBootstrapResult struct {
	Applied         bool             // Applied reports whether branch bootstrap copied baseline data.
	SourceRef       core.ArtifactRef // SourceRef identifies the source branch used for bootstrap.
	BaseCommit      string           // BaseCommit is the selected prior ancestor for diff planning.
	ExactCommitCopy bool             // ExactCommitCopy reports whether the source already contains the target commit.
}

// tryBootstrapBranchBaseline copies a compatible existing branch lineage into a new branch before ingest planning.
func tryBootstrapBranchBaseline(
	ctx context.Context,
	repoRoot string,
	storage ports.StoragePort,
	dgraphAddr string,
	logger ports.Logger,
	repoRef core.ArtifactRef,
	targetCommit string,
	metadataExists bool,
) (branchBootstrapResult, error) {
	if storage == nil {
		return branchBootstrapResult{}, fmt.Errorf("storage is nil")
	}
	if metadataExists {
		return branchBootstrapResult{}, nil
	}
	repoID := strings.TrimSpace(repoRef.ArtifactID)
	branch := strings.TrimSpace(repoRef.Branch)
	targetCommit = strings.TrimSpace(targetCommit)
	if repoID == "" || branch == "" || targetCommit == "" {
		return branchBootstrapResult{}, nil
	}
	index, ok, err := storage.LoadArtifactIndex(ctx, repoID)
	if err != nil {
		return branchBootstrapResult{}, err
	}
	if !ok {
		return branchBootstrapResult{}, nil
	}

	sourceRef, baseCommit, exactCommit, found, err := selectBootstrapSourceBranch(ctx, repoRoot, storage, index, repoRef, targetCommit)
	if err != nil {
		return branchBootstrapResult{}, err
	}
	if !found {
		return branchBootstrapResult{}, nil
	}
	if err := copyBranchSnapshot(ctx, storage, dgraphAddr, logger, activation.CopyBranchRequest{
		SourceRef:          sourceRef,
		TargetRef:          repoRef,
		PreserveActivation: exactCommit,
	}); err != nil {
		return branchBootstrapResult{}, err
	}
	if logger != nil {
		logger.Info(
			"branch bootstrap baseline copied",
			"source", sourceRef.String(),
			"target", repoRef.String(),
			"base_commit", baseCommit,
			"exact_commit", exactCommit,
		)
	}
	return branchBootstrapResult{
		Applied:         true,
		SourceRef:       sourceRef,
		BaseCommit:      baseCommit,
		ExactCommitCopy: exactCommit,
	}, nil
}

// selectBootstrapSourceBranch selects the nearest compatible source branch for bootstrap.
func selectBootstrapSourceBranch(
	ctx context.Context,
	repoRoot string,
	storage ports.StoragePort,
	index core.ArtifactIndex,
	targetRef core.ArtifactRef,
	targetCommit string,
) (core.ArtifactRef, string, bool, bool, error) {
	orderedBranches := orderedBootstrapBranches(index, targetRef.Branch)
	best := candidateForCompare{}
	found := false
	for order, sourceBranch := range orderedBranches {
		sourceRef := core.ArtifactRef{ArtifactID: targetRef.ArtifactID, Branch: sourceBranch}
		metadata, ok, err := storage.LoadArtifactMetadata(ctx, sourceRef)
		if err != nil {
			return core.ArtifactRef{}, "", false, false, err
		}
		if !ok {
			continue
		}
		sourceCommit := strings.TrimSpace(metadata.LastStructuralCommit)
		if sourceCommit == "" {
			continue
		}
		if strings.EqualFold(sourceCommit, targetCommit) {
			if !found || isBetterBootstrapCandidate(candidateForCompare{sourceRef: sourceRef, baseCommit: targetCommit, distance: 0, exactCommit: true, order: order}, best) {
				best = candidateForCompare{sourceRef: sourceRef, baseCommit: targetCommit, distance: 0, exactCommit: true, order: order}
				found = true
			}
			continue
		}
		baseCommit, baseErr := resolveDiffBaseCommit(ctx, repoRoot, targetCommit, metadata)
		if baseErr != nil {
			if isLineageSelectionError(baseErr) {
				continue
			}
			return core.ArtifactRef{}, "", false, false, baseErr
		}
		baseCommit = strings.TrimSpace(baseCommit)
		if baseCommit == "" {
			continue
		}
		distance, distanceErr := gitCommitDistance(ctx, repoRoot, baseCommit, targetCommit)
		if distanceErr != nil {
			return core.ArtifactRef{}, "", false, false, distanceErr
		}
		next := candidateForCompare{sourceRef: sourceRef, baseCommit: baseCommit, distance: distance, exactCommit: false, order: order}
		if !found || isBetterBootstrapCandidate(next, best) {
			best = next
			found = true
		}
	}
	if !found {
		return core.ArtifactRef{}, "", false, false, nil
	}
	return best.sourceRef, best.baseCommit, best.exactCommit, true, nil
}

// orderedBootstrapBranches returns source branches in deterministic priority order.
func orderedBootstrapBranches(index core.ArtifactIndex, targetBranch string) []string {
	targetBranch = strings.TrimSpace(targetBranch)
	defaultBranch := strings.TrimSpace(index.DefaultBranch)
	seen := make(map[string]struct{}, len(index.Branches))
	branches := make([]string, 0, len(index.Branches))
	for _, branchEntry := range index.Branches {
		branch := strings.TrimSpace(branchEntry.ArtifactRef.Branch)
		if branch == "" || branch == targetBranch {
			continue
		}
		if _, ok := seen[branch]; ok {
			continue
		}
		seen[branch] = struct{}{}
		branches = append(branches, branch)
	}
	sort.Slice(branches, func(i, j int) bool {
		rankI := bootstrapBranchPriority(branches[i], defaultBranch)
		rankJ := bootstrapBranchPriority(branches[j], defaultBranch)
		if rankI != rankJ {
			return rankI < rankJ
		}
		return branches[i] < branches[j]
	})
	return branches
}

// bootstrapBranchPriority returns an ordering rank for branch bootstrap candidate selection.
func bootstrapBranchPriority(branch string, defaultBranch string) int {
	branch = strings.TrimSpace(branch)
	defaultBranch = strings.TrimSpace(defaultBranch)
	switch {
	case branch != "" && branch == defaultBranch:
		return 0
	case branch == "main":
		return 1
	case branch == "master":
		return 2
	default:
		return 3
	}
}

// isBetterBootstrapCandidate reports whether next should replace current.
func isBetterBootstrapCandidate(next candidateForCompare, current candidateForCompare) bool {
	if next.exactCommit != current.exactCommit {
		return next.exactCommit
	}
	if next.distance != current.distance {
		return next.distance < current.distance
	}
	if next.order != current.order {
		return next.order < current.order
	}
	return next.sourceRef.Branch < current.sourceRef.Branch
}

// candidateForCompare captures comparable fields for bootstrap ranking.
type candidateForCompare struct {
	sourceRef   core.ArtifactRef // sourceRef identifies the source branch.
	baseCommit  string           // baseCommit is the selected source lineage base commit.
	distance    int              // distance is the commit count from base to target.
	exactCommit bool             // exactCommit reports whether target already exists in source lineage.
	order       int              // order is the source branch priority position.
}

// metadataHasStructuralCommit reports whether commit is already represented in structural lineage metadata.
func metadataHasStructuralCommit(metadata core.ArtifactMetadata, commit string) bool {
	commit = strings.TrimSpace(commit)
	if commit == "" {
		return false
	}
	if strings.EqualFold(strings.TrimSpace(metadata.LastStructuralCommit), commit) {
		return true
	}
	for _, entry := range metadata.IngestSnapshotLedger {
		if strings.EqualFold(strings.TrimSpace(entry.Commit), commit) {
			return true
		}
	}
	return false
}

// isLineageSelectionError reports whether one diff-base resolution error is a lineage incompatibility.
func isLineageSelectionError(err error) bool {
	if err == nil {
		return false
	}
	message := strings.ToLower(strings.TrimSpace(err.Error()))
	if strings.Contains(message, "diverges") {
		return true
	}
	if strings.Contains(message, "no prior ingested ancestor") {
		return true
	}
	return false
}

// gitCommitDistance returns the number of commits between baseCommit and targetCommit.
func gitCommitDistance(ctx context.Context, repoRoot string, baseCommit string, targetCommit string) (int, error) {
	baseCommit = strings.TrimSpace(baseCommit)
	targetCommit = strings.TrimSpace(targetCommit)
	if baseCommit == "" || targetCommit == "" {
		return 0, fmt.Errorf("base and target commits are required")
	}
	count, err := runGit(ctx, repoRoot, "rev-list", "--count", baseCommit+".."+targetCommit)
	if err != nil {
		return 0, err
	}
	value, err := strconv.Atoi(strings.TrimSpace(count))
	if err != nil {
		return 0, fmt.Errorf("parse git rev-list count: %w", err)
	}
	if value < 0 {
		return 0, fmt.Errorf("git rev-list count is negative")
	}
	return value, nil
}
