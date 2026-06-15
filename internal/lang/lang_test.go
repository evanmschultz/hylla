package lang_test

import (
	"context"
	"os"
	"path/filepath"
	"testing"

	bageparser "github.com/evanmschultz/hylla/internal/adapters/parser/bage"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/lang"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/hylla-io/bage/pkg/bage"
)

// ---------- SourceLocation / Finding construction ----------

func TestFinding_Fields(t *testing.T) {
	t.Parallel()
	loc := lang.SourceLocation{
		FilePath: "internal/foo/bar.go",
		Position: core.Position{
			StartByte: 10, EndByte: 20,
			StartLine: 2, EndLine: 2,
			StartCol: 0, EndCol: 10,
		},
	}
	f := lang.Finding{
		Rule:     "dead-code",
		Message:  "unreachable function Foo",
		Reasons:  []string{"no callers in call graph", "not exported"},
		Location: loc,
	}

	if f.Rule != "dead-code" {
		t.Errorf("Rule: want %q got %q", "dead-code", f.Rule)
	}
	if f.Message != "unreachable function Foo" {
		t.Errorf("Message: want %q got %q", "unreachable function Foo", f.Message)
	}
	if len(f.Reasons) != 2 {
		t.Errorf("Reasons length: want 2 got %d", len(f.Reasons))
	}
	if f.Location.FilePath != "internal/foo/bar.go" {
		t.Errorf("Location.FilePath: want %q got %q", "internal/foo/bar.go", f.Location.FilePath)
	}
	if f.Location.StartByte != 10 || f.Location.EndByte != 20 {
		t.Errorf("Location bytes: want [10,20) got [%d,%d)", f.Location.StartByte, f.Location.EndByte)
	}
}

func TestSourceLocation_ZeroValueIsValid(t *testing.T) {
	t.Parallel()
	// A zero SourceLocation is permissible for file/package-level findings.
	var loc lang.SourceLocation
	f := lang.Finding{
		Rule:     "import-cycle",
		Message:  "cycle detected",
		Reasons:  []string{"pkgA imports pkgB which imports pkgA"},
		Location: loc,
	}
	if f.Location.FilePath != "" {
		t.Errorf("expected empty FilePath for zero SourceLocation")
	}
	if f.Location.StartByte != 0 {
		t.Errorf("expected zero StartByte for zero SourceLocation")
	}
}

// ---------- Finding.Validate ----------

func TestFinding_Validate(t *testing.T) {
	t.Parallel()
	validReasons := []string{"has a reason"}
	tests := []struct {
		name    string
		f       lang.Finding
		wantErr bool
	}{
		{
			name: "valid finding passes",
			f: lang.Finding{
				Rule:    "dead-code",
				Message: "unreachable function Foo",
				Reasons: validReasons,
			},
			wantErr: false,
		},
		{
			name: "valid finding with zero Location passes",
			f: lang.Finding{
				Rule:    "import-cycle",
				Message: "cycle detected",
				Reasons: validReasons,
				// Location is zero-value — permitted per Godoc.
			},
			wantErr: false,
		},
		{
			name: "empty Rule is rejected",
			f: lang.Finding{
				Rule:    "",
				Message: "something",
				Reasons: validReasons,
			},
			wantErr: true,
		},
		{
			name: "empty Message is rejected",
			f: lang.Finding{
				Rule:    "dead-code",
				Message: "",
				Reasons: validReasons,
			},
			wantErr: true,
		},
		{
			name: "nil Reasons is rejected",
			f: lang.Finding{
				Rule:    "dead-code",
				Message: "unreachable",
				Reasons: nil,
			},
			wantErr: true,
		},
		{
			name: "empty Reasons slice is rejected",
			f: lang.Finding{
				Rule:    "dead-code",
				Message: "unreachable",
				Reasons: []string{},
			},
			wantErr: true,
		},
	}
	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			err := tc.f.Validate()
			if tc.wantErr && err == nil {
				t.Fatalf("Validate() = nil, want error")
			}
			if !tc.wantErr && err != nil {
				t.Fatalf("Validate() = %v, want nil", err)
			}
		})
	}
}

