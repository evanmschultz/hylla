package mcp

import (
	"context"
	"errors"
	"testing"

	sdkmcp "github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/debrief"
	"github.com/evanmschultz/hylla/internal/ports"
)

// recordingParser is a ports.ParserPort test double that records the exact
// paths slice ParseFiles received, so dedup/empty-filtering can be asserted at
// the call boundary (ports.FakeParser ignores its paths argument and so cannot
// witness it). It returns the caller-supplied preset files slice
// unconditionally — never constructing files from the received paths — so no
// input-conditional simulation occurs. When files is nil, an empty slice is
// returned. Recording gotPaths is pure observation (the returned value does
// not depend on it).
type recordingParser struct {
	called   bool
	gotPaths []string
	files    []ports.ParsedFile
	err      error
}

func (p *recordingParser) ParseFiles(_ context.Context, paths []string) ([]ports.ParsedFile, error) {
	p.called = true
	p.gotPaths = append([]string(nil), paths...)
	if p.err != nil {
		return nil, p.err
	}
	if p.files != nil {
		return p.files, nil
	}
	return []ports.ParsedFile{}, nil
}

// classBRecipe is a Class-B (semantic) recipe: it gathers context and asks a
// question, and the tool returns the bundle WITHOUT any embedded judgment.
func classBRecipe() debrief.Recipe {
	return debrief.Recipe{
		Name:     "explain",
		Class:    debrief.RecipeClassSemantic,
		Scope:    "artifact",
		Question: "is this a real issue?",
		Budget:   debrief.TokenBudget{MaxTokens: 1000},
	}
}

// classARecipe is a Class-A (deterministic) recipe naming a §6.12 check.
func classARecipe() debrief.Recipe {
	return debrief.Recipe{
		Name:   "deadcode",
		Class:  debrief.RecipeClassDeterministic,
		Scope:  "artifact",
		Checks: []debrief.CheckCategory{debrief.CheckDeadCode},
		Budget: debrief.TokenBudget{MaxTokens: 1000},
	}
}

// classALintRecipe is a Class-A recipe naming the Lint check — the ONLY §6.12
// category the Go analyzer actively implements (missing-package-doc). A
// deadcode/vet/leak/security recipe runs but the Go analyzer no-ops those, so a
// findings-producing test must select Lint.
func classALintRecipe() debrief.Recipe {
	return debrief.Recipe{
		Name:   "lint",
		Class:  debrief.RecipeClassDeterministic,
		Scope:  "artifact",
		Checks: []debrief.CheckCategory{debrief.CheckLint},
		Budget: debrief.TokenBudget{MaxTokens: 1000},
	}
}

// nodeWithFilePath builds a valid code node whose Core.FilePath is set, so the
// parserScopeQuery resolves it into the parse path set.
func nodeWithFilePath(id, path string) ports.Node {
	n := validCodeNode(id)
	n.Core.FilePath = path
	return n
}

// lintTriggeringFile is a ParsedFile that triggers the Go analyzer's
// missing-package-doc Lint finding: an empty Doc plus an exported declaration.
func lintTriggeringFile(path string) ports.ParsedFile {
	return ports.ParsedFile{
		Path: path,
		Doc:  "", // no package doc -> finding when an exported decl exists
		Decls: []ports.Decl{
			{Name: "ExportedThing", Kind: "function"},
		},
	}
}

func mustRecipeSet(t *testing.T, recipes ...debrief.Recipe) *debrief.RecipeSet {
	t.Helper()
	rs, err := debrief.NewRecipeSet(recipes...)
	if err != nil {
		t.Fatalf("NewRecipeSet = %v", err)
	}
	return rs
}

// nodeWithSummary builds a node whose summary becomes the Class-B context
// evidence for that node.
func nodeWithSummary(id, summary string) ports.Node {
	n := validCodeNode(id)
	n.Core.Summary = summary
	return n
}

