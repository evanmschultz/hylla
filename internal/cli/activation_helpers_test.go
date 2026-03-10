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

// TestCopyBranchSnapshot_NilStorage verifies nil storage is rejected.
func TestCopyBranchSnapshot_NilStorage(t *testing.T) {
	err := copyBranchSnapshot(context.Background(), nil, "", &stubLogger{}, activation.CopyBranchRequest{})
	if err == nil {
		t.Fatalf("expected storage error")
	}
}

// TestCopyBranchSnapshot_UsesStorageLedger verifies branch copy uses the storage-backed ledger in tests.
func TestCopyBranchSnapshot_UsesStorageLedger(t *testing.T) {
	sourceRef := core.RepoRef{RepoID: "repo", Branch: "main"}
	targetRef := core.RepoRef{RepoID: "repo", Branch: "feature/x"}
	storage := &stubStorage{
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			sourceRef.String(): {
				metadata: core.RepoMetadata{
					RepoRef:             sourceRef,
					CurrentSnapshot:     3,
					LastProcessedCommit: "abc1234",
				},
				ok: true,
			},
		},
		loadRepoIndexByRepoID: map[string]stubRepoIndexRecord{
			sourceRef.RepoID: {
				index: core.RepoIndex{
					RepoID: sourceRef.RepoID,
					Branches: []core.RepoIndexBranch{
						{RepoRef: sourceRef, CurrentSnapshot: 3, LastProcessedCommit: "abc1234", TargetCommit: "abc1234"},
					},
				},
				ok: true,
			},
		},
	}
	req := activation.CopyBranchRequest{
		SourceRef: sourceRef,
		TargetRef: targetRef,
	}
	if err := copyBranchSnapshot(context.Background(), storage, "", &stubLogger{}, req); err != nil {
		t.Fatalf("copyBranchSnapshot: %v", err)
	}
	if len(storage.copyBranchCalls) != 1 {
		t.Fatalf("expected one CopyBranch call, got %d", len(storage.copyBranchCalls))
	}
	if storage.copyBranchCalls[0].sourceRef.String() != sourceRef.String() {
		t.Fatalf("unexpected source ref in CopyBranch call: %+v", storage.copyBranchCalls[0].sourceRef)
	}
	if storage.copyBranchCalls[0].targetRef.String() != targetRef.String() {
		t.Fatalf("unexpected target ref in CopyBranch call: %+v", storage.copyBranchCalls[0].targetRef)
	}
	if storage.upsertRepoMetadata.RepoRef.String() != targetRef.String() {
		t.Fatalf("expected target metadata upsert, got %q", storage.upsertRepoMetadata.RepoRef.String())
	}
}