// ---------- NoopAnalyzer ----------

func TestNoopAnalyzer_Constructs(t *testing.T) {
	t.Parallel()
	a, err := lang.NewNoopAnalyzer(bage.LangGo, "go")
	if err != nil {
		t.Fatalf("NewNoopAnalyzer: unexpected error: %v", err)
	}
	if a.Lang() != bage.LangGo {
		t.Errorf("Lang: want %v got %v", bage.LangGo, a.Lang())
	}
	if a.Name() != "go" {
		t.Errorf("Name: want %q got %q", "go", a.Name())
	}
}

func TestNoopAnalyzer_RejectsUnknownLang(t *testing.T) {
	t.Parallel()
	_, err := lang.NewNoopAnalyzer(bage.LangUnknown, "noop")
	if err == nil {
		t.Fatal("expected error for LangUnknown, got nil")
	}
}

func TestNoopAnalyzer_RejectsEmptyName(t *testing.T) {
	t.Parallel()
	_, err := lang.NewNoopAnalyzer(bage.LangGo, "")
	if err == nil {
		t.Fatal("expected error for empty name, got nil")
	}
}

func TestNoopAnalyzer_ChecksReturnNilFindings(t *testing.T) {
	t.Parallel()
	a, err := lang.NewNoopAnalyzer(bage.LangGo, "go")
	if err != nil {
		t.Fatalf("NewNoopAnalyzer: %v", err)
	}
	ctx := context.Background()

	input := lang.AnalysisInput{} // empty corpus — noop must handle gracefully
	checks := []struct {
		name string
		fn   func(context.Context, lang.AnalysisInput) ([]lang.Finding, error)
	}{
		{"Lint", a.Lint},
		{"Vet", a.Vet},
		{"DeadCode", a.DeadCode},
		{"Leak", a.Leak},
		{"Security", a.Security},
	}
	for _, tc := range checks {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			findings, err := tc.fn(ctx, input)
			if err != nil {
				t.Errorf("%s: unexpected error: %v", tc.name, err)
			}
			if len(findings) != 0 {
				t.Errorf("%s: want 0 findings got %d", tc.name, len(findings))
			}
		})
	}
}

// ---------- Registry ----------

func TestRegistry_RegisterAndLookup(t *testing.T) {
	t.Parallel()
	r := lang.NewRegistry()
	a, err := lang.NewNoopAnalyzer(bage.LangGo, "go")
	if err != nil {
		t.Fatalf("NewNoopAnalyzer: %v", err)
	}
	if err := r.Register(a); err != nil {
		t.Fatalf("Register: %v", err)
	}
	got, err := r.Lookup(bage.LangGo)
	if err != nil {
		t.Fatalf("Lookup: %v", err)
	}
	if got.Lang() != bage.LangGo {
		t.Errorf("Lookup returned analyzer for wrong lang: %v", got.Lang())
	}
	if got.Name() != "go" {
		t.Errorf("Lookup returned wrong name: %q", got.Name())
	}
}

func TestRegistry_LookupUnknown_Errors(t *testing.T) {
	t.Parallel()
	r := lang.NewRegistry()
	_, err := r.Lookup(bage.LangUnknown)
	if err == nil {
		t.Fatal("Lookup(LangUnknown): expected error, got nil")
	}
}

func TestRegistry_LookupUnregistered_Errors(t *testing.T) {
	t.Parallel()
	r := lang.NewRegistry()
	_, err := r.Lookup(bage.LangTypeScript)
	if err == nil {
		t.Fatal("Lookup(unregistered): expected error, got nil")
	}
}

func TestRegistry_DuplicateRegister_Errors(t *testing.T) {
	t.Parallel()
	r := lang.NewRegistry()
	a, _ := lang.NewNoopAnalyzer(bage.LangGo, "go")
	if err := r.Register(a); err != nil {
		t.Fatalf("first Register: %v", err)
	}
	a2, _ := lang.NewNoopAnalyzer(bage.LangGo, "go-dup")
	err := r.Register(a2)
	if err == nil {
		t.Fatal("duplicate Register: expected error, got nil")
	}
}

