package ingest

import (
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// testRef is the artifact ref shared across builder tests. ArtifactID + Branch
// are both non-empty so the emitted nodes/edges satisfy the StoragePort
// Validate invariants (Edge requires both).
var testRef = core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}

// testVersion is a fixed open version window so node/edge Version fields are
// deterministic across runs.
var testVersion = core.Version{Start: 1, End: core.OpenVersionEnd}

// goSrc is a tiny Go file with one free-standing function, one type, and one
// method on that type. It exercises the file→decl and type→method containment
// edges plus the byte-offset mapping from line/column ranges.
const goSrc = `package foo

func Add(a, b int) int {
	return a + b
}

type Greeter struct {
	name string
}

func (g Greeter) Hello() string {
	return "hi " + g.name
}
`

// parsedGoFile returns a ParsedFile mirroring what the bage adapter would emit
// for goSrc: line/column ranges (0-based, column 0 — the bage adapter does not
// expose per-endpoint columns), with ContainerType set on the method.
func parsedGoFile() ports.ParsedFile {
	return ports.ParsedFile{
		URI:               "file:///repo/foo/foo.go",
		Path:              "/abs/github.com/example/repo/foo/foo.go",
		PackageName:       "foo",
		PackageImportPath: "github.com/example/repo/foo",
		Decls: []ports.Decl{
			{
				Name: "Add",
				Kind: "function_declaration",
				BodyRange: ports.Range{
					Start: ports.Position{Line: 2, Column: 0},
					End:   ports.Position{Line: 4, Column: 0},
				},
			},
			{
				Name: "Greeter",
				Kind: "type_declaration",
				BodyRange: ports.Range{
					Start: ports.Position{Line: 6, Column: 0},
					End:   ports.Position{Line: 8, Column: 0},
				},
			},
			{
				Name:          "Hello",
				Kind:          "method_declaration",
				ContainerType: "Greeter",
				BodyRange: ports.Range{
					Start: ports.Position{Line: 10, Column: 0},
					End:   ports.Position{Line: 12, Column: 0},
				},
			},
		},
	}
}

func TestBuildFile_NodeCount_FilePlusOnePerDecl(t *testing.T) {
	res := BuildFile(parsedGoFile(), []byte(goSrc), testRef, testVersion, time.Unix(0, 0).UTC())

	wantNodes := 1 + 3 // file + 3 decls
	if len(res.nodes) != wantNodes {
		t.Fatalf("node count: got %d, want %d", len(res.nodes), wantNodes)
	}
	wantEdges := 3 // one containment edge per decl
	if len(res.edges) != wantEdges {
		t.Fatalf("edge count: got %d, want %d", len(res.edges), wantEdges)
	}
}

func TestBuildFile_FileNode_KindAndExt(t *testing.T) {
	res := BuildFile(parsedGoFile(), []byte(goSrc), testRef, testVersion, time.Unix(0, 0).UTC())

	file := res.nodes[0]
	if file.Core.Kind != "code.File" {
		t.Fatalf("file kind: got %q, want code.File", file.Core.Kind)
	}
	if file.CodeExt == nil {
		t.Fatalf("file CodeExt: got nil, want non-nil")
	}
	if file.CodeExt.LanguageID != "go" {
		t.Fatalf("file LanguageID: got %q, want go", file.CodeExt.LanguageID)
	}
	if file.CodeExt.PackageImportPath != "github.com/example/repo/foo" {
		t.Fatalf("file PackageImportPath: got %q", file.CodeExt.PackageImportPath)
	}
	if file.Core.Content != goSrc {
		t.Fatalf("file Content: did not capture full source")
	}
	if file.Core.Position == nil || file.Core.Position.StartByte != 0 || file.Core.Position.EndByte != len(goSrc) {
		t.Fatalf("file Position: got %+v, want whole-file span", file.Core.Position)
	}
	// File node must satisfy the StoragePort write invariant.
	if err := file.Core.Validate(&file); err != nil {
		t.Fatalf("file node Validate: %v", err)
	}
}

