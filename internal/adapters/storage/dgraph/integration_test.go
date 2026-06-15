//go:build integration

// Package dgraph_test — integration_test.go exercises the *Adapter against a
// live DGraph standalone container spun up via testcontainers-go. The build
// tag `integration` keeps this file out of the default `mage check` run; it
// compiles + executes only under `mage integration` (which sets
// HYLLA_INTEGRATION=1 and passes -tags=integration to the child go-test
// process).
//
// Coverage (per droplet_11_6 acceptance criteria A5 + A6 + A7):
//
//   - All 9 ports.StoragePort methods are exercised end-to-end against a real
//     DGraph instance: UpsertArtifact, DeleteArtifact, WriteNode, WriteNodes,
//     WriteEdge, WriteEdges, ReadNode, QueryNodes, Close.
//   - Close-then-call: every method returns the closed-adapter error after
//     Close(); the sentinel propagation verifies the per-method checkOpen()
//     guards declared in client.go, node.go, edge.go, batch.go, query.go.
//   - QueryNodes ArtifactRef scope isolation (root CE-4): the test seeds two
//     distinct artifact refs, queries one, asserts the other artifact's nodes
//     are NOT returned. Cross-scope bleed would surface as a hard failure.
//   - Batch partial failure via errors.As(*batch.Result[ports.Edge]) (root
//     CE-5 + δ+ adoption): an edge batch containing one valid and one
//     forward-only-violating edge is submitted; the test asserts errors.As
//     into *batch.Result[ports.Edge] succeeds and that the structured payload
//     identifies the failed edge.
//
// Container tag (droplet_11_6 AC A3 + A4): the image is pinned to the literal
// tag dgraph/standalone:v25.0.0. NO :latest, NO floating tag. The builder
// verified this is a shipped v25 release at droplet start; the tag matches
// the dgo/v250 module the adapter imports.
//
// Authoritative source: SPEC §2.10 StoragePort 9-method surface; SPEC §3.1.1
// ArtifactRef foundation key; SPEC §3.1.13 forward-only ingest; root CE-3
// closed-flag invariant; root CE-4 ArtifactRef scope isolation; root CE-5
// δ+ batch.Result[T any] adoption; droplet_11_6 ACs A2/A3/A5/A6/A7.
package dgraph_test

