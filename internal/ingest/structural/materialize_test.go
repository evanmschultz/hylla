// Package structural verifies structural materialization behavior.
package structural

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestMaterializeComparedBatch_LeavesUnchangedSiblingOutOfPersistedSet verifies widened analysis does not rewrite unrelated siblings.
func TestMaterializeComparedBatch_LeavesUnchangedSiblingOutOfPersistedSet(t *testing.T) {
	observed, prior := testMaterializationBatches()

	result := materializeComparedBatch(observed, prior)
	summary := summarizeMaterialization(result)

	assertBatchIDs(t, idsForBlocks(result.Persisted.Blocks), "example.com/test/Run", "example.com/test/Thing")
	assertBatchIDs(t, idsForPackages(result.Persisted.Packages), "example.com/test")
	assertBatchIDs(t, idsForProjects(result.Persisted.Projects), "project:example.com/test")
	assertBatchIDs(t, idsForBlocks(result.MetadataOnly.Blocks), "example.com/test/Helper")
	assertBatchIDs(t, idsForPackages(result.MetadataOnly.Packages))
	assertBatchIDs(t, idsForProjects(result.MetadataOnly.Projects))
	assertContainsEdgeSources(t, result.Persisted.ContainsEdges, "project:example.com/test", "example.com/test")
	if _, ok := result.DefinitionChanged.BlockIDs["example.com/test/Run"]; ok {
		t.Fatalf("Run unexpectedly marked as directly changed")
	}
	if _, ok := result.DefinitionChanged.BlockIDs["example.com/test/Helper"]; ok {
		t.Fatalf("Helper unexpectedly marked as directly changed")
	}
	if _, ok := result.DefinitionChanged.BlockIDs["example.com/test/Thing"]; !ok {
		t.Fatalf("Thing should be marked as directly changed")
	}
	if summary.Observed.Total() != 5 {
		t.Fatalf("observed total = %d, want 5", summary.Observed.Total())
	}
	if summary.Persisted.Total() != 4 {
		t.Fatalf("persisted total = %d, want 4", summary.Persisted.Total())
	}
	if summary.MetadataOnly.Total() != 1 {
		t.Fatalf("metadata-only total = %d, want 1", summary.MetadataOnly.Total())
	}
	if summary.DefinitionChanged.Total() != 1 {
		t.Fatalf("definition-changed total = %d, want 1", summary.DefinitionChanged.Total())
	}
}

// TestMaterializeComparedBatch_EmitsNoPersistedRowsWhenNothingChanged verifies stable snapshots seed no structural rewrites.
func TestMaterializeComparedBatch_EmitsNoPersistedRowsWhenNothingChanged(t *testing.T) {
	observed, prior := testMaterializationBatches()
	prior.Blocks[2].Content = observed.Blocks[2].Content

	result := materializeComparedBatch(observed, prior)

	if len(result.Persisted.Blocks)+len(result.Persisted.Packages)+len(result.Persisted.Projects) != 0 {
		t.Fatalf("expected no persisted rows, got %+v", result.Persisted)
	}
	assertBatchIDs(t, idsForBlocks(result.MetadataOnly.Blocks), "example.com/test/Run", "example.com/test/Helper", "example.com/test/Thing")
	assertBatchIDs(t, idsForPackages(result.MetadataOnly.Packages), "example.com/test")
	assertBatchIDs(t, idsForProjects(result.MetadataOnly.Projects), "project:example.com/test")
	if len(result.DefinitionChanged.BlockIDs)+len(result.DefinitionChanged.PackageIDs)+len(result.DefinitionChanged.ProjectIDs) != 0 {
		t.Fatalf("expected no direct definition changes, got %+v", result.DefinitionChanged)
	}
}

