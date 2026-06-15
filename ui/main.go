package main

import (
	"context"
	"embed"
	"errors"
	"fmt"
	"log"
	"os"
	"strconv"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/internal/service/artifact"
	wails "github.com/wailsapp/wails/v2"
	"github.com/wailsapp/wails/v2/pkg/options"
	"github.com/wailsapp/wails/v2/pkg/options/assetserver"
)

// ErrInvalidSearchQuery is returned by SearchNodes when the query, artifactID,
// or branch parameter fails Wails-boundary validation. Callers may use
// errors.Is to distinguish a malformed query from a storage-layer error.
var ErrInvalidSearchQuery = errors.New("invalid search query")

// ErrInvalidGraphRef is returned by GraphForArtifact when the artifactID or
// branch parameter fails Wails-boundary validation. Callers may use errors.Is
// to distinguish a malformed ref from a storage-layer miss.
var ErrInvalidGraphRef = errors.New("invalid graph ref")

// ErrInvalidArtifactRef is returned by GetArtifact when the supplied ref
// string fails Wails-boundary validation. Callers may use errors.Is to
// distinguish a malformed ref from a storage-layer miss.
var ErrInvalidArtifactRef = errors.New("invalid artifact ref")

//go:embed all:frontend/dist
var assets embed.FS

// App is the Wails application struct bound to the frontend via IPC.
// It stores the Wails runtime context, the injected artifact service used by
// IPC bindings, and the storage port used by graph queries.
// Public methods on App are reachable from JavaScript as window.go.main.App.*
type App struct {
	ctx       context.Context
	artifacts artifact.Artifact
	storage   ports.StoragePort
}

