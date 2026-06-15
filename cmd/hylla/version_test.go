package main

import (
	"bytes"
	"strings"
	"testing"
)

// TestVersionCmd_PrintsVersion runs `version` and asserts the configured
// version string is rendered to the command's writer.
func TestVersionCmd_PrintsVersion(t *testing.T) {
	var out bytes.Buffer
	cmd := newVersionCmd(&out)
	cmd.SetArgs([]string{})

	if err := cmd.Execute(); err != nil {
		t.Fatalf("version Execute() = %v, want nil", err)
	}
	if !strings.Contains(out.String(), version) {
		t.Fatalf("version output %q did not contain version %q", out.String(), version)
	}
}

// TestVersionCmd_RejectsArgs asserts the version subcommand takes no positional
// arguments (cobra.NoArgs), so a stray arg is a usage error rather than silently
// ignored.
func TestVersionCmd_RejectsArgs(t *testing.T) {
	cmd := newVersionCmd(&bytes.Buffer{})
	cmd.SetArgs([]string{"unexpected"})
	cmd.SilenceUsage = true
	cmd.SilenceErrors = true

	if err := cmd.Execute(); err == nil {
		t.Fatal("version with extra arg = nil error, want failure")
	}
}
