// Package memory provides an in-memory ledger adapter for tests.
package memory

import (
	"context"
	"fmt"
	"sync"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// Ledger stores ingest tasks in memory.
type Ledger struct {
	// mu guards task mutation and reads.
	mu sync.Mutex
	// tasks stores tasks keyed by artifact_ref|target_id|version_start.
	tasks map[string]core.IngestTask
}

// NewLedger constructs an empty in-memory ledger.
func NewLedger() *Ledger {
	return &Ledger{
		tasks: make(map[string]core.IngestTask),
	}
}

// CreateTasks inserts tasks into the in-memory store.
func (l *Ledger) CreateTasks(ctx context.Context, tasks []core.IngestTask) error {
	_ = ctx
	if l == nil {
		return fmt.Errorf("ledger is nil")
	}
	l.mu.Lock()
	defer l.mu.Unlock()

	for _, task := range tasks {
		key := taskKey(task.ArtifactRef, task.TargetID, task.VersionStart)
		if key == "" {
			return fmt.Errorf("task key is empty")
		}
		if task.CreatedAt.IsZero() {
			task.CreatedAt = time.Now().UTC()
		}
		if task.UpdatedAt.IsZero() {
			task.UpdatedAt = task.CreatedAt
		}
		l.tasks[key] = task
	}
	return nil
}

// UpdateTask applies updates to an existing task.
func (l *Ledger) UpdateTask(ctx context.Context, update core.IngestTaskUpdate) error {
	_ = ctx
	if l == nil {
		return fmt.Errorf("ledger is nil")
	}
	key := taskKey(update.ArtifactRef, update.TargetID, update.VersionStart)
	if key == "" {
		return fmt.Errorf("task key is empty")
	}

	l.mu.Lock()
	defer l.mu.Unlock()

	task, ok := l.tasks[key]
	if !ok {
		return fmt.Errorf("task not found")
	}
	task.Status = update.Status
	task.Attempts = update.Attempts
	task.Error = update.Error
	task.InputDigest = update.InputDigest
	if update.UpdatedAt.IsZero() {
		task.UpdatedAt = time.Now().UTC()
	} else {
		task.UpdatedAt = update.UpdatedAt
	}
	l.tasks[key] = task
	return nil
}

// ListTasks returns tasks matching artifact_ref, version_start, and status filters.
func (l *Ledger) ListTasks(ctx context.Context, repoRef core.ArtifactRef, versionStart int64, statuses []core.IngestTaskStatus) ([]core.IngestTask, error) {
	_ = ctx
	if l == nil {
		return nil, fmt.Errorf("ledger is nil")
	}
	l.mu.Lock()
	defer l.mu.Unlock()

	allowed := make(map[core.IngestTaskStatus]struct{}, len(statuses))
	for _, status := range statuses {
		allowed[status] = struct{}{}
	}

	var results []core.IngestTask
	for _, task := range l.tasks {
		if task.ArtifactRef != repoRef {
			continue
		}
		if versionStart != 0 && task.VersionStart != versionStart {
			continue
		}
		if len(allowed) > 0 {
			if _, ok := allowed[task.Status]; !ok {
				continue
			}
		}
		results = append(results, task)
	}
	return results, nil
}

// GetTask returns the task for the exact artifact_ref/target/version.
func (l *Ledger) GetTask(ctx context.Context, repoRef core.ArtifactRef, targetID string, versionStart int64) (core.IngestTask, bool, error) {
	_ = ctx
	if l == nil {
		return core.IngestTask{}, false, fmt.Errorf("ledger is nil")
	}
	key := taskKey(repoRef, targetID, versionStart)
	if key == "" {
		return core.IngestTask{}, false, fmt.Errorf("task key is empty")
	}
	l.mu.Lock()
	defer l.mu.Unlock()

	task, ok := l.tasks[key]
	return task, ok, nil
}

// LatestTask returns the most recent task before the provided version_start.
func (l *Ledger) LatestTask(ctx context.Context, repoRef core.ArtifactRef, targetID string, beforeVersionStart int64) (core.IngestTask, bool, error) {
	_ = ctx
	if l == nil {
		return core.IngestTask{}, false, fmt.Errorf("ledger is nil")
	}
	l.mu.Lock()
	defer l.mu.Unlock()

	var (
		found core.IngestTask
		ok    bool
	)
	for _, task := range l.tasks {
		if task.ArtifactRef != repoRef {
			continue
		}
		if task.TargetID != targetID {
			continue
		}
		if beforeVersionStart != 0 && task.VersionStart >= beforeVersionStart {
			continue
		}
		if !ok || task.VersionStart > found.VersionStart {
			found = task
			ok = true
		}
	}
	return found, ok, nil
}

// taskKey builds a stable key for a ledger task.
func taskKey(ref core.ArtifactRef, targetID string, versionStart int64) string {
	if ref.ArtifactID == "" || targetID == "" || versionStart == 0 {
		return ""
	}
	return fmt.Sprintf("%s|%s|%d", ref.String(), targetID, versionStart)
}
