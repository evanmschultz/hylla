// Tests for the StringField and BoolField JSON map accessors.
//
// The behavior under test mirrors the private stringField / boolField helpers
// in internal/cli/mcp_nav.go that this package extracts.
package scope

import (
	"encoding/json"
	"testing"
)

// TestStringField_Variants_ReturnsExpected exercises StringField across the
// full input matrix: missing key, nil map, string with whitespace, empty
// string, and several non-string typed values that must fall through the
// fmt.Sprint default arm with their result trimmed.
func TestStringField_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name string
		node map[string]any
		key  string
		want string
	}{
		{
			name: "nil map returns empty",
			node: nil,
			key:  "anything",
			want: "",
		},
		{
			name: "missing key returns empty",
			node: map[string]any{"other": "value"},
			key:  "missing",
			want: "",
		},
		{
			name: "string value passthrough",
			node: map[string]any{"k": "hello"},
			key:  "k",
			want: "hello",
		},
		{
			name: "string value trimmed",
			node: map[string]any{"k": "  spaced  "},
			key:  "k",
			want: "spaced",
		},
		{
			name: "empty string returns empty",
			node: map[string]any{"k": ""},
			key:  "k",
			want: "",
		},
		{
			name: "int value formatted via fmt.Sprint",
			node: map[string]any{"k": 42},
			key:  "k",
			want: "42",
		},
		{
			name: "float64 value formatted via fmt.Sprint",
			node: map[string]any{"k": 3.5},
			key:  "k",
			want: "3.5",
		},
		{
			name: "bool value formatted via fmt.Sprint",
			node: map[string]any{"k": true},
			key:  "k",
			want: "true",
		},
		{
			name: "json.Number value formatted via fmt.Sprint",
			node: map[string]any{"k": json.Number("17")},
			key:  "k",
			want: "17",
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := StringField(tc.node, tc.key)
			if got != tc.want {
				t.Fatalf("StringField(%v, %q) = %q, want %q", tc.node, tc.key, got, tc.want)
			}
		})
	}
}

// TestBoolField_Variants_ReturnsExpected exercises BoolField across the full
// input matrix: missing key, nil map, bool passthrough, every case-folded
// "true" / "false" string variant, an unrelated string, and the default arm
// for non-string non-bool typed values that pass through fmt.Sprint and are
// then re-tested case-insensitively against "true".
func TestBoolField_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	type stringer struct{ v string }

	tests := []struct {
		name string
		node map[string]any
		key  string
		want bool
	}{
		{
			name: "nil map returns false",
			node: nil,
			key:  "anything",
			want: false,
		},
		{
			name: "missing key returns false",
			node: map[string]any{"other": true},
			key:  "missing",
			want: false,
		},
		{
			name: "bool true passthrough",
			node: map[string]any{"k": true},
			key:  "k",
			want: true,
		},
		{
			name: "bool false passthrough",
			node: map[string]any{"k": false},
			key:  "k",
			want: false,
		},
		{
			name: "string lower true",
			node: map[string]any{"k": "true"},
			key:  "k",
			want: true,
		},
		{
			name: "string title True",
			node: map[string]any{"k": "True"},
			key:  "k",
			want: true,
		},
		{
			name: "string upper TRUE",
			node: map[string]any{"k": "TRUE"},
			key:  "k",
			want: true,
		},
		{
			name: "string false",
			node: map[string]any{"k": "false"},
			key:  "k",
			want: false,
		},
		{
			name: "string with whitespace around true",
			node: map[string]any{"k": "  true  "},
			key:  "k",
			want: true,
		},
		{
			name: "string other value",
			node: map[string]any{"k": "other"},
			key:  "k",
			want: false,
		},
		{
			name: "empty string",
			node: map[string]any{"k": ""},
			key:  "k",
			want: false,
		},
		{
			name: "default arm json.Number 1 returns false",
			node: map[string]any{"k": json.Number("1")},
			key:  "k",
			want: false,
		},
		{
			name: "default arm int 0 returns false",
			node: map[string]any{"k": 0},
			key:  "k",
			want: false,
		},
		{
			name: "default arm struct prints non-true returns false",
			node: map[string]any{"k": stringer{v: "nope"}},
			key:  "k",
			want: false,
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := BoolField(tc.node, tc.key)
			if got != tc.want {
				t.Fatalf("BoolField(%v, %q) = %v, want %v", tc.node, tc.key, got, tc.want)
			}
		})
	}
}
