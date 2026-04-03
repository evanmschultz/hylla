// Package cli wires CLI commands to application services.
package cli

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/adapters/observability/logger"
	"github.com/evanmschultz/hylla/internal/cli/tui"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/muesli/termenv"
)

const (
	// inspectRuntimeRegistryVersion is the on-disk schema version for inspect/update runtime state.
	inspectRuntimeRegistryVersion = 1
	// inspectRuntimeRegistryFileName stores externally started inspect/update rows.
	inspectRuntimeRegistryFileName = "inspect_instances.json"
	// externalInspectTerminalRetention limits how long completed external inspect/update rows remain visible in the TUI.
	externalInspectTerminalRetention = 20 * time.Minute
)

// inspectRuntimeRegistry stores externally managed inspect/update process state.
type inspectRuntimeRegistry struct {
	Version   int                                       `json:"version"`
	UpdatedAt time.Time                                 `json:"updated_at"`
	Instances map[string]inspectRuntimeRegistryInstance `json:"instances"`
}

// inspectRuntimeRegistryInstance captures one externally managed inspect/update process.
type inspectRuntimeRegistryInstance struct {
	ID          string    `json:"id"`
	PID         int       `json:"pid"`
	Kind        string    `json:"kind"`
	Title       string    `json:"title"`
	Status      string    `json:"status"`
	RunID       string    `json:"run_id,omitempty"`
	TaskID      string    `json:"task_id,omitempty"`
	ArtifactRef string    `json:"artifact_ref,omitempty"`
	Progress    int       `json:"progress,omitempty"`
	Total       int       `json:"total,omitempty"`
	Message     string    `json:"message,omitempty"`
	Error       string    `json:"error,omitempty"`
	StartedAt   time.Time `json:"started_at"`
	UpdatedAt   time.Time `json:"updated_at"`
}

// inspectTaskProgressNotification captures one MCP task-progress payload for external row updates.
type inspectTaskProgressNotification struct {
	TaskID   string `json:"task_id"`
	Status   string `json:"status"`
	Progress int    `json:"progress"`
	Total    int    `json:"total"`
	Message  string `json:"message"`
	Error    string `json:"error"`
}

// syncRuntimeInspectInstances attaches externally managed inspect/update rows started by CLI or MCP processes.
func (s *tuiService) syncRuntimeInspectInstances() {
	if s == nil || s.session == nil || s.runner == nil {
		return
	}
	if strings.TrimSpace(s.runner.config.Meta.ConfigPath) == "" {
		return
	}
	registryPath, err := inspectRuntimeRegistryPathForConfig(s.runner.config)
	if err != nil {
		s.logWarn("tui inspect runtime attach path resolution failed", "err", err)
		return
	}
	registry, err := loadInspectRuntimeRegistry(registryPath)
	if err != nil {
		s.logWarn("tui inspect runtime attach load failed", "err", err, "path", registryPath)
		return
	}
	registry, err = pruneStaleInspectRuntimeRegistry(registryPath, registry)
	if err != nil {
		s.logWarn("tui inspect runtime prune failed", "err", err, "path", registryPath)
	}
	registry, err = pruneSyntheticInspectRuntimeRegistry(registryPath, registry)
	if err != nil {
		s.logWarn("tui inspect runtime synthetic prune failed", "err", err, "path", registryPath)
	}
	registry, err = pruneHistoricalInspectRuntimeRegistry(registryPath, registry, s.session.startedAt)
	if err != nil {
		s.logWarn("tui inspect runtime history prune failed", "err", err, "path", registryPath)
	}
	s.attachRuntimeInspectRegistry(registry)
}

