// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"strings"
	"sync"
	"time"

	dgraphstore "github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
)

const (
	// dgraphPingQuery is a lightweight DQL query used to verify connectivity.
	dgraphPingQuery = "query { q(func: has(dgraph.type), first: 1) { uid } }"
	// dgraphPingTimeout bounds reachability checks.
	dgraphPingTimeout = 3 * time.Second
)

var (
	// dgraphReachabilityCheckMu protects the mutable reachability hook used by tests.
	dgraphReachabilityCheckMu sync.RWMutex
	// dgraphReachabilityCheck allows tests to stub Dgraph reachability.
	dgraphReachabilityCheck = ensureDgraphReachable
)

// dgraphUnavailableError reports missing Dgraph connectivity.
type dgraphUnavailableError struct {
	addr string // addr is the Dgraph gRPC address.
}

// Error formats the dgraphUnavailableError for users.
func (e *dgraphUnavailableError) Error() string {
	return fmt.Sprintf(
		"dgraph is not reachable at %s. Start one in the interactive menu (hylla → Start Dgraph), with `hylla inspect --dgraph-start`, `hylla mcp --dgraph-start`, or by running `mage run`/`mage dev` from the tracked checkout",
		e.addr,
	)
}

// ensureDgraphReachable validates that Dgraph responds to a simple query.
func ensureDgraphReachable(ctx context.Context, addr string) error {
	addr = strings.TrimSpace(addr)
	if addr == "" {
		return fmt.Errorf("dgraph address is empty")
	}
	if ctx == nil {
		ctx = context.Background()
	}
	client, err := dgraphstore.Open(addr)
	if err != nil {
		return dgraphReachabilityError(addr)
	}
	defer func() {
		_ = client.Close()
	}()
	checkCtx, cancel := context.WithTimeout(ctx, dgraphPingTimeout)
	defer cancel()
	if _, err := client.Query(checkCtx, dgraphPingQuery); err != nil {
		return dgraphReachabilityError(addr)
	}
	return nil
}

// runDgraphReachabilityCheck invokes the current reachability hook safely.
func runDgraphReachabilityCheck(ctx context.Context, addr string) error {
	dgraphReachabilityCheckMu.RLock()
	check := dgraphReachabilityCheck
	dgraphReachabilityCheckMu.RUnlock()
	return check(ctx, addr)
}

// swapDgraphReachabilityCheckForTest installs a test hook and returns a restore function.
func swapDgraphReachabilityCheckForTest(check func(context.Context, string) error) func() {
	if check == nil {
		check = ensureDgraphReachable
	}
	dgraphReachabilityCheckMu.Lock()
	prev := dgraphReachabilityCheck
	dgraphReachabilityCheck = check
	dgraphReachabilityCheckMu.Unlock()
	return func() {
		dgraphReachabilityCheckMu.Lock()
		dgraphReachabilityCheck = prev
		dgraphReachabilityCheckMu.Unlock()
	}
}

// dgraphReachabilityError returns a user-facing error for missing Dgraph connectivity.
func dgraphReachabilityError(addr string) error {
	return &dgraphUnavailableError{addr: addr}
}
