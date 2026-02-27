// Package logger provides a default logging adapter for Hylla.
package logger

import (
	"bytes"
	"strings"
	"testing"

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
