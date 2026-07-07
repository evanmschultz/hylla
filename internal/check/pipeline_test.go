package check

import (
	"context"
	"encoding/json"
	"errors"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/lang"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/hylla-io/bage/pkg/bage"
)

// dirtyGoFile is a ParsedFile that the GoAnalyzer.Lint missing-package-doc check
// flags: it declares an exported symbol and carries no package doc.
func dirtyGoFile() ports.ParsedFile {
	return ports.ParsedFile{
		URI:   "file:///repo/foo.go",
		Path:  "/repo/foo.go",
		Doc:   "",
		Decls: []ports.Decl{{Name: "Exported", Kind: "function"}},
	}
}

// cleanGoFile is a ParsedFile the Lint check does NOT flag: it carries a package
// doc comment, so the missing-package-doc condition is not met.
func cleanGoFile() ports.ParsedFile {
	return ports.ParsedFile{
		URI:   "file:///repo/bar.go",
		Path:  "/repo/bar.go",
		Doc:   "Package bar does things.",
		Decls: []ports.Decl{{Name: "AlsoExported", Kind: "function"}},
	}
}

// stubAnalyzer is a thin test seam: a configurable Analyzer whose check methods
// return caller-supplied findings/errors. Used to drive fail-loud and
// error-propagation paths that the concrete GoAnalyzer cannot reach.
type stubAnalyzer struct {
	name        string
	lintFinding *lang.Finding
	lintErr     error
}

func (s *stubAnalyzer) Lang() bage.Lang { return bage.LangGo }
func (s *stubAnalyzer) Name() string    { return s.name }

func (s *stubAnalyzer) Lint(_ context.Context, _ lang.AnalysisInput) ([]lang.Finding, error) {
	if s.lintErr != nil {
		return nil, s.lintErr
	}
	if s.lintFinding != nil {
		return []lang.Finding{*s.lintFinding}, nil
	}
	return nil, nil
}

func (s *stubAnalyzer) Vet(_ context.Context, _ lang.AnalysisInput) ([]lang.Finding, error) {
	return nil, nil
}

func (s *stubAnalyzer) DeadCode(_ context.Context, _ lang.AnalysisInput) ([]lang.Finding, error) {
	return nil, nil
}

func (s *stubAnalyzer) Leak(_ context.Context, _ lang.AnalysisInput) ([]lang.Finding, error) {
	return nil, nil
}

func (s *stubAnalyzer) Security(_ context.Context, _ lang.AnalysisInput) ([]lang.Finding, error) {
	return nil, nil
}

var _ lang.Analyzer = (*stubAnalyzer)(nil)

func TestPipelineRun_GoAnalyzerDirtyFile_FlagsMissingPackageDoc(t *testing.T) {
	p, err := NewPipeline(lang.NewGoAnalyzer())
	if err != nil {
		t.Fatalf("NewPipeline: unexpected error: %v", err)
	}
	log, err := p.Run(context.Background(), lang.AnalysisInput{Files: []ports.ParsedFile{dirtyGoFile()}})
	if err != nil {
		t.Fatalf("Run: unexpected error: %v", err)
	}
	if len(log.Runs) != 1 {
		t.Fatalf("Run: expected exactly 1 run, got %d", len(log.Runs))
	}
	results := log.Runs[0].Results
	if len(results) != 1 {
		t.Fatalf("Run: expected exactly 1 result, got %d", len(results))
	}
	got := results[0]
	if got.RuleID != "missing-package-doc" {
		t.Errorf("RuleID = %q, want %q", got.RuleID, "missing-package-doc")
	}
	if got.Message.Text == "" {
		t.Error("Message.Text is empty, want non-empty")
	}
	if len(got.Locations) != 1 {
		t.Fatalf("expected 1 location, got %d", len(got.Locations))
	}
	if uri := got.Locations[0].PhysicalLocation.ArtifactLocation.URI; uri != "file:///repo/foo.go" {
		t.Errorf("artifactLocation.uri = %q, want %q", uri, "file:///repo/foo.go")
	}
}

