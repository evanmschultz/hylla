package dgraph

import (
	"context"
	"encoding/json"
	"strings"
	"testing"
)

// TestAttack_WriteNode_UpsertBindsUID_OnExistingRow is an adversarial attack
// verifying the CRITICAL invariant: when lookupNodeUpsert finds an existing
// row with a uid, WriteNode stamps that uid onto the SetJson payload so DGraph
// performs an IN-PLACE update rather than a fresh blank-node insert. An
// empty-uid or missing "uid" key in the JSON would always insert a new row —
// the Q2 corpus collapse would silently fail. This test locks the upsert
// mechanism (§4.10, §3.1.1) as a permanent regression guard.
func TestAttack_WriteNode_UpsertBindsUID_OnExistingRow(t *testing.T) {
	t.Parallel()

	// Simulate: existing row for (artifact_id, branch, node_id) at version 1,
	// uid = "0x42". Incoming write is at version 1 (same = not a rewind).
	existingUID := "0x42"
	txn := &fakeTxn{
		queryJSON: []byte(`{"rows":[{"uid":"0x42","version_start":1}]}`),
	}
	a := &Adapter{txnFactory: func() dgraphTxn { return txn }}

	err := a.WriteNode(context.Background(), makeValidNode())
	if err != nil {
		t.Fatalf("WriteNode: %v", err)
	}

	if len(txn.mutates) != 1 {
		t.Fatalf("expected 1 Mutate call, got %d", len(txn.mutates))
	}

	// CRITICAL: SetJson MUST carry the existing uid so DGraph updates in place.
	payload := txn.mutates[0].SetJson
	var doc map[string]any
	if err := json.Unmarshal(payload, &doc); err != nil {
		t.Fatalf("unmarshal SetJson: %v", err)
	}
	uid, ok := doc["uid"]
	if !ok {
		t.Fatalf("SetJson payload is missing 'uid' key — DGraph will INSERT a duplicate blank node rather than updating the existing %q row (Q2 collapse broken)", existingUID)
	}
	if uid != existingUID {
		t.Fatalf("SetJson uid = %q, want %q — wrong row targeted or new row created", uid, existingUID)
	}

	// Also assert CommitNow is set (atomicity) and single query ran first.
	if !txn.commitedNowMu {
		t.Error("expected CommitNow=true on Mutate")
	}
	if txn.queryCalls != 1 {
		t.Errorf("expected exactly 1 pre-mutate query, got %d", txn.queryCalls)
	}
}

// TestAttack_WriteNode_FreshInsert_NoUIDInPayload locks the inverse: when
// lookupNodeUpsert finds NO existing row, SetJson must NOT contain a uid key.
// omitempty on an empty string is the mechanism; this test is the regression
// guard for any future refactor that might emit "uid":"" (DGraph rejects it).
func TestAttack_WriteNode_FreshInsert_NoUIDInPayload(t *testing.T) {
	t.Parallel()

	txn := &fakeTxn{queryJSON: []byte(`{"rows":[]}`)}
	a := &Adapter{txnFactory: func() dgraphTxn { return txn }}

	err := a.WriteNode(context.Background(), makeValidNode())
	if err != nil {
		t.Fatalf("WriteNode: %v", err)
	}

	if len(txn.mutates) != 1 {
		t.Fatalf("expected 1 Mutate call, got %d", len(txn.mutates))
	}

	payload := string(txn.mutates[0].SetJson)
	if strings.Contains(payload, `"uid"`) {
		t.Fatalf("fresh-insert SetJson must NOT contain 'uid' key (omitempty required), but payload has: %s", payload)
	}
}

// TestAttack_WriteEdge_UpsertBindsUID_OnExistingRow is the edge-side parallel
// to TestAttack_WriteNode_UpsertBindsUID_OnExistingRow. Confirms that when
// lookupEdgeScope returns an existing uid, WriteEdge stamps that uid onto the
// SetJson payload (in-place update instead of blank-node insert). Lock for
// the §3.1.13 idempotent re-ingest contract on edges.
func TestAttack_WriteEdge_UpsertBindsUID_OnExistingRow(t *testing.T) {
	t.Parallel()

	existingUID := "0xFE"
	queryResp := `{"existing":[{"uid":"0xFE","edge_version_start":1}]}`
	txn := &fakeTxn{
		queryJSON: []byte(queryResp),
	}
	a := &Adapter{txnFactory: func() dgraphTxn { return txn }}

	// makeValidEdge() has Version.Start=1 which equals existing → not a rewind.
	if err := a.WriteEdge(context.Background(), makeValidEdge()); err != nil {
		t.Fatalf("WriteEdge: %v", err)
	}

	if len(txn.mutates) != 1 {
		t.Fatalf("expected 1 Mutate, got %d", len(txn.mutates))
	}

	var doc map[string]any
	if err := json.Unmarshal(txn.mutates[0].SetJson, &doc); err != nil {
		t.Fatalf("unmarshal SetJson: %v", err)
	}
	uid, ok := doc["uid"]
	if !ok {
		t.Fatalf("edge SetJson missing 'uid' key — DGraph will INSERT a duplicate edge row (idempotent re-ingest broken)")
	}
	if uid != existingUID {
		t.Fatalf("edge SetJson uid = %q, want %q", uid, existingUID)
	}
}

// TestAttack_WriteEdge_FreshInsert_NoUIDInPayload confirms that when
// lookupEdgeScope returns no existing row, the edge SetJson has NO "uid" key.
// An empty "uid":"" key causes DGraph to reject the mutation.
func TestAttack_WriteEdge_FreshInsert_NoUIDInPayload(t *testing.T) {
	t.Parallel()

	txn := &fakeTxn{queryJSON: []byte(`{"existing":[]}`)}
	a := &Adapter{txnFactory: func() dgraphTxn { return txn }}

	if err := a.WriteEdge(context.Background(), makeValidEdge()); err != nil {
		t.Fatalf("WriteEdge: %v", err)
	}
	if len(txn.mutates) != 1 {
		t.Fatalf("expected 1 Mutate, got %d", len(txn.mutates))
	}
	payload := string(txn.mutates[0].SetJson)
	if strings.Contains(payload, `"uid"`) {
		t.Fatalf("fresh-insert edge SetJson must NOT contain 'uid' key, but got: %s", payload)
	}
}
