package dgraph

import (
	"context"
	"errors"
	"regexp"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// intPtr is a helper for test struct literals; converts an int to *int.
// Useful for jsonRow position fields which are now *int pointers.
func intPtr(v int) *int {
	return &v
}

// TestReadNode_ClosedGuardFiresFirst verifies the AC A2 invariant: the first
// executable line of ReadNode is the checkOpen guard. A closed adapter must
// return errClosed BEFORE any validation runs, so a closed adapter receiving
// an empty ArtifactID returns errClosed (not a validation error). This pins
// the ordering AC A2 demands.
func TestReadNode_ClosedGuardFiresFirst(t *testing.T) {
	t.Parallel()

	a := &Adapter{}
	a.closed.Store(true)

	// Empty ArtifactID would otherwise trigger validation; with closed=true
	// the guard fires first and we get errClosed.
	got, err := a.ReadNode(context.Background(), core.ArtifactRef{}, "")
	if !errors.Is(err, errClosed) {
		t.Fatalf("expected errClosed, got %v", err)
	}
	if got != (ports.Node{}) {
		t.Fatalf("expected zero-value Node on closed-guard fire, got %#v", got)
	}
}

// TestReadNode_NilReceiverReturnsClosed verifies the defer-Close-after-failed-
// NewAdapter pattern: a nil receiver returns errClosed via checkOpen, never
// panics.
func TestReadNode_NilReceiverReturnsClosed(t *testing.T) {
	t.Parallel()

	var a *Adapter
	got, err := a.ReadNode(context.Background(), core.ArtifactRef{ArtifactID: "x"}, "id")
	if !errors.Is(err, errClosed) {
		t.Fatalf("expected errClosed on nil receiver, got %v", err)
	}
	if got != (ports.Node{}) {
		t.Fatalf("expected zero-value Node on nil receiver, got %#v", got)
	}
}

// TestReadNode_ValidationFailures verifies that ReadNode rejects empty
// ArtifactID, Branch, and id BEFORE attempting any dgo Query (AC A4
// dependents). Open adapter with no client wired — if validation passes we'd
// get a nil-pointer panic on the txn call, so a clean error proves the
// validation guard fired first.
func TestReadNode_ValidationFailures(t *testing.T) {
	t.Parallel()

	cases := []struct {
		name    string
		ref     core.ArtifactRef
		id      string
		wantSub string
	}{
		{
			name:    "empty ArtifactID",
			ref:     core.ArtifactRef{ArtifactID: "", Branch: "main"},
			id:      "n1",
			wantSub: "ArtifactID must be non-empty",
		},
		{
			name:    "empty Branch",
			ref:     core.ArtifactRef{ArtifactID: "a", Branch: ""},
			id:      "n1",
			wantSub: "Branch must be non-empty",
		},
		{
			name:    "empty id",
			ref:     core.ArtifactRef{ArtifactID: "a", Branch: "main"},
			id:      "",
			wantSub: "id must be non-empty",
		},
	}

	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()
			// Open (un-closed) adapter; no client wired. Validation must
			// reject before any dgo call so we don't get a nil deref.
			a := &Adapter{}
			_, err := a.ReadNode(context.Background(), c.ref, c.id)
			if err == nil {
				t.Fatalf("expected non-nil error, got nil")
			}
			if !strings.Contains(err.Error(), c.wantSub) {
				t.Fatalf("error %q missing substring %q", err.Error(), c.wantSub)
			}
		})
	}
}

// TestQueryNodes_ClosedGuardFiresFirst verifies AC A3: a closed adapter
// returns errClosed BEFORE validation. Empty ArtifactID would otherwise
// trigger AC A7 validation; closed-flag short-circuits it.
func TestQueryNodes_ClosedGuardFiresFirst(t *testing.T) {
	t.Parallel()

	a := &Adapter{}
	a.closed.Store(true)

	got, err := a.QueryNodes(context.Background(), ports.NodeQuery{})
	if !errors.Is(err, errClosed) {
		t.Fatalf("expected errClosed, got %v", err)
	}
	if got != nil {
		t.Fatalf("expected nil slice on closed-guard fire, got %#v", got)
	}
}

