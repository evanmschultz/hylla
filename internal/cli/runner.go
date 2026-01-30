// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/ports"
)

// Runner owns CLI execution with injected dependencies.
type Runner struct {
	logger     ports.Logger      // logger reports CLI lifecycle events.
	storage    ports.StoragePort // storage writes structural/enrichment data.
	dgraphAddr string            // dgraphAddr is the Dgraph gRPC address for inspect helpers.
}

// NewRunner builds a CLI runner for the current process.
func NewRunner(logger ports.Logger, storage ports.StoragePort, dgraphAddr string) *Runner {
	return &Runner{logger: logger, storage: storage, dgraphAddr: strings.TrimSpace(dgraphAddr)}
}

// Run drives the CLI lifecycle for a single invocation.
func (r *Runner) Run(ctx context.Context, args []string) error {
	if r == nil {
		return fmt.Errorf("runner is nil")
	}

	r.logger.Info("hylla cli starting")
	if errs := preflightErrors(); len(errs) > 0 {
		return fmt.Errorf("preflight failed:\n- %s", strings.Join(errs, "\n- "))
	}

	options, remaining, err := parseGlobalArgs(args)
	if err != nil {
		return err
	}
	if err := applyLogLevel(r.logger, options.LogLevel); err != nil {
		return err
	}

	if len(remaining) == 0 {
		return nil
	}
	switch strings.TrimSpace(remaining[0]) {
	case "inspect":
		return r.runInspect(ctx, remaining[1:])
	default:
		return fmt.Errorf("unknown command %q", strings.TrimSpace(remaining[0]))
	}
}
