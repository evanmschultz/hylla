// Tests for the traversal-scope constants, NormalizeTraversalScope, and the
// three traversal-filter assemblers in traversal.go.
//
// The behavior under test mirrors the lowercase originals in
// internal/cli/{mcp_tools.go, mcp_queries.go} that this package extracts:
//   - traversalScopeArtifact / traversalScopeGlobal / traversalScopeSource (consts)
//   - normalizeTraversalScope
//   - traversalFilter
//   - navTraversalFilter
//   - inboundPackageTraversalFilter
package scope

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestTraversalScopeConstants_Values_MatchesSource pins the three exported
// constants to the exact literal strings declared in the lowercase originals
// in internal/cli/mcp_tools.go. Future divergence would break wire-level
// compatibility with existing MCP clients that pass these strings verbatim.
func TestTraversalScopeConstants_Values_MatchesSource(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name string
		got  string
		want string
	}{
		{"TraversalScopeArtifact", TraversalScopeArtifact, "artifact"},
		{"TraversalScopeGlobal", TraversalScopeGlobal, "global"},
		{"TraversalScopeSource", TraversalScopeSource, "source"},
	}

	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if tc.got != tc.want {
				t.Fatalf("%s = %q; want %q", tc.name, tc.got, tc.want)
			}
		})
	}
}

// TestNormalizeTraversalScope_Variants_ReturnsExpected exercises
// NormalizeTraversalScope across empty input, valid scopes (mixed case +
// whitespace), and invalid input. The lowercase original lowercases and trims
// the input, returns fallback for empty, returns the value if it matches one
// of the three canonical scopes, otherwise returns fallback.
func TestNormalizeTraversalScope_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name     string
		value    string
		fallback string
		want     string
	}{
		{
			name:     "empty input returns fallback",
			value:    "",
			fallback: TraversalScopeArtifact,
			want:     TraversalScopeArtifact,
		},
		{
			name:     "whitespace-only input returns fallback",
			value:    "   \t\n  ",
			fallback: TraversalScopeGlobal,
			want:     TraversalScopeGlobal,
		},
		{
			name:     "exact artifact returns artifact",
			value:    "artifact",
			fallback: TraversalScopeGlobal,
			want:     TraversalScopeArtifact,
		},
		{
			name:     "exact global returns global",
			value:    "global",
			fallback: TraversalScopeArtifact,
			want:     TraversalScopeGlobal,
		},
		{
			name:     "exact source returns source",
			value:    "source",
			fallback: TraversalScopeArtifact,
			want:     TraversalScopeSource,
		},
		{
			name:     "uppercase ARTIFACT lowercased to artifact",
			value:    "ARTIFACT",
			fallback: TraversalScopeGlobal,
			want:     TraversalScopeArtifact,
		},
		{
			name:     "mixed-case GlObAl lowercased to global",
			value:    "GlObAl",
			fallback: TraversalScopeArtifact,
			want:     TraversalScopeGlobal,
		},
		{
			name:     "surrounding whitespace trimmed",
			value:    "  source  ",
			fallback: TraversalScopeArtifact,
			want:     TraversalScopeSource,
		},
		{
			name:     "invalid input returns fallback",
			value:    "local",
			fallback: TraversalScopeArtifact,
			want:     TraversalScopeArtifact,
		},
		{
			name:     "invalid input returns provided fallback (global)",
			value:    "everything",
			fallback: TraversalScopeGlobal,
			want:     TraversalScopeGlobal,
		},
		{
			name:     "partial match repository returns fallback",
			value:    "repository",
			fallback: TraversalScopeSource,
			want:     TraversalScopeSource,
		},
	}

	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := NormalizeTraversalScope(tc.value, tc.fallback)
			if got != tc.want {
				t.Fatalf("NormalizeTraversalScope(%q, %q) = %q; want %q", tc.value, tc.fallback, got, tc.want)
			}
		})
	}
}

