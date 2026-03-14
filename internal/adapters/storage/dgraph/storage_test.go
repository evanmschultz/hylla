// Package dgraph provides tests for Dgraph storage helpers.
package dgraph

import (
	"context"
	"sync"
	"testing"
	"time"
)

// schemaSetterFunc adapts a function to SchemaSetter for storage tests.
type schemaSetterFunc func(ctx context.Context, schema string) error

// SetSchema invokes the wrapped schema-setter function.
func (f schemaSetterFunc) SetSchema(ctx context.Context, schema string) error {
	return f(ctx, schema)
}

// TestPreviousSnapshotFromLedger_PicksLargestBelowCurrent verifies prior snapshots come from ingest ledger entries.
func TestPreviousSnapshotFromLedger_PicksLargestBelowCurrent(t *testing.T) {
	t.Parallel()
	raw := `[{"version_int":1,"commit":"a"},{"version_int":3,"commit":"b"},{"version_int":7,"commit":"c"}]`
	got, err := previousSnapshotFromLedger(8, 0, raw)
	if err != nil {
		t.Fatalf("previousSnapshotFromLedger: %v", err)
	}
	if got != 7 {
		t.Fatalf("previousSnapshotFromLedger() = %d, want %d", got, 7)
	}
}

// TestPreviousSnapshotFromLedger_FallsBackCurrent verifies current snapshot fallback when ledger is empty.
func TestPreviousSnapshotFromLedger_FallsBackCurrent(t *testing.T) {
	t.Parallel()
	got, err := previousSnapshotFromLedger(9, 6, "")
	if err != nil {
		t.Fatalf("previousSnapshotFromLedger: %v", err)
	}
	if got != 6 {
		t.Fatalf("previousSnapshotFromLedger() = %d, want %d", got, 6)
	}
}

// TestPreviousSnapshotFromLedger_InvalidJSON verifies malformed ledgers fail fast.
func TestPreviousSnapshotFromLedger_InvalidJSON(t *testing.T) {
	t.Parallel()
	if _, err := previousSnapshotFromLedger(4, 0, "{"); err == nil {
		t.Fatalf("expected parse error for malformed ledger")
	}
}

// TestStorage_InstallSchema_SerializesConcurrentCalls verifies concurrent callers share one schema alter.
func TestStorage_InstallSchema_SerializesConcurrentCalls(t *testing.T) {
	t.Parallel()

	var (
		mu    sync.Mutex
		calls int
	)
	storage := &Storage{
		schema: "type Example {}",
	}
	storage.schemaSetter = schemaSetterFunc(func(ctx context.Context, schema string) error {
		mu.Lock()
		calls++
		mu.Unlock()
		time.Sleep(25 * time.Millisecond)
		return nil
	})

	const workers = 8
	errs := make(chan error, workers)
	var wg sync.WaitGroup
	wg.Add(workers)
	for i := 0; i < workers; i++ {
		go func() {
			defer wg.Done()
			errs <- storage.InstallSchema(context.Background())
		}()
	}
	wg.Wait()
	close(errs)

	for err := range errs {
		if err != nil {
			t.Fatalf("InstallSchema: %v", err)
		}
	}
	mu.Lock()
	gotCalls := calls
	mu.Unlock()
	if gotCalls != 1 {
		t.Fatalf("schema setter calls = %d, want 1", gotCalls)
	}
}

// TestStorage_InstallSchema_CanceledWaiter verifies queued callers stop waiting when their context is canceled.
func TestStorage_InstallSchema_CanceledWaiter(t *testing.T) {
	t.Parallel()

	started := make(chan struct{})
	release := make(chan struct{})
	storage := &Storage{
		schema: "type Example {}",
	}
	storage.schemaSetter = schemaSetterFunc(func(ctx context.Context, schema string) error {
		close(started)
		<-release
		return nil
	})

	firstDone := make(chan error, 1)
	go func() {
		firstDone <- storage.InstallSchema(context.Background())
	}()
	<-started

	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if err := storage.InstallSchema(ctx); err == nil {
		t.Fatalf("expected canceled waiter to return an error")
	}

	close(release)
	if err := <-firstDone; err != nil {
		t.Fatalf("first InstallSchema: %v", err)
	}
}
