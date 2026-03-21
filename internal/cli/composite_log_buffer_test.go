// Package cli wires CLI commands to application services.
package cli

import "testing"

// TestMergeLogSnapshots_ContainedOverlay verifies embedded mirrored lines are not duplicated.
func TestMergeLogSnapshots_ContainedOverlay(t *testing.T) {
	base := "startup\nworkspace probe\ninspect child started\n"
	overlay := "workspace probe\n"

	merged := mergeLogSnapshots(base, overlay)
	if merged != base {
		t.Fatalf("mergeLogSnapshots contained overlay = %q, want %q", merged, base)
	}
}

// TestMergeLogSnapshots_AppendsNewSuffix verifies new trailing lines are appended once.
func TestMergeLogSnapshots_AppendsNewSuffix(t *testing.T) {
	base := "startup\nworkspace probe\n"
	overlay := "workspace probe\nexplorer search failed\n"

	merged := mergeLogSnapshots(base, overlay)
	want := "startup\nworkspace probe\nexplorer search failed\n"
	if merged != want {
		t.Fatalf("mergeLogSnapshots appended suffix = %q, want %q", merged, want)
	}
}