// neighborhoodRecipe is a Class-B recipe whose scope is the NEIGHBORHOOD mode,
// used to test the handler + scope query paths at unit level.
func neighborhoodRecipe() debrief.Recipe {
	return debrief.Recipe{
		Name:     "debrief",
		Class:    debrief.RecipeClassSemantic,
		Scope:    scopeKeyNeighborhood,
		Question: "what connects here?",
		Budget:   debrief.TokenBudget{MaxTokens: 1000},
	}
}

// startMissingStore is a StoragePort double whose ReadNode ALWAYS returns
// ErrArtifactNotFound — unconditionally, without branching on the requested id.
// This exercises the bfs early-exit path when the start node itself cannot be
// resolved (Group.Unknowns records the id; the group stays honest about the hole).
// Every other method delegates to an embedded enrichStorage so the full interface
// is satisfied without additional boilerplate.
type startMissingStore struct{ enrichStorage }

func (s *startMissingStore) ReadNode(_ context.Context, _ core.ArtifactRef, _ string) (ports.Node, error) {
	return ports.Node{}, ports.ErrArtifactNotFound
}

// TestHandleSkillRun_Neighborhood_RequiresStartNode asserts the handler fails
// loud when a neighborhood recipe is run without a start_node.
func TestHandleSkillRun_Neighborhood_RequiresStartNode(t *testing.T) {
	t.Parallel()
	srv, err := NewServer(&enrichStorage{}, WithSkills(mustRecipeSet(t, neighborhoodRecipe())))
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}
	in := debriefRunInput{scope: scope{ArtifactID: "a", Branch: "main"}, Recipe: "debrief"} // no start_node
	if _, _, err := srv.handleDebriefRun(context.Background(), nil, in); err == nil {
		t.Fatal("want error for neighborhood scope without start_node, got nil")
	}
}

// TestNeighborhoodScopeQuery_UnknownKey asserts the seam rejects any scope key
// that is not "neighborhood" with wrapped debrief.ErrUnknownScope.
func TestNeighborhoodScopeQuery_UnknownKey(t *testing.T) {
	t.Parallel()
	srv, _ := NewServer(&enrichStorage{})
	q := &neighborhoodScopeQuery{srv: srv, ref: core.ArtifactRef{ArtifactID: "a", Branch: "main"}}
	_, err := q.Gather(context.Background(), debrief.ScopeRequest{Key: "artifact", StartNodeID: "x"})
	if !errors.Is(err, debrief.ErrUnknownScope) {
		t.Fatalf("Gather(artifact) err = %v, want wrapped debrief.ErrUnknownScope", err)
	}
}

// TestNeighborhoodScopeQuery_StartMissing verifies that when the start node
// cannot be read (ReadNode returns ErrArtifactNotFound unconditionally), the BFS
// records the start id in Group.Unknowns and returns an empty group — the honest
// early-exit path described in the bfs godoc.
func TestNeighborhoodScopeQuery_StartMissing(t *testing.T) {
	t.Parallel()
	srv, _ := NewServer(&startMissingStore{})
	q := &neighborhoodScopeQuery{srv: srv, ref: core.ArtifactRef{ArtifactID: "a", Branch: "main"}}
	got, err := q.Gather(context.Background(), debrief.ScopeRequest{Key: scopeKeyNeighborhood, StartNodeID: "ghost"})
	if err != nil {
		t.Fatalf("Gather = %v, want nil", err)
	}
	if len(got.Group.Nodes) != 0 {
		t.Fatalf("nodes = %d, want 0 (start missing)", len(got.Group.Nodes))
	}
	if len(got.Group.Unknowns) != 1 || got.Group.Unknowns[0] != "ghost" {
		t.Fatalf("unknowns = %v, want [ghost]", got.Group.Unknowns)
	}
}

