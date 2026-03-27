// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/cli/tui"
	"github.com/evanmschultz/hylla/internal/core"
)

// TestTUIService_UpdateArtifactOptions verifies metadata-backed update rows map into the TUI picker payload.
func TestTUIService_UpdateArtifactOptions(t *testing.T) {
	t.Parallel()

	storage := &stubStorage{
		queryResponse: []byte(`{
  "repos": [
    {
      "artifact_ref": "github.com/acme/confirm@main",
      "branch": "main"
    },
    {
      "artifact_ref": "github.com/acme/pinned@main",
      "branch": "main"
    }
  ]
}`),
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			"github.com/acme/confirm@main": {
				ok: true,
				metadata: core.ArtifactMetadata{
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/confirm", Branch: "main"},
				},
			},
			"github.com/acme/pinned@main": {
				ok: true,
				metadata: core.ArtifactMetadata{
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/pinned", Branch: "main"},
					SourceURL:   "https://github.com/acme/pinned.git",
					UpdatePolicy: &core.ArtifactUpdatePolicy{
						Mode:          core.ArtifactUpdateModePinned,
						SelectorKind:  core.ArtifactUpdateSelectorKindCommit,
						SelectorValue: "abc1234",
					},
				},
			},
		},
	}
	service := newTUIService(&Runner{
		storage: storage,
		config:  core.Config{Dgraph: core.DgraphConfig{Addr: "localhost:9080"}},
	})

	options, err := service.UpdateArtifactOptions(context.Background())
	if err != nil {
		t.Fatalf("UpdateArtifactOptions: %v", err)
	}
	if len(options) != 2 {
		t.Fatalf("len(options) = %d, want 2", len(options))
	}

	if got := options[0]; got.Display != "acme/confirm@main" || got.ActionClass != string(updateActionConfirmRequired) || got.Selectable {
		t.Fatalf("first option = %#v, want confirm-required unavailable row", got)
	}
	if got := options[0].Reason; got != "source_url is missing" {
		t.Fatalf("first option reason = %q, want source_url is missing", got)
	}

	if got := options[1]; got.Display != "acme/pinned@main" || got.Mode != string(core.ArtifactUpdateModePinned) || got.ActionClass != string(updateActionNoOp) || got.Selectable {
		t.Fatalf("second option = %#v, want pinned no-op unavailable row", got)
	}
	if got := options[1].Reason; got != "pinned policy" {
		t.Fatalf("second option reason = %q, want pinned policy", got)
	}
}

// TestRepoUpdateDisplay_PreservesNestedModulePath verifies nested module artifact labels remain distinguishable in update pickers.
func TestRepoUpdateDisplay_PreservesNestedModulePath(t *testing.T) {
	t.Parallel()
	display := repoUpdateDisplay(core.ArtifactRef{
		ArtifactID: "github.com/acme/project/x/clock",
		Branch:     "main",
	})
	if display != "acme/project/x/clock@main" {
		t.Fatalf("display = %q, want nested module label", display)
	}
}

