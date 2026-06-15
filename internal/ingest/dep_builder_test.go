package ingest

// dep_builder_test.go — table-driven tests for BuildDeps using the REAL fixture
// pair at testdata/dep/go.mod + testdata/dep/go.sum. The fixture is deliberately
// constructed to exhibit three drift scenarios:
//
//   - version-mismatch: github.com/example/alpha is v1.2.3 in go.mod but v1.3.0
//     in go.sum.
//   - missing-lock: github.com/example/beta is in go.mod but absent from go.sum.
//   - orphan-lock: github.com/example/orphan-lock is in go.sum but absent from
//     the go.mod require block.
//   - consistent: github.com/example/gamma v2.0.0 appears identically in both.
//
// Tests do NOT mock the file I/O — they embed real fixture bytes via os.ReadFile
// and pass them into the pure BuildDeps transform. No test doubles.

import (
	"os"
	"testing"
	"time"
)

// depNow is a fixed timestamp so dep node CreatedAt/UpdatedAt are deterministic
// across runs.
var depNow = time.Unix(0, 0).UTC()

// depFixtureMod and depFixtureSum are the paths to the real fixture files that
// exercise all three drift scenarios.
const (
	depFixtureMod = "testdata/dep/go.mod"
	depFixtureSum = "testdata/dep/go.sum"
)

// TestBuildDeps_ManifestNodeCount verifies that BuildDeps emits exactly one
// manifest node per require directive in the fixture go.mod (4 directives).
func TestBuildDeps_ManifestNodeCount(t *testing.T) {
	modSrc := mustReadFile(t, depFixtureMod)
	sumSrc := mustReadFile(t, depFixtureSum)

	res, err := BuildDeps("go.mod", "go.sum", modSrc, sumSrc, testRef, testVersion, depNow)
	if err != nil {
		t.Fatalf("BuildDeps: unexpected error: %v", err)
	}

	var manifestCount int
	for _, n := range res.nodes {
		if n.DepExt != nil && n.DepExt.Surface == "manifest" {
			manifestCount++
		}
	}
	// fixture go.mod has 4 require directives (alpha, beta, gamma, orphan-missing-lock)
	const wantManifest = 4
	if manifestCount != wantManifest {
		t.Errorf("manifest node count: got %d, want %d", manifestCount, wantManifest)
	}
}

// TestBuildDeps_LockNodeCount verifies that BuildDeps emits exactly one lock
// node per distinct module@version in go.sum, collapsing the "/go.mod" duplicate
// hash lines. The fixture go.sum has 3 modules × 2 lines each = 6 raw lines,
// which should collapse to 3 lock nodes.
func TestBuildDeps_LockNodeCount(t *testing.T) {
	modSrc := mustReadFile(t, depFixtureMod)
	sumSrc := mustReadFile(t, depFixtureSum)

	res, err := BuildDeps("go.mod", "go.sum", modSrc, sumSrc, testRef, testVersion, depNow)
	if err != nil {
		t.Fatalf("BuildDeps: unexpected error: %v", err)
	}

	var lockCount int
	for _, n := range res.nodes {
		if n.DepExt != nil && n.DepExt.Surface == "lock" {
			lockCount++
		}
	}
	// fixture go.sum has alpha@v1.3.0, gamma@v2.0.0, orphan-lock@v3.0.0 → 3 unique pairs
	const wantLock = 3
	if lockCount != wantLock {
		t.Errorf("lock node count: got %d, want %d", lockCount, wantLock)
	}
}

// TestBuildDeps_SurfaceValues verifies that every node emitted by BuildDeps
// carries exactly "manifest" or "lock" in DepExt.Surface, and that the
// Ecosystem field is "go" for all dep nodes.
func TestBuildDeps_SurfaceValues(t *testing.T) {
	modSrc := mustReadFile(t, depFixtureMod)
	sumSrc := mustReadFile(t, depFixtureSum)

	res, err := BuildDeps("go.mod", "go.sum", modSrc, sumSrc, testRef, testVersion, depNow)
	if err != nil {
		t.Fatalf("BuildDeps: unexpected error: %v", err)
	}

	for _, n := range res.nodes {
		if n.DepExt == nil {
			t.Errorf("node %q has nil DepExt", n.Core.ID)
			continue
		}
		if n.DepExt.Surface != "manifest" && n.DepExt.Surface != "lock" {
			t.Errorf("node %q: Surface = %q, want manifest or lock", n.Core.ID, n.DepExt.Surface)
		}
		if n.DepExt.Ecosystem != "go" {
			t.Errorf("node %q: Ecosystem = %q, want go", n.Core.ID, n.DepExt.Ecosystem)
		}
	}
}

