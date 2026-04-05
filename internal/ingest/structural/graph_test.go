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

	repoRef := core.ArtifactRef{ArtifactID: "example.com/repo", Branch: "main"}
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

// TestAssignDependencyMetadata verifies denormalized dependency metadata.
func TestAssignDependencyMetadata(t *testing.T) {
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
	projectRelations := map[string]map[string]map[core.DependencyRelation]struct{}{
		block1.ID: {
			block2.ID: {core.RelationCalls: {}},
		},
	}
	externalRelations := map[string]map[string]map[core.DependencyRelation]struct{}{
		block1.ID: {
			"fmt":                {core.RelationCalls: {}},
			"github.com/other/x": {core.RelationUsesType: {}},
		},
	}
	packageImports := map[string]map[string]struct{}{
		"github.com/acme/proj/pkg1": {
			"fmt":                {},
			"github.com/other/x": {},
		},
	}
	moduleVersions := map[string]map[string]string{
		"github.com/acme/proj": {"github.com/other/x": "v1.2.3"},
	}
	packageGoVersion := map[string]string{
		"github.com/acme/proj/pkg1": "1.25.0",
	}

	assignDependencyMetadata(blocks, deps, projectRelations, externalRelations, blockPackages, packageImports, packages, moduleVersions, packageGoVersion)

	block1 = blocks[block1.ID]
	assertSliceContains(t, block1.DepsProject, block2.ID)
	assertSliceContains(t, block1.DepsStdlib, "fmt")
	assertSliceContains(t, block1.DepsThirdParty, "github.com/other/x")
	if block1.GoVersion != "1.25.0" {
		t.Fatalf("expected block Go version to copy from package context, got %q", block1.GoVersion)
	}
	assertRelationContains(t, block1.DependencyRelationsProject, block2.ID, core.RelationCalls)
	assertRelationContains(t, block1.DependencyRelationsThirdParty, "github.com/other/x", core.RelationUsesType)
	assertRelationContains(t, block1.DependencyRelationsStdlib, "fmt", core.RelationCalls)
	assertVersionContains(t, block1.DepsThirdPartyVersions, "github.com/other/x", "v1.2.3")
	assertVersionContains(t, block1.DepsStdlibVersions, "fmt", "1.25.0")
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

// assertRelationContains ensures a relation map includes a relation for the target.
func assertRelationContains(t *testing.T, relations map[string][]core.DependencyRelation, target string, want core.DependencyRelation) {
	t.Helper()

	values := relations[target]
	for _, value := range values {
		if value == want {
			return
		}
	}
	t.Fatalf("expected %q in relations for %q, got %+v", want, target, values)
}

// assertVersionContains ensures a version map contains the expected entry.
func assertVersionContains(t *testing.T, versions map[string]string, key, want string) {
	t.Helper()

	if versions[key] != want {
		t.Fatalf("expected version %q for %q, got %q", want, key, versions[key])
	}
}
