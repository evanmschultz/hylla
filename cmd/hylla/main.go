// Package main is the entrypoint for Hylla's `hylla` binary. It wires a cobra
// command tree (root + subcommands) and executes it through fang — the project
// invariant is that cobra is NEVER executed directly (fang.Execute owns the
// process lifecycle, styled help, and error rendering).
//
// All flag/route wiring lives in this package; every unit of real behavior is
// delegated to internal packages (config loading, the ingest runner, the DGraph
// adapter). Human-facing output is rendered exclusively through laslig — this
// package contains no fmt.Println for user output.
package main

import (
	"context"
	"fmt"
	"os"

	"github.com/charmbracelet/fang"
)

// main builds the root command and executes it via fang. A non-nil execution
// error is already rendered by fang to stderr; main only translates it into a
// non-zero exit code so shells and CI observe the failure.
func main() {
	root := newRootCmd(os.Stdout)
	if err := fang.Execute(context.Background(), root); err != nil {
		// fang already printed a styled error block; surface the exit code.
		fmt.Fprintln(os.Stderr)
		os.Exit(1)
	}
}
