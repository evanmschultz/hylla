// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"errors"
	"fmt"
	"os/exec"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// ensureCleanWorktree fails when git reports uncommitted changes.
func ensureCleanWorktree(ctx context.Context, repoRoot string) error {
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
		if entry.VersionInt > 0 {
			return fmt.Errorf("commit %s is already ingested for this branch lineage at snapshot %d (%s)", currentCommit, entry.VersionInt, mode)
		}
		return fmt.Errorf("commit %s is already ingested for this branch lineage (%s)", currentCommit, mode)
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
		if entry.VersionInt > snapshot {
			snapshot = entry.VersionInt
		}
	}
	return snapshot
}

// gitStatusPorcelain returns `git status --porcelain` output for the repo.
func gitStatusPorcelain(ctx context.Context, repoRoot string) (string, error) {
	return runGit(ctx, repoRoot, "status", "--porcelain")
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
