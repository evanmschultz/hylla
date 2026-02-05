// Package cli wires CLI commands to application services.
package cli

import (
	"fmt"
	"net"
	"net/url"
	"strconv"
	"strings"
)

// dgraphHostPort parses a Dgraph address into host and port components.
func dgraphHostPort(addr string) (string, int, error) {
	addr = strings.TrimSpace(addr)
	if addr == "" {
		return "", 0, fmt.Errorf("dgraph addr is empty")
	}
	hostport := addr
	if strings.Contains(addr, "://") {
		parsed, err := url.Parse(addr)
		if err != nil {
			return "", 0, fmt.Errorf("parse dgraph addr: %w", err)
		}
		hostport = parsed.Host
	}
	host, portStr, err := net.SplitHostPort(hostport)
	if err != nil {
		return "", 0, fmt.Errorf("parse dgraph addr: %w", err)
	}
	port, err := strconv.Atoi(portStr)
	if err != nil {
		return "", 0, fmt.Errorf("parse dgraph port: %w", err)
	}
	if port <= 0 {
		return "", 0, fmt.Errorf("dgraph port must be positive")
	}
	return host, port, nil
}

// dgraphAddrFromPort builds a Dgraph gRPC address on localhost.
func dgraphAddrFromPort(port int) string {
	return fmt.Sprintf("localhost:%d", port)
}
