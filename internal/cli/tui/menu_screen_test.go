// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"bytes"
	"testing"
	"time"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/x/exp/teatest"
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
	store := newChatStore()
	menu := newChatMenu(&stubService{}, store, "guide")
	screen, ok := menu.(*menuScreen)
	if !ok {
		t.Fatalf("expected menuScreen")
	}
	found := false
	for _, option := range screen.options {
		if option.label() == "Resume chat (no chats yet)" {
			found = true
			break
		}
	}
	if !found {
		t.Fatalf("expected resume chat label")
	}

	store.add(&chatSession{ID: "chat-01"})
	found = false
	for _, option := range screen.options {
		if option.label() == "Resume chat" {
			found = true
			break
		}
	}
	if !found {
		t.Fatalf("expected dynamic resume chat label")
	}
}

// TestMenuScreen_RunWithTeatest verifies menu navigation with Bubble Tea test helpers.
func TestMenuScreen_RunWithTeatest(t *testing.T) {
	screen := &menuScreen{
		title: "Menu",
		options: []menuOption{
			{Label: "First"},
			{Label: "Second"},
		},
	}
	tm := newTeatestModel(t, newScreenModelAdapter(screen))
	teatest.WaitFor(
		t,
		tm.Output(),
		func(out []byte) bool {
			return bytes.Contains(out, []byte("Menu")) && bytes.Contains(out, []byte("Second"))
		},
		teatest.WithDuration(2*time.Second),
		teatest.WithCheckInterval(20*time.Millisecond),
	)
	tm.Send(tea.KeyMsg{Type: tea.KeyDown})
	time.Sleep(50 * time.Millisecond)
	if err := tm.Quit(); err != nil {
		t.Fatalf("Quit: %v", err)
	}
	tm.WaitFinished(t, teatest.WithFinalTimeout(teatestTimeout))
	finalModel, ok := tm.FinalModel(t).(*screenModelAdapter)
	if !ok {
		t.Fatalf("expected screenModelAdapter final model")
	}
	finalMenu, ok := finalModel.screen.(*menuScreen)
	if !ok {
		t.Fatalf("expected final menuScreen model")
	}
	if finalMenu.cursor != 1 {
		t.Fatalf("expected cursor to move to second option, got %d", finalMenu.cursor)
	}
}
