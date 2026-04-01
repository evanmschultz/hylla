// Package cli provides tests for update command helpers.
package cli

import (
	"context"
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	updatepkg "github.com/evanmschultz/hylla/internal/update"
)

// updateHookTestMu serializes tests that swap package-level update execution hooks.
var updateHookTestMu sync.Mutex

// lockUpdateHooksForTest prevents concurrent tests from mutating shared update hook globals.
func lockUpdateHooksForTest(t *testing.T) {
	t.Helper()
	updateHookTestMu.Lock()
	t.Cleanup(updateHookTestMu.Unlock)
}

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
	policy, err := updatepkg.BuildUpdatePolicyForModeSelection(core.ArtifactMetadata{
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
	policy, err := updatepkg.BuildUpdatePolicyForModeSelection(core.ArtifactMetadata{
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

// TestResolveUpdateTargetCommit_AnnotatedTagPeelsCommit verifies annotated tags resolve to their commit target.
func TestResolveUpdateTargetCommit_AnnotatedTagPeelsCommit(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repoRoot := t.TempDir()
	ctx := context.Background()

	if _, err := runGit(ctx, repoRoot, "init", "-b", "main"); err != nil {
		if _, fallbackErr := runGit(ctx, repoRoot, "init"); fallbackErr != nil {
			t.Fatalf("git init: %v", err)
		}
		if _, fallbackErr := runGit(ctx, repoRoot, "branch", "-m", "main"); fallbackErr != nil {
			t.Fatalf("git branch -m main fallback: %v", fallbackErr)
		}
	}
	if _, err := runGit(ctx, repoRoot, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "add", "main.go"); err != nil {
		t.Fatalf("git add: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "commit", "-m", "init"); err != nil {
		t.Fatalf("git commit: %v", err)
	}
	commit, err := runGit(ctx, repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse HEAD: %v", err)
	}
	commit = strings.TrimSpace(commit)
	if _, err := runGit(ctx, repoRoot, "tag", "-a", "codec/v0.1.0", "-m", "codec/v0.1.0", commit); err != nil {
		t.Fatalf("git tag annotated: %v", err)
	}

	targetCommit, err := resolveUpdateTargetCommit(ctx, repoRoot, "codec/v0.1.0")
	if err != nil {
		t.Fatalf("resolveUpdateTargetCommit: %v", err)
	}
	if strings.TrimSpace(targetCommit) != commit {
		t.Fatalf("targetCommit = %q, want %q", targetCommit, commit)
	}
}

// TestExecuteArtifactUpdatePlan_PreservesEmbeddingsOnlyMode verifies update execution keeps embeddings-only mode when routing through inspect.
func TestExecuteArtifactUpdatePlan_PreservesEmbeddingsOnlyMode(t *testing.T) {
	lockUpdateHooksForTest(t)
	original := runInspectWithOptionsForUpdate
	defer func() {
		runInspectWithOptionsForUpdate = original
	}()
	var captured inspectOptions
	runInspectWithOptionsForUpdate = func(_ *Runner, _ context.Context, options inspectOptions) error {
		captured = options
		return nil
	}

	runner := &Runner{}
	err := runner.executeArtifactUpdatePlan(context.Background(), updateOptions{GraphRef: "graph-a", DgraphAddr: "localhost:9191"}, artifactUpdatePlan{
		Metadata: core.ArtifactMetadata{
			ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
			SourceURL:   "https://github.com/acme/project.git",
		},
		ActionClass:    updatepkg.ActionStructuralEmbeddingsUpdate,
		RequestedRef:   "v1.2.3",
		EnrichmentMode: core.EnrichmentModeEmbeddingsOnly,
	})
	if err != nil {
		t.Fatalf("executeArtifactUpdatePlan: %v", err)
	}
	if captured.EnrichmentMode != core.EnrichmentModeEmbeddingsOnly {
		t.Fatalf("EnrichmentMode = %q, want embeddings_only", captured.EnrichmentMode)
	}
	if captured.GraphRef != "graph-a" || captured.DgraphAddr != "localhost:9191" {
		t.Fatalf("unexpected graph routing options: %+v", captured)
	}
	if !strings.HasPrefix(captured.RunID, "inspect-update-") {
		t.Fatalf("RunID = %q, want inspect-update-*", captured.RunID)
	}
	if !strings.Contains(captured.RunID, "github-com-acme-project-main") {
		t.Fatalf("RunID = %q, want sanitized artifact ref suffix", captured.RunID)
	}
}

// TestExecuteArtifactUpdatePlan_PropagatesSummarySuppression verifies update execution can suppress per-lineage non-TUI inspect summaries.
func TestExecuteArtifactUpdatePlan_PropagatesSummarySuppression(t *testing.T) {
	lockUpdateHooksForTest(t)
	original := runInspectWithOptionsForUpdate
	defer func() {
		runInspectWithOptionsForUpdate = original
	}()
	var captured inspectOptions
	runInspectWithOptionsForUpdate = func(_ *Runner, _ context.Context, options inspectOptions) error {
		captured = options
		return nil
	}

	runner := &Runner{}
	err := runner.executeArtifactUpdatePlan(context.Background(), updateOptions{SuppressCompletionSummary: true}, artifactUpdatePlan{
		Metadata: core.ArtifactMetadata{
			ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
			SourceURL:   "https://github.com/acme/project.git",
		},
		ActionClass:    updatepkg.ActionStructuralEmbeddingsUpdate,
		RequestedRef:   "v1.2.3",
		EnrichmentMode: core.EnrichmentModeEmbeddingsOnly,
	})
	if err != nil {
		t.Fatalf("executeArtifactUpdatePlan: %v", err)
	}
	if !captured.SuppressCompletionSummary {
		t.Fatalf("SuppressCompletionSummary = false, want true")
	}
}

// TestExecuteArtifactUpdatePlan_FloatingBranchUsesBranchSelector verifies branch-tracking updates execute via inspect branch selection instead of ref/tag selection.
func TestExecuteArtifactUpdatePlan_FloatingBranchUsesBranchSelector(t *testing.T) {
	lockUpdateHooksForTest(t)
	original := runInspectWithOptionsForUpdate
	defer func() {
		runInspectWithOptionsForUpdate = original
	}()
	var captured inspectOptions
	runInspectWithOptionsForUpdate = func(_ *Runner, _ context.Context, options inspectOptions) error {
		captured = options
		return nil
	}

	runner := &Runner{}
	err := runner.executeArtifactUpdatePlan(context.Background(), updateOptions{}, artifactUpdatePlan{
		Metadata: core.ArtifactMetadata{
			ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
			SourceURL:   "https://github.com/acme/project.git",
		},
		Policy: &core.ArtifactUpdatePolicy{
			Mode:          core.ArtifactUpdateModeFloatingBranch,
			TrackedBranch: "main",
		},
		ActionClass:  updatepkg.ActionStructuralEmbeddingsUpdate,
		RequestedRef: "develop",
	})
	if err != nil {
		t.Fatalf("executeArtifactUpdatePlan: %v", err)
	}
	if captured.Branch != "develop" {
		t.Fatalf("Branch = %q, want develop", captured.Branch)
	}
	if captured.Ref != "" {
		t.Fatalf("Ref = %q, want empty for floating-branch execution", captured.Ref)
	}
}

// TestExecuteArtifactUpdatePlan_StableReleaseUsesRequestedRef verifies tag-tracking updates continue to execute via inspect ref selection.
func TestExecuteArtifactUpdatePlan_StableReleaseUsesRequestedRef(t *testing.T) {
	lockUpdateHooksForTest(t)
	original := runInspectWithOptionsForUpdate
	defer func() {
		runInspectWithOptionsForUpdate = original
	}()
	var captured inspectOptions
	runInspectWithOptionsForUpdate = func(_ *Runner, _ context.Context, options inspectOptions) error {
		captured = options
		return nil
	}

	runner := &Runner{}
	err := runner.executeArtifactUpdatePlan(context.Background(), updateOptions{}, artifactUpdatePlan{
		Metadata: core.ArtifactMetadata{
			ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
			SourceURL:   "https://github.com/acme/project.git",
		},
		Policy: &core.ArtifactUpdatePolicy{
			Mode: core.ArtifactUpdateModeStableRelease,
		},
		ActionClass:  updatepkg.ActionStructuralEnrichmentUpdate,
		RequestedRef: "v1.2.3",
	})
	if err != nil {
		t.Fatalf("executeArtifactUpdatePlan: %v", err)
	}
	if captured.Ref != "v1.2.3" {
		t.Fatalf("Ref = %q, want v1.2.3", captured.Ref)
	}
	if captured.Branch != "main" {
		t.Fatalf("Branch = %q, want stored branch main", captured.Branch)
	}
}

// TestExecuteArtifactUpdatePlans_BoundedParallelism verifies bounded batch execution caps concurrent update work.
func TestExecuteArtifactUpdatePlans_BoundedParallelism(t *testing.T) {
	plans := make([]artifactUpdatePlan, defaultBatchChildConcurrency+2)
	release := make(chan struct{})
	started := make(chan struct{}, len(plans))
	var (
		mu         sync.Mutex
		maxRunning int
		running    int
	)
	done := make(chan struct {
		executed int
		err      error
	}, 1)
	go func() {
		executed, err := executeArtifactUpdatePlans(context.Background(), plans, func(context.Context, artifactUpdatePlan) error {
			mu.Lock()
			running++
			if running > maxRunning {
				maxRunning = running
			}
			mu.Unlock()
			started <- struct{}{}
			<-release
			mu.Lock()
			running--
			mu.Unlock()
			return nil
		})
		done <- struct {
			executed int
			err      error
		}{executed: executed, err: err}
	}()
	for range defaultBatchChildConcurrency {
		select {
		case <-started:
		case <-time.After(2 * time.Second):
			t.Fatalf("timed out waiting for first wave starts")
		}
	}
	mu.Lock()
	gotMaxRunning := maxRunning
	mu.Unlock()
	if gotMaxRunning != defaultBatchChildConcurrency {
		t.Fatalf("max running = %d, want %d", gotMaxRunning, defaultBatchChildConcurrency)
	}
	close(release)
	select {
	case result := <-done:
		if result.err != nil {
			t.Fatalf("executeArtifactUpdatePlans err = %v", result.err)
		}
		if result.executed != len(plans) {
			t.Fatalf("executed = %d, want %d", result.executed, len(plans))
		}
	case <-time.After(2 * time.Second):
		t.Fatalf("timed out waiting for batch completion")
	}
}

// TestExecuteArtifactUpdatePlans_AggregatesFailures verifies bounded batch execution reports aggregate failures after finishing launched work.
func TestExecuteArtifactUpdatePlans_AggregatesFailures(t *testing.T) {
	plans := []artifactUpdatePlan{
		{RequestedRef: "one"},
		{RequestedRef: "two"},
		{RequestedRef: "three"},
	}
	firstErr := errors.New("first failure")
	secondErr := errors.New("second failure")
	executed, err := executeArtifactUpdatePlans(context.Background(), plans, func(_ context.Context, plan artifactUpdatePlan) error {
		switch plan.RequestedRef {
		case "one":
			return firstErr
		case "two":
			return secondErr
		default:
			return nil
		}
	})
	if executed != 1 {
		t.Fatalf("executed = %d, want 1 successful plan", executed)
	}
	if err == nil {
		t.Fatalf("expected aggregate failure")
	}
	if !strings.Contains(err.Error(), "2 update(s) failed") {
		t.Fatalf("err = %q, want aggregate failure count", err)
	}
}
