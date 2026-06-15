package dgraph

import (
	"context"
	"crypto/rand"
	"crypto/rsa"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/pem"
	"errors"
	"fmt"
	"math/big"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/dgraph-io/dgo/v250"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
)

// TestConfigValidate_TableDriven exercises Config.Validate across the matrix
// of fail-loud invariants: empty Endpoint, non-positive PoolSize, non-positive
// ConnectTimeout, and partial TLS path population (0/3 OK, 3/3 OK, 1/3 and 2/3
// rejected). Per AC A10 — table-driven, no live Docker.
func TestConfigValidate_TableDriven(t *testing.T) {
	t.Parallel()

	baseValid := Config{
		Endpoint:       "localhost:9080",
		PoolSize:       4,
		ConnectTimeout: 5 * time.Second,
	}

	type tc struct {
		name        string
		mutate      func(c *Config)
		wantErr     bool
		wantErrSubs string
	}

	cases := []tc{
		{
			name:    "all-zero baseline accepts insecure mode",
			mutate:  func(c *Config) {},
			wantErr: false,
		},
		{
			name:        "empty Endpoint rejected",
			mutate:      func(c *Config) { c.Endpoint = "" },
			wantErr:     true,
			wantErrSubs: "Endpoint must be non-empty",
		},
		{
			name:        "zero PoolSize rejected",
			mutate:      func(c *Config) { c.PoolSize = 0 },
			wantErr:     true,
			wantErrSubs: "PoolSize must be > 0",
		},
		{
			name:        "negative PoolSize rejected",
			mutate:      func(c *Config) { c.PoolSize = -1 },
			wantErr:     true,
			wantErrSubs: "PoolSize must be > 0",
		},
		{
			name:        "zero ConnectTimeout rejected",
			mutate:      func(c *Config) { c.ConnectTimeout = 0 },
			wantErr:     true,
			wantErrSubs: "ConnectTimeout must be > 0",
		},
		{
			name:        "negative ConnectTimeout rejected",
			mutate:      func(c *Config) { c.ConnectTimeout = -1 * time.Second },
			wantErr:     true,
			wantErrSubs: "ConnectTimeout must be > 0",
		},
		{
			name: "all three TLS paths set accepted (mTLS mode)",
			mutate: func(c *Config) {
				c.TLSCertPath = "/etc/ssl/client.crt"
				c.TLSKeyPath = "/etc/ssl/client.key"
				c.TLSCAPath = "/etc/ssl/ca.crt"
			},
			wantErr: false,
		},
		{
			name: "one TLS path set rejected (partial mTLS)",
			mutate: func(c *Config) {
				c.TLSCertPath = "/etc/ssl/client.crt"
			},
			wantErr:     true,
			wantErrSubs: "1 of 3 set",
		},
		{
			name: "two TLS paths set rejected (partial mTLS)",
			mutate: func(c *Config) {
				c.TLSCertPath = "/etc/ssl/client.crt"
				c.TLSKeyPath = "/etc/ssl/client.key"
			},
			wantErr:     true,
			wantErrSubs: "2 of 3 set",
		},
	}

	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()

			cfg := baseValid
			c.mutate(&cfg)

			err := cfg.Validate()
			if c.wantErr {
				if err == nil {
					t.Fatalf("expected error containing %q, got nil", c.wantErrSubs)
				}
				if !strings.Contains(err.Error(), c.wantErrSubs) {
					t.Fatalf("error %q does not contain expected substring %q", err.Error(), c.wantErrSubs)
				}
				return
			}
			if err != nil {
				t.Fatalf("expected no error, got %v", err)
			}
		})
	}
}

// TestConfigMTLSEnabled verifies the internal mTLSEnabled helper returns true
// only when all three TLS paths are populated. The helper assumes Validate
// has passed, so we exercise only the post-Validate-OK shapes (insecure +
// full-mTLS).
func TestConfigMTLSEnabled(t *testing.T) {
	t.Parallel()

	cases := []struct {
		name string
		cfg  Config
		want bool
	}{
		{
			name: "no TLS paths -> insecure",
			cfg:  Config{},
			want: false,
		},
		{
			name: "all three TLS paths -> mTLS",
			cfg: Config{
				TLSCertPath: "a.crt",
				TLSKeyPath:  "a.key",
				TLSCAPath:   "ca.crt",
			},
			want: true,
		},
	}

	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()
			if got := c.cfg.mTLSEnabled(); got != c.want {
				t.Fatalf("mTLSEnabled() = %v, want %v", got, c.want)
			}
		})
	}
}

