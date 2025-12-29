package structural

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestAssignSCCAndLevels verifies SCC IDs, sizes, and dependency levels.
func TestAssignSCCAndLevels(t *testing.T) {
	blocks := map[string]core.Block{
		"a": {ID: "a"},
		"b": {ID: "b"},
		"c": {ID: "c"},
		"d": {ID: "d"},
	}
	deps := map[string]core.DependencyEdge{
		"ab": {FromID: "a", ToID: "b"},
		"bc": {FromID: "b", ToID: "c"},
		"cb": {FromID: "c", ToID: "b"},
	}

	repoRef := core.RepoRef{RepoID: "example.com/repo", Branch: "main"}
	snapshot := int64(42)
	assignSCCAndLevels(blocks, deps, repoRef, snapshot)

	sccBC := sccHash(repoRef, snapshot, []string{"b", "c"})
	sccA := sccHash(repoRef, snapshot, []string{"a"})
	sccD := sccHash(repoRef, snapshot, []string{"d"})

	assertBlockGraph(t, blocks["b"], sccBC, 2, 0)
	assertBlockGraph(t, blocks["c"], sccBC, 2, 0)
	assertBlockGraph(t, blocks["a"], sccA, 1, 1)
	assertBlockGraph(t, blocks["d"], sccD, 1, 0)
}

// TestAssignDependencySlices verifies denormalized dependency slices.
func TestAssignDependencySlices(t *testing.T) {
	block1 := core.Block{ID: "github.com/acme/proj/pkg1/Run"}
	block2 := core.Block{ID: "github.com/acme/proj/pkg2/Do"}
	blocks := map[string]core.Block{
		block1.ID: block1,
		block2.ID: block2,
	}
	blockPackages := map[string]string{
		block1.ID: "github.com/acme/proj/pkg1",
		block2.ID: "github.com/acme/proj/pkg2",
	}
	packages := map[string]core.Package{
		"github.com/acme/proj/pkg1": {ID: "github.com/acme/proj/pkg1", ModulePath: "github.com/acme/proj"},
		"github.com/acme/proj/pkg2": {ID: "github.com/acme/proj/pkg2", ModulePath: "github.com/acme/proj"},
	}
	deps := map[string]core.DependencyEdge{
		"dep": {FromID: block1.ID, ToID: block2.ID},
	}
	packageImports := map[string]map[string]struct{}{
		"github.com/acme/proj/pkg1": {
			"fmt":                {},
			"github.com/other/x": {},
		},
	}

	assignDependencySlices(blocks, deps, blockPackages, packageImports, packages)

	block1 = blocks[block1.ID]
	assertSliceContains(t, block1.DepsProject, block2.ID)
	assertSliceContains(t, block1.DepsStdlib, "fmt")
	assertSliceContains(t, block1.DepsThirdParty, "github.com/other/x")
}

// assertBlockGraph checks SCC and level metadata on a block.
func assertBlockGraph(t *testing.T, block core.Block, sccID string, sccSize, level int) {
	t.Helper()

	if block.SCCID != sccID {
		t.Fatalf("expected scc id %q, got %q", sccID, block.SCCID)
	}
	if block.SCCSize != sccSize {
		t.Fatalf("expected scc size %d, got %d", sccSize, block.SCCSize)
	}
	if block.Level != level {
		t.Fatalf("expected level %d, got %d", level, block.Level)
	}
}

// assertSliceContains ensures the slice contains the value.
func assertSliceContains(t *testing.T, values []string, want string) {
	t.Helper()

	for _, value := range values {
		if value == want {
			return
		}
	}
	t.Fatalf("expected %q in %+v", want, values)
}