func TestRegistry_RegisterNil_Errors(t *testing.T) {
	t.Parallel()
	r := lang.NewRegistry()
	err := r.Register(nil)
	if err == nil {
		t.Fatal("Register(nil): expected error, got nil")
	}
}

func TestRegistry_RegisterUnknownLang_Errors(t *testing.T) {
	t.Parallel()
	r := lang.NewRegistry()
	// We need an Analyzer that reports LangUnknown — use a custom stub.
	stub := &unknownLangStub{}
	err := r.Register(stub)
	if err == nil {
		t.Fatal("Register(LangUnknown): expected error, got nil")
	}
}

func TestRegistry_LangForPath_KnownExt(t *testing.T) {
	t.Parallel()
	r := lang.NewRegistry()
	a, _ := lang.NewNoopAnalyzer(bage.LangGo, "go")
	if err := r.Register(a); err != nil {
		t.Fatalf("Register: %v", err)
	}
	got, err := r.LangForPath("internal/foo/bar.go")
	if err != nil {
		t.Fatalf("LangForPath: %v", err)
	}
	if got.Lang() != bage.LangGo {
		t.Errorf("LangForPath: want LangGo, got %v", got.Lang())
	}
}

func TestRegistry_LangForPath_UnregisteredExt_Errors(t *testing.T) {
	t.Parallel()
	r := lang.NewRegistry()
	// .py is LangPython; nothing registered.
	_, err := r.LangForPath("script.py")
	if err == nil {
		t.Fatal("LangForPath(unregistered): expected error, got nil")
	}
}

func TestRegistry_MultipleLanguages(t *testing.T) {
	t.Parallel()
	langs := []struct {
		lang bage.Lang
		name string
	}{
		{bage.LangGo, "go"},
		{bage.LangTypeScript, "typescript"},
		{bage.LangRust, "rust"},
	}
	r := lang.NewRegistry()
	for _, tc := range langs {
		a, err := lang.NewNoopAnalyzer(tc.lang, tc.name)
		if err != nil {
			t.Fatalf("NewNoopAnalyzer(%q): %v", tc.name, err)
		}
		if err := r.Register(a); err != nil {
			t.Fatalf("Register(%q): %v", tc.name, err)
		}
	}
	for _, tc := range langs {
		got, err := r.Lookup(tc.lang)
		if err != nil {
			t.Fatalf("Lookup(%q): %v", tc.name, err)
		}
		if got.Name() != tc.name {
			t.Errorf("Lookup(%q): got name %q", tc.name, got.Name())
		}
	}
}

// ---------- GoAnalyzer ----------

func TestGoAnalyzer_LangAndName(t *testing.T) {
	t.Parallel()
	a := lang.NewGoAnalyzer()
	if a.Lang() != bage.LangGo {
		t.Errorf("Lang: want LangGo got %v", a.Lang())
	}
	if a.Name() != "go" {
		t.Errorf("Name: want %q got %q", "go", a.Name())
	}
}

func TestGoAnalyzer_RegistersForLangGo(t *testing.T) {
	t.Parallel()
	r := lang.NewRegistry()
	a := lang.NewGoAnalyzer()
	if err := r.Register(a); err != nil {
		t.Fatalf("Register: %v", err)
	}
	got, err := r.Lookup(bage.LangGo)
	if err != nil {
		t.Fatalf("Lookup: %v", err)
	}
	if got.Lang() != bage.LangGo {
		t.Errorf("Lookup: wrong lang %v", got.Lang())
	}
	if got.Name() != "go" {
		t.Errorf("Lookup: wrong name %q", got.Name())
	}
}

