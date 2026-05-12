// Package main is the entrypoint for the rebuild's `hylla` binary.
//
// DROP_3 ships only the help stub per SPEC §3.1 scaffolding scope and the
// DROP_3 PLAN.md droplet 3.1 acceptance bullet 3.1.A3: invoking the binary
// writes the byte-exact literal "hylla CLI\n" to stdout and exits 0. Real CLI
// subcommands land in later drops (each with its own co-located *_test.go file
// per CLAUDE.md § "Go Development Rules — Tests — CLI-subcommand test gate").
package main

import (
	"fmt"
	"os"
)

// main writes the help stub literal to stdout and exits 0.
//
// Per DROP_3 PLAN.md acceptance 3.1.A3 the byte-string written MUST equal
// "hylla CLI\n" — substring-only matches FAIL the sentinel. The help stub is
// emitted unconditionally because DROP_3 deliberately ships no flag parser:
// flag parsing arrives with the first real CLI subcommand in a later drop
// (SKETCH §2.5 boundary invariant). Until then any invocation prints the
// stub. The unknown-arg behavior (exit 0 with the same output for any args)
// is recorded in BUILDER_WORKLOG.md so build-QA falsification has the contract.
func main() {
	if _, err := fmt.Fprint(os.Stdout, "hylla CLI\n"); err != nil {
		// Failing to write the help stub is fatal — there is nothing else for
		// the binary to do, and surfacing a non-zero exit makes the failure
		// visible to shells / CI that consume the stub.
		fmt.Fprintln(os.Stderr, "hylla: failed to write help stub:", err)
		os.Exit(1)
	}
}
