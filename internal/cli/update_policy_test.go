// Package cli provides tests for update policy inference helpers.
package cli

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestInferUpdatePolicyForIngest_StableRelease verifies stable release ingests default to stable_release mode.
func TestInferUpdatePolicyForIngest_StableRelease(t *testing.T) {
	t.Parallel()
	policy := inferUpdatePolicyForIngest(
		core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
		"v1.2.3",
		"main",
		"abc123",
		false,
		"v1.2.3",
	)
	if policy == nil {
		t.Fatalf("expected policy")
	}
	if policy.Mode != core.ArtifactUpdateModeStableRelease {
		t.Fatalf("mode = %q, want %q", policy.Mode, core.ArtifactUpdateModeStableRelease)
	}
	if policy.SelectorKind != core.ArtifactUpdateSelectorKindRelease {
		t.Fatalf("selector_kind = %q, want %q", policy.SelectorKind, core.ArtifactUpdateSelectorKindRelease)
	}
}

// TestInferUpdatePolicyForIngest_NestedStableTag verifies nested module tag ingests use stable_release without root-release semantics.
func TestInferUpdatePolicyForIngest_NestedStableTag(t *testing.T) {
	t.Parallel()
	policy := inferUpdatePolicyForIngest(
		core.ArtifactRef{ArtifactID: "github.com/acme/project/codec", Branch: "main"},
		"codec/v1.2.3",
		"main",
		"abc123",
		false,
		"v9.9.9",
	)
	if policy == nil {
		t.Fatalf("expected policy")
	}
	if policy.Mode != core.ArtifactUpdateModeStableRelease {
		t.Fatalf("mode = %q, want %q", policy.Mode, core.ArtifactUpdateModeStableRelease)
	}
	if policy.SelectorKind != core.ArtifactUpdateSelectorKindVersionTag {
		t.Fatalf("selector_kind = %q, want %q", policy.SelectorKind, core.ArtifactUpdateSelectorKindVersionTag)
	}
}

// TestInferUpdatePolicyForIngest_Prerelease verifies prerelease ingests default to floating_branch mode.
func TestInferUpdatePolicyForIngest_Prerelease(t *testing.T) {
	t.Parallel()
	policy := inferUpdatePolicyForIngest(
		core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
		"v2.0.0-rc.1",
		"main",
		"abc123",
		false,
		"",
	)
	if policy == nil {
		t.Fatalf("expected policy")
	}
	if policy.Mode != core.ArtifactUpdateModeFloatingBranch {
		t.Fatalf("mode = %q, want %q", policy.Mode, core.ArtifactUpdateModeFloatingBranch)
	}
	if policy.SelectorKind != core.ArtifactUpdateSelectorKindPrereleaseTag {
		t.Fatalf("selector_kind = %q, want %q", policy.SelectorKind, core.ArtifactUpdateSelectorKindPrereleaseTag)
	}
	if !policy.AllowPrerelease {
		t.Fatalf("expected allow_prerelease true")
	}
}

// TestInferUpdatePolicyForIngest_ExplicitCommit verifies explicit commit ingests default to floating_branch commit tracking.
func TestInferUpdatePolicyForIngest_ExplicitCommit(t *testing.T) {
	t.Parallel()
	policy := inferUpdatePolicyForIngest(
		core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
		"",
		"main",
		"abc123",
		true,
		"",
	)
	if policy == nil {
		t.Fatalf("expected policy")
	}
	if policy.Mode != core.ArtifactUpdateModeFloatingBranch {
		t.Fatalf("mode = %q, want %q", policy.Mode, core.ArtifactUpdateModeFloatingBranch)
	}
	if policy.SelectorKind != core.ArtifactUpdateSelectorKindCommit {
		t.Fatalf("selector_kind = %q, want %q", policy.SelectorKind, core.ArtifactUpdateSelectorKindCommit)
	}
}

// TestResolveStoredOrInferredUpdatePolicy_RootStableRelease verifies exact stable root tags infer stable_release mode.
func TestResolveStoredOrInferredUpdatePolicy_RootStableRelease(t *testing.T) {
	t.Parallel()
	resolution := resolveStoredOrInferredUpdatePolicy(core.ArtifactMetadata{
		SourceURL:     "https://github.com/acme/project.git",
		ArtifactRef:   core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
		LatestRelease: "v1.2.3",
		GitDescribe:   "v1.2.3",
		ModuleVersion: "v1.2.3",
	})
	if resolution.ConfirmRequired {
		t.Fatalf("expected inferred policy, got confirm-required %q", resolution.ConfirmationReason)
	}
	if resolution.Policy == nil || resolution.Policy.Mode != core.ArtifactUpdateModeStableRelease {
		t.Fatalf("expected stable_release policy, got %+v", resolution.Policy)
	}
	if resolution.Policy.SelectorKind != core.ArtifactUpdateSelectorKindRelease {
		t.Fatalf("selector_kind = %q, want release", resolution.Policy.SelectorKind)
	}
}

