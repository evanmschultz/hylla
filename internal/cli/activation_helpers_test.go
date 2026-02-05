// Package cli provides tests for activation helper behavior.
package cli

import (
	"context"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ingest/activation"
)

// TestActivateSnapshot_NilStorage verifies nil storage is rejected.
func TestActivateSnapshot_NilStorage(t *testing.T) {
	err := activateSnapshot(context.Background(), nil, "", &stubLogger{}, activation.ActivateRequest{})
	if err == nil {
		t.Fatalf("expected storage error")
	}
}

// TestActivateSnapshot_UsesStorageLedger verifies activation uses the storage ledger in tests.
func TestActivateSnapshot_UsesStorageLedger(t *testing.T) {
	now := time.Date(2026, 2, 5, 0, 0, 0, 0, time.UTC)
	storage := &stubStorage{
		loadRepoMetadataOK: true,
	}
	req := activation.ActivateRequest{
		RepoRef:      core.RepoRef{RepoID: "repo", Branch: "main"},
		RunID:        "run-1",
		VersionStart: 1,
		TargetCommit: "c1",
		Now:          now,
	}
	if err := activateSnapshot(context.Background(), storage, "", &stubLogger{}, req); err != nil {
		t.Fatalf("activateSnapshot: %v", err)
	}
	if storage.upsertRepoMetadata.CurrentSnapshot != req.VersionStart {
		t.Fatalf("expected snapshot %d, got %d", req.VersionStart, storage.upsertRepoMetadata.CurrentSnapshot)
	}
	if storage.upsertRepoMetadata.RepoRef.RepoID != req.RepoRef.RepoID {
		t.Fatalf("expected repo_ref to be set")
	}
	if len(storage.upsertRepoMetadata.SnapshotLedger) != 1 {
		t.Fatalf("expected snapshot ledger entry")
	}
}
