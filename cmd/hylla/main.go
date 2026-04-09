// Command hylla is the CLI entrypoint for the Hylla binary and the operator-facing repository surface.
package main

import (
	"context"
	"os"
	"path/filepath"
)

// version identifies the build for diagnostics and support.
const version = "dev"

// schemaPathEnv overrides the default schema file location.
const schemaPathEnv = "HYLLA_SCHEMA_PATH"

// defaultSchemaPath points to the canonical schema in the repository.
const defaultSchemaPath = "resources/schema/dgraph_v25.dql"

// main wires dependencies and executes the CLI.
func main() {
	if err := run(context.Background(), os.Args[1:], defaultRunDependencies()); err != nil {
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
