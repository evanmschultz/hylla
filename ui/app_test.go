package main

import (
	"context"
	"errors"
	"testing"

	"github.com/wailsapp/wails/v2/pkg/options"
)

// TestApp_Ping_ReturnsHostGreeting locks the Ping binding contract used by
// playwright smoke tests + milestone-1 sanity check. The frontend stubs
// window.go.main.App.Ping and asserts the host returns this exact string.
func TestApp_Ping_ReturnsHostGreeting(t *testing.T) {
	app := NewApp()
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
	app := NewApp()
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
	app := NewApp()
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
func TestRun_DispatchesToRunWails(t *testing.T) {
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
func TestRun_PropagatesRunWailsError(t *testing.T) {
	sentinel := errors.New("runtime boot failed")
	prev := runWails
	defer func() { runWails = prev }()
	runWails = func(*options.App) error { return sentinel }
	err := run()
	if !errors.Is(err, sentinel) {
		t.Errorf("run() error = %v; want %v", err, sentinel)
	}
}
