// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"os/exec"
	"strings"
)

// dgraphContainerStatus captures Docker status for a Dgraph container.
type dgraphContainerStatus struct {
	Name   string // Name is the Docker container name.
	Status string // Status is the Docker status string.
	Ports  string // Ports is the published ports summary.
}

// listDgraphContainersFn allows tests to stub Docker queries.
var listDgraphContainersFn = listDgraphContainers

// listDgraphContainers returns Docker container status for Dgraph containers.
func listDgraphContainers(ctx context.Context) ([]dgraphContainerStatus, error) {
	if _, err := exec.LookPath("docker"); err != nil {
		return nil, fmt.Errorf("docker not found on PATH")
	}
	output, err := runDockerOutput(ctx, "ps", "-a", "--format", "{{.Names}}\t{{.Status}}\t{{.Ports}}")
	if err != nil {
		return nil, err
	}
	return filterHyllaDgraphStatuses(parseDgraphContainerOutput(output)), nil
}

// parseDgraphContainerOutput parses docker ps output into status entries.
func parseDgraphContainerOutput(output string) []dgraphContainerStatus {
	lines := strings.Split(strings.TrimSpace(output), "\n")
	statuses := make([]dgraphContainerStatus, 0, len(lines))
	for _, line := range lines {
		line = strings.TrimSpace(line)
		if line == "" {
			continue
		}
		parts := strings.SplitN(line, "\t", 3)
		status := dgraphContainerStatus{Name: strings.TrimSpace(parts[0])}
		if len(parts) > 1 {
			status.Status = strings.TrimSpace(parts[1])
		}
		if len(parts) > 2 {
			status.Ports = strings.TrimSpace(parts[2])
		}
		statuses = append(statuses, status)
	}
	return statuses
}

// filterHyllaDgraphStatuses keeps containers managed by Hylla runtime/VHS flows.
func filterHyllaDgraphStatuses(statuses []dgraphContainerStatus) []dgraphContainerStatus {
	if len(statuses) == 0 {
		return nil
	}
	filtered := make([]dgraphContainerStatus, 0, len(statuses))
	for _, status := range statuses {
		name := strings.TrimSpace(status.Name)
		if !isHyllaDgraphContainerName(name) {
			continue
		}
		filtered = append(filtered, status)
	}
	return filtered
}

// isHyllaDgraphContainerName reports whether a Docker container name belongs to Hylla-managed Dgraph.
func isHyllaDgraphContainerName(name string) bool {
	name = strings.TrimSpace(strings.ToLower(name))
	return strings.HasPrefix(name, "hylla-dgraph") || strings.HasPrefix(name, "hylla-vhs-")
}

// formatDgraphPorts returns a human-readable port summary for a docker ports string.
func formatDgraphPorts(raw string) string {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return ""
	}
	mappings, order := parseDockerPortMappings(raw)
	if len(mappings) == 0 {
		return raw
	}
	labels := []string{}
	addLabel := func(label string, container string) {
		if host, ok := mappings[container]; ok {
			if host != "" {
				labels = append(labels, fmt.Sprintf("%s :%s", label, host))
			}
			delete(mappings, container)
		}
	}
	addLabel("http", "8080")
	addLabel("grpc", "9080")
	for _, container := range order {
		if host, ok := mappings[container]; ok {
			if host != "" {
				labels = append(labels, fmt.Sprintf("port %s :%s", container, host))
			}
		}
	}
	if len(labels) == 0 {
		return raw
	}
	return strings.Join(labels, ", ")
}

// dgraphAddrFromPorts extracts the Dgraph gRPC address from a docker ports string.
func dgraphAddrFromPorts(raw string) string {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return ""
	}
	mappings, _ := parseDockerPortMappings(raw)
	hostPort := strings.TrimSpace(mappings["9080"])
	if hostPort == "" {
		return ""
	}
	return fmt.Sprintf("localhost:%s", hostPort)
}

func parseDockerPortMappings(raw string) (map[string]string, []string) {
	raw = strings.ReplaceAll(raw, "\n", ",")
	raw = strings.ReplaceAll(raw, "\r", ",")
	mappings := map[string]string{}
	order := []string{}
	for _, part := range strings.Split(raw, ",") {
		part = strings.TrimSpace(part)
		if part == "" {
			continue
		}
		segments := strings.Split(part, "->")
		if len(segments) != 2 {
			continue
		}
		hostPart := strings.TrimSpace(segments[0])
		containerPart := strings.TrimSpace(segments[1])
		containerPort := strings.SplitN(containerPart, "/", 2)[0]
		containerPort = strings.TrimSpace(containerPort)
		if containerPort == "" {
			continue
		}
		hostPort := hostPart
		if idx := strings.LastIndex(hostPart, ":"); idx >= 0 {
			hostPort = hostPart[idx+1:]
		}
		hostPort = strings.Trim(hostPort, "[]")
		if _, ok := mappings[containerPort]; ok {
			continue
		}
		if hostPort == "" {
			continue
		}
		mappings[containerPort] = hostPort
		order = append(order, containerPort)
	}
	return mappings, order
}
