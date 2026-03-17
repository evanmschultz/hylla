// Package memory provides tests for the in-memory ledger adapter.
package memory

import (
	"context"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestLedger_CreateListUpdate verifies CRUD behavior for in-memory ledger tasks.
func TestLedger_CreateListUpdate(t *testing.T) {
	ledger := NewLedger()
	ctx := context.Background()
	ref := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	now := time.Now().UTC()

	tasks := []core.IngestTask{
		{
			ArtifactRef:  ref,
			NodeDomain:   "code",
			TargetID:     "id-1",
			VersionStart: 100,
			RunID:        "run-1",
			Status:       core.IngestTaskStructuralDone,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
		{
			ArtifactRef:  ref,
			NodeDomain:   "code",
			TargetID:     "id-2",
			VersionStart: 100,
			RunID:        "run-1",
			Status:       core.IngestTaskStructuralDone,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
	}

	if err := ledger.CreateTasks(ctx, tasks); err != nil {
		t.Fatalf("create tasks: %v", err)
	}

	listed, err := ledger.ListTasks(ctx, ref, 100, []core.IngestTaskStatus{core.IngestTaskStructuralDone})
	if err != nil {
		t.Fatalf("list tasks: %v", err)
	}
	if len(listed) != 2 {
		t.Fatalf("expected 2 tasks, got %d", len(listed))
	}

	update := core.IngestTaskUpdate{
		ArtifactRef:  ref,
		TargetID:     "id-1",
		VersionStart: 100,
		Status:       core.IngestTaskEnriched,
		Attempts:     1,
		Error:        "",
		InputDigest:  "digest-1",
		UpdatedAt:    now.Add(time.Minute),
	}
	if err := ledger.UpdateTask(ctx, update); err != nil {
		t.Fatalf("update task: %v", err)
	}

	updated, ok, err := ledger.GetTask(ctx, ref, "id-1", 100)
	if err != nil {
		t.Fatalf("get task: %v", err)
	}
	if !ok {
		t.Fatalf("expected task")
	}
	if updated.Status != core.IngestTaskEnriched {
		t.Fatalf("expected enriched status, got %s", updated.Status)
	}

	listed, err = ledger.ListTasks(ctx, ref, 100, []core.IngestTaskStatus{core.IngestTaskEnriched})
	if err != nil {
		t.Fatalf("list enriched: %v", err)
	}
	if len(listed) != 1 {
		t.Fatalf("expected 1 enriched task, got %d", len(listed))
	}
}

// TestLedger_LatestTask verifies latest task lookup by version.
func TestLedger_LatestTask(t *testing.T) {
	ledger := NewLedger()
	ctx := context.Background()
	ref := core.ArtifactRef{ArtifactID: "repo", Branch: "main"}
	now := time.Now().UTC()

	if err := ledger.CreateTasks(ctx, []core.IngestTask{
		{
			ArtifactRef:  ref,
			NodeDomain:   "code",
			TargetID:     "id-1",
			VersionStart: 10,
			RunID:        "run-1",
			Status:       core.IngestTaskEnriched,
			InputDigest:  "digest-10",
			CreatedAt:    now,
			UpdatedAt:    now,
		},
		{
			ArtifactRef:  ref,
			NodeDomain:   "code",
			TargetID:     "id-1",
			VersionStart: 20,
			RunID:        "run-2",
			Status:       core.IngestTaskEnriched,
			InputDigest:  "digest-20",
			CreatedAt:    now,
			UpdatedAt:    now,
		},
	}); err != nil {
		t.Fatalf("create tasks: %v", err)
	}

	task, ok, err := ledger.LatestTask(ctx, ref, "id-1", 25)
	if err != nil {
		t.Fatalf("latest task: %v", err)
	}
	if !ok {
		t.Fatalf("expected latest task")
	}
	if task.VersionStart != 20 {
		t.Fatalf("expected version 20, got %d", task.VersionStart)
	}
}
