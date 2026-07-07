package dgraph

import (
	"context"
	"errors"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// TestReadArtifact_ClosedGuardFiresFirst locks AC A2: checkOpen is the FIRST
// executable line of ReadArtifact. A closed adapter with an intentionally
// invalid ref (empty ArtifactID that would normally trigger validation) must
// return errClosed, proving the guard executes before any validation logic.
func TestReadArtifact_ClosedGuardFiresFirst(t *testing.T) {
	t.Parallel()

	a := &Adapter{}
	a.closed.Store(true)

	// Intentionally invalid: empty ArtifactID would fail validation if run first.
	got, err := a.ReadArtifact(context.Background(), core.ArtifactRef{})
	if !errors.Is(err, errClosed) {
		t.Fatalf("expected errClosed on closed adapter, got %v", err)
	}
	if got != (ports.ArtifactMeta{}) {
		t.Fatalf("expected zero-value ArtifactMeta on closed guard, got %#v", got)
	}
}

// TestReadArtifact_NilReceiver_ReturnsErrClosed verifies the nil-receiver path
// propagates through ReadArtifact without panicking. Mirrors the pattern in
// TestReadNode_NilReceiverReturnsClosed.
func TestReadArtifact_NilReceiver_ReturnsErrClosed(t *testing.T) {
	t.Parallel()

	var a *Adapter
	got, err := a.ReadArtifact(context.Background(), core.ArtifactRef{ArtifactID: "art", Branch: "main"})
	if !errors.Is(err, errClosed) {
		t.Fatalf("expected errClosed on nil receiver, got %v", err)
	}
	if got != (ports.ArtifactMeta{}) {
		t.Fatalf("expected zero-value ArtifactMeta on nil receiver, got %#v", got)
	}
}

// TestReadArtifact_ValidationMatrix locks the fail-loud invariants for both
// empty ArtifactID and empty Branch. An open adapter with no live client is
// used; validation must short-circuit before any txn work so that the nil
// client does not panic.
func TestReadArtifact_ValidationMatrix(t *testing.T) {
	t.Parallel()

	cases := []struct {
		name    string
		ref     core.ArtifactRef
		wantSub string
		wantPfx string
	}{
		{
			name:    "empty ArtifactID",
			ref:     core.ArtifactRef{ArtifactID: "", Branch: "main"},
			wantSub: "ArtifactID must be non-empty",
			wantPfx: "dgraph: ReadArtifact: validate:",
		},
		{
			name:    "empty Branch",
			ref:     core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: ""},
			wantSub: "Branch must be non-empty",
			wantPfx: "dgraph: ReadArtifact: validate:",
		},
	}

	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()

			a := &Adapter{} // open, nil client; validation must short-circuit
			got, err := a.ReadArtifact(context.Background(), c.ref)
			if err == nil {
				t.Fatalf("expected validation error, got nil")
			}
			if !strings.Contains(err.Error(), c.wantPfx) {
				t.Fatalf("expected error wrapped with %q, got %q", c.wantPfx, err.Error())
			}
			if !strings.Contains(err.Error(), c.wantSub) {
				t.Fatalf("expected error to contain %q, got %q", c.wantSub, err.Error())
			}
			if got != (ports.ArtifactMeta{}) {
				t.Fatalf("expected zero-value ArtifactMeta on validation failure, got %#v", got)
			}
		})
	}
}

// TestReadArtifact_NilClient_FailsLoud verifies that an open Adapter with
// nil client returns a structured error wrapping errClientNotInitialized rather
// than panicking. The ref is fully valid so validation passes; the nil-client
// guard fires before the NewReadOnlyTxn call. Symmetric with TestReadNode's
// equivalent test.
func TestReadArtifact_NilClient_FailsLoud(t *testing.T) {
	t.Parallel()

	a := &Adapter{} // open, nil client
	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}

	got, err := a.ReadArtifact(context.Background(), ref)
	if err == nil {
		t.Fatal("expected error from ReadArtifact against nil client, got nil")
	}
	if !errors.Is(err, errClientNotInitialized) {
		t.Fatalf("expected errors.Is(err, errClientNotInitialized); got %v", err)
	}
	if !strings.Contains(err.Error(), "dgraph: ReadArtifact:") {
		t.Fatalf("expected error wrapped with %q, got %q", "dgraph: ReadArtifact:", err.Error())
	}
	if got != (ports.ArtifactMeta{}) {
		t.Fatalf("expected zero-value ArtifactMeta on nil-client failure, got %#v", got)
	}
}

