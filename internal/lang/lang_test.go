package lang_test

import (
	"context"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/lang"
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

	checks := []struct {
		name string
		fn   func(context.Context) ([]lang.Finding, error)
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
			findings, err := tc.fn(ctx)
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

// ---------- Helpers ----------

// unknownLangStub is a minimal Analyzer that reports LangUnknown, used to test
// Registry.Register's guard.
type unknownLangStub struct{}

func (u *unknownLangStub) Lang() bage.Lang                              { return bage.LangUnknown }
func (u *unknownLangStub) Name() string                                 { return "unknown-stub" }
func (u *unknownLangStub) Lint(context.Context) ([]lang.Finding, error) { return nil, nil }
func (u *unknownLangStub) Vet(context.Context) ([]lang.Finding, error)  { return nil, nil }
func (u *unknownLangStub) DeadCode(context.Context) ([]lang.Finding, error) {
	return nil, nil
}
func (u *unknownLangStub) Leak(context.Context) ([]lang.Finding, error)     { return nil, nil }
func (u *unknownLangStub) Security(context.Context) ([]lang.Finding, error) { return nil, nil }

// Ensure unknownLangStub satisfies the interface at compile time.
var _ lang.Analyzer = (*unknownLangStub)(nil)
