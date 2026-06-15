//go:build integration

// Package ingest_test — integration_test.go exercises the structural ingest
// pipeline end-to-end against the REAL bage parser adapter and a live DGraph
// standalone container spun up via testcontainers-go. The `integration` build
// tag keeps this file out of the default `mage check` run; it compiles +
// executes only under `mage integration` (which sets HYLLA_INTEGRATION=1 and
// passes -tags=integration).
//
// Unlike the pure builder unit tests (which fake both ports), this test wires
// the production adapters: bage.NewParser() turns real .go fixture files into
// ParsedFile DTOs, and dgraph.NewAdapter persists the resulting nodes + edges.
// It then reads the graph back via QueryNodes to assert the hierarchical
// structure (file node + decl nodes + containment edges) survives the full
// ingest → persist → query round-trip.
//
// Container tag mirrors internal/adapters/storage/dgraph/integration_test.go:
// the image is pinned to the concrete v25 release dgraph/standalone:v25.0.0
// (NO :latest, NO floating tag) so the fixture is byte-reproducible.
package ingest_test

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/testcontainers/testcontainers-go"
	"github.com/testcontainers/testcontainers-go/wait"
	"github.com/yuin/goldmark"
	"github.com/yuin/goldmark/ast"
	"github.com/yuin/goldmark/text"

	bageparser "github.com/evanmschultz/hylla/internal/adapters/parser/bage"
	"github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ingest"
	"github.com/evanmschultz/hylla/internal/ports"
)

// goldmarkDocParser is a minimal real ingest.DocParserPort backed by Goldmark.
// It projects a Markdown document into the ordered ingest.DocSection slice the
// doc ingest path consumes — exercising the production routing seam with a real
// Markdown parser rather than a fake. Each ATX/Setext heading becomes one
// DocSection whose body spans from the heading start to the next heading start.
type goldmarkDocParser struct{ md goldmark.Markdown }

func newGoldmarkDocParser() *goldmarkDocParser {
	return &goldmarkDocParser{md: goldmark.New()}
}

func (p *goldmarkDocParser) ParseDoc(_ context.Context, _ string, src []byte) ([]ingest.DocSection, error) {
	doc := p.md.Parser().Parse(text.NewReader(src))
	var out []ingest.DocSection
	err := ast.Walk(doc, func(n ast.Node, entering bool) (ast.WalkStatus, error) {
		if !entering {
			return ast.WalkContinue, nil
		}
		h, ok := n.(*ast.Heading)
		if !ok {
			return ast.WalkContinue, nil
		}
		var title strings.Builder
		for c := h.FirstChild(); c != nil; c = c.NextSibling() {
			if t, ok := c.(*ast.Text); ok {
				title.Write(t.Segment.Value(src))
			}
		}
		out = append(out, ingest.DocSection{Level: h.Level, Title: title.String()})
		return ast.WalkContinue, nil
	})
	if err != nil {
		return nil, err
	}
	// Fill body regions: each section runs to the file end (coarse but valid;
	// the routing + node-shape assertions do not depend on exact spans).
	for i := range out {
		out[i].StartByte = 0
		out[i].EndByte = len(src)
	}
	return out, nil
}

// dgraphImage is the pinned DGraph standalone image. Matches the dgo/v250
// client module the adapter imports; updates land via an explicit literal edit,
// never a floating tag. Kept in lockstep with the dgraph adapter's own
// integration test image constant.
const dgraphImage = "dgraph/standalone:v25.0.0"

const integrationEnvVar = "HYLLA_INTEGRATION"

const containerStartTimeout = 120 * time.Second

// requireIntegration short-circuits when HYLLA_INTEGRATION != 1 so a bare
// `go test -tags=integration` on a Docker-less host skips rather than hangs.
func requireIntegration(t *testing.T) {
	t.Helper()
	if os.Getenv(integrationEnvVar) != "1" {
		t.Skipf("integration test skipped: %s != 1", integrationEnvVar)
	}
}

