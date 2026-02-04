// Package prompts loads and renders embedded LLM prompt templates.
package prompts

import (
	"embed"
	"fmt"
	"strings"
	"sync"
	"text/template"
)

// repairTemplates embeds the repair prompt template.
//
//go:embed repair_summary.tmpl
var repairTemplates embed.FS

var (
	repairTemplateOnce sync.Once
	repairTemplate     *template.Template
	repairTemplateErr  error
)

// RepairPromptData supplies fields for the summary repair prompt.
type RepairPromptData struct {
	Error         string // Error describes why the original JSON failed validation.
	RawText       string // RawText holds the invalid JSON output from the model.
	SummarySchema string // SummarySchema is the JSON schema the output must satisfy.
}

// RenderSummaryRepairPrompt renders the summary repair prompt template.
func RenderSummaryRepairPrompt(data RepairPromptData) (string, error) {
	repairTemplateOnce.Do(func() {
		repairTemplate, repairTemplateErr = template.New("repair_summary.tmpl").Option("missingkey=error").ParseFS(repairTemplates, "repair_summary.tmpl")
	})
	if repairTemplateErr != nil {
		return "", fmt.Errorf("parse repair template: %w", repairTemplateErr)
	}
	var builder strings.Builder
	if err := repairTemplate.Execute(&builder, data); err != nil {
		return "", fmt.Errorf("execute repair template: %w", err)
	}
	return strings.TrimSpace(builder.String()), nil
}
