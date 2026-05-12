package scope

import (
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// TraversalScopeArtifact identifies the artifact-scoped traversal mode and
// holds the literal wire value "artifact". The MCP layer accepts this string
// verbatim on the traversal_scope parameter; do not rename without coordinated
// migration of the published tool schemas. Value is byte-for-byte identical to
// the lowercase traversalScopeArtifact constant in internal/cli/mcp_tools.go
// that this declaration extracts.
const TraversalScopeArtifact = "artifact"

// TraversalScopeGlobal identifies the global-scoped traversal mode and holds
// the literal wire value "global". The MCP layer accepts this string verbatim
// on the traversal_scope parameter; do not rename without coordinated
// migration of the published tool schemas. Value is byte-for-byte identical to
// the lowercase traversalScopeGlobal constant in internal/cli/mcp_tools.go
// that this declaration extracts.
const TraversalScopeGlobal = "global"

// TraversalScopeSource identifies the source-scoped traversal mode and holds
// the literal wire value "source". The MCP layer accepts this string verbatim
// on the traversal_scope parameter; do not rename without coordinated
// migration of the published tool schemas. Value is byte-for-byte identical to
// the lowercase traversalScopeSource constant in internal/cli/mcp_tools.go
// that this declaration extracts.
const TraversalScopeSource = "source"

// NormalizeTraversalScope canonicalizes a free-form traversal-scope string to
// one of TraversalScopeArtifact / TraversalScopeGlobal / TraversalScopeSource.
// The input is lowercased and trimmed of surrounding whitespace; empty input
// (or whitespace-only input) returns the caller-supplied fallback; input that
// matches one of the three canonical constants is returned as-is; any other
// input returns the fallback. Behavior is byte-for-byte identical to the
// lowercase normalizeTraversalScope helper in internal/cli/mcp_tools.go that
// this function extracts.
func NormalizeTraversalScope(value string, fallback string) string {
	value = strings.ToLower(strings.TrimSpace(value))
	if value == "" {
		return fallback
	}
	switch value {
	case TraversalScopeArtifact, TraversalScopeSource, TraversalScopeGlobal:
		return value
	default:
		return fallback
	}
}

// TraversalFilter returns the DQL edge-expansion filter expression for
// refs/nav helpers under one of the three traversal scopes. Behavior is
// byte-for-byte identical to the lowercase traversalFilter helper in
// internal/cli/mcp_queries.go that this function extracts:
//
//   - Source scope: joins SourceScopeFilter(sourceID) + RepoBranchFilter(repoRef) +
//     SnapshotVersionFilter(snapshot) via JoinFilterClauses. When the join is
//     empty (no source ID, no branch, and no snapshot — see note below), the
//     function falls back to RootNodeFilter(repoRef, snapshot).
//   - Global scope: returns SnapshotVersionFilter(snapshot) only — neither the
//     repoRef nor the sourceID participates.
//   - Artifact (default) scope: returns RootNodeFilter(repoRef, snapshot).
//
// SnapshotVersionFilter always returns a non-empty clause (falling back to
// LatestVersionFilter for non-positive snapshots), so in practice the
// source-scope fallback to RootNodeFilter is unreachable; it is preserved here
// to remain byte-for-byte identical to the source.
func TraversalFilter(scope string, repoRef core.ArtifactRef, sourceID string, snapshot int64) string {
	switch NormalizeTraversalScope(scope, TraversalScopeArtifact) {
	case TraversalScopeSource:
		filter := JoinFilterClauses(SourceScopeFilter(sourceID), RepoBranchFilter(repoRef), SnapshotVersionFilter(snapshot))
		if strings.TrimSpace(filter) == "" {
			return RootNodeFilter(repoRef, snapshot)
		}
		return filter
	case TraversalScopeGlobal:
		return SnapshotVersionFilter(snapshot)
	default:
		return RootNodeFilter(repoRef, snapshot)
	}
}

// NavTraversalFilter returns the DQL edge-expansion filter expression for
// graph-navigation helpers. The implementation is byte-for-byte identical to
// TraversalFilter — the two helpers exist as distinct named exports because
// the underlying CLI source carries the same duplication (traversalFilter and
// navTraversalFilter), and a future divergence (e.g. nav adopting a different
// fallback) needs a separate symbol to attach the change to. Until that
// divergence ships, both functions return identical strings for identical
// inputs.
func NavTraversalFilter(scope string, repoRef core.ArtifactRef, sourceID string, snapshot int64) string {
	switch NormalizeTraversalScope(scope, TraversalScopeArtifact) {
	case TraversalScopeSource:
		filter := JoinFilterClauses(SourceScopeFilter(sourceID), RepoBranchFilter(repoRef), SnapshotVersionFilter(snapshot))
		if strings.TrimSpace(filter) == "" {
			return RootNodeFilter(repoRef, snapshot)
		}
		return filter
	case TraversalScopeGlobal:
		return SnapshotVersionFilter(snapshot)
	default:
		return RootNodeFilter(repoRef, snapshot)
	}
}

// InboundPackageTraversalFilter returns the refs.find edge filter for reverse
// package lookups under one of the three traversal scopes. Behavior is
// byte-for-byte identical to the lowercase inboundPackageTraversalFilter
// helper in internal/cli/mcp_queries.go that this function extracts:
//
//   - Source scope: joins SourceScopeFilter(sourceID) + RepoBranchFilter(repoRef) +
//     SnapshotVersionFilter(snapshot) via JoinFilterClauses, WITHOUT a
//     RootNodeFilter fallback when the join is empty.
//   - Global scope: returns SnapshotVersionFilter(snapshot) only.
//   - Artifact (default) scope: returns JoinFilterClauses(RepoScopeFilter(repoRef),
//     SnapshotVersionFilter(snapshot)). NOTE: this is NOT RootNodeFilter — the
//     two formulas happen to be equal today because RootNodeFilter is defined
//     as exactly that join, but the inbound assembler spells the join out
//     directly. A future RootNodeFilter change must not silently affect
//     inbound package lookups.
func InboundPackageTraversalFilter(scope string, repoRef core.ArtifactRef, sourceID string, snapshot int64) string {
	switch NormalizeTraversalScope(scope, TraversalScopeArtifact) {
	case TraversalScopeSource:
		return JoinFilterClauses(SourceScopeFilter(sourceID), RepoBranchFilter(repoRef), SnapshotVersionFilter(snapshot))
	case TraversalScopeGlobal:
		return SnapshotVersionFilter(snapshot)
	default:
		return JoinFilterClauses(RepoScopeFilter(repoRef), SnapshotVersionFilter(snapshot))
	}
}
