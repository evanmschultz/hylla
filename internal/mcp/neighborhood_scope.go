package mcp

import (
	"context"
	"errors"
	"fmt"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/debrief"
	"github.com/evanmschultz/hylla/internal/ports"
)

// scopeKeyNeighborhood is the scope key the neighborhoodScopeQuery recognises.
// It maps to "a bounded multi-hop BFS from the request's StartNodeID" — the
// connected investigation subgraph a debrief run pulls (design-doc §6/§7).
// Any other key is a configuration error refused with a wrapped
// debrief.ErrUnknownScope per the ScopeQuery contract.
const scopeKeyNeighborhood = "neighborhood"

// defaultMaxHops / defaultMaxNodes are the sane bounds applied when the
// ScopeRequest leaves MaxHops / MaxNodes at zero (the §7 bounded-pull contract:
// a neighborhood is ALWAYS bounded, never an unbounded graph walk).
const (
	defaultMaxHops  = 2
	defaultMaxNodes = 50
)

// neighborhoodScopeQuery is the debrief.ScopeQuery seam that pulls a bounded,
// connected neighborhood subgraph around a start symbol. Unlike the flat
// storage/parser seams — which gather the whole artifact's nodes — it walks the
// graph outward from req.StartNodeID via the server's one-hop traversal, bounded
// by MaxHops / MaxNodes and scope-gated to a single (artifact_id, branch). It
// accumulates a debrief.GraphGroup (the nodes + connecting edges) AND projects
// the same nodes into Scope.ContextItems so any Class-B bundle still has its
// compact fragments. It embeds NO judgment (§1.1.20); the deterministic
// suggested_next projection runs in the debrief Engine over the gathered GraphGroup.
type neighborhoodScopeQuery struct {
	srv *Server
	ref core.ArtifactRef
}

// Gather resolves req.Key to the bounded neighborhood working set. It validates
// the key against the single recognised value ("neighborhood"); an unknown key
// returns a wrapped debrief.ErrUnknownScope. It requires a non-empty StartNodeID
// (a neighborhood with no anchor is a caller error, refused loud). It then runs
// a breadth-first walk from StartNodeID via Server.oneHop, reading each reached
// node into the group, recording each connecting edge, and stopping at MaxHops
// depth or MaxNodes total nodes. Nodes it reaches but cannot read are recorded
// in Group.Unknowns rather than silently dropped. ctx cancellation is honoured
// via the underlying storage calls.
func (q *neighborhoodScopeQuery) Gather(ctx context.Context, req debrief.ScopeRequest) (debrief.Scope, error) {
	if req.Key != scopeKeyNeighborhood {
		return debrief.Scope{}, fmt.Errorf("mcp: neighborhood scope: scope key %q: %w", req.Key, debrief.ErrUnknownScope)
	}
	if req.StartNodeID == "" {
		return debrief.Scope{}, fmt.Errorf("mcp: neighborhood scope: start node id is required")
	}

	maxHops := req.MaxHops
	if maxHops <= 0 {
		maxHops = defaultMaxHops
	}
	maxNodes := req.MaxNodes
	if maxNodes <= 0 {
		maxNodes = defaultMaxNodes
	}

	group, err := q.bfs(ctx, req.StartNodeID, maxHops, maxNodes)
	if err != nil {
		return debrief.Scope{}, fmt.Errorf("mcp: neighborhood scope: %w", err)
	}

	debrief.SortGraphGroup(&group)
	return debrief.Scope{
		Group:        group,
		ContextItems: contextItemsFromGroup(group),
	}, nil
}

