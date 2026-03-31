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

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// artifactIdentity captures source/artifact taxonomy derived for one ingest.
type artifactIdentity struct {
	SourceID        string            // SourceID identifies the source container.
	SourceKind      core.SourceKind   // SourceKind identifies the source container type.
	SourceURL       string            // SourceURL records the canonical source URL when known.
	ArtifactID      string            // ArtifactID identifies the importable artifact.
	ArtifactKind    core.ArtifactKind // ArtifactKind identifies the artifact taxonomy.
	ArtifactSubpath string            // ArtifactSubpath records the artifact directory under the source root.
	Language        core.Language     // Language identifies the primary source language.
}

// deriveArtifactSubpath resolves the artifact root relative to the detected source root.
func deriveArtifactSubpath(sourceRoot string, artifactRoot string) string {
	sourceRoot = strings.TrimSpace(sourceRoot)
	if sourceRoot == "" {
		sourceRoot = strings.TrimSpace(artifactRoot)
	}
	if canonicalRoot, err := canonicalLocalPath(sourceRoot); err == nil && canonicalRoot != "" {
		sourceRoot = canonicalRoot
	} else if absRoot, err := filepath.Abs(sourceRoot); err == nil && absRoot != "" {
		sourceRoot = absRoot
	}
	artifactRoot = strings.TrimSpace(artifactRoot)
	if canonicalRoot, err := canonicalLocalPath(artifactRoot); err == nil && canonicalRoot != "" {
		artifactRoot = canonicalRoot
	} else if absRoot, err := filepath.Abs(artifactRoot); err == nil && absRoot != "" {
		artifactRoot = absRoot
	}
	subpath := "."
	if sourceRoot != "" && artifactRoot != "" {
		if rel, err := filepath.Rel(sourceRoot, artifactRoot); err == nil {
			rel = filepath.Clean(strings.TrimSpace(rel))
			if rel != "" && rel != "." {
				return filepath.ToSlash(rel)
			}
		}
	}
	return subpath
}

// canonicalArtifactIDFromSource resolves one source-root-relative artifact id from a stable source identity.
func canonicalArtifactIDFromSource(artifactRoot string, sourceRoot string, sourceID string) string {
	sourceID = strings.TrimSpace(sourceID)
	if sourceID == "" {
		return ""
	}
	subpath := deriveArtifactSubpath(sourceRoot, artifactRoot)
	if subpath != "." {
		return strings.Trim(sourceID+"/"+strings.TrimPrefix(strings.TrimSpace(subpath), "/"), "/")
	}
	return sourceID
}

// deriveArtifactIdentity resolves source/artifact taxonomy for one ingest run.
func deriveArtifactIdentity(source repoSource, artifactID string, artifactRoot string) artifactIdentity {
	sourceRoot := strings.TrimSpace(source.SourceRoot)
	if sourceRoot == "" {
		sourceRoot = strings.TrimSpace(source.RepoRoot)
	}
	if sourceRoot == "" {
		sourceRoot = strings.TrimSpace(artifactRoot)
	}
	sourceID := strings.TrimSpace(source.SourceID)
	sourceKind := core.SourceKindLocalDir
	if strings.TrimSpace(source.SourceURL) != "" {
		sourceKind = core.SourceKindGitRepo
	}
	sourceURL := strings.TrimSpace(source.SourceURL)
	if sourceID == "" {
		if repo, ok := gitHubRepoFromArtifactID(artifactID); ok {
			sourceID = repo.SourceID
			if sourceURL == "" {
				sourceURL = repo.CloneURL
			}
			sourceKind = core.SourceKindGitRepo
		}
	}
	if sourceID == "" {
		sourceID = sourceRoot
	}
	return artifactIdentity{
		SourceID:        sourceID,
		SourceKind:      sourceKind,
		SourceURL:       sourceURL,
		ArtifactID:      strings.TrimSpace(artifactID),
		ArtifactKind:    core.ArtifactKindGoModule,
		ArtifactSubpath: deriveArtifactSubpath(sourceRoot, artifactRoot),
		Language:        core.LanguageGo,
	}
}

// gitHubRepoFromArtifactID derives a GitHub source repo identity from an artifact ID when it follows github.com/owner/repo[/module...].
func gitHubRepoFromArtifactID(artifactID string) (gitHubRepo, bool) {
	artifactID = strings.TrimSpace(artifactID)
	if !strings.HasPrefix(artifactID, "github.com/") {
		return gitHubRepo{}, false
	}
	parts := strings.Split(strings.TrimPrefix(artifactID, "github.com/"), "/")
	if len(parts) < 2 {
		return gitHubRepo{}, false
	}
	repo, err := parseGitHubRepoURL(strings.Join([]string{"github.com", parts[0], parts[1]}, "/"))
	if err != nil {
		return gitHubRepo{}, false
	}
	return repo, true
}

