package main

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/config"
	"github.com/evanmschultz/hylla/internal/gdd"
)

// TestEditCmd_WiresParamsToSeam asserts that all required flags are parsed and
// forwarded to the edit seam unchanged, and that a success renders a completion
// notice. The production dual-write seam is replaced by a recording stub so
// the test is hermetic (no DGraph, no on-disk Båge session).
func TestEditCmd_WiresParamsToSeam(t *testing.T) {
	t.Setenv("HYLLA_DGRAPH_ENDPOINT", "localhost:9080")

	var (
		gotCfg    config.Config
		gotParams editParams
		called    bool
	)
	stub := func(_ context.Context, cfg config.Config, p editParams) error {
		called = true
		gotCfg = cfg
		gotParams = p
		return nil
	}

	var out bytes.Buffer
	cmd := newEditCmdWith(&out, stub)
	cmd.SetArgs([]string{
		"--file", "/tmp/example.go",
		"--line", "3",
		"--new-text", "// replaced",
		"--artifact", "github.com/owner/repo",
		"--branch", "main",
		"--config", "/nonexistent/config.toml",
	})

	if err := cmd.Execute(); err != nil {
		t.Fatalf("edit Execute() = %v, want nil", err)
	}
	if !called {
		t.Fatal("edit seam was not invoked")
	}
	if gotParams.FilePath != "/tmp/example.go" {
		t.Errorf("FilePath = %q, want /tmp/example.go", gotParams.FilePath)
	}
	if gotParams.Line != 3 {
		t.Errorf("Line = %d, want 3", gotParams.Line)
	}
	if gotParams.NewText != "// replaced" {
		t.Errorf("NewText = %q, want // replaced", gotParams.NewText)
	}
	if gotParams.ArtifactID != "github.com/owner/repo" {
		t.Errorf("ArtifactID = %q, want github.com/owner/repo", gotParams.ArtifactID)
	}
	if gotParams.Branch != "main" {
		t.Errorf("Branch = %q, want main", gotParams.Branch)
	}
	if gotCfg.DGraph.Endpoint != "localhost:9080" {
		t.Errorf("config DGraph.Endpoint = %q, want localhost:9080", gotCfg.DGraph.Endpoint)
	}
	if !strings.Contains(out.String(), "complete") {
		t.Errorf("output %q missing completion notice", out.String())
	}
}

// TestEditCmd_RequiredFlags asserts each required flag produces a validation
// error before the seam is invoked.
func TestEditCmd_RequiredFlags(t *testing.T) {
	t.Setenv("HYLLA_DGRAPH_ENDPOINT", "localhost:9080")

	cases := []struct {
		name    string
		args    []string
		wantErr string
	}{
		{
			name: "missing --file",
			args: []string{
				"--line", "1", "--new-text", "x",
				"--artifact", "a/b", "--config", "/nonexistent/config.toml",
			},
			wantErr: "--file",
		},
		{
			name: "missing --line",
			args: []string{
				"--file", "/tmp/f.go", "--new-text", "x",
				"--artifact", "a/b", "--config", "/nonexistent/config.toml",
			},
			wantErr: "--line",
		},
		{
			name: "missing --new-text",
			args: []string{
				"--file", "/tmp/f.go", "--line", "1",
				"--artifact", "a/b", "--config", "/nonexistent/config.toml",
			},
			wantErr: "--new-text",
		},
		{
			name: "missing --artifact",
			args: []string{
				"--file", "/tmp/f.go", "--line", "1", "--new-text", "x",
				"--config", "/nonexistent/config.toml",
			},
			wantErr: "--artifact",
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			called := false
			stub := func(context.Context, config.Config, editParams) error {
				called = true
				return nil
			}
			cmd := newEditCmdWith(&bytes.Buffer{}, stub)
			cmd.SilenceUsage = true
			cmd.SilenceErrors = true
			cmd.SetArgs(tc.args)

			err := cmd.Execute()
			if err == nil {
				t.Fatalf("expected an error for %s, got nil", tc.name)
			}
			if !strings.Contains(err.Error(), tc.wantErr) {
				t.Errorf("error = %q, want it to contain %q", err.Error(), tc.wantErr)
			}
			if called {
				t.Fatalf("seam must NOT be invoked when %s", tc.name)
			}
		})
	}
}