import (
	"context"
	"errors"
	"fmt"
	"os"
	"testing"
	"time"

	"github.com/testcontainers/testcontainers-go"
	"github.com/testcontainers/testcontainers-go/wait"

	"github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/batch"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// sharedDgraphEndpoint is set once by TestMain and reused by every test in the
// package. A single container per package run eliminates per-test container
// churn that caused flaky "server not ready / EOF" failures under v25.3.5.
var sharedDgraphEndpoint string

// dgraphImage is the pinned DGraph standalone container image used by every
// integration test in this file. Per droplet_11_6 AC A3 + A4 the tag is a
// concrete v25.X.Y release (NOT :latest, NOT a floating major / minor) so
// the test fixture is byte-reproducible and a future DGraph release cannot
// silently change behavior under the rebuild's integration suite.
//
// Tag selection (recorded for the droplet's completion-notes audit trail):
// v25.3.5 is a shipped v25 release; it matches the dgo/v250 client module
// the adapter imports (github.com/dgraph-io/dgo/v250). Updates to a later
// v25.X.Y land via an explicit edit to this literal — never via a floating
// tag.
const dgraphImage = "dgraph/standalone:v25.3.5"

// integrationEnvVar gates the suite at the env-layer per AC A8: even with
// -tags=integration set, callers must opt in by exporting HYLLA_INTEGRATION=1.
// `mage integration` does this automatically. A bare `go test
// -tags=integration` outside the mage target short-circuits via t.Skip so
// developer machines without Docker do not hang on container setup.
const integrationEnvVar = "HYLLA_INTEGRATION"

// containerStartTimeout bounds the wall-clock cost of pulling the DGraph
// image and waiting for the standalone process to accept gRPC connections.
// 300s accommodates v25.3.5 which needs longer to fully stabilize under
// concurrent container load; still fails fast on a stuck daemon rather than
// letting the test hang for the full -timeout=30m.
const containerStartTimeout = 300 * time.Second

// TestMain starts ONE shared DGraph container for the entire package test run,
// sets sharedDgraphEndpoint, runs the suite, then terminates the container.
// This eliminates per-test container churn that caused flaky "server not ready
// / EOF" failures under v25.3.5 standalone with -p 1.
func TestMain(m *testing.M) {
	if os.Getenv(integrationEnvVar) != "1" {
		// Not an integration run — execute tests immediately (they will
		// self-skip via requireIntegration).
		os.Exit(m.Run())
	}

	ctx := context.Background()
	req := testcontainers.ContainerRequest{
		Image:        dgraphImage,
		ExposedPorts: []string{"9080/tcp", "8080/tcp"},
		WaitingFor: wait.ForAll(
			wait.ForListeningPort("9080/tcp").WithStartupTimeout(containerStartTimeout),
			wait.ForHTTP("/health").WithPort("8080/tcp").WithStartupTimeout(containerStartTimeout),
			wait.ForLog("Server is ready").WithStartupTimeout(containerStartTimeout),
		).WithDeadline(containerStartTimeout),
	}
	container, err := testcontainers.GenericContainer(ctx, testcontainers.GenericContainerRequest{
		ContainerRequest: req,
		Started:          true,
	})
	if err != nil {
		fmt.Fprintf(os.Stderr, "TestMain: start dgraph container: %v\n", err)
		os.Exit(1)
	}

	host, err := container.Host(ctx)
	if err != nil {
		fmt.Fprintf(os.Stderr, "TestMain: container host: %v\n", err)
		_ = container.Terminate(context.Background())
		os.Exit(1)
	}
	port, err := container.MappedPort(ctx, "9080/tcp")
	if err != nil {
		fmt.Fprintf(os.Stderr, "TestMain: mapped port: %v\n", err)
		_ = container.Terminate(context.Background())
		os.Exit(1)
	}
	endpoint := fmt.Sprintf("%s:%s", host, port.Port())

	if err := probeDgraphServing(ctx, endpoint); err != nil {
		fmt.Fprintf(os.Stderr, "TestMain: dgraph readiness probe failed: %v\n", err)
		_ = container.Terminate(context.Background())
		os.Exit(1)
	}

	sharedDgraphEndpoint = endpoint
	code := m.Run()
	_ = container.Terminate(context.Background()) // best-effort
	os.Exit(code)
}

// requireIntegration short-circuits the test when HYLLA_INTEGRATION is not
// set to "1". Centralized so every TestX function uses the same gate.
func requireIntegration(t *testing.T) {
	t.Helper()
	if os.Getenv(integrationEnvVar) != "1" {
		t.Skipf("integration test skipped: %s != 1", integrationEnvVar)
	}
}

// probeDgraphServing polls the dgraph adapter until NewAdapter (which applies
// the DQL schema via Alter) succeeds AND a ReadArtifact probe call returns nil
// or ErrArtifactNotFound. It then confirms that a second consecutive NewAdapter
// call also succeeds — guarding against the "errIndexingInProgress" window that
// v25.3.5 opens between an Alter returning OK and DGraph finishing background
// index build. Tests call NewAdapter themselves so the probe must drain that
// window before returning. Backs off exponentially (cap 4s) for up to
// containerStartTimeout. Returns an error (not t.Fatalf) for use in TestMain.
func probeDgraphServing(ctx context.Context, endpoint string) error {
	deadline := time.Now().Add(containerStartTimeout)
	backoff := 500 * time.Millisecond
	var lastErr error
	cfg := dgraph.Config{Endpoint: endpoint, PoolSize: 2, ConnectTimeout: 10 * time.Second}

	// Phase 1: wait until NewAdapter + ReadArtifact succeed.
	for time.Now().Before(deadline) {
		a, err := dgraph.NewAdapter(ctx, cfg)
		if err == nil {
			_, rerr := a.ReadArtifact(ctx, core.ArtifactRef{ArtifactID: "readiness-probe", Branch: "main"})
			_ = a.Close()
			if rerr == nil || errors.Is(rerr, ports.ErrArtifactNotFound) {
				break
			}
			lastErr = rerr
		} else {
			lastErr = err
		}
		time.Sleep(backoff)
		if backoff < 4*time.Second {
			backoff *= 2
		}
	}
	if time.Now().After(deadline) {
		return fmt.Errorf("dgraph never became ready within %s (phase 1): %w", containerStartTimeout, lastErr)
	}

	// Phase 2: confirm a second NewAdapter call (another Alter round) also
	// succeeds — this drains the errIndexingInProgress window before any test
	// fires its own NewAdapter call.
	backoff = 500 * time.Millisecond
	for time.Now().Before(deadline) {
		a, err := dgraph.NewAdapter(ctx, cfg)
		if err == nil {
			_ = a.Close()
			return nil // both phases passed; indexing settled
		}
		lastErr = err
		time.Sleep(backoff)
		if backoff < 4*time.Second {
			backoff *= 2
		}
	}
	return fmt.Errorf("dgraph indexing did not settle within %s (phase 2): %w", containerStartTimeout, lastErr)
}

// newAdapter constructs the *Adapter against the supplied gRPC endpoint with
// adapter-friendly defaults: a pool size of 4 (enough for batch fan-out) and
// a 30s connect timeout for the initial Alter() schema apply. Returns the
// adapter and arranges Close via t.Cleanup so every test path closes the
// gRPC client regardless of outcome (including failure paths).
//
// NewAdapter calls Alter to apply the DQL schema; when parallel tests run
// concurrently against the shared container, DGraph v25.3.5 may return
// errIndexingInProgress while a prior Alter's background index build is in
// flight. newAdapter backs off and retries up to 60s to absorb that window
// without failing the test prematurely.
func newAdapter(ctx context.Context, t *testing.T, endpoint string) *dgraph.Adapter {
	t.Helper()
	cfg := dgraph.Config{
		Endpoint:       endpoint,
		PoolSize:       4,
		ConnectTimeout: 30 * time.Second,
	}
	deadline := time.Now().Add(60 * time.Second)
	backoff := 500 * time.Millisecond
	var a *dgraph.Adapter
	var lastErr error
	for time.Now().Before(deadline) {
		var err error
		a, err = dgraph.NewAdapter(ctx, cfg)
		if err == nil {
			break
		}
		lastErr = err
		time.Sleep(backoff)
		if backoff < 4*time.Second {
			backoff *= 2
		}
	}
	if a == nil {
		t.Fatalf("new adapter: %v", lastErr)
	}
	t.Cleanup(func() {
		if err := a.Close(); err != nil {
			// Close is idempotent and safe to invoke twice; some tests
			// close explicitly to assert post-close behavior. The cleanup
			// invocation MAY no-op silently in that case.
			t.Logf("adapter close in cleanup: %v", err)
		}
	})
	return a
}

// sampleNode returns a ports.Node populated with the minimum coherent field
// set for a code.* row. The Kind / *Ext pairing matches NodeCore.Validate's
// expectations so the adapter accepts the row on WriteNode. As of drop_020,
// the returned node also carries the locator bundle: Position, FilePath,
// region/file hashes, Signature, and Visibility per SPEC §6.7.5.
func sampleNode(ref core.ArtifactRef, id string, versionStart int64) ports.Node {
	return ports.Node{
		Core: ports.NodeCore{
			ID:          id,
			ArtifactRef: ref,
			Version:     core.Version{Start: versionStart, End: core.OpenVersionEnd},
			Kind:        "code.Block",
			Summary:     "integration sample",
			Language:    "go",
			Position: &core.Position{
				StartByte: 10,
				EndByte:   42,
				StartLine: 2,
				EndLine:   4,
				StartCol:  0,
				EndCol:    8,
			},
			FilePath:     "src/main.go",
			RegionHash:   "deadbeefdeadbeef",
			FileRawHash:  "c0ffeedeadbeef00",
			FileNormHash: "cafebabecafebabe",
		},
		CodeExt: &ports.CodeNodeExt{
			PackageImportPath: "github.com/example/pkg",
			LanguageID:        "go",
			Signature:         "func SampleFunc() string",
			Visibility:        "public",
		},
	}
}

// sampleEdge returns a ports.Edge with the minimum coherent field set for
// Edge.Validate to pass. Per droplet_11_3 R3 (2026-05-22) Edge.Validate
// requires ArtifactRef.ArtifactID + ArtifactRef.Branch non-empty, so callers
// supply the scope explicitly to keep the test edges aligned with the
// per-artifact scope under test.
//
// Per droplet_45_2a, ConfidenceTier is required and must be one of the three
// defined constants (EXTRACTED, INFERRED, AMBIGUOUS); we default to EXTRACTED
// for sample edges.
func sampleEdge(ref core.ArtifactRef, src, tgt string, versionStart int64) ports.Edge {
	return ports.Edge{
		SourceNodeID:   src,
		TargetNodeID:   tgt,
		RelationKind:   "implements",
		AlgoProvenance: "human-curated",
		AlgoConfidence: 1.0,
		ArtifactRef:    ref,
		Version:        core.Version{Start: versionStart, End: core.OpenVersionEnd},
		ConfidenceTier: ports.EXTRACTED,
	}
}

// TestIntegration_AllNineMethods walks every StoragePort method against a
// live DGraph container per droplet_11_6 AC A5. The flow seeds an artifact,
// writes nodes (single + batch), writes edges (single + batch), reads back
// the node, queries the artifact scope, deletes the artifact, and Close()s
// the adapter. Each step asserts a happy-path outcome; the dedicated
// negative-path tests (scope isolation, batch partial failure, post-close
// errors) live in their own TestX functions below.
func TestIntegration_AllNineMethods(t *testing.T) {
	requireIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	endpoint := sharedDgraphEndpoint
	a := newAdapter(ctx, t, endpoint)

	ref := core.ArtifactRef{
		ArtifactID: "github.com/example/integration-all-9",
		Branch:     "main",
	}

	// 1. UpsertArtifact — create the artifact scope.
	if err := a.UpsertArtifact(ctx, ref, ports.ArtifactMeta{
		SourceURL:       "https://github.com/example/integration",
		IngestTimestamp: time.Now().UTC(),
		ContentHash:     "sha256:deadbeef",
		Description:     "integration test artifact",
	}); err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}

	// 2. WriteNode — single-row write.
	nodeA := sampleNode(ref, "node-a", 1)
	if err := a.WriteNode(ctx, nodeA); err != nil {
		t.Fatalf("WriteNode: %v", err)
	}

	// 3. WriteNodes — batch write.
	batchNodes := []ports.Node{
		sampleNode(ref, "node-b", 1),
		sampleNode(ref, "node-c", 1),
	}
	if err := a.WriteNodes(ctx, batchNodes); err != nil {
		t.Fatalf("WriteNodes: %v", err)
	}

	// 4. WriteEdge — single-row write.
	edgeAB := sampleEdge(ref, "node-a", "node-b", 1)
	if err := a.WriteEdge(ctx, edgeAB); err != nil {
		t.Fatalf("WriteEdge: %v", err)
	}

	// 5. WriteEdges — batch write.
	batchEdges := []ports.Edge{
		sampleEdge(ref, "node-a", "node-c", 1),
		sampleEdge(ref, "node-b", "node-c", 1),
	}
	if err := a.WriteEdges(ctx, batchEdges); err != nil {
		t.Fatalf("WriteEdges: %v", err)
	}

	// 6. ReadNode — single-row read of node-a.
	got, err := a.ReadNode(ctx, ref, "node-a")
	if err != nil {
		t.Fatalf("ReadNode: %v", err)
	}
	if got.Core.ID != "node-a" {
		t.Fatalf("ReadNode: got ID %q, want %q", got.Core.ID, "node-a")
	}
	if got.Core.ArtifactRef != ref {
		t.Fatalf("ReadNode: got ArtifactRef %v, want %v", got.Core.ArtifactRef, ref)
	}

	// Locator bundle round-trip (drop_020): assert Position, FilePath, and
	// all three file hashes survive the WriteNode → ReadNode cycle per SPEC §6.7.5.
	if got.Core.Position == nil {
		t.Fatalf("ReadNode: got Position nil, want non-nil")
	}
	if got.Core.Position.StartByte != 10 {
		t.Fatalf("ReadNode: got Position.StartByte %d, want 10", got.Core.Position.StartByte)
	}
	if got.Core.Position.EndByte != 42 {
		t.Fatalf("ReadNode: got Position.EndByte %d, want 42", got.Core.Position.EndByte)
	}
	if got.Core.Position.StartLine != 2 {
		t.Fatalf("ReadNode: got Position.StartLine %d, want 2", got.Core.Position.StartLine)
	}
	if got.Core.Position.EndLine != 4 {
		t.Fatalf("ReadNode: got Position.EndLine %d, want 4", got.Core.Position.EndLine)
	}
	if got.Core.Position.StartCol != 0 {
		t.Fatalf("ReadNode: got Position.StartCol %d, want 0", got.Core.Position.StartCol)
	}
	if got.Core.Position.EndCol != 8 {
		t.Fatalf("ReadNode: got Position.EndCol %d, want 8", got.Core.Position.EndCol)
	}
	if got.Core.FilePath != "src/main.go" {
		t.Fatalf("ReadNode: got FilePath %q, want %q", got.Core.FilePath, "src/main.go")
	}
	if got.Core.RegionHash != "deadbeefdeadbeef" {
		t.Fatalf("ReadNode: got RegionHash %q, want %q", got.Core.RegionHash, "deadbeefdeadbeef")
	}
	if got.Core.FileRawHash != "c0ffeedeadbeef00" {
		t.Fatalf("ReadNode: got FileRawHash %q, want %q", got.Core.FileRawHash, "c0ffeedeadbeef00")
	}
	if got.Core.FileNormHash != "cafebabecafebabe" {
		t.Fatalf("ReadNode: got FileNormHash %q, want %q", got.Core.FileNormHash, "cafebabecafebabe")
	}

	// CodeNodeExt Signature and Visibility (drop_020): assert they survive
	// the round-trip as well per SPEC §4.2.2.
	if got.CodeExt == nil {
		t.Fatalf("ReadNode: got CodeExt nil, want non-nil")
	}
	if got.CodeExt.Signature != "func SampleFunc() string" {
		t.Fatalf("ReadNode: got Signature %q, want %q", got.CodeExt.Signature, "func SampleFunc() string")
	}
	if got.CodeExt.Visibility != "public" {
		t.Fatalf("ReadNode: got Visibility %q, want %q", got.CodeExt.Visibility, "public")
	}

	// 7. QueryNodes — artifact-scoped collection read.
	rows, err := a.QueryNodes(ctx, ports.NodeQuery{ArtifactRef: ref})
	if err != nil {
		t.Fatalf("QueryNodes: %v", err)
	}
	if len(rows) < 3 {
		t.Fatalf("QueryNodes: got %d rows, want >= 3 (node-a, node-b, node-c)", len(rows))
	}

	// 8. DeleteArtifact — cascade delete.
	if err := a.DeleteArtifact(ctx, ref); err != nil {
		t.Fatalf("DeleteArtifact: %v", err)
	}

	// After delete, ReadNode returns ports.ErrArtifactNotFound for the
	// previously-readable node — never (Node{}, nil).
	if _, err := a.ReadNode(ctx, ref, "node-a"); !errors.Is(err, ports.ErrArtifactNotFound) {
		t.Fatalf("ReadNode after delete: got %v, want errors.Is(ErrArtifactNotFound)", err)
	}

	// 9. Close — idempotent shutdown.
	if err := a.Close(); err != nil {
		t.Fatalf("Close: %v", err)
	}
	// Second Close is a no-op per Adapter.Close docstring.
	if err := a.Close(); err != nil {
		t.Fatalf("Close (second): %v", err)
	}
}

