// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"

	"github.com/evanmschultz/hylla/internal/ports"
)

// resolveRepoID resolves a stable repo identifier for ingest lineage keys.
func resolveRepoID(repoRoot string, explicitRepoID string, sourceRepoID string, logger ports.Logger) string {
	if repoID := strings.TrimSpace(explicitRepoID); repoID != "" {
		return repoID
	}
	modulePath, err := modulePathFromGoMod(repoRoot)
	rootlessGoWork := err != nil && errors.Is(err, os.ErrNotExist) && hasRootGoWork(repoRoot)
	if err == nil && strings.TrimSpace(modulePath) != "" {
		return strings.TrimSpace(modulePath)
	}
	if err != nil && logger != nil {
		if rootlessGoWork {
			logger.Info("module path unavailable at repo root; root go.work detected; falling back to source/path repo id", "repo_root", repoRoot)
		} else {
			logger.Warn("module path unavailable; falling back to source/path repo id", "err", err, "repo_root", repoRoot)
		}
	}
	if repoID := strings.TrimSpace(sourceRepoID); repoID != "" {
		return repoID
	}
	repoID := filepath.Base(repoRoot)
	if logger != nil {
		if rootlessGoWork {
			logger.Info("repo id derived from path", "repo_id", repoID, "repo_root", repoRoot)
		} else {
			logger.Warn("repo id derived from path", "repo_id", repoID, "repo_root", repoRoot)
		}
	}
	return repoID
}

// hasRootGoWork reports whether go.work exists directly at the repo root.
func hasRootGoWork(repoRoot string) bool {
	repoRoot = strings.TrimSpace(repoRoot)
	if repoRoot == "" {
		return false
	}
	info, err := os.Stat(filepath.Join(repoRoot, "go.work"))
	return err == nil && !info.IsDir()
}

// resolveRepoBranch resolves a stable branch for repo_ref lineage tracking.
func resolveRepoBranch(ctx context.Context, storage ports.StoragePort, repoID string, explicitBranch string, detectedBranch string, logger ports.Logger) (string, error) {
	if branch := strings.TrimSpace(explicitBranch); branch != "" && !strings.EqualFold(branch, "HEAD") {
		return branch, nil
	}
	if branch := strings.TrimSpace(detectedBranch); branch != "" && !strings.EqualFold(branch, "HEAD") {
		return branch, nil
	}
	branch, err := loadRepoDefaultBranch(ctx, storage, repoID)
	if err != nil {
		return "", err
	}
	if strings.TrimSpace(branch) != "" {
		return strings.TrimSpace(branch), nil
	}
	if logger != nil {
		logger.Debug("git branch unavailable; defaulting to main", "repo_id", repoID, "detected_branch", strings.TrimSpace(detectedBranch))
	}
	return "main", nil
}

// loadRepoDefaultBranch returns the persisted default branch for a repo id when available.
func loadRepoDefaultBranch(ctx context.Context, storage ports.StoragePort, repoID string) (string, error) {
	if storage == nil {
		return "", nil
	}
	repoID = strings.TrimSpace(repoID)
	if repoID == "" {
		return "", nil
	}
	index, ok, err := storage.LoadRepoIndex(ctx, repoID)
	if err != nil {
		return "", err
	}
	if !ok {
		return "", nil
	}
	if branch := strings.TrimSpace(index.DefaultBranch); branch != "" {
		return branch, nil
	}
	branches := make([]string, 0, len(index.Branches))
	seen := map[string]struct{}{}
	for _, entry := range index.Branches {
		branch := strings.TrimSpace(entry.RepoRef.Branch)
		if branch == "" {
			continue
		}
		if _, exists := seen[branch]; exists {
			continue
		}
		seen[branch] = struct{}{}
		branches = append(branches, branch)
	}
	if len(branches) == 0 {
		return "", nil
	}
	if containsExact(branches, "main") {
		return "main", nil
	}
	if containsExact(branches, "master") {
		return "master", nil
	}
	sort.Strings(branches)
	return branches[0], nil
}

// containsExact reports whether values contains the exact target.
func containsExact(values []string, target string) bool {
	for _, value := range values {
		if value == target {
			return true
		}
	}
	return false
}

// resolveCommitHash resolves one commit-ish value into a concrete commit hash.
func resolveCommitHash(ctx context.Context, repoRoot string, commitish string) (string, error) {
	commitish = strings.TrimSpace(commitish)
	if commitish == "" {
		commitish = "HEAD"
	}
	commit, err := runGit(ctx, repoRoot, "rev-parse", commitish)
	if err != nil {
		return "", fmt.Errorf("resolve commit %q: %w", commitish, err)
	}
	commit = strings.TrimSpace(commit)
	if !isLikelyGitHash(commit) {
		return "", fmt.Errorf("resolved commit hash is invalid for %q", commitish)
	}
	return commit, nil
}
