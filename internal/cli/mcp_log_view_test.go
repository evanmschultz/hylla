// Package cli wires CLI commands to application services.
package cli

import (
	"strings"
	"testing"
	"time"

	tea "github.com/charmbracelet/bubbletea"
)

// TestMCPLogViewLifecycle verifies log view behavior.
func TestMCPLogViewLifecycle(t *testing.T) {
	buffer := newLogBuffer(10)
	_, _ = buffer.Write([]byte("line1\nline2\n"))
	instance := &mcpInstance{ID: "mcp-01", ListenAddr: ":8090", Endpoint: "/mcp", Logs: buffer}
	view := newMCPLogView(instance)
	if view == nil {
		t.Fatalf("expected log view")
	}
	if view.Init() == nil {
		t.Fatalf("expected init cmd")
	}
	updated, _ := view.Update(tea.WindowSizeMsg{Width: 80, Height: 20})
	model, ok := updated.(*mcpLogView)
	if !ok {
		t.Fatalf("expected mcpLogView model")
	}
	output := model.View()
	if !strings.Contains(output, "mcp-01") {
		t.Fatalf("expected header to include instance ID")
	}
	updated, _ = model.Update(tea.KeyMsg{Type: tea.KeyRunes, Runes: []rune{'b'}})
	model = updated.(*mcpLogView)
	if model.result != logViewBack {
		t.Fatalf("expected back result")
	}
	model.Update(logViewTickMsg(time.Time{}))
}

// TestLogViewKeyMap verifies key bindings.
func TestLogViewKeyMap(t *testing.T) {
	keys := newLogViewKeyMap()
	if keys.Back.Help().Key == "" {
		t.Fatalf("expected back help key")
	}
	if keys.Stop.Help().Key == "" {
		t.Fatalf("expected stop help key")
	}
	if len(keys.ShortHelp()) == 0 {
		t.Fatalf("expected short help bindings")
	}
	if len(keys.FullHelp()) == 0 {
		t.Fatalf("expected full help bindings")
	}
}

// TestLogViewTickCmd verifies tick commands emit refresh messages.
func TestLogViewTickCmd(t *testing.T) {
	cmd := logViewTick()
	msg := cmd()
	if _, ok := msg.(logViewTickMsg); !ok {
		t.Fatalf("expected logViewTickMsg, got %T", msg)
	}
}