// TestCheckOpen_GuardBehavior verifies checkOpen returns nil for an open
// adapter, errClosed once closed.Store(true) has run, and errClosed for a
// nil receiver (defer-Close after failed NewAdapter must not panic).
func TestCheckOpen_GuardBehavior(t *testing.T) {
	t.Parallel()

	cases := []struct {
		name      string
		makeAdapt func() *Adapter
		wantErr   error
	}{
		{
			name:      "open adapter returns nil",
			makeAdapt: func() *Adapter { return &Adapter{} },
			wantErr:   nil,
		},
		{
			name: "closed adapter returns errClosed",
			makeAdapt: func() *Adapter {
				a := &Adapter{}
				a.closed.Store(true)
				return a
			},
			wantErr: errClosed,
		},
		{
			name:      "nil receiver returns errClosed",
			makeAdapt: func() *Adapter { return nil },
			wantErr:   errClosed,
		},
	}

	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()

			a := c.makeAdapt()
			err := a.checkOpen()
			if c.wantErr == nil {
				if err != nil {
					t.Fatalf("expected nil, got %v", err)
				}
				return
			}
			if !errors.Is(err, c.wantErr) {
				t.Fatalf("expected errors.Is(err, %v), got %v", c.wantErr, err)
			}
		})
	}
}

// TestErrClosed_SentinelIdentity locks the sentinel error's message in place
// so accidental rewording in future drops is caught at test time.
func TestErrClosed_SentinelIdentity(t *testing.T) {
	t.Parallel()

	if errClosed == nil {
		t.Fatal("errClosed sentinel is nil")
	}
	const want = "dgraph: adapter closed"
	if errClosed.Error() != want {
		t.Fatalf("errClosed.Error() = %q, want %q", errClosed.Error(), want)
	}
}

// TestClose_NilReceiver verifies Close on a nil receiver returns nil without
// panicking — covering the defer-Close-after-failed-NewAdapter path.
func TestClose_NilReceiver(t *testing.T) {
	t.Parallel()

	var a *Adapter
	if err := a.Close(); err != nil {
		t.Fatalf("nil-receiver Close should return nil, got %v", err)
	}
}

// TestClose_IdempotentFlagsClosed verifies that calling Close on an Adapter
// without a live conn (closed flag flips, no panic, second call is a no-op
// returning nil) honors AC A9.
func TestClose_IdempotentFlagsClosed(t *testing.T) {
	t.Parallel()

	a := &Adapter{}
	if err := a.Close(); err != nil {
		t.Fatalf("first Close returned %v, want nil", err)
	}
	if !a.closed.Load() {
		t.Fatal("Close did not flip closed flag")
	}
	if err := a.Close(); err != nil {
		t.Fatalf("second Close returned %v, want nil (idempotent)", err)
	}
	if err := a.checkOpen(); !errors.Is(err, errClosed) {
		t.Fatalf("checkOpen after Close = %v, want errClosed", err)
	}
}

// TestSchemaDQL_EmbeddedNonEmpty verifies the //go:embed directive captured a
// non-empty schema.dql payload and that it includes a recognizable predicate
// declaration (anchor on "artifact_id: string" from schema.dql line 9). If a
// future file move breaks the embed path, this test will fail loudly rather
// than letting the adapter ship with an empty schema apply.
func TestSchemaDQL_EmbeddedNonEmpty(t *testing.T) {
	t.Parallel()

	if schemaDQL == "" {
		t.Fatal("embedded schemaDQL is empty - go:embed directive misconfigured")
	}
	if !strings.Contains(schemaDQL, "artifact_id: string") {
		t.Fatalf("embedded schemaDQL does not contain expected predicate 'artifact_id: string'; got first 100 chars: %q", firstN(schemaDQL, 100))
	}
	if !strings.Contains(schemaDQL, "type Node") {
		t.Fatal("embedded schemaDQL missing 'type Node' declaration")
	}
}

