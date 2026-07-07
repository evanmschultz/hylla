package main

import (
	"bytes"
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	sdkmcp "github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/evanmschultz/hylla/internal/config"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/debrief"
	"github.com/evanmschultz/hylla/internal/ports"
)

// driftCapableStorage is a stubStorage that also implements ports.DriftChecker,
// simulating the concrete *dgraph.Adapter which satisfies both interfaces. It
// returns a fixed empty DriftFinding slice — pure canned data, no logic.
type driftCapableStorage struct {
	stubStorage
}

// DepDrift implements ports.DriftChecker. Pure canned-data provider: returns
// an empty slice always (no conditional logic).
func (driftCapableStorage) DepDrift(_ context.Context, _ core.ArtifactRef) ([]ports.DriftFinding, error) {
	return []ports.DriftFinding{}, nil
}

var _ ports.DriftChecker = driftCapableStorage{}

// stubStorage is a do-nothing ports.StoragePort used to construct an mcp.Server
// in serveOverTransport tests. The success-path test only exercises the MCP
// handshake/disconnect lifecycle, so no method is invoked; every method returns
// zero values to satisfy the interface.
type stubStorage struct{}

func (stubStorage) UpsertArtifact(context.Context, core.ArtifactRef, ports.ArtifactMeta) error {
	return nil
}
func (stubStorage) DeleteArtifact(context.Context, core.ArtifactRef) error { return nil }
func (stubStorage) WriteNode(context.Context, ports.Node) error            { return nil }
func (stubStorage) WriteNodes(context.Context, []ports.Node) error         { return nil }
func (stubStorage) WriteEdge(context.Context, ports.Edge) error            { return nil }
func (stubStorage) WriteEdges(context.Context, []ports.Edge) error         { return nil }
func (stubStorage) ReadNode(context.Context, core.ArtifactRef, string) (ports.Node, error) {
	return ports.Node{}, nil
}
func (stubStorage) ReadArtifact(context.Context, core.ArtifactRef) (ports.ArtifactMeta, error) {
	return ports.ArtifactMeta{}, nil
}
func (stubStorage) QueryNodes(context.Context, ports.NodeQuery) ([]ports.Node, error) {
	return nil, nil
}
func (stubStorage) QueryEdges(context.Context, ports.EdgeQuery) ([]ports.Edge, error) {
	return nil, nil
}
func (stubStorage) DeleteNodesByFilePath(context.Context, core.ArtifactRef, []string) error {
	return nil
}
func (stubStorage) ListArtifacts(_ context.Context) ([]core.ArtifactRef, error) { return nil, nil }
func (stubStorage) Close() error                                                { return nil }

// TestServeCmd_WiresConfigToSeam verifies that `hylla serve` loads config and
// invokes the serve seam, rendering a status notice. The DGraph-backed +
// blocking production seam is replaced by a recording fake so this stays a fast,
// hermetic unit test.
func TestServeCmd_WiresConfigToSeam(t *testing.T) {
	t.Setenv("HYLLA_DGRAPH_ENDPOINT", "localhost:9080")

	var (
		called    bool
		gotConfig config.Config
	)
	fake := func(_ context.Context, cfg config.Config) error {
		called = true
		gotConfig = cfg
		return nil
	}

	var status bytes.Buffer
	cmd := newServeCmdWith(&status, fake)
	cmd.SetArgs([]string{"--config", "/nonexistent/config.toml"})

	if err := cmd.Execute(); err != nil {
		t.Fatalf("serve Execute() = %v, want nil", err)
	}
	if !called {
		t.Fatal("serve seam was not invoked")
	}
	if gotConfig.DGraph.Endpoint != "localhost:9080" {
		t.Errorf("config endpoint = %q, want localhost:9080", gotConfig.DGraph.Endpoint)
	}
	if !strings.Contains(status.String(), "serving") {
		t.Errorf("status output %q missing serving notice", status.String())
	}
}

