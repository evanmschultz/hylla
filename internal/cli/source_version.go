// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/cli/tui"
	"github.com/evanmschultz/hylla/internal/core"
)

// resolvedSourceVersionTarget captures one source plus the git root used for
// branch, tag, and commit selection.
type resolvedSourceVersionTarget struct {
	source   repoSource
	repoRoot string
	runID    string
	gitRepo  bool
	local    bool
}

// resolveSourceVersionTarget resolves one source plus the git-capable root
// used for source-aware branch, tag, and commit selection.
func resolveSourceVersionTarget(
	ctx context.Context,
	config core.Config,
	sourceDir string,
	sourceURL string,
	runID string,
) (resolvedSourceVersionTarget, error) {
	if ctx == nil {
		ctx = context.Background()
	}
	target := resolvedSourceVersionTarget{
		runID: normalizeSourceVersionRunID(runID),
		local: strings.TrimSpace(sourceDir) != "" && strings.TrimSpace(sourceURL) == "",
	}
	source, err := resolveRepoSource(repoSourceOptions{
		SourceDir: strings.TrimSpace(sourceDir),
		SourceURL: strings.TrimSpace(sourceURL),
		RunID:     target.runID,
		TempDir:   resolveIngestTempBase(config),
		Ctx:       ctx,
	})
	if err != nil {
		return resolvedSourceVersionTarget{}, err
	}
	target.source = source
	target.repoRoot = strings.TrimSpace(source.SourceRoot)
	if target.repoRoot == "" {
		target.repoRoot = strings.TrimSpace(source.RepoRoot)
	}
	target.gitRepo = isGitRepository(ctx, target.repoRoot)
	return target, nil
}

// normalizeSourceVersionRunID returns the run identifier used for source-aware
// version and commit lookups.
func normalizeSourceVersionRunID(runID string) string {
	runID = strings.TrimSpace(runID)
	if runID != "" {
		return runID
	}
	return fmt.Sprintf("inspect-%s", time.Now().UTC().Format("20060102T150405Z"))
}

// isGitRepository reports whether the provided root can answer git metadata
// queries, including bare repositories.
func isGitRepository(ctx context.Context, repoRoot string) bool {
	repoRoot = strings.TrimSpace(repoRoot)
	if repoRoot == "" {
		return false
	}
	_, err := runGit(ctx, repoRoot, "rev-parse", "--git-dir")
	return err == nil
}

// buildRepoVersionOptions resolves branch, tag, and commit picker metadata for
// one already-resolved source target.
func buildRepoVersionOptions(
	ctx context.Context,
	target resolvedSourceVersionTarget,
	branch string,
) (tui.RepoVersionOptions, error) {
	options := tui.RepoVersionOptions{RunID: strings.TrimSpace(target.runID)}
	if !target.gitRepo {
		return options, nil
	}
	defaultBranch, err := repoDefaultBranch(ctx, target.repoRoot)
	if err != nil {
		if !target.local {
			return tui.RepoVersionOptions{}, err
		}
		currentBranch, _, metadataErr := gitMetadata(ctx, target.repoRoot)
		if metadataErr != nil {
			return tui.RepoVersionOptions{}, err
		}
		defaultBranch = strings.TrimSpace(currentBranch)
	}
	if target.local && defaultBranch != "" {
		if _, refErr := repoRefForBranch(ctx, target.repoRoot, defaultBranch); refErr != nil {
			currentBranch, _, metadataErr := gitMetadata(ctx, target.repoRoot)
			if metadataErr == nil && strings.TrimSpace(currentBranch) != "" && !strings.EqualFold(strings.TrimSpace(currentBranch), "HEAD") {
				defaultBranch = strings.TrimSpace(currentBranch)
			}
		}
	}
	requestedBranch := strings.TrimSpace(branch)
	selectedBranch := requestedBranch
	if selectedBranch == "" {
		candidateBranch := strings.TrimSpace(defaultBranch)
		if candidateBranch != "" {
			if _, refErr := repoRefForBranch(ctx, target.repoRoot, candidateBranch); refErr == nil {
				selectedBranch = candidateBranch
			}
		}
	}
	latestTag, err := gitLatestTagForRef(ctx, target.repoRoot, selectedBranch)
	if err != nil {
		return tui.RepoVersionOptions{}, err
	}
	latestSemver, err := gitLatestSemverTagForRef(ctx, target.repoRoot, selectedBranch)
	if err != nil {
		return tui.RepoVersionOptions{}, err
	}
	currentPackageVersion, err := gitLatestStableSemverTagForRef(ctx, target.repoRoot, selectedBranch)
	if err != nil {
		return tui.RepoVersionOptions{}, err
	}
	commitOptions, err := listRepoCommitOptionsForRef(ctx, target.repoRoot, selectedBranch, 5)
	if err != nil {
		return tui.RepoVersionOptions{}, err
	}
	versionOptions, err := listRepoVersionOptionsForRef(ctx, target.repoRoot, selectedBranch, 250)
	if err != nil {
		return tui.RepoVersionOptions{}, err
	}
	moduleLatestOptions := buildRepoModuleLatestOptions(versionOptions)
	branchOptions, err := listRepoBranchOptions(ctx, target.repoRoot, 250, defaultBranch)
	if err != nil {
		return tui.RepoVersionOptions{}, err
	}
	branchHeadRelation, branchHeadAhead, branchHeadBehind, err := resolveRepoVersionHeadRelation(ctx, target.repoRoot, selectedBranch, currentPackageVersion)
	if err != nil {
		return tui.RepoVersionOptions{}, err
	}
	resolvedDefaultBranch := strings.TrimSpace(defaultBranch)
	if requestedBranch == "" && selectedBranch == "" {
		resolvedDefaultBranch = ""
	}
	return tui.RepoVersionOptions{
		RunID:                 strings.TrimSpace(target.runID),
		GitRepo:               true,
		LatestTag:             strings.TrimSpace(latestTag),
		LatestSemver:          strings.TrimSpace(latestSemver),
		CurrentPackageVersion: strings.TrimSpace(currentPackageVersion),
		BranchHeadRelation:    branchHeadRelation,
		BranchHeadAhead:       branchHeadAhead,
		BranchHeadBehind:      branchHeadBehind,
		DefaultBranch:         resolvedDefaultBranch,
		Versioned:             len(versionOptions) > 0,
		BranchOptions:         branchOptions,
		VersionOptions:        versionOptions,
		ModuleLatestOptions:   moduleLatestOptions,
		CommitOptions:         commitOptions,
	}, nil
}