// TestQueryNodes_EmptyArtifactIDFailsLoud verifies AC A7: empty ArtifactID
// is a validation error per fail-loud-always; no client-side default coercion.
func TestQueryNodes_EmptyArtifactIDFailsLoud(t *testing.T) {
	t.Parallel()

	a := &Adapter{}
	q := ports.NodeQuery{ArtifactRef: core.ArtifactRef{ArtifactID: "", Branch: "main"}}
	got, err := a.QueryNodes(context.Background(), q)
	if err == nil {
		t.Fatalf("expected non-nil error for empty ArtifactID, got nil")
	}
	if got != nil {
		t.Fatalf("expected nil slice on validation failure, got %#v", got)
	}
	if !strings.Contains(err.Error(), "ArtifactID must be non-empty") {
		t.Fatalf("error %q missing substring %q", err.Error(), "ArtifactID must be non-empty")
	}
}

// TestBuildQueryNodesDQL_AppliesArtifactRefFilter verifies AC A6 + AC A9 at
// the DQL-construction layer: the generated query body MUST apply
// eq(artifact_id, $aid) AND eq(branch, $br) server-side from q.ArtifactRef,
// not client-side post-filter. The live cross-scope behavior assertion
// (writing two scopes, proving only one returns) is exercised in droplet 11_6
// integration tests; here we lock the DQL shape so server-side enforcement is
// guaranteed by construction.
func TestBuildQueryNodesDQL_AppliesArtifactRefFilter(t *testing.T) {
	t.Parallel()

	q := ports.NodeQuery{
		ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: "main"},
	}
	dql, vars := buildQueryNodesDQL(q)

	// Variable bindings carry the artifact_id + branch values; the DQL body
	// references them via $aid + $br.
	if vars["$aid"] != "github.com/foo/bar" {
		t.Fatalf("expected $aid binding %q, got %q", "github.com/foo/bar", vars["$aid"])
	}
	if vars["$br"] != "main" {
		t.Fatalf("expected $br binding %q, got %q", "main", vars["$br"])
	}
	// The DQL itself must contain both scope-gate eq() filters.
	if !strings.Contains(dql, "eq(artifact_id, $aid)") {
		t.Fatalf("DQL missing artifact_id filter; got:\n%s", dql)
	}
	if !strings.Contains(dql, "eq(branch, $br)") {
		t.Fatalf("DQL missing branch filter; got:\n%s", dql)
	}
}

// TestBuildQueryNodesDQL_CurrentVersionFilter verifies AC A8 (current-version
// filter): the generated DQL clamps version_end to core.OpenVersionEnd so
// historical rows do not bleed into the result set.
func TestBuildQueryNodesDQL_CurrentVersionFilter(t *testing.T) {
	t.Parallel()

	q := ports.NodeQuery{
		ArtifactRef: core.ArtifactRef{ArtifactID: "a", Branch: "main"},
	}
	dql, _ := buildQueryNodesDQL(q)

	if !strings.Contains(dql, "eq(version_end,") {
		t.Fatalf("DQL missing version_end filter; got:\n%s", dql)
	}
	// The OpenVersionEnd literal must appear so historical rows are excluded.
	if !strings.Contains(dql, "9223372036854775807") {
		t.Fatalf("DQL missing OpenVersionEnd literal 9223372036854775807; got:\n%s", dql)
	}
}

// TestBuildQueryNodesDQL_KindFilterOptional verifies AC A8 (kind filter): a
// non-empty Kind threads into the DQL as a third @filter clause; an empty
// Kind omits it.
func TestBuildQueryNodesDQL_KindFilterOptional(t *testing.T) {
	t.Parallel()

	t.Run("kind set adds filter", func(t *testing.T) {
		t.Parallel()
		q := ports.NodeQuery{
			ArtifactRef: core.ArtifactRef{ArtifactID: "a", Branch: "main"},
			Kind:        "code.Block",
		}
		dql, vars := buildQueryNodesDQL(q)
		if !strings.Contains(dql, "eq(kind, $kind)") {
			t.Fatalf("DQL missing kind filter; got:\n%s", dql)
		}
		if vars["$kind"] != "code.Block" {
			t.Fatalf("expected $kind binding %q, got %q", "code.Block", vars["$kind"])
		}
	})

	t.Run("kind empty omits filter", func(t *testing.T) {
		t.Parallel()
		q := ports.NodeQuery{
			ArtifactRef: core.ArtifactRef{ArtifactID: "a", Branch: "main"},
		}
		dql, vars := buildQueryNodesDQL(q)
		if strings.Contains(dql, "eq(kind,") {
			t.Fatalf("DQL unexpectedly contains kind filter for empty Kind; got:\n%s", dql)
		}
		if _, ok := vars["$kind"]; ok {
			t.Fatalf("vars unexpectedly contains $kind for empty Kind; got %v", vars)
		}
	})
}

