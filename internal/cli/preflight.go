// Package cli wires CLI commands to application services.
package cli

import "os/exec"

// goplsInstallHint provides the user-facing fix for missing gopls.
const goplsInstallHint = "Install with: go install golang.org/x/tools/gopls@latest (ensure GOBIN or GOPATH/bin is on PATH)."

// gitInstallHint provides the user-facing fix for missing git.
const gitInstallHint = "Install git and ensure it is on PATH (see docs/README_NOTES.md for platform steps)."

// preflightErrors returns user-actionable issues that block CLI execution.
func preflightErrors() []string {
	var errs []string
	if _, err := exec.LookPath("gopls"); err != nil {
		errs = append(errs, "gopls not found on PATH. "+goplsInstallHint)
	}
	if _, err := exec.LookPath("git"); err != nil {
		errs = append(errs, "git not found on PATH. "+gitInstallHint)
	}
	return errs
}
