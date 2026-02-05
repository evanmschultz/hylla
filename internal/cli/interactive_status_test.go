// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"strings"
	"testing"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/huh"
)

// TestRenderDgraphStatus_Error verifies error rendering.
func TestRenderDgraphStatus_Error(t *testing.T) {
	original := listDgraphContainersFn
	listDgraphContainersFn = func(_ context.Context) ([]dgraphContainerStatus, error) {
		return nil, fmt.Errorf("docker down")
	}
	t.Cleanup(func() { listDgraphContainersFn = original })

	lines := renderDgraphStatus(context.Background())
	if len(lines) != 1 || !strings.Contains(lines[0], "docker down") {
		t.Fatalf("unexpected lines: %#v", lines)
	}
}

// TestRenderDgraphStatus_OK verifies status formatting.
func TestRenderDgraphStatus_OK(t *testing.T) {
	original := listDgraphContainersFn
	listDgraphContainersFn = func(_ context.Context) ([]dgraphContainerStatus, error) {
		return []dgraphContainerStatus{{Name: "hylla-dgraph", Status: "Up", Ports: "9080/tcp"}}, nil
	}
	t.Cleanup(func() { listDgraphContainersFn = original })

	lines := renderDgraphStatus(context.Background())
	if len(lines) != 1 || !strings.Contains(lines[0], "hylla-dgraph") {
		t.Fatalf("unexpected lines: %#v", lines)
	}
}

// TestRenderMCPStatus verifies MCP status formatting.
func TestRenderMCPStatus(t *testing.T) {
	session := &interactiveSession{
		mcpServers: []*mcpInstance{
			{ID: "mcp-02", ListenAddr: ":8091", Endpoint: "/mcp", errCh: make(chan error, 1)},
			{ID: "mcp-01", ListenAddr: ":8090", Endpoint: "/mcp", errCh: make(chan error, 1)},
		},
	}
	lines, options := session.renderMCPStatus()
	if len(lines) != 2 {
		t.Fatalf("expected 2 lines, got %d", len(lines))
	}
	if len(options) != 2 {
		t.Fatalf("expected 2 options, got %d", len(options))
	}
	if options[0].Value != "mcp-01" {
		t.Fatalf("expected sorted options, got %q", options[0].Value)
	}
}

// TestStatusActionOptions verifies status action options.
func TestStatusActionOptions(t *testing.T) {
	options := statusActionOptions()
	if len(options) != 3 {
		t.Fatalf("expected 3 options, got %d", len(options))
	}
}

// TestFindMCPInstance verifies lookup behavior.
func TestFindMCPInstance(t *testing.T) {
	instance := &mcpInstance{ID: "mcp-01"}
	session := &interactiveSession{mcpServers: []*mcpInstance{instance}}
	if got := session.findMCPInstance("mcp-01"); got == nil {
		t.Fatalf("expected to find instance")
	}
	if got := session.findMCPInstance("missing"); got != nil {
		t.Fatalf("expected missing instance")
	}
}

// TestShowStatus_Back verifies the status view returns on back.
func TestShowStatus_Back(t *testing.T) {
	originalRun := runMenuProgram
	runMenuProgram = func(model tea.Model) (tea.Model, error) {
		if menu, ok := model.(*menuModel); ok && menu.form != nil {
			menu.form.State = huh.StateCompleted
		}
		return model, nil
	}
	t.Cleanup(func() { runMenuProgram = originalRun })

	originalList := listDgraphContainersFn
	listDgraphContainersFn = func(_ context.Context) ([]dgraphContainerStatus, error) {
		return nil, nil
	}
	t.Cleanup(func() { listDgraphContainersFn = originalList })

	session := &interactiveSession{}
	if err := session.showStatus(context.Background()); err != nil {
		t.Fatalf("showStatus: %v", err)
	}
}
