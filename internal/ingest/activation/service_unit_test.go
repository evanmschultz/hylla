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
	loadRepoMetadataFn   func(context.Context, core.RepoRef) (core.RepoMetadata, bool, error)
	upsertRepoMetadataFn func(context.Context, core.RepoMetadata) error
	loadRepoIndexFn      func(context.Context, string) (core.RepoIndex, bool, error)
	upsertRepoIndexFn    func(context.Context, core.RepoIndex) error
	clearRunIDFn         func(context.Context, core.RepoRef, string) error
	copyBranchFn         func(context.Context, core.RepoRef, core.RepoRef) error
	deleteBranchFn       func(context.Context, core.RepoRef) error
	deleteRepoIndexFn    func(context.Context, string) error
}

// LoadRepoMetadata returns configured repo metadata for unit tests.
func (s *stubStorage) LoadRepoMetadata(ctx context.Context, ref core.RepoRef) (core.RepoMetadata, bool, error) {
	if s.loadRepoMetadataFn != nil {
		return s.loadRepoMetadataFn(ctx, ref)
	}
	return core.RepoMetadata{}, false, nil
}

// UpsertRepoMetadata records repo metadata updates for unit tests.
func (s *stubStorage) UpsertRepoMetadata(ctx context.Context, metadata core.RepoMetadata) error {
	if s.upsertRepoMetadataFn != nil {
		return s.upsertRepoMetadataFn(ctx, metadata)
	}
	return nil
}

// LoadRepoIndex returns configured repo index data for unit tests.
func (s *stubStorage) LoadRepoIndex(ctx context.Context, repoID string) (core.RepoIndex, bool, error) {
	if s.loadRepoIndexFn != nil {
		return s.loadRepoIndexFn(ctx, repoID)
	}
	return core.RepoIndex{}, false, nil
}

// UpsertRepoIndex records repo index updates for unit tests.
func (s *stubStorage) UpsertRepoIndex(ctx context.Context, index core.RepoIndex) error {
	if s.upsertRepoIndexFn != nil {
		return s.upsertRepoIndexFn(ctx, index)
	}
	return nil
}

// ClearRunID records run_id clears for unit tests.
func (s *stubStorage) ClearRunID(ctx context.Context, ref core.RepoRef, runID string) error {
	if s.clearRunIDFn != nil {
		return s.clearRunIDFn(ctx, ref, runID)
	}
	return nil
}

// CopyBranch records branch copy requests for unit tests.
func (s *stubStorage) CopyBranch(ctx context.Context, source core.RepoRef, target core.RepoRef) error {
	if s.copyBranchFn != nil {
		return s.copyBranchFn(ctx, source, target)
	}
	return nil
}

// DeleteBranch records branch delete requests for unit tests.
func (s *stubStorage) DeleteBranch(ctx context.Context, ref core.RepoRef) error {
	if s.deleteBranchFn != nil {
		return s.deleteBranchFn(ctx, ref)
	}
	return nil
}

// DeleteRepoIndex records repo index deletions for unit tests.
func (s *stubStorage) DeleteRepoIndex(ctx context.Context, repoID string) error {
	if s.deleteRepoIndexFn != nil {
		return s.deleteRepoIndexFn(ctx, repoID)
	}
	return nil
}

// stubLedger implements activation ledger dependencies for unit tests.
type stubLedger struct {
	ports.LedgerPort
	listTasksFn func(context.Context, core.RepoRef, int64, []core.IngestTaskStatus) ([]core.IngestTask, error)
}

// ListTasks returns configured task lists for unit tests.
func (l *stubLedger) ListTasks(ctx context.Context, ref core.RepoRef, versionStart int64, statuses []core.IngestTaskStatus) ([]core.IngestTask, error) {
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
		t.Fatalf("expected repo_ref error")
	}
	if err := service.Activate(ctx, ActivateRequest{RepoRef: core.RepoRef{RepoID: "repo", Branch: "main"}}); err == nil {
		t.Fatalf("expected version_start error")
	}
	if err := service.Activate(ctx, ActivateRequest{RepoRef: core.RepoRef{RepoID: "repo", Branch: "main"}, VersionStart: 1}); err == nil {
		t.Fatalf("expected target_commit error")
	}
}

