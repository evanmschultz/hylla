// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import "testing"

// TestTrimLeadingWhitespaceLines verifies leading blank lines are removed.
func TestTrimLeadingWhitespaceLines(t *testing.T) {
	cases := []struct {
		name  string
		input string
		want  string
	}{
		{name: "empty", input: "", want: ""},
		{name: "no-leading", input: "hello", want: "hello"},
		{name: "leading-newlines", input: "\n\nhello", want: "hello"},
		{name: "leading-spaces", input: " \n\t\nhello", want: "hello"},
		{name: "preserve-middle", input: "hello\n\nworld\n", want: "hello\n\nworld\n"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			if got := trimLeadingWhitespaceLines(tc.input); got != tc.want {
				t.Fatalf("trimLeadingWhitespaceLines(%q) = %q, want %q", tc.input, got, tc.want)
			}
		})
	}
}

// TestTrimTrailingWhitespaceLines verifies trailing blank lines are removed.
func TestTrimTrailingWhitespaceLines(t *testing.T) {
	cases := []struct {
		name  string
		input string
		want  string
	}{
		{name: "empty", input: "", want: ""},
		{name: "no-trailing", input: "hello", want: "hello"},
		{name: "trailing-newlines", input: "hello\n\n", want: "hello"},
		{name: "trailing-spaces", input: "hello\n \n\t\n", want: "hello"},
		{name: "preserve-middle", input: "hello\n\nworld\n", want: "hello\n\nworld"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			if got := trimTrailingWhitespaceLines(tc.input); got != tc.want {
				t.Fatalf("trimTrailingWhitespaceLines(%q) = %q, want %q", tc.input, got, tc.want)
			}
		})
	}
}
