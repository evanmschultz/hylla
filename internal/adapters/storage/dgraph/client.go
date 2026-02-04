package dgraph

import (
	"context"
	"errors"
	"fmt"
	"net"
	"net/url"
	"strconv"
	"strings"

	"github.com/dgraph-io/dgo/v250"
	"github.com/dgraph-io/dgo/v250/protos/api"
	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"
)

const (
	// maxDgraphRecvMsgSize raises the client receive limit to tolerate large ingest payloads.
	maxDgraphRecvMsgSize = 16 * 1024 * 1024
)

// Client wraps the Dgraph Go client for storage operations.
type Client struct {
	inner *dgo.Dgraph
}

// Open connects to Dgraph for the configured address.
func Open(addr string) (*Client, error) {
	addr = strings.TrimSpace(addr)
	if addr == "" {
		return nil, fmt.Errorf("address is empty")
	}
	if !strings.Contains(addr, "://") {
		addr = "dgraph://" + addr
	}
	parsed, err := url.Parse(addr)
	if err != nil {
		return nil, fmt.Errorf("invalid connection string: %w", err)
	}
	if parsed.Scheme != "dgraph" {
		return nil, fmt.Errorf("invalid scheme: must start with dgraph://")
	}
	if _, _, err := net.SplitHostPort(parsed.Host); err != nil {
		return nil, fmt.Errorf("invalid connection string: host must include port: %w", err)
	}
	opts, err := buildClientOptions(parsed)
	if err != nil {
		return nil, err
	}
	client, err := dgo.NewClient(parsed.Host, opts...)
	if err != nil {
		return nil, fmt.Errorf("open dgraph client: %w", err)
	}
	return &Client{inner: client}, nil
}

// buildClientOptions maps the connection string into dgo client options.
func buildClientOptions(parsed *url.URL) ([]dgo.ClientOption, error) {
	if parsed == nil {
		return nil, fmt.Errorf("parsed connection string is nil")
	}
	params, err := url.ParseQuery(parsed.RawQuery)
	if err != nil {
		return nil, fmt.Errorf("malformed connection string: %w", err)
	}
	apiKey := params.Get("apikey")
	bearerToken := params.Get("bearertoken")
	sslMode := params.Get("sslmode")
	nsID := params.Get("namespace")
	if apiKey != "" && bearerToken != "" {
		return nil, errors.New("invalid connection string: both apikey and bearertoken cannot be provided")
	}

	opts := []dgo.ClientOption{
		dgo.WithGrpcOption(grpc.WithDefaultCallOptions(grpc.MaxCallRecvMsgSize(maxDgraphRecvMsgSize))),
	}
	if apiKey != "" {
		opts = append(opts, dgo.WithDgraphAPIKey(apiKey))
	}
	if bearerToken != "" {
		opts = append(opts, dgo.WithBearerToken(bearerToken))
	}
	switch sslMode {
	case "", "disable":
		opts = append(opts, dgo.WithGrpcOption(grpc.WithTransportCredentials(insecure.NewCredentials())))
	case "require":
		opts = append(opts, dgo.WithSkipTLSVerify())
	case "verify-ca":
		opts = append(opts, dgo.WithSystemCertPool())
	default:
		return nil, fmt.Errorf("invalid SSL mode: %s (must be one of disable, require, verify-ca)", sslMode)
	}
	if nsID != "" {
		value, err := strconv.ParseUint(nsID, 10, 64)
		if err != nil {
			return nil, fmt.Errorf("invalid namespace ID: %w", err)
		}
		opts = append(opts, dgo.WithNamespace(value))
	}
	if parsed.User != nil {
		username := parsed.User.Username()
		password, _ := parsed.User.Password()
		if username == "" || password == "" {
			return nil, errors.New("invalid connection string: both username and password must be provided")
		}
		opts = append(opts, dgo.WithACLCreds(username, password))
	}
	return opts, nil
}

// Close releases underlying resources owned by the client.
func (c *Client) Close() error {
	if c == nil || c.inner == nil {
		return nil
	}
	c.inner.Close()
	return nil
}

// SetSchema applies a schema alter operation for the configured client.
func (c *Client) SetSchema(ctx context.Context, schema string) error {
	if c == nil || c.inner == nil {
		return fmt.Errorf("dgraph client is nil")
	}
	op := &api.Operation{Schema: schema}
	if err := c.inner.Alter(ctx, op); err != nil {
		return fmt.Errorf("alter schema: %w", err)
	}
	return nil
}

// Query executes a DQL query and returns the raw JSON response.
func (c *Client) Query(ctx context.Context, q string) ([]byte, error) {
	if c == nil || c.inner == nil {
		return nil, fmt.Errorf("dgraph client is nil")
	}
	txn := c.inner.NewReadOnlyTxn()
	defer func() {
		_ = txn.Discard(ctx)
	}()
	resp, err := txn.Query(ctx, q)
	if err != nil {
		return nil, fmt.Errorf("query: %w", err)
	}
	return resp.Json, nil
}

// QueryWithVars executes a DQL query with variables and returns the raw JSON response.
func (c *Client) QueryWithVars(ctx context.Context, q string, vars map[string]string) ([]byte, error) {
	if c == nil || c.inner == nil {
		return nil, fmt.Errorf("dgraph client is nil")
	}
	txn := c.inner.NewReadOnlyTxn()
	defer func() {
		_ = txn.Discard(ctx)
	}()
	resp, err := txn.QueryWithVars(ctx, q, vars)
	if err != nil {
		return nil, fmt.Errorf("query with vars: %w", err)
	}
	return resp.Json, nil
}

// MutateNQuads applies an RDF N-Quads mutation and commits immediately.
func (c *Client) MutateNQuads(ctx context.Context, nquads string) error {
	if c == nil || c.inner == nil {
		return fmt.Errorf("dgraph client is nil")
	}
	mu := &api.Mutation{
		SetNquads: []byte(nquads),
		CommitNow: true,
	}
	txn := c.inner.NewTxn()
	defer func() {
		_ = txn.Discard(ctx)
	}()
	if _, err := txn.Mutate(ctx, mu); err != nil {
		return fmt.Errorf("mutate: %w", err)
	}
	return nil
}

// DeleteNQuads applies an RDF N-Quads delete mutation and commits immediately.
func (c *Client) DeleteNQuads(ctx context.Context, nquads string) error {
	if c == nil || c.inner == nil {
		return fmt.Errorf("dgraph client is nil")
	}
	mu := &api.Mutation{
		DelNquads: []byte(nquads),
		CommitNow: true,
	}
	txn := c.inner.NewTxn()
	defer func() {
		_ = txn.Discard(ctx)
	}()
	if _, err := txn.Mutate(ctx, mu); err != nil {
		return fmt.Errorf("delete: %w", err)
	}
	return nil
}
