package dgraph

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/dgraph-io/dgo/v250/protos/api"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// makeValidNode returns a NodeCore-valid code.* Node useful as a baseline for
// WriteNode validation-success tests. Tests that need a validation FAILURE
// mutate the returned value to produce the violation. Kept inline rather than
// extracted to a fixtures package so the test file remains self-contained.
func makeValidNode() ports.Node {
	return ports.Node{
		Core: ports.NodeCore{
			ID: "func.Hello",
			ArtifactRef: core.ArtifactRef{
				ArtifactID: "github.com/example/repo",
				Branch:     "main",
			},
			Version: core.Version{Start: 1, End: core.OpenVersionEnd},
			Kind:    "code.Block",
		},
		CodeExt: &ports.CodeNodeExt{
			PackageImportPath: "github.com/example/repo/pkg",
			LanguageID:        "go",
		},
	}
}

// makeValidArtifactMeta returns a populated ArtifactMeta useful as a baseline
// for UpsertArtifact validation-success tests. Caller-facing fields only;
// adapter does not synthesize anything from the value.
func makeValidArtifactMeta() ports.ArtifactMeta {
	return ports.ArtifactMeta{
		SourceURL:       "https://github.com/example/repo.git",
		IngestTimestamp: time.Date(2026, 5, 21, 12, 0, 0, 0, time.UTC),
		ContentHash:     "abc123",
		Description:     "test artifact",
	}
}

// TestWriteNode_ClosedAdapter_ReturnsErrClosedBeforeValidation locks the AC A8
// invariant: checkOpen runs strictly before validation. We craft a node that
// would FAIL NodeCore.Validate (empty Kind) and call WriteNode against a closed
// adapter. The expected outcome is errClosed (NOT the validation error) — which
// is only achievable when the guard executes first. If a future refactor
// reorders the guard below validation, this test fails loudly with the
// validation error instead.
func TestWriteNode_ClosedAdapter_ReturnsErrClosedBeforeValidation(t *testing.T) {
	t.Parallel()

	a := &Adapter{}
	a.closed.Store(true)

	// Invalid node: empty Kind would normally fail NodeCore.Validate.
	bad := ports.Node{
		Core: ports.NodeCore{
			ID:          "func.X",
			ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"},
			Version:     core.Version{Start: 1, End: core.OpenVersionEnd},
			// Kind: "" -> would fail validation if guard did not run first.
		},
	}

	err := a.WriteNode(context.Background(), bad)
	if err == nil {
		t.Fatalf("expected error from closed adapter, got nil")
	}
	if !errors.Is(err, errClosed) {
		t.Fatalf("expected errors.Is(err, errClosed), got %v (guard may run after validation)", err)
	}
}

// TestWriteNode_NilReceiver_ReturnsErrClosed verifies the nil-receiver path
// returns errClosed without panicking. Mirrors the Close / checkOpen nil-safety
// pattern.
func TestWriteNode_NilReceiver_ReturnsErrClosed(t *testing.T) {
	t.Parallel()

	var a *Adapter
	err := a.WriteNode(context.Background(), makeValidNode())
	if !errors.Is(err, errClosed) {
		t.Fatalf("expected errClosed on nil receiver, got %v", err)
	}
}

// TestWriteNode_OpenAdapter_ValidationFailure_WrapsWithDgraphPrefix verifies AC
// A4: when an open adapter receives a node that fails NodeCore.Validate, the
// returned error is wrapped with the "dgraph: WriteNode: validate:" prefix and
// NO mutation is attempted. Empty Kind is the chosen validation violation
// because it is the first invariant NodeCore.Validate checks.
//
// The test runs against an open adapter with no live dgo client (a.client is
// nil). If WriteNode were to reach a txn.Mutate call, the nil pointer would
// panic — the lack of panic plus the wrapped error proves the validation guard
// short-circuits before any client work.
func TestWriteNode_OpenAdapter_ValidationFailure_WrapsWithDgraphPrefix(t *testing.T) {
	t.Parallel()

	a := &Adapter{} // open: closed.Load() == false, client == nil
	bad := makeValidNode()
	bad.Core.Kind = "" // triggers NodeCore.Validate failure

	err := a.WriteNode(context.Background(), bad)
	if err == nil {
		t.Fatal("expected validation error, got nil")
	}
	if !strings.Contains(err.Error(), "dgraph: WriteNode: validate:") {
		t.Fatalf("expected error to be wrapped with %q, got %q", "dgraph: WriteNode: validate:", err.Error())
	}
	// The underlying NodeCore.Validate message must remain inspectable through
	// errors.Unwrap chain (we used %w in the wrap).
	if !strings.Contains(err.Error(), "Kind must be non-empty") {
		t.Fatalf("expected wrap to preserve underlying validation message, got %q", err.Error())
	}
}

// TestWriteNode_OpenAdapter_ValidNode_RequiresIntegration documents the live
// mutation path: a valid node hitting an open adapter with no live conn would
// reach the txn.NewTxn() call and crash on a nil dgo.Dgraph client. Per AC A9
// we skip this path unless HYLLA_INTEGRATION=1 is set, signaling the caller
// has provisioned a real DGraph (e.g. via testcontainers in droplet 11_6).
func TestWriteNode_OpenAdapter_ValidNode_RequiresIntegration(t *testing.T) {
	t.Parallel()

	if os.Getenv("HYLLA_INTEGRATION") != "1" {
		t.Skip("HYLLA_INTEGRATION!=1 — live DGraph mutation paths gated to integration runs (droplet_11_6)")
	}
	// Integration body intentionally absent here; droplet_11_6 owns the
	// testcontainers-driven live test. The skip above keeps the test
	// well-formed and recorded as part of the package.
}

