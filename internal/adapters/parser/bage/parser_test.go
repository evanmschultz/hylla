package bage

import (
	"context"
	"errors"
	"testing"

	"github.com/evanmschultz/hylla/internal/ports"
)

func TestNewParser_ReturnsNonNilParserPort(t *testing.T) {
	tests := []struct {
		name string
	}{
		{"returns a non-nil ParserPort"},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			p := NewParser()
			if p == nil {
				t.Errorf("NewParser() returned nil, expected a non-nil ports.ParserPort")
			}

			// Verify it is actually a ports.ParserPort.
			_, ok := p.(ports.ParserPort)
			if !ok {
				t.Errorf("NewParser() returned type %T, not ports.ParserPort", p)
			}
		})
	}
}

func TestParseFiles_ReturnsSentinelError(t *testing.T) {
	tests := []struct {
		name      string
		paths     []string
		wantError bool
	}{
		{
			name:      "empty paths returns fail-loud error",
			paths:     []string{},
			wantError: true,
		},
		{
			name:      "single path returns fail-loud error",
			paths:     []string{"/tmp/test.go"},
			wantError: true,
		},
		{
			name:      "multiple paths return fail-loud error",
			paths:     []string{"/tmp/test1.go", "/tmp/test2.go"},
			wantError: true,
		},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			p := NewParser()
			result, err := p.ParseFiles(context.Background(), tt.paths)

			if !tt.wantError && err != nil {
				t.Errorf("ParseFiles() returned unexpected error: %v", err)
			}
			if tt.wantError && err == nil {
				t.Errorf("ParseFiles() expected error, got nil")
			}

			// Verify the error is the expected sentinel.
			if tt.wantError {
				if !errors.Is(err, errors.New("ParseFiles not yet implemented")) && err.Error() != "ParseFiles not yet implemented" {
					t.Errorf("ParseFiles() error = %v, expected sentinel 'ParseFiles not yet implemented'", err)
				}
			}

			// Verify result is nil when error is returned.
			if err != nil && result != nil {
				t.Errorf("ParseFiles() returned non-nil result with error: result=%v, err=%v", result, err)
			}
		})
	}
}
