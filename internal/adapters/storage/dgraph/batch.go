// Package dgraph — see client.go for the package doc. This file declares the
// batch-write surface of the StoragePort interface:
//
//   - WriteNodes: batch node write with all-or-nothing validation and bounded
//     concurrent fan-out via a.WriteNode.
//   - WriteEdges: batch edge write with all-or-nothing validation and bounded
//     concurrent fan-out via a.WriteEdge.
//
// Per root CE-5 + δ+ amendment, partial-failure returns *batch.Result[T]
// carried as error so callers use errors.As(err, &target) to recover the
// structured payload.
//
// Concurrency (droplet_11_4 A4): bounded fan-out is implemented with stdlib
// sync.WaitGroup + a buffered semaphore channel sized to cfg.PoolSize.
// errgroup is intentionally NOT used — its cancel-on-first-error semantics
// contradict the partial-failure batch.Result[T] contract (each goroutine
// must continue independently and record its own outcome), and
// golang.org/x/sync/errgroup is not in go.mod. The stdlib equivalent honors
// the same contract: post-validation fan-out, per-goroutine context
// cancellation, an upper bound of PoolSize concurrent in-flight per-item
// writes, and no cancel-on-error cascade.
package dgraph

import (
	"context"
	"fmt"
	"sync"

	"github.com/evanmschultz/hylla/internal/batch"
	"github.com/evanmschultz/hylla/internal/ports"
)

// WriteNodes writes a batch of nodes to DGraph with all-or-nothing validation
// followed by bounded concurrent fan-out per SPEC §2.10 StoragePort.WriteNodes
// + §1.1.17 concurrent-by-construction. Order of operations (droplet_11_4
// A2–A5):
//
//  1. a.checkOpen() — FIRST executable line per droplet root CE-3, BEFORE any
//     empty-slice short-circuit and BEFORE validation.
//  2. Empty-slice short-circuit — len(nodes) == 0 returns nil after the open
//     guard fired, never panics, never silently coerces.
//  3. All-or-nothing validation — NodeCore.Validate is invoked on EVERY
//     element before any write is attempted. The FIRST validation failure
//     returns immediately with zero writes, wrapped as
//     `dgraph: WriteNodes: validate item N: <inner>` so callers can identify
//     the offending index. This honors the SPEC §2.10 atomic-validation
//     invariant.
//  4. Bounded fan-out — after validation passes, each node is written via
//     a.WriteNode in its own goroutine, gated by a buffered semaphore channel
//     sized to cfg.PoolSize. Each goroutine respects ctx.Done() before
//     acquiring the semaphore; goroutines that observe ctx.Done() first are
//     recorded as failures with ctx.Err() rather than blocking.
//  5. Partial-failure accumulation — successes and per-item failures are
//     gathered under a single mu lock. On len(Failed) > 0, a
//     *batch.Result[ports.Node] is constructed and returned as error so
//     callers use `errors.As(err, &target *batch.Result[ports.Node])` to
//     recover the structured payload. On len(Failed) == 0, nil is returned
//     per the batch package's fail-loud rule that an empty Failed slice MUST
//     NOT be wrapped in a *Result.
//
// Authoritative source: SPEC §2.10 StoragePort.WriteNodes; SPEC §1.1.17
// concurrent-by-construction; root CE-5 (δ+ shared batch.Result[T] adoption);
// droplet_11_4 AC A1–A5 + A8 + A10.
func (a *Adapter) WriteNodes(ctx context.Context, nodes []ports.Node) error {
	if err := a.checkOpen(); err != nil {
		return err
	}
	if len(nodes) == 0 {
		return nil
	}

	// Step 3: atomic validation — fail at the first invalid item, zero writes.
	for i := range nodes {
		if err := nodes[i].Core.Validate(&nodes[i]); err != nil {
			return fmt.Errorf("dgraph: WriteNodes: validate item %d: %w", i, err)
		}
	}

	// Step 4 + 5: bounded fan-out with per-item partial-failure accumulation.
	succeeded, failed := a.fanOutNodes(ctx, nodes)

	if len(failed) == 0 {
		return nil
	}
	return &batch.Result[ports.Node]{Succeeded: succeeded, Failed: failed}
}

