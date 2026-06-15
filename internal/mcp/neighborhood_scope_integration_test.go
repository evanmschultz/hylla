//go:build integration

// Package mcp integration test for the NEIGHBORHOOD scope mode. It runs against a
// live DGraph standalone container (spun up once per package run via TestMain)
// so the bounded multi-hop BFS exercises the REAL StoragePort QueryEdges/ReadNode
// read path — no behavioral mock. The build tag keeps it out of the default
// `mage check` run; `mage integration` sets HYLLA_INTEGRATION=1 to enable it.
package mcp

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
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/debrief"
	"github.com/evanmschultz/hylla/internal/ports"
)

const (
	mcpIntegrationEnvVar = "HYLLA_INTEGRATION"
	mcpDgraphImage       = "dgraph/standalone:v25.3.5"
	mcpContainerTimeout  = 300 * time.Second
)

// sharedEndpoint is set once by TestMain and reused by every integration test in
// the package.
var sharedEndpoint string

// TestMain starts ONE shared DGraph container for the package test run when
// HYLLA_INTEGRATION=1, sets sharedEndpoint, runs the suite, then terminates the
// container. When the env var is unset the suite runs immediately (tests
// self-skip via requireMCPIntegration).
func TestMain(m *testing.M) {
	if os.Getenv(mcpIntegrationEnvVar) != "1" {
		os.Exit(m.Run())
	}

	ctx := context.Background()
	req := testcontainers.ContainerRequest{
		Image:        mcpDgraphImage,
		ExposedPorts: []string{"9080/tcp", "8080/tcp"},
		WaitingFor: wait.ForAll(
			wait.ForListeningPort("9080/tcp").WithStartupTimeout(mcpContainerTimeout),
			wait.ForHTTP("/health").WithPort("8080/tcp").WithStartupTimeout(mcpContainerTimeout),
			wait.ForLog("Server is ready").WithStartupTimeout(mcpContainerTimeout),
		).WithDeadline(mcpContainerTimeout),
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
	sharedEndpoint = fmt.Sprintf("%s:%s", host, port.Port())

	if err := probeServing(ctx, sharedEndpoint); err != nil {
		fmt.Fprintf(os.Stderr, "TestMain: dgraph readiness probe failed: %v\n", err)
		_ = container.Terminate(context.Background())
		os.Exit(1)
	}

	code := m.Run()
	_ = container.Terminate(context.Background())
	os.Exit(code)
}

// requireMCPIntegration short-circuits the test when HYLLA_INTEGRATION != 1.
func requireMCPIntegration(t *testing.T) {
	t.Helper()
	if os.Getenv(mcpIntegrationEnvVar) != "1" {
		t.Skipf("integration test skipped: %s != 1", mcpIntegrationEnvVar)
	}
}

// probeServing polls NewAdapter + a ReadArtifact probe until DGraph is serving
// and its background index build has settled (two consecutive successful Alter
// rounds), absorbing the v25.3.5 errIndexingInProgress window.
func probeServing(ctx context.Context, endpoint string) error {
	deadline := time.Now().Add(mcpContainerTimeout)
	backoff := 500 * time.Millisecond
	var lastErr error
	cfg := dgraph.Config{Endpoint: endpoint, PoolSize: 2, ConnectTimeout: 10 * time.Second}
	for time.Now().Before(deadline) {
		a, err := dgraph.NewAdapter(ctx, cfg)
		if err == nil {
			_, rerr := a.ReadArtifact(ctx, core.ArtifactRef{ArtifactID: "probe", Branch: "main"})
			_ = a.Close()
			if rerr == nil || errors.Is(rerr, ports.ErrArtifactNotFound) {
				return nil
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
	return fmt.Errorf("dgraph never became ready within %s: %w", mcpContainerTimeout, lastErr)
}

// newMCPAdapter builds a *dgraph.Adapter against the shared endpoint, retrying
// past the errIndexingInProgress window, and arranges Close via t.Cleanup.
func newMCPAdapter(ctx context.Context, t *testing.T) *dgraph.Adapter {
	t.Helper()
	cfg := dgraph.Config{Endpoint: sharedEndpoint, PoolSize: 4, ConnectTimeout: 30 * time.Second}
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
	t.Cleanup(func() { _ = a.Close() })
	return a
}

// codeNode builds a coherent code.Block row with an explicit enrichment status.
func codeNode(ref core.ArtifactRef, id, status string) ports.Node {
	return ports.Node{
		Core: ports.NodeCore{
			ID:               id,
			ArtifactRef:      ref,
			Version:          core.Version{Start: 1, End: core.OpenVersionEnd},
			Kind:             "code.Block",
			Summary:          "summary of " + id,
			Language:         "go",
			EnrichmentStatus: status,
			Position:         &core.Position{StartByte: 0, EndByte: 10, StartLine: 1, EndLine: 2, StartCol: 0, EndCol: 4},
			FilePath:         "src/" + id + ".go",
			RegionHash:       "deadbeefdeadbeef",
			FileRawHash:      "c0ffeedeadbeef00",
			FileNormHash:     "cafebabecafebabe",
		},
		CodeExt: &ports.CodeNodeExt{PackageImportPath: "github.com/example/pkg", LanguageID: "go", Signature: "func " + id + "()", Visibility: "public"},
	}
}

// conceptNode builds a coherent concept.Concept row (no byte region).
func conceptNode(ref core.ArtifactRef, id string) ports.Node {
	return ports.Node{
		Core: ports.NodeCore{
			ID:               id,
			ArtifactRef:      ref,
			Version:          core.Version{Start: 1, End: core.OpenVersionEnd},
			Kind:             "concept.Concept",
			Summary:          "concept " + id,
			EnrichmentStatus: "enriched",
		},
		ConceptExt: &ports.ConceptNodeExt{Slug: id, Domain: "general"},
	}
}

// relEdge builds a coherent edge with an explicit relation kind + confidence tier.
func relEdge(ref core.ArtifactRef, src, tgt, rel string, tier ports.ConfidenceTier) ports.Edge {
	return ports.Edge{
		SourceNodeID:   src,
		TargetNodeID:   tgt,
		RelationKind:   rel,
		AlgoProvenance: "human-curated",
		AlgoConfidence: 1.0,
		ArtifactRef:    ref,
		Version:        core.Version{Start: 1, End: core.OpenVersionEnd},
		ConfidenceTier: tier,
	}
}

// neighborhoodRecipe is a Class-B recipe whose scope is the NEIGHBORHOOD mode.
// Defined here (not in debrief_test.go) so integration tests that need a real
// DGraph container can build a scoped Server without importing any unit-test fake.
func neighborhoodRecipe() debrief.Recipe {
	return debrief.Recipe{
		Name:     "debrief",
		Class:    debrief.RecipeClassSemantic,
		Scope:    scopeKeyNeighborhood,
		Question: "what connects here?",
		Budget:   debrief.TokenBudget{MaxTokens: 1000},
	}
}

func mustIntegrationRecipeSet(t *testing.T, recipes ...debrief.Recipe) *debrief.RecipeSet {
	t.Helper()
	rs, err := debrief.NewRecipeSet(recipes...)
	if err != nil {
		t.Fatalf("NewRecipeSet = %v", err)
	}
	return rs
}

// TestIntegration_NeighborhoodScope_BoundedBFSAndSuggestions seeds a real
// multi-hop graph (a start node + neighbors across code/doc/concept, including an
// analogous-to INFERRED edge and an unenriched node) and asserts the bounded BFS
// returns the connected group AND the deterministic suggested_next flags surface
// the unenriched + cross-artifact-concept neighbors.
func TestIntegration_NeighborhoodScope_BoundedBFSAndSuggestions(t *testing.T) {
	requireMCPIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	a := newMCPAdapter(ctx, t)
	ref := core.ArtifactRef{ArtifactID: "neighborhood-it", Branch: "main"}
	if err := a.UpsertArtifact(ctx, ref, ports.ArtifactMeta{SourceURL: "https://example.com/repo"}); err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}

	nodes := []ports.Node{
		codeNode(ref, "start", "enriched"),
		codeNode(ref, "callee", "enriched"),
		codeNode(ref, "stale", ""), // unenriched -> suggested lead
		conceptNode(ref, "shared-concept"),
	}
	if err := a.WriteNodes(ctx, nodes); err != nil {
		t.Fatalf("WriteNodes: %v", err)
	}
	edges := []ports.Edge{
		relEdge(ref, "start", "callee", "calls", ports.EXTRACTED),
		relEdge(ref, "start", "stale", "calls", ports.EXTRACTED),
		relEdge(ref, "callee", "shared-concept", "analogous-to", ports.INFERRED),
	}
	if err := a.WriteEdges(ctx, edges); err != nil {
		t.Fatalf("WriteEdges: %v", err)
	}

	srv, err := NewServer(a)
	if err != nil {
		t.Fatalf("NewServer: %v", err)
	}
	q := &neighborhoodScopeQuery{srv: srv, ref: ref}
	got, err := q.Gather(ctx, debrief.ScopeRequest{Key: scopeKeyNeighborhood, StartNodeID: "start", MaxHops: 2, MaxNodes: 50})
	if err != nil {
		t.Fatalf("Gather: %v", err)
	}

	ids := map[string]bool{}
	for _, n := range got.Group.Nodes {
		ids[n.ID] = true
	}
	for _, want := range []string{"start", "callee", "stale", "shared-concept"} {
		if !ids[want] {
			t.Fatalf("bounded BFS group missing %q; got %v", want, ids)
		}
	}

	suggestions := debrief.SuggestNext(got.Group)
	reasons := map[string]bool{}
	for _, s := range suggestions {
		if verr := s.Validate(); verr != nil {
			t.Fatalf("suggestion %+v invalid: %v", s, verr)
		}
		reasons[s.NodeID+":"+string(s.Reason)] = true
	}
	if !reasons["stale:unenriched"] {
		t.Fatalf("expected stale unenriched lead; got %v", suggestions)
	}
	if !reasons["shared-concept:cross_artifact_concept"] {
		t.Fatalf("expected shared-concept cross-artifact lead; got %v", suggestions)
	}
	if !reasons["shared-concept:unconfirmed_edge"] {
		t.Fatalf("expected shared-concept unconfirmed-edge lead (INFERRED); got %v", suggestions)
	}
}

// TestIntegration_NeighborhoodScope_DanglingEdgeUnknown seeds a real graph where
// one edge points to a node id that was never written, and asserts the BFS records
// the missing target in Group.Unknowns rather than silently dropping it. This
// exercises the real QueryEdges + ReadNode miss path against DGraph.
func TestIntegration_NeighborhoodScope_DanglingEdgeUnknown(t *testing.T) {
	requireMCPIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	a := newMCPAdapter(ctx, t)
	ref := core.ArtifactRef{ArtifactID: "neighborhood-dangling", Branch: "main"}
	if err := a.UpsertArtifact(ctx, ref, ports.ArtifactMeta{SourceURL: "https://example.com/repo"}); err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}

	if err := a.WriteNodes(ctx, []ports.Node{codeNode(ref, "anchor", "enriched")}); err != nil {
		t.Fatalf("WriteNodes: %v", err)
	}
	// Write an edge pointing to "ghost" which is never written — dangling target.
	if err := a.WriteEdges(ctx, []ports.Edge{relEdge(ref, "anchor", "ghost", "calls", ports.EXTRACTED)}); err != nil {
		t.Fatalf("WriteEdges: %v", err)
	}

	srv, err := NewServer(a)
	if err != nil {
		t.Fatalf("NewServer: %v", err)
	}
	q := &neighborhoodScopeQuery{srv: srv, ref: ref}
	got, err := q.Gather(ctx, debrief.ScopeRequest{Key: scopeKeyNeighborhood, StartNodeID: "anchor", MaxHops: 2, MaxNodes: 50})
	if err != nil {
		t.Fatalf("Gather: %v", err)
	}
	if len(got.Group.Unknowns) != 1 || got.Group.Unknowns[0] != "ghost" {
		t.Fatalf("unknowns = %v, want [ghost]", got.Group.Unknowns)
	}
}

// TestIntegration_NeighborhoodScope_RequiresStartNode verifies that running a
// neighborhood recipe via handleDebriefRun without a start_node fails loud before
// any storage call — the validation gate fires at the handler layer, not in BFS.
func TestIntegration_NeighborhoodScope_RequiresStartNode(t *testing.T) {
	requireMCPIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	a := newMCPAdapter(ctx, t)
	ref := core.ArtifactRef{ArtifactID: "neighborhood-nostart", Branch: "main"}
	if err := a.UpsertArtifact(ctx, ref, ports.ArtifactMeta{SourceURL: "https://example.com/repo"}); err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}

	srv, err := NewServer(a, WithSkills(mustIntegrationRecipeSet(t, neighborhoodRecipe())))
	if err != nil {
		t.Fatalf("NewServer: %v", err)
	}
	// No StartNode — the handler must reject this before touching storage.
	in := debriefRunInput{scope: scope{ArtifactID: ref.ArtifactID, Branch: ref.Branch}, Recipe: "debrief"}
	if _, _, err := srv.handleDebriefRun(ctx, nil, in); err == nil {
		t.Fatal("want error for neighborhood scope without start_node, got nil")
	}
}

// TestIntegration_NeighborhoodScope_UnknownScopeKey verifies that Gather rejects
// any scope key other than "neighborhood" with a wrapped debrief.ErrUnknownScope
// when backed by a real DGraph adapter.
func TestIntegration_NeighborhoodScope_UnknownScopeKey(t *testing.T) {
	requireMCPIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	a := newMCPAdapter(ctx, t)
	ref := core.ArtifactRef{ArtifactID: "neighborhood-unknownkey", Branch: "main"}
	if err := a.UpsertArtifact(ctx, ref, ports.ArtifactMeta{SourceURL: "https://example.com/repo"}); err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}

	srv, err := NewServer(a)
	if err != nil {
		t.Fatalf("NewServer: %v", err)
	}
	q := &neighborhoodScopeQuery{srv: srv, ref: ref}
	_, err = q.Gather(ctx, debrief.ScopeRequest{Key: "artifact", StartNodeID: "x"})
	if !errors.Is(err, debrief.ErrUnknownScope) {
		t.Fatalf("Gather(artifact) err = %v, want wrapped debrief.ErrUnknownScope", err)
	}
}

