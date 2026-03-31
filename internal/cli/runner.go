// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"errors"
	"flag"
	"fmt"
	"os"
	"strings"

	"github.com/charmbracelet/fang"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// Runner owns CLI execution with injected dependencies.
type Runner struct {
	logger  ports.Logger
	storage ports.StoragePort
	config  core.Config
	schema  string
	options GlobalOptions
}

// NewRunner builds a CLI runner for the current process.
func NewRunner(logger ports.Logger, storage ports.StoragePort, config core.Config, schema string, options GlobalOptions) *Runner {
	return &Runner{
		logger:  logger,
		storage: storage,
		config:  config,
		schema:  schema,
		options: options,
	}
}

// Run drives the CLI lifecycle for a single invocation.
func (r *Runner) Run(ctx context.Context, args []string) error {
	if r == nil {
		return fmt.Errorf("runner is nil")
	}
	args = NormalizeHelpArgs(args)
	if IsHelpOnlyInvocation(args) {
		return r.executeCommand(ctx, args)
	}
	if r.logger != nil {
		r.logger.Debug("runner invocation", "args", args)
	}

	if errs := preflightErrors(); len(errs) > 0 {
		return fmt.Errorf("preflight failed:\n- %s", strings.Join(errs, "\n- "))
	}
	if len(args) == 0 {
		args = []string{interactiveCommandName}
	}
	if _, err := configureLLMMetadataStore(ctx, r.config, shouldBackgroundRefreshMetadata(args)); err != nil {
		if r.logger != nil {
			r.logger.Error("llm metadata store init failed", "err", err, "args", args)
		}
		return err
	}
	if err := r.executeCommand(ctx, args); err != nil {
		if errors.Is(err, flag.ErrHelp) {
			return nil
		}
		if r.logger != nil {
			r.logger.Error("runner command failed", "err", err, "args", args)
		}
		return err
	}
	if r.logger != nil {
		r.logger.Debug("runner command completed", "args", args)
	}
	return nil
}

// executeCommand runs one Cobra/Fang command tree without adding lifecycle logging around it.
func (r *Runner) executeCommand(ctx context.Context, args []string) error {
	command := r.rootCommand(ctx)
	command.SetArgs(args)
	return fang.Execute(
		ctx,
		command,
		fang.WithNotifySignal(os.Interrupt),
		fang.WithErrorHandler(hyllaErrorHandler),
	)
}
