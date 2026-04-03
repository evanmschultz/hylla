// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"errors"
	"fmt"
	"os/exec"
	"path/filepath"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// ensureCleanWorktree fails when git reports uncommitted changes.
func ensureCleanWorktree(ctx context.Context, repoRoot string) error {
	bare, err := gitIsBareRepository(ctx, repoRoot)
	if err != nil {
		return err
	}
	if bare {
		return nil
	}
	status, err := gitStatusPorcelain(ctx, repoRoot)
	if err != nil {
		return err
	}
	status = strings.TrimSpace(status)
	if status == "" {
		return nil
	}
	return fmt.Errorf("dirty worktree; commit or stash changes before ingest: %s", summarizeGitStatus(status, 8))
}

// ensureCommitMonotonic validates one commit stays on the same ancestry lineage.
func ensureCommitMonotonic(ctx context.Context, repoRoot, mode, lastCommit, currentCommit string) error {
	lastCommit = strings.TrimSpace(lastCommit)
	currentCommit = strings.TrimSpace(currentCommit)
	if lastCommit == "" {
		return nil
	}
	if currentCommit == "" {
		return fmt.Errorf("current commit is empty")
	}
	if currentCommit == lastCommit {
		return fmt.Errorf("latest commit %s already ingested for %s", currentCommit, mode)
	}
	ancestor, err := gitIsAncestor(ctx, repoRoot, lastCommit, currentCommit)
	if err != nil {
		return err
	}
	if !ancestor {
		descendant, err := gitIsAncestor(ctx, repoRoot, currentCommit, lastCommit)
		if err != nil {
			return err
		}
		if !descendant {
			return fmt.Errorf("latest commit %s diverges from last %s commit %s", currentCommit, mode, lastCommit)
		}
	}
	return nil
}

// isBackfillCommit reports whether currentCommit is older than lastCommit but on the same lineage.
func isBackfillCommit(ctx context.Context, repoRoot, lastCommit, currentCommit string) (bool, error) {
	lastCommit = strings.TrimSpace(lastCommit)
	currentCommit = strings.TrimSpace(currentCommit)
	if lastCommit == "" || currentCommit == "" || lastCommit == currentCommit {
		return false, nil
	}
	lastAncestor, err := gitIsAncestor(ctx, repoRoot, lastCommit, currentCommit)
	if err != nil {
		return false, err
	}
	currentAncestor, err := gitIsAncestor(ctx, repoRoot, currentCommit, lastCommit)
	if err != nil {
		return false, err
	}
	if !lastAncestor && !currentAncestor {
		return false, fmt.Errorf("latest commit %s diverges from last commit %s", currentCommit, lastCommit)
	}
	return currentAncestor, nil
}

// ensureCommitNotInIngestLedger fails when one commit already exists in the structural ingest ledger.
func ensureCommitNotInIngestLedger(mode string, ledger []core.SnapshotEntry, currentCommit string) error {
	currentCommit = strings.TrimSpace(currentCommit)
	if currentCommit == "" {
		return fmt.Errorf("current commit is empty")
	}
	for _, entry := range ledger {
		existingCommit := strings.TrimSpace(entry.Commit)
		if existingCommit == "" {
			continue
		}
		if !strings.EqualFold(existingCommit, currentCommit) {
			continue
		}
		if snapshot := entry.SnapshotValue(); snapshot > 0 {
			return fmt.Errorf("commit %s is already ingested for this branch lineage at snapshot %d (%s)", currentCommit, snapshot, mode)
		}
		return fmt.Errorf("commit %s is already ingested for this branch lineage (%s)", currentCommit, mode)
	}
	return nil
}

