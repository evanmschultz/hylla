// Package dgraph provides Dgraph-specific storage adapters.
package dgraph

import (
	"context"
	"fmt"
	"os"
	"strings"
)

// SchemaSetter abstracts schema mutation for adapter testing and DI.
type SchemaSetter interface {
	SetSchema(ctx context.Context, schema string) error
}

// SchemaInstaller applies the canonical Dgraph schema for Hylla.
type SchemaInstaller struct {
	setter SchemaSetter
	schema string
}

// NewSchemaInstaller validates inputs and prepares a schema installer.
func NewSchemaInstaller(setter SchemaSetter, schema string) (*SchemaInstaller, error) {
	schema = strings.TrimSpace(schema)
	if schema == "" {
		return nil, fmt.Errorf("schema is empty")
	}
	if setter == nil {
		return nil, fmt.Errorf("schema setter is nil")
	}
	return &SchemaInstaller{
		setter: setter,
		schema: schema,
	}, nil
}

// LoadSchemaFile loads the canonical schema text from disk.
func LoadSchemaFile(path string) (string, error) {
	if strings.TrimSpace(path) == "" {
		return "", fmt.Errorf("schema path is empty")
	}
	data, err := os.ReadFile(path)
	if err != nil {
		return "", fmt.Errorf("read schema file: %w", err)
	}
	schema := strings.TrimSpace(string(data))
	if schema == "" {
		return "", fmt.Errorf("schema file is empty")
	}
	return schema, nil
}

// Install applies the schema in a safe, repeatable way.
func (i *SchemaInstaller) Install(ctx context.Context) error {
	if i == nil {
		return fmt.Errorf("schema installer is nil")
	}
	if err := i.setter.SetSchema(ctx, i.schema); err != nil {
		return fmt.Errorf("set dgraph schema: %w", err)
	}
	return nil
}