// TestUpsertArtifact_ClosedAdapter_ReturnsErrClosedBeforeValidation mirrors the
// WriteNode guard-before-validate invariant for UpsertArtifact. An empty
// ArtifactID would normally trigger the adapter's "ArtifactID must be non-empty"
// validation; calling against a closed adapter must observe errClosed instead,
// proving checkOpen runs first.
func TestUpsertArtifact_ClosedAdapter_ReturnsErrClosedBeforeValidation(t *testing.T) {
	t.Parallel()

	a := &Adapter{}
	a.closed.Store(true)

	// Empty ArtifactID would normally fail validation.
	ref := core.ArtifactRef{ArtifactID: "", Branch: "main"}

	err := a.UpsertArtifact(context.Background(), ref, makeValidArtifactMeta())
	if err == nil {
		t.Fatal("expected error from closed adapter, got nil")
	}
	if !errors.Is(err, errClosed) {
		t.Fatalf("expected errors.Is(err, errClosed), got %v (guard may run after validation)", err)
	}
}

// TestUpsertArtifact_NilReceiver_ReturnsErrClosed verifies nil-safe defer-Close
// semantics carry through UpsertArtifact as well.
func TestUpsertArtifact_NilReceiver_ReturnsErrClosed(t *testing.T) {
	t.Parallel()

	var a *Adapter
	err := a.UpsertArtifact(
		context.Background(),
		core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"},
		makeValidArtifactMeta(),
	)
	if !errors.Is(err, errClosed) {
		t.Fatalf("expected errClosed on nil receiver, got %v", err)
	}
}

// TestUpsertArtifact_OpenAdapter_EmptyArtifactID_WrapsValidation verifies AC A7:
// an open adapter rejects an empty ArtifactID with a wrapped validation error
// before issuing any DGraph work. The error must carry the
// "dgraph: UpsertArtifact:" prefix to align with the WriteNode wrap shape.
//
// The test runs against an adapter with nil client; if validation did not
// short-circuit we would crash on the nil dgo.Dgraph dereference.
func TestUpsertArtifact_OpenAdapter_EmptyArtifactID_WrapsValidation(t *testing.T) {
	t.Parallel()

	a := &Adapter{} // open, nil client

	err := a.UpsertArtifact(
		context.Background(),
		core.ArtifactRef{ArtifactID: "", Branch: "main"},
		makeValidArtifactMeta(),
	)
	if err == nil {
		t.Fatal("expected validation error, got nil")
	}
	if !strings.Contains(err.Error(), "dgraph: UpsertArtifact:") {
		t.Fatalf("expected error wrap %q, got %q", "dgraph: UpsertArtifact:", err.Error())
	}
	if !strings.Contains(err.Error(), "ArtifactID must be non-empty") {
		t.Fatalf("expected wrap to preserve underlying validation message, got %q", err.Error())
	}
}

// TestUpsertArtifact_OpenAdapter_ValidRef_RequiresIntegration documents the
// live upsert path under AC A9. Skipped without HYLLA_INTEGRATION=1; droplet
// 11_6 owns the testcontainers verification.
func TestUpsertArtifact_OpenAdapter_ValidRef_RequiresIntegration(t *testing.T) {
	t.Parallel()

	if os.Getenv("HYLLA_INTEGRATION") != "1" {
		t.Skip("HYLLA_INTEGRATION!=1 — live DGraph upsert path gated to integration runs (droplet_11_6)")
	}
}

// TestWriteNode_NilClient_FailsLoud verifies the nil-client guard in WriteNode:
// a zero-value *Adapter{} — open (not closed), valid input that passes
// NodeCore.Validate — must return an error wrapping errClientNotInitialized
// rather than panicking on a.newTxn() which would nil-deref a.client.
//
// The guard fires AFTER checkOpen and AFTER validation, so both must succeed
// first; the nil-client check is the third executed line per the SPEC §2.10
// fail-loud ordering invariant.
func TestWriteNode_NilClient_FailsLoud(t *testing.T) {
	t.Parallel()

	a := &Adapter{} // open, nil client, nil txnFactory
	err := a.WriteNode(context.Background(), makeValidNode())
	if err == nil {
		t.Fatal("expected error from WriteNode against nil client, got nil")
	}
	if !errors.Is(err, errClientNotInitialized) {
		t.Fatalf("expected errors.Is(err, errClientNotInitialized); got %v", err)
	}
	if !strings.Contains(err.Error(), "dgraph: WriteNode:") {
		t.Fatalf("expected error wrapped with %q, got %q", "dgraph: WriteNode:", err.Error())
	}
}

// TestUpsertArtifact_NilClient_FailsLoud verifies the nil-client guard in
// UpsertArtifact: a zero-value *Adapter{} with a valid non-empty ArtifactID
// must return errClientNotInitialized rather than panicking on the underlying
// txn.Do call. Mirror of TestWriteNode_NilClient_FailsLoud for the upsert path.
func TestUpsertArtifact_NilClient_FailsLoud(t *testing.T) {
	t.Parallel()

	a := &Adapter{} // open, nil client, nil txnFactory
	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	err := a.UpsertArtifact(context.Background(), ref, makeValidArtifactMeta())
	if err == nil {
		t.Fatal("expected error from UpsertArtifact against nil client, got nil")
	}
	if !errors.Is(err, errClientNotInitialized) {
		t.Fatalf("expected errors.Is(err, errClientNotInitialized); got %v", err)
	}
	if !strings.Contains(err.Error(), "dgraph: UpsertArtifact:") {
		t.Fatalf("expected error wrapped with %q, got %q", "dgraph: UpsertArtifact:", err.Error())
	}
}

