// Package cli wires CLI commands to application services.
package cli

import _ "embed"

// defaultHomeConfigTemplate stores the tracked stable-home config seeded on first run.
//
//go:embed config.default.toml
var defaultHomeConfigTemplate string
