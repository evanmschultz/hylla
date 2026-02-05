// Package cli wires CLI commands to application services.
package cli

import "testing"

// TestLogBufferWrite verifies buffered log writing.
func TestLogBufferWrite(t *testing.T) {
	buffer := newLogBuffer(2)
	if _, err := buffer.Write([]byte("line1\nline2\n")); err != nil {
		t.Fatalf("write: %v", err)
	}
	if buffer.String() == "" {
		t.Fatalf("expected buffer content")
	}
	if !buffer.ConsumeChanged() {
		t.Fatalf("expected buffer to be marked changed")
	}
	if buffer.ConsumeChanged() {
		t.Fatalf("expected change flag to reset")
	}
	if _, err := buffer.Write([]byte("line3\n")); err != nil {
		t.Fatalf("write: %v", err)
	}
	text := buffer.String()
	if text == "" {
		t.Fatalf("expected buffer content")
	}
}
