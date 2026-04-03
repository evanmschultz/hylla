// Package activation provides unit tests for activation behavior.
package activation

import (
	"context"
	"io"
	"testing"
	"time"

	applogger "github.com/evanmschultz/hylla/internal/adapters/observability/logger"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// stubStorage implements activation storage dependencies for unit tests.
type stubStorage struct {
	ports.StoragePort
	loadRepoMetadataFn   func(context.Context, core.ArtifactRef) (core.ArtifactMetadata, bool, error)
	upsertRepoMetadataFn func(context.Context, core.ArtifactMetadata) error
	loadRepoIndexFn      func(context.Context, string) (core.ArtifactIndex, bool, error)
	upsertRepoIndexFn    func(context.Context, core.ArtifactIndex) error
	clearRunIDFn         func(context.Context, core.ArtifactRef, string) error
	copyBranchFn         func(context.Context, core.ArtifactRef, core.ArtifactRef) error
	deleteBranchFn       func(context.Context, core.ArtifactRef) error
	deleteRepoIndexFn    func(context.Context, string) error
}

// LoadArtifactMetadata returns configured repo metadata for unit tests.
func (s *stubStorage) LoadArtifactMetadata(ctx context.Context, ref core.ArtifactRef) (core.ArtifactMetadata, bool, error) {
	if s.loadRepoMetadataFn != nil {
		return s.loadRepoMetadataFn(ctx, ref)
	}
	return core.ArtifactMetadata{}, false, nil
}

// UpsertArtifactMetadata records repo metadata updates for unit tests.
func (s *stubStorage) UpsertArtifactMetadata(ctx context.Context, metadata core.ArtifactMetadata) error {
	if s.upsertRepoMetadataFn != nil {
		return s.upsertRepoMetadataFn(ctx, metadata)
	}
	return nil
}

// UpsertLLMCallRecords is a no-op for activation service tests.
func (s *stubStorage) UpsertLLMCallRecords(context.Context, []core.LLMCallRecord) error {
	return nil
}

// LoadArtifactIndex returns configured repo index data for unit tests.
func (s *stubStorage) LoadArtifactIndex(ctx context.Context, repoID string) (core.ArtifactIndex, bool, error) {
	if s.loadRepoIndexFn != nil {
		return s.loadRepoIndexFn(ctx, repoID)
	}
	return core.ArtifactIndex{}, false, nil
}

// UpsertArtifactIndex records repo index updates for unit tests.
func (s *stubStorage) UpsertArtifactIndex(ctx context.Context, index core.ArtifactIndex) error {
	if s.upsertRepoIndexFn != nil {
		return s.upsertRepoIndexFn(ctx, index)
	}
	return nil
}

// ClearRunID records run_id clears for unit tests.
func (s *stubStorage) ClearRunID(ctx context.Context, ref core.ArtifactRef, runID string) error {
	if s.clearRunIDFn != nil {
		return s.clearRunIDFn(ctx, ref, runID)
	}
	return nil
}

// CopyBranch records branch copy requests for unit tests.
func (s *stubStorage) CopyBranch(ctx context.Context, source core.ArtifactRef, target core.ArtifactRef) error {
	if s.copyBranchFn != nil {
		return s.copyBranchFn(ctx, source, target)
	}
	return nil
}

// DeleteBranch records branch delete requests for unit tests.
func (s *stubStorage) DeleteBranch(ctx context.Context, ref core.ArtifactRef) error {
	if s.deleteBranchFn != nil {
		return s.deleteBranchFn(ctx, ref)
	}
	return nil
}

// DeleteArtifactIndex records repo index deletions for unit tests.
func (s *stubStorage) DeleteArtifactIndex(ctx context.Context, repoID string) error {
	if s.deleteRepoIndexFn != nil {
		return s.deleteRepoIndexFn(ctx, repoID)
	}
	return nil
}

// stubLedger implements activation ledger dependencies for unit tests.
type stubLedger struct {
	ports.LedgerPort
	listTasksFn func(context.Context, core.ArtifactRef, int64, []core.IngestTaskStatus) ([]core.IngestTask, error)
}

// ListTasks returns configured task lists for unit tests.
func (l *stubLedger) ListTasks(ctx context.Context, ref core.ArtifactRef, versionStart int64, statuses []core.IngestTaskStatus) ([]core.IngestTask, error) {
	if l.listTasksFn != nil {
		return l.listTasksFn(ctx, ref, versionStart, statuses)
	}
	return nil, nil
}

// newUnitService constructs a service with unit-test stubs.
func newUnitService(storage ports.StoragePort, ledger ports.LedgerPort) *Service {
	return &Service{
		storage: storage,
		ledger:  ledger,
		logger:  applogger.New(io.Discard),
	}
}

// TestNewService_Errors verifies nil dependencies are rejected.
func TestNewService_Errors(t *testing.T) {
	t.Parallel()
	logger := applogger.New(io.Discard)
	if _, err := NewService(nil, &stubLedger{}, logger); err == nil {
		t.Fatalf("expected storage error")
	}
	if _, err := NewService(&stubStorage{}, nil, logger); err == nil {
		t.Fatalf("expected ledger error")
	}
	if _, err := NewService(&stubStorage{}, &stubLedger{}, nil); err == nil {
		t.Fatalf("expected logger error")
	}
}

// TestService_Activate_ValidationErrors verifies activation input validation.
func TestService_Activate_ValidationErrors(t *testing.T) {
	t.Parallel()
	service := newUnitService(&stubStorage{}, &stubLedger{})
	ctx := context.Background()
	if err := service.Activate(ctx, ActivateRequest{}); err == nil {
		t.Fatalf("expected artifact_ref error")
	}
	if err := service.Activate(ctx, ActivateRequest{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"}}); err == nil {
		t.Fatalf("expected version_start error")
	}
	if err := service.Activate(ctx, ActivateRequest{ArtifactRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"}, VersionStart: 1}); err == nil {
		t.Fatalf("expected target_commit error")
	}
}

// TestService_Activate_PendingTasksUnit verifies activation blocks on pending tasks.
func TestService_Activate_PendingTasksUnit(t *testing.T) {
	t.Parallel()
	ledger := &stubLedger{
		listTasksFn: func(context.Context, core.ArtifactRef, int64, []core.IngestTaskStatus) ([]core.IngestTask, error) {
			return []core.IngestTask{{Status: core.IngestTaskPending}}, nil
		},
	}
	service := newUnitService(&stubStorage{}, ledger)
	err := service.Activate(context.Background(), ActivateRequest{
		ArtifactRef:  core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
		VersionStart: 1,
		TargetCommit: "c1",
	})
	if err == nil {
		t.Fatalf("expected activation blocked error")
	}
}

// TestService_Activate_SnapshotBehind verifies activation rejects stale snapshots.
func TestService_Activate_SnapshotBehind(t *testing.T) {
	t.Parallel()
	storage := &stubStorage{
		loadRepoMetadataFn: func(context.Context, core.ArtifactRef) (core.ArtifactMetadata, bool, error) {
			return core.ArtifactMetadata{CurrentSnapshot: 5}, true, nil
		},
	}
	ledger := &stubLedger{
		listTasksFn: func(context.Context, core.ArtifactRef, int64, []core.IngestTaskStatus) ([]core.IngestTask, error) {
			return nil, nil
		},
	}
	service := newUnitService(storage, ledger)
	err := service.Activate(context.Background(), ActivateRequest{
		ArtifactRef:  core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
		VersionStart: 4,
		TargetCommit: "c2",
	})
	if err == nil {
		t.Fatalf("expected snapshot behind error")
	}
}

// TestService_Activate_UnitSuccess verifies successful activation writes metadata and index updates.
func TestService_Activate_UnitSuccess(t *testing.T) {
	t.Parallel()
	ref := core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "main"}
	now := time.Date(2026, 2, 5, 0, 0, 0, 0, time.UTC)
	var gotMetadata core.ArtifactMetadata
	var gotIndex core.ArtifactIndex
	var clearedRepoRef core.ArtifactRef
	var clearedRunID string
	storage := &stubStorage{
		loadRepoMetadataFn: func(context.Context, core.ArtifactRef) (core.ArtifactMetadata, bool, error) {
			return core.ArtifactMetadata{
				ArtifactRef: ref,
				SnapshotDescriptors: []core.SnapshotDescriptorEntry{
					{
						SnapshotInt:   2,
						VersionInt:    2,
						Commit:        "c3",
						LatestTag:     "v0.2.0",
						LatestRelease: "v0.2.0",
						ModuleVersion: "v0.2.0",
						GitDescribe:   "v0.2.0-0-gc3",
						Timestamp:     now.Unix(),
					},
				},
			}, true, nil
		},
		upsertRepoMetadataFn: func(_ context.Context, metadata core.ArtifactMetadata) error {
			gotMetadata = metadata
			return nil
		},
		loadRepoIndexFn: func(context.Context, string) (core.ArtifactIndex, bool, error) {
			return core.ArtifactIndex{ArtifactID: ref.ArtifactID}, true, nil
		},
		upsertRepoIndexFn: func(_ context.Context, index core.ArtifactIndex) error {
			gotIndex = index
			return nil
		},
		clearRunIDFn: func(_ context.Context, repoRef core.ArtifactRef, runID string) error {
			clearedRepoRef = repoRef
			clearedRunID = runID
			return nil
		},
	}
	ledger := &stubLedger{
		listTasksFn: func(context.Context, core.ArtifactRef, int64, []core.IngestTaskStatus) ([]core.IngestTask, error) {
			return nil, nil
		},
	}
	service := newUnitService(storage, ledger)

	if err := service.Activate(context.Background(), ActivateRequest{
		ArtifactRef:  ref,
		RunID:        "run-1",
		VersionStart: 2,
		TargetCommit: "c3",
		Now:          now,
	}); err != nil {
		t.Fatalf("activate: %v", err)
	}

	if gotMetadata.CurrentSnapshot != 2 {
		t.Fatalf("expected snapshot 2, got %d", gotMetadata.CurrentSnapshot)
	}
	if gotMetadata.TargetCommit != "c3" || gotMetadata.LastProcessedCommit != "c3" {
		t.Fatalf("expected target commit to be recorded")
	}
	if gotMetadata.LatestTag != "v0.2.0" || gotMetadata.ModuleVersion != "v0.2.0" || gotMetadata.GitDescribe != "v0.2.0-0-gc3" {
		t.Fatalf("expected activation to promote snapshot descriptor, got %+v", gotMetadata)
	}
	if len(gotMetadata.SnapshotLedger) != 1 {
		t.Fatalf("expected snapshot ledger entry")
	}
	if gotIndex.DefaultBranch != ref.Branch {
		t.Fatalf("expected default branch %q, got %q", ref.Branch, gotIndex.DefaultBranch)
	}
	if _, ok := findBranch(gotIndex, ref); !ok {
		t.Fatalf("expected branch index entry")
	}
	if clearedRepoRef.String() != ref.String() || clearedRunID != "run-1" {
		t.Fatalf("expected run_id to be cleared")
	}
}

// TestService_CopyBranch_ValidationErrors verifies copy branch input validation.
func TestService_CopyBranch_ValidationErrors(t *testing.T) {
	t.Parallel()
	service := newUnitService(&stubStorage{}, &stubLedger{})
	if err := service.CopyBranch(context.Background(), CopyBranchRequest{}); err == nil {
		t.Fatalf("expected artifact_id error")
	}
	if err := service.CopyBranch(context.Background(), CopyBranchRequest{
		SourceRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
		TargetRef: core.ArtifactRef{ArtifactID: "other", Branch: "dev"},
	}); err == nil {
		t.Fatalf("expected artifact_id mismatch error")
	}
	if err := service.CopyBranch(context.Background(), CopyBranchRequest{
		SourceRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
		TargetRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
	}); err == nil {
		t.Fatalf("expected identical artifact_ref error")
	}
}

// TestService_CopyBranch_TargetExists verifies copy branch halts when target exists.
func TestService_CopyBranch_TargetExists(t *testing.T) {
	t.Parallel()
	target := core.ArtifactRef{ArtifactID: "repo", Branch: "dev"}
	storage := &stubStorage{
		loadRepoMetadataFn: func(_ context.Context, ref core.ArtifactRef) (core.ArtifactMetadata, bool, error) {
			if ref.String() == target.String() {
				return core.ArtifactMetadata{ArtifactRef: ref}, true, nil
			}
			return core.ArtifactMetadata{}, false, nil
		},
	}
	service := newUnitService(storage, &stubLedger{})
	err := service.CopyBranch(context.Background(), CopyBranchRequest{
		SourceRef: core.ArtifactRef{ArtifactID: "repo", Branch: "main"},
		TargetRef: target,
	})
	if err == nil {
		t.Fatalf("expected target exists error")
	}
}

// TestService_CopyBranch_UnitSuccess verifies non-exact branch copies preserve copied ingest lineage while clearing activation metadata.
func TestService_CopyBranch_UnitSuccess(t *testing.T) {
	t.Parallel()
	source := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	target := core.ArtifactRef{ArtifactID: "repo", Branch: "dev"}
	var gotMetadata core.ArtifactMetadata
	var gotIndex core.ArtifactIndex
	var copySource core.ArtifactRef
	var copyTarget core.ArtifactRef
	storage := &stubStorage{
		loadRepoMetadataFn: func(_ context.Context, ref core.ArtifactRef) (core.ArtifactMetadata, bool, error) {
			switch ref.String() {
			case target.String():
				return core.ArtifactMetadata{}, false, nil
			case source.String():
				return core.ArtifactMetadata{
					ArtifactRef:          source,
					CurrentSnapshot:      4,
					LastProcessedCommit:  "c9",
					TargetCommit:         "c9",
					IngestSnapshot:       4,
					IngestSnapshotLedger: []core.SnapshotEntry{{SnapshotInt: 4, Commit: "c9"}},
					LastStructuralCommit: "c9",
					LastEnrichmentCommit: "c9",
					LatestTag:            "v0.4.0",
				}, true, nil
			default:
				return core.ArtifactMetadata{}, false, nil
			}
		},
		copyBranchFn: func(_ context.Context, src core.ArtifactRef, tgt core.ArtifactRef) error {
			copySource = src
			copyTarget = tgt
			return nil
		},
		upsertRepoMetadataFn: func(_ context.Context, metadata core.ArtifactMetadata) error {
			gotMetadata = metadata
			return nil
		},
		loadRepoIndexFn: func(context.Context, string) (core.ArtifactIndex, bool, error) {
			return core.ArtifactIndex{ArtifactID: source.ArtifactID}, true, nil
		},
		upsertRepoIndexFn: func(_ context.Context, index core.ArtifactIndex) error {
			gotIndex = index
			return nil
		},
	}
	service := newUnitService(storage, &stubLedger{})

	if err := service.CopyBranch(context.Background(), CopyBranchRequest{SourceRef: source, TargetRef: target}); err != nil {
		t.Fatalf("copy branch: %v", err)
	}
	if copySource.String() != source.String() || copyTarget.String() != target.String() {
		t.Fatalf("expected copy branch to be invoked")
	}
	if gotMetadata.ArtifactRef.String() != target.String() {
		t.Fatalf("expected metadata to target ref")
	}
	if gotMetadata.CurrentSnapshot != 0 {
		t.Fatalf("expected copied branch metadata to clear current snapshot, got %d", gotMetadata.CurrentSnapshot)
	}
	if gotMetadata.LastProcessedCommit != "" || gotMetadata.TargetCommit != "" {
		t.Fatalf("expected copied branch metadata to clear commit state, got %+v", gotMetadata)
	}
	if gotMetadata.IngestSnapshot != 4 || gotMetadata.LastStructuralCommit != "c9" {
		t.Fatalf("expected copied branch metadata to preserve ingest lineage, got %+v", gotMetadata)
	}
	if len(gotMetadata.IngestSnapshotLedger) != 1 || gotMetadata.IngestSnapshotLedger[0].Commit != "c9" {
		t.Fatalf("expected copied branch ingest ledger to be preserved, got %+v", gotMetadata.IngestSnapshotLedger)
	}
	if gotIndex.DefaultBranch != target.Branch {
		t.Fatalf("expected default branch to be target branch")
	}
	if _, ok := findBranch(gotIndex, target); !ok {
		t.Fatalf("expected target branch in index")
	}
}

// TestService_CopyBranch_PreserveActivation verifies exact branch copies can retain activation metadata.
func TestService_CopyBranch_PreserveActivation(t *testing.T) {
	t.Parallel()
	source := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	target := core.ArtifactRef{ArtifactID: "repo", Branch: "release"}
	var gotMetadata core.ArtifactMetadata
	storage := &stubStorage{
		loadRepoMetadataFn: func(_ context.Context, ref core.ArtifactRef) (core.ArtifactMetadata, bool, error) {
			switch ref.String() {
			case target.String():
				return core.ArtifactMetadata{}, false, nil
			case source.String():
				return core.ArtifactMetadata{
					ArtifactRef:          source,
					CurrentSnapshot:      4,
					LastProcessedCommit:  "c4",
					TargetCommit:         "c4",
					LastStructuralCommit: "c4",
					IngestSnapshot:       4,
					SnapshotLedger:       []core.SnapshotEntry{{SnapshotInt: 4, Commit: "c4"}},
					IngestSnapshotLedger: []core.SnapshotEntry{{SnapshotInt: 4, Commit: "c4"}},
				}, true, nil
			default:
				return core.ArtifactMetadata{}, false, nil
			}
		},
		copyBranchFn: func(context.Context, core.ArtifactRef, core.ArtifactRef) error {
			return nil
		},
		upsertRepoMetadataFn: func(_ context.Context, metadata core.ArtifactMetadata) error {
			gotMetadata = metadata
			return nil
		},
		loadRepoIndexFn: func(context.Context, string) (core.ArtifactIndex, bool, error) {
			return core.ArtifactIndex{ArtifactID: source.ArtifactID}, true, nil
		},
		upsertRepoIndexFn: func(context.Context, core.ArtifactIndex) error {
			return nil
		},
	}
	service := newUnitService(storage, &stubLedger{})

	if err := service.CopyBranch(context.Background(), CopyBranchRequest{
		SourceRef:          source,
		TargetRef:          target,
		PreserveActivation: true,
	}); err != nil {
		t.Fatalf("copy branch: %v", err)
	}
	if gotMetadata.CurrentSnapshot != 4 || gotMetadata.LastStructuralCommit != "c4" {
		t.Fatalf("expected exact-copy bootstrap to preserve activation metadata, got %+v", gotMetadata)
	}
}

// TestService_DeleteBranch_ValidationError verifies delete branch input validation.
func TestService_DeleteBranch_ValidationError(t *testing.T) {
	t.Parallel()
	service := newUnitService(&stubStorage{}, &stubLedger{})
	if err := service.DeleteBranch(context.Background(), core.ArtifactRef{}); err == nil {
		t.Fatalf("expected artifact_ref error")
	}
}

// TestService_DeleteBranch_NoIndex verifies delete returns nil when no index exists.
func TestService_DeleteBranch_NoIndex(t *testing.T) {
	t.Parallel()
	var deleted core.ArtifactRef
	storage := &stubStorage{
		deleteBranchFn: func(_ context.Context, ref core.ArtifactRef) error {
			deleted = ref
			return nil
		},
		loadRepoIndexFn: func(context.Context, string) (core.ArtifactIndex, bool, error) {
			return core.ArtifactIndex{}, false, nil
		},
	}
	service := newUnitService(storage, &stubLedger{})
	ref := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	if err := service.DeleteBranch(context.Background(), ref); err != nil {
		t.Fatalf("delete branch: %v", err)
	}
	if deleted.String() != ref.String() {
		t.Fatalf("expected delete branch call")
	}
}

// TestService_DeleteBranch_UpdatesIndex verifies delete updates index and default branch.
func TestService_DeleteBranch_UpdatesIndex(t *testing.T) {
	t.Parallel()
	ref := core.ArtifactRef{ArtifactID: "repo", Branch: "dev"}
	remaining := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	var gotIndex core.ArtifactIndex
	storage := &stubStorage{
		deleteBranchFn: func(context.Context, core.ArtifactRef) error {
			return nil
		},
		loadRepoIndexFn: func(context.Context, string) (core.ArtifactIndex, bool, error) {
			return core.ArtifactIndex{
				ArtifactID:    ref.ArtifactID,
				DefaultBranch: ref.Branch,
				Branches: []core.ArtifactIndexBranch{
					{ArtifactRef: ref},
					{ArtifactRef: remaining},
				},
			}, true, nil
		},
		upsertRepoIndexFn: func(_ context.Context, index core.ArtifactIndex) error {
			gotIndex = index
			return nil
		},
	}
	service := newUnitService(storage, &stubLedger{})
	if err := service.DeleteBranch(context.Background(), ref); err != nil {
		t.Fatalf("delete branch: %v", err)
	}
	if gotIndex.DefaultBranch != remaining.Branch {
		t.Fatalf("expected default branch %q, got %q", remaining.Branch, gotIndex.DefaultBranch)
	}
	if _, ok := findBranch(gotIndex, ref); ok {
		t.Fatalf("expected deleted branch to be removed")
	}
}

// TestUpsertSnapshotEntry_VerifiesInsertAndUpdate covers snapshot ledger helper behavior.
func TestUpsertSnapshotEntry_VerifiesInsertAndUpdate(t *testing.T) {
	t.Parallel()
	entries := upsertSnapshotEntry(nil, core.SnapshotEntry{})
	if len(entries) != 0 {
		t.Fatalf("expected empty entries")
	}
	entries = upsertSnapshotEntry(entries, core.SnapshotEntry{SnapshotInt: 1, Commit: "c1"})
	if len(entries) != 1 {
		t.Fatalf("expected snapshot insert")
	}
	entries = upsertSnapshotEntry(entries, core.SnapshotEntry{SnapshotInt: 1, Commit: "c2"})
	if entries[0].Commit != "c2" {
		t.Fatalf("expected snapshot update")
	}
}

// TestUpsertBranchIndex_VerifiesInsertAndUpdate covers branch index helper behavior.
func TestUpsertBranchIndex_VerifiesInsertAndUpdate(t *testing.T) {
	t.Parallel()
	ref := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	now := time.Date(2026, 2, 5, 0, 0, 0, 0, time.UTC)
	index := upsertBranchIndex(core.ArtifactIndex{}, ref, 1, "c1", now)
	if _, ok := findBranch(index, ref); !ok {
		t.Fatalf("expected branch insert")
	}
	index = upsertBranchIndex(index, ref, 2, "c2", now)
	branch, ok := findBranch(index, ref)
	if !ok {
		t.Fatalf("expected branch update")
	}
	if branch.CurrentSnapshot != 2 {
		t.Fatalf("expected snapshot update, got %d", branch.CurrentSnapshot)
	}
}
