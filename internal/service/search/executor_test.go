package search

import (
	"context"
	"encoding/json"
	"errors"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// stubStorage is a minimal ports.StoragePort that returns canned responses for
// Query and errors for every other method. It is only used by executor tests.
type stubStorage struct {
	queryFn func(ctx context.Context, query string, vars map[string]string) ([]byte, error)
}

// Query delegates to queryFn when set, else returns nil, nil.
func (s *stubStorage) Query(ctx context.Context, query string, vars map[string]string) ([]byte, error) {
	if s.queryFn != nil {
		return s.queryFn(ctx, query, vars)
	}
	return nil, nil
}

// All remaining StoragePort methods return errors so tests fail loudly if
// unexpected calls occur.
func (s *stubStorage) InstallSchema(_ context.Context) error {
	return errors.New("stub: InstallSchema not implemented")
}

func (s *stubStorage) WriteStructural(_ context.Context, _ core.StructuralBatch) error {
	return errors.New("stub: WriteStructural not implemented")
}

func (s *stubStorage) LookupProjects(_ context.Context, _ core.ArtifactRef, _ []string) (map[string]core.NodeMetadata, error) {
	return nil, errors.New("stub: LookupProjects not implemented")
}

func (s *stubStorage) LookupProjectsIntroduced(_ context.Context, _ core.ArtifactRef, _ []string) (map[string]core.NodeMetadata, error) {
	return nil, errors.New("stub: LookupProjectsIntroduced not implemented")
}

func (s *stubStorage) PreviousSnapshot(_ context.Context, _ core.ArtifactRef, _ int64) (int64, error) {
	return 0, errors.New("stub: PreviousSnapshot not implemented")
}

func (s *stubStorage) LookupPackages(_ context.Context, _ core.ArtifactRef, _ []string) (map[string]core.NodeMetadata, error) {
	return nil, errors.New("stub: LookupPackages not implemented")
}

func (s *stubStorage) LookupPackagesIntroduced(_ context.Context, _ core.ArtifactRef, _ []string) (map[string]core.NodeMetadata, error) {
	return nil, errors.New("stub: LookupPackagesIntroduced not implemented")
}

func (s *stubStorage) PackageIDsForFilePaths(_ context.Context, _ core.ArtifactRef, _ []string) ([]string, error) {
	return nil, errors.New("stub: PackageIDsForFilePaths not implemented")
}

func (s *stubStorage) EmptyPackageIDs(_ context.Context, _ core.ArtifactRef, _ []string) ([]string, error) {
	return nil, errors.New("stub: EmptyPackageIDs not implemented")
}

func (s *stubStorage) ProjectIDsForPackageIDs(_ context.Context, _ core.ArtifactRef, _ []string) ([]string, error) {
	return nil, errors.New("stub: ProjectIDsForPackageIDs not implemented")
}

func (s *stubStorage) EmptyProjectIDs(_ context.Context, _ core.ArtifactRef, _ []string) ([]string, error) {
	return nil, errors.New("stub: EmptyProjectIDs not implemented")
}

func (s *stubStorage) LookupBlocks(_ context.Context, _ core.ArtifactRef, _ []string) (map[string]core.NodeMetadata, error) {
	return nil, errors.New("stub: LookupBlocks not implemented")
}

func (s *stubStorage) LookupBlocksIntroduced(_ context.Context, _ core.ArtifactRef, _ []string) (map[string]core.NodeMetadata, error) {
	return nil, errors.New("stub: LookupBlocksIntroduced not implemented")
}

func (s *stubStorage) LoadOpenStructuralBatch(_ context.Context, _ core.ArtifactRef, _ []string, _ []string, _ []string) (core.StructuralBatch, error) {
	return core.StructuralBatch{}, errors.New("stub: LoadOpenStructuralBatch not implemented")
}

func (s *stubStorage) TouchOpenStructuralMetadata(_ context.Context, _ core.ArtifactRef, _ string, _ []string, _ []string, _ []string) (int, int, int, error) {
	return 0, 0, 0, errors.New("stub: TouchOpenStructuralMetadata not implemented")
}

func (s *stubStorage) CloseProjects(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ int64, _ int64) error {
	return errors.New("stub: CloseProjects not implemented")
}

func (s *stubStorage) CloseProjectsDefinition(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ string, _ int64, _ int64) error {
	return errors.New("stub: CloseProjectsDefinition not implemented")
}

func (s *stubStorage) ClosePackages(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ int64, _ int64) error {
	return errors.New("stub: ClosePackages not implemented")
}

func (s *stubStorage) ClosePackagesDefinition(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ string, _ int64, _ int64) error {
	return errors.New("stub: ClosePackagesDefinition not implemented")
}

func (s *stubStorage) CloseBlocks(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ int64, _ int64) error {
	return errors.New("stub: CloseBlocks not implemented")
}

func (s *stubStorage) CloseBlocksDefinition(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ string, _ int64, _ int64) error {
	return errors.New("stub: CloseBlocksDefinition not implemented")
}

func (s *stubStorage) DeleteRun(_ context.Context, _ core.ArtifactRef, _ string) error {
	return errors.New("stub: DeleteRun not implemented")
}

func (s *stubStorage) CloseFilePaths(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ int64) error {
	return errors.New("stub: CloseFilePaths not implemented")
}

func (s *stubStorage) CloseFilePathsDefinition(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ int64, _ string, _ int64) error {
	return errors.New("stub: CloseFilePathsDefinition not implemented")
}

func (s *stubStorage) WriteEnrichment(_ context.Context, _ []core.EnrichmentUpdate) error {
	return errors.New("stub: WriteEnrichment not implemented")
}

func (s *stubStorage) LoadBlockEnrichmentInputs(_ context.Context, _ core.ArtifactRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return nil, errors.New("stub: LoadBlockEnrichmentInputs not implemented")
}

func (s *stubStorage) LoadPackageEnrichmentInputs(_ context.Context, _ core.ArtifactRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return nil, errors.New("stub: LoadPackageEnrichmentInputs not implemented")
}

func (s *stubStorage) LoadProjectEnrichmentInputs(_ context.Context, _ core.ArtifactRef, _ []string, _ int64) (map[string]core.EnrichmentInput, error) {
	return nil, errors.New("stub: LoadProjectEnrichmentInputs not implemented")
}

func (s *stubStorage) LookupEnrichmentSnapshots(_ context.Context, _ core.ArtifactRef, _ []string, _ int64, _ core.EnrichmentNodeType) (map[string]core.EnrichmentSnapshot, error) {
	return nil, errors.New("stub: LookupEnrichmentSnapshots not implemented")
}

func (s *stubStorage) LoadArtifactMetadata(_ context.Context, _ core.ArtifactRef) (core.ArtifactMetadata, bool, error) {
	return core.ArtifactMetadata{}, false, errors.New("stub: LoadArtifactMetadata not implemented")
}

func (s *stubStorage) UpsertArtifactMetadata(_ context.Context, _ core.ArtifactMetadata) error {
	return errors.New("stub: UpsertArtifactMetadata not implemented")
}

func (s *stubStorage) LoadArtifactIndex(_ context.Context, _ string) (core.ArtifactIndex, bool, error) {
	return core.ArtifactIndex{}, false, errors.New("stub: LoadArtifactIndex not implemented")
}

func (s *stubStorage) UpsertArtifactIndex(_ context.Context, _ core.ArtifactIndex) error {
	return errors.New("stub: UpsertArtifactIndex not implemented")
}

func (s *stubStorage) DeleteArtifactIndex(_ context.Context, _ string) error {
	return errors.New("stub: DeleteArtifactIndex not implemented")
}

func (s *stubStorage) ClearRunID(_ context.Context, _ core.ArtifactRef, _ string) error {
	return errors.New("stub: ClearRunID not implemented")
}

func (s *stubStorage) CopyBranch(_ context.Context, _ core.ArtifactRef, _ core.ArtifactRef) error {
	return errors.New("stub: CopyBranch not implemented")
}

func (s *stubStorage) DeleteBranch(_ context.Context, _ core.ArtifactRef) error {
	return errors.New("stub: DeleteBranch not implemented")
}

// compile-time check that stubStorage satisfies the interface.
var _ ports.StoragePort = (*stubStorage)(nil)

// TestValidateSearchNodeType_Valid_ReturnsNil verifies that each recognised
// node_type value returns a nil error.
func TestValidateSearchNodeType_Valid_ReturnsNil(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name     string
		nodeType string
	}{
		{"block", "block"},
		{"package", "package"},
		{"project", "project"},
		{"any", "any"},
		{"BLOCK mixed case", "BLOCK"},
		{"Block mixed case", "Block"},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if err := ValidateSearchNodeType(tc.nodeType); err != nil {
				t.Errorf("ValidateSearchNodeType(%q) returned unexpected error: %v", tc.nodeType, err)
			}
		})
	}
}