// TestTUIService_UpdateArtifacts verifies selected lineage updates execute through the inspect pipeline.
func TestTUIService_UpdateArtifacts(t *testing.T) {
	lockUpdateHooksForTest(t)
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	ref := core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"}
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
		t.Fatalf("git add initial: %v", err)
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
	firstCommit = strings.TrimSpace(firstCommit)
	secondCommit = strings.TrimSpace(secondCommit)
	storage := &stubStorage{
		queryResponse: []byte(`{
  "repos": [
    {
      "artifact_ref": "github.com/acme/project@main",
      "branch": "main"
    }
  ]
}`),
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			ref.String(): {
				ok: true,
				metadata: core.ArtifactMetadata{
					ArtifactRef:          ref,
					SourceURL:            "https://github.com/acme/project.git",
					IngestSnapshot:       7,
					LastStructuralCommit: firstCommit,
					UpdatePolicy: &core.ArtifactUpdatePolicy{
						Mode:            core.ArtifactUpdateModeFloatingBranch,
						SelectorKind:    core.ArtifactUpdateSelectorKindBranchHead,
						SelectorValue:   "main",
						TrackedBranch:   "main",
						AllowPrerelease: false,
					},
				},
			},
		},
	}
	service := newTUIService(&Runner{
		storage: storage,
		config:  core.Config{Dgraph: core.DgraphConfig{Addr: "localhost:9080"}},
	})

	originalResolveRepoSource := resolveRepoSourceForUpdate
	originalResolveTargetCommit := resolveUpdateTargetCommitForUpdate
	originalRunInspect := runInspectWithOptionsForUpdate
	t.Cleanup(func() {
		resolveRepoSourceForUpdate = originalResolveRepoSource
		resolveUpdateTargetCommitForUpdate = originalResolveTargetCommit
		runInspectWithOptionsForUpdate = originalRunInspect
	})

	resolveRepoSourceForUpdate = func(options repoSourceOptions) (repoSource, error) {
		return repoSource{
			RepoRoot:  repoRoot,
			SourceURL: options.SourceURL,
			Cleanup: func(bool) error {
				return nil
			},
		}, nil
	}
	resolveUpdateTargetCommitForUpdate = func(_ context.Context, repoRoot string, requestedRef string) (string, error) {
		if repoRoot == "" {
			t.Fatalf("repoRoot is empty")
		}
		if requestedRef != "main" {
			t.Fatalf("requestedRef = %q, want main", requestedRef)
		}
		return secondCommit, nil
	}

	var captured inspectOptions
	runInspectWithOptionsForUpdate = func(_ *Runner, _ context.Context, options inspectOptions) error {
		captured = options
		return nil
	}

	options, err := service.UpdateArtifactOptions(context.Background())
	if err != nil {
		t.Fatalf("UpdateArtifactOptions: %v", err)
	}
	if len(options) != 1 {
		t.Fatalf("len(options) = %d, want 1", len(options))
	}

	err = service.UpdateArtifacts(context.Background(), tui.UpdateArtifactsRequest{
		TargetIDs: []string{options[0].TargetID, options[0].TargetID},
	})
	if err != nil {
		t.Fatalf("UpdateArtifacts: %v", err)
	}

	if captured.SourceURL != "https://github.com/acme/project.git" {
		t.Fatalf("captured source URL = %q, want project URL", captured.SourceURL)
	}
	if captured.ArtifactID != ref.ArtifactID {
		t.Fatalf("captured artifact ID = %q, want %q", captured.ArtifactID, ref.ArtifactID)
	}
	if captured.Branch != ref.Branch {
		t.Fatalf("captured branch = %q, want %q", captured.Branch, ref.Branch)
	}
	if captured.Ref != "" {
		t.Fatalf("captured ref = %q, want empty for floating-branch execution", captured.Ref)
	}
	if captured.EnrichmentMode != core.EnrichmentModeStructuralOnly {
		t.Fatalf("captured enrichment mode = %q, want structural_only", captured.EnrichmentMode)
	}
}

