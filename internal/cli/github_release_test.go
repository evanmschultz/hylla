// Package cli provides tests for GitHub release lookup.
package cli

import (
	"context"
	"io"
	"net/http"
	"strings"
	"testing"
)

// TestLatestGitHubRelease_Empty verifies empty owner/repo error.
func TestLatestGitHubRelease_Empty(t *testing.T) {
	if _, err := latestGitHubRelease(context.Background(), "", "repo"); err == nil {
		t.Fatalf("expected error for empty owner")
	}
	if _, err := latestGitHubRelease(context.Background(), "owner", ""); err == nil {
		t.Fatalf("expected error for empty repo")
	}
}

// TestLatestGitHubRelease_NotFound verifies 404 returns empty.
func TestLatestGitHubRelease_NotFound(t *testing.T) {
	restore := stubHTTPTransport(t, http.StatusNotFound, "")
	defer restore()

	tag, err := latestGitHubRelease(context.Background(), "owner", "repo")
	if err != nil {
		t.Fatalf("latest release: %v", err)
	}
	if tag != "" {
		t.Fatalf("expected empty tag, got %q", tag)
	}
}

// TestLatestGitHubRelease_OK verifies successful tag decoding.
func TestLatestGitHubRelease_OK(t *testing.T) {
	restore := stubHTTPTransport(t, http.StatusOK, `{"tag_name":"v1.2.3"}`)
	defer restore()

	tag, err := latestGitHubRelease(context.Background(), "owner", "repo")
	if err != nil {
		t.Fatalf("latest release: %v", err)
	}
	if tag != "v1.2.3" {
		t.Fatalf("expected tag v1.2.3, got %q", tag)
	}
}

// stubHTTPTransport replaces the default HTTP transport for tests.
func stubHTTPTransport(t *testing.T, status int, body string) func() {
	t.Helper()

	original := http.DefaultClient.Transport
	http.DefaultClient.Transport = roundTripperFunc(func(req *http.Request) (*http.Response, error) {
		response := &http.Response{
			StatusCode: status,
			Body:       io.NopCloser(strings.NewReader(body)),
			Header:     make(http.Header),
			Request:    req,
		}
		return response, nil
	})
	return func() {
		http.DefaultClient.Transport = original
	}
}

// roundTripperFunc adapts a function into an http.RoundTripper.
type roundTripperFunc func(*http.Request) (*http.Response, error)

// RoundTrip implements the http.RoundTripper interface.
func (fn roundTripperFunc) RoundTrip(req *http.Request) (*http.Response, error) {
	return fn(req)
}