// TestValidateSearchNodeType_Invalid_ReturnsError verifies that unrecognised
// values return a non-nil error.
func TestValidateSearchNodeType_Invalid_ReturnsError(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name     string
		nodeType string
	}{
		{"empty string", ""},
		{"unknown value", "blob"},
		{"whitespace only", "   "},
		{"partial match", "bloc"},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if err := ValidateSearchNodeType(tc.nodeType); err == nil {
				t.Errorf("ValidateSearchNodeType(%q) expected error, got nil", tc.nodeType)
			}
		})
	}
}

// TestDgraphTypeForSearch_Variants_ReturnsExpected verifies the node_type to
// Dgraph type mapping.
func TestDgraphTypeForSearch_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name     string
		nodeType string
		want     string
	}{
		{"block returns code.Block", "block", "code.Block"},
		{"package returns code.Package", "package", "code.Package"},
		{"project returns code.Project", "project", "code.Project"},
		{"any returns code.Block (default)", "any", "code.Block"},
		{"empty returns code.Block (default)", "", "code.Block"},
		{"unknown returns code.Block (default)", "blob", "code.Block"},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := DgraphTypeForSearch(tc.nodeType)
			if got != tc.want {
				t.Errorf("DgraphTypeForSearch(%q) = %q, want %q", tc.nodeType, got, tc.want)
			}
		})
	}
}

