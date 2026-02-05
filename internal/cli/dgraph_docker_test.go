// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strconv"
	"testing"
	"time"
)

// TestNormalizeDgraphDockerOptions_Defaults verifies default Docker option values.
func TestNormalizeDgraphDockerOptions_Defaults(t *testing.T) {
	options, err := normalizeDgraphDockerOptions(dgraphDockerOptions{})
	if err != nil {
		t.Fatalf("normalizeDgraphDockerOptions: %v", err)
	}
	if options.Name != defaultDgraphName {
		t.Fatalf("name = %q, want %q", options.Name, defaultDgraphName)
	}
	if options.Image != defaultDgraphImage {
		t.Fatalf("image = %q, want %q", options.Image, defaultDgraphImage)
	}
	if options.GRPCPort != defaultDgraphGRPCPort {
		t.Fatalf("grpc port = %d, want %d", options.GRPCPort, defaultDgraphGRPCPort)
	}
	if options.HTTPPort != defaultDgraphHTTPPort {
		t.Fatalf("http port = %d, want %d", options.HTTPPort, defaultDgraphHTTPPort)
	}
	if options.Volume == "" {
		t.Fatalf("expected volume default, got empty")
	}
}

// TestNormalizeDgraphDockerOptions_CustomPorts verifies custom port defaults.
func TestNormalizeDgraphDockerOptions_CustomPorts(t *testing.T) {
	options, err := normalizeDgraphDockerOptions(dgraphDockerOptions{
		Name:     "custom",
		GRPCPort: 9191,
	})
	if err != nil {
		t.Fatalf("normalizeDgraphDockerOptions: %v", err)
	}
	if options.HTTPPort != 8191 {
		t.Fatalf("http port = %d, want %d", options.HTTPPort, 8191)
	}
	if options.Volume != "hylla-dgraph-data-custom" {
		t.Fatalf("volume = %q, want %q", options.Volume, "hylla-dgraph-data-custom")
	}
}

// TestNormalizeDgraphDockerOptions_InvalidPort verifies invalid port errors.
func TestNormalizeDgraphDockerOptions_InvalidPort(t *testing.T) {
	_, err := normalizeDgraphDockerOptions(dgraphDockerOptions{
		GRPCPort: 900,
	})
	if err == nil {
		t.Fatalf("expected error for invalid ports")
	}
}

// TestDefaultDgraphVolume verifies volume naming behavior.
func TestDefaultDgraphVolume(t *testing.T) {
	if got := defaultDgraphVolume(""); got != "hylla-dgraph-data" {
		t.Fatalf("volume = %q, want %q", got, "hylla-dgraph-data")
	}
	if got := defaultDgraphVolume(defaultDgraphName); got != "hylla-dgraph-data" {
		t.Fatalf("volume = %q, want %q", got, "hylla-dgraph-data")
	}
	if got := defaultDgraphVolume("graph-a"); got != "hylla-dgraph-data-graph-a" {
		t.Fatalf("volume = %q, want %q", got, "hylla-dgraph-data-graph-a")
	}
}

// TestSliceContains verifies slice membership checks.
func TestSliceContains(t *testing.T) {
	values := []string{"a", "b"}
	if !sliceContains(values, "a") {
		t.Fatalf("expected slice to contain a")
	}
	if sliceContains(values, "c") {
		t.Fatalf("expected slice not to contain c")
	}
}

// TestDgraphDockerOptionsForTarget verifies option derivation from graph targets.
func TestDgraphDockerOptionsForTarget(t *testing.T) {
	target := dgraphGraphTarget{Name: "graph-a", Addr: "localhost:9191"}
	options, err := dgraphDockerOptionsForTarget(target, dgraphStartOptions{})
	if err != nil {
		t.Fatalf("dgraphDockerOptionsForTarget: %v", err)
	}
	if options.GRPCPort != 9191 {
		t.Fatalf("grpc port = %d, want %d", options.GRPCPort, 9191)
	}
	if options.Name != "hylla-dgraph-graph-a" {
		t.Fatalf("name = %q", options.Name)
	}
}

// TestWaitForDgraphHTTP verifies the Dgraph health check wait loop.
func TestWaitForDgraphHTTP(t *testing.T) {
	handler := http.NewServeMux()
	handler.HandleFunc("/health", func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusOK)
	})
	server := httptest.NewServer(handler)
	t.Cleanup(server.Close)

	parsed, err := url.Parse(server.URL)
	if err != nil {
		t.Fatalf("parse test server url: %v", err)
	}
	_, portStr, err := net.SplitHostPort(parsed.Host)
	if err != nil {
		t.Fatalf("split host port: %v", err)
	}
	port, err := strconv.Atoi(portStr)
	if err != nil {
		t.Fatalf("parse port: %v", err)
	}

	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	t.Cleanup(cancel)
	if err := waitForDgraphHTTP(ctx, port); err != nil {
		t.Fatalf("waitForDgraphHTTP: %v", err)
	}
}