// firstN returns the first n runes of s for diagnostic Fatalf messages.
func firstN(s string, n int) string {
	if len(s) <= n {
		return s
	}
	return s[:n]
}

// TestNewAdapter_InvalidConfig_ReturnsValidateError verifies that NewAdapter
// fails fast when Config.Validate rejects the inputs — no dial attempt is
// made, no resources are leaked, and the returned error wraps the underlying
// Validate failure so callers can errors.Is / strings-inspect the cause.
//
// Covers client.go:181-183 — the "invalid config" guard at the top of
// NewAdapter that short-circuits before buildTransportCredentials or
// grpc.NewClient ever run.
func TestNewAdapter_InvalidConfig_ReturnsValidateError(t *testing.T) {
	t.Parallel()

	cfg := Config{
		// Endpoint deliberately empty -> Validate fails on the first guard.
		Endpoint:       "",
		PoolSize:       4,
		ConnectTimeout: 1 * time.Second,
	}

	a, err := NewAdapter(context.Background(), cfg)
	if err == nil {
		t.Fatalf("expected non-nil error from NewAdapter with empty Endpoint, got nil")
	}
	if a != nil {
		t.Fatalf("expected nil Adapter on validation failure, got %#v", a)
	}
	if !strings.Contains(err.Error(), "invalid config") {
		t.Fatalf("expected error to contain %q, got %q", "invalid config", err.Error())
	}
	if !strings.Contains(err.Error(), "Endpoint must be non-empty") {
		t.Fatalf("expected error to wrap Validate's %q, got %q", "Endpoint must be non-empty", err.Error())
	}
}

// TestNewAdapter_MTLSBadCertPath_ReturnsLoadError verifies the mTLS branch of
// buildTransportCredentials surfaces tls.LoadX509KeyPair failures wrapped as
// "load client cert/key", which NewAdapter further wraps as "build transport
// credentials". No connection is opened; NewAdapter exits before grpc.NewClient.
//
// Covers client.go:185-188 (NewAdapter wrap) and
// buildTransportCredentials:228-231 (LoadX509KeyPair error path).
func TestNewAdapter_MTLSBadCertPath_ReturnsLoadError(t *testing.T) {
	t.Parallel()

	dir := t.TempDir()
	cfg := Config{
		Endpoint:       "localhost:9080",
		PoolSize:       4,
		ConnectTimeout: 1 * time.Second,
		// All three paths populated -> mTLS mode enabled per Validate; the
		// files do NOT exist, so tls.LoadX509KeyPair fails.
		TLSCertPath: filepath.Join(dir, "missing-client.crt"),
		TLSKeyPath:  filepath.Join(dir, "missing-client.key"),
		TLSCAPath:   filepath.Join(dir, "missing-ca.crt"),
	}

	a, err := NewAdapter(context.Background(), cfg)
	if err == nil {
		t.Fatal("expected non-nil error from NewAdapter with nonexistent mTLS cert files, got nil")
	}
	if a != nil {
		t.Fatalf("expected nil Adapter on transport credential failure, got %#v", a)
	}
	if !strings.Contains(err.Error(), "build transport credentials") {
		t.Fatalf("expected error to contain %q, got %q", "build transport credentials", err.Error())
	}
	if !strings.Contains(err.Error(), "load client cert/key") {
		t.Fatalf("expected error to wrap %q, got %q", "load client cert/key", err.Error())
	}
}