// TestBuildQueryNodesDQL_LimitAndDefault verifies AC A8 (limit): positive
// Limit values flow into a `first:` pagination directive; zero or negative
// values fall back to the adapter-defined default.
func TestBuildQueryNodesDQL_LimitAndDefault(t *testing.T) {
	t.Parallel()

	cases := []struct {
		name      string
		limit     int
		wantFirst string
	}{
		{name: "positive limit", limit: 25, wantFirst: "first: 25"},
		{name: "zero -> default", limit: 0, wantFirst: "first: 100"},
		{name: "negative -> default", limit: -7, wantFirst: "first: 100"},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()
			q := ports.NodeQuery{
				ArtifactRef: core.ArtifactRef{ArtifactID: "a", Branch: "main"},
				Limit:       c.limit,
			}
			dql, _ := buildQueryNodesDQL(q)
			if !strings.Contains(dql, c.wantFirst) {
				t.Fatalf("DQL missing %q; got:\n%s", c.wantFirst, dql)
			}
		})
	}
}

// TestBuildQueryNodesDQL_CursorPagination verifies AC A8 (cursor): a valid
// numeric cursor becomes an `offset:` directive; the parseCursor + encodeCursor
// pair round-trips cleanly so callers can pass an opaque cursor through
// without parsing it themselves.
func TestBuildQueryNodesDQL_CursorPagination(t *testing.T) {
	t.Parallel()

	// Empty cursor -> no offset directive.
	q := ports.NodeQuery{
		ArtifactRef: core.ArtifactRef{ArtifactID: "a", Branch: "main"},
	}
	dql, _ := buildQueryNodesDQL(q)
	if strings.Contains(dql, "offset:") {
		t.Fatalf("DQL unexpectedly contains offset for empty cursor; got:\n%s", dql)
	}

	// Valid cursor -> offset surface.
	q.Cursor = encodeCursor(50)
	dql, _ = buildQueryNodesDQL(q)
	if !strings.Contains(dql, "offset: 50") {
		t.Fatalf("DQL missing %q; got:\n%s", "offset: 50", dql)
	}
}

// TestParseCursor_MalformedRejected verifies AC A10 (malformed cursor): a
// non-numeric cursor returns an error so QueryNodes can surface it as a
// fail-loud validation error.
func TestParseCursor_MalformedRejected(t *testing.T) {
	t.Parallel()

	cases := []string{"not-a-number", "12abc", "-", "  "}
	for _, c := range cases {
		c := c
		t.Run(c, func(t *testing.T) {
			t.Parallel()
			if _, err := parseCursor(c); err == nil {
				t.Fatalf("expected error for cursor %q, got nil", c)
			}
		})
	}
}

// TestParseCursor_EmptyReturnsZero verifies parseCursor treats the empty
// string as "start from beginning" (offset 0) with no error — matching the
// NodeQuery.Cursor docstring.
func TestParseCursor_EmptyReturnsZero(t *testing.T) {
	t.Parallel()

	got, err := parseCursor("")
	if err != nil {
		t.Fatalf("parseCursor(\"\") returned err %v, want nil", err)
	}
	if got != 0 {
		t.Fatalf("parseCursor(\"\") = %d, want 0", got)
	}
}

// TestQueryNodes_MalformedCursorSurfacesError verifies AC A10: a malformed
// cursor surfaces as a validation error from QueryNodes, BEFORE any dgo call.
func TestQueryNodes_MalformedCursorSurfacesError(t *testing.T) {
	t.Parallel()

	a := &Adapter{}
	q := ports.NodeQuery{
		ArtifactRef: core.ArtifactRef{ArtifactID: "a", Branch: "main"},
		Cursor:      "garbage-cursor",
	}
	_, err := a.QueryNodes(context.Background(), q)
	if err == nil {
		t.Fatal("expected non-nil error for malformed cursor, got nil")
	}
	if !strings.Contains(err.Error(), "cursor") {
		t.Fatalf("error %q missing %q substring", err.Error(), "cursor")
	}
}