// TestIntegration_QueryEdges_RoundTrip asserts the edge-read surface against a
// live DGraph container: write nodes + edges, then query the edges back via
// StoragePort.QueryEdges filtered by SourceNodeID and by RelationKind, proving
// the server-side scope + type(Edge) + edge_version_end filters and the optional
// refinement filters select the right rows. Symmetric with the QueryNodes
// integration coverage. Per the cross-cutting edge-read slice.
func TestIntegration_QueryEdges_RoundTrip(t *testing.T) {
	requireIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	endpoint := sharedDgraphEndpoint
	a := newAdapter(ctx, t, endpoint)

	ref := core.ArtifactRef{ArtifactID: "github.com/example/query-edges", Branch: "main"}
	if err := a.UpsertArtifact(ctx, ref, ports.ArtifactMeta{IngestTimestamp: time.Now().UTC()}); err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}

	// Seed three nodes so the edges have valid endpoints.
	for _, id := range []string{"src", "mid", "dst"} {
		if err := a.WriteNode(ctx, sampleNode(ref, id, 1)); err != nil {
			t.Fatalf("WriteNode %s: %v", id, err)
		}
	}

	// Two edges from src: src->mid (implements), src->dst (cites). One edge
	// into src: dst->src (implements).
	srcMid := sampleEdge(ref, "src", "mid", 1) // implements
	srcDst := ports.Edge{
		SourceNodeID:   "src",
		TargetNodeID:   "dst",
		RelationKind:   "cites",
		AlgoProvenance: "human-curated",
		AlgoConfidence: 1.0,
		ConfidenceTier: ports.EXTRACTED,
		ArtifactRef:    ref,
		Version:        core.Version{Start: 1, End: core.OpenVersionEnd},
	}
	dstSrc := sampleEdge(ref, "dst", "src", 1) // implements
	for _, e := range []ports.Edge{srcMid, srcDst, dstSrc} {
		if err := a.WriteEdge(ctx, e); err != nil {
			t.Fatalf("WriteEdge %s->%s: %v", e.SourceNodeID, e.TargetNodeID, err)
		}
	}

	// QueryEdges scoped to the artifact, filtered by SourceNodeID=src → 2 edges.
	outEdges, err := a.QueryEdges(ctx, ports.EdgeQuery{ArtifactRef: ref, SourceNodeID: "src"})
	if err != nil {
		t.Fatalf("QueryEdges by source: %v", err)
	}
	if len(outEdges) != 2 {
		t.Fatalf("QueryEdges source=src: got %d edges, want 2", len(outEdges))
	}
	for _, e := range outEdges {
		if e.SourceNodeID != "src" {
			t.Fatalf("QueryEdges source filter leaked edge from %q", e.SourceNodeID)
		}
		if e.ArtifactRef != ref {
			t.Fatalf("QueryEdges source filter: cross-scope bleed, got ref %v", e.ArtifactRef)
		}
	}

	// QueryEdges filtered by RelationKind=implements → src->mid + dst->src.
	implEdges, err := a.QueryEdges(ctx, ports.EdgeQuery{ArtifactRef: ref, RelationKind: "implements"})
	if err != nil {
		t.Fatalf("QueryEdges by relation: %v", err)
	}
	if len(implEdges) != 2 {
		t.Fatalf("QueryEdges relation=implements: got %d edges, want 2", len(implEdges))
	}
	for _, e := range implEdges {
		if e.RelationKind != "implements" {
			t.Fatalf("QueryEdges relation filter leaked %q edge", e.RelationKind)
		}
	}

	// Combined source=src AND relation=cites → exactly src->dst.
	combined, err := a.QueryEdges(ctx, ports.EdgeQuery{
		ArtifactRef: ref, SourceNodeID: "src", RelationKind: "cites",
	})
	if err != nil {
		t.Fatalf("QueryEdges combined: %v", err)
	}
	if len(combined) != 1 {
		t.Fatalf("QueryEdges combined: got %d edges, want 1", len(combined))
	}
	if combined[0].TargetNodeID != "dst" {
		t.Fatalf("QueryEdges combined: got target %q, want dst", combined[0].TargetNodeID)
	}
}

