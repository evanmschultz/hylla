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

// TestMaterializeComparedBatch_BoundsReverseDependencyPropagationToOneHop verifies caller-of-caller blocks stay metadata-only.
func TestMaterializeComparedBatch_BoundsReverseDependencyPropagationToOneHop(t *testing.T) {
	observed, prior := testTransitiveBlockDependencyMaterializationBatches()

	result := materializeComparedBatch(observed, prior)

	assertBatchIDs(t, idsForBlocks(result.Persisted.Blocks), "example.com/test/B", "example.com/test/C")
	assertBatchIDs(t, idsForPackages(result.Persisted.Packages), "example.com/test")
	assertBatchIDs(t, idsForProjects(result.Persisted.Projects), "project:example.com/test")
	assertBatchIDs(t, idsForBlocks(result.MetadataOnly.Blocks), "example.com/test/A")
	assertBatchIDs(t, idsForPackages(result.MetadataOnly.Packages))
	assertBatchIDs(t, idsForProjects(result.MetadataOnly.Projects))
	if _, ok := result.DefinitionChanged.BlockIDs["example.com/test/C"]; !ok {
		t.Fatalf("C should be marked as directly changed")
	}
	if _, ok := result.DefinitionChanged.BlockIDs["example.com/test/B"]; ok {
		t.Fatalf("B should not be marked as directly changed")
	}
	if _, ok := result.DefinitionChanged.BlockIDs["example.com/test/A"]; ok {
		t.Fatalf("A should not be marked as directly changed")
	}
}

