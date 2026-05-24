// Package dgraph provides the DGraph-backed implementation of the
// ports.StoragePort interface. This file declares the connection / lifecycle
// scaffolding for the adapter: Config, Config.Validate, the Adapter struct,
// NewAdapter (which dials gRPC, applies the embedded schema, and constructs
// the dgo client), Close, and the shared errClosed sentinel + checkOpen guard
// used by every StoragePort method in sibling files.
//
// Concrete StoragePort method implementations (ReadNode, WriteNode, batch
// methods, etc.) land in later droplets (drop_011 droplets 11_2..11_5). This
// file deliberately does NOT assert *Adapter satisfies ports.StoragePort; that
// compile-time assertion lands with the final droplet (11_6) once every
// method body is in place.
//
// Authoritative source: SPEC §2.10 StoragePort, §4.1 storage predicates, §4.7
// storage shape, POLYGLOT IX.4. Schema payload embedded from schema.dql at
// this package's directory; the sibling SCHEMA.md prose is NOT embedded.
package dgraph

import (
	"context"
	"crypto/tls"
	"crypto/x509"
	_ "embed"
	"errors"
	"fmt"
	"os"
	"strings"
	"sync/atomic"
	"time"

	"github.com/dgraph-io/dgo/v250"
	"github.com/dgraph-io/dgo/v250/protos/api"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/status"
)

// schemaDQL is the authoritative DGraph schema payload applied at adapter
// construction. The embed directive captures schema.dql verbatim; no parser,
// no marker extraction, no missing-marker error path (root cause-extra CE-8).
// The prose explainer in SCHEMA.md is NOT embedded.
//
//go:embed schema.dql
var schemaDQL string

// errClosed is the sentinel error returned by every StoragePort method on a
// closed Adapter. Declared exactly once in this package; sibling files
// (ReadNode, WriteNode, batch methods) consult checkOpen which returns this
// sentinel verbatim. Use errors.Is to check for it.
var errClosed = errors.New("dgraph: adapter closed")

// Config carries the parameters needed to construct a DGraph storage adapter.
// All fields are caller-supplied; the zero value is NOT a valid configuration.
// Call Config.Validate before passing the value to NewAdapter.
//
// TLS semantics: the adapter operates in insecure mode (plaintext gRPC, suitable
// for local Docker / dev) when ALL three TLS path fields are empty. mTLS mode
// is engaged when ALL three paths are populated; partial population is a
// validation error. There is no separate boolean flag — the field set itself
// disambiguates per the [[fail-loud-always]] discipline.
//
// Authoritative source: SPEC §2.10 StoragePort initialization contract.
type Config struct {
	// Endpoint is the DGraph Alpha node's gRPC endpoint, e.g. "localhost:9080"
	// for local Docker or "alpha.dgraph.example.com:9080" for production.
	// Required, non-empty.
	Endpoint string

	// PoolSize is the maximum number of concurrent gRPC streams the adapter
	// is permitted to open against the endpoint. Bounds parallel batch writes
	// and concurrent reads. Must be > 0.
	PoolSize int

	// ConnectTimeout bounds the wall-clock time NewAdapter is permitted to
	// spend on the initial schema Alter call. Must be > 0.
	ConnectTimeout time.Duration

	// TLSCertPath is the filesystem path to the client TLS certificate (PEM).
	// Empty for insecure mode; required (alongside TLSKeyPath + TLSCAPath)
	// for mTLS mode.
	TLSCertPath string

	// TLSKeyPath is the filesystem path to the client TLS private key (PEM).
	// Empty for insecure mode; required (alongside TLSCertPath + TLSCAPath)
	// for mTLS mode.
	TLSKeyPath string

	// TLSCAPath is the filesystem path to the certificate authority bundle
	// (PEM) used to verify the DGraph server's certificate. Empty for
	// insecure mode; required (alongside TLSCertPath + TLSKeyPath) for mTLS
	// mode.
	TLSCAPath string
}

