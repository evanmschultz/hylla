package main

import (
	"context"
	"errors"
	"os"
	"os/exec"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/internal/service/artifact"
	"github.com/wailsapp/wails/v2/pkg/options"
)

// TestApp_Ping_ReturnsHostGreeting locks the Ping binding contract used by
// playwright smoke tests + milestone-1 sanity check. The frontend stubs
// window.go.main.App.Ping and asserts the host returns this exact string.
func TestApp_Ping_ReturnsHostGreeting(t *testing.T) {
	app := NewApp(artifact.New(&ports.FakeStorage{}), &ports.FakeStorage{})
	got := app.Ping()
	want := "pong from hylla wails host"
	if got != want {
		t.Errorf("App.Ping() = %q; want %q", got, want)
	}
}

// TestApp_Startup_StoresContext verifies the OnStartup callback persists the
// wails-injected context onto the App struct so later bindings can read it.
// Drives coverage of the startup wiring path that wails itself invokes at
// runtime but unit tests cannot otherwise reach.
func TestApp_Startup_StoresContext(t *testing.T) {
	app := NewApp(artifact.New(&ports.FakeStorage{}), &ports.FakeStorage{})
	ctx := context.Background()
	app.startup(ctx)
	if app.ctx != ctx {
		t.Errorf("App.ctx after startup = %v; want %v", app.ctx, ctx)
	}
}

// TestNewAppOptions_BindsAppAndWiresStartup verifies the wails options
// struct returned by newAppOptions points at the expected App instance via
// the Bind slice + carries the startup callback. Avoids invoking wails.Run
// (which opens a native window) while still exercising the configuration
// path that main() takes in production.
func TestNewAppOptions_BindsAppAndWiresStartup(t *testing.T) {
	app := NewApp(artifact.New(&ports.FakeStorage{}), &ports.FakeStorage{})
	opts := newAppOptions(app)
	if opts.Title != "Hylla" {
		t.Errorf("opts.Title = %q; want %q", opts.Title, "Hylla")
	}
	if opts.Width != 1280 || opts.Height != 800 {
		t.Errorf("opts size = (%d, %d); want (1280, 800)", opts.Width, opts.Height)
	}
	if opts.AssetServer == nil {
		t.Fatal("opts.AssetServer is nil; want non-nil")
	}
	if opts.OnStartup == nil {
		t.Fatal("opts.OnStartup is nil; want non-nil")
	}
	if len(opts.Bind) != 1 || opts.Bind[0] != app {
		t.Errorf("opts.Bind = %v; want [%v]", opts.Bind, app)
	}
}

// TestRun_DispatchesToRunWails verifies run() builds options + forwards them
// to the runWails injection seam, returning whatever runWails returns. Tests
// the success path so main()'s log.Fatal branch is unreachable in this case.
// HYLLA_UI_STORAGE=fake avoids dialing DGraph in unit tests.
func TestRun_DispatchesToRunWails(t *testing.T) {
	t.Setenv("HYLLA_UI_STORAGE", "fake")
	var captured *options.App
	prev := runWails
	defer func() { runWails = prev }()
	runWails = func(opts *options.App) error {
		captured = opts
		return nil
	}
	if err := run(); err != nil {
		t.Fatalf("run() error = %v; want nil", err)
	}
	if captured == nil {
		t.Fatal("runWails was not invoked")
	}
	if captured.Title != "Hylla" {
		t.Errorf("captured.Title = %q; want %q", captured.Title, "Hylla")
	}
}

// TestRun_PropagatesRunWailsError verifies run() surfaces wails.Run errors
// so main()'s log.Fatal branch fires correctly on a real failure.
// HYLLA_UI_STORAGE=fake avoids dialing DGraph in unit tests.
func TestRun_PropagatesRunWailsError(t *testing.T) {
	t.Setenv("HYLLA_UI_STORAGE", "fake")
	sentinel := errors.New("runtime boot failed")
	prev := runWails
	defer func() { runWails = prev }()
	runWails = func(*options.App) error { return sentinel }
	err := run()
	if !errors.Is(err, sentinel) {
		t.Errorf("run() error = %v; want %v", err, sentinel)
	}
}

