package main

import (
	"context"
	"fmt"
	"io"
	"os"

	"github.com/evanmschultz/laslig"
	sdkmcp "github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/spf13/cobra"

	bageparser "github.com/evanmschultz/hylla/internal/adapters/parser/bage"
	"github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/config"
	"github.com/evanmschultz/hylla/internal/debrief"
	"github.com/evanmschultz/hylla/internal/mcp"
	"github.com/evanmschultz/hylla/internal/ports"
)

// serveFunc is the seam the serve subcommand drives. The production wiring
// builds a DGraph adapter, constructs an mcp.Server over it, and serves the MCP
// protocol over stdio until the client disconnects or ctx is cancelled; unit
// tests substitute a fake to exercise command wiring without a live DGraph or a
// blocking serve loop. Defined consumer-side here (the only place that needs
// it) per the hexagonal interface-at-the-consumer rule.
type serveFunc func(ctx context.Context, cfg config.Config) error

// runServe is the production serveFunc. It constructs the DGraph storage adapter
// from cfg, wraps it in an mcp.Server, and serves that server over a stdio
// transport. The adapter is closed before return so the subcommand never leaks a
// gRPC connection.
//
// The MCP protocol is newline-delimited JSON-RPC on stdin/stdout: stdout MUST
// carry only protocol frames, so this function emits no human output there. All
// diagnostics belong on stderr (see newServeCmd).
func runServe(ctx context.Context, cfg config.Config) error {
	adapter, err := dgraph.NewAdapter(ctx, dgraph.Config{
		Endpoint:       cfg.DGraph.Endpoint,
		PoolSize:       cfg.DGraph.PoolSize,
		ConnectTimeout: cfg.DGraph.ConnectTimeout,
	})
	if err != nil {
		return fmt.Errorf("build storage adapter: %w", err)
	}
	defer func() {
		// Close failures are non-fatal to the served session, which has
		// already ended by the time this defer runs; the error is discarded
		// only after the primary serve result is returned. A richer surfacing
		// belongs to a future logging seam.
		_ = adapter.Close()
	}()

	// Load §6.13 debrief recipes from the configured directory. A missing dir is
	// not an error — debriefs are optional. A malformed recipe file fails loud
	// (SPEC §1.1.5) so the operator learns about the configuration error up front
	// rather than silently losing the debrief surface.
	recipes, err := debrief.LoadRecipes(cfg.DebriefsDir)
	if err != nil {
		return fmt.Errorf("load debrief recipes: %w", err)
	}

	return serveOverTransport(ctx, adapter, &sdkmcp.StdioTransport{}, recipes)
}

// serveOverTransport constructs an mcp.Server over the given StoragePort and
// serves it over transport until the client disconnects or ctx is cancelled. It
// is split out of runServe so the server-construction-and-run path is unit
// testable with a fake StoragePort and an in-memory transport, independent of
// the DGraph adapter and the concrete stdio wire.
//
// DriftChecker wiring: if storage also implements ports.DriftChecker (i.e. the
// concrete *dgraph.Adapter passed by runServe), the hylla_vuln_drift tool is
// registered via WithDriftChecker. A type assertion is used rather than adding
// a second parameter because both interfaces are satisfied by the same concrete
// type and callers that pass a read-only stub (tests, future adapters) get
// a graceful no-op: WithDriftChecker(nil) is treated as absent by the server.
//
// Debriefs wiring: recipes is the pre-loaded §6.13 recipe set (from
// debrief.LoadRecipes). When the set is non-nil and non-empty, the
// hylla_debrief_run and hylla_debrief_list tools are registered. A nil or empty
// set is treated as absent — WithDebriefs(nil) is a no-op by contract.
func serveOverTransport(ctx context.Context, storage ports.StoragePort, transport sdkmcp.Transport, recipes *debrief.RecipeSet) error {
	// Wire the bage structural parser so the production server registers the
	// hylla_ingest WRITE tool (which has no meaning without a parser) and so the
	// Class-A (deterministic §6.12) skill surface has a parser seam to gather
	// real source files for the check pipeline. Without WithParser the server is
	// a READ-only adapter and every Class-A skill run fails loud as unsupported.
	opts := []mcp.Option{mcp.WithParser(bageparser.NewParser())}

	// Wire the DriftChecker when the storage adapter also implements it. The
	// concrete *dgraph.Adapter satisfies both ports.StoragePort and
	// ports.DriftChecker; a plain StoragePort stub (tests) does not and the
	// type assertion yields nil, which WithDriftChecker treats as absent.
	if dc, ok := storage.(ports.DriftChecker); ok {
		opts = append(opts, mcp.WithDriftChecker(dc))
	}

	// Wire §6.13 debrief recipes when the set is non-empty so hylla_debrief_run
	// and hylla_debrief_list register. An empty or nil set passes WithDebriefs(nil)
	// which is a no-op — tools are simply absent, matching today's behavior.
	if recipes != nil && len(recipes.Names()) > 0 {
		opts = append(opts, mcp.WithDebriefs(recipes))
	}

	srv, err := mcp.NewServer(storage, opts...)
	if err != nil {
		return fmt.Errorf("build mcp server: %w", err)
	}

	if err := srv.Run(ctx, transport); err != nil {
		return fmt.Errorf("serve mcp over stdio: %w", err)
	}
	return nil
}

// newServeCmd builds `hylla serve` (aliased `mcp`): the dogfood entry point that
// exposes the ingested graph to an MCP client over stdio. It loads the layered
// config and drives the production serveFunc.
//
// status output is written to a writer DISTINCT from stdout (os.Stderr in
// production) because stdout is reserved for the MCP JSON-RPC stream — any
// human-readable byte there would corrupt the protocol frame and break the
// client handshake.
func newServeCmd() *cobra.Command {
	return newServeCmdWith(os.Stderr, runServe)
}

// newServeCmdWith is the testable constructor: identical to newServeCmd but with
// the status writer and serve seam injected. Tests pass a buffer and a fake to
// assert wiring (config load, seam invocation, status notice) without a live
// DGraph or a blocking stdio serve loop.
func newServeCmdWith(status io.Writer, serve serveFunc) *cobra.Command {
	var cfgPath string

	cmd := &cobra.Command{
		Use:     "serve",
		Aliases: []string{"mcp"},
		Short:   "Serve the Hylla graph to an MCP client over stdio",
		Long: "Start the Hylla Model Context Protocol server. It loads config, " +
			"connects to DGraph, and serves the ingested graph's READ tools over " +
			"stdin/stdout so an MCP client (e.g. a coding agent) can query it. " +
			"stdout carries the MCP protocol; status output goes to stderr.",
		Args: cobra.NoArgs,
		RunE: func(cmd *cobra.Command, _ []string) error {
			cfg, err := config.Load(cfgPath)
			if err != nil {
				return fmt.Errorf("load config: %w", err)
			}

			p := newPrinter(status)
			if nerr := p.Notice(laslig.Notice{
				Level: laslig.NoticeInfoLevel,
				Title: "serving",
				Body:  fmt.Sprintf("mcp over stdio (%s)", cfg.DGraph.Endpoint),
			}); nerr != nil {
				return fmt.Errorf("render notice: %w", nerr)
			}

			if err := serve(cmd.Context(), cfg); err != nil {
				return fmt.Errorf("serve failed: %w", err)
			}
			return nil
		},
	}

	cmd.Flags().StringVar(&cfgPath, "config", config.DefaultPath, "path to the hylla config TOML")

	return cmd
}
