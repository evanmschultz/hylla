package scope

import (
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// OpenVersionEnd is the sentinel used for open version ranges. It evaluates
// to math.MaxInt64 (^uint64(0) >> 1 yields the maximum positive int64); the
// ingest pipeline writes this value into snapshot_end / version_end whenever a
// node has not yet been closed at a later snapshot. Behavior is byte-for-byte
// identical to the lowercase openVersionEnd constant in
// internal/cli/mcp_queries.go that this declaration extracts.
const OpenVersionEnd = int64(^uint64(0) >> 1)

// JoinFilterClauses joins the non-empty clauses with " AND ". Each clause is
// trimmed of surrounding whitespace; trimmed-empty clauses are dropped before
// joining. Returns "" when no clause survives the trim/drop pass. Behavior is
// byte-for-byte identical to the lowercase joinFilterClauses helper in
// internal/cli/mcp_queries.go that this function extracts.
func JoinFilterClauses(clauses ...string) string {
	clean := make([]string, 0, len(clauses))
	for _, clause := range clauses {
		clause = strings.TrimSpace(clause)
		if clause == "" {
			continue
		}
		clean = append(clean, clause)
	}
	return strings.Join(clean, " AND ")
}

// RepoBranchFilter returns the eq(branch, ...) DQL clause when ref.Branch is
// non-empty after trimming, or "" otherwise. The branch value is rendered with
// the %q verb so embedded quotes / backslashes are properly escaped. Behavior
// is byte-for-byte identical to the lowercase repoBranchFilter helper in
// internal/cli/mcp_queries.go that this function extracts.
func RepoBranchFilter(ref core.ArtifactRef) string {
	branch := strings.TrimSpace(ref.Branch)
	if branch == "" {
		return ""
	}
	return fmt.Sprintf("eq(branch, %q)", branch)
}

// SourceScopeFilter returns the eq(source_id, ...) DQL clause when sourceID
// is non-empty after trimming, or "" otherwise. Behavior is byte-for-byte
// identical to the lowercase sourceScopeFilter helper in
// internal/cli/mcp_queries.go that this function extracts.
func SourceScopeFilter(sourceID string) string {
	sourceID = strings.TrimSpace(sourceID)
	if sourceID == "" {
		return ""
	}
	return fmt.Sprintf("eq(source_id, %q)", sourceID)
}

// RepoRefValue returns the canonical artifact_ref value used for storage
// filters. It delegates to core.ArtifactRef.String() and trims surrounding
// whitespace. Behavior is byte-for-byte identical to the lowercase
// repoRefValue helper in internal/cli/mcp_queries.go that this function
// extracts.
func RepoRefValue(ref core.ArtifactRef) string {
	return strings.TrimSpace(ref.String())
}

// RepoScopeFilter returns the repo+branch DQL scope filter expression. It
// joins eq(artifact_ref, %q) with RepoBranchFilter(ref) via JoinFilterClauses;
// when ref.Branch is empty only the artifact_ref clause remains. Behavior is
// byte-for-byte identical to the lowercase repoScopeFilter helper in
// internal/cli/mcp_queries.go that this function extracts.
func RepoScopeFilter(ref core.ArtifactRef) string {
	return JoinFilterClauses(
		fmt.Sprintf("eq(artifact_ref, %q)", RepoRefValue(ref)),
		RepoBranchFilter(ref),
	)
}

// LatestVersionFilter returns the DQL filter expression for open snapshot_end
// nodes.
//
// Legacy rows may still only carry version_* intervals, so overview / search /
// traversal queries keep a compatibility fallback until the database is fully
// rebuilt: rows whose snapshot_end equals OpenVersionEnd match the primary
// arm; rows that lack snapshot_end and whose version_end equals OpenVersionEnd
// match the fallback arm. Behavior is byte-for-byte identical to the
// lowercase latestVersionFilter helper in internal/cli/mcp_queries.go that
// this function extracts.
func LatestVersionFilter() string {
	return fmt.Sprintf("(eq(snapshot_end, %d) OR (NOT has(snapshot_end) AND eq(version_end, %d)))", OpenVersionEnd, OpenVersionEnd)
}

// SnapshotVersionFilter returns the DQL filter expression scoped to one
// active snapshot. When snapshot is non-positive (zero or negative) it falls
// back to LatestVersionFilter() so callers can pass an unset/zero snapshot to
// mean "latest". Otherwise it returns the bidirectional snapshot_start /
// snapshot_end interval clause with the version_start / version_end legacy
// fallback. Behavior is byte-for-byte identical to the lowercase
// snapshotVersionFilter helper in internal/cli/mcp_queries.go that this
// function extracts.
func SnapshotVersionFilter(snapshot int64) string {
	if snapshot <= 0 {
		return LatestVersionFilter()
	}
	return fmt.Sprintf("((le(snapshot_start, %d) AND ge(snapshot_end, %d)) OR (NOT has(snapshot_start) AND le(version_start, %d) AND ge(version_end, %d)))", snapshot, snapshot, snapshot, snapshot)
}

// RootNodeFilter returns the root-node lookup DQL filter for scoped traversal
// tools. It joins RepoScopeFilter(ref) with SnapshotVersionFilter(snapshot)
// via JoinFilterClauses, producing a clause that scopes the lookup to one
// artifact ref + branch + active snapshot. Behavior is byte-for-byte
// identical to the lowercase rootNodeFilter helper in
// internal/cli/mcp_queries.go that this function extracts.
func RootNodeFilter(ref core.ArtifactRef, snapshot int64) string {
	return JoinFilterClauses(RepoScopeFilter(ref), SnapshotVersionFilter(snapshot))
}