// TestEmbeddingPredicate_Variants_ReturnsExpected verifies the field to
// predicate name mapping.
func TestEmbeddingPredicate_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name  string
		field string
		want  string
	}{
		{"summary", "summary", "summary_embedding"},
		{"content", "content", "content_embedding"},
		{"docstring", "docstring", "docstring_embedding"},
		{"unknown defaults to docstring_embedding", "unknown", "docstring_embedding"},
		{"empty defaults to docstring_embedding", "", "docstring_embedding"},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := EmbeddingPredicate(tc.field)
			if got != tc.want {
				t.Errorf("EmbeddingPredicate(%q) = %q, want %q", tc.field, got, tc.want)
			}
		})
	}
}

// TestNormalizeKeywordFields_EmptyArtifactScoped_ReturnsDefaultsWithSummary
// verifies scope-aware defaults for artifact-scoped empty input.
func TestNormalizeKeywordFields_EmptyArtifactScoped_ReturnsDefaultsWithSummary(t *testing.T) {
	t.Parallel()
	got, err := NormalizeKeywordFields(nil, true)
	if err != nil {
		t.Fatalf("NormalizeKeywordFields(nil, true) unexpected error: %v", err)
	}
	want := []string{"summary", "docstring", "content"}
	if len(got) != len(want) {
		t.Fatalf("NormalizeKeywordFields(nil, true) = %v, want %v", got, want)
	}
	for i := range want {
		if got[i] != want[i] {
			t.Errorf("NormalizeKeywordFields(nil, true)[%d] = %q, want %q", i, got[i], want[i])
		}
	}
}

// TestNormalizeKeywordFields_EmptyNotScoped_ReturnsDefaultsWithoutSummary
// verifies scope-aware defaults for non-scoped empty input.
func TestNormalizeKeywordFields_EmptyNotScoped_ReturnsDefaultsWithoutSummary(t *testing.T) {
	t.Parallel()
	got, err := NormalizeKeywordFields(nil, false)
	if err != nil {
		t.Fatalf("NormalizeKeywordFields(nil, false) unexpected error: %v", err)
	}
	want := []string{"docstring", "content"}
	if len(got) != len(want) {
		t.Fatalf("NormalizeKeywordFields(nil, false) = %v, want %v", got, want)
	}
	for i := range want {
		if got[i] != want[i] {
			t.Errorf("NormalizeKeywordFields(nil, false)[%d] = %q, want %q", i, got[i], want[i])
		}
	}
}