// TestBuildNodeDoc_TableDriven exercises buildNodeDoc across all four Ext
// families plus the no-extension fallback. Each case asserts the projected
// nodeDoc carries the right dgraph.type, the universal predicate values, and
// the kind-specific extension fields. Pure-function coverage so no client,
// no network — directly hits the projection logic the live write path
// depends on.
func TestBuildNodeDoc_TableDriven(t *testing.T) {
	t.Parallel()

	baseCore := ports.NodeCore{
		ID:                       "func.Hello",
		ArtifactRef:              core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"},
		Version:                  core.Version{Start: 3, End: core.OpenVersionEnd},
		Kind:                     "code.Block",
		Summary:                  "summary text",
		Content:                  "content text",
		Docstring:                "docstring text",
		Language:                 "go",
		EnrichmentAlgoProvenance: "embedding@v1",
		EnrichmentAlgoVersion:    "1.0",
		EnrichmentStatus:         "enriched",
		EnrichmentReviewDue:      true,
		CreatedAt:                time.Date(2026, 5, 21, 0, 0, 0, 0, time.UTC),
		UpdatedAt:                time.Date(2026, 5, 21, 1, 0, 0, 0, time.UTC),
	}

	cases := []struct {
		name    string
		node    ports.Node
		assert  func(t *testing.T, d nodeDoc)
		wantDoc func() nodeDoc
	}{
		{
			name: "code extension populated",
			node: ports.Node{
				Core:    baseCore,
				CodeExt: &ports.CodeNodeExt{PackageImportPath: "github.com/example/repo/pkg", LanguageID: "go"},
			},
			assert: func(t *testing.T, d nodeDoc) {
				t.Helper()
				if d.PackageImportPath != "github.com/example/repo/pkg" {
					t.Errorf("PackageImportPath = %q", d.PackageImportPath)
				}
				if d.LanguageID != "go" {
					t.Errorf("LanguageID = %q", d.LanguageID)
				}
			},
		},
		{
			name: "doc extension populated",
			node: ports.Node{
				Core:   ports.NodeCore{ID: "h1", ArtifactRef: core.ArtifactRef{ArtifactID: "a"}, Kind: "doc.Section"},
				DocExt: &ports.DocNodeExt{HeadingLevel: 2},
			},
			assert: func(t *testing.T, d nodeDoc) {
				t.Helper()
				// URI is no longer projected (migrated to FilePath in drop_020).
				// HeadingLevel remains for doc nodes.
				if d.HeadingLevel != 2 {
					t.Errorf("HeadingLevel = %d", d.HeadingLevel)
				}
			},
		},
		{
			name: "concept extension populated",
			node: ports.Node{
				Core:       ports.NodeCore{ID: "c1", ArtifactRef: core.ArtifactRef{ArtifactID: "a"}, Kind: "concept.Concept"},
				ConceptExt: &ports.ConceptNodeExt{Slug: "protein-folding", Domain: "biology/molecular"},
			},
			assert: func(t *testing.T, d nodeDoc) {
				t.Helper()
				if d.Slug != "protein-folding" {
					t.Errorf("Slug = %q", d.Slug)
				}
				if d.Domain != "biology/molecular" {
					t.Errorf("Domain = %q", d.Domain)
				}
			},
		},
		{
			name: "paper extension populated",
			node: ports.Node{
				Core:     ports.NodeCore{ID: "p1", ArtifactRef: core.ArtifactRef{ArtifactID: "a"}, Kind: "paper.Paper"},
				PaperExt: &ports.PaperNodeExt{DOI: "10.1145/3563213", PublicationYear: 2023},
			},
			assert: func(t *testing.T, d nodeDoc) {
				t.Helper()
				if d.DOI != "10.1145/3563213" {
					t.Errorf("DOI = %q", d.DOI)
				}
				if d.PublicationYear != 2023 {
					t.Errorf("PublicationYear = %d", d.PublicationYear)
				}
			},
		},
		{
			name: "no extension carries only universal predicates",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "x1",
					ArtifactRef: core.ArtifactRef{ArtifactID: "a"},
					Kind:        "structural.Pkg",
				},
			},
			assert: func(t *testing.T, d nodeDoc) {
				t.Helper()
				if d.PackageImportPath != "" || d.Slug != "" || d.DOI != "" {
					t.Errorf("unexpected extension field populated: %+v", d)
				}
			},
		},
	}

	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()
			d := buildNodeDoc(c.node)
			if len(d.DType) != 1 || d.DType[0] != "Node" {
				t.Fatalf("DType = %v, want [\"Node\"]", d.DType)
			}
			c.assert(t, d)
		})
	}
}

