package main

import (
	"bytes"
	"context"
	"strings"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/config"
	"github.com/evanmschultz/hylla/internal/core"
)

// TestIngestCmd_WiresArgsToRunner verifies that the positional path, --artifact,
// and --branch flags are parsed and threaded through to the ingest seam, and
// that a success renders a completion notice. The DGraph-backed production seam
// is replaced by a recording fake so this stays a unit test.
func TestIngestCmd_WiresArgsToRunner(t *testing.T) {
	t.Setenv("HYLLA_DGRAPH_ENDPOINT", "localhost:9080")

	var (
		gotPath string
		gotRef  core.ArtifactRef
		called  bool
	)
	fake := func(_ context.Context, _ config.Config, repoPath string, ref core.ArtifactRef, _ int64) error {
		called = true
		gotPath = repoPath
		gotRef = ref
		return nil
	}

	var out bytes.Buffer
	cmd := newIngestCmdWith(&out, fake)
	cmd.SetArgs([]string{
		"/tmp/repo",
		"--artifact", "github.com/owner/repo",
		"--branch", "main",
		"--config", "/nonexistent/config.toml",
	})

	if err := cmd.Execute(); err != nil {
		t.Fatalf("ingest Execute() = %v, want nil", err)
	}
	if !called {
		t.Fatal("ingest runner seam was not invoked")
	}
	if gotPath != "/tmp/repo" {
		t.Errorf("repoPath = %q, want /tmp/repo", gotPath)
	}
	if gotRef.ArtifactID != "github.com/owner/repo" || gotRef.Branch != "main" {
		t.Errorf("ref = %+v, want {github.com/owner/repo main}", gotRef)
	}
	if !strings.Contains(out.String(), "complete") {
		t.Errorf("output %q missing completion notice", out.String())
	}
}

// TestIngestCmd_RequiresArtifact asserts the --artifact flag is mandatory: an
// empty artifact id fails loud before any runner work.
func TestIngestCmd_RequiresArtifact(t *testing.T) {
	called := false
	fake := func(_ context.Context, _ config.Config, _ string, _ core.ArtifactRef, _ int64) error {
		called = true
		return nil
	}

	cmd := newIngestCmdWith(&bytes.Buffer{}, fake)
	cmd.SilenceUsage = true
	cmd.SilenceErrors = true
	cmd.SetArgs([]string{"/tmp/repo", "--config", "/nonexistent/config.toml"})

	if err := cmd.Execute(); err == nil {
		t.Fatal("ingest without --artifact = nil error, want failure")
	}
	if called {
		t.Fatal("runner seam invoked despite missing --artifact")
	}
}

// TestIngestCmd_RequiresPathArg asserts exactly one positional path argument is
// required.
func TestIngestCmd_RequiresPathArg(t *testing.T) {
	cmd := newIngestCmdWith(&bytes.Buffer{}, func(context.Context, config.Config, string, core.ArtifactRef, int64) error {
		return nil
	})
	cmd.SilenceUsage = true
	cmd.SilenceErrors = true
	cmd.SetArgs([]string{"--artifact", "x"})

	if err := cmd.Execute(); err == nil {
		t.Fatal("ingest with no path arg = nil error, want failure")
	}
}

// TestIngestCmd_DefaultVersionIsExecutionTime asserts that when --version is not
// supplied, the version passed to the runner is a Unix timestamp captured at
// RunE execution time (> 0, and at least as large as the timestamp taken just
// before the call). This verifies the fix for the frozen-at-build-time bug
// where time.Now() was evaluated during flag registration rather than during
// execution.
func TestIngestCmd_DefaultVersionIsExecutionTime(t *testing.T) {
	t.Setenv("HYLLA_DGRAPH_ENDPOINT", "localhost:9080")

	var gotVersion int64
	fake := func(_ context.Context, _ config.Config, _ string, _ core.ArtifactRef, v int64) error {
		gotVersion = v
		return nil
	}

	before := time.Now().UTC().Unix()
	cmd := newIngestCmdWith(&bytes.Buffer{}, fake)
	cmd.SetArgs([]string{
		"/tmp/repo",
		"--artifact", "github.com/owner/repo",
		"--config", "/nonexistent/config.toml",
	})
	if err := cmd.Execute(); err != nil {
		t.Fatalf("ingest Execute() = %v, want nil", err)
	}
	after := time.Now().UTC().Unix()

	if gotVersion < before || gotVersion > after {
		t.Errorf("default version %d not in execution-time range [%d, %d]", gotVersion, before, after)
	}
}

// TestIngestCmd_ExplicitVersionPassedThrough asserts that an explicit
// --version flag value is forwarded unchanged to the runner, overriding the
// execution-time default.
func TestIngestCmd_ExplicitVersionPassedThrough(t *testing.T) {
	t.Setenv("HYLLA_DGRAPH_ENDPOINT", "localhost:9080")

	const want int64 = 1700000000
	var gotVersion int64
	fake := func(_ context.Context, _ config.Config, _ string, _ core.ArtifactRef, v int64) error {
		gotVersion = v
		return nil
	}

	cmd := newIngestCmdWith(&bytes.Buffer{}, fake)
	cmd.SetArgs([]string{
		"/tmp/repo",
		"--artifact", "github.com/owner/repo",
		"--version", "1700000000",
		"--config", "/nonexistent/config.toml",
	})
	if err := cmd.Execute(); err != nil {
		t.Fatalf("ingest Execute() = %v, want nil", err)
	}
	if gotVersion != want {
		t.Errorf("explicit version = %d, want %d", gotVersion, want)
	}
}

// TestIngestCmd_PropagatesRunnerError asserts a runner failure surfaces as a
// non-nil command error rather than being swallowed.
func TestIngestCmd_PropagatesRunnerError(t *testing.T) {
	t.Setenv("HYLLA_DGRAPH_ENDPOINT", "localhost:9080")
	fake := func(context.Context, config.Config, string, core.ArtifactRef, int64) error {
		return context.DeadlineExceeded
	}
	cmd := newIngestCmdWith(&bytes.Buffer{}, fake)
	cmd.SilenceUsage = true
	cmd.SilenceErrors = true
	cmd.SetArgs([]string{"/tmp/repo", "--artifact", "a", "--config", "/nonexistent/config.toml"})

	if err := cmd.Execute(); err == nil {
		t.Fatal("ingest with failing runner = nil error, want propagated failure")
	}
}

// TestRunIngest_FailsWithCancelledContext verifies the production runIngest
// wiring propagates a DGraph adapter failure as a wrapped error. A
// pre-cancelled context causes the schema Alter call to return immediately
// (context.Canceled), exercising runIngest's error return path without
// requiring a live DGraph. This covers the build-storage-adapter + deferred
// close path in a fast, hermetic unit test.
func TestRunIngest_FailsWithCancelledContext(t *testing.T) {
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
	ref := core.ArtifactRef{ArtifactID: "github.com/test/repo", Branch: "main"}

	err := runIngest(ctx, cfg, "/tmp/nonexistent", ref, 1)
	if err == nil {
		t.Fatal("runIngest with cancelled ctx = nil error, want failure")
	}
}
