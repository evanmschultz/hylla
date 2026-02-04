// Package cli provides tests for ingest planning helpers.
package cli

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestDiffHasGoChanges verifies Go source changes are detected.
func TestDiffHasGoChanges(t *testing.T) {
	cases := []struct {
		name string
		diff core.Diff
		want bool
	}{
		{
			name: "go add",
			diff: core.Diff{Changes: []core.DiffChange{{Path: "main.go", Kind: core.DiffChangeAdd}}},
			want: true,
		},
		{
			name: "non-go modify",
			diff: core.Diff{Changes: []core.DiffChange{{Path: "README.md", Kind: core.DiffChangeModify}}},
			want: false,
		},
		{
			name: "rename go file",
			diff: core.Diff{Changes: []core.DiffChange{{Path: "new.go", OldPath: "old.go", Kind: core.DiffChangeRename}}},
			want: true,
		},
		{
			name: "delete go file",
			diff: core.Diff{Changes: []core.DiffChange{{Path: "gone.go", Kind: core.DiffChangeDelete}}},
			want: true,
		},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got := diffHasGoChanges(tc.diff)
			if got != tc.want {
				t.Fatalf("diffHasGoChanges() = %v, want %v", got, tc.want)
			}
		})
	}
}
