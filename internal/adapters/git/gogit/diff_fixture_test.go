package gogit

import (
	"context"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/testutil"
)

// TestClient_Diff_FixtureRename verifies rename detection on fixture history.
func TestClient_Diff_FixtureRename(t *testing.T) {
	if testing.Short() {
		t.Skip("skipping fixture diff test in short mode")
	}

	repoDir := testutil.FixtureRepoPath(t, "hylla-fixture-go")
	base := testutil.FixtureRevParse(t, repoDir, "fixture-v0.2.0")
	next := testutil.FixtureRevParse(t, repoDir, "fixture-v0.3.0")

	client := New()
	diff, err := client.Diff(context.Background(), repoDir, base, next)
	if err != nil {
		t.Fatalf("diff: %v", err)
	}

	changes := changeIndex(diff.Changes)
	assertChange(t, changes, "pkg/greet.go", core.DiffChangeRename, "pkg/hello.go", false)
}