// TestEditCmd_PropagatesSeamError asserts a seam failure surfaces as a non-nil
// command error rather than being swallowed.
func TestEditCmd_PropagatesSeamError(t *testing.T) {
	t.Setenv("HYLLA_DGRAPH_ENDPOINT", "localhost:9080")

	stub := func(context.Context, config.Config, editParams) error {
		return context.DeadlineExceeded
	}
	cmd := newEditCmdWith(&bytes.Buffer{}, stub)
	cmd.SilenceUsage = true
	cmd.SilenceErrors = true
	cmd.SetArgs([]string{
		"--file", "/tmp/f.go", "--line", "1",
		"--new-text", "x", "--artifact", "a",
		"--config", "/nonexistent/config.toml",
	})

	if err := cmd.Execute(); err == nil {
		t.Fatal("edit with failing seam = nil error, want propagated failure")
	}
}

// TestClassifyEditErr_ErrDrift surfaces the drift sentinel in a user-readable
// message that includes the file path and line, while keeping the original
// error accessible via errors.Is.
func TestClassifyEditErr_ErrDrift(t *testing.T) {
	base := fmt.Errorf("graph drifted: %w", gdd.ErrDrift)
	err := classifyEditErr(base, "/src/foo.go", 7)

	if !errors.Is(err, gdd.ErrDrift) {
		t.Fatalf("errors.Is(err, ErrDrift) = false, want true; err = %v", err)
	}
	if !strings.Contains(err.Error(), "/src/foo.go") {
		t.Errorf("drift error %q does not mention the file path", err.Error())
	}
	if !strings.Contains(err.Error(), "7") {
		t.Errorf("drift error %q does not mention the line number", err.Error())
	}
}

// TestClassifyEditErr_ErrConflict surfaces the conflict sentinel in a
// user-readable message with the file and line, while preserving errors.Is.
func TestClassifyEditErr_ErrConflict(t *testing.T) {
	base := fmt.Errorf("ambiguous region: %w", gdd.ErrConflict)
	err := classifyEditErr(base, "/src/bar.go", 42)

	if !errors.Is(err, gdd.ErrConflict) {
		t.Fatalf("errors.Is(err, ErrConflict) = false, want true; err = %v", err)
	}
	if !strings.Contains(err.Error(), "/src/bar.go") {
		t.Errorf("conflict error %q does not mention the file path", err.Error())
	}
	if !strings.Contains(err.Error(), "42") {
		t.Errorf("conflict error %q does not mention the line number", err.Error())
	}
}

// TestClassifyEditErr_Generic preserves non-sentinel errors verbatim so the
// underlying cause is not lost.
func TestClassifyEditErr_Generic(t *testing.T) {
	cause := errors.New("disk full")
	err := classifyEditErr(cause, "/x.go", 1)

	if !errors.Is(err, cause) {
		t.Fatalf("errors.Is(err, cause) = false, want true; err = %v", err)
	}
}

// TestNewEditCmd_BuildsProductionCommand asserts the production constructor
// wires a usable command (correct Use spelling and registered required flags)
// without contacting DGraph.
func TestNewEditCmd_BuildsProductionCommand(t *testing.T) {
	cmd := newEditCmd(&bytes.Buffer{})
	if cmd.Use != "edit" {
		t.Errorf("cmd.Use = %q, want edit", cmd.Use)
	}
	for _, flag := range []string{"file", "line", "new-text", "artifact", "branch", "wal-dir", "config"} {
		if cmd.Flags().Lookup(flag) == nil {
			t.Errorf("production edit command missing --%s flag", flag)
		}
	}
}

// TestNewRootCmd_RegistersEditSubcommand asserts the root command wires the
// edit subcommand so routing regressions are caught at unit level.
func TestNewRootCmd_RegistersEditSubcommand(t *testing.T) {
	root := newRootCmd(&bytes.Buffer{})
	found := false
	for _, c := range root.Commands() {
		if c.Name() == "edit" {
			found = true
			break
		}
	}
	if !found {
		t.Error("root command missing edit subcommand")
	}
}

// stubEditCoordinator is an in-memory editCoordinator for testing applyEdit
// without a live DGraph or Båge session. It records the GraphEdit it received
// and returns the configured error.
type stubEditCoordinator struct {
	err  error
	got  gdd.GraphEdit
	hits int
}

