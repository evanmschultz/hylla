// Tests for the DQL filter primitives in filter.go.
//
// The behavior under test mirrors the lowercase originals in
// internal/cli/mcp_queries.go that this package extracts:
//   - openVersionEnd            (const)
//   - joinFilterClauses
//   - repoBranchFilter
//   - sourceScopeFilter
//   - repoRefValue
//   - repoScopeFilter
//   - latestVersionFilter
//   - snapshotVersionFilter
//   - rootNodeFilter
package scope

import (
	"fmt"
	"math"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestOpenVersionEnd_Constant_MatchesMaxInt64 confirms the OpenVersionEnd
// sentinel evaluates to math.MaxInt64. The lowercase original in
// internal/cli/mcp_queries.go uses int64(^uint64(0) >> 1); this test guards
// against a future regression that swaps the conversion or shift width.
func TestOpenVersionEnd_Constant_MatchesMaxInt64(t *testing.T) {
	t.Parallel()

	if OpenVersionEnd != int64(math.MaxInt64) {
		t.Fatalf("OpenVersionEnd = %d; want %d", OpenVersionEnd, int64(math.MaxInt64))
	}
}

// TestJoinFilterClauses_Variants_ReturnsExpected exercises JoinFilterClauses
// across mixed empty / whitespace-only / populated inputs. The lowercase
// original (joinFilterClauses) trims each input, drops empties, and joins the
// remainder with " AND ".
func TestJoinFilterClauses_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name    string
		clauses []string
		want    string
	}{
		{
			name:    "no clauses returns empty",
			clauses: nil,
			want:    "",
		},
		{
			name:    "all empty clauses returns empty",
			clauses: []string{"", "", ""},
			want:    "",
		},
		{
			name:    "all whitespace clauses returns empty",
			clauses: []string{"   ", "\t", "\n\n"},
			want:    "",
		},
		{
			name:    "single clause returns clause as-is",
			clauses: []string{"eq(a, 1)"},
			want:    "eq(a, 1)",
		},
		{
			name:    "single clause is trimmed of whitespace",
			clauses: []string{"  eq(a, 1)  "},
			want:    "eq(a, 1)",
		},
		{
			name:    "two non-empty clauses join with AND",
			clauses: []string{"eq(a, 1)", "eq(b, 2)"},
			want:    "eq(a, 1) AND eq(b, 2)",
		},
		{
			name:    "three non-empty clauses join with AND",
			clauses: []string{"eq(a, 1)", "eq(b, 2)", "eq(c, 3)"},
			want:    "eq(a, 1) AND eq(b, 2) AND eq(c, 3)",
		},
		{
			name:    "mixed empty and populated drops empties",
			clauses: []string{"", "eq(a, 1)", "  ", "eq(b, 2)", ""},
			want:    "eq(a, 1) AND eq(b, 2)",
		},
		{
			name:    "leading and trailing empty drops cleanly",
			clauses: []string{"", "", "eq(a, 1)"},
			want:    "eq(a, 1)",
		},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()

			got := JoinFilterClauses(tt.clauses...)
			if got != tt.want {
				t.Fatalf("JoinFilterClauses(%#v) = %q; want %q", tt.clauses, got, tt.want)
			}
		})
	}
}

// TestRepoBranchFilter_Variants_ReturnsExpected exercises RepoBranchFilter
// across empty / whitespace / populated branch inputs. The lowercase original
// (repoBranchFilter) returns "" for empty/whitespace branches and
// fmt.Sprintf("eq(branch, %q)", branch) otherwise.
func TestRepoBranchFilter_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name string
		ref  core.ArtifactRef
		want string
	}{
		{
			name: "empty branch returns empty",
			ref:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla"},
			want: "",
		},
		{
			name: "whitespace-only branch returns empty",
			ref:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "   "},
			want: "",
		},
		{
			name: "populated branch returns eq(branch, ...) clause",
			ref:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"},
			want: `eq(branch, "main")`,
		},
		{
			name: "populated branch with surrounding whitespace is trimmed",
			ref:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "  feature  "},
			want: `eq(branch, "feature")`,
		},
		{
			name: "branch with embedded special chars is properly quoted",
			ref:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: `feat/"weird"`},
			want: `eq(branch, "feat/\"weird\"")`,
		},
		{
			name: "empty ArtifactID with populated branch still returns the branch clause",
			ref:  core.ArtifactRef{Branch: "main"},
			want: `eq(branch, "main")`,
		},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()

			got := RepoBranchFilter(tt.ref)
			if got != tt.want {
				t.Fatalf("RepoBranchFilter(%#v) = %q; want %q", tt.ref, got, tt.want)
			}
		})
	}
}

