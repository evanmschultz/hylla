package concept

import "github.com/evanmschultz/hylla/internal/core"

// CorpusRef is the single, reserved CORPUS scope every concept.* NODE is written
// to, regardless of which artifact expressed the concept. It is the mechanism
// behind cross-artifact concept identity (Q2, SPEC §4.10 slug-as-join-key,
// §1.1.18 immutability).
//
// The collapse rests on TWO adapter properties, not one:
//
//  1. WriteNode is an idempotent UPSERT keyed on the (artifact_id, branch,
//     node_id) triple. The adapter looks up any existing row for the triple and
//     binds its concrete uid onto the SetJson mutation, so a repeat write
//     UPDATES that row in place (a uid(v)-style in-place update) instead of
//     inserting a fresh blank node. node_id is the deterministic §6.9 slug, so
//     two artifacts expressing the SAME slug write the SAME triple and the
//     second write lands on the first's uid — the two writes COLLAPSE into ONE
//     physical "global" concept node.
//  2. CorpusVersion is FIXED (see below) so the second write is an
//     equal-version upsert, never a rewind the forward-only check would reject.
//
// The forward-only check ALONE does not collapse rows — without the uid-binding
// upsert a blank-node insert would still create a duplicate. No StoragePort
// method, no ports.Edge schema change, and no persistent registry query is
// needed: the corpus-scope uid-upsert write IS the global identity.
//
// The "expresses" EDGES, by contrast, stay in each artifact's OWN scope (the
// per-ingest ArtifactRef) with SourceNodeID = the corpus concept slug and
// TargetNodeID = the artifact's source node. So "what concepts does artifact A
// express?" is a normal scoped QueryEdges(A), and "what concepts unite A and B?"
// is the slug-set INTERSECTION of A's and B's expressed slugs (the §4.10 join).
//
// ArtifactID is deliberately a non-routable sentinel ("__corpus__") so it can
// never collide with a real artifact id (a module path, DOI, or curator slug per
// SPEC §3.1.1) and so NodeCore.Validate (which requires a non-empty ArtifactID)
// accepts the corpus concept rows.
var CorpusRef = core.ArtifactRef{ArtifactID: "__corpus__", Branch: "concepts"}

// CorpusVersion is the FIXED version window stamped on every concept.* node
// written to CorpusRef. It is fixed — never the per-ingest version — for a
// load-bearing reason: the storage adapter's enforceForwardOnly rejects a write
// whose version_start REWINDS an existing row for the (artifact_id, branch,
// node_id) triple. Two artifacts ingest at DIFFERENT versions; if a corpus
// concept node carried the per-ingest version, the lower-versioned ingest would
// be rejected as a rewind and the cross-artifact collapse would fail. Writing
// every corpus concept node at the SAME fixed Start makes the repeat write an
// equal-version idempotent upsert (Start == Start is not a rewind), so all
// artifacts agree and the collapse is automatic.
//
// Start is 1 (the same baseline ingestVersion the MCP ingest tool uses) and End
// is OpenVersionEnd so the corpus concept row reads as "still current". The
// concept SLUG already supplies cross-run/cross-artifact stability via the
// deterministic §6.9 slugify; CorpusVersion only has to be a single agreed value
// so the idempotent write never looks like a rewind.
var CorpusVersion = core.Version{Start: 1, End: core.OpenVersionEnd}
