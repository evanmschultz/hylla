// Package enrich implements the bottom-up ready-queue enrichment scheduler per
// SPEC §7.1 (and the §6.3 enrichment ORDER it executes). The scheduler is
// provider-agnostic: it drives an ports.EnrichmentPort and never an LLM SDK.
//
// The core invariant (§1.1.17(c)) is that this is a READY-QUEUE, not a
// level-by-level serial loop: a node is dispatched as soon as its OWN dep-set
// is satisfied, regardless of dep-graph level. Independent branches run
// concurrently up to the worker-pool limit; one branch may be many levels
// ahead of another. Dependency cycles collapse to a single combined Enrich
// call via the §6.3 SCC-collapse rule.
package enrich

import (
	"context"
	"fmt"
	"runtime"
	"sync"

	"golang.org/x/sync/errgroup"

	"github.com/evanmschultz/hylla/internal/ports"
)

// poolSize returns the worker-pool size K per SPEC §7.1/§7.2:
// min(NumCPU*2, 16), with a floor of 1. It is the bound passed to the
// errgroup limit and the basis for the §7.2 back-pressure threshold.
func poolSize() int {
	k := runtime.NumCPU() * 2
	if k > 16 {
		k = 16
	}
	if k < 1 {
		k = 1
	}
	return k
}

// unit is one dispatchable enrichment unit: either a single node or a collapsed
// strongly-connected component (cycle) per §6.3. members holds every node in
// the unit (length 1 for an acyclic node, > 1 for a collapsed SCC). deps holds
// the set of OTHER unit indices this unit depends on — intra-unit (cycle-
// internal) edges are removed during condensation so a unit never depends on
// itself.
type unit struct {
	members []ports.Node
	deps    map[int]struct{}
}

// Schedule runs the bottom-up ready-queue enrichment cascade over nodes per
// SPEC §7.1. depAdjacency maps a node ID to the IDs of its dep-set members
// (the structural dep edges; the caller derives these explicitly so the
// scheduler stays testable). A node is dispatchable when ALL of its dep-set
// members are already in status "enriched"/"enrichment_ineligible" OR have been
// enriched earlier in this run.
//
// containmentChildren is the SEPARATE hierarchy view: it maps a node ID to the
// IDs of its CONTAINMENT children only (the `code.contains` / `doc.contains`
// hierarchy), distinct from depAdjacency (which also carries calls/implements/
// cites edges). It drives the completeness GATE (§6.3 grounding): a parent unit
// is refused enrichment unless EVERY external containment child was summarized
// first (or is ineligible). Ordering is still driven by depAdjacency; the gate
// is an additional grounding guarantee, not an ordering input. A nil map means
// "no containment hierarchy known" — the gate is then a no-op.
//
// Dependency cycles collapse to a single combined Enrich call (§6.3
// SCC-collapse). The worker pool is bounded at min(NumCPU*2, 16) (§7.2) and the
// ready queue is back-pressured at pool×4 (§7.2). Dispatch is NOT level-serial
// (§1.1.17(c)): a unit fires the moment its own deps are satisfied.
//
// port.Available is probed once up-front; a non-nil result fails the whole run
// loudly (§1.1.20) rather than producing empty summaries. Any Enrich error
// cancels the cascade via the errgroup context. Schedule returns nil only when
// every unit has been enriched.
func Schedule(
	ctx context.Context,
	nodes []ports.Node,
	depAdjacency map[string][]string,
	containmentChildren map[string][]string,
	port ports.EnrichmentPort,
) error {
	if port == nil {
		return fmt.Errorf("enrich: Schedule: port must not be nil")
	}
	if err := port.Available(ctx); err != nil {
		return fmt.Errorf("enrich: Schedule: enrichment backend unavailable: %w", err)
	}
	if len(nodes) == 0 {
		return nil
	}

	units, err := buildUnits(nodes, depAdjacency)
	if err != nil {
		return err
	}

	return runUnits(ctx, nodes, units, containmentChildren, port)
}

// runUnits drives the ready-queue dispatch over the condensed unit DAG.
//
// Architecture: a single coordinator owns the errgroup and is the ONLY caller
// of g.Go — workers never call g.Go themselves (that would risk a worker
// blocking on a full pool while holding its own slot, a self-deadlock). Workers
// run Enrich, then publish newly-ready unit indices on the ready channel; the
// coordinator drains that channel and dispatches. The mutex is held only for
// SHORT bookkeeping (mark-done, scan-for-ready) and NEVER across an Enrich call
// (§1.1.17(f)). §7.2 back-pressure is enforced by the dispatcher's in-flight
// cap (pool*4), which throttles how many units are handed out at once.
func runUnits(
	ctx context.Context,
	nodes []ports.Node,
	units []unit,
	containmentChildren map[string][]string,
	port ports.EnrichmentPort,
) error {
	pool := poolSize()
	queueCap := pool * 4 // §7.2 back-pressure threshold.

	g, gctx := errgroup.WithContext(ctx)
	g.SetLimit(pool)

	sched := newDispatcher(nodes, units, containmentChildren, queueCap)

	// ready carries unit indices the coordinator should dispatch. Buffered to
	// the unit count so a worker never blocks publishing its successors.
	ready := make(chan int, len(units))
	var pending sync.WaitGroup

	enqueue := func(idxs []int) {
		for _, idx := range idxs {
			pending.Add(1)
			ready <- idx
		}
	}

	// Seed with initially-ready units (dep-free, or depending only on
	// pre-satisfied nodes). If there are none but units remain, the graph is
	// unresolvable — caught after drain below.
	enqueue(sched.collectReady())

	// Closer: once every dispatched unit has completed, close ready so the
	// coordinator loop terminates.
	go func() {
		pending.Wait()
		close(ready)
	}()

	for idx := range ready {
		idx := idx
		sched.dispatch(g, gctx, port, idx,
			func(next []int) { enqueue(next) }, // onSuccess: queue successors.
			func() { pending.Done() },          // onDone: always runs (success or error).
		)
	}

	if err := g.Wait(); err != nil {
		return err
	}

	if remaining := sched.remaining(); remaining > 0 {
		// Some unit never became ready: a dependency arc that is neither
		// dep-satisfied nor part of a collapsed SCC — a cross-level cycle
		// escapee. Fail loud per §6.3.
		return fmt.Errorf("enrich: Schedule: %d unit(s) never became ready (unresolvable dependency)", remaining)
	}
	return nil
}
