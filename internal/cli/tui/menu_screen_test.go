// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"testing"

	tea "github.com/charmbracelet/bubbletea"
)

// TestMenuScreen_Update verifies cursor movement and selection.
func TestMenuScreen_Update(t *testing.T) {
	screen := &menuScreen{
		title: "Menu",
		options: []menuOption{
			{Label: "First"},
			{Label: "Second"},
		},
	}
	screen.Update(tea.KeyMsg{Type: tea.KeyDown})
	if screen.cursor != 1 {
		t.Fatalf("expected cursor 1, got %d", screen.cursor)
	}
	screen.Update(tea.KeyMsg{Type: tea.KeyUp})
	if screen.cursor != 0 {
		t.Fatalf("expected cursor 0, got %d", screen.cursor)
	}
}

// TestMainMenuOptions verifies menu options are wired.
func TestMainMenuOptions(t *testing.T) {
	service := &stubService{}
	store := newChatStore()
	options := mainMenuOptions(service, store, "guide")
	if len(options) == 0 {
		t.Fatalf("expected main menu options")
	}
}

// TestChatMenuLabels verifies resume label when no chats exist.
func TestChatMenuLabels(t *testing.T) {
	menu := newChatMenu(&stubService{}, newChatStore(), "guide")
	screen, ok := menu.(*menuScreen)
	if !ok {
		t.Fatalf("expected menuScreen")
	}
	found := false
	for _, option := range screen.options {
		if option.Label == "Resume chat (no chats yet)" {
			found = true
			break
		}
	}
	if !found {
		t.Fatalf("expected resume chat label")
	}
}
