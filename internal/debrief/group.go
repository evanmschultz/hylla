package debrief

import (
	"fmt"
	"sort"
)

// GraphGroup is the connected investigation subgraph a NEIGHBORHOOD-scope pull
// accumulates: the nodes reached by a bounded multi-hop BFS from a start symbol
// plus the edges that connect them (design-doc §6/§7). It is the "connected
// group" a debrief run returns instead of flat findings, so the consumer's
// agent sees how the suspect subgraph hangs together — call paths, cross-artifact
// concept links, unconfirmed inferences.
//
// The zero value is an empty group (no nodes, no edges) — the correct degenerate
// result for a flat artifact-wide scope that does no graph walk.
type GraphGroup struct {
	// Nodes are the group's nodes in deterministic (id-sorted) order. The start
	// node is included. Sortable via SortGraphGroup.
	Nodes []GroupNode

	// Edges are the group's edges in deterministic order. Each connects two
	// nodes that are both present in Nodes (the BFS only records an edge once
	// both endpoints are in scope). Sortable via SortGraphGroup.
	Edges []GroupEdge

	// Unknowns are the explicit gaps the pull could not resolve — a neighbor id
	// the BFS reached but could not read into a node, a dangling edge endpoint.
	// Surfaced (never silently dropped) so the group is HONEST about its holes.
	Unknowns []string
}

// GroupNode is one node in a GraphGroup — the compact projection an agent needs
// to understand a node in the investigation subgraph without the storage-internal
// version/locator machinery.
type GroupNode struct {
	// ID is the node's stable identifier within the artifact.
	ID string

	// Kind is the language-neutral node-kind discriminant (e.g. "code.Block",
	// "doc.Section", "concept.Concept").
	Kind string

	// Summary is the enrichment summary, if any. Empty for un-enriched nodes.
	Summary string

	// EnrichmentStatus echoes NodeCore.EnrichmentStatus ("enriched",
	// "enrichment_ineligible", or empty for a never-enriched node). The
	// suggested_next projection flags non-"enriched" neighbors as leads worth
	// investigating, so this is load-bearing — not cosmetic.
	EnrichmentStatus string
}

// GroupEdge is one edge in a GraphGroup — a directed relationship between two
// in-group nodes, carrying the derivation trust tier so the suggested_next
// projection can flag UNCONFIRMED (INFERRED/AMBIGUOUS) links.
type GroupEdge struct {
	// Source is the source node id of this directed edge.
	Source string

	// Target is the target node id of this directed edge.
	Target string

	// RelationKind is the semantic class of this edge (e.g. "implements",
	// "analogous-to", "concept-shared").
	RelationKind string

	// ConfidenceTier is the derivation trust tier (EXTRACTED / INFERRED /
	// AMBIGUOUS). INFERRED and AMBIGUOUS edges are UNCONFIRMED — the
	// suggested_next projection flags neighbors reached only through them.
	ConfidenceTier string
}

// SuggestReason is the categorical reason Hylla flagged a node as a
// suggested_next lead. It is a closed enumeration: the suggested_next projection
// is HYLLA-DETERMINISTIC (design-doc §6/§7), so every lead carries one of these
// fixed, auditable reasons — never an agent-derived rationale.
type SuggestReason string

const (
	// SuggestReasonHighFanIn flags a node many edges point at — a hub the
	// investigation likely converges on.
	SuggestReasonHighFanIn SuggestReason = "high_fan_in"

	// SuggestReasonUnenriched flags a node whose EnrichmentStatus is not
	// "enriched" — a blind spot the agent should enrich/inspect next.
	SuggestReasonUnenriched SuggestReason = "unenriched"

	// SuggestReasonCrossArtifactConcept flags a concept.* node reached during
	// the pull — a cross-artifact bridge worth following.
	SuggestReasonCrossArtifactConcept SuggestReason = "cross_artifact_concept"

	// SuggestReasonUnconfirmedEdge flags a node connected to the group only by an
	// UNCONFIRMED (INFERRED / AMBIGUOUS) edge — a lead Hylla is unsure about and
	// the agent should confirm.
	SuggestReasonUnconfirmedEdge SuggestReason = "unconfirmed_edge"
)

// highFanInThreshold is the minimum in-degree (number of edges pointing AT a
// node) for the high-fan-in heuristic to flag it. Two-plus inbound edges within
// a bounded neighborhood is already a convergence signal; a stricter threshold
// would silence small but real hubs in the small subgraphs a bounded pull yields.
const highFanInThreshold = 2

// isValidSuggestReason reports whether r is one of the closed-enumeration
// SuggestReason values. Used by Suggestion.Validate to fail loud on a garbage
// reason rather than emit an unauditable lead.
func isValidSuggestReason(r SuggestReason) bool {
	switch r {
	case SuggestReasonHighFanIn,
		SuggestReasonUnenriched,
		SuggestReasonCrossArtifactConcept,
		SuggestReasonUnconfirmedEdge:
		return true
	default:
		return false
	}
}

// Suggestion is one DETERMINISTIC suggested_next lead: a node id plus the fixed
// reason Hylla flagged it. It is Hylla-deterministic (design-doc §6/§7) — the
// projection over a GraphGroup, never an LLM judgment.
type Suggestion struct {
	// NodeID is the flagged node's id. Must be non-empty.
	NodeID string

	// Reason is the categorical reason Hylla flagged this node. Must be a valid
	// SuggestReason.
	Reason SuggestReason
}