// bfs runs the bounded breadth-first walk from startID, reading each reached
// node and recording each connecting edge into a debrief.GraphGroup. It bounds the
// walk two ways: it never descends past maxHops edges from the start, and it
// never accumulates more than maxNodes nodes (the frontier is truncated once the
// cap is hit). A reached id whose node cannot be read is recorded in
// Group.Unknowns — the group stays honest about its holes rather than pruning
// silently.
func (q *neighborhoodScopeQuery) bfs(ctx context.Context, startID string, maxHops, maxNodes int) (debrief.GraphGroup, error) {
	var group debrief.GraphGroup

	visited := make(map[string]bool)         // node ids whose node has been read into the group
	edgeSeen := make(map[string]bool)        // dedup key for recorded edges
	unknownSeen := make(map[string]bool)     // dedup key for unknown ids
	queued := map[string]bool{startID: true} // ids ever enqueued (so we don't re-enqueue)

	// readInto reads id and appends its GroupNode, returning whether it landed.
	// A read miss is recorded as an unknown (once) and skipped.
	readInto := func(id string) (bool, error) {
		if visited[id] {
			return true, nil
		}
		if len(group.Nodes) >= maxNodes {
			return false, nil
		}
		n, err := q.srv.storage.ReadNode(ctx, q.ref, id)
		if err != nil {
			if errors.Is(err, ports.ErrArtifactNotFound) {
				if !unknownSeen[id] {
					unknownSeen[id] = true
					group.Unknowns = append(group.Unknowns, id)
				}
				return false, nil
			}
			return false, err
		}
		visited[id] = true
		group.Nodes = append(group.Nodes, groupNodeFrom(n))
		return true, nil
	}

	ok, err := readInto(startID)
	if err != nil {
		return debrief.GraphGroup{}, err
	}
	if !ok {
		// The start node itself is missing — return the group carrying just the
		// unknown so the caller sees the honest empty result.
		return group, nil
	}

	frontier := []string{startID}
	for hop := 0; hop < maxHops && len(frontier) > 0; hop++ {
		var next []string
		for _, id := range frontier {
			edges, neighbors, err := q.srv.oneHop(ctx, q.ref, id, "both")
			if err != nil {
				return debrief.GraphGroup{}, err
			}
			// Record each connecting edge once (dedup over the directed triple).
			for _, e := range edges {
				key := e.SourceNodeID + "\x00" + e.TargetNodeID + "\x00" + e.RelationKind
				if edgeSeen[key] {
					continue
				}
				edgeSeen[key] = true
				group.Edges = append(group.Edges, groupEdgeFrom(e))
			}
			// Read each neighbor into the group (bounded by maxNodes) and enqueue
			// the ones that landed for the next hop.
			for _, nb := range neighbors {
				if queued[nb] {
					continue
				}
				landed, err := readInto(nb)
				if err != nil {
					return debrief.GraphGroup{}, err
				}
				queued[nb] = true
				if landed {
					next = append(next, nb)
				}
			}
		}
		frontier = next
	}

	return group, nil
}

// groupNodeFrom projects a ports.Node into a debrief.GroupNode (id, kind,
// summary, enrichment status — the fields the suggested_next projection folds over).
func groupNodeFrom(n ports.Node) debrief.GroupNode {
	return debrief.GroupNode{
		ID:               n.Core.ID,
		Kind:             n.Core.Kind,
		Summary:          n.Core.Summary,
		EnrichmentStatus: n.Core.EnrichmentStatus,
	}
}

// groupEdgeFrom projects a ports.Edge into a debrief.GroupEdge (source, target,
// relation, confidence tier — the tier drives the unconfirmed-edge heuristic).
func groupEdgeFrom(e ports.Edge) debrief.GroupEdge {
	return debrief.GroupEdge{
		Source:         e.SourceNodeID,
		Target:         e.TargetNodeID,
		RelationKind:   e.RelationKind,
		ConfidenceTier: string(e.ConfidenceTier),
	}
}

// contextItemsFromGroup projects a GraphGroup's nodes into Class-B context items
// (node-ref + summary evidence + token cost) so a Class-B recipe run over a
// neighborhood scope still produces a budget-respecting bundle, identical in
// shape to the flat seams' bundles.
func contextItemsFromGroup(g debrief.GraphGroup) []debrief.ContextItem {
	items := make([]debrief.ContextItem, 0, len(g.Nodes))
	for _, n := range g.Nodes {
		items = append(items, debrief.ContextItem{
			NodeID:       n.ID,
			Evidence:     n.Summary,
			ApproxTokens: approxTokens(n.Summary),
		})
	}
	return items
}

// ensure neighborhoodScopeQuery satisfies the ScopeQuery seam at compile time.
var _ debrief.ScopeQuery = (*neighborhoodScopeQuery)(nil)
