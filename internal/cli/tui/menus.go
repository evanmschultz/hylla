// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import tea "github.com/charmbracelet/bubbletea"

// newMainMenu builds the main menu screen.
func newMainMenu(service Service, store *chatStore, guide string) screen {
	return &menuScreen{
		id:    screenMainMenu,
		title: hyllaASCIIBanner(),
		intro: "Hylla ingests source repositories into a queryable graph, then serves that data via MCP.",
		bullets: []string{
			"- Chat: talk with Hylla or a graph-backed chat.",
			"- Ingest a repo (inspect): build or refresh a repo snapshot in the graph.",
			"- Run/manage MCP server: expose the graph and manage running MCP servers.",
			"- Start Dgraph (Docker): launch a local Dgraph container for ingest + MCP.",
			"- View running instances: check MCP + Dgraph status.",
			"- Print LLM config: show the resolved provider/model settings.",
			"- View README: read the embedded Hylla guide.",
			"- Exit: quit without running anything.",
		},
		hint:        "Advanced overrides are available as CLI flags. Run `hylla inspect --help` to use them.",
		options:     mainMenuOptions(service, store, guide),
		cursor:      0,
		hideBackKey: true,
	}
}

func mainMenuOptions(service Service, store *chatStore, guide string) []menuOption {
	return []menuOption{
		{
			Label: "Chat",
			Selected: func() tea.Cmd {
				return pushScreenCmd(newChatMenu(service, store, guide))
			},
		},
		{
			Label: "Ingest a repo (inspect)",
			Selected: func() tea.Cmd {
				return pushScreenCmd(newInspectScreen(service))
			},
		},
		{
			Label: "Run/manage MCP server",
			Selected: func() tea.Cmd {
				return pushScreenCmd(newMCPScreen(service))
			},
		},
		{
			Label: "Start Dgraph (Docker)",
			Selected: func() tea.Cmd {
				return pushScreenCmd(newDgraphScreen(service))
			},
		},
		{
			Label: "View running instances",
			Selected: func() tea.Cmd {
				return pushScreenCmd(newStatusScreen(service))
			},
		},
		{
			Label: "Print LLM config",
			Selected: func() tea.Cmd {
				return pushScreenCmd(newLLMConfigScreen(service))
			},
		},
		{
			Label: "View README",
			Selected: func() tea.Cmd {
				return pushScreenCmd(newReadmeScreen(service))
			},
		},
		{
			Label: "Exit",
			Selected: func() tea.Cmd {
				return openModalCmd(newConfirmModal(
					"Exit Hylla?",
					[]string{"Any running MCP servers will be stopped."},
					"Exit",
					"Cancel",
					"quit",
				))
			},
		},
	}
}

// newChatMenu builds the chat menu.
func newChatMenu(service Service, store *chatStore, guide string) screen {
	return &menuScreen{
		id:    screenChatMenu,
		title: "Chat options",
		intro: "Start a new chat or resume an existing session.",
		bullets: []string{
			"- Chat with a graph: select running MCP server(s) and ask questions against served graphs.",
			"- Getting started: chat with the embedded Hylla guide.",
		},
		options: []menuOption{
			{
				Label: "Chat with a graph",
				Selected: func() tea.Cmd {
					return pushScreenCmd(newChatSetup(service, store, chatKindGraph, guide))
				},
			},
			{
				Label: "Getting started with Hylla",
				Selected: func() tea.Cmd {
					return pushScreenCmd(newChatSetup(service, store, chatKindGettingStarted, guide))
				},
			},
			{
				Label: "Manage API keys (.env)",
				Selected: func() tea.Cmd {
					return pushScreenCmd(newEnvEntryScreen(service))
				},
			},
			{
				LabelFn: func() string {
					return resumeChatLabel(store)
				},
				Selected: func() tea.Cmd {
					if store == nil || store.count() == 0 {
						return nil
					}
					return pushScreenCmd(newChatScreen(service, store))
				},
			},
			{
				Label: "Back to main menu",
				Selected: func() tea.Cmd {
					return replaceScreenCmd(newMainMenu(service, store, guide))
				},
			},
		},
		cursor: 0,
	}
}

// resumeChatLabel returns the dynamic resume-chat menu label.
func resumeChatLabel(store *chatStore) string {
	if store == nil || store.count() == 0 {
		return "Resume chat (no chats yet)"
	}
	return "Resume chat"
}

// hyllaASCIIBanner returns the primary main-menu title banner.
func hyllaASCIIBanner() string {
	return ` _   _       _ _
| | | |_   _| | | __ _
| |_| | | | | | |/ _  |
|  _  | |_| | | | (_| |
|_| |_|\__, |_|_|\__,_|
       |___/
`
}
