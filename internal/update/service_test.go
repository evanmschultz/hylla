// Package update provides tests for backend update planning.
package update

import (
	"context"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestServicePlanMetadata_StableReleaseExactTagAlreadyIngested verifies stable exact-tag duplicate commits stay no-op in the backend service.
func TestServicePlanMetadata_StableReleaseExactTagAlreadyIngested(t *testing.T) {
	t.Parallel()
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	repoRoot := t.TempDir()
	ctx := context.Background()

	initGitRepoForUpdateTest(t, ctx, repoRoot)
	if err := os.WriteFile(filepath.Join(repoRoot, "go.mod"), []byte("module example.com/project\n\ngo 1.26\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	if err := os.MkdirAll(filepath.Join(repoRoot, "codec"), 0o755); err != nil {
		t.Fatalf("mkdir codec: %v", err)
	}
	if err := os.WriteFile(filepath.Join(repoRoot, "codec", "codec.go"), []byte("package codec\n"), 0o600); err != nil {
		t.Fatalf("write codec.go: %v", err)
	}
	if _, err := runGitForUpdateTest(ctx, repoRoot, "add", "go.mod", "codec/codec.go"); err != nil {
		t.Fatalf("git add: %v", err)
	}
	if _, err := runGitForUpdateTest(ctx, repoRoot, "commit", "-m", "init"); err != nil {
		t.Fatalf("git commit: %v", err)
	}
	commit, err := runGitForUpdateTest(ctx, repoRoot, "rev-parse", "HEAD")
	if err != nil {
		t.Fatalf("git rev-parse HEAD: %v", err)
	}
	commit = strings.TrimSpace(commit)
	if _, err := runGitForUpdateTest(ctx, repoRoot, "tag", "-a", "codec/v0.1.0", "-m", "codec/v0.1.0", commit); err != nil {
		t.Fatalf("git tag annotated: %v", err)
	}

	service, err := NewService(ServiceDependencies{
		ResolveSource: func(SourceRequest) (Source, error) {
			return Source{
				RepoRoot:  repoRoot,
				SourceURL: "https://github.com/acme/project.git",
				Cleanup: func(bool) error {
					return nil
				},
			}, nil
		},
		LatestStableTag: func(_ context.Context, gotRepoRoot string, artifactID string) (string, error) {
			if gotRepoRoot != repoRoot {
				t.Fatalf("repoRoot = %q, want %q", gotRepoRoot, repoRoot)
			}
			if artifactID != "github.com/acme/project/codec" {
				t.Fatalf("artifactID = %q, want nested module artifact id", artifactID)
			}
			return "codec/v0.1.0", nil
		},
		ResolveTargetCommit: func(ctx context.Context, gotRepoRoot string, requestedRef string) (string, error) {
			if gotRepoRoot != repoRoot {
				t.Fatalf("repoRoot = %q, want %q", gotRepoRoot, repoRoot)
			}
			return runGitForUpdateTest(ctx, repoRoot, "rev-parse", requestedRef+"^{commit}")
		},
	})
	if err != nil {
		t.Fatalf("NewService: %v", err)
	}

	plan := service.PlanMetadata(ctx, core.ArtifactMetadata{
		ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project/codec", Branch: "main"},
		SourceURL:   "https://github.com/acme/project.git",
		UpdatePolicy: &core.ArtifactUpdatePolicy{
			Mode:          core.ArtifactUpdateModeStableRelease,
			SelectorKind:  core.ArtifactUpdateSelectorKindVersionTag,
			SelectorValue: "codec/v0.1.0",
			TrackedBranch: "main",
		},
		LastStructuralCommit: commit,
		LastEnrichmentCommit: commit,
		TargetCommit:         commit,
		GitDescribe:          "codec/v0.1.0",
		LatestTag:            "codec/v0.1.0",
		ModuleVersion:        "v0.1.0",
		SummaryAvailable:     true,
		EnrichmentMode:       core.EnrichmentModeFull,
		EnrichmentStatus:     core.EnrichmentStatusComplete,
		IngestSnapshot:       1,
		IngestSnapshotLedger: []core.SnapshotEntry{{VersionInt: 1, Commit: commit}},
	})
	if plan.Err != nil {
		t.Fatalf("plan err: %v", plan.Err)
	}
	if plan.ActionClass != ActionNoOp {
		t.Fatalf("action = %q, want no-op", plan.ActionClass)
	}
	if plan.Reason != "requested stable ref already ingested" {
		t.Fatalf("reason = %q, want stable no-op reason", plan.Reason)
	}
	if plan.TargetCommit != commit {
		t.Fatalf("targetCommit = %q, want %q", plan.TargetCommit, commit)
	}
}

// initGitRepoForUpdateTest initializes a git repository with basic identity config for backend planning tests.
func initGitRepoForUpdateTest(t *testing.T, ctx context.Context, repoRoot string) {
	t.Helper()
	if _, err := runGitForUpdateTest(ctx, repoRoot, "init", "-b", "main"); err != nil {
		if _, fallbackErr := runGitForUpdateTest(ctx, repoRoot, "init"); fallbackErr != nil {
			t.Fatalf("git init: %v", err)
		}
		if _, fallbackErr := runGitForUpdateTest(ctx, repoRoot, "branch", "-m", "main"); fallbackErr != nil {
			t.Fatalf("git branch -m main fallback: %v", fallbackErr)
		}
	}
	if _, err := runGitForUpdateTest(ctx, repoRoot, "config", "user.email", "test@example.com"); err != nil {
		t.Fatalf("git config email: %v", err)
	}
	if _, err := runGitForUpdateTest(ctx, repoRoot, "config", "user.name", "Test"); err != nil {
		t.Fatalf("git config name: %v", err)
	}
}

// runGitForUpdateTest executes one git command in the target repo and returns trimmed output for backend update tests.
func runGitForUpdateTest(ctx context.Context, repoRoot string, args ...string) (string, error) {
	cmd := exec.CommandContext(ctx, "git", args...)
	cmd.Dir = repoRoot
	output, err := cmd.CombinedOutput()
	if err != nil {
		return "", fmt.Errorf("git %s: %s", strings.Join(args, " "), strings.TrimSpace(string(output)))
	}
	return strings.TrimSpace(string(output)), nil
}
