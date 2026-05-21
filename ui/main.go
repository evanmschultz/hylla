package main

import (
	"context"
	"embed"
	"log"

	wails "github.com/wailsapp/wails/v2"
	"github.com/wailsapp/wails/v2/pkg/options"
	"github.com/wailsapp/wails/v2/pkg/options/assetserver"
)

//go:embed all:frontend/dist
var assets embed.FS

// App is the Wails application struct bound to the frontend via IPC.
// Public methods on App are reachable from JavaScript as window.go.main.App.*
type App struct {
	ctx context.Context
}

// NewApp constructs an App with default state. The Wails runtime injects
// context via OnStartup.
func NewApp() *App {
	return &App{}
}

// startup wires the runtime context. Called by Wails when the app starts.
func (a *App) startup(ctx context.Context) {
	a.ctx = ctx
}

// Ping is the minimal binding verifying Go↔FE wiring. Used by playwright
// smoke tests + milestone-1 sanity check.
func (a *App) Ping() string {
	return "pong from hylla wails host"
}

// newAppOptions builds the wails options.App struct for the given App
// instance. Extracted from main() so tests can verify the configuration
// without invoking wails.Run (which would launch a native window).
func newAppOptions(app *App) *options.App {
	return &options.App{
		Title:  "Hylla",
		Width:  1280,
		Height: 800,
		AssetServer: &assetserver.Options{
			Assets: assets,
		},
		BackgroundColour: &options.RGBA{R: 27, G: 38, B: 54, A: 255},
		OnStartup:        app.startup,
		Bind: []interface{}{
			app,
		},
	}
}

// run is the production entrypoint extracted from main() so tests can drive
// every line that does not require launching the wails runtime. main() is a
// one-statement wrapper that calls log.Fatal on any returned error; run()
// constructs the App, builds the options, and hands them to runWails (which
// defaults to wails.Run but can be swapped in tests).
func run() error {
	app := NewApp()
	return runWails(newAppOptions(app))
}

// runWails is the injection seam for the wails.Run call. Production code
// leaves it pointing at wails.Run; tests swap it for a stub that records the
// invocation without launching a native window.
var runWails = wails.Run

func main() {
	if err := run(); err != nil {
		log.Fatal(err)
	}
}
