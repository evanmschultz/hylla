// Package cli provides tests for update source-choice helpers.
package cli

import (
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	updatepkg "github.com/evanmschultz/hylla/internal/update"
)

// TestPrepareArtifactUpdatePlanWithSource_LocalAheadRequiresChoice verifies auto mode blocks for an explicit local-vs-remote choice when local HEAD is ahead.
func TestPrepareArtifactUpdatePlanWithSource_LocalAheadRequiresChoice(t *testing.T) {
	t.Parallel()
	repoRoot, firstCommit, secondCommit := mustTestUpdateSourceRepo(t)
	prepared, err := prepareArtifactUpdatePlanWithSource(context.Background(), artifactUpdatePlan{
		Metadata: core.ArtifactMetadata{
			ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
			SourceURL:   "https://github.com/acme/project.git",
			SourceID:    "github.com/acme/project",
			UpdatePolicy: &core.ArtifactUpdatePolicy{
				Mode:          core.ArtifactUpdateModeFloatingBranch,
				SelectorKind:  core.ArtifactUpdateSelectorKindBranchHead,
				SelectorValue: "main",
				TrackedBranch: "main",
			},
			EnrichmentMode: core.EnrichmentModeEmbeddingsOnly,
		},
		Policy:         &core.ArtifactUpdatePolicy{Mode: core.ArtifactUpdateModeFloatingBranch, TrackedBranch: "main"},
		ActionClass:    updateActionNoOp,
		RequestedRef:   "main",
		TargetCommit:   firstCommit,
		EnrichmentMode: core.EnrichmentModeEmbeddingsOnly,
		Reason:         "no newer target available",
	}, updateSourceSelectionOptions{
		LocalSourceDir: repoRoot,
		Choice:         updateSourceChoiceAuto,
		Explicit:       true,
	})
	if err != nil {
		t.Fatalf("prepareArtifactUpdatePlanWithSource: %v", err)
	}
	if prepared.Plan.ActionClass != updateActionConfirmRequired {
		t.Fatalf("action = %q, want confirm_required", prepared.Plan.ActionClass)
	}
	if !prepared.Source.ChoiceRequired {
		t.Fatalf("expected explicit source choice requirement")
	}
	if prepared.Source.Relation != updateSourceRelationLocalAhead {
		t.Fatalf("relation = %q, want local_ahead", prepared.Source.Relation)
	}
	if prepared.Source.LocalCommit != secondCommit {
		t.Fatalf("local commit = %q, want %q", prepared.Source.LocalCommit, secondCommit)
	}
}

// TestPrepareArtifactUpdatePlanWithSource_LocalChoiceUsesLocalHead verifies explicit local selection upgrades a remote no-op into a real local update.
func TestPrepareArtifactUpdatePlanWithSource_LocalChoiceUsesLocalHead(t *testing.T) {
	t.Parallel()
	repoRoot, firstCommit, secondCommit := mustTestUpdateSourceRepo(t)
	prepared, err := prepareArtifactUpdatePlanWithSource(context.Background(), artifactUpdatePlan{
		Metadata: core.ArtifactMetadata{
			ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
			SourceURL:   "https://github.com/acme/project.git",
			SourceID:    "github.com/acme/project",
			UpdatePolicy: &core.ArtifactUpdatePolicy{
				Mode:          core.ArtifactUpdateModeFloatingBranch,
				SelectorKind:  core.ArtifactUpdateSelectorKindBranchHead,
				SelectorValue: "main",
				TrackedBranch: "main",
			},
			EnrichmentMode: core.EnrichmentModeEmbeddingsOnly,
		},
		Policy:         &core.ArtifactUpdatePolicy{Mode: core.ArtifactUpdateModeFloatingBranch, TrackedBranch: "main"},
		ActionClass:    updateActionNoOp,
		RequestedRef:   "main",
		TargetCommit:   firstCommit,
		EnrichmentMode: core.EnrichmentModeEmbeddingsOnly,
		Reason:         "no newer target available",
	}, updateSourceSelectionOptions{
		LocalSourceDir: repoRoot,
		Choice:         updateSourceChoiceLocal,
		Explicit:       true,
	})
	if err != nil {
		t.Fatalf("prepareArtifactUpdatePlanWithSource: %v", err)
	}
	if prepared.Plan.ActionClass != updatepkg.ActionStructuralEmbeddingsUpdate {
		t.Fatalf("action = %q, want structural_embeddings_update", prepared.Plan.ActionClass)
	}
	if prepared.Source.Choice != updateSourceChoiceLocal {
		t.Fatalf("source choice = %q, want local", prepared.Source.Choice)
	}
	if prepared.Plan.TargetCommit != secondCommit {
		t.Fatalf("target commit = %q, want %q", prepared.Plan.TargetCommit, secondCommit)
	}
}

// TestPrepareArtifactUpdatePlanWithSource_ExplicitSourceMismatchFails verifies explicit local source overrides reject unrelated checkouts.
func TestPrepareArtifactUpdatePlanWithSource_ExplicitSourceMismatchFails(t *testing.T) {
	t.Parallel()
	repoRoot, firstCommit, _ := mustTestUpdateSourceRepo(t)
	ctx := context.Background()
	if _, err := runGit(ctx, repoRoot, "remote", "set-url", "origin", "https://github.com/acme/other.git"); err != nil {
		t.Fatalf("git remote set-url: %v", err)
	}
	_, err := prepareArtifactUpdatePlanWithSource(ctx, artifactUpdatePlan{
		Metadata: core.ArtifactMetadata{
			ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"},
			SourceURL:   "https://github.com/acme/project.git",
			SourceID:    "github.com/acme/project",
			UpdatePolicy: &core.ArtifactUpdatePolicy{
				Mode:          core.ArtifactUpdateModeFloatingBranch,
				SelectorKind:  core.ArtifactUpdateSelectorKindBranchHead,
				SelectorValue: "main",
				TrackedBranch: "main",
			},
		},
		Policy:       &core.ArtifactUpdatePolicy{Mode: core.ArtifactUpdateModeFloatingBranch, TrackedBranch: "main"},
		ActionClass:  updateActionNoOp,
		RequestedRef: "main",
		TargetCommit: firstCommit,
	}, updateSourceSelectionOptions{
		LocalSourceDir: repoRoot,
		Choice:         updateSourceChoiceAuto,
		Explicit:       true,
	})
	if err == nil {
		t.Fatalf("expected source mismatch error")
	}
}

// mustTestUpdateSourceRepo creates one local repository whose HEAD is one commit ahead of the stored remote target.
func mustTestUpdateSourceRepo(t *testing.T) (string, string, string) {
	t.Helper()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	ctx := context.Background()
	repoRoot := t.TempDir()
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
	if _, err := runGit(ctx, repoRoot, "remote", "add", "origin", "https://github.com/acme/project.git"); err != nil {
		t.Fatalf("git remote add: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "first.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write first.go: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "add", "first.go"); err != nil {
		t.Fatalf("git add first: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "commit", "-m", "first"); err != nil {
		t.Fatalf("git commit first: %v", err)
	}
	firstCommit, err := runGit(ctx, repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse first: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "second.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write second.go: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "add", "second.go"); err != nil {
		t.Fatalf("git add second: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "commit", "-m", "second"); err != nil {
		t.Fatalf("git commit second: %v", err)
	}
	secondCommit, err := runGit(ctx, repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse second: %v", err)
	}
	return repoRoot, strings.TrimSpace(firstCommit), strings.TrimSpace(secondCommit)
}