// TestNewApp_NilArtifactServicePanics verifies NewApp panics on a nil artifact
// service so misconfigured dependency graphs are caught at startup rather than
// producing opaque nil-pointer dereferences at query time.
func TestNewApp_NilArtifactServicePanics(t *testing.T) {
	defer func() {
		if r := recover(); r == nil {
			t.Fatal("NewApp(nil) did not panic")
		}
	}()
	_ = NewApp(nil, &ports.FakeStorage{})
}

// TestApp_GetArtifact_ReturnsDTOFromService verifies the happy path: a seeded
// FakeStorage result is fetched via the artifact service, converted to an
// ArtifactDTO by dtoFromMeta, and the ref round-trips through the parser to the
// correct core.ArtifactRef fields on the storage call.
func TestApp_GetArtifact_ReturnsDTOFromService(t *testing.T) {
	ts := time.Date(2026, 1, 15, 12, 0, 0, 0, time.UTC)
	fake := &ports.FakeStorage{
		ReadArtifactResult: ports.ArtifactMeta{
			SourceURL:       "https://github.com/evanmschultz/hylla.git",
			IngestTimestamp: ts,
			ContentHash:     "abc123",
			Description:     "test artifact",
		},
	}
	app := NewApp(artifact.New(fake), fake)
	ctx := context.Background()

	got, err := app.GetArtifact(ctx, "github.com/evanmschultz/hylla@polyglot-foundation")
	if err != nil {
		t.Fatalf("GetArtifact() error = %v; want nil", err)
	}
	if got.SourceURL != "https://github.com/evanmschultz/hylla.git" {
		t.Errorf("SourceURL = %q; want %q", got.SourceURL, "https://github.com/evanmschultz/hylla.git")
	}
	if got.ContentHash != "abc123" {
		t.Errorf("ContentHash = %q; want %q", got.ContentHash, "abc123")
	}
	if got.Description != "test artifact" {
		t.Errorf("Description = %q; want %q", got.Description, "test artifact")
	}
	wantTS := ts.Format(time.RFC3339)
	if got.IngestTimestamp != wantTS {
		t.Errorf("IngestTimestamp = %q; want %q", got.IngestTimestamp, wantTS)
	}
	// Verify the ref was parsed correctly and forwarded to the storage layer.
	if len(fake.ReadArtifactCalls) != 1 {
		t.Fatalf("ReadArtifactCalls len = %d; want 1", len(fake.ReadArtifactCalls))
	}
	wantRef := core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "polyglot-foundation"}
	if fake.ReadArtifactCalls[0].Ref != wantRef {
		t.Errorf("ReadArtifactCalls[0].Ref = %+v; want %+v", fake.ReadArtifactCalls[0].Ref, wantRef)
	}
}

// TestApp_GetArtifact_PropagatesNotFound verifies GetArtifact surfaces
// ports.ErrArtifactNotFound from the storage layer so callers can use
// errors.Is to distinguish a missing artifact from a validation failure.
func TestApp_GetArtifact_PropagatesNotFound(t *testing.T) {
	fake := &ports.FakeStorage{
		ReadArtifactErr: ports.ErrArtifactNotFound,
	}
	app := NewApp(artifact.New(fake), fake)
	ctx := context.Background()

	_, err := app.GetArtifact(ctx, "github.com/evanmschultz/hylla@main")
	if !errors.Is(err, ports.ErrArtifactNotFound) {
		t.Errorf("GetArtifact() error = %v; want errors.Is(err, ports.ErrArtifactNotFound)", err)
	}
}

