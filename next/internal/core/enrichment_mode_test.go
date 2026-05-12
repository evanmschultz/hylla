// Package core_test exercises core's public surface from a consumer's
// perspective. External test package position keeps tests honest about
// exported visibility — anything an internal test would reach but an
// external one cannot is a surface gap to be addressed.
package core_test

import (
	"encoding/json"
	"testing"

	"github.com/evanmschultz/hylla-next/internal/core"
)

// TestEnrichmentMode_IsValid exercises set-membership for all valid constants,
// a representative set of invalid values, and the zero value.
//
// Covers acceptance bullets 4.1.A5 (IsValid contract), 4.1.A7 valid-set /
// invalid / zero-value case groups.
func TestEnrichmentMode_IsValid(t *testing.T) {
	t.Parallel()

	cases := []struct {
		name  string
		mode  core.EnrichmentMode
		valid bool
	}{
		// Valid set — each of the three SPEC §3.1.5 constants must return true.
		{name: "structural_only_valid", mode: core.EnrichmentModeStructuralOnly, valid: true},
		{name: "embeddings_only_valid", mode: core.EnrichmentModeEmbeddingsOnly, valid: true},
		{name: "full_enrichment_valid", mode: core.EnrichmentModeFull, valid: true},

		// Invalid values — each must return false.
		{name: "arbitrary_foo", mode: core.EnrichmentMode("foo"), valid: false},
		{name: "mixed_case_structural", mode: core.EnrichmentMode("Structural_Only"), valid: false},
		{name: "leading_space", mode: core.EnrichmentMode(" structural_only"), valid: false},
		{name: "near_miss_full", mode: core.EnrichmentMode("full"), valid: false},
		{name: "near_miss_all", mode: core.EnrichmentMode("all"), valid: false},

		// Zero value — must return false (load-bearing contract per 4.1.A5 + SKETCH §9.5).
		{name: "zero_value", mode: core.EnrichmentMode(""), valid: false},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := tc.mode.IsValid()
			if got != tc.valid {
				t.Fatalf("EnrichmentMode(%q).IsValid() = %v, want %v", string(tc.mode), got, tc.valid)
			}
		})
	}
}

// TestEnrichmentMode_String exercises the fmt.Stringer contract: each of the
// three constants must round-trip to its exact SPEC §3.1.5 wire string.
//
// Covers acceptance bullets 4.1.A4 (String contract) and 4.1.A7 String-round-trip
// case group. R2-mitigation M34: every constant enumerated explicitly.
func TestEnrichmentMode_String(t *testing.T) {
	t.Parallel()

	cases := []struct {
		name string
		mode core.EnrichmentMode
		want string
	}{
		// Explicit enumeration of all three constants per 4.1.A7 M34.
		{name: "structural_only", mode: core.EnrichmentModeStructuralOnly, want: "structural_only"},
		{name: "embeddings_only", mode: core.EnrichmentModeEmbeddingsOnly, want: "embeddings_only"},
		{name: "full_enrichment", mode: core.EnrichmentModeFull, want: "full_enrichment"},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := tc.mode.String()
			if got != tc.want {
				t.Fatalf("EnrichmentMode(%q).String() = %q, want %q", string(tc.mode), got, tc.want)
			}
		})
	}
}

// TestEnrichmentMode_StringCastRoundTrip verifies that casting a wire string to
// EnrichmentMode and comparing to the named constant produces equality.
//
// Covers 4.1.A7 String-cast-round-trip case group (R2-mitigation M34 — every
// constant enumerated explicitly, not a trailing "and similarly for each").
func TestEnrichmentMode_StringCastRoundTrip(t *testing.T) {
	t.Parallel()

	cases := []struct {
		name     string
		raw      string
		constant core.EnrichmentMode
	}{
		{name: "structural_only", raw: "structural_only", constant: core.EnrichmentModeStructuralOnly},
		{name: "embeddings_only", raw: "embeddings_only", constant: core.EnrichmentModeEmbeddingsOnly},
		{name: "full_enrichment", raw: "full_enrichment", constant: core.EnrichmentModeFull},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			cast := core.EnrichmentMode(tc.raw)
			if cast != tc.constant {
				t.Fatalf("EnrichmentMode(%q) = %v, want %v", tc.raw, cast, tc.constant)
			}
		})
	}
}

// TestEnrichmentMode_JSONSilentAcceptance documents the Go stdlib behavior for
// typed string aliases without custom UnmarshalText / UnmarshalJSON: json.Unmarshal
// accepts any string-shaped JSON value without error, so the boundary guard MUST
// call IsValid() after unmarshal to catch invalid values.
//
// This test asserts the IsValid-as-boundary-guard half of the §9.10 contract
// (SKETCH §5, 4.1.A7 last bullet, R3 reframing per falsification R2 C5/M16).
// The complementary "no re-trim downstream" half is godoc-cultural until the
// first loader drop lands.
func TestEnrichmentMode_JSONSilentAcceptance(t *testing.T) {
	t.Parallel()

	type harness struct {
		Mode core.EnrichmentMode `json:"mode"`
	}

	var dst harness
	err := json.Unmarshal([]byte(`{"mode":"foo"}`), &dst)
	// Go stdlib unmarshals a typed string alias silently — no error expected.
	if err != nil {
		t.Fatalf("json.Unmarshal of invalid mode returned unexpected error: %v", err)
	}
	// Boundary guard catches the invalid value.
	if dst.Mode.IsValid() {
		t.Fatalf("EnrichmentMode(%q).IsValid() = true after JSON unmarshal of invalid value, want false", string(dst.Mode))
	}
}