func TestPipelineRun_GoAnalyzerCleanFile_NoFindings(t *testing.T) {
	p, err := NewPipeline(lang.NewGoAnalyzer())
	if err != nil {
		t.Fatalf("NewPipeline: unexpected error: %v", err)
	}
	log, err := p.Run(context.Background(), lang.AnalysisInput{Files: []ports.ParsedFile{cleanGoFile()}})
	if err != nil {
		t.Fatalf("Run: unexpected error: %v", err)
	}
	if len(log.Runs) != 1 {
		t.Fatalf("expected 1 run, got %d", len(log.Runs))
	}
	if got := len(log.Runs[0].Results); got != 0 {
		t.Errorf("expected 0 results for clean file, got %d", got)
	}
}

func TestPipelineRun_EmptyInput_EmptyRun(t *testing.T) {
	p, err := NewPipeline(lang.NewGoAnalyzer())
	if err != nil {
		t.Fatalf("NewPipeline: unexpected error: %v", err)
	}
	log, err := p.Run(context.Background(), lang.AnalysisInput{})
	if err != nil {
		t.Fatalf("Run: unexpected error: %v", err)
	}
	if len(log.Runs) != 1 {
		t.Fatalf("expected 1 run, got %d", len(log.Runs))
	}
	if got := len(log.Runs[0].Results); got != 0 {
		t.Errorf("expected 0 results for empty input, got %d", got)
	}
}

func TestPipelineRun_InvalidFinding_FailsLoud(t *testing.T) {
	// A finding with empty Reasons violates the §6.12 falsifiable contract; the
	// pipeline must abort the run rather than emit it.
	stub := &stubAnalyzer{
		name:        "stub",
		lintFinding: &lang.Finding{Rule: "bad", Message: "no reasons", Reasons: nil},
	}
	p, err := NewPipeline(stub)
	if err != nil {
		t.Fatalf("NewPipeline: unexpected error: %v", err)
	}
	_, err = p.Run(context.Background(), lang.AnalysisInput{})
	if err == nil {
		t.Fatal("Run: expected error for invalid finding, got nil")
	}
	if !strings.Contains(err.Error(), "invalid finding") {
		t.Errorf("error = %q, want it to mention an invalid finding", err.Error())
	}
}

func TestPipelineRun_CheckError_Propagates(t *testing.T) {
	sentinel := errors.New("boom")
	stub := &stubAnalyzer{name: "stub", lintErr: sentinel}
	p, err := NewPipeline(stub)
	if err != nil {
		t.Fatalf("NewPipeline: unexpected error: %v", err)
	}
	_, err = p.Run(context.Background(), lang.AnalysisInput{})
	if err == nil {
		t.Fatal("Run: expected error from failing check, got nil")
	}
	if !errors.Is(err, sentinel) {
		t.Errorf("error = %v, want it to wrap the sentinel via %%w", err)
	}
}

func TestNewPipeline_NilAnalyzer_FailsLoud(t *testing.T) {
	_, err := NewPipeline(lang.NewGoAnalyzer(), nil)
	if err == nil {
		t.Fatal("NewPipeline: expected error for nil analyzer, got nil")
	}
	if !strings.Contains(err.Error(), "nil") {
		t.Errorf("error = %q, want it to mention nil", err.Error())
	}
}

func TestNewPipelineFromRegistry_ResolvesAndRuns(t *testing.T) {
	reg := lang.NewRegistry()
	if err := reg.Register(lang.NewGoAnalyzer()); err != nil {
		t.Fatalf("Register: unexpected error: %v", err)
	}
	p, err := NewPipelineFromRegistry(reg, bage.LangGo)
	if err != nil {
		t.Fatalf("NewPipelineFromRegistry: unexpected error: %v", err)
	}
	log, err := p.Run(context.Background(), lang.AnalysisInput{Files: []ports.ParsedFile{dirtyGoFile()}})
	if err != nil {
		t.Fatalf("Run: unexpected error: %v", err)
	}
	if got := len(log.Runs[0].Results); got != 1 {
		t.Errorf("expected 1 result via registry-driven pipeline, got %d", got)
	}
}

func TestNewPipelineFromRegistry_UnregisteredLang_FailsLoud(t *testing.T) {
	reg := lang.NewRegistry()
	_, err := NewPipelineFromRegistry(reg, bage.LangGo)
	if err == nil {
		t.Fatal("NewPipelineFromRegistry: expected error for unregistered lang, got nil")
	}
}

