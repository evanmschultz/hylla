// Package cli wires CLI commands to application services.
package cli

import (
	"context"

	"github.com/evanmschultz/hylla/internal/ports"
)

// Runner owns CLI execution with injected dependencies.
type Runner struct {
	logger ports.Logger
}

// NewRunner builds a CLI runner for the current process.
func NewRunner(logger ports.Logger) *Runner {
	return &Runner{logger: logger}
}

// Run drives the CLI lifecycle for a single invocation.
func (r *Runner) Run(ctx context.Context, args []string) error {
	_ = ctx
	_ = args

	r.logger.Info("hylla cli starting")
	return nil
}
