// Package logger provides a default logging adapter for Hylla.
package logger

import (
	"bytes"
	"fmt"
	"strings"
	"testing"

	"github.com/charmbracelet/log"
	"github.com/muesli/termenv"
)

// TestLoggerSetColorProfile_EmitsANSI verifies forcing a color profile keeps ANSI styling on non-TTY writers.
func TestLoggerSetColorProfile_EmitsANSI(t *testing.T) {
	var out bytes.Buffer
	log := New(&out)
	log.SetReportTimestamp(false)
	log.SetColorProfile(termenv.ANSI)
	log.Info("logger profile test", "status", "ok")

	if !strings.Contains(out.String(), "\x1b[") {
		t.Fatalf("expected ANSI escape sequences in logger output, got %q", out.String())
	}
}

// TestLoggerSetColorProfile_NilReceiver verifies nil receivers are safely ignored.
func TestLoggerSetColorProfile_NilReceiver(t *testing.T) {
	var log *Logger
	log.SetColorProfile(termenv.ANSI)
}

// TestLoggerDefaultStyles_KeyFieldsStyled verifies default key styling is applied to structured raw logs.
func TestLoggerDefaultStyles_KeyFieldsStyled(t *testing.T) {
	var out bytes.Buffer
	log := New(&out)
	log.SetReportTimestamp(false)
	log.SetColorProfile(termenv.ANSI)
	log.SetProcessLogStyles()
	log.Info("batch progress", "source_id", "github.com/charmbracelet/x", "artifact_id", "github.com/charmbracelet/x/ansi", "source", "github.com/charmbracelet/x@main", "target", "github.com/charmbracelet/x/ansi@ansi/v0.11.6", "run_id", "inspect-20260317T203017Z", "version", "ansi/v0.11.6", "running", 4, "total", 19)

	got := out.String()
	for _, want := range []string{"source_id", "github.com/charmbracelet/x", "artifact_id", "github.com/charmbracelet/x/ansi", "source", "github.com/charmbracelet/x@main", "target", "github.com/charmbracelet/x/ansi@ansi/v0.11.6", "run_id", "inspect-20260317T203017Z", "version", "ansi/v0.11.6", "running", "total"} {
		if !strings.Contains(got, want) {
			t.Fatalf("logger output missing %q in %q", want, got)
		}
	}
	if !strings.Contains(got, "\x1b[") {
		t.Fatalf("expected ANSI escape sequences in logger output, got %q", got)
	}
}

// TestLoggerDefaultLogger_UnstyledByDefault verifies non-process loggers keep default formatting until opted in.
func TestLoggerDefaultLogger_UnstyledByDefault(t *testing.T) {
	var out bytes.Buffer
	log := New(&out)
	log.SetReportTimestamp(false)
	log.Info("plain log", "source_id", "github.com/charmbracelet/x")

	got := out.String()
	if strings.Contains(got, "\x1b[") {
		t.Fatalf("did not expect ANSI escape sequences by default, got %q", got)
	}
}

// TestProcessLogStyles_IdentityPalettesDistinct verifies compact/raw identity fields do not reuse the info-level color.
func TestProcessLogStyles_IdentityPalettesDistinct(t *testing.T) {
	styles := ProcessLogStyles()

	infoLevel := fmt.Sprintf("%#v", styles.Levels[log.InfoLevel])
	artifact := fmt.Sprintf("%#v", styles.Values["artifact_id"])
	ref := fmt.Sprintf("%#v", styles.Values["selected_ref"])
	run := fmt.Sprintf("%#v", styles.Values["run_id"])

	for name, rendered := range map[string]string{
		"info":     infoLevel,
		"artifact": artifact,
		"ref":      ref,
		"run":      run,
	} {
		if strings.TrimSpace(rendered) == "" {
			t.Fatalf("%s style description was empty", name)
		}
	}
	if artifact == infoLevel {
		t.Fatalf("artifact identity style should differ from info level style")
	}
	if ref == infoLevel {
		t.Fatalf("ref identity style should differ from info level style")
	}
	if run == infoLevel {
		t.Fatalf("run identity style should differ from info level style")
	}
}