// TestNewAdapter_MTLSBadCAPath_ReturnsParseError verifies that a valid client
// cert/key pair with a garbage CA bundle file surfaces the "CA bundle" wrap
// from buildTransportCredentials. The error may come from os.ReadFile (read
// CA bundle) or AppendCertsFromPEM (parse CA bundle); both share the "CA
// bundle" substring, matching either path.
//
// Covers client.go:185-188 + buildTransportCredentials:233-240. Uses the
// makeSelfSignedCertKey helper at file bottom to produce a real cert/key
// pair so tls.LoadX509KeyPair succeeds and execution reaches the CA-bundle
// branch.
func TestNewAdapter_MTLSBadCAPath_ReturnsParseError(t *testing.T) {
	t.Parallel()

	dir := t.TempDir()
	certPath, keyPath := makeSelfSignedCertKey(t, dir)

	// CA bundle file exists but contains no valid PEM blocks ->
	// AppendCertsFromPEM returns false -> "parse CA bundle" branch.
	caPath := filepath.Join(dir, "garbage-ca.pem")
	if err := os.WriteFile(caPath, []byte("not a real pem"), 0o600); err != nil {
		t.Fatalf("seeding garbage CA file: %v", err)
	}

	cfg := Config{
		Endpoint:       "localhost:9080",
		PoolSize:       4,
		ConnectTimeout: 1 * time.Second,
		TLSCertPath:    certPath,
		TLSKeyPath:     keyPath,
		TLSCAPath:      caPath,
	}

	a, err := NewAdapter(context.Background(), cfg)
	if err == nil {
		t.Fatal("expected non-nil error from NewAdapter with garbage CA bundle, got nil")
	}
	if a != nil {
		t.Fatalf("expected nil Adapter on CA bundle failure, got %#v", a)
	}
	if !strings.Contains(err.Error(), "build transport credentials") {
		t.Fatalf("expected error to contain %q, got %q", "build transport credentials", err.Error())
	}
	if !strings.Contains(err.Error(), "CA bundle") {
		t.Fatalf("expected error to mention %q, got %q", "CA bundle", err.Error())
	}
}

// TestNewAdapter_UnreachableEndpoint_AlterTimeoutWraps verifies the insecure
// transport-credentials branch and the Alter-timeout error wrap. Endpoint
// 127.0.0.1:1 is the well-known TCP "no service listens here" hole — gRPC
// dial is lazy (grpc.NewClient does not block), so the first failing RPC is
// Alter, which our 500ms ConnectTimeout bounds. NewAdapter must wrap the
// Alter failure as "apply schema" and return a nil Adapter (the partially-
// constructed conn is closed inside NewAdapter so no socket leaks).
//
// Covers client.go:190-213 (dial + Alter + partial-close path) and
// buildTransportCredentials:224-226 (insecure.NewCredentials branch).
//
// Test must complete in under 2 seconds; a hang would surface a real
// regression in dgo / grpc-go timeout handling.
func TestNewAdapter_UnreachableEndpoint_AlterTimeoutWraps(t *testing.T) {
	t.Parallel()

	cfg := Config{
		Endpoint:       "127.0.0.1:1",
		PoolSize:       4,
		ConnectTimeout: 500 * time.Millisecond,
		// No TLS paths -> insecure.NewCredentials branch.
	}

	// Hard upper bound on test wall-clock so a real hang fails loudly
	// rather than blocking the test runner.
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()

	start := time.Now()
	a, err := NewAdapter(ctx, cfg)
	elapsed := time.Since(start)

	if err == nil {
		t.Fatalf("expected non-nil error connecting to 127.0.0.1:1, got nil (elapsed %v)", elapsed)
	}
	if a != nil {
		t.Fatalf("expected nil Adapter on unreachable endpoint, got %#v", a)
	}
	if !strings.Contains(err.Error(), "apply schema") {
		t.Fatalf("expected error to contain %q, got %q", "apply schema", err.Error())
	}
	if elapsed > 2*time.Second {
		t.Fatalf("NewAdapter took %v on unreachable endpoint; expected <2s — possible timeout regression", elapsed)
	}
}