// duplicateCommitRefreshSnapshot reports whether the requested mode is already satisfied for the commit and can refresh metadata without re-ingesting.
func duplicateCommitRefreshSnapshot(metadata core.ArtifactMetadata, mode string, currentCommit string) (int64, bool) {
	currentCommit = strings.TrimSpace(currentCommit)
	if currentCommit == "" {
		return 0, false
	}
	snapshot := snapshotForCommit(metadata.IngestSnapshotLedger, currentCommit)
	if snapshot == 0 && strings.EqualFold(strings.TrimSpace(metadata.LastStructuralCommit), currentCommit) {
		snapshot = metadata.IngestSnapshot
	}
	if snapshot <= 0 {
		return 0, false
	}
	switch strings.TrimSpace(mode) {
	case core.EnrichmentModeFull:
		if strings.EqualFold(strings.TrimSpace(metadata.LastEnrichmentCommit), currentCommit) && metadata.EnrichmentStatus == core.EnrichmentStatusComplete {
			return snapshot, true
		}
	case core.EnrichmentModeEmbeddingsOnly:
		if strings.EqualFold(strings.TrimSpace(metadata.LastEmbeddingCommit), currentCommit) {
			return snapshot, true
		}
		if strings.EqualFold(strings.TrimSpace(metadata.LastEnrichmentCommit), currentCommit) && metadata.EnrichmentStatus == core.EnrichmentStatusComplete {
			return snapshot, true
		}
	default:
		if strings.EqualFold(strings.TrimSpace(metadata.LastStructuralCommit), currentCommit) {
			return snapshot, true
		}
	}
	return 0, false
}

// verifyExplicitBranchStructuralCommit ensures explicit branch ingests persist the resolved structural target commit.
func verifyExplicitBranchStructuralCommit(ctx context.Context, storage ports.StoragePort, artifactRef core.ArtifactRef, explicitBranch string, currentCommit string) error {
	if storage == nil {
		return fmt.Errorf("storage is nil")
	}
	if branch := strings.TrimSpace(explicitBranch); branch == "" || strings.EqualFold(branch, "HEAD") {
		return nil
	}
	currentCommit = strings.TrimSpace(currentCommit)
	if currentCommit == "" {
		return fmt.Errorf("current commit is empty")
	}
	metadata, ok, err := storage.LoadArtifactMetadata(ctx, artifactRef)
	if err != nil {
		return err
	}
	if !ok {
		return fmt.Errorf("artifact metadata missing for explicit branch %s", artifactRef.String())
	}
	if !metadataHasStructuralCommit(metadata, currentCommit) {
		got := strings.TrimSpace(metadata.LastStructuralCommit)
		return fmt.Errorf("explicit branch ingest metadata commit mismatch for %s: got %s want %s", artifactRef.String(), got, currentCommit)
	}
	return nil
}

// resumeSnapshotForIncompleteFullEnrichment reports whether one commit should resume enrichment instead of failing duplicate-ingest guardrails.
func resumeSnapshotForIncompleteFullEnrichment(metadata core.ArtifactMetadata, mode string, currentCommit string) (int64, bool) {
	if strings.TrimSpace(mode) != core.EnrichmentModeFull {
		return 0, false
	}
	currentCommit = strings.TrimSpace(currentCommit)
	if currentCommit == "" {
		return 0, false
	}
	lastStructural := strings.TrimSpace(metadata.LastStructuralCommit)
	if !strings.EqualFold(lastStructural, currentCommit) {
		return 0, false
	}
	lastEnrichment := strings.TrimSpace(metadata.LastEnrichmentCommit)
	if strings.EqualFold(lastEnrichment, currentCommit) && metadata.EnrichmentStatus == core.EnrichmentStatusComplete {
		return 0, false
	}
	snapshot := snapshotForCommit(metadata.IngestSnapshotLedger, currentCommit)
	if snapshot == 0 {
		snapshot = metadata.IngestSnapshot
	}
	if snapshot <= 0 {
		return 0, false
	}
	return snapshot, true
}

// snapshotForCommit resolves one snapshot version for the commit from the ingest ledger.
func snapshotForCommit(ledger []core.SnapshotEntry, currentCommit string) int64 {
	currentCommit = strings.TrimSpace(currentCommit)
	if currentCommit == "" {
		return 0
	}
	var snapshot int64
	for _, entry := range ledger {
		if !strings.EqualFold(strings.TrimSpace(entry.Commit), currentCommit) {
			continue
		}
		if value := entry.SnapshotValue(); value > snapshot {
			snapshot = value
		}
	}
	return snapshot
}

// gitStatusPorcelain returns `git status --porcelain` output for the repo.
func gitStatusPorcelain(ctx context.Context, repoRoot string) (string, error) {
	return runGit(ctx, repoRoot, "status", "--porcelain")
}

