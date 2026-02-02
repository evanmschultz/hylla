// Package cli provides tests for MCP task tracking.
package cli

import (
	"context"
	"testing"
	"time"
)

// TestTaskManager_StartAndGet verifies task lifecycle transitions.
func TestTaskManager_StartAndGet(t *testing.T) {
	manager := newTaskManager(&stubLogger{})
	ctx := context.Background()
	done := make(chan struct{})
	task, err := manager.Start(ctx, "test", nil, func(ctx context.Context, state *taskState) error {
		state.Update(50, 100, "halfway")
		close(done)
		return nil
	})
	if err != nil {
		t.Fatalf("start task: %v", err)
	}
	<-done
	deadline := time.Now().Add(500 * time.Millisecond)
	for {
		current, ok := manager.Get(task.ID)
		if !ok {
			t.Fatalf("expected task record")
		}
		if current.Status == "completed" {
			if current.Progress != 50 {
				t.Fatalf("expected progress to update")
			}
			if current.Message != "halfway" {
				t.Fatalf("expected message to update")
			}
			break
		}
		if time.Now().After(deadline) {
			t.Fatalf("task did not complete in time")
		}
		time.Sleep(10 * time.Millisecond)
	}
}
