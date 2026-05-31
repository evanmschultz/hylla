package main

import (
	"context"
	"errors"
	"os"
	"os/exec"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/internal/service/artifact"
	"github.com/wailsapp/wails/v2/pkg/options"
)

// TestApp_Ping_ReturnsHostGreeting locks the Ping binding contract used by
// playwright smoke tests + milestone-1 sanity check. The frontend stubs
// window.go.main.App.Ping and asserts the host returns this exact string.
func TestApp_Ping_ReturnsHostGreeting(t *testing.T) {
	app := NewApp(artifact.New(&ports.FakeStorage{}))
	got := app.Ping()
	want := "pong from hylla wails host"
	if got != want {
		t.Errorf("App.Ping() = %q; want %q", got, want)
	}
}

// TestApp_Startup_StoresContext verifies the OnStartup callback persists the
// wails-injected context onto the App struct so later bindings can read it.
// Drives coverage of the startup wiring path that wails itself invokes at
// runtime but unit tests cannot otherwise reach.
func TestApp_Startup_StoresContext(t *testing.T) {
	app := NewApp(artifact.New(&ports.FakeStorage{}))
	ctx := context.Background()
	app.startup(ctx)
	if app.ctx != ctx {
		t.Errorf("App.ctx after startup = %v; want %v", app.ctx, ctx)
	}
}

// TestNewAppOptions_BindsAppAndWiresStartup verifies the wails options
// struct returned by newAppOptions points at the expected App instance via
// the Bind slice + carries the startup callback. Avoids invoking wails.Run
// (which opens a native window) while still exercising the configuration
// path that main() takes in production.
func TestNewAppOptions_BindsAppAndWiresStartup(t *testing.T) {
	app := NewApp(artifact.New(&ports.FakeStorage{}))
	opts := newAppOptions(app)
	if opts.Title != "Hylla" {
		t.Errorf("opts.Title = %q; want %q", opts.Title, "Hylla")
	}
	if opts.Width != 1280 || opts.Height != 800 {
		t.Errorf("opts size = (%d, %d); want (1280, 800)", opts.Width, opts.Height)
	}
	if opts.AssetServer == nil {
		t.Fatal("opts.AssetServer is nil; want non-nil")
	}
	if opts.OnStartup == nil {
		t.Fatal("opts.OnStartup is nil; want non-nil")
	}
	if len(opts.Bind) != 1 || opts.Bind[0] != app {
		t.Errorf("opts.Bind = %v; want [%v]", opts.Bind, app)
	}
}

// TestRun_DispatchesToRunWails verifies run() builds options + forwards them
// to the runWails injection seam, returning whatever runWails returns. Tests
// the success path so main()'s log.Fatal branch is unreachable in this case.
// HYLLA_UI_STORAGE=fake avoids dialing DGraph in unit tests.
func TestRun_DispatchesToRunWails(t *testing.T) {
	t.Setenv("HYLLA_UI_STORAGE", "fake")
	var captured *options.App
	prev := runWails
	defer func() { runWails = prev }()
	runWails = func(opts *options.App) error {
		captured = opts
		return nil
	}
	if err := run(); err != nil {
		t.Fatalf("run() error = %v; want nil", err)
	}
	if captured == nil {
		t.Fatal("runWails was not invoked")
	}
	if captured.Title != "Hylla" {
		t.Errorf("captured.Title = %q; want %q", captured.Title, "Hylla")
	}
}

// TestRun_PropagatesRunWailsError verifies run() surfaces wails.Run errors
// so main()'s log.Fatal branch fires correctly on a real failure.
// HYLLA_UI_STORAGE=fake avoids dialing DGraph in unit tests.
func TestRun_PropagatesRunWailsError(t *testing.T) {
	t.Setenv("HYLLA_UI_STORAGE", "fake")
	sentinel := errors.New("runtime boot failed")
	prev := runWails
	defer func() { runWails = prev }()
	runWails = func(*options.App) error { return sentinel }
	err := run()
	if !errors.Is(err, sentinel) {
		t.Errorf("run() error = %v; want %v", err, sentinel)
	}
}

// TestNewApp_NilArtifactServicePanics verifies NewApp panics on a nil artifact
// service so misconfigured dependency graphs are caught at startup rather than
// producing opaque nil-pointer dereferences at query time.
func TestNewApp_NilArtifactServicePanics(t *testing.T) {
	defer func() {
		if r := recover(); r == nil {
			t.Fatal("NewApp(nil) did not panic")
		}
	}()
	_ = NewApp(nil)
}

