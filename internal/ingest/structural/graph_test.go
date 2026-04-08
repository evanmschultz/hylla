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
	moduleVersions := map[string]map[string]string{
		"github.com/acme/proj": {"github.com/other/x": "v1.2.3"},
	}
	packageGoVersion := map[string]string{
		"github.com/acme/proj/pkg1": "1.25.0",
	}

	assignDependencyMetadata(blocks, deps, projectRelations, externalRelations, blockPackages, packages, moduleVersions, packageGoVersion)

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

// TestAssignDependencyMetadata_DoesNotBleedPackageOnlyImports verifies block metadata stays block-local.
func TestAssignDependencyMetadata_DoesNotBleedPackageOnlyImports(t *testing.T) {
	block := core.Block{ID: "github.com/acme/proj/pkg1/activityFrames"}
	testBlock := core.Block{ID: "github.com/acme/proj/pkg1/TestActivityFrames"}
	blocks := map[string]core.Block{
		block.ID:     block,
		testBlock.ID: testBlock,
	}
	blockPackages := map[string]string{
		block.ID:     "github.com/acme/proj/pkg1",
		testBlock.ID: "github.com/acme/proj/pkg1",
	}
	packages := map[string]core.Package{
		"github.com/acme/proj/pkg1": {ID: "github.com/acme/proj/pkg1", ModulePath: "github.com/acme/proj"},
	}
	externalRelations := map[string]map[string]map[core.DependencyRelation]struct{}{
		block.ID: {
			"github.com/charmbracelet/bubbles/spinner": {core.RelationUsesType: {}},
		},
		testBlock.ID: {
			"testing": {core.RelationUsesType: {}},
		},
	}
	moduleVersions := map[string]map[string]string{
		"github.com/acme/proj": {
			"github.com/charmbracelet/bubbles/spinner": "v0.21.0",
		},
	}

	assignDependencyMetadata(blocks, nil, nil, externalRelations, blockPackages, packages, moduleVersions, map[string]string{"github.com/acme/proj/pkg1": "1.25.0"})

	block = blocks[block.ID]
	testBlock = blocks[testBlock.ID]
	assertSliceContains(t, block.DepsThirdParty, "github.com/charmbracelet/bubbles/spinner")
	assertSliceNotContains(t, block.DepsStdlib, "testing")
	if _, ok := block.DependencyRelationsStdlib["testing"]; ok {
		t.Fatalf("expected no stdlib relation metadata for sibling bleed, got %+v", block.DependencyRelationsStdlib)
	}
	assertSliceContains(t, testBlock.DepsStdlib, "testing")
}

// TestAssignDependencyMetadata_DoesNotInheritDependencyBlockExternalImports verifies direct same-project dependency edges
// keep project dependency meaning without copying stdlib/third-party imports from the dependency block body.
func TestAssignDependencyMetadata_DoesNotInheritDependencyBlockExternalImports(t *testing.T) {
	caller := core.Block{ID: "github.com/acme/proj/pkg1/RemoteAllSignals"}
	callee := core.Block{ID: "github.com/acme/proj/pkg1/RemotePing"}
	blocks := map[string]core.Block{
		caller.ID: caller,
		callee.ID: callee,
	}
	blockPackages := map[string]string{
		caller.ID: "github.com/acme/proj/pkg1",
		callee.ID: "github.com/acme/proj/pkg1",
	}
	packages := map[string]core.Package{
		"github.com/acme/proj/pkg1": {ID: "github.com/acme/proj/pkg1", ModulePath: "github.com/acme/proj"},
	}
	deps := map[string]core.DependencyEdge{
		"call": {
			FromID: caller.ID,
			ToID:   callee.ID,
		},
	}
	projectRelations := map[string]map[string]map[core.DependencyRelation]struct{}{
		caller.ID: {
			callee.ID: {core.RelationCalls: {}},
		},
	}
	externalRelations := map[string]map[string]map[core.DependencyRelation]struct{}{
		caller.ID: {
			"context": {core.RelationReads: {}},
		},
		callee.ID: {
			"fmt":                {core.RelationCalls: {}},
			"github.com/other/x": {core.RelationCalls: {}},
		},
	}
	moduleVersions := map[string]map[string]string{
		"github.com/acme/proj": {"github.com/other/x": "v1.2.3"},
	}

	assignDependencyMetadata(blocks, deps, projectRelations, externalRelations, blockPackages, packages, moduleVersions, map[string]string{"github.com/acme/proj/pkg1": "1.25.0"})

	caller = blocks[caller.ID]
	assertSliceContains(t, caller.DepsProject, callee.ID)
	assertSliceContains(t, caller.DepsStdlib, "context")
	assertRelationContains(t, caller.DependencyRelationsStdlib, "context", core.RelationReads)
	assertSliceNotContains(t, caller.DepsStdlib, "fmt")
	if len(caller.DepsThirdParty) != 0 {
		t.Fatalf("caller.DepsThirdParty = %v, want empty when dependency block owns the third-party import", caller.DepsThirdParty)
	}
	if len(caller.DepsThirdPartyVersions) != 0 {
		t.Fatalf("caller.DepsThirdPartyVersions = %v, want empty when dependency block owns the third-party import", caller.DepsThirdPartyVersions)
	}
	if len(caller.DependencyRelationsThirdParty) != 0 {
		t.Fatalf("caller.DependencyRelationsThirdParty = %v, want empty when dependency block owns the third-party import", caller.DependencyRelationsThirdParty)
	}
}

// TestClassifyImportPathWithModuleDeps_TreatsNestedModulesAsExternal verifies nested modules
// under the same repo prefix do not become same-module project dependencies.
func TestClassifyImportPathWithModuleDeps_TreatsNestedModulesAsExternal(t *testing.T) {
	t.Parallel()

	modulePath := "github.com/acme/proj"
	moduleDeps := map[string]string{
		"github.com/acme/proj/codec":   localModuleVersion,
		"github.com/acme/proj/x/clock": localModuleVersion,
	}

	if got := classifyImportPathWithModuleDeps("github.com/acme/proj/pkg/app", modulePath, moduleDeps); got != importProject {
		t.Fatalf("classifyImportPathWithModuleDeps(project) = %q, want %q", got, importProject)
	}
	if got := classifyImportPathWithModuleDeps("github.com/acme/proj/codec/pkg/label", modulePath, moduleDeps); got != importThirdParty {
		t.Fatalf("classifyImportPathWithModuleDeps(nested module) = %q, want %q", got, importThirdParty)
	}
	if got := classifyImportPathWithModuleDeps("fmt", modulePath, moduleDeps); got != importStdlib {
		t.Fatalf("classifyImportPathWithModuleDeps(stdlib) = %q, want %q", got, importStdlib)
	}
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

// assertSliceNotContains ensures the slice does not contain the value.
func assertSliceNotContains(t *testing.T, values []string, want string) {
	t.Helper()

	for _, value := range values {
		if value == want {
			t.Fatalf("did not expect %q in %+v", want, values)
		}
	}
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