// TestApp_GetArtifact_RejectsInvalidRefs verifies that every malformed ref
// returns ErrInvalidArtifactRef and makes zero calls to the storage layer.
func TestApp_GetArtifact_RejectsInvalidRefs(t *testing.T) {
	cases := []struct {
		name string
		ref  string
	}{
		{"empty", ""},
		{"no_at", "foo"},
		{"empty_branch", "foo@"},
		{"empty_artifact_id", "@bar"},
		{"multiple_at", "a@b@c"},
		{"whitespace_padded", " foo@bar "},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			fake := &ports.FakeStorage{}
			app := NewApp(artifact.New(fake), fake)
			ctx := context.Background()

			_, err := app.GetArtifact(ctx, tc.ref)
			if !errors.Is(err, ErrInvalidArtifactRef) {
				t.Errorf("GetArtifact(%q) error = %v; want errors.Is(err, ErrInvalidArtifactRef)", tc.ref, err)
			}
			if len(fake.ReadArtifactCalls) != 0 {
				t.Errorf("GetArtifact(%q): storage was called %d times; want 0", tc.ref, len(fake.ReadArtifactCalls))
			}
		})
	}
}

// TestNewStorage_FakeEnv_ReturnsFakeStorage verifies that HYLLA_UI_STORAGE=fake
// returns a *ports.FakeStorage seeded with a deterministic IngestTimestamp and
// a non-empty SourceURL matching the FE seeded-ref contract.
func TestNewStorage_FakeEnv_ReturnsFakeStorage(t *testing.T) {
	t.Setenv("HYLLA_UI_STORAGE", "fake")
	ctx := context.Background()

	storage, err := newStorage(ctx)
	if err != nil {
		t.Fatalf("newStorage() error = %v; want nil", err)
	}
	fake, ok := storage.(*ports.FakeStorage)
	if !ok {
		t.Fatalf("newStorage() returned %T; want *ports.FakeStorage", storage)
	}
	if fake.ReadArtifactResult.SourceURL == "" {
		t.Error("ReadArtifactResult.SourceURL is empty; want non-empty")
	}
	wantTime := time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)
	if !fake.ReadArtifactResult.IngestTimestamp.Equal(wantTime) {
		t.Errorf("ReadArtifactResult.IngestTimestamp = %v; want %v",
			fake.ReadArtifactResult.IngestTimestamp, wantTime)
	}
}

// TestNewStorage_MalformedPoolSize_Fatals verifies that a non-integer
// HYLLA_DGRAPH_POOL_SIZE causes the process to exit non-zero via log.Fatal.
// Option A: subprocess test — the test re-invokes the test binary in a child
// process with the malformed env var set, asserting non-zero exit.
func TestNewStorage_MalformedPoolSize_Fatals(t *testing.T) {
	// Sentinel: when running as the subprocess, exercise the fatal path directly.
	if os.Getenv("FATAL_SUBPROCESS_TEST") == "pool_size" {
		ctx := context.Background()
		// This call must log.Fatal; if it returns, the subprocess exits 0 (fail).
		_, _ = newStorage(ctx) //nolint:errcheck // fatal branch; return is unreachable
		return
	}

	cmd := exec.Command(os.Args[0], "-test.run=TestNewStorage_MalformedPoolSize_Fatals", "-test.v")
	cmd.Env = append(
		os.Environ(),
		"FATAL_SUBPROCESS_TEST=pool_size",
		"HYLLA_UI_STORAGE=dgraph",
		"HYLLA_DGRAPH_POOL_SIZE=abc",
	)
	err := cmd.Run()
	if err == nil {
		t.Fatal("expected subprocess to exit non-zero due to log.Fatal; got exit 0")
	}
}

// TestNewStorage_MalformedConnectTimeout_Fatals verifies that a non-integer
// HYLLA_DGRAPH_CONNECT_TIMEOUT_SEC causes the process to exit non-zero via log.Fatal.
// Option A: subprocess test — see TestNewStorage_MalformedPoolSize_Fatals for pattern.
func TestNewStorage_MalformedConnectTimeout_Fatals(t *testing.T) {
	if os.Getenv("FATAL_SUBPROCESS_TEST") == "connect_timeout" {
		ctx := context.Background()
		_, _ = newStorage(ctx) //nolint:errcheck // fatal branch; return is unreachable
		return
	}

	cmd := exec.Command(os.Args[0], "-test.run=TestNewStorage_MalformedConnectTimeout_Fatals", "-test.v")
	cmd.Env = append(
		os.Environ(),
		"FATAL_SUBPROCESS_TEST=connect_timeout",
		"HYLLA_UI_STORAGE=dgraph",
		"HYLLA_DGRAPH_CONNECT_TIMEOUT_SEC=xyz",
	)
	err := cmd.Run()
	if err == nil {
		t.Fatal("expected subprocess to exit non-zero due to log.Fatal; got exit 0")
	}
}