func TestBuildFile_DeclKinds_MappedFromGrammar(t *testing.T) {
	res := BuildFile(parsedGoFile(), []byte(goSrc), testRef, testVersion, time.Unix(0, 0).UTC())

	byName := map[string]ports.Node{}
	for _, n := range res.nodes[1:] {
		byName[n.CodeExt.Signature] = n // signature == decl name in structural ingest
	}

	cases := []struct {
		signature string
		wantKind  string
		wantVis   string
	}{
		{"Add", "code.Function", "public"},
		{"Greeter", "code.Struct", "public"},
		{"Hello", "code.Method", "public"},
	}
	for _, c := range cases {
		n, ok := byName[c.signature]
		if !ok {
			t.Fatalf("decl %q: not found among emitted nodes", c.signature)
		}
		if n.Core.Kind != c.wantKind {
			t.Errorf("decl %q kind: got %q, want %q", c.signature, n.Core.Kind, c.wantKind)
		}
		if n.CodeExt.Visibility != c.wantVis {
			t.Errorf("decl %q visibility: got %q, want %q", c.signature, n.CodeExt.Visibility, c.wantVis)
		}
		if err := n.Core.Validate(&n); err != nil {
			t.Errorf("decl %q Validate: %v", c.signature, err)
		}
	}
}

func TestBuildFile_DeclPosition_ByteOffsetsFromLines(t *testing.T) {
	res := BuildFile(parsedGoFile(), []byte(goSrc), testRef, testVersion, time.Unix(0, 0).UTC())

	// The "Add" decl spans lines 2..4 (0-based). Its byte region must slice the
	// source at the start of line 2.
	var add ports.Node
	for _, n := range res.nodes[1:] {
		if n.CodeExt.Signature == "Add" {
			add = n
		}
	}
	if add.Core.Position == nil {
		t.Fatalf("Add Position: got nil")
	}
	// Line 2 (0-based) is the "func Add..." line. The byte at StartByte must be
	// the 'f' of "func".
	if got := goSrc[add.Core.Position.StartByte]; got != 'f' {
		t.Fatalf("Add StartByte points at %q, want 'f' (start of func line)", string(got))
	}
	if add.Core.Position.StartLine != 3 { // 0-based line 2 -> 1-based 3
		t.Fatalf("Add StartLine: got %d, want 3", add.Core.Position.StartLine)
	}
	if add.Core.RegionHash == "" {
		t.Fatalf("Add RegionHash: got empty, want non-empty")
	}
	if add.Core.FileRawHash == "" || add.Core.FileNormHash == "" {
		t.Fatalf("Add file hashes: got empty (raw=%q norm=%q)", add.Core.FileRawHash, add.Core.FileNormHash)
	}
}

func TestBuildFile_ContainmentEdges_MethodLinksToType(t *testing.T) {
	res := BuildFile(parsedGoFile(), []byte(goSrc), testRef, testVersion, time.Unix(0, 0).UTC())

	// Index nodes by ID to resolve edge endpoints back to kinds.
	kindByID := map[string]string{}
	for _, n := range res.nodes {
		kindByID[n.Core.ID] = n.Core.Kind
	}

	var fileChildCount, typeChildCount int
	for _, e := range res.edges {
		if e.RelationKind != relationContains {
			t.Errorf("edge relation: got %q, want %q", e.RelationKind, relationContains)
		}
		if e.ConfidenceTier != ports.EXTRACTED {
			t.Errorf("edge tier: got %q, want EXTRACTED", e.ConfidenceTier)
		}
		if err := e.Validate(); err != nil {
			t.Errorf("edge Validate: %v", err)
		}
		switch kindByID[e.SourceNodeID] {
		case "code.File":
			fileChildCount++
		case "code.Struct":
			typeChildCount++
			// The struct's child must be the method.
			if kindByID[e.TargetNodeID] != "code.Method" {
				t.Errorf("struct child: got %q, want code.Method", kindByID[e.TargetNodeID])
			}
		}
	}
	// Add + Greeter are contained by the file; Hello is contained by Greeter.
	if fileChildCount != 2 {
		t.Errorf("file containment edges: got %d, want 2", fileChildCount)
	}
	if typeChildCount != 1 {
		t.Errorf("type containment edges: got %d, want 1", typeChildCount)
	}
}