// TestSourceScopeFilter_Variants_ReturnsExpected exercises SourceScopeFilter
// across empty / whitespace / populated inputs. The lowercase original
// (sourceScopeFilter) returns "" for empty/whitespace and
// fmt.Sprintf("eq(source_id, %q)", sourceID) otherwise.
func TestSourceScopeFilter_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name     string
		sourceID string
		want     string
	}{
		{
			name:     "empty returns empty",
			sourceID: "",
			want:     "",
		},
		{
			name:     "whitespace-only returns empty",
			sourceID: "   \t  ",
			want:     "",
		},
		{
			name:     "populated returns eq(source_id, ...) clause",
			sourceID: "src-123",
			want:     `eq(source_id, "src-123")`,
		},
		{
			name:     "populated with surrounding whitespace is trimmed",
			sourceID: "  src-456  ",
			want:     `eq(source_id, "src-456")`,
		},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()

			got := SourceScopeFilter(tt.sourceID)
			if got != tt.want {
				t.Fatalf("SourceScopeFilter(%q) = %q; want %q", tt.sourceID, got, tt.want)
			}
		})
	}
}

// TestRepoRefValue_Variants_ReturnsExpected exercises RepoRefValue. The
// lowercase original (repoRefValue) returns strings.TrimSpace(ref.String()),
// which delegates to core.ArtifactRef.String(): "" for zero, ArtifactID alone,
// or "ArtifactID@Branch" form.
func TestRepoRefValue_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name string
		ref  core.ArtifactRef
		want string
	}{
		{
			name: "zero ref returns empty",
			ref:  core.ArtifactRef{},
			want: "",
		},
		{
			name: "bare ArtifactID returns ArtifactID",
			ref:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla"},
			want: "github.com/evanmschultz/hylla",
		},
		{
			name: "ArtifactID + Branch returns ArtifactID@Branch",
			ref:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"},
			want: "github.com/evanmschultz/hylla@main",
		},
		{
			name: "empty ArtifactID with populated branch returns empty per ArtifactRef.String semantics",
			ref:  core.ArtifactRef{Branch: "main"},
			want: "",
		},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()

			got := RepoRefValue(tt.ref)
			if got != tt.want {
				t.Fatalf("RepoRefValue(%#v) = %q; want %q", tt.ref, got, tt.want)
			}
		})
	}
}

// TestRepoScopeFilter_Variants_ReturnsExpected exercises RepoScopeFilter. The
// lowercase original (repoScopeFilter) joins eq(artifact_ref, %q) with
// RepoBranchFilter(ref). When the branch is empty only the artifact_ref clause
// remains; when populated both join with AND.
func TestRepoScopeFilter_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name string
		ref  core.ArtifactRef
		want string
	}{
		{
			name: "bare ArtifactID returns artifact_ref clause only",
			ref:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla"},
			want: `eq(artifact_ref, "github.com/evanmschultz/hylla")`,
		},
		{
			name: "ArtifactID + Branch joins both clauses with AND",
			ref:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"},
			want: `eq(artifact_ref, "github.com/evanmschultz/hylla@main") AND eq(branch, "main")`,
		},
		{
			name: "zero ref returns artifact_ref empty-string clause (matches source semantics)",
			ref:  core.ArtifactRef{},
			want: `eq(artifact_ref, "")`,
		},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()

			got := RepoScopeFilter(tt.ref)
			if got != tt.want {
				t.Fatalf("RepoScopeFilter(%#v) = %q; want %q", tt.ref, got, tt.want)
			}
		})
	}
}

// TestLatestVersionFilter_Output_MatchesSourceFormat asserts the exact DQL
// expression returned by LatestVersionFilter. The lowercase original
// (latestVersionFilter) embeds OpenVersionEnd twice in a snapshot_end /
// version_end fallback expression; this test guards against drift in the
// surrounding string structure.
func TestLatestVersionFilter_Output_MatchesSourceFormat(t *testing.T) {
	t.Parallel()

	want := fmt.Sprintf("(eq(snapshot_end, %d) OR (NOT has(snapshot_end) AND eq(version_end, %d)))", OpenVersionEnd, OpenVersionEnd)
	got := LatestVersionFilter()
	if got != want {
		t.Fatalf("LatestVersionFilter() = %q; want %q", got, want)
	}
}