// TestTraversalFilter_Variants_ReturnsExpected exercises TraversalFilter across
// the three scopes for several (repoRef, sourceID, snapshot) combinations. The
// lowercase original (traversalFilter in internal/cli/mcp_queries.go):
//   - Source scope: joins SourceScopeFilter + RepoBranchFilter +
//     SnapshotVersionFilter; if the joined clause is empty, falls back to
//     RootNodeFilter(repoRef, snapshot).
//   - Global scope: returns SnapshotVersionFilter(snapshot) only.
//   - Artifact / default scope: returns RootNodeFilter(repoRef, snapshot).
func TestTraversalFilter_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	refBare := core.ArtifactRef{ArtifactID: "github.com/example/repo"}
	refBranch := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}

	tests := []struct {
		name     string
		scope    string
		repoRef  core.ArtifactRef
		sourceID string
		snapshot int64
		want     string
	}{
		{
			name:     "artifact scope bare ref latest falls back to RootNodeFilter",
			scope:    TraversalScopeArtifact,
			repoRef:  refBare,
			sourceID: "",
			snapshot: 0,
			want:     RootNodeFilter(refBare, 0),
		},
		{
			name:     "artifact scope branched ref positive snapshot falls back to RootNodeFilter",
			scope:    TraversalScopeArtifact,
			repoRef:  refBranch,
			sourceID: "",
			snapshot: 7,
			want:     RootNodeFilter(refBranch, 7),
		},
		{
			name:     "empty scope defaults to artifact",
			scope:    "",
			repoRef:  refBranch,
			sourceID: "",
			snapshot: 7,
			want:     RootNodeFilter(refBranch, 7),
		},
		{
			name:     "unknown scope falls back to artifact",
			scope:    "weird",
			repoRef:  refBranch,
			sourceID: "anything",
			snapshot: 7,
			want:     RootNodeFilter(refBranch, 7),
		},
		{
			name:     "global scope returns SnapshotVersionFilter only",
			scope:    TraversalScopeGlobal,
			repoRef:  refBranch,
			sourceID: "ignored",
			snapshot: 5,
			want:     SnapshotVersionFilter(5),
		},
		{
			name:     "global scope zero snapshot returns LatestVersionFilter",
			scope:    TraversalScopeGlobal,
			repoRef:  refBranch,
			sourceID: "ignored",
			snapshot: 0,
			want:     SnapshotVersionFilter(0),
		},
		{
			name:     "source scope populated sourceID joins source+branch+snapshot",
			scope:    TraversalScopeSource,
			repoRef:  refBranch,
			sourceID: "src-1",
			snapshot: 7,
			want:     JoinFilterClauses(SourceScopeFilter("src-1"), RepoBranchFilter(refBranch), SnapshotVersionFilter(7)),
		},
		{
			name:     "source scope bare ref populated sourceID skips branch clause",
			scope:    TraversalScopeSource,
			repoRef:  refBare,
			sourceID: "src-1",
			snapshot: 7,
			want:     JoinFilterClauses(SourceScopeFilter("src-1"), RepoBranchFilter(refBare), SnapshotVersionFilter(7)),
		},
		{
			name:     "source scope empty everything falls back to RootNodeFilter",
			scope:    TraversalScopeSource,
			repoRef:  core.ArtifactRef{},
			sourceID: "",
			snapshot: 0,
			// SourceScopeFilter("") = "", RepoBranchFilter(zero ref) = "",
			// SnapshotVersionFilter(0) = LatestVersionFilter() (non-empty).
			// The joined filter is therefore non-empty (the snapshot clause
			// survives), so traversalFilter returns the join. RootNodeFilter
			// fallback is reached only when ALL three clauses are empty —
			// which never happens because SnapshotVersionFilter always
			// returns a non-empty clause.
			want: JoinFilterClauses(SourceScopeFilter(""), RepoBranchFilter(core.ArtifactRef{}), SnapshotVersionFilter(0)),
		},
	}

	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := TraversalFilter(tc.scope, tc.repoRef, tc.sourceID, tc.snapshot)
			if got != tc.want {
				t.Fatalf("TraversalFilter(%q, %+v, %q, %d) =\n  %q;\nwant\n  %q", tc.scope, tc.repoRef, tc.sourceID, tc.snapshot, got, tc.want)
			}
		})
	}
}

