// Package cli wires CLI commands to application services.
package cli

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestListDgraphGraphTargets_Refs verifies graph ref resolution.
func TestListDgraphGraphTargets_Refs(t *testing.T) {
	config := core.DefaultConfig()
	config.Graphs = core.GraphRegistry{
		"graph-a": {Backend: "dgraph", Addr: "localhost:9191"},
		"graph-b": {Backend: "hylla", BaseURL: "https://api.example.com"},
	}
	targets, err := listDgraphGraphTargets(config, []string{"graph-a"})
	if err != nil {
		t.Fatalf("listDgraphGraphTargets: %v", err)
	}
	if len(targets) != 1 || targets[0].Name != "graph-a" {
		t.Fatalf("unexpected targets: %#v", targets)
	}
}

// TestListDgraphGraphTargets_Dedupe verifies duplicate refs are ignored.
func TestListDgraphGraphTargets_Dedupe(t *testing.T) {
	config := core.DefaultConfig()
	config.Graphs = core.GraphRegistry{
		"graph-a": {Backend: "dgraph", Addr: "localhost:9191"},
	}
	targets, err := listDgraphGraphTargets(config, []string{"graph-a", "graph-a", ""})
	if err != nil {
		t.Fatalf("listDgraphGraphTargets: %v", err)
	}
	if len(targets) != 1 {
		t.Fatalf("expected 1 target, got %d", len(targets))
	}
}

// TestAllDgraphGraphTargets_Default verifies fallback to the default address.
func TestAllDgraphGraphTargets_Default(t *testing.T) {
	config := core.DefaultConfig()
	config.Graphs = nil
	targets, err := allDgraphGraphTargets(config)
	if err != nil {
		t.Fatalf("allDgraphGraphTargets: %v", err)
	}
	if len(targets) != 1 || targets[0].Addr != config.Dgraph.Addr {
		t.Fatalf("unexpected targets: %#v", targets)
	}
}

// TestAllDgraphGraphTargets_HyllaFallback verifies non-dgraph graphs fall back to local.
func TestAllDgraphGraphTargets_HyllaFallback(t *testing.T) {
	config := core.DefaultConfig()
	config.Graphs = core.GraphRegistry{
		"remote": {Backend: "hylla", BaseURL: "https://api.example.com"},
	}
	targets, err := allDgraphGraphTargets(config)
	if err != nil {
		t.Fatalf("allDgraphGraphTargets: %v", err)
	}
	if len(targets) != 1 || targets[0].Name != "local" {
		t.Fatalf("unexpected targets: %#v", targets)
	}
}

// TestAllDgraphGraphTargets_MissingAddr verifies missing address errors.
func TestAllDgraphGraphTargets_MissingAddr(t *testing.T) {
	config := core.DefaultConfig()
	config.Dgraph.Addr = ""
	config.Graphs = core.GraphRegistry{
		"graph-a": {Backend: "dgraph"},
	}
	if _, err := allDgraphGraphTargets(config); err == nil {
		t.Fatalf("expected error for missing dgraph addr")
	}
}

// TestGraphBackend verifies backend inference.
func TestGraphBackend(t *testing.T) {
	if got := graphBackend(core.GraphConfig{}); got != "dgraph" {
		t.Fatalf("backend = %q, want dgraph", got)
	}
	if got := graphBackend(core.GraphConfig{BaseURL: "https://api"}); got != "hylla" {
		t.Fatalf("backend = %q, want hylla", got)
	}
	if got := graphBackend(core.GraphConfig{Backend: "dgraph"}); got != "dgraph" {
		t.Fatalf("backend = %q, want dgraph", got)
	}
}
