// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// Runner owns CLI execution with injected dependencies.
type Runner struct {
	logger  ports.Logger      // logger reports CLI lifecycle events.
	storage ports.StoragePort // storage writes structural/enrichment data.
	config  core.Config       // config holds resolved CLI defaults.
}

// NewRunner builds a CLI runner for the current process.
func NewRunner(logger ports.Logger, storage ports.StoragePort, config core.Config) *Runner {
	return &Runner{logger: logger, storage: storage, config: config}
}

// Run drives the CLI lifecycle for a single invocation.
func (r *Runner) Run(ctx context.Context, args []string) error {
	if r == nil {
		return fmt.Errorf("runner is nil")
	}

	if errs := preflightErrors(); len(errs) > 0 {
		return fmt.Errorf("preflight failed:\n- %s", strings.Join(errs, "\n- "))
	}
	if len(args) == 0 {
		return nil
	}
	switch strings.TrimSpace(args[0]) {
	case "inspect":
		return r.runInspect(ctx, args[1:])
	default:
		return fmt.Errorf("unknown command %q", strings.TrimSpace(args[0]))
	}
}
