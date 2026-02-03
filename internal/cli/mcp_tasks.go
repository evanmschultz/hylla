// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"fmt"
	"sync"
	"time"

	"github.com/evanmschultz/hylla/internal/ports"
)

// taskManager tracks asynchronous MCP tasks and their progress.
type taskManager struct {
	logger ports.Logger           // logger reports task lifecycle events.
	mu     sync.Mutex             // mu guards task updates.
	tasks  map[string]*taskRecord // tasks stores task records by ID.
}

// taskRecord captures task status and progress metadata.
type taskRecord struct {
	ID        string    `json:"id"`                // ID is the task identifier.
	Name      string    `json:"name"`              // Name labels the task purpose.
	Status    string    `json:"status"`            // Status reports task lifecycle state.
	Progress  int       `json:"progress"`          // Progress is the current progress value.
	Total     int       `json:"total"`             // Total is the maximum progress value.
	Message   string    `json:"message,omitempty"` // Message is the latest progress message.
	Error     string    `json:"error,omitempty"`   // Error holds the failure message, if any.
	CreatedAt time.Time `json:"created_at"`        // CreatedAt marks task creation time.
	UpdatedAt time.Time `json:"updated_at"`        // UpdatedAt marks the last update time.
}

// taskNotifier is invoked whenever a task updates.
type taskNotifier func(taskRecord)

// taskState provides helpers for updating task progress.
type taskState struct {
	manager *taskManager // manager tracks the task lifecycle.
	id      string       // id is the task identifier.
	notify  taskNotifier // notify emits progress updates.
}

// newTaskManager constructs a task manager with an empty registry.
func newTaskManager(logger ports.Logger) *taskManager {
	return &taskManager{
		logger: logger,
		tasks:  map[string]*taskRecord{},
	}
}

// Start launches a task and returns the initial record.
func (m *taskManager) Start(ctx context.Context, name string, notify taskNotifier, run func(context.Context, *taskState) error) (taskRecord, error) {
	if m == nil {
		return taskRecord{}, fmt.Errorf("task manager is nil")
	}
	taskID, err := newTaskID()
	if err != nil {
		return taskRecord{}, err
	}
	record := &taskRecord{
		ID:        taskID,
		Name:      name,
		Status:    "queued",
		Progress:  0,
		Total:     100,
		CreatedAt: time.Now().UTC(),
		UpdatedAt: time.Now().UTC(),
	}
	m.mu.Lock()
	m.tasks[taskID] = record
	snapshot := *record
	m.mu.Unlock()
	if notify != nil {
		notify(snapshot)
	}
	if m.logger != nil {
		m.logger.Info("task queued", "task_id", snapshot.ID, "task_name", snapshot.Name, "status", snapshot.Status, "progress", snapshot.Progress, "total", snapshot.Total)
	}
	state := &taskState{manager: m, id: taskID, notify: notify}
	go func() {
		m.setStatus(taskID, "running", "", notify)
		runErr := run(ctx, state)
		if runErr != nil {
			m.setStatus(taskID, "failed", runErr.Error(), notify)
			return
		}
		m.setStatus(taskID, "completed", "", notify)
	}()
	return snapshot, nil
}

// StartInline runs a task synchronously and returns the final record.
func (m *taskManager) StartInline(ctx context.Context, name string, notify taskNotifier, run func(context.Context, *taskState) error) (taskRecord, error) {
	if m == nil {
		return taskRecord{}, fmt.Errorf("task manager is nil")
	}
	taskID, err := newTaskID()
	if err != nil {
		return taskRecord{}, err
	}
	record := &taskRecord{
		ID:        taskID,
		Name:      name,
		Status:    "queued",
		Progress:  0,
		Total:     100,
		CreatedAt: time.Now().UTC(),
		UpdatedAt: time.Now().UTC(),
	}
	m.mu.Lock()
	m.tasks[taskID] = record
	snapshot := *record
	m.mu.Unlock()
	if notify != nil {
		notify(snapshot)
	}
	if m.logger != nil {
		m.logger.Info("task queued", "task_id", snapshot.ID, "task_name", snapshot.Name, "status", snapshot.Status, "progress", snapshot.Progress, "total", snapshot.Total)
	}
	state := &taskState{manager: m, id: taskID, notify: notify}
	m.setStatus(taskID, "running", "", notify)
	runErr := run(ctx, state)
	if runErr != nil {
		m.setStatus(taskID, "failed", runErr.Error(), notify)
	} else {
		m.setStatus(taskID, "completed", "", notify)
	}
	m.mu.Lock()
	finalSnapshot := *m.tasks[taskID]
	m.mu.Unlock()
	return finalSnapshot, runErr
}

// Get returns a task record by ID.
func (m *taskManager) Get(id string) (taskRecord, bool) {
	if m == nil {
		return taskRecord{}, false
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	record, ok := m.tasks[id]
	if !ok {
		return taskRecord{}, false
	}
	return *record, true
}

// Update updates task progress and message.
func (t *taskState) Update(progress, total int, message string) {
	if t == nil || t.manager == nil {
		return
	}
	t.manager.updateProgress(t.id, progress, total, message, t.notify)
}

// updateProgress mutates task progress state.
func (m *taskManager) updateProgress(id string, progress, total int, message string, notify taskNotifier) {
	m.mu.Lock()
	record, ok := m.tasks[id]
	var snapshot taskRecord
	if ok {
		if total > 0 {
			record.Total = total
		}
		if progress >= 0 {
			record.Progress = progress
		}
		if message != "" {
			record.Message = message
		}
		record.UpdatedAt = time.Now().UTC()
		snapshot = *record
	}
	m.mu.Unlock()
	if ok && notify != nil {
		notify(snapshot)
	}
	if ok && m.logger != nil {
		fields := []any{
			"task_id", snapshot.ID,
			"task_name", snapshot.Name,
			"status", snapshot.Status,
			"progress", snapshot.Progress,
			"total", snapshot.Total,
		}
		if snapshot.Message != "" {
			fields = append(fields, "message", snapshot.Message)
		}
		m.logger.Info("task progress", fields...)
	}
}

// setStatus updates the task status and optional error.
func (m *taskManager) setStatus(id string, status string, errMsg string, notify taskNotifier) {
	m.mu.Lock()
	record, ok := m.tasks[id]
	var snapshot taskRecord
	if ok {
		record.Status = status
		record.Error = errMsg
		record.UpdatedAt = time.Now().UTC()
		snapshot = *record
	}
	m.mu.Unlock()
	if ok && notify != nil {
		notify(snapshot)
	}
	if ok && m.logger != nil {
		fields := []any{
			"task_id", snapshot.ID,
			"task_name", snapshot.Name,
			"status", snapshot.Status,
		}
		if snapshot.Error != "" {
			fields = append(fields, "error", snapshot.Error)
		}
		m.logger.Info("task status", fields...)
	}
}

// newTaskID generates a unique task identifier.
func newTaskID() (string, error) {
	buf := make([]byte, 8)
	if _, err := rand.Read(buf); err != nil {
		return "", fmt.Errorf("generate task id: %w", err)
	}
	return fmt.Sprintf("task-%s", hex.EncodeToString(buf)), nil
}