// TestJsonToNode_ExtensionDispatch verifies AC A10 + AC A8 decode path:
// jsonToNode dispatches to the matching *Ext pointer based on the kind
// prefix, leaves the other three nil, and populates universal fields from
// the JSON row.
func TestJsonToNode_ExtensionDispatch(t *testing.T) {
	t.Parallel()

	cases := []struct {
		name     string
		row      jsonRow
		wantKind string
		check    func(t *testing.T, n ports.Node)
	}{
		{
			name: "code prefix -> CodeExt populated, others nil",
			row: jsonRow{
				ArtifactID:        "a",
				Branch:            "main",
				NodeID:            "n1",
				Kind:              "code.Block",
				VersionStart:      1,
				VersionEnd:        core.OpenVersionEnd,
				PackageImportPath: "github.com/x/y",
				LanguageID:        "go",
			},
			wantKind: "code.Block",
			check: func(t *testing.T, n ports.Node) {
				if n.CodeExt == nil {
					t.Fatal("CodeExt is nil; expected populated for code.* kind")
				}
				if n.DocExt != nil || n.ConceptExt != nil || n.PaperExt != nil {
					t.Fatal("non-Code extensions populated for code.* kind")
				}
				if n.CodeExt.PackageImportPath != "github.com/x/y" {
					t.Fatalf("PackageImportPath = %q, want %q", n.CodeExt.PackageImportPath, "github.com/x/y")
				}
				if n.CodeExt.LanguageID != "go" {
					t.Fatalf("LanguageID = %q, want %q", n.CodeExt.LanguageID, "go")
				}
			},
		},
		{
			name: "code node with Position, FilePath, hashes, Signature, Visibility (drop_020)",
			row: jsonRow{
				ArtifactID:        "a",
				Branch:            "main",
				NodeID:            "n1b",
				Kind:              "code.Function",
				VersionStart:      1,
				VersionEnd:        core.OpenVersionEnd,
				PackageImportPath: "github.com/x/y",
				LanguageID:        "go",
				StartByte:         intPtr(100),
				EndByte:           intPtr(250),
				StartLine:         intPtr(5),
				EndLine:           intPtr(10),
				StartCol:          intPtr(2),
				EndCol:            intPtr(4),
				FilePath:          "internal/pkg/file.go",
				RegionHash:        "abc123",
				FileRawHash:       "raw789",
				FileNormHash:      "norm456",
				Signature:         "func MyFunc(ctx context.Context)",
				Visibility:        "public",
			},
			wantKind: "code.Function",
			check: func(t *testing.T, n ports.Node) {
				if n.CodeExt == nil {
					t.Fatal("CodeExt is nil for code.Function")
				}
				if n.CodeExt.Signature != "func MyFunc(ctx context.Context)" {
					t.Fatalf("Signature = %q", n.CodeExt.Signature)
				}
				if n.CodeExt.Visibility != "public" {
					t.Fatalf("Visibility = %q", n.CodeExt.Visibility)
				}
				if n.Core.FilePath != "internal/pkg/file.go" {
					t.Fatalf("FilePath = %q, want %q", n.Core.FilePath, "internal/pkg/file.go")
				}
				if n.Core.RegionHash != "abc123" {
					t.Fatalf("RegionHash = %q", n.Core.RegionHash)
				}
				if n.Core.FileRawHash != "raw789" {
					t.Fatalf("FileRawHash = %q", n.Core.FileRawHash)
				}
				if n.Core.FileNormHash != "norm456" {
					t.Fatalf("FileNormHash = %q", n.Core.FileNormHash)
				}
				if n.Core.Position == nil {
					t.Fatal("Position is nil; expected non-nil when position fields present")
				}
				if n.Core.Position.StartByte != 100 {
					t.Fatalf("Position.StartByte = %d, want 100", n.Core.Position.StartByte)
				}
				if n.Core.Position.EndByte != 250 {
					t.Fatalf("Position.EndByte = %d, want 250", n.Core.Position.EndByte)
				}
				if n.Core.Position.StartLine != 5 {
					t.Fatalf("Position.StartLine = %d, want 5", n.Core.Position.StartLine)
				}
				if n.Core.Position.EndLine != 10 {
					t.Fatalf("Position.EndLine = %d, want 10", n.Core.Position.EndLine)
				}
				if n.Core.Position.StartCol != 2 {
					t.Fatalf("Position.StartCol = %d, want 2", n.Core.Position.StartCol)
				}
				if n.Core.Position.EndCol != 4 {
					t.Fatalf("Position.EndCol = %d, want 4", n.Core.Position.EndCol)
				}
			},
		},
		{
			name: "doc prefix -> DocExt populated, URI not set (drop_020)",
			row: jsonRow{
				ArtifactID:   "a",
				Branch:       "main",
				NodeID:       "n2",
				Kind:         "doc.Section",
				VersionStart: 1,
				VersionEnd:   core.OpenVersionEnd,
				HeadingLevel: 2,
				FilePath:     "docs/README.md",
			},
			wantKind: "doc.Section",
			check: func(t *testing.T, n ports.Node) {
				if n.DocExt == nil {
					t.Fatal("DocExt is nil; expected populated for doc.* kind")
				}
				if n.CodeExt != nil || n.ConceptExt != nil || n.PaperExt != nil {
					t.Fatal("non-Doc extensions populated for doc.* kind")
				}
				if n.DocExt.HeadingLevel != 2 {
					t.Fatalf("HeadingLevel = %d, want 2", n.DocExt.HeadingLevel)
				}
				// FilePath is stored on Core, not on DocExt (per drop_020).
				if n.Core.FilePath != "docs/README.md" {
					t.Fatalf("Core.FilePath = %q, want %q", n.Core.FilePath, "docs/README.md")
				}
			},
		},
		{
			name: "concept prefix -> ConceptExt populated",
			row: jsonRow{
				ArtifactID:   "a",
				Branch:       "main",
				NodeID:       "n3",
				Kind:         "concept.Concept",
				VersionStart: 1,
				VersionEnd:   core.OpenVersionEnd,
				Slug:         "protein-folding",
				Domain:       "biology/molecular-biology",
			},
			wantKind: "concept.Concept",
			check: func(t *testing.T, n ports.Node) {
				if n.ConceptExt == nil {
					t.Fatal("ConceptExt is nil; expected populated for concept.* kind")
				}
				if n.CodeExt != nil || n.DocExt != nil || n.PaperExt != nil {
					t.Fatal("non-Concept extensions populated for concept.* kind")
				}
				if n.ConceptExt.Slug != "protein-folding" {
					t.Fatalf("Slug = %q", n.ConceptExt.Slug)
				}
				if n.ConceptExt.Domain != "biology/molecular-biology" {
					t.Fatalf("Domain = %q", n.ConceptExt.Domain)
				}
			},
		},
		{
			name: "paper prefix -> PaperExt populated",
			row: jsonRow{
				ArtifactID:      "a",
				Branch:          "main",
				NodeID:          "n4",
				Kind:            "paper.Paper",
				VersionStart:    1,
				VersionEnd:      core.OpenVersionEnd,
				DOI:             "10.1145/3563213",
				PublicationYear: 2024,
			},
			wantKind: "paper.Paper",
			check: func(t *testing.T, n ports.Node) {
				if n.PaperExt == nil {
					t.Fatal("PaperExt is nil; expected populated for paper.* kind")
				}
				if n.CodeExt != nil || n.DocExt != nil || n.ConceptExt != nil {
					t.Fatal("non-Paper extensions populated for paper.* kind")
				}
				if n.PaperExt.DOI != "10.1145/3563213" {
					t.Fatalf("DOI = %q", n.PaperExt.DOI)
				}
				if n.PaperExt.PublicationYear != 2024 {
					t.Fatalf("PublicationYear = %d, want 2024", n.PaperExt.PublicationYear)
				}
			},
		},
		{
			name: "code node without Position fields -> Position nil",
			row: jsonRow{
				ArtifactID:        "a",
				Branch:            "main",
				NodeID:            "n5",
				Kind:              "code.Type",
				VersionStart:      1,
				VersionEnd:        core.OpenVersionEnd,
				PackageImportPath: "github.com/x/y",
				LanguageID:        "go",
				FilePath:          "types.go",
				Signature:         "type MyType struct{}",
				// No position fields set; Position should be nil.
			},
			wantKind: "code.Type",
			check: func(t *testing.T, n ports.Node) {
				if n.CodeExt == nil {
					t.Fatal("CodeExt is nil for code.Type")
				}
				// Position should be nil when no position fields are present.
				if n.Core.Position != nil {
					t.Fatalf("Position should be nil when no position fields present, got %#v", n.Core.Position)
				}
				if n.Core.FilePath != "types.go" {
					t.Fatalf("FilePath = %q", n.Core.FilePath)
				}
				if n.CodeExt.Signature != "type MyType struct{}" {
					t.Fatalf("Signature = %q", n.CodeExt.Signature)
				}
			},
		},
		{
			name: "unrecognized prefix -> all extensions nil",
			row: jsonRow{
				ArtifactID:   "a",
				Branch:       "main",
				NodeID:       "n6",
				Kind:         "weird.Thing",
				VersionStart: 1,
				VersionEnd:   core.OpenVersionEnd,
			},
			wantKind: "weird.Thing",
			check: func(t *testing.T, n ports.Node) {
				if n.CodeExt != nil || n.DocExt != nil || n.ConceptExt != nil || n.PaperExt != nil {
					t.Fatal("extensions populated for unrecognized prefix")
				}
			},
		},
	}

	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()
			got := jsonToNode(c.row)

			if got.Core.Kind != c.wantKind {
				t.Fatalf("Core.Kind = %q, want %q", got.Core.Kind, c.wantKind)
			}
			if got.Core.ArtifactRef.ArtifactID != c.row.ArtifactID {
				t.Fatalf("ArtifactID = %q, want %q", got.Core.ArtifactRef.ArtifactID, c.row.ArtifactID)
			}
			if got.Core.ArtifactRef.Branch != c.row.Branch {
				t.Fatalf("Branch = %q, want %q", got.Core.ArtifactRef.Branch, c.row.Branch)
			}
			if got.Core.ID != c.row.NodeID {
				t.Fatalf("Core.ID = %q, want %q", got.Core.ID, c.row.NodeID)
			}
			if got.Core.Version.Start != c.row.VersionStart {
				t.Fatalf("Version.Start = %d, want %d", got.Core.Version.Start, c.row.VersionStart)
			}
			if got.Core.Version.End != c.row.VersionEnd {
				t.Fatalf("Version.End = %d, want %d", got.Core.Version.End, c.row.VersionEnd)
			}
			c.check(t, got)
		})
	}
}