// attachRuntimeInspectRegistry merges runtime-managed inspect/update rows into the TUI session state.
func (s *tuiService) attachRuntimeInspectRegistry(registry inspectRuntimeRegistry) {
	if s == nil || s.session == nil {
		return
	}
	keys := make([]string, 0, len(registry.Instances))
	for key := range registry.Instances {
		keys = append(keys, key)
	}
	sort.Strings(keys)

	s.session.mu.Lock()
	defer s.session.mu.Unlock()

	seen := map[string]struct{}{}
	for _, key := range keys {
		entry := registry.Instances[key]
		attachable := isAttachableInspectRuntimeEntry(entry, s.session.startedAt)
		processID := strings.TrimSpace(entry.ID)
		if processID == "" {
			processID = strings.TrimSpace(key)
		}
		if processID == "" {
			continue
		}

		// Do not let an external row override a managed in-session row with the same process ID.
		managedConflict := false
		for _, existing := range s.session.inspectRuns {
			if existing == nil {
				continue
			}
			if strings.TrimSpace(existing.ID) == processID && !existing.External {
				managedConflict = true
				break
			}
		}
		if managedConflict {
			continue
		}

		var instance *inspectInstance
		for _, existing := range s.session.inspectRuns {
			if existing == nil || !existing.External {
				continue
			}
			if strings.TrimSpace(existing.RegistryKey) == key {
				instance = existing
				break
			}
		}
		if instance == nil {
			if !attachable {
				continue
			}
			startedAt := entry.StartedAt
			if startedAt.IsZero() {
				startedAt = time.Now().UTC()
			} else {
				startedAt = startedAt.UTC()
			}
			logPaths := s.externalProcessLogPaths(processID)
			instance = &inspectInstance{
				ID:              processID,
				Title:           strings.TrimSpace(entry.Title),
				StartedAt:       startedAt,
				ArtifactRef:     strings.TrimSpace(entry.ArtifactRef),
				Logs:            newFileLogBuffer(tuiMCPAttachLogTailBytes, logPaths...),
				status:          strings.TrimSpace(strings.ToLower(entry.Status)),
				progressSummary: inspectRuntimeProgressSummary(entry),
				External:        true,
				PID:             entry.PID,
				RegistryKey:     key,
				LogFilePath:     s.externalProcessLogPath(processID),
			}
			s.session.inspectRuns = append(s.session.inspectRuns, instance)
			seen[key] = struct{}{}
			continue
		}
		if !attachable {
			continue
		}
		seen[key] = struct{}{}
		instance.mu.Lock()
		instance.ID = processID
		instance.Title = strings.TrimSpace(entry.Title)
		instance.ArtifactRef = strings.TrimSpace(entry.ArtifactRef)
		if !entry.StartedAt.IsZero() {
			instance.StartedAt = entry.StartedAt.UTC()
		}
		instance.status = strings.TrimSpace(strings.ToLower(entry.Status))
		instance.progressSummary = inspectRuntimeProgressSummary(entry)
		instance.PID = entry.PID
		instance.RegistryKey = key
		instance.LogFilePath = s.externalProcessLogPath(processID)
		instance.mu.Unlock()
	}

	filtered := s.session.inspectRuns[:0]
	for _, instance := range s.session.inspectRuns {
		if instance == nil {
			continue
		}
		if instance.External {
			if _, ok := seen[strings.TrimSpace(instance.RegistryKey)]; !ok {
				continue
			}
		}
		filtered = append(filtered, instance)
	}
	s.session.inspectRuns = filtered
}

// isAttachableInspectRuntimeEntry reports whether one persisted external row should appear in the current TUI session.
func isAttachableInspectRuntimeEntry(entry inspectRuntimeRegistryInstance, sessionStartedAt time.Time) bool {
	if isSyntheticInspectRuntimeEntry(entry) {
		return false
	}
	if sessionStartedAt.IsZero() {
		cutoff := externalInspectTerminalCutoff(sessionStartedAt, time.Now().UTC())
		if !entry.UpdatedAt.IsZero() && !entry.UpdatedAt.UTC().Before(cutoff) {
			return true
		}
		if !entry.StartedAt.IsZero() && !entry.StartedAt.UTC().Before(cutoff) {
			return true
		}
		return false
	}
	sessionStartedAt = sessionStartedAt.UTC()
	if !entry.UpdatedAt.IsZero() && !entry.UpdatedAt.UTC().Before(sessionStartedAt) {
		return true
	}
	if !entry.StartedAt.IsZero() && !entry.StartedAt.UTC().Before(sessionStartedAt) {
		return true
	}
	return false
}

// externalInspectTerminalCutoff computes the oldest terminal external row that should still remain visible.
func externalInspectTerminalCutoff(sessionStartedAt time.Time, now time.Time) time.Time {
	now = now.UTC()
	cutoff := now.Add(-externalInspectTerminalRetention)
	if sessionStartedAt.IsZero() {
		return cutoff
	}
	sessionStartedAt = sessionStartedAt.UTC()
	if sessionStartedAt.After(cutoff) {
		return sessionStartedAt
	}
	return cutoff
}

// isSyntheticInspectRuntimeEntry reports whether one persisted row came from example/test-only runtime state.
func isSyntheticInspectRuntimeEntry(entry inspectRuntimeRegistryInstance) bool {
	fields := []string{
		strings.TrimSpace(entry.Title),
		strings.TrimSpace(entry.ArtifactRef),
		strings.TrimSpace(entry.Message),
		strings.TrimSpace(entry.Error),
	}
	for _, field := range fields {
		lower := strings.ToLower(field)
		if strings.Contains(lower, "example.com/") {
			return true
		}
		if strings.Contains(lower, "testruningest") {
			return true
		}
	}
	return false
}