func TestPipelineRunJSON_EmitsSARIFShape(t *testing.T) {
	p, err := NewPipeline(lang.NewGoAnalyzer())
	if err != nil {
		t.Fatalf("NewPipeline: unexpected error: %v", err)
	}
	data, err := p.RunJSON(context.Background(), lang.AnalysisInput{Files: []ports.ParsedFile{dirtyGoFile()}})
	if err != nil {
		t.Fatalf("RunJSON: unexpected error: %v", err)
	}

	// Round-trip back into the typed shape to assert the SARIF skeleton.
	var got SARIFLog
	if err := json.Unmarshal(data, &got); err != nil {
		t.Fatalf("Unmarshal SARIF JSON: %v", err)
	}
	if got.Version != "2.1.0" {
		t.Errorf("version = %q, want %q", got.Version, "2.1.0")
	}
	if got.Schema == "" {
		t.Error("$schema is empty, want non-empty")
	}
	if len(got.Runs) != 1 {
		t.Fatalf("expected 1 run, got %d", len(got.Runs))
	}
	if name := got.Runs[0].Tool.Driver.Name; name != "hylla" {
		t.Errorf("tool.driver.name = %q, want %q", name, "hylla")
	}
	if len(got.Runs[0].Results) != 1 {
		t.Fatalf("expected 1 result, got %d", len(got.Runs[0].Results))
	}

	// Assert the raw JSON carries the SARIF physicalLocation key path so the
	// serialization shape (not just the typed round-trip) is verified.
	raw := string(data)
	for _, key := range []string{"\"$schema\"", "\"ruleId\"", "\"physicalLocation\"", "\"artifactLocation\""} {
		if !strings.Contains(raw, key) {
			t.Errorf("SARIF JSON missing expected key %s", key)
		}
	}
	// The missing-package-doc finding carries no line number (file-level); the
	// region must be ABSENT — SARIF 2.1.0 §3.28.4 forbids startLine: 0.
	if strings.Contains(raw, "\"startLine\"") {
		t.Errorf("SARIF JSON contains \"startLine\" for a file-level finding; region must be omitted when StartLine==0")
	}
	// The schema URI must be the canonical SchemaStore URI (not a hallucinated domain).
	wantSchema := "https://json.schemastore.org/sarif-2.1.0.json"
	if !strings.Contains(raw, wantSchema) {
		t.Errorf("SARIF JSON schema URI = not %q; got raw JSON: %s", wantSchema, raw[:min(200, len(raw))])
	}
	// artifactLocation.uri must use file:// scheme, not a raw OS path.
	if strings.Contains(raw, `"uri": "/`) {
		t.Errorf("SARIF JSON artifactLocation.uri contains raw OS path; expected file:// URI")
	}
}

// TestSARIFConformance_SchemaURI_IsCanonicalSchemaStore is a regression test
// for the hallucinated $schema domain defect: the old constant used
// "json.schemastruct.org" (a non-existent domain). This test asserts the
// canonical SchemaStore URI and would FAIL if the constant reverted.
func TestSARIFConformance_SchemaURI_IsCanonicalSchemaStore(t *testing.T) {
	if sarifSchema != "https://json.schemastore.org/sarif-2.1.0.json" {
		t.Errorf("sarifSchema = %q; want canonical SchemaStore URI %q (not schemastruct.org)", sarifSchema, "https://json.schemastore.org/sarif-2.1.0.json")
	}
	if strings.Contains(sarifSchema, "schemastruct") {
		t.Errorf("sarifSchema contains the hallucinated domain 'schemastruct'; must be 'schemastore'")
	}
}

