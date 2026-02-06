// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"testing"
)

// TestParseDgraphContainerOutput verifies docker ps parsing.
func TestParseDgraphContainerOutput(t *testing.T) {
	output := "hylla-dgraph\tUp 2 minutes\t0.0.0.0:9080->9080/tcp\n"
	entries := parseDgraphContainerOutput(output)
	if len(entries) != 1 {
		t.Fatalf("expected 1 entry, got %d", len(entries))
	}
	if entries[0].Name != "hylla-dgraph" {
		t.Fatalf("name = %q", entries[0].Name)
	}
	if entries[0].Status == "" {
		t.Fatalf("expected status")
	}
}

// TestFormatDgraphPorts verifies port formatting is human readable.
func TestFormatDgraphPorts(t *testing.T) {
	raw := "0.0.0.0:8080->8080/tcp, [::]:8080->8080/tcp, 0.0.0.0:9080->9080/tcp, [::]:9080->9080/tcp"
	got := formatDgraphPorts(raw)
	want := "http :8080, grpc :9080"
	if got != want {
		t.Fatalf("expected %q, got %q", want, got)
	}
}

// TestDgraphAddrFromPorts verifies gRPC address extraction from docker ports output.
func TestDgraphAddrFromPorts(t *testing.T) {
	raw := "0.0.0.0:8080->8080/tcp, [::]:8080->8080/tcp, 0.0.0.0:9080->9080/tcp, [::]:9080->9080/tcp"
	got := dgraphAddrFromPorts(raw)
	if got != "localhost:9080" {
		t.Fatalf("expected localhost:9080, got %q", got)
	}
}

// TestParseDockerPortMappings_Newlines verifies newline separators are handled.
func TestParseDockerPortMappings_Newlines(t *testing.T) {
	raw := "0.0.0.0:8080->8080/tcp\n0.0.0.0:9080->9080/tcp"
	mappings, order := parseDockerPortMappings(raw)
	if mappings["8080"] != "8080" {
		t.Fatalf("expected mapping for 8080, got %q", mappings["8080"])
	}
	if mappings["9080"] != "9080" {
		t.Fatalf("expected mapping for 9080, got %q", mappings["9080"])
	}
	if len(order) != 2 {
		t.Fatalf("expected 2 ports, got %d", len(order))
	}
}

// TestListDgraphContainers_NoDocker verifies docker missing errors.
func TestListDgraphContainers_NoDocker(t *testing.T) {
	t.Setenv("PATH", "")
	if _, err := listDgraphContainers(context.Background()); err == nil {
		t.Fatalf("expected error when docker is missing")
	}
}