// TestNavTraversalFilter_Variants_ReturnsExpected confirms NavTraversalFilter
// is byte-identical to TraversalFilter for every covered combination — the
// lowercase originals are byte-identical per Hylla snapshot 3 content fields.
// If a future refactor diverges them, this test catches the drift.
func TestNavTraversalFilter_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	refBare := core.ArtifactRef{ArtifactID: "github.com/example/repo"}
	refBranch := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}

	tests := []struct {
		name     string
		scope    string
		repoRef  core.ArtifactRef
		sourceID string
		snapshot int64
	}{
		{"artifact bare zero", TraversalScopeArtifact, refBare, "", 0},
		{"artifact branch positive", TraversalScopeArtifact, refBranch, "", 7},
		{"empty defaults to artifact", "", refBranch, "", 7},
		{"unknown falls back to artifact", "weird", refBranch, "anything", 7},
		{"global ignores ref/source", TraversalScopeGlobal, refBranch, "ignored", 5},
		{"global zero snapshot", TraversalScopeGlobal, refBranch, "ignored", 0},
		{"source populated sourceID", TraversalScopeSource, refBranch, "src-1", 7},
		{"source bare ref populated sourceID", TraversalScopeSource, refBare, "src-1", 7},
		{"source zero everything", TraversalScopeSource, core.ArtifactRef{}, "", 0},
	}

	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			gotTraversal := TraversalFilter(tc.scope, tc.repoRef, tc.sourceID, tc.snapshot)
			gotNav := NavTraversalFilter(tc.scope, tc.repoRef, tc.sourceID, tc.snapshot)
			if gotTraversal != gotNav {
				t.Fatalf("NavTraversalFilter diverged from TraversalFilter for case %q:\n  nav = %q\n  trv = %q", tc.name, gotNav, gotTraversal)
			}
		})
	}
}

