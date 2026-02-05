// Package cli provides tests for MCP CLI wiring.
package cli

import (
	"bytes"
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestParseMCPArgs_Defaults verifies default MCP flag values.
func TestParseMCPArgs_Defaults(t *testing.T) {
	t.Setenv("MCP_TRANSPORT", "")
	options, err := parseMCPArgs(nil)
	if err != nil {
		t.Fatalf("parseMCPArgs: %v", err)
	}
	if options.Transport != "streamablehttp" {
		t.Fatalf("expected default streamablehttp transport, got %q", options.Transport)
	}
}

// TestParseMCPArgs_Custom verifies custom MCP flag values.
func TestParseMCPArgs_Custom(t *testing.T) {
	options, err := parseMCPArgs([]string{
		"--transport", "streamablehttp",
		"--listen", ":9090",
		"--endpoint", "/x",
		"--default-graph", "graph-a",
		"--graph", "graph-a",
		"--graph", "graph-b",
		"--dgraph-start",
		"--dgraph-name", "hylla-dgraph-a",
		"--dgraph-grpc-port", "9191",
		"--dgraph-http-port", "8191",
		"--dgraph-image", "dgraph/standalone:v25.1.0",
		"--dgraph-volume", "hylla-dgraph-data-a",
	})
	if err != nil {
		t.Fatalf("parseMCPArgs: %v", err)
	}
	if options.Transport != "streamablehttp" || options.ListenAddr != ":9090" || options.EndpointPath != "/x" {
		t.Fatalf("unexpected options: %#v", options)
	}
	if options.DefaultGraph != "graph-a" {
		t.Fatalf("default graph = %q", options.DefaultGraph)
	}
	if len(options.GraphRefs) != 2 {
		t.Fatalf("expected 2 graph refs, got %d", len(options.GraphRefs))
	}
	if !options.DgraphStart.Enabled || options.DgraphStart.GRPCPort != 9191 || options.DgraphStart.HTTPPort != 8191 {
		t.Fatalf("unexpected dgraph start options: %#v", options.DgraphStart)
	}
}

// TestMCPServer_ServeUnknownTransport verifies unknown transports error.
func TestMCPServer_ServeUnknownTransport(t *testing.T) {
	server := newTestMCPServer(&stubStorage{})
	if err := server.serve(context.Background(), mcpOptions{Transport: "bad"}); err == nil {
		t.Fatalf("expected unknown transport error")
	}
}

// TestMCPServer_ServeStdioRejected verifies stdio transport is rejected.
func TestMCPServer_ServeStdioRejected(t *testing.T) {
	server := newTestMCPServer(&stubStorage{})
	if err := server.serve(context.Background(), mcpOptions{Transport: "stdio"}); err == nil {
		t.Fatalf("expected stdio transport to be rejected")
	}
}

// TestRunner_RunMCPInvalidTransport verifies runMCP returns errors for bad transport.
func TestRunner_RunMCPInvalidTransport(t *testing.T) {
	prev := dgraphReachabilityCheck
	dgraphReachabilityCheck = func(_ context.Context, _ string) error { return nil }
	t.Cleanup(func() { dgraphReachabilityCheck = prev })
	config := defaultTestConfig()
	disable := false
	config.MCP.DiscoverRepoGraph = &disable
	config.MCP.DiscoverLocalGraphs = &disable
	runner := NewRunner(&stubLogger{}, &stubStorage{}, config, "schema", GlobalOptions{})
	if err := runner.runMCP(context.Background(), []string{"--transport", "invalid"}); err == nil {
		t.Fatalf("expected invalid transport error")
	}
}

// TestMCPServer_OAuthDiscoveryPaths verifies OAuth discovery responses for well-known endpoints.
func TestMCPServer_OAuthDiscoveryPaths(t *testing.T) {
	server := &mcpServer{
		logger: &stubLogger{},
		config: core.Config{MCP: core.MCPConfig{AuthMode: "oauth"}},
	}
	handler := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusTeapot)
	})
	mux := server.mcpHTTPMux("/mcp", handler)

	paths := []string{
		"http://example.com/.well-known/oauth-authorization-server",
		"http://example.com/.well-known/oauth-authorization-server/mcp",
		"http://example.com/mcp/.well-known/oauth-authorization-server",
		"http://example.com/mcp/.well-known/oauth-authorization-server/extra",
	}

	for _, path := range paths {
		req := httptest.NewRequest(http.MethodGet, path, nil)
		rec := httptest.NewRecorder()
		mux.ServeHTTP(rec, req)

		if rec.Code != http.StatusOK {
			t.Fatalf("expected 200 for %s, got %d", path, rec.Code)
		}

		var payload map[string]any
		if err := json.NewDecoder(rec.Body).Decode(&payload); err != nil {
			t.Fatalf("decode oauth discovery: %v", err)
		}

		if payload["issuer"] != "http://example.com" {
			t.Fatalf("unexpected issuer for %s: %v", path, payload["issuer"])
		}
		if payload["token_endpoint"] == "" || payload["authorization_endpoint"] == "" {
			t.Fatalf("missing endpoints for %s", path)
		}
	}
}