func TestGoAnalyzer_Lint_MissingPackageDoc(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name         string
		input        lang.AnalysisInput
		wantFindings int
		wantRule     string
	}{
		{
			name: "file with exported decl and no doc is flagged",
			input: lang.AnalysisInput{
				Files: []ports.ParsedFile{
					{
						Path: "internal/foo/bar.go",
						Doc:  "", // no package doc
						Decls: []ports.Decl{
							{Name: "ExportedFunc", Kind: "function"},
						},
					},
				},
			},
			wantFindings: 1,
			wantRule:     "missing-package-doc",
		},
		{
			name: "file with package doc is not flagged",
			input: lang.AnalysisInput{
				Files: []ports.ParsedFile{
					{
						Path: "internal/foo/bar.go",
						Doc:  "Package foo implements the foo subsystem.",
						Decls: []ports.Decl{
							{Name: "ExportedFunc", Kind: "function"},
						},
					},
				},
			},
			wantFindings: 0,
		},
		{
			name: "file with only unexported decls and no doc is not flagged",
			input: lang.AnalysisInput{
				Files: []ports.ParsedFile{
					{
						Path: "internal/foo/bar.go",
						Doc:  "",
						Decls: []ports.Decl{
							{Name: "unexportedFunc", Kind: "function"},
							{Name: "anotherHelper", Kind: "function"},
						},
					},
				},
			},
			wantFindings: 0,
		},
		{
			name: "empty corpus returns no findings",
			input: lang.AnalysisInput{
				Files: nil,
			},
			wantFindings: 0,
		},
		{
			name: "multiple files: only undocumented+exported ones flagged",
			input: lang.AnalysisInput{
				Files: []ports.ParsedFile{
					{
						Path: "pkg/a/a.go",
						Doc:  "Package a is documented.",
						Decls: []ports.Decl{
							{Name: "TypeA", Kind: "type"},
						},
					},
					{
						Path: "pkg/b/b.go",
						Doc:  "", // missing doc, has exported decl
						Decls: []ports.Decl{
							{Name: "TypeB", Kind: "type"},
						},
					},
					{
						Path: "pkg/c/c.go",
						Doc:  "", // missing doc, unexported only — not flagged
						Decls: []ports.Decl{
							{Name: "helper", Kind: "function"},
						},
					},
				},
			},
			wantFindings: 1,
			wantRule:     "missing-package-doc",
		},
	}
	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			a := lang.NewGoAnalyzer()
			findings, err := a.Lint(context.Background(), tc.input)
			if err != nil {
				t.Fatalf("Lint: unexpected error: %v", err)
			}
			if len(findings) != tc.wantFindings {
				t.Errorf("findings count: want %d got %d (findings: %v)", tc.wantFindings, len(findings), findings)
			}
			if tc.wantRule != "" && len(findings) > 0 {
				if findings[0].Rule != tc.wantRule {
					t.Errorf("findings[0].Rule: want %q got %q", tc.wantRule, findings[0].Rule)
				}
				// Validate every returned finding satisfies the §6.12 contract.
				for i, f := range findings {
					if err := f.Validate(); err != nil {
						t.Errorf("findings[%d].Validate(): %v", i, err)
					}
				}
			}
		})
	}
}

func TestGoAnalyzer_Lint_ContextCancellation(t *testing.T) {
	t.Parallel()
	ctx, cancel := context.WithCancel(context.Background())
	cancel() // cancel immediately before calling Lint
	a := lang.NewGoAnalyzer()
	input := lang.AnalysisInput{
		Files: []ports.ParsedFile{
			{
				Path:  "pkg/a/a.go",
				Doc:   "",
				Decls: []ports.Decl{{Name: "ExportedThing", Kind: "type"}},
			},
		},
	}
	_, err := a.Lint(ctx, input)
	if err == nil {
		t.Fatal("Lint with cancelled context: expected error, got nil")
	}
}

func TestGoAnalyzer_NoopChecksReturnEmpty(t *testing.T) {
	t.Parallel()
	a := lang.NewGoAnalyzer()
	ctx := context.Background()
	input := lang.AnalysisInput{}

	checks := []struct {
		name string
		fn   func(context.Context, lang.AnalysisInput) ([]lang.Finding, error)
	}{
		{"Vet", a.Vet},
		{"DeadCode", a.DeadCode},
		{"Leak", a.Leak},
		{"Security", a.Security},
	}
	for _, tc := range checks {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			findings, err := tc.fn(ctx, input)
			if err != nil {
				t.Errorf("%s: unexpected error: %v", tc.name, err)
			}
			if len(findings) != 0 {
				t.Errorf("%s: want 0 findings got %d", tc.name, len(findings))
			}
		})
	}
}