// TestNewApp_NilStoragePanics verifies NewApp panics on a nil storage port so
// misconfigured dependency graphs are caught at startup rather than producing
// opaque nil-pointer dereferences at graph-query time.
func TestNewApp_NilStoragePanics(t *testing.T) {
	defer func() {
		if r := recover(); r == nil {
			t.Fatal("NewApp(artifacts, nil) did not panic")
		}
	}()
	_ = NewApp(artifact.New(&ports.FakeStorage{}), nil)
}

// TestApp_GraphForArtifact_ReturnsNodeDTOs verifies the happy path: a seeded
// FakeStorage with QueryNodesResult maps each node to a GraphNodeDTO with the
// node's Core.ID as the DTO id, non-empty label, and non-negative x/y coords.
// The returned GraphDTO carries empty Edges when QueryEdgesResult is nil and
// Metadata reflecting node count.
func TestApp_GraphForArtifact_ReturnsNodeDTOs(t *testing.T) {
	fake := &ports.FakeStorage{
		QueryNodesResult: []ports.Node{
			{
				Core: ports.NodeCore{
					ID:          "pkg/foo",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"},
					Kind:        "code.Package",
				},
				CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
			},
			{
				Core: ports.NodeCore{
					ID:          "pkg/bar",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"},
					Kind:        "code.Package",
				},
				CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
			},
		},
		// QueryEdgesResult is nil → FakeStorage returns nil slice; graphDTOFromNodesAndEdges
		// receives an empty slice and maps zero GraphEdgeDTOs.
		QueryEdgesResult: nil,
	}
	app := NewApp(artifact.New(fake), fake)
	ctx := context.Background()

	got, err := app.GraphForArtifact(ctx, "github.com/evanmschultz/hylla", "main")
	if err != nil {
		t.Fatalf("GraphForArtifact() error = %v; want nil", err)
	}
	if len(got.Nodes) != 2 {
		t.Fatalf("Nodes len = %d; want 2", len(got.Nodes))
	}
	if got.Nodes[0].ID != "pkg/foo" {
		t.Errorf("Nodes[0].ID = %q; want %q", got.Nodes[0].ID, "pkg/foo")
	}
	if got.Nodes[1].ID != "pkg/bar" {
		t.Errorf("Nodes[1].ID = %q; want %q", got.Nodes[1].ID, "pkg/bar")
	}
	// Label must be non-empty (set to Core.ID).
	if got.Nodes[0].Label == "" {
		t.Error("Nodes[0].Label is empty; want non-empty")
	}
	// Coordinates must be non-negative.
	if got.Nodes[0].X < 0 || got.Nodes[0].Y < 0 {
		t.Errorf("Nodes[0] coords = (%v, %v); want non-negative", got.Nodes[0].X, got.Nodes[0].Y)
	}
	// Edges must be empty when QueryEdgesResult is nil.
	if len(got.Edges) != 0 {
		t.Errorf("Edges len = %d; want 0", len(got.Edges))
	}
	// Metadata must reflect node count with zero edge counts.
	if got.Metadata.TotalNodeCount != 2 {
		t.Errorf("Metadata.TotalNodeCount = %d; want 2", got.Metadata.TotalNodeCount)
	}
	if got.Metadata.ReturnedNodeCount != 2 {
		t.Errorf("Metadata.ReturnedNodeCount = %d; want 2", got.Metadata.ReturnedNodeCount)
	}
	if got.Metadata.TotalEdgeCount != 0 || got.Metadata.ReturnedEdgeCount != 0 {
		t.Errorf("Metadata edge counts = (%d, %d); want (0, 0)",
			got.Metadata.TotalEdgeCount, got.Metadata.ReturnedEdgeCount)
	}
	// Verify the QueryNodes call was forwarded with the correct ArtifactRef.
	if len(fake.QueryNodesCalls) != 1 {
		t.Fatalf("QueryNodesCalls len = %d; want 1", len(fake.QueryNodesCalls))
	}
	wantRef := core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"}
	if fake.QueryNodesCalls[0].ArtifactRef != wantRef {
		t.Errorf("QueryNodesCalls[0].ArtifactRef = %+v; want %+v", fake.QueryNodesCalls[0].ArtifactRef, wantRef)
	}
	// Verify the QueryEdges call was also forwarded with the correct ArtifactRef.
	if len(fake.QueryEdgesCalls) != 1 {
		t.Fatalf("QueryEdgesCalls len = %d; want 1", len(fake.QueryEdgesCalls))
	}
	if fake.QueryEdgesCalls[0].ArtifactRef != wantRef {
		t.Errorf("QueryEdgesCalls[0].ArtifactRef = %+v; want %+v", fake.QueryEdgesCalls[0].ArtifactRef, wantRef)
	}
}