// TestIntegration_NeighborhoodScope_BoundedByMaxHops seeds a 3-node linear
// chain (a→b→c) in real DGraph and verifies the BFS honours a 1-hop bound:
// the 2-hop-away node c is NOT included in the returned group.
func TestIntegration_NeighborhoodScope_BoundedByMaxHops(t *testing.T) {
	requireMCPIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	a := newMCPAdapter(ctx, t)
	ref := core.ArtifactRef{ArtifactID: "neighborhood-maxhops", Branch: "main"}
	if err := a.UpsertArtifact(ctx, ref, ports.ArtifactMeta{SourceURL: "https://example.com/repo"}); err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}
	nodes := []ports.Node{
		codeNode(ref, "ha", "enriched"),
		codeNode(ref, "hb", "enriched"),
		codeNode(ref, "hc", "enriched"),
	}
	if err := a.WriteNodes(ctx, nodes); err != nil {
		t.Fatalf("WriteNodes: %v", err)
	}
	edges := []ports.Edge{
		relEdge(ref, "ha", "hb", "calls", ports.EXTRACTED),
		relEdge(ref, "hb", "hc", "calls", ports.EXTRACTED),
	}
	if err := a.WriteEdges(ctx, edges); err != nil {
		t.Fatalf("WriteEdges: %v", err)
	}

	srv, err := NewServer(a)
	if err != nil {
		t.Fatalf("NewServer: %v", err)
	}
	q := &neighborhoodScopeQuery{srv: srv, ref: ref}
	got, err := q.Gather(ctx, debrief.ScopeRequest{Key: scopeKeyNeighborhood, StartNodeID: "ha", MaxHops: 1, MaxNodes: 50})
	if err != nil {
		t.Fatalf("Gather: %v", err)
	}
	ids := map[string]bool{}
	for _, n := range got.Group.Nodes {
		ids[n.ID] = true
	}
	if !ids["ha"] || !ids["hb"] {
		t.Fatalf("1-hop group must contain ha and hb; got %v", ids)
	}
	if ids["hc"] {
		t.Fatalf("1-hop bound violated: hc (2 hops away) was pulled; got %v", ids)
	}
}