// TestIsDgraphNotReady_TableDriven verifies that isDgraphNotReady returns true
// only for gRPC code Unknown + the canonical DGraph "not ready" message, and
// false for all other conditions (non-gRPC errors, wrong gRPC code, wrong
// message). Table-driven per CLAUDE.md testing rules.
func TestIsDgraphNotReady_TableDriven(t *testing.T) {
	t.Parallel()

	dgraphNotReadyErr := status.Error(codes.Unknown, "Please retry again, server is not ready to accept requests")
	unknownOtherErr := status.Error(codes.Unknown, "some other unknown error")
	unavailableErr := status.Error(codes.Unavailable, "server is not ready to accept requests")
	plainErr := errors.New("server is not ready to accept requests")

	cases := []struct {
		name string
		err  error
		want bool
	}{
		{
			name: "DGraph not-ready gRPC error returns true",
			err:  dgraphNotReadyErr,
			want: true,
		},
		{
			name: "gRPC Unknown with different message returns false",
			err:  unknownOtherErr,
			want: false,
		},
		{
			name: "gRPC Unavailable with not-ready message returns false",
			err:  unavailableErr,
			want: false,
		},
		{
			name: "plain error with not-ready text returns false",
			err:  plainErr,
			want: false,
		},
		{
			name: "nil error returns false",
			err:  nil,
			want: false,
		},
	}

	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()
			got := isDgraphNotReady(c.err)
			if got != c.want {
				t.Fatalf("isDgraphNotReady(%v) = %v, want %v", c.err, got, c.want)
			}
		})
	}
}

// TestApplySchemaWithRetry_SuccessOnFirstCall verifies that applySchemaWithRetry
// returns nil immediately when alterFn succeeds on the first invocation.
func TestApplySchemaWithRetry_SuccessOnFirstCall(t *testing.T) {
	t.Parallel()

	calls := 0
	alterFn := func(_ context.Context) error {
		calls++
		return nil
	}

	ctx := context.Background()
	if err := applySchemaWithRetry(ctx, alterFn); err != nil {
		t.Fatalf("expected nil, got %v", err)
	}
	if calls != 1 {
		t.Fatalf("expected alterFn called exactly 1 time, got %d", calls)
	}
}

// TestApplySchemaWithRetry_RetriesOnNotReady verifies that applySchemaWithRetry
// retries when alterFn returns the DGraph "not ready" error and then succeeds
// on a subsequent attempt.
func TestApplySchemaWithRetry_RetriesOnNotReady(t *testing.T) {
	t.Parallel()

	notReadyErr := status.Error(codes.Unknown, "Please retry again, server is not ready to accept requests")
	calls := 0
	// Fail twice with "not ready", succeed on the third call.
	alterFn := func(_ context.Context) error {
		calls++
		if calls < 3 {
			return notReadyErr
		}
		return nil
	}

	// Use a generous timeout; the retry backoff starts at 500ms but our fake
	// alterFn is instant, so the dominant cost is the two backoff sleeps.
	// To keep the test fast, we don't actually wait the full backoff — we just
	// need context to not expire before 3 calls. 10s is safe.
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()

	if err := applySchemaWithRetry(ctx, alterFn); err != nil {
		t.Fatalf("expected nil after retries, got %v", err)
	}
	if calls != 3 {
		t.Fatalf("expected 3 alterFn calls, got %d", calls)
	}
}

// TestApplySchemaWithRetry_PropagatesPermanentError verifies that
// applySchemaWithRetry does NOT retry on non-"not-ready" errors and returns
// the error immediately (fast fail, no backoff delay).
func TestApplySchemaWithRetry_PropagatesPermanentError(t *testing.T) {
	t.Parallel()

	permanentErr := status.Error(codes.InvalidArgument, "bad schema DQL")
	calls := 0
	alterFn := func(_ context.Context) error {
		calls++
		return permanentErr
	}

	ctx := context.Background()
	err := applySchemaWithRetry(ctx, alterFn)
	if err == nil {
		t.Fatal("expected non-nil error for permanent failure, got nil")
	}
	if calls != 1 {
		t.Fatalf("expected exactly 1 call on permanent error, got %d (retry must not occur)", calls)
	}
}