// TestApp_GraphForArtifact_ReturnsEdgeDTOs verifies that edges from
// QueryEdgesResult are mapped into GraphEdgeDTO entries in the returned
// GraphDTO with correct source, target, label (RelationKind), and synthesised
// ID. Metadata edge counts must equal the edge count.
func TestApp_GraphForArtifact_ReturnsEdgeDTOs(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"}
	fake := &ports.FakeStorage{
		QueryNodesResult: []ports.Node{
			{
				Core: ports.NodeCore{
					ID: "pkg/foo", ArtifactRef: ref, Kind: "code.Package",
				},
				CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
			},
		},
		QueryEdgesResult: []ports.Edge{
			{
				SourceNodeID:   "pkg/foo",
				TargetNodeID:   "pkg/bar",
				RelationKind:   "imports",
				AlgoProvenance: "lsp@v1",
				AlgoConfidence: 1.0,
				ArtifactRef:    ref,
				ConfidenceTier: ports.EXTRACTED,
			},
			{
				SourceNodeID:   "pkg/bar",
				TargetNodeID:   "pkg/baz",
				RelationKind:   "calls",
				AlgoProvenance: "lsp@v1",
				AlgoConfidence: 0.9,
				ArtifactRef:    ref,
				ConfidenceTier: ports.EXTRACTED,
			},
		},
	}
	app := NewApp(artifact.New(fake), fake)
	ctx := context.Background()

	got, err := app.GraphForArtifact(ctx, ref.ArtifactID, ref.Branch)
	if err != nil {
		t.Fatalf("GraphForArtifact() error = %v; want nil", err)
	}
	if len(got.Edges) != 2 {
		t.Fatalf("Edges len = %d; want 2", len(got.Edges))
	}
	// First edge: source, target, label must map from the ports.Edge fields.
	e0 := got.Edges[0]
	if e0.Source != "pkg/foo" {
		t.Errorf("Edges[0].Source = %q; want %q", e0.Source, "pkg/foo")
	}
	if e0.Target != "pkg/bar" {
		t.Errorf("Edges[0].Target = %q; want %q", e0.Target, "pkg/bar")
	}
	if e0.Label != "imports" {
		t.Errorf("Edges[0].Label = %q; want %q", e0.Label, "imports")
	}
	// ID must be non-empty (synthesised from source+target+relation).
	if e0.ID == "" {
		t.Error("Edges[0].ID is empty; want non-empty synthesised ID")
	}
	// Second edge.
	e1 := got.Edges[1]
	if e1.Source != "pkg/bar" {
		t.Errorf("Edges[1].Source = %q; want %q", e1.Source, "pkg/bar")
	}
	if e1.Target != "pkg/baz" {
		t.Errorf("Edges[1].Target = %q; want %q", e1.Target, "pkg/baz")
	}
	if e1.Label != "calls" {
		t.Errorf("Edges[1].Label = %q; want %q", e1.Label, "calls")
	}
	// Metadata edge counts must equal the edge slice length.
	if got.Metadata.TotalEdgeCount != 2 {
		t.Errorf("Metadata.TotalEdgeCount = %d; want 2", got.Metadata.TotalEdgeCount)
	}
	if got.Metadata.ReturnedEdgeCount != 2 {
		t.Errorf("Metadata.ReturnedEdgeCount = %d; want 2", got.Metadata.ReturnedEdgeCount)
	}
}