// TestNormalizeKeywordFields_Variants_ReturnsExpected covers explicit inputs.
func TestNormalizeKeywordFields_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name           string
		fields         []string
		artifactScoped bool
		wantFields     []string
		wantErr        bool
	}{
		{
			name:           "single valid field",
			fields:         []string{"content"},
			artifactScoped: false,
			wantFields:     []string{"content"},
		},
		{
			name:           "all three fields",
			fields:         []string{"summary", "docstring", "content"},
			artifactScoped: true,
			wantFields:     []string{"summary", "docstring", "content"},
		},
		{
			name:           "duplicates are deduped",
			fields:         []string{"content", "content"},
			artifactScoped: false,
			wantFields:     []string{"content"},
		},
		{
			name:           "mixed case normalised",
			fields:         []string{"Content", "DOCSTRING"},
			artifactScoped: false,
			wantFields:     []string{"content", "docstring"},
		},
		{
			name:           "unknown field returns error",
			fields:         []string{"unknown"},
			artifactScoped: false,
			wantErr:        true,
		},
		{
			name:           "empty after filtering returns error",
			fields:         []string{"  "},
			artifactScoped: false,
			wantErr:        true,
		},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got, err := NormalizeKeywordFields(tc.fields, tc.artifactScoped)
			if tc.wantErr {
				if err == nil {
					t.Errorf("NormalizeKeywordFields(%v, %v) expected error, got nil", tc.fields, tc.artifactScoped)
				}
				return
			}
			if err != nil {
				t.Fatalf("NormalizeKeywordFields(%v, %v) unexpected error: %v", tc.fields, tc.artifactScoped, err)
			}
			if len(got) != len(tc.wantFields) {
				t.Fatalf("NormalizeKeywordFields(%v, %v) = %v, want %v", tc.fields, tc.artifactScoped, got, tc.wantFields)
			}
			for i := range tc.wantFields {
				if got[i] != tc.wantFields[i] {
					t.Errorf("NormalizeKeywordFields(%v, %v)[%d] = %q, want %q", tc.fields, tc.artifactScoped, i, got[i], tc.wantFields[i])
				}
			}
		})
	}
}

// TestTrimOuterBraces_Variants_ReturnsExpected verifies brace-stripping behavior.
func TestTrimOuterBraces_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name  string
		input string
		want  string
	}{
		{
			name:  "simple braces stripped",
			input: "{ results(func: type(code.Block)) { id } }",
			want:  "results(func: type(code.Block)) { id }",
		},
		{
			// TrimOuterBraces strips the TRAILING brace even when there's no
			// leading one — the source implementation trims prefix then suffix
			// independently. This matches the source at mcp_search.go:467-472.
			name:  "no leading brace trims trailing brace",
			input: "results(func: type(code.Block)) { id }",
			want:  "results(func: type(code.Block)) { id",
		},
		{
			name:  "whitespace trimmed",
			input: "  {  inner  }  ",
			want:  "inner",
		},
		{
			name:  "empty string unchanged",
			input: "",
			want:  "",
		},
		{
			name:  "brace only",
			input: "{}",
			want:  "",
		},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := TrimOuterBraces(tc.input)
			if got != tc.want {
				t.Errorf("TrimOuterBraces(%q) = %q, want %q", tc.input, got, tc.want)
			}
		})
	}
}

// TestNewService_ReturnsNonNil verifies that NewService constructs a non-nil Service.
func TestNewService_ReturnsNonNil(t *testing.T) {
	t.Parallel()
	svc := NewService(&stubStorage{})
	if svc == nil {
		t.Fatal("NewService returned nil")
	}
}

// TestKeywordSearch_InvalidNodeType_ReturnsError verifies that an unrecognised
// node_type causes KeywordSearch to return an error without hitting storage.
func TestKeywordSearch_InvalidNodeType_ReturnsError(t *testing.T) {
	t.Parallel()
	stub := &stubStorage{
		queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
			return nil, errors.New("storage should not be called")
		},
	}
	svc := NewService(stub)
	repoRef := core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: "main"}
	_, err := svc.KeywordSearch(context.Background(), repoRef, 0, "query", nil, "", "", "", "", "blob", 10)
	if err == nil {
		t.Fatal("KeywordSearch with invalid node_type expected error, got nil")
	}
}