// Validate returns a non-nil error if the configuration violates any of the
// adapter's fail-loud invariants:
//
//   - Endpoint must be non-empty.
//   - PoolSize must be strictly positive.
//   - ConnectTimeout must be strictly positive.
//   - TLS path fields must be either ALL empty (insecure mode) or ALL
//     populated (mTLS mode). Partial population is a configuration error;
//     the adapter never silently coerces "two of three paths" into either
//     mode (per [[fail-loud-always]]).
//
// Validate is pure — it inspects field values only, never touches the
// filesystem or the network. Per-file existence + readability is verified
// later when NewAdapter actually loads the PEM blobs.
func (c Config) Validate() error {
	if c.Endpoint == "" {
		return fmt.Errorf("dgraph: Config.Endpoint must be non-empty")
	}
	if c.PoolSize <= 0 {
		return fmt.Errorf("dgraph: Config.PoolSize must be > 0, got %d", c.PoolSize)
	}
	if c.ConnectTimeout <= 0 {
		return fmt.Errorf("dgraph: Config.ConnectTimeout must be > 0, got %v", c.ConnectTimeout)
	}

	tlsFieldsSet := 0
	if c.TLSCertPath != "" {
		tlsFieldsSet++
	}
	if c.TLSKeyPath != "" {
		tlsFieldsSet++
	}
	if c.TLSCAPath != "" {
		tlsFieldsSet++
	}
	if tlsFieldsSet != 0 && tlsFieldsSet != 3 {
		return fmt.Errorf(
			"dgraph: Config TLS paths must be all empty (insecure mode) or all set (mTLS mode); got %d of 3 set",
			tlsFieldsSet,
		)
	}

	return nil
}

// mTLSEnabled reports whether Config requests mTLS transport. Internal helper
// for NewAdapter; assumes Validate has already passed (so partial population
// cannot reach here).
func (c Config) mTLSEnabled() bool {
	return c.TLSCertPath != "" && c.TLSKeyPath != "" && c.TLSCAPath != ""
}

// Adapter is the DGraph-backed StoragePort implementation. Fields are
// unexported; construction goes exclusively through NewAdapter. The closed
// flag is an atomic.Bool so Close + every method body can race-free coordinate
// the post-close fast-path via checkOpen.
//
// Concurrency contract: every StoragePort method MUST call a.checkOpen() as
// its first statement and propagate the returned error untouched. Close is
// safe to call concurrently with method invocations — the atomic flag ensures
// in-flight calls either complete or observe the closed state.
type Adapter struct {
	cfg    Config
	conn   *grpc.ClientConn
	client *dgo.Dgraph
	closed atomic.Bool

	// txnFactory is an optional hook used by unit tests to inject a fake
	// dgraphTxn so the WriteNode / UpsertArtifact / WriteEdge code paths can
	// be exercised without a live DGraph. nil in production; defaults to
	// a.client.NewTxn() via Adapter.newTxn. Per droplet_11_2 + the
	// hexagonal-testability invariant from CLAUDE.md.
	txnFactory func() dgraphTxn

	// readTxnFactory is an optional hook used by unit tests to inject a fake
	// dgraphTxn so the ReadArtifact (and future read-side) code paths can be
	// exercised without a live DGraph. nil in production; defaults to
	// a.client.NewReadOnlyTxn() via Adapter.newReadTxn. Symmetric with
	// txnFactory (write-side). Per droplet_16_2 + the hexagonal-testability
	// invariant from CLAUDE.md.
	readTxnFactory func() dgraphTxn
}