// TestSnapshotVersionFilter_Variants_ReturnsExpected exercises
// SnapshotVersionFilter across snapshot=0, negative, and positive inputs. The
// lowercase original (snapshotVersionFilter) falls back to LatestVersionFilter
// when snapshot <= 0; otherwise it returns the bidirectional snapshot/version
// interval clause embedding the snapshot value four times.
func TestSnapshotVersionFilter_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name     string
		snapshot int64
		want     string
	}{
		{
			name:     "zero snapshot falls back to LatestVersionFilter",
			snapshot: 0,
			want:     LatestVersionFilter(),
		},
		{
			name:     "negative snapshot falls back to LatestVersionFilter",
			snapshot: -1,
			want:     LatestVersionFilter(),
		},
		{
			name:     "negative large snapshot falls back to LatestVersionFilter",
			snapshot: -42,
			want:     LatestVersionFilter(),
		},
		{
			name:     "positive snapshot returns interval clause",
			snapshot: 3,
			want:     "((le(snapshot_start, 3) AND ge(snapshot_end, 3)) OR (NOT has(snapshot_start) AND le(version_start, 3) AND ge(version_end, 3)))",
		},
		{
			name:     "snapshot 1 returns interval clause",
			snapshot: 1,
			want:     "((le(snapshot_start, 1) AND ge(snapshot_end, 1)) OR (NOT has(snapshot_start) AND le(version_start, 1) AND ge(version_end, 1)))",
		},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()

			got := SnapshotVersionFilter(tt.snapshot)
			if got != tt.want {
				t.Fatalf("SnapshotVersionFilter(%d) = %q; want %q", tt.snapshot, got, tt.want)
			}
		})
	}
}

// TestRootNodeFilter_Variants_ReturnsExpected exercises RootNodeFilter across
// the four combinatorics of (bare ArtifactRef vs ArtifactRef+Branch) x
// (snapshot=0 vs positive snapshot). The lowercase original (rootNodeFilter)
// joins RepoScopeFilter(ref) with SnapshotVersionFilter(snapshot) via
// JoinFilterClauses.
func TestRootNodeFilter_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name     string
		ref      core.ArtifactRef
		snapshot int64
		want     string
	}{
		{
			name:     "bare ArtifactID with zero snapshot uses LatestVersionFilter",
			ref:      core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla"},
			snapshot: 0,
			want:     `eq(artifact_ref, "github.com/evanmschultz/hylla") AND ` + LatestVersionFilter(),
		},
		{
			name:     "bare ArtifactID with positive snapshot uses interval clause",
			ref:      core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla"},
			snapshot: 3,
			want:     `eq(artifact_ref, "github.com/evanmschultz/hylla") AND ((le(snapshot_start, 3) AND ge(snapshot_end, 3)) OR (NOT has(snapshot_start) AND le(version_start, 3) AND ge(version_end, 3)))`,
		},
		{
			name:     "ArtifactID + Branch with zero snapshot joins three clauses",
			ref:      core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"},
			snapshot: 0,
			want:     `eq(artifact_ref, "github.com/evanmschultz/hylla@main") AND eq(branch, "main") AND ` + LatestVersionFilter(),
		},
		{
			name:     "ArtifactID + Branch with positive snapshot joins three clauses",
			ref:      core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"},
			snapshot: 5,
			want:     `eq(artifact_ref, "github.com/evanmschultz/hylla@main") AND eq(branch, "main") AND ((le(snapshot_start, 5) AND ge(snapshot_end, 5)) OR (NOT has(snapshot_start) AND le(version_start, 5) AND ge(version_end, 5)))`,
		},
		{
			name:     "ArtifactID + Branch with negative snapshot falls back to LatestVersionFilter",
			ref:      core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "feature"},
			snapshot: -1,
			want:     `eq(artifact_ref, "github.com/evanmschultz/hylla@feature") AND eq(branch, "feature") AND ` + LatestVersionFilter(),
		},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()

			got := RootNodeFilter(tt.ref, tt.snapshot)
			if got != tt.want {
				t.Fatalf("RootNodeFilter(%#v, %d) = %q; want %q", tt.ref, tt.snapshot, got, tt.want)
			}
		})
	}
}
