package main

import (
	"context"
	"os"

	"github.com/evanmschultz/hylla/internal/adapters/observability/logger"
	"github.com/evanmschultz/hylla/internal/cli"
)

const version = "dev"

func main() {
	ctx := context.Background()

	logger := logger.New(os.Stderr).With("version", version)
	runner := cli.NewRunner(logger)

	if err := runner.Run(ctx, os.Args[1:]); err != nil {
		logger.Error("hylla cli failed", "err", err)
		os.Exit(1)
	}
}
