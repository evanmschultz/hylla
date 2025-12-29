// Package cli wires CLI commands to application services.
package cli

import "os/exec"

// goplsInstallHint provides the user-facing fix for missing gopls.
const goplsInstallHint = "Install with: go install golang.org/x/tools/gopls@latest (ensure GOBIN or GOPATH/bin is on PATH)."

// preflightErrors returns user-actionable issues that block CLI execution.
func preflightErrors() []string {
	var errs []string
	if _, err := exec.LookPath("gopls"); err != nil {
		errs = append(errs, "gopls not found on PATH. "+goplsInstallHint)
	}
	return errs
}