// TestIntegration_QueryNodes_ArtifactRefScopeIsolation asserts the server-side
// scope filter declared in query.go's buildQueryNodesDQL: a QueryNodes call
// scoped to one artifact MUST NOT return rows from a different artifact. Per
// droplet_11_6 AC A6 + root CE-4: write nodes under two distinct refs, query
// one, prove the other's nodes are absent from the result set.
func TestIntegration_QueryNodes_ArtifactRefScopeIsolation(t *testing.T) {
	requireIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	endpoint := sharedDgraphEndpoint
	a := newAdapter(ctx, t, endpoint)

	refA := core.ArtifactRef{ArtifactID: "github.com/example/scope-a", Branch: "main"}
	refB := core.ArtifactRef{ArtifactID: "github.com/example/scope-b", Branch: "main"}

	for _, r := range []core.ArtifactRef{refA, refB} {
		if err := a.UpsertArtifact(ctx, r, ports.ArtifactMeta{
			IngestTimestamp: time.Now().UTC(),
		}); err != nil {
			t.Fatalf("UpsertArtifact %s: %v", r.ArtifactID, err)
		}
	}

	// Seed two nodes per ref so the result set is non-trivially sized.
	if err := a.WriteNode(ctx, sampleNode(refA, "a-1", 1)); err != nil {
		t.Fatalf("WriteNode refA a-1: %v", err)
	}
	if err := a.WriteNode(ctx, sampleNode(refA, "a-2", 1)); err != nil {
		t.Fatalf("WriteNode refA a-2: %v", err)
	}
	if err := a.WriteNode(ctx, sampleNode(refB, "b-1", 1)); err != nil {
		t.Fatalf("WriteNode refB b-1: %v", err)
	}
	if err := a.WriteNode(ctx, sampleNode(refB, "b-2", 1)); err != nil {
		t.Fatalf("WriteNode refB b-2: %v", err)
	}

	// Query refA. The result set MUST contain only refA's nodes.
	rowsA, err := a.QueryNodes(ctx, ports.NodeQuery{ArtifactRef: refA})
	if err != nil {
		t.Fatalf("QueryNodes refA: %v", err)
	}
	if len(rowsA) == 0 {
		t.Fatalf("QueryNodes refA: got 0 rows, want >= 2 (a-1, a-2)")
	}
	for _, n := range rowsA {
		if n.Core.ArtifactRef != refA {
			t.Fatalf(
				"QueryNodes refA: cross-scope bleed — got node %q with ref %v, want only ref %v",
				n.Core.ID, n.Core.ArtifactRef, refA,
			)
		}
		if n.Core.ID != "a-1" && n.Core.ID != "a-2" {
			t.Fatalf("QueryNodes refA: unexpected node ID %q (should be a-1 or a-2)", n.Core.ID)
		}
	}

	// Symmetry check: querying refB must NOT return refA's nodes.
	rowsB, err := a.QueryNodes(ctx, ports.NodeQuery{ArtifactRef: refB})
	if err != nil {
		t.Fatalf("QueryNodes refB: %v", err)
	}
	for _, n := range rowsB {
		if n.Core.ArtifactRef != refB {
			t.Fatalf(
				"QueryNodes refB: cross-scope bleed — got node %q with ref %v, want only ref %v",
				n.Core.ID, n.Core.ArtifactRef, refB,
			)
		}
	}
}

