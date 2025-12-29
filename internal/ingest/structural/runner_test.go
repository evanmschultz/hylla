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

	"github.com/go-git/go-git/v5"
	"github.com/go-git/go-git/v5/plumbing"
	"github.com/go-git/go-git/v5/plumbing/object"
	"github.com/testcontainers/testcontainers-go"
	"github.com/testcontainers/testcontainers-go/wait"

	"github.com/evanmschultz/hylla/internal/adapters/git/gogit"
	"github.com/evanmschultz/hylla/internal/adapters/lsp/gopls"
	"github.com/evanmschultz/hylla/internal/adapters/parser/treesitter"
	"github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
)

// TestRunner_IngestRange_Smoke verifies diff planning with real git history.
func TestRunner_IngestRange_Smoke(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping docker integration test in short mode")
	}
	if _, err := exec.LookPath("gopls"); err != nil {
		t.Skipf("gopls not installed: %v", err)
	}

	ctx, addr, client := startDgraphRunner(t)
	schema := loadSchemaRunner(t)

	storage, err := dgraph.NewStorage(addr, schema)
	if err != nil {
		t.Fatalf("new storage: %v", err)
	}
	if err := storage.InstallSchema(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	repoDir := t.TempDir()
	repo := initRepoRunner(t, repoDir)

	writeFileRunner(t, repoDir, "main.go", "package main\n\nfunc Run() {}\n")
	hash1 := commitAllRunner(t, repo, "first commit")

	if err := os.Rename(filepath.Join(repoDir, "main.go"), filepath.Join(repoDir, "renamed.go")); err != nil {
		t.Fatalf("rename file: %v", err)
	}
	hash2 := commitAllRunner(t, repo, "second commit")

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
	diffClient := gogit.New()
	runner, err := NewRunner(diffClient, service)
	if err != nil {
		t.Fatalf("new runner: %v", err)
	}

	req := Request{
		RepoRef: core.RepoRef{RepoID: "example.com/test", Branch: "main"},
		RunID:   "run-2",
		Version: core.VersionInterval{Start: 1, End: maxInt64Runner()},
	}
	if err := runner.IngestRange(ctx, repoDir, hash1.String(), hash2.String(), req); err != nil {
		t.Fatalf("ingest range: %v", err)
	}

	assertBlockRunner(t, client, "example.com/test/Run")
}

// dgraphImageRunner pins the integration test container to a known release.
const dgraphImageRunner = "dgraph/standalone:v25.1.0"

// startDgraphRunner provisions a disposable Dgraph container for integration tests.
func startDgraphRunner(t *testing.T) (context.Context, string, *dgraph.Client) {
	t.Helper()

	ctx := context.Background()
	defer func() {
		if r := recover(); r != nil {
			t.Skipf("docker unavailable: %v", r)
		}
	}()

	container, err := testcontainers.Run(
		ctx,
		dgraphImageRunner,
		testcontainers.WithExposedPorts("9080/tcp", "8080/tcp"),
		testcontainers.WithWaitStrategy(
			wait.ForHTTP("/health").
				WithPort("8080/tcp").
				WithStartupTimeout(2*time.Minute),
		),
	)
	if err != nil {
		if dockerUnavailableRunner(err) {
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
	client, err := openWithRetryRunner(ctx, addr, 30*time.Second)
	if err != nil {
		t.Fatalf("open dgraph client: %v", err)
	}
	t.Cleanup(func() {
		_ = client.Close()
	})

	return ctx, addr, client
}

// openWithRetryRunner waits for Dgraph to accept requests before proceeding.
func openWithRetryRunner(ctx context.Context, addr string, timeout time.Duration) (*dgraph.Client, error) {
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

// dockerUnavailableRunner reports whether an error indicates Docker is unreachable.
func dockerUnavailableRunner(err error) bool {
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

// loadSchemaRunner reads the canonical schema used in integration tests.
func loadSchemaRunner(t *testing.T) string {
	t.Helper()

	schemaPath := filepath.Join("..", "..", "..", "resources", "schema", "dgraph_v25.dql")
	schema, err := dgraph.LoadSchemaFile(schemaPath)
	if err != nil {
		t.Fatalf("load schema: %v", err)
	}
	return schema
}

// assertBlockRunner verifies a block exists by ID.
func assertBlockRunner(t *testing.T, client *dgraph.Client, id string) {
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

// maxInt64Runner returns the max int64 sentinel used for open version ranges.
func maxInt64Runner() int64 {
	return int64(^uint64(0) >> 1)
}

// initRepoRunner initializes a git repository for testing.
func initRepoRunner(t *testing.T, dir string) *git.Repository {
	t.Helper()

	repo, err := git.PlainInit(dir, false)
	if err != nil {
		t.Fatalf("init repo: %v", err)
	}
	writeFileRunner(t, dir, "go.mod", "module example.com/test\n\ngo 1.24.0\n")
	return repo
}

// writeFileRunner writes a file with the given content.
func writeFileRunner(t *testing.T, dir, name, content string) {
	t.Helper()

	path := filepath.Join(dir, name)
	if err := os.WriteFile(path, []byte(content), 0o600); err != nil {
		t.Fatalf("write file: %v", err)
	}
}

// commitAllRunner stages all files and commits them.
func commitAllRunner(t *testing.T, repo *git.Repository, message string) plumbing.Hash {
	t.Helper()

	worktree, err := repo.Worktree()
	if err != nil {
		t.Fatalf("worktree: %v", err)
	}
	if err := worktree.AddWithOptions(&git.AddOptions{All: true}); err != nil {
		t.Fatalf("add: %v", err)
	}
	hash, err := worktree.Commit(message, &git.CommitOptions{
		Author: &object.Signature{
			Name:  "Hylla Test",
			Email: "hylla@example.com",
			When:  time.Now(),
		},
	})
	if err != nil {
		t.Fatalf("commit: %v", err)
	}
	return hash
}
