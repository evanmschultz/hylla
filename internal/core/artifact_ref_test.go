// Package core_test exercises core's public surface from a consumer's
// perspective. The external test package position (vs. internal core) keeps
// the tests honest about exported visibility: anything an internal test would
// reach but an external one cannot is a surface gap to be addressed.
package core_test

import (
	"math"
	"testing"

	"github.com/evanmschultz/hylla-next/internal/core"
)

// TestArtifactRef_String exercises every empty/populated combination of
// ArtifactRef's two fields against the canonical "artifact_id@branch" format
// with the empty-Branch elision rule locked in SKETCH §9.3 and PLAN.md 3.2.A2.
//
// The empty-ArtifactID rows record the builder's pick from PLAN.md 3.2.A6:
// String() performs raw concatenation following the same elision rule the
// populated path uses — Branch == "" elides the "@" suffix regardless of
// ArtifactID's value. Zero-value ArtifactRef{}.String() therefore == "".
// Documented in artifact_ref.go's String() godoc and BUILDER_WORKLOG.md.
func TestArtifactRef_String(t *testing.T) {
	t.Parallel()

	cases := []struct {
		name string
		ref  core.ArtifactRef
		want string
	}{
		{
			name: "populated_artifact_id_and_branch",
			ref:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla-next", Branch: "polyglot-foundation"},
			want: "github.com/evanmschultz/hylla-next@polyglot-foundation",
		},
		{
			name: "populated_artifact_id_empty_branch",
			ref:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla-next", Branch: ""},
			want: "github.com/evanmschultz/hylla-next",
		},
		{
			name: "empty_artifact_id_populated_branch",
			ref:  core.ArtifactRef{ArtifactID: "", Branch: "main"},
			want: "@main",
		},
		{
			name: "zero_value",
			ref:  core.ArtifactRef{},
			want: "",
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := tc.ref.String()
			if got != tc.want {
				t.Fatalf("ArtifactRef{%q, %q}.String() = %q, want %q", tc.ref.ArtifactID, tc.ref.Branch, got, tc.want)
			}
		})
	}
}

// TestOpenVersionEnd_EqualsMaxInt64 is the single sanity-check assertion
// required by PLAN.md 3.2.A6. SPEC §3.1.13 forward-only ingest treats
// OpenVersionEnd as the sentinel for an open (not-yet-superseded) row, and
// math.MaxInt64 is the contract value. If the constant ever drifts from
// math.MaxInt64 (e.g. someone changes the bit-twiddle expression) this test
// fails immediately.
func TestOpenVersionEnd_EqualsMaxInt64(t *testing.T) {
	t.Parallel()
	if core.OpenVersionEnd != int64(math.MaxInt64) {
		t.Fatalf("OpenVersionEnd = %d, want math.MaxInt64 = %d", core.OpenVersionEnd, int64(math.MaxInt64))
	}
}

// TestVersion_Fields exercises Version's zero-value and a populated case via
// literal-value struct assertions. PLAN.md 3.2.A6 + YAGNI ruling: Version
// ships with no helper methods (Open() / Contains(int64) are SKETCH §5.1
// SUGGESTIONS the builder skipped), so field-level assertions are the gate.
//
// SPEC §3.1.2 schema invariant frames Start / End as the version-window
// axis; End == OpenVersionEnd means the row is still open. The populated
// case mirrors the canonical "open row" pattern; the zero-value case
// confirms a default Version{} produces (0, 0) — End == 0 is closed, not
// open, which is the desired default per SPEC §3.1.13 forward-only writes.
func TestVersion_Fields(t *testing.T) {
	t.Parallel()

	cases := []struct {
		name      string
		v         core.Version
		wantStart int64
		wantEnd   int64
	}{
		{
			name:      "zero_value",
			v:         core.Version{},
			wantStart: 0,
			wantEnd:   0,
		},
		{
			name:      "open_row",
			v:         core.Version{Start: 1, End: core.OpenVersionEnd},
			wantStart: 1,
			wantEnd:   int64(math.MaxInt64),
		},
		{
			name:      "closed_row",
			v:         core.Version{Start: 5, End: 10},
			wantStart: 5,
			wantEnd:   10,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if tc.v.Start != tc.wantStart {
				t.Fatalf("Version{%d, %d}.Start = %d, want %d", tc.v.Start, tc.v.End, tc.v.Start, tc.wantStart)
			}
			if tc.v.End != tc.wantEnd {
				t.Fatalf("Version{%d, %d}.End = %d, want %d", tc.v.Start, tc.v.End, tc.v.End, tc.wantEnd)
			}
		})
	}
}