// TestBuildNodeDoc_LocatorAndSignature_ProjectsPositionAndCodeExt asserts that
// buildNodeDoc correctly projects the drop_020 locator predicates (Position +
// hashes + file path) and code-extension fields (Signature + Visibility).
// Tests both non-nil Position (projects all six byte/line/col fields) and nil
// Position (omits them). Also asserts that URI is NOT projected (removed in
// this droplet).
func TestBuildNodeDoc_LocatorAndSignature_ProjectsPositionAndCodeExt(t *testing.T) {
	t.Parallel()

	// Case 1: Node with non-nil Position, hashes, signature, and visibility.
	n := ports.Node{
		Core: ports.NodeCore{
			ID:          "func.Hello",
			ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"},
			Version:     core.Version{Start: 1, End: core.OpenVersionEnd},
			Kind:        "code.Block",
			Position: &core.Position{
				StartByte: 100,
				EndByte:   150,
				StartLine: 5,
				EndLine:   7,
				StartCol:  10,
				EndCol:    20,
			},
			FilePath:     "internal/pkg/file.go",
			RegionHash:   "abc123def456",
			FileRawHash:  "raw789",
			FileNormHash: "norm789",
		},
		CodeExt: &ports.CodeNodeExt{
			PackageImportPath: "github.com/example/repo/pkg",
			LanguageID:        "go",
			Signature:         "func Hello(x int) string",
			Visibility:        "public",
		},
	}
	doc := buildNodeDoc(n)

	// Assert Position fields are projected as non-nil pointers.
	if doc.StartByte == nil || *doc.StartByte != 100 {
		t.Errorf("StartByte = %v, want non-nil *100", doc.StartByte)
	}
	if doc.EndByte == nil || *doc.EndByte != 150 {
		t.Errorf("EndByte = %v, want non-nil *150", doc.EndByte)
	}
	if doc.StartLine == nil || *doc.StartLine != 5 {
		t.Errorf("StartLine = %v, want non-nil *5", doc.StartLine)
	}
	if doc.EndLine == nil || *doc.EndLine != 7 {
		t.Errorf("EndLine = %v, want non-nil *7", doc.EndLine)
	}
	if doc.StartCol == nil || *doc.StartCol != 10 {
		t.Errorf("StartCol = %v, want non-nil *10", doc.StartCol)
	}
	if doc.EndCol == nil || *doc.EndCol != 20 {
		t.Errorf("EndCol = %v, want non-nil *20", doc.EndCol)
	}

	// Assert file context and hashes are projected.
	if doc.FilePath != "internal/pkg/file.go" {
		t.Errorf("FilePath = %q, want %q", doc.FilePath, "internal/pkg/file.go")
	}
	if doc.RegionHash != "abc123def456" {
		t.Errorf("RegionHash = %q, want %q", doc.RegionHash, "abc123def456")
	}
	if doc.FileRawHash != "raw789" {
		t.Errorf("FileRawHash = %q, want %q", doc.FileRawHash, "raw789")
	}
	if doc.FileNormHash != "norm789" {
		t.Errorf("FileNormHash = %q, want %q", doc.FileNormHash, "norm789")
	}

	// Assert Signature + Visibility are projected from CodeExt.
	if doc.Signature != "func Hello(x int) string" {
		t.Errorf("Signature = %q, want %q", doc.Signature, "func Hello(x int) string")
	}
	if doc.Visibility != "public" {
		t.Errorf("Visibility = %q, want %q", doc.Visibility, "public")
	}

	// JSON round-trip: verify field names and that URI is NOT present.
	raw, err := json.Marshal(doc)
	if err != nil {
		t.Fatalf("json.Marshal: %v", err)
	}
	rawStr := string(raw)

	for _, field := range []string{
		"start_byte", "end_byte", "start_line", "end_line", "start_col", "end_col",
		"file_path", "region_hash", "file_raw_hash", "file_norm_hash", "signature", "visibility",
	} {
		if !strings.Contains(rawStr, `"`+field+`"`) {
			t.Errorf("expected JSON field %q in output: %s", field, raw)
		}
	}
	if strings.Contains(rawStr, `"uri"`) {
		t.Errorf("URI should not be projected in JSON, got: %s", raw)
	}

	// Case 2: Node with nil Position (position fields should be omitted).
	n2 := ports.Node{
		Core: ports.NodeCore{
			ID:          "concept.X",
			ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"},
			Version:     core.Version{Start: 1, End: core.OpenVersionEnd},
			Kind:        "concept.Concept",
			FilePath:    "", // empty when Position is nil
		},
		ConceptExt: &ports.ConceptNodeExt{Slug: "test-concept", Domain: "test/domain"},
	}
	doc2 := buildNodeDoc(n2)

	// Position pointer fields should be nil when Position is nil.
	if doc2.StartByte != nil || doc2.EndByte != nil || doc2.StartLine != nil ||
		doc2.EndLine != nil || doc2.StartCol != nil || doc2.EndCol != nil {
		t.Errorf("Position pointers should be nil when Position is nil: %+v", doc2)
	}

	// FilePath should still be projectable (even if empty in this case).
	if doc2.FilePath != "" {
		t.Errorf("FilePath = %q, want empty", doc2.FilePath)
	}

	// JSON round-trip: verify position fields are omitted (omitempty).
	raw2, err := json.Marshal(doc2)
	if err != nil {
		t.Fatalf("json.Marshal: %v", err)
	}
	raw2Str := string(raw2)

	// Position fields should be omitted due to omitempty + zero values.
	for _, field := range []string{"start_byte", "end_byte", "start_line", "end_line", "start_col", "end_col"} {
		if strings.Contains(raw2Str, `"`+field+`"`) {
			t.Errorf("position field %q should be omitted in JSON when Position is nil: %s", field, raw2)
		}
	}

	// URI should not be present even for DocExt.
	if strings.Contains(raw2Str, `"uri"`) {
		t.Errorf("URI should not be projected in JSON, got: %s", raw2)
	}
}

// TestBuildNodeDoc_CodeExt_ProjectsUniversalPredicates locks the universal-
// predicate projection for a fully-populated code node so a future refactor
// that drops a field would fail loudly. JSON round-trip is the canonical
// assertion shape because that is what the live write path emits over gRPC.
func TestBuildNodeDoc_CodeExt_ProjectsUniversalPredicates(t *testing.T) {
	t.Parallel()

	n := ports.Node{
		Core: ports.NodeCore{
			ID:                       "func.Hello",
			ArtifactRef:              core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"},
			Version:                  core.Version{Start: 7, End: core.OpenVersionEnd},
			Kind:                     "code.Block",
			Summary:                  "summary",
			Content:                  "content",
			Docstring:                "docstring",
			Language:                 "go",
			EnrichmentAlgoProvenance: "embedding@v1",
			EnrichmentAlgoVersion:    "1.0",
			EnrichmentStatus:         "enriched",
			EnrichmentReviewDue:      true,
			CreatedAt:                time.Date(2026, 5, 21, 0, 0, 0, 0, time.UTC),
			UpdatedAt:                time.Date(2026, 5, 21, 1, 0, 0, 0, time.UTC),
		},
		CodeExt: &ports.CodeNodeExt{PackageImportPath: "github.com/example/repo/pkg", LanguageID: "go"},
	}
	doc := buildNodeDoc(n)

	if doc.ArtifactID != "github.com/example/repo" {
		t.Errorf("ArtifactID = %q", doc.ArtifactID)
	}
	if doc.Branch != "main" {
		t.Errorf("Branch = %q", doc.Branch)
	}
	if doc.NodeID != "func.Hello" {
		t.Errorf("NodeID = %q", doc.NodeID)
	}
	if doc.Kind != "code.Block" {
		t.Errorf("Kind = %q", doc.Kind)
	}
	if doc.VersionStart != 7 || doc.VersionEnd != core.OpenVersionEnd {
		t.Errorf("Version %d..%d", doc.VersionStart, doc.VersionEnd)
	}
	if doc.Summary != "summary" || doc.Content != "content" || doc.Docstring != "docstring" || doc.Language != "go" {
		t.Errorf("text predicates not projected: %+v", doc)
	}
	if doc.EnrichmentAlgoProvenance != "embedding@v1" || !doc.EnrichmentReviewDue {
		t.Errorf("enrichment predicates not projected: %+v", doc)
	}
	if doc.CreatedAt == "" || doc.UpdatedAt == "" {
		t.Errorf("timestamps not projected: created=%q updated=%q", doc.CreatedAt, doc.UpdatedAt)
	}

	// JSON round-trip locks the dgraph.type tag + on-wire field names.
	raw, err := json.Marshal(doc)
	if err != nil {
		t.Fatalf("json.Marshal: %v", err)
	}
	if !strings.Contains(string(raw), `"dgraph.type":["Node"]`) {
		t.Errorf("missing dgraph.type tag in JSON: %s", raw)
	}
	if !strings.Contains(string(raw), `"artifact_id":"github.com/example/repo"`) {
		t.Errorf("missing artifact_id predicate in JSON: %s", raw)
	}
}