// TestSARIFConformance_StartLine_ZeroEmitsNoRegion is a regression test for
// the startLine:0 SARIF-invalid emission defect. SARIF 2.1.0 §3.28.4 requires
// startLine >= 1 when the region object is present; file-level findings
// (StartLine==0) must OMIT the region entirely.
//
// The stub emits a finding with FilePath set but StartLine==0 (the zero value),
// which is the exact condition that previously produced spec-invalid output.
func TestSARIFConformance_StartLine_ZeroEmitsNoRegion(t *testing.T) {
	stub := &stubAnalyzer{
		name: "stub",
		lintFinding: &lang.Finding{
			Rule:    "test-rule",
			Message: "file-level finding",
			Reasons: []string{"file has no package doc"},
			Location: lang.SourceLocation{
				FilePath: "/repo/bad.go",
				// StartLine is intentionally zero — embedded core.Position zero-value.
			},
		},
	}
	p, err := NewPipeline(stub)
	if err != nil {
		t.Fatalf("NewPipeline: %v", err)
	}
	data, err := p.RunJSON(context.Background(), lang.AnalysisInput{})
	if err != nil {
		t.Fatalf("RunJSON: %v", err)
	}
	raw := string(data)
	// Region must be absent — startLine:0 is spec-invalid.
	if strings.Contains(raw, "\"startLine\"") {
		t.Errorf("SARIF JSON contains startLine for a zero-StartLine finding; region must be omitted (SARIF §3.28.4)")
	}
	if strings.Contains(raw, "\"region\"") {
		t.Errorf("SARIF JSON contains region object for a zero-StartLine finding; must be omitted entirely")
	}

	// Also assert that a finding WITH a valid StartLine DOES emit the region.
	stub2 := &stubAnalyzer{
		name: "stub2",
		lintFinding: &lang.Finding{
			Rule:     "test-rule",
			Message:  "line-level finding",
			Reasons:  []string{"line 5 has a problem"},
			Location: lang.SourceLocation{FilePath: "/repo/bad.go"},
		},
	}
	// Manually set StartLine via the promoted field from core.Position.
	stub2.lintFinding.Location.StartLine = 5

	p2, err := NewPipeline(stub2)
	if err != nil {
		t.Fatalf("NewPipeline(stub2): %v", err)
	}
	data2, err := p2.RunJSON(context.Background(), lang.AnalysisInput{})
	if err != nil {
		t.Fatalf("RunJSON(stub2): %v", err)
	}

	var log SARIFLog
	if err := json.Unmarshal(data2, &log); err != nil {
		t.Fatalf("Unmarshal SARIF: %v", err)
	}
	if len(log.Runs[0].Results) != 1 {
		t.Fatalf("expected 1 result, got %d", len(log.Runs[0].Results))
	}
	region := log.Runs[0].Results[0].Locations[0].PhysicalLocation.Region
	if region == nil {
		t.Fatal("Region is nil for a finding with StartLine=5; region must be present")
	}
	if region.StartLine < 1 {
		t.Errorf("Region.StartLine = %d; SARIF §3.28.4 requires >= 1", region.StartLine)
	}
}

// TestSARIFConformance_ArtifactLocation_UsesFileURI is a regression test for
// the raw OS path defect: findingToResult previously emitted the FilePath
// directly as artifactLocation.uri. SARIF 2.1.0 §3.4.2 requires a URI.
func TestSARIFConformance_ArtifactLocation_UsesFileURI(t *testing.T) {
	tests := []struct {
		name     string
		filePath string
		wantURI  string
	}{
		{
			name:     "absolute unix path converts to file URI",
			filePath: "/repo/pkg/foo.go",
			wantURI:  "file:///repo/pkg/foo.go",
		},
		{
			name:     "path already file URI is passed through unchanged",
			filePath: "file:///already/a/uri.go",
			wantURI:  "file:///already/a/uri.go",
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			got := filePathToURI(tc.filePath)
			if got != tc.wantURI {
				t.Errorf("filePathToURI(%q) = %q, want %q", tc.filePath, got, tc.wantURI)
			}
		})
	}

	// End-to-end: the URI must flow from FilePath through findingToResult and
	// into the marshalled SARIF document.
	stub := &stubAnalyzer{
		name: "stub",
		lintFinding: &lang.Finding{
			Rule:     "raw-path-check",
			Message:  "should use file URI",
			Reasons:  []string{"artifactLocation.uri must be a URI not a raw path"},
			Location: lang.SourceLocation{FilePath: "/src/main.go"},
		},
	}
	p, err := NewPipeline(stub)
	if err != nil {
		t.Fatalf("NewPipeline: %v", err)
	}
	data, err := p.RunJSON(context.Background(), lang.AnalysisInput{})
	if err != nil {
		t.Fatalf("RunJSON: %v", err)
	}

	var log SARIFLog
	if err := json.Unmarshal(data, &log); err != nil {
		t.Fatalf("Unmarshal: %v", err)
	}
	uri := log.Runs[0].Results[0].Locations[0].PhysicalLocation.ArtifactLocation.URI
	if !strings.HasPrefix(uri, "file://") {
		t.Errorf("artifactLocation.uri = %q; want file:// URI prefix", uri)
	}
	if uri != "file:///src/main.go" {
		t.Errorf("artifactLocation.uri = %q; want %q", uri, "file:///src/main.go")
	}
}