// TestNeighborhoodScopeQuery_BFSTraversal exercises the bounded multi-hop BFS
// walk using a preset edge store: enrichStorage returns a fixed edge set
// unconditionally (no filtering on the EdgeQuery — the full preset is returned
// for every QueryEdges call, independent of which node id is requested). The BFS
// dedup + queued guards prevent infinite loops; this test confirms the hop loop
// runs, edges are recorded, and neighbors are accumulated into the group.
func TestNeighborhoodScopeQuery_BFSTraversal(t *testing.T) {
	t.Parallel()
	// Seed one edge: start → nbr. enrichStorage.QueryEdges returns this
	// unconditionally; enrichStorage.ReadNode returns (Node{}, nil) unconditionally.
	// The BFS reads start, then discovers nbr, reads it, and terminates (no new
	// neighbors emerge from nbr's hop since all reached ids are already queued).
	store := &enrichStorage{
		queryEdges: []ports.Edge{
			{SourceNodeID: "start", TargetNodeID: "nbr", RelationKind: "calls", ConfidenceTier: ports.EXTRACTED},
		},
	}
	srv, _ := NewServer(store)
	q := &neighborhoodScopeQuery{srv: srv, ref: core.ArtifactRef{ArtifactID: "a", Branch: "main"}}
	got, err := q.Gather(context.Background(), debrief.ScopeRequest{Key: scopeKeyNeighborhood, StartNodeID: "start", MaxHops: 2, MaxNodes: 50})
	if err != nil {
		t.Fatalf("Gather = %v, want nil", err)
	}
	if len(got.Group.Nodes) < 2 {
		t.Fatalf("nodes = %d, want at least 2 (start + nbr)", len(got.Group.Nodes))
	}
	if len(got.Group.Edges) == 0 {
		t.Fatalf("edges = 0, want at least 1 connecting edge recorded")
	}
}

func TestHandleSkillRun_ClassB_ReturnsContextBundleNoJudgment(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryNodes: []ports.Node{
		nodeWithSummary("n1", "first summary"),
		nodeWithSummary("n2", "second summary"),
	}}
	srv, err := NewServer(store, WithSkills(mustRecipeSet(t, classBRecipe())))
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}

	in := debriefRunInput{scope: scope{ArtifactID: "a", Branch: "main"}, Recipe: "explain"}
	_, out, err := srv.handleDebriefRun(context.Background(), nil, in)
	if err != nil {
		t.Fatalf("handleDebriefRun = %v, want nil", err)
	}
	if out.Class != "B" {
		t.Fatalf("Class = %q, want B", out.Class)
	}
	if out.Question != "is this a real issue?" {
		t.Fatalf("Question = %q, want the recipe question", out.Question)
	}
	if len(out.Findings) != 0 {
		t.Fatalf("Class-B output must carry no Findings, got %d", len(out.Findings))
	}
	if len(out.Items) != 2 {
		t.Fatalf("Items = %d, want 2 (one per node)", len(out.Items))
	}
	gotEvidence := map[string]string{}
	for _, it := range out.Items {
		gotEvidence[it.NodeID] = it.Evidence
	}
	if gotEvidence["n1"] != "first summary" || gotEvidence["n2"] != "second summary" {
		t.Fatalf("context evidence not sourced from node summaries: %v", gotEvidence)
	}
}

// TestHandleSkillRun_ClassA_FailsLoud is the regression test for the
// silent-fail bug: storageScopeQuery cannot populate Scope.Files (it holds
// graph-node summaries, not parsed source), so running a Class-A recipe over
// the MCP surface would silently produce zero findings. The fix must fail loud
// with ErrClassAUnsupported instead of returning an empty (misleading) result.
func TestHandleSkillRun_ClassA_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryNodes: []ports.Node{validCodeNode("n1")}}
	srv, err := NewServer(store, WithSkills(mustRecipeSet(t, classARecipe())))
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}

	in := debriefRunInput{scope: scope{ArtifactID: "a", Branch: "main"}, Recipe: "deadcode"}
	_, _, err = srv.handleDebriefRun(context.Background(), nil, in)
	if err == nil {
		t.Fatal("want ErrClassAUnsupported for Class-A recipe over MCP surface, got nil (silent-fail regression)")
	}
	if !errors.Is(err, ErrClassAUnsupported) {
		t.Fatalf("error = %v, want wrapped ErrClassAUnsupported", err)
	}
}