// TestKeywordSearch_SummaryRequiresArtifactRef_ReturnsError verifies that
// requesting summary fields without an artifact_ref returns an error.
func TestKeywordSearch_SummaryRequiresArtifactRef_ReturnsError(t *testing.T) {
	t.Parallel()
	stub := &stubStorage{}
	svc := NewService(stub)
	emptyRef := core.ArtifactRef{}
	_, err := svc.KeywordSearch(context.Background(), emptyRef, 0, "query", []string{"summary"}, "", "", "", "", "block", 10)
	if err == nil {
		t.Fatal("KeywordSearch with summary and empty artifact_ref expected error, got nil")
	}
}

// TestKeywordSearch_StorageError_Propagates verifies that a storage error is
// wrapped and returned.
func TestKeywordSearch_StorageError_Propagates(t *testing.T) {
	t.Parallel()
	storageErr := errors.New("storage failure")
	stub := &stubStorage{
		queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
			return nil, storageErr
		},
	}
	svc := NewService(stub)
	repoRef := core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: "main"}
	_, err := svc.KeywordSearch(context.Background(), repoRef, 1, "query", nil, "", "", "", "", "block", 10)
	if err == nil {
		t.Fatal("KeywordSearch with storage error expected error, got nil")
	}
	if !errors.Is(err, storageErr) {
		t.Errorf("KeywordSearch error chain: want storageErr in chain, got %v", err)
	}
}

// TestKeywordSearch_HappyPath_ReturnsExecution verifies a basic happy-path: storage
// returns an empty but valid JSON response and the execution is decoded.
func TestKeywordSearch_HappyPath_ReturnsExecution(t *testing.T) {
	t.Parallel()
	emptyPayload := []byte(`{"data":{"results":[]}}`)
	stub := &stubStorage{
		queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
			return emptyPayload, nil
		},
	}
	svc := NewService(stub)
	repoRef := core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: "main"}
	exec, err := svc.KeywordSearch(context.Background(), repoRef, 1, "query", nil, "", "", "", "", "block", 10)
	if err != nil {
		t.Fatalf("KeywordSearch unexpected error: %v", err)
	}
	if string(exec.Source) != "keyword" {
		t.Errorf("KeywordSearch exec.Source = %q, want %q", exec.Source, "keyword")
	}
}

// TestVectorSearch_RequiresArtifactRef_ReturnsError verifies that vector search
// without an artifact_ref returns an error.
func TestVectorSearch_RequiresArtifactRef_ReturnsError(t *testing.T) {
	t.Parallel()
	stub := &stubStorage{}
	svc := NewService(stub)
	_, err := svc.VectorSearch(context.Background(), core.ArtifactRef{}, 0, "summary", []float32{0.1, 0.2}, "", "", "", "block", 10)
	if err == nil {
		t.Fatal("VectorSearch with empty artifact_ref expected error, got nil")
	}
}

// TestVectorSearch_EmptyVector_ReturnsError verifies that an empty pre-computed
// vector returns an error without hitting storage.
func TestVectorSearch_EmptyVector_ReturnsError(t *testing.T) {
	t.Parallel()
	stub := &stubStorage{
		queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
			return nil, errors.New("storage should not be called")
		},
	}
	svc := NewService(stub)
	repoRef := core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: "main"}
	_, err := svc.VectorSearch(context.Background(), repoRef, 0, "summary", nil, "", "", "", "block", 10)
	if err == nil {
		t.Fatal("VectorSearch with empty vector expected error, got nil")
	}
}

// TestVectorSearch_InvalidNodeType_ReturnsError verifies that an unrecognised
// node_type causes VectorSearch to return an error.
func TestVectorSearch_InvalidNodeType_ReturnsError(t *testing.T) {
	t.Parallel()
	stub := &stubStorage{}
	svc := NewService(stub)
	repoRef := core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: "main"}
	_, err := svc.VectorSearch(context.Background(), repoRef, 0, "summary", []float32{0.1, 0.2}, "", "", "", "blob", 10)
	if err == nil {
		t.Fatal("VectorSearch with invalid node_type expected error, got nil")
	}
}

// TestVectorSearch_StorageError_Propagates verifies that a storage error is returned.
func TestVectorSearch_StorageError_Propagates(t *testing.T) {
	t.Parallel()
	storageErr := errors.New("storage failure")
	stub := &stubStorage{
		queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
			return nil, storageErr
		},
	}
	svc := NewService(stub)
	repoRef := core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: "main"}
	_, err := svc.VectorSearch(context.Background(), repoRef, 1, "summary", []float32{0.1, 0.2}, "", "", "", "block", 10)
	if err == nil {
		t.Fatal("VectorSearch with storage error expected error, got nil")
	}
	if !errors.Is(err, storageErr) {
		t.Errorf("VectorSearch error chain: want storageErr in chain, got %v", err)
	}
}

