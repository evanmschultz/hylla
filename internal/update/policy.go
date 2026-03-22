// Package update owns backend planning and execution support for ingested-source updates.
package update

import (
	"fmt"
	"regexp"
	"strconv"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// gitDescribeNonExactSuffixPattern matches non-exact `git describe` suffixes like `-1-gabcdef123456`.
var gitDescribeNonExactSuffixPattern = regexp.MustCompile(`-\d+-g[0-9a-fA-F]+(?:-dirty)?$`)

// InferUpdatePolicyForIngest derives the default persisted policy for one explicit ingest request.
func InferUpdatePolicyForIngest(artifactRef core.ArtifactRef, requestedRef string, branch string, commit string, commitExplicit bool, latestRelease string) *core.ArtifactUpdatePolicy {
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

// ResolveStoredOrInferredPolicy returns the persisted policy or a safe legacy inference outcome.
func ResolveStoredOrInferredPolicy(metadata core.ArtifactMetadata) PolicyResolution {
	if metadata.UpdatePolicy != nil {
		cloned := metadata.UpdatePolicy.Clone()
		if cloned == nil {
			return PolicyResolution{ConfirmRequired: true, ConfirmationReason: "stored update policy is empty"}
		}
		if err := cloned.Validate(); err != nil {
			return PolicyResolution{ConfirmRequired: true, ConfirmationReason: err.Error()}
		}
		return PolicyResolution{
			Policy: cloned,
			Stored: true,
		}
	}
	if strings.TrimSpace(metadata.SourceURL) == "" {
		return PolicyResolution{ConfirmRequired: true, ConfirmationReason: "source_url is missing"}
	}
	if strings.TrimSpace(metadata.ArtifactRef.Branch) == "" {
		return PolicyResolution{ConfirmRequired: true, ConfirmationReason: "tracked branch is missing"}
	}
	if isCopiedBranchWithoutActivation(metadata) {
		return PolicyResolution{ConfirmRequired: true, ConfirmationReason: "copied branch lineage needs explicit policy confirmation"}
	}
	exactTag, exactTagOK := ExactSemverTagFromDescribe(metadata.GitDescribe)
	if exactTagOK {
		parsed, _ := parseSemverTag(exactTag)
		if parsed.Pre == "" {
			selectorKind := core.ArtifactUpdateSelectorKindVersionTag
			if IsRootReleaseSelection(metadata.ArtifactRef.ArtifactID, metadata.LatestRelease, exactTag) {
				selectorKind = core.ArtifactUpdateSelectorKindRelease
			}
			return PolicyResolution{
				Policy: &core.ArtifactUpdatePolicy{
					Mode:            core.ArtifactUpdateModeStableRelease,
					SelectorKind:    selectorKind,
					SelectorValue:   exactTag,
					TrackedBranch:   metadata.ArtifactRef.Branch,
					AllowPrerelease: false,
				},
			}
		}
		return PolicyResolution{
			Policy: &core.ArtifactUpdatePolicy{
				Mode:            core.ArtifactUpdateModeFloatingBranch,
				SelectorKind:    core.ArtifactUpdateSelectorKindPrereleaseTag,
				SelectorValue:   exactTag,
				TrackedBranch:   metadata.ArtifactRef.Branch,
				AllowPrerelease: true,
			},
		}
	}
	return PolicyResolution{
		ConfirmRequired:    true,
		ConfirmationReason: legacyPolicyConfirmationReason(metadata),
	}
}

// ResolveModeSelectionPolicy chooses the persisted policy shape for one mode-selection request.
func ResolveModeSelectionPolicy(metadata core.ArtifactMetadata, resolution PolicyResolution, mode core.ArtifactUpdateMode, preserveCurrent bool) (*core.ArtifactUpdatePolicy, error) {
	if preserveCurrent && resolution.Policy != nil && resolution.Policy.Mode == mode {
		cloned := resolution.Policy.Clone()
		if cloned != nil {
			return cloned, nil
		}
	}
	return BuildUpdatePolicyForModeSelection(metadata, mode)
}

// BuildUpdatePolicyForModeSelection derives one explicit persisted policy for a mode-selection request.
func BuildUpdatePolicyForModeSelection(metadata core.ArtifactMetadata, mode core.ArtifactUpdateMode) (*core.ArtifactUpdatePolicy, error) {
	policy := &core.ArtifactUpdatePolicy{Mode: mode}
	switch mode {
	case core.ArtifactUpdateModeStableRelease:
		policy.SelectorKind, policy.SelectorValue = StableReleaseSelectorForMetadata(metadata)
	case core.ArtifactUpdateModeFloatingBranch:
		trackedBranch := strings.TrimSpace(metadata.ArtifactRef.Branch)
		if trackedBranch == "" {
			return nil, fmt.Errorf("tracked branch is missing")
		}
		policy.SelectorKind = core.ArtifactUpdateSelectorKindBranchHead
		policy.SelectorValue = trackedBranch
		policy.TrackedBranch = trackedBranch
	case core.ArtifactUpdateModePinned:
		policy.SelectorKind, policy.SelectorValue, policy.AllowPrerelease = PinnedSelectorForMetadata(metadata)
	default:
		return nil, fmt.Errorf("update policy mode %q is invalid", mode)
	}
	if err := policy.Validate(); err != nil {
		return nil, err
	}
	return policy, nil
}

// StableReleaseSelectorForMetadata picks the best stable selector metadata for persisted stable-release tracking.
func StableReleaseSelectorForMetadata(metadata core.ArtifactMetadata) (core.ArtifactUpdateSelectorKind, string) {
	exactTag, exactTagOK := ExactSemverTagFromDescribe(metadata.GitDescribe)
	if exactTagOK && isStableSemverTag(exactTag) {
		if IsRootReleaseSelection(metadata.ArtifactRef.ArtifactID, metadata.LatestRelease, exactTag) {
			return core.ArtifactUpdateSelectorKindRelease, exactTag
		}
		return core.ArtifactUpdateSelectorKindVersionTag, exactTag
	}
	if strings.TrimSpace(moduleTagPrefix(metadata.ArtifactRef.ArtifactID)) == "" && isStableSemverTag(metadata.LatestRelease) {
		return core.ArtifactUpdateSelectorKindRelease, strings.TrimSpace(metadata.LatestRelease)
	}
	if isStableSemverTag(metadata.LatestTag) {
		return core.ArtifactUpdateSelectorKindVersionTag, strings.TrimSpace(metadata.LatestTag)
	}
	return core.ArtifactUpdateSelectorKindVersionTag, ""
}

// PinnedSelectorForMetadata picks the best explicit selector to preserve a lineage as pinned.
func PinnedSelectorForMetadata(metadata core.ArtifactMetadata) (core.ArtifactUpdateSelectorKind, string, bool) {
	if commit := strings.TrimSpace(metadata.TargetCommit); commit != "" {
		return core.ArtifactUpdateSelectorKindCommit, commit, false
	}
	if commit := strings.TrimSpace(metadata.LastStructuralCommit); commit != "" {
		return core.ArtifactUpdateSelectorKindCommit, commit, false
	}
	if exactTag, ok := ExactSemverTagFromDescribe(metadata.GitDescribe); ok {
		if parsed, semverOK := parseSemverTag(exactTag); semverOK && parsed.Pre != "" {
			return core.ArtifactUpdateSelectorKindPrereleaseTag, exactTag, true
		}
		return core.ArtifactUpdateSelectorKindVersionTag, exactTag, false
	}
	if branch := strings.TrimSpace(metadata.ArtifactRef.Branch); branch != "" {
		return core.ArtifactUpdateSelectorKindBranchHead, branch, false
	}
	return core.ArtifactUpdateSelectorKindCommit, "", false
}

// UpdateDuplicateCommitIsNoOp reports whether a duplicate-commit update already matches the current lineage state.
func UpdateDuplicateCommitIsNoOp(metadata core.ArtifactMetadata, policy core.ArtifactUpdatePolicy, requestedRef string, targetCommit string) bool {
	targetCommit = strings.TrimSpace(targetCommit)
	if targetCommit == "" {
		return false
	}
	switch policy.Mode {
	case core.ArtifactUpdateModeFloatingBranch:
		return true
	case core.ArtifactUpdateModeStableRelease:
		return stableRequestedRefMatchesStoredMetadata(metadata, policy, requestedRef)
	default:
		return false
	}
}

// UpdateDuplicateCommitNoOpReason returns a user-facing no-op reason for duplicate-commit update plans.
func UpdateDuplicateCommitNoOpReason(policy core.ArtifactUpdatePolicy) string {
	switch policy.Mode {
	case core.ArtifactUpdateModeFloatingBranch:
		return "tracked branch head already ingested"
	case core.ArtifactUpdateModeStableRelease:
		return "requested stable ref already ingested"
	default:
		return "requested ref already ingested"
	}
}

// ExactSemverTagFromDescribe reports whether git describe points at one exact semver tag.
func ExactSemverTagFromDescribe(describe string) (string, bool) {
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

// IsRootReleaseSelection reports whether a stable root-lineage descriptor aligns with a published release selector.
func IsRootReleaseSelection(artifactID string, latestRelease string, exactTag string) bool {
	if strings.TrimSpace(moduleTagPrefix(artifactID)) != "" {
		return false
	}
	latestRelease = strings.TrimSpace(latestRelease)
	exactTag = strings.TrimSpace(exactTag)
	return latestRelease != "" && strings.EqualFold(latestRelease, exactTag)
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

// isCopiedBranchWithoutActivation reports whether copied-branch metadata still lacks activated branch-head state.
func isCopiedBranchWithoutActivation(metadata core.ArtifactMetadata) bool {
	return metadata.CurrentSnapshot == 0 &&
		strings.TrimSpace(metadata.LastProcessedCommit) == "" &&
		strings.TrimSpace(metadata.TargetCommit) == "" &&
		len(metadata.IngestSnapshotLedger) > 0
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

// stableRequestedRefMatchesStoredMetadata reports whether the requested stable ref is already reflected in stored lineage metadata.
func stableRequestedRefMatchesStoredMetadata(metadata core.ArtifactMetadata, policy core.ArtifactUpdatePolicy, requestedRef string) bool {
	requestedRef = strings.TrimSpace(requestedRef)
	if requestedRef == "" {
		return false
	}
	if policy.SelectorKind == core.ArtifactUpdateSelectorKindRelease {
		return strings.EqualFold(strings.TrimSpace(metadata.LatestRelease), requestedRef)
	}
	for _, candidate := range []string{
		metadata.LastProcessedTag,
		metadata.GitDescribe,
		metadata.LatestTag,
		metadata.LatestRelease,
	} {
		if strings.EqualFold(strings.TrimSpace(candidate), requestedRef) {
			return true
		}
	}
	return false
}

// displayRepoIdentity builds a compact repo label from stored source identity data.
func displayRepoIdentity(sourceIdentity string, sourceURL string) string {
	if display, ok := displayFromSourceURL(sourceURL); ok {
		return display
	}
	sourceIdentity = strings.TrimSpace(sourceIdentity)
	if sourceIdentity == "" {
		return ""
	}
	parts := strings.Split(sourceIdentity, "/")
	if len(parts) >= 3 && hostedVCSDomain(parts[0]) {
		return strings.Join(parts[1:3], "/")
	}
	if len(parts) >= 2 {
		return strings.Join(parts[len(parts)-2:], "/")
	}
	return sourceIdentity
}

// displayFromSourceURL formats a compact repo label from a canonical source URL.
func displayFromSourceURL(sourceURL string) (string, bool) {
	sourceURL = strings.TrimSpace(sourceURL)
	if sourceURL == "" {
		return "", false
	}
	sourceURL = strings.TrimSuffix(sourceURL, ".git")
	switch {
	case strings.HasPrefix(sourceURL, "https://"):
		sourceURL = strings.TrimPrefix(sourceURL, "https://")
	case strings.HasPrefix(sourceURL, "http://"):
		sourceURL = strings.TrimPrefix(sourceURL, "http://")
	case strings.HasPrefix(sourceURL, "ssh://"):
		sourceURL = strings.TrimPrefix(sourceURL, "ssh://")
	}
	sourceURL = strings.TrimPrefix(sourceURL, "git@")
	sourceURL = strings.ReplaceAll(sourceURL, ":", "/")
	parts := strings.Split(strings.Trim(sourceURL, "/"), "/")
	if len(parts) >= 3 && hostedVCSDomain(parts[0]) {
		return strings.Join(parts[1:3], "/"), true
	}
	if len(parts) >= 2 {
		return strings.Join(parts[len(parts)-2:], "/"), true
	}
	return sourceURL, true
}

// rootArtifactIdentity derives one root artifact identity from a possibly nested module artifact ID.
func rootArtifactIdentity(artifactID string) string {
	artifactID = strings.TrimSpace(artifactID)
	if artifactID == "" {
		return ""
	}
	parts := strings.Split(artifactID, "/")
	rootSegments := 2
	if len(parts) >= 3 && hostedVCSDomain(parts[0]) {
		rootSegments = 3
	}
	if len(parts) <= rootSegments {
		return artifactID
	}
	return strings.Join(parts[:rootSegments], "/")
}

// moduleTagPrefix derives the nested module tag prefix from one artifact identity.
func moduleTagPrefix(repoID string) string {
	repoID = strings.TrimSpace(repoID)
	if repoID == "" {
		return ""
	}
	parts := strings.Split(repoID, "/")
	if len(parts) < 3 {
		return ""
	}
	rootSegments := 2
	if hostedVCSDomain(parts[0]) && len(parts) >= 3 {
		rootSegments = 3
	}
	if len(parts) <= rootSegments {
		return ""
	}
	return strings.Join(parts[rootSegments:], "/")
}

// hostedVCSDomain reports whether a host commonly uses owner/repo roots.
func hostedVCSDomain(host string) bool {
	switch strings.TrimSpace(host) {
	case "github.com", "gitlab.com", "bitbucket.org":
		return true
	default:
		return false
	}
}

// semverParts holds parsed semver components.
type semverParts struct {
	Raw    string // Raw is the original tag string.
	Prefix string // Prefix is the optional module tag path.
	Major  int    // Major is the semver major.
	Minor  int    // Minor is the semver minor.
	Patch  int    // Patch is the semver patch.
	Pre    string // Pre holds the prerelease segment without a leading '-'.
}

// parseSemverTag parses vMAJOR.MINOR.PATCH tags with optional module prefixes and prereleases.
func parseSemverTag(tag string) (semverParts, bool) {
	rawTag := strings.TrimSpace(tag)
	coreTag, prefix, ok := semverCoreFromTag(rawTag)
	if !ok {
		return semverParts{}, false
	}
	coreValue := strings.TrimPrefix(coreTag, "v")
	coreValue = strings.SplitN(coreValue, "+", 2)[0]
	pre := ""
	if idx := strings.Index(coreValue, "-"); idx >= 0 {
		pre = strings.TrimPrefix(coreValue[idx:], "-")
		coreValue = coreValue[:idx]
	}
	parts := strings.Split(coreValue, ".")
	if len(parts) != 3 {
		return semverParts{}, false
	}
	major, err := strconv.Atoi(parts[0])
	if err != nil {
		return semverParts{}, false
	}
	minor, err := strconv.Atoi(parts[1])
	if err != nil {
		return semverParts{}, false
	}
	patch, err := strconv.Atoi(parts[2])
	if err != nil {
		return semverParts{}, false
	}
	return semverParts{Raw: rawTag, Prefix: prefix, Major: major, Minor: minor, Patch: patch, Pre: pre}, true
}

// semverCoreFromTag returns the semver-looking segment and optional prefix from a tag.
func semverCoreFromTag(tag string) (coreValue string, prefix string, ok bool) {
	tag = strings.TrimSpace(tag)
	if tag == "" {
		return "", "", false
	}
	if idx := strings.LastIndex(tag, "/"); idx >= 0 {
		prefix = strings.TrimSpace(tag[:idx])
		if !isValidTagPrefix(prefix) {
			return "", "", false
		}
		tag = strings.TrimSpace(tag[idx+1:])
	}
	if !strings.HasPrefix(tag, "v") {
		return "", "", false
	}
	return tag, prefix, true
}

// isValidTagPrefix reports whether a module prefix contains non-empty path segments.
func isValidTagPrefix(prefix string) bool {
	prefix = strings.TrimSpace(prefix)
	if prefix == "" || strings.HasPrefix(prefix, "/") || strings.HasSuffix(prefix, "/") {
		return false
	}
	for _, segment := range strings.Split(prefix, "/") {
		if strings.TrimSpace(segment) == "" {
			return false
		}
	}
	return true
}

// isStableSemverTag reports whether a tag is one exact stable semver tag.
func isStableSemverTag(tag string) bool {
	parsed, ok := parseSemverTag(tag)
	if !ok {
		return false
	}
	return strings.TrimSpace(parsed.Pre) == ""
}

// isLikelyGitHash reports whether the value looks like a git commit hash.
func isLikelyGitHash(value string) bool {
	value = strings.TrimSpace(value)
	if len(value) < 7 || len(value) > 40 {
		return false
	}
	for _, r := range value {
		switch {
		case r >= '0' && r <= '9':
		case r >= 'a' && r <= 'f':
		case r >= 'A' && r <= 'F':
		default:
			return false
		}
	}
	return true
}