// WriteEdges writes a batch of edges to DGraph with all-or-nothing validation
// followed by bounded concurrent fan-out per SPEC §2.10 StoragePort.WriteEdges
// + §1.1.17 concurrent-by-construction. Order of operations (droplet_11_4
// A2–A4 + A6):
//
//  1. a.checkOpen() — FIRST executable line per droplet root CE-3, BEFORE any
//     empty-slice short-circuit and BEFORE validation.
//  2. Empty-slice short-circuit — len(edges) == 0 returns nil after the open
//     guard fired, never panics, never silently coerces.
//  3. All-or-nothing validation — Edge.Validate is invoked on EVERY element
//     before any write is attempted. The FIRST validation failure returns
//     immediately with zero writes, wrapped as
//     `dgraph: WriteEdges: validate item N: <inner>` so callers can identify
//     the offending index.
//  4. Bounded fan-out — after validation passes, each edge is written via
//     a.WriteEdge in its own goroutine, gated by a buffered semaphore channel
//     sized to cfg.PoolSize. Each goroutine respects ctx.Done() before
//     acquiring the semaphore; goroutines that observe ctx.Done() first are
//     recorded as failures with ctx.Err() rather than blocking.
//  5. Partial-failure accumulation — successes and per-item failures are
//     gathered under a single mu lock. On len(Failed) > 0, a
//     *batch.Result[ports.Edge] is constructed and returned as error so
//     callers use `errors.As(err, &target *batch.Result[ports.Edge])` to
//     recover the structured payload. On len(Failed) == 0, nil is returned.
//
// Authoritative source: SPEC §2.10 StoragePort.WriteEdges; SPEC §1.1.17
// concurrent-by-construction; root CE-5 (δ+ shared batch.Result[T] adoption);
// droplet_11_4 AC A1–A4 + A6 + A7 + A10.
func (a *Adapter) WriteEdges(ctx context.Context, edges []ports.Edge) error {
	if err := a.checkOpen(); err != nil {
		return err
	}
	if len(edges) == 0 {
		return nil
	}

	// Step 3: atomic validation — fail at the first invalid item, zero writes.
	for i := range edges {
		if err := edges[i].Validate(); err != nil {
			return fmt.Errorf("dgraph: WriteEdges: validate item %d: %w", i, err)
		}
	}

	// Step 4 + 5: bounded fan-out with per-item partial-failure accumulation.
	succeeded, failed := a.fanOutEdges(ctx, edges)

	if len(failed) == 0 {
		return nil
	}
	return &batch.Result[ports.Edge]{Succeeded: succeeded, Failed: failed}
}

// poolCapacity returns the effective semaphore capacity for the bounded
// fan-out: cfg.PoolSize when positive, falling back to 1 so a hand-constructed
// *Adapter{} (no NewAdapter) still makes progress. NewAdapter would have
// rejected a non-positive PoolSize via Config.Validate, so this guard only
// fires for direct test constructions.
func (a *Adapter) poolCapacity() int {
	if a.cfg.PoolSize < 1 {
		return 1
	}
	return a.cfg.PoolSize
}

// fanOutNodes runs the per-item WriteNode fan-out for WriteNodes after
// validation has succeeded. Returns the Succeeded and Failed slices ready for
// *batch.Result[ports.Node] assembly. Each goroutine independently respects
// ctx.Done() at the semaphore-acquire boundary so cancellation surfaces as a
// per-item failure with ctx.Err() rather than a cancel-on-first-error cascade.
func (a *Adapter) fanOutNodes(ctx context.Context, nodes []ports.Node) ([]ports.Node, []batch.Failure[ports.Node]) {
	sem := make(chan struct{}, a.poolCapacity())

	var (
		mu        sync.Mutex
		succeeded []ports.Node
		failed    []batch.Failure[ports.Node]
		wg        sync.WaitGroup
	)

	for _, n := range nodes {
		wg.Add(1)
		go func(node ports.Node) {
			defer wg.Done()

			// Honor ctx.Done() before the semaphore select. Go's select
			// is randomized between ready cases; without this guard a
			// pre-cancelled ctx can still see `sem <- struct{}{}` win on
			// some iterations, racing the cancellation contract.
			if err := ctx.Err(); err != nil {
				mu.Lock()
				failed = append(failed, batch.Failure[ports.Node]{Item: node, Err: err})
				mu.Unlock()
				return
			}
			select {
			case sem <- struct{}{}:
			case <-ctx.Done():
				mu.Lock()
				failed = append(failed, batch.Failure[ports.Node]{Item: node, Err: ctx.Err()})
				mu.Unlock()
				return
			}
			defer func() { <-sem }()

			if err := a.WriteNode(ctx, node); err != nil {
				mu.Lock()
				failed = append(failed, batch.Failure[ports.Node]{Item: node, Err: err})
				mu.Unlock()
				return
			}
			mu.Lock()
			succeeded = append(succeeded, node)
			mu.Unlock()
		}(n)
	}

	wg.Wait()
	return succeeded, failed
}

// fanOutEdges runs the per-item WriteEdge fan-out for WriteEdges after
// validation has succeeded. Mirrors fanOutNodes' contract for ports.Edge.
func (a *Adapter) fanOutEdges(ctx context.Context, edges []ports.Edge) ([]ports.Edge, []batch.Failure[ports.Edge]) {
	sem := make(chan struct{}, a.poolCapacity())

	var (
		mu        sync.Mutex
		succeeded []ports.Edge
		failed    []batch.Failure[ports.Edge]
		wg        sync.WaitGroup
	)

	for _, e := range edges {
		wg.Add(1)
		go func(edge ports.Edge) {
			defer wg.Done()

			// Honor ctx.Done() before the semaphore select. Go's select
			// is randomized between ready cases; without this guard a
			// pre-cancelled ctx can still see `sem <- struct{}{}` win on
			// some iterations, racing the cancellation contract.
			if err := ctx.Err(); err != nil {
				mu.Lock()
				failed = append(failed, batch.Failure[ports.Edge]{Item: edge, Err: err})
				mu.Unlock()
				return
			}
			select {
			case sem <- struct{}{}:
			case <-ctx.Done():
				mu.Lock()
				failed = append(failed, batch.Failure[ports.Edge]{Item: edge, Err: ctx.Err()})
				mu.Unlock()
				return
			}
			defer func() { <-sem }()

			if err := a.WriteEdge(ctx, edge); err != nil {
				mu.Lock()
				failed = append(failed, batch.Failure[ports.Edge]{Item: edge, Err: err})
				mu.Unlock()
				return
			}
			mu.Lock()
			succeeded = append(succeeded, edge)
			mu.Unlock()
		}(e)
	}

	wg.Wait()
	return succeeded, failed
}
