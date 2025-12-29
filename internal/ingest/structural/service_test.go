package structural

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/testcontainers/testcontainers-go"
	"github.com/testcontainers/testcontainers-go/wait"

	"github.com/evanmschultz/hylla/internal/adapters/lsp/gopls"
	"github.com/evanmschultz/hylla/internal/adapters/parser/treesitter"
	"github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
)

const dgraphImage = "dgraph/standalone:v25.1.0"

// TestService_Ingest_Smoke verifies a minimal structural ingest flow.
func TestService_Ingest_Smoke(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping docker integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx, addr, client := startDgraph(t)
	schema := loadSchema(t)

	storage, err := dgraph.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	repoDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoDir, "go.mod"), []byte("module example.com/test\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	source := `package main

type Thing struct{}

func (t *Thing) Do() {}

func Run() {}
`
	sourcePath := filepath.Join(repoDir, "main.go")
	if err := os.WriteFile(sourcePath, []byte(source), 0o600); err != nil {
		t.Fatalf("write source: %v", err)
	}

	parser := treesitter.New()
	lspClient, err := gopls.New(ctx, repoDir)
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = lspClient.Close()
	})

	service, err := NewService(parser, lspClient, storage)
	if err != nil {
		t.Fatalf("new service: %v", err)
	}

	req := Request{
		RepoRef:   core.RepoRef{RepoID: "example.com/test", Branch: "main"},
		RunID:     "run-1",
		Version:   core.VersionInterval{Start: 1, End: maxInt64()},
		FilePaths: []string{sourcePath},
	}
	if err := service.Ingest(ctx, req); err != nil {
		t.Fatalf("ingest: %v", err)
	}

	assertBlock(t, client, "example.com/test/Run")
	assertBlock(t, client, "example.com/test/Thing.Do")
}

// TestService_Ingest_BuildTagsAndDeps verifies build labels and dependency edges.
func TestService_Ingest_BuildTagsAndDeps(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping docker integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx, addr, client := startDgraph(t)
	schema := loadSchema(t)

	storage, err := dgraph.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	repoDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(repoDir, "go.mod"), []byte("module example.com/test\n\ngo 1.24.0\n"), 0o600); err != nil {
		t.Fatalf("write go.mod: %v", err)
	}
	source := `//go:build linux && amd64
// +build linux,amd64

package main

type Thing struct{}

func (t *Thing) Do() {}

func Run() {
	var t Thing
	t.Do()
}
`
	sourcePath := filepath.Join(repoDir, "main.go")
	if err := os.WriteFile(sourcePath, []byte(source), 0o600); err != nil {
		t.Fatalf("write source: %v", err)
	}
	testSource := `package main

import "testing"

func TestRun(t *testing.T) { Run() }
`
	testPath := filepath.Join(repoDir, "main_test.go")
	if err := os.WriteFile(testPath, []byte(testSource), 0o600); err != nil {
		t.Fatalf("write test source: %v", err)
	}

	parser := treesitter.New()
	lspClient, err := gopls.New(ctx, repoDir)
	if err != nil {
		t.Fatalf("start gopls: %v", err)
	}
	t.Cleanup(func() {
		_ = lspClient.Close()
	})

	service, err := NewService(parser, lspClient, storage)
	if err != nil {
		t.Fatalf("new service: %v", err)
	}

	req := Request{
		RepoRef:   core.RepoRef{RepoID: "example.com/test", Branch: "main"},
		RunID:     "run-2",
		Version:   core.VersionInterval{Start: 1, End: maxInt64()},
		FilePaths: []string{sourcePath, testPath},
	}
	if err := service.Ingest(ctx, req); err != nil {
		t.Fatalf("ingest: %v", err)
	}

	runBlock := fetchBlock(t, client, "example.com/test/Run")
	assertStringContains(t, runBlock.BuildGoos, "linux")
	assertStringContains(t, runBlock.BuildGoarch, "amd64")
	assertDependency(t, runBlock, "example.com/test/Thing", core.RelationUsesType)
	assertDependency(t, runBlock, "example.com/test/Thing.Do", core.RelationCalls)

	testBlock := fetchBlock(t, client, "example.com/test/TestRun")
	if !testBlock.IsTest {
		t.Fatalf("expected TestRun to be marked as test")
	}
}

// startDgraph provisions a disposable Dgraph container for integration tests.
func startDgraph(t *testing.T) (context.Context, string, *dgraph.Client) {
	t.Helper()

	ctx := context.Background()
	defer func() {
		if r := recover(); r != nil {
			t.Skipf("docker unavailable: %v", r)
		}
	}()

	container, err := testcontainers.Run(
		ctx,
		dgraphImage,
		testcontainers.WithExposedPorts("9080/tcp", "8080/tcp"),
		testcontainers.WithWaitStrategy(
			wait.ForHTTP("/health").
				WithPort("8080/tcp").
				WithStartupTimeout(2*time.Minute),
		),
	)
	if err != nil {
		if dockerUnavailable(err) {
			t.Skipf("docker unavailable: %v", err)
		}
		t.Fatalf("start dgraph container: %v", err)
	}
	t.Cleanup(func() {
		_ = container.Terminate(ctx)
	})

	host, err := container.Host(ctx)
	if err != nil {
		t.Fatalf("dgraph container host: %v", err)
	}
	port, err := container.MappedPort(ctx, "9080/tcp")
	if err != nil {
		t.Fatalf("dgraph container port: %v", err)
	}

	addr := fmt.Sprintf("%s:%s", host, port.Port())
	client, err := openWithRetry(ctx, addr, 30*time.Second)
	if err != nil {
		t.Fatalf("open dgraph client: %v", err)
	}
	t.Cleanup(func() {
		_ = client.Close()
	})

	return ctx, addr, client
}

// openWithRetry waits for Dgraph to accept requests before proceeding.
func openWithRetry(ctx context.Context, addr string, timeout time.Duration) (*dgraph.Client, error) {
	deadline := time.Now().Add(timeout)
	var lastErr error
	for time.Now().Before(deadline) {
		client, err := dgraph.Open(addr)
		if err == nil {
			return client, nil
		}
		lastErr = err
		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-time.After(500 * time.Millisecond):
		}
	}
	if lastErr == nil {
		lastErr = fmt.Errorf("unknown error")
	}
	return nil, lastErr
}

// dockerUnavailable reports whether an error indicates Docker is unreachable.
func dockerUnavailable(err error) bool {
	if err == nil {
		return false
	}
	msg := strings.ToLower(err.Error())
	switch {
	case strings.Contains(msg, "cannot connect to the docker daemon"):
		return true
	case strings.Contains(msg, "docker daemon is not running"):
		return true
	case strings.Contains(msg, "is the docker daemon running"):
		return true
	case strings.Contains(msg, "dial unix") && strings.Contains(msg, "docker.sock"):
		return true
	case strings.Contains(msg, "docker host") && strings.Contains(msg, "not found"):
		return true
	default:
		return false
	}
}

// loadSchema reads the canonical schema used in integration tests.
func loadSchema(t *testing.T) string {
	t.Helper()

	schemaPath := filepath.Join("..", "..", "..", "resources", "schema", "dgraph_v25.dql")
	schema, err := dgraph.LoadSchemaFile(schemaPath)
	if err != nil {
		t.Fatalf("load schema: %v", err)
	}
	return schema
}

// assertBlock verifies a block exists by ID.
func assertBlock(t *testing.T, client *dgraph.Client, id string) {
	t.Helper()

	query := fmt.Sprintf(`{
		q(func: eq(id, %q)) @filter(type(code.Block)) {
			id
		}
	}`, id)
	raw, err := client.Query(context.Background(), query)
	if err != nil {
		t.Fatalf("query: %v", err)
	}
	var result struct {
		Q []struct {
			ID string `json:"id"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("unmarshal query response: %v", err)
	}
	if len(result.Q) != 1 || result.Q[0].ID != id {
		t.Fatalf("expected block %q, got %+v", id, result.Q)
	}
}