// inspectRuntimeRegistryPathForConfig resolves the inspect/update runtime registry path from a resolved config.
func inspectRuntimeRegistryPathForConfig(config core.Config) (string, error) {
	projectRoot, err := projectRootForConfigPath(config.Meta.ConfigPath)
	if err != nil {
		return "", err
	}
	return filepath.Join(projectRoot, configDirName, mcpRuntimeRegistryDirName, inspectRuntimeRegistryFileName), nil
}

// loadInspectRuntimeRegistry reads the inspect/update runtime registry, returning an empty registry when absent.
func loadInspectRuntimeRegistry(path string) (inspectRuntimeRegistry, error) {
	registry := inspectRuntimeRegistry{
		Version:   inspectRuntimeRegistryVersion,
		UpdatedAt: time.Now().UTC(),
		Instances: map[string]inspectRuntimeRegistryInstance{},
	}
	if !fileExists(path) {
		return registry, nil
	}
	raw, err := os.ReadFile(path)
	if err != nil {
		return inspectRuntimeRegistry{}, fmt.Errorf("read inspect runtime registry: %w", err)
	}
	if len(bytes.TrimSpace(raw)) == 0 {
		return registry, nil
	}
	if err := json.Unmarshal(raw, &registry); err != nil {
		return inspectRuntimeRegistry{}, fmt.Errorf("decode inspect runtime registry: %w", err)
	}
	if registry.Instances == nil {
		registry.Instances = map[string]inspectRuntimeRegistryInstance{}
	}
	if registry.Version <= 0 {
		registry.Version = inspectRuntimeRegistryVersion
	}
	return registry, nil
}

// writeInspectRuntimeRegistry writes one inspect/update runtime registry payload to disk.
func writeInspectRuntimeRegistry(path string, registry inspectRuntimeRegistry) error {
	raw, err := json.MarshalIndent(registry, "", "  ")
	if err != nil {
		return fmt.Errorf("marshal inspect runtime registry: %w", err)
	}
	return writeFileAtomic(path, append(raw, '\n'), 0o600)
}

// upsertInspectRuntimeRegistryEntry creates or replaces one inspect/update runtime registry entry.
func upsertInspectRuntimeRegistryEntry(path string, key string, entry inspectRuntimeRegistryInstance) error {
	path = strings.TrimSpace(path)
	key = strings.TrimSpace(key)
	if path == "" {
		return fmt.Errorf("inspect runtime registry path is empty")
	}
	if key == "" {
		return fmt.Errorf("inspect runtime registry key is empty")
	}
	registry, err := loadInspectRuntimeRegistry(path)
	if err != nil {
		return err
	}
	now := time.Now().UTC()
	if registry.Instances == nil {
		registry.Instances = map[string]inspectRuntimeRegistryInstance{}
	}
	registry.Version = inspectRuntimeRegistryVersion
	registry.UpdatedAt = now
	entry.ID = strings.TrimSpace(entry.ID)
	if entry.ID == "" {
		entry.ID = key
	}
	entry.Kind = normalizeInspectRuntimeKind(entry.Kind)
	entry.Title = strings.TrimSpace(entry.Title)
	entry.Status = normalizeInspectRuntimeStatus(entry.Status)
	entry.RunID = strings.TrimSpace(entry.RunID)
	entry.TaskID = strings.TrimSpace(entry.TaskID)
	entry.ArtifactRef = strings.TrimSpace(entry.ArtifactRef)
	entry.Message = strings.TrimSpace(entry.Message)
	entry.Error = strings.TrimSpace(entry.Error)
	if entry.Progress < 0 {
		entry.Progress = 0
	}
	if entry.Total < 0 {
		entry.Total = 0
	}
	if entry.Total > 0 && entry.Progress > entry.Total {
		entry.Progress = entry.Total
	}
	if entry.StartedAt.IsZero() {
		entry.StartedAt = now
	}
	entry.StartedAt = entry.StartedAt.UTC()
	entry.UpdatedAt = now
	registry.Instances[key] = entry
	return writeInspectRuntimeRegistry(path, registry)
}