// TestApp_GetArtifact_ReturnsDTOFromService verifies the happy path: a seeded
// FakeStorage result is fetched via the artifact service, converted to an
// ArtifactDTO by dtoFromMeta, and the ref round-trips through the parser to the
// correct core.ArtifactRef fields on the storage call.
func TestApp_GetArtifact_ReturnsDTOFromService(t *testing.T) {
	ts := time.Date(2026, 1, 15, 12, 0, 0, 0, time.UTC)
	fake := &ports.FakeStorage{
		ReadArtifactResult: ports.ArtifactMeta{
			SourceURL:       "https://github.com/evanmschultz/hylla.git",
			IngestTimestamp: ts,
			ContentHash:     "abc123",
			Description:     "test artifact",
		},
	}
	app := NewApp(artifact.New(fake))
	ctx := context.Background()

	got, err := app.GetArtifact(ctx, "github.com/evanmschultz/hylla@polyglot-foundation")
	if err != nil {
		t.Fatalf("GetArtifact() error = %v; want nil", err)
	}
	if got.SourceURL != "https://github.com/evanmschultz/hylla.git" {
		t.Errorf("SourceURL = %q; want %q", got.SourceURL, "https://github.com/evanmschultz/hylla.git")
	}
	if got.ContentHash != "abc123" {
		t.Errorf("ContentHash = %q; want %q", got.ContentHash, "abc123")
	}
	if got.Description != "test artifact" {
		t.Errorf("Description = %q; want %q", got.Description, "test artifact")
	}
	wantTS := ts.Format(time.RFC3339)
	if got.IngestTimestamp != wantTS {
		t.Errorf("IngestTimestamp = %q; want %q", got.IngestTimestamp, wantTS)
	}
	// Verify the ref was parsed correctly and forwarded to the storage layer.
	if len(fake.ReadArtifactCalls) != 1 {
		t.Fatalf("ReadArtifactCalls len = %d; want 1", len(fake.ReadArtifactCalls))
	}
	wantRef := core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "polyglot-foundation"}
	if fake.ReadArtifactCalls[0].Ref != wantRef {
		t.Errorf("ReadArtifactCalls[0].Ref = %+v; want %+v", fake.ReadArtifactCalls[0].Ref, wantRef)
	}
}

// TestApp_GetArtifact_PropagatesNotFound verifies GetArtifact surfaces
// ports.ErrArtifactNotFound from the storage layer so callers can use
// errors.Is to distinguish a missing artifact from a validation failure.
func TestApp_GetArtifact_PropagatesNotFound(t *testing.T) {
	fake := &ports.FakeStorage{
		ReadArtifactErr: ports.ErrArtifactNotFound,
	}
	app := NewApp(artifact.New(fake))
	ctx := context.Background()

	_, err := app.GetArtifact(ctx, "github.com/evanmschultz/hylla@main")
	if !errors.Is(err, ports.ErrArtifactNotFound) {
		t.Errorf("GetArtifact() error = %v; want errors.Is(err, ports.ErrArtifactNotFound)", err)
	}
}

// TestApp_GetArtifact_RejectsInvalidRefs verifies that every malformed ref
// returns ErrInvalidArtifactRef and makes zero calls to the storage layer.
func TestApp_GetArtifact_RejectsInvalidRefs(t *testing.T) {
	cases := []struct {
		name string
		ref  string
	}{
		{"empty", ""},
		{"no_at", "foo"},
		{"empty_branch", "foo@"},
		{"empty_artifact_id", "@bar"},
		{"multiple_at", "a@b@c"},
		{"whitespace_padded", " foo@bar "},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			fake := &ports.FakeStorage{}
			app := NewApp(artifact.New(fake))
			ctx := context.Background()

			_, err := app.GetArtifact(ctx, tc.ref)
			if !errors.Is(err, ErrInvalidArtifactRef) {
				t.Errorf("GetArtifact(%q) error = %v; want errors.Is(err, ErrInvalidArtifactRef)", tc.ref, err)
			}
			if len(fake.ReadArtifactCalls) != 0 {
				t.Errorf("GetArtifact(%q): storage was called %d times; want 0", tc.ref, len(fake.ReadArtifactCalls))
			}
		})
	}
}

