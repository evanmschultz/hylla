// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import "fmt"

// DgraphUnavailableError reports missing Dgraph connectivity for the TUI.
type DgraphUnavailableError struct {
	Addr string
}

// Error formats the DgraphUnavailableError message.
func (e *DgraphUnavailableError) Error() string {
	addr := e.Addr
	if addr == "" {
		addr = "unknown"
	}
	return fmt.Sprintf("Dgraph is not reachable at %s. Start Dgraph (Docker) from the main menu and try again.", addr)
}

// NewDgraphUnavailableError constructs a DgraphUnavailableError for an address.
func NewDgraphUnavailableError(addr string) *DgraphUnavailableError {
	return &DgraphUnavailableError{Addr: addr}
}
