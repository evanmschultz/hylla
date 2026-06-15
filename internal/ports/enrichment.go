package ports

import "context"

// Enrichment status values per SPEC §7.1 and §4.1.1. These are the canonical
// NodeCore.EnrichmentStatus string values the ready-queue scheduler (§7.1)
// reads to decide dep-set satisfaction. They are declared here, alongside the
// EnrichmentPort contract, so every consumer (scheduler, storage adapter,
// enrichment client) pivots off one canonical vocabulary rather than
// re-spelling the magic strings.
const (
	// EnrichmentStatusEnriched marks a node whose enrichment has completed; its
	// output (summary, provenance) is available to downstream enrichment. A
	// dep-set member in this status satisfies the §6.3 ORDER constraint.
	EnrichmentStatusEnriched = "enriched"

	// EnrichmentStatusIneligible marks a stub node (external artifact, stdlib
	// module, or is_external_non_ingested=true target) that will NEVER receive
	// enrichment. Per §7.1 it is treated identically to "enriched" for dep-set
	// dispatch purposes — it satisfies the ORDER constraint without blocking
	// downstream dispatch, resolving the deadlock where a dep-set includes
	// stub nodes that are never enriched.
	EnrichmentStatusIneligible = "enrichment_ineligible"
)

// NodeContext is the combined enrichment input for one Enrich call. It bundles
// the node(s) to enrich together with the already-enriched context the
// enrichment backend needs to produce a bottom-up summary per SPEC §6.3.
//
// For an ordinary single node, Node is the target, SCCMembers is empty, and
// DepSummaries carries the summaries of that node's already-enriched dep-set
// members. For a dependency cycle, the §6.3 SCC-collapse rule applies: all
// strongly-connected members are enriched together in ONE combined call —
// Node is the representative member and SCCMembers holds every member of the
// component (including Node), so the backend can build one shared context.
type NodeContext struct {
	// Node is the primary node to enrich. For an SCC-collapsed unit it is the
	// representative member; SCCMembers carries the full component.
	Node Node

	// DepSummaries holds the summaries of the already-enriched (or ineligible)
	// dep-set members that this enrichment unit depends on, supplying the
	// bottom-up context per §6.3. Order is unspecified; callers must not rely
	// on it.
	DepSummaries []string

	// SCCMembers holds every node in the strongly-connected component when this
	// enrichment unit collapses a dependency cycle per §6.3. Empty (or a single
	// element equal to Node) for an acyclic single-node unit; length > 1
	// signals a collapsed cycle enriched in one combined LLM context call.
	SCCMembers []Node

	// PageImages holds content-addressed references to the rendered page images
	// relevant to this enrichment unit — the multimodal-enrichment seam per SPEC
	// §6.6.6. Nil today (no producer yet); a future multimodal enrichment
	// provider will populate it so the backend can attach page renders to the
	// LLM context. Declaring it now adds the seam with no behavior change.
	PageImages []BlobRef
}

// EnrichResult is the minimal output of a single Enrich call per SPEC §6.3.
// Summary is the generated bottom-up summary; Provenance records the algorithm
// (and model/prompt) that produced it for §4.1.1 auditability.
//
// YAGNI: embeddings and concept-extraction outputs are deferred — §6.3 names
// them but they are produced by separate algorithm-shipping drops (DROP_29+),
// not by this contract. This struct stays minimal until a concrete consumer
// needs more; adding speculative fields now would violate the smallest-concrete
// -design rule (SPEC §1.1.5).
type EnrichResult struct {
	// Summary is the LLM-generated or structurally-derived bottom-up summary
	// for the enriched node(s).
	Summary string

	// Provenance identifies the algorithm that produced this result, in the
	// "<algo-name>@<model-id>@<prompt-version>" form per §4.1.1.
	Provenance string
}

// EnrichmentPort is the provider-agnostic enrichment backend contract per SPEC
// §6.3. The ready-queue scheduler (§7.1, internal/enrich) calls this port and
// NEVER an LLM SDK directly — the concrete token-free MCP-sampling provider,
// the fantasy-client provider, or any test double all satisfy this interface.
// This is the hexagonal seam (§1.1.5) between the scheduler and the enrichment
// backend.
type EnrichmentPort interface {
	// Available is a fail-loud capability probe (§1.1.20 single-shot enrichment
	// client). It returns a non-nil error when no enrichment backend is wired,
	// letting callers refuse loudly rather than silently producing empty
	// summaries. The scheduler calls Available before dispatching any unit and
	// aborts the whole cascade if it errors — enrichment with no backend is a
	// fail-loud condition, never a silent no-op.
	Available(ctx context.Context) error

	// Enrich produces the bottom-up summary for one enrichment unit (a single
	// node, or a collapsed SCC of cycle members per §6.3). It is provider-
	// agnostic: the implementation owns the LLM/sampling call. The context is
	// honored for cancellation per §1.1.17. A non-nil error fails that unit and
	// (via the scheduler's errgroup) cancels the cascade.
	Enrich(ctx context.Context, nc NodeContext) (EnrichResult, error)
}