// updateInspectRuntimeRegistryTaskProgress applies one MCP task-progress notification to matching external rows.
func updateInspectRuntimeRegistryTaskProgress(path string, progress inspectTaskProgressNotification) error {
	path = strings.TrimSpace(path)
	progress.TaskID = strings.TrimSpace(progress.TaskID)
	if path == "" || progress.TaskID == "" {
		return nil
	}
	registry, err := loadInspectRuntimeRegistry(path)
	if err != nil {
		return err
	}
	mutated := false
	now := time.Now().UTC()
	for key, entry := range registry.Instances {
		if strings.TrimSpace(entry.TaskID) != progress.TaskID {
			continue
		}
		entry.Status = normalizeInspectRuntimeStatus(progress.Status)
		entry.Progress = progress.Progress
		entry.Total = progress.Total
		entry.Message = strings.TrimSpace(progress.Message)
		entry.Error = strings.TrimSpace(progress.Error)
		entry.UpdatedAt = now
		registry.Instances[key] = entry
		mutated = true
	}
	if !mutated {
		return nil
	}
	registry.Version = inspectRuntimeRegistryVersion
	registry.UpdatedAt = now
	return writeInspectRuntimeRegistry(path, registry)
}

// removeInspectRuntimeRegistryEntry removes one inspect/update runtime registry entry.
func removeInspectRuntimeRegistryEntry(path string, key string, pid int) error {
	path = strings.TrimSpace(path)
	key = strings.TrimSpace(key)
	if path == "" || key == "" {
		return nil
	}
	registry, err := loadInspectRuntimeRegistry(path)
	if err != nil {
		return err
	}
	entry, ok := registry.Instances[key]
	if !ok {
		return nil
	}
	if pid > 0 && entry.PID > 0 && entry.PID != pid {
		return nil
	}
	registry.Version = inspectRuntimeRegistryVersion
	registry.UpdatedAt = time.Now().UTC()
	delete(registry.Instances, key)
	return writeInspectRuntimeRegistry(path, registry)
}

// runWithExternalInspectRuntime mirrors logs into one process-scoped file and records external runtime state for TUI attachment.
func runWithExternalInspectRuntime(ctx context.Context, baseLogger ports.Logger, config core.Config, entry inspectRuntimeRegistryInstance, run func(ports.Logger) error) error {
	processID := strings.TrimSpace(entry.ID)
	if processID == "" {
		return run(baseLogger)
	}
	registryPath := ""
	registryErr := error(nil)
	if shouldPersistExternalInspectRuntime(config) {
		registryPath, registryErr = inspectRuntimeRegistryPathForConfig(config)
	}
	if registryPath != "" && registryErr == nil {
		if err := upsertInspectRuntimeRegistryEntry(registryPath, processID, entry); err != nil && baseLogger != nil {
			baseLogger.Warn("inspect runtime registry running-state write failed", "err", err, "path", registryPath, "key", processID)
		}
	} else if registryErr != nil && baseLogger != nil {
		baseLogger.Warn("inspect runtime registry path resolution failed", "err", registryErr)
	}
	processLogger := baseLogger
	logCloser := io.Closer(nil)
	mirrorLogger, closer, err := newExternalInspectProcessLogger(baseLogger, config, processID)
	if err != nil {
		return err
	}
	processLogger = mirrorLogger
	logCloser = closer
	if logCloser != nil {
		defer func() {
			_ = logCloser.Close()
		}()
	}
	runErr := run(processLogger)
	if registryPath != "" && registryErr == nil {
		finalEntry := entry
		finalEntry.Status = inspectRuntimeStatusForError(runErr, ctx)
		if err := upsertInspectRuntimeRegistryEntry(registryPath, processID, finalEntry); err != nil && processLogger != nil {
			processLogger.Warn("inspect runtime registry final-state write failed", "err", err, "path", registryPath, "key", processID)
		}
	}
	return runErr
}

// newExternalInspectProcessLogger mirrors process logs into one process-scoped file while preserving the original logger output.
func newExternalInspectProcessLogger(baseLogger ports.Logger, config core.Config, processID string) (ports.Logger, io.Closer, error) {
	writer, closer, err := CombineInteractiveProcessMirrorOutput(nil, config.CLI.LogFile, processID)
	if err != nil {
		return nil, nil, err
	}
	mirror := logger.New(writer)
	mirror.SetProcessLogStyles()
	mirror.SetColorProfile(termenv.ColorProfile())
	if err := ApplyLogLevel(mirror, config.CLI.LogLevel); err != nil {
		if closer != nil {
			_ = closer.Close()
		}
		return nil, nil, fmt.Errorf("apply external inspect log level: %w", err)
	}
	return newTeeLogger(baseLogger, mirror), closer, nil
}