// resolveArtifactID resolves a stable artifact identifier for ingest lineage keys.
func resolveArtifactID(repoRoot string, sourceRoot string, explicitArtifactID string, sourceID string, logger ports.Logger) string {
	if artifactID := strings.TrimSpace(explicitArtifactID); artifactID != "" {
		return artifactID
	}
	if sourceID := strings.TrimSpace(sourceID); sourceID != "" {
		return canonicalArtifactIDFromSource(repoRoot, sourceRoot, sourceID)
	}
	modulePath, err := modulePathFromGoMod(repoRoot)
	rootlessGoWork := err != nil && errors.Is(err, os.ErrNotExist) && hasRootGoWork(repoRoot)
	if err == nil && strings.TrimSpace(modulePath) != "" {
		return strings.TrimSpace(modulePath)
	}
	if err != nil && logger != nil {
		if rootlessGoWork {
			logger.Info("module path unavailable at repo root; root go.work detected; falling back to source/path artifact id", "repo_root", repoRoot)
		} else {
			logger.Warn("module path unavailable; falling back to source/path artifact id", "err", err, "repo_root", repoRoot)
		}
	}
	artifactID := filepath.Base(repoRoot)
	if logger != nil {
		if rootlessGoWork {
			logger.Info("artifact id derived from path", "artifact_id", artifactID, "repo_root", repoRoot)
		} else {
			logger.Warn("artifact id derived from path", "artifact_id", artifactID, "repo_root", repoRoot)
		}
	}
	return artifactID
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

// resolveArtifactBranch resolves a stable branch for artifact_ref lineage tracking.
func resolveArtifactBranch(ctx context.Context, storage ports.StoragePort, artifactID string, explicitBranch string, detectedBranch string, logger ports.Logger) (string, error) {
	if branch := strings.TrimSpace(explicitBranch); branch != "" && !strings.EqualFold(branch, "HEAD") {
		return branch, nil
	}
	if branch := strings.TrimSpace(detectedBranch); branch != "" && !strings.EqualFold(branch, "HEAD") {
		return branch, nil
	}
	branch, err := loadArtifactDefaultBranch(ctx, storage, artifactID)
	if err != nil {
		return "", err
	}
	if strings.TrimSpace(branch) != "" {
		return strings.TrimSpace(branch), nil
	}
	if logger != nil {
		logger.Debug("git branch unavailable; defaulting to main", "artifact_id", artifactID, "detected_branch", strings.TrimSpace(detectedBranch))
	}
	return "main", nil
}

// loadArtifactDefaultBranch returns the persisted default branch for an artifact id when available.
func loadArtifactDefaultBranch(ctx context.Context, storage ports.StoragePort, artifactID string) (string, error) {
	if storage == nil {
		return "", nil
	}
	artifactID = strings.TrimSpace(artifactID)
	if artifactID == "" {
		return "", nil
	}
	index, ok, err := storage.LoadArtifactIndex(ctx, artifactID)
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
		branch := strings.TrimSpace(entry.ArtifactRef.Branch)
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
	var lastErr error
	for _, candidate := range revisionResolutionCandidates(commitish) {
		commit, err := runGit(ctx, repoRoot, "rev-parse", candidate)
		if err != nil {
			lastErr = err
			continue
		}
		commit = strings.TrimSpace(commit)
		if !isLikelyGitHash(commit) {
			lastErr = fmt.Errorf("resolved commit hash is invalid for %q", candidate)
			continue
		}
		return commit, nil
	}
	if lastErr != nil {
		return "", fmt.Errorf("resolve commit %q: %w", commitish, lastErr)
	}
	return "", fmt.Errorf("resolve commit %q: no candidate matched", commitish)
}

// resolveTargetCommitHash resolves one ingest target commit using explicit branch context when no commit was provided.
func resolveTargetCommitHash(ctx context.Context, repoRoot string, commitish string, explicitBranch string, detectedCommit string) (string, error) {
	commitish = strings.TrimSpace(commitish)
	if commitish != "" {
		return resolveCommitHash(ctx, repoRoot, commitish)
	}
	if branch := strings.TrimSpace(explicitBranch); branch != "" && !strings.EqualFold(branch, "HEAD") {
		return resolveCommitHash(ctx, repoRoot, branch)
	}
	if commit := strings.TrimSpace(detectedCommit); commit != "" {
		return resolveCommitHash(ctx, repoRoot, commit)
	}
	return resolveCommitHash(ctx, repoRoot, "")
}

// revisionResolutionCandidates returns revision strings in fallback order for local git resolution.
func revisionResolutionCandidates(revision string) []string {
	revision = strings.TrimSpace(revision)
	if revision == "" {
		return []string{revision}
	}
	candidates := make([]string, 0, 4)
	addCandidate := func(candidate string) {
		candidate = strings.TrimSpace(candidate)
		if candidate == "" {
			return
		}
		for _, existing := range candidates {
			if existing == candidate {
				return
			}
		}
		candidates = append(candidates, candidate)
	}
	addCandidate(revision)
	if isLikelyGitHash(revision) || strings.HasPrefix(revision, "refs/") || strings.HasPrefix(revision, "origin/") || strings.EqualFold(revision, "HEAD") {
		return candidates
	}
	addCandidate("origin/" + revision)
	addCandidate("refs/heads/" + revision)
	addCandidate("refs/remotes/origin/" + revision)
	return candidates
}

// resolveLatestTagBranch selects the branch ref used for latest-tag discovery.
func resolveLatestTagBranch(explicitBranch string, detectedBranch string, commitExplicit bool) string {
	if !commitExplicit {
		if branch := strings.TrimSpace(explicitBranch); branch != "" && !strings.EqualFold(branch, "HEAD") {
			return branch
		}
	}
	return strings.TrimSpace(detectedBranch)
}