// TestReadNode_NilClientGuardFires verifies the CE-1 symmetry fix
// (2026-05-22): a zero-value *Adapter{} — open (not closed), non-nil
// receiver, but with a.client == nil and a.txnFactory == nil — must return
// errClientNotInitialized rather than panic on a.client.NewReadOnlyTxn().
// This mirrors the WriteEdge / DeleteArtifact partial-init guard so read
// paths fail loud per [[fail-loud-always]] instead of nil-deref panicking.
//
// The guard fires AFTER validation (the established pattern from
// WriteEdge:99-106 and DeleteArtifact:222-231) so callers still see
// validation errors first for malformed inputs. Here all inputs are valid,
// forcing the nil-client guard onto the hot path.
func TestReadNode_NilClientGuardFires(t *testing.T) {
	t.Parallel()

	a := &Adapter{} // not closed, no client wired, no txnFactory
	_, err := a.ReadNode(
		context.Background(),
		core.ArtifactRef{ArtifactID: "a", Branch: "main"},
		"n1",
	)
	if !errors.Is(err, errClientNotInitialized) {
		t.Fatalf("expected errClientNotInitialized, got %v", err)
	}
}

// TestQueryNodes_NilClientGuardFires verifies the CE-1 symmetry fix
// (2026-05-22): a zero-value *Adapter{} with valid NodeQuery (non-empty
// ArtifactID, empty cursor so parseCursor returns 0) returns
// errClientNotInitialized rather than panicking on
// a.client.NewReadOnlyTxn(). Same partial-init contract as ReadNode.
func TestQueryNodes_NilClientGuardFires(t *testing.T) {
	t.Parallel()

	a := &Adapter{} // not closed, no client wired
	q := ports.NodeQuery{
		ArtifactRef: core.ArtifactRef{ArtifactID: "a", Branch: "main"},
	}
	got, err := a.QueryNodes(context.Background(), q)
	if !errors.Is(err, errClientNotInitialized) {
		t.Fatalf("expected errClientNotInitialized, got %v", err)
	}
	if got != nil {
		t.Fatalf("expected nil slice on nil-client guard fire, got %#v", got)
	}
}