// TestServeCmd_PropagatesSeamError asserts a serve-seam failure surfaces as a
// non-nil command error rather than being swallowed.
func TestServeCmd_PropagatesSeamError(t *testing.T) {
	t.Setenv("HYLLA_DGRAPH_ENDPOINT", "localhost:9080")

	fake := func(context.Context, config.Config) error {
		return context.DeadlineExceeded
	}
	cmd := newServeCmdWith(&bytes.Buffer{}, fake)
	cmd.SilenceUsage = true
	cmd.SilenceErrors = true
	cmd.SetArgs([]string{"--config", "/nonexistent/config.toml"})

	if err := cmd.Execute(); err == nil {
		t.Fatal("serve with failing seam = nil error, want propagated failure")
	}
}

// TestServeCmd_RejectsPositionalArgs asserts serve takes no positional
// arguments: a stray arg fails loud rather than being silently ignored.
func TestServeCmd_RejectsPositionalArgs(t *testing.T) {
	cmd := newServeCmdWith(&bytes.Buffer{}, func(context.Context, config.Config) error {
		return nil
	})
	cmd.SilenceUsage = true
	cmd.SilenceErrors = true
	cmd.SetArgs([]string{"unexpected"})

	if err := cmd.Execute(); err == nil {
		t.Fatal("serve with positional arg = nil error, want failure")
	}
}

// TestServeCmd_HasMcpAlias asserts the command is reachable as both `serve` and
// the `mcp` alias, preserving the dogfood entry point's documented spelling.
func TestServeCmd_HasMcpAlias(t *testing.T) {
	cmd := newServeCmdWith(&bytes.Buffer{}, func(context.Context, config.Config) error {
		return nil
	})

	found := false
	for _, a := range cmd.Aliases {
		if a == "mcp" {
			found = true
			break
		}
	}
	if !found {
		t.Errorf("serve aliases = %v, want to include mcp", cmd.Aliases)
	}
}

// TestNewServeCmd_BuildsProductionCommand asserts the production constructor
// wires a usable command (correct Use spelling and a registered --config flag)
// without contacting DGraph. It exercises the production wiring path
// (newServeCmd -> os.Stderr + runServe) that the seam-injecting tests bypass.
func TestNewServeCmd_BuildsProductionCommand(t *testing.T) {
	cmd := newServeCmd()
	if cmd.Use != "serve" {
		t.Errorf("cmd.Use = %q, want serve", cmd.Use)
	}
	if cmd.Flags().Lookup("config") == nil {
		t.Error("production serve command missing --config flag")
	}
}

// TestRunServe_FailsWithCancelledContext verifies the production runServe wiring
// propagates a DGraph adapter failure as a wrapped error. A pre-cancelled
// context causes the adapter's schema-apply Alter call to return immediately,
// exercising runServe's build-adapter error path without requiring a live
// DGraph.
func TestRunServe_FailsWithCancelledContext(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	cancel() // immediately cancelled

	cfg := config.Config{
		DGraph: config.DGraphConfig{
			Endpoint:       "localhost:9080",
			PoolSize:       1,
			ConnectTimeout: 1 * time.Millisecond,
		},
		LogLevel: "info",
	}

	if err := runServe(ctx, cfg); err == nil {
		t.Fatal("runServe with cancelled ctx = nil error, want failure")
	}
}