// TestApplySchemaWithRetry_ContextCancelDuringRetry verifies that
// applySchemaWithRetry returns promptly when the context is cancelled while
// it is waiting between retries.
func TestApplySchemaWithRetry_ContextCancelDuringRetry(t *testing.T) {
	t.Parallel()

	notReadyErr := status.Error(codes.Unknown, "Please retry again, server is not ready to accept requests")
	alterFn := func(_ context.Context) error {
		return notReadyErr
	}

	// Very short timeout so the context expires during backoff sleep.
	ctx, cancel := context.WithTimeout(context.Background(), 100*time.Millisecond)
	defer cancel()

	start := time.Now()
	err := applySchemaWithRetry(ctx, alterFn)
	elapsed := time.Since(start)

	if err == nil {
		t.Fatal("expected non-nil error when context cancelled, got nil")
	}
	// Should return well within 2s regardless of backoff schedule.
	if elapsed > 2*time.Second {
		t.Fatalf("applySchemaWithRetry took %v after context cancel; expected <2s", elapsed)
	}
}

// TestIsDgraphAborted_TableDriven verifies that isDgraphAborted returns true
// for dgo.ErrAborted, for errors wrapping it, and for errors whose message
// contains "has been aborted", and false for all other conditions.
func TestIsDgraphAborted_TableDriven(t *testing.T) {
	t.Parallel()

	// Build a wrapped form of dgo.ErrAborted to confirm errors.Is traversal.
	wrappedAborted := fmt.Errorf("dgraph: WriteNode: mutate: %w", dgo.ErrAborted)

	cases := []struct {
		name string
		err  error
		want bool
	}{
		{
			name: "dgo.ErrAborted sentinel returns true",
			err:  dgo.ErrAborted,
			want: true,
		},
		{
			name: "wrapped dgo.ErrAborted returns true",
			err:  wrappedAborted,
			want: true,
		},
		{
			name: "message substring match returns true",
			err:  errors.New("Transaction has been aborted. Please retry"),
			want: true,
		},
		{
			name: "unrelated error returns false",
			err:  errors.New("some other error"),
			want: false,
		},
		{
			name: "gRPC Unavailable error returns false",
			err:  status.Error(codes.Unavailable, "server offline"),
			want: false,
		},
	}

	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()
			got := isDgraphAborted(c.err)
			if got != c.want {
				t.Fatalf("isDgraphAborted(%v) = %v, want %v", c.err, got, c.want)
			}
		})
	}
}

// TestMutateWithAbortRetry_SuccessFirstCall verifies that mutateWithAbortRetry
// returns nil immediately when mutateFn succeeds on the first attempt.
func TestMutateWithAbortRetry_SuccessFirstCall(t *testing.T) {
	t.Parallel()

	calls := 0
	fn := func(_ context.Context) error {
		calls++
		return nil
	}
	if err := mutateWithAbortRetry(context.Background(), fn); err != nil {
		t.Fatalf("expected nil, got %v", err)
	}
	if calls != 1 {
		t.Fatalf("expected 1 call, got %d", calls)
	}
}

// TestMutateWithAbortRetry_RetriesOnAbortedThenSucceeds verifies that
// mutateWithAbortRetry retries when dgo.ErrAborted is returned and
// eventually returns nil when a subsequent attempt succeeds.
func TestMutateWithAbortRetry_RetriesOnAbortedThenSucceeds(t *testing.T) {
	t.Parallel()

	calls := 0
	// Fail with ErrAborted twice, succeed on the third call.
	fn := func(_ context.Context) error {
		calls++
		if calls < 3 {
			return dgo.ErrAborted
		}
		return nil
	}

	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()

	if err := mutateWithAbortRetry(ctx, fn); err != nil {
		t.Fatalf("expected nil after retries, got %v", err)
	}
	if calls != 3 {
		t.Fatalf("expected 3 calls, got %d", calls)
	}
}

// TestMutateWithAbortRetry_PropagatesNonAbortedError verifies that
// mutateWithAbortRetry does NOT retry on a non-aborted error and returns
// it immediately on the first attempt.
func TestMutateWithAbortRetry_PropagatesNonAbortedError(t *testing.T) {
	t.Parallel()

	permanent := errors.New("some permanent dgraph error")
	calls := 0
	fn := func(_ context.Context) error {
		calls++
		return permanent
	}

	err := mutateWithAbortRetry(context.Background(), fn)
	if err == nil {
		t.Fatal("expected non-nil error, got nil")
	}
	if !errors.Is(err, permanent) {
		t.Fatalf("expected permanent error, got %v", err)
	}
	if calls != 1 {
		t.Fatalf("expected 1 call on permanent error, got %d", calls)
	}
}

