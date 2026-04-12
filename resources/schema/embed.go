// Package schema embeds the canonical Dgraph schema for install-safe runtime use.
package schema

import _ "embed"

// dgraphV25Schema stores the canonical Hylla Dgraph schema in the binary.
//
//go:embed dgraph_v25.dql
var dgraphV25Schema string

// Default returns the canonical embedded Dgraph schema text.
func Default() string {
	return dgraphV25Schema
}