// TestVectorSearch_HappyPath_ReturnsExecution verifies a basic happy-path for
// VectorSearch with a scoped artifact_ref.
func TestVectorSearch_HappyPath_ReturnsExecution(t *testing.T) {
	t.Parallel()
	emptyPayload := []byte(`{"data":{"results":[]}}`)
	stub := &stubStorage{
		queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
			return emptyPayload, nil
		},
	}
	svc := NewService(stub)
	repoRef := core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: "main"}
	exec, err := svc.VectorSearch(context.Background(), repoRef, 1, "summary", []float32{0.1, 0.2}, "", "", "", "block", 10)
	if err != nil {
		t.Fatalf("VectorSearch unexpected error: %v", err)
	}
	if string(exec.Source) != "vector" {
		t.Errorf("VectorSearch exec.Source = %q, want %q", exec.Source, "vector")
	}
}

// TestRawDQL_EmptyQuery_ReturnsError is not in the spec but guards nil returns.
// Per the source handleDQLQuery:287 empty query is an error.
func TestRawDQL_StorageError_Propagates(t *testing.T) {
	t.Parallel()
	storageErr := errors.New("dql storage failure")
	stub := &stubStorage{
		queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
			return nil, storageErr
		},
	}
	svc := NewService(stub)
	_, err := svc.RawDQL(context.Background(), "{ q(func: type(code.Block)) { id } }", nil)
	if err == nil {
		t.Fatal("RawDQL with storage error expected error, got nil")
	}
	if !errors.Is(err, storageErr) {
		t.Errorf("RawDQL error chain: want storageErr in chain, got %v", err)
	}
}

// TestRawDQL_HappyPath_ReturnsRaw verifies that a successful query returns the
// raw Dgraph payload as json.RawMessage.
func TestRawDQL_HappyPath_ReturnsRaw(t *testing.T) {
	t.Parallel()
	payload := []byte(`{"data":{"q":[{"id":"abc"}]}}`)
	stub := &stubStorage{
		queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
			return payload, nil
		},
	}
	svc := NewService(stub)
	raw, err := svc.RawDQL(context.Background(), "{ q(func: type(code.Block)) { id } }", nil)
	if err != nil {
		t.Fatalf("RawDQL unexpected error: %v", err)
	}
	if !json.Valid(raw) {
		t.Errorf("RawDQL returned invalid JSON: %s", raw)
	}
}

// TestRawDQL_VarsNormalized_PrefixAdded verifies that vars without $-prefix are
// normalized by the service before being passed to storage.
func TestRawDQL_VarsNormalized_PrefixAdded(t *testing.T) {
	t.Parallel()
	var capturedVars map[string]string
	stub := &stubStorage{
		queryFn: func(_ context.Context, _ string, vars map[string]string) ([]byte, error) {
			capturedVars = vars
			return []byte(`{"data":{}}`), nil
		},
	}
	svc := NewService(stub)
	vars := map[string]string{"type": "code.Block"}
	_, err := svc.RawDQL(context.Background(), "query Q($type: string) { q(func: type($type)) { id } }", vars)
	if err != nil {
		t.Fatalf("RawDQL unexpected error: %v", err)
	}
	if _, ok := capturedVars["$type"]; !ok {
		t.Errorf("RawDQL did not normalize var key: got %v", capturedVars)
	}
}

// TestRawDQL_VarsAlreadyPrefixed_PassedThrough verifies that $-prefixed vars
// are not double-prefixed by the internal normalization.
func TestRawDQL_VarsAlreadyPrefixed_PassedThrough(t *testing.T) {
	t.Parallel()
	var capturedVars map[string]string
	stub := &stubStorage{
		queryFn: func(_ context.Context, _ string, vars map[string]string) ([]byte, error) {
			capturedVars = vars
			return []byte(`{"data":{}}`), nil
		},
	}
	svc := NewService(stub)
	vars := map[string]string{"$type": "code.Block"}
	_, err := svc.RawDQL(context.Background(), "{ q(func: type($type)) { id } }", vars)
	if err != nil {
		t.Fatalf("RawDQL unexpected error: %v", err)
	}
	if v, ok := capturedVars["$type"]; !ok || v != "code.Block" {
		t.Errorf("RawDQL modified already-prefixed key: got %v", capturedVars)
	}
	if _, bad := capturedVars["$$type"]; bad {
		t.Errorf("RawDQL double-prefixed var key: got %v", capturedVars)
	}
}

