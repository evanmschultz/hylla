// Package prompts loads and renders embedded LLM prompt templates.
package prompts

import (
	"embed"
	"fmt"
	"io/fs"
	"path/filepath"
	"strings"
	"text/template"
	"text/template/parse"
)

// blockTemplates embeds the block prompt templates.
//
//go:embed blocks/*.tmpl
var blockTemplates embed.FS

// TemplateStore loads and renders prompt templates.
type TemplateStore struct {
	// templates maps block kinds to parsed templates.
	templates map[string]*template.Template
	// fields records the referenced fields per template name.
	fields map[string]map[string]struct{}
}

// PromptContext pairs a context ID with its summary.
type PromptContext struct {
	ID      string // ID is the dependency or child ID.
	Summary string // Summary is the context summary text.
}

// PromptData supplies template fields for a block summary prompt.
type PromptData struct {
	ID             string          // ID is the stable node identifier.
	BlockKind      string          // BlockKind is the block kind string.
	Content        string          // Content is the source span for the block.
	Docstring      string          // Docstring is the parsed doc comment for supporting context.
	VersionContext []PromptContext // VersionContext includes toolchain and dependency versions.
	Context        []PromptContext // Context includes child/dependency summaries.
	ExternalDocs   []PromptContext // ExternalDocs includes external docstrings.
	Identifiers    []string        // Identifiers lists symbol names to anchor summaries.
	SummarySchema  string          // SummarySchema describes the expected output shape.
}

// FieldValue returns the value for a template field name.
func (d PromptData) FieldValue(name string) (any, bool) {
	switch name {
	case "ID":
		return d.ID, true
	case "BlockKind":
		return d.BlockKind, true
	case "Content":
		return d.Content, true
	case "Docstring":
		return d.Docstring, true
	case "VersionContext":
		return d.VersionContext, true
	case "Context":
		return d.Context, true
	case "ExternalDocs":
		return d.ExternalDocs, true
	case "Identifiers":
		return d.Identifiers, true
	case "SummarySchema":
		return d.SummarySchema, true
	default:
		return nil, false
	}
}

// NewTemplateStore loads all embedded block templates.
func NewTemplateStore() (*TemplateStore, error) {
	files, err := fs.Glob(blockTemplates, "blocks/*.tmpl")
	if err != nil {
		return nil, fmt.Errorf("glob templates: %w", err)
	}
	store := &TemplateStore{
		templates: make(map[string]*template.Template),
		fields:    make(map[string]map[string]struct{}),
	}
	for _, file := range files {
		name := strings.TrimSuffix(filepath.Base(file), filepath.Ext(file))
		content, err := blockTemplates.ReadFile(file)
		if err != nil {
			return nil, fmt.Errorf("read template %s: %w", file, err)
		}
		tmpl, err := template.New(name).Option("missingkey=error").Parse(string(content))
		if err != nil {
			return nil, fmt.Errorf("parse template %s: %w", name, err)
		}
		fields := templateFields(tmpl)
		if err := validateTemplateFields(name, fields); err != nil {
			return nil, err
		}
		store.templates[name] = tmpl
		store.fields[name] = fields
	}
	return store, nil
}

// RenderBlockPrompt renders a block prompt for the given block kind.
func (s *TemplateStore) RenderBlockPrompt(kind string, data PromptData) (string, error) {
	if s == nil {
		return "", fmt.Errorf("template store is nil")
	}
	name := kind
	tmpl, ok := s.templates[name]
	if !ok {
		return "", fmt.Errorf("missing template for %s", name)
	}
	required := s.fields[name]
	values := make(map[string]any, len(required))
	for field := range required {
		value, ok := data.FieldValue(field)
		if !ok {
			return "", fmt.Errorf("missing template field %s for %s", field, name)
		}
		values[field] = value
	}
	var builder strings.Builder
	if err := tmpl.Execute(&builder, values); err != nil {
		return "", fmt.Errorf("execute template %s: %w", name, err)
	}
	return strings.TrimSpace(builder.String()), nil
}

// templateFields returns the top-level field names referenced by the template.
func templateFields(tmpl *template.Template) map[string]struct{} {
	fields := make(map[string]struct{})
	if tmpl == nil || tmpl.Tree == nil || tmpl.Root == nil {
		return fields
	}
	collectFields(tmpl.Root, fields, true)
	return fields
}

// collectFields walks the template parse tree to collect top-level field names.
func collectFields(node parse.Node, fields map[string]struct{}, root bool) {
	if node == nil {
		return
	}
	switch typed := node.(type) {
	case *parse.ListNode:
		if typed == nil {
			return
		}
		for _, child := range typed.Nodes {
			collectFields(child, fields, root)
		}
	case *parse.ActionNode:
		if typed == nil {
			return
		}
		collectFields(typed.Pipe, fields, root)
	case *parse.RangeNode:
		if typed == nil {
			return
		}
		collectFields(typed.Pipe, fields, root)
		collectFields(typed.List, fields, false)
		collectFields(typed.ElseList, fields, root)
	case *parse.IfNode:
		if typed == nil {
			return
		}
		collectFields(typed.Pipe, fields, root)
		collectFields(typed.List, fields, root)
		collectFields(typed.ElseList, fields, root)
	case *parse.WithNode:
		if typed == nil {
			return
		}
		collectFields(typed.Pipe, fields, root)
		collectFields(typed.List, fields, false)
		collectFields(typed.ElseList, fields, root)
	case *parse.PipeNode:
		if typed == nil {
			return
		}
		for _, cmd := range typed.Cmds {
			collectFields(cmd, fields, root)
		}
	case *parse.CommandNode:
		if typed == nil {
			return
		}
		for _, arg := range typed.Args {
			collectFields(arg, fields, root)
		}
	case *parse.FieldNode:
		if typed == nil {
			return
		}
		if root && len(typed.Ident) > 0 {
			fields[typed.Ident[0]] = struct{}{}
		}
	case *parse.ChainNode:
		if typed == nil {
			return
		}
		if root && len(typed.Field) > 0 {
			fields[typed.Field[0]] = struct{}{}
		}
	case *parse.TemplateNode:
		// Template inclusions are not used in block templates today.
	}
}

// validateTemplateFields ensures templates only reference known fields.
func validateTemplateFields(name string, fields map[string]struct{}) error {
	allowed := map[string]struct{}{
		"ID":             {},
		"BlockKind":      {},
		"Content":        {},
		"Docstring":      {},
		"VersionContext": {},
		"Context":        {},
		"ExternalDocs":   {},
		"Identifiers":    {},
		"SummarySchema":  {},
	}
	for field := range fields {
		if _, ok := allowed[field]; !ok {
			return fmt.Errorf("template %s references unknown field %s", name, field)
		}
	}
	return nil
}
