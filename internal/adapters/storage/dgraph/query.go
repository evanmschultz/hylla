// Package dgraph — query.go declares the read surface of the DGraph
// StoragePort implementation: ReadNode (single-node lookup) and QueryNodes
// (artifact-scoped collection query with optional kind/limit/cursor).
//
// Both methods MUST call checkOpen() as their FIRST executable line per the
// closed-flag contract documented in client.go (drop_011 droplet 11_1 +
// CE-3 absorption). Both methods apply server-side scope filtering:
//
//   - ReadNode filters by artifact_id, branch, node_id, and
//     version_end == core.OpenVersionEnd (current row only). On miss it
//     returns ports.ErrArtifactNotFound (SPEC §2.10 fail-loud: never
//     nil-with-zero-value on a lookup miss).
//   - QueryNodes filters by eq(artifact_id, $aid) AND eq(branch, $br)
//     server-side per SPEC §3.1.1 foundation-key + CE-4 absorption directive
//     plus version_end clamp and optional kind/limit/cursor. Empty
//     ArtifactID is a validation error per [[fail-loud-always]] — no
//     silent coercion to a project-wide scan.
//
// The decode helpers (jsonToNode, parseCursor, encodeCursor) are kept
// package-private and pure so unit tests can exercise the construction
// path without a live DGraph (the live cross-scope assertion is covered
// by droplet 11_6 integration tests; here we lock the DQL shape by
// construction so server-side enforcement is guaranteed before any
// container ever runs).
//
// Authoritative source: SPEC §2.10 (StoragePort), §3.1.1 (ArtifactRef
// foundation key), §3.1.2 (version_start/version_end), §4.1 (predicates),
// §4.7 (storage shape).
package dgraph

