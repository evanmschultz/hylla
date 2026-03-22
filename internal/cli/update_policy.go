// Package cli wires CLI commands to application services.
package cli

import (
	"fmt"
	"regexp"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// gitDescribeNonExactSuffixPattern matches non-exact `git describe` suffixes like `-1-gabcdef123456`.
var gitDescribeNonExactSuffixPattern = regexp.MustCompile(`-\d+-g[0-9a-fA-F]+(?:-dirty)?$`)

// updatePolicyResolution captures one stored or inferred lineage policy decision.
type updatePolicyResolution struct {
	Policy             *core.ArtifactUpdatePolicy // Policy carries the resolved policy when one can be determined safely.
	Stored             bool                       // Stored reports whether the resolved policy came from persisted metadata.
	ConfirmRequired    bool                       // ConfirmRequired reports whether the lineage needs explicit user confirmation before adoption.
	ConfirmationReason string                     // ConfirmationReason explains why policy adoption cannot be inferred safely.
}

// inferUpdatePolicyForIngest derives the default persisted policy for one explicit ingest request.
func inferUpdatePolicyForIngest(artifactRef core.ArtifactRef, requestedRef string, branch string, commit string, commitExplicit bool, latestRelease string) *core.ArtifactUpdatePolicy {
	requestedRef = strings.TrimSpace(requestedRef)
	branch = strings.TrimSpace(branch)
	commit = strings.TrimSpace(commit)
	latestRelease = strings.TrimSpace(latestRelease)
	if requestedRef != "" {
		if parsed, ok := parseSemverTag(requestedRef); ok {
			if parsed.Pre == "" {
				selectorKind := core.ArtifactUpdateSelectorKindVersionTag
				if moduleTagPrefix(artifactRef.ArtifactID) == "" && strings.EqualFold(requestedRef, latestRelease) {
					selectorKind = core.ArtifactUpdateSelectorKindRelease
				}
				return &core.ArtifactUpdatePolicy{
					Mode:            core.ArtifactUpdateModeStableRelease,
					SelectorKind:    selectorKind,
					SelectorValue:   requestedRef,
					TrackedBranch:   branch,
					AllowPrerelease: false,
				}
			}
			return &core.ArtifactUpdatePolicy{
				Mode:            core.ArtifactUpdateModeFloatingBranch,
				SelectorKind:    core.ArtifactUpdateSelectorKindPrereleaseTag,
				SelectorValue:   requestedRef,
				TrackedBranch:   resolveTrackedBranch(requestedRef, branch),
				AllowPrerelease: true,
			}
		}
		if isLikelyGitHash(requestedRef) {
			return &core.ArtifactUpdatePolicy{
				Mode:            core.ArtifactUpdateModeFloatingBranch,
				SelectorKind:    core.ArtifactUpdateSelectorKindCommit,
				SelectorValue:   requestedRef,
				TrackedBranch:   branch,
				AllowPrerelease: false,
			}
		}
		return &core.ArtifactUpdatePolicy{
			Mode:            core.ArtifactUpdateModeFloatingBranch,
			SelectorKind:    core.ArtifactUpdateSelectorKindBranchHead,
			SelectorValue:   requestedRef,
			TrackedBranch:   resolveTrackedBranch(requestedRef, branch),
			AllowPrerelease: false,
		}
	}
	if commitExplicit && commit != "" {
		return &core.ArtifactUpdatePolicy{
			Mode:            core.ArtifactUpdateModeFloatingBranch,
			SelectorKind:    core.ArtifactUpdateSelectorKindCommit,
			SelectorValue:   commit,
			TrackedBranch:   branch,
			AllowPrerelease: false,
		}
	}
	if branch == "" {
		return nil
	}
	return &core.ArtifactUpdatePolicy{
		Mode:            core.ArtifactUpdateModeFloatingBranch,
		SelectorKind:    core.ArtifactUpdateSelectorKindBranchHead,
		SelectorValue:   branch,
		TrackedBranch:   branch,
		AllowPrerelease: false,
	}
}

// resolveStoredOrInferredUpdatePolicy returns the persisted policy or a safe legacy inference outcome.
func resolveStoredOrInferredUpdatePolicy(metadata core.ArtifactMetadata) updatePolicyResolution {
	if metadata.UpdatePolicy != nil {
		cloned := metadata.UpdatePolicy.Clone()
		if cloned == nil {
			return updatePolicyResolution{ConfirmRequired: true, ConfirmationReason: "stored update policy is empty"}
		}
		if err := cloned.Validate(); err != nil {
			return updatePolicyResolution{ConfirmRequired: true, ConfirmationReason: err.Error()}
		}
		return updatePolicyResolution{
			Policy: cloned,
			Stored: true,
		}
	}
	if strings.TrimSpace(metadata.SourceURL) == "" {
		return updatePolicyResolution{ConfirmRequired: true, ConfirmationReason: "source_url is missing"}
	}
	if strings.TrimSpace(metadata.ArtifactRef.Branch) == "" {
		return updatePolicyResolution{ConfirmRequired: true, ConfirmationReason: "tracked branch is missing"}
	}
	if isCopiedBranchWithoutActivation(metadata) {
		return updatePolicyResolution{ConfirmRequired: true, ConfirmationReason: "copied branch lineage needs explicit policy confirmation"}
	}
	exactTag, exactTagOK := exactSemverTagFromDescribe(metadata.GitDescribe)
	if exactTagOK {
		parsed, _ := parseSemverTag(exactTag)
		if parsed.Pre == "" {
			selectorKind := core.ArtifactUpdateSelectorKindVersionTag
			if isRootReleaseSelection(metadata.ArtifactRef.ArtifactID, metadata.LatestRelease, exactTag) {
				selectorKind = core.ArtifactUpdateSelectorKindRelease
			}
			return updatePolicyResolution{
				Policy: &core.ArtifactUpdatePolicy{
					Mode:            core.ArtifactUpdateModeStableRelease,
					SelectorKind:    selectorKind,
					SelectorValue:   exactTag,
					TrackedBranch:   metadata.ArtifactRef.Branch,
					AllowPrerelease: false,
				},
			}
		}
		return updatePolicyResolution{
			Policy: &core.ArtifactUpdatePolicy{
				Mode:            core.ArtifactUpdateModeFloatingBranch,
				SelectorKind:    core.ArtifactUpdateSelectorKindPrereleaseTag,
				SelectorValue:   exactTag,
				TrackedBranch:   metadata.ArtifactRef.Branch,
				AllowPrerelease: true,
			},
		}
	}
	return updatePolicyResolution{
		ConfirmRequired:    true,
		ConfirmationReason: legacyPolicyConfirmationReason(metadata),
	}
}

// isCopiedBranchWithoutActivation reports whether copied-branch metadata still lacks activated branch-head state.
func isCopiedBranchWithoutActivation(metadata core.ArtifactMetadata) bool {
	return metadata.CurrentSnapshot == 0 &&
		strings.TrimSpace(metadata.LastProcessedCommit) == "" &&
		strings.TrimSpace(metadata.TargetCommit) == "" &&
		len(metadata.IngestSnapshotLedger) > 0
}

// resolveTrackedBranch prefers an explicit lineage branch while still honoring branch-name refs.
func resolveTrackedBranch(requestedRef string, branch string) string {
	branch = strings.TrimSpace(branch)
	if branch != "" {
		return branch
	}
	requestedRef = strings.TrimSpace(requestedRef)
	if requestedRef == "" || isLikelyGitHash(requestedRef) {
		return ""
	}
	if _, ok := parseSemverTag(requestedRef); ok {
		return ""
	}
	return requestedRef
}

// exactSemverTagFromDescribe reports whether git describe points at one exact semver tag.
func exactSemverTagFromDescribe(describe string) (string, bool) {
	describe = strings.TrimSpace(describe)
	if describe == "" {
		return "", false
	}
	if gitDescribeNonExactSuffixPattern.MatchString(describe) {
		return "", false
	}
	if _, ok := parseSemverTag(describe); !ok {
		return "", false
	}
	return describe, true
}

// isRootReleaseSelection reports whether a stable root-lineage descriptor aligns with a published release selector.
func isRootReleaseSelection(artifactID string, latestRelease string, exactTag string) bool {
	if strings.TrimSpace(moduleTagPrefix(artifactID)) != "" {
		return false
	}
	latestRelease = strings.TrimSpace(latestRelease)
	exactTag = strings.TrimSpace(exactTag)
	return latestRelease != "" && strings.EqualFold(latestRelease, exactTag)
}

// legacyPolicyConfirmationReason explains why a legacy lineage cannot be inferred safely.
func legacyPolicyConfirmationReason(metadata core.ArtifactMetadata) string {
	switch {
	case strings.TrimSpace(metadata.SourceURL) == "":
		return "source_url is missing"
	case strings.TrimSpace(metadata.ArtifactRef.Branch) == "":
		return "tracked branch is missing"
	case strings.TrimSpace(metadata.ModuleVersion) != "" && strings.TrimSpace(metadata.ModuleVersion) != "0":
		return fmt.Sprintf("legacy lineage %s needs an explicit update policy because %s is not an exact stable tag", metadata.ArtifactRef.String(), metadata.ModuleVersion)
	case strings.TrimSpace(metadata.GitDescribe) == "":
		return "git_describe does not identify an exact tag"
	default:
		return fmt.Sprintf("legacy lineage %s needs an explicit update policy", metadata.ArtifactRef.String())
	}
}
