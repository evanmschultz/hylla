// Package cli wires CLI commands to application services.
package cli

import (
	"errors"
	"fmt"
	"net"
	"strings"
	"syscall"
)

// portInUseError reports a port conflict for user-facing messaging.
type portInUseError struct {
	addr string // addr is the TCP address that is already in use.
}

// Error formats the port-in-use message.
func (e *portInUseError) Error() string {
	return fmt.Sprintf("port %s is already in use", e.addr)
}

// isPortInUseError reports whether the error indicates a port conflict.
func isPortInUseError(err error) bool {
	if err == nil {
		return false
	}
	var portErr *portInUseError
	if errors.As(err, &portErr) {
		return true
	}
	var opErr *net.OpError
	if errors.As(err, &opErr) && errors.Is(opErr.Err, syscall.EADDRINUSE) {
		return true
	}
	return strings.Contains(strings.ToLower(err.Error()), "address already in use")
}

// ensurePortAvailable verifies the host port is not already bound.
func ensurePortAvailable(port int) error {
	if port <= 0 {
		return nil
	}
	return ensureTCPAddrAvailable(fmt.Sprintf(":%d", port))
}

// ensureTCPAddrAvailable verifies the TCP address is available to bind.
func ensureTCPAddrAvailable(addr string) error {
	addr = strings.TrimSpace(addr)
	if addr == "" {
		return nil
	}
	listener, err := net.Listen("tcp", addr)
	if err != nil {
		if isPortInUseError(err) {
			return &portInUseError{addr: addr}
		}
		return fmt.Errorf("check port availability: %w", err)
	}
	_ = listener.Close()
	return nil
}
