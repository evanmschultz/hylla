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
	want := "http 8080, grpc 9080"
	if got != want {
		t.Fatalf("expected %q, got %q", want, got)
	}
}

// TestListDgraphContainers_NoDocker verifies docker missing errors.
func TestListDgraphContainers_NoDocker(t *testing.T) {
	t.Setenv("PATH", "")
	if _, err := listDgraphContainers(context.Background()); err == nil {
		t.Fatalf("expected error when docker is missing")
	}
}