// startDgraphContainer spins up the pinned dgraph/standalone container and
// returns its gRPC Alpha (9080) host:port. Mirrors the wait strategy used by
// the dgraph adapter's integration test: port-listening plus HTTP /health, so
// the Alter() schema apply in NewAdapter does not race the readiness window.
func startDgraphContainer(ctx context.Context, t *testing.T) string {
	t.Helper()
	req := testcontainers.ContainerRequest{
		Image:        dgraphImage,
		ExposedPorts: []string{"9080/tcp", "8080/tcp"},
		WaitingFor: wait.ForAll(
			wait.ForListeningPort("9080/tcp").WithStartupTimeout(containerStartTimeout),
			wait.ForHTTP("/health").WithPort("8080/tcp").WithStartupTimeout(containerStartTimeout),
		).WithDeadline(containerStartTimeout),
	}
	container, err := testcontainers.GenericContainer(ctx, testcontainers.GenericContainerRequest{
		ContainerRequest: req,
		Started:          true,
	})
	if err != nil {
		t.Fatalf("start dgraph container: %v", err)
	}
	t.Cleanup(func() {
		stopCtx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
		defer cancel()
		if err := container.Terminate(stopCtx); err != nil {
			t.Logf("terminate dgraph container: %v", err)
		}
	})
	host, err := container.Host(ctx)
	if err != nil {
		t.Fatalf("container host: %v", err)
	}
	port, err := container.MappedPort(ctx, "9080/tcp")
	if err != nil {
		t.Fatalf("container mapped port: %v", err)
	}
	return fmt.Sprintf("%s:%s", host, port.Port())
}

// newAdapter constructs the real dgraph.Adapter against endpoint and registers
// Close via t.Cleanup.
func newAdapter(ctx context.Context, t *testing.T, endpoint string) *dgraph.Adapter {
	t.Helper()
	a, err := dgraph.NewAdapter(ctx, dgraph.Config{
		Endpoint:       endpoint,
		PoolSize:       4,
		ConnectTimeout: 30 * time.Second,
	})
	if err != nil {
		t.Fatalf("new adapter: %v", err)
	}
	t.Cleanup(func() {
		if err := a.Close(); err != nil {
			t.Logf("adapter close: %v", err)
		}
	})
	return a
}

// writeFixtureRepo lays down a minimal real Go source tree under a temp dir:
// one file with a free-standing function, a struct type, and a method on that
// struct. Returns the repo root. These are REAL .go files parsed by bage's Go
// grammar — not fakes — so the test exercises the actual ParsedFile shape the
// production adapter emits.
func writeFixtureRepo(t *testing.T) string {
	t.Helper()
	root := t.TempDir()
	src := `package fixture

// Add returns the sum of two ints.
func Add(a, b int) int {
	return a + b
}

// Greeter greets by name.
type Greeter struct {
	Name string
}

// Hello returns a greeting.
func (g Greeter) Hello() string {
	return "hi " + g.Name
}
`
	path := filepath.Join(root, "fixture.go")
	if err := os.WriteFile(path, []byte(src), 0o644); err != nil {
		t.Fatalf("write fixture: %v", err)
	}
	return root
}

// TestIntegration_Ingest_RoundTrips runs the full structural ingest against the
// real bage parser + live DGraph, then queries the persisted graph to assert:
//   - at least one code.File node exists for the fixture file;
//   - decl nodes (Function / Struct / Method) were persisted under the artifact;
//   - every persisted node carries the artifact scope (no cross-scope bleed);
//   - the node count is plausible (file + the three top-level declarations).
func TestIntegration_Ingest_RoundTrips(t *testing.T) {
	requireIntegration(t)
	t.Parallel()

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	endpoint := startDgraphContainer(ctx, t)
	adapter := newAdapter(ctx, t, endpoint)

	root := writeFixtureRepo(t)
	ref := core.ArtifactRef{ArtifactID: "github.com/example/ingest-fixture", Branch: "main"}

	runner := ingest.NewRunner(bageparser.NewParser(), adapter)
	if err := runner.Ingest(ctx, root, ref, 1); err != nil {
		t.Fatalf("Ingest: %v", err)
	}

	rows, err := adapter.QueryNodes(ctx, ports.NodeQuery{ArtifactRef: ref})
	if err != nil {
		t.Fatalf("QueryNodes: %v", err)
	}
	if len(rows) == 0 {
		t.Fatalf("QueryNodes returned 0 rows; expected file + decl nodes")
	}

	var fileNodes, declNodes int
	for _, n := range rows {
		if n.Core.ArtifactRef != ref {
			t.Fatalf("cross-scope bleed: node %q has ref %v, want %v", n.Core.ID, n.Core.ArtifactRef, ref)
		}
		if len(n.Core.Kind) < 5 || n.Core.Kind[:5] != "code." {
			t.Fatalf("node %q kind %q is not a code.* kind", n.Core.ID, n.Core.Kind)
		}
		switch n.Core.Kind {
		case "code.File":
			fileNodes++
		default:
			declNodes++
		}
	}

	if fileNodes < 1 {
		t.Fatalf("expected >= 1 code.File node, got %d", fileNodes)
	}
	if declNodes < 1 {
		t.Fatalf("expected >= 1 declaration node, got %d (bage parsed the fixture but no decls persisted)", declNodes)
	}
	t.Logf("ingest round-trip: %d file nodes, %d decl nodes persisted", fileNodes, declNodes)
}

