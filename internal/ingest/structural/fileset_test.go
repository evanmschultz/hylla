// Package structural orchestrates structural ingest for code.
package structural

import "testing"

// TestFilterActivePaths_TargetEnabled verifies build-target filtering keeps only active compiled files.
func TestFilterActivePaths_TargetEnabled(t *testing.T) {
	paths := []string{
		"/tmp/variant_other.go",
		"/tmp/variant_windows.go",
	}
	index := &typeIndex{
		activePaths: map[string]struct{}{
			normalizeFilePath(paths[1]): {},
		},
	}
	filtered := filterActivePaths(paths, index, buildTarget{GOOS: "windows"})
	if len(filtered) != 1 || filtered[0] != paths[1] {
		t.Fatalf("expected only windows path, got %v", filtered)
	}
}

// TestFilterActivePaths_TargetDisabled verifies filtering is bypassed when no target override is provided.
func TestFilterActivePaths_TargetDisabled(t *testing.T) {
	paths := []string{"/tmp/a.go", "/tmp/b.go"}
	index := &typeIndex{
		activePaths: map[string]struct{}{
			normalizeFilePath(paths[0]): {},
		},
	}
	filtered := filterActivePaths(paths, index, buildTarget{})
	if len(filtered) != len(paths) {
		t.Fatalf("expected all paths when target disabled, got %v", filtered)
	}
	for i := range paths {
		if filtered[i] != paths[i] {
			t.Fatalf("path %d mismatch: got %q want %q", i, filtered[i], paths[i])
		}
	}
}