// TestIntegration_WriteEdges_PartialFailure asserts the δ+ batch contract per
// droplet_11_6 AC A7: when WriteEdges encounters a mid-batch failure after
// validation passes, the returned error MUST unwrap to *batch.Result[ports.Edge]
// via errors.As. The Failed slice MUST identify the offending input edge so
// callers can retry exactly the failed items.
//
// Trigger: a forward-only violation. Seed an edge at version 5, then submit
// a batch containing a valid edge plus a rewind-violating edge with
// version_start = 1. The valid edge commits; the rewind edge fails per
// SPEC §3.1.13. The batch.Result[ports.Edge] payload carries Succeeded[1]
// with the valid edge and Failed[1] with the rewind edge.
func TestIntegration_WriteEdges_PartialFailure(t *testing.T) {
	requireIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	endpoint := sharedDgraphEndpoint
	a := newAdapter(ctx, t, endpoint)

	ref := core.ArtifactRef{ArtifactID: "github.com/example/batch-partial", Branch: "main"}
	if err := a.UpsertArtifact(ctx, ref, ports.ArtifactMeta{IngestTimestamp: time.Now().UTC()}); err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}

	// Seed source/target nodes so the edges have valid endpoints.
	if err := a.WriteNode(ctx, sampleNode(ref, "src", 1)); err != nil {
		t.Fatalf("WriteNode src: %v", err)
	}
	if err := a.WriteNode(ctx, sampleNode(ref, "tgt", 1)); err != nil {
		t.Fatalf("WriteNode tgt: %v", err)
	}

	// Submit a batch with one valid edge and one edge that will fail at
	// the live mutation layer. We trigger the failure via an
	// intentionally-broken RelationKind passed through an existing-edge
	// upsert path: the second edge reuses the same (src, tgt) pair with
	// a rewinding version_start. The forward-only enforcement at the
	// adapter rejects the rewind; the first edge commits.
	//
	// Step 1: seed the (src, tgt, implements) edge at version 5 so the
	// forward-only check has a baseline to compare against.
	if err := a.WriteEdge(ctx, sampleEdge(ref, "src", "tgt", 5)); err != nil {
		t.Fatalf("WriteEdge baseline: %v", err)
	}

	// Step 2: batch of two — one valid (different relation, no conflict)
	// and one rewinding (same relation as baseline, lower version).
	validEdge := ports.Edge{
		SourceNodeID:   "src",
		TargetNodeID:   "tgt",
		RelationKind:   "cites",
		AlgoProvenance: "human-curated",
		AlgoConfidence: 1.0,
		ConfidenceTier: ports.EXTRACTED,
		ArtifactRef:    ref,
		Version:        core.Version{Start: 1, End: core.OpenVersionEnd},
	}
	rewindEdge := ports.Edge{
		SourceNodeID:   "src",
		TargetNodeID:   "tgt",
		RelationKind:   "implements", // same as baseline
		AlgoProvenance: "human-curated",
		AlgoConfidence: 1.0,
		ConfidenceTier: ports.EXTRACTED,
		ArtifactRef:    ref,
		Version:        core.Version{Start: 1, End: core.OpenVersionEnd}, // rewinds baseline's start=5
	}

	err := a.WriteEdges(ctx, []ports.Edge{validEdge, rewindEdge})
	if err == nil {
		// R4 (2026-05-22) — fail loudly per [[fail-loud-always]]: a nil
		// error here means the live partial-failure path is silently
		// absent, which is a regression. The prior `t.Skip` here meant
		// a code change removing forward-only enforcement at the edge
		// layer would leave `mage check` green even though the contract
		// is broken. WriteEdge's forward-only check (edge.go:116-121)
		// MUST reject the rewindEdge against the baseline seeded above,
		// causing WriteEdges to surface a *batch.Result[ports.Edge]
		// with a non-empty Failed slice. If WriteEdges returns nil the
		// partial-failure contract is unenforced — fail the suite.
		t.Fatal("WriteEdges returned nil; expected *batch.Result[ports.Edge] partial-failure surfacing the rewind edge against the seeded baseline (forward-only enforcement regression)")
	}

	var result *batch.Result[ports.Edge]
	if !errors.As(err, &result) {
		t.Fatalf("WriteEdges: errors.As to *batch.Result[ports.Edge] failed, got err = %v (%T)", err, err)
	}
	if len(result.Failed) == 0 {
		t.Fatalf("WriteEdges: batch.Result.Failed is empty, expected >= 1 entry")
	}
	// At least one Failed entry carries the rewind edge.
	foundRewind := false
	for _, f := range result.Failed {
		if f.Item.RelationKind == "implements" && f.Item.Version.Start == 1 {
			foundRewind = true
			if f.Err == nil {
				t.Fatalf("WriteEdges: batch.Failure for rewind edge carries nil Err")
			}
			break
		}
	}
	if !foundRewind {
		t.Fatalf("WriteEdges: batch.Result.Failed did not include the rewind edge; got %+v", result.Failed)
	}
}