// TestInboundPackageTraversalFilter_Variants_ReturnsExpected exercises
// InboundPackageTraversalFilter across the three scopes. The lowercase
// original (inboundPackageTraversalFilter in internal/cli/mcp_queries.go):
//   - Source scope: returns JoinFilterClauses(SourceScopeFilter, RepoBranchFilter,
//     SnapshotVersionFilter) WITHOUT a RootNodeFilter fallback when the join
//     is empty.
//   - Global scope: returns SnapshotVersionFilter only.
//   - Artifact / default scope: returns JoinFilterClauses(RepoScopeFilter,
//     SnapshotVersionFilter) — NOT RootNodeFilter (the difference vs
//     TraversalFilter / NavTraversalFilter).
func TestInboundPackageTraversalFilter_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	refBare := core.ArtifactRef{ArtifactID: "github.com/example/repo"}
	refBranch := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}

	tests := []struct {
		name     string
		scope    string
		repoRef  core.ArtifactRef
		sourceID string
		snapshot int64
		want     string
	}{
		{
			name:     "artifact scope bare ref zero snapshot joins RepoScopeFilter+SnapshotVersionFilter",
			scope:    TraversalScopeArtifact,
			repoRef:  refBare,
			sourceID: "",
			snapshot: 0,
			want:     JoinFilterClauses(RepoScopeFilter(refBare), SnapshotVersionFilter(0)),
		},
		{
			name:     "artifact scope branched ref positive snapshot joins RepoScopeFilter+SnapshotVersionFilter",
			scope:    TraversalScopeArtifact,
			repoRef:  refBranch,
			sourceID: "",
			snapshot: 7,
			want:     JoinFilterClauses(RepoScopeFilter(refBranch), SnapshotVersionFilter(7)),
		},
		{
			name:     "empty scope defaults to artifact",
			scope:    "",
			repoRef:  refBranch,
			sourceID: "",
			snapshot: 7,
			want:     JoinFilterClauses(RepoScopeFilter(refBranch), SnapshotVersionFilter(7)),
		},
		{
			name:     "unknown scope falls back to artifact",
			scope:    "weird",
			repoRef:  refBranch,
			sourceID: "anything",
			snapshot: 7,
			want:     JoinFilterClauses(RepoScopeFilter(refBranch), SnapshotVersionFilter(7)),
		},
		{
			name:     "global scope returns SnapshotVersionFilter only",
			scope:    TraversalScopeGlobal,
			repoRef:  refBranch,
			sourceID: "ignored",
			snapshot: 5,
			want:     SnapshotVersionFilter(5),
		},
		{
			name:     "global scope zero snapshot returns LatestVersionFilter",
			scope:    TraversalScopeGlobal,
			repoRef:  refBranch,
			sourceID: "ignored",
			snapshot: 0,
			want:     SnapshotVersionFilter(0),
		},
		{
			name:     "source scope populated sourceID joins source+branch+snapshot",
			scope:    TraversalScopeSource,
			repoRef:  refBranch,
			sourceID: "src-1",
			snapshot: 7,
			want:     JoinFilterClauses(SourceScopeFilter("src-1"), RepoBranchFilter(refBranch), SnapshotVersionFilter(7)),
		},
		{
			name:     "source scope bare ref populated sourceID skips branch clause",
			scope:    TraversalScopeSource,
			repoRef:  refBare,
			sourceID: "src-1",
			snapshot: 7,
			want:     JoinFilterClauses(SourceScopeFilter("src-1"), RepoBranchFilter(refBare), SnapshotVersionFilter(7)),
		},
		{
			name:     "source scope empty everything returns join (no RootNodeFilter fallback)",
			scope:    TraversalScopeSource,
			repoRef:  core.ArtifactRef{},
			sourceID: "",
			snapshot: 0,
			// Unlike TraversalFilter / NavTraversalFilter, this assembler
			// does NOT fall back to RootNodeFilter when the join is empty.
			// SnapshotVersionFilter(0) returns a non-empty clause anyway, so
			// the test would not distinguish — but it asserts the source
			// formula directly, which would catch a regression where the
			// source-scope branch silently grew a fallback.
			want: JoinFilterClauses(SourceScopeFilter(""), RepoBranchFilter(core.ArtifactRef{}), SnapshotVersionFilter(0)),
		},
	}

	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := InboundPackageTraversalFilter(tc.scope, tc.repoRef, tc.sourceID, tc.snapshot)
			if got != tc.want {
				t.Fatalf("InboundPackageTraversalFilter(%q, %+v, %q, %d) =\n  %q;\nwant\n  %q", tc.scope, tc.repoRef, tc.sourceID, tc.snapshot, got, tc.want)
			}
		})
	}
}

// TestInboundPackageTraversalFilter_ArtifactScope_DiffersFromTraversalFilter
// pins the key behavior difference between InboundPackageTraversalFilter and
// TraversalFilter / NavTraversalFilter at the artifact-scope default arm:
// inbound uses JoinFilterClauses(RepoScopeFilter, SnapshotVersionFilter) while
// traversal/nav use RootNodeFilter(ref, snapshot). The two strings happen to
// be equal today (RootNodeFilter is defined as exactly that join), but if a
// future refactor changes RootNodeFilter to add another clause, the contracts
// would diverge. This test guards the documented intent rather than the
// current accidental equality.
func TestInboundPackageTraversalFilter_ArtifactScope_DiffersFromTraversalFilter(t *testing.T) {
	t.Parallel()

	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}

	gotInbound := InboundPackageTraversalFilter(TraversalScopeArtifact, ref, "", 7)
	wantInbound := JoinFilterClauses(RepoScopeFilter(ref), SnapshotVersionFilter(7))
	if gotInbound != wantInbound {
		t.Fatalf("InboundPackageTraversalFilter artifact-scope diverged from documented formula:\n  got  = %q\n  want = %q", gotInbound, wantInbound)
	}

	gotTraversal := TraversalFilter(TraversalScopeArtifact, ref, "", 7)
	wantTraversal := RootNodeFilter(ref, 7)
	if gotTraversal != wantTraversal {
		t.Fatalf("TraversalFilter artifact-scope diverged from documented formula:\n  got  = %q\n  want = %q", gotTraversal, wantTraversal)
	}
}