func TestHandleSkillRun_UnknownRecipe_FailsLoud(t *testing.T) {
	t.Parallel()
	srv, _ := NewServer(&enrichStorage{}, WithSkills(mustRecipeSet(t, classBRecipe())))
	in := debriefRunInput{scope: scope{ArtifactID: "a", Branch: "main"}, Recipe: "nope"}
	_, _, err := srv.handleDebriefRun(context.Background(), nil, in)
	if err == nil {
		t.Fatal("want fail-loud error for unknown recipe, got nil")
	}
	if !errors.Is(err, debrief.ErrUnknownRecipe) {
		t.Fatalf("error = %v, want wrapped ErrUnknownRecipe", err)
	}
}

func TestHandleSkillRun_Validation(t *testing.T) {
	t.Parallel()
	srv, _ := NewServer(&enrichStorage{}, WithSkills(mustRecipeSet(t, classBRecipe())))
	tests := []struct {
		name string
		in   debriefRunInput
	}{
		{"missing artifact_id", debriefRunInput{scope: scope{Branch: "main"}, Recipe: "explain"}},
		{"missing branch", debriefRunInput{scope: scope{ArtifactID: "a"}, Recipe: "explain"}},
		{"missing recipe", debriefRunInput{scope: scope{ArtifactID: "a", Branch: "main"}}},
	}
	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if _, _, err := srv.handleDebriefRun(context.Background(), nil, tc.in); err == nil {
				t.Fatal("want validation error, got nil")
			}
		})
	}
}

func TestHandleSkillRun_ScopeQueryError_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryErr: errors.New("query boom")}
	srv, _ := NewServer(store, WithSkills(mustRecipeSet(t, classBRecipe())))
	in := debriefRunInput{scope: scope{ArtifactID: "a", Branch: "main"}, Recipe: "explain"}
	if _, _, err := srv.handleDebriefRun(context.Background(), nil, in); err == nil {
		t.Fatal("want error when the scope query fails, got nil")
	}
}

// TestStorageScopeQuery_UnknownKey_ReturnsErrUnknownScope is the regression
// test for the contract violation: Gather previously ignored its scopeKey
// parameter entirely, meaning a recipe carrying any key (even a typo'd or
// future scope) would silently gather the same artifact-nodes scope. The fix
// must return a wrapped debrief.ErrUnknownScope for any key that is not
// "artifact".
func TestStorageScopeQuery_UnknownKey_ReturnsErrUnknownScope(t *testing.T) {
	t.Parallel()
	q := &storageScopeQuery{
		storage: &enrichStorage{queryNodes: []ports.Node{validCodeNode("n1")}},
		ref:     core.ArtifactRef{ArtifactID: "a", Branch: "main"},
	}
	_, err := q.Gather(context.Background(), debrief.ScopeRequest{Key: "bogus-scope-key"})
	if err == nil {
		t.Fatal("want ErrUnknownScope for unrecognised scope key, got nil (contract violation regression)")
	}
	if !errors.Is(err, debrief.ErrUnknownScope) {
		t.Fatalf("error = %v, want wrapped debrief.ErrUnknownScope", err)
	}
}

