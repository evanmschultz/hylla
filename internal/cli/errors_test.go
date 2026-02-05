// Package cli wires CLI commands to application services.
package cli

import (
	"errors"
	"testing"
)

// TestIsHyllaUsageError_Prefixes verifies usage hint detection for common flag errors.
func TestIsHyllaUsageError_Prefixes(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name string
		err  error
		want bool
	}{
		{
			name: "bad flag syntax",
			err:  errors.New("bad flag syntax: ---help"),
			want: true,
		},
		{
			name: "bad flag syntax uppercase",
			err:  errors.New("Bad flag syntax: ---help"),
			want: true,
		},
		{
			name: "unknown flag",
			err:  errors.New("unknown flag: --balls"),
			want: true,
		},
		{
			name: "unknown command",
			err:  errors.New("unknown command \"wat\" for \"hylla\""),
			want: true,
		},
		{
			name: "non usage error",
			err:  errors.New("something else"),
			want: false,
		},
		{
			name: "nil error",
			err:  nil,
			want: false,
		},
	}

	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			if got := isHyllaUsageError(tc.err); got != tc.want {
				t.Fatalf("isHyllaUsageError(%v) = %v, want %v", tc.err, got, tc.want)
			}
		})
	}
}