// TestReadArtifact_FakeTxn_MissReturnsSentinel verifies AC A4: when the DGraph
// query returns zero rows, ReadArtifact returns an error where
// errors.Is(err, ports.ErrArtifactNotFound) succeeds — never (ArtifactMeta{}, nil).
// Uses readTxnFactory to inject a fake read-only txn (same hook approach as
// txnFactory for the write side). The fakeTxn type from node_test.go is
// reused since both files are in the same package.
func TestReadArtifact_FakeTxn_MissReturnsSentinel(t *testing.T) {
	t.Parallel()

	fake := &fakeTxn{queryJSON: []byte(`{"rows":[]}`)}
	a := &Adapter{
		readTxnFactory: func() dgraphTxn { return fake },
	}

	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	got, err := a.ReadArtifact(context.Background(), ref)
	if err == nil {
		t.Fatal("expected ErrArtifactNotFound shape, got nil")
	}
	if !errors.Is(err, ports.ErrArtifactNotFound) {
		t.Fatalf("expected errors.Is(err, ports.ErrArtifactNotFound); got %v", err)
	}
	if got != (ports.ArtifactMeta{}) {
		t.Fatalf("expected zero-value ArtifactMeta on miss, got %#v", got)
	}
}

// TestReadArtifact_FakeTxn_PopulatedRow_DecodesArtifactMeta verifies that a
// populated DGraph row decodes into the correct ports.ArtifactMeta fields,
// including RFC3339 IngestTimestamp parse and the artifact_description →
// Description mapping.
func TestReadArtifact_FakeTxn_PopulatedRow_DecodesArtifactMeta(t *testing.T) {
	t.Parallel()

	const tsStr = "2026-05-21T12:00:00Z"
	wantTime, err := time.Parse("2006-01-02T15:04:05Z07:00", tsStr)
	if err != nil {
		t.Fatalf("test setup: parse timestamp: %v", err)
	}

	rowJSON := `{"rows":[{
		"source_url":"https://github.com/example/repo.git",
		"ingest_timestamp":"` + tsStr + `",
		"content_hash":"abc123",
		"artifact_description":"a test artifact"
	}]}`

	fake := &fakeTxn{queryJSON: []byte(rowJSON)}
	a := &Adapter{
		readTxnFactory: func() dgraphTxn { return fake },
	}

	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	got, err := a.ReadArtifact(context.Background(), ref)
	if err != nil {
		t.Fatalf("ReadArtifact returned %v, want nil", err)
	}
	if got.SourceURL != "https://github.com/example/repo.git" {
		t.Errorf("SourceURL = %q, want %q", got.SourceURL, "https://github.com/example/repo.git")
	}
	if got.ContentHash != "abc123" {
		t.Errorf("ContentHash = %q, want %q", got.ContentHash, "abc123")
	}
	if got.Description != "a test artifact" {
		t.Errorf("Description = %q, want %q", got.Description, "a test artifact")
	}
	if !got.IngestTimestamp.Equal(wantTime) {
		t.Errorf("IngestTimestamp = %v, want %v", got.IngestTimestamp, wantTime)
	}

	// Discard must be called exactly once (deferred on the read txn).
	if fake.discardCalls != 1 {
		t.Errorf("expected 1 Discard call, got %d", fake.discardCalls)
	}
}

// TestReadArtifact_FakeTxn_EmptyTimestamp_SetsZeroTime verifies that an absent
// or empty ingest_timestamp decodes to the zero time.Time (not a parse error).
// UpsertArtifact uses omitempty on IngestTimestamp so some rows may lack it.
func TestReadArtifact_FakeTxn_EmptyTimestamp_SetsZeroTime(t *testing.T) {
	t.Parallel()

	rowJSON := `{"rows":[{
		"source_url":"https://github.com/example/repo.git",
		"content_hash":"hash"
	}]}`

	fake := &fakeTxn{queryJSON: []byte(rowJSON)}
	a := &Adapter{
		readTxnFactory: func() dgraphTxn { return fake },
	}

	ref := core.ArtifactRef{ArtifactID: "art", Branch: "main"}
	got, err := a.ReadArtifact(context.Background(), ref)
	if err != nil {
		t.Fatalf("ReadArtifact returned %v, want nil", err)
	}
	if !got.IngestTimestamp.IsZero() {
		t.Errorf("IngestTimestamp = %v, want zero time", got.IngestTimestamp)
	}
}