// TestStorageScopeQuery_ArtifactKey_Succeeds asserts that the recognised
// "artifact" scope key does not return ErrUnknownScope (the positive case
// for the scopeKey validation guard).
func TestStorageScopeQuery_ArtifactKey_Succeeds(t *testing.T) {
	t.Parallel()
	q := &storageScopeQuery{
		storage: &enrichStorage{queryNodes: []ports.Node{validCodeNode("n1")}},
		ref:     core.ArtifactRef{ArtifactID: "a", Branch: "main"},
	}
	got, err := q.Gather(context.Background(), debrief.ScopeRequest{Key: "artifact"})
	if err != nil {
		t.Fatalf("Gather(artifact) = %v, want nil", err)
	}
	if len(got.ContextItems) != 1 {
		t.Fatalf("ContextItems = %d, want 1", len(got.ContextItems))
	}
}

func TestHandleSkillList_ReturnsSortedNames(t *testing.T) {
	t.Parallel()
	srv, _ := NewServer(&enrichStorage{}, WithSkills(mustRecipeSet(t, classBRecipe(), classARecipe())))
	in := debriefListInput{scope: scope{ArtifactID: "a", Branch: "main"}}
	_, out, err := srv.handleDebriefList(context.Background(), nil, in)
	if err != nil {
		t.Fatalf("handleDebriefList = %v, want nil", err)
	}
	// Names are sorted: "deadcode" < "explain".
	if len(out.Recipes) != 2 || out.Recipes[0] != "deadcode" || out.Recipes[1] != "explain" {
		t.Fatalf("Recipes = %v, want [deadcode explain]", out.Recipes)
	}
}

func TestHandleSkillList_Validation_Unscoped(t *testing.T) {
	t.Parallel()
	srv, _ := NewServer(&enrichStorage{}, WithSkills(mustRecipeSet(t, classBRecipe())))
	in := debriefListInput{scope: scope{Branch: "main"}}
	if _, _, err := srv.handleDebriefList(context.Background(), nil, in); err == nil {
		t.Fatal("want validation error for unscoped list, got nil")
	}
}

func TestWithSkills_RegistersSkillTools(t *testing.T) {
	t.Parallel()
	// Without debriefs, the server records no recipe set and build omits the tools.
	noSkill, _ := NewServer(&enrichStorage{})
	if noSkill.recipes != nil {
		t.Fatal("server without WithDebriefs unexpectedly has a recipe set")
	}
	if noSkill.build() == nil {
		t.Fatal("build without debriefs returned nil")
	}

	// With debriefs (via WithSkills alias), the server records the set and build
	// registers the tools.
	withSkill, _ := NewServer(&enrichStorage{}, WithSkills(mustRecipeSet(t, classBRecipe())))
	if withSkill.recipes == nil {
		t.Fatal("WithSkills did not wire a recipe set")
	}
	if withSkill.build() == nil {
		t.Fatal("build with debriefs returned nil")
	}
}

// TestHandleSkillRun_ClassA_WithParser_ReturnsFindings asserts the gap is
// closed: with a parser wired, a Class-A recipe no longer fails loud as
// unsupported — it parses the in-scope source files and the §6.12 check pipeline
// (Go analyzer Lint) produces real findings.
func TestHandleSkillRun_ClassA_WithParser_ReturnsFindings(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryNodes: []ports.Node{
		nodeWithFilePath("n1", "/repo/foo.go"),
	}}
	parser := &ports.FakeParser{Files: []ports.ParsedFile{
		lintTriggeringFile("/repo/foo.go"),
	}}
	srv, err := NewServer(store, WithParser(parser), WithSkills(mustRecipeSet(t, classALintRecipe())))
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}

	in := debriefRunInput{scope: scope{ArtifactID: "a", Branch: "main"}, Recipe: "lint"}
	_, out, err := srv.handleDebriefRun(context.Background(), nil, in)
	if err != nil {
		t.Fatalf("handleDebriefRun = %v, want nil (Class-A must run with a parser)", err)
	}
	if out.Class != "A" {
		t.Fatalf("Class = %q, want A", out.Class)
	}
	if len(out.Findings) == 0 {
		t.Fatal("Class-A run with a parser produced no findings, want the missing-package-doc finding")
	}
	if out.Findings[0].Rule != "missing-package-doc" {
		t.Fatalf("finding rule = %q, want missing-package-doc", out.Findings[0].Rule)
	}
}

