// Package cli wires CLI commands to application services.
package cli

import "testing"

// TestDgraphHostPort verifies parsing of Dgraph addresses.
func TestDgraphHostPort(t *testing.T) {
	host, port, err := dgraphHostPort("localhost:9080")
	if err != nil {
		t.Fatalf("dgraphHostPort: %v", err)
	}
	if host != "localhost" || port != 9080 {
		t.Fatalf("host=%q port=%d, want localhost:9080", host, port)
	}
	host, port, err = dgraphHostPort("dgraph://127.0.0.1:9081")
	if err != nil {
		t.Fatalf("dgraphHostPort with scheme: %v", err)
	}
	if host != "127.0.0.1" || port != 9081 {
		t.Fatalf("host=%q port=%d, want 127.0.0.1:9081", host, port)
	}
	if _, _, err := dgraphHostPort("invalid"); err == nil {
		t.Fatalf("expected error for invalid addr")
	}
	if _, _, err := dgraphHostPort(""); err == nil {
		t.Fatalf("expected error for empty addr")
	}
	if _, _, err := dgraphHostPort("localhost:abc"); err == nil {
		t.Fatalf("expected error for non-numeric port")
	}
	if _, _, err := dgraphHostPort("localhost:0"); err == nil {
		t.Fatalf("expected error for zero port")
	}
}

// TestDgraphAddrFromPort verifies localhost address formatting.
func TestDgraphAddrFromPort(t *testing.T) {
	if got := dgraphAddrFromPort(9090); got != "localhost:9090" {
		t.Fatalf("addr = %q, want %q", got, "localhost:9090")
	}
}
