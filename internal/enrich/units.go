package enrich

import (
	"fmt"

	"github.com/evanmschultz/hylla/internal/ports"
)

// buildUnits condenses the input nodes + dep adjacency into the dispatchable
// unit DAG per SPEC §6.3. It:
//
//  1. Excludes nodes already in status "enriched"/"enrichment_ineligible" from
//     the dispatchable set — those are pre-satisfied deps, not enrichment work.
//     This is also how "enrichment_ineligible" stub deps avoid deadlock (§7.1):
//     they are simply never units and always satisfy a dependent's dep-set.
//  2. Runs Tarjan SCC over the remaining (to-enrich) node subgraph so cycles
//     collapse to one unit (§6.3 SCC-collapse rule).
//  3. Builds the inter-unit dep edges (the condensation), dropping intra-unit
//     cycle edges so no unit depends on itself.
//
// Dep edges that point at nodes NOT in the input set are treated as already
// satisfied (the caller is responsible for supplying every relevant node;
// dangling deps are out-of-scope external references, satisfied by construction
// like ineligible stubs). It returns an error if depAdjacency names a source
// node not present in nodes (fail-loud: the caller passed inconsistent input).
func buildUnits(nodes []ports.Node, depAdjacency map[string][]string) ([]unit, error) {
	byID := make(map[string]ports.Node, len(nodes))
	for _, n := range nodes {
		byID[n.Core.ID] = n
	}

	// toEnrich: node IDs that still need enrichment (not pre-satisfied).
	toEnrich := make(map[string]struct{}, len(nodes))
	for _, n := range nodes {
		if isSatisfiedStatus(n.Core.EnrichmentStatus) {
			continue
		}
		toEnrich[n.Core.ID] = struct{}{}
	}

	for src := range depAdjacency {
		if _, ok := byID[src]; !ok {
			return nil, fmt.Errorf("enrich: buildUnits: dep adjacency names unknown source node %q", src)
		}
	}

	// adj restricts the dep graph to to-enrich → to-enrich edges (the only
	// edges that constrain dispatch ordering among actual units). Edges into
	// pre-satisfied or out-of-input nodes impose no ordering constraint.
	adj := make(map[string][]string, len(toEnrich))
	for id := range toEnrich {
		var out []string
		for _, dep := range depAdjacency[id] {
			if _, ok := toEnrich[dep]; ok {
				out = append(out, dep)
			}
		}
		adj[id] = out
	}

	sccs := tarjanSCC(toEnrich, adj)

	// Map each node ID to its unit index.
	unitOf := make(map[string]int, len(toEnrich))
	for ui, comp := range sccs {
		for _, id := range comp {
			unitOf[id] = ui
		}
	}

	units := make([]unit, len(sccs))
	for ui, comp := range sccs {
		members := make([]ports.Node, 0, len(comp))
		deps := make(map[int]struct{})
		for _, id := range comp {
			members = append(members, byID[id])
			for _, dep := range adj[id] {
				if du := unitOf[dep]; du != ui { // drop intra-unit cycle edges.
					deps[du] = struct{}{}
				}
			}
		}
		units[ui] = unit{members: members, deps: deps}
	}
	return units, nil
}

// isSatisfiedStatus reports whether an EnrichmentStatus already satisfies a
// dependent's dep-set per §7.1 — "enriched" and "enrichment_ineligible" both
// count; everything else (including empty / unknown) does NOT and must be
// enriched.
func isSatisfiedStatus(status string) bool {
	return status == ports.EnrichmentStatusEnriched || status == ports.EnrichmentStatusIneligible
}

// tarjanSCC computes the strongly-connected components of the directed graph
// (nodes, adj) using Tarjan's algorithm. It returns the components in reverse
// topological order (a component appears before the components it depends on is
// NOT guaranteed here; ordering is not relied upon by the dispatcher, which is
// dep-driven). Each component is a slice of node IDs; a self-trivial node with
// no cycle is a singleton component. This is the §6.3 SCC-collapse primitive.
func tarjanSCC(nodes map[string]struct{}, adj map[string][]string) [][]string {
	const unset = -1
	var (
		index   = make(map[string]int, len(nodes))
		lowlink = make(map[string]int, len(nodes))
		onStack = make(map[string]bool, len(nodes))
		stack   []string
		counter int
		out     [][]string
	)
	for id := range nodes {
		index[id] = unset
	}

	// Iterative Tarjan to avoid deep recursion on large graphs. Each frame
	// tracks the node and its next-child cursor.
	type frame struct {
		node string
		i    int
	}

	var strongConnect func(root string)
	strongConnect = func(root string) {
		var stk []frame
		index[root] = counter
		lowlink[root] = counter
		counter++
		stack = append(stack, root)
		onStack[root] = true
		stk = append(stk, frame{node: root, i: 0})

		for len(stk) > 0 {
			top := &stk[len(stk)-1]
			v := top.node
			children := adj[v]
			if top.i < len(children) {
				w := children[top.i]
				top.i++
				if index[w] == unset {
					index[w] = counter
					lowlink[w] = counter
					counter++
					stack = append(stack, w)
					onStack[w] = true
					stk = append(stk, frame{node: w, i: 0})
				} else if onStack[w] {
					if index[w] < lowlink[v] {
						lowlink[v] = index[w]
					}
				}
				continue
			}

			// All children processed: if v is a root, pop the SCC.
			if lowlink[v] == index[v] {
				var comp []string
				for {
					w := stack[len(stack)-1]
					stack = stack[:len(stack)-1]
					onStack[w] = false
					comp = append(comp, w)
					if w == v {
						break
					}
				}
				out = append(out, comp)
			}
			// Pop this frame; propagate lowlink to parent.
			stk = stk[:len(stk)-1]
			if len(stk) > 0 {
				parent := stk[len(stk)-1].node
				if lowlink[v] < lowlink[parent] {
					lowlink[parent] = lowlink[v]
				}
			}
		}
	}

	for id := range nodes {
		if index[id] == unset {
			strongConnect(id)
		}
	}
	return out
}
