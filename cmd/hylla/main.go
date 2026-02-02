// Command hylla is the CLI entrypoint for the Hylla binary.
package main

import (
	"context"
	"os"
	"path/filepath"

	"github.com/evanmschultz/hylla/internal/adapters/observability/logger"
	"github.com/evanmschultz/hylla/internal/adapters/storage/dgraph"
	"github.com/evanmschultz/hylla/internal/cli"
)

// version identifies the build for diagnostics and support.
const version = "dev"

// schemaPathEnv overrides the default schema file location.
const schemaPathEnv = "HYLLA_SCHEMA_PATH"

// defaultSchemaPath points to the canonical schema in the repository.
const defaultSchemaPath = "resources/schema/dgraph_v25.dql"

// main wires dependencies and executes the CLI.
func main() {
	ctx := context.Background()

	logger := logger.New(os.Stderr).With("version", version)
	options, remaining, err := cli.ParseGlobalArgs(os.Args[1:])
	if err != nil {
		logger.Error("hylla cli failed", "err", err)
		os.Exit(1)
	}
	config, err := cli.ResolveConfig(options)
	if err != nil {
		logger.Error("hylla config load failed", "err", err)
		os.Exit(1)
	}
	if err := cli.ApplyLogLevel(logger, config.CLI.LogLevel); err != nil {
		logger.Error("hylla log level failed", "err", err)
		os.Exit(1)
	}
	logger.Info("hylla cli starting")

	schemaPath := schemaPathFromEnv()
	schema, err := dgraph.LoadSchemaFile(schemaPath)
	if err != nil {
		logger.Error("hylla schema load failed", "err", err, "schema_path", schemaPath)
		os.Exit(1)
	}

	addr := config.Dgraph.Addr
	if addr == "" {
		addr = "localhost:9080"
	}
	storage, err := dgraph.NewStorage(addr, schema)
	if err != nil {
		logger.Error("hylla storage init failed", "err", err)
		os.Exit(1)
	}
	runner := cli.NewRunner(logger, storage, config, schema, options)

	if err := runner.Run(ctx, remaining); err != nil {
		logger.Error("hylla cli failed", "err", err)
		os.Exit(1)
	}
}

// schemaPathFromEnv resolves the schema path override or the default path.
func schemaPathFromEnv() string {
	path := os.Getenv(schemaPathEnv)
	if path == "" {
		path = defaultSchemaPath
	}
	return filepath.Clean(path)
}
