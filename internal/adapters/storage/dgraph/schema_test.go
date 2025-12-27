// Package dgraph tests exercise the Dgraph storage adapter.
package dgraph

import (
	"context"
	"encoding/json"
	"fmt"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/testcontainers/testcontainers-go"
	"github.com/testcontainers/testcontainers-go/wait"
)

const (
	// dgraphImage pins the integration test container to a known release.
	dgraphImage = "dgraph/standalone:v25.1.0"
)

// startDgraph provisions a disposable Dgraph container for integration tests.
func startDgraph(t *testing.T) (context.Context, *Client) {
	t.Helper()

	ctx := context.Background()
	defer func() {
		if r := recover(); r != nil {
			t.Skipf("docker unavailable: %v", r)
		}
	}()

	if testing.Short() {
		t.Skip("skipping docker integration test in short mode")
	}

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

	return ctx, client
}

// openWithRetry waits for Dgraph to accept requests before proceeding.
func openWithRetry(ctx context.Context, addr string, timeout time.Duration) (*Client, error) {
	deadline := time.Now().Add(timeout)
	var lastErr error
	for time.Now().Before(deadline) {
		client, err := Open(addr)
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

	schemaPath := filepath.Join("..", "..", "..", "..", "resources", "schema", "dgraph_v25.dql")
	schema, err := LoadSchemaFile(schemaPath)
	if err != nil {
		t.Fatalf("load schema: %v", err)
	}
	return schema
}

// TestSchemaInstaller_Idempotent verifies schema installs are repeatable.
func TestSchemaInstaller_Idempotent(t *testing.T) {
	ctx, client := startDgraph(t)
	schema := loadSchema(t)

	installer, err := NewSchemaInstaller(client, schema)
	if err != nil {
		t.Fatalf("new schema installer: %v", err)
	}

	if err := installer.Install(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}
	if err := installer.Install(ctx); err != nil {
		t.Fatalf("install schema again: %v", err)
	}
}

// TestVersionIntervals_FilterByInterval validates interval filtering behavior.
func TestVersionIntervals_FilterByInterval(t *testing.T) {
	ctx, client := startDgraph(t)
	schema := loadSchema(t)

	installer, err := NewSchemaInstaller(client, schema)
	if err != nil {
		t.Fatalf("new schema installer: %v", err)
	}
	if err := installer.Install(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}

	mutation := `
		_:b1 <dgraph.type> "code.Block" .
		_:b1 <repo_ref> "repo@test" .
		_:b1 <id> "block1" .
		_:b1 <version_start> "1" .
		_:b1 <version_end> "5" .

		_:b2 <dgraph.type> "code.Block" .
		_:b2 <repo_ref> "repo@test" .
		_:b2 <id> "block2" .
		_:b2 <version_start> "6" .
		_:b2 <version_end> "9223372036854775807" .
	`
	if err := client.MutateNQuads(ctx, mutation); err != nil {
		t.Fatalf("mutate nquads: %v", err)
	}

	query := `{
		q(func: eq(repo_ref, "repo@test")) @filter(type(code.Block) AND le(version_start, 5) AND ge(version_end, 5)) {
			id
		}
	}`
	raw, err := client.Query(ctx, query)
	if err != nil {
		t.Fatalf("query interval: %v", err)
	}

	var result struct {
		Q []struct {
			ID string `json:"id"`
		} `json:"q"`
	}
	if err := json.Unmarshal(raw, &result); err != nil {
		t.Fatalf("unmarshal query response: %v", err)
	}

	if len(result.Q) != 1 || result.Q[0].ID != "block1" {
		t.Fatalf("unexpected interval results: %+v", result.Q)
	}
}
