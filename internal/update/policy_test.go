// Package update provides tests for backend update policy helpers.
package update

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestBuildUpdatePolicyForModeSelection_StableReleaseUsesReleaseSelector verifies stable mode keeps root release tracking when metadata matches a published release.
func TestBuildUpdatePolicyForModeSelection_StableReleaseUsesReleaseSelector(t *testing.T) {
	t.Parallel()
	policy, err := BuildUpdatePolicyForModeSelection(core.ArtifactMetadata{
		ArtifactRef:   core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
		GitDescribe:   "v1.2.3",
		LatestRelease: "v1.2.3",
		LatestTag:     "v1.2.3",
		SourceURL:     "https://github.com/acme/project.git",
		TargetCommit:  "abc1234",
		ModuleVersion: "v1.2.3",
	}, core.ArtifactUpdateModeStableRelease)
	if err != nil {
		t.Fatalf("BuildUpdatePolicyForModeSelection: %v", err)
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
	policy, err := BuildUpdatePolicyForModeSelection(core.ArtifactMetadata{
		ArtifactRef:          core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
		TargetCommit:         "abc1234",
		LastStructuralCommit: "def5678",
	}, core.ArtifactUpdateModePinned)
	if err != nil {
		t.Fatalf("BuildUpdatePolicyForModeSelection: %v", err)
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

// TestUpdateDuplicateCommitIsNoOp_StableReleaseReleaseRequiresLatestRelease verifies release selectors still refresh metadata until latest_release is recorded.
func TestUpdateDuplicateCommitIsNoOp_StableReleaseReleaseRequiresLatestRelease(t *testing.T) {
	t.Parallel()
	metadata := core.ArtifactMetadata{
		GitDescribe: "v1.2.3",
		LatestTag:   "v1.2.3",
	}
	policy := core.ArtifactUpdatePolicy{
		Mode:         core.ArtifactUpdateModeStableRelease,
		SelectorKind: core.ArtifactUpdateSelectorKindRelease,
	}
	if UpdateDuplicateCommitIsNoOp(metadata, policy, "v1.2.3", "abc1234") {
		t.Fatalf("expected release selector to require metadata refresh until latest_release is present")
	}

	metadata.LatestRelease = "v1.2.3"
	if !UpdateDuplicateCommitIsNoOp(metadata, policy, "v1.2.3", "abc1234") {
		t.Fatalf("expected release selector to become no-op once latest_release matches")
	}
}
