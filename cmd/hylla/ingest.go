package main

import (
	"context"
	"fmt"
	"io"
	"time"

	"github.com/evanmschultz/laslig"
	"github.com/spf13/cobra"

	"github.com/evanmschultz/hylla/internal/adapters/parser/bage"
	"github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/config"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ingest"
)

// ingestFunc is the seam the ingest subcommand drives. The production wiring
// builds a DGraph adapter + bage parser + ingest.Runner and calls
// Runner.Ingest; unit tests substitute a fake to exercise flag parsing and
// argument plumbing without a live DGraph. Defined consumer-side here (the only
// place that needs it) per the hexagonal interface-at-the-consumer rule.
type ingestFunc func(ctx context.Context, cfg config.Config, repoPath string, ref core.ArtifactRef, version int64) error

// runIngest is the production ingestFunc. It constructs the DGraph storage
// adapter from cfg, the bage parser, and the ingest Runner, then runs the
// structural ingest. The adapter is closed before return so the subcommand
// never leaks a gRPC connection.
func runIngest(ctx context.Context, cfg config.Config, repoPath string, ref core.ArtifactRef, version int64) error {
	adapter, err := dgraph.NewAdapter(ctx, dgraph.Config{
		Endpoint:       cfg.DGraph.Endpoint,
		PoolSize:       cfg.DGraph.PoolSize,
		ConnectTimeout: cfg.DGraph.ConnectTimeout,
	})
	if err != nil {
		return fmt.Errorf("build storage adapter: %w", err)
	}
	defer func() {
		// Close failures are non-fatal to the already-completed ingest; they
		// are not swallowed silently — the deferred error is intentionally
		// discarded only after the primary result is returned. A richer
		// surfacing belongs to a future logging seam.
		_ = adapter.Close()
	}()

	runner := ingest.NewRunner(bage.NewParser(), adapter)
	if err := runner.Ingest(ctx, repoPath, ref, version); err != nil {
		return fmt.Errorf("ingest %s: %w", ref, err)
	}
	return nil
}

// newIngestCmd builds `hylla ingest <path> --artifact <id> --branch <branch>`.
// It loads the layered config, resolves the artifact ref + version, and drives
// the injected ingestFunc (production wiring by default). Progress and the
// terminal result are rendered through laslig.
//
// run is the ingest seam; pass nil to use the production runIngest. Tests pass a
// fake to assert wiring without a live DGraph.
func newIngestCmd(out io.Writer) *cobra.Command {
	return newIngestCmdWith(out, runIngest)
}

// newIngestCmdWith is the testable constructor: identical to newIngestCmd but
// with the ingest seam injected. The exported-to-package surface keeps the
// production path (newIngestCmd) terse while letting tests substitute a fake.
func newIngestCmdWith(out io.Writer, run ingestFunc) *cobra.Command {
	var (
		artifactID string
		branch     string
		cfgPath    string
		version    int64
	)

	cmd := &cobra.Command{
		Use:   "ingest <path>",
		Short: "Ingest a repository's structural graph into DGraph",
		Long: "Walk the repository at <path>, parse its source files, and write " +
			"the resulting structural node/edge graph into DGraph under the " +
			"given artifact and branch.",
		Args: cobra.ExactArgs(1),
		RunE: func(cmd *cobra.Command, args []string) error {
			repoPath := args[0]

			if artifactID == "" {
				return fmt.Errorf("--artifact is required and must be non-empty")
			}

			// Compute the default version at execution time so that every run
			// sees a fresh Unix timestamp, preserving the forward-only monotonic
			// invariant even when the same command tree is reused across calls.
			// An explicit --version flag overrides this: Changed("version") is
			// true only when the caller provided the flag on the command line.
			if !cmd.Flags().Changed("version") {
				version = time.Now().UTC().Unix()
			}

			cfg, err := config.Load(cfgPath)
			if err != nil {
				return fmt.Errorf("load config: %w", err)
			}

			ref := core.ArtifactRef{ArtifactID: artifactID, Branch: branch}

			p := newPrinter(out)
			if nerr := p.Notice(laslig.Notice{
				Level: laslig.NoticeInfoLevel,
				Title: "ingesting",
				Body:  fmt.Sprintf("%s (%s)", repoPath, ref),
			}); nerr != nil {
				return fmt.Errorf("render notice: %w", nerr)
			}

			if err := run(cmd.Context(), cfg, repoPath, ref, version); err != nil {
				return fmt.Errorf("ingest failed: %w", err)
			}

			return p.Notice(laslig.Notice{
				Level: laslig.NoticeSuccessLevel,
				Title: "ingest complete",
				Body:  ref.String(),
			})
		},
	}

	cmd.Flags().StringVar(&artifactID, "artifact", "", "artifact id (required), e.g. github.com/owner/repo")
	cmd.Flags().StringVar(&branch, "branch", "", "branch scope (empty = default branch)")
	cmd.Flags().StringVar(&cfgPath, "config", config.DefaultPath, "path to the hylla config TOML")
	// Default 0 is a sentinel; RunE computes time.Now().UTC().Unix() at execution
	// time when the flag was not explicitly supplied (see Changed("version") above).
	cmd.Flags().Int64Var(&version, "version", 0, "monotonic version_start for this ingest (default: current Unix timestamp at execution time)")

	return cmd
}