// TestApp_GraphForArtifact_PropagatesEdgeStorageError verifies that a storage
// error from QueryEdges is returned unchanged so callers can errors.Is against
// ports.ErrArtifactNotFound or other sentinels. QueryNodes succeeds; only
// QueryEdges fails.
func TestApp_GraphForArtifact_PropagatesEdgeStorageError(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "github.com/foo", Branch: "main"}
	fake := &ports.FakeStorage{
		QueryNodesResult: []ports.Node{
			{
				Core:    ports.NodeCore{ID: "pkg/foo", ArtifactRef: ref, Kind: "code.Package"},
				CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
			},
		},
		QueryEdgesErr: ports.ErrArtifactNotFound,
	}
	app := NewApp(artifact.New(fake), fake)
	ctx := context.Background()

	_, err := app.GraphForArtifact(ctx, ref.ArtifactID, ref.Branch)
	if !errors.Is(err, ports.ErrArtifactNotFound) {
		t.Errorf("GraphForArtifact() edge error = %v; want errors.Is(err, ports.ErrArtifactNotFound)", err)
	}
}

// TestApp_GraphForArtifact_EmptyNodes verifies that an artifact with no nodes
// returns a GraphDTO with empty Nodes and zero Metadata counts — not an error.
func TestApp_GraphForArtifact_EmptyNodes(t *testing.T) {
	fake := &ports.FakeStorage{
		QueryNodesResult: []ports.Node{},
	}
	app := NewApp(artifact.New(fake), fake)
	ctx := context.Background()

	got, err := app.GraphForArtifact(ctx, "github.com/evanmschultz/hylla", "main")
	if err != nil {
		t.Fatalf("GraphForArtifact() error = %v; want nil", err)
	}
	if len(got.Nodes) != 0 {
		t.Errorf("Nodes len = %d; want 0", len(got.Nodes))
	}
	if got.Metadata.TotalNodeCount != 0 || got.Metadata.ReturnedNodeCount != 0 {
		t.Errorf("Metadata node counts = (%d, %d); want (0, 0)",
			got.Metadata.TotalNodeCount, got.Metadata.ReturnedNodeCount)
	}
}

// TestApp_GraphForArtifact_RejectsInvalidRefs verifies that empty or
// whitespace-padded artifactID and branch return ErrInvalidGraphRef and make
// zero calls to the storage layer.
func TestApp_GraphForArtifact_RejectsInvalidRefs(t *testing.T) {
	cases := []struct {
		name       string
		artifactID string
		branch     string
	}{
		{"empty_artifactID", "", "main"},
		{"empty_branch", "github.com/foo", ""},
		{"whitespace_artifactID", " foo ", "main"},
		{"whitespace_branch", "foo", " main "},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			fake := &ports.FakeStorage{}
			app := NewApp(artifact.New(fake), fake)
			ctx := context.Background()

			_, err := app.GraphForArtifact(ctx, tc.artifactID, tc.branch)
			if !errors.Is(err, ErrInvalidGraphRef) {
				t.Errorf("GraphForArtifact(%q, %q) error = %v; want errors.Is(err, ErrInvalidGraphRef)",
					tc.artifactID, tc.branch, err)
			}
			if len(fake.QueryNodesCalls) != 0 {
				t.Errorf("storage was called %d times; want 0", len(fake.QueryNodesCalls))
			}
		})
	}
}

