// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"context"
	"path/filepath"
	"testing"
)

// TestNewApp_FirstRun verifies the first-run modal is shown.
func TestNewApp_FirstRun(t *testing.T) {
	dir := t.TempDir()
	service := &stubService{envPath: filepath.Join(dir, ".env")}
	app, err := NewApp(context.TODO(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	if app.modal == nil || app.modal.id != "first-run" {
		t.Fatalf("expected first-run modal")
	}
}

// TestAppQuitStopsMCP verifies quit stops running MCP servers.
func TestAppQuitStopsMCP(t *testing.T) {
	calls := 0
	service := &stubService{
		envPath:      filepath.Join(t.TempDir(), ".env"),
		mcpInstances: []MCPInstance{{ID: "mcp-1"}},
		stopMCPFn: func(id string) error {
			if id == "mcp-1" {
				calls++
			}
			return nil
		},
	}
	app, err := NewApp(context.TODO(), service)
	if err != nil {
		t.Fatalf("NewApp: %v", err)
	}
	_, _ = app.handleModalResult(modalResultMsg{ID: "quit", Confirmed: true})
	if !app.quitting {
		t.Fatalf("expected quitting to be true")
	}
	if calls != 1 {
		t.Fatalf("expected stop to be called, got %d", calls)
	}
}