// TestEncodeCursor_RoundTrip verifies encodeCursor + parseCursor are inverses
// for non-zero offsets, so callers can opaquely pass the cursor through.
func TestEncodeCursor_RoundTrip(t *testing.T) {
	t.Parallel()

	cases := []int{1, 25, 100, 10000}
	for _, n := range cases {
		got, err := parseCursor(encodeCursor(n))
		if err != nil {
			t.Fatalf("round-trip n=%d: parseCursor returned err %v", n, err)
		}
		if got != n {
			t.Fatalf("round-trip n=%d: got %d", n, got)
		}
	}
}

// TestJsonToNode_PositionPresenceSignaling_AllZeroRoundTrips asserts that
// jsonToNode correctly decodes a non-nil all-zero Position from *int pointers:
// when any of the six position pointers are non-nil (even if all dereference
// to 0), Position is reconstructed as non-nil. This tests the round-trip fix
// for the drop_020 bug: JSON with explicit 0s → &core.Position{} (not nil).
func TestJsonToNode_PositionPresenceSignaling_AllZeroRoundTrips(t *testing.T) {
	t.Parallel()

	zero := 0
	row := jsonRow{
		ArtifactID:   "test",
		Branch:       "main",
		NodeID:       "n1",
		Kind:         "code.Block",
		VersionStart: 1,
		VersionEnd:   core.OpenVersionEnd,
		// Six position pointers are all non-nil &0 (presence signal).
		StartByte: &zero,
		EndByte:   &zero,
		StartLine: &zero,
		EndLine:   &zero,
		StartCol:  &zero,
		EndCol:    &zero,
		FilePath:  "file.go",
	}
	node := jsonToNode(row)

	// Position must be reconstructed as non-nil.
	if node.Core.Position == nil {
		t.Fatal("Position is nil; expected non-nil when position pointers are non-nil")
	}

	// All fields must be zero.
	if node.Core.Position.StartByte != 0 {
		t.Errorf("StartByte = %d, want 0", node.Core.Position.StartByte)
	}
	if node.Core.Position.EndByte != 0 {
		t.Errorf("EndByte = %d, want 0", node.Core.Position.EndByte)
	}
	if node.Core.Position.StartLine != 0 {
		t.Errorf("StartLine = %d, want 0", node.Core.Position.StartLine)
	}
	if node.Core.Position.EndLine != 0 {
		t.Errorf("EndLine = %d, want 0", node.Core.Position.EndLine)
	}
	if node.Core.Position.StartCol != 0 {
		t.Errorf("StartCol = %d, want 0", node.Core.Position.StartCol)
	}
	if node.Core.Position.EndCol != 0 {
		t.Errorf("EndCol = %d, want 0", node.Core.Position.EndCol)
	}
}

