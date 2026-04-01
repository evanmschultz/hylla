// Package cli wires CLI commands to application services.
package cli

import (
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

// pruneStaleMCPRuntimeRegistry removes dead or unreachable running MCP entries from runtime state.
func pruneStaleMCPRuntimeRegistry(path string, registry mcpRuntimeRegistry) (mcpRuntimeRegistry, error) {
	if len(registry.Instances) == 0 {
		return registry, nil
	}
	mutated := false
	for key, entry := range registry.Instances {
		status := strings.TrimSpace(strings.ToLower(entry.Status))
		if status == "" {
			status = "running"
		}
		if entry.Status != status {
			entry.Status = status
			registry.Instances[key] = entry
			mutated = true
		}
		if status != "running" {
			delete(registry.Instances, key)
			mutated = true
			continue
		}
		baseURL := strings.TrimSpace(entry.BaseURL)
		if baseURL == "" {
			baseURL = mcpBaseURL(entry.ListenAddr, entry.Endpoint)
			entry.BaseURL = baseURL
			registry.Instances[key] = entry
			mutated = true
		}
		if isRuntimeMCPBaseURLReachable(baseURL) {
			continue
		}
		if entry.PID > 0 && isRuntimeProcessAlive(entry.PID) {
			continue
		}
		delete(registry.Instances, key)
		mutated = true
	}
	if !mutated {
		return registry, nil
	}
	registry.Version = mcpRuntimeRegistryVersion
	registry.UpdatedAt = time.Now().UTC()
	return registry, writeMCPRuntimeRegistry(path, registry)
}

// pruneStaleInspectRuntimeRegistry removes dead running inspect/update entries from runtime state.
func pruneStaleInspectRuntimeRegistry(path string, registry inspectRuntimeRegistry) (inspectRuntimeRegistry, error) {
	if len(registry.Instances) == 0 {
		return registry, nil
	}
	mutated := false
	for key, entry := range registry.Instances {
		status := normalizeInspectRuntimeStatus(entry.Status)
		if entry.Status != status {
			entry.Status = status
			registry.Instances[key] = entry
			mutated = true
		}
		switch status {
		case "running", "stopping":
			if entry.PID <= 0 || isRuntimeProcessAlive(entry.PID) {
				continue
			}
			delete(registry.Instances, key)
			mutated = true
		}
	}
	if !mutated {
		return registry, nil
	}
	registry.Version = inspectRuntimeRegistryVersion
	registry.UpdatedAt = time.Now().UTC()
	return registry, writeInspectRuntimeRegistry(path, registry)
}

// pruneHistoricalInspectRuntimeRegistry removes terminal inspect/update rows that predate the current TUI session.
func pruneHistoricalInspectRuntimeRegistry(path string, registry inspectRuntimeRegistry, sessionStartedAt time.Time) (inspectRuntimeRegistry, error) {
	if len(registry.Instances) == 0 {
		return registry, nil
	}
	mutated := false
	cutoff := externalInspectTerminalCutoff(sessionStartedAt, time.Now().UTC())
	for key, entry := range registry.Instances {
		status := normalizeInspectRuntimeStatus(entry.Status)
		switch status {
		case "running", "stopping":
			continue
		}
		updatedAt := entry.UpdatedAt.UTC()
		startedAt := entry.StartedAt.UTC()
		if !updatedAt.IsZero() && !updatedAt.Before(cutoff) {
			continue
		}
		if !startedAt.IsZero() && !startedAt.Before(cutoff) {
			continue
		}
		delete(registry.Instances, key)
		mutated = true
	}
	if !mutated {
		return registry, nil
	}
	registry.Version = inspectRuntimeRegistryVersion
	registry.UpdatedAt = time.Now().UTC()
	return registry, writeInspectRuntimeRegistry(path, registry)
}

// pruneSyntheticInspectRuntimeRegistry removes obviously synthetic example/test rows from persisted inspect runtime state.
func pruneSyntheticInspectRuntimeRegistry(path string, registry inspectRuntimeRegistry) (inspectRuntimeRegistry, error) {
	if len(registry.Instances) == 0 {
		return registry, nil
	}
	mutated := false
	for key, entry := range registry.Instances {
		if !isSyntheticInspectRuntimeEntry(entry) {
			continue
		}
		delete(registry.Instances, key)
		mutated = true
	}
	if !mutated {
		return registry, nil
	}
	registry.Version = inspectRuntimeRegistryVersion
	registry.UpdatedAt = time.Now().UTC()
	return registry, writeInspectRuntimeRegistry(path, registry)
}

// shouldPersistExternalInspectRuntime reports whether one external inspect/update run should write runtime state to disk.
func shouldPersistExternalInspectRuntime(config core.Config) bool {
	if strings.TrimSpace(config.Meta.ConfigPath) != "" {
		return true
	}
	base := strings.TrimSpace(filepath.Base(os.Args[0]))
	return !strings.HasSuffix(base, ".test")
}
