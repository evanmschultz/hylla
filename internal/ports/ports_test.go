package ports_test

import (
	"context"
	"errors"
	"testing"

	"github.com/evanmschultz/hylla/internal/ports"
)

// Compile-time interface-satisfaction assertions. These declarations cause a
// compile error immediately if FakeParser or FakeLSP drifts from their
// respective port interfaces — no test run needed to catch the mismatch.
var (
	_ ports.ParserPort     = (*ports.FakeParser)(nil)
	_ ports.LSPPort        = (*ports.FakeLSP)(nil)
	_ ports.EnrichmentPort = (*ports.FakeEnrichmentPort)(nil)
)

// TestFakeEnrichmentPort_Contract verifies the EnrichmentPort test double:
// Available surfaces its configured error, Enrich records calls and tracks
// concurrency, and the constant Summary and Err fields are returned verbatim.
func TestFakeEnrichmentPort_Contract(t *testing.T) {
	ctx := context.Background()

	t.Run("Available returns configured error", func(t *testing.T) {
		sentinel := errors.New("no backend")
		f := &ports.FakeEnrichmentPort{AvailableErr: sentinel}
		if err := f.Available(ctx); !errors.Is(err, sentinel) {
			t.Fatalf("got err %v, want %v", err, sentinel)
		}
	})

	t.Run("zero-value Available is nil", func(t *testing.T) {
		f := &ports.FakeEnrichmentPort{}
		if err := f.Available(ctx); err != nil {
			t.Fatalf("zero-value Available = %v, want nil", err)
		}
	})

	t.Run("Enrich returns constant Summary regardless of node ID", func(t *testing.T) {
		f := &ports.FakeEnrichmentPort{Summary: "enriched"}
		nc := ports.NodeContext{Node: ports.Node{Core: ports.NodeCore{ID: "n1"}}}
		res, err := f.Enrich(ctx, nc)
		if err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if res.Summary != "enriched" {
			t.Errorf("Summary = %q, want %q", res.Summary, "enriched")
		}
		// Same constant for a different node ID.
		nc2 := ports.NodeContext{Node: ports.Node{Core: ports.NodeCore{ID: "n2"}}}
		res2, err := f.Enrich(ctx, nc2)
		if err != nil {
			t.Fatalf("unexpected error on second call: %v", err)
		}
		if res2.Summary != "enriched" {
			t.Errorf("Summary for n2 = %q, want %q (must be constant)", res2.Summary, "enriched")
		}
	})

	t.Run("Enrich records calls and CallCount tracks them", func(t *testing.T) {
		f := &ports.FakeEnrichmentPort{Summary: "enriched"}
		nc := ports.NodeContext{Node: ports.Node{Core: ports.NodeCore{ID: "n1"}}}
		if _, err := f.Enrich(ctx, nc); err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if f.CallCount() != 1 {
			t.Errorf("CallCount = %d, want 1", f.CallCount())
		}
		if got := f.CalledIDs(); len(got) != 1 || got[0] != "n1" {
			t.Errorf("CalledIDs = %v, want [n1]", got)
		}
	})

	t.Run("Err preset is returned verbatim", func(t *testing.T) {
		sentinel := errors.New("enrich failed")
		f := &ports.FakeEnrichmentPort{Err: sentinel}
		_, err := f.Enrich(ctx, ports.NodeContext{Node: ports.Node{Core: ports.NodeCore{ID: "x"}}})
		if !errors.Is(err, sentinel) {
			t.Fatalf("got err %v, want %v", err, sentinel)
		}
	})
}

// TestFakeParser_ParseFiles verifies that FakeParser returns its configured
// Files and Err fields verbatim, regardless of the ctx and paths arguments.
func TestFakeParser_ParseFiles(t *testing.T) {
	ctx := context.Background()

	t.Run("returns configured files on success", func(t *testing.T) {
		want := []ports.ParsedFile{
			{URI: "file:///a.go", Path: "/a.go", PackageName: "foo"},
			{URI: "file:///b.go", Path: "/b.go", PackageName: "bar"},
		}
		f := &ports.FakeParser{Files: want}
		got, err := f.ParseFiles(ctx, []string{"/a.go", "/b.go"})
		if err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if len(got) != len(want) {
			t.Fatalf("got %d files, want %d", len(got), len(want))
		}
		for i := range want {
			if got[i].URI != want[i].URI {
				t.Errorf("file[%d].URI = %q, want %q", i, got[i].URI, want[i].URI)
			}
		}
	})

	t.Run("returns configured error", func(t *testing.T) {
		sentinel := errors.New("parse failed")
		f := &ports.FakeParser{Err: sentinel}
		_, err := f.ParseFiles(ctx, []string{"/x.go"})
		if !errors.Is(err, sentinel) {
			t.Fatalf("got err %v, want %v", err, sentinel)
		}
	})

	t.Run("zero-value returns empty success", func(t *testing.T) {
		f := &ports.FakeParser{}
		got, err := f.ParseFiles(ctx, nil)
		if err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if got != nil {
			t.Fatalf("got non-nil result from zero-value FakeParser, want nil")
		}
	})
}

