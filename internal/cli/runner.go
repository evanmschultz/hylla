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
	logger  ports.Logger
	storage ports.StoragePort
}

// NewRunner builds a CLI runner for the current process.
func NewRunner(logger ports.Logger, storage ports.StoragePort) *Runner {
	return &Runner{logger: logger, storage: storage}
}

// Run drives the CLI lifecycle for a single invocation.
func (r *Runner) Run(ctx context.Context, args []string) error {
	_ = ctx
	_ = args

	r.logger.Info("hylla cli starting")
	if errs := preflightErrors(); len(errs) > 0 {
		return fmt.Errorf("preflight failed:\n- %s", strings.Join(errs, "\n- "))
	}
	_ = r.storage
	return nil
}
