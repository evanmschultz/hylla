// Command hylla is the CLI entrypoint for the Hylla binary and the operator-facing repository surface.
package main

import (
	"context"
	"os"
	"path/filepath"
	"strings"

	schemaassets "github.com/evanmschultz/hylla/resources/schema"
)

// version identifies the build for diagnostics and support.
const version = "dev"

// schemaPathEnv overrides the default schema file location.
const schemaPathEnv = "HYLLA_SCHEMA_PATH"

// main wires dependencies and executes the CLI.
func main() {
	if err := run(context.Background(), os.Args[1:], defaultRunDependencies()); err != nil {
		os.Exit(1)
	}
}

// embeddedSchemaText returns the canonical embedded schema bundled into the Hylla binary.
func embeddedSchemaText() string {
	return strings.TrimSpace(schemaassets.Default())
}

// schemaPathFromEnv resolves an optional schema path override.
func schemaPathFromEnv() string {
	path := strings.TrimSpace(os.Getenv(schemaPathEnv))
	if path == "" {
		return ""
	}
	return filepath.Clean(path)
}
