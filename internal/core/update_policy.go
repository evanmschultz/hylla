// Package core holds language-agnostic domain types shared across services.
package core

import (
	"fmt"
	"strings"
)

// ArtifactUpdateMode identifies how an ingested lineage should advance during update flows.
type ArtifactUpdateMode string

const (
	// ArtifactUpdateModeStableRelease advances a lineage to the latest stable release/tag for its artifact identity.
	ArtifactUpdateModeStableRelease ArtifactUpdateMode = "stable_release"
	// ArtifactUpdateModeFloatingBranch advances a lineage to the current head of its tracked branch.
	ArtifactUpdateModeFloatingBranch ArtifactUpdateMode = "floating_branch"
	// ArtifactUpdateModePinned prevents automatic advancement unless the user explicitly retargets the lineage.
	ArtifactUpdateModePinned ArtifactUpdateMode = "pinned"
)

// ArtifactUpdateSelectorKind records what kind of explicit selector originally created the lineage.
type ArtifactUpdateSelectorKind string

const (
	// ArtifactUpdateSelectorKindRelease records a GitHub release selector for a root artifact.
	ArtifactUpdateSelectorKindRelease ArtifactUpdateSelectorKind = "release"
	// ArtifactUpdateSelectorKindVersionTag records one stable semver tag selector.
	ArtifactUpdateSelectorKindVersionTag ArtifactUpdateSelectorKind = "version_tag"
	// ArtifactUpdateSelectorKindPrereleaseTag records one prerelease semver tag selector.
	ArtifactUpdateSelectorKindPrereleaseTag ArtifactUpdateSelectorKind = "prerelease_tag"
	// ArtifactUpdateSelectorKindBranchHead records a tracked branch-head selector.
	ArtifactUpdateSelectorKindBranchHead ArtifactUpdateSelectorKind = "branch_head"
	// ArtifactUpdateSelectorKindCommit records one exact commit selector.
	ArtifactUpdateSelectorKindCommit ArtifactUpdateSelectorKind = "commit"
)

// ArtifactUpdatePolicy captures the persisted lineage-tracking rule for future update operations.
type ArtifactUpdatePolicy struct {
	Mode            ArtifactUpdateMode         `json:"mode"`                       // Mode selects stable_release|floating_branch|pinned behavior.
	SelectorKind    ArtifactUpdateSelectorKind `json:"selector_kind"`              // SelectorKind records the original explicit selector class.
	SelectorValue   string                     `json:"selector_value,omitempty"`   // SelectorValue records the original explicit selector when known.
	TrackedBranch   string                     `json:"tracked_branch,omitempty"`   // TrackedBranch records the branch lineage to follow when mode floats.
	AllowPrerelease bool                       `json:"allow_prerelease,omitempty"` // AllowPrerelease permits prerelease advancement when explicitly configured.
}

// Clone returns a detached copy of the policy for safe metadata reuse.
func (p *ArtifactUpdatePolicy) Clone() *ArtifactUpdatePolicy {
	if p == nil {
		return nil
	}
	cloned := *p
	cloned.SelectorValue = strings.TrimSpace(cloned.SelectorValue)
	cloned.TrackedBranch = strings.TrimSpace(cloned.TrackedBranch)
	return &cloned
}

// Validate reports whether the policy contains a supported mode and selector shape.
func (p ArtifactUpdatePolicy) Validate() error {
	switch p.Mode {
	case ArtifactUpdateModeStableRelease, ArtifactUpdateModeFloatingBranch, ArtifactUpdateModePinned:
	default:
		return fmt.Errorf("update policy mode %q is invalid", p.Mode)
	}
	switch p.SelectorKind {
	case ArtifactUpdateSelectorKindRelease,
		ArtifactUpdateSelectorKindVersionTag,
		ArtifactUpdateSelectorKindPrereleaseTag,
		ArtifactUpdateSelectorKindBranchHead,
		ArtifactUpdateSelectorKindCommit:
	default:
		return fmt.Errorf("update policy selector_kind %q is invalid", p.SelectorKind)
	}
	if p.Mode == ArtifactUpdateModeFloatingBranch && strings.TrimSpace(p.TrackedBranch) == "" {
		return fmt.Errorf("update policy tracked_branch is required for floating_branch mode")
	}
	return nil
}