// TestMaterializeComparedBatch_BoundsPackageDependencyPropagationToOneHop verifies package callers stop at the direct dependent package.
func TestMaterializeComparedBatch_BoundsPackageDependencyPropagationToOneHop(t *testing.T) {
	observed, prior := testTransitivePackageDependencyMaterializationBatches()

	result := materializeComparedBatch(observed, prior)

	assertBatchIDs(t, idsForBlocks(result.Persisted.Blocks))
	assertBatchIDs(t, idsForPackages(result.Persisted.Packages), "example.com/test/pkg-b", "example.com/test/pkg-c")
	assertBatchIDs(t, idsForProjects(result.Persisted.Projects), "project:example.com/test")
	assertBatchIDs(t, idsForBlocks(result.MetadataOnly.Blocks))
	assertBatchIDs(t, idsForPackages(result.MetadataOnly.Packages), "example.com/test/pkg-a")
	assertBatchIDs(t, idsForProjects(result.MetadataOnly.Projects))
	if _, ok := result.DefinitionChanged.PackageIDs["example.com/test/pkg-c"]; !ok {
		t.Fatalf("pkg-c should be marked as directly changed")
	}
	if _, ok := result.DefinitionChanged.PackageIDs["example.com/test/pkg-b"]; ok {
		t.Fatalf("pkg-b should not be marked as directly changed")
	}
	if _, ok := result.DefinitionChanged.PackageIDs["example.com/test/pkg-a"]; ok {
		t.Fatalf("pkg-a should not be marked as directly changed")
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

// TestMaterializeComparedBatch_ReopensWhenSelectedSummaryContextChanges verifies persisted structural summary-context changes reopen lineage rows.
func TestMaterializeComparedBatch_ReopensWhenSelectedSummaryContextChanges(t *testing.T) {
	t.Parallel()

	observed, prior := testMaterializationBatches()
	prior.Blocks[2].Content = observed.Blocks[2].Content
	observed.Blocks[0].SummaryDepProjectIDs = []string{"example.com/test/Thing"}
	observed.Blocks[0].SummaryDepStdlibIDs = []string{"context"}
	observed.Blocks[0].SummaryDepThirdPartyIDs = []string{"github.com/example/new"}
	prior.Blocks[0].SummaryDepProjectIDs = []string{"example.com/test/Helper"}
	prior.Blocks[0].SummaryDepStdlibIDs = []string{"fmt"}
	prior.Blocks[0].SummaryDepThirdPartyIDs = []string{"github.com/example/old"}
	observed.Packages[0].SummaryContextIDs = []string{"example.com/test/Thing"}
	observed.Packages[0].SummaryChildContextIDs = []string{"example.com/test/Thing"}
	observed.Packages[0].SummaryDepPackageIDs = []string{"example.com/dep/current"}
	prior.Packages[0].SummaryContextIDs = []string{"example.com/test/Helper"}
	prior.Packages[0].SummaryChildContextIDs = []string{"example.com/test/Helper"}
	prior.Packages[0].SummaryDepPackageIDs = []string{"example.com/dep/prior"}
	observed.Projects[0].SummaryContextIDs = []string{"example.com/test"}
	observed.Projects[0].SummaryChildContextIDs = []string{"example.com/test"}
	observed.Projects[0].SummaryDepProjectIDs = []string{"example.com/test/Run"}
	prior.Projects[0].SummaryContextIDs = []string{"example.com/test/prior"}
	prior.Projects[0].SummaryChildContextIDs = []string{"example.com/test/prior"}
	prior.Projects[0].SummaryDepProjectIDs = []string{"example.com/test/Helper"}

	result := materializeComparedBatch(observed, prior)

	assertBatchIDs(t, idsForBlocks(result.Persisted.Blocks), "example.com/test/Run")
	assertBatchIDs(t, idsForPackages(result.Persisted.Packages), "example.com/test")
	assertBatchIDs(t, idsForProjects(result.Persisted.Projects), "project:example.com/test")
	assertBatchIDs(t, idsForBlocks(result.MetadataOnly.Blocks), "example.com/test/Helper", "example.com/test/Thing")
	if _, ok := result.DefinitionChanged.PackageIDs["example.com/test"]; !ok {
		t.Fatalf("package should be marked as directly changed")
	}
	if _, ok := result.DefinitionChanged.ProjectIDs["project:example.com/test"]; !ok {
		t.Fatalf("project should be marked as directly changed")
	}
	if _, ok := result.DefinitionChanged.BlockIDs["example.com/test/Run"]; !ok {
		t.Fatalf("block should be marked as directly changed")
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

// testTransitiveBlockDependencyMaterializationBatches returns one batch pair with a caller-of-caller chain.
func testTransitiveBlockDependencyMaterializationBatches() (core.StructuralBatch, core.StructuralBatch) {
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
	blockA := core.Block{
		ID:       "example.com/test/A",
		ParentID: pkg.ID,
		Kind:     core.BlockKindFunc,
		FilePath: "a.go",
		Content:  "func A(){ B() }",
	}
	blockB := core.Block{
		ID:       "example.com/test/B",
		ParentID: pkg.ID,
		Kind:     core.BlockKindFunc,
		FilePath: "b.go",
		Content:  "func B(){ C() }",
	}
	blockCCurrent := core.Block{
		ID:       "example.com/test/C",
		ParentID: pkg.ID,
		Kind:     core.BlockKindFunc,
		FilePath: "c.go",
		Content:  "func C(){ println(\"new\") }",
	}
	blockCPrior := blockCCurrent
	blockCPrior.Content = "func C(){ println(\"old\") }"
	observed := core.StructuralBatch{
		Projects: []core.Project{project},
		Packages: []core.Package{pkg},
		Blocks:   []core.Block{blockA, blockB, blockCCurrent},
		ContainsEdges: []core.ContainsEdge{
			{ParentID: project.ID, ChildID: pkg.ID},
			{ParentID: pkg.ID, ChildID: blockA.ID},
			{ParentID: pkg.ID, ChildID: blockB.ID},
			{ParentID: pkg.ID, ChildID: blockCCurrent.ID},
		},
		BlockDependencies: []core.DependencyEdge{
			{FromID: blockA.ID, ToID: blockB.ID},
			{FromID: blockB.ID, ToID: blockCCurrent.ID},
		},
	}
	prior := core.StructuralBatch{
		Projects: []core.Project{project},
		Packages: []core.Package{pkg},
		Blocks:   []core.Block{blockA, blockB, blockCPrior},
		ContainsEdges: []core.ContainsEdge{
			{ParentID: project.ID, ChildID: pkg.ID},
			{ParentID: pkg.ID, ChildID: blockA.ID},
			{ParentID: pkg.ID, ChildID: blockB.ID},
			{ParentID: pkg.ID, ChildID: blockCPrior.ID},
		},
		BlockDependencies: []core.DependencyEdge{
			{FromID: blockA.ID, ToID: blockB.ID},
			{FromID: blockB.ID, ToID: blockCPrior.ID},
		},
	}
	return observed, prior
}

// testTransitivePackageDependencyMaterializationBatches returns one batch pair with a one-hop package dependency chain.
func testTransitivePackageDependencyMaterializationBatches() (core.StructuralBatch, core.StructuralBatch) {
	project := core.Project{
		ID:        "project:example.com/test",
		GoVersion: "1.26.0",
		Docstring: "test project",
	}
	pkgA := core.Package{
		ID:        "example.com/test/pkg-a",
		ParentID:  project.ID,
		Docstring: "pkg a",
	}
	pkgB := core.Package{
		ID:        "example.com/test/pkg-b",
		ParentID:  project.ID,
		Docstring: "pkg b",
	}
	pkgCCurrent := core.Package{
		ID:        "example.com/test/pkg-c",
		ParentID:  project.ID,
		Docstring: "pkg c current",
	}
	pkgCPrior := pkgCCurrent
	pkgCPrior.Docstring = "pkg c prior"
	observed := core.StructuralBatch{
		Projects: []core.Project{project},
		Packages: []core.Package{pkgA, pkgB, pkgCCurrent},
		ContainsEdges: []core.ContainsEdge{
			{ParentID: project.ID, ChildID: pkgA.ID},
			{ParentID: project.ID, ChildID: pkgB.ID},
			{ParentID: project.ID, ChildID: pkgCCurrent.ID},
		},
		PackageDependencies: []core.PackageDependencyEdge{
			{FromID: pkgA.ID, ToID: pkgB.ID, ModuleVersion: "v1.0.0"},
			{FromID: pkgB.ID, ToID: pkgCCurrent.ID, ModuleVersion: "v1.0.0"},
		},
	}
	prior := core.StructuralBatch{
		Projects: []core.Project{project},
		Packages: []core.Package{pkgA, pkgB, pkgCPrior},
		ContainsEdges: []core.ContainsEdge{
			{ParentID: project.ID, ChildID: pkgA.ID},
			{ParentID: project.ID, ChildID: pkgB.ID},
			{ParentID: project.ID, ChildID: pkgCPrior.ID},
		},
		PackageDependencies: []core.PackageDependencyEdge{
			{FromID: pkgA.ID, ToID: pkgB.ID, ModuleVersion: "v1.0.0"},
			{FromID: pkgB.ID, ToID: pkgCPrior.ID, ModuleVersion: "v1.0.0"},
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