// TestBuildDeps_GoSumDeduplication asserts that the "/go.mod" hash lines in
// go.sum are collapsed: alpha appears only ONCE on the lock surface (at v1.3.0),
// not twice (once for the module zip and once for the go.mod-only hash line).
func TestBuildDeps_GoSumDeduplication(t *testing.T) {
	modSrc := mustReadFile(t, depFixtureMod)
	sumSrc := mustReadFile(t, depFixtureSum)

	res, err := BuildDeps("go.mod", "go.sum", modSrc, sumSrc, testRef, testVersion, depNow)
	if err != nil {
		t.Fatalf("BuildDeps: unexpected error: %v", err)
	}

	var alphaLock int
	for _, n := range res.nodes {
		if n.DepExt != nil && n.DepExt.Surface == "lock" && n.DepExt.Name == "github.com/example/alpha" {
			alphaLock++
		}
	}
	if alphaLock != 1 {
		t.Errorf("alpha lock node count: got %d, want 1 (deduplication must collapse /go.mod lines)", alphaLock)
	}
}

// TestBuildDeps_IndirectHandling verifies that indirect require directives
// (marked "// indirect" in go.mod) are ingested as manifest nodes — they are
// still declared dependencies, not silently dropped.
func TestBuildDeps_IndirectHandling(t *testing.T) {
	modSrc := mustReadFile(t, depFixtureMod)
	sumSrc := mustReadFile(t, depFixtureSum)

	res, err := BuildDeps("go.mod", "go.sum", modSrc, sumSrc, testRef, testVersion, depNow)
	if err != nil {
		t.Fatalf("BuildDeps: unexpected error: %v", err)
	}

	// beta is declared "// indirect" in the fixture; it must appear as a manifest node.
	var found bool
	for _, n := range res.nodes {
		if n.DepExt != nil && n.DepExt.Surface == "manifest" && n.DepExt.Name == "github.com/example/beta" {
			found = true
			if n.DepExt.Version != "v0.5.0" {
				t.Errorf("beta manifest version: got %q, want v0.5.0", n.DepExt.Version)
			}
		}
	}
	if !found {
		t.Error("indirect dependency github.com/example/beta must appear as a manifest node")
	}
}

// TestBuildDeps_DriftScenarios asserts the three deliberate drift scenarios
// encoded in the fixture:
//
//  1. version-mismatch: alpha@v1.2.3 on manifest, alpha@v1.3.0 on lock.
//  2. missing-lock: beta@v0.5.0 on manifest, absent from lock surface.
//  3. orphan-lock: orphan-lock@v3.0.0 on lock, absent from manifest.
//  4. consistent: gamma@v2.0.0 appears on BOTH surfaces with the same version.
func TestBuildDeps_DriftScenarios(t *testing.T) {
	modSrc := mustReadFile(t, depFixtureMod)
	sumSrc := mustReadFile(t, depFixtureSum)

	res, err := BuildDeps("go.mod", "go.sum", modSrc, sumSrc, testRef, testVersion, depNow)
	if err != nil {
		t.Fatalf("BuildDeps: unexpected error: %v", err)
	}

	type surfaceKey struct{ name, surface string }
	versions := make(map[surfaceKey]string)
	for _, n := range res.nodes {
		if n.DepExt == nil {
			continue
		}
		k := surfaceKey{n.DepExt.Name, n.DepExt.Surface}
		versions[k] = n.DepExt.Version
	}

	// 1. version-mismatch: alpha
	manifestAlpha := versions[surfaceKey{"github.com/example/alpha", "manifest"}]
	lockAlpha := versions[surfaceKey{"github.com/example/alpha", "lock"}]
	if manifestAlpha != "v1.2.3" {
		t.Errorf("alpha manifest version: got %q, want v1.2.3", manifestAlpha)
	}
	if lockAlpha != "v1.3.0" {
		t.Errorf("alpha lock version: got %q, want v1.3.0", lockAlpha)
	}

	// 2. missing-lock: beta present in manifest, absent from lock
	if _, ok := versions[surfaceKey{"github.com/example/beta", "manifest"}]; !ok {
		t.Error("beta missing from manifest surface — fixture integrity fail")
	}
	if _, ok := versions[surfaceKey{"github.com/example/beta", "lock"}]; ok {
		t.Error("beta must be absent from lock surface (missing-lock scenario)")
	}

	// 3. orphan-lock: orphan-lock present in lock, absent from manifest
	if _, ok := versions[surfaceKey{"github.com/example/orphan-lock", "lock"}]; !ok {
		t.Error("orphan-lock missing from lock surface — fixture integrity fail")
	}
	if _, ok := versions[surfaceKey{"github.com/example/orphan-lock", "manifest"}]; ok {
		t.Error("orphan-lock must be absent from manifest surface (orphan-lock scenario)")
	}

	// 4. consistent: gamma present on both surfaces with the same version
	if versions[surfaceKey{"github.com/example/gamma", "manifest"}] != "v2.0.0" {
		t.Errorf("gamma manifest version: got %q, want v2.0.0", versions[surfaceKey{"github.com/example/gamma", "manifest"}])
	}
	if versions[surfaceKey{"github.com/example/gamma", "lock"}] != "v2.0.0" {
		t.Errorf("gamma lock version: got %q, want v2.0.0", versions[surfaceKey{"github.com/example/gamma", "lock"}])
	}
}