// TestResolveStoredOrInferredUpdatePolicy_NestedStableTag verifies exact stable nested tags infer version-tag stable_release mode.
func TestResolveStoredOrInferredUpdatePolicy_NestedStableTag(t *testing.T) {
	t.Parallel()
	resolution := resolveStoredOrInferredUpdatePolicy(core.ArtifactMetadata{
		SourceURL:     "https://github.com/acme/project.git",
		ArtifactRef:   core.ArtifactRef{ArtifactID: "github.com/acme/project/codec", Branch: "main"},
		LatestRelease: "v9.9.9",
		GitDescribe:   "codec/v1.2.3",
		ModuleVersion: "v1.2.3",
	})
	if resolution.ConfirmRequired {
		t.Fatalf("expected inferred policy, got confirm-required %q", resolution.ConfirmationReason)
	}
	if resolution.Policy == nil || resolution.Policy.Mode != core.ArtifactUpdateModeStableRelease {
		t.Fatalf("expected stable_release policy, got %+v", resolution.Policy)
	}
	if resolution.Policy.SelectorKind != core.ArtifactUpdateSelectorKindVersionTag {
		t.Fatalf("selector_kind = %q, want version_tag", resolution.Policy.SelectorKind)
	}
}

// TestResolveStoredOrInferredUpdatePolicy_PseudoVersionRequiresConfirmation verifies pseudo-version legacy rows require explicit adoption.
func TestResolveStoredOrInferredUpdatePolicy_PseudoVersionRequiresConfirmation(t *testing.T) {
	t.Parallel()
	resolution := resolveStoredOrInferredUpdatePolicy(core.ArtifactMetadata{
		SourceURL:     "https://github.com/acme/project.git",
		ArtifactRef:   core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
		ModuleVersion: "v1.2.4-0.20260321112233-abcdef123456",
	})
	if !resolution.ConfirmRequired {
		t.Fatalf("expected confirm-required resolution, got %+v", resolution.Policy)
	}
}

// TestResolveStoredOrInferredUpdatePolicy_ExactCommitRequiresConfirmation verifies ambiguous legacy exact-commit rows do not infer silently.
func TestResolveStoredOrInferredUpdatePolicy_ExactCommitRequiresConfirmation(t *testing.T) {
	t.Parallel()
	resolution := resolveStoredOrInferredUpdatePolicy(core.ArtifactMetadata{
		SourceURL:           "https://github.com/acme/project.git",
		ArtifactRef:         core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
		CurrentSnapshot:     3,
		LastProcessedCommit: "abc123",
		TargetCommit:        "abc123",
		GitDescribe:         "v1.2.3-1-gabc123456789",
	})
	if !resolution.ConfirmRequired {
		t.Fatalf("expected confirm-required resolution, got %+v", resolution.Policy)
	}
}

// TestResolveStoredOrInferredUpdatePolicy_MultiCommitHistoryRequiresConfirmation verifies repeated legacy commits still require explicit adoption.
func TestResolveStoredOrInferredUpdatePolicy_MultiCommitHistoryRequiresConfirmation(t *testing.T) {
	t.Parallel()
	resolution := resolveStoredOrInferredUpdatePolicy(core.ArtifactMetadata{
		SourceURL:   "https://github.com/acme/project.git",
		ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
		SnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 1, Commit: "abc123"},
			{VersionInt: 2, Commit: "def456"},
		},
		ModuleVersion: "v1.2.4-0.20260321112233-abcdef123456",
	})
	if !resolution.ConfirmRequired {
		t.Fatalf("expected confirm-required resolution, got %+v", resolution.Policy)
	}
}

// TestResolveStoredOrInferredUpdatePolicy_MissingSourceURLRequiresConfirmation verifies source-less rows require explicit policy adoption.
func TestResolveStoredOrInferredUpdatePolicy_MissingSourceURLRequiresConfirmation(t *testing.T) {
	t.Parallel()
	resolution := resolveStoredOrInferredUpdatePolicy(core.ArtifactMetadata{
		ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
		GitDescribe: "v1.2.3",
	})
	if !resolution.ConfirmRequired {
		t.Fatalf("expected confirm-required resolution")
	}
	if resolution.ConfirmationReason != "source_url is missing" {
		t.Fatalf("confirmation_reason = %q, want source_url is missing", resolution.ConfirmationReason)
	}
}

// TestResolveStoredOrInferredUpdatePolicy_MissingBranchRequiresConfirmation verifies branch-less rows require explicit policy adoption.
func TestResolveStoredOrInferredUpdatePolicy_MissingBranchRequiresConfirmation(t *testing.T) {
	t.Parallel()
	resolution := resolveStoredOrInferredUpdatePolicy(core.ArtifactMetadata{
		SourceURL:   "https://github.com/acme/project.git",
		ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project"},
		GitDescribe: "v1.2.3",
	})
	if !resolution.ConfirmRequired {
		t.Fatalf("expected confirm-required resolution")
	}
	if resolution.ConfirmationReason != "tracked branch is missing" {
		t.Fatalf("confirmation_reason = %q, want tracked branch is missing", resolution.ConfirmationReason)
	}
}

// TestResolveStoredOrInferredUpdatePolicy_CopiedBranchRequiresConfirmation verifies copied branches without activation state do not infer silently.
func TestResolveStoredOrInferredUpdatePolicy_CopiedBranchRequiresConfirmation(t *testing.T) {
	t.Parallel()
	resolution := resolveStoredOrInferredUpdatePolicy(core.ArtifactMetadata{
		SourceURL:      "https://github.com/acme/project.git",
		ArtifactRef:    core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "feature"},
		IngestSnapshot: 4,
		IngestSnapshotLedger: []core.SnapshotEntry{
			{VersionInt: 4, Commit: "abc123"},
		},
		GitDescribe: "v1.2.3",
	})
	if !resolution.ConfirmRequired {
		t.Fatalf("expected confirm-required resolution")
	}
}
