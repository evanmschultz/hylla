// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"errors"
	"net/http"
	"testing"
	"time"
)

// TestInteractiveSession_ErrorPaths verifies nil session handling.
func TestInteractiveSession_ErrorPaths(t *testing.T) {
	var session *interactiveSession
	if err := session.runInspect(context.Background(), nil); err == nil {
		t.Fatalf("expected runInspect error")
	}
	if err := session.runMCP(context.Background(), nil); err == nil {
		t.Fatalf("expected runMCP error")
	}
	if err := session.runDgraphStart(context.Background(), dgraphStartOptions{}); err == nil {
		t.Fatalf("expected runDgraphStart error")
	}
	if err := session.runStatusView(context.Background()); err == nil {
		t.Fatalf("expected runStatusView error")
	}
	if err := session.runLLMConfig(context.Background()); err == nil {
		t.Fatalf("expected runLLMConfig error")
	}
	if _, err := session.startMCPServer(context.Background(), mcpOptions{}); err == nil {
		t.Fatalf("expected startMCPServer error")
	}
	if err := session.showMCPLogs(context.Background(), nil); err == nil {
		t.Fatalf("expected showMCPLogs error")
	}
}

// TestMCPInstanceStatus verifies status reporting.
func TestMCPInstanceStatus(t *testing.T) {
	running := &mcpInstance{ID: "mcp-01", errCh: make(chan error, 1)}
	if running.status() != "running" {
		t.Fatalf("expected running status")
	}

	stopped := &mcpInstance{ID: "mcp-02", errCh: make(chan error, 1)}
	stopped.errCh <- http.ErrServerClosed
	if stopped.status() != "stopped" {
		t.Fatalf("expected stopped status")
	}

	failed := &mcpInstance{ID: "mcp-03", errCh: make(chan error, 1)}
	failed.errCh <- errors.New("boom")
	if failed.status() != "error" {
		t.Fatalf("expected error status")
	}
}

// TestMCPInstanceStopNil verifies stopping without a server.
func TestMCPInstanceStopNil(t *testing.T) {
	instance := &mcpInstance{ID: "mcp-04"}
	if err := instance.stop(context.Background()); err != nil {
		t.Fatalf("unexpected stop error: %v", err)
	}
	if !instance.stopOnce {
		t.Fatalf("expected stopOnce to be set")
	}
}

// TestMCPShutdownContext_DefaultTimeout verifies bounded shutdown contexts are created.
func TestMCPShutdownContext_DefaultTimeout(t *testing.T) {
	ctx, cancel := mcpShutdownContext(context.Background())
	defer cancel()
	deadline, ok := ctx.Deadline()
	if !ok {
		t.Fatalf("expected shutdown deadline")
	}
	remaining := time.Until(deadline)
	if remaining <= 0 {
		t.Fatalf("expected positive deadline, got %s", remaining)
	}
	if remaining > mcpShutdownTimeout+time.Second {
		t.Fatalf("expected deadline near %s, got %s", mcpShutdownTimeout, remaining)
	}
}

// TestMCPShutdownContext_RespectsExistingDeadline verifies callers can provide stricter deadlines.
func TestMCPShutdownContext_RespectsExistingDeadline(t *testing.T) {
	parent, cancelParent := context.WithTimeout(context.Background(), time.Second)
	defer cancelParent()
	ctx, cancel := mcpShutdownContext(parent)
	defer cancel()
	parentDeadline, parentOK := parent.Deadline()
	deadline, ok := ctx.Deadline()
	if !parentOK || !ok {
		t.Fatalf("expected both contexts to have deadlines")
	}
	if !deadline.Equal(parentDeadline) {
		t.Fatalf("expected deadline %v, got %v", parentDeadline, deadline)
	}
}

// TestMCPShutdownContext_ReplacesDoneContext verifies expired contexts are replaced.
func TestMCPShutdownContext_ReplacesDoneContext(t *testing.T) {
	parent, cancelParent := context.WithCancel(context.Background())
	cancelParent()
	ctx, cancel := mcpShutdownContext(parent)
	defer cancel()
	if ctx.Err() != nil {
		t.Fatalf("expected fresh context, got err %v", ctx.Err())
	}
	if _, ok := ctx.Deadline(); !ok {
		t.Fatalf("expected replacement timeout deadline")
	}
}