// ---------- GoAnalyzer.Vet blank-import ----------

func TestGoAnalyzer_Vet_BlankImport(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name         string
		input        lang.AnalysisInput
		wantFindings int
		wantRule     string
	}{
		{
			name: "blank import emits one finding",
			input: lang.AnalysisInput{
				Files: []ports.ParsedFile{
					{
						Path: "pkg/a/a.go",
						Imports: []ports.Import{
							{Path: "net/http/pprof", Alias: "_"},
						},
					},
				},
			},
			wantFindings: 1,
			wantRule:     "blank-import",
		},
		{
			name: "aliased import (non-blank) emits no finding",
			input: lang.AnalysisInput{
				Files: []ports.ParsedFile{
					{
						Path: "pkg/a/a.go",
						Imports: []ports.Import{
							{Path: "encoding/json", Alias: "js"},
						},
					},
				},
			},
			wantFindings: 0,
		},
		{
			name: "unaliased import emits no finding",
			input: lang.AnalysisInput{
				Files: []ports.ParsedFile{
					{
						Path: "pkg/a/a.go",
						Imports: []ports.Import{
							{Path: "fmt", Alias: ""},
						},
					},
				},
			},
			wantFindings: 0,
		},
		{
			name: "test file with blank import is skipped",
			input: lang.AnalysisInput{
				Files: []ports.ParsedFile{
					{
						Path: "pkg/a/a_test.go",
						Imports: []ports.Import{
							{Path: "net/http/pprof", Alias: "_"},
						},
					},
				},
			},
			wantFindings: 0,
		},
		{
			name: "multiple blank imports each emit a finding",
			input: lang.AnalysisInput{
				Files: []ports.ParsedFile{
					{
						Path: "pkg/a/a.go",
						Imports: []ports.Import{
							{Path: "net/http/pprof", Alias: "_"},
							{Path: "github.com/lib/pq", Alias: "_"},
						},
					},
				},
			},
			wantFindings: 2,
			wantRule:     "blank-import",
		},
		{
			name: "empty corpus returns no findings",
			input: lang.AnalysisInput{
				Files: nil,
			},
			wantFindings: 0,
		},
	}
	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			a := lang.NewGoAnalyzer()
			findings, err := a.Vet(context.Background(), tc.input)
			if err != nil {
				t.Fatalf("Vet: unexpected error: %v", err)
			}
			if len(findings) != tc.wantFindings {
				t.Errorf("findings count: want %d got %d (findings: %v)", tc.wantFindings, len(findings), findings)
			}
			if tc.wantRule != "" {
				for i, f := range findings {
					if f.Rule != tc.wantRule {
						t.Errorf("findings[%d].Rule: want %q got %q", i, tc.wantRule, f.Rule)
					}
					if err := f.Validate(); err != nil {
						t.Errorf("findings[%d].Validate(): %v", i, err)
					}
				}
			}
		})
	}
}

func TestGoAnalyzer_Vet_BlankImport_CancelledCtx(t *testing.T) {
	t.Parallel()
	ctx, cancel := context.WithCancel(context.Background())
	cancel() // cancel immediately
	a := lang.NewGoAnalyzer()
	input := lang.AnalysisInput{
		Files: []ports.ParsedFile{
			{
				Path: "pkg/a/a.go",
				Imports: []ports.Import{
					{Path: "net/http/pprof", Alias: "_"},
				},
			},
		},
	}
	_, err := a.Vet(ctx, input)
	if err == nil {
		t.Fatal("Vet with cancelled context: expected error, got nil")
	}
}