// TestHandleSkillRun_ClassA_NoParser_FailsLoud asserts the fail-loud guard is
// preserved when NO parser is wired: a Class-A recipe cannot run (Scope.Files
// would be empty), so it must return wrapped ErrClassAUnsupported rather than a
// misleading empty result.
func TestHandleSkillRun_ClassA_NoParser_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryNodes: []ports.Node{nodeWithFilePath("n1", "/repo/foo.go")}}
	srv, err := NewServer(store, WithSkills(mustRecipeSet(t, classALintRecipe())))
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}

	in := debriefRunInput{scope: scope{ArtifactID: "a", Branch: "main"}, Recipe: "lint"}
	_, _, err = srv.handleDebriefRun(context.Background(), nil, in)
	if err == nil {
		t.Fatal("want ErrClassAUnsupported for Class-A recipe with no parser, got nil")
	}
	if !errors.Is(err, ErrClassAUnsupported) {
		t.Fatalf("error = %v, want wrapped ErrClassAUnsupported", err)
	}
}

// TestParserScopeQuery_DedupsPaths asserts Gather collects only UNIQUE,
// non-empty FilePath values: two nodes sharing a path and a doc node with no
// path collapse to a single parse path. The recording parser captures the exact
// path set ParseFiles received.
func TestParserScopeQuery_DedupsPaths(t *testing.T) {
	t.Parallel()
	rec := &recordingParser{}
	q := &parserScopeQuery{
		storage: &enrichStorage{queryNodes: []ports.Node{
			nodeWithFilePath("n1", "/repo/foo.go"),
			nodeWithFilePath("n2", "/repo/foo.go"), // duplicate path
			nodeWithFilePath("n3", "/repo/bar.go"),
			validCodeNode("n4"), // empty FilePath -> skipped
		}},
		parser: rec,
		ref:    core.ArtifactRef{ArtifactID: "a", Branch: "main"},
	}

	scope, err := q.Gather(context.Background(), debrief.ScopeRequest{Key: "artifact"})
	if err != nil {
		t.Fatalf("Gather = %v, want nil", err)
	}
	want := []string{"/repo/foo.go", "/repo/bar.go"}
	if len(rec.gotPaths) != len(want) {
		t.Fatalf("ParseFiles paths = %v, want %v (deduped, empties dropped)", rec.gotPaths, want)
	}
	for i := range want {
		if rec.gotPaths[i] != want[i] {
			t.Fatalf("ParseFiles paths = %v, want %v (first-seen order)", rec.gotPaths, want)
		}
	}
	// ContextItems must still cover every node (Class-B reuse), including the
	// path-less one.
	if len(scope.ContextItems) != 4 {
		t.Fatalf("ContextItems = %d, want 4 (one per node, path-less included)", len(scope.ContextItems))
	}
}

// TestParserScopeQuery_UnknownKey_ReturnsErrUnknownScope asserts the seam
// validates its scope key identically to storageScopeQuery: any key other than
// "artifact" fails loud with wrapped ErrUnknownScope.
func TestParserScopeQuery_UnknownKey_ReturnsErrUnknownScope(t *testing.T) {
	t.Parallel()
	q := &parserScopeQuery{
		storage: &enrichStorage{queryNodes: []ports.Node{nodeWithFilePath("n1", "/repo/foo.go")}},
		parser:  &ports.FakeParser{},
		ref:     core.ArtifactRef{ArtifactID: "a", Branch: "main"},
	}
	if _, err := q.Gather(context.Background(), debrief.ScopeRequest{Key: "bogus"}); !errors.Is(err, debrief.ErrUnknownScope) {
		t.Fatalf("Gather(bogus) error = %v, want wrapped debrief.ErrUnknownScope", err)
	}
}