// NewAdapter constructs a DGraph adapter:
//
//  1. Validates cfg via Config.Validate (fail-loud before dialing).
//  2. Builds transport credentials (insecure.NewCredentials for local/dev,
//     credentials.NewTLS for mTLS mode).
//  3. Dials via grpc.NewClient(cfg.Endpoint, grpc.WithTransportCredentials(...))
//     per Context7 /dgraph-io/dgraph canonical Go-client form.
//  4. Wraps the connection in dgo.NewDgraphClient(api.NewDgraphClient(conn)).
//  5. Applies the embedded schema via dgraphClient.Alter(ctx, &api.Operation{Schema: schemaDQL})
//     exactly once, with cfg.ConnectTimeout bounding the call.
//
// On any failure after the gRPC connection is established, the partially
// constructed connection is closed before returning so the caller never
// receives a leaked socket alongside a non-nil error.
//
// The caller's ctx is honored for cancellation; if ctx is already cancelled
// when NewAdapter is invoked, the Alter call returns context.Canceled
// immediately.
func NewAdapter(ctx context.Context, cfg Config) (*Adapter, error) {
	if err := cfg.Validate(); err != nil {
		return nil, fmt.Errorf("dgraph: NewAdapter: invalid config: %w", err)
	}

	transportCreds, err := buildTransportCredentials(cfg)
	if err != nil {
		return nil, fmt.Errorf("dgraph: NewAdapter: build transport credentials: %w", err)
	}

	conn, err := grpc.NewClient(cfg.Endpoint, grpc.WithTransportCredentials(transportCreds))
	if err != nil {
		return nil, fmt.Errorf("dgraph: NewAdapter: dial %q: %w", cfg.Endpoint, err)
	}

	dgraphClient := dgo.NewDgraphClient(api.NewDgraphClient(conn))

	alterCtx, cancel := context.WithTimeout(ctx, cfg.ConnectTimeout)
	defer cancel()
	alterFn := func(ctx context.Context) error {
		return dgraphClient.Alter(ctx, &api.Operation{Schema: schemaDQL})
	}
	if err := applySchemaWithRetry(alterCtx, alterFn); err != nil {
		// Close the partial connection so the caller does not get a leaked
		// socket alongside the error. The conn.Close error (if any) is
		// intentionally discarded — the original Alter failure is the
		// reportable cause; the secondary close error would only obscure it.
		_ = conn.Close()
		return nil, fmt.Errorf("dgraph: NewAdapter: apply schema: %w", err)
	}

	return &Adapter{
		cfg:    cfg,
		conn:   conn,
		client: dgraphClient,
	}, nil
}

// applySchemaWithRetry invokes alterFn, retrying on DGraph's transient
// "server is not ready" condition until the context expires or a non-retryable
// error is returned.
//
// Retry policy: exponential backoff starting at 500ms, doubling each attempt,
// capped at 5s per interval, with unlimited retries until ctx expires. The
// caller (NewAdapter) bounds total wall-clock time via a context.WithTimeout
// derived from cfg.ConnectTimeout, so the loop is always finite.
//
// Detection: DGraph standalone (v25) returns gRPC code Unknown with the
// message substring "not ready to accept requests" while the Alpha node is
// still completing its zero-coordination handshake. This is a documented
// transient condition (DGraph docs: Alter / schema apply must be retried on
// early startup). No other gRPC codes are retried — permanent failures
// (e.g. InvalidArgument for bad schema DQL, or PermissionDenied) propagate
// immediately so the caller gets fast failure without waiting for ConnectTimeout.
//
// alterFn receives the same ctx so it is bounded by the caller's deadline and
// can be cancelled via ctx.Done().
func applySchemaWithRetry(ctx context.Context, alterFn func(context.Context) error) error {
	const (
		initialBackoff = 500 * time.Millisecond
		maxBackoff     = 5 * time.Second
		backoffFactor  = 2.0
	)

	backoff := initialBackoff
	for {
		err := alterFn(ctx)
		if err == nil {
			return nil
		}
		// Propagate immediately if the context deadline was hit or cancelled —
		// the caller's ConnectTimeout has expired; further retries are futile.
		if ctx.Err() != nil {
			return err
		}
		// Only retry on DGraph's transient "not ready" condition. All other
		// errors (bad schema, auth failure, etc.) are permanent and returned
		// immediately per the [[fail-loud-always]] principle.
		if !isDgraphNotReady(err) {
			return err
		}

		select {
		case <-ctx.Done():
			return err
		case <-time.After(backoff):
		}

		backoff = time.Duration(float64(backoff) * backoffFactor)
		if backoff > maxBackoff {
			backoff = maxBackoff
		}
	}
}

