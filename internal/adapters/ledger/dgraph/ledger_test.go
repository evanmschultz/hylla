// Package dgraph provides integration tests for the Dgraph-backed ledger.
package dgraph

import (
	"context"
	"fmt"
	"path/filepath"
	"testing"
	"time"

	dgraphstore "github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/testutil"
)

const (
	// dgraphImage pins the integration test container to a known release.
	dgraphImage = "dgraph/standalone:v25.1.0"
)

// TestLedger_CRUD verifies ledger task lifecycle against Dgraph.
func TestLedger_CRUD(t *testing.T) {
	ctx, client := startDgraph(t)
	installSchema(t, ctx, client)

	ledger, err := NewLedger(client)
	if err != nil {
		t.Fatalf("new ledger: %v", err)
	}

	ref := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	now := time.Now().UTC()
	tasks := []core.IngestTask{
		{
			ArtifactRef:  ref,
			NodeDomain:   "code",
			TargetID:     "block-1",
			VersionStart: 101,
			RunID:        "run-1",
			Status:       core.IngestTaskStructuralDone,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
	}
	if err := ledger.CreateTasks(ctx, tasks); err != nil {
		t.Fatalf("create tasks: %v", err)
	}

	listed, err := ledger.ListTasks(ctx, ref, 101, []core.IngestTaskStatus{core.IngestTaskStructuralDone})
	if err != nil {
		t.Fatalf("list tasks: %v", err)
	}
	if len(listed) != 1 {
		t.Fatalf("expected 1 task, got %d", len(listed))
	}

	update := core.IngestTaskUpdate{
		ArtifactRef:  ref,
		TargetID:     "block-1",
		VersionStart: 101,
		Status:       core.IngestTaskEnriched,
		Attempts:     1,
		InputDigest:  "digest-1",
		UpdatedAt:    now.Add(time.Minute),
	}
	if err := ledger.UpdateTask(ctx, update); err != nil {
		t.Fatalf("update task: %v", err)
	}

	task, ok, err := ledger.GetTask(ctx, ref, "block-1", 101)
	if err != nil {
		t.Fatalf("get task: %v", err)
	}
	if !ok {
		t.Fatalf("expected task")
	}
	if task.Status != core.IngestTaskEnriched {
		t.Fatalf("expected enriched status, got %s", task.Status)
	}

	latest, ok, err := ledger.LatestTask(ctx, ref, "block-1", 200)
	if err != nil {
		t.Fatalf("latest task: %v", err)
	}
	if !ok {
		t.Fatalf("expected latest task")
	}
	if latest.VersionStart != 101 {
		t.Fatalf("expected version 101, got %d", latest.VersionStart)
	}
}

// TestDecodeTasks_PreservesArtifactIdentity verifies branch-scoped rows decode back into artifact_id plus branch fields.
func TestDecodeTasks_PreservesArtifactIdentity(t *testing.T) {
	t.Parallel()

	raw := []byte(`{
	  "tasks": [{
	    "uid": "0x1",
	    "source_id": "github.com/example/project",
	    "artifact_id": "github.com/example/project/mod",
	    "artifact_ref": "github.com/example/project/mod@main",
	    "branch": "main",
	    "node_domain": "code",
	    "target_id": "block-1",
	    "version_start": 7,
	    "run_id": "run-1",
	    "task_status": "structural_done",
	    "task_attempts": 1,
	    "task_error": "",
	    "input_digest": "digest-1",
	    "task_created_at": "2026-03-15T00:00:00Z",
	    "task_updated_at": "2026-03-15T00:00:00Z"
	  }]
	}`)

	tasks, err := decodeTasks(raw)
	if err != nil {
		t.Fatalf("decodeTasks: %v", err)
	}
	if len(tasks) != 1 {
		t.Fatalf("expected one task, got %d", len(tasks))
	}
	if tasks[0].ArtifactRef.ArtifactID != "github.com/example/project/mod" {
		t.Fatalf("expected artifact id to round-trip, got %q", tasks[0].ArtifactRef.ArtifactID)
	}
	if tasks[0].ArtifactRef.Branch != "main" {
		t.Fatalf("expected branch to round-trip, got %q", tasks[0].ArtifactRef.Branch)
	}
}

// TestDecodeTasks_FallsBackToArtifactRef verifies artifact identity still decodes when artifact_id is omitted from the query payload.
func TestDecodeTasks_FallsBackToArtifactRef(t *testing.T) {
	t.Parallel()

	raw := []byte(`{
	  "tasks": [{
	    "uid": "0x1",
	    "source_id": "github.com/example/project",
	    "artifact_ref": "github.com/example/project/mod@main",
	    "node_domain": "code",
	    "target_id": "block-1",
	    "version_start": 7,
	    "run_id": "run-1",
	    "task_status": "structural_done",
	    "task_attempts": 1,
	    "task_error": "",
	    "input_digest": "digest-1",
	    "task_created_at": "2026-03-15T00:00:00Z",
	    "task_updated_at": "2026-03-15T00:00:00Z"
	  }]
	}`)

	tasks, err := decodeTasks(raw)
	if err != nil {
		t.Fatalf("decodeTasks: %v", err)
	}
	if len(tasks) != 1 {
		t.Fatalf("expected 1 task, got %d", len(tasks))
	}
	if tasks[0].ArtifactRef.ArtifactID != "github.com/example/project/mod" {
		t.Fatalf("expected artifact id fallback, got %q", tasks[0].ArtifactRef.ArtifactID)
	}
	if tasks[0].ArtifactRef.Branch != "main" {
		t.Fatalf("expected branch fallback, got %q", tasks[0].ArtifactRef.Branch)
	}
}

// startDgraph provisions a Dgraph container for integration tests, reusing when configured.
func startDgraph(t *testing.T) (context.Context, *dgraphstore.Client) {
	t.Helper()

	ctx, addr := testutil.StartDgraphContainer(t, dgraphImage)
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
func openWithRetry(ctx context.Context, addr string, timeout time.Duration) (*dgraphstore.Client, error) {
	deadline := time.Now().Add(timeout)
	var lastErr error
	for time.Now().Before(deadline) {
		client, err := dgraphstore.Open(addr)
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

// installSchema applies the canonical schema for ledger tests.
func installSchema(t *testing.T, ctx context.Context, client *dgraphstore.Client) {
	t.Helper()

	schemaPath := filepath.Join("..", "..", "..", "..", "resources", "schema", "dgraph_v25.dql")
	schema, err := dgraphstore.LoadSchemaFile(schemaPath)
	if err != nil {
		t.Fatalf("load schema: %v", err)
	}
	installer, err := dgraphstore.NewSchemaInstaller(client, schema)
	if err != nil {
		t.Fatalf("new schema installer: %v", err)
	}
	if err := installer.Install(ctx); err != nil {
		t.Fatalf("install schema: %v", err)
	}
}
