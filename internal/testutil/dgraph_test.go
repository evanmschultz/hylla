// Package testutil provides shared helpers for integration tests.
package testutil

import (
	"errors"
	"testing"
)

// TestDgraphReuseEnabled_RecognizesTruthyValues verifies the reuse env parser accepts the supported truthy forms.
func TestDgraphReuseEnabled_RecognizesTruthyValues(t *testing.T) {
	cases := []string{"1", "true", "TRUE", "yes", "y"}
	for _, value := range cases {
		t.Run(value, func(t *testing.T) {
			t.Setenv(DgraphReuseEnv, value)
			if !DgraphReuseEnabled() {
				t.Fatalf("DgraphReuseEnabled() = false, want true for %q", value)
			}
		})
	}
}

// TestDgraphReuseEnabled_RejectsFalseyValues verifies unsupported values keep reuse disabled.
func TestDgraphReuseEnabled_RejectsFalseyValues(t *testing.T) {
	cases := []string{"", "0", "false", "no", "disabled"}
	for _, value := range cases {
		t.Run(value, func(t *testing.T) {
			t.Setenv(DgraphReuseEnv, value)
			if DgraphReuseEnabled() {
				t.Fatalf("DgraphReuseEnabled() = true, want false for %q", value)
			}
		})
	}
}

// TestDockerUnavailable_MatchesCommonErrors verifies Docker reachability detection covers the supported error phrases.
func TestDockerUnavailable_MatchesCommonErrors(t *testing.T) {
	cases := []struct {
		Name string
		Err  error
		Want bool
	}{
		{Name: "nil", Err: nil, Want: false},
		{Name: "daemon", Err: errors.New("Cannot connect to the Docker daemon"), Want: true},
		{Name: "not running", Err: errors.New("docker daemon is not running"), Want: true},
		{Name: "daemon running question", Err: errors.New("Is the docker daemon running?"), Want: true},
		{Name: "docker sock", Err: errors.New("dial unix /var/run/docker.sock: connect: no such file or directory"), Want: true},
		{Name: "docker host", Err: errors.New("docker host was not found"), Want: true},
		{Name: "other", Err: errors.New("some unrelated error"), Want: false},
	}
	for _, tc := range cases {
		t.Run(tc.Name, func(t *testing.T) {
			if got := DockerUnavailable(tc.Err); got != tc.Want {
				t.Fatalf("DockerUnavailable(%v) = %v, want %v", tc.Err, got, tc.Want)
			}
		})
	}
}