// TestTUIService_UpdateArtifacts_BoundedParallelism verifies actionable update plans fan out through bounded parallel execution.
func TestTUIService_UpdateArtifacts_BoundedParallelism(t *testing.T) {
	lockUpdateHooksForTest(t)
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	ctx := context.Background()
	projectARef := core.ArtifactRef{ArtifactID: "github.com/acme/project-a", Branch: "main"}
	projectBRef := core.ArtifactRef{ArtifactID: "github.com/acme/project-b", Branch: "main"}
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
	if err := os.WriteFile(filepath.Join(repoRoot, "main.go"), []byte("package main\n"), 0o600); err != nil {
		t.Fatalf("write main.go: %v", err)
	}
	if _, err := runGit(ctx, repoRoot, "add", "main.go"); err != nil {
		t.Fatalf("git add initial: %v", err)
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
	firstCommit = strings.TrimSpace(firstCommit)
	secondCommit = strings.TrimSpace(secondCommit)
	storage := &stubStorage{
		queryResponse: []byte(`{
  "repos": [
    {
      "artifact_ref": "github.com/acme/project-a@main",
      "branch": "main"
    },
    {
      "artifact_ref": "github.com/acme/project-b@main",
      "branch": "main"
    }
  ]
}`),
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			projectARef.String(): {
				ok: true,
				metadata: core.ArtifactMetadata{
					ArtifactRef:          projectARef,
					SourceURL:            "https://github.com/acme/project-a.git",
					IngestSnapshot:       7,
					LastStructuralCommit: firstCommit,
					UpdatePolicy: &core.ArtifactUpdatePolicy{
						Mode:          core.ArtifactUpdateModeFloatingBranch,
						SelectorKind:  core.ArtifactUpdateSelectorKindBranchHead,
						SelectorValue: "main",
						TrackedBranch: "main",
					},
				},
			},
			projectBRef.String(): {
				ok: true,
				metadata: core.ArtifactMetadata{
					ArtifactRef:          projectBRef,
					SourceURL:            "https://github.com/acme/project-b.git",
					IngestSnapshot:       7,
					LastStructuralCommit: firstCommit,
					UpdatePolicy: &core.ArtifactUpdatePolicy{
						Mode:          core.ArtifactUpdateModeFloatingBranch,
						SelectorKind:  core.ArtifactUpdateSelectorKindBranchHead,
						SelectorValue: "main",
						TrackedBranch: "main",
					},
				},
			},
		},
	}
	service := newTUIService(&Runner{
		storage: storage,
		config:  core.Config{Dgraph: core.DgraphConfig{Addr: "localhost:9080"}},
	})

	originalResolveRepoSource := resolveRepoSourceForUpdate
	originalResolveTargetCommit := resolveUpdateTargetCommitForUpdate
	originalRunInspect := runInspectWithOptionsForUpdate
	t.Cleanup(func() {
		resolveRepoSourceForUpdate = originalResolveRepoSource
		resolveUpdateTargetCommitForUpdate = originalResolveTargetCommit
		runInspectWithOptionsForUpdate = originalRunInspect
	})

	resolveRepoSourceForUpdate = func(options repoSourceOptions) (repoSource, error) {
		return repoSource{
			RepoRoot:  repoRoot,
			SourceURL: options.SourceURL,
			Cleanup: func(bool) error {
				return nil
			},
		}, nil
	}
	resolveUpdateTargetCommitForUpdate = func(_ context.Context, repoRoot string, requestedRef string) (string, error) {
		if repoRoot == "" {
			t.Fatalf("repoRoot is empty")
		}
		if requestedRef != "main" {
			t.Fatalf("requestedRef = %q, want main", requestedRef)
		}
		return secondCommit, nil
	}
	started := make(chan string, 2)
	release := make(chan struct{})
	runInspectWithOptionsForUpdate = func(_ *Runner, _ context.Context, options inspectOptions) error {
		started <- options.ArtifactID
		<-release
		return nil
	}

	options, err := service.UpdateArtifactOptions(context.Background())
	if err != nil {
		t.Fatalf("UpdateArtifactOptions: %v", err)
	}
	if len(options) != 2 {
		t.Fatalf("len(options) = %d, want 2 actionable repo targets", len(options))
	}

	done := make(chan error, 1)
	go func() {
		done <- service.UpdateArtifacts(context.Background(), tui.UpdateArtifactsRequest{
			TargetIDs: []string{options[0].TargetID, options[1].TargetID},
		})
	}()
	for index := 0; index < 2; index++ {
		select {
		case <-started:
		case err := <-done:
			t.Fatalf("UpdateArtifacts returned before update start %d: %v", index+1, err)
		case <-time.After(2 * time.Second):
			t.Fatalf("timed out waiting for update start %d", index+1)
		}
	}
	close(release)
	select {
	case err := <-done:
		if err != nil {
			t.Fatalf("UpdateArtifacts: %v", err)
		}
	case <-time.After(2 * time.Second):
		t.Fatalf("timed out waiting for update completion")
	}
}

