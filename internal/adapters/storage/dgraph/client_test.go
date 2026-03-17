// Package dgraph provides tests for Dgraph client helpers.
package dgraph

import (
	"context"
	"net/url"
	"strings"
	"testing"
)

// TestNewStorage_Validation verifies storage construction validates required input.
func TestNewStorage_Validation(t *testing.T) {
	t.Parallel()

	if _, err := NewStorage("", "type Example {}"); err == nil {
		t.Fatalf("expected empty address validation error")
	}

	storage, err := NewStorage(" localhost:9080 ", " type Example {} ")
	if err != nil {
		t.Fatalf("NewStorage: %v", err)
	}
	if storage.addr != "localhost:9080" {
		t.Fatalf("addr = %q, want %q", storage.addr, "localhost:9080")
	}
	if storage.schema != "type Example {}" {
		t.Fatalf("schema = %q, want %q", storage.schema, "type Example {}")
	}
}

// TestOpen_ValidationErrors verifies invalid connection strings fail fast.
func TestOpen_ValidationErrors(t *testing.T) {
	t.Parallel()

	cases := []struct {
		name string
		addr string
		want string
	}{
		{name: "empty", addr: "", want: "address is empty"},
		{name: "bad scheme", addr: "http://localhost:9080", want: "invalid scheme"},
		{name: "missing port", addr: "dgraph://localhost", want: "host must include port"},
		{name: "bad namespace", addr: "dgraph://localhost:9080?namespace=bad", want: "invalid namespace ID"},
		{name: "bad sslmode", addr: "dgraph://localhost:9080?sslmode=bogus", want: "invalid SSL mode"},
		{name: "dual tokens", addr: "dgraph://localhost:9080?apikey=a&bearertoken=b", want: "both apikey and bearertoken"},
		{name: "missing password", addr: "dgraph://user@localhost:9080", want: "username and password"},
	}

	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()

			_, err := Open(tc.addr)
			if err == nil || !strings.Contains(err.Error(), tc.want) {
				t.Fatalf("Open(%q) error = %v, want substring %q", tc.addr, err, tc.want)
			}
		})
	}
}

// TestBuildClientOptions_SupportedModes verifies supported connection-string options parse successfully.
func TestBuildClientOptions_SupportedModes(t *testing.T) {
	t.Parallel()

	cases := []string{
		"dgraph://localhost:9080",
		"dgraph://localhost:9080?sslmode=disable",
		"dgraph://localhost:9080?sslmode=require",
		"dgraph://localhost:9080?sslmode=verify-ca",
		"dgraph://localhost:9080?apikey=test",
		"dgraph://localhost:9080?bearertoken=test",
		"dgraph://localhost:9080?namespace=1",
		"dgraph://user:pass@localhost:9080",
	}

	for _, raw := range cases {
		raw := raw
		t.Run(raw, func(t *testing.T) {
			t.Parallel()

			parsed, err := url.Parse(raw)
			if err != nil {
				t.Fatalf("url.Parse: %v", err)
			}
			opts, err := buildClientOptions(parsed)
			if err != nil {
				t.Fatalf("buildClientOptions: %v", err)
			}
			if len(opts) == 0 {
				t.Fatalf("expected client options for %q", raw)
			}
		})
	}
}

// TestBuildClientOptions_Nil verifies nil parsed URLs are rejected.
func TestBuildClientOptions_Nil(t *testing.T) {
	t.Parallel()

	if _, err := buildClientOptions(nil); err == nil {
		t.Fatalf("expected nil parsed connection string error")
	}
}

// TestClient_NilMethods verifies nil clients fail predictably instead of panicking.
func TestClient_NilMethods(t *testing.T) {
	t.Parallel()

	client := (*Client)(nil)
	if err := client.Close(); err != nil {
		t.Fatalf("Close() = %v, want nil", err)
	}
	if err := client.SetSchema(context.Background(), "type Example {}"); err == nil {
		t.Fatalf("expected SetSchema nil error")
	}
	if _, err := client.Query(context.Background(), "{}"); err == nil {
		t.Fatalf("expected Query nil error")
	}
	if _, err := client.QueryWithVars(context.Background(), "{}", map[string]string{"$id": "x"}); err == nil {
		t.Fatalf("expected QueryWithVars nil error")
	}
	if err := client.MutateNQuads(context.Background(), "_:n <id> \"x\" ."); err == nil {
		t.Fatalf("expected MutateNQuads nil error")
	}
	if err := client.DeleteNQuads(context.Background(), "<0x1> * * ."); err == nil {
		t.Fatalf("expected DeleteNQuads nil error")
	}
}