func TestBuildFile_NodeIDs_DeterministicAndUnique(t *testing.T) {
	res := BuildFile(parsedGoFile(), []byte(goSrc), testRef, testVersion, time.Unix(0, 0).UTC())

	seen := map[string]bool{}
	for _, n := range res.nodes {
		if n.Core.ID == "" {
			t.Fatalf("empty node ID")
		}
		if seen[n.Core.ID] {
			t.Fatalf("duplicate node ID: %q", n.Core.ID)
		}
		seen[n.Core.ID] = true
	}

	// Determinism: a second build of identical input yields identical IDs.
	res2 := BuildFile(parsedGoFile(), []byte(goSrc), testRef, testVersion, time.Unix(0, 0).UTC())
	for i := range res.nodes {
		if res.nodes[i].Core.ID != res2.nodes[i].Core.ID {
			t.Fatalf("non-deterministic ID at %d: %q vs %q", i, res.nodes[i].Core.ID, res2.nodes[i].Core.ID)
		}
	}
}

func TestBuildFile_UnknownKind_FallsBackToBlock(t *testing.T) {
	pf := ports.ParsedFile{
		Path: "/abs/github.com/example/repo/x.go",
		Decls: []ports.Decl{
			{Name: "weird", Kind: "some_exotic_node", BodyRange: ports.Range{
				Start: ports.Position{Line: 0, Column: 0},
				End:   ports.Position{Line: 0, Column: 0},
			}},
		},
	}
	res := BuildFile(pf, []byte("package x\n"), testRef, testVersion, time.Unix(0, 0).UTC())
	decl := res.nodes[1]
	if decl.Core.Kind != "code.Block" {
		t.Fatalf("unknown grammar kind: got %q, want code.Block fallback", decl.Core.Kind)
	}
	if decl.CodeExt.Visibility != "private" {
		t.Fatalf("lowercase name visibility: got %q, want private", decl.CodeExt.Visibility)
	}
}

func TestSlugify(t *testing.T) {
	cases := map[string]string{
		"Quick Start":   "quick-start",
		"Add":           "add",
		"foo_bar":       "foo-bar",
		"  spaced  ":    "spaced",
		"!!!":           "",
		"a.b.c":         "a-b-c",
		"Greeter.Hello": "greeter-hello",
	}
	for in, want := range cases {
		if got := slugify(in); got != want {
			t.Errorf("slugify(%q): got %q, want %q", in, got, want)
		}
	}
}

func TestLangIDForPath(t *testing.T) {
	cases := map[string]string{
		"/x/y.go":           "go",
		"/x/y.ts":           "typescript",
		"/x/y.py":           "python",
		"/x/y.rs":           "rust",
		"/x/README.md":      "markdown",
		"/x/guide.markdown": "markdown", // regression: .markdown was missing from the switch
		"/x/config.zzz":     "",
	}
	for in, want := range cases {
		if got := langIDForPath(in); got != want {
			t.Errorf("langIDForPath(%q): got %q, want %q", in, got, want)
		}
	}
}

func TestLineByteOffsets_MapsCorrectly(t *testing.T) {
	src := []byte("a\nbb\nccc")
	offsets := lineByteOffsets(src)
	// Line 0 starts at 0, line 1 at 2 ("bb"), line 2 at 5 ("ccc").
	if byteForLineCol(offsets, 0, 0, len(src)) != 0 {
		t.Errorf("line 0 offset wrong")
	}
	if byteForLineCol(offsets, 1, 0, len(src)) != 2 {
		t.Errorf("line 1 offset: got %d, want 2", byteForLineCol(offsets, 1, 0, len(src)))
	}
	if byteForLineCol(offsets, 2, 0, len(src)) != 5 {
		t.Errorf("line 2 offset: got %d, want 5", byteForLineCol(offsets, 2, 0, len(src)))
	}
	// Out-of-range line clamps to end.
	if byteForLineCol(offsets, 99, 0, len(src)) != len(src) {
		t.Errorf("out-of-range line did not clamp to len")
	}
}