// TestNewStorage_FakeEnv_ReturnsFakeStorage verifies that HYLLA_UI_STORAGE=fake
// returns a *ports.FakeStorage seeded with a deterministic IngestTimestamp and
// a non-empty SourceURL matching the FE seeded-ref contract.
func TestNewStorage_FakeEnv_ReturnsFakeStorage(t *testing.T) {
	t.Setenv("HYLLA_UI_STORAGE", "fake")
	ctx := context.Background()

	storage, err := newStorage(ctx)
	if err != nil {
		t.Fatalf("newStorage() error = %v; want nil", err)
	}
	fake, ok := storage.(*ports.FakeStorage)
	if !ok {
		t.Fatalf("newStorage() returned %T; want *ports.FakeStorage", storage)
	}
	if fake.ReadArtifactResult.SourceURL == "" {
		t.Error("ReadArtifactResult.SourceURL is empty; want non-empty")
	}
	wantTime := time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)
	if !fake.ReadArtifactResult.IngestTimestamp.Equal(wantTime) {
		t.Errorf("ReadArtifactResult.IngestTimestamp = %v; want %v",
			fake.ReadArtifactResult.IngestTimestamp, wantTime)
	}
}

// TestNewStorage_MalformedPoolSize_Fatals verifies that a non-integer
// HYLLA_DGRAPH_POOL_SIZE causes the process to exit non-zero via log.Fatal.
// Option A: subprocess test — the test re-invokes the test binary in a child
// process with the malformed env var set, asserting non-zero exit.
func TestNewStorage_MalformedPoolSize_Fatals(t *testing.T) {
	// Sentinel: when running as the subprocess, exercise the fatal path directly.
	if os.Getenv("FATAL_SUBPROCESS_TEST") == "pool_size" {
		ctx := context.Background()
		// This call must log.Fatal; if it returns, the subprocess exits 0 (fail).
		_, _ = newStorage(ctx) //nolint:errcheck // fatal branch; return is unreachable
		return
	}

	cmd := exec.Command(os.Args[0], "-test.run=TestNewStorage_MalformedPoolSize_Fatals", "-test.v")
	cmd.Env = append(
		os.Environ(),
		"FATAL_SUBPROCESS_TEST=pool_size",
		"HYLLA_UI_STORAGE=dgraph",
		"HYLLA_DGRAPH_POOL_SIZE=abc",
	)
	err := cmd.Run()
	if err == nil {
		t.Fatal("expected subprocess to exit non-zero due to log.Fatal; got exit 0")
	}
}

// TestNewStorage_MalformedConnectTimeout_Fatals verifies that a non-integer
// HYLLA_DGRAPH_CONNECT_TIMEOUT_SEC causes the process to exit non-zero via log.Fatal.
// Option A: subprocess test — see TestNewStorage_MalformedPoolSize_Fatals for pattern.
func TestNewStorage_MalformedConnectTimeout_Fatals(t *testing.T) {
	if os.Getenv("FATAL_SUBPROCESS_TEST") == "connect_timeout" {
		ctx := context.Background()
		_, _ = newStorage(ctx) //nolint:errcheck // fatal branch; return is unreachable
		return
	}

	cmd := exec.Command(os.Args[0], "-test.run=TestNewStorage_MalformedConnectTimeout_Fatals", "-test.v")
	cmd.Env = append(
		os.Environ(),
		"FATAL_SUBPROCESS_TEST=connect_timeout",
		"HYLLA_UI_STORAGE=dgraph",
		"HYLLA_DGRAPH_CONNECT_TIMEOUT_SEC=xyz",
	)
	err := cmd.Run()
	if err == nil {
		t.Fatal("expected subprocess to exit non-zero due to log.Fatal; got exit 0")
	}
}

// TestNewStorage_UnknownStorageEnv_Fatals verifies that an unrecognised
// HYLLA_UI_STORAGE value causes the process to exit non-zero via log.Fatal.
// Option A: subprocess test — see TestNewStorage_MalformedPoolSize_Fatals for pattern.
func TestNewStorage_UnknownStorageEnv_Fatals(t *testing.T) {
	if os.Getenv("FATAL_SUBPROCESS_TEST") == "unknown_storage" {
		ctx := context.Background()
		_, _ = newStorage(ctx) //nolint:errcheck // fatal branch; return is unreachable
		return
	}

	cmd := exec.Command(os.Args[0], "-test.run=TestNewStorage_UnknownStorageEnv_Fatals", "-test.v")
	cmd.Env = append(
		os.Environ(),
		"FATAL_SUBPROCESS_TEST=unknown_storage",
		"HYLLA_UI_STORAGE=banana",
	)
	err := cmd.Run()
	if err == nil {
		t.Fatal("expected subprocess to exit non-zero due to log.Fatal; got exit 0")
	}
}