// TestMCPServer_OAuthDiscoveryDisabled verifies well-known paths are not served when OAuth is disabled.
func TestMCPServer_OAuthDiscoveryDisabled(t *testing.T) {
	server := &mcpServer{
		logger: &stubLogger{},
		config: core.Config{MCP: core.MCPConfig{AuthMode: "none"}},
	}
	handler := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusTeapot)
	})
	mux := server.mcpHTTPMux("/mcp", handler)

	req := httptest.NewRequest(http.MethodGet, "http://example.com/.well-known/oauth-authorization-server", nil)
	rec := httptest.NewRecorder()
	mux.ServeHTTP(rec, req)

	if rec.Code != http.StatusNotFound {
		t.Fatalf("expected 404 when oauth disabled, got %d", rec.Code)
	}
}

// TestMCPRPCInfo_Single verifies JSON-RPC method extraction for a single request.
func TestMCPRPCInfo_Single(t *testing.T) {
	server := &mcpServer{}
	payload := []byte(`{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}`)
	req := httptest.NewRequest(http.MethodPost, "http://example.com/mcp", bytes.NewReader(payload))
	req.Header.Set("Content-Type", "application/json")

	method, _, body := server.mcpRPCInfo(req)
	if method != "tools/list" {
		t.Fatalf("expected method tools/list, got %q", method)
	}
	if !bytes.Equal(body, payload) {
		t.Fatalf("expected body to be preserved")
	}
}

// TestMCPRPCInfo_Batch verifies JSON-RPC method extraction for batch requests.
func TestMCPRPCInfo_Batch(t *testing.T) {
	server := &mcpServer{}
	payload := []byte(`[
		{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}},
		{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}
	]`)
	req := httptest.NewRequest(http.MethodPost, "http://example.com/mcp", bytes.NewReader(payload))
	req.Header.Set("Content-Type", "application/json")

	method, _, body := server.mcpRPCInfo(req)
	if method != "initialize(+1)" {
		t.Fatalf("expected batch method initialize(+1), got %q", method)
	}
	if !bytes.Equal(body, payload) {
		t.Fatalf("expected body to be preserved")
	}
}

// TestMCPRPCInfo_NonJSON verifies non-JSON requests return empty metadata.
func TestMCPRPCInfo_NonJSON(t *testing.T) {
	server := &mcpServer{}
	req := httptest.NewRequest(http.MethodPost, "http://example.com/mcp", bytes.NewBufferString("plain"))
	req.Header.Set("Content-Type", "text/plain")

	method, _, body := server.mcpRPCInfo(req)
	if method != "" {
		t.Fatalf("expected empty method, got %q", method)
	}
	if body != nil {
		t.Fatalf("expected nil body for non-json request")
	}
}

// TestMCPOAuthIssuer_Default verifies the default issuer when request is nil.
func TestMCPOAuthIssuer_Default(t *testing.T) {
	server := &mcpServer{}
	if issuer := server.mcpOAuthIssuer(nil); issuer != "http://localhost:8090" {
		t.Fatalf("expected default issuer, got %q", issuer)
	}
}

// TestMCPOAuthIssuer_FromRequest verifies issuer derivation from request host.
func TestMCPOAuthIssuer_FromRequest(t *testing.T) {
	server := &mcpServer{}
	req := httptest.NewRequest(http.MethodGet, "http://example.com:9999/mcp", nil)
	req.Host = "example.com:9999"
	if issuer := server.mcpOAuthIssuer(req); issuer != "http://example.com:9999" {
		t.Fatalf("expected issuer from request host, got %q", issuer)
	}
}

// TestMCPResponseRecorder_WriteHeader verifies status recording for headers.
func TestMCPResponseRecorder_WriteHeader(t *testing.T) {
	rec := &mcpResponseRecorder{ResponseWriter: httptest.NewRecorder()}
	rec.WriteHeader(http.StatusAccepted)
	if rec.status != http.StatusAccepted {
		t.Fatalf("expected status %d, got %d", http.StatusAccepted, rec.status)
	}
}

// TestMCPResponseRecorder_Write verifies status recording for body writes.
func TestMCPResponseRecorder_Write(t *testing.T) {
	rec := &mcpResponseRecorder{ResponseWriter: httptest.NewRecorder()}
	if _, err := rec.Write([]byte("ok")); err != nil {
		t.Fatalf("write failed: %v", err)
	}
	if rec.status != http.StatusOK {
		t.Fatalf("expected status %d, got %d", http.StatusOK, rec.status)
	}
}

// TestNewMCPHooks_NoLogger verifies nil logger returns nil hooks.
func TestNewMCPHooks_NoLogger(t *testing.T) {
	if hooks := newMCPHooks(nil); hooks != nil {
		t.Fatalf("expected nil hooks for nil logger")
	}
}

// TestNewMCPHooks_WithLogger verifies hooks are created when logger is present.
func TestNewMCPHooks_WithLogger(t *testing.T) {
	if hooks := newMCPHooks(&stubLogger{}); hooks == nil {
		t.Fatalf("expected hooks for logger")
	}
}