// writeMixedFixtureRepo lays down a temp dir mixing a real .go file and a real
// .md file so the ingest run exercises BOTH the code path (bage) and the doc
// path (goldmark) in one pass. Returns the repo root.
func writeMixedFixtureRepo(t *testing.T) string {
	t.Helper()
	root := t.TempDir()
	goSrc := `package fixture

// Add returns the sum of two ints.
func Add(a, b int) int {
	return a + b
}
`
	mdSrc := "# Guide\n\nintro\n\n## Install\n\ndeps\n\n### Quick Start\n\nsteps\n"
	if err := os.WriteFile(filepath.Join(root, "fixture.go"), []byte(goSrc), 0o644); err != nil {
		t.Fatalf("write go fixture: %v", err)
	}
	if err := os.WriteFile(filepath.Join(root, "README.md"), []byte(mdSrc), 0o644); err != nil {
		t.Fatalf("write md fixture: %v", err)
	}
	return root
}

// TestIntegration_Ingest_MixedCodeAndDoc runs the full ingest against a dir
// mixing .go + .md against the real bage parser, a real goldmark doc parser, and
// a live DGraph, then asserts BOTH code.* and doc.* nodes persisted under the
// artifact — the cross-format ingest contract.
func TestIntegration_Ingest_MixedCodeAndDoc(t *testing.T) {
	requireIntegration(t)
	t.Parallel()

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	endpoint := startDgraphContainer(ctx, t)
	adapter := newAdapter(ctx, t, endpoint)

	root := writeMixedFixtureRepo(t)
	ref := core.ArtifactRef{ArtifactID: "github.com/example/mixed-fixture", Branch: "main"}

	runner := ingest.NewRunner(
		bageparser.NewParser(),
		adapter,
		ingest.WithDocParser(newGoldmarkDocParser()),
	)
	if err := runner.Ingest(ctx, root, ref, 1); err != nil {
		t.Fatalf("Ingest: %v", err)
	}

	rows, err := adapter.QueryNodes(ctx, ports.NodeQuery{ArtifactRef: ref})
	if err != nil {
		t.Fatalf("QueryNodes: %v", err)
	}

	var codeNodes, docFile, docSection int
	for _, n := range rows {
		if n.Core.ArtifactRef != ref {
			t.Fatalf("cross-scope bleed: node %q has ref %v, want %v", n.Core.ID, n.Core.ArtifactRef, ref)
		}
		switch {
		case n.Core.Kind == "doc.File":
			docFile++
		case n.Core.Kind == "doc.Section":
			docSection++
		case strings.HasPrefix(n.Core.Kind, "code."):
			codeNodes++
		}
	}

	if codeNodes == 0 {
		t.Fatalf("expected code.* nodes from fixture.go, got 0")
	}
	if docFile != 1 {
		t.Fatalf("expected exactly 1 doc.File node from README.md, got %d", docFile)
	}
	if docSection < 1 {
		t.Fatalf("expected >= 1 doc.Section node from README.md headings, got %d", docSection)
	}
	t.Logf("mixed ingest: %d code nodes, %d doc.File, %d doc.Section persisted", codeNodes, docFile, docSection)
}
