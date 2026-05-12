package normalize_test

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/service/normalize"
)

// TestDedupeStringList_Variants_ReturnsExpected verifies that DedupeStringList
// trims whitespace, skips empty values, and deduplicates while preserving
// first-seen order across a range of representative input shapes.
func TestDedupeStringList_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name  string
		input []string
		want  []string
	}{
		{
			name:  "nil input returns empty slice",
			input: nil,
			want:  []string{},
		},
		{
			name:  "empty slice returns empty slice",
			input: []string{},
			want:  []string{},
		},
		{
			name:  "duplicates are removed preserving first-seen order",
			input: []string{"a", "b", "a", "c", "b"},
			want:  []string{"a", "b", "c"},
		},
		{
			name:  "whitespace-only entries are skipped",
			input: []string{"  ", "\t", "\n"},
			want:  []string{},
		},
		{
			name:  "values are whitespace-trimmed before dedup",
			input: []string{" a ", "a", "b", ""},
			want:  []string{"a", "b"},
		},
		{
			name:  "mixed empty and non-empty values preserves non-empty unique values",
			input: []string{"x", "", "x", "y", "  "},
			want:  []string{"x", "y"},
		},
	}

	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()

			got := normalize.DedupeStringList(tc.input)

			if len(got) != len(tc.want) {
				t.Fatalf("DedupeStringList(%#v) = %#v, want %#v", tc.input, got, tc.want)
			}
			for i := range got {
				if got[i] != tc.want[i] {
					t.Fatalf("DedupeStringList(%#v)[%d] = %q, want %q", tc.input, i, got[i], tc.want[i])
				}
			}
		})
	}
}

// TestNormalizedGraphRefs_Variants_ReturnsExpected verifies that NormalizedGraphRefs
// deduplicates and trims its input list, falls back to defaultGraph when the
// deduped list is empty and defaultGraph is non-empty, and returns nil when
// both the deduped list and defaultGraph are empty.
func TestNormalizedGraphRefs_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name         string
		graphRefs    []string
		defaultGraph string
		want         []string
	}{
		{
			name:         "non-empty list is deduped and returned; default is ignored",
			graphRefs:    []string{"local", "local", "alt"},
			defaultGraph: "fallback",
			want:         []string{"local", "alt"},
		},
		{
			name:         "empty list with non-empty default returns single-element default slice",
			graphRefs:    nil,
			defaultGraph: "fallback",
			want:         []string{"fallback"},
		},
		{
			name:         "empty list with empty default returns nil",
			graphRefs:    nil,
			defaultGraph: "",
			want:         nil,
		},
		{
			name:         "single-element list is returned as-is",
			graphRefs:    []string{"main"},
			defaultGraph: "fallback",
			want:         []string{"main"},
		},
		{
			name:         "whitespace-only default with empty list returns nil",
			graphRefs:    []string{},
			defaultGraph: "   ",
			want:         nil,
		},
		{
			name:         "default value is trimmed before use",
			graphRefs:    nil,
			defaultGraph: "  main  ",
			want:         []string{"main"},
		},
	}

	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()

			got := normalize.NormalizedGraphRefs(tc.graphRefs, tc.defaultGraph)

			if tc.want == nil {
				if got != nil {
					t.Fatalf("NormalizedGraphRefs(%#v, %q) = %#v, want nil", tc.graphRefs, tc.defaultGraph, got)
				}
				return
			}

			if len(got) != len(tc.want) {
				t.Fatalf("NormalizedGraphRefs(%#v, %q) = %#v, want %#v", tc.graphRefs, tc.defaultGraph, got, tc.want)
			}
			for i := range got {
				if got[i] != tc.want[i] {
					t.Fatalf("NormalizedGraphRefs(%#v, %q)[%d] = %q, want %q", tc.graphRefs, tc.defaultGraph, i, got[i], tc.want[i])
				}
			}
		})
	}
}