// TestTUIService_StartUpdateArtifacts verifies updates start as managed background processes with visible logs.
func TestTUIService_StartUpdateArtifacts(t *testing.T) {
	lockUpdateHooksForTest(t)
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	ref := core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"}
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
		t.Fatalf("git add initial: %v", err)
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
	firstCommit = strings.TrimSpace(firstCommit)
	secondCommit = strings.TrimSpace(secondCommit)
	storage := &stubStorage{
		queryResponse: []byte(`{
  "repos": [
    {
      "artifact_ref": "github.com/acme/project@main",
      "branch": "main"
    }
  ]
}`),
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			ref.String(): {
				ok: true,
				metadata: core.ArtifactMetadata{
					ArtifactRef:          ref,
					SourceURL:            "https://github.com/acme/project.git",
					IngestSnapshot:       7,
					LastStructuralCommit: firstCommit,
					UpdatePolicy: &core.ArtifactUpdatePolicy{
						Mode:            core.ArtifactUpdateModeFloatingBranch,
						SelectorKind:    core.ArtifactUpdateSelectorKindBranchHead,
						SelectorValue:   "main",
						TrackedBranch:   "main",
						AllowPrerelease: false,
					},
				},
			},
		},
	}
	service := newTUIService(&Runner{
		storage: storage,
		config: core.Config{
			Dgraph: core.DgraphConfig{Addr: "localhost:9080"},
			CLI:    core.CLIConfig{LogLevel: "debug"},
		},
	})

	originalResolveRepoSource := resolveRepoSourceForUpdate
	originalResolveTargetCommit := resolveUpdateTargetCommitForUpdate
	originalRunInspect := runInspectWithOptionsForUpdate
	t.Cleanup(func() {
		resolveRepoSourceForUpdate = originalResolveRepoSource
		resolveUpdateTargetCommitForUpdate = originalResolveTargetCommit
		runInspectWithOptionsForUpdate = originalRunInspect
	})

	resolveRepoSourceForUpdate = func(options repoSourceOptions) (repoSource, error) {
		return repoSource{
			RepoRoot:  repoRoot,
			SourceURL: options.SourceURL,
			Cleanup: func(bool) error {
				return nil
			},
		}, nil
	}
	resolveUpdateTargetCommitForUpdate = func(_ context.Context, repoRoot string, requestedRef string) (string, error) {
		if repoRoot == "" {
			t.Fatalf("repoRoot is empty")
		}
		if requestedRef != "main" {
			t.Fatalf("requestedRef = %q, want main", requestedRef)
		}
		return secondCommit, nil
	}

	called := make(chan inspectOptions, 1)
	runInspectWithOptionsForUpdate = func(_ *Runner, _ context.Context, options inspectOptions) error {
		called <- options
		return nil
	}

	options, err := service.UpdateArtifactOptions(context.Background())
	if err != nil {
		t.Fatalf("UpdateArtifactOptions: %v", err)
	}
	if len(options) != 1 {
		t.Fatalf("len(options) = %d, want 1", len(options))
	}

	instance, err := service.StartUpdateArtifacts(context.Background(), tui.UpdateArtifactsRequest{
		TargetIDs: []string{options[0].TargetID},
	})
	if err != nil {
		t.Fatalf("StartUpdateArtifacts: %v", err)
	}
	if instance == nil {
		t.Fatalf("expected running update instance")
	}
	if instance.ID == "" {
		t.Fatalf("expected update instance id")
	}
	if instance.Title != "Update acme/project@main" {
		t.Fatalf("instance title = %q, want %q", instance.Title, "Update acme/project@main")
	}
	var captured inspectOptions
	select {
	case captured = <-called:
	case err := <-instance.Done:
		t.Fatalf("managed update finished before inspect invocation: err=%v logs=%q", err, instance.Logs.String())
	case <-time.After(2 * time.Second):
		t.Fatalf("timed out waiting for managed update inspect invocation; logs=%q", instance.Logs.String())
	}
	if captured.SourceURL != "https://github.com/acme/project.git" {
		t.Fatalf("captured source URL = %q, want project URL", captured.SourceURL)
	}
	if captured.ArtifactID != ref.ArtifactID {
		t.Fatalf("captured artifact ID = %q, want %q", captured.ArtifactID, ref.ArtifactID)
	}
	if captured.Branch != ref.Branch {
		t.Fatalf("captured branch = %q, want %q", captured.Branch, ref.Branch)
	}
	if captured.Ref != "" {
		t.Fatalf("captured ref = %q, want empty for floating-branch execution", captured.Ref)
	}
	if len(service.InspectInstances()) != 1 {
		t.Fatalf("inspect instances len = %d, want 1", len(service.InspectInstances()))
	}
	select {
	case err := <-instance.Done:
		if err != nil {
			t.Fatalf("managed update completed with err = %v", err)
		}
	case <-time.After(2 * time.Second):
		t.Fatalf("timed out waiting for managed update completion")
	}
}