// NewApp constructs an App with the given artifact service and storage port.
// It panics if artifacts or storage is nil, since both are required for the
// IPC bindings to function correctly.
func NewApp(artifacts artifact.Artifact, storage ports.StoragePort) *App {
	if artifacts == nil {
		panic("NewApp: artifacts service is nil")
	}
	if storage == nil {
		panic("NewApp: storage port is nil")
	}
	return &App{
		artifacts: artifacts,
		storage:   storage,
	}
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

// GetArtifact fetches artifact metadata for ref in core.ArtifactRef.String form
// and returns an ArtifactDTO for Wails callers.
//
// ref must be in "artifactID@branch" format (the canonical
// core.ArtifactRef.String form). GetArtifact rejects leading/trailing
// whitespace, missing "@", an empty artifact ID, an empty branch, and
// multiple "@" characters — all with ErrInvalidArtifactRef. A valid ref is
// split on the first "@" and delegated to the injected artifact service;
// service and storage errors are propagated unchanged.
func (a *App) GetArtifact(ctx context.Context, ref string) (ArtifactDTO, error) {
	// Reject leading/trailing whitespace before any other check.
	if strings.TrimSpace(ref) != ref {
		return ArtifactDTO{}, fmt.Errorf("GetArtifact: %w: leading/trailing whitespace in ref %q", ErrInvalidArtifactRef, ref)
	}
	// Reject empty ref.
	if ref == "" {
		return ArtifactDTO{}, fmt.Errorf("GetArtifact: %w: ref is empty", ErrInvalidArtifactRef)
	}
	artifactID, branch, found := strings.Cut(ref, "@")
	if !found {
		return ArtifactDTO{}, fmt.Errorf("GetArtifact: %w: ref %q missing '@'", ErrInvalidArtifactRef, ref)
	}
	if artifactID == "" {
		return ArtifactDTO{}, fmt.Errorf("GetArtifact: %w: ref %q has empty artifact ID", ErrInvalidArtifactRef, ref)
	}
	if branch == "" {
		return ArtifactDTO{}, fmt.Errorf("GetArtifact: %w: ref %q has empty branch", ErrInvalidArtifactRef, ref)
	}
	if strings.Contains(branch, "@") {
		return ArtifactDTO{}, fmt.Errorf("GetArtifact: %w: ref %q contains multiple '@'", ErrInvalidArtifactRef, ref)
	}
	meta, err := a.artifacts.Get(ctx, core.ArtifactRef{ArtifactID: artifactID, Branch: branch})
	if err != nil {
		return ArtifactDTO{}, err
	}
	return dtoFromMeta(meta), nil
}

// GraphForArtifact fetches all nodes and edges for the artifact identified by
// artifactID and branch, maps them to a GraphDTO, and returns it to the FE via
// Wails IPC. Both QueryNodes and QueryEdges are called for the same ArtifactRef;
// if QueryEdges returns an error it is propagated unchanged.
//
// artifactID must be non-empty and must not contain leading/trailing whitespace.
// branch must be non-empty and must not contain leading/trailing whitespace.
// Either violation returns ErrInvalidGraphRef. Storage errors are propagated
// unchanged so callers can errors.Is against ports.ErrArtifactNotFound.
func (a *App) GraphForArtifact(ctx context.Context, artifactID, branch string) (GraphDTO, error) {
	if strings.TrimSpace(artifactID) != artifactID || artifactID == "" {
		return GraphDTO{}, fmt.Errorf("GraphForArtifact: %w: artifactID %q is empty or has leading/trailing whitespace", ErrInvalidGraphRef, artifactID)
	}
	if strings.TrimSpace(branch) != branch || branch == "" {
		return GraphDTO{}, fmt.Errorf("GraphForArtifact: %w: branch %q is empty or has leading/trailing whitespace", ErrInvalidGraphRef, branch)
	}
	ref := core.ArtifactRef{ArtifactID: artifactID, Branch: branch}
	nodes, err := a.storage.QueryNodes(ctx, ports.NodeQuery{ArtifactRef: ref})
	if err != nil {
		return GraphDTO{}, err
	}
	edges, err := a.storage.QueryEdges(ctx, ports.EdgeQuery{ArtifactRef: ref})
	if err != nil {
		return GraphDTO{}, err
	}
	return graphDTOFromNodesAndEdges(nodes, edges), nil
}

// searchNodesCap is the maximum number of nodes fetched from storage in a
// SearchNodes call before substring filtering. A sane cap prevents unbounded
// memory usage on large graphs while still returning useful results.
const searchNodesCap = 500

// SearchNodes queries the storage for nodes belonging to the artifact
// identified by artifactID and branch, filters them to those whose ID or
// Summary contains query as a case-insensitive substring, and returns up to
// searchNodesCap mapped SearchResultDTOs.
//
// query must be non-empty and must not contain leading/trailing whitespace.
// artifactID must be non-empty and must not contain leading/trailing whitespace.
// branch must be non-empty and must not contain leading/trailing whitespace.
// Any of these violations returns ErrInvalidSearchQuery. Storage errors are
// propagated unchanged so callers can errors.Is against ports.ErrArtifactNotFound.
func (a *App) SearchNodes(ctx context.Context, query, artifactID, branch string) ([]SearchResultDTO, error) {
	if strings.TrimSpace(query) != query || query == "" {
		return nil, fmt.Errorf("SearchNodes: %w: query %q is empty or has leading/trailing whitespace", ErrInvalidSearchQuery, query)
	}
	if strings.TrimSpace(artifactID) != artifactID || artifactID == "" {
		return nil, fmt.Errorf("SearchNodes: %w: artifactID %q is empty or has leading/trailing whitespace", ErrInvalidSearchQuery, artifactID)
	}
	if strings.TrimSpace(branch) != branch || branch == "" {
		return nil, fmt.Errorf("SearchNodes: %w: branch %q is empty or has leading/trailing whitespace", ErrInvalidSearchQuery, branch)
	}

	ref := core.ArtifactRef{ArtifactID: artifactID, Branch: branch}
	nodes, err := a.storage.QueryNodes(ctx, ports.NodeQuery{ArtifactRef: ref, Limit: searchNodesCap})
	if err != nil {
		return nil, err
	}

	lower := strings.ToLower(query)
	var results []SearchResultDTO
	for _, n := range nodes {
		if strings.Contains(strings.ToLower(n.Core.ID), lower) ||
			strings.Contains(strings.ToLower(n.Core.Summary), lower) {
			results = append(results, searchResultDTOFromNode(n))
		}
	}

	if results == nil {
		results = []SearchResultDTO{}
	}
	return results, nil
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

// newStorage reads HYLLA_UI_STORAGE and returns the matching ports.StoragePort.
// An empty or unset value or the literal string "dgraph" returns a production
// DGraph adapter constructed from HYLLA_DGRAPH_ENDPOINT (default
// "localhost:9080"), HYLLA_DGRAPH_POOL_SIZE (default 4), and
// HYLLA_DGRAPH_CONNECT_TIMEOUT_SEC (default 10). Malformed numeric env values
// (whitespace-only, non-numeric, or parse errors after TrimSpace) call
// log.Fatal with a descriptive message naming the env var and the invalid
// value — there is NO silent fallback to the default per [[fail-loud-always]].
// The literal string "fake" returns a seeded *ports.FakeStorage whose
// ReadArtifactResult contains a pre-populated ArtifactMeta with deterministic
// IngestTimestamp for ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla",
// Branch: "polyglot-foundation"} — matching the FE seeded-ref contract for
// droplet_19_fe_artifact_live_row. Any other non-empty HYLLA_UI_STORAGE value
// calls log.Fatal with a descriptive message naming the accepted values; there
// is no silent fallback per [[fail-loud-always]].
func newStorage(ctx context.Context) (ports.StoragePort, error) {
	val := strings.TrimSpace(os.Getenv("HYLLA_UI_STORAGE"))
	switch val {
	case "", "dgraph":
		endpoint := strings.TrimSpace(os.Getenv("HYLLA_DGRAPH_ENDPOINT"))
		if endpoint == "" {
			endpoint = "localhost:9080"
		}

		poolSize := 4
		if poolRaw := strings.TrimSpace(os.Getenv("HYLLA_DGRAPH_POOL_SIZE")); poolRaw != "" {
			n, err := strconv.Atoi(poolRaw)
			if err != nil {
				log.Fatalf("HYLLA_DGRAPH_POOL_SIZE=%q is not a valid integer: %v", poolRaw, err)
			}
			poolSize = n
		}

		timeoutSec := 10
		if timeoutRaw := strings.TrimSpace(os.Getenv("HYLLA_DGRAPH_CONNECT_TIMEOUT_SEC")); timeoutRaw != "" {
			n, err := strconv.Atoi(timeoutRaw)
			if err != nil {
				log.Fatalf("HYLLA_DGRAPH_CONNECT_TIMEOUT_SEC=%q is not a valid integer: %v", timeoutRaw, err)
			}
			timeoutSec = n
		}

		cfg := dgraph.Config{
			Endpoint:       endpoint,
			PoolSize:       poolSize,
			ConnectTimeout: time.Duration(timeoutSec) * time.Second,
		}
		return dgraph.NewAdapter(ctx, cfg)

	case "fake":
		seededTime := time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)
		return &ports.FakeStorage{
			ReadArtifactResult: ports.ArtifactMeta{
				SourceURL:       "https://github.com/evanmschultz/hylla",
				IngestTimestamp: seededTime,
				ContentHash:     "seeded",
				Description:     "Hylla polyglot-foundation (seeded dev fixture)",
			},
		}, nil

	default:
		log.Fatalf("HYLLA_UI_STORAGE=%q is not a recognised value; accepted: empty (default DGraph), \"dgraph\", \"fake\"", val)
		return nil, nil // unreachable; satisfies the compiler
	}
}

// run is the production entrypoint extracted from main() so tests can drive
// every line that does not require launching the wails runtime. main() is a
// one-statement wrapper that calls log.Fatal on any returned error; run()
// constructs the App, builds the options, and hands them to runWails (which
// defaults to wails.Run but can be swapped in tests).
func run() error {
	storage, err := newStorage(context.Background())
	if err != nil {
		return fmt.Errorf("storage init: %w", err)
	}
	artifacts := artifact.New(storage)
	app := NewApp(artifacts, storage)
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