// TestReadArtifact_FakeTxn_QueryError_WrapsAsQuery verifies transport-layer
// failure from NewReadOnlyTxn.QueryWithVars surfaces wrapped under
// `dgraph: ReadArtifact: query:`.
func TestReadArtifact_FakeTxn_QueryError_WrapsAsQuery(t *testing.T) {
	t.Parallel()

	fake := &fakeTxn{queryErr: errors.New("transport gone")}
	a := &Adapter{
		readTxnFactory: func() dgraphTxn { return fake },
	}

	ref := core.ArtifactRef{ArtifactID: "art", Branch: "main"}
	_, err := a.ReadArtifact(context.Background(), ref)
	if err == nil {
		t.Fatal("expected query error, got nil")
	}
	if !strings.Contains(err.Error(), "dgraph: ReadArtifact: query:") {
		t.Fatalf("expected wrap %q, got %q", "dgraph: ReadArtifact: query:", err.Error())
	}
	if !strings.Contains(err.Error(), "transport gone") {
		t.Fatalf("expected underlying error preserved, got %q", err.Error())
	}
}

// TestReadArtifact_FakeTxn_MalformedJSON_WrapsAsDecode verifies that malformed
// JSON from DGraph surfaces wrapped under `dgraph: ReadArtifact: decode:`.
func TestReadArtifact_FakeTxn_MalformedJSON_WrapsAsDecode(t *testing.T) {
	t.Parallel()

	fake := &fakeTxn{queryJSON: []byte(`{not json`)}
	a := &Adapter{
		readTxnFactory: func() dgraphTxn { return fake },
	}

	ref := core.ArtifactRef{ArtifactID: "art", Branch: "main"}
	_, err := a.ReadArtifact(context.Background(), ref)
	if err == nil {
		t.Fatal("expected decode error, got nil")
	}
	if !strings.Contains(err.Error(), "dgraph: ReadArtifact: decode:") {
		t.Fatalf("expected wrap %q, got %q", "dgraph: ReadArtifact: decode:", err.Error())
	}
}

// TestReadArtifact_DQLContainsArtifactAndBranchAndTypeFilter locks AC A3:
// the DQL query MUST contain eq(artifact_id, $aid), eq(branch, $br), AND
// type(Artifact) — all server-side, no client-side post-filter. Uses a
// recording variant of fakeTxn (dqlRecordingTxn from edge_test.go).
func TestReadArtifact_DQLContainsArtifactAndBranchAndTypeFilter(t *testing.T) {
	t.Parallel()

	recorder := &dqlRecordingTxn{queryJSON: []byte(`{"rows":[]}`)}
	a := &Adapter{
		readTxnFactory: func() dgraphTxn { return recorder },
	}

	ref := core.ArtifactRef{
		ArtifactID: "github.com/example/repo",
		Branch:     "feature-x",
	}
	_, _ = a.ReadArtifact(context.Background(), ref)

	if len(recorder.queries) == 0 {
		t.Fatal("no DQL queries recorded — ReadArtifact did not call QueryWithVars")
	}
	q := recorder.queries[0]
	if !strings.Contains(q, "eq(artifact_id") {
		t.Errorf("DQL missing artifact_id filter clause: %s", q)
	}
	if !strings.Contains(q, "eq(branch") {
		t.Errorf("DQL missing branch filter clause: %s", q)
	}
	if !strings.Contains(q, "type(Artifact)") {
		t.Errorf("DQL missing type(Artifact) filter: %s", q)
	}

	// Bound variables must carry the caller's ref values.
	if len(recorder.vars) == 0 {
		t.Fatal("no QueryWithVars vars recorded")
	}
	vars := recorder.vars[0]
	if vars["$aid"] != "github.com/example/repo" {
		t.Errorf("vars[$aid] = %q, want %q", vars["$aid"], "github.com/example/repo")
	}
	if vars["$br"] != "feature-x" {
		t.Errorf("vars[$br] = %q, want %q", vars["$br"], "feature-x")
	}
}