// TestGoAnalyzer_Vet_BlankImport_RealParse validates the blank-import check
// against output from the real bage parser adapter so we know the Alias="_"
// convention actually matches what the parser populates.
func TestGoAnalyzer_Vet_BlankImport_RealParse(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	goFile := filepath.Join(dir, "blanks.go")
	content := `package blanks

import (
	"fmt"
	_ "net/http/pprof"
	js "encoding/json"
)

// Use keeps fmt and js referenced.
func Use() {
	fmt.Println(js.Marshal)
}
`
	if err := os.WriteFile(goFile, []byte(content), 0o644); err != nil {
		t.Fatalf("WriteFile: %v", err)
	}

	p := bageparser.NewParser()
	parsed, err := p.ParseFiles(context.Background(), []string{goFile})
	if err != nil {
		t.Fatalf("ParseFiles: %v", err)
	}
	if len(parsed) != 1 {
		t.Fatalf("expected 1 parsed file, got %d", len(parsed))
	}

	a := lang.NewGoAnalyzer()
	findings, err := a.Vet(context.Background(), lang.AnalysisInput{Files: parsed})
	if err != nil {
		t.Fatalf("Vet: %v", err)
	}

	// Exactly one blank import (net/http/pprof).
	if len(findings) != 1 {
		t.Fatalf("want 1 blank-import finding, got %d: %v", len(findings), findings)
	}
	if findings[0].Rule != "blank-import" {
		t.Errorf("Rule: want %q got %q", "blank-import", findings[0].Rule)
	}
	if err := findings[0].Validate(); err != nil {
		t.Errorf("finding.Validate(): %v", err)
	}
}

// ---------- GoAnalyzer.Lint missing-decl-doc ----------

func TestGoAnalyzer_Lint_MissingDeclDoc(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name         string
		input        lang.AnalysisInput
		wantFindings int
		wantRule     string
	}{
		{
			name: "exported function without doc is flagged",
			input: lang.AnalysisInput{
				Files: []ports.ParsedFile{
					{
						Path: "pkg/a/a.go",
						Doc:  "Package a does things.",
						Decls: []ports.Decl{
							{
								Name:      "ExportedFunc",
								Kind:      "function_declaration",
								Doc:       "",
								NameRange: ports.Range{Start: ports.Position{Line: 4}},
							},
						},
					},
				},
			},
			wantFindings: 1,
			wantRule:     "missing-decl-doc",
		},
		{
			name: "exported function with doc is not flagged",
			input: lang.AnalysisInput{
				Files: []ports.ParsedFile{
					{
						Path: "pkg/a/a.go",
						Doc:  "Package a.",
						Decls: []ports.Decl{
							{
								Name: "ExportedFunc",
								Kind: "function_declaration",
								Doc:  "ExportedFunc does the thing.",
							},
						},
					},
				},
			},
			wantFindings: 0,
		},
		{
			name: "unexported function without doc is not flagged",
			input: lang.AnalysisInput{
				Files: []ports.ParsedFile{
					{
						Path: "pkg/a/a.go",
						Decls: []ports.Decl{
							{
								Name: "unexportedFunc",
								Kind: "function_declaration",
								Doc:  "",
							},
						},
					},
				},
			},
			wantFindings: 0,
		},
		{
			name: "exported const without doc is not flagged (excluded kind)",
			input: lang.AnalysisInput{
				Files: []ports.ParsedFile{
					{
						Path: "pkg/a/a.go",
						Decls: []ports.Decl{
							{
								Name: "MaxRetries",
								Kind: "const_declaration",
								Doc:  "",
							},
						},
					},
				},
			},
			wantFindings: 0,
		},
		{
			name: "exported var without doc is not flagged (excluded kind)",
			input: lang.AnalysisInput{
				Files: []ports.ParsedFile{
					{
						Path: "pkg/a/a.go",
						Decls: []ports.Decl{
							{
								Name: "ErrNotFound",
								Kind: "var_declaration",
								Doc:  "",
							},
						},
					},
				},
			},
			wantFindings: 0,
		},
		{
			name: "exported type without doc is flagged",
			input: lang.AnalysisInput{
				Files: []ports.ParsedFile{
					{
						Path: "pkg/a/a.go",
						Decls: []ports.Decl{
							{
								Name:      "MyStruct",
								Kind:      "type_declaration",
								Doc:       "",
								NameRange: ports.Range{Start: ports.Position{Line: 9}},
							},
						},
					},
				},
			},
			wantFindings: 1,
			wantRule:     "missing-decl-doc",
		},
		{
			name: "exported method without doc is flagged",
			input: lang.AnalysisInput{
				Files: []ports.ParsedFile{
					{
						Path: "pkg/a/a.go",
						Decls: []ports.Decl{
							{
								Name:          "Method",
								Kind:          "method_declaration",
								ContainerType: "MyStruct",
								Doc:           "",
								NameRange:     ports.Range{Start: ports.Position{Line: 11}},
							},
						},
					},
				},
			},
			wantFindings: 1,
			wantRule:     "missing-decl-doc",
		},
		{
			name: "N undocumented exported decls emit N findings",
			input: lang.AnalysisInput{
				Files: []ports.ParsedFile{
					{
						Path: "pkg/a/a.go",
						Decls: []ports.Decl{
							{Name: "A", Kind: "function_declaration", Doc: ""},
							{Name: "B", Kind: "function_declaration", Doc: ""},
							{Name: "C", Kind: "type_declaration", Doc: ""},
						},
					},
				},
			},
			wantFindings: 3,
			wantRule:     "missing-decl-doc",
		},
		{
			name: "empty corpus returns no findings",
			input: lang.AnalysisInput{
				Files: nil,
			},
			wantFindings: 0,
		},
	}
	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			a := lang.NewGoAnalyzer()
			findings, err := a.Lint(context.Background(), tc.input)
			if err != nil {
				t.Fatalf("Lint: unexpected error: %v", err)
			}

			// Count only missing-decl-doc findings (filter out missing-package-doc).
			var declDocFindings []lang.Finding
			for _, f := range findings {
				if f.Rule == "missing-decl-doc" {
					declDocFindings = append(declDocFindings, f)
				}
			}

			if len(declDocFindings) != tc.wantFindings {
				t.Errorf("missing-decl-doc findings count: want %d got %d (all findings: %v)", tc.wantFindings, len(declDocFindings), findings)
			}
			if tc.wantRule != "" {
				for i, f := range declDocFindings {
					if f.Rule != tc.wantRule {
						t.Errorf("findings[%d].Rule: want %q got %q", i, tc.wantRule, f.Rule)
					}
					if err := f.Validate(); err != nil {
						t.Errorf("findings[%d].Validate(): %v", i, err)
					}
				}
			}
		})
	}
}

