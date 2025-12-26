package cli

import (
	"context"

	"github.com/evanmschultz/hylla/internal/ports"
)

// Runner is the minimal CLI entrypoint that wires injected dependencies.
type Runner struct {
	logger ports.Logger
}

// NewRunner constructs a CLI runner with injected dependencies.
func NewRunner(logger ports.Logger) *Runner {
	return &Runner{logger: logger}
}

// Run executes the CLI.
func (r *Runner) Run(ctx context.Context, args []string) error {
	_ = ctx
	_ = args

	r.logger.Info("hylla cli starting")
	return nil
}