// isDgraphNotReady reports whether err is DGraph's transient startup condition:
// gRPC code Unknown with the message "not ready to accept requests". The string
// check is intentionally scoped to this narrow condition; broader Unknown errors
// (e.g. network unreachable) are not retried.
func isDgraphNotReady(err error) bool {
	s, ok := status.FromError(err)
	if !ok {
		return false
	}
	if s.Code() != codes.Unknown {
		return false
	}
	return strings.Contains(s.Message(), "not ready to accept requests")
}

// buildTransportCredentials returns the grpc transport credentials matching
// cfg's TLS mode. Assumes cfg.Validate has already passed; partial TLS
// configuration cannot reach here.
//
//   - Insecure mode (all TLS paths empty): insecure.NewCredentials().
//   - mTLS mode (all TLS paths set): loads cert/key via tls.LoadX509KeyPair
//     and the CA bundle via x509.NewCertPool; returns credentials.NewTLS over
//     the resulting *tls.Config.
func buildTransportCredentials(cfg Config) (credentials.TransportCredentials, error) {
	if !cfg.mTLSEnabled() {
		return insecure.NewCredentials(), nil
	}

	clientCert, err := tls.LoadX509KeyPair(cfg.TLSCertPath, cfg.TLSKeyPath)
	if err != nil {
		return nil, fmt.Errorf("load client cert/key: %w", err)
	}

	caPEM, err := os.ReadFile(cfg.TLSCAPath)
	if err != nil {
		return nil, fmt.Errorf("read CA bundle %q: %w", cfg.TLSCAPath, err)
	}
	caPool := x509.NewCertPool()
	if !caPool.AppendCertsFromPEM(caPEM) {
		return nil, fmt.Errorf("parse CA bundle %q: no certificates found", cfg.TLSCAPath)
	}

	tlsCfg := &tls.Config{
		Certificates: []tls.Certificate{clientCert},
		RootCAs:      caPool,
		MinVersion:   tls.VersionTLS12,
	}
	return credentials.NewTLS(tlsCfg), nil
}

// checkOpen is the post-close fast-path shared by every StoragePort method
// implementation in sibling files. It returns errClosed when the adapter has
// already been closed, nil otherwise. Methods MUST call this as their first
// statement to honor the fail-loud "no operations on closed adapters"
// invariant.
func (a *Adapter) checkOpen() error {
	if a == nil {
		return errClosed
	}
	if a.closed.Load() {
		return errClosed
	}
	return nil
}

// Close releases the adapter's gRPC connection and marks the adapter closed.
// Subsequent method calls return errClosed via checkOpen. Close is safe to
// call concurrently with method invocations and is idempotent: the second
// call is a no-op and returns nil (atomic.Bool.Swap ensures conn.Close runs
// exactly once).
//
// A nil-receiver call is also a no-op returning nil so defer-Close patterns
// remain panic-free even after a failed NewAdapter.
func (a *Adapter) Close() error {
	if a == nil {
		return nil
	}
	// Swap returns the previous value; if it was already true the close
	// already ran (or is running) — exit without double-closing the conn.
	if a.closed.Swap(true) {
		return nil
	}
	if a.conn == nil {
		return nil
	}
	if err := a.conn.Close(); err != nil {
		return fmt.Errorf("dgraph: Close: %w", err)
	}
	return nil
}