func TestGoAnalyzer_Lint_MissingDeclDoc_StartLine(t *testing.T) {
	t.Parallel()
	// Verify the 0-indexed -> 1-indexed conversion in StartLine.
	// NameRange.Start.Line = 4 (0-based) should yield StartLine = 5 (1-based).
	a := lang.NewGoAnalyzer()
	input := lang.AnalysisInput{
		Files: []ports.ParsedFile{
			{
				Path: "pkg/a/a.go",
				Decls: []ports.Decl{
					{
						Name:      "Exported",
						Kind:      "function_declaration",
						Doc:       "",
						NameRange: ports.Range{Start: ports.Position{Line: 4}},
					},
				},
			},
		},
	}
	findings, err := a.Lint(context.Background(), input)
	if err != nil {
		t.Fatalf("Lint: %v", err)
	}
	var f *lang.Finding
	for i := range findings {
		if findings[i].Rule == "missing-decl-doc" {
			f = &findings[i]
			break
		}
	}
	if f == nil {
		t.Fatal("expected a missing-decl-doc finding, got none")
	}
	const wantLine = 5 // 0-indexed 4 + 1 = 1-indexed 5
	if f.Location.StartLine != wantLine {
		t.Errorf("StartLine: want %d got %d", wantLine, f.Location.StartLine)
	}
}