// maxInt64 returns the max int64 sentinel used for open version ranges.
func maxInt64() int64 {
	return int64(^uint64(0) >> 1)
}

// blockResult captures a subset of block fields from Dgraph.
type blockResult struct {
	ID             string           `json:"id"`
	BuildGoos      []string         `json:"build_goos"`
	BuildGoarch    []string         `json:"build_goarch"`
	IsTest         bool             `json:"is_test"`
	ReceiverTypeID string           `json:"receiver_type_id"`
	DependsOn      []dependencyEdge `json:"code.depends_on"`
}

// dependencyEdge captures a dependency edge and its relation facet.
type dependencyEdge struct {
	ID       string `json:"id"`
	Relation string `json:"code.depends_on|relation"`
}

// fetchBlock loads block metadata and edges from Dgraph.
func fetchBlock(t *testing.T, client *dgraph.Client, id string) blockResult {
	t.Helper()

	query := fmt.Sprintf(`{
		q(func: eq(id, %q)) @filter(type(code.Block)) {
			id
			build_goos
			build_goarch
			is_test
			receiver_type_id
			code.depends_on @facets(relation) {
				id
			}
		}
	}`, id)
	raw, err := client.Query(context.Background(), query)
	if err != nil {
		t.Fatalf("query: %v", err)
	}
	var result struct {
		Q []blockResult `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("unmarshal query response: %v", err)
	}
	if len(result.Q) != 1 {
		t.Fatalf("expected block %q, got %+v", id, result.Q)
	}
	return result.Q[0]
}

// assertDependency verifies a dependency edge is present with the relation.
func assertDependency(t *testing.T, block blockResult, id string, relation core.DependencyRelation) {
	t.Helper()

	for _, dep := range block.DependsOn {
		if dep.ID == id && dep.Relation == string(relation) {
			return
		}
	}
	t.Fatalf("expected dependency %q with relation %q, got %+v", id, relation, block.DependsOn)
}

// assertStringContains ensures a slice contains the target string.
func assertStringContains(t *testing.T, values []string, want string) {
	t.Helper()

	for _, value := range values {
		if value == want {
			return
		}
	}
	t.Fatalf("expected %q in %+v", want, values)
}