// fakeTxn is a minimal dgraphTxn stand-in for unit tests that exercise the
// live-mutation paths of WriteNode + UpsertArtifact without a live DGraph.
// Pre-set the response payload / error per method; the call counters let
// tests assert which transaction methods fired and in what order.
type fakeTxn struct {
	queryJSON []byte
	queryErr  error

	mutateResp *api.Response
	mutateErr  error
	mutates    []*api.Mutation

	doResp *api.Response
	doErr  error
	doReqs []*api.Request

	queryCalls    int
	discardCalls  int
	commitedNowMu bool // observed CommitNow on the most recent Mutate

	// queryCallsAtFirstMutate snapshots queryCalls at the moment the FIRST
	// Mutate fires. Edge R2 tests use this to assert the pre-mutate query
	// ran BEFORE Mutate (queryCallsAtFirstMutate >= 1) rather than merely
	// having both fired at some point during the txn.
	queryCallsAtFirstMutate int
}

// QueryWithVars satisfies dgraphTxn. Returns the configured queryJSON / queryErr
// and increments queryCalls.
func (f *fakeTxn) QueryWithVars(_ context.Context, _ string, _ map[string]string) (*api.Response, error) {
	f.queryCalls++
	if f.queryErr != nil {
		return nil, f.queryErr
	}
	return &api.Response{Json: f.queryJSON}, nil
}

// Mutate satisfies dgraphTxn. Records the mutation, returns the configured
// mutateResp / mutateErr. The first Mutate call also snapshots queryCalls
// so edge R2 tests can prove the pre-mutate QueryWithVars ran BEFORE Mutate.
func (f *fakeTxn) Mutate(_ context.Context, mu *api.Mutation) (*api.Response, error) {
	if len(f.mutates) == 0 {
		f.queryCallsAtFirstMutate = f.queryCalls
	}
	f.mutates = append(f.mutates, mu)
	if mu != nil {
		f.commitedNowMu = mu.CommitNow
	}
	if f.mutateErr != nil {
		return nil, f.mutateErr
	}
	if f.mutateResp != nil {
		return f.mutateResp, nil
	}
	return &api.Response{}, nil
}

// Do satisfies dgraphTxn. Records the request, returns the configured
// doResp / doErr.
func (f *fakeTxn) Do(_ context.Context, req *api.Request) (*api.Response, error) {
	f.doReqs = append(f.doReqs, req)
	if f.doErr != nil {
		return nil, f.doErr
	}
	if f.doResp != nil {
		return f.doResp, nil
	}
	return &api.Response{}, nil
}

// Discard satisfies dgraphTxn. Increments discardCalls; returns nil so the
// defer txn.Discard(ctx) pattern stays panic-free.
func (f *fakeTxn) Discard(_ context.Context) error {
	f.discardCalls++
	return nil
}

// TestEnforceForwardOnly verifies the four branches of enforceForwardOnly:
//   - DGraph query error wraps as "query forward-only".
//   - Empty JSON response treats the row as not-yet-present (no error).
//   - Row exists with version_start < incoming -> no error (forward write).
//   - Row exists with version_start > incoming -> "forward-only violation" error
//     carrying both versions and the artifact ref / node id.
func TestEnforceForwardOnly(t *testing.T) {
	t.Parallel()

	nc := ports.NodeCore{
		ID:          "func.Hello",
		ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"},
		Version:     core.Version{Start: 5, End: core.OpenVersionEnd},
		Kind:        "code.Block",
	}

	cases := []struct {
		name    string
		txn     *fakeTxn
		wantErr string
	}{
		{
			name:    "query error wraps as forward-only",
			txn:     &fakeTxn{queryErr: errors.New("boom")},
			wantErr: "query forward-only",
		},
		{
			name:    "empty response permits insert",
			txn:     &fakeTxn{queryJSON: nil},
			wantErr: "",
		},
		{
			name:    "empty rows array permits insert",
			txn:     &fakeTxn{queryJSON: []byte(`{"rows":[]}`)},
			wantErr: "",
		},
		{
			name:    "existing older version permits forward write",
			txn:     &fakeTxn{queryJSON: []byte(`{"rows":[{"version_start":3}]}`)},
			wantErr: "",
		},
		{
			name:    "existing equal version permits write",
			txn:     &fakeTxn{queryJSON: []byte(`{"rows":[{"version_start":5}]}`)},
			wantErr: "",
		},
		{
			name:    "existing newer version triggers forward-only violation",
			txn:     &fakeTxn{queryJSON: []byte(`{"rows":[{"version_start":9}]}`)},
			wantErr: "forward-only violation",
		},
		{
			name:    "malformed JSON wraps as parse error",
			txn:     &fakeTxn{queryJSON: []byte(`{not json`)},
			wantErr: "parse forward-only response",
		},
	}

	a := &Adapter{}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()
			err := a.enforceForwardOnly(context.Background(), c.txn, nc)
			if c.wantErr == "" {
				if err != nil {
					t.Fatalf("expected no error, got %v", err)
				}
				return
			}
			if err == nil {
				t.Fatalf("expected error containing %q, got nil", c.wantErr)
			}
			if !strings.Contains(err.Error(), c.wantErr) {
				t.Fatalf("error %q does not contain %q", err.Error(), c.wantErr)
			}
		})
	}
}