// TestTUIService_StartUpdateArtifacts_WrappedCancelStops verifies wrapped cancellation errors surface as stopped managed updates.
func TestTUIService_StartUpdateArtifacts_WrappedCancelStops(t *testing.T) {
	lockUpdateHooksForTest(t)
	if _, err := exec.LookPath("git"); err != nil {
		t.Skip("git not available")
	}
	ref := core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"}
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
		t.Fatalf("git add initial: %v", err)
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
	firstCommit = strings.TrimSpace(firstCommit)
	secondCommit = strings.TrimSpace(secondCommit)
	storage := &stubStorage{
		queryResponse: []byte(`{
  "repos": [
    {
      "artifact_ref": "github.com/acme/project@main",
      "branch": "main"
    }
  ]
}`),
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			ref.String(): {
				ok: true,
				metadata: core.ArtifactMetadata{
					ArtifactRef:          ref,
					SourceURL:            "https://github.com/acme/project.git",
					IngestSnapshot:       7,
					LastStructuralCommit: firstCommit,
					UpdatePolicy: &core.ArtifactUpdatePolicy{
						Mode:            core.ArtifactUpdateModeFloatingBranch,
						SelectorKind:    core.ArtifactUpdateSelectorKindBranchHead,
						SelectorValue:   "main",
						TrackedBranch:   "main",
						AllowPrerelease: false,
					},
				},
			},
		},
	}
	service := newTUIService(&Runner{
		storage: storage,
		config: core.Config{
			Dgraph: core.DgraphConfig{Addr: "localhost:9080"},
			CLI:    core.CLIConfig{LogLevel: "debug"},
		},
	})

	originalResolveRepoSource := resolveRepoSourceForUpdate
	originalResolveTargetCommit := resolveUpdateTargetCommitForUpdate
	originalRunInspect := runInspectWithOptionsForUpdate
	t.Cleanup(func() {
		resolveRepoSourceForUpdate = originalResolveRepoSource
		resolveUpdateTargetCommitForUpdate = originalResolveTargetCommit
		runInspectWithOptionsForUpdate = originalRunInspect
	})

	resolveRepoSourceForUpdate = func(options repoSourceOptions) (repoSource, error) {
		return repoSource{
			RepoRoot:  repoRoot,
			SourceURL: options.SourceURL,
			Cleanup: func(bool) error {
				return nil
			},
		}, nil
	}
	resolveUpdateTargetCommitForUpdate = func(_ context.Context, repoRoot string, requestedRef string) (string, error) {
		if repoRoot == "" {
			t.Fatalf("repoRoot is empty")
		}
		if requestedRef != "main" {
			t.Fatalf("requestedRef = %q, want main", requestedRef)
		}
		return secondCommit, nil
	}
	runInspectWithOptionsForUpdate = func(_ *Runner, _ context.Context, options inspectOptions) error {
		if options.Branch != "main" {
			t.Fatalf("inspect branch = %q, want main", options.Branch)
		}
		if options.Ref != "" {
			t.Fatalf("inspect ref = %q, want empty for floating-branch execution", options.Ref)
		}
		return fmt.Errorf("wrapped cancel: %w", context.Canceled)
	}

	options, err := service.UpdateArtifactOptions(context.Background())
	if err != nil {
		t.Fatalf("UpdateArtifactOptions: %v", err)
	}
	instance, err := service.StartUpdateArtifacts(context.Background(), tui.UpdateArtifactsRequest{
		TargetIDs: []string{options[0].TargetID},
	})
	if err != nil {
		t.Fatalf("StartUpdateArtifacts: %v", err)
	}
	if instance == nil {
		t.Fatalf("expected running update instance")
	}
	select {
	case err := <-instance.Done:
		if err != nil {
			t.Fatalf("managed update returned err = %v, want nil for cancellation", err)
		}
	case <-time.After(2 * time.Second):
		t.Fatalf("timed out waiting for managed update completion")
	}
	instances := service.InspectInstances()
	if len(instances) != 1 {
		t.Fatalf("inspect instances len = %d, want 1", len(instances))
	}
	if instances[0].Status != "stopped" {
		t.Fatalf("instance status = %q, want stopped", instances[0].Status)
	}
}