// gitIsBareRepository reports whether the repo root is a bare Git repository.
func gitIsBareRepository(ctx context.Context, repoRoot string) (bool, error) {
	output, err := runGit(ctx, repoRoot, "rev-parse", "--is-bare-repository")
	if err != nil {
		return false, err
	}
	return strings.EqualFold(strings.TrimSpace(output), "true"), nil
}

// gitLatestTag returns the latest reachable git tag, if available.
func gitLatestTag(ctx context.Context, repoRoot string) (string, error) {
	tag, err := runGit(ctx, repoRoot, "describe", "--tags", "--abbrev=0")
	if err == nil && strings.TrimSpace(tag) != "" {
		return strings.TrimSpace(tag), nil
	}
	listing, listErr := runGit(ctx, repoRoot, "tag", "--list", "--sort=-v:refname")
	if listErr != nil {
		return "", nil
	}
	for _, line := range strings.Split(listing, "\n") {
		line = strings.TrimSpace(line)
		if line != "" {
			return line, nil
		}
	}
	return "", nil
}

// resolveModuleAwareLatestTags returns the latest tag and latest semver tag for the selected branch and effective module root.
func resolveModuleAwareLatestTags(ctx context.Context, sourceRepoRoot, effectiveRepoRoot, branch string) (string, string, error) {
	sourceRepoRoot = strings.TrimSpace(sourceRepoRoot)
	effectiveRepoRoot = strings.TrimSpace(effectiveRepoRoot)
	if sourceRepoRoot == "" {
		return "", "", fmt.Errorf("source repo root is empty")
	}
	if effectiveRepoRoot == "" {
		effectiveRepoRoot = sourceRepoRoot
	}
	if sameFilePath(sourceRepoRoot, effectiveRepoRoot) {
		rootTag, err := latestRootTagForRef(ctx, sourceRepoRoot, branch)
		if err != nil {
			return "", "", err
		}
		return rootTag, rootTag, nil
	}
	moduleTag, err := latestModuleTagForRef(ctx, sourceRepoRoot, effectiveRepoRoot, branch)
	if err != nil {
		return "", "", err
	}
	moduleSemver, err := latestModuleSemverTagForRef(ctx, sourceRepoRoot, effectiveRepoRoot, branch)
	if err != nil {
		return "", "", err
	}
	return moduleTag, moduleSemver, nil
}

// latestRootTagForRef returns the latest unprefixed semver tag reachable from one branch lineage.
func latestRootTagForRef(ctx context.Context, sourceRepoRoot, branch string) (string, error) {
	return latestRootSemverTagBySelector(ctx, sourceRepoRoot, branch)
}

// latestModuleTagForRef returns the latest matching module-prefixed tag for the module root on one branch lineage.
func latestModuleTagForRef(ctx context.Context, sourceRepoRoot, moduleRoot, branch string) (string, error) {
	return latestModuleTagBySelector(ctx, sourceRepoRoot, moduleRoot, branch, false)
}

// latestModuleSemverTagForRef returns the latest semver tag matching the module root on one branch lineage.
func latestModuleSemverTagForRef(ctx context.Context, sourceRepoRoot, moduleRoot, branch string) (string, error) {
	return latestModuleTagBySelector(ctx, sourceRepoRoot, moduleRoot, branch, true)
}

// latestModuleTagBySelector filters reachable tags down to the ones that belong to the selected nested module.
func latestModuleTagBySelector(ctx context.Context, sourceRepoRoot, moduleRoot, branch string, semverOnly bool) (string, error) {
	modulePath, err := modulePathFromGoMod(moduleRoot)
	if err != nil {
		return "", err
	}
	relativePath, err := filepath.Rel(sourceRepoRoot, moduleRoot)
	if err != nil {
		return "", fmt.Errorf("resolve module relative path: %w", err)
	}
	relativePath = filepath.ToSlash(strings.TrimSpace(relativePath))
	if relativePath == "." {
		relativePath = ""
	}
	resolvedRef, err := repoRefForBranch(ctx, sourceRepoRoot, branch)
	if err != nil {
		return "", err
	}
	args := []string{"tag", "--sort=-v:refname", "--list"}
	if resolvedRef = strings.TrimSpace(resolvedRef); resolvedRef != "" {
		args = []string{"tag", "--merged", resolvedRef, "--sort=-v:refname", "--list"}
	}
	listing, err := runGit(ctx, sourceRepoRoot, args...)
	if err != nil {
		return "", err
	}
	for _, raw := range strings.Split(listing, "\n") {
		tag := strings.TrimSpace(raw)
		if tag == "" {
			continue
		}
		parsed, ok := parseSemverTag(tag)
		if !ok {
			if semverOnly {
				continue
			}
			continue
		}
		prefix := strings.TrimSpace(parsed.Prefix)
		if prefix == "" {
			continue
		}
		if moduleTagMatches(prefix, relativePath, modulePath) {
			return tag, nil
		}
	}
	return "", nil
}

