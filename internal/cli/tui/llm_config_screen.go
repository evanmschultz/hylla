// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import "context"

// newLLMConfigScreen builds the LLM config screen.
func newLLMConfigScreen(service Service) screen {
	report, err := service.LLMConfigReport(context.Background())
	if err != nil {
		report = "LLM config unavailable:\n\n" + err.Error()
	}
	return newMarkdownScreen(screenLLMConfig, "LLM Config", "```\n"+report+"\n```")
}
