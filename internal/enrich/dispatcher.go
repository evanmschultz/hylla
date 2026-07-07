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

	// extContainment[i] holds the EXTERNAL containment children of unit i: the
	// containment-child node IDs of any member that are NOT themselves members
	// of unit i. Intra-unit (SCC-internal) containment children are exempt from
	// the gate — collapsed cycle members enrich together in one call, so there
	// is no "summarize first" ordering among them. Drives the §6.3 grounding
	// completeness gate (see containmentComplete).
	extContainment [][]string

	// nodeUnit maps a node ID to the index of the unit that will enrich it.
	// Pre-satisfied (ineligible/already-enriched) nodes are NOT units and are
	// absent here — the gate resolves them via ineligible / preSummaries.
	nodeUnit map[string]int

	// ineligible is the set of node IDs in status "enrichment_ineligible": they
	// produce no summary by design and count as SATISFIED for the gate.
	ineligible map[string]struct{}

	// preSummaries holds the existing Summary of nodes that were already in
	// status "enriched" before this run (pre-satisfied deps the scheduler never
	// dispatches). The gate treats a non-empty pre-summary as satisfied.
	preSummaries map[string]string

	mu        sync.Mutex
	done      []bool   // done[i] == true once unit i has been enriched.
	dispatchd []bool   // dispatched[i] == true once unit i has been handed to a worker.
	summaries []string // summaries[i] == the EnrichResult.Summary for done unit i.
	remain    int      // count of units not yet done.
	inFlight  int      // count of units dispatched-but-not-done (back-pressure accounting).
	queueCap  int      // §7.2 back-pressure cap (pool*4).
}

// newDispatcher builds the per-run dispatcher state for the condensed units. It
// also precomputes the §6.3 grounding-gate inputs from nodes + containmentChildren:
// each unit's external containment children, the node→unit index map, and the
// pre-satisfied (ineligible / already-enriched) lookups the gate consults.
func newDispatcher(
	nodes []ports.Node,
	units []unit,
	containmentChildren map[string][]string,
	queueCap int,
) *dispatcher {
	// nodeUnit: every member node → its unit index. Members of the same SCC unit
	// share an index so intra-unit containment edges can be filtered out below.
	nodeUnit := make(map[string]int)
	for ui, u := range units {
		for _, m := range u.members {
			nodeUnit[m.Core.ID] = ui
		}
	}

	// ineligible / preSummaries: classify the pre-satisfied nodes the scheduler
	// will not dispatch, so the gate can treat ineligible children as satisfied
	// and already-enriched children by their existing summary.
	ineligible := make(map[string]struct{})
	preSummaries := make(map[string]string)
	for _, n := range nodes {
		switch n.Core.EnrichmentStatus {
		case ports.EnrichmentStatusIneligible:
			ineligible[n.Core.ID] = struct{}{}
		case ports.EnrichmentStatusEnriched:
			preSummaries[n.Core.ID] = n.Core.Summary
		}
	}

	// extContainment[i]: containment children of unit i's members that live
	// OUTSIDE unit i (intra-unit children are exempt — they enrich together).
	extContainment := make([][]string, len(units))
	for ui, u := range units {
		var ext []string
		for _, m := range u.members {
			for _, child := range containmentChildren[m.Core.ID] {
				if cu, ok := nodeUnit[child]; ok && cu == ui {
					continue // intra-unit child: exempt from the gate.
				}
				ext = append(ext, child)
			}
		}
		extContainment[ui] = ext
	}

	return &dispatcher{
		units:          units,
		extContainment: extContainment,
		nodeUnit:       nodeUnit,
		ineligible:     ineligible,
		preSummaries:   preSummaries,
		done:           make([]bool, len(units)),
		dispatchd:      make([]bool, len(units)),
		summaries:      make([]string, len(units)),
		remain:         len(units),
		queueCap:       queueCap,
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
		// §6.3 grounding gate: refuse to summarize this unit unless every
		// EXTERNAL containment child was summarized first (or is ineligible).
		// Because the scheduler dispatches a unit only after ALL its dep-set
		// members are done, and containment children are part of that dep-set,
		// the gate is expected to PASS here — it is a fail-loud assertion that
		// catches a child that enriched to an EMPTY summary (which dep-ordering
		// alone does not), never silently summarizing on partial context.
		if err := d.checkContainment(idx); err != nil {
			onDone()
			return err
		}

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

// checkContainment runs the pure §6.3 grounding gate for unit idx: it snapshots
// the current summary state of every external containment child and delegates to
// containmentComplete, which fails loud if any child is neither summarized nor
// ineligible. The mutex is held only for the short snapshot, never across the
// pure check (which does no I/O anyway). It reports the offending child via the
// representative node's ID so the error names a real node.
func (d *dispatcher) checkContainment(idx int) error {
	children := d.extContainment[idx]
	if len(children) == 0 {
		return nil
	}

	d.mu.Lock()
	summaries := make(map[string]string, len(children))
	for _, child := range children {
		if cu, ok := d.nodeUnit[child]; ok {
			// A child that is its own unit: its summary is available only once
			// that unit is done. depsSatisfiedLocked guarantees done before this
			// unit dispatches, but snapshot defensively rather than assume.
			if d.done[cu] {
				summaries[child] = d.summaries[cu]
			}
			continue
		}
		// Not a unit: pre-satisfied. Already-enriched children carry an existing
		// summary; ineligible children are resolved by the ineligible set inside
		// containmentComplete and need no entry here.
		if s, ok := d.preSummaries[child]; ok {
			summaries[child] = s
		}
	}
	d.mu.Unlock()

	return containmentComplete(d.units[idx].members[0].Core.ID, children, summaries, d.ineligible)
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
