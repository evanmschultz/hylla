// Package cli provides tests for ingest progress helpers.
package cli

import (
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestIngestProgressReporter_Report verifies progress updates map into task progress.
func TestIngestProgressReporter_Report(t *testing.T) {
	manager := newTaskManager(&stubLogger{})
	taskID := "task-1"
	manager.tasks[taskID] = &taskRecord{
		ID:        taskID,
		Name:      "ingest",
		Status:    "running",
		Progress:  enrichmentProgressStart,
		Total:     100,
		CreatedAt: time.Now().UTC(),
		UpdatedAt: time.Now().UTC(),
	}
	state := &taskState{manager: manager, id: taskID}
	reporter := newIngestProgressReporter(state, enrichmentProgressStart, enrichmentProgressSpan, core.ProgressPhaseEnrichment)
	if reporter == nil {
		t.Fatalf("expected reporter")
	}

	reporter(core.ProgressUpdate{Completed: 2, Total: 4})

	manager.mu.Lock()
	record := *manager.tasks[taskID]
	manager.mu.Unlock()

	if record.Progress != 77 {
		t.Fatalf("expected progress 77, got %d", record.Progress)
	}
	if record.Message == "" {
		t.Fatalf("expected progress message to be set")
	}

	reporter(core.ProgressUpdate{Completed: 1, Total: 4})

	manager.mu.Lock()
	record = *manager.tasks[taskID]
	manager.mu.Unlock()

	if record.Progress != 77 {
		t.Fatalf("expected progress to remain 77, got %d", record.Progress)
	}
}