// TestFakeLSP_Definition verifies that FakeLSP.Definition returns its
// configured DefinitionResult and DefinitionErr fields verbatim.
func TestFakeLSP_Definition(t *testing.T) {
	ctx := context.Background()
	pos := ports.Position{Line: 3, Column: 7}

	t.Run("returns configured result", func(t *testing.T) {
		want := ports.Definition{
			Name:              "MyFunc",
			PackageImportPath: "github.com/example/pkg",
			URI:               "file:///pkg/foo.go",
			Position:          pos,
		}
		f := &ports.FakeLSP{DefinitionResult: want}
		got, err := f.Definition(ctx, "file:///caller.go", pos)
		if err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if got.Name != want.Name || got.URI != want.URI {
			t.Errorf("got %+v, want %+v", got, want)
		}
	})

	t.Run("returns configured error", func(t *testing.T) {
		sentinel := errors.New("no definition")
		f := &ports.FakeLSP{DefinitionErr: sentinel}
		_, err := f.Definition(ctx, "file:///caller.go", pos)
		if !errors.Is(err, sentinel) {
			t.Fatalf("got err %v, want %v", err, sentinel)
		}
	})

	t.Run("zero-value returns zero Definition success", func(t *testing.T) {
		f := &ports.FakeLSP{}
		got, err := f.Definition(ctx, "", ports.Position{})
		if err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if got != (ports.Definition{}) {
			t.Fatalf("got non-zero Definition from zero-value FakeLSP, want zero value")
		}
	})
}

// TestFakeLSP_PackageInfo verifies that FakeLSP.PackageInfo returns its
// configured PackageInfoResult and PackageInfoErr fields verbatim.
func TestFakeLSP_PackageInfo(t *testing.T) {
	ctx := context.Background()

	t.Run("returns configured result", func(t *testing.T) {
		want := ports.PackageInfo{
			ImportPath: "github.com/example/pkg",
			Name:       "pkg",
			ModulePath: "github.com/example",
			Version:    "v1.2.3",
		}
		f := &ports.FakeLSP{PackageInfoResult: want}
		got, err := f.PackageInfo(ctx, "file:///pkg/foo.go")
		if err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if got.ImportPath != want.ImportPath || got.Name != want.Name {
			t.Errorf("got %+v, want %+v", got, want)
		}
	})

	t.Run("returns configured error", func(t *testing.T) {
		sentinel := errors.New("package not found")
		f := &ports.FakeLSP{PackageInfoErr: sentinel}
		_, err := f.PackageInfo(ctx, "file:///pkg/foo.go")
		if !errors.Is(err, sentinel) {
			t.Fatalf("got err %v, want %v", err, sentinel)
		}
	})

	t.Run("zero-value returns zero PackageInfo success", func(t *testing.T) {
		f := &ports.FakeLSP{}
		got, err := f.PackageInfo(ctx, "")
		if err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if got != (ports.PackageInfo{}) {
			t.Fatalf("got non-zero PackageInfo from zero-value FakeLSP, want zero value")
		}
	})
}

// TestFakeLSP_References verifies that FakeLSP.References returns its
// configured ReferencesResult and ReferencesErr fields verbatim.
func TestFakeLSP_References(t *testing.T) {
	ctx := context.Background()
	pos := ports.Position{Line: 1, Column: 0}

	t.Run("returns configured references", func(t *testing.T) {
		want := []ports.Reference{
			{
				URI:               "file:///a.go",
				Range:             ports.Range{Start: pos, End: ports.Position{Line: 1, Column: 5}},
				PackageImportPath: "github.com/example/pkg",
				Name:              "MyFunc",
			},
		}
		f := &ports.FakeLSP{ReferencesResult: want}
		got, err := f.References(ctx, "file:///pkg/foo.go", pos)
		if err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if len(got) != len(want) {
			t.Fatalf("got %d references, want %d", len(got), len(want))
		}
		if got[0].URI != want[0].URI {
			t.Errorf("got URI %q, want %q", got[0].URI, want[0].URI)
		}
	})

	t.Run("returns configured error", func(t *testing.T) {
		sentinel := errors.New("references unavailable")
		f := &ports.FakeLSP{ReferencesErr: sentinel}
		_, err := f.References(ctx, "file:///pkg/foo.go", pos)
		if !errors.Is(err, sentinel) {
			t.Fatalf("got err %v, want %v", err, sentinel)
		}
	})

	t.Run("zero-value returns nil slice success", func(t *testing.T) {
		f := &ports.FakeLSP{}
		got, err := f.References(ctx, "file:///pkg/foo.go", pos)
		if err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if got != nil {
			t.Fatalf("got non-nil references from zero-value FakeLSP, want nil")
		}
	})
}

// TestFakeLSP_Doc verifies that FakeLSP.Doc returns its configured DocResult
// and DocErr fields verbatim.
func TestFakeLSP_Doc(t *testing.T) {
	ctx := context.Background()
	pos := ports.Position{Line: 0, Column: 0}

	t.Run("returns configured doc string", func(t *testing.T) {
		want := "MyFunc does something useful."
		f := &ports.FakeLSP{DocResult: want}
		got, err := f.Doc(ctx, "file:///pkg/foo.go", pos)
		if err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if got != want {
			t.Errorf("got %q, want %q", got, want)
		}
	})

	t.Run("returns configured error", func(t *testing.T) {
		sentinel := errors.New("doc unavailable")
		f := &ports.FakeLSP{DocErr: sentinel}
		_, err := f.Doc(ctx, "file:///pkg/foo.go", pos)
		if !errors.Is(err, sentinel) {
			t.Fatalf("got err %v, want %v", err, sentinel)
		}
	})

	t.Run("zero-value returns empty string success", func(t *testing.T) {
		f := &ports.FakeLSP{}
		got, err := f.Doc(ctx, "file:///pkg/foo.go", pos)
		if err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if got != "" {
			t.Fatalf("got non-empty doc from zero-value FakeLSP, want empty string")
		}
	})
}
