// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"errors"
	"fmt"
	"os/exec"
	"strings"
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

// ensureCommitMonotonic fails when current commit is not ahead of the last commit.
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
		return fmt.Errorf("latest commit %s is behind last %s commit %s", currentCommit, mode, lastCommit)
	}
	return nil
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
