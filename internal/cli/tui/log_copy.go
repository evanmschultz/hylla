// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"errors"
	"fmt"
	"os"
	"strings"

	"github.com/atotto/clipboard"
	osc52 "github.com/aymanbagabas/go-osc52/v2"
)

// copyTextToClipboard copies text to clipboard using both OS and OSC52 pathways.
func copyTextToClipboard(text string) error {
	text = strings.TrimRight(text, "\n")
	if strings.TrimSpace(text) == "" {
		return fmt.Errorf("no filtered logs to copy")
	}
	var reasons []string
	success := false
	if err := clipboard.WriteAll(text); err != nil {
		reasons = append(reasons, fmt.Sprintf("system clipboard unavailable: %v", err))
	} else {
		success = true
	}
	if _, err := osc52.New(text).WriteTo(os.Stderr); err != nil {
		reasons = append(reasons, fmt.Sprintf("osc52 unavailable: %v", err))
	} else {
		success = true
	}
	if success {
		return nil
	}
	return errors.New(strings.Join(reasons, "; "))
}