func (s *stubEditCoordinator) Apply(_ context.Context, edit gdd.GraphEdit) (gdd.Result, error) {
	s.hits++
	s.got = edit
	if s.err != nil {
		return gdd.Result{}, s.err
	}
	return gdd.Result{}, nil
}

// TestApplyEdit_Success_BuildsGraphEditAndCallsApply drives applyEdit with a
// real on-disk file so ResolveRange can anchor over the actual bytes, and
// asserts the GraphEdit forwarded to the coordinator is correctly wired.
func TestApplyEdit_Success_BuildsGraphEditAndCallsApply(t *testing.T) {
	dir := t.TempDir()
	f := dir + "/target.txt"
	const content = "line one\nline two\nline three\n"
	if err := os.WriteFile(f, []byte(content), 0o644); err != nil {
		t.Fatalf("write fixture: %v", err)
	}

	coord := &stubEditCoordinator{}
	p := editParams{
		FilePath:   f,
		Line:       2,
		NewText:    "line TWO",
		ArtifactID: "github.com/owner/repo",
	}

	if err := applyEdit(context.Background(), coord, p); err != nil {
		t.Fatalf("applyEdit() = %v, want nil", err)
	}
	if coord.hits != 1 {
		t.Fatalf("coordinator.Apply called %d times, want 1", coord.hits)
	}
	if coord.got.Path != f {
		t.Errorf("GraphEdit.Path = %q, want %q", coord.got.Path, f)
	}
	if len(coord.got.Edits) != 1 {
		t.Fatalf("GraphEdit.Edits len = %d, want 1", len(coord.got.Edits))
	}
	if coord.got.Edits[0].NewText != "line TWO" {
		t.Errorf("GraphEdit.Edits[0].NewText = %q, want line TWO", coord.got.Edits[0].NewText)
	}
	if coord.got.Edits[0].Region.Path != f {
		t.Errorf("GraphEdit.Edits[0].Region.Path = %q, want %q", coord.got.Edits[0].Region.Path, f)
	}
}

// TestApplyEdit_MissingFile returns an error when the target file cannot be read.
func TestApplyEdit_MissingFile(t *testing.T) {
	coord := &stubEditCoordinator{}
	p := editParams{
		FilePath:   "/nonexistent/file.go",
		Line:       1,
		NewText:    "x",
		ArtifactID: "a",
	}

	err := applyEdit(context.Background(), coord, p)
	if err == nil {
		t.Fatal("applyEdit with missing file = nil error, want failure")
	}
	if coord.hits != 0 {
		t.Fatalf("coordinator.Apply must NOT be called when file is missing")
	}
}

// TestApplyEdit_LineOutOfRange_RejectsBeforeCoordinator is the regression test
// for the silent-clamp bug: when --line exceeds the file's actual line count,
// applyEdit must return a wrapped ErrLineOutOfRange and must NOT call the
// coordinator's Apply (so no write is attempted on the wrong location).
func TestApplyEdit_LineOutOfRange_RejectsBeforeCoordinator(t *testing.T) {
	dir := t.TempDir()
	f := dir + "/short.txt"
	// Three-line file: line numbers 1, 2, 3 are valid; 4+ must be rejected.
	const content = "alpha\nbeta\ngamma\n"
	if err := os.WriteFile(f, []byte(content), 0o644); err != nil {
		t.Fatalf("write fixture: %v", err)
	}

	cases := []struct {
		name string
		line int
	}{
		{"one over", 4},
		{"far over", 99},
		{"user-reported 9999 on 3-line file", 9999},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			coord := &stubEditCoordinator{}
			p := editParams{FilePath: f, Line: tc.line, NewText: "x", ArtifactID: "a"}

			err := applyEdit(context.Background(), coord, p)
			if err == nil {
				t.Fatalf("applyEdit(line=%d) = nil error, want ErrLineOutOfRange", tc.line)
			}
			if !errors.Is(err, ErrLineOutOfRange) {
				t.Errorf("errors.Is(err, ErrLineOutOfRange) = false; err = %v", err)
			}
			if !strings.Contains(err.Error(), "out of range") {
				t.Errorf("error %q missing \"out of range\" text", err.Error())
			}
			if coord.hits != 0 {
				t.Fatalf("coordinator.Apply must NOT be called for out-of-range line; called %d time(s)", coord.hits)
			}
		})
	}
}