// Validate checks the Suggestion invariants: a non-empty NodeID and a Reason
// drawn from the closed SuggestReason enumeration. A lead with an empty id or a
// garbage reason is unauditable, so it is rejected loud (SPEC §1.1.5) rather
// than emitted.
func (s Suggestion) Validate() error {
	if s.NodeID == "" {
		return fmt.Errorf("debrief: Suggestion.Validate: NodeID must not be empty")
	}
	if !isValidSuggestReason(s.Reason) {
		return fmt.Errorf("debrief: Suggestion.Validate: Reason %q is not a valid SuggestReason", s.Reason)
	}
	return nil
}

// SortGraphGroup sorts a GraphGroup's nodes, edges, and unknowns into a stable,
// deterministic order so the same neighborhood always yields byte-identical
// output (the §6.13 determinism contract). Nodes sort by id; edges sort by
// (source, target, relation_kind); unknowns sort lexically. It mutates g in
// place.
func SortGraphGroup(g *GraphGroup) {
	sort.Slice(g.Nodes, func(i, j int) bool {
		return g.Nodes[i].ID < g.Nodes[j].ID
	})
	sort.Slice(g.Edges, func(i, j int) bool {
		a, b := g.Edges[i], g.Edges[j]
		if a.Source != b.Source {
			return a.Source < b.Source
		}
		if a.Target != b.Target {
			return a.Target < b.Target
		}
		return a.RelationKind < b.RelationKind
	})
	sort.Strings(g.Unknowns)
}

// SuggestNext is the DETERMINISTIC suggested_next projection over a GraphGroup
// (design-doc §6/§7 — HYLLA-DETERMINISTIC, never agent-derived). It is a PURE
// fold: same group in, same leads out, in stable order. It flags a node when ANY
// of the fixed heuristics fire, and emits ONE Suggestion per (node, reason) pair
// so a node can surface for multiple distinct reasons (e.g. both unenriched AND
// reached by an unconfirmed edge):
//
//   - HighFanIn: in-degree >= highFanInThreshold (a convergence hub).
//   - Unenriched: EnrichmentStatus != "enriched" (a blind spot).
//   - CrossArtifactConcept: the node's Kind is a concept.* kind (a bridge).
//   - UnconfirmedEdge: the node is the far end of an INFERRED/AMBIGUOUS edge.
//
// The result is ordered by (NodeID, Reason) so it is deterministic regardless of
// the group's internal slice order. Returns nil for an empty group.
func SuggestNext(g GraphGroup) []Suggestion {
	if len(g.Nodes) == 0 {
		return nil
	}

	// Per-node in-degree (edges pointing AT the node) and the unconfirmed-edge
	// far ends. Both folds are over Edges, so they are stable for a fixed group.
	inDegree := make(map[string]int, len(g.Nodes))
	unconfirmed := make(map[string]bool, len(g.Edges))
	for _, e := range g.Edges {
		inDegree[e.Target]++
		if e.ConfidenceTier == "INFERRED" || e.ConfidenceTier == "AMBIGUOUS" {
			// The far end of an unconfirmed edge is the node NOT yet trusted to
			// be connected — flag both endpoints so the lead surfaces whichever
			// side the agent is standing on.
			unconfirmed[e.Source] = true
			unconfirmed[e.Target] = true
		}
	}

	var out []Suggestion
	for _, n := range g.Nodes {
		if inDegree[n.ID] >= highFanInThreshold {
			out = append(out, Suggestion{NodeID: n.ID, Reason: SuggestReasonHighFanIn})
		}
		if n.EnrichmentStatus != EnrichmentStatusEnriched {
			out = append(out, Suggestion{NodeID: n.ID, Reason: SuggestReasonUnenriched})
		}
		if isConceptKind(n.Kind) {
			out = append(out, Suggestion{NodeID: n.ID, Reason: SuggestReasonCrossArtifactConcept})
		}
		if unconfirmed[n.ID] {
			out = append(out, Suggestion{NodeID: n.ID, Reason: SuggestReasonUnconfirmedEdge})
		}
	}

	sort.Slice(out, func(i, j int) bool {
		if out[i].NodeID != out[j].NodeID {
			return out[i].NodeID < out[j].NodeID
		}
		return out[i].Reason < out[j].Reason
	})
	return out
}

// EnrichmentStatusEnriched mirrors ports.EnrichmentStatusEnriched ("enriched")
// without importing the ports package into the pure debrief domain. The suggested_next
// projection compares against it to flag un-enriched leads; keeping a local
// constant keeps internal/debrief free of an adapter-side dependency.
const EnrichmentStatusEnriched = "enriched"

// conceptKindPrefix is the node-kind prefix for concept nodes (e.g.
// "concept.Concept"). A node whose Kind starts with it is a cross-artifact
// concept bridge the suggested_next projection flags.
const conceptKindPrefix = "concept."

// isConceptKind reports whether kind is a concept.* node kind — a cross-artifact
// bridge the suggested_next projection flags as a lead.
func isConceptKind(kind string) bool {
	return len(kind) >= len(conceptKindPrefix) && kind[:len(conceptKindPrefix)] == conceptKindPrefix
}