// TestParserScopeQuery_NoPaths_SkipsParse asserts that when no node carries a
// file path, the parser is not invoked (no empty-path filesystem call) and
// Scope.Files is empty while ContextItems are still gathered.
func TestParserScopeQuery_NoPaths_SkipsParse(t *testing.T) {
	t.Parallel()
	rec := &recordingParser{}
	q := &parserScopeQuery{
		storage: &enrichStorage{queryNodes: []ports.Node{validCodeNode("n1")}}, // no FilePath
		parser:  rec,
		ref:     core.ArtifactRef{ArtifactID: "a", Branch: "main"},
	}
	scope, err := q.Gather(context.Background(), debrief.ScopeRequest{Key: "artifact"})
	if err != nil {
		t.Fatalf("Gather = %v, want nil", err)
	}
	if rec.called {
		t.Fatal("ParseFiles was called with no paths, want it skipped")
	}
	if len(scope.Files) != 0 {
		t.Fatalf("Files = %d, want 0", len(scope.Files))
	}
	if len(scope.ContextItems) != 1 {
		t.Fatalf("ContextItems = %d, want 1", len(scope.ContextItems))
	}
}

func TestApproxTokens(t *testing.T) {
	t.Parallel()
	if got := approxTokens(""); got != 0 {
		t.Fatalf("approxTokens(empty) = %d, want 0", got)
	}
	if got := approxTokens("ab"); got != 1 {
		t.Fatalf("approxTokens(short) = %d, want 1 (floor)", got)
	}
	if got := approxTokens("12345678"); got != 2 {
		t.Fatalf("approxTokens(8 chars) = %d, want 2", got)
	}
}

// TestWithDebriefs_AliasGate asserts that when WithDebriefs is wired, the server
// registers BOTH the primary hylla_debrief_run / hylla_debrief_list tools AND the
// deprecated alias tools hylla_skill_run / hylla_skill_list, so old clients keep
// working during the staged skill→debrief migration (alias gate).
func TestWithDebriefs_AliasGate(t *testing.T) {
	t.Parallel()
	ctx := context.Background()

	srv, err := NewServer(&enrichStorage{}, WithDebriefs(mustRecipeSet(t, classBRecipe())))
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}

	// Wire up an in-memory client↔server pair to call ListTools over the real
	// MCP wire — the only public API that enumerates registered tool names.
	mcpServer := srv.build()
	clientTransport, serverTransport := sdkmcp.NewInMemoryTransports()

	srvSession, err := mcpServer.Connect(ctx, serverTransport, nil)
	if err != nil {
		t.Fatalf("server.Connect = %v", err)
	}
	defer srvSession.Close()

	client := sdkmcp.NewClient(&sdkmcp.Implementation{Name: "test", Version: "0"}, nil)
	clientSession, err := client.Connect(ctx, clientTransport, nil)
	if err != nil {
		t.Fatalf("client.Connect = %v", err)
	}
	defer clientSession.Close()

	res, err := clientSession.ListTools(ctx, nil)
	if err != nil {
		t.Fatalf("ListTools = %v", err)
	}

	toolNames := make(map[string]bool, len(res.Tools))
	for _, tool := range res.Tools {
		toolNames[tool.Name] = true
	}

	// Primary tools must be present.
	if !toolNames["hylla_debrief_run"] {
		t.Errorf("hylla_debrief_run not registered; got tools: %v", res.Tools)
	}
	if !toolNames["hylla_debrief_list"] {
		t.Errorf("hylla_debrief_list not registered; got tools: %v", res.Tools)
	}

	// Alias (deprecated) tools must also be present — same handlers, backward compat.
	if !toolNames["hylla_skill_run"] {
		t.Errorf("hylla_skill_run alias not registered; got tools: %v", res.Tools)
	}
	if !toolNames["hylla_skill_list"] {
		t.Errorf("hylla_skill_list alias not registered; got tools: %v", res.Tools)
	}
}
