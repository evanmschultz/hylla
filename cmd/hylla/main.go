// Command hylla is the CLI entrypoint for the Hylla binary.
package main

import (
	"context"
	"os"

	"github.com/evanmschultz/hylla/internal/adapters/observability/logger"
	"github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/cli"
)

// version identifies the build for diagnostics and support.
const version = "dev"

// main wires dependencies and executes the CLI.
func main() {
	ctx := context.Background()

	logger := logger.New(os.Stderr).With("version", version)
	addr := os.Getenv("HYLLA_DGRAPH_ADDR")
	if addr == "" {
		addr = "localhost:9080"
	}
	storage, err := dgraph.NewStorage(addr, "")
	if err != nil {
		logger.Error("hylla storage init failed", "err", err)
		os.Exit(1)
	}
	runner := cli.NewRunner(logger, storage)

	if err := runner.Run(ctx, os.Args[1:]); err != nil {
		logger.Error("hylla cli failed", "err", err)
		os.Exit(1)
	}
}
