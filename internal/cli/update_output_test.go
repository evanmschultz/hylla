// Package cli provides tests for update-output helpers.
package cli

import (
	"errors"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	updatepkg "github.com/evanmschultz/hylla/internal/update"
)

// TestMatchesUpdateModeFilter verifies blank filters match all modes and explicit filters compare case-insensitively.
func TestMatchesUpdateModeFilter(t *testing.T) {
	t.Parallel()

	plan := artifactUpdatePlan{
		Policy: &core.ArtifactUpdatePolicy{Mode: core.ArtifactUpdateModeFloatingBranch},
	}

	if !matchesUpdateModeFilter(plan, "") {
		t.Fatalf("expected empty filter to match all plans")
	}
	if !matchesUpdateModeFilter(plan, "FLOATING_BRANCH") {
		t.Fatalf("expected case-insensitive mode match")
	}
	if matchesUpdateModeFilter(plan, "stable_release") {
		t.Fatalf("expected mismatched mode filter to fail")
	}
}

// TestBaseUpdatePolicyForSet_ClonesExistingPolicy verifies explicit stored policies are cloned before mutation.
func TestBaseUpdatePolicyForSet_ClonesExistingPolicy(t *testing.T) {
	t.Parallel()

	original := &core.ArtifactUpdatePolicy{
		Mode:            core.ArtifactUpdateModeStableRelease,
		SelectorKind:    core.ArtifactUpdateSelectorKindVersionTag,
		SelectorValue:   "v1.2.3",
		TrackedBranch:   "main",
		AllowPrerelease: true,
	}

	cloned := baseUpdatePolicyForSet(core.ArtifactMetadata{}, updatePolicyResolution{Policy: original})
	if cloned == original {
		t.Fatalf("expected baseUpdatePolicyForSet to clone the stored policy")
	}
	cloned.SelectorValue = "v9.9.9"
	if original.SelectorValue != "v1.2.3" {
		t.Fatalf("original selector value mutated: %q", original.SelectorValue)
	}
}

// TestBaseUpdatePolicyForSet_DefaultsFloatingBranch verifies missing policies inherit a floating-branch baseline from metadata.
func TestBaseUpdatePolicyForSet_DefaultsFloatingBranch(t *testing.T) {
	t.Parallel()

	metadata := core.ArtifactMetadata{ArtifactRef: core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "release"}}
	policy := baseUpdatePolicyForSet(metadata, updatePolicyResolution{})
	if policy.Mode != core.ArtifactUpdateModeFloatingBranch {
		t.Fatalf("mode = %q, want %q", policy.Mode, core.ArtifactUpdateModeFloatingBranch)
	}
	if policy.SelectorKind != core.ArtifactUpdateSelectorKindBranchHead {
		t.Fatalf("selector kind = %q, want %q", policy.SelectorKind, core.ArtifactUpdateSelectorKindBranchHead)
	}
	if policy.SelectorValue != "release" {
		t.Fatalf("selector value = %q, want release", policy.SelectorValue)
	}
	if policy.TrackedBranch != "release" {
		t.Fatalf("tracked branch = %q, want release", policy.TrackedBranch)
	}
	if policy.AllowPrerelease {
		t.Fatalf("expected default floating-branch policy to disallow prereleases")
	}
}

// TestUpdatePlansNeedManualIntervention verifies blocked, confirmation, and explicit errors all force follow-up.
func TestUpdatePlansNeedManualIntervention(t *testing.T) {
	t.Parallel()

	blocked := artifactUpdatePlan{ActionClass: updateActionBlocked}
	confirm := artifactUpdatePlan{ActionClass: updateActionConfirmRequired}
	errPlan := artifactUpdatePlan{ActionClass: updateActionNoOp, Err: errors.New("boom")}
	noop := artifactUpdatePlan{ActionClass: updateActionNoOp}

	if !updatePlansNeedManualIntervention([]artifactUpdatePlan{blocked}) {
		t.Fatalf("expected blocked plans to require intervention")
	}
	if !updatePlansNeedManualIntervention([]artifactUpdatePlan{confirm}) {
		t.Fatalf("expected confirmation-required plans to require intervention")
	}
	if !updatePlansNeedManualIntervention([]artifactUpdatePlan{errPlan}) {
		t.Fatalf("expected explicit errors to require intervention")
	}
	if updatePlansNeedManualIntervention([]artifactUpdatePlan{noop}) {
		t.Fatalf("expected clean no-op plans not to require intervention")
	}
}

