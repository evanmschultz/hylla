// Package cli provides tests for MCP CLI wiring.
package cli

import (
	"context"
	"testing"
)

// TestParseMCPArgs_Defaults verifies default MCP flag values.
func TestParseMCPArgs_Defaults(t *testing.T) {
	t.Setenv("MCP_TRANSPORT", "")
	options, err := parseMCPArgs(nil)
	if err != nil {
		t.Fatalf("parseMCPArgs: %v", err)
	}
	if options.Transport != "stdio" {
		t.Fatalf("expected default stdio transport, got %q", options.Transport)
	}
}

// TestParseMCPArgs_Custom verifies custom MCP flag values.
func TestParseMCPArgs_Custom(t *testing.T) {
	options, err := parseMCPArgs([]string{"--transport", "streamablehttp", "--listen", ":9090", "--endpoint", "/x"})
	if err != nil {
		t.Fatalf("parseMCPArgs: %v", err)
	}
	if options.Transport != "streamablehttp" || options.ListenAddr != ":9090" || options.EndpointPath != "/x" {
		t.Fatalf("unexpected options: %#v", options)
	}
}

// TestMCPServer_ServeUnknownTransport verifies unknown transports error.
func TestMCPServer_ServeUnknownTransport(t *testing.T) {
	server := newTestMCPServer(&stubStorage{})
	if err := server.serve(context.Background(), mcpOptions{Transport: "bad"}); err == nil {
		t.Fatalf("expected unknown transport error")
	}
}

// TestRunner_RunMCPInvalidTransport verifies runMCP returns errors for bad transport.
func TestRunner_RunMCPInvalidTransport(t *testing.T) {
	config := defaultTestConfig()
	disable := false
	config.MCP.DiscoverRepoGraph = &disable
	config.MCP.DiscoverLocalGraphs = &disable
	runner := NewRunner(&stubLogger{}, &stubStorage{}, config, "schema", GlobalOptions{})
	if err := runner.runMCP(context.Background(), []string{"--transport", "invalid"}); err == nil {
		t.Fatalf("expected invalid transport error")
	}
}