// TestBuildDeps_EmptyInputs verifies that nil / empty modSrc and sumSrc do not
// error and return zero nodes on the respective surface.
func TestBuildDeps_EmptyInputs(t *testing.T) {
	cases := []struct {
		name    string
		modSrc  []byte
		sumSrc  []byte
		wantLen int
	}{
		{"nil both", nil, nil, 0},
		{"empty both", []byte{}, []byte{}, 0},
		{"nil mod only", nil, []byte("github.com/foo/bar v1.0.0 h1:x=\n"), 1},
		{"nil sum only", []byte("require github.com/foo/bar v1.0.0\n"), nil, 1},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			res, err := BuildDeps("go.mod", "go.sum", tc.modSrc, tc.sumSrc, testRef, testVersion, depNow)
			if err != nil {
				t.Fatalf("unexpected error: %v", err)
			}
			if len(res.nodes) != tc.wantLen {
				t.Errorf("node count: got %d, want %d", len(res.nodes), tc.wantLen)
			}
		})
	}
}

// TestBuildDeps_NodeIDsAreStable verifies that node IDs are deterministic:
// re-calling BuildDeps with the same inputs produces the same IDs.
func TestBuildDeps_NodeIDsAreStable(t *testing.T) {
	modSrc := mustReadFile(t, depFixtureMod)
	sumSrc := mustReadFile(t, depFixtureSum)

	res1, err := BuildDeps("go.mod", "go.sum", modSrc, sumSrc, testRef, testVersion, depNow)
	if err != nil {
		t.Fatalf("first call error: %v", err)
	}
	res2, err := BuildDeps("go.mod", "go.sum", modSrc, sumSrc, testRef, testVersion, depNow)
	if err != nil {
		t.Fatalf("second call error: %v", err)
	}
	if len(res1.nodes) != len(res2.nodes) {
		t.Fatalf("node counts differ between calls: %d vs %d", len(res1.nodes), len(res2.nodes))
	}
	for i := range res1.nodes {
		if res1.nodes[i].Core.ID != res2.nodes[i].Core.ID {
			t.Errorf("node[%d] ID mismatch: %q vs %q", i, res1.nodes[i].Core.ID, res2.nodes[i].Core.ID)
		}
	}
}

// TestBuildDeps_ValidatePassesForAllNodes asserts every dep.Module node emitted
// by BuildDeps passes NodeCore.Validate — the StoragePort write contract.
func TestBuildDeps_ValidatePassesForAllNodes(t *testing.T) {
	modSrc := mustReadFile(t, depFixtureMod)
	sumSrc := mustReadFile(t, depFixtureSum)

	res, err := BuildDeps("go.mod", "go.sum", modSrc, sumSrc, testRef, testVersion, depNow)
	if err != nil {
		t.Fatalf("BuildDeps error: %v", err)
	}
	for i := range res.nodes {
		n := &res.nodes[i]
		if err := n.Core.Validate(n); err != nil {
			t.Errorf("node[%d] %q failed Validate: %v", i, n.Core.ID, err)
		}
	}
}

// mustReadFile is a test helper that reads a file and fatals on any error. It
// is NOT a mock — it reads real fixture data from the testdata directory.
func mustReadFile(t *testing.T, path string) []byte {
	t.Helper()
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("mustReadFile %q: %v", path, err)
	}
	return data
}