// TestMutateWithAbortRetry_ExhaustsAttemptsReturnsLastErr verifies that when
// mutateFn returns dgo.ErrAborted on every attempt, mutateWithAbortRetry
// returns the last error after exhausting abortRetryAttempts tries.
func TestMutateWithAbortRetry_ExhaustsAttemptsReturnsLastErr(t *testing.T) {
	t.Parallel()

	calls := 0
	fn := func(_ context.Context) error {
		calls++
		return dgo.ErrAborted
	}

	ctx, cancel := context.WithTimeout(context.Background(), 60*time.Second)
	defer cancel()

	err := mutateWithAbortRetry(ctx, fn)
	if err == nil {
		t.Fatal("expected non-nil error after exhausted attempts, got nil")
	}
	if !errors.Is(err, dgo.ErrAborted) {
		t.Fatalf("expected dgo.ErrAborted in chain, got %v", err)
	}
	if calls != abortRetryAttempts {
		t.Fatalf("expected %d calls (abortRetryAttempts), got %d", abortRetryAttempts, calls)
	}
}

// TestMutateWithAbortRetry_ContextCancelDuringRetry verifies that
// mutateWithAbortRetry returns promptly when the context is cancelled while
// waiting between abort-retry attempts.
func TestMutateWithAbortRetry_ContextCancelDuringRetry(t *testing.T) {
	t.Parallel()

	fn := func(_ context.Context) error { return dgo.ErrAborted }

	ctx, cancel := context.WithTimeout(context.Background(), 100*time.Millisecond)
	defer cancel()

	start := time.Now()
	err := mutateWithAbortRetry(ctx, fn)
	elapsed := time.Since(start)

	if err == nil {
		t.Fatal("expected non-nil error when context cancelled, got nil")
	}
	if elapsed > 2*time.Second {
		t.Fatalf("mutateWithAbortRetry took %v after context cancel; expected <2s", elapsed)
	}
}

// makeSelfSignedCertKey generates an in-memory RSA-2048 self-signed
// certificate + private key, writes them as PEM files under dir, and returns
// the two filesystem paths. Used by TestNewAdapter_MTLSBadCAPath_* to satisfy
// tls.LoadX509KeyPair so the test exercises the CA-bundle parse branch
// downstream rather than failing earlier on cert/key load.
func makeSelfSignedCertKey(t *testing.T, dir string) (certPath, keyPath string) {
	t.Helper()

	key, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		t.Fatalf("rsa.GenerateKey: %v", err)
	}

	template := &x509.Certificate{
		SerialNumber: big.NewInt(1),
		Subject:      pkix.Name{CommonName: "hylla-test"},
		NotBefore:    time.Now().Add(-1 * time.Hour),
		NotAfter:     time.Now().Add(1 * time.Hour),
		KeyUsage:     x509.KeyUsageDigitalSignature | x509.KeyUsageKeyEncipherment,
		ExtKeyUsage:  []x509.ExtKeyUsage{x509.ExtKeyUsageClientAuth},
	}
	derBytes, err := x509.CreateCertificate(rand.Reader, template, template, &key.PublicKey, key)
	if err != nil {
		t.Fatalf("x509.CreateCertificate: %v", err)
	}

	certPath = filepath.Join(dir, "client.crt")
	keyPath = filepath.Join(dir, "client.key")

	certPEM := pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: derBytes})
	if err := os.WriteFile(certPath, certPEM, 0o600); err != nil {
		t.Fatalf("write cert PEM: %v", err)
	}

	keyPEM := pem.EncodeToMemory(&pem.Block{Type: "RSA PRIVATE KEY", Bytes: x509.MarshalPKCS1PrivateKey(key)})
	if err := os.WriteFile(keyPath, keyPEM, 0o600); err != nil {
		t.Fatalf("write key PEM: %v", err)
	}

	return certPath, keyPath
}
