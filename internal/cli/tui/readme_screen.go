// Package tui provides the Bubble Tea-driven interactive UI.
package tui

// newReadmeScreen builds the README viewer screen.
func newReadmeScreen(_ Service) screen {
	content, err := loadGettingStartedMarkdown()
	if err != nil {
		content = "# README unavailable\n\nUnable to load embedded README."
	}
	return newMarkdownScreen(screenReadme, "Hylla README", content)
}