// TestPrintArtifactUpdatePlans_RendersLineages verifies dry-run rendering keeps action, ref, commit, reason, and error details visible.
func TestPrintArtifactUpdatePlans_RendersLineages(t *testing.T) {
	output, err := captureStdout(func() error {
		printArtifactUpdatePlans([]artifactUpdatePlan{
			{
				Metadata:     core.ArtifactMetadata{ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}},
				Policy:       &core.ArtifactUpdatePolicy{Mode: core.ArtifactUpdateModeFloatingBranch},
				ActionClass:  updatepkg.ActionStructuralEmbeddingsUpdate,
				RequestedRef: "main",
				TargetCommit: "1234567890abcdef1234567890abcdef12345678",
				Reason:       "tracked branch head already ingested",
				Err:          errors.New("blocked for test"),
			},
		}, true)
		return nil
	})
	if err != nil {
		t.Fatalf("captureStdout: %v", err)
	}

	for _, want := range []string{
		"Update dry-run (1 lineages)",
		"github.com/example/repo@main",
		"mode=floating_branch",
		"action=structural_embeddings_update",
		"ref=main",
		"commit=1234567890ab",
		"tracked branch head already ingested",
		"error: blocked for test",
	} {
		if !strings.Contains(output, want) {
			t.Fatalf("output missing %q:\n%s", want, output)
		}
	}
}

// TestPrintArtifactUpdatePlans_EmptyDryRun verifies the empty dry-run path keeps its user-facing message stable.
func TestPrintArtifactUpdatePlans_EmptyDryRun(t *testing.T) {
	output, err := captureStdout(func() error {
		printArtifactUpdatePlans(nil, true)
		return nil
	})
	if err != nil {
		t.Fatalf("captureStdout: %v", err)
	}
	if !strings.Contains(output, "No matching lineages for update dry-run.") {
		t.Fatalf("unexpected output:\n%s", output)
	}
}

// TestPrintRepoBranchUpdatePlans_RendersGroups verifies grouped repo/branch dry-runs include lineage details and reasons.
func TestPrintRepoBranchUpdatePlans_RendersGroups(t *testing.T) {
	group := updatepkg.RepoBranchPlan{
		Display:      "github.com/example/repo@main",
		Mode:         "floating_branch",
		ActionClass:  updatepkg.ActionStructuralEmbeddingsUpdate,
		RequestedRef: "main",
		TargetCommit: "abcdef1234567890abcdef1234567890abcdef12",
		Reason:       "shared target branch head",
		Lineages: []updatepkg.LineagePlan{
			{
				Metadata:     core.ArtifactMetadata{ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo/pkg", Branch: "main"}},
				Policy:       &core.ArtifactUpdatePolicy{Mode: core.ArtifactUpdateModeFloatingBranch},
				ActionClass:  updatepkg.ActionStructuralEmbeddingsUpdate,
				RequestedRef: "main",
				TargetCommit: "abcdef1234567890abcdef1234567890abcdef12",
				Reason:       "lineage update",
				Err:          errors.New("lineage warning"),
			},
		},
	}

	output, err := captureStdout(func() error {
		printRepoBranchUpdatePlans([]updatepkg.RepoBranchPlan{group}, true)
		return nil
	})
	if err != nil {
		t.Fatalf("captureStdout: %v", err)
	}

	for _, want := range []string{
		"Update dry-run (1 repo/branch groups)",
		"github.com/example/repo@main",
		"mode=floating_branch",
		"action=structural_embeddings_update",
		"commit=abcdef123456",
		"shared target branch head",
		"github.com/example/repo/pkg@main",
		"lineage update",
		"error: lineage warning",
	} {
		if !strings.Contains(output, want) {
			t.Fatalf("output missing %q:\n%s", want, output)
		}
	}
}

// TestWriteJSONOutput_WritesIndentedJSON verifies JSON output uses the human-readable CLI indentation format.
func TestWriteJSONOutput_WritesIndentedJSON(t *testing.T) {
	output, err := captureStdout(func() error {
		return writeJSONOutput(map[string]any{
			"artifact_ref": "github.com/example/repo@main",
			"action":       "no-op",
		})
	})
	if err != nil {
		t.Fatalf("captureStdout/writeJSONOutput: %v", err)
	}

	for _, want := range []string{
		"{",
		"  \"action\": \"no-op\"",
		"  \"artifact_ref\": \"github.com/example/repo@main\"",
		"}",
	} {
		if !strings.Contains(output, want) {
			t.Fatalf("output missing %q:\n%s", want, output)
		}
	}
}