// TestIntegration_CloseThenCall asserts droplet_11_6 AC A5's closed-adapter
// behavior: after Close(), every StoragePort method returns the closed-error
// surface from checkOpen() declared in client.go. The assertion uses an
// error-substring match on "closed" since the sentinel is package-private
// (errClosed) and ports does not re-export it; callers detect closure by
// stable error text plus error-text discipline per the package docstring.
func TestIntegration_CloseThenCall(t *testing.T) {
	requireIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	endpoint := sharedDgraphEndpoint
	// Note: NOT using newAdapter's t.Cleanup-managed adapter because we
	// close explicitly before the per-method assertions and want full
	// control over the lifecycle. The cleanup-Close in newAdapter is
	// idempotent so re-using it would also be fine, but constructing
	// directly here keeps the test self-contained.
	//
	// Retry loop absorbs errIndexingInProgress when parallel tests race
	// DGraph's background index build triggered by concurrent Alter calls.
	cfg := dgraph.Config{
		Endpoint:       endpoint,
		PoolSize:       4,
		ConnectTimeout: 30 * time.Second,
	}
	var a *dgraph.Adapter
	{
		dl := time.Now().Add(60 * time.Second)
		bo := 500 * time.Millisecond
		var lastErr error
		for time.Now().Before(dl) {
			var err error
			a, err = dgraph.NewAdapter(ctx, cfg)
			if err == nil {
				break
			}
			lastErr = err
			time.Sleep(bo)
			if bo < 4*time.Second {
				bo *= 2
			}
		}
		if a == nil {
			t.Fatalf("new adapter: %v", lastErr)
		}
	}

	// Close immediately.
	if err := a.Close(); err != nil {
		t.Fatalf("Close: %v", err)
	}

	ref := core.ArtifactRef{ArtifactID: "github.com/example/closed", Branch: "main"}

	// Every method must reject the call after Close. Each table entry
	// names the method (for failure-message clarity) and the closure that
	// invokes the method against the closed adapter.
	cases := []struct {
		name string
		fn   func() error
	}{
		{
			name: "UpsertArtifact",
			fn:   func() error { return a.UpsertArtifact(ctx, ref, ports.ArtifactMeta{}) },
		},
		{
			name: "DeleteArtifact",
			fn:   func() error { return a.DeleteArtifact(ctx, ref) },
		},
		{
			name: "WriteNode",
			fn:   func() error { return a.WriteNode(ctx, sampleNode(ref, "n", 1)) },
		},
		{
			name: "WriteNodes",
			fn:   func() error { return a.WriteNodes(ctx, []ports.Node{sampleNode(ref, "n", 1)}) },
		},
		{
			name: "WriteEdge",
			fn:   func() error { return a.WriteEdge(ctx, sampleEdge(ref, "s", "t", 1)) },
		},
		{
			name: "WriteEdges",
			fn:   func() error { return a.WriteEdges(ctx, []ports.Edge{sampleEdge(ref, "s", "t", 1)}) },
		},
		{
			name: "ReadNode",
			fn:   func() error { _, err := a.ReadNode(ctx, ref, "n"); return err },
		},
		{
			name: "QueryNodes",
			fn: func() error {
				_, err := a.QueryNodes(ctx, ports.NodeQuery{ArtifactRef: ref})
				return err
			},
		},
		{
			name: "QueryEdges",
			fn: func() error {
				_, err := a.QueryEdges(ctx, ports.EdgeQuery{ArtifactRef: ref})
				return err
			},
		},
	}

	for _, c := range cases {
		c := c
		t.Run(c.name, func(t *testing.T) {
			err := c.fn()
			if err == nil {
				t.Fatalf("%s: got nil error on closed adapter, want closed-error", c.name)
			}
			// The closed sentinel is package-private to dgraph; we assert
			// the error text contains "closed" so the per-method guards
			// are observably wiring back to checkOpen().
			if !containsClosed(err) {
				t.Fatalf("%s: got %v, want error containing %q", c.name, err, "closed")
			}
		})
	}

	// Close itself is idempotent: calling Close on an already-closed
	// adapter returns nil per client.go's Close docstring.
	if err := a.Close(); err != nil {
		t.Fatalf("Close (second): got %v, want nil (idempotent close)", err)
	}
}

