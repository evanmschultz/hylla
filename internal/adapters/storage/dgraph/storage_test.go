// Package dgraph provides tests for Dgraph storage helpers.
package dgraph

import "testing"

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