// TestJsonToNode_PositionNil_NoPointers asserts that jsonToNode correctly
// leaves Position nil when all six position pointers are nil (the absence signal).
// This tests the inverse round-trip: no position pointers → nil Position.
func TestJsonToNode_PositionNil_NoPointers(t *testing.T) {
	t.Parallel()

	row := jsonRow{
		ArtifactID:   "test",
		Branch:       "main",
		NodeID:       "n1",
		Kind:         "code.Block",
		VersionStart: 1,
		VersionEnd:   core.OpenVersionEnd,
		// All six position pointers are nil (no presence signal).
		FilePath: "file.go",
	}
	node := jsonToNode(row)

	// Position must be nil.
	if node.Core.Position != nil {
		t.Fatalf("Position is non-nil; expected nil when all position pointers are nil, got %#v", node.Core.Position)
	}

	// FilePath should still be populated (independent of Position).
	if node.Core.FilePath != "file.go" {
		t.Errorf("FilePath = %q, want %q", node.Core.FilePath, "file.go")
	}
}

// TestJsonToNode_PositionPartialPointers asserts that jsonToNode treats a
// partial set of position pointers (e.g., some non-nil, some nil) as a presence
// signal: if ANY pointer is non-nil, Position is reconstructed. Missing pointers
// dereference to 0. This defensive check ensures the presence/absence logic is
// robust even if the write side is asymmetric (should not happen in practice,
// but the decode side must be safe).
func TestJsonToNode_PositionPartialPointers(t *testing.T) {
	t.Parallel()

	five := 5
	row := jsonRow{
		ArtifactID:   "test",
		Branch:       "main",
		NodeID:       "n1",
		Kind:         "code.Block",
		VersionStart: 1,
		VersionEnd:   core.OpenVersionEnd,
		// Only StartByte is non-nil; others are nil.
		// In practice, all should be set together, but defensive decode is ok.
		StartByte: &five,
		// EndByte, StartLine, EndLine, StartCol, EndCol: nil
		FilePath: "file.go",
	}
	node := jsonToNode(row)

	// Position must be non-nil (at least one pointer was non-nil).
	if node.Core.Position == nil {
		t.Fatal("Position is nil; expected non-nil when at least one position pointer is non-nil")
	}

	// StartByte must be 5; others must be 0 (deref'd from nil).
	if node.Core.Position.StartByte != 5 {
		t.Errorf("StartByte = %d, want 5", node.Core.Position.StartByte)
	}
	if node.Core.Position.EndByte != 0 {
		t.Errorf("EndByte = %d, want 0 (deref'd from nil)", node.Core.Position.EndByte)
	}
	if node.Core.Position.StartLine != 0 {
		t.Errorf("StartLine = %d, want 0 (deref'd from nil)", node.Core.Position.StartLine)
	}
	if node.Core.Position.EndLine != 0 {
		t.Errorf("EndLine = %d, want 0 (deref'd from nil)", node.Core.Position.EndLine)
	}
	if node.Core.Position.StartCol != 0 {
		t.Errorf("StartCol = %d, want 0 (deref'd from nil)", node.Core.Position.StartCol)
	}
	if node.Core.Position.EndCol != 0 {
		t.Errorf("EndCol = %d, want 0 (deref'd from nil)", node.Core.Position.EndCol)
	}
}