// inspectRuntimeStatusForError normalizes a process lifecycle status from one execution result.
func inspectRuntimeStatusForError(err error, ctx context.Context) string {
	if err == nil {
		return "completed"
	}
	if errors.Is(err, context.Canceled) || (ctx != nil && errors.Is(ctx.Err(), context.Canceled)) {
		return "stopped"
	}
	return "error"
}

// normalizeInspectRuntimeStatus normalizes persisted external inspect/update statuses.
func normalizeInspectRuntimeStatus(status string) string {
	switch strings.TrimSpace(strings.ToLower(status)) {
	case "failed":
		return "error"
	case "running", "completed", "error", "stopped", "stopping":
		return strings.TrimSpace(strings.ToLower(status))
	default:
		return "running"
	}
}

// normalizeInspectRuntimeKind normalizes one persisted process kind.
func normalizeInspectRuntimeKind(kind string) string {
	switch strings.TrimSpace(strings.ToLower(kind)) {
	case "inspect", "update":
		return strings.TrimSpace(strings.ToLower(kind))
	default:
		return "inspect"
	}
}

// externalInspectTitleFromOptions derives a user-facing title for one CLI inspect process row.
func externalInspectTitleFromOptions(options inspectOptions) string {
	plan := tuiInspectPlanFromOptions(options)
	title := strings.TrimSpace(inspectProcessTitle(plan))
	if title != "" {
		return title
	}
	return "Ingest"
}

// externalInspectTitleFromMCPArgs derives a user-facing title for one MCP ingest process row.
func externalInspectTitleFromMCPArgs(args ingestArgs) string {
	return externalInspectTitleFromOptions(inspectOptions{
		SourceDir:      strings.TrimSpace(args.SourceDir),
		SourceURL:      strings.TrimSpace(args.SourceURL),
		ArtifactID:     strings.TrimSpace(args.ArtifactID),
		Branch:         strings.TrimSpace(args.Branch),
		Commit:         strings.TrimSpace(args.Commit),
		Ref:            strings.TrimSpace(args.Ref),
		Version:        strings.TrimSpace(args.Version),
		RunID:          strings.TrimSpace(args.RunID),
		EnrichmentMode: strings.TrimSpace(args.EnrichmentMode),
	})
}

// tuiInspectPlanFromOptions maps inspect options into the TUI title helper shape.
func tuiInspectPlanFromOptions(options inspectOptions) tui.InspectPlan {
	return tui.InspectPlan{
		SourceDir: options.SourceDir,
		SourceURL: options.SourceURL,
		Branch:    options.Branch,
		Ref:       options.Ref,
		Version:   options.Version,
		Advanced: tui.InspectAdvanced{
			ArtifactID: options.ArtifactID,
		},
	}
}

// externalUpdateTitle derives a user-facing title for one CLI update process row.
func externalUpdateTitle(options updateOptions) string {
	if options.All {
		return "Update all ingested artifacts"
	}
	if ref := strings.TrimSpace(options.ArtifactRef); ref != "" {
		return "Update " + ref
	}
	return "Update ingested artifacts"
}

// externalUpdateProcessID derives one stable external process identifier for a CLI update run.
func externalUpdateProcessID() string {
	return fmt.Sprintf("update-%s", time.Now().UTC().Format("20060102T150405Z"))
}

// externalInspectRunID ensures a stable run/process id exists for external inspect processes.
func externalInspectRunID(options inspectOptions) string {
	runID := strings.TrimSpace(options.RunID)
	if runID == "" {
		runID = fmt.Sprintf("inspect-%s", time.Now().UTC().Format("20060102T150405Z"))
	}
	return runID
}

// inspectRuntimeProgressSummary renders one concise process-row summary from persisted task progress.
func inspectRuntimeProgressSummary(entry inspectRuntimeRegistryInstance) string {
	parts := make([]string, 0, 2)
	if entry.Total > 0 {
		progress := entry.Progress
		if progress < 0 {
			progress = 0
		}
		if progress > entry.Total {
			progress = entry.Total
		}
		parts = append(parts, fmt.Sprintf("%d/%d", progress, entry.Total))
	}
	if message := strings.TrimSpace(entry.Message); message != "" {
		parts = append(parts, message)
	} else if errText := strings.TrimSpace(entry.Error); errText != "" && strings.EqualFold(strings.TrimSpace(entry.Status), "error") {
		parts = append(parts, errText)
	}
	return strings.TrimSpace(strings.Join(parts, " • "))
}
