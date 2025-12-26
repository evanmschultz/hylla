package dgraph

import (
	"context"
	"fmt"
	"os"
	"strings"
)

// SchemaSetter represents the minimal Dgraph client behavior needed for schema installs.
type SchemaSetter interface {
	SetSchema(ctx context.Context, schema string) error
}

// SchemaInstaller installs a Dgraph schema in an idempotent way.
type SchemaInstaller struct {
	setter SchemaSetter
	schema string
}

// NewSchemaInstaller constructs a schema installer with the provided schema text.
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

// LoadSchemaFile reads a schema file from disk.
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

// Install applies the schema. Dgraph schema alters are idempotent for identical schemas.
func (i *SchemaInstaller) Install(ctx context.Context) error {
	if i == nil {
		return fmt.Errorf("schema installer is nil")
	}
	if err := i.setter.SetSchema(ctx, i.schema); err != nil {
		return fmt.Errorf("set dgraph schema: %w", err)
	}
	return nil
}
