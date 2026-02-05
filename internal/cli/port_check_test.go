// Package cli wires CLI commands to application services.
package cli

import (
	"net"
	"testing"
)

// TestEnsurePortAvailable verifies port availability checks.
func TestEnsurePortAvailable(t *testing.T) {
	if err := ensurePortAvailable(0); err != nil {
		t.Fatalf("expected no error for port 0: %v", err)
	}
	listener, err := net.Listen("tcp", ":0")
	if err != nil {
		t.Fatalf("listen: %v", err)
	}
	defer func() { _ = listener.Close() }()
	_, portStr, err := net.SplitHostPort(listener.Addr().String())
	if err != nil {
		t.Fatalf("split host port: %v", err)
	}
	port, err := parseOptionalPort(portStr)
	if err != nil {
		t.Fatalf("parse port: %v", err)
	}
	if err := ensurePortAvailable(port); err == nil {
		t.Fatalf("expected port in use error")
	}
}

// TestEnsureTCPAddrAvailable verifies address availability checks.
func TestEnsureTCPAddrAvailable(t *testing.T) {
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatalf("listen: %v", err)
	}
	addr := listener.Addr().String()
	if err := ensureTCPAddrAvailable(addr); err == nil {
		t.Fatalf("expected error for occupied addr")
	}
	_ = listener.Close()
	if err := ensureTCPAddrAvailable(addr); err != nil {
		t.Fatalf("expected addr to be available: %v", err)
	}
}

// TestIsPortInUseError verifies port conflict detection.
func TestIsPortInUseError(t *testing.T) {
	portErr := &portInUseError{addr: ":1"}
	if portErr.Error() == "" {
		t.Fatalf("expected error string")
	}
	if !isPortInUseError(portErr) {
		t.Fatalf("expected portInUseError to match")
	}
}