// TestBuildUpsertRequest verifies the artifact upsert request carries:
//   - the DQL var-query binding `v` to (artifact_id, branch),
//   - the Vars map with $aid + $br substitutions,
//   - exactly one mutation with SetJson populated,
//   - CommitNow=true so the upsert runs atomically per SPEC §2.10.
//
// Also asserts the JSON payload tags `uid(v)` and `dgraph.type:["Artifact"]`
// so a future refactor that drops the upsert variable would fail loudly.
func TestBuildUpsertRequest(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	meta := ports.ArtifactMeta{
		SourceURL:       "https://github.com/example/repo.git",
		IngestTimestamp: time.Date(2026, 5, 21, 12, 0, 0, 0, time.UTC),
		ContentHash:     "abc123",
		Description:     "test artifact",
	}

	req, err := buildUpsertRequest(ref, meta)
	if err != nil {
		t.Fatalf("buildUpsertRequest: %v", err)
	}
	if !strings.Contains(req.Query, "v as var(func: eq(artifact_id, $aid))") {
		t.Errorf("query missing upsert var binding: %s", req.Query)
	}
	if req.Vars["$aid"] != ref.ArtifactID || req.Vars["$br"] != ref.Branch {
		t.Errorf("vars = %+v", req.Vars)
	}
	if !req.CommitNow {
		t.Error("CommitNow should be true")
	}
	if len(req.Mutations) != 1 {
		t.Fatalf("want 1 mutation, got %d", len(req.Mutations))
	}
	pb := req.Mutations[0].SetJson
	if !strings.Contains(string(pb), `"uid":"uid(v)"`) {
		t.Errorf("SetJson missing uid(v): %s", pb)
	}
	if !strings.Contains(string(pb), `"dgraph.type":["Artifact"]`) {
		t.Errorf("SetJson missing dgraph.type tag: %s", pb)
	}
	if !strings.Contains(string(pb), `"artifact_id":"github.com/example/repo"`) {
		t.Errorf("SetJson missing artifact_id: %s", pb)
	}
	if !strings.Contains(string(pb), `"branch":"main"`) {
		t.Errorf("SetJson missing branch: %s", pb)
	}
	if !strings.Contains(string(pb), `"ingest_timestamp":"2026-05-21T12:00:00Z"`) {
		t.Errorf("SetJson missing ingest_timestamp: %s", pb)
	}
}

// TestBuildUpsertRequest_ZeroIngestTimestampOmitted verifies the omitempty on
// IngestTimestamp survives the time.Time zero-value check: when the caller did
// not set a timestamp, the JSON payload must omit the field rather than
// emitting "0001-01-01T00:00:00Z" which DGraph would index incorrectly.
func TestBuildUpsertRequest_ZeroIngestTimestampOmitted(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "a", Branch: "main"}
	req, err := buildUpsertRequest(ref, ports.ArtifactMeta{}) // zero meta
	if err != nil {
		t.Fatalf("buildUpsertRequest: %v", err)
	}
	if strings.Contains(string(req.Mutations[0].SetJson), "ingest_timestamp") {
		t.Errorf("zero IngestTimestamp should be omitted, got: %s", req.Mutations[0].SetJson)
	}
}

// TestWriteNode_OpenAdapter_ValidNode_DQLObserver exercises the full WriteNode
// happy path via an injected dqlRecordingTxn: checkOpen ok, validate ok,
// forward-only lookup fires (empty result → insert), Mutate is invoked with
// CommitNow=true carrying the projected nodeDoc. The observer captures the
// DQL query string + bound variables so the test can assert the lookup is
// scoped to the correct (artifact_id, branch, node_id) triple — proving the
// pre-mutate query content, not just that "a query fired". No live DGraph.
func TestWriteNode_OpenAdapter_ValidNode_DQLObserver(t *testing.T) {
	t.Parallel()

	recorder := &dqlRecordingTxn{queryJSON: []byte(`{"rows":[]}`)}
	a := &Adapter{txnFactory: func() dgraphTxn { return recorder }}

	err := a.WriteNode(context.Background(), makeValidNode())
	if err != nil {
		t.Fatalf("WriteNode: %v", err)
	}

	// One QueryWithVars must have fired (the forward-only / upsert-uid lookup).
	if len(recorder.queries) != 1 {
		t.Fatalf("queries = %d, want 1 (single pre-mutate lookup)", len(recorder.queries))
	}
	// DQL must contain the triple-scoping clauses. Without these clauses the
	// lookup would match rows from any artifact/branch — a silent cross-scope
	// upsert regression.
	q := recorder.queries[0]
	if !strings.Contains(q, "eq(artifact_id") {
		t.Errorf("lookup DQL missing artifact_id filter: %s", q)
	}
	if !strings.Contains(q, "eq(branch") {
		t.Errorf("lookup DQL missing branch filter: %s", q)
	}
	if !strings.Contains(q, "eq(node_id") {
		t.Errorf("lookup DQL missing node_id filter: %s", q)
	}
	// Variables must carry the correct substitution values for the valid node.
	vars := recorder.vars[0]
	if vars["$aid"] != "github.com/example/repo" {
		t.Errorf("$aid = %q, want %q", vars["$aid"], "github.com/example/repo")
	}
	if vars["$br"] != "main" {
		t.Errorf("$br = %q, want %q", vars["$br"], "main")
	}
	if vars["$nid"] != "func.Hello" {
		t.Errorf("$nid = %q, want %q", vars["$nid"], "func.Hello")
	}

	// One Mutate must have fired; CommitNow must be true; payload carries node_id.
	if len(recorder.mutates) != 1 {
		t.Fatalf("mutates = %d, want 1", len(recorder.mutates))
	}
	if !recorder.mutates[0].CommitNow {
		t.Error("expected CommitNow=true on Mutate")
	}
	if len(recorder.mutates[0].SetJson) == 0 {
		t.Error("expected SetJson payload on Mutate")
	}
	if !strings.Contains(string(recorder.mutates[0].SetJson), `"node_id":"func.Hello"`) {
		t.Errorf("SetJson does not carry node_id: %s", recorder.mutates[0].SetJson)
	}
}