// TestServeOverTransport_ServesUntilClientDisconnects exercises the full
// server-construction-and-run path with a stub StoragePort over an in-memory
// transport. A real MCP client connects (completing the handshake), then
// disconnects; serveOverTransport's srv.Run must return nil once the client is
// gone. This covers the mcp.NewServer + srv.Run success branch hermetically,
// with no DGraph and no real stdio.
func TestServeOverTransport_ServesUntilClientDisconnects(t *testing.T) {
	serverTransport, clientTransport := sdkmcp.NewInMemoryTransports()

	serveErr := make(chan error, 1)
	go func() {
		serveErr <- serveOverTransport(context.Background(), stubStorage{}, serverTransport, nil)
	}()

	client := sdkmcp.NewClient(&sdkmcp.Implementation{Name: "test-client", Version: "0.0.1"}, nil)
	session, err := client.Connect(context.Background(), clientTransport, nil)
	if err != nil {
		t.Fatalf("client Connect() = %v, want nil", err)
	}

	// Disconnecting the client ends the session, which makes the server's
	// Run loop return.
	if err := session.Close(); err != nil {
		t.Fatalf("client session Close() = %v, want nil", err)
	}

	select {
	case err := <-serveErr:
		if err != nil {
			t.Fatalf("serveOverTransport() = %v, want nil after client disconnect", err)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("serveOverTransport did not return after client disconnect")
	}
}

// TestServeOverTransport_ExposesIngestTool asserts the production server wiring
// registers the hylla_ingest WRITE tool — proof that serveOverTransport now
// constructs the mcp.Server WithParser. Without a parser wired, hylla_ingest is
// omitted (it is meaningless without one) and the Class-A skill surface is
// inert; this test is the regression guard that the bage parser is wired in.
func TestServeOverTransport_ExposesIngestTool(t *testing.T) {
	serverTransport, clientTransport := sdkmcp.NewInMemoryTransports()

	serveErr := make(chan error, 1)
	go func() {
		serveErr <- serveOverTransport(context.Background(), stubStorage{}, serverTransport, nil)
	}()

	client := sdkmcp.NewClient(&sdkmcp.Implementation{Name: "test-client", Version: "0.0.1"}, nil)
	session, err := client.Connect(context.Background(), clientTransport, nil)
	if err != nil {
		t.Fatalf("client Connect() = %v, want nil", err)
	}
	defer func() { _ = session.Close() }()

	res, err := session.ListTools(context.Background(), &sdkmcp.ListToolsParams{})
	if err != nil {
		t.Fatalf("ListTools() = %v, want nil", err)
	}
	found := false
	for _, tool := range res.Tools {
		if tool.Name == "hylla_ingest" {
			found = true
			break
		}
	}
	if !found {
		var names []string
		for _, tool := range res.Tools {
			names = append(names, tool.Name)
		}
		t.Fatalf("hylla_ingest not exposed (parser not wired); tools = %v", names)
	}
}

// TestServeOverTransport_RejectsNilStorage asserts the mcp.NewServer error
// branch is surfaced: a nil StoragePort fails loud before any transport bind.
func TestServeOverTransport_RejectsNilStorage(t *testing.T) {
	serverTransport, _ := sdkmcp.NewInMemoryTransports()

	if err := serveOverTransport(context.Background(), nil, serverTransport, nil); err == nil {
		t.Fatal("serveOverTransport with nil storage = nil error, want failure")
	}
}

// TestServeOverTransport_ExposesDebriefToolsWhenRecipesWired proves that when a
// non-empty RecipeSet is passed to serveOverTransport, the hylla_debrief_run and
// hylla_debrief_list tools appear in the MCP tool list. This is the production-
// path regression guard for the §6.13 debrief wiring gap: without WithDebriefs
// the tools never register, no matter what recipe files exist on disk.
//
// The recipe set is constructed in-process (via debrief.NewRecipeSet) to keep
// the test hermetic — the loader itself is covered by loader_test.go.
func TestServeOverTransport_ExposesDebriefToolsWhenRecipesWired(t *testing.T) {
	// Build a minimal valid Class-A recipe so the set is non-empty.
	r := debrief.Recipe{
		Name:   "test-recipe",
		Class:  debrief.RecipeClassDeterministic,
		Scope:  "pkg",
		Checks: []debrief.CheckCategory{debrief.CheckLeak},
		Budget: debrief.TokenBudget{MaxTokens: 1000},
	}
	set, err := debrief.NewRecipeSet(r)
	if err != nil {
		t.Fatalf("NewRecipeSet = %v, want nil", err)
	}

	serverTransport, clientTransport := sdkmcp.NewInMemoryTransports()

	serveErr := make(chan error, 1)
	go func() {
		serveErr <- serveOverTransport(context.Background(), stubStorage{}, serverTransport, set)
	}()

	client := sdkmcp.NewClient(&sdkmcp.Implementation{Name: "test-client", Version: "0.0.1"}, nil)
	session, err := client.Connect(context.Background(), clientTransport, nil)
	if err != nil {
		t.Fatalf("client Connect() = %v, want nil", err)
	}
	defer func() { _ = session.Close() }()

	res, err := session.ListTools(context.Background(), &sdkmcp.ListToolsParams{})
	if err != nil {
		t.Fatalf("ListTools() = %v, want nil", err)
	}

	toolNames := make(map[string]bool, len(res.Tools))
	for _, tool := range res.Tools {
		toolNames[tool.Name] = true
	}

	for _, want := range []string{"hylla_debrief_run", "hylla_debrief_list"} {
		if !toolNames[want] {
			var names []string
			for n := range toolNames {
				names = append(names, n)
			}
			t.Errorf("%s not exposed (WithDebriefs not wired); tools = %v", want, names)
		}
	}
}

// TestServeOverTransport_LoadsRecipesFromDebriefsDir proves the end-to-end
// integration between LoadRecipes and serveOverTransport: recipe TOML files in a
// temp dir are loaded via config.DebriefsDir, wired via WithDebriefs, and the
// resulting tools appear in the served MCP tool list.
func TestServeOverTransport_LoadsRecipesFromDebriefsDir(t *testing.T) {
	dir := t.TempDir()
	body := `
name   = "dir-recipe"
class  = "A"
scope  = "pkg"
checks = ["leak"]
[budget]
max_tokens = 512
`
	if err := os.WriteFile(filepath.Join(dir, "dir-recipe.toml"), []byte(body), 0o600); err != nil {
		t.Fatalf("write recipe file: %v", err)
	}

	recipes, err := debrief.LoadRecipes(dir)
	if err != nil {
		t.Fatalf("LoadRecipes = %v, want nil", err)
	}

	serverTransport, clientTransport := sdkmcp.NewInMemoryTransports()

	serveErr := make(chan error, 1)
	go func() {
		serveErr <- serveOverTransport(context.Background(), stubStorage{}, serverTransport, recipes)
	}()

	client := sdkmcp.NewClient(&sdkmcp.Implementation{Name: "test-client", Version: "0.0.1"}, nil)
	session, err := client.Connect(context.Background(), clientTransport, nil)
	if err != nil {
		t.Fatalf("client Connect() = %v, want nil", err)
	}
	defer func() { _ = session.Close() }()

	res, err := session.ListTools(context.Background(), &sdkmcp.ListToolsParams{})
	if err != nil {
		t.Fatalf("ListTools() = %v, want nil", err)
	}

	toolNames := make(map[string]bool, len(res.Tools))
	for _, tool := range res.Tools {
		toolNames[tool.Name] = true
	}
	if !toolNames["hylla_debrief_run"] {
		var names []string
		for n := range toolNames {
			names = append(names, n)
		}
		t.Fatalf("hylla_debrief_run not exposed after loading recipes from dir; tools = %v", names)
	}
}

// TestServeOverTransport_ExposesVulnDriftTool proves that when the storage
// adapter also implements ports.DriftChecker (as *dgraph.Adapter does),
// serveOverTransport registers the hylla_vuln_drift tool via WithDriftChecker.
// Uses driftCapableStorage which satisfies both StoragePort and DriftChecker,
// mirroring the production *dgraph.Adapter dual-interface shape.
func TestServeOverTransport_ExposesVulnDriftTool(t *testing.T) {
	serverTransport, clientTransport := sdkmcp.NewInMemoryTransports()

	serveErr := make(chan error, 1)
	go func() {
		// driftCapableStorage satisfies both ports.StoragePort and ports.DriftChecker;
		// the type assertion in serveOverTransport wires WithDriftChecker.
		serveErr <- serveOverTransport(context.Background(), driftCapableStorage{}, serverTransport, nil)
	}()

	client := sdkmcp.NewClient(&sdkmcp.Implementation{Name: "test-client", Version: "0.0.1"}, nil)
	session, err := client.Connect(context.Background(), clientTransport, nil)
	if err != nil {
		t.Fatalf("client Connect() = %v, want nil", err)
	}
	defer func() { _ = session.Close() }()

	res, err := session.ListTools(context.Background(), &sdkmcp.ListToolsParams{})
	if err != nil {
		t.Fatalf("ListTools() = %v, want nil", err)
	}
	found := false
	for _, tool := range res.Tools {
		if tool.Name == "hylla_vuln_drift" {
			found = true
			break
		}
	}
	if !found {
		var names []string
		for _, tool := range res.Tools {
			names = append(names, tool.Name)
		}
		t.Fatalf("hylla_vuln_drift not exposed (drift checker not wired); tools = %v", names)
	}
}