// TestGoAnalyzer_Lint_MissingDeclDoc_RealParse validates the missing-decl-doc
// check against output from the real bage parser adapter so that Decl.Kind
// matching is validated against the tree-sitter-go grammar, not assumptions.
func TestGoAnalyzer_Lint_MissingDeclDoc_RealParse(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	goFile := filepath.Join(dir, "decls.go")
	// Exported function and type without doc, documented func, unexported func.
	content := `// Package decls is the test package.
package decls

// DocumentedFunc documents itself.
func DocumentedFunc() {}

func UndocumentedExported() {}

type UndocumentedType struct{}

// DocumentedType is documented.
type DocumentedType struct{}

func undocumentedUnexported() {}
`
	if err := os.WriteFile(goFile, []byte(content), 0o644); err != nil {
		t.Fatalf("WriteFile: %v", err)
	}

	p := bageparser.NewParser()
	parsed, err := p.ParseFiles(context.Background(), []string{goFile})
	if err != nil {
		t.Fatalf("ParseFiles: %v", err)
	}
	if len(parsed) != 1 {
		t.Fatalf("expected 1 parsed file, got %d", len(parsed))
	}

	a := lang.NewGoAnalyzer()
	allFindings, err := a.Lint(context.Background(), lang.AnalysisInput{Files: parsed})
	if err != nil {
		t.Fatalf("Lint: %v", err)
	}

	var declDocFindings []lang.Finding
	for _, f := range allFindings {
		if f.Rule == "missing-decl-doc" {
			declDocFindings = append(declDocFindings, f)
		}
	}

	// Expect exactly: UndocumentedExported (function), UndocumentedType (type).
	// DocumentedFunc and DocumentedType have doc comments; undocumentedUnexported
	// is unexported so it is not flagged.
	wantNames := map[string]bool{
		"UndocumentedExported": true,
		"UndocumentedType":     true,
	}
	gotNames := map[string]bool{}
	for _, f := range declDocFindings {
		// Extract the symbol name from the message: `exported <kind> "<name>" in file ...`
		// The first quoted token in the message is the symbol name.
		msg := f.Message
		start := 0
		for i := range msg {
			if msg[i] == '"' {
				start = i + 1
				break
			}
		}
		end := len(msg)
		for i := start; i < len(msg); i++ {
			if msg[i] == '"' {
				end = i
				break
			}
		}
		gotNames[msg[start:end]] = true
		if err := f.Validate(); err != nil {
			t.Errorf("finding.Validate(): %v", err)
		}
	}

	for name := range wantNames {
		if !gotNames[name] {
			t.Errorf("expected missing-decl-doc for %q but not in findings; got names: %v", name, gotNames)
		}
	}
	// DocumentedFunc and undocumentedUnexported must NOT be flagged.
	if gotNames["DocumentedFunc"] {
		t.Errorf("DocumentedFunc should not be flagged (it has a doc comment)")
	}
	if gotNames["undocumentedUnexported"] {
		t.Errorf("undocumentedUnexported should not be flagged (it is unexported)")
	}
}

// ---------- Helpers ----------

// unknownLangStub is a minimal Analyzer that reports LangUnknown, used to test
// Registry.Register's guard.
type unknownLangStub struct{}

func (u *unknownLangStub) Lang() bage.Lang { return bage.LangUnknown }
func (u *unknownLangStub) Name() string    { return "unknown-stub" }
func (u *unknownLangStub) Lint(_ context.Context, _ lang.AnalysisInput) ([]lang.Finding, error) {
	return nil, nil
}
func (u *unknownLangStub) Vet(_ context.Context, _ lang.AnalysisInput) ([]lang.Finding, error) {
	return nil, nil
}
func (u *unknownLangStub) DeadCode(_ context.Context, _ lang.AnalysisInput) ([]lang.Finding, error) {
	return nil, nil
}
func (u *unknownLangStub) Leak(_ context.Context, _ lang.AnalysisInput) ([]lang.Finding, error) {
	return nil, nil
}
func (u *unknownLangStub) Security(_ context.Context, _ lang.AnalysisInput) ([]lang.Finding, error) {
	return nil, nil
}

// Ensure unknownLangStub satisfies the interface at compile time.
var _ lang.Analyzer = (*unknownLangStub)(nil)