// TestTUIService_SetUpdatePolicy verifies the TUI service persists explicit policy choices through metadata upserts.
func TestTUIService_SetUpdatePolicy(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"}
	storage := &stubStorage{
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			ref.String(): {
				ok: true,
				metadata: core.ArtifactMetadata{
					ArtifactRef:          ref,
					SourceURL:            "https://github.com/acme/project.git",
					GitDescribe:          "v1.2.3",
					LatestRelease:        "v1.2.3",
					LatestTag:            "v1.2.3",
					TargetCommit:         "abc1234",
					LastStructuralCommit: "abc1234",
				},
			},
		},
	}
	service := newTUIService(&Runner{
		storage: storage,
		config:  core.Config{Dgraph: core.DgraphConfig{Addr: "localhost:9080"}},
	})

	err := service.SetUpdatePolicy(context.Background(), tui.UpdatePolicyRequest{
		ArtifactRef: ref.String(),
		Mode:        string(core.ArtifactUpdateModePinned),
	})
	if err != nil {
		t.Fatalf("SetUpdatePolicy: %v", err)
	}
	if storage.upsertRepoMetadata.UpdatePolicy == nil {
		t.Fatalf("expected update policy to be stored")
	}
	if storage.upsertRepoMetadata.UpdatePolicy.Mode != core.ArtifactUpdateModePinned {
		t.Fatalf("mode = %q, want pinned", storage.upsertRepoMetadata.UpdatePolicy.Mode)
	}
	if storage.upsertRepoMetadata.UpdatePolicy.SelectorKind != core.ArtifactUpdateSelectorKindCommit {
		t.Fatalf("selector_kind = %q, want commit", storage.upsertRepoMetadata.UpdatePolicy.SelectorKind)
	}
	if storage.upsertRepoMetadata.UpdatePolicy.SelectorValue != "abc1234" {
		t.Fatalf("selector_value = %q, want abc1234", storage.upsertRepoMetadata.UpdatePolicy.SelectorValue)
	}
}

// TestTUIService_SetUpdatePolicy_PreservesFloatingTrackedBranch verifies same-mode TUI saves do not rewrite custom tracked branches.
func TestTUIService_SetUpdatePolicy_PreservesFloatingTrackedBranch(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"}
	storage := &stubStorage{
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			ref.String(): {
				ok: true,
				metadata: core.ArtifactMetadata{
					ArtifactRef: ref,
					SourceURL:   "https://github.com/acme/project.git",
					UpdatePolicy: &core.ArtifactUpdatePolicy{
						Mode:          core.ArtifactUpdateModeFloatingBranch,
						SelectorKind:  core.ArtifactUpdateSelectorKindBranchHead,
						SelectorValue: "release-1.0",
						TrackedBranch: "release-1.0",
					},
				},
			},
		},
	}
	service := newTUIService(&Runner{
		storage: storage,
		config:  core.Config{Dgraph: core.DgraphConfig{Addr: "localhost:9080"}},
	})

	err := service.SetUpdatePolicy(context.Background(), tui.UpdatePolicyRequest{
		ArtifactRef: ref.String(),
		Mode:        string(core.ArtifactUpdateModeFloatingBranch),
	})
	if err != nil {
		t.Fatalf("SetUpdatePolicy: %v", err)
	}
	if storage.upsertRepoMetadata.UpdatePolicy == nil {
		t.Fatalf("expected update policy to be stored")
	}
	if storage.upsertRepoMetadata.UpdatePolicy.TrackedBranch != "release-1.0" {
		t.Fatalf("tracked_branch = %q, want preserved custom branch", storage.upsertRepoMetadata.UpdatePolicy.TrackedBranch)
	}
	if storage.upsertRepoMetadata.UpdatePolicy.SelectorValue != "release-1.0" {
		t.Fatalf("selector_value = %q, want preserved custom branch", storage.upsertRepoMetadata.UpdatePolicy.SelectorValue)
	}
}
