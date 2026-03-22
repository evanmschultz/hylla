// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"testing"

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
      "branch": "main",
      "git_describe": "",
      "source_url": ""
    },
    {
      "artifact_ref": "github.com/acme/pinned@main",
      "branch": "main",
      "source_url": "https://github.com/acme/pinned.git",
      "update_policy": "{\"mode\":\"pinned\",\"selector_kind\":\"commit\",\"selector_value\":\"abc1234\"}"
    }
  ]
}`),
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

	if got := options[0]; got.ArtifactRef != "github.com/acme/confirm@main" || got.ActionClass != string(updateActionConfirmRequired) || got.Selectable {
		t.Fatalf("first option = %#v, want confirm-required unavailable row", got)
	}
	if got := options[0].Reason; got != "source_url is missing" {
		t.Fatalf("first option reason = %q, want source_url is missing", got)
	}

	if got := options[1]; got.ArtifactRef != "github.com/acme/pinned@main" || got.Mode != string(core.ArtifactUpdateModePinned) || got.ActionClass != string(updateActionNoOp) || got.Selectable {
		t.Fatalf("second option = %#v, want pinned no-op unavailable row", got)
	}
	if got := options[1].Reason; got != "pinned policy" {
		t.Fatalf("second option reason = %q, want pinned policy", got)
	}
}

// TestTUIService_UpdateArtifacts verifies selected lineage updates execute through the inspect pipeline.
func TestTUIService_UpdateArtifacts(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"}
	storage := &stubStorage{
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			ref.String(): {
				ok: true,
				metadata: core.ArtifactMetadata{
					ArtifactRef:          ref,
					SourceURL:            "https://github.com/acme/project.git",
					IngestSnapshot:       7,
					LastStructuralCommit: "abc1234",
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
			RepoRoot:  t.TempDir(),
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
		return "abc1234", nil
	}

	var captured inspectOptions
	runInspectWithOptionsForUpdate = func(_ *Runner, _ context.Context, options inspectOptions) error {
		captured = options
		return nil
	}

	err := service.UpdateArtifacts(context.Background(), tui.UpdateArtifactsRequest{
		ArtifactRefs: []string{ref.String(), ref.String()},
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
	if captured.Ref != "main" {
		t.Fatalf("captured ref = %q, want main", captured.Ref)
	}
	if captured.Enrich {
		t.Fatalf("captured enrich = true, want false")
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