// TestApplyEdit_LineZero_RejectedByCmd asserts that --line 0 is rejected by
// the cobra command layer (the existing line < 1 guard) before the seam is
// ever called. This is a boundary companion to TestApplyEdit_LineOutOfRange.
func TestApplyEdit_LineZero_RejectedByCmd(t *testing.T) {
	t.Setenv("HYLLA_DGRAPH_ENDPOINT", "localhost:9080")

	called := false
	stub := func(context.Context, config.Config, editParams) error {
		called = true
		return nil
	}
	cmd := newEditCmdWith(&bytes.Buffer{}, stub)
	cmd.SilenceUsage = true
	cmd.SilenceErrors = true
	cmd.SetArgs([]string{
		"--file", "/tmp/f.go", "--line", "0",
		"--new-text", "x", "--artifact", "a",
		"--config", "/nonexistent/config.toml",
	})

	err := cmd.Execute()
	if err == nil {
		t.Fatal("--line 0 should produce an error, got nil")
	}
	if !strings.Contains(err.Error(), "--line") {
		t.Errorf("error %q should mention --line", err.Error())
	}
	if called {
		t.Fatal("seam must NOT be invoked when --line is 0")
	}
}

// TestApplyEdit_CoordinatorDrift_ClassifiesError asserts that a coordinator
// ErrDrift is translated into a user-friendly error that still passes
// errors.Is(err, gdd.ErrDrift).
func TestApplyEdit_CoordinatorDrift_ClassifiesError(t *testing.T) {
	dir := t.TempDir()
	f := dir + "/drift.txt"
	if err := os.WriteFile(f, []byte("alpha\nbeta\n"), 0o644); err != nil {
		t.Fatalf("write fixture: %v", err)
	}

	coord := &stubEditCoordinator{err: fmt.Errorf("hash changed: %w", gdd.ErrDrift)}
	p := editParams{FilePath: f, Line: 1, NewText: "ALPHA", ArtifactID: "a"}

	err := applyEdit(context.Background(), coord, p)
	if err == nil {
		t.Fatal("applyEdit with drift = nil error, want failure")
	}
	if !errors.Is(err, gdd.ErrDrift) {
		t.Errorf("errors.Is(err, ErrDrift) = false; err = %v", err)
	}
}

// TestApplyEdit_CoordinatorConflict_ClassifiesError asserts that a coordinator
// ErrConflict is translated and still passes errors.Is.
func TestApplyEdit_CoordinatorConflict_ClassifiesError(t *testing.T) {
	dir := t.TempDir()
	f := dir + "/conflict.txt"
	if err := os.WriteFile(f, []byte("alpha\nbeta\n"), 0o644); err != nil {
		t.Fatalf("write fixture: %v", err)
	}

	coord := &stubEditCoordinator{err: fmt.Errorf("ambiguous: %w", gdd.ErrConflict)}
	p := editParams{FilePath: f, Line: 1, NewText: "ALPHA", ArtifactID: "a"}

	err := applyEdit(context.Background(), coord, p)
	if err == nil {
		t.Fatal("applyEdit with conflict = nil error, want failure")
	}
	if !errors.Is(err, gdd.ErrConflict) {
		t.Errorf("errors.Is(err, ErrConflict) = false; err = %v", err)
	}
}

// TestRunEdit_FailsWithCancelledContext verifies the production runEdit wiring
// propagates a DGraph adapter failure as a wrapped error. A pre-cancelled
// context causes the adapter's schema-apply Alter to return immediately,
// exercising runEdit's build-storage-adapter error path without requiring a
// live DGraph.
func TestRunEdit_FailsWithCancelledContext(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	cancel() // immediately cancelled

	cfg := config.Config{
		DGraph: config.DGraphConfig{
			Endpoint:       "localhost:9080",
			PoolSize:       1,
			ConnectTimeout: 1 * time.Millisecond,
		},
		LogLevel: "info",
	}
	p := editParams{
		FilePath:   "/tmp/x.go",
		Line:       1,
		NewText:    "x",
		ArtifactID: "a",
	}

	err := runEdit(ctx, cfg, p)
	if err == nil {
		t.Fatal("runEdit with cancelled ctx = nil error, want failure")
	}
}
