package enrich

import (
	"fmt"
	"sort"
)

// containmentComplete is the PURE hierarchical-summary completeness gate per the
// dev requirement: a parent node's summary must be GROUNDED IN ALL of its
// CONTAINMENT children, so Hylla must ENFORCE — never silently skip — that every
// containment child was summarized first.
//
// It reports a fail-loud error (naming the first offending child) when any
// containment child of nodeID is neither summarized nor exempt. A child is
// SATISFIED when it is:
//
//   - present in ineligible — a node in status "enrichment_ineligible" produces
//     no summary BY DESIGN (external/stub), so it counts as satisfied; or
//   - present in summaries with a NON-EMPTY summary — it was enriched first, the
//     bottom-up ordering held.
//
// A child that is absent from both maps, or present in summaries with an EMPTY
// string, is UNSUMMARIZED: enriching the parent now would ground its summary in
// missing context, which the gate refuses. The function is pure (no I/O, no
// port) so it is table-testable over REAL ports.Node-derived inputs.
//
// The first-offender scan is deterministic (children are sorted) so the error
// message is stable across runs regardless of map iteration order.
func containmentComplete(
	nodeID string,
	containmentChildren []string,
	summaries map[string]string,
	ineligible map[string]struct{},
) error {
	if len(containmentChildren) == 0 {
		return nil
	}

	sorted := make([]string, len(containmentChildren))
	copy(sorted, containmentChildren)
	sort.Strings(sorted)

	for _, child := range sorted {
		if _, ok := ineligible[child]; ok {
			continue // ineligible by design — satisfied without a summary.
		}
		if s, ok := summaries[child]; ok && s != "" {
			continue // enriched first with real content — satisfied.
		}
		return fmt.Errorf(
			"enrich: node %q cannot be summarized: containment child %q was not summarized first "+
				"(its summary is empty or missing); a parent summary must be grounded in ALL of its "+
				"containment children",
			nodeID, child,
		)
	}
	return nil
}