// TestWriteNode_FakeTxn_ForwardOnlyViolationWraps verifies that a forward-only
// violation from the injected txn surfaces wrapped under "dgraph: WriteNode:"
// with the upstream "forward-only violation" substring preserved.
func TestWriteNode_FakeTxn_ForwardOnlyViolationWraps(t *testing.T) {
	t.Parallel()

	// Existing row at version_start 99 > incoming 1 -> violation.
	txn := &fakeTxn{queryJSON: []byte(`{"rows":[{"version_start":99}]}`)}
	a := &Adapter{txnFactory: func() dgraphTxn { return txn }}

	err := a.WriteNode(context.Background(), makeValidNode())
	if err == nil {
		t.Fatal("expected forward-only violation, got nil")
	}
	if !strings.Contains(err.Error(), "dgraph: WriteNode:") {
		t.Errorf("missing outer wrap: %v", err)
	}
	if !strings.Contains(err.Error(), "forward-only violation") {
		t.Errorf("missing forward-only substring: %v", err)
	}
	if len(txn.mutates) != 0 {
		t.Errorf("Mutate should NOT have run on forward-only violation, got %d calls", len(txn.mutates))
	}
}

// TestWriteNode_FakeTxn_MutateError_Wraps verifies that a Mutate failure
// surfaces wrapped as "dgraph: WriteNode: mutate:". The discard defer still
// fires so the transaction is rolled back.
func TestWriteNode_FakeTxn_MutateError_Wraps(t *testing.T) {
	t.Parallel()

	txn := &fakeTxn{
		queryJSON: []byte(`{"rows":[]}`),
		mutateErr: errors.New("boom"),
	}
	a := &Adapter{txnFactory: func() dgraphTxn { return txn }}

	err := a.WriteNode(context.Background(), makeValidNode())
	if err == nil {
		t.Fatal("expected mutate error, got nil")
	}
	if !strings.Contains(err.Error(), "dgraph: WriteNode: mutate:") {
		t.Errorf("wrong wrap: %v", err)
	}
	if !strings.Contains(err.Error(), "boom") {
		t.Errorf("underlying error not preserved: %v", err)
	}
	if txn.discardCalls != 1 {
		t.Errorf("discardCalls = %d, want 1 (defer should fire even on Mutate error)", txn.discardCalls)
	}
}

// TestWriteNode_FakeTxn_QueryError_PropagatesAsForwardOnly verifies the
// forward-only QueryWithVars failure path surfaces wrapped under
// "dgraph: WriteNode: query forward-only:".
func TestWriteNode_FakeTxn_QueryError_PropagatesAsForwardOnly(t *testing.T) {
	t.Parallel()

	txn := &fakeTxn{queryErr: errors.New("dial drop")}
	a := &Adapter{txnFactory: func() dgraphTxn { return txn }}

	err := a.WriteNode(context.Background(), makeValidNode())
	if err == nil {
		t.Fatal("expected query error, got nil")
	}
	if !strings.Contains(err.Error(), "dgraph: WriteNode:") {
		t.Errorf("missing outer wrap: %v", err)
	}
	if !strings.Contains(err.Error(), "query forward-only:") {
		t.Errorf("missing forward-only query wrap: %v", err)
	}
	if len(txn.mutates) != 0 {
		t.Errorf("Mutate should NOT run on query failure, got %d", len(txn.mutates))
	}
}

// TestUpsertArtifact_FakeTxn_Success exercises the full UpsertArtifact happy
// path: checkOpen + validate + buildUpsertRequest + Do(req) + deferred
// Discard. Asserts that the Do request carries the upsert query, vars, and
// CommitNow=true.
func TestUpsertArtifact_FakeTxn_Success(t *testing.T) {
	t.Parallel()

	txn := &fakeTxn{}
	a := &Adapter{txnFactory: func() dgraphTxn { return txn }}

	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	err := a.UpsertArtifact(context.Background(), ref, makeValidArtifactMeta())
	if err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}
	if len(txn.doReqs) != 1 {
		t.Fatalf("doReqs = %d, want 1", len(txn.doReqs))
	}
	req := txn.doReqs[0]
	if !req.CommitNow {
		t.Error("expected CommitNow=true on Do request")
	}
	if req.Vars["$aid"] != "github.com/example/repo" || req.Vars["$br"] != "main" {
		t.Errorf("Vars = %+v", req.Vars)
	}
	if !strings.Contains(req.Query, "v as var(func: eq(artifact_id, $aid))") {
		t.Errorf("query missing upsert var binding: %s", req.Query)
	}
	if txn.discardCalls != 1 {
		t.Errorf("discardCalls = %d, want 1 (defer)", txn.discardCalls)
	}
}

// TestUpsertArtifact_FakeTxn_DoError_Wraps verifies a Do failure surfaces
// wrapped as "dgraph: UpsertArtifact: do:".
func TestUpsertArtifact_FakeTxn_DoError_Wraps(t *testing.T) {
	t.Parallel()

	txn := &fakeTxn{doErr: errors.New("alpha refused")}
	a := &Adapter{txnFactory: func() dgraphTxn { return txn }}

	err := a.UpsertArtifact(
		context.Background(),
		core.ArtifactRef{ArtifactID: "a", Branch: "main"},
		makeValidArtifactMeta(),
	)
	if err == nil {
		t.Fatal("expected Do error, got nil")
	}
	if !strings.Contains(err.Error(), "dgraph: UpsertArtifact: do:") {
		t.Errorf("wrong wrap: %v", err)
	}
	if !strings.Contains(err.Error(), "alpha refused") {
		t.Errorf("underlying error not preserved: %v", err)
	}
	if txn.discardCalls != 1 {
		t.Errorf("discardCalls = %d, want 1 (defer)", txn.discardCalls)
	}
}

