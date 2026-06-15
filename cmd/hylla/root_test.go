package main

import (
	"bytes"
	"strings"
	"testing"
)

// TestNewRootCmd_RegistersSubcommands asserts the root command wires the
// expected subcommand tree (version + ingest) so a routing regression is caught
// at unit level.
func TestNewRootCmd_RegistersSubcommands(t *testing.T) {
	root := newRootCmd(&bytes.Buffer{})

	want := map[string]bool{"version": false, "ingest": false}
	for _, c := range root.Commands() {
		if _, ok := want[c.Name()]; ok {
			want[c.Name()] = true
		}
	}
	for name, found := range want {
		if !found {
			t.Errorf("root command missing subcommand %q", name)
		}
	}
}

// TestNewRootCmd_BareInvocation_PrintsHelp runs the root with no args and
// asserts it renders help (use line) rather than erroring.
func TestNewRootCmd_BareInvocation_PrintsHelp(t *testing.T) {
	root := newRootCmd(&bytes.Buffer{})
	var help bytes.Buffer
	root.SetOut(&help)
	root.SetArgs([]string{})

	if err := root.Execute(); err != nil {
		t.Fatalf("bare root Execute() = %v, want nil", err)
	}
	if !strings.Contains(help.String(), "hylla") {
		t.Fatalf("bare root help did not mention 'hylla': %q", help.String())
	}
}