// TestBuildQueryNodesDQL_StructuralShape locks the DQL structural position of
// the primary predicates so a future refactor that moves artifact_id INTO the
// @filter block (or drops the outer func: selector) is caught immediately.
//
// The invariant: buildQueryNodesDQL MUST generate a query where:
//   - eq(artifact_id, $aid) appears in the outer func: selector (NOT inside
//     the @filter block), per the DGraph pattern that uses func: for the
//     primary index scan and @filter for secondary refinement.
//   - eq(branch, $br) appears inside the @filter clause.
//   - eq(version_end, ...) appears inside the @filter clause.
//
// regexp.MatchString is used rather than strings.Contains so the structural
// position (func: vs @filter block) can be asserted, not just the presence of
// the substring. Without this test, a refactor that moved artifact_id into
// @filter would still pass the existing strings.Contains assertions while
// producing a semantically different DQL query that may not use the DGraph
// index optimally.
func TestBuildQueryNodesDQL_StructuralShape(t *testing.T) {
	t.Parallel()

	q := ports.NodeQuery{
		ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: "main"},
	}
	dql, _ := buildQueryNodesDQL(q)

	// artifact_id must appear in the func: outer selector — the line containing
	// "func:" must also contain "eq(artifact_id". A match of the combined
	// pattern proves the predicate drives the primary index scan.
	outerFuncPattern := regexp.MustCompile(`func:\s*eq\(artifact_id,\s*\$aid\)`)
	if !outerFuncPattern.MatchString(dql) {
		t.Fatalf("DQL artifact_id not in outer func: selector — structural regression detected.\nGot:\n%s", dql)
	}

	// @filter must contain eq(branch, $br) — the scope refinement runs as a
	// secondary server-side filter per SPEC §3.1.1. The pattern uses .* (not
	// [^)]*) because the @filter clause contains nested parentheses from other
	// eq() calls on the same line.
	filterBranchPattern := regexp.MustCompile(`@filter\(.*eq\(branch,\s*\$br\)`)
	if !filterBranchPattern.MatchString(dql) {
		t.Fatalf("DQL branch not inside @filter — structural regression detected.\nGot:\n%s", dql)
	}

	// @filter must contain eq(version_end, ...) — current-version clamping per
	// SPEC §3.1.2 is part of the server-side filter, not client-side post-
	// processing. The literal value is not asserted here (that's covered by
	// TestBuildQueryNodesDQL_CurrentVersionFilter); this assertion locks the
	// structural position so a future move of the clamping to a client-side
	// pass is caught.
	filterVersionEndPattern := regexp.MustCompile(`@filter\(.*eq\(version_end,`)
	if !filterVersionEndPattern.MatchString(dql) {
		t.Fatalf("DQL version_end not inside @filter — structural regression detected.\nGot:\n%s", dql)
	}
}