// TestBuildNodeDoc_PositionPresenceSignaling_AllZeroRoundTrips asserts that
// buildNodeDoc correctly signals Position presence using non-nil *int pointers:
// a non-nil &core.Position{} (all-zero fields) emits six non-nil int pointers
// to JSON, allowing faithful round-trip. Tests the specific bug from drop_020:
// write &core.Position{} → read back &core.Position{} (NOT nil).
func TestBuildNodeDoc_PositionPresenceSignaling_AllZeroRoundTrips(t *testing.T) {
	t.Parallel()

	// Case 1: all-zero Position must emit presence signal (non-nil pointers).
	n := ports.Node{
		Core: ports.NodeCore{
			ID:          "func.ZeroPos",
			ArtifactRef: core.ArtifactRef{ArtifactID: "test", Branch: "main"},
			Version:     core.Version{Start: 1, End: core.OpenVersionEnd},
			Kind:        "code.Block",
			Position:    &core.Position{}, // all-zero, but non-nil
			FilePath:    "file.go",
		},
		CodeExt: &ports.CodeNodeExt{PackageImportPath: "pkg", LanguageID: "go"},
	}
	doc := buildNodeDoc(n)

	// All six pointers must be non-nil when Position is non-nil.
	if doc.StartByte == nil {
		t.Error("StartByte pointer is nil; expected non-nil for non-nil Position")
	}
	if doc.EndByte == nil {
		t.Error("EndByte pointer is nil; expected non-nil for non-nil Position")
	}
	if doc.StartLine == nil {
		t.Error("StartLine pointer is nil; expected non-nil for non-nil Position")
	}
	if doc.EndLine == nil {
		t.Error("EndLine pointer is nil; expected non-nil for non-nil Position")
	}
	if doc.StartCol == nil {
		t.Error("StartCol pointer is nil; expected non-nil for non-nil Position")
	}
	if doc.EndCol == nil {
		t.Error("EndCol pointer is nil; expected non-nil for non-nil Position")
	}

	// All dereferenced values must be 0.
	if doc.StartByte != nil && *doc.StartByte != 0 {
		t.Errorf("*StartByte = %d, want 0", *doc.StartByte)
	}
	if doc.EndByte != nil && *doc.EndByte != 0 {
		t.Errorf("*EndByte = %d, want 0", *doc.EndByte)
	}
	if doc.StartLine != nil && *doc.StartLine != 0 {
		t.Errorf("*StartLine = %d, want 0", *doc.StartLine)
	}
	if doc.EndLine != nil && *doc.EndLine != 0 {
		t.Errorf("*EndLine = %d, want 0", *doc.EndLine)
	}
	if doc.StartCol != nil && *doc.StartCol != 0 {
		t.Errorf("*StartCol = %d, want 0", *doc.StartCol)
	}
	if doc.EndCol != nil && *doc.EndCol != 0 {
		t.Errorf("*EndCol = %d, want 0", *doc.EndCol)
	}

	// JSON round-trip: presence signal must persist (fields not omitted).
	raw, err := json.Marshal(doc)
	if err != nil {
		t.Fatalf("json.Marshal: %v", err)
	}
	rawStr := string(raw)

	// All six position fields must be present in JSON.
	for _, field := range []string{"start_byte", "end_byte", "start_line", "end_line", "start_col", "end_col"} {
		if !strings.Contains(rawStr, `"`+field+`":0`) {
			t.Errorf("expected JSON field %q with value 0 in output, got: %s", field, raw)
		}
	}
}

// TestBuildNodeDoc_PositionNil_OmitsPresenceSignal asserts that when
// Core.Position is nil, buildNodeDoc leaves all six position pointers nil
// so they are omitted by JSON marshaling.
func TestBuildNodeDoc_PositionNil_OmitsPresenceSignal(t *testing.T) {
	t.Parallel()

	n := ports.Node{
		Core: ports.NodeCore{
			ID:          "func.NoPos",
			ArtifactRef: core.ArtifactRef{ArtifactID: "test", Branch: "main"},
			Version:     core.Version{Start: 1, End: core.OpenVersionEnd},
			Kind:        "code.Block",
			// Position is nil (zero-value)
			FilePath: "file.go",
		},
		CodeExt: &ports.CodeNodeExt{PackageImportPath: "pkg", LanguageID: "go"},
	}
	doc := buildNodeDoc(n)

	// All six pointers must be nil when Position is nil.
	if doc.StartByte != nil {
		t.Errorf("StartByte pointer is non-nil; expected nil for nil Position, got %d", *doc.StartByte)
	}
	if doc.EndByte != nil {
		t.Errorf("EndByte pointer is non-nil; expected nil for nil Position, got %d", *doc.EndByte)
	}
	if doc.StartLine != nil {
		t.Errorf("StartLine pointer is non-nil; expected nil for nil Position, got %d", *doc.StartLine)
	}
	if doc.EndLine != nil {
		t.Errorf("EndLine pointer is non-nil; expected nil for nil Position, got %d", *doc.EndLine)
	}
	if doc.StartCol != nil {
		t.Errorf("StartCol pointer is non-nil; expected nil for nil Position, got %d", *doc.StartCol)
	}
	if doc.EndCol != nil {
		t.Errorf("EndCol pointer is non-nil; expected nil for nil Position, got %d", *doc.EndCol)
	}

	// JSON round-trip: position fields must be omitted (due to nil pointers).
	raw, err := json.Marshal(doc)
	if err != nil {
		t.Fatalf("json.Marshal: %v", err)
	}
	rawStr := string(raw)

	// None of the six position fields should be present in JSON.
	for _, field := range []string{"start_byte", "end_byte", "start_line", "end_line", "start_col", "end_col"} {
		if strings.Contains(rawStr, `"`+field+`"`) {
			t.Errorf("position field %q should be omitted in JSON when Position is nil: %s", field, raw)
		}
	}
}

// TestEnforceForwardOnly_ErrorIncludesContext locks the violation error format
// so callers + grep-friendly logs always carry the incoming + current versions
// and the artifact ref / node id.
func TestEnforceForwardOnly_ErrorIncludesContext(t *testing.T) {
	t.Parallel()

	nc := ports.NodeCore{
		ID:          "func.Hello",
		ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"},
		Version:     core.Version{Start: 2},
	}
	txn := &fakeTxn{queryJSON: []byte(`{"rows":[{"version_start":10}]}`)}
	a := &Adapter{}

	err := a.enforceForwardOnly(context.Background(), txn, nc)
	if err == nil {
		t.Fatal("expected violation error, got nil")
	}
	msg := err.Error()
	for _, want := range []string{
		"forward-only violation",
		"incoming version_start 2",
		"current 10",
		"github.com/example/repo@main",
		"func.Hello",
	} {
		if !strings.Contains(msg, want) {
			t.Errorf("error %q missing %q", msg, want)
		}
	}
}