// TestService_Activate_PendingTasksUnit verifies activation blocks on pending tasks.
func TestService_Activate_PendingTasksUnit(t *testing.T) {
	t.Parallel()
	ledger := &stubLedger{
		listTasksFn: func(context.Context, core.RepoRef, int64, []core.IngestTaskStatus) ([]core.IngestTask, error) {
			return []core.IngestTask{{Status: core.IngestTaskPending}}, nil
		},
	}
	service := newUnitService(&stubStorage{}, ledger)
	err := service.Activate(context.Background(), ActivateRequest{
		RepoRef:      core.RepoRef{RepoID: "repo", Branch: "main"},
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
		loadRepoMetadataFn: func(context.Context, core.RepoRef) (core.RepoMetadata, bool, error) {
			return core.RepoMetadata{CurrentSnapshot: 5}, true, nil
		},
	}
	ledger := &stubLedger{
		listTasksFn: func(context.Context, core.RepoRef, int64, []core.IngestTaskStatus) ([]core.IngestTask, error) {
			return nil, nil
		},
	}
	service := newUnitService(storage, ledger)
	err := service.Activate(context.Background(), ActivateRequest{
		RepoRef:      core.RepoRef{RepoID: "repo", Branch: "main"},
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
	ref := core.RepoRef{RepoID: "example.com/repo", Branch: "main"}
	now := time.Date(2026, 2, 5, 0, 0, 0, 0, time.UTC)
	var gotMetadata core.RepoMetadata
	var gotIndex core.RepoIndex
	var clearedRepoRef core.RepoRef
	var clearedRunID string
	storage := &stubStorage{
		loadRepoMetadataFn: func(context.Context, core.RepoRef) (core.RepoMetadata, bool, error) {
			return core.RepoMetadata{RepoRef: ref}, true, nil
		},
		upsertRepoMetadataFn: func(_ context.Context, metadata core.RepoMetadata) error {
			gotMetadata = metadata
			return nil
		},
		loadRepoIndexFn: func(context.Context, string) (core.RepoIndex, bool, error) {
			return core.RepoIndex{RepoID: ref.RepoID}, true, nil
		},
		upsertRepoIndexFn: func(_ context.Context, index core.RepoIndex) error {
			gotIndex = index
			return nil
		},
		clearRunIDFn: func(_ context.Context, repoRef core.RepoRef, runID string) error {
			clearedRepoRef = repoRef
			clearedRunID = runID
			return nil
		},
	}
	ledger := &stubLedger{
		listTasksFn: func(context.Context, core.RepoRef, int64, []core.IngestTaskStatus) ([]core.IngestTask, error) {
			return nil, nil
		},
	}
	service := newUnitService(storage, ledger)

	if err := service.Activate(context.Background(), ActivateRequest{
		RepoRef:      ref,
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
		t.Fatalf("expected repo_id error")
	}
	if err := service.CopyBranch(context.Background(), CopyBranchRequest{
		SourceRef: core.RepoRef{RepoID: "repo", Branch: "main"},
		TargetRef: core.RepoRef{RepoID: "other", Branch: "dev"},
	}); err == nil {
		t.Fatalf("expected repo_id mismatch error")
	}
	if err := service.CopyBranch(context.Background(), CopyBranchRequest{
		SourceRef: core.RepoRef{RepoID: "repo", Branch: "main"},
		TargetRef: core.RepoRef{RepoID: "repo", Branch: "main"},
	}); err == nil {
		t.Fatalf("expected identical repo_ref error")
	}
}

// TestService_CopyBranch_TargetExists verifies copy branch halts when target exists.
func TestService_CopyBranch_TargetExists(t *testing.T) {
	t.Parallel()
	target := core.RepoRef{RepoID: "repo", Branch: "dev"}
	storage := &stubStorage{
		loadRepoMetadataFn: func(_ context.Context, ref core.RepoRef) (core.RepoMetadata, bool, error) {
			if ref.String() == target.String() {
				return core.RepoMetadata{RepoRef: ref}, true, nil
			}
			return core.RepoMetadata{}, false, nil
		},
	}
	service := newUnitService(storage, &stubLedger{})
	err := service.CopyBranch(context.Background(), CopyBranchRequest{
		SourceRef: core.RepoRef{RepoID: "repo", Branch: "main"},
		TargetRef: target,
	})
	if err == nil {
		t.Fatalf("expected target exists error")
	}
}

// TestService_CopyBranch_UnitSuccess verifies branch copy writes metadata and index updates.
func TestService_CopyBranch_UnitSuccess(t *testing.T) {
	t.Parallel()
	source := core.RepoRef{RepoID: "repo", Branch: "main"}
	target := core.RepoRef{RepoID: "repo", Branch: "dev"}
	var gotMetadata core.RepoMetadata
	var gotIndex core.RepoIndex
	var copySource core.RepoRef
	var copyTarget core.RepoRef
	storage := &stubStorage{
		loadRepoMetadataFn: func(_ context.Context, ref core.RepoRef) (core.RepoMetadata, bool, error) {
			switch ref.String() {
			case target.String():
				return core.RepoMetadata{}, false, nil
			case source.String():
				return core.RepoMetadata{RepoRef: source, CurrentSnapshot: 4, LastProcessedCommit: "c9"}, true, nil
			default:
				return core.RepoMetadata{}, false, nil
			}
		},
		copyBranchFn: func(_ context.Context, src core.RepoRef, tgt core.RepoRef) error {
			copySource = src
			copyTarget = tgt
			return nil
		},
		upsertRepoMetadataFn: func(_ context.Context, metadata core.RepoMetadata) error {
			gotMetadata = metadata
			return nil
		},
		loadRepoIndexFn: func(context.Context, string) (core.RepoIndex, bool, error) {
			return core.RepoIndex{RepoID: source.RepoID}, true, nil
		},
		upsertRepoIndexFn: func(_ context.Context, index core.RepoIndex) error {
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
	if gotMetadata.RepoRef.String() != target.String() {
		t.Fatalf("expected metadata to target ref")
	}
	if gotIndex.DefaultBranch != target.Branch {
		t.Fatalf("expected default branch to be target branch")
	}
	if _, ok := findBranch(gotIndex, target); !ok {
		t.Fatalf("expected target branch in index")
	}
}

// TestService_DeleteBranch_ValidationError verifies delete branch input validation.
func TestService_DeleteBranch_ValidationError(t *testing.T) {
	t.Parallel()
	service := newUnitService(&stubStorage{}, &stubLedger{})
	if err := service.DeleteBranch(context.Background(), core.RepoRef{}); err == nil {
		t.Fatalf("expected repo_ref error")
	}
}

// TestService_DeleteBranch_NoIndex verifies delete returns nil when no index exists.
func TestService_DeleteBranch_NoIndex(t *testing.T) {
	t.Parallel()
	var deleted core.RepoRef
	storage := &stubStorage{
		deleteBranchFn: func(_ context.Context, ref core.RepoRef) error {
			deleted = ref
			return nil
		},
		loadRepoIndexFn: func(context.Context, string) (core.RepoIndex, bool, error) {
			return core.RepoIndex{}, false, nil
		},
	}
	service := newUnitService(storage, &stubLedger{})
	ref := core.RepoRef{RepoID: "repo", Branch: "main"}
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
	ref := core.RepoRef{RepoID: "repo", Branch: "dev"}
	remaining := core.RepoRef{RepoID: "repo", Branch: "main"}
	var gotIndex core.RepoIndex
	storage := &stubStorage{
		deleteBranchFn: func(context.Context, core.RepoRef) error {
			return nil
		},
		loadRepoIndexFn: func(context.Context, string) (core.RepoIndex, bool, error) {
			return core.RepoIndex{
				RepoID:        ref.RepoID,
				DefaultBranch: ref.Branch,
				Branches: []core.RepoIndexBranch{
					{RepoRef: ref},
					{RepoRef: remaining},
				},
			}, true, nil
		},
		upsertRepoIndexFn: func(_ context.Context, index core.RepoIndex) error {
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
	entries = upsertSnapshotEntry(entries, core.SnapshotEntry{VersionInt: 1, Commit: "c1"})
	if len(entries) != 1 {
		t.Fatalf("expected snapshot insert")
	}
	entries = upsertSnapshotEntry(entries, core.SnapshotEntry{VersionInt: 1, Commit: "c2"})
	if entries[0].Commit != "c2" {
		t.Fatalf("expected snapshot update")
	}
}

// TestUpsertBranchIndex_VerifiesInsertAndUpdate covers branch index helper behavior.
func TestUpsertBranchIndex_VerifiesInsertAndUpdate(t *testing.T) {
	t.Parallel()
	ref := core.RepoRef{RepoID: "repo", Branch: "main"}
	now := time.Date(2026, 2, 5, 0, 0, 0, 0, time.UTC)
	index := upsertBranchIndex(core.RepoIndex{}, ref, 1, "c1", now)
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
