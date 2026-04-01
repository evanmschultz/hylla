// Package cli wires CLI commands to application services.
package cli

import (
	"strings"
	"time"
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
