// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import "testing"

// TestInspectVersionSelectLatestRelease verifies latest release selection.
func TestInspectVersionSelectLatestRelease(t *testing.T) {
	service := &stubService{
		startInspectFn: func(plan InspectPlan) (*InspectInstance, error) {
			return &InspectInstance{ID: "inspect-1"}, nil
		},
	}
	plan := InspectPlan{RepoURL: "https://github.com/acme/repo.git"}
	info := RepoVersionOptions{LatestRelease: "v0.1.0", LatestSemver: "v0.1.0", Versioned: true}
	screen := newInspectVersionScreen(service, plan, info, "", false).(*inspectVersionScreen)
	screen.choice = "latest-release"
	_, _ = screen.handleSelect()
	if screen.plan.Version != "v0.1.0" {
		t.Fatalf("expected version v0.1.0, got %q", screen.plan.Version)
	}
}

// TestInspectVersionCommitRequired verifies commit-only flow.
func TestInspectVersionCommitRequired(t *testing.T) {
	service := &stubService{
		startInspectFn: func(plan InspectPlan) (*InspectInstance, error) {
			return &InspectInstance{ID: "inspect-1"}, nil
		},
	}
	plan := InspectPlan{RepoURL: "https://github.com/acme/repo.git"}
	info := RepoVersionOptions{Versioned: false}
	screen := newInspectVersionScreen(service, plan, info, "", false).(*inspectVersionScreen)
	screen.commitRef = "3b93b3b1"
	_, _ = screen.handleCommit()
	if screen.plan.Ref != "3b93b3b1" {
		t.Fatalf("expected commit ref, got %q", screen.plan.Ref)
	}
}