// TestIntegration_WriteNode_IdempotentUpsert proves the query-before-mutate
// ordering contract for WriteNode against a live DGraph: writing the SAME
// (artifact_id, branch, node_id) identity twice must yield exactly ONE
// physical row in DGraph with the LATEST written field values — not two
// duplicate rows. This is the real-DGraph proof of the idempotent-upsert
// mechanism (lookupNodeUpsert → uid binding → in-place SetJson update) that
// the unit-level DQL-observer test witnesses only at the DQL layer.
//
// Ordering invariant surfaced here: the adapter issues a QueryWithVars BEFORE
// each Mutate (to fetch the existing uid + enforce forward-only). A regression
// that skipped the pre-mutate lookup would always insert a blank node — the
// second write would add a second row, making QueryNodes return 2 nodes for
// the same identity. We assert QueryNodes returns exactly 1 node after two
// sequential writes to the same identity, which can only be true if the
// in-place upsert path fired correctly (i.e., the query ran before the mutate
// and bound the existing uid).
func TestIntegration_WriteNode_IdempotentUpsert(t *testing.T) {
	requireIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	a := newAdapter(ctx, t, sharedDgraphEndpoint)

	ref := core.ArtifactRef{
		ArtifactID: "github.com/example/idempotent-upsert",
		Branch:     "main",
	}

	// Seed the artifact scope so nodes have a valid parent.
	if err := a.UpsertArtifact(ctx, ref, ports.ArtifactMeta{
		IngestTimestamp: time.Now().UTC(),
		Description:     "idempotent-upsert integration test",
	}); err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}

	// First write — inserts a fresh node row (blank-node path).
	nodeFirst := ports.Node{
		Core: ports.NodeCore{
			ID:          "func.IdempotentTarget",
			ArtifactRef: ref,
			Version:     core.Version{Start: 1, End: core.OpenVersionEnd},
			Kind:        "code.Block",
			Summary:     "first write summary",
			Language:    "go",
		},
		CodeExt: &ports.CodeNodeExt{
			PackageImportPath: "github.com/example/idempotent-upsert/pkg",
			LanguageID:        "go",
		},
	}
	if err := a.WriteNode(ctx, nodeFirst); err != nil {
		t.Fatalf("WriteNode (first): %v", err)
	}

	// Second write — SAME identity (same artifact_id, branch, node_id) with a
	// newer version_start and updated summary. Must update in place rather than
	// inserting a second row.
	nodeSecond := ports.Node{
		Core: ports.NodeCore{
			ID:          "func.IdempotentTarget", // same node identity
			ArtifactRef: ref,
			Version:     core.Version{Start: 2, End: core.OpenVersionEnd},
			Kind:        "code.Block",
			Summary:     "second write summary", // updated field
			Language:    "go",
		},
		CodeExt: &ports.CodeNodeExt{
			PackageImportPath: "github.com/example/idempotent-upsert/pkg",
			LanguageID:        "go",
		},
	}
	if err := a.WriteNode(ctx, nodeSecond); err != nil {
		t.Fatalf("WriteNode (second): %v", err)
	}

	// QueryNodes must return EXACTLY 1 node for this identity — not 2. Two rows
	// would indicate the upsert mechanism is broken (blank-node insert each time),
	// which can only happen if lookupNodeUpsert either did not fire or did not
	// bind the existing uid onto the mutation.
	rows, err := a.QueryNodes(ctx, ports.NodeQuery{ArtifactRef: ref})
	if err != nil {
		t.Fatalf("QueryNodes: %v", err)
	}

	var matchingRows int
	for _, n := range rows {
		if n.Core.ID == "func.IdempotentTarget" {
			matchingRows++
		}
	}
	if matchingRows != 1 {
		t.Fatalf("QueryNodes: got %d rows for func.IdempotentTarget, want exactly 1 (idempotent-upsert broken: second write inserted a duplicate instead of updating in-place)", matchingRows)
	}

	// ReadNode must reflect the LATEST written values (second write fields).
	got, err := a.ReadNode(ctx, ref, "func.IdempotentTarget")
	if err != nil {
		t.Fatalf("ReadNode: %v", err)
	}
	if got.Core.Summary != "second write summary" {
		t.Errorf("ReadNode: got Summary %q, want %q (latest-wins not applied)",
			got.Core.Summary, "second write summary")
	}
	if got.Core.Version.Start != 2 {
		t.Errorf("ReadNode: got Version.Start %d, want 2 (latest-wins not applied)",
			got.Core.Version.Start)
	}
}

// containsClosed reports whether err's chain mentions "closed". The dgraph
// package's errClosed sentinel is unexported, so test code outside the
// package falls back to string inspection for the stable error text declared
// in client.go ("dgraph: adapter closed").
func containsClosed(err error) bool {
	if err == nil {
		return false
	}
	const needle = "closed"
	msg := err.Error()
	for i := 0; i+len(needle) <= len(msg); i++ {
		if msg[i:i+len(needle)] == needle {
			return true
		}
	}
	return false
}
