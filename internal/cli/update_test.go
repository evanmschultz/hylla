// Package cli provides tests for update command helpers.
package cli

import (
	"context"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestParseUpdateArgs_AllDryRun verifies the update command accepts all+dry-run planning flags.
func TestParseUpdateArgs_AllDryRun(t *testing.T) {
	t.Parallel()
	options, err := parseUpdateArgs([]string{"--all", "--dry-run", "--mode", "stable_release", "--only-outdated"})
	if err != nil {
		t.Fatalf("parseUpdateArgs: %v", err)
	}
	if !options.All || !options.DryRun || !options.OnlyOutdated {
		t.Fatalf("unexpected parsed options: %+v", options)
	}
	if options.Mode != "stable_release" {
		t.Fatalf("mode = %q, want stable_release", options.Mode)
	}
}

// TestParseUpdateArgs_RequiresSelector verifies the update command requires either --all or --artifact-ref.
func TestParseUpdateArgs_RequiresSelector(t *testing.T) {
	t.Parallel()
	if _, err := parseUpdateArgs(nil); err == nil {
		t.Fatalf("expected selector validation error")
	}
}

// TestParseUpdatePolicySetArgs_RequiresMutation verifies update-policy set rejects empty mutation requests.
func TestParseUpdatePolicySetArgs_RequiresMutation(t *testing.T) {
	t.Parallel()
	if _, err := parseUpdatePolicySetArgs([]string{"--artifact-ref", "github.com/acme/project@main"}); err == nil {
		t.Fatalf("expected mutation validation error")
	}
}

// TestApplyUpdatePolicySetOptions_DefaultTrackedBranch verifies floating-branch policy edits default the tracked branch from metadata.
func TestApplyUpdatePolicySetOptions_DefaultTrackedBranch(t *testing.T) {
	t.Parallel()
	policy := &core.ArtifactUpdatePolicy{
		Mode:         core.ArtifactUpdateModeFloatingBranch,
		SelectorKind: core.ArtifactUpdateSelectorKindBranchHead,
	}
	err := applyUpdatePolicySetOptions(policy, core.ArtifactMetadata{
		ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
	}, updatePolicySetOptions{})
	if err != nil {
		t.Fatalf("applyUpdatePolicySetOptions: %v", err)
	}
	if policy.TrackedBranch != "main" {
		t.Fatalf("tracked_branch = %q, want main", policy.TrackedBranch)
	}
	if policy.SelectorValue != "main" {
		t.Fatalf("selector_value = %q, want main", policy.SelectorValue)
	}
}

// TestApplyUpdatePolicySetOptions_AllowPrerelease verifies explicit prerelease tracking overrides are parsed.
func TestApplyUpdatePolicySetOptions_AllowPrerelease(t *testing.T) {
	t.Parallel()
	policy := &core.ArtifactUpdatePolicy{
		Mode:          core.ArtifactUpdateModeFloatingBranch,
		SelectorKind:  core.ArtifactUpdateSelectorKindPrereleaseTag,
		TrackedBranch: "main",
	}
	err := applyUpdatePolicySetOptions(policy, core.ArtifactMetadata{
		ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
	}, updatePolicySetOptions{
		AllowPrerelease: "true",
		SelectorValue:   "v2.0.0-rc.1",
	})
	if err != nil {
		t.Fatalf("applyUpdatePolicySetOptions: %v", err)
	}
	if !policy.AllowPrerelease {
		t.Fatalf("expected allow_prerelease true")
	}
}

// TestBuildUpdatePolicyForModeSelection_StableReleaseUsesReleaseSelector verifies stable mode keeps root release tracking when metadata matches a published release.
func TestBuildUpdatePolicyForModeSelection_StableReleaseUsesReleaseSelector(t *testing.T) {
	t.Parallel()
	policy, err := buildUpdatePolicyForModeSelection(core.ArtifactMetadata{
		ArtifactRef:   core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
		GitDescribe:   "v1.2.3",
		LatestRelease: "v1.2.3",
		LatestTag:     "v1.2.3",
		SourceURL:     "https://github.com/acme/project.git",
		TargetCommit:  "abc1234",
		ModuleVersion: "v1.2.3",
	}, core.ArtifactUpdateModeStableRelease)
	if err != nil {
		t.Fatalf("buildUpdatePolicyForModeSelection: %v", err)
	}
	if policy.Mode != core.ArtifactUpdateModeStableRelease {
		t.Fatalf("mode = %q, want stable_release", policy.Mode)
	}
	if policy.SelectorKind != core.ArtifactUpdateSelectorKindRelease {
		t.Fatalf("selector_kind = %q, want release", policy.SelectorKind)
	}
	if policy.SelectorValue != "v1.2.3" {
		t.Fatalf("selector_value = %q, want v1.2.3", policy.SelectorValue)
	}
}

// TestBuildUpdatePolicyForModeSelection_PinnedUsesCommitSelector verifies pinned mode prefers explicit commit metadata when it is available.
func TestBuildUpdatePolicyForModeSelection_PinnedUsesCommitSelector(t *testing.T) {
	t.Parallel()
	policy, err := buildUpdatePolicyForModeSelection(core.ArtifactMetadata{
		ArtifactRef:          core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
		TargetCommit:         "abc1234",
		LastStructuralCommit: "def5678",
	}, core.ArtifactUpdateModePinned)
	if err != nil {
		t.Fatalf("buildUpdatePolicyForModeSelection: %v", err)
	}
	if policy.Mode != core.ArtifactUpdateModePinned {
		t.Fatalf("mode = %q, want pinned", policy.Mode)
	}
	if policy.SelectorKind != core.ArtifactUpdateSelectorKindCommit {
		t.Fatalf("selector_kind = %q, want commit", policy.SelectorKind)
	}
	if policy.SelectorValue != "abc1234" {
		t.Fatalf("selector_value = %q, want abc1234", policy.SelectorValue)
	}
}

// TestApplyUpdatePolicySetOptions_ModeOnlyResetsSelectorShape verifies mode-only updates rebuild a policy shape that matches the selected mode.
func TestApplyUpdatePolicySetOptions_ModeOnlyResetsSelectorShape(t *testing.T) {
	t.Parallel()
	policy := &core.ArtifactUpdatePolicy{
		Mode:          core.ArtifactUpdateModeFloatingBranch,
		SelectorKind:  core.ArtifactUpdateSelectorKindBranchHead,
		SelectorValue: "release-1.0",
		TrackedBranch: "release-1.0",
	}
	err := applyUpdatePolicySetOptions(policy, core.ArtifactMetadata{
		ArtifactRef:   core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
		GitDescribe:   "v1.2.3",
		LatestRelease: "v1.2.3",
		LatestTag:     "v1.2.3",
	}, updatePolicySetOptions{
		Mode: string(core.ArtifactUpdateModeStableRelease),
	})
	if err != nil {
		t.Fatalf("applyUpdatePolicySetOptions: %v", err)
	}
	if policy.Mode != core.ArtifactUpdateModeStableRelease {
		t.Fatalf("mode = %q, want stable_release", policy.Mode)
	}
	if policy.SelectorKind == core.ArtifactUpdateSelectorKindBranchHead {
		t.Fatalf("selector_kind = %q, want stable selector", policy.SelectorKind)
	}
	if policy.TrackedBranch != "" {
		t.Fatalf("tracked_branch = %q, want empty for stable release", policy.TrackedBranch)
	}
}

// TestResolveUpdateArtifactRef_PreservesLegacyBranchlessLineage verifies empty-branch metadata rows remain targetable.
func TestResolveUpdateArtifactRef_PreservesLegacyBranchlessLineage(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			"github.com/acme/project": {
				ok: true,
				metadata: core.ArtifactMetadata{
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project"},
				},
			},
		},
	}
	ref, err := resolveUpdateArtifactRef(context.Background(), storage, "github.com/acme/project", "", nil)
	if err != nil {
		t.Fatalf("resolveUpdateArtifactRef: %v", err)
	}
	if ref.ArtifactID != "github.com/acme/project" || ref.Branch != "" {
		t.Fatalf("resolved ref = %+v, want branchless legacy row", ref)
	}
}
