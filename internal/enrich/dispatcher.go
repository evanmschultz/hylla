package enrich

import (
	"context"
	"sync"

	"golang.org/x/sync/errgroup"

	"github.com/evanmschultz/hylla/internal/ports"
)

// dispatcher holds the mutable ready-queue scheduling state for one Schedule
// run. All field access is guarded by mu, which is held ONLY for short
// bookkeeping (mark-done, scan-for-ready) and NEVER across an Enrich call
// (§1.1.17(f) — locks must be short and fine-grained).
type dispatcher struct {
	units []unit

	mu        sync.Mutex
	done      []bool   // done[i] == true once unit i has been enriched.
	dispatchd []bool   // dispatched[i] == true once unit i has been handed to a worker.
	summaries []string // summaries[i] == the EnrichResult.Summary for done unit i.
	remain    int      // count of units not yet done.
	inFlight  int      // count of units dispatched-but-not-done (back-pressure accounting).
	queueCap  int      // §7.2 back-pressure cap (pool*4).
}

// newDispatcher builds the per-run dispatcher state for the condensed units.
func newDispatcher(units []unit, queueCap int) *dispatcher {
	return &dispatcher{
		units:     units,
		done:      make([]bool, len(units)),
		dispatchd: make([]bool, len(units)),
		summaries: make([]string, len(units)),
		remain:    len(units),
		queueCap:  queueCap,
	}
}

// collectReady returns the indices of units that are ready to dispatch now:
// not yet dispatched, and every unit-dep already done. It also marks them
// dispatched and accounts for them against the in-flight back-pressure budget.
// The mutex is held for the duration of this short scan only.
func (d *dispatcher) collectReady() []int {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.collectReadyLocked()
}

// collectReadyLocked is the mutex-held core of readiness scanning. §7.2
// back-pressure: it stops handing out new units once in-flight reaches
// queueCap, so the ready queue never grows unbounded — remaining ready units
// are picked up by the next completion-triggered scan.
func (d *dispatcher) collectReadyLocked() []int {
	var ready []int
	for i := range d.units {
		if d.dispatchd[i] || d.done[i] {
			continue
		}
		if d.inFlight >= d.queueCap {
			break // back-pressure: defer the rest to a later scan.
		}
		if d.depsSatisfiedLocked(i) {
			d.dispatchd[i] = true
			d.inFlight++
			ready = append(ready, i)
		}
	}
	return ready
}

// depsSatisfiedLocked reports whether every unit-dep of unit i is done.
func (d *dispatcher) depsSatisfiedLocked(i int) bool {
	for dep := range d.units[i].deps {
		if !d.done[dep] {
			return false
		}
	}
	return true
}

// dispatch hands unit idx to a worker goroutine via the errgroup. The worker
// runs Enrich (no lock held across it), records the result, then asks the
// coordinator to dispatch any newly-ready successors via onSuccess. onDone
// ALWAYS runs (success or error) so the coordinator's completion accounting
// stays balanced and the run terminates even when a unit fails.
//
// Workers never call g.Go themselves — onSuccess publishes successor indices to
// the coordinator, which owns dispatch. This avoids a worker blocking on a full
// pool while holding its own slot. This is the ready-queue engine: completion
// of one unit immediately frees its dependents (§7.1), independent of dep-graph
// level (§1.1.17(c)).
func (d *dispatcher) dispatch(
	g *errgroup.Group,
	gctx context.Context,
	port ports.EnrichmentPort,
	idx int,
	onSuccess func(next []int),
	onDone func(),
) {
	g.Go(func() error {
		nc := d.buildContext(idx)

		res, err := port.Enrich(gctx, nc)
		if err != nil {
			onDone()
			return err
		}

		next := d.complete(idx, res.Summary)
		onSuccess(next) // queue successors (pending.Add) BEFORE onDone (pending.Done).
		onDone()
		return nil
	})
}

// buildContext assembles the NodeContext for unit idx: the representative node,
// the full SCC membership (per §6.3 — length > 1 signals a collapsed cycle),
// and the summaries of its already-done dep units (the bottom-up §6.3 context).
// The mutex is held only to snapshot dep summaries.
func (d *dispatcher) buildContext(idx int) ports.NodeContext {
	u := d.units[idx]

	// Collect all dep summaries, including empty strings. A dep that enriched
	// with an empty summary is still a completed dep — silently omitting it
	// would hide enrichment state from the consumer (e.g. the LLM context)
	// and diverge from complete(), which stores every summary unconditionally.
	d.mu.Lock()
	var depSummaries []string
	for dep := range u.deps {
		depSummaries = append(depSummaries, d.summaries[dep])
	}
	d.mu.Unlock()

	nc := ports.NodeContext{
		Node:         u.members[0],
		DepSummaries: depSummaries,
	}
	// Per §6.3 SCC-collapse: only populate SCCMembers for a genuine cycle
	// (more than one member) so callers can cheaply distinguish a collapsed
	// cycle from an ordinary single-node unit.
	if len(u.members) > 1 {
		nc.SCCMembers = u.members
	}
	return nc
}

// complete marks unit idx done, stores its summary, and returns the indices of
// units that became newly-ready as a result (accounting them against the
// back-pressure budget). The mutex is held only for this short bookkeeping —
// never across an Enrich call (§1.1.17(f)).
func (d *dispatcher) complete(idx int, summary string) []int {
	d.mu.Lock()
	defer d.mu.Unlock()
	d.done[idx] = true
	d.summaries[idx] = summary
	d.remain--
	d.inFlight--
	return d.collectReadyLocked()
}

// remaining reports how many units are not yet done. Used after the errgroup
// drains to detect units that never became ready (fail-loud per §6.3).
func (d *dispatcher) remaining() int {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.remain
}