import (
	"context"
	"encoding/json"
	"fmt"
	"strconv"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// defaultQueryLimit caps QueryNodes when the caller passes Limit <= 0. Picked
// as a conservative default that exercises pagination without exhausting
// memory on a large artifact; callers that want all rows must page via
// cursor.
const defaultQueryLimit = 100

// ReadNode fetches a single current-version node from the store. Server-side
// filters: artifact_id, branch, node_id, and version_end == core.OpenVersionEnd
// (current row only) per SPEC §3.1.2. Returns ports.ErrArtifactNotFound when
// the node is absent (SPEC §2.10 fail-loud: never nil-with-zero on a miss).
//
// The first executable line is the checkOpen guard per AC A2; validation runs
// only on an open adapter so callers always observe errClosed first on a
// post-Close call.
func (a *Adapter) ReadNode(ctx context.Context, ref core.ArtifactRef, id string) (ports.Node, error) {
	if err := a.checkOpen(); err != nil {
		return ports.Node{}, err
	}
	if ref.ArtifactID == "" {
		return ports.Node{}, fmt.Errorf("dgraph: ReadNode: ArtifactID must be non-empty")
	}
	if ref.Branch == "" {
		return ports.Node{}, fmt.Errorf("dgraph: ReadNode: Branch must be non-empty")
	}
	if id == "" {
		return ports.Node{}, fmt.Errorf("dgraph: ReadNode: id must be non-empty")
	}
	// Nil-client guard — symmetric with WriteEdge / DeleteArtifact per the
	// QA-falsification CE-1 finding (2026-05-22). A zero-value *Adapter{}
	// constructed via struct literal (test paths, lifecycle bugs) passes
	// checkOpen but has a.client == nil; without this guard the next line's
	// a.client.NewReadOnlyTxn() panics rather than failing loud.
	if a.client == nil {
		return ports.Node{}, fmt.Errorf("dgraph: ReadNode: %w", errClientNotInitialized)
	}

	const dql = `
query readNode($aid: string, $br: string, $nid: string, $vend: int) {
  rows(func: eq(artifact_id, $aid)) @filter(eq(branch, $br) AND eq(node_id, $nid) AND eq(version_end, $vend)) {
    artifact_id
    branch
    node_id
    kind
    version_start
    version_end
    summary
    content
    docstring
    language
    enrichment_algo_provenance
    enrichment_algo_version
    enrichment_status
    enrichment_review_due
    created_at
    updated_at
    package_import_path
    language_id
    start_byte
    end_byte
    start_line
    end_line
    start_col
    end_col
    file_path
    region_hash
    file_raw_hash
    file_norm_hash
    signature
    visibility
    heading_level
    page_index
    raw_blob
    page_image
    slug
    domain
    doi
    publication_year
    dep_name
    dep_version
    dep_surface
    dep_ecosystem
  }
}`
	vars := map[string]string{
		"$aid":  ref.ArtifactID,
		"$br":   ref.Branch,
		"$nid":  id,
		"$vend": strconv.FormatInt(core.OpenVersionEnd, 10),
	}

	txn := a.client.NewReadOnlyTxn()
	defer txn.Discard(ctx)

	resp, err := txn.QueryWithVars(ctx, dql, vars)
	if err != nil {
		return ports.Node{}, fmt.Errorf("dgraph: ReadNode: query: %w", err)
	}

	var envelope struct {
		Rows []jsonRow `json:"rows"`
	}
	if err := json.Unmarshal(resp.Json, &envelope); err != nil {
		return ports.Node{}, fmt.Errorf("dgraph: ReadNode: decode: %w", err)
	}
	if len(envelope.Rows) == 0 {
		return ports.Node{}, ports.ErrArtifactNotFound
	}
	node := jsonToNode(envelope.Rows[0])
	if err := applyBlobRefs(&node, envelope.Rows[0]); err != nil {
		return ports.Node{}, fmt.Errorf("dgraph: ReadNode: decode blob refs: %w", err)
	}
	return node, nil
}

// QueryNodes returns the artifact-scoped current-version nodes matching the
// optional kind / limit / cursor criteria. The server-side scope filter
// eq(artifact_id, $aid) AND eq(branch, $br) is built into the DQL via
// buildQueryNodesDQL per SPEC §3.1.1 + CE-4 absorption — never client-side.
//
// Empty q.ArtifactRef.ArtifactID is a validation error per
// [[fail-loud-always]] — there is no silent coercion to a project-wide scan.
// Empty q.ArtifactRef.Branch is permitted (matches stored empty-branch rows).
//
// The first executable line is the checkOpen guard per AC A3.
func (a *Adapter) QueryNodes(ctx context.Context, q ports.NodeQuery) ([]ports.Node, error) {
	if err := a.checkOpen(); err != nil {
		return nil, err
	}
	if q.ArtifactRef.ArtifactID == "" {
		return nil, fmt.Errorf("dgraph: QueryNodes: ArtifactRef.ArtifactID must be non-empty")
	}
	// Validate cursor up-front so a garbage cursor surfaces as a clean
	// validation error rather than a deeper decode failure.
	if _, err := parseCursor(q.Cursor); err != nil {
		return nil, fmt.Errorf("dgraph: QueryNodes: cursor: %w", err)
	}
	// Nil-client guard — symmetric with ReadNode + WriteEdge / DeleteArtifact
	// per the QA-falsification CE-1 finding (2026-05-22). A zero-value
	// *Adapter{} passes checkOpen but has a.client == nil; without this guard
	// the next line's a.client.NewReadOnlyTxn() panics rather than failing
	// loud.
	if a.client == nil {
		return nil, fmt.Errorf("dgraph: QueryNodes: %w", errClientNotInitialized)
	}

	dql, vars := buildQueryNodesDQL(q)

	txn := a.client.NewReadOnlyTxn()
	defer txn.Discard(ctx)

	resp, err := txn.QueryWithVars(ctx, dql, vars)
	if err != nil {
		return nil, fmt.Errorf("dgraph: QueryNodes: query: %w", err)
	}

	var envelope struct {
		Rows []jsonRow `json:"rows"`
	}
	if err := json.Unmarshal(resp.Json, &envelope); err != nil {
		return nil, fmt.Errorf("dgraph: QueryNodes: decode: %w", err)
	}

	out := make([]ports.Node, 0, len(envelope.Rows))
	for _, r := range envelope.Rows {
		node := jsonToNode(r)
		if err := applyBlobRefs(&node, r); err != nil {
			return nil, fmt.Errorf("dgraph: QueryNodes: decode blob refs for node %s: %w", r.NodeID, err)
		}
		out = append(out, node)
	}
	return out, nil
}

// applyBlobRefs decodes the JSON-string blob predicates from a jsonRow onto the
// reconstructed node: raw_blob → NodeCore.RawBlob (universal), and page_image /
// page_index → DocNodeExt fields when the node is a doc.* node. Kept separate
// from jsonToNode (which stays infallible for its existing unit tests) because
// a malformed stored ref is a fail-loud decode error per SPEC §6.6.6. The
// page-image / page-index decode applies only when DocExt is populated — a
// non-doc node never carries a page image.
func applyBlobRefs(n *ports.Node, r jsonRow) error {
	raw, err := decodeBlobRef(r.RawBlob)
	if err != nil {
		return fmt.Errorf("raw_blob: %w", err)
	}
	n.Core.RawBlob = raw

	if n.DocExt != nil {
		pageImg, err := decodeBlobRef(r.PageImage)
		if err != nil {
			return fmt.Errorf("page_image: %w", err)
		}
		n.DocExt.PageImage = pageImg
		n.DocExt.PageIndex = r.PageIndex
	}
	return nil
}

// QueryEdges returns the artifact-scoped current-version edges (edge_version_end
// == core.OpenVersionEnd) matching the optional source / target / relation /
// limit / cursor criteria. The server-side scope filter eq(artifact_id, $aid)
// AND eq(branch, $br) AND type(Edge) is built into the DQL via
// buildQueryEdgesDQL per SPEC §3.1.1 + §4.1 — never client-side. Symmetric with
// QueryNodes.
//
// Empty q.ArtifactRef.ArtifactID is a validation error per
// [[fail-loud-always]] — there is no silent coercion to a project-wide scan.
// Empty q.ArtifactRef.Branch is permitted (matches stored empty-branch rows).
//
// The first executable line is the checkOpen guard, mirroring QueryNodes.
func (a *Adapter) QueryEdges(ctx context.Context, q ports.EdgeQuery) ([]ports.Edge, error) {
	if err := a.checkOpen(); err != nil {
		return nil, err
	}
	if q.ArtifactRef.ArtifactID == "" {
		return nil, fmt.Errorf("dgraph: QueryEdges: ArtifactRef.ArtifactID must be non-empty")
	}
	if _, err := parseCursor(q.Cursor); err != nil {
		return nil, fmt.Errorf("dgraph: QueryEdges: cursor: %w", err)
	}
	// Nil-client guard — symmetric with QueryNodes / ReadNode per the
	// QA-falsification CE-1 finding (2026-05-22). A zero-value *Adapter{}
	// passes checkOpen but has a.client == nil; without this guard the next
	// line's a.client.NewReadOnlyTxn() panics rather than failing loud.
	if a.client == nil {
		return nil, fmt.Errorf("dgraph: QueryEdges: %w", errClientNotInitialized)
	}

	dql, vars := buildQueryEdgesDQL(q)

	txn := a.client.NewReadOnlyTxn()
	defer txn.Discard(ctx)

	resp, err := txn.QueryWithVars(ctx, dql, vars)
	if err != nil {
		return nil, fmt.Errorf("dgraph: QueryEdges: query: %w", err)
	}

	var envelope struct {
		Rows []jsonEdgeRow `json:"rows"`
	}
	if err := json.Unmarshal(resp.Json, &envelope); err != nil {
		return nil, fmt.Errorf("dgraph: QueryEdges: decode: %w", err)
	}

	out := make([]ports.Edge, 0, len(envelope.Rows))
	for _, r := range envelope.Rows {
		edge, err := jsonToEdge(r)
		if err != nil {
			return nil, fmt.Errorf("dgraph: QueryEdges: decode edge %s->%s: %w", r.SourceNodeID, r.TargetNodeID, err)
		}
		out = append(out, edge)
	}
	return out, nil
}

// ListArtifacts returns the distinct (artifact_id, branch) refs that have at
// least one CURRENT Node row in the store — the discovery primitive behind the
// FE artifact picker (SPEC §6.6.6). It is intentionally UNSCOPED (no
// ArtifactRef input): the caller does not know the refs in advance. The DQL
// groups Node rows by (artifact_id, branch) so the result is the distinct set;
// an artifact with no nodes does not appear.
//
// The first executable line is the checkOpen guard, mirroring QueryNodes. An
// empty store returns an empty (non-nil) slice and nil error.
func (a *Adapter) ListArtifacts(ctx context.Context) ([]core.ArtifactRef, error) {
	if err := a.checkOpen(); err != nil {
		return nil, err
	}
	// Nil-client guard — symmetric with QueryNodes / ReadNode. A zero-value
	// *Adapter{} passes checkOpen but has a.client == nil; without this guard
	// the NewReadOnlyTxn call panics rather than failing loud.
	if a.client == nil {
		return nil, fmt.Errorf("dgraph: ListArtifacts: %w", errClientNotInitialized)
	}

	txn := a.client.NewReadOnlyTxn()
	defer txn.Discard(ctx)

	resp, err := txn.QueryWithVars(ctx, listArtifactsDQL(), nil)
	if err != nil {
		return nil, fmt.Errorf("dgraph: ListArtifacts: query: %w", err)
	}

	var envelope struct {
		Rows []struct {
			ArtifactID string `json:"artifact_id"`
			Branch     string `json:"branch"`
		} `json:"rows"`
	}
	if len(resp.Json) > 0 {
		if err := json.Unmarshal(resp.Json, &envelope); err != nil {
			return nil, fmt.Errorf("dgraph: ListArtifacts: decode: %w", err)
		}
	}

	seen := make(map[core.ArtifactRef]struct{})
	out := make([]core.ArtifactRef, 0, len(envelope.Rows))
	for _, r := range envelope.Rows {
		ref := core.ArtifactRef{ArtifactID: r.ArtifactID, Branch: r.Branch}
		if _, ok := seen[ref]; ok {
			continue
		}
		seen[ref] = struct{}{}
		out = append(out, ref)
	}
	return out, nil
}

// listArtifactsDQL builds the unscoped distinct-artifact query. Every CURRENT
// Node row (version_end == OpenVersionEnd) is selected with only its
// artifact_id + branch; ListArtifacts dedups them into the distinct ref set.
// The version_end clamp keeps superseded historical rows from inflating the
// list. Pure (no client) so the shape is unit-testable without a live server.
func listArtifactsDQL() string {
	return fmt.Sprintf(`{
  rows(func: type(Node)) @filter(eq(version_end, %d)) {
    artifact_id
    branch
  }
}`, core.OpenVersionEnd)
}

// buildQueryEdgesDQL constructs the DQL query + variable bindings for
// QueryEdges. Returns the DQL body and a map suitable for QueryWithVars.
//
// Invariants (locked by query_test.go), mirroring buildQueryNodesDQL:
//
//   - eq(artifact_id, $aid) AND eq(branch, $br) AND type(Edge) ALWAYS present —
//     the scope-gate filter from SPEC §3.1.1 + the Edge type guard are not
//     optional. Empty branch binds to the empty string literal.
//   - eq(edge_version_end, <OpenVersionEnd>) ALWAYS present — historical edge
//     rows never bleed into a default-scoped query.
//   - eq(source_node_id, $src) present iff q.SourceNodeID != "".
//   - eq(target_node_id, $tgt) present iff q.TargetNodeID != "".
//   - eq(relation_kind, $rel) present iff q.RelationKind != "".
//   - first: <Limit-or-default> always present, default 100.
//   - offset: <parsed cursor> present iff cursor parses to > 0.
//
// The helper is pure so tests assert the DQL shape without a live server.
func buildQueryEdgesDQL(q ports.EdgeQuery) (string, map[string]string) {
	vars := map[string]string{
		"$aid": q.ArtifactRef.ArtifactID,
		"$br":  q.ArtifactRef.Branch,
	}

	filters := []string{
		"eq(branch, $br)",
		fmt.Sprintf("eq(edge_version_end, %d)", core.OpenVersionEnd),
		"type(Edge)",
	}
	params := "$aid: string, $br: string"
	if q.SourceNodeID != "" {
		filters = append(filters, "eq(source_node_id, $src)")
		vars["$src"] = q.SourceNodeID
		params += ", $src: string"
	}
	if q.TargetNodeID != "" {
		filters = append(filters, "eq(target_node_id, $tgt)")
		vars["$tgt"] = q.TargetNodeID
		params += ", $tgt: string"
	}
	if q.RelationKind != "" {
		filters = append(filters, "eq(relation_kind, $rel)")
		vars["$rel"] = q.RelationKind
		params += ", $rel: string"
	}

	limit := q.Limit
	if limit <= 0 {
		limit = defaultQueryLimit
	}

	offset, _ := parseCursor(q.Cursor)
	pagination := fmt.Sprintf("first: %d", limit)
	if offset > 0 {
		pagination += fmt.Sprintf(", offset: %d", offset)
	}

	var b strings.Builder
	fmt.Fprintf(&b, "query queryEdges(%s) {\n", params)
	fmt.Fprintf(&b, "  rows(func: eq(artifact_id, $aid), %s) @filter(%s) {\n",
		pagination, strings.Join(filters, " AND "))
	b.WriteString("    artifact_id\n")
	b.WriteString("    branch\n")
	b.WriteString("    source_node_id\n")
	b.WriteString("    target_node_id\n")
	b.WriteString("    relation_kind\n")
	b.WriteString("    algo_provenance\n")
	b.WriteString("    algo_confidence\n")
	b.WriteString("    algo_metadata\n")
	b.WriteString("    edge_metadata\n")
	b.WriteString("    edge_version_start\n")
	b.WriteString("    edge_version_end\n")
	b.WriteString("    confidence_tier\n")
	b.WriteString("    edge_source_file\n")
	b.WriteString("    edge_source_region\n")
	b.WriteString("  }\n")
	b.WriteString("}\n")
	return b.String(), vars
}

// jsonEdgeRow is the wire shape of a single Edge row returned by the DGraph
// schema (schema.dql Edge type). Field tags align with the snake_case
// predicate names written by edgeToJSON so a WriteEdge round-trips cleanly
// through QueryEdges. The algo_metadata / edge_metadata predicates are stored
// as JSON-encoded strings (edgeToJSON.encodeMetadataString); jsonToEdge
// decodes them back into map[string]any.
type jsonEdgeRow struct {
	ArtifactID       string  `json:"artifact_id"`
	Branch           string  `json:"branch"`
	SourceNodeID     string  `json:"source_node_id"`
	TargetNodeID     string  `json:"target_node_id"`
	RelationKind     string  `json:"relation_kind"`
	AlgoProvenance   string  `json:"algo_provenance"`
	AlgoConfidence   float64 `json:"algo_confidence"`
	AlgoMetadata     string  `json:"algo_metadata"`
	EdgeMetadata     string  `json:"edge_metadata"`
	EdgeVersionStart int64   `json:"edge_version_start"`
	EdgeVersionEnd   int64   `json:"edge_version_end"`
	ConfidenceTier   string  `json:"confidence_tier"`
	EdgeSourceFile   string  `json:"edge_source_file"`
	EdgeSourceRegion string  `json:"edge_source_region"`
}

// jsonToEdge maps a single DGraph JSON edge row to a ports.Edge, the inverse of
// edgeToJSON. The algo_metadata / edge_metadata JSON-string predicates are
// decoded back into map[string]any; an empty string decodes to a nil map (the
// "absent" encoding per edgeToJSON AC A6). A malformed metadata string is a
// fail-loud error rather than a silently-dropped field.
func jsonToEdge(r jsonEdgeRow) (ports.Edge, error) {
	algoMeta, err := decodeMetadataString(r.AlgoMetadata)
	if err != nil {
		return ports.Edge{}, fmt.Errorf("algo_metadata: %w", err)
	}
	edgeMeta, err := decodeMetadataString(r.EdgeMetadata)
	if err != nil {
		return ports.Edge{}, fmt.Errorf("edge_metadata: %w", err)
	}
	return ports.Edge{
		SourceNodeID:   r.SourceNodeID,
		TargetNodeID:   r.TargetNodeID,
		RelationKind:   r.RelationKind,
		AlgoProvenance: r.AlgoProvenance,
		AlgoConfidence: r.AlgoConfidence,
		AlgoMetadata:   algoMeta,
		Metadata:       edgeMeta,
		ArtifactRef:    core.ArtifactRef{ArtifactID: r.ArtifactID, Branch: r.Branch},
		Version:        core.Version{Start: r.EdgeVersionStart, End: r.EdgeVersionEnd},
		ConfidenceTier: ports.ConfidenceTier(r.ConfidenceTier),
		Provenance: ports.EdgeProvenance{
			SourceFile:   r.EdgeSourceFile,
			SourceRegion: r.EdgeSourceRegion,
		},
	}, nil
}

// decodeMetadataString is the inverse of edge.go's encodeMetadataString: it
// parses a JSON-encoded metadata string back into a map[string]any. The empty
// string (the "absent" encoding) decodes to a nil map — NOT an empty non-nil
// map — so a round-tripped edge with no metadata equals the original DTO's nil
// map. A non-empty string that is not valid JSON is a fail-loud error.
func decodeMetadataString(s string) (map[string]any, error) {
	if s == "" {
		return nil, nil
	}
	var m map[string]any
	if err := json.Unmarshal([]byte(s), &m); err != nil {
		return nil, fmt.Errorf("decode metadata %q: %w", s, err)
	}
	return m, nil
}

// buildQueryNodesDQL constructs the DQL query + variable bindings for
// QueryNodes. Returns the DQL body and a map suitable for QueryWithVars.
//
// Invariants (locked by query_test.go):
//
//   - eq(artifact_id, $aid) AND eq(branch, $br) ALWAYS present — the
//     scope-gate filter from SPEC §3.1.1 is not optional. Empty branch
//     binds to the empty string literal.
//   - eq(version_end, <OpenVersionEnd>) ALWAYS present — historical rows
//     never bleed into a default-scoped query.
//   - eq(kind, $kind) present iff q.Kind != "".
//   - first: <Limit-or-default> always present, default 100.
//   - offset: <parsed cursor> present iff cursor parses to > 0.
//
// The helper is pure so tests assert the DQL shape without a live server.
func buildQueryNodesDQL(q ports.NodeQuery) (string, map[string]string) {
	vars := map[string]string{
		"$aid": q.ArtifactRef.ArtifactID,
		"$br":  q.ArtifactRef.Branch,
	}

	filters := []string{
		"eq(branch, $br)",
		fmt.Sprintf("eq(version_end, %d)", core.OpenVersionEnd),
	}
	if q.Kind != "" {
		filters = append(filters, "eq(kind, $kind)")
		vars["$kind"] = q.Kind
	}

	limit := q.Limit
	if limit <= 0 {
		limit = defaultQueryLimit
	}

	// parseCursor already ran in QueryNodes; we re-parse here so the
	// helper stays usable standalone in tests. Errors fall back to no
	// offset (the caller's QueryNodes path already rejected malformed
	// cursors before reaching this point).
	offset, _ := parseCursor(q.Cursor)

	pagination := fmt.Sprintf("first: %d", limit)
	if offset > 0 {
		pagination += fmt.Sprintf(", offset: %d", offset)
	}

	var b strings.Builder
	b.WriteString("query queryNodes($aid: string, $br: string")
	if q.Kind != "" {
		b.WriteString(", $kind: string")
	}
	b.WriteString(") {\n")
	fmt.Fprintf(&b, "  rows(func: eq(artifact_id, $aid), %s) @filter(%s) {\n",
		pagination, strings.Join(filters, " AND "))
	b.WriteString("    artifact_id\n")
	b.WriteString("    branch\n")
	b.WriteString("    node_id\n")
	b.WriteString("    kind\n")
	b.WriteString("    version_start\n")
	b.WriteString("    version_end\n")
	b.WriteString("    summary\n")
	b.WriteString("    content\n")
	b.WriteString("    docstring\n")
	b.WriteString("    language\n")
	b.WriteString("    enrichment_algo_provenance\n")
	b.WriteString("    enrichment_algo_version\n")
	b.WriteString("    enrichment_status\n")
	b.WriteString("    enrichment_review_due\n")
	b.WriteString("    created_at\n")
	b.WriteString("    updated_at\n")
	b.WriteString("    package_import_path\n")
	b.WriteString("    language_id\n")
	b.WriteString("    start_byte\n")
	b.WriteString("    end_byte\n")
	b.WriteString("    start_line\n")
	b.WriteString("    end_line\n")
	b.WriteString("    start_col\n")
	b.WriteString("    end_col\n")
	b.WriteString("    file_path\n")
	b.WriteString("    region_hash\n")
	b.WriteString("    file_raw_hash\n")
	b.WriteString("    file_norm_hash\n")
	b.WriteString("    signature\n")
	b.WriteString("    visibility\n")
	b.WriteString("    heading_level\n")
	b.WriteString("    page_index\n")
	b.WriteString("    raw_blob\n")
	b.WriteString("    page_image\n")
	b.WriteString("    slug\n")
	b.WriteString("    domain\n")
	b.WriteString("    doi\n")
	b.WriteString("    publication_year\n")
	b.WriteString("    dep_name\n")
	b.WriteString("    dep_version\n")
	b.WriteString("    dep_surface\n")
	b.WriteString("    dep_ecosystem\n")
	b.WriteString("  }\n")
	b.WriteString("}\n")
	return b.String(), vars
}

// parseCursor decodes the opaque pagination cursor in ports.NodeQuery.Cursor.
// The empty string parses to offset 0 (start from beginning) per the
// NodeQuery.Cursor docstring. Any other value MUST be the base-10 encoding
// of a non-negative integer offset; malformed input is a fail-loud error
// surfaced as a validation failure from QueryNodes (AC A10).
func parseCursor(c string) (int, error) {
	if c == "" {
		return 0, nil
	}
	n, err := strconv.Atoi(c)
	if err != nil {
		return 0, fmt.Errorf("invalid cursor %q: %w", c, err)
	}
	if n < 0 {
		return 0, fmt.Errorf("invalid cursor %q: negative offset", c)
	}
	return n, nil
}

// encodeCursor is the inverse of parseCursor — callers receive the opaque
// string from a prior QueryNodes response and pass it back on the next call
// without inspecting it themselves. The base-10 encoding is intentional: a
// future schema change (e.g. switching to UID-after pagination) can swap the
// representation without changing the caller-facing API.
func encodeCursor(offset int) string {
	return strconv.Itoa(offset)
}

// jsonRow is the wire shape of a single Node row returned by the DGraph
// schema declared in schema.dql. Fields match the schema's predicate names
// (snake_case) per the //go:embed contract; jsonToNode maps them to the
// ports.Node camelCase / extension-pointer shape.
type jsonRow struct {
	ArtifactID               string `json:"artifact_id"`
	Branch                   string `json:"branch"`
	NodeID                   string `json:"node_id"`
	Kind                     string `json:"kind"`
	VersionStart             int64  `json:"version_start"`
	VersionEnd               int64  `json:"version_end"`
	Summary                  string `json:"summary"`
	Content                  string `json:"content"`
	Docstring                string `json:"docstring"`
	Language                 string `json:"language"`
	EnrichmentAlgoProvenance string `json:"enrichment_algo_provenance"`
	EnrichmentAlgoVersion    string `json:"enrichment_algo_version"`
	EnrichmentStatus         string `json:"enrichment_status"`
	EnrichmentReviewDue      bool   `json:"enrichment_review_due"`
	CreatedAt                string `json:"created_at"`
	UpdatedAt                string `json:"updated_at"`

	// Locator and hash predicates (drop_020) — used to reconstruct
	// NodeCore.Position, NodeCore.FilePath, and hash fields.
	// Position fields are *int pointers to detect presence: when any pointer
	// is non-nil, a Position was stored and should be reconstructed as non-nil
	// (even if all-zero). When all six are nil, Position is nil.
	StartByte    *int   `json:"start_byte,omitempty"`
	EndByte      *int   `json:"end_byte,omitempty"`
	StartLine    *int   `json:"start_line,omitempty"`
	EndLine      *int   `json:"end_line,omitempty"`
	StartCol     *int   `json:"start_col,omitempty"`
	EndCol       *int   `json:"end_col,omitempty"`
	FilePath     string `json:"file_path,omitempty"`
	RegionHash   string `json:"region_hash,omitempty"`
	FileRawHash  string `json:"file_raw_hash,omitempty"`
	FileNormHash string `json:"file_norm_hash,omitempty"`

	// Extension predicates — populated based on the Kind prefix; jsonToNode
	// dispatches the right *Ext pointer on the resulting ports.Node.
	PackageImportPath string `json:"package_import_path,omitempty"`
	LanguageID        string `json:"language_id,omitempty"`
	Signature         string `json:"signature,omitempty"`
	Visibility        string `json:"visibility,omitempty"`
	HeadingLevel      int    `json:"heading_level,omitempty"`
	PageIndex         int    `json:"page_index,omitempty"`
	Slug              string `json:"slug,omitempty"`
	Domain            string `json:"domain,omitempty"`
	DOI               string `json:"doi,omitempty"`
	PublicationYear   int    `json:"publication_year,omitempty"`

	// dep.* extension predicates — populated for dep.* nodes; empty for all
	// other node families. Hydrated into DepExt by jsonToNode.
	DepName      string `json:"dep_name,omitempty"`
	DepVersion   string `json:"dep_version,omitempty"`
	DepSurface   string `json:"dep_surface,omitempty"`
	DepEcosystem string `json:"dep_ecosystem,omitempty"`

	// Content-addressed binary refs (SPEC §6.6.6) — JSON-encoded ports.BlobRef
	// strings; "" means absent. Decoded onto the node by applyBlobRefs at the
	// ReadNode / QueryNodes call sites (kept out of jsonToNode so that helper
	// stays infallible for its existing unit tests).
	RawBlob   string `json:"raw_blob,omitempty"`
	PageImage string `json:"page_image,omitempty"`
}

// derefIntOrZero safely dereferences an *int, returning 0 if the pointer is nil.
// Used by jsonToNode when reconstructing Position fields from pointers.
func derefIntOrZero(p *int) int {
	if p == nil {
		return 0
	}
	return *p
}

// jsonToNode maps a single DGraph JSON row to a ports.Node, dispatching the
// kind-prefix-matching *Ext pointer per SPEC §2.10 fail-loud invariants. The
// Kind prefix dispatch mirrors NodeCore.Validate exactly so a row produced
// by a WriteNode round-trips cleanly through ReadNode / QueryNodes.
//
// Position reconstruction (drop_020): a non-nil *core.Position is allocated
// and populated ONLY when at least one position field (start_byte, end_byte,
// start_line, end_line, start_col, end_col) is present in the row; otherwise
// Position remains nil. FilePath and hash fields are always set when present,
// independent of Position.
//
// Created / Updated timestamp parsing is intentionally NOT performed here:
// the DGraph @index(hour) datetime returns RFC3339 strings, and the rebuild
// has not yet committed to a single time.Time parse policy across all storage
// reads. The Core.CreatedAt / Core.UpdatedAt fields stay at the zero time.Time
// in this droplet's surface; later drops (the read-side service layer) will
// commit to RFC3339 parsing once the broader policy lands.
func jsonToNode(r jsonRow) ports.Node {
	n := ports.Node{
		Core: ports.NodeCore{
			ID:                       r.NodeID,
			ArtifactRef:              core.ArtifactRef{ArtifactID: r.ArtifactID, Branch: r.Branch},
			Version:                  core.Version{Start: r.VersionStart, End: r.VersionEnd},
			Kind:                     r.Kind,
			Summary:                  r.Summary,
			Content:                  r.Content,
			Docstring:                r.Docstring,
			Language:                 r.Language,
			EnrichmentAlgoProvenance: r.EnrichmentAlgoProvenance,
			EnrichmentAlgoVersion:    r.EnrichmentAlgoVersion,
			EnrichmentStatus:         r.EnrichmentStatus,
			EnrichmentReviewDue:      r.EnrichmentReviewDue,
			FilePath:                 r.FilePath,
			RegionHash:               r.RegionHash,
			FileRawHash:              r.FileRawHash,
			FileNormHash:             r.FileNormHash,
			// CreatedAt / UpdatedAt deferred; see helper doc above.
		},
	}

	// Reconstruct Position only if at least one of the six position pointers
	// is non-nil. This preserves the distinction between "no Position" (all
	// pointers nil) and "all-zero Position" (at least one pointer non-nil,
	// dereferenced as 0). Pointers are never partially set — either all six
	// are non-nil (when Position was written) or all six are nil.
	if r.StartByte != nil || r.EndByte != nil || r.StartLine != nil ||
		r.EndLine != nil || r.StartCol != nil || r.EndCol != nil {
		// Safely dereference each pointer, treating nil as 0.
		n.Core.Position = &core.Position{
			StartByte: derefIntOrZero(r.StartByte),
			EndByte:   derefIntOrZero(r.EndByte),
			StartLine: derefIntOrZero(r.StartLine),
			EndLine:   derefIntOrZero(r.EndLine),
			StartCol:  derefIntOrZero(r.StartCol),
			EndCol:    derefIntOrZero(r.EndCol),
		}
	}

	switch {
	case strings.HasPrefix(r.Kind, "code."):
		n.CodeExt = &ports.CodeNodeExt{
			PackageImportPath: r.PackageImportPath,
			LanguageID:        r.LanguageID,
			Signature:         r.Signature,
			Visibility:        r.Visibility,
		}
	case strings.HasPrefix(r.Kind, "doc."):
		n.DocExt = &ports.DocNodeExt{
			HeadingLevel: r.HeadingLevel,
		}
	case strings.HasPrefix(r.Kind, "concept."):
		n.ConceptExt = &ports.ConceptNodeExt{
			Slug:   r.Slug,
			Domain: r.Domain,
		}
	case strings.HasPrefix(r.Kind, "paper."):
		n.PaperExt = &ports.PaperNodeExt{
			DOI:             r.DOI,
			PublicationYear: r.PublicationYear,
		}
	case strings.HasPrefix(r.Kind, "dep."):
		// Hydrate dep.* extension predicates into DepExt so the round-trip
		// from WriteNode → ReadNode / QueryNodes is lossless for dep nodes.
		n.DepExt = &ports.DepNodeExt{
			Name:      r.DepName,
			Version:   r.DepVersion,
			Surface:   r.DepSurface,
			Ecosystem: r.DepEcosystem,
		}
	}
	return n
}
