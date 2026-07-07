package normalize_test

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/service/normalize"
)

// TestNormalizeNodeType_Variants_ReturnsExpected covers empty input (uses fallback),
// whitespace-only input (uses fallback), and a valid non-empty value.
func TestNormalizeNodeType_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name     string
		value    string
		fallback string
		want     string
	}{
		{
			name:     "empty value returns fallback",
			value:    "",
			fallback: "any",
			want:     "any",
		},
		{
			name:     "whitespace-only value returns fallback",
			value:    "   ",
			fallback: "block",
			want:     "block",
		},
		{
			name:     "mixed-case value is lowercased and returned",
			value:    "Block",
			fallback: "any",
			want:     "block",
		},
		{
			name:     "already-lowercase value is returned unchanged",
			value:    "package",
			fallback: "any",
			want:     "package",
		},
		{
			name:     "value with surrounding whitespace is trimmed and lowercased",
			value:    "  Project  ",
			fallback: "any",
			want:     "project",
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()

			got := normalize.NormalizeNodeType(tc.value, tc.fallback)
			if got != tc.want {
				t.Errorf("NormalizeNodeType(%q, %q) = %q; want %q",
					tc.value, tc.fallback, got, tc.want)
			}
		})
	}
}

// TestNormalizeEmbeddingField_Variants_ReturnsExpected covers all three valid
// field values, an invalid value (returns ""), and whitespace/case normalization.
func TestNormalizeEmbeddingField_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name  string
		value string
		want  string
	}{
		{
			name:  "summary is valid",
			value: "summary",
			want:  "summary",
		},
		{
			name:  "content is valid",
			value: "content",
			want:  "content",
		},
		{
			name:  "docstring is valid",
			value: "docstring",
			want:  "docstring",
		},
		{
			name:  "invalid value returns empty string",
			value: "unknown",
			want:  "",
		},
		{
			name:  "empty string returns empty string",
			value: "",
			want:  "",
		},
		{
			name:  "uppercase valid value is accepted after lowercasing",
			value: "Summary",
			want:  "summary",
		},
		{
			name:  "value with surrounding whitespace is trimmed",
			value: "  content  ",
			want:  "content",
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()

			got := normalize.NormalizeEmbeddingField(tc.value)
			if got != tc.want {
				t.Errorf("NormalizeEmbeddingField(%q) = %q; want %q",
					tc.value, got, tc.want)
			}
		})
	}
}

// TestContainsString_Variants_ReturnsExpected covers target present in slice,
// target absent, and an empty slice.
func TestContainsString_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name   string
		values []string
		target string
		want   bool
	}{
		{
			name:   "target present returns true",
			values: []string{"a", "b", "c"},
			target: "b",
			want:   true,
		},
		{
			name:   "target absent returns false",
			values: []string{"a", "b", "c"},
			target: "d",
			want:   false,
		},
		{
			name:   "empty slice returns false",
			values: []string{},
			target: "a",
			want:   false,
		},
		{
			name:   "nil slice returns false",
			values: nil,
			target: "a",
			want:   false,
		},
		{
			name:   "exact match required no partial match",
			values: []string{"keyword", "vector"},
			target: "key",
			want:   false,
		},
		{
			name:   "first element matches",
			values: []string{"keyword", "vector"},
			target: "keyword",
			want:   true,
		},
		{
			name:   "last element matches",
			values: []string{"keyword", "vector"},
			target: "vector",
			want:   true,
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()

			got := normalize.ContainsString(tc.values, tc.target)
			if got != tc.want {
				t.Errorf("ContainsString(%v, %q) = %v; want %v",
					tc.values, tc.target, got, tc.want)
			}
		})
	}
}