// TestGraphDTOFromNodesAndEdges_DistinctAlgoProvenanceProducesDistinctIDs is a
// regression test for the edge-ID collision bug (SPEC §4.1): two edges sharing
// identical (SourceNodeID, TargetNodeID, RelationKind) but differing only in
// AlgoProvenance must produce distinct GraphEdgeDTO.ID values so that SolidJS
// can use the ID as a stable key without silently dropping the second edge.
//
// Fail-before: the old formula src+"->"+tgt+":"+rel omitted AlgoProvenance, so
// both edges produced the same ID string. Pass-after: the fixed formula
// includes AlgoProvenance as the fourth "::" segment.
func TestGraphDTOFromNodesAndEdges_DistinctAlgoProvenanceProducesDistinctIDs(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"}
	nodes := []ports.Node{
		{
			Core:    ports.NodeCore{ID: "pkg/a", ArtifactRef: ref, Kind: "code.Package"},
			CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
		},
		{
			Core:    ports.NodeCore{ID: "pkg/b", ArtifactRef: ref, Kind: "code.Package"},
			CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
		},
	}
	// Two edges with the same (src, tgt, rel) but different AlgoProvenance.
	// Per SPEC §4.1 these are distinct edges and must produce distinct DTO IDs.
	edges := []ports.Edge{
		{
			SourceNodeID:   "pkg/a",
			TargetNodeID:   "pkg/b",
			RelationKind:   "imports",
			AlgoProvenance: "lsp@v1",
			AlgoConfidence: 1.0,
			ArtifactRef:    ref,
			ConfidenceTier: ports.EXTRACTED,
		},
		{
			SourceNodeID:   "pkg/a",
			TargetNodeID:   "pkg/b",
			RelationKind:   "imports",
			AlgoProvenance: "static-analysis@v2",
			AlgoConfidence: 0.9,
			ArtifactRef:    ref,
			ConfidenceTier: ports.INFERRED,
		},
	}

	dto := graphDTOFromNodesAndEdges(nodes, edges)

	if len(dto.Edges) != 2 {
		t.Fatalf("Edges len = %d; want 2", len(dto.Edges))
	}
	id0 := dto.Edges[0].ID
	id1 := dto.Edges[1].ID
	if id0 == "" {
		t.Error("Edges[0].ID is empty; want non-empty synthesised ID")
	}
	if id1 == "" {
		t.Error("Edges[1].ID is empty; want non-empty synthesised ID")
	}
	if id0 == id1 {
		t.Errorf("Edges[0].ID == Edges[1].ID = %q; want distinct IDs (AlgoProvenance differs)", id0)
	}
}

// TestApp_GraphForArtifact_PropagatesStorageError verifies that a storage error
// from QueryNodes is returned unchanged so callers can errors.Is against
// ports.ErrArtifactNotFound or other sentinels.
func TestApp_GraphForArtifact_PropagatesStorageError(t *testing.T) {
	fake := &ports.FakeStorage{
		QueryNodesErr: ports.ErrArtifactNotFound,
	}
	app := NewApp(artifact.New(fake), fake)
	ctx := context.Background()

	_, err := app.GraphForArtifact(ctx, "github.com/foo", "main")
	if !errors.Is(err, ports.ErrArtifactNotFound) {
		t.Errorf("GraphForArtifact() error = %v; want errors.Is(err, ports.ErrArtifactNotFound)", err)
	}
}

// TestNewStorage_UnknownStorageEnv_Fatals verifies that an unrecognised
// HYLLA_UI_STORAGE value causes the process to exit non-zero via log.Fatal.
// Option A: subprocess test — see TestNewStorage_MalformedPoolSize_Fatals for pattern.
func TestNewStorage_UnknownStorageEnv_Fatals(t *testing.T) {
	if os.Getenv("FATAL_SUBPROCESS_TEST") == "unknown_storage" {
		ctx := context.Background()
		_, _ = newStorage(ctx) //nolint:errcheck // fatal branch; return is unreachable
		return
	}

	cmd := exec.Command(os.Args[0], "-test.run=TestNewStorage_UnknownStorageEnv_Fatals", "-test.v")
	cmd.Env = append(
		os.Environ(),
		"FATAL_SUBPROCESS_TEST=unknown_storage",
		"HYLLA_UI_STORAGE=banana",
	)
	err := cmd.Run()
	if err == nil {
		t.Fatal("expected subprocess to exit non-zero due to log.Fatal; got exit 0")
	}
}
