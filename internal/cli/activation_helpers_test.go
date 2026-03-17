// Package cli provides tests for activation helper behavior.
package cli

import (
	"context"
	"strings"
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
		ArtifactRef:  core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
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
	if storage.upsertRepoMetadata.ArtifactRef.ArtifactID != req.ArtifactRef.ArtifactID {
		t.Fatalf("expected artifact_ref to be set")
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
	sourceRef := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	targetRef := core.ArtifactRef{ArtifactID: "repo", Branch: "feature/x"}
	storage := &stubStorage{
		loadRepoMetadataByRef: map[string]stubRepoMetadataRecord{
			sourceRef.String(): {
				metadata: core.ArtifactMetadata{
					ArtifactRef:         sourceRef,
					CurrentSnapshot:     3,
					LastProcessedCommit: "abc1234",
				},
				ok: true,
			},
		},
		loadRepoIndexByRepoID: map[string]stubRepoIndexRecord{
			sourceRef.ArtifactID: {
				index: core.ArtifactIndex{
					ArtifactID: sourceRef.ArtifactID,
					Branches: []core.ArtifactIndexBranch{
						{ArtifactRef: sourceRef, CurrentSnapshot: 3, LastProcessedCommit: "abc1234", TargetCommit: "abc1234"},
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
	if storage.upsertRepoMetadata.ArtifactRef.String() != targetRef.String() {
		t.Fatalf("expected target metadata upsert, got %q", storage.upsertRepoMetadata.ArtifactRef.String())
	}
}

// TestAuditRepoDeleteBranch_StaleRepoIndexEntry verifies branch delete audit fails when repo index still carries the removed lineage.
func TestAuditRepoDeleteBranch_StaleRepoIndexEntry(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		loadRepoIndexByRepoID: map[string]stubRepoIndexRecord{
			"github.com/acme/project": {
				ok: true,
				index: core.ArtifactIndex{
					ArtifactID:    "github.com/acme/project",
					DefaultBranch: "main",
					Branches: []core.ArtifactIndexBranch{
						{ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "main"}},
						{ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/acme/project", Branch: "release/v1"}},
					},
				},
			},
		},
		queryResponse: []byte(`{"data":{
			"repo_index":[],
			"repo_metadata":[{"count":0}],
			"code_projects":[{"count":0}],
			"code_packages":[{"count":0}],
			"code_blocks":[{"count":0}],
			"ingest_tasks":[{"count":0}],
			"unexpected_repo_ref":[{"count":0}],
			"unexpected_repo_id":[{"count":0}]
		}}`),
	}
	report, err := auditRepoDeleteBranch(context.Background(), storage, "github.com/acme/project", "release/v1")
	if err != nil {
		t.Fatalf("auditRepoDeleteBranch: %v", err)
	}
	if report.clean() {
		t.Fatalf("expected stale repo index branch entry to fail audit")
	}
	if report.remainingCount != 1 {
		t.Fatalf("remaining count = %d, want 1", report.remainingCount)
	}
	if len(report.checks) == 0 || report.checks[0].label != "artifact.Index branch entry" || report.checks[0].count != 1 {
		t.Fatalf("checks = %#v, want artifact.Index branch entry count 1", report.checks)
	}
	if !strings.Contains(storage.lastQuery, `eq(branch, "release/v1")`) {
		t.Fatalf("audit query = %q, want branch-scoped filter", storage.lastQuery)
	}
}
