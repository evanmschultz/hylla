// Package cli provides tests for MCP task tracking.
package cli

import (
	"context"
	"errors"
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

// TestTaskManager_StartInline verifies synchronous task execution and final state.
func TestTaskManager_StartInline(t *testing.T) {
	manager := newTaskManager(&stubLogger{})
	ctx := context.Background()
	task, err := manager.StartInline(ctx, "inline", nil, func(ctx context.Context, state *taskState) error {
		state.Update(25, 100, "working")
		return nil
	})
	if err != nil {
		t.Fatalf("start inline task: %v", err)
	}
	if task.Status != "completed" {
		t.Fatalf("expected completed status, got %q", task.Status)
	}
	if task.Progress != 25 {
		t.Fatalf("expected progress to update")
	}
	if task.Message != "working" {
		t.Fatalf("expected message to update")
	}
}

// TestTaskManager_StartInlineFailure verifies failed status propagation.
func TestTaskManager_StartInlineFailure(t *testing.T) {
	manager := newTaskManager(&stubLogger{})
	ctx := context.Background()
	runErr := errors.New("boom")
	task, err := manager.StartInline(ctx, "inline", nil, func(ctx context.Context, state *taskState) error {
		state.Update(10, 100, "starting")
		return runErr
	})
	if err == nil {
		t.Fatalf("expected inline error")
	}
	if task.Status != "failed" {
		t.Fatalf("expected failed status, got %q", task.Status)
	}
	if task.Error != runErr.Error() {
		t.Fatalf("expected error to propagate")
	}
}