// latestRootSemverTagBySelector filters reachable tags down to unprefixed semver tags for the root module.
func latestRootSemverTagBySelector(ctx context.Context, sourceRepoRoot, branch string) (string, error) {
	resolvedRef, err := repoRefForBranch(ctx, sourceRepoRoot, branch)
	if err != nil {
		return "", err
	}
	args := []string{"tag", "--sort=-v:refname", "--list"}
	if resolvedRef = strings.TrimSpace(resolvedRef); resolvedRef != "" {
		args = []string{"tag", "--merged", resolvedRef, "--sort=-v:refname", "--list"}
	}
	listing, err := runGit(ctx, sourceRepoRoot, args...)
	if err != nil {
		return "", err
	}
	for _, raw := range strings.Split(listing, "\n") {
		tag := strings.TrimSpace(raw)
		if tag == "" {
			continue
		}
		parsed, ok := parseSemverTag(tag)
		if !ok {
			continue
		}
		if strings.TrimSpace(parsed.Prefix) == "" {
			return tag, nil
		}
	}
	return "", nil
}

// moduleTagMatches reports whether one module-prefixed tag belongs to the selected module root.
func moduleTagMatches(prefix, relativePath, modulePath string) bool {
	prefix = filepath.ToSlash(strings.Trim(strings.TrimSpace(prefix), "/"))
	relativePath = filepath.ToSlash(strings.Trim(strings.TrimSpace(relativePath), "/"))
	modulePath = filepath.ToSlash(strings.Trim(strings.TrimSpace(modulePath), "/"))
	if prefix == "" {
		return false
	}
	if relativePath != "" && strings.EqualFold(prefix, relativePath) {
		return true
	}
	if modulePath != "" && strings.HasSuffix(modulePath, "/"+prefix) {
		return true
	}
	return false
}

// sameFilePath reports whether the cleaned paths identify the same directory.
func sameFilePath(left, right string) bool {
	left = filepath.Clean(strings.TrimSpace(left))
	right = filepath.Clean(strings.TrimSpace(right))
	if left == "." || right == "." {
		return left == right
	}
	return strings.EqualFold(left, right)
}

// gitIsAncestor reports whether baseCommit is an ancestor of headCommit.
func gitIsAncestor(ctx context.Context, repoRoot, baseCommit, headCommit string) (bool, error) {
	if strings.TrimSpace(repoRoot) == "" {
		return false, fmt.Errorf("repo root is empty")
	}
	if _, err := exec.LookPath("git"); err != nil {
		return false, fmt.Errorf("git not found on PATH")
	}
	cmd := exec.CommandContext(ctx, "git", "merge-base", "--is-ancestor", baseCommit, headCommit)
	cmd.Dir = repoRoot
	if err := cmd.Run(); err != nil {
		var exitErr *exec.ExitError
		if errors.As(err, &exitErr) {
			if exitErr.ExitCode() == 1 {
				return false, nil
			}
		}
		return false, fmt.Errorf("git merge-base --is-ancestor %s %s: %w", baseCommit, headCommit, err)
	}
	return true, nil
}

// summarizeGitStatus returns a compact, single-line status summary.
func summarizeGitStatus(status string, maxLines int) string {
	status = strings.TrimSpace(status)
	if status == "" {
		return ""
	}
	lines := strings.Split(status, "\n")
	if maxLines <= 0 || len(lines) <= maxLines {
		return strings.Join(lines, "; ")
	}
	return strings.Join(lines[:maxLines], "; ") + "; ..."
}
