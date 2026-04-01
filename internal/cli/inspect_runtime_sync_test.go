// Package cli wires CLI commands to application services.
package cli

import (
	"bytes"
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/adapters/observability/logger"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// TestRunWithExternalInspectRuntime_WritesRegistryAndProcessLog verifies external inspect/update runs persist TUI runtime state and per-process logs.
func TestRunWithExternalInspectRuntime_WritesRegistryAndProcessLog(t *testing.T) {
	projectRoot := t.TempDir()
	logPath := filepath.Join(projectRoot, ".hylla", "logs", "hylla.log")
	config := core.Config{
		CLI: core.CLIConfig{
			LogFile: logPath,
		},
		Meta: core.ConfigMeta{
			ConfigPath: filepath.Join(projectRoot, ".hylla", "config.toml"),
		},
	}
	var output bytes.Buffer
	baseLogger := logger.New(&output)
	if err := ApplyLogLevel(baseLogger, "debug"); err != nil {
		t.Fatalf("ApplyLogLevel: %v", err)
	}
	startedAt := nowForTest(t).Add(-1 * time.Minute)
	entry := inspectRuntimeRegistryInstance{
		ID:        "inspect-cli-01",
		PID:       os.Getpid(),
		Kind:      "inspect",
		Title:     "Ingest github.com/evanmschultz/hylla",
		Status:    "running",
		RunID:     "inspect-cli-01",
		StartedAt: startedAt,
	}
	if err := runWithExternalInspectRuntime(context.Background(), baseLogger, config, entry, func(log ports.Logger) error {
		log.Info("external inspect started", "artifact_ref", "github.com/evanmschultz/hylla@main")
		return nil
	}); err != nil {
		t.Fatalf("runWithExternalInspectRuntime: %v", err)
	}
	registryPath, err := inspectRuntimeRegistryPathForConfig(config)
	if err != nil {
		t.Fatalf("inspectRuntimeRegistryPathForConfig: %v", err)
	}
	registry, err := loadInspectRuntimeRegistry(registryPath)
	if err != nil {
		t.Fatalf("loadInspectRuntimeRegistry: %v", err)
	}
	got, ok := registry.Instances["inspect-cli-01"]
	if !ok {
		t.Fatalf("expected runtime entry for inspect-cli-01")
	}
	if got.Status != "completed" {
		t.Fatalf("status = %q, want %q", got.Status, "completed")
	}
	processLogPath, err := resolveProcessLogFilePath(logPath, "inspect-cli-01")
	if err != nil {
		t.Fatalf("resolveProcessLogFilePath: %v", err)
	}
	payload, err := os.ReadFile(processLogPath)
	if err != nil {
		t.Fatalf("read process log file: %v", err)
	}
	if !strings.Contains(string(payload), "external inspect started") {
		t.Fatalf("process log missing mirrored content: %q", string(payload))
	}
	if !strings.Contains(output.String(), "external inspect started") {
		t.Fatalf("base logger output missing mirrored content: %q", output.String())
	}
}

// TestInspectInstances_AttachesRuntimeInspectInstancesAfterStartup verifies the TUI picks up external inspect/update rows that appear after startup.
func TestInspectInstances_AttachesRuntimeInspectInstancesAfterStartup(t *testing.T) {
	projectRoot := t.TempDir()
	logPath := filepath.Join(projectRoot, ".hylla", "logs", "hylla.log")
	config := core.Config{
		CLI: core.CLIConfig{
			LogFile: logPath,
		},
		Meta: core.ConfigMeta{
			ConfigPath: filepath.Join(projectRoot, ".hylla", "config.toml"),
		},
	}
	service := newTUIService(&Runner{config: config})
	if got := len(service.InspectInstances()); got != 0 {
		t.Fatalf("initial InspectInstances length = %d, want 0", got)
	}
	registryPath, err := inspectRuntimeRegistryPathForConfig(config)
	if err != nil {
		t.Fatalf("inspectRuntimeRegistryPathForConfig: %v", err)
	}
	entry := inspectRuntimeRegistryInstance{
		ID:        "update-20260331T220000Z",
		PID:       os.Getpid(),
		Kind:      "update",
		Title:     "Update github.com/evanmschultz/hylla@main",
		Status:    "running",
		StartedAt: service.session.startedAt.Add(1 * time.Second),
		UpdatedAt: service.session.startedAt.Add(1 * time.Second),
	}
	registry := inspectRuntimeRegistry{
		Version:   inspectRuntimeRegistryVersion,
		UpdatedAt: entry.UpdatedAt,
		Instances: map[string]inspectRuntimeRegistryInstance{
			entry.ID: entry,
		},
	}
	if err := writeInspectRuntimeRegistry(registryPath, registry); err != nil {
		t.Fatalf("writeInspectRuntimeRegistry: %v", err)
	}
	processLogPath, err := resolveProcessLogFilePath(logPath, entry.ID)
	if err != nil {
		t.Fatalf("resolveProcessLogFilePath: %v", err)
	}
	if err := os.MkdirAll(filepath.Dir(processLogPath), 0o755); err != nil {
		t.Fatalf("mkdir process log dir: %v", err)
	}
	if err := os.WriteFile(processLogPath, []byte("external update line\n"), 0o600); err != nil {
		t.Fatalf("write process log file: %v", err)
	}
	instances := service.InspectInstances()
	if len(instances) != 1 {
		t.Fatalf("InspectInstances length = %d, want 1", len(instances))
	}
	if instances[0].ID != entry.ID {
		t.Fatalf("row id = %q, want %q", instances[0].ID, entry.ID)
	}
	if instances[0].Title != entry.Title {
		t.Fatalf("row title = %q, want %q", instances[0].Title, entry.Title)
	}
	if instances[0].Status != "running" {
		t.Fatalf("row status = %q, want %q", instances[0].Status, "running")
	}
	if instances[0].LogFilePath != processLogPath {
		t.Fatalf("row log file path = %q, want %q", instances[0].LogFilePath, processLogPath)
	}
	if instances[0].Logs == nil {
		t.Fatalf("expected attached external logs")
	}
	if !strings.Contains(instances[0].Logs.String(), "external update line") {
		t.Fatalf("attached logs = %q, want external update line", instances[0].Logs.String())
	}
}

// TestInspectInstances_PrunesDeadRunningRuntimeEntries verifies dead running external rows are removed before TUI attachment.
func TestInspectInstances_PrunesDeadRunningRuntimeEntries(t *testing.T) {
	projectRoot := t.TempDir()
	config := core.Config{
		Meta: core.ConfigMeta{
			ConfigPath: filepath.Join(projectRoot, ".hylla", "config.toml"),
		},
	}
	registryPath, err := inspectRuntimeRegistryPathForConfig(config)
	if err != nil {
		t.Fatalf("inspectRuntimeRegistryPathForConfig: %v", err)
	}
	startedAt := nowForTest(t).Add(-2 * time.Minute)
	registry := inspectRuntimeRegistry{
		Version:   inspectRuntimeRegistryVersion,
		UpdatedAt: startedAt,
		Instances: map[string]inspectRuntimeRegistryInstance{
			"inspect-stale-01": {
				ID:        "inspect-stale-01",
				PID:       5150,
				Kind:      "inspect",
				Title:     "Ingest github.com/evanmschultz/hylla",
				Status:    "running",
				StartedAt: startedAt,
			},
		},
	}
	if err := writeInspectRuntimeRegistry(registryPath, registry); err != nil {
		t.Fatalf("writeInspectRuntimeRegistry: %v", err)
	}
	originalAlive := isRuntimeProcessAlive
	t.Cleanup(func() { isRuntimeProcessAlive = originalAlive })
	isRuntimeProcessAlive = func(int) bool { return false }

	service := newTUIService(&Runner{config: config})
	if got := len(service.InspectInstances()); got != 0 {
		t.Fatalf("InspectInstances length = %d, want 0", got)
	}
	registry, err = loadInspectRuntimeRegistry(registryPath)
	if err != nil {
		t.Fatalf("loadInspectRuntimeRegistry after prune: %v", err)
	}
	if len(registry.Instances) != 0 {
		t.Fatalf("runtime registry still has %d entries, want 0", len(registry.Instances))
	}
}

// TestInspectInstances_HidesPreSessionExternalRows verifies a fresh TUI session only auto-attaches external rows created during that session.
func TestInspectInstances_HidesPreSessionExternalRows(t *testing.T) {
	projectRoot := t.TempDir()
	config := core.Config{
		Meta: core.ConfigMeta{
			ConfigPath: filepath.Join(projectRoot, ".hylla", "config.toml"),
		},
	}
	registryPath, err := inspectRuntimeRegistryPathForConfig(config)
	if err != nil {
		t.Fatalf("inspectRuntimeRegistryPathForConfig: %v", err)
	}
	oldStartedAt := nowForTest(t).Add(-10 * time.Minute)
	oldUpdatedAt := oldStartedAt.Add(30 * time.Second)
	registry := inspectRuntimeRegistry{
		Version:   inspectRuntimeRegistryVersion,
		UpdatedAt: oldUpdatedAt,
		Instances: map[string]inspectRuntimeRegistryInstance{
			"inspect-old-01": {
				ID:        "inspect-old-01",
				PID:       5150,
				Kind:      "inspect",
				Title:     "Ingest stale row",
				Status:    "completed",
				StartedAt: oldStartedAt,
				UpdatedAt: oldUpdatedAt,
			},
			"inspect-running-01": {
				ID:        "inspect-running-01",
				PID:       os.Getpid(),
				Kind:      "inspect",
				Title:     "Ingest running before session",
				Status:    "running",
				StartedAt: oldStartedAt,
				UpdatedAt: oldUpdatedAt,
			},
			"inspect-current-01": {
				ID:        "inspect-current-01",
				PID:       os.Getpid(),
				Kind:      "inspect",
				Title:     "Ingest running this session",
				Status:    "running",
				StartedAt: nowForTest(t).Add(10 * time.Second),
				UpdatedAt: nowForTest(t).Add(10 * time.Second),
			},
		},
	}
	if err := writeInspectRuntimeRegistry(registryPath, registry); err != nil {
		t.Fatalf("writeInspectRuntimeRegistry: %v", err)
	}

	service := newTUIService(&Runner{config: config})
	instances := service.InspectInstances()
	if len(instances) != 1 {
		t.Fatalf("InspectInstances length = %d, want 1", len(instances))
	}
	if instances[0].ID != "inspect-current-01" {
		t.Fatalf("row id = %q, want %q", instances[0].ID, "inspect-current-01")
	}
	registry, err = loadInspectRuntimeRegistry(registryPath)
	if err != nil {
		t.Fatalf("loadInspectRuntimeRegistry: %v", err)
	}
	if len(registry.Instances) != 2 {
		t.Fatalf("runtime registry length = %d, want 2", len(registry.Instances))
	}
	if _, ok := registry.Instances["inspect-old-01"]; ok {
		t.Fatalf("expected stale historical row to be pruned")
	}
}

// TestInspectInstances_PrunesSyntheticRuntimeEntries verifies example/test runtime rows are removed before TUI attachment.
func TestInspectInstances_PrunesSyntheticRuntimeEntries(t *testing.T) {
	projectRoot := t.TempDir()
	config := core.Config{
		Meta: core.ConfigMeta{
			ConfigPath: filepath.Join(projectRoot, ".hylla", "config.toml"),
		},
	}
	registryPath, err := inspectRuntimeRegistryPathForConfig(config)
	if err != nil {
		t.Fatalf("inspectRuntimeRegistryPathForConfig: %v", err)
	}
	startedAt := nowForTest(t).Add(-1 * time.Minute)
	registry := inspectRuntimeRegistry{
		Version:   inspectRuntimeRegistryVersion,
		UpdatedAt: startedAt,
		Instances: map[string]inspectRuntimeRegistryInstance{
			"inspect-synthetic-01": {
				ID:        "inspect-synthetic-01",
				PID:       os.Getpid(),
				Kind:      "inspect",
				Title:     "Ingest feature/bootstrap (example.com/repo)",
				Status:    "running",
				StartedAt: startedAt,
				UpdatedAt: startedAt,
			},
		},
	}
	if err := writeInspectRuntimeRegistry(registryPath, registry); err != nil {
		t.Fatalf("writeInspectRuntimeRegistry: %v", err)
	}

	service := newTUIService(&Runner{config: config})
	if got := len(service.InspectInstances()); got != 0 {
		t.Fatalf("InspectInstances length = %d, want 0", got)
	}
	registry, err = loadInspectRuntimeRegistry(registryPath)
	if err != nil {
		t.Fatalf("loadInspectRuntimeRegistry: %v", err)
	}
	if len(registry.Instances) != 0 {
		t.Fatalf("runtime registry length = %d, want 0", len(registry.Instances))
	}
}

// TestInspectInstances_PrunesTerminalRuntimeEntriesOlderThanRetention verifies long-running TUI sessions still age out old external terminal rows.
func TestInspectInstances_PrunesTerminalRuntimeEntriesOlderThanRetention(t *testing.T) {
	projectRoot := t.TempDir()
	config := core.Config{
		Meta: core.ConfigMeta{
			ConfigPath: filepath.Join(projectRoot, ".hylla", "config.toml"),
		},
	}
	service := newTUIService(&Runner{config: config})
	service.session.startedAt = nowForTest(t).Add(-2 * externalInspectTerminalRetention)

	registryPath, err := inspectRuntimeRegistryPathForConfig(config)
	if err != nil {
		t.Fatalf("inspectRuntimeRegistryPathForConfig: %v", err)
	}
	oldUpdatedAt := nowForTest(t).Add(-1 * externalInspectTerminalRetention).Add(-5 * time.Minute)
	registry := inspectRuntimeRegistry{
		Version:   inspectRuntimeRegistryVersion,
		UpdatedAt: oldUpdatedAt,
		Instances: map[string]inspectRuntimeRegistryInstance{
			"inspect-expired-01": {
				ID:        "inspect-expired-01",
				PID:       5150,
				Kind:      "inspect",
				Title:     "Ingest expired row",
				Status:    "completed",
				StartedAt: oldUpdatedAt.Add(-1 * time.Minute),
				UpdatedAt: oldUpdatedAt,
			},
		},
	}
	if err := writeInspectRuntimeRegistry(registryPath, registry); err != nil {
		t.Fatalf("writeInspectRuntimeRegistry: %v", err)
	}

	instances := service.InspectInstances()
	if len(instances) != 0 {
		t.Fatalf("InspectInstances length = %d, want 0", len(instances))
	}
	registry, err = loadInspectRuntimeRegistry(registryPath)
	if err != nil {
		t.Fatalf("loadInspectRuntimeRegistry: %v", err)
	}
	if len(registry.Instances) != 0 {
		t.Fatalf("runtime registry length = %d, want 0", len(registry.Instances))
	}
}

// TestDismissInspect_RemovesExternalRuntimeInspectEntry verifies terminal external rows can be dismissed and pruned from the runtime registry.
func TestDismissInspect_RemovesExternalRuntimeInspectEntry(t *testing.T) {
	projectRoot := t.TempDir()
	config := core.Config{
		Meta: core.ConfigMeta{
			ConfigPath: filepath.Join(projectRoot, ".hylla", "config.toml"),
		},
	}
	service := newTUIService(&Runner{config: config})
	registryPath, err := inspectRuntimeRegistryPathForConfig(config)
	if err != nil {
		t.Fatalf("inspectRuntimeRegistryPathForConfig: %v", err)
	}
	entry := inspectRuntimeRegistryInstance{
		ID:        "inspect-cli-terminal",
		PID:       5150,
		Kind:      "inspect",
		Title:     "Ingest github.com/evanmschultz/hylla",
		Status:    "completed",
		StartedAt: service.session.startedAt.Add(1 * time.Second),
		UpdatedAt: service.session.startedAt.Add(1 * time.Second),
	}
	registry := inspectRuntimeRegistry{
		Version:   inspectRuntimeRegistryVersion,
		UpdatedAt: entry.UpdatedAt,
		Instances: map[string]inspectRuntimeRegistryInstance{
			entry.ID: entry,
		},
	}
	if err := writeInspectRuntimeRegistry(registryPath, registry); err != nil {
		t.Fatalf("writeInspectRuntimeRegistry: %v", err)
	}
	instances := service.InspectInstances()
	if len(instances) != 1 {
		t.Fatalf("InspectInstances length = %d, want 1", len(instances))
	}
	if err := service.DismissInspect(context.Background(), entry.ID); err != nil {
		t.Fatalf("DismissInspect: %v", err)
	}
	instances = service.InspectInstances()
	if len(instances) != 0 {
		t.Fatalf("InspectInstances length after dismiss = %d, want 0", len(instances))
	}
	registry, err = loadInspectRuntimeRegistry(registryPath)
	if err != nil {
		t.Fatalf("loadInspectRuntimeRegistry: %v", err)
	}
	if len(registry.Instances) != 0 {
		t.Fatalf("runtime registry still has %d entries, want 0", len(registry.Instances))
	}
}

// TestUpdateInspectRuntimeRegistryTaskProgress verifies MCP task progress mutates matching external inspect rows.
func TestUpdateInspectRuntimeRegistryTaskProgress(t *testing.T) {
	projectRoot := t.TempDir()
	config := core.Config{
		Meta: core.ConfigMeta{
			ConfigPath: filepath.Join(projectRoot, ".hylla", "config.toml"),
		},
	}
	registryPath, err := inspectRuntimeRegistryPathForConfig(config)
	if err != nil {
		t.Fatalf("inspectRuntimeRegistryPathForConfig: %v", err)
	}
	startedAt := nowForTest(t).Add(-2 * time.Minute)
	registry := inspectRuntimeRegistry{
		Version:   inspectRuntimeRegistryVersion,
		UpdatedAt: startedAt,
		Instances: map[string]inspectRuntimeRegistryInstance{
			"inspect-task-01": {
				ID:        "inspect-task-01",
				PID:       5150,
				Kind:      "inspect",
				Title:     "Ingest github.com/evanmschultz/hylla",
				Status:    "running",
				RunID:     "inspect-update-1",
				TaskID:    "task-123",
				StartedAt: startedAt,
			},
		},
	}
	if err := writeInspectRuntimeRegistry(registryPath, registry); err != nil {
		t.Fatalf("writeInspectRuntimeRegistry: %v", err)
	}
	progress := inspectTaskProgressNotification{
		TaskID:   "task-123",
		Status:   "running",
		Progress: 6,
		Total:    10,
		Message:  "embeddings 6/10",
	}
	if err := updateInspectRuntimeRegistryTaskProgress(registryPath, progress); err != nil {
		t.Fatalf("updateInspectRuntimeRegistryTaskProgress: %v", err)
	}
	registry, err = loadInspectRuntimeRegistry(registryPath)
	if err != nil {
		t.Fatalf("loadInspectRuntimeRegistry: %v", err)
	}
	got := registry.Instances["inspect-task-01"]
	if got.Progress != 6 || got.Total != 10 {
		t.Fatalf("progress = %d/%d, want 6/10", got.Progress, got.Total)
	}
	if got.Message != "embeddings 6/10" {
		t.Fatalf("message = %q, want %q", got.Message, "embeddings 6/10")
	}
	if summary := inspectRuntimeProgressSummary(got); summary != "6/10 • embeddings 6/10" {
		t.Fatalf("progress summary = %q, want %q", summary, "6/10 • embeddings 6/10")
	}
	progress = inspectTaskProgressNotification{
		TaskID:   "task-123",
		Status:   "failed",
		Progress: 10,
		Total:    10,
		Error:    "provider failed",
	}
	if err := updateInspectRuntimeRegistryTaskProgress(registryPath, progress); err != nil {
		t.Fatalf("updateInspectRuntimeRegistryTaskProgress failed status: %v", err)
	}
	registry, err = loadInspectRuntimeRegistry(registryPath)
	if err != nil {
		t.Fatalf("loadInspectRuntimeRegistry failed status: %v", err)
	}
	got = registry.Instances["inspect-task-01"]
	if got.Status != "error" {
		t.Fatalf("status = %q, want %q", got.Status, "error")
	}
	if got.Error != "provider failed" {
		t.Fatalf("error = %q, want %q", got.Error, "provider failed")
	}
}

// TestShouldPersistExternalInspectRuntime_SkipsImplicitTestProjectRuntime verifies test binaries without an explicit config path do not write runtime rows into the checkout.
func TestShouldPersistExternalInspectRuntime_SkipsImplicitTestProjectRuntime(t *testing.T) {
	if got := shouldPersistExternalInspectRuntime(core.DefaultConfig()); got {
		t.Fatalf("shouldPersistExternalInspectRuntime(default config) = true, want false in test binaries")
	}

	config := core.DefaultConfig()
	config.Meta.ConfigPath = filepath.Join(t.TempDir(), ".hylla", "config.toml")
	if got := shouldPersistExternalInspectRuntime(config); !got {
		t.Fatalf("shouldPersistExternalInspectRuntime(explicit config path) = false, want true")
	}
}
