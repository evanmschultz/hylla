package dgraph

import (
	"context"
	"fmt"
	"strings"

	"github.com/dgraph-io/dgo/v250"
	"github.com/dgraph-io/dgo/v250/protos/api"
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
	client, err := dgo.Open(addr)
	if err != nil {
		return nil, fmt.Errorf("open dgraph client: %w", err)
	}
	return &Client{inner: client}, nil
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