// TestRawDQL_NilVars_PassedNilToStorage verifies that nil vars produce a nil
// map passed to storage.
func TestRawDQL_NilVars_PassedNilToStorage(t *testing.T) {
	t.Parallel()
	var capturedVars map[string]string
	stub := &stubStorage{
		queryFn: func(_ context.Context, _ string, vars map[string]string) ([]byte, error) {
			capturedVars = vars
			return []byte(`{"data":{}}`), nil
		},
	}
	svc := NewService(stub)
	_, err := svc.RawDQL(context.Background(), "{ q(func: type(code.Block)) { id } }", nil)
	if err != nil {
		t.Fatalf("RawDQL unexpected error: %v", err)
	}
	if capturedVars != nil {
		t.Errorf("RawDQL with nil vars should pass nil to storage, got %v", capturedVars)
	}
}

// TestKeywordSearch_AnyNodeType_HappyPath exercises the "any" node_type branch
// that fans out to blocks/packages/projects sub-queries.
func TestKeywordSearch_AnyNodeType_HappyPath(t *testing.T) {
	t.Parallel()
	emptyPayload := []byte(`{"data":{"blocks":[],"packages":[],"projects":[]}}`)
	stub := &stubStorage{
		queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
			return emptyPayload, nil
		},
	}
	svc := NewService(stub)
	repoRef := core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: "main"}
	exec, err := svc.KeywordSearch(context.Background(), repoRef, 1, "query", nil, "", "", "", "", "any", 10)
	if err != nil {
		t.Fatalf("KeywordSearch (any) unexpected error: %v", err)
	}
	if string(exec.Source) != "keyword" {
		t.Errorf("KeywordSearch (any) exec.Source = %q, want %q", exec.Source, "keyword")
	}
	if exec.NodeType != "any" {
		t.Errorf("KeywordSearch (any) exec.NodeType = %q, want %q", exec.NodeType, "any")
	}
}

// TestVectorSearch_AnyNodeType_HappyPath exercises the "any" node_type branch
// for vector search.
func TestVectorSearch_AnyNodeType_HappyPath(t *testing.T) {
	t.Parallel()
	emptyPayload := []byte(`{"data":{"blocks":[],"packages":[],"projects":[]}}`)
	stub := &stubStorage{
		queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
			return emptyPayload, nil
		},
	}
	svc := NewService(stub)
	repoRef := core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: "main"}
	exec, err := svc.VectorSearch(context.Background(), repoRef, 1, "content", []float32{0.1, 0.2, 0.3}, "", "", "", "any", 10)
	if err != nil {
		t.Fatalf("VectorSearch (any) unexpected error: %v", err)
	}
	if string(exec.Source) != "vector" {
		t.Errorf("VectorSearch (any) exec.Source = %q, want %q", exec.Source, "vector")
	}
}

// TestKeywordSearch_IncludeSummaryWithRepoRef_HappyPath verifies that a
// keyword search with "summary" in fields succeeds when artifact_ref is set.
func TestKeywordSearch_IncludeSummaryWithRepoRef_HappyPath(t *testing.T) {
	t.Parallel()
	emptyPayload := []byte(`{"data":{"results":[]}}`)
	stub := &stubStorage{
		queryFn: func(_ context.Context, _ string, _ map[string]string) ([]byte, error) {
			return emptyPayload, nil
		},
	}
	svc := NewService(stub)
	repoRef := core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: "main"}
	exec, err := svc.KeywordSearch(context.Background(), repoRef, 1, "query", []string{"summary"}, "", "", "", "", "block", 10)
	if err != nil {
		t.Fatalf("KeywordSearch with summary unexpected error: %v", err)
	}
	if !containsStr(exec.KeywordFields, "summary") {
		t.Errorf("KeywordSearch exec.KeywordFields = %v, expected 'summary' to be present", exec.KeywordFields)
	}
}

// containsStr is a test-local helper to avoid importing the normalize package
// purely for test assertions.
func containsStr(ss []string, target string) bool {
	for _, s := range ss {
		if s == target {
			return true
		}
	}
	return false
}