// TestSubtractBatchCounts_ClampsAtZero verifies touched-minus-reopened accounting never goes negative.
func TestSubtractBatchCounts_ClampsAtZero(t *testing.T) {
	t.Parallel()

	got := subtractBatchCounts(
		BatchCounts{Blocks: 10, Packages: 3, Projects: 1},
		BatchCounts{Blocks: 12, Packages: 1, Projects: 2},
	)

	if got.Blocks != 0 || got.Packages != 2 || got.Projects != 0 {
		t.Fatalf("subtractBatchCounts() = %+v, want {Blocks:0 Packages:2 Projects:0}", got)
	}
}

// testMaterializationBatches returns one observed/prior pair covering changed, impacted, and unchanged nodes.
func testMaterializationBatches() (core.StructuralBatch, core.StructuralBatch) {
	project := core.Project{
		ID:        "project:example.com/test",
		GoVersion: "1.26.0",
		Docstring: "test project",
	}
	pkg := core.Package{
		ID:        "example.com/test",
		ParentID:  project.ID,
		Docstring: "test package",
	}
	thingCurrent := core.Block{
		ID:       "example.com/test/Thing",
		ParentID: pkg.ID,
		Kind:     core.BlockKindStruct,
		FilePath: "b.go",
		Content:  "type Thing struct{ Name string }",
	}
	thingPrior := thingCurrent
	thingPrior.Content = "type Thing struct{}"
	run := core.Block{
		ID:       "example.com/test/Run",
		ParentID: pkg.ID,
		Kind:     core.BlockKindFunc,
		FilePath: "a.go",
		Content:  "func Run(){ var t Thing; t.Do() }",
	}
	helper := core.Block{
		ID:       "example.com/test/Helper",
		ParentID: pkg.ID,
		Kind:     core.BlockKindFunc,
		FilePath: "a.go",
		Content:  "func Helper() {}",
	}
	observed := core.StructuralBatch{
		Projects: []core.Project{project},
		Packages: []core.Package{pkg},
		Blocks:   []core.Block{run, helper, thingCurrent},
		ContainsEdges: []core.ContainsEdge{
			{ParentID: project.ID, ChildID: pkg.ID},
			{ParentID: pkg.ID, ChildID: run.ID},
			{ParentID: pkg.ID, ChildID: helper.ID},
			{ParentID: pkg.ID, ChildID: thingCurrent.ID},
		},
		BlockDependencies: []core.DependencyEdge{
			{FromID: run.ID, ToID: thingCurrent.ID},
		},
	}
	prior := core.StructuralBatch{
		Projects: []core.Project{project},
		Packages: []core.Package{pkg},
		Blocks:   []core.Block{run, helper, thingPrior},
		BlockDependencies: []core.DependencyEdge{
			{FromID: run.ID, ToID: thingPrior.ID},
		},
	}
	return observed, prior
}

// assertBatchIDs verifies a stable ID set independent of order.
func assertBatchIDs(t *testing.T, got []string, want ...string) {
	t.Helper()
	gotSet := make(map[string]struct{}, len(got))
	for _, id := range got {
		gotSet[id] = struct{}{}
	}
	if len(gotSet) != len(want) {
		t.Fatalf("ids = %v, want %v", got, want)
	}
	for _, id := range want {
		if _, ok := gotSet[id]; !ok {
			t.Fatalf("ids = %v, missing %q", got, id)
		}
	}
}

// assertContainsEdgeSources verifies containment edges are owned only by the impacted parents.
func assertContainsEdgeSources(t *testing.T, edges []core.ContainsEdge, wantParents ...string) {
	t.Helper()
	got := make(map[string]struct{}, len(edges))
	for _, edge := range edges {
		got[edge.ParentID] = struct{}{}
	}
	if len(got) != len(wantParents) {
		t.Fatalf("contains parents = %v, want %v", got, wantParents)
	}
	for _, parentID := range wantParents {
		if _, ok := got[parentID]; !ok {
			t.Fatalf("contains parents = %v, missing %q", got, parentID)
		}
	}
}
