// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"testing"
)

// TestInteractiveSession_NewAndStopAll verifies session creation and shutdown path.
func TestInteractiveSession_NewAndStopAll(t *testing.T) {
	session := newInteractiveSession(&Runner{})
	if session.runner == nil {
		t.Fatalf("expected runner to be set")
	}
	instance := &mcpInstance{}
	session.mcpServers = []*mcpInstance{instance}
	session.stopAllMCP(context.Background())
	if !instance.stopOnce {
		t.Fatalf("expected MCP instance to be stopped")
	}
}

// TestMCPInstanceStatus_Error verifies status reflects stop errors.
func TestMCPInstanceStatus_Error(t *testing.T) {
	errCh := make(chan error, 1)
	errCh <- fmt.Errorf("boom")
	instance := &mcpInstance{errCh: errCh}
	if got := instance.status(); got != "error" {
		t.Fatalf("status = %q, want %q", got, "error")
	}
}

// TestMCPInstanceStatus_Stopped verifies status for stopped instances.
func TestMCPInstanceStatus_Stopped(t *testing.T) {
	instance := &mcpInstance{stopOnce: true}
	if got := instance.status(); got != "stopped" {
		t.Fatalf("status = %q, want %q", got, "stopped")
	}
}
